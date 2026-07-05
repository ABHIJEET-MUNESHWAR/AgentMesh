//! An LLM-backed planner (feature `llm`). It asks an OpenAI-compatible chat
//! completions endpoint for the next action as strict JSON, then parses it into
//! a [`PlannedStep`]. On **any** failure — disabled key, network error, bad
//! JSON — it transparently falls back to [`HeuristicPlanner`], so a model
//! outage can never stall a run.

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

use agentmesh_core::{PlanRequest, PlannedStep, Planner, PortError};
use agentmesh_resilience::{retry, with_timeout, RetryPolicy};
use agentmesh_types::{Action, ToolCall, ToolName};

use crate::heuristic::HeuristicPlanner;

/// Configuration for the LLM planner.
#[derive(Debug, Clone)]
pub struct LlmConfig {
    /// Chat completions endpoint.
    pub endpoint: String,
    /// Model identifier.
    pub model: String,
    /// API key. An empty key disables the network path (always falls back).
    pub api_key: String,
    /// Per-request timeout.
    pub timeout: Duration,
    /// Retry policy for transient transport failures.
    pub retry: RetryPolicy,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            endpoint: "https://api.openai.com/v1/chat/completions".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            api_key: String::new(),
            timeout: Duration::from_secs(12),
            retry: RetryPolicy {
                max_attempts: 2,
                ..RetryPolicy::default()
            },
        }
    }
}

/// A planner backed by a chat LLM, with heuristic fallback.
#[derive(Debug, Clone)]
pub struct LlmPlanner {
    config: LlmConfig,
    client: reqwest::Client,
    fallback: HeuristicPlanner,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: ChoiceMessage,
}

#[derive(Deserialize)]
struct ChoiceMessage {
    content: String,
}

impl LlmPlanner {
    /// Builds an LLM planner from config.
    #[must_use]
    pub fn new(config: LlmConfig) -> Self {
        Self {
            config,
            client: reqwest::Client::new(),
            fallback: HeuristicPlanner::new(),
        }
    }

    /// Whether the network path is enabled (an API key is present).
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        !self.config.api_key.is_empty()
    }

    fn build_prompt(request: &PlanRequest) -> String {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"name": t.name.as_str(), "description": t.description}))
            .collect();
        let history: Vec<Value> = request
            .history
            .iter()
            .map(|s| json!({"tool": s.tool, "outcome": s.outcome}))
            .collect();
        format!(
            "You are an agent planner. Goal: {}\nTools: {}\nHistory: {}\n\n\
             Respond with STRICT JSON only, no prose. Either \
             {{\"thought\":\"...\",\"action\":{{\"kind\":\"call_tool\",\"tool\":\"<name>\",\"arguments\":{{...}}}}}} \
             or {{\"thought\":\"...\",\"action\":{{\"kind\":\"finish\",\"answer\":\"...\"}}}}.",
            request.goal,
            serde_json::to_string(&tools).unwrap_or_default(),
            serde_json::to_string(&history).unwrap_or_default(),
        )
    }

    async fn call_model(&self, request: &PlanRequest) -> Result<PlannedStep, PortError> {
        let body = json!({
            "model": self.config.model,
            "messages": [{"role": "user", "content": Self::build_prompt(request)}],
            "temperature": 0.0,
            "response_format": {"type": "json_object"},
        });

        let response = retry(self.config.retry, || {
            let client = self.client.clone();
            let endpoint = self.config.endpoint.clone();
            let key = self.config.api_key.clone();
            let body = body.clone();
            let timeout = self.config.timeout;
            async move {
                let fut = client.post(&endpoint).bearer_auth(&key).json(&body).send();
                match with_timeout(timeout, fut).await {
                    Ok(Ok(resp)) => resp
                        .error_for_status()
                        .map_err(|e| PortError::Unavailable(e.to_string())),
                    Ok(Err(e)) => Err(PortError::Unavailable(e.to_string())),
                    Err(_) => Err(PortError::Timeout),
                }
            }
        })
        .await?;

        let parsed: ChatResponse = response
            .json()
            .await
            .map_err(|e| PortError::Internal(e.to_string()))?;
        let content = parsed
            .choices
            .into_iter()
            .next()
            .map(|c| c.message.content)
            .ok_or_else(|| PortError::Internal("empty completion".to_owned()))?;
        parse_action(&content).ok_or_else(|| PortError::Internal("unparseable action".to_owned()))
    }
}

/// Parses the model's JSON content into a [`PlannedStep`].
fn parse_action(content: &str) -> Option<PlannedStep> {
    let value: Value = serde_json::from_str(content.trim()).ok()?;
    let thought = value.get("thought")?.as_str()?.to_owned();
    let action = value.get("action")?;
    match action.get("kind")?.as_str()? {
        "finish" => {
            let answer = action.get("answer")?.as_str()?.to_owned();
            Some(PlannedStep {
                thought,
                action: Action::Finish { answer },
            })
        }
        "call_tool" => {
            let tool = ToolName::new(action.get("tool")?.as_str()?).ok()?;
            let arguments = action.get("arguments").cloned().unwrap_or(json!({}));
            Some(PlannedStep {
                thought,
                action: Action::CallTool(ToolCall::new(tool, arguments)),
            })
        }
        _ => None,
    }
}

#[async_trait]
impl Planner for LlmPlanner {
    async fn plan(&self, request: &PlanRequest) -> Result<PlannedStep, PortError> {
        if !self.is_enabled() {
            return Ok(HeuristicPlanner::decide(request));
        }
        match self.call_model(request).await {
            Ok(step) => Ok(step),
            Err(err) => {
                warn!(error = %err, "LLM planner failed; falling back to heuristic");
                Ok(self
                    .fallback
                    .plan(request)
                    .await
                    .unwrap_or_else(|_| HeuristicPlanner::decide(request)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_finish_action() {
        let step =
            parse_action(r#"{"thought":"done","action":{"kind":"finish","answer":"42"}}"#).unwrap();
        assert!(step.action.is_finish());
    }

    #[test]
    fn parses_tool_action() {
        let step = parse_action(
            r#"{"thought":"go","action":{"kind":"call_tool","tool":"web_search","arguments":{"q":"x"}}}"#,
        )
        .unwrap();
        match step.action {
            Action::CallTool(c) => assert_eq!(c.tool.as_str(), "web_search"),
            _ => panic!("expected tool call"),
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_action("not json").is_none());
        assert!(parse_action(r#"{"thought":"x"}"#).is_none());
    }

    #[tokio::test]
    async fn disabled_key_uses_heuristic() {
        let planner = LlmPlanner::new(LlmConfig::default());
        assert!(!planner.is_enabled());
        let req = PlanRequest {
            goal: "g".into(),
            tools: vec![],
            history: vec![],
        };
        let step = planner.plan(&req).await.unwrap();
        assert!(step.action.is_finish());
    }
}
