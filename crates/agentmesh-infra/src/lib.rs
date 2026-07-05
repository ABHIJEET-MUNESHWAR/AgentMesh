//! Infrastructure adapters for AgentMesh: a wall clock, an in-memory run store,
//! an optional partitioned Postgres store, a broadcast event bus, and a tool
//! registry with built-in sandboxed tools. These are the driven side of the
//! hexagon — they implement the ports declared in `agentmesh-core`.

#![forbid(unsafe_code)]

pub mod bus;
pub mod clock;
#[cfg(feature = "postgres")]
pub mod pg;
pub mod registry;
pub mod store;
pub mod tools;

pub use bus::BroadcastEventBus;
pub use clock::SystemWallClock;
#[cfg(feature = "postgres")]
pub use pg::PgRunStore;
pub use registry::{Tool, ToolRegistry};
pub use store::MemoryRunStore;
pub use tools::{CalculatorTool, EchoTool, SearchTool};
