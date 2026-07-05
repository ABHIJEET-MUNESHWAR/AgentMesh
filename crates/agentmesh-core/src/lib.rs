//! The orchestration domain: ports (hexagonal boundaries), the run event model,
//! configuration, errors, and the [`Orchestrator`] engine that drives the
//! event-sourced agent loop (plan -> act -> observe) with resilience on every
//! model and tool boundary.

#![forbid(unsafe_code)]

pub mod config;
pub mod engine;
pub mod error;
pub mod event;
pub mod ports;

pub use config::OrchestratorConfig;
pub use engine::Orchestrator;
pub use error::{CoreError, PortError};
pub use event::RunEvent;
pub use ports::{
    EventSink, ObservedStep, PlanRequest, PlannedStep, Planner, RunEventStream, RunStore,
    ToolExecutor, WallClock,
};
