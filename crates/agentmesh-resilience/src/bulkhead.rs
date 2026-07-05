//! A bulkhead: bounds the number of concurrently in-flight operations so a
//! burst of tool executions cannot exhaust the runtime. Backed by a semaphore
//! with RAII permit release.

use std::sync::Arc;

use thiserror::Error;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Error returned when the bulkhead is saturated.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[error("bulkhead is full")]
pub struct BulkheadFull;

/// RAII guard that releases its permit back to the bulkhead when dropped.
#[derive(Debug)]
pub struct BulkheadGuard {
    _permit: OwnedSemaphorePermit,
}

/// A concurrency limiter bounding in-flight work.
#[derive(Clone)]
pub struct Bulkhead {
    sem: Arc<Semaphore>,
    capacity: usize,
}

impl Bulkhead {
    /// Creates a bulkhead permitting `capacity` concurrent operations.
    ///
    /// # Panics
    /// Panics if `capacity` is zero.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "bulkhead capacity must be greater than zero");
        Self {
            sem: Arc::new(Semaphore::new(capacity)),
            capacity,
        }
    }

    /// The configured maximum concurrency.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of permits currently available.
    #[must_use]
    pub fn available(&self) -> usize {
        self.sem.available_permits()
    }

    /// Tries to acquire a permit without waiting.
    ///
    /// # Errors
    /// Returns [`BulkheadFull`] if no permit is currently available.
    pub fn try_acquire(&self) -> Result<BulkheadGuard, BulkheadFull> {
        self.sem
            .clone()
            .try_acquire_owned()
            .map(|permit| BulkheadGuard { _permit: permit })
            .map_err(|_| BulkheadFull)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admits_up_to_capacity_then_rejects() {
        let b = Bulkhead::new(2);
        assert_eq!(b.capacity(), 2);
        let g1 = b.try_acquire().unwrap();
        let _g2 = b.try_acquire().unwrap();
        assert_eq!(b.available(), 0);
        assert!(b.try_acquire().is_err());
        drop(g1);
        assert_eq!(b.available(), 1);
        assert!(b.try_acquire().is_ok());
    }

    #[test]
    #[should_panic(expected = "bulkhead capacity")]
    fn zero_capacity_panics() {
        let _ = Bulkhead::new(0);
    }
}
