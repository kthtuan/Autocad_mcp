use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Machine-readable error codes shared between Rust Core and the C# AutoCAD Bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    BridgeOffline,
    ProtocolMismatch,
    NoActiveDrawing,
    DrawingNotFound,
    DrawingTokenMismatch,
    LayerLocked,
    LayerFrozen,
    XrefReadOnly,
    HandleNotFound,
    InvalidGeometry,
    InvalidParameters,
    PermissionDenied,
    PlanNotFound,
    PlanAlreadyExecuted,
    ExecutionNotFound,
    HighRiskConfirmationRequired,
    RollbackConflict,
    Timeout,
    Cancelled,
    TransactionFailed,
    VerificationFailed,
    RollbackFailed,
    NoSafeTableLocation,
    PlacementCollision,
    UnsupportedSpace,
    IdempotencyConflict,
    OutcomeUncertainScopeLocked,
    InternalError,
}

/// Structured error payload returned across IPC and MCP tool responses.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Error)]
#[error("[{code:?}] {message}")]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl StructuredError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            handle: None,
            layer: None,
            details: None,
        }
    }

    pub fn with_handle(mut self, handle: impl Into<String>) -> Self {
        self.handle = Some(handle.into());
        self
    }

    pub fn with_layer(mut self, layer: impl Into<String>) -> Self {
        self.layer = Some(layer.into());
        self
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}
