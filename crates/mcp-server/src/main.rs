use anyhow::Result;
use mcp_server::mcp::AutoCadMcpServer;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::AutoCadMcpService;
use mcp_server::transport::{BridgeTransport, NamedPipeTransport};
use project_schema::{BridgeRequest, BridgeResponse, KtsCadObject, PermissionMode};
use rmcp::{transport::stdio, ServiceExt};
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;
use validation::ValidationPolicy;

#[tokio::main]
async fn main() -> Result<()> {
    // Strictly log to stderr so stdout remains clean for MCP JSON-RPC framing.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut use_mock = false;
    let mut read_only = std::env::var("AUTOCAD_MCP_MODE")
        .map(|v| v.eq_ignore_ascii_case("read_only") || v.eq_ignore_ascii_case("readonly"))
        .unwrap_or(false);
    let mut pipe_override: Option<String> = None;
    let mut export_schemas_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mock" => use_mock = true,
            "--read-only" => read_only = true,
            "--pipe" if i + 1 < args.len() => {
                pipe_override = Some(args[i + 1].clone());
                i += 1;
            }
            "--export-schemas" if i + 1 < args.len() => {
                export_schemas_dir = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--version" | "-V" => {
                eprintln!(
                    "autocad-mcp-server {} (commit={} tree={})",
                    env!("CARGO_PKG_VERSION"),
                    env!("MCP_BUILD_GIT_COMMIT"),
                    env!("MCP_BUILD_GIT_TREE_STATE"),
                );
                return Ok(());
            }
            "--help" | "-h" => {
                eprintln!(
                    "autocad-mcp-server {}\n\
                     Usage: autocad-mcp-server [OPTIONS]\n\n\
                     Options:\n\
                       --pipe <NAME>            Override Windows Named Pipe endpoint\n\
                       --read-only              Disable all mutating CAD operations\n\
                       --mock                   Use simulated in-memory AutoCAD bridge (testing only)\n\
                       --export-schemas <DIR>   Write JSON Schemas for protocol & KTS entity model and exit\n\
                       -V, --version            Print version\n\
                       -h, --help               Print help",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            other => {
                tracing::warn!("Ignoring unknown CLI flag: {other}");
            }
        }
        i += 1;
    }

    if let Some(dir) = export_schemas_dir {
        std::fs::create_dir_all(&dir)?;
        let req_schema = schemars::schema_for!(BridgeRequest);
        let resp_schema = schemars::schema_for!(BridgeResponse);
        let kts_schema = schemars::schema_for!(KtsCadObject);
        std::fs::write(
            dir.join("bridge-request.schema.json"),
            serde_json::to_string_pretty(&req_schema)?,
        )?;
        std::fs::write(
            dir.join("bridge-response.schema.json"),
            serde_json::to_string_pretty(&resp_schema)?,
        )?;
        std::fs::write(
            dir.join("kts-cad-object.schema.json"),
            serde_json::to_string_pretty(&kts_schema)?,
        )?;
        tracing::info!("Exported JSON schemas to {}", dir.display());
        return Ok(());
    }

    let transport: Arc<dyn BridgeTransport> = if use_mock {
        tracing::warn!("Starting autocad-mcp-server in SIMULATED --mock bridge mode");
        Arc::new(MockAutoCadBridge::new())
    } else if let Some(pipe) = pipe_override {
        Arc::new(NamedPipeTransport::new(pipe))
    } else {
        Arc::new(NamedPipeTransport::from_env())
    };

    let mut policy = ValidationPolicy::default();
    if read_only {
        policy.permission_mode = PermissionMode::ReadOnly;
    }

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        endpoint = %transport.endpoint_name(),
        simulated = transport.is_simulated(),
        permission_mode = ?policy.permission_mode,
        "Starting MCP_AutoCAD stdio server"
    );

    let service = AutoCadMcpService::new(transport, policy);
    let server = AutoCadMcpServer::new(service);
    let running = server.serve(stdio()).await?;
    running.waiting().await?;
    Ok(())
}
