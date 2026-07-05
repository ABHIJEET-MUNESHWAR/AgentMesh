//! Planner implementations for AgentMesh. The [`HeuristicPlanner`] is always
//! available, deterministic, and network-free. The optional [`LlmPlanner`]
//! (feature `llm`) calls an OpenAI-compatible chat endpoint and **degrades to
//! the heuristic planner on any failure**, so the network is never on the
//! critical path.

#![forbid(unsafe_code)]

mod heuristic;
#[cfg(feature = "llm")]
mod llm;

pub use heuristic::HeuristicPlanner;
#[cfg(feature = "llm")]
pub use llm::{LlmConfig, LlmPlanner};

/// Selects which planner a deployment uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlannerMode {
    /// Deterministic, network-free planner.
    Heuristic,
    /// LLM-backed planner (falls back to heuristic on failure).
    Llm,
}

impl PlannerMode {
    /// Stable lower-case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            PlannerMode::Heuristic => "heuristic",
            PlannerMode::Llm => "llm",
        }
    }
}
