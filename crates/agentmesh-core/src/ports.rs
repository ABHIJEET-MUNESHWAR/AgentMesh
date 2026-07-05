//! Outbound ports: the traits the orchestration core depends on. Adapters live
//! in `agentmesh-infra` (persistence, event bus, tool registry) and
//! `agentmesh-ai` (the planner). Depending only on these traits keeps the
//! domain free of framework and I/O concerns (hexagonal architecture).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};

use agentmesh_types::{
    Action, RunId, RunRecord, RunSummary, TenantId, ToolCall, ToolName, ToolOutcome, ToolSpec,
};

use crate::error::PortError;
use crate::event::RunEvent;

/// A single prior step summarized for the planner's context window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedStep {
    /// The tool that was invoked.
    pub tool: String,
    /// The outcome that was observed.
    pub outcome: ToolOutcome,
}

/// The context handed to the planner to decide the next action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRequest {
    /// The natural-language goal being pursued.
    pub goal: String,
    /// The tools available to the agent this run.
    pub tools: Vec<ToolSpec>,
    /// The history of prior observations.
    pub history: Vec<ObservedStep>,
}

/// The planner's decision for one step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedStep {
    /// The planner's private reasoning.
    pub thought: String,
    /// The action to take.
    pub action: Action,
}

/// Decides the next [`Action`] given the run context. Implemented by the AI
/// crate (heuristic planner by default, LLM-backed optionally).
#[async_trait]
pub trait Planner: Send + Sync {
    /// Produces the next planned step.
    ///
    /// # Errors
    /// Returns [`PortError`] if the planner backend fails.
    async fn plan(&self, request: &PlanRequest) -> Result<PlannedStep, PortError>;
}

/// Executes a tool call against a registered tool.
#[async_trait]
pub trait ToolExecutor: Send + Sync {
    /// The specs of all registered tools.
    fn specs(&self) -> Vec<ToolSpec>;

    /// Whether a tool with the given name is registered.
    fn contains(&self, name: &ToolName) -> bool;

    /// Executes a tool call. A returned [`ToolOutcome::Failure`] is a *business*
    /// failure the agent can react to; an `Err` is an *infrastructure* fault.
    ///
    /// # Errors
    /// Returns [`PortError`] if the tool transport fails.
    async fn execute(&self, call: &ToolCall) -> Result<ToolOutcome, PortError>;
}

/// Persists and reads run aggregates (the CQRS write + read store).
#[async_trait]
pub trait RunStore: Send + Sync {
    /// Inserts a new run.
    ///
    /// # Errors
    /// Returns [`PortError`] on storage failure.
    async fn create(&self, record: &RunRecord) -> Result<(), PortError>;

    /// Upserts an existing run's state.
    ///
    /// # Errors
    /// Returns [`PortError`] on storage failure.
    async fn update(&self, record: &RunRecord) -> Result<(), PortError>;

    /// Fetches a run by id.
    ///
    /// # Errors
    /// Returns [`PortError`] on storage failure.
    async fn get(&self, id: RunId) -> Result<Option<RunRecord>, PortError>;

    /// Lists recent run summaries, optionally filtered by tenant.
    ///
    /// # Errors
    /// Returns [`PortError`] on storage failure.
    async fn list_recent(
        &self,
        tenant: Option<TenantId>,
        limit: usize,
    ) -> Result<Vec<RunSummary>, PortError>;
}

/// Publishes run events to the event bus (fire-and-forget).
pub trait EventSink: Send + Sync {
    /// Publishes an event. Implementations must not block.
    fn publish(&self, event: RunEvent);
}

/// A subscribable stream of run events (the CQRS read side / subscriptions).
pub trait RunEventStream: Send + Sync {
    /// Subscribes to all subsequently published events.
    fn subscribe(&self) -> BoxStream<'static, RunEvent>;
}

/// A wall clock, abstracted for deterministic tests.
pub trait WallClock: Send + Sync {
    /// The current wall-clock time.
    fn now(&self) -> DateTime<Utc>;
}

#[cfg(test)]
pub(crate) use mocks::{MockEventSink, MockPlanner, MockRunStore, MockToolExecutor};

#[cfg(test)]
mod mocks {
    use super::*;
    use mockall::mock;

    mock! {
        pub Planner {}
        #[async_trait]
        impl Planner for Planner {
            async fn plan(&self, request: &PlanRequest) -> Result<PlannedStep, PortError>;
        }
    }

    mock! {
        pub ToolExecutor {}
        #[async_trait]
        impl ToolExecutor for ToolExecutor {
            fn specs(&self) -> Vec<ToolSpec>;
            fn contains(&self, name: &ToolName) -> bool;
            async fn execute(&self, call: &ToolCall) -> Result<ToolOutcome, PortError>;
        }
    }

    mock! {
        pub RunStore {}
        #[async_trait]
        impl RunStore for RunStore {
            async fn create(&self, record: &RunRecord) -> Result<(), PortError>;
            async fn update(&self, record: &RunRecord) -> Result<(), PortError>;
            async fn get(&self, id: RunId) -> Result<Option<RunRecord>, PortError>;
            async fn list_recent(
                &self,
                tenant: Option<TenantId>,
                limit: usize,
            ) -> Result<Vec<RunSummary>, PortError>;
        }
    }

    mock! {
        pub EventSink {}
        impl EventSink for EventSink {
            fn publish(&self, event: RunEvent);
        }
    }
}
