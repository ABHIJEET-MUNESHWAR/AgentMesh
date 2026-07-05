//! Pure domain types for AgentMesh: identifiers, tool specifications, agent
//! actions, and run records. No I/O, no framework dependencies — invariants are
//! pushed to compile time via newtypes and enums so an invalid state cannot be
//! represented.

#![forbid(unsafe_code)]

pub mod error;
pub mod ids;
pub mod run;
pub mod tool;

pub use error::InvalidInput;
pub use ids::{AgentId, RunId, StepId, TenantId, ToolName};
pub use run::{Action, AgentStep, Goal, RunRecord, RunStatus, RunSummary, StepKind};
pub use tool::{ToolCall, ToolOutcome, ToolSpec};
