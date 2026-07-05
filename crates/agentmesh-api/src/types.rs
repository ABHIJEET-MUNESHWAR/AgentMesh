//! Anti-corruption GraphQL views over domain types. Domain aggregates are never
//! exposed directly; these `SimpleObject`s decouple the wire schema from the
//! internal model and render JSON payloads as strings.

use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};

use agentmesh_core::RunEvent;
use agentmesh_types::{Action, AgentStep, RunRecord, RunSummary, ToolSpec};

/// A tool the agent can call.
#[derive(SimpleObject)]
pub struct ToolSpecView {
    /// Tool name.
    pub name: String,
    /// Human description.
    pub description: String,
    /// JSON-schema of the arguments, serialized.
    pub input_schema: String,
}

impl From<ToolSpec> for ToolSpecView {
    fn from(t: ToolSpec) -> Self {
        Self {
            name: t.name.to_string(),
            description: t.description,
            input_schema: t.input_schema.to_string(),
        }
    }
}

/// A single step in a run.
#[derive(SimpleObject)]
pub struct StepView {
    /// Zero-based ordinal.
    pub index: u32,
    /// The planner's reasoning.
    pub thought: String,
    /// `tool_call` or `finish`.
    pub kind: String,
    /// Tool name, if this step called a tool.
    pub tool: Option<String>,
    /// Tool arguments (JSON), if a tool call.
    pub arguments: Option<String>,
    /// Final answer, if this step finished the run.
    pub answer: Option<String>,
    /// Observed outcome status (`success`/`failure`), if a tool call.
    pub outcome: Option<String>,
    /// Observed output (JSON) or failure message.
    pub observation: Option<String>,
    /// When the step was recorded.
    pub recorded_at: DateTime<Utc>,
}

impl From<AgentStep> for StepView {
    fn from(s: AgentStep) -> Self {
        let (tool, arguments, answer) = match &s.action {
            Action::CallTool(c) => (
                Some(c.tool.to_string()),
                Some(c.arguments.to_string()),
                None,
            ),
            Action::Finish { answer } => (None, None, Some(answer.clone())),
        };
        let (outcome, observation) = match &s.observation {
            Some(agentmesh_types::ToolOutcome::Success { output }) => {
                (Some("success".to_owned()), Some(output.to_string()))
            }
            Some(agentmesh_types::ToolOutcome::Failure { error }) => {
                (Some("failure".to_owned()), Some(error.clone()))
            }
            None => (None, None),
        };
        Self {
            index: s.index,
            thought: s.thought,
            kind: match s.kind {
                agentmesh_types::StepKind::ToolCall => "tool_call".to_owned(),
                agentmesh_types::StepKind::Finish => "finish".to_owned(),
            },
            tool,
            arguments,
            answer,
            outcome,
            observation,
            recorded_at: s.recorded_at,
        }
    }
}

/// A full run aggregate.
#[derive(SimpleObject)]
pub struct RunView {
    /// Run id.
    pub id: String,
    /// Agent id.
    pub agent: String,
    /// Tenant.
    pub tenant: String,
    /// Goal text.
    pub goal: String,
    /// Lifecycle status.
    pub status: String,
    /// Number of steps.
    pub step_count: u32,
    /// Final answer, once completed.
    pub answer: Option<String>,
    /// Failure reason, once failed.
    pub error: Option<String>,
    /// Ordered steps.
    pub steps: Vec<StepView>,
    /// Created timestamp.
    pub created_at: DateTime<Utc>,
    /// Updated timestamp.
    pub updated_at: DateTime<Utc>,
}

impl From<RunRecord> for RunView {
    fn from(r: RunRecord) -> Self {
        Self {
            id: r.id.to_string(),
            agent: r.agent.to_string(),
            tenant: r.tenant.to_string(),
            goal: r.goal.as_str().to_owned(),
            status: r.status.as_str().to_owned(),
            step_count: r.steps.len() as u32,
            answer: r.answer,
            error: r.error,
            steps: r.steps.into_iter().map(StepView::from).collect(),
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// A run summary for list views.
#[derive(SimpleObject)]
pub struct RunSummaryView {
    /// Run id.
    pub id: String,
    /// Tenant.
    pub tenant: String,
    /// Status.
    pub status: String,
    /// Step count.
    pub step_count: u32,
    /// Created timestamp.
    pub created_at: DateTime<Utc>,
    /// Updated timestamp.
    pub updated_at: DateTime<Utc>,
}

impl From<RunSummary> for RunSummaryView {
    fn from(s: RunSummary) -> Self {
        Self {
            id: s.id.to_string(),
            tenant: s.tenant.to_string(),
            status: s.status.as_str().to_owned(),
            step_count: s.step_count,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

/// A run event delivered over the subscription.
#[derive(SimpleObject)]
pub struct RunEventView {
    /// Event discriminator.
    pub kind: String,
    /// Run id the event belongs to.
    pub run: String,
    /// Optional tool name (for `tool_invoked`).
    pub tool: Option<String>,
    /// Optional outcome / status detail.
    pub detail: Option<String>,
}

impl From<RunEvent> for RunEventView {
    fn from(e: RunEvent) -> Self {
        let run = e.run().to_string();
        match e {
            RunEvent::RunStarted { .. } => Self {
                kind: "run_started".into(),
                run,
                tool: None,
                detail: None,
            },
            RunEvent::StepRecorded { index, kind, .. } => Self {
                kind: "step_recorded".into(),
                run,
                tool: None,
                detail: Some(format!("{}:{index}", step_kind_str(kind))),
            },
            RunEvent::ToolInvoked { tool, outcome, .. } => Self {
                kind: "tool_invoked".into(),
                run,
                tool: Some(tool),
                detail: Some(outcome),
            },
            RunEvent::RunFinished { status, .. } => Self {
                kind: "run_finished".into(),
                run,
                tool: None,
                detail: Some(status.as_str().to_owned()),
            },
        }
    }
}

fn step_kind_str(kind: agentmesh_types::StepKind) -> &'static str {
    match kind {
        agentmesh_types::StepKind::ToolCall => "tool_call",
        agentmesh_types::StepKind::Finish => "finish",
    }
}
