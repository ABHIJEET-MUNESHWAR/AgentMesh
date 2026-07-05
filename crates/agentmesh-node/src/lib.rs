//! Composition root for AgentMesh: CLI parsing, telemetry, dependency wiring,
//! the HTTP/GraphQL server, and a self-contained demo. Exposed as a library so
//! the binary and integration tests share the same wiring.

#![forbid(unsafe_code)]

pub mod config;
pub mod demo;
pub mod startup;
pub mod telemetry;

use anyhow::Result;

use crate::config::{Cli, Command};

/// Dispatches a parsed CLI to the matching command.
///
/// # Errors
/// Propagates any startup, server, or demo failure.
pub async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Serve(args) => startup::serve(args, cli.log_json).await,
        Command::Demo(args) => demo::run_demo(args, cli.log_json).await,
    }
}
