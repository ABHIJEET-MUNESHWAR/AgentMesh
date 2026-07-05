//! Run and step records — the event-sourced state of an agent execution.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::InvalidInput;
use crate::ids::{AgentId, RunId, StepId, TenantId};
use crate::tool::{ToolCall, ToolOutcome};

/// Maximum length of a run goal.
pub const MAX_GOAL_LEN: usize = 8_192;

/// A validated, non-empty natural-language goal for a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Goal(String);

impl Goal {
    /// Creates a goal, rejecting empty or over-long text.
    ///
    /// # Errors
    /// Returns [`InvalidInput`] if empty or longer than [`MAX_GOAL_LEN`].
    pub fn new(raw: impl Into<String>) -> Result<Self, InvalidInput> {
        let raw = raw.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(InvalidInput::Empty { field: "goal" });
        }
        if raw.len() > MAX_GOAL_LEN {
            return Err(InvalidInput::TooLong {
                field: "goal",
                max: MAX_GOAL_LEN,
            });
        }
        Ok(Self(raw))
    }

    /// Borrows the goal text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Goal {
    type Error = InvalidInput;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Goal> for String {
    fn from(value: Goal) -> Self {
        value.0
    }
}

/// The lifecycle state of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Accepted, not yet started.
    Pending,
    /// Actively executing the agent loop.
    Running,
    /// Finished successfully with a final answer.
    Completed,
    /// Terminated with an error.
    Failed,
    /// Cancelled by a caller.
    Cancelled,
}

impl RunStatus {
    /// Whether the run has reached a terminal state.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled
        )
    }

    /// Stable lower-case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            RunStatus::Pending => "pending",
            RunStatus::Running => "running",
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }
}

/// The action a planner decides on for the current step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Invoke a tool and observe the result.
    CallTool(ToolCall),
    /// Finish the run with a final answer.
    Finish {
        /// The final natural-language answer.
        answer: String,
    },
}

impl Action {
    /// Whether this action terminates the loop.
    #[must_use]
    pub const fn is_finish(&self) -> bool {
        matches!(self, Action::Finish { .. })
    }
}

/// A discriminator describing what a step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// A tool was invoked.
    ToolCall,
    /// The agent produced its final answer.
    Finish,
}

/// A single recorded step in an agent run: the planner's reasoning, the action
/// taken, and (for tool calls) the observed outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStep {
    /// Step identifier.
    pub id: StepId,
    /// Zero-based ordinal within the run.
    pub index: u32,
    /// The planner's private reasoning for this step.
    pub thought: String,
    /// What kind of step this is.
    pub kind: StepKind,
    /// The action chosen by the planner.
    pub action: Action,
    /// The observed tool outcome, if the action was a tool call.
    pub observation: Option<ToolOutcome>,
    /// When the step was recorded.
    pub recorded_at: DateTime<Utc>,
}

/// The full event-sourced record of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    /// Run identifier.
    pub id: RunId,
    /// The agent configuration used.
    pub agent: AgentId,
    /// Owning tenant.
    pub tenant: TenantId,
    /// The goal being pursued.
    pub goal: Goal,
    /// Current lifecycle state.
    pub status: RunStatus,
    /// Ordered steps taken so far.
    pub steps: Vec<AgentStep>,
    /// Final answer once completed.
    pub answer: Option<String>,
    /// Failure reason once failed.
    pub error: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last-update timestamp.
    pub updated_at: DateTime<Utc>,
}

impl RunRecord {
    /// Number of tool calls executed so far.
    #[must_use]
    pub fn tool_calls(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s.kind, StepKind::ToolCall))
            .count()
    }

    /// Projects a lightweight summary from the full record.
    #[must_use]
    pub fn summary(&self) -> RunSummary {
        RunSummary {
            id: self.id,
            tenant: self.tenant.clone(),
            status: self.status,
            step_count: self.steps.len() as u32,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// A read-model projection of a run for list views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    /// Run identifier.
    pub id: RunId,
    /// Owning tenant.
    pub tenant: TenantId,
    /// Current lifecycle state.
    pub status: RunStatus,
    /// Number of steps taken.
    pub step_count: u32,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last-update timestamp.
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::ToolName;
    use serde_json::json;

    #[test]
    fn goal_rejects_blank() {
        assert_eq!(Goal::new("   ").unwrap_err().code(), "empty");
        assert_eq!(Goal::new("do the thing").unwrap().as_str(), "do the thing");
    }

    #[test]
    fn status_terminality() {
        assert!(!RunStatus::Pending.is_terminal());
        assert!(!RunStatus::Running.is_terminal());
        assert!(RunStatus::Completed.is_terminal());
        assert!(RunStatus::Failed.is_terminal());
        assert!(RunStatus::Cancelled.is_terminal());
    }

    #[test]
    fn action_finish_flag() {
        let f = Action::Finish {
            answer: "done".into(),
        };
        assert!(f.is_finish());
        let c = Action::CallTool(ToolCall::new(
            ToolName::new("web_search").unwrap(),
            json!({}),
        ));
        assert!(!c.is_finish());
    }

    #[test]
    fn record_counts_tool_calls_and_summarizes() {
        let now = Utc::now();
        let step = AgentStep {
            id: StepId::new(),
            index: 0,
            thought: "search".into(),
            kind: StepKind::ToolCall,
            action: Action::CallTool(ToolCall::new(
                ToolName::new("web_search").unwrap(),
                json!({"q": "x"}),
            )),
            observation: Some(ToolOutcome::success(json!({"hits": 1}))),
            recorded_at: now,
        };
        let record = RunRecord {
            id: RunId::new(),
            agent: AgentId::new(),
            tenant: TenantId::new("acme").unwrap(),
            goal: Goal::new("find x").unwrap(),
            status: RunStatus::Running,
            steps: vec![step],
            answer: None,
            error: None,
            created_at: now,
            updated_at: now,
        };
        assert_eq!(record.tool_calls(), 1);
        assert_eq!(record.summary().step_count, 1);
    }
}
