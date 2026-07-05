//! Throughput/latency benchmark for the orchestration hot path: a full agent
//! run driven end-to-end over in-memory adapters with the deterministic planner.
//!
//! Complexity: a run is `O(s)` in the number of steps `s` (bounded by
//! `max_steps`), each step doing `O(1)` planner work plus one tool call guarded
//! by rate-limit/breaker/bulkhead admission (all `O(1)`). Memory is `O(s)` for
//! the recorded transcript.

use std::sync::Arc;

use criterion::{criterion_group, criterion_main, Criterion};

use agentmesh_ai::HeuristicPlanner;
use agentmesh_core::{Orchestrator, OrchestratorConfig};
use agentmesh_infra::{
    BroadcastEventBus, CalculatorTool, EchoTool, MemoryRunStore, SearchTool, SystemWallClock,
    ToolRegistry,
};
use agentmesh_resilience::{BreakerConfig, CircuitBreaker, SystemClock};
use agentmesh_types::{AgentId, Goal, TenantId};

fn orchestrator() -> Orchestrator {
    let registry = ToolRegistry::new()
        .with(Arc::new(EchoTool))
        .with(Arc::new(CalculatorTool))
        .with(Arc::new(SearchTool));
    Orchestrator::new(
        Arc::new(MemoryRunStore::new()),
        Arc::new(HeuristicPlanner::new()),
        Arc::new(registry),
        Arc::new(BroadcastEventBus::new(1024)),
        Arc::new(SystemWallClock),
        Arc::new(CircuitBreaker::new(
            BreakerConfig::default(),
            Arc::new(SystemClock),
        )),
        OrchestratorConfig::default(),
    )
}

fn bench_run(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let engine = orchestrator();

    c.bench_function("orchestrator_full_run", |b| {
        b.to_async(&rt).iter(|| {
            let engine = engine.clone();
            async move {
                let record = engine
                    .run(
                        AgentId::new(),
                        TenantId::new("bench").unwrap(),
                        Goal::new("summarize the tools").unwrap(),
                    )
                    .await
                    .unwrap();
                std::hint::black_box(record);
            }
        });
    });
}

criterion_group!(benches, bench_run);
criterion_main!(benches);
