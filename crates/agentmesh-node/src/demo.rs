//! A self-contained demonstration of a full agent run, wired entirely from
//! in-memory adapters. Useful for smoke-testing and as living documentation.

use std::sync::Arc;

use anyhow::Result;
use tracing::info;

use agentmesh_core::{Orchestrator, OrchestratorConfig, RunEventStream};
use agentmesh_infra::{BroadcastEventBus, MemoryRunStore, SystemWallClock};
use agentmesh_resilience::{BreakerConfig, CircuitBreaker, SystemClock};
use agentmesh_types::{AgentId, Goal, TenantId};

use crate::config::DemoArgs;
use crate::startup::{build_planner, default_registry};
use crate::telemetry;

/// Runs a single agent task end-to-end and prints the transcript.
///
/// # Errors
/// Fails if the goal/tenant are invalid or the run cannot be driven.
pub async fn run_demo(args: DemoArgs, log_json: bool) -> Result<()> {
    telemetry::init_tracing(log_json);

    let bus = Arc::new(BroadcastEventBus::new(256));
    let mut events = bus.subscribe();
    let orchestrator = Orchestrator::new(
        Arc::new(MemoryRunStore::new()),
        build_planner(args.planner)?,
        Arc::new(default_registry()),
        bus.clone(),
        Arc::new(SystemWallClock),
        Arc::new(CircuitBreaker::new(
            BreakerConfig::default(),
            Arc::new(SystemClock),
        )),
        OrchestratorConfig::default(),
    );

    let agent = AgentId::new();
    let tenant = TenantId::new(args.tenant)?;
    let goal = Goal::new(args.goal)?;

    info!(%agent, "starting demo run");
    let printer = tokio::spawn(async move {
        use futures::StreamExt;
        while let Some(event) = events.next().await {
            println!("  event: {} run={}", event.kind(), event.run());
        }
    });

    let record = orchestrator.run(agent, tenant, goal).await?;

    // Give the event printer a moment to drain, then stop it.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    printer.abort();

    println!("\n=== Run {} [{}] ===", record.id, record.status.as_str());
    for step in &record.steps {
        println!("  step {}: {:?} — {}", step.index, step.kind, step.thought);
    }
    if let Some(answer) = &record.answer {
        println!("\nAnswer: {answer}");
    }
    if let Some(error) = &record.error {
        println!("\nError: {error}");
    }
    Ok(())
}
