//! Length-prefixed JSON-RPC transport abstraction between Rust MCP Server
//! and the C# AutoCAD Bridge (Windows Named Pipe + testable async trait).

use async_trait::async_trait;
use project_schema::{
    BridgeRequest, BridgeResponse, ErrorCode, StructuredError, BRIDGE_PROTOCOL_VERSION,
    MAX_FRAME_BYTES,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Compute the default per-user Windows Named Pipe path without hardcoding machine/user data.
pub fn default_pipe_name() -> String {
    if let Ok(custom) = std::env::var("AUTOCAD_MCP_PIPE") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with(r"\\.\pipe\") {
                return trimmed.to_string();
            }
            return format!(r"\\.\pipe\{trimmed}");
        }
    }
    let raw_user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "local".to_string());
    let safe_user: String = raw_user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!(r"\\.\pipe\kts-autocad-mcp-{safe_user}")
}

/// Abstract bidirectional IPC client to AutoCAD.
#[async_trait]
pub trait BridgeTransport: Send + Sync {
    async fn call(&self, request: BridgeRequest) -> Result<BridgeResponse, StructuredError>;
    fn endpoint_name(&self) -> String;
    fn is_simulated(&self) -> bool {
        false
    }
}

/// Encode a `BridgeRequest` into a 4-byte LE length-prefixed UTF-8 frame.
pub fn encode_frame<T: serde::Serialize>(msg: &T) -> Result<Vec<u8>, StructuredError> {
    let body = serde_json::to_vec(msg).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize IPC message: {e}"),
        )
    })?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(StructuredError::new(
            ErrorCode::InvalidParameters,
            format!(
                "IPC payload size ({} bytes) exceeds maximum limit ({MAX_FRAME_BYTES} bytes).",
                body.len()
            ),
        ));
    }
    let len = body.len() as u32;
    let mut framed = Vec::with_capacity(4 + body.len());
    framed.extend_from_slice(&len.to_le_bytes());
    framed.extend_from_slice(&body);
    Ok(framed)
}

/// Read a single 4-byte LE length-prefixed UTF-8 JSON frame from any async reader.
pub async fn read_frame<R: AsyncReadExt + Unpin, T: serde::de::DeserializeOwned>(
    reader: &mut R,
) -> Result<T, StructuredError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await.map_err(|e| {
        StructuredError::new(
            ErrorCode::BridgeOffline,
            format!("Failed reading IPC frame header from AutoCAD bridge: {e}"),
        )
    })?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(StructuredError::new(
            ErrorCode::ProtocolMismatch,
            format!("Invalid IPC frame length ({len} bytes)."),
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await.map_err(|e| {
        StructuredError::new(
            ErrorCode::BridgeOffline,
            format!("Failed reading IPC frame body from AutoCAD bridge: {e}"),
        )
    })?;
    serde_json::from_slice(&body).map_err(|e| {
        StructuredError::new(
            ErrorCode::ProtocolMismatch,
            format!("Invalid JSON payload received from AutoCAD bridge: {e}"),
        )
    })
}

/// Windows Named Pipe client connecting to `AutoCadMcpBridge.dll` inside AutoCAD.
#[derive(Debug, Clone)]
pub struct NamedPipeTransport {
    pipe_name: String,
    connect_retries: usize,
}

impl NamedPipeTransport {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        let raw = pipe_name.into();
        let trimmed = raw.trim();
        let normalized = if trimmed.starts_with(r"\\.\pipe\") {
            trimmed.to_string()
        } else {
            format!(r"\\.\pipe\{trimmed}")
        };
        Self {
            pipe_name: normalized,
            connect_retries: 8,
        }
    }

    pub fn from_env() -> Self {
        Self::new(default_pipe_name())
    }
}

#[cfg(windows)]
#[async_trait]
impl BridgeTransport for NamedPipeTransport {
    async fn call(&self, request: BridgeRequest) -> Result<BridgeResponse, StructuredError> {
        use tokio::net::windows::named_pipe::ClientOptions;

        const ERROR_PIPE_BUSY: i32 = 231;
        const ERROR_FILE_NOT_FOUND: i32 = 2;

        let timeout = Duration::from_millis(request.timeout_ms.max(1_000));
        let framed = encode_frame(&request)?;
        let expected_id = request.request_id.clone();

        let fut = async {
            let mut attempt = 0usize;
            let mut client = loop {
                match ClientOptions::new().open(&self.pipe_name) {
                    Ok(c) => break c,
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempt < self.connect_retries => {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(40 * attempt as u64)).await;
                    }
                    Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) => {
                        return Err(StructuredError::new(
                            ErrorCode::BridgeOffline,
                            format!(
                                "AutoCAD Bridge pipe '{}' not found. Ensure AutoCAD is running, AutoCadMcpBridge.dll is loaded via NETLOAD, and MCPSTART has been executed.",
                                self.pipe_name
                            ),
                        ));
                    }
                    Err(e) => {
                        return Err(StructuredError::new(
                            ErrorCode::BridgeOffline,
                            format!("Cannot connect to AutoCAD Bridge pipe '{}': {e}", self.pipe_name),
                        ));
                    }
                }
            };

            client.write_all(&framed).await.map_err(|e| {
                StructuredError::new(
                    ErrorCode::BridgeOffline,
                    format!("Failed writing request to AutoCAD Bridge pipe: {e}"),
                )
            })?;
            client.flush().await.map_err(|e| {
                StructuredError::new(
                    ErrorCode::BridgeOffline,
                    format!("Failed flushing request to AutoCAD Bridge pipe: {e}"),
                )
            })?;

            let resp: BridgeResponse = read_frame(&mut client).await?;
            if resp.protocol_version != BRIDGE_PROTOCOL_VERSION {
                return Err(StructuredError::new(
                    ErrorCode::ProtocolMismatch,
                    format!(
                        "Bridge protocol version mismatch: server={}, bridge={}.",
                        BRIDGE_PROTOCOL_VERSION, resp.protocol_version
                    ),
                ));
            }
            if resp.request_id != expected_id {
                return Err(StructuredError::new(
                    ErrorCode::ProtocolMismatch,
                    format!(
                        "Bridge response request_id mismatch: expected={}, got={}.",
                        expected_id, resp.request_id
                    ),
                ));
            }
            Ok(resp)
        };

        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            StructuredError::new(
                ErrorCode::Timeout,
                format!(
                    "AutoCAD Bridge did not respond within {} ms. AutoCAD may be busy inside a modal dialog or active command.",
                    request.timeout_ms
                ),
            )
        })?
    }

    fn endpoint_name(&self) -> String {
        self.pipe_name.clone()
    }
}

#[cfg(not(windows))]
#[async_trait]
impl BridgeTransport for NamedPipeTransport {
    async fn call(&self, _request: BridgeRequest) -> Result<BridgeResponse, StructuredError> {
        Err(StructuredError::new(
            ErrorCode::BridgeOffline,
            "Windows Named Pipe transport is only available on Windows hosts running AutoCAD.",
        ))
    }

    fn endpoint_name(&self) -> String {
        self.pipe_name.clone()
    }
}
