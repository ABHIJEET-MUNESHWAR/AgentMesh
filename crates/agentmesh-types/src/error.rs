//! Validation errors for constructing domain types.

use thiserror::Error;

/// Reasons a value was rejected at a domain boundary.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum InvalidInput {
    /// A required string field was empty.
    #[error("{field} must not be empty")]
    Empty {
        /// The offending field name.
        field: &'static str,
    },
    /// A string field exceeded its maximum length.
    #[error("{field} must be at most {max} characters")]
    TooLong {
        /// The offending field name.
        field: &'static str,
        /// The maximum permitted length.
        max: usize,
    },
    /// A tool name contained characters outside `[a-z0-9_.-]`.
    #[error("tool name '{0}' is not a valid identifier")]
    InvalidToolName(String),
    /// An identifier could not be parsed as a UUID.
    #[error("invalid identifier: {0}")]
    InvalidId(String),
}

impl InvalidInput {
    /// Stable, machine-readable code for logging / metrics / API surfaces.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            InvalidInput::Empty { .. } => "empty",
            InvalidInput::TooLong { .. } => "too_long",
            InvalidInput::InvalidToolName(_) => "invalid_tool_name",
            InvalidInput::InvalidId(_) => "invalid_id",
        }
    }
}
