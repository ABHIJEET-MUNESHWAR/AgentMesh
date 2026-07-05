//! Reusable resilience primitives for AgentMesh: a testable clock, timeouts,
//! retry with capped exponential backoff, a three-state circuit breaker, a
//! token-bucket rate limiter, and a bulkhead (concurrency limiter) for bounding
//! in-flight tool executions.

#![forbid(unsafe_code)]

pub mod breaker;
pub mod bulkhead;
pub mod clock;
pub mod rate_limit;
pub mod retry;

pub use breaker::{BreakerConfig, CircuitBreaker, CircuitOpen, CircuitState};
pub use bulkhead::{Bulkhead, BulkheadFull, BulkheadGuard};
pub use clock::{Clock, ManualClock, SystemClock};
pub use rate_limit::{RateLimited, RateLimiter};
pub use retry::{retry, with_timeout, Elapsed, RetryPolicy};
