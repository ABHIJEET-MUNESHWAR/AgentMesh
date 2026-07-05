//! A tool registry: the [`ToolExecutor`] adapter. It holds a set of [`Tool`]
//! implementations keyed by name and dispatches calls to them, returning
//! business failures as [`ToolOutcome::Failure`] and transport faults as
//! [`PortError`].

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use agentmesh_core::{PortError, ToolExecutor};
use agentmesh_types::{ToolCall, ToolName, ToolOutcome, ToolSpec};

/// A single executable capability the agent can invoke.
#[async_trait]
pub trait Tool: Send + Sync {
    /// The tool's declared specification.
    fn spec(&self) -> ToolSpec;

    /// Executes the tool with the given arguments.
    ///
    /// # Errors
    /// Returns [`PortError`] only for transport/infrastructure faults; invalid
    /// arguments or business errors should be returned as
    /// [`ToolOutcome::Failure`].
    async fn call(&self, arguments: &Value) -> Result<ToolOutcome, PortError>;
}

/// A registry dispatching calls to registered tools.
#[derive(Default, Clone)]
pub struct ToolRegistry {
    tools: HashMap<ToolName, Arc<dyn Tool>>,
    order: Vec<ToolName>,
}

impl ToolRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a tool, preserving insertion order. A later registration with
    /// the same name replaces the earlier one.
    #[must_use]
    pub fn with(mut self, tool: Arc<dyn Tool>) -> Self {
        let name = tool.spec().name;
        if !self.tools.contains_key(&name) {
            self.order.push(name.clone());
        }
        self.tools.insert(name, tool);
        self
    }

    /// Number of registered tools.
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether the registry is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

#[async_trait]
impl ToolExecutor for ToolRegistry {
    fn specs(&self) -> Vec<ToolSpec> {
        self.order
            .iter()
            .filter_map(|n| self.tools.get(n))
            .map(|t| t.spec())
            .collect()
    }

    fn contains(&self, name: &ToolName) -> bool {
        self.tools.contains_key(name)
    }

    async fn execute(&self, call: &ToolCall) -> Result<ToolOutcome, PortError> {
        match self.tools.get(&call.tool) {
            Some(tool) => tool.call(&call.arguments).await,
            None => Ok(ToolOutcome::failure(format!(
                "tool '{}' is not registered",
                call.tool
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{CalculatorTool, EchoTool};
    use serde_json::json;

    #[tokio::test]
    async fn dispatches_to_registered_tool() {
        let reg = ToolRegistry::new()
            .with(Arc::new(EchoTool))
            .with(Arc::new(CalculatorTool));
        assert_eq!(reg.len(), 2);
        assert_eq!(reg.specs().len(), 2);
        let call = ToolCall::new(ToolName::new("echo").unwrap(), json!({"x": 1}));
        let out = reg.execute(&call).await.unwrap();
        assert!(out.is_success());
    }

    #[tokio::test]
    async fn unknown_tool_returns_failure_outcome() {
        let reg = ToolRegistry::new().with(Arc::new(EchoTool));
        let call = ToolCall::new(ToolName::new("ghost").unwrap(), json!({}));
        let out = reg.execute(&call).await.unwrap();
        assert!(!out.is_success());
    }
}
