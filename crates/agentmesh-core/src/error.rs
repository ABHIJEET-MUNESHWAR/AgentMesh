//! Error taxonomy for the orchestration core.

use thiserror::Error;

use agentmesh_types::InvalidInput;

/// A failure at an outbound port (planner, tool executor, store, bus). These
/// are infrastructure faults classified by whether a retry might help.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PortError {
    /// The dependency is temporarily unavailable (retryable).
    #[error("dependency unavailable: {0}")]
    Unavailable(String),
    /// The dependency timed out (retryable).
    #[error("dependency timed out")]
    Timeout,
    /// A non-retryable internal fault.
    #[error("internal error: {0}")]
    Internal(String),
}

impl PortError {
    /// Whether retrying the operation might succeed.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(self, PortError::Unavailable(_) | PortError::Timeout)
    }

    /// Stable code for metrics / logging.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            PortError::Unavailable(_) => "unavailable",
            PortError::Timeout => "timeout",
            PortError::Internal(_) => "internal",
        }
    }
}

/// A failure surfaced from the orchestration engine to its caller.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// A domain value failed validation.
    #[error(transparent)]
    Invalid(#[from] InvalidInput),
    /// An outbound port failed.
    #[error(transparent)]
    Port(#[from] PortError),
    /// The requested run does not exist.
    #[error("run not found")]
    RunNotFound,
    /// The planner asked to call a tool that is not registered.
    #[error("tool '{0}' is not registered")]
    ToolNotFound(String),
    /// A tool call was rejected by the rate limiter (backpressure).
    #[error("tool rate limit exceeded")]
    RateLimited,
    /// A tool call was rejected because the circuit breaker is open.
    #[error("tool circuit breaker is open")]
    BreakerOpen,
    /// A tool call was rejected because the bulkhead is saturated.
    #[error("tool concurrency limit reached")]
    Overloaded,
}

impl CoreError {
    /// Stable code for metrics / logging / API surfaces.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            CoreError::Invalid(_) => "invalid",
            CoreError::Port(_) => "port",
            CoreError::RunNotFound => "run_not_found",
            CoreError::ToolNotFound(_) => "tool_not_found",
            CoreError::RateLimited => "rate_limited",
            CoreError::BreakerOpen => "breaker_open",
            CoreError::Overloaded => "overloaded",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_error_retryability() {
        assert!(PortError::Timeout.is_retryable());
        assert!(PortError::Unavailable("x".into()).is_retryable());
        assert!(!PortError::Internal("x".into()).is_retryable());
    }

    #[test]
    fn core_error_codes_are_stable() {
        assert_eq!(CoreError::RateLimited.code(), "rate_limited");
        assert_eq!(CoreError::BreakerOpen.code(), "breaker_open");
        assert_eq!(CoreError::Overloaded.code(), "overloaded");
        assert_eq!(CoreError::ToolNotFound("t".into()).code(), "tool_not_found");
    }
}
