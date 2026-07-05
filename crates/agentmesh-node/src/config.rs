//! CLI configuration.

use clap::{Args, Parser, Subcommand, ValueEnum};

/// AgentMesh — an LLM agent-orchestration & tool-execution backend.
#[derive(Debug, Parser)]
#[command(name = "agentmesh", version, about)]
pub struct Cli {
    /// Emit logs as JSON (recommended in production).
    #[arg(long, global = true, env = "AGENTMESH_LOG_JSON")]
    pub log_json: bool,

    /// The command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Which planner backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum PlannerArg {
    /// Deterministic, network-free planner (default).
    #[default]
    Heuristic,
    /// LLM-backed planner (requires the `llm` build feature + API key).
    Llm,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the GraphQL server.
    Serve(ServeArgs),
    /// Run a self-contained demo of a full agent run.
    Demo(DemoArgs),
}

/// Arguments for `serve`.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Bind host.
    #[arg(long, env = "AGENTMESH_HOST", default_value = "127.0.0.1")]
    pub host: String,
    /// Bind port.
    #[arg(long, env = "AGENTMESH_PORT", default_value_t = 8080)]
    pub port: u16,
    /// Event bus buffer capacity per subscriber.
    #[arg(long, default_value_t = 1024)]
    pub event_capacity: usize,
    /// HS256 secret for validating access tokens. If unset, auth is disabled
    /// (development only).
    #[arg(long, env = "AGENTMESH_AUTH_SECRET")]
    pub auth_secret: Option<String>,
    /// Planner backend.
    #[arg(long, value_enum, default_value_t = PlannerArg::Heuristic)]
    pub planner: PlannerArg,
    /// Postgres connection URL. If unset, the in-memory store is used.
    #[arg(long, env = "DATABASE_URL")]
    pub database_url: Option<String>,
}

/// Arguments for `demo`.
#[derive(Debug, Args)]
pub struct DemoArgs {
    /// The goal to hand the agent.
    #[arg(long, default_value = "Find and summarize information about Rust.")]
    pub goal: String,
    /// The tenant to attribute the run to.
    #[arg(long, default_value = "demo")]
    pub tenant: String,
    /// Planner backend.
    #[arg(long, value_enum, default_value_t = PlannerArg::Heuristic)]
    pub planner: PlannerArg,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serve_defaults() {
        let cli = Cli::try_parse_from(["agentmesh", "serve"]).unwrap();
        match cli.command {
            Command::Serve(a) => {
                assert_eq!(a.port, 8080);
                assert_eq!(a.planner, PlannerArg::Heuristic);
            }
            _ => panic!("expected serve"),
        }
    }

    #[test]
    fn parses_demo_with_goal() {
        let cli = Cli::try_parse_from(["agentmesh", "demo", "--goal", "do x", "--tenant", "acme"])
            .unwrap();
        match cli.command {
            Command::Demo(a) => {
                assert_eq!(a.goal, "do x");
                assert_eq!(a.tenant, "acme");
            }
            _ => panic!("expected demo"),
        }
    }
}
