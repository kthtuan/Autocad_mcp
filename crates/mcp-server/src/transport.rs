//! Length-prefixed JSON-RPC transport abstraction between Rust MCP Server
//! and the C# AutoCAD Bridge (Windows Named Pipe + testable async trait).

use async_trait::async_trait;
use project_schema::{
    BridgeRequest, BridgeResponse, ErrorCode, StructuredError, BRIDGE_PROTOCOL_VERSION,
    MAX_FRAME_BYTES,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[cfg(windows)]
fn current_windows_token_username() -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn GetUserNameW(buffer: *mut u16, pcb_buffer: *mut u32) -> i32;
    }

    let mut len: u32 = 256;
    let mut buf: Vec<u16> = vec![0u16; len as usize];
    // SAFETY: `buf` is valid for `len` u16 elements and `len` receives the required/written size.
    let ok = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) };
    if ok == 0 && len > buf.len() as u32 && len <= 4096 {
        buf.resize(len as usize, 0u16);
        let ok2 = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) };
        if ok2 == 0 {
            return None;
        }
    } else if ok == 0 {
        return None;
    }
    let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..nul_pos]).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

#[cfg(not(windows))]
fn current_windows_token_username() -> Option<String> {
    None
}

fn format_pipe_from_username(raw_user: &str) -> String {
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
    let final_user = if safe_user.is_empty() {
        "local".to_string()
    } else {
        safe_user
    };
    format!(r"\\.\pipe\kts-autocad-mcp-{final_user}")
}

/// Resolve the default per-user Windows Named Pipe path without hardcoding machine/user data.
///
/// Order:
/// 1. `AUTOCAD_MCP_PIPE` explicit override
/// 2. `USERNAME` / `USER` environment variable
/// 3. On Windows, Win32 `GetUserNameW` from the process token (matches C# `Environment.UserName`
///    even when an MCP host such as Codex/ChatGPT strips `USERNAME` from the child environment)
/// 4. `"local"` fallback
pub fn default_pipe_name_with_sources(
    custom_pipe: Option<&str>,
    env_username: Option<&str>,
    env_user: Option<&str>,
    os_token_user: Option<&str>,
) -> String {
    if let Some(custom) = custom_pipe {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with(r"\\.\pipe\") {
                return trimmed.to_string();
            }
            return format!(r"\\.\pipe\{trimmed}");
        }
    }
    let raw_user = env_username
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| env_user.map(str::trim).filter(|s| !s.is_empty()))
        .or_else(|| os_token_user.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("local");
    format_pipe_from_username(raw_user)
}

/// Compute the default per-user Windows Named Pipe path without hardcoding machine/user data.
pub fn default_pipe_name() -> String {
    let custom = std::env::var("AUTOCAD_MCP_PIPE").ok();
    let env_username = std::env::var("USERNAME").ok();
    let env_user = std::env::var("USER").ok();
    let os_user = if custom.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none()
        && env_username.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none()
        && env_user.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none()
    {
        current_windows_token_username()
    } else {
        None
    };
    default_pipe_name_with_sources(
        custom.as_deref(),
        env_username.as_deref(),
        env_user.as_deref(),
        os_user.as_deref(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_pipe_name_uses_os_token_username_when_env_is_stripped() {
        let pipe = default_pipe_name_with_sources(None, None, None, Some("Alice.User"));
        assert_eq!(pipe, r"\\.\pipe\kts-autocad-mcp-alice_user");
    }

    #[test]
    fn default_pipe_name_prefers_explicit_pipe_override() {
        let pipe = default_pipe_name_with_sources(
            Some("custom-pipe"),
            Some("ignored"),
            None,
            Some("also_ignored"),
        );
        assert_eq!(pipe, r"\\.\pipe\custom-pipe");
    }

    #[cfg(windows)]
    #[test]
    fn windows_token_username_matches_non_empty_user() {
        let os_user = current_windows_token_username();
        assert!(
            os_user.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
            "GetUserNameW must return the current Windows process token username"
        );
    }
}
