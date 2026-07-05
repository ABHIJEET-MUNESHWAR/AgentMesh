//! The GraphQL API surface for AgentMesh: an authenticated schema with queries
//! (runs, tools, breaker state), a `startRun` mutation that drives a full agent
//! run, and a live `runEvents` subscription over the CQRS event stream.

#![forbid(unsafe_code)]

pub mod auth;
pub mod types;

use std::sync::Arc;

use async_graphql::{
    Context, EmptyMutation, Enum, InputObject, Object, Result as GqlResult, Schema, Subscription,
};
use futures::stream::{Stream, StreamExt};

use agentmesh_core::{Orchestrator, RunEventStream};
use agentmesh_types::{AgentId, Goal, RunId, TenantId};

pub use auth::{AuthConfig, AuthError, BearerToken, Claims};
use types::{RunEventView, RunSummaryView, RunView, ToolSpecView};

/// Shared context injected into every resolver.
#[derive(Clone)]
pub struct ApiContext {
    /// The orchestration engine.
    pub orchestrator: Orchestrator,
    /// The event stream for subscriptions.
    pub events: Arc<dyn RunEventStream>,
    /// Token validation config.
    pub auth: AuthConfig,
}

/// The composed schema type.
pub type AppSchema = Schema<QueryRoot, MutationRoot, SubscriptionRoot>;

/// Builds the schema with depth/complexity limits and the shared context.
#[must_use]
pub fn build_schema(ctx: ApiContext) -> AppSchema {
    Schema::build(QueryRoot, MutationRoot, SubscriptionRoot)
        .data(ctx)
        .limit_depth(12)
        .limit_complexity(512)
        .finish()
}

fn context<'a>(ctx: &'a Context<'_>) -> &'a ApiContext {
    ctx.data_unchecked::<ApiContext>()
}

fn to_err<E: std::fmt::Display>(e: E) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

/// Validates the request's bearer token and enforces a required scope.
fn require_scope(ctx: &Context<'_>, scope: &'static str) -> GqlResult<Claims> {
    let app = context(ctx);
    let token = ctx.data_opt::<BearerToken>().and_then(|t| t.0.clone());
    let claims = app.auth.verify(token.as_deref()).map_err(to_err)?;
    if !claims.has_scope(scope) && app.auth.enforce {
        return Err(to_err(AuthError::InsufficientScope(scope)));
    }
    Ok(claims)
}

/// Read-side of the API.
pub struct QueryRoot;

#[Object]
impl QueryRoot {
    /// The API version string.
    async fn api_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// Current tool-executor circuit-breaker state.
    async fn breaker_state(&self, ctx: &Context<'_>) -> String {
        context(ctx)
            .orchestrator
            .breaker_state()
            .as_str()
            .to_owned()
    }

    /// The tools available to agents.
    async fn tools(&self, ctx: &Context<'_>) -> Vec<ToolSpecView> {
        context(ctx)
            .orchestrator
            .tool_specs()
            .into_iter()
            .map(ToolSpecView::from)
            .collect()
    }

    /// Fetches a single run by id (requires `runs:read`).
    async fn run(&self, ctx: &Context<'_>, id: String) -> GqlResult<Option<RunView>> {
        require_scope(ctx, "runs:read")?;
        let run_id: RunId = id.parse().map_err(to_err)?;
        match context(ctx).orchestrator.get_run(run_id).await {
            Ok(record) => Ok(Some(RunView::from(record))),
            Err(agentmesh_core::CoreError::RunNotFound) => Ok(None),
            Err(e) => Err(to_err(e)),
        }
    }

    /// Lists recent runs, optionally scoped to a tenant (requires `runs:read`).
    async fn runs(
        &self,
        ctx: &Context<'_>,
        tenant: Option<String>,
        #[graphql(default = 20)] limit: i32,
    ) -> GqlResult<Vec<RunSummaryView>> {
        require_scope(ctx, "runs:read")?;
        let tenant = match tenant {
            Some(t) => Some(TenantId::new(t).map_err(to_err)?),
            None => None,
        };
        let limit = limit.clamp(1, 200) as usize;
        let summaries = context(ctx)
            .orchestrator
            .list_runs(tenant, limit)
            .await
            .map_err(to_err)?;
        Ok(summaries.into_iter().map(RunSummaryView::from).collect())
    }
}

/// Input for starting a run.
#[derive(InputObject)]
pub struct StartRunInput {
    /// Optional agent id (a fresh one is generated if omitted).
    pub agent: Option<String>,
    /// Owning tenant.
    pub tenant: String,
    /// The natural-language goal.
    pub goal: String,
}

/// Which planner a mutation should use is fixed at deployment; this enum exists
/// for schema documentation and future per-request selection.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum PlannerKind {
    /// Deterministic planner.
    Heuristic,
    /// LLM-backed planner.
    Llm,
}

/// Write-side of the API.
pub struct MutationRoot;

#[Object]
impl MutationRoot {
    /// Starts and drives an agent run to completion (requires `runs:write`).
    async fn start_run(&self, ctx: &Context<'_>, input: StartRunInput) -> GqlResult<RunView> {
        require_scope(ctx, "runs:write")?;
        let agent = match input.agent {
            Some(a) => a.parse::<AgentId>().map_err(to_err)?,
            None => AgentId::new(),
        };
        let tenant = TenantId::new(input.tenant).map_err(to_err)?;
        let goal = Goal::new(input.goal).map_err(to_err)?;
        let record = context(ctx)
            .orchestrator
            .run(agent, tenant, goal)
            .await
            .map_err(to_err)?;
        Ok(RunView::from(record))
    }
}

/// A placeholder to satisfy the schema when mutations are compiled out in tests.
pub type NoMutation = EmptyMutation;

/// Subscription-side of the API.
pub struct SubscriptionRoot;

#[Subscription]
impl SubscriptionRoot {
    /// Streams every run lifecycle event as it occurs.
    async fn run_events(&self, ctx: &Context<'_>) -> impl Stream<Item = RunEventView> + 'static {
        context(ctx).events.subscribe().map(RunEventView::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmesh_ai::HeuristicPlanner;
    use agentmesh_core::OrchestratorConfig;
    use agentmesh_infra::{
        BroadcastEventBus, CalculatorTool, EchoTool, MemoryRunStore, SearchTool, SystemWallClock,
        ToolRegistry,
    };
    use agentmesh_resilience::{BreakerConfig, CircuitBreaker, SystemClock};
    use async_graphql::{Request, Variables};
    use serde_json::json;

    fn test_context(enforce: bool) -> ApiContext {
        let store = Arc::new(MemoryRunStore::new());
        let planner = Arc::new(HeuristicPlanner::new());
        let registry = ToolRegistry::new()
            .with(Arc::new(EchoTool))
            .with(Arc::new(CalculatorTool))
            .with(Arc::new(SearchTool));
        let bus = Arc::new(BroadcastEventBus::new(64));
        let breaker = Arc::new(CircuitBreaker::new(
            BreakerConfig::default(),
            Arc::new(SystemClock),
        ));
        let orchestrator = Orchestrator::new(
            store,
            planner,
            Arc::new(registry),
            bus.clone(),
            Arc::new(SystemWallClock),
            breaker,
            OrchestratorConfig::default(),
        );
        let auth = if enforce {
            AuthConfig::new(b"test-secret".to_vec())
        } else {
            AuthConfig::disabled()
        };
        ApiContext {
            orchestrator,
            events: bus,
            auth,
        }
    }

    #[tokio::test]
    async fn api_version_and_tools_query() {
        let schema = build_schema(test_context(false));
        let res = schema
            .execute("{ apiVersion tools { name } breakerState }")
            .await;
        assert!(res.errors.is_empty(), "{:?}", res.errors);
        let data = res.data.into_json().unwrap();
        assert_eq!(data["tools"].as_array().unwrap().len(), 3);
        assert_eq!(data["breakerState"], json!("closed"));
    }

    #[tokio::test]
    async fn start_run_completes_with_disabled_auth() {
        let schema = build_schema(test_context(false));
        let query = r#"mutation($i: StartRunInput!) {
            startRun(input: $i) { status stepCount answer tenant }
        }"#;
        let vars = Variables::from_json(json!({
            "i": {"tenant": "acme", "goal": "look something up"}
        }));
        let res = schema.execute(Request::new(query).variables(vars)).await;
        assert!(res.errors.is_empty(), "{:?}", res.errors);
        let data = res.data.into_json().unwrap();
        assert_eq!(data["startRun"]["status"], json!("completed"));
        assert_eq!(data["startRun"]["tenant"], json!("acme"));
    }

    #[tokio::test]
    async fn start_run_requires_token_when_enforced() {
        let schema = build_schema(test_context(true));
        let query = r#"mutation($i: StartRunInput!) {
            startRun(input: $i) { status }
        }"#;
        let vars = Variables::from_json(json!({
            "i": {"tenant": "acme", "goal": "x"}
        }));
        let res = schema.execute(Request::new(query).variables(vars)).await;
        assert!(!res.errors.is_empty());
        assert!(res.errors[0].message.contains("missing bearer token"));
    }

    #[tokio::test]
    async fn start_run_succeeds_with_valid_token() {
        let ctx = test_context(true);
        let token = ctx
            .auth
            .issue("client", "acme", "runs:read runs:write", 60)
            .unwrap();
        let schema = build_schema(ctx);
        let query = r#"mutation($i: StartRunInput!) {
            startRun(input: $i) { status }
        }"#;
        let vars = Variables::from_json(json!({
            "i": {"tenant": "acme", "goal": "x"}
        }));
        let req = Request::new(query)
            .variables(vars)
            .data(BearerToken(Some(token)));
        let res = schema.execute(req).await;
        assert!(res.errors.is_empty(), "{:?}", res.errors);
    }
}
