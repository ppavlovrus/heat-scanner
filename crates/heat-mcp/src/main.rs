//! Binary surface: wiring only — logs, configuration, one HEAT client,
//! the stdio transport. Everything else lives in the library so
//! integration tests can reach it.

use std::process::ExitCode;

use heat_core::api::HeatClient;
use heat_core::config::Config;
use heat_mcp::server::HeatMcp;
use rmcp::ServiceExt;
use tracing_subscriber::EnvFilter;

/// What HEAT sees in `User-Agent`: the product name and version.
const USER_AGENT: &str = concat!("heat-mcp/", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // stdout is the MCP transport: logs go to stderr, nothing else may
    // write to stdout.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    match run() {
        Ok(reason) => {
            tracing::info!(?reason, "MCP client went away");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(error = %error, "heat-mcp stopped");
            ExitCode::from(1)
        }
    }
}

/// Serve until the MCP client disconnects.
///
/// # Errors
///
/// When the configuration cannot be loaded, `HEAT_DATA_DIR` is relative
/// (an MCP hub launches the server with its own working directory, so a
/// relative path would scatter the data), the HTTP client or the tokio
/// runtime cannot be built, or the transport fails.
fn run() -> anyhow::Result<rmcp::service::QuitReason> {
    let config = Config::load()?;
    anyhow::ensure!(
        config.data_dir.is_absolute(),
        "HEAT_DATA_DIR must be an absolute path, got {}: an MCP hub launches the server with its own working directory",
        config.data_dir.display()
    );
    // The HEAT client wraps reqwest's blocking client, which must be
    // built outside any async runtime (reqwest panics otherwise). It is
    // created here, before the runtime starts, and only *called* from
    // the blocking pool (see `HeatMcp::heat`).
    let heat = HeatClient::new(&config.base_url, USER_AGENT, config.credentials())?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let running = HeatMcp::new(heat, config.data_dir)
            .serve(rmcp::transport::stdio())
            .await?;
        Ok(running.waiting().await?)
    })
}
