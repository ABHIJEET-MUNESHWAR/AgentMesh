# AgentMesh

> An LLM **agent-orchestration & tool-execution backend** in Rust — a durable,
> event-sourced *plan → call tool → observe → repeat* run loop with a typed
> tool registry, resilience on every model/tool boundary, a generative-AI
> planner with graceful fallback, partitioned Postgres persistence, and an
> authenticated GraphQL API.

[![CI](https://github.com/ABHIJEET-MUNESHWAR/AgentMesh/actions/workflows/ci.yml/badge.svg)](https://github.com/ABHIJEET-MUNESHWAR/AgentMesh/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](#license)
[![unsafe: forbidden](https://img.shields.io/badge/unsafe-forbidden-success.svg)](#)
[![tests: 66 passing](https://img.shields.io/badge/tests-66%20passing-brightgreen.svg)](#test-results)

---

## Table of Contents

- [Why AgentMesh](#why-agentmesh)
- [Architecture](#architecture)
- [The Run Loop](#the-run-loop)
- [Crate Layout](#crate-layout)
- [Resilience Model](#resilience-model)
- [GraphQL API](#graphql-api)
- [Authentication](#authentication)
- [Quick Start](#quick-start)
- [Configuration](#configuration)
- [Observability](#observability)
- [Persistence & Scaling](#persistence--scaling)
- [Complexity & Performance](#complexity--performance)
- [Test Results](#test-results)
- [Project Layout](#project-layout)
- [License](#license)

---

## Why AgentMesh

Running an LLM agent in production is a *distributed-systems* problem, not a
prompt problem. A tool call can hang, a model endpoint can rate-limit you, a
planner can loop forever, and every run must be durable and auditable across
tenants. AgentMesh treats the agent loop as a **CQRS / event-sourced state
machine** guarded by the full resilience stack (timeout, retry, circuit
breaker, rate limit, bulkhead) and exposes it behind a typed GraphQL API.

Key properties:

- **Correctness pushed to compile time** — validated newtypes (`TenantId`,
  `ToolName`, `Goal`) make illegal states unrepresentable.
- **Never stalls** — the LLM planner degrades to a deterministic planner on any
  failure; infra tool faults become *observations* the agent adapts to.
- **Bounded** — every run is capped by `max_steps`; every tool call passes
  admission control (rate limit → breaker → bulkhead) before executing.
- **Observable** — structured `tracing` spans + Prometheus metrics on every run
  and tool call.

---

## Architecture

Hexagonal (ports & adapters): the domain core depends only on **traits**;
databases, buses, planners, and the web layer are pluggable adapters.

```mermaid
flowchart TD
    Client[GraphQL Client] -->|HTTP / WS| API[agentmesh-api schema]
    API --> Engine[Orchestrator core engine]

    subgraph Ports [Ports - traits in core]
        Planner[Planner]
        Executor[ToolExecutor]
        Store[RunStore]
        Sink[EventSink]
        Stream[RunEventStream]
    end

    Engine --> Planner
    Engine --> Executor
    Engine --> Store
    Engine --> Sink
    Stream --> API

    subgraph Adapters [Adapters - infra and ai]
        Heuristic[HeuristicPlanner]
        Llm[LlmPlanner]
        Registry[ToolRegistry]
        Memory[MemoryRunStore]
        Postgres[PgRunStore partitioned]
        Bus[BroadcastEventBus]
    end

    Planner -.-> Heuristic
    Planner -.-> Llm
    Executor -.-> Registry
    Store -.-> Memory
    Store -.-> Postgres
    Sink -.-> Bus
    Stream -.-> Bus

    Engine --> Resilience[timeout retry breaker rate-limit bulkhead]
```

Dependencies point **inward**: `api` and `node` know the core; the core knows
nothing of axum, sqlx, or reqwest.

---

## The Run Loop

`startRun` drives a bounded agent loop. Planner faults are retried with a
timeout; tool faults that survive retries are recorded as failure observations
so the agent can adapt rather than crash.

```mermaid
flowchart TD
    Start([startRun]) --> Create[Create RunRecord - Pending]
    Create --> Emit0[Emit RunStarted]
    Emit0 --> Plan{Plan next step}
    Plan -->|timeout or error| Retry[Retry with backoff]
    Retry -->|exhausted| Fail[Finalize Failed]
    Plan -->|Finish| Done[Finalize Completed]
    Plan -->|CallTool| Admit{Admission - rate breaker bulkhead}
    Admit -->|rejected| Backpressure[Finalize Failed - Overloaded]
    Admit -->|admitted| Exec[Execute tool with timeout and retry]
    Exec -->|success| Observe[Record observation]
    Exec -->|infra fault| ObserveFail[Record failure observation]
    Observe --> Guard{Step count under max}
    ObserveFail --> Guard
    Guard -->|yes| Plan
    Guard -->|no| Done
    Done --> End([Return RunView])
    Fail --> End
    Backpressure --> End
```

---

## Crate Layout

A layered Cargo workspace — each crate is a bounded responsibility.

| Crate | Responsibility | Depends on |
|---|---|---|
| `agentmesh-types` | Domain newtypes, run/tool aggregates, validation | — |
| `agentmesh-resilience` | Clock, retry, timeout, circuit breaker, rate limit, bulkhead | — |
| `agentmesh-core` | Ports (traits), `Orchestrator` engine, CQRS events, config | types, resilience |
| `agentmesh-ai` | `HeuristicPlanner`, `LlmPlanner` (OpenAI-compatible, fallback) | types, core, resilience |
| `agentmesh-infra` | Memory + partitioned-Postgres stores, broadcast bus, tool registry & built-in tools | types, core |
| `agentmesh-api` | `async-graphql` schema, JWT auth, DTO views | types, core |
| `agentmesh-node` | Composition root: CLI, telemetry, axum server, demo, benches | all |

---

## Resilience Model

Every fallible boundary is guarded. Admission control runs **before** work is
attempted; execution is then time-boxed and retried.

| Concern | Mechanism | Where |
|---|---|---|
| Runaway loops | `max_steps` cap | engine |
| Slow planner / tool | `with_timeout` | engine |
| Transient faults | `retry` + backoff | engine, LLM |
| Failing dependency | circuit breaker (per tool executor) | engine |
| Traffic spikes | token-bucket rate limiter | engine |
| Concurrency overload | semaphore bulkhead | engine |
| Model outage | heuristic fallback | ai |

Rejections from admission control surface as typed `CoreError`
(`RateLimited`, `BreakerOpen`, `Overloaded`) and increment
`agentmesh_admission_rejected_total`.

---

## GraphQL API

GraphQL over REST (guideline #7). Depth and complexity are bounded
(`limit_depth(12)`, `limit_complexity(512)`).

**Queries**

```graphql
{ apiVersion breakerState tools { name description } }
query($id: String!) { run(id: $id) { status answer steps { kind thought } } }
query { runs(tenant: "acme", limit: 20) { id status stepCount } }
```

**Mutation** (requires scope `runs:write`)

```graphql
mutation($input: StartRunInput!) {
  startRun(input: $input) { id status stepCount answer }
}
# variables: { "input": { "tenant": "acme", "goal": "..." } }
```

**Subscription** — live run events over WebSocket at `/graphql/ws`

```graphql
subscription { runEvents { kind run tool detail } }
```

A ready-to-import [Postman collection](postman/AgentMesh.postman_collection.json)
is included.

---

## Authentication

AgentMesh is an **OAuth2 resource server**: it validates HS256 JWT access
tokens and enforces scopes (`runs:read`, `runs:write`) per operation. Set
`AGENTMESH_AUTH_SECRET` to enable enforcement; leave it unset for local dev
(auth disabled, logged loudly). Issuing tokens is the job of an authorization
server — see the companion **AuthGate** project.

---

## Quick Start

```bash
# Run a self-contained agent demo (no network, no DB)
cargo run -p agentmesh-node -- demo --goal "Summarize Rust async runtimes"

# Start the GraphQL server (in-memory store, auth disabled)
cargo run -p agentmesh-node -- serve
# open http://127.0.0.1:8080/graphql  (GraphQL Playground)

# With Postgres + auth
DATABASE_URL=postgres://agentmesh:agentmesh@localhost/agentmesh \
AGENTMESH_AUTH_SECRET=super-secret \
cargo run -p agentmesh-node --features postgres -- serve
```

Demo output:

```text
=== Run 30ebeecf-... [completed] ===
  step 0: ToolCall — Gathering information via 'echo'.
  step 1: ToolCall — Gathering information via 'calculator'.
  step 2: ToolCall — Gathering information via 'web_search'.
  step 3: Finish — Sufficient information collected; finishing.

Answer: Completed '...' using 2 tool result(s).
```

Docker:

```bash
docker compose up agentmesh                 # node only
docker compose --profile db up              # node + Postgres
docker compose --profile db --profile obs up # + Prometheus
```

---

## Configuration

All flags have environment-variable equivalents (via `clap`).

| Flag / Env | Default | Purpose |
|---|---|---|
| `--host` / `AGENTMESH_HOST` | `127.0.0.1` | Bind host |
| `--port` / `AGENTMESH_PORT` | `8080` | Bind port |
| `--auth-secret` / `AGENTMESH_AUTH_SECRET` | *(unset)* | HS256 secret; enables auth |
| `--planner` | `heuristic` | `heuristic` or `llm` (needs `llm` feature) |
| `--database-url` / `DATABASE_URL` | *(unset)* | Postgres URL; else in-memory |
| `--log-json` / `AGENTMESH_LOG_JSON` | `false` | JSON logs |
| `OPENAI_API_KEY` | *(unset)* | LLM planner key |

---

## Observability

- **Tracing** — structured spans per run and tool call; JSON or compact output.
- **Metrics** — Prometheus at `/metrics`:
  `agentmesh_runs_started_total`, `agentmesh_runs_completed_total`,
  `agentmesh_runs_failed_total`, `agentmesh_tool_calls_total`,
  `agentmesh_tool_failures_total`, `agentmesh_admission_rejected_total`.
- **Health** — `/health/live`, `/health/ready`.

---

## Persistence & Scaling

`PgRunStore` (feature `postgres`) persists runs as JSONB documents in a table
**partitioned by `HASH(tenant_id)`** into four partitions, with a composite
`PRIMARY KEY (id, tenant_id)` and indexes on `(tenant_id, created_at)` and
`status`. Hash partitioning spreads tenants evenly and keeps per-partition
indexes small — the basis for later sharding. See
[migrations/0001_init.sql](migrations/0001_init.sql).

---

## Complexity & Performance

| Operation | Time | Space | Notes |
|---|---|---|---|
| Drive a run | `O(s)` | `O(s)` | `s` = steps, bounded by `max_steps` |
| Plan a step (heuristic) | `O(t)` | `O(1)` | `t` = tool count |
| Tool admission | `O(1)` | `O(1)` | rate + breaker + bulkhead |
| `MemoryRunStore` get/update | `O(1)` | `O(n)` | hash map |
| `list_recent(limit)` | `O(n)` | `O(limit)` | insertion-ordered scan |
| Pg `create`/`update` | `O(1)` amortized | — | single partitioned upsert |

A [criterion benchmark](crates/agentmesh-node/benches/run_bench.rs) measures the
full in-memory run hot path:

```bash
cargo bench -p agentmesh-node
```

---

## Test Results

66 tests across unit, integration, and property suites — `cargo test --all-features`:

| Crate | Tests |
|---|---|
| `agentmesh-types` | 12 |
| `agentmesh-resilience` | 14 |
| `agentmesh-core` | 9 |
| `agentmesh-ai` | 7 |
| `agentmesh-infra` | 11 |
| `agentmesh-api` | 8 |
| `agentmesh-node` | 5 |
| **Total** | **66** |

Quality gates (enforced in [CI](.github/workflows/ci.yml)):

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features --locked
cargo audit
```

---

## Project Layout

```text
AgentMesh/
├── crates/
│   ├── agentmesh-types/        # domain newtypes & aggregates
│   ├── agentmesh-resilience/   # timeout/retry/breaker/rate-limit/bulkhead
│   ├── agentmesh-core/         # ports + Orchestrator engine + events
│   ├── agentmesh-ai/           # heuristic + LLM planners
│   ├── agentmesh-infra/        # stores, bus, tool registry
│   ├── agentmesh-api/          # async-graphql schema + auth
│   └── agentmesh-node/         # CLI, server, demo, benches
├── migrations/                 # partitioned Postgres schema
├── monitoring/                 # Prometheus config
├── postman/                    # importable API collection
├── Dockerfile                  # multi-stage, non-root
├── docker-compose.yml          # node + Postgres + Prometheus profiles
└── EVALUATION.md               # guideline-by-guideline self-assessment
```

---

## License

MIT.
