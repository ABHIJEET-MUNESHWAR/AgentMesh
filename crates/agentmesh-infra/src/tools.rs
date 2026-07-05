//! Built-in sandboxed tools. They are deterministic and network-free so the
//! whole system runs end-to-end in tests and demos. Real deployments register
//! additional tools (HTTP, database, MCP bridges) implementing [`Tool`].

use async_trait::async_trait;
use serde_json::{json, Value};

use agentmesh_core::PortError;
use agentmesh_types::{ToolName, ToolOutcome, ToolSpec};

use crate::registry::Tool;

/// Echoes its arguments back as output. Useful for wiring and tests.
#[derive(Debug, Clone, Default)]
pub struct EchoTool;

#[async_trait]
impl Tool for EchoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            ToolName::new("echo").expect("static name"),
            "Echoes the provided arguments back to the caller.",
            json!({"type": "object", "additionalProperties": true}),
        )
    }

    async fn call(&self, arguments: &Value) -> Result<ToolOutcome, PortError> {
        Ok(ToolOutcome::success(arguments.clone()))
    }
}

/// A safe arithmetic calculator. Bad input is a *business* failure, not a fault.
#[derive(Debug, Clone, Default)]
pub struct CalculatorTool;

#[async_trait]
impl Tool for CalculatorTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            ToolName::new("calculator").expect("static name"),
            "Evaluates a binary arithmetic operation over two numbers.",
            json!({
                "type": "object",
                "properties": {
                    "a": {"type": "number"},
                    "b": {"type": "number"},
                    "op": {"type": "string", "enum": ["add", "sub", "mul", "div"]}
                },
                "required": ["a", "b", "op"]
            }),
        )
    }

    async fn call(&self, arguments: &Value) -> Result<ToolOutcome, PortError> {
        let a = match arguments.get("a").and_then(Value::as_f64) {
            Some(v) => v,
            None => return Ok(ToolOutcome::failure("missing numeric field 'a'")),
        };
        let b = match arguments.get("b").and_then(Value::as_f64) {
            Some(v) => v,
            None => return Ok(ToolOutcome::failure("missing numeric field 'b'")),
        };
        let op = arguments.get("op").and_then(Value::as_str).unwrap_or("add");
        let result = match op {
            "add" => a + b,
            "sub" => a - b,
            "mul" => a * b,
            "div" => {
                if b == 0.0 {
                    return Ok(ToolOutcome::failure("division by zero"));
                }
                a / b
            }
            other => return Ok(ToolOutcome::failure(format!("unknown op '{other}'"))),
        };
        Ok(ToolOutcome::success(json!({ "result": result })))
    }
}

/// A deterministic stand-in for a web search tool. Returns canned hits derived
/// from the query so runs are reproducible without a network dependency.
#[derive(Debug, Clone, Default)]
pub struct SearchTool;

#[async_trait]
impl Tool for SearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            ToolName::new("web_search").expect("static name"),
            "Searches a knowledge source and returns ranked results.",
            json!({
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"]
            }),
        )
    }

    async fn call(&self, arguments: &Value) -> Result<ToolOutcome, PortError> {
        let query = match arguments.get("query").and_then(Value::as_str) {
            Some(q) if !q.trim().is_empty() => q,
            _ => return Ok(ToolOutcome::failure("missing non-empty 'query'")),
        };
        let hits: Vec<Value> = (1..=3)
            .map(|i| json!({"rank": i, "title": format!("Result {i} for '{query}'")}))
            .collect();
        Ok(ToolOutcome::success(json!({ "hits": hits })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn echo_returns_input() {
        let out = EchoTool.call(&json!({"k": "v"})).await.unwrap();
        assert!(out.is_success());
    }

    #[tokio::test]
    async fn calculator_handles_ops_and_errors() {
        let add = CalculatorTool
            .call(&json!({"a": 2, "b": 3, "op": "add"}))
            .await
            .unwrap();
        assert_eq!(add, ToolOutcome::success(json!({"result": 5.0})));
        let div0 = CalculatorTool
            .call(&json!({"a": 1, "b": 0, "op": "div"}))
            .await
            .unwrap();
        assert!(!div0.is_success());
        let bad = CalculatorTool.call(&json!({"b": 3})).await.unwrap();
        assert!(!bad.is_success());
    }

    #[tokio::test]
    async fn search_requires_query() {
        let ok = SearchTool.call(&json!({"query": "rust"})).await.unwrap();
        assert!(ok.is_success());
        let bad = SearchTool.call(&json!({})).await.unwrap();
        assert!(!bad.is_success());
    }
}
