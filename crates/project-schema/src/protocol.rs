//! IPC request/response envelopes and bridge method payloads.

use crate::cad::{
    BlockInfo, CadEntity, CadOperation, DrawingInfo, EntityQueryFilter, LayerInfo, PermissionMode,
};
use crate::error::StructuredError;
use crate::BRIDGE_PROTOCOL_VERSION;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Outbound IPC request from Rust MCP Server to C# AutoCAD Bridge.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BridgeRequest {
    pub protocol_version: u32,
    pub request_id: String,
    pub method: String,
    pub timeout_ms: u64,
    pub params: serde_json::Value,
}

impl BridgeRequest {
    pub fn new(method: impl Into<String>, params: serde_json::Value, timeout_ms: u64) -> Self {
        Self {
            protocol_version: BRIDGE_PROTOCOL_VERSION,
            request_id: Uuid::new_v4().to_string(),
            method: method.into(),
            timeout_ms,
            params,
        }
    }
}

/// Strictly disjoint, non-overlapping per-stage timing breakdown (in milliseconds).
///
/// Accounting invariant:
/// `total_tool_wall_ms ≈ bridge_total_ms + ipc_transport_ms + rust_processing_ms`,
/// where `bridge_total_ms ≈ bridge_request_read_ms + bridge_dispatch_wait_ms + autocad_read_ms + autocad_execute_ms + bridge_serialize_ms`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StageTimings {
    #[serde(default)]
    pub bridge_request_read_ms: f64,
    #[serde(default)]
    pub bridge_dispatch_wait_ms: f64,
    #[serde(default)]
    pub autocad_read_ms: f64,
    #[serde(default)]
    pub autocad_execute_ms: f64,
    #[serde(default)]
    pub bridge_serialize_ms: f64,
    #[serde(default)]
    pub bridge_total_ms: f64,
    /// Disjoint wire + OS pipe scheduling time (`client_wall_ms - bridge_total_ms`, excluding bridge serialization).
    #[serde(default)]
    pub ipc_roundtrip_ms: f64,
    #[serde(default)]
    pub rust_processing_ms: f64,
    /// Full server-side end-to-end wall clock for this tool invocation.
    #[serde(default)]
    pub total_tool_wall_ms: f64,
}

/// Inbound IPC response from C# AutoCAD Bridge to Rust MCP Server.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BridgeResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<StructuredError>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}

/// Result of `remote_status`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RemoteStatusResult {
    pub connected: bool,
    pub bridge_version: String,
    pub protocol_version: u32,
    pub autocad_version: String,
    pub autocad_product: String,
    pub pipe_name: String,
    pub permission_mode: PermissionMode,
    pub open_drawing_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_drawing_name: Option<String>,
    pub supported_methods: Vec<String>,
    /// Fine-grained bridge feature capabilities (e.g. `manage_layers.rename`, `modify_entities.attributes`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    pub simulated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_git_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_git_tree_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_git_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_git_tree_state: Option<String>,
    /// True when the connected AutoCAD Bridge commit/version differs from this MCP Server binary.
    #[serde(default)]
    pub version_mismatch: bool,
    /// Actionable remediation notice emitted whenever `version_mismatch == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_warning: Option<String>,
}

/// Result of `list_open_drawings`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OpenDrawingsResult {
    pub drawings: Vec<DrawingInfo>,
}

/// Result of `get_selection`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SelectionResult {
    pub drawing_token: String,
    pub count: usize,
    pub entities: Vec<CadEntity>,
}

/// Result of `inspect_entities`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InspectEntitiesResult {
    pub drawing_token: String,
    pub entities: Vec<CadEntity>,
    #[serde(default)]
    pub missing_handles: Vec<String>,
}

/// Result of `query_entities`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QueryEntitiesResult {
    pub drawing_token: String,
    pub total_matched: usize,
    pub returned_count: usize,
    pub offset: usize,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub truncated_for_frame_budget: bool,
    #[serde(default)]
    pub truncated_by_safety_cap: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
    pub filter: EntityQueryFilter,
    pub entities: Vec<CadEntity>,
}

/// Result of `list_layers`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayersResult {
    pub drawing_token: String,
    pub layers: Vec<LayerInfo>,
}

/// Result of `list_blocks`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlocksResult {
    pub drawing_token: String,
    pub blocks: Vec<BlockInfo>,
}

/// Payload sent to the C# Bridge to execute a batch of validated operations atomically.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExecuteBatchParams {
    pub execution_id: String,
    pub drawing_token: String,
    pub operations: Vec<CadOperation>,
}

/// Raw result returned by the C# Bridge after committing a transaction.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExecuteBatchResult {
    pub execution_id: String,
    pub drawing_token_before: String,
    pub drawing_token_after: String,
    pub created_handles: Vec<String>,
    pub modified_handles: Vec<String>,
    pub deleted_handles: Vec<String>,
    #[serde(default)]
    pub created_layers: Vec<String>,
    #[serde(default)]
    pub modified_layers: Vec<String>,
    pub transaction_committed: bool,
    pub rollback_available: bool,
}

/// Payload sent to the C# Bridge to rollback a previously committed execution.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RollbackParams {
    pub execution_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_token: Option<String>,
    /// If false (default), rollback aborts with ROLLBACK_CONFLICT if affected entities were edited after execution.
    #[serde(default)]
    pub force: bool,
}

/// Result of `rollback_operations`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RollbackResult {
    pub execution_id: String,
    pub rolled_back: bool,
    pub erased_created_handles: Vec<String>,
    pub restored_modified_handles: Vec<String>,
    pub restored_deleted_handles: Vec<String>,
    #[serde(default)]
    pub restored_layers: Vec<String>,
    #[serde(default)]
    pub removed_created_layers: Vec<String>,
    #[serde(default)]
    pub conflicts_overridden: Vec<String>,
    pub drawing_token_after: String,
    pub verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}

/// Assignment record for `assign_persistent_ids` (`KTS_DATA_ID` Xrecord in ExtensionDictionary).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AssignedPersistentId {
    pub handle: String,
    pub kts_object_id: String,
    pub persistent_id: String,
    pub newly_assigned: bool,
    #[serde(default)]
    pub reminted_from_duplicate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_kts_id: Option<String>,
}

/// Detected duplicate KTS_DATA_ID group (e.g., created by COPY, COPYCLIP, ARRAY, or INSERT+EXPLODE).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DuplicateKtsIdGroup {
    pub kts_object_id: String,
    pub preserved_handle: String,
    pub duplicate_handles: Vec<String>,
}

/// Result of `assign_persistent_ids`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AssignPersistentIdsResult {
    pub drawing_token_after: String,
    pub assignments: Vec<AssignedPersistentId>,
    #[serde(default)]
    pub duplicate_groups_found: Vec<DuplicateKtsIdGroup>,
    #[serde(default)]
    pub reminted_count: usize,
    #[serde(default)]
    pub timings: Option<StageTimings>,
}

/// Result of `inspect_block_definition`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InspectBlockDefinitionResult {
    pub drawing_token: String,
    pub block_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_reference_handle: Option<String>,
    pub transformed_to_wcs: bool,
    pub returned_count: usize,
    #[serde(default)]
    pub truncated: bool,
    pub entities: Vec<CadEntity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}

/// Paper Space Viewport descriptor inside a Layout.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ViewportInfo {
    pub handle: String,
    pub number: i32,
    pub center: crate::cad::Point3D,
    pub width: f64,
    pub height: f64,
    pub view_center: crate::cad::Point3D,
    pub view_height: f64,
    pub custom_scale: f64,
    pub locked: bool,
}

/// Paper Space or Model Space Layout summary.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayoutInfo {
    pub name: String,
    pub is_model_space: bool,
    pub is_active: bool,
    pub tab_order: i32,
    pub entity_count: u64,
    #[serde(default)]
    pub viewports: Vec<ViewportInfo>,
}

/// Result of `list_layouts`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListLayoutsResult {
    pub drawing_token: String,
    pub layouts: Vec<LayoutInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}

/// Result of `save_drawing`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SaveDrawingResult {
    pub saved_path: String,
    pub dwg_version: String,
    pub size_bytes: u64,
    pub saved_as_copy: bool,
    pub drawing_token_after: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}

/// Result of `capture_view` (direct PNG visual verification image exported via AutoCAD .NET).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CaptureViewResult {
    pub drawing_token: String,
    pub output_path: String,
    pub layout_name: String,
    pub width_px: u32,
    pub height_px: u32,
    pub size_bytes: u64,
    pub capture_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<crate::cad::BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
}
