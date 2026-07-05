//! Tool specifications, invocations, and outcomes. A tool is an external
//! capability the agent can call (MCP-style): it has a name, a human
//! description, and a JSON-schema describing its arguments.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::ToolName;

/// A declared tool the agent may invoke.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Unique tool name.
    pub name: ToolName,
    /// Human-readable description shown to the planner.
    pub description: String,
    /// JSON-schema describing the tool's arguments.
    pub input_schema: Value,
}

impl ToolSpec {
    /// Builds a tool specification.
    #[must_use]
    pub fn new(name: ToolName, description: impl Into<String>, input_schema: Value) -> Self {
        Self {
            name,
            description: description.into(),
            input_schema,
        }
    }
}

/// A concrete invocation of a tool with JSON arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Tool to invoke.
    pub tool: ToolName,
    /// Arguments payload (validated by the tool at execution time).
    pub arguments: Value,
}

impl ToolCall {
    /// Builds a tool call.
    #[must_use]
    pub fn new(tool: ToolName, arguments: Value) -> Self {
        Self { tool, arguments }
    }
}

/// The result of executing a tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ToolOutcome {
    /// The tool executed successfully and produced output.
    Success {
        /// JSON output returned by the tool.
        output: Value,
    },
    /// The tool failed with an error message.
    Failure {
        /// Human-readable failure reason.
        error: String,
    },
}

impl ToolOutcome {
    /// Convenience constructor for a success.
    #[must_use]
    pub fn success(output: Value) -> Self {
        Self::Success { output }
    }

    /// Convenience constructor for a failure.
    #[must_use]
    pub fn failure(error: impl Into<String>) -> Self {
        Self::Failure {
            error: error.into(),
        }
    }

    /// Whether the outcome represents success.
    #[must_use]
    pub const fn is_success(&self) -> bool {
        matches!(self, ToolOutcome::Success { .. })
    }

    /// Stable code for metrics.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            ToolOutcome::Success { .. } => "success",
            ToolOutcome::Failure { .. } => "failure",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn outcome_roundtrips() {
        let ok = ToolOutcome::success(json!({"answer": 42}));
        assert!(ok.is_success());
        assert_eq!(ok.code(), "success");
        let s = serde_json::to_string(&ok).unwrap();
        let back: ToolOutcome = serde_json::from_str(&s).unwrap();
        assert_eq!(ok, back);
    }

    #[test]
    fn failure_carries_message() {
        let f = ToolOutcome::failure("boom");
        assert!(!f.is_success());
        assert_eq!(f.code(), "failure");
    }

    #[test]
    fn tool_call_holds_arguments() {
        let name = ToolName::new("web_search").unwrap();
        let call = ToolCall::new(name.clone(), json!({"q": "rust"}));
        assert_eq!(call.tool, name);
        assert_eq!(call.arguments["q"], json!("rust"));
    }
}
