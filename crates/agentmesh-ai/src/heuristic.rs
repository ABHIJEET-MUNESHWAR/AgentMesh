//! A deterministic, network-free planner. It calls each available tool once
//! (in declared order) and then finishes, summarizing the observations. This
//! makes the whole system runnable and testable without any model provider.

use async_trait::async_trait;

use agentmesh_core::{PlanRequest, PlannedStep, Planner, PortError};
use agentmesh_types::{Action, ToolCall};
use serde_json::json;

/// A rule-based planner used as the default and as the LLM fallback.
#[derive(Debug, Clone, Default)]
pub struct HeuristicPlanner;

impl HeuristicPlanner {
    /// Creates a heuristic planner.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Pure decision function, exposed for reuse by the LLM fallback path.
    #[must_use]
    pub fn decide(request: &PlanRequest) -> PlannedStep {
        let calls_made = request.history.len();
        // Call each tool at most once, in order.
        if calls_made < request.tools.len() {
            let spec = &request.tools[calls_made];
            return PlannedStep {
                thought: format!("Gathering information via '{}'.", spec.name),
                action: Action::CallTool(ToolCall::new(
                    spec.name.clone(),
                    json!({ "query": request.goal }),
                )),
            };
        }

        let successes = request
            .history
            .iter()
            .filter(|s| s.outcome.is_success())
            .count();
        let answer = if successes > 0 {
            format!(
                "Completed '{}' using {} tool result(s).",
                request.goal, successes
            )
        } else {
            format!(
                "Unable to gather reliable data for '{}'; returning best effort.",
                request.goal
            )
        };
        PlannedStep {
            thought: "Sufficient information collected; finishing.".to_owned(),
            action: Action::Finish { answer },
        }
    }
}

#[async_trait]
impl Planner for HeuristicPlanner {
    async fn plan(&self, request: &PlanRequest) -> Result<PlannedStep, PortError> {
        Ok(Self::decide(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmesh_core::ObservedStep;
    use agentmesh_types::{ToolName, ToolOutcome, ToolSpec};

    fn spec(name: &str) -> ToolSpec {
        ToolSpec::new(ToolName::new(name).unwrap(), "desc", json!({}))
    }

    #[tokio::test]
    async fn calls_first_tool_when_no_history() {
        let req = PlanRequest {
            goal: "find x".into(),
            tools: vec![spec("web_search")],
            history: vec![],
        };
        let planner = HeuristicPlanner::new();
        let step = planner.plan(&req).await.unwrap();
        match step.action {
            Action::CallTool(c) => assert_eq!(c.tool.as_str(), "web_search"),
            other => panic!("expected tool call, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn finishes_after_all_tools_called() {
        let req = PlanRequest {
            goal: "find x".into(),
            tools: vec![spec("web_search")],
            history: vec![ObservedStep {
                tool: "web_search".into(),
                outcome: ToolOutcome::success(json!({"hit": 1})),
            }],
        };
        let step = HeuristicPlanner::decide(&req);
        assert!(step.action.is_finish());
        if let Action::Finish { answer } = step.action {
            assert!(answer.contains("1 tool result"));
        }
    }

    #[tokio::test]
    async fn finishes_best_effort_when_no_success() {
        let req = PlanRequest {
            goal: "find x".into(),
            tools: vec![],
            history: vec![],
        };
        let step = HeuristicPlanner::decide(&req);
        if let Action::Finish { answer } = step.action {
            assert!(answer.contains("best effort"));
        } else {
            panic!("expected finish");
        }
    }
}
