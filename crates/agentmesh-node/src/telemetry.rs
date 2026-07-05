//! Tracing and metrics initialization.

use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

/// Initializes structured logging. JSON output when `json` is true, otherwise a
/// human-readable format. Reads `RUST_LOG` for filtering.
pub fn init_tracing(json: bool) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,agentmesh=debug"));
    let registry = tracing_subscriber::registry().with(filter);
    if json {
        registry.with(fmt::layer().json()).init();
    } else {
        registry.with(fmt::layer().compact()).init();
    }
}

/// Installs the global Prometheus recorder and returns a handle for scraping.
///
/// # Panics
/// Panics if a recorder is already installed.
#[must_use]
pub fn install_recorder() -> PrometheusHandle {
    PrometheusBuilder::new()
        .install_recorder()
        .expect("failed to install Prometheus recorder")
}

/// Builds a recorder handle without installing it globally (for tests).
#[must_use]
pub fn build_recorder() -> PrometheusHandle {
    PrometheusBuilder::new().build_recorder().handle()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_recorder_renders() {
        let handle = build_recorder();
        let _ = handle.render();
    }
}
