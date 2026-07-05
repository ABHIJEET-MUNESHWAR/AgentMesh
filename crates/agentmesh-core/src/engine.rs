//! The [`Orchestrator`]: drives the event-sourced agent loop (plan -> act ->
//! observe -> repeat) with a timeout, retry, circuit breaker, rate limiter, and
//! bulkhead guarding every model and tool boundary.

use std::sync::Arc;

use agentmesh_resilience::{
    retry, with_timeout, Bulkhead, CircuitBreaker, RateLimiter, RetryPolicy,
};
use agentmesh_types::{
    Action, AgentId, AgentStep, Goal, RunRecord, RunStatus, StepId, StepKind, TenantId, ToolCall,
    ToolOutcome,
};
use tracing::{info, instrument, warn};

use crate::config::OrchestratorConfig;
use crate::error::{CoreError, PortError};
use crate::event::RunEvent;
use crate::ports::{
    EventSink, ObservedStep, PlanRequest, Planner, RunStore, ToolExecutor, WallClock,
};

/// The composition of ports and resilience policy that executes agent runs.
#[derive(Clone)]
pub struct Orchestrator {
    store: Arc<dyn RunStore>,
    planner: Arc<dyn Planner>,
    executor: Arc<dyn ToolExecutor>,
    events: Arc<dyn EventSink>,
    clock: Arc<dyn WallClock>,
    breaker: Arc<CircuitBreaker>,
    limiter: Arc<RateLimiter>,
    bulkhead: Bulkhead,
    config: OrchestratorConfig,
}

impl Orchestrator {
    /// Wires an orchestrator from its ports, resilience primitives, and config.
    #[must_use]
    pub fn new(
        store: Arc<dyn RunStore>,
        planner: Arc<dyn Planner>,
        executor: Arc<dyn ToolExecutor>,
        events: Arc<dyn EventSink>,
        clock: Arc<dyn WallClock>,
        breaker: Arc<CircuitBreaker>,
        config: OrchestratorConfig,
    ) -> Self {
        let limiter = Arc::new(RateLimiter::per_second(config.tool_rate_per_second.max(1)));
        let bulkhead = Bulkhead::new(config.tool_concurrency.max(1));
        Self {
            store,
            planner,
            executor,
            events,
            clock,
            breaker,
            limiter,
            bulkhead,
            config,
        }
    }

    /// Current circuit-breaker state (for the tool executor).
    #[must_use]
    pub fn breaker_state(&self) -> agentmesh_resilience::CircuitState {
        self.breaker.state()
    }

    /// The specifications of all registered tools.
    #[must_use]
    pub fn tool_specs(&self) -> Vec<agentmesh_types::ToolSpec> {
        self.executor.specs()
    }

    /// Fetches a run aggregate by id.
    ///
    /// # Errors
    /// Returns [`CoreError::RunNotFound`] if absent, or a port error.
    pub async fn get_run(&self, id: agentmesh_types::RunId) -> Result<RunRecord, CoreError> {
        self.store.get(id).await?.ok_or(CoreError::RunNotFound)
    }

    /// Lists recent runs, optionally scoped to a tenant.
    ///
    /// # Errors
    /// Returns a port error on storage failure.
    pub async fn list_runs(
        &self,
        tenant: Option<TenantId>,
        limit: usize,
    ) -> Result<Vec<agentmesh_types::RunSummary>, CoreError> {
        Ok(self.store.list_recent(tenant, limit).await?)
    }

    /// Starts and fully drives a run to a terminal state, returning the final
    /// record. This is the primary entry point.
    ///
    /// # Errors
    /// Returns [`CoreError`] on validation, admission (backpressure), or port
    /// failures. Business tool failures are recorded as observations, not errors.
    #[instrument(skip(self, goal), fields(tenant = %tenant, agent = %agent))]
    pub async fn run(
        &self,
        agent: AgentId,
        tenant: TenantId,
        goal: Goal,
    ) -> Result<RunRecord, CoreError> {
        let now = self.clock.now();
        let mut record = RunRecord {
            id: agentmesh_types::RunId::new(),
            agent,
            tenant: tenant.clone(),
            goal,
            status: RunStatus::Running,
            steps: Vec::new(),
            answer: None,
            error: None,
            created_at: now,
            updated_at: now,
        };
        self.store.create(&record).await?;
        metrics::counter!("agentmesh_runs_started_total").increment(1);
        self.events.publish(RunEvent::RunStarted {
            run: record.id,
            tenant,
        });
        info!(run = %record.id, "run started");

        let outcome = self.drive(&mut record).await;
        match outcome {
            Ok(()) => Ok(record),
            Err(err) => {
                // Admission/backpressure and port faults finalize the run as
                // failed so state is never left dangling.
                record.status = RunStatus::Failed;
                record.error = Some(err.to_string());
                record.updated_at = self.clock.now();
                let _ = self.store.update(&record).await;
                metrics::counter!("agentmesh_runs_failed_total").increment(1);
                self.events.publish(RunEvent::RunFinished {
                    run: record.id,
                    status: RunStatus::Failed,
                });
                warn!(run = %record.id, error = %err, "run failed");
                Err(err)
            }
        }
    }

    /// The agent loop. Mutates `record` in place and persists after each step.
    async fn drive(&self, record: &mut RunRecord) -> Result<(), CoreError> {
        let tools = self.executor.specs();
        for index in 0..self.config.max_steps {
            let request = PlanRequest {
                goal: record.goal.as_str().to_owned(),
                tools: tools.clone(),
                history: history_of(record),
            };
            let planned = self.plan_with_resilience(&request).await?;

            match planned.action {
                Action::Finish { answer } => {
                    let step = AgentStep {
                        id: StepId::new(),
                        index,
                        thought: planned.thought,
                        kind: StepKind::Finish,
                        action: Action::Finish {
                            answer: answer.clone(),
                        },
                        observation: None,
                        recorded_at: self.clock.now(),
                    };
                    record.steps.push(step);
                    record.status = RunStatus::Completed;
                    record.answer = Some(answer);
                    record.updated_at = self.clock.now();
                    self.store.update(record).await?;
                    metrics::counter!("agentmesh_runs_completed_total").increment(1);
                    self.emit_step(record.id, index, StepKind::Finish);
                    self.events.publish(RunEvent::RunFinished {
                        run: record.id,
                        status: RunStatus::Completed,
                    });
                    info!(run = %record.id, steps = index + 1, "run completed");
                    return Ok(());
                }
                Action::CallTool(call) => {
                    if !self.executor.contains(&call.tool) {
                        return Err(CoreError::ToolNotFound(call.tool.to_string()));
                    }
                    let outcome = self.invoke_tool(&call).await?;
                    let step = AgentStep {
                        id: StepId::new(),
                        index,
                        thought: planned.thought,
                        kind: StepKind::ToolCall,
                        action: Action::CallTool(call.clone()),
                        observation: Some(outcome.clone()),
                        recorded_at: self.clock.now(),
                    };
                    record.steps.push(step);
                    record.updated_at = self.clock.now();
                    self.store.update(record).await?;
                    self.emit_step(record.id, index, StepKind::ToolCall);
                    self.events.publish(RunEvent::ToolInvoked {
                        run: record.id,
                        tool: call.tool.to_string(),
                        outcome: outcome.code().to_owned(),
                    });
                }
            }
        }

        // Loop exhausted without a finish: this is a controlled failure.
        record.status = RunStatus::Failed;
        record.error = Some(format!(
            "run exceeded max steps ({})",
            self.config.max_steps
        ));
        record.updated_at = self.clock.now();
        self.store.update(record).await?;
        metrics::counter!("agentmesh_runs_failed_total").increment(1);
        self.events.publish(RunEvent::RunFinished {
            run: record.id,
            status: RunStatus::Failed,
        });
        warn!(run = %record.id, "run exceeded max steps");
        Ok(())
    }

    /// Plans a step with a timeout and retry on retryable planner faults.
    async fn plan_with_resilience(
        &self,
        request: &PlanRequest,
    ) -> Result<crate::ports::PlannedStep, CoreError> {
        let policy = self.config.retry;
        let timeout = self.config.plan_timeout;
        let planner = self.planner.clone();
        let result = retry(policy, || {
            let planner = planner.clone();
            async move {
                match with_timeout(timeout, planner.plan(request)).await {
                    Ok(inner) => inner,
                    Err(_) => Err(PortError::Timeout),
                }
            }
        })
        .await;
        result.map_err(CoreError::Port)
    }

    /// Invokes a tool through the full resilience stack: rate limit -> breaker
    /// -> bulkhead -> (timeout + retry). Infrastructure faults surviving retry
    /// are converted to a business [`ToolOutcome::Failure`] so the agent can
    /// react, while admission rejections surface as backpressure errors.
    async fn invoke_tool(&self, call: &ToolCall) -> Result<ToolOutcome, CoreError> {
        self.limiter.try_acquire().map_err(|_| {
            metrics::counter!("agentmesh_admission_rejected_total", "reason" => "rate_limited")
                .increment(1);
            CoreError::RateLimited
        })?;
        self.breaker.acquire().map_err(|_| {
            metrics::counter!("agentmesh_admission_rejected_total", "reason" => "breaker_open")
                .increment(1);
            CoreError::BreakerOpen
        })?;
        let _guard = self.bulkhead.try_acquire().map_err(|_| {
            metrics::counter!("agentmesh_admission_rejected_total", "reason" => "overloaded")
                .increment(1);
            CoreError::Overloaded
        })?;

        metrics::counter!("agentmesh_tool_calls_total").increment(1);
        let policy = self.config.retry;
        let timeout = self.config.tool_timeout;
        let executor = self.executor.clone();
        let result = retry(policy, || {
            let executor = executor.clone();
            async move {
                match with_timeout(timeout, executor.execute(call)).await {
                    Ok(inner) => inner,
                    Err(_) => Err(PortError::Timeout),
                }
            }
        })
        .await;

        match result {
            Ok(outcome) => {
                self.breaker.record_success();
                if !outcome.is_success() {
                    metrics::counter!("agentmesh_tool_failures_total", "kind" => "business")
                        .increment(1);
                }
                Ok(outcome)
            }
            Err(port_err) => {
                self.breaker.record_failure();
                metrics::counter!("agentmesh_tool_failures_total", "kind" => "infra").increment(1);
                // Record as an observation so the loop can adapt rather than abort.
                Ok(ToolOutcome::failure(format!(
                    "tool transport error: {port_err}"
                )))
            }
        }
    }

    fn emit_step(&self, run: agentmesh_types::RunId, index: u32, kind: StepKind) {
        self.events
            .publish(RunEvent::StepRecorded { run, index, kind });
    }
}

/// Projects the observation history handed to the planner.
fn history_of(record: &RunRecord) -> Vec<ObservedStep> {
    record
        .steps
        .iter()
        .filter_map(|s| match (&s.action, &s.observation) {
            (Action::CallTool(call), Some(outcome)) => Some(ObservedStep {
                tool: call.tool.to_string(),
                outcome: outcome.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Re-export for adapters that need the default retry policy shape.
pub use agentmesh_resilience::BreakerConfig as DefaultBreakerConfig;
/// Re-export of the default retry policy type.
pub type DefaultRetryPolicy = RetryPolicy;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{MockEventSink, MockPlanner, MockRunStore, MockToolExecutor, PlannedStep};
    use agentmesh_resilience::{BreakerConfig, SystemClock};
    use agentmesh_types::{ToolName, ToolSpec};
    use chrono::{DateTime, Utc};
    use serde_json::json;

    struct FixedClock;
    impl WallClock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            Utc::now()
        }
    }

    fn spec() -> ToolSpec {
        ToolSpec::new(
            ToolName::new("web_search").unwrap(),
            "search the web",
            json!({"type": "object"}),
        )
    }

    fn orchestrator(
        store: MockRunStore,
        planner: MockPlanner,
        executor: MockToolExecutor,
        events: MockEventSink,
    ) -> Orchestrator {
        let breaker = Arc::new(CircuitBreaker::new(
            BreakerConfig::default(),
            Arc::new(SystemClock),
        ));
        Orchestrator::new(
            Arc::new(store),
            Arc::new(planner),
            Arc::new(executor),
            Arc::new(events),
            Arc::new(FixedClock),
            breaker,
            OrchestratorConfig {
                max_steps: 4,
                ..OrchestratorConfig::default()
            },
        )
    }

    fn agent_tenant_goal() -> (AgentId, TenantId, Goal) {
        (
            AgentId::new(),
            TenantId::new("acme").unwrap(),
            Goal::new("find the answer").unwrap(),
        )
    }

    #[tokio::test]
    async fn completes_when_planner_finishes_immediately() {
        let mut store = MockRunStore::new();
        store.expect_create().returning(|_| Ok(()));
        store.expect_update().returning(|_| Ok(()));
        let mut planner = MockPlanner::new();
        planner.expect_plan().returning(|_| {
            Ok(PlannedStep {
                thought: "I already know".into(),
                action: Action::Finish {
                    answer: "42".into(),
                },
            })
        });
        let mut executor = MockToolExecutor::new();
        executor.expect_specs().returning(Vec::new);
        let mut events = MockEventSink::new();
        events.expect_publish().returning(|_| ());

        let orch = orchestrator(store, planner, executor, events);
        let (a, t, g) = agent_tenant_goal();
        let record = orch.run(a, t, g).await.unwrap();
        assert_eq!(record.status, RunStatus::Completed);
        assert_eq!(record.answer.as_deref(), Some("42"));
        assert_eq!(record.steps.len(), 1);
    }

    #[tokio::test]
    async fn calls_tool_then_finishes() {
        let mut store = MockRunStore::new();
        store.expect_create().returning(|_| Ok(()));
        store.expect_update().returning(|_| Ok(()));
        let mut planner = MockPlanner::new();
        let mut call = 0;
        planner.expect_plan().returning(move |_| {
            call += 1;
            if call == 1 {
                Ok(PlannedStep {
                    thought: "search first".into(),
                    action: Action::CallTool(ToolCall::new(
                        ToolName::new("web_search").unwrap(),
                        json!({"q": "answer"}),
                    )),
                })
            } else {
                Ok(PlannedStep {
                    thought: "now I know".into(),
                    action: Action::Finish {
                        answer: "found".into(),
                    },
                })
            }
        });
        let mut executor = MockToolExecutor::new();
        executor.expect_specs().returning(|| vec![spec()]);
        executor.expect_contains().returning(|_| true);
        executor
            .expect_execute()
            .returning(|_| Ok(ToolOutcome::success(json!({"hits": 3}))));
        let mut events = MockEventSink::new();
        events.expect_publish().returning(|_| ());

        let orch = orchestrator(store, planner, executor, events);
        let (a, t, g) = agent_tenant_goal();
        let record = orch.run(a, t, g).await.unwrap();
        assert_eq!(record.status, RunStatus::Completed);
        assert_eq!(record.tool_calls(), 1);
        assert_eq!(record.steps.len(), 2);
    }

    #[tokio::test]
    async fn unknown_tool_fails_run() {
        let mut store = MockRunStore::new();
        store.expect_create().returning(|_| Ok(()));
        store.expect_update().returning(|_| Ok(()));
        let mut planner = MockPlanner::new();
        planner.expect_plan().returning(|_| {
            Ok(PlannedStep {
                thought: "use ghost".into(),
                action: Action::CallTool(ToolCall::new(ToolName::new("ghost").unwrap(), json!({}))),
            })
        });
        let mut executor = MockToolExecutor::new();
        executor.expect_specs().returning(Vec::new);
        executor.expect_contains().returning(|_| false);
        let mut events = MockEventSink::new();
        events.expect_publish().returning(|_| ());

        let orch = orchestrator(store, planner, executor, events);
        let (a, t, g) = agent_tenant_goal();
        let err = orch.run(a, t, g).await.unwrap_err();
        assert_eq!(err.code(), "tool_not_found");
    }

    #[tokio::test]
    async fn infra_tool_fault_is_recorded_as_observation() {
        let mut store = MockRunStore::new();
        store.expect_create().returning(|_| Ok(()));
        store.expect_update().returning(|_| Ok(()));
        let mut planner = MockPlanner::new();
        let mut call = 0;
        planner.expect_plan().returning(move |_| {
            call += 1;
            if call == 1 {
                Ok(PlannedStep {
                    thought: "try tool".into(),
                    action: Action::CallTool(ToolCall::new(
                        ToolName::new("web_search").unwrap(),
                        json!({}),
                    )),
                })
            } else {
                Ok(PlannedStep {
                    thought: "give up gracefully".into(),
                    action: Action::Finish {
                        answer: "no data".into(),
                    },
                })
            }
        });
        let mut executor = MockToolExecutor::new();
        executor.expect_specs().returning(|| vec![spec()]);
        executor.expect_contains().returning(|_| true);
        executor
            .expect_execute()
            .returning(|_| Err(PortError::Unavailable("down".into())));
        let mut events = MockEventSink::new();
        events.expect_publish().returning(|_| ());

        let orch = orchestrator(store, planner, executor, events);
        let (a, t, g) = agent_tenant_goal();
        let record = orch.run(a, t, g).await.unwrap();
        assert_eq!(record.status, RunStatus::Completed);
        let obs = record.steps[0].observation.as_ref().unwrap();
        assert!(!obs.is_success());
    }

    #[tokio::test]
    async fn exceeding_max_steps_fails_run() {
        let mut store = MockRunStore::new();
        store.expect_create().returning(|_| Ok(()));
        store.expect_update().returning(|_| Ok(()));
        let mut planner = MockPlanner::new();
        // Always calls a tool, never finishes.
        planner.expect_plan().returning(|_| {
            Ok(PlannedStep {
                thought: "keep searching".into(),
                action: Action::CallTool(ToolCall::new(
                    ToolName::new("web_search").unwrap(),
                    json!({}),
                )),
            })
        });
        let mut executor = MockToolExecutor::new();
        executor.expect_specs().returning(|| vec![spec()]);
        executor.expect_contains().returning(|_| true);
        executor
            .expect_execute()
            .returning(|_| Ok(ToolOutcome::success(json!({}))));
        let mut events = MockEventSink::new();
        events.expect_publish().returning(|_| ());

        let orch = orchestrator(store, planner, executor, events);
        let (a, t, g) = agent_tenant_goal();
        let record = orch.run(a, t, g).await.unwrap();
        assert_eq!(record.status, RunStatus::Failed);
        assert_eq!(record.steps.len(), 4);
        assert!(record.error.as_deref().unwrap().contains("max steps"));
    }
}
