//! Engine configuration.

use std::time::Duration;

use agentmesh_resilience::{BreakerConfig, RetryPolicy};

/// Tunable limits and resilience policy for the [`crate::Orchestrator`].
#[derive(Debug, Clone)]
pub struct OrchestratorConfig {
    /// Hard cap on the number of agent loop iterations per run.
    pub max_steps: u32,
    /// Per-call timeout applied to the planner.
    pub plan_timeout: Duration,
    /// Per-call timeout applied to a tool execution.
    pub tool_timeout: Duration,
    /// Retry policy for planner and tool calls.
    pub retry: RetryPolicy,
    /// Circuit-breaker policy guarding the tool executor.
    pub breaker: BreakerConfig,
    /// Maximum tool invocations admitted per second (global).
    pub tool_rate_per_second: u32,
    /// Maximum concurrently in-flight tool executions.
    pub tool_concurrency: usize,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            max_steps: 12,
            plan_timeout: Duration::from_secs(15),
            tool_timeout: Duration::from_secs(10),
            retry: RetryPolicy::default(),
            breaker: BreakerConfig::default(),
            tool_rate_per_second: 200,
            tool_concurrency: 64,
        }
    }
}
