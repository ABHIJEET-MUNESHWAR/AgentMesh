//! System wall clock adapter.

use chrono::{DateTime, Utc};

use agentmesh_core::WallClock;

/// A wall clock backed by the operating system.
#[derive(Debug, Clone, Default)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_monotonic_enough() {
        let clock = SystemWallClock;
        let a = clock.now();
        let b = clock.now();
        assert!(b >= a);
    }
}
