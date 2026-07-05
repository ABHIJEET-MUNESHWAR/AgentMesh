//! The run event model. Every meaningful state transition is published as a
//! [`RunEvent`], giving the system a CQRS-style event stream for subscriptions,
//! auditing, and read-model projection.

use serde::{Deserialize, Serialize};

use agentmesh_types::{RunId, RunStatus, StepKind, TenantId};

/// A domain event emitted during a run's lifecycle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum RunEvent {
    /// A run was accepted and started.
    RunStarted {
        /// The run identifier.
        run: RunId,
        /// Owning tenant.
        tenant: TenantId,
    },
    /// A step was recorded (a tool call or a finish).
    StepRecorded {
        /// The run identifier.
        run: RunId,
        /// Zero-based step ordinal.
        index: u32,
        /// The kind of step.
        kind: StepKind,
    },
    /// A tool invocation completed (successfully or not).
    ToolInvoked {
        /// The run identifier.
        run: RunId,
        /// The tool name.
        tool: String,
        /// Outcome code (`success` / `failure`).
        outcome: String,
    },
    /// The run reached a terminal state.
    RunFinished {
        /// The run identifier.
        run: RunId,
        /// The terminal status.
        status: RunStatus,
    },
}

impl RunEvent {
    /// The run this event belongs to.
    #[must_use]
    pub const fn run(&self) -> RunId {
        match self {
            RunEvent::RunStarted { run, .. }
            | RunEvent::StepRecorded { run, .. }
            | RunEvent::ToolInvoked { run, .. }
            | RunEvent::RunFinished { run, .. } => *run,
        }
    }

    /// Stable discriminator for logging / metrics.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            RunEvent::RunStarted { .. } => "run_started",
            RunEvent::StepRecorded { .. } => "step_recorded",
            RunEvent::ToolInvoked { .. } => "tool_invoked",
            RunEvent::RunFinished { .. } => "run_finished",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_exposes_run_and_kind() {
        let run = RunId::new();
        let e = RunEvent::RunStarted {
            run,
            tenant: TenantId::new("acme").unwrap(),
        };
        assert_eq!(e.run(), run);
        assert_eq!(e.kind(), "run_started");
    }

    #[test]
    fn event_serializes_tagged() {
        let e = RunEvent::ToolInvoked {
            run: RunId::new(),
            tool: "web_search".into(),
            outcome: "success".into(),
        };
        let s = serde_json::to_string(&e).unwrap();
        assert!(s.contains("\"event\":\"tool_invoked\""));
    }
}
