//! Dependency wiring and the HTTP/GraphQL server.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use async_graphql::http::{playground_source, GraphQLPlaygroundConfig, ALL_WEBSOCKET_PROTOCOLS};
use async_graphql_axum::{GraphQLProtocol, GraphQLRequest, GraphQLResponse, GraphQLWebSocket};
use axum::{
    extract::{State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;
use tracing::{info, warn};

use agentmesh_ai::HeuristicPlanner;
use agentmesh_api::{build_schema, ApiContext, AppSchema, AuthConfig, BearerToken};
use agentmesh_core::{Orchestrator, OrchestratorConfig, Planner, RunEventStream};
use agentmesh_infra::{
    BroadcastEventBus, CalculatorTool, EchoTool, MemoryRunStore, SearchTool, SystemWallClock,
    ToolRegistry,
};
use agentmesh_resilience::{BreakerConfig, CircuitBreaker, SystemClock};

use crate::config::{PlannerArg, ServeArgs};
use crate::telemetry;

/// Shared application state carried by axum.
#[derive(Clone)]
struct AppState {
    schema: AppSchema,
    metrics: metrics_exporter_prometheus::PrometheusHandle,
}

/// Constructs the default tool registry.
pub fn default_registry() -> ToolRegistry {
    ToolRegistry::new()
        .with(Arc::new(EchoTool))
        .with(Arc::new(CalculatorTool))
        .with(Arc::new(SearchTool))
}

/// Selects a planner backend from the CLI argument.
pub fn build_planner(kind: PlannerArg) -> Result<Arc<dyn Planner>> {
    match kind {
        PlannerArg::Heuristic => Ok(Arc::new(HeuristicPlanner::new())),
        PlannerArg::Llm => {
            #[cfg(feature = "llm")]
            {
                let config = agentmesh_ai::LlmConfig {
                    api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
                    ..agentmesh_ai::LlmConfig::default()
                };
                Ok(Arc::new(agentmesh_ai::LlmPlanner::new(config)))
            }
            #[cfg(not(feature = "llm"))]
            {
                anyhow::bail!("planner=llm requires the `llm` build feature");
            }
        }
    }
}

/// Wires an orchestrator and its event bus from serve arguments.
pub async fn build_context(args: &ServeArgs) -> Result<ApiContext> {
    let bus = Arc::new(BroadcastEventBus::new(args.event_capacity));
    let planner = build_planner(args.planner)?;
    let registry = Arc::new(default_registry());
    let breaker = Arc::new(CircuitBreaker::new(
        BreakerConfig::default(),
        Arc::new(SystemClock),
    ));

    let store = build_store(args).await?;

    let orchestrator = Orchestrator::new(
        store,
        planner,
        registry,
        bus.clone(),
        Arc::new(SystemWallClock),
        breaker,
        OrchestratorConfig::default(),
    );

    let auth = match &args.auth_secret {
        Some(secret) => AuthConfig::new(secret.clone().into_bytes()),
        None => {
            warn!("no auth secret configured — authentication is DISABLED");
            AuthConfig::disabled()
        }
    };

    let events: Arc<dyn RunEventStream> = bus;
    Ok(ApiContext {
        orchestrator,
        events,
        auth,
    })
}

#[cfg(feature = "postgres")]
async fn build_store(args: &ServeArgs) -> Result<Arc<dyn agentmesh_core::RunStore>> {
    if let Some(url) = &args.database_url {
        info!("connecting to Postgres run store");
        let store = agentmesh_infra::PgRunStore::connect(url, 16)
            .await
            .context("failed to connect to Postgres")?;
        return Ok(Arc::new(store));
    }
    info!("DATABASE_URL unset — using in-memory run store");
    Ok(Arc::new(MemoryRunStore::new()))
}

#[cfg(not(feature = "postgres"))]
async fn build_store(_args: &ServeArgs) -> Result<Arc<dyn agentmesh_core::RunStore>> {
    info!("using in-memory run store (build without `postgres` feature)");
    Ok(Arc::new(MemoryRunStore::new()))
}

/// Builds the axum router for the given schema and metrics handle.
fn router(state: AppState) -> Router {
    Router::new()
        .route("/graphql", get(playground).post(graphql_handler))
        .route("/graphql/ws", get(graphql_ws))
        .route("/health/live", get(|| async { "ok" }))
        .route("/health/ready", get(|| async { "ready" }))
        .route("/metrics", get(metrics_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Starts the server and blocks until shutdown.
///
/// # Errors
/// Fails if telemetry, wiring, or the listener cannot be initialized.
pub async fn serve(args: ServeArgs, log_json: bool) -> Result<()> {
    telemetry::init_tracing(log_json);
    let metrics = telemetry::install_recorder();
    let ctx = build_context(&args).await?;
    let schema = build_schema(ctx);
    let state = AppState { schema, metrics };

    let addr = format!("{}:{}", args.host, args.port);
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;
    info!(%addr, "AgentMesh listening — GraphQL at /graphql");

    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("server error")?;
    Ok(())
}

fn bearer(headers: &HeaderMap) -> BearerToken {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    BearerToken(token)
}

async fn graphql_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let req = req.into_inner().data(bearer(&headers));
    state.schema.execute(req).await.into()
}

async fn graphql_ws(
    State(state): State<AppState>,
    protocol: GraphQLProtocol,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    ws.protocols(ALL_WEBSOCKET_PROTOCOLS)
        .on_upgrade(move |stream| {
            GraphQLWebSocket::new(stream, state.schema.clone(), protocol).serve()
        })
}

async fn playground() -> impl IntoResponse {
    Html(playground_source(
        GraphQLPlaygroundConfig::new("/graphql").subscription_endpoint("/graphql/ws"),
    ))
}

async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    (StatusCode::OK, state.metrics.render())
}

/// Resolves when a SIGINT or SIGTERM is received.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    info!("shutdown signal received");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn build_context_wires_heuristic() {
        let args = ServeArgs {
            host: "127.0.0.1".into(),
            port: 0,
            event_capacity: 16,
            auth_secret: None,
            planner: PlannerArg::Heuristic,
            database_url: None,
        };
        let ctx = build_context(&args).await.unwrap();
        assert_eq!(ctx.orchestrator.tool_specs().len(), 3);
    }

    #[test]
    fn default_registry_has_tools() {
        use agentmesh_core::ToolExecutor;
        assert_eq!(default_registry().specs().len(), 3);
    }
}
