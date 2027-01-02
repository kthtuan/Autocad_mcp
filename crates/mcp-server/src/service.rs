//! Core application service implementing all 17 v0.1 MCP tools with strict
//! 8-stage workflow enforcement (Inspect -> Analyze -> Recognize -> Plan ->
//! Preview -> Execute -> Verify -> Report).

use crate::idempotency::{
    compute_content_hash, compute_operations_hash, extract_drawing_id_from_token,
    normalize_idempotency_key, DurableOperationJournal, IdempotentOperationRecord, OperationState,
    ReconciliationStatus,
};
use crate::transport::BridgeTransport;
use geometry_core::{
    analyze_spatial_quality_with_options, check_entity_window_intersection_2d,
    check_point_to_entity_distance_2d, classify_ocs_normal, compute_bounds, detect_drawing_clusters,
    distance_2d, distance_3d, entity_area, entity_intersections_2d, entity_length, extend_line_2d,
    fillet_lines_2d, join_connected_lines_to_polylines, normalize_entity_texts, offset_arc_2d,
    offset_line_2d, offset_polyline_2d_with_side, polyline_has_bulge, split_line_at_point,
    trim_line_2d, DrawingClustersReport, GeometryVerificationAccuracy, OcsNormalKind, OffsetSide,
    SpatialQualityReport, DEFAULT_EPSILON,
};
use planner::{
    check_geometry_bounds_consistency, collect_referenced_handles,
    verify_arrayed_entity_positions, verify_block_definition_mutations, verify_execution_state,
    verify_mirrored_entity_positions, verify_modified_entity_positions, ExecutionReport,
    OperationPlan, PlanStatus, PlanStore, WorkflowStage,
};
use project_schema::{
    ArcSpec, ArrayEntitiesSpec, AssignPersistentIdsResult, BlockInsertSpec, BlocksResult,
    BoundingBox3D, BridgeRequest, CadEntity, CadOperation, CaptureViewResult, CircleSpec,
    CopyEntitySpec, CreateBlockDefinitionSpec, DimensionSpec, DrawingInfo,
    EditBlockDefinitionSpec, EntityGeometry, EntityKind, EntityModification, EntityQueryFilter,
    ErrorCode, ExecuteBatchParams, ExecuteBatchResult, ExecutionReceiptLookupResult,
    GetExecutionReceiptParams, HatchSpec, ImportBlockFromDwgSpec, InspectBlockDefinitionResult,
    InspectEntitiesResult,
    LayerMutationSpec, LayersResult, LineSpec, ListLayoutsResult, ListStylesResult, MLeaderSpec,
    MTextSpec, MirrorEntitySpec, OpenDrawingsResult, PermissionMode, Point3D, PolylineSpec,
    QueryEntitiesResult, RemoteStatusResult, RollbackParams, RollbackResult, SaveDrawingResult,
    SelectionResult, SplineSpec, StageTimings, StructuredError, TableSpec, TextSpec,
    BRIDGE_PROTOCOL_VERSION,
};
use recognition::{
    recognize_plan, rect_inside_space_polygon, run_full_dossier_search,
    validate_active_drawing_layout, validate_architectural_layout, ArchitecturalLayoutInput,
    ArchitecturalLayoutValidationReport, DossierDrawingScan, DossierSearchQuery,
    DossierSearchReport, RecognitionOptions, RecognitionReport,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use spatial_index::{SpatialEntry, SpatialIndex};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use uuid::Uuid;
use validation::{
    assess_operation_risk, validate_operations, LiveValidationContext, ValidationPolicy,
    ValidationReport,
};

/// Measurement output for a single CAD entity.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntityMeasurement {
    pub handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
}

/// Pairwise intersection points between two CAD entities.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntityIntersectionPair {
    pub handle_a: String,
    pub handle_b: String,
    pub points: Vec<Point3D>,
}

/// Result of `measure_geometry`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MeasureGeometryResult {
    pub drawing_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_distance_2d: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_distance_3d: Option<f64>,
    pub measurements: Vec<EntityMeasurement>,
    pub total_length: f64,
    pub total_area: f64,
    #[serde(default)]
    pub intersections: Vec<EntityIntersectionPair>,
}

/// Requested accuracy enforcement mode for `spatial_query`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpatialAccuracyMode {
    /// Return all 2D broad-phase candidates annotated with `verification_accuracy` (`exact` | `approximate` | `unsupported`).
    #[default]
    Any,
    /// Return narrow-phase verified hits (`exact` or `approximate`); exclude confirmed misses and `unsupported` shells.
    Verified,
    /// Strictly return ONLY analytical `exact` matches; NEVER return `approximate` (e.g., Ellipse, Spline, tilted Circle/Arc) or `unsupported` entities.
    ExactOnly,
}

/// Window query match distinguishing 2D AABB broad-phase from narrow-phase geometry verification.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpatialWindowMatch {
    pub handle: String,
    pub entity_type: project_schema::EntityKind,
    pub layer: String,
    pub bounds: BoundingBox3D,
    /// Always true for R-tree candidates whose 2D XY bounding box intersected the query window.
    pub bbox_intersects: bool,
    /// Narrow-phase 2D XY geometric intersection (`None` when `verification_accuracy == "unsupported"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_geometry_intersects: Option<bool>,
    /// Explicit accuracy tier: `"exact"`, `"approximate"`, or `"unsupported"`.
    pub verification_accuracy: GeometryVerificationAccuracy,
}

/// K-nearest match carrying both 2D AABB broad-phase distance and narrow-phase 2D Euclidean distance.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpatialNearestMatch {
    pub handle: String,
    pub entity_type: project_schema::EntityKind,
    pub layer: String,
    pub bounds: BoundingBox3D,
    pub bbox_distance: f64,
    /// Narrow-phase 2D Euclidean distance (`None` when `verification_accuracy == "unsupported"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_distance: Option<f64>,
    /// Explicit accuracy tier: `"exact"`, `"approximate"`, or `"unsupported"`.
    pub verification_accuracy: GeometryVerificationAccuracy,
}

/// Result of `spatial_query` (2D XY R-tree broad-phase + narrow-phase geometry verification).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpatialQueryResult {
    pub drawing_token: String,
    /// Explicitly documents index dimensionality ("2d_xy" — Z is ignored during R-tree indexing).
    pub index_dimensions: String,
    /// Effective accuracy filter applied to `window_matches` and `nearest_matches`.
    pub applied_accuracy_mode: SpatialAccuracyMode,
    pub indexed_entity_count: usize,
    /// Total matching entities available in AutoCAD before applying `max_entities` cap (or safety cap).
    pub total_available_entities: usize,
    /// True when the indexed dataset was capped/truncated by `max_entities`, frame budget, or safety cap.
    pub data_truncated: bool,
    /// Explicit disclosure warnings (e.g., partial/truncated read).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub broad_phase_window_count: usize,
    /// Count of window hits confirmed with `verification_accuracy == "exact"`.
    pub exact_window_match_count: usize,
    /// Count of window hits confirmed with `verification_accuracy == "approximate"` (e.g., Ellipse, Spline, Text).
    #[serde(default)]
    pub approximate_window_match_count: usize,
    /// Count of broad-phase window candidates whose entity type is `"unsupported"` by narrow-phase (e.g., BlockReference, Hatch).
    #[serde(default)]
    pub unsupported_window_match_count: usize,
    pub rtree_build_ms: f64,
    pub rtree_query_ms: f64,
    pub narrow_phase_ms: f64,
    #[serde(default)]
    pub window_matches: Vec<SpatialWindowMatch>,
    #[serde(default)]
    pub nearest_matches: Vec<SpatialNearestMatch>,
}

/// Result of `analyze_geometry_quality`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AnalyzeGeometryQualityResult {
    pub drawing_token: String,
    pub analyzed_entity_count: usize,
    pub total_available_entities: usize,
    pub data_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub analysis_ms: f64,
    pub report: SpatialQualityReport,
}

/// Pure geometric operation specification for `compute_geometry_operation`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GeometryOperationRequest {
    Offset {
        handle: String,
        distance: f64,
        /// Optional explicit offset side (`inward` | `outward` | `left` | `right`). For closed polylines, `inward`/`outward` uses signed polygon area regardless of CW/CCW vertex order.
        #[serde(default)]
        side: Option<OffsetSide>,
    },
    Trim {
        target_handle: String,
        cutting_handles: Vec<String>,
        keep_point: Point3D,
    },
    Extend {
        target_handle: String,
        boundary_handles: Vec<String>,
        #[serde(default = "default_true_flag")]
        extend_end: bool,
    },
    Split {
        handle: String,
        split_point: Point3D,
        #[serde(default = "default_tol")]
        tolerance: f64,
    },
    Join {
        handles: Vec<String>,
        #[serde(default = "default_tol")]
        tolerance: f64,
    },
    /// Exact 2D fillet between two non-parallel LINE handles (`radius = 0` creates a sharp corner; `radius > 0` trims/extends both LINEs in-place and adds a tangent ARC).
    Fillet {
        handle_a: String,
        handle_b: String,
        /// Fillet radius in drawing units (`>= 0.0`).
        radius: f64,
        #[serde(default)]
        pick_point_a: Option<Point3D>,
        #[serde(default)]
        pick_point_b: Option<Point3D>,
    },
}

fn default_true_flag() -> bool {
    true
}

fn default_tol() -> f64 {
    1e-2
}

/// Output of `compute_geometry_operation` (ready to pass to `plan_operations` or `apply_geometry_operation`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GeometryOperationResult {
    pub drawing_token: String,
    pub operation: String,
    pub succeeded: bool,
    pub summary: String,
    #[serde(default)]
    pub resulting_lines: Vec<LineSpec>,
    #[serde(default)]
    pub resulting_polylines: Vec<PolylineSpec>,
    #[serde(default)]
    pub resulting_arcs: Vec<ArcSpec>,
    /// In-place entity modifications (preserving Handle, XDATA, and KTS_DATA_ID) for Trim/Extend/Fillet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resulting_modifications: Vec<EntityModification>,
    /// Ready-to-plan typed `CadOperation` batch produced by this computation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned_operations: Vec<CadOperation>,
    /// Published support matrix declaring exact supported vs unsupported entity types (LINE, ARC, LWPOLYLINE, bulge).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_matrix: Option<serde_json::Value>,
}

/// Unified response for direct write convenience tools (`create_lines`,
/// `create_polylines`, `create_circles`, `modify_entities`, `delete_entities`)
/// supporting both `dry_run: true` (returns `OperationPlan`) and live execution
/// (returns `ExecutionReport`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DirectMutationOutcome {
    DryRun { plan: OperationPlan },
    Executed { report: ExecutionReport },
}

/// Cached ModelSpace entity snapshot keyed by `(drawing_token, expand_blocks, max_block_depth)`.
/// Automatically invalidated whenever `drawing_token` changes (edit, undo, redo, or tab switch).
#[derive(Clone)]
struct CachedEntitySnapshot {
    drawing_token: String,
    expand_blocks: bool,
    max_block_depth: u8,
    entities: Vec<CadEntity>,
    total_available_entities: usize,
    truncated_by_safety_cap: bool,
}

struct FetchedAnalysisEntities {
    drawing_token: String,
    entities: Vec<CadEntity>,
    total_available_entities: usize,
    data_truncated: bool,
    warnings: Vec<String>,
}

/// Thread-safe application service orchestrating validation, planning,
/// bridge IPC, post-execution verification, and rollback.
#[derive(Clone)]
pub struct AutoCadMcpService {
    transport: Arc<dyn BridgeTransport>,
    plans: Arc<PlanStore>,
    journal: Arc<DurableOperationJournal>,
    policy: ValidationPolicy,
    default_timeout_ms: u64,
    snapshot_cache: Arc<RwLock<Option<CachedEntitySnapshot>>>,
}

impl AutoCadMcpService {
    pub fn new(transport: Arc<dyn BridgeTransport>, policy: ValidationPolicy) -> Self {
        let journal = Arc::new(DurableOperationJournal::from_env(transport.is_simulated()));
        Self {
            transport,
            plans: Arc::new(PlanStore::new()),
            journal,
            policy,
            default_timeout_ms: 15_000,
            snapshot_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_journal(
        transport: Arc<dyn BridgeTransport>,
        policy: ValidationPolicy,
        journal: DurableOperationJournal,
    ) -> Self {
        Self {
            transport,
            plans: Arc::new(PlanStore::new()),
            journal: Arc::new(journal),
            policy,
            default_timeout_ms: 15_000,
            snapshot_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_journal_dir(
        transport: Arc<dyn BridgeTransport>,
        policy: ValidationPolicy,
        journal_dir: &std::path::Path,
    ) -> Result<Self, StructuredError> {
        let journal = Arc::new(DurableOperationJournal::from_dir(journal_dir)?);
        Ok(Self {
            transport,
            plans: Arc::new(PlanStore::new()),
            journal,
            policy,
            default_timeout_ms: 15_000,
            snapshot_cache: Arc::new(RwLock::new(None)),
        })
    }

    pub fn operation_journal(&self) -> &Arc<DurableOperationJournal> {
        &self.journal
    }

    async fn bridge_call_timed<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: serde_json::Value,
        timeout_ms: Option<u64>,
    ) -> Result<(T, StageTimings), StructuredError> {
        let req = BridgeRequest::new(method, params, timeout_ms.unwrap_or(self.default_timeout_ms));
        let expected_request_id = req.request_id.clone();
        let t_ipc_start = Instant::now();
        let resp = self.transport.call(req).await?;
        let wall_ms = t_ipc_start.elapsed().as_secs_f64() * 1000.0;

        if resp.protocol_version != BRIDGE_PROTOCOL_VERSION {
            return Err(StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!(
                    "Bridge protocol version mismatch: server={}, bridge={}.",
                    BRIDGE_PROTOCOL_VERSION, resp.protocol_version
                ),
            ));
        }
        if resp.request_id != expected_request_id {
            return Err(StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!(
                    "Bridge response request_id mismatch: expected={}, got={}.",
                    expected_request_id, resp.request_id
                ),
            ));
        }

        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Bridge method '{method}' failed without error details."),
                )
            }));
        }
        let val = resp.result.ok_or_else(|| {
            StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!("Bridge method '{method}' returned ok=true with null result."),
            )
        })?;
        let t_rust_start = Instant::now();
        let parsed: T = serde_json::from_value(val).map_err(|e| {
            StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!("Failed decoding '{method}' response: {e}"),
            )
        })?;
        let rust_decode_ms = t_rust_start.elapsed().as_secs_f64() * 1000.0;

        let mut timings = resp.timings.unwrap_or_default();
        if timings.bridge_total_ms <= 0.0 {
            timings.bridge_total_ms = resp.duration_ms as f64;
        }
        // Strictly disjoint accounting:
        // - bridge_total_ms covers bridge request read + dispatch wait + AutoCAD API + JSON serialize.
        // - ipc_roundtrip_ms = max(0, client_wall_ms - bridge_total_ms) covers pure OS pipe I/O + scheduling.
        // - rust_processing_ms covers Rust JSON decode + validation/post-processing.
        // - total_tool_wall_ms = wall_ms + rust_decode_ms (non-overlapping total).
        timings.ipc_roundtrip_ms = (wall_ms - timings.bridge_total_ms).max(0.0);
        timings.rust_processing_ms += rust_decode_ms;
        timings.total_tool_wall_ms = wall_ms + rust_decode_ms;

        Ok((parsed, timings))
    }

    async fn bridge_call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: serde_json::Value,
        timeout_ms: Option<u64>,
    ) -> Result<T, StructuredError> {
        self.bridge_call_timed(method, params, timeout_ms)
            .await
            .map(|(v, _)| v)
    }

    // -------------------------------------------------------------------------
    // 1..8 Read / Inspection Tools
    // -------------------------------------------------------------------------

    pub async fn remote_status(&self) -> Result<RemoteStatusResult, StructuredError> {
        let server_version = Some(env!("CARGO_PKG_VERSION").to_string());
        let server_git_commit = Some(env!("MCP_BUILD_GIT_COMMIT").to_string());
        let server_git_tree_state = Some(env!("MCP_BUILD_GIT_TREE_STATE").to_string());
        match self
            .bridge_call::<RemoteStatusResult>("remote_status", serde_json::json!({}), Some(5_000))
            .await
        {
            Ok(mut status) => {
                // Effective permission mode is the strictest between server policy and bridge.
                if self.policy.permission_mode == PermissionMode::ReadOnly {
                    status.permission_mode = PermissionMode::ReadOnly;
                }
                status.server_version = server_version.clone();
                status.server_git_commit = server_git_commit.clone();
                status.server_git_tree_state = server_git_tree_state.clone();
                let mut mismatch_reasons = Vec::new();
                if !status.simulated {
                    if let (Some(sc), Some(bc)) = (&server_git_commit, &status.bridge_git_commit) {
                        if !sc.is_empty() && !bc.is_empty() && sc != "unknown" && bc != "unknown" && sc != bc {
                            mismatch_reasons.push(format!(
                                "commit skew (server={} vs bridge={})",
                                &sc[..sc.len().min(7)],
                                &bc[..bc.len().min(7)]
                            ));
                        }
                    }
                    if let Some(sv) = &server_version {
                        if status.bridge_version != *sv {
                            mismatch_reasons.push(format!(
                                "version skew (server={} vs bridge={})",
                                sv, status.bridge_version
                            ));
                        }
                    }
                    if let (Some(st), Some(bt)) = (&server_git_tree_state, &status.bridge_git_tree_state) {
                        let s_clean = st == "clean";
                        let b_clean = bt == "clean";
                        if s_clean != b_clean {
                            mismatch_reasons.push(format!("tree state skew (server={st} vs bridge={bt})"));
                        }
                    }
                }
                status.version_mismatch = !mismatch_reasons.is_empty();
                status.version_warning = if mismatch_reasons.is_empty() {
                    None
                } else {
                    Some(format!(
                        "Server and AutoCAD Bridge are out of sync: {}. Close AutoCAD and AI MCP clients, then re-run scripts/install-autocad-mcp.ps1.",
                        mismatch_reasons.join("; ")
                    ))
                };
                Ok(status)
            }
            Err(err) if err.code == ErrorCode::BridgeOffline => Ok(RemoteStatusResult {
                connected: false,
                bridge_version: "offline".into(),
                protocol_version: BRIDGE_PROTOCOL_VERSION,
                autocad_version: "unknown".into(),
                autocad_product: "AutoCAD (Bridge Offline)".into(),
                pipe_name: self.transport.endpoint_name(),
                permission_mode: self.policy.permission_mode,
                open_drawing_count: 0,
                active_drawing_name: None,
                supported_methods: vec![],
                capabilities: vec![],
                simulated: self.transport.is_simulated(),
                server_version,
                server_git_commit,
                server_git_tree_state,
                bridge_git_commit: None,
                bridge_git_tree_state: None,
                version_mismatch: false,
                version_warning: None,
            }),
            Err(e) => Err(e),
        }
    }

    pub async fn drawing_info(&self) -> Result<DrawingInfo, StructuredError> {
        self.bridge_call("drawing_info", serde_json::json!({}), None)
            .await
    }

    pub async fn list_open_drawings(&self) -> Result<OpenDrawingsResult, StructuredError> {
        self.bridge_call("list_open_drawings", serde_json::json!({}), None)
            .await
    }

    pub async fn get_selection(&self) -> Result<SelectionResult, StructuredError> {
        let mut res: SelectionResult = self
            .bridge_call("get_selection", serde_json::json!({}), None)
            .await?;
        for e in &mut res.entities {
            normalize_entity_texts(e);
        }
        Ok(res)
    }

    pub async fn inspect_entities(
        &self,
        handles: Vec<String>,
    ) -> Result<InspectEntitiesResult, StructuredError> {
        if handles.is_empty() || handles.len() > 200 {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "inspect_entities requires between 1 and 200 handles.",
            ));
        }
        let mut res: InspectEntitiesResult = self
            .bridge_call(
                "inspect_entities",
                serde_json::json!({ "handles": handles }),
                None,
            )
            .await?;
        for e in &mut res.entities {
            normalize_entity_texts(e);
        }
        Ok(res)
    }

    pub async fn query_entities(
        &self,
        mut filter: EntityQueryFilter,
    ) -> Result<QueryEntitiesResult, StructuredError> {
        // Resolve cursor ("offset:<n>" or "idx:<n>") into explicit offset if provided
        if let Some(cur) = &filter.cursor {
            if let Some(rest) = cur
                .strip_prefix("offset:")
                .or_else(|| cur.strip_prefix("idx:"))
            {
                if let Ok(parsed_offset) = rest.parse::<usize>() {
                    filter.offset = parsed_offset;
                } else {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!("Invalid pagination cursor '{cur}'."),
                    ));
                }
            } else {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!("Unsupported pagination cursor format '{cur}'."),
                ));
            }
        }
        if filter.limit == 0 {
            filter.limit = 200;
        }
        filter.limit = filter.limit.min(5000);
        // Default soft page budget = 8 MiB (safely below 32 MiB hard frame ceiling)
        let budget = filter
            .max_response_bytes
            .unwrap_or(8 * 1024 * 1024)
            .clamp(64 * 1024, 24 * 1024 * 1024);
        filter.max_response_bytes = Some(budget);

        let params = serde_json::to_value(&filter).map_err(|e| {
            StructuredError::new(ErrorCode::InvalidParameters, format!("Invalid filter: {e}"))
        })?;
        let (mut res, timings): (QueryEntitiesResult, StageTimings) = self
            .bridge_call_timed("query_entities", params, Some(60_000))
            .await?;
        for e in &mut res.entities {
            normalize_entity_texts(e);
        }
        res.timings = Some(timings);
        Ok(res)
    }

    pub async fn list_layers(&self) -> Result<LayersResult, StructuredError> {
        self.bridge_call("list_layers", serde_json::json!({}), None)
            .await
    }

    pub async fn list_blocks(&self) -> Result<BlocksResult, StructuredError> {
        self.bridge_call("list_blocks", serde_json::json!({}), None)
            .await
    }

    pub async fn list_styles(&self) -> Result<ListStylesResult, StructuredError> {
        let (mut res, timings): (ListStylesResult, StageTimings) = self
            .bridge_call_timed("list_styles", serde_json::json!({}), None)
            .await?;
        res.timings = Some(timings);
        Ok(res)
    }

    pub async fn copy_entities(
        &self,
        drawing_token: Option<String>,
        copies: Vec<CopyEntitySpec>,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct copy_entities",
            CadOperation::CopyEntities { copies },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn mirror_entities(
        &self,
        drawing_token: Option<String>,
        mirrors: Vec<MirrorEntitySpec>,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct mirror_entities",
            CadOperation::MirrorEntities { mirrors },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn array_entities(
        &self,
        drawing_token: Option<String>,
        array: ArrayEntitiesSpec,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct array_entities",
            CadOperation::ArrayEntities { array },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn create_block_definition(
        &self,
        drawing_token: Option<String>,
        block: CreateBlockDefinitionSpec,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct create_block_definition",
            CadOperation::CreateBlockDefinition { block },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn edit_block_definition(
        &self,
        drawing_token: Option<String>,
        block: EditBlockDefinitionSpec,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct edit_block_definition",
            CadOperation::EditBlockDefinition { block },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn inspect_external_dwg_blocks(
        &self,
        source_dwg_path: String,
        filter: Option<String>,
        limit: Option<usize>,
    ) -> Result<serde_json::Value, StructuredError> {
        let params = serde_json::json!({
            "source_dwg_path": source_dwg_path,
            "filter": filter,
            "limit": limit.unwrap_or(100).clamp(1, 500),
        });
        let resp: serde_json::Value = self
            .bridge_call("inspect_external_dwg_blocks", params, Some(30_000))
            .await?;
        Ok(resp)
    }

    pub async fn create_wall_chain(
        &self,
        drawing_token: Option<String>,
        points: Vec<Point3D>,
        thickness_mm: f64,
        alignment: geometry_core::WallAlignment,
        closed: bool,
        layer: Option<String>,
        miter_limit: Option<f64>,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<serde_json::Value, StructuredError> {
        let geom = geometry_core::build_wall_chain(
            &points,
            thickness_mm,
            alignment,
            closed,
            layer,
            miter_limit.unwrap_or(3.0),
        )
        .map_err(|msg| StructuredError::new(ErrorCode::InvalidGeometry, msg))?;

        let ops = vec![CadOperation::CreatePolylines {
            polylines: geom.wall_polylines.clone(),
        }];
        let outcome = self
            .run_direct_batch_idempotent(
                drawing_token,
                &format!(
                    "create_wall_chain ({:.0}mm on {})",
                    thickness_mm, geom.resolved_layer
                ),
                ops,
                dry_run,
                confirm_high_risk,
                idempotency_key,
            )
            .await?;

        Ok(serde_json::json!({
            "geometry_summary": {
                "resolved_layer": geom.resolved_layer,
                "polyline_count": geom.wall_polylines.len(),
                "total_centerline_length_mm": geom.total_centerline_length_mm,
                "estimated_wall_area_m2": geom.estimated_wall_area_m2,
                "warnings": geom.warnings,
            },
            "outcome": outcome,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn place_opening_in_wall(
        &self,
        drawing_token: Option<String>,
        wall_handle: String,
        offset_along_wall_mm: f64,
        offset_mode: geometry_core::OpeningOffsetMode,
        opening_width_mm: f64,
        opening_kind: geometry_core::DraftOpeningKind,
        swing_side: geometry_core::OpeningSwingSide,
        hinge_end: geometry_core::OpeningHingeEnd,
        block_name: Option<String>,
        block_nominal_width_mm: Option<f64>,
        mark: Option<String>,
        min_pier_mm: Option<f64>,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<serde_json::Value, StructuredError> {
        let insp = self.inspect_entities(vec![wall_handle.clone()]).await?;
        let ent = insp.entities.into_iter().next().ok_or_else(|| {
            StructuredError::new(
                ErrorCode::HandleNotFound,
                format!("Host wall handle '{wall_handle}' was not found."),
            )
            .with_handle(wall_handle.clone())
        })?;
        if ent.is_from_xref {
            return Err(StructuredError::new(
                ErrorCode::XrefReadOnly,
                format!("Host wall '{wall_handle}' belongs to a read-only Xref."),
            )
            .with_handle(wall_handle));
        }
        if ent.is_on_locked_layer {
            return Err(StructuredError::new(
                ErrorCode::LayerLocked,
                format!("Host wall '{wall_handle}' resides on locked layer '{}'.", ent.layer),
            )
            .with_handle(wall_handle)
            .with_layer(ent.layer));
        }
        let (verts, elev) = match ent.geometry {
            project_schema::EntityGeometry::Polyline {
                vertices,
                closed: true,
                elevation,
                ..
            } => (vertices, elevation),
            _ => {
                return Err(StructuredError::new(
                    ErrorCode::InvalidGeometry,
                    format!(
                        "Host wall '{wall_handle}' must be a closed rectangular LWPOLYLINE (got {:?}).",
                        ent.entity_type
                    ),
                )
                .with_handle(wall_handle));
            }
        };

        let split = geometry_core::split_wall_for_opening(
            &verts,
            elev,
            &ent.layer,
            offset_along_wall_mm,
            offset_mode,
            opening_width_mm,
            opening_kind,
            swing_side,
            hinge_end,
            block_name,
            block_nominal_width_mm,
            mark,
            min_pier_mm.unwrap_or(100.0),
        )
        .map_err(|msg| {
            StructuredError::new(ErrorCode::InvalidGeometry, msg).with_handle(wall_handle.clone())
        })?;

        let mut ops: Vec<CadOperation> = Vec::new();
        // 1. Delete unbroken host wall (atomically restored on rollback!)
        ops.push(CadOperation::DeleteEntities {
            handles: vec![wall_handle.clone()],
        });
        // 2. Create left/right piers + opening frame/leaf polylines
        let mut all_polys = split.pier_polylines.clone();
        all_polys.extend(split.opening_polylines.clone());
        if !all_polys.is_empty() {
            ops.push(CadOperation::CreatePolylines { polylines: all_polys });
        }
        if !split.opening_lines.is_empty() {
            ops.push(CadOperation::CreateLines {
                lines: split.opening_lines.clone(),
            });
        }
        if !split.opening_arcs.is_empty() {
            ops.push(CadOperation::CreateArcs {
                arcs: split.opening_arcs.clone(),
            });
        }
        if let Some(blk) = split.opening_block.clone() {
            ops.push(CadOperation::InsertBlocks { blocks: vec![blk] });
        }
        if let Some(txt) = split.mark_text.clone() {
            ops.push(CadOperation::CreateTexts { texts: vec![txt] });
        }

        let outcome = self
            .run_direct_batch_idempotent(
                drawing_token,
                &format!(
                    "place_opening_in_wall ({:?} {:.0}mm in {})",
                    opening_kind, opening_width_mm, wall_handle
                ),
                ops,
                dry_run,
                confirm_high_risk,
                idempotency_key,
            )
            .await?;

        Ok(serde_json::json!({
            "opening_summary": {
                "host_wall_handle": wall_handle,
                "wall_length_mm": split.wall_length_mm,
                "wall_thickness_mm": split.wall_thickness_mm,
                "wall_angle_deg": split.wall_angle_rad.to_degrees(),
                "gap_start_mm": split.gap_start_mm,
                "gap_end_mm": split.gap_end_mm,
                "jamb_start_center": split.jamb_start_center,
                "jamb_end_center": split.jamb_end_center,
                "pier_count": split.pier_polylines.len(),
                "warnings": split.warnings,
            },
            "outcome": outcome,
        }))
    }

    pub async fn import_block_from_dwg(
        &self,
        drawing_token: Option<String>,
        import: ImportBlockFromDwgSpec,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            "Direct import_block_from_dwg",
            CadOperation::ImportBlockFromDwg { import },
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn validate_architectural_layout_tool(
        &self,
        proposed_layout: Option<ArchitecturalLayoutInput>,
        from_active_drawing: bool,
        window: Option<BoundingBox3D>,
        layers: Option<Vec<String>>,
        max_entities: usize,
    ) -> Result<ArchitecturalLayoutValidationReport, StructuredError> {
        if let Some(layout) = proposed_layout {
            return Ok(validate_architectural_layout(&layout, "proposed_layout"));
        }
        if !from_active_drawing {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "validate_architectural_layout requires either 'proposed_layout' or 'from_active_drawing: true'.",
            ));
        }
        let info = self.drawing_info().await?;
        let top = self
            .fetch_entities_for_analysis(layers.clone(), window, max_entities, false, None)
            .await?;
        let expanded = self
            .fetch_entities_for_analysis(layers, window, max_entities, true, Some(3))
            .await?;
        let opts = RecognitionOptions {
            source_drawing_name: info.name,
            drawing_id: info.drawing_id,
            drawing_revision: info.drawing_token,
            units: info.units,
            scope_window: window,
            ..Default::default()
        };
        Ok(validate_active_drawing_layout(&top.entities, &expanded.entities, &opts))
    }

    // -------------------------------------------------------------------------
    // Live Context Inspection Helper (Stages 1-3)
    // -------------------------------------------------------------------------

    async fn build_live_validation_context(
        &self,
        operations: &[CadOperation],
    ) -> Result<(String, LiveValidationContext), StructuredError> {
        let layers_res = self.list_layers().await?;
        let mut layers = HashMap::with_capacity(layers_res.layers.len());
        for layer in layers_res.layers {
            layers.insert(layer.name.to_lowercase(), layer);
        }

        let referenced = collect_referenced_handles(operations);
        let mut target_entities = HashMap::new();
        if !referenced.is_empty() {
            // Chunk inspection by 200 handles
            for chunk in referenced.chunks(200) {
                let inspected = self.inspect_entities(chunk.to_vec()).await?;
                for entity in inspected.entities {
                    target_entities.insert(entity.handle.to_uppercase(), entity);
                }
            }
        }

        let needs_blocks = operations.iter().any(|op| {
            matches!(
                op,
                CadOperation::CreateBlockDefinition { .. }
                    | CadOperation::EditBlockDefinition { .. }
                    | CadOperation::ImportBlockFromDwg { .. }
                    | CadOperation::InsertBlocks { .. }
            )
        });
        let mut blocks = HashMap::new();
        if needs_blocks {
            let blk_res = self.list_blocks().await?;
            for b in blk_res.blocks {
                blocks.insert(b.name.trim().to_lowercase(), b);
            }
        }

        // For EditBlockDefinition, snapshot pre-existing ModelSpace BlockReferences of target block(s)
        // so post-execution verification proves position, scale, rotation, layer, and attribute preservation.
        let edited_block_names: std::collections::HashSet<String> = operations
            .iter()
            .filter_map(|op| match op {
                CadOperation::EditBlockDefinition { block } => {
                    Some(block.name.trim().to_lowercase())
                }
                _ => None,
            })
            .collect();
        if !edited_block_names.is_empty() {
            let mut offset = 0usize;
            loop {
                let page = self
                    .query_entities(EntityQueryFilter {
                        entity_types: Some(vec![EntityKind::BlockReference]),
                        layers: None,
                        window: None,
                        space: None,
                        limit: 500,
                        offset,
                        cursor: None,
                        max_response_bytes: None,
                        expand_blocks: false,
                        max_block_depth: None,
                    })
                    .await?;
                for ent in page.entities {
                    if let EntityGeometry::BlockReference { block_name, .. } = &ent.geometry {
                        if edited_block_names.contains(&block_name.trim().to_lowercase()) {
                            target_entities.insert(ent.handle.to_uppercase(), ent);
                        }
                    }
                }
                if !page.has_more || offset >= 5000 {
                    break;
                }
                offset = page.next_offset.unwrap_or(offset + 500);
            }
        }

        Ok((
            layers_res.drawing_token,
            LiveValidationContext {
                layers,
                target_entities,
                blocks,
            },
        ))
    }

    // -------------------------------------------------------------------------
    // 9..12 Workflow Tools: validate / plan / execute / rollback
    // -------------------------------------------------------------------------

    pub async fn validate_operations_tool(
        &self,
        plan_id: Option<String>,
        operations: Option<Vec<CadOperation>>,
        check_live_drawing: bool,
    ) -> Result<ValidationReport, StructuredError> {
        let ops = match (plan_id, operations) {
            (Some(pid), _) => self.plans.get_plan(&pid)?.operations,
            (None, Some(ops)) => ops,
            (None, None) => {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Provide either plan_id or operations to validate.",
                ));
            }
        };

        if check_live_drawing {
            let (_token, live_ctx) = self.build_live_validation_context(&ops).await?;
            Ok(validate_operations(&ops, &self.policy, Some(&live_ctx)))
        } else {
            Ok(validate_operations(&ops, &self.policy, None))
        }
    }

    pub async fn plan_operations(
        &self,
        drawing_token: Option<String>,
        description: Option<String>,
        operations: Vec<CadOperation>,
    ) -> Result<OperationPlan, StructuredError> {
        let (live_token, live_ctx) = self.build_live_validation_context(&operations).await?;
        if let Some(expected) = &drawing_token {
            if expected != &live_token {
                return Err(StructuredError::new(
                    ErrorCode::DrawingTokenMismatch,
                    format!(
                        "Provided drawing_token '{}' does not match active drawing '{}'. Call drawing_info first.",
                        expected, live_token
                    ),
                ));
            }
        }
        let report = validate_operations(&operations, &self.policy, Some(&live_ctx));
        let risk = assess_operation_risk(&operations, &self.policy, Some(&live_ctx));
        let plan = self.plans.create_plan_with_context(
            live_token,
            description,
            operations,
            risk,
            report,
            Some(&live_ctx),
        );
        Ok(plan)
    }

    fn is_definitely_pre_commit_error(code: ErrorCode) -> bool {
        matches!(
            code,
            ErrorCode::NoActiveDrawing
                | ErrorCode::DrawingNotFound
                | ErrorCode::DrawingTokenMismatch
                | ErrorCode::LayerLocked
                | ErrorCode::LayerFrozen
                | ErrorCode::XrefReadOnly
                | ErrorCode::HandleNotFound
                | ErrorCode::InvalidGeometry
                | ErrorCode::InvalidParameters
                | ErrorCode::PermissionDenied
                | ErrorCode::HighRiskConfirmationRequired
                | ErrorCode::TransactionFailed
                | ErrorCode::NoSafeTableLocation
                | ErrorCode::PlacementCollision
                | ErrorCode::UnsupportedSpace
                | ErrorCode::IdempotencyConflict
        )
    }

    async fn verify_batch_and_build_report(
        &self,
        plan_id: String,
        batch_res: ExecuteBatchResult,
        mut timings: Option<StageTimings>,
        warnings: Vec<String>,
        idempotency_key: Option<String>,
        content_hash: Option<String>,
        idempotent_replay: bool,
        persisted_to_disk: bool,
        persisted_path: Option<String>,
        operations: Option<&[CadOperation]>,
        pre_entities: Option<&HashMap<String, CadEntity>>,
    ) -> Result<ExecutionReport, StructuredError> {
        let mut all_touched: Vec<String> = Vec::new();
        all_touched.extend(batch_res.created_handles.iter().cloned());
        all_touched.extend(batch_res.modified_handles.iter().cloned());
        all_touched.extend(batch_res.deleted_handles.iter().cloned());

        let mut verified_entities = Vec::new();
        let mut missing_handles = Vec::new();
        for chunk in all_touched.chunks(200) {
            let inspect = self.inspect_entities(chunk.to_vec()).await?;
            verified_entities.extend(inspect.entities);
            missing_handles.extend(inspect.missing_handles);
        }

        let t_verify_rust = Instant::now();
        let mut verification =
            verify_execution_state(&batch_res, &verified_entities, &missing_handles);
        if let Some(ops) = operations {
            if let Some(pre) = pre_entities {
                let mirror_errs =
                    verify_mirrored_entity_positions(ops, &batch_res, pre, &verified_entities);
                if !mirror_errs.is_empty() {
                    verification.discrepancies.extend(mirror_errs);
                    verification.verified = false;
                }
                let array_errs =
                    verify_arrayed_entity_positions(ops, &batch_res, pre, &verified_entities);
                if !array_errs.is_empty() {
                    verification.discrepancies.extend(array_errs);
                    verification.verified = false;
                }
            }
            let mod_errs = verify_modified_entity_positions(ops, &verified_entities);
            if !mod_errs.is_empty() {
                verification.discrepancies.extend(mod_errs);
                verification.verified = false;
            }
            let has_block_def_ops = ops.iter().any(|op| {
                matches!(
                    op,
                    CadOperation::CreateBlockDefinition { .. }
                        | CadOperation::EditBlockDefinition { .. }
                        | CadOperation::ImportBlockFromDwg { .. }
                )
            });
            if has_block_def_ops {
                let live_blocks = self.list_blocks().await?;
                let empty_pre = HashMap::new();
                let pre_ref = pre_entities.unwrap_or(&empty_pre);
                let blk_errs = verify_block_definition_mutations(
                    ops,
                    &batch_res,
                    &live_blocks.blocks,
                    pre_ref,
                    &verified_entities,
                );
                if !blk_errs.is_empty() {
                    verification.discrepancies.extend(blk_errs);
                    verification.verified = false;
                }
            }
        }
        if !batch_res.created_layers.is_empty() || !batch_res.modified_layers.is_empty() {
            let live_layers = self.list_layers().await?;
            let live_names: std::collections::HashSet<String> = live_layers
                .layers
                .iter()
                .map(|l| l.name.to_lowercase())
                .collect();
            for l in batch_res
                .created_layers
                .iter()
                .chain(batch_res.modified_layers.iter())
            {
                if !live_names.contains(&l.to_lowercase()) {
                    verification.discrepancies.push(format!(
                        "Layer '{l}' was not found during post-execution verification."
                    ));
                    verification.verified = false;
                }
            }
        }
        if let Some(t) = &mut timings {
            t.rust_processing_ms += t_verify_rust.elapsed().as_secs_f64() * 1000.0;
        }

        if !verification.verified {
            return Err(StructuredError::new(
                ErrorCode::VerificationFailed,
                format!(
                    "Post-execution verification failed: {}",
                    verification.discrepancies.join("; ")
                ),
            )
            .with_details(serde_json::to_value(&verification).unwrap_or_default()));
        }

        let mut merged_warnings = warnings;
        for bw in &batch_res.warnings {
            if !merged_warnings.iter().any(|w| w == bw) {
                merged_warnings.push(bw.clone());
            }
        }

        let committed_in_cad_session = batch_res.transaction_committed || batch_res.committed_in_cad_session;
        Ok(ExecutionReport {
            plan_id,
            execution_id: batch_res.execution_id,
            completed_stages: vec![
                WorkflowStage::Inspect,
                WorkflowStage::Analyze,
                WorkflowStage::Recognize,
                WorkflowStage::Plan,
                WorkflowStage::Preview,
                WorkflowStage::Execute,
                WorkflowStage::Verify,
                WorkflowStage::Report,
            ],
            success: true,
            transaction_committed: batch_res.transaction_committed,
            rollback_available: batch_res.rollback_available,
            drawing_token_before: batch_res.drawing_token_before,
            drawing_token_after: batch_res.drawing_token_after,
            created_handles: batch_res.created_handles,
            modified_handles: batch_res.modified_handles,
            deleted_handles: batch_res.deleted_handles,
            created_layers: batch_res.created_layers,
            modified_layers: batch_res.modified_layers,
            removed_layers: batch_res.removed_layers,
            created_blocks: batch_res.created_blocks,
            modified_blocks: batch_res.modified_blocks,
            handle_mappings: batch_res.handle_mappings,
            verification,
            verified_entities,
            warnings: merged_warnings,
            timings,
            idempotency_key: idempotency_key.or(batch_res.idempotency_key),
            content_hash: content_hash.or(batch_res.content_hash),
            idempotent_replay: idempotent_replay || batch_res.idempotent_replay,
            committed_in_cad_session,
            persisted_to_disk: persisted_to_disk || batch_res.persisted_to_disk,
            persisted_path,
        })
    }

    async fn query_bridge_receipt(
        &self,
        idempotency_key: Option<String>,
        execution_id: Option<String>,
        content_hash: Option<String>,
        drawing_id: Option<String>,
    ) -> Result<ExecutionReceiptLookupResult, StructuredError> {
        let params = GetExecutionReceiptParams {
            idempotency_key,
            execution_id,
            content_hash,
            drawing_id,
        };
        self.bridge_call(
            "get_execution_receipt",
            serde_json::to_value(&params).unwrap(),
            Some(10_000),
        )
        .await
    }

    /// Read-only reconciliation of a previously uncertain write operation against Bridge receipts
    /// and live AutoCAD entities. NEVER sends a new write command to AutoCAD.
    pub async fn reconcile_operation(
        &self,
        idempotency_key: &str,
    ) -> Result<ReconciliationStatus, StructuredError> {
        let key = normalize_idempotency_key(idempotency_key)?;
        // Refresh from shared disk journal when healthy so a second server process can reconcile cleanly
        if !self.journal.is_write_blocked() {
            if let Ok(_xp_guard) = self.journal.acquire_cross_process_lock().await {
                let _ = self.journal.reload_from_disk();
            }
        }
        let Some(mut rec) = self.journal.get(&key) else {
            // Check bridge directly in case server journal was cleaned or moved
            let lookup = self
                .query_bridge_receipt(Some(key.clone()), None, None, None)
                .await?;
            return Ok(ReconciliationStatus {
                idempotency_key: key,
                execution_id: lookup
                    .batch_result
                    .as_ref()
                    .map(|b| b.execution_id.clone())
                    .unwrap_or_default(),
                drawing_id: lookup.current_drawing_id.unwrap_or_default(),
                state: if lookup.found {
                    if lookup.rolled_back {
                        OperationState::RolledBack
                    } else {
                        OperationState::CommittedInSession
                    }
                } else if lookup.in_flight {
                    OperationState::InFlight
                } else {
                    OperationState::FailedPreCommit
                },
                committed_in_cad_session: lookup.committed_in_cad_session,
                persisted_to_disk: lookup.persisted_to_disk,
                persisted_path: None,
                scope_locked: lookup.in_flight,
                receipt_source: lookup.source,
                message: lookup.notes,
                batch_result: lookup.batch_result,
            });
        };

        let lock = self.journal.drawing_write_mutex(&rec.drawing_id);
        let _guard = lock.lock().await;
        if let Some(fresh) = self.journal.get(&key) {
            rec = fresh;
        }

        if rec.state == OperationState::CommittedInSession {
            return Ok(ReconciliationStatus {
                idempotency_key: rec.idempotency_key,
                execution_id: rec.execution_id,
                drawing_id: rec.drawing_id,
                state: rec.state,
                committed_in_cad_session: rec.committed_in_cad_session,
                persisted_to_disk: rec.persisted_to_disk,
                persisted_path: rec.persisted_path,
                scope_locked: false,
                receipt_source: Some("server_journal".into()),
                message: Some("Already verified committed in CAD session.".into()),
                batch_result: rec.batch_result,
            });
        }

        if rec.state == OperationState::RolledBack || rec.state == OperationState::FailedPreCommit {
            return Ok(ReconciliationStatus {
                idempotency_key: rec.idempotency_key,
                execution_id: rec.execution_id,
                drawing_id: rec.drawing_id,
                state: rec.state,
                committed_in_cad_session: false,
                persisted_to_disk: false,
                persisted_path: rec.persisted_path,
                scope_locked: false,
                receipt_source: Some("server_journal".into()),
                message: rec.last_error,
                batch_result: rec.batch_result,
            });
        }

        // UncertainPendingReconciliation / InFlight: query Bridge read-only receipt + verify live entities
        let lookup = self
            .query_bridge_receipt(
                Some(rec.idempotency_key.clone()),
                Some(rec.execution_id.clone()),
                Some(rec.content_hash.clone()),
                Some(rec.drawing_id.clone()),
            )
            .await?;

        if lookup.found {
            if lookup.content_hash_matched == Some(false) {
                return Err(StructuredError::new(
                    ErrorCode::IdempotencyConflict,
                    format!(
                        "Bridge receipt for key '{}' has mismatched content_hash; manual audit required.",
                        rec.idempotency_key
                    ),
                ));
            }
            if lookup.rolled_back {
                rec.state = OperationState::RolledBack;
                rec.committed_in_cad_session = false;
                rec.updated_at = chrono::Utc::now();
                self.journal.upsert(rec.clone())?;
                return Ok(ReconciliationStatus {
                    idempotency_key: rec.idempotency_key,
                    execution_id: rec.execution_id,
                    drawing_id: rec.drawing_id,
                    state: rec.state,
                    committed_in_cad_session: false,
                    persisted_to_disk: false,
                    persisted_path: rec.persisted_path,
                    scope_locked: false,
                    receipt_source: lookup.source,
                    message: Some("Operation had committed and was subsequently rolled back.".into()),
                    batch_result: lookup.batch_result,
                });
            }
            if let Some(mut br) = lookup.batch_result {
                // Re-read real AutoCAD entities before declaring committed!
                let active_info = self.drawing_info().await?;
                if !active_info.drawing_id.eq_ignore_ascii_case(&rec.drawing_id) {
                    return Err(StructuredError::new(
                        ErrorCode::OutcomeUncertainScopeLocked,
                        format!(
                            "Cannot verify receipt for key '{}' while active drawing is '{}' instead of '{}'. Switch back to verify.",
                            rec.idempotency_key, active_info.drawing_id, rec.drawing_id
                        ),
                    ));
                }
                let mut touched = Vec::new();
                touched.extend(br.created_handles.iter().cloned());
                touched.extend(br.modified_handles.iter().cloned());
                touched.extend(br.deleted_handles.iter().cloned());
                let mut present = Vec::new();
                let mut missing = Vec::new();
                for chunk in touched.chunks(200) {
                    let insp = self.inspect_entities(chunk.to_vec()).await?;
                    present.extend(insp.entities);
                    missing.extend(insp.missing_handles);
                }
                let ver = verify_execution_state(&br, &present, &missing);
                if !ver.verified {
                    return Ok(ReconciliationStatus {
                        idempotency_key: rec.idempotency_key,
                        execution_id: rec.execution_id,
                        drawing_id: rec.drawing_id,
                        state: OperationState::UncertainPendingReconciliation,
                        committed_in_cad_session: false,
                        persisted_to_disk: false,
                        persisted_path: None,
                        scope_locked: true,
                        receipt_source: lookup.source,
                        message: Some(format!(
                            "Bridge receipt found, but live DWG verification had discrepancies: {}",
                            ver.discrepancies.join("; ")
                        )),
                        batch_result: Some(br),
                    });
                }

                br.idempotency_key = Some(rec.idempotency_key.clone());
                br.content_hash = Some(rec.content_hash.clone());
                br.committed_in_cad_session = true;
                br.persisted_to_disk = rec.persisted_to_disk || lookup.persisted_to_disk;
                rec.execution_id = br.execution_id.clone();
                rec.state = OperationState::CommittedInSession;
                rec.committed_in_cad_session = true;
                rec.persisted_to_disk = br.persisted_to_disk;
                rec.last_error = None;
                rec.batch_result = Some(br.clone());
                rec.updated_at = chrono::Utc::now();
                self.journal.upsert(rec.clone())?;
                if let Some(pid) = &rec.plan_id {
                    let _ = self.plans.mark_executed(pid, &rec.execution_id);
                }
                return Ok(ReconciliationStatus {
                    idempotency_key: rec.idempotency_key,
                    execution_id: rec.execution_id,
                    drawing_id: rec.drawing_id,
                    state: rec.state,
                    committed_in_cad_session: true,
                    persisted_to_disk: rec.persisted_to_disk,
                    persisted_path: rec.persisted_path,
                    scope_locked: false,
                    receipt_source: lookup.source,
                    message: Some(
                        "Reconciled via Bridge receipt and verified against live AutoCAD entities."
                            .into(),
                    ),
                    batch_result: Some(br),
                });
            }
        }

        if lookup.in_flight {
            return Ok(ReconciliationStatus {
                idempotency_key: rec.idempotency_key,
                execution_id: rec.execution_id,
                drawing_id: rec.drawing_id,
                state: OperationState::UncertainPendingReconciliation,
                committed_in_cad_session: false,
                persisted_to_disk: false,
                persisted_path: None,
                scope_locked: true,
                receipt_source: lookup.source,
                message: Some("Operation is still in-flight on the AutoCAD Bridge; scope remains locked.".into()),
                batch_result: None,
            });
        }

        // Proven never committed ONLY if Bridge has no receipt, is not in-flight,
        // AND the drawing token is still strictly identical to input_drawing_token!
        if lookup.current_drawing_id.as_deref().map_or(false, |d| d.eq_ignore_ascii_case(&rec.drawing_id))
            && lookup.current_drawing_token.as_deref() == Some(rec.input_drawing_token.as_str())
        {
            rec.state = OperationState::FailedPreCommit;
            rec.committed_in_cad_session = false;
            rec.last_error = Some(
                "Reconciled: Bridge confirmed no receipt and drawing_token is unchanged (pre-commit failure)."
                    .into(),
            );
            rec.updated_at = chrono::Utc::now();
            self.journal.upsert(rec.clone())?;
            return Ok(ReconciliationStatus {
                idempotency_key: rec.idempotency_key,
                execution_id: rec.execution_id,
                drawing_id: rec.drawing_id,
                state: rec.state,
                committed_in_cad_session: false,
                persisted_to_disk: false,
                persisted_path: None,
                scope_locked: false,
                receipt_source: Some("bridge_unchanged_token_proof".into()),
                message: rec.last_error,
                batch_result: None,
            });
        }

        // Drawing changed or cannot prove outcome: keep scope locked!
        Ok(ReconciliationStatus {
            idempotency_key: rec.idempotency_key,
            execution_id: rec.execution_id,
            drawing_id: rec.drawing_id,
            state: OperationState::UncertainPendingReconciliation,
            committed_in_cad_session: false,
            persisted_to_disk: false,
            persisted_path: None,
            scope_locked: true,
            receipt_source: lookup.source,
            message: Some(format!(
                "Outcome still unproven: Bridge reported no receipt while drawing_token changed (expected '{}', current '{:?}'). Scope remains locked pending manual inspection.",
                rec.input_drawing_token, lookup.current_drawing_token
            )),
            batch_result: None,
        })
    }

    pub async fn execute_operations(
        &self,
        plan_id: &str,
        confirm_high_risk: bool,
    ) -> Result<ExecutionReport, StructuredError> {
        self.execute_operations_idempotent(plan_id, confirm_high_risk, None)
            .await
    }

    pub async fn execute_operations_idempotent(
        &self,
        plan_id: &str,
        confirm_high_risk: bool,
        explicit_idempotency_key: Option<String>,
    ) -> Result<ExecutionReport, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }

        let plan = self.plans.get_plan(plan_id)?;
        let idempotency_key = match explicit_idempotency_key {
            Some(raw) => normalize_idempotency_key(&raw)?,
            None => format!("plan:{plan_id}"),
        };

        // Fail-closed if persistent journal is unavailable/corrupt before any write lock or mutation
        self.journal.ensure_writable()?;

        let live_info = self.drawing_info().await?;
        let plan_drawing_id = extract_drawing_id_from_token(&plan.drawing_token)
            .unwrap_or_else(|| live_info.drawing_id.clone());
        let ops_hash = compute_operations_hash(&plan.operations);

        // Acquire in-process per-drawing mutex + cross-process OS lock, then reload disk journal!
        let lock = self.journal.drawing_write_mutex(&plan_drawing_id);
        let _draw_guard = lock.lock().await;
        let _xp_guard = self.journal.acquire_cross_process_lock().await?;
        self.journal.reload_from_disk()?;

        self.execute_plan_under_lock(
            &plan,
            confirm_high_risk,
            idempotency_key,
            plan_drawing_id,
            ops_hash,
            Some(plan.drawing_token.as_str()),
            &live_info,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_plan_under_lock(
        &self,
        plan: &OperationPlan,
        confirm_high_risk: bool,
        idempotency_key: String,
        target_drawing_id: String,
        ops_hash: String,
        explicit_input_token: Option<&str>,
        live_info: &DrawingInfo,
    ) -> Result<ExecutionReport, StructuredError> {
        // 1. Check existing durable journal entry for this idempotency_key FIRST (handles retries after lost response & server restart!)
        if let Some(existing) = self.journal.get(&idempotency_key) {
            DurableOperationJournal::validate_same_key_binding(
                &existing,
                &live_info.drawing_id,
                &ops_hash,
                explicit_input_token,
            )?;

            match existing.state {
                OperationState::CommittedInSession => {
                    if let Some(br) = existing.batch_result.clone() {
                        return self
                            .verify_batch_and_build_report(
                                existing
                                    .plan_id
                                    .clone()
                                    .unwrap_or_else(|| plan.plan_id.clone()),
                                br,
                                None,
                                vec![format!(
                                    "Idempotent replay of already-committed write '{}' (zero duplicate entities created).",
                                    idempotency_key
                                )],
                                Some(existing.idempotency_key),
                                Some(existing.content_hash),
                                true,
                                existing.persisted_to_disk,
                                existing.persisted_path,
                                None,
                                None,
                            )
                            .await;
                    }
                }
                OperationState::RolledBack => {
                    return Err(StructuredError::new(
                        ErrorCode::IdempotencyConflict,
                        format!(
                            "Idempotency key '{}' was already executed and rolled back. Create a new idempotency_key before re-applying.",
                            idempotency_key
                        ),
                    ));
                }
                OperationState::UncertainPendingReconciliation | OperationState::InFlight => {
                    // Reconcile against Bridge receipt + live AutoCAD entities BEFORE deciding!
                    let lookup = self
                        .query_bridge_receipt(
                            Some(existing.idempotency_key.clone()),
                            Some(existing.execution_id.clone()),
                            Some(existing.content_hash.clone()),
                            Some(existing.drawing_id.clone()),
                        )
                        .await?;

                    if lookup.found {
                        if lookup.content_hash_matched == Some(false) {
                            return Err(StructuredError::new(
                                ErrorCode::IdempotencyConflict,
                                format!(
                                    "Bridge receipt content_hash mismatch for key '{}'.",
                                    idempotency_key
                                ),
                            ));
                        }
                        if lookup.rolled_back {
                            let mut updated = existing.clone();
                            updated.state = OperationState::RolledBack;
                            updated.committed_in_cad_session = false;
                            updated.updated_at = chrono::Utc::now();
                            self.journal.upsert(updated)?;
                            return Err(StructuredError::new(
                                ErrorCode::IdempotencyConflict,
                                format!(
                                    "Idempotency key '{}' committed earlier and was rolled back.",
                                    idempotency_key
                                ),
                            ));
                        }
                        if let Some(mut br) = lookup.batch_result {
                            br.idempotency_key = Some(existing.idempotency_key.clone());
                            br.content_hash = Some(existing.content_hash.clone());
                            br.committed_in_cad_session = true;
                            br.persisted_to_disk =
                                existing.persisted_to_disk || lookup.persisted_to_disk;
                            let report = self
                                .verify_batch_and_build_report(
                                    existing
                                        .plan_id
                                        .clone()
                                        .unwrap_or_else(|| plan.plan_id.clone()),
                                    br.clone(),
                                    None,
                                    vec![format!(
                                        "Recovered committed write '{}' via {} without duplicating entities.",
                                        idempotency_key,
                                        lookup.source.as_deref().unwrap_or("bridge_receipt")
                                    )],
                                    Some(existing.idempotency_key.clone()),
                                    Some(existing.content_hash.clone()),
                                    true,
                                    br.persisted_to_disk,
                                    existing.persisted_path.clone(),
                                    None,
                                    None,
                                )
                                .await?;

                            let mut updated = existing.clone();
                            updated.execution_id = br.execution_id.clone();
                            updated.state = OperationState::CommittedInSession;
                            updated.committed_in_cad_session = true;
                            updated.persisted_to_disk = br.persisted_to_disk;
                            updated.last_error = None;
                            updated.batch_result = Some(br);
                            updated.updated_at = chrono::Utc::now();
                            self.journal.upsert(updated)?;
                            let _ = self.plans.mark_executed(&plan.plan_id, &report.execution_id);
                            return Ok(report);
                        }
                    }

                    if lookup.in_flight {
                        return Err(StructuredError::new(
                            ErrorCode::OutcomeUncertainScopeLocked,
                            format!(
                                "Write '{}' is still executing on AutoCAD Bridge. Scope remains locked; retry reconciliation after completion.",
                                idempotency_key
                            ),
                        )
                        .with_details(serde_json::json!({
                            "idempotency_key": idempotency_key,
                            "execution_id": existing.execution_id,
                            "drawing_id": existing.drawing_id,
                            "state": "uncertain_pending_reconciliation",
                            "scope_locked": true
                        })));
                    }

                    // Proven pre-commit failure ONLY if token is strictly unchanged!
                    let proven_uncommitted = lookup
                        .current_drawing_id
                        .as_deref()
                        .is_some_and(|d| d.eq_ignore_ascii_case(&existing.drawing_id))
                        && lookup.current_drawing_token.as_deref()
                            == Some(existing.input_drawing_token.as_str());

                    if !proven_uncommitted {
                        return Err(StructuredError::new(
                            ErrorCode::OutcomeUncertainScopeLocked,
                            format!(
                                "Previous write '{}' has uncertain outcome and drawing state changed (expected token '{}', current '{:?}') with no Bridge receipt. Refusing to auto-replay; inspect drawing manually.",
                                idempotency_key,
                                existing.input_drawing_token,
                                lookup.current_drawing_token
                            ),
                        )
                        .with_details(serde_json::json!({
                            "idempotency_key": idempotency_key,
                            "execution_id": existing.execution_id,
                            "drawing_id": existing.drawing_id,
                            "state": "uncertain_pending_reconciliation",
                            "scope_locked": true
                        })));
                    }

                    // Transition to FailedPreCommit so this explicit client retry can proceed safely once.
                    let mut updated = existing.clone();
                    updated.state = OperationState::FailedPreCommit;
                    updated.updated_at = chrono::Utc::now();
                    self.journal.upsert(updated)?;
                }
                OperationState::FailedPreCommit => {
                    // Explicit retry after confirmed pre-commit failure: allow fresh attempt below.
                }
            }
        }

        // 2. Scope-lock check: block ANY new write on this drawing while another write on it is uncertain!
        if let Some(blocker) = self
            .journal
            .find_blocking_uncertain_for_drawing(&live_info.drawing_id, Some(&idempotency_key))
        {
            return Err(StructuredError::new(
                ErrorCode::OutcomeUncertainScopeLocked,
                format!(
                    "Writes on drawing '{}' are locked because previous operation '{}' (execution '{}') has uncertain outcome. Read tools remain available; reconcile '{}' before issuing new writes.",
                    live_info.drawing_id,
                    blocker.idempotency_key,
                    blocker.execution_id,
                    blocker.idempotency_key
                ),
            )
            .with_details(serde_json::json!({
                "blocking_idempotency_key": blocker.idempotency_key,
                "blocking_execution_id": blocker.execution_id,
                "drawing_id": blocker.drawing_id,
                "state": blocker.state,
                "scope_locked": true
            })));
        }

        // 3. Guard against switching to a different drawing between plan and execute!
        if !live_info.drawing_id.eq_ignore_ascii_case(&target_drawing_id) {
            return Err(StructuredError::new(
                ErrorCode::DrawingTokenMismatch,
                format!(
                    "Active drawing switched from '{}' to '{}' since plan '{}' was created. Re-plan on the target drawing.",
                    target_drawing_id, live_info.drawing_id, plan.plan_id
                ),
            ));
        }

        if plan.status == PlanStatus::RolledBack {
            return Err(StructuredError::new(
                ErrorCode::PlanAlreadyExecuted,
                format!("Plan '{}' was already executed and rolled back.", plan.plan_id),
            ));
        }
        if !plan.validation.valid {
            return Err(plan.validation.first_error().unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Plan failed validation and cannot be executed.",
                )
            }));
        }

        if plan.risk.requires_confirmation && !confirm_high_risk {
            return Err(StructuredError::new(
                ErrorCode::HighRiskConfirmationRequired,
                format!(
                    "Plan '{}' is classified as HIGH RISK ({}). Re-run execute_operations with confirm_high_risk=true after review.",
                    plan.plan_id,
                    plan.risk.reasons.join(" ")
                ),
            )
            .with_details(serde_json::to_value(&plan.risk).unwrap_or_default()));
        }

        // 4. Re-validate against live drawing right before commit (Stage 6 guard).
        // If token moved and server had no local journal record, check Bridge receipt once before declaring stale!
        let (live_token, live_ctx) = self.build_live_validation_context(&plan.operations).await?;
        let content_hash = compute_content_hash(&live_info.drawing_id, &plan.drawing_token, &ops_hash);
        if live_token != plan.drawing_token {
            if let Ok(lookup) = self
                .query_bridge_receipt(
                    Some(idempotency_key.clone()),
                    None,
                    Some(content_hash.clone()),
                    Some(live_info.drawing_id.clone()),
                )
                .await
            {
                if lookup.found {
                    if lookup.content_hash_matched == Some(false) {
                        return Err(StructuredError::new(
                            ErrorCode::IdempotencyConflict,
                            format!(
                                "Idempotency key '{}' already committed on Bridge with different content.",
                                idempotency_key
                            ),
                        ));
                    }
                    if let Some(mut br) = lookup.batch_result {
                        br.idempotency_key = Some(idempotency_key.clone());
                        br.content_hash = Some(content_hash.clone());
                        br.committed_in_cad_session = true;
                        let report = self
                            .verify_batch_and_build_report(
                                plan.plan_id.clone(),
                                br.clone(),
                                None,
                                vec![format!(
                                    "Recovered committed write '{}' from Bridge receipt ({}).",
                                    idempotency_key,
                                    lookup.source.as_deref().unwrap_or("bridge_receipt")
                                )],
                                Some(idempotency_key.clone()),
                                Some(content_hash.clone()),
                                true,
                                br.persisted_to_disk,
                                None,
                                None,
                                None,
                            )
                            .await?;
                        let now = chrono::Utc::now();
                        self.journal.upsert(IdempotentOperationRecord {
                            idempotency_key,
                            execution_id: br.execution_id.clone(),
                            plan_id: Some(plan.plan_id.clone()),
                            drawing_id: live_info.drawing_id.clone(),
                            input_drawing_token: plan.drawing_token.clone(),
                            operations_hash: ops_hash,
                            content_hash,
                            state: OperationState::CommittedInSession,
                            committed_in_cad_session: true,
                            persisted_to_disk: br.persisted_to_disk,
                            persisted_path: None,
                            last_error: None,
                            created_at: now,
                            updated_at: now,
                            batch_result: Some(br),
                        })?;
                        let _ = self.plans.mark_executed(&plan.plan_id, &report.execution_id);
                        return Ok(report);
                    }
                }
            }
            return Err(StructuredError::new(
                ErrorCode::DrawingTokenMismatch,
                format!(
                    "Drawing state changed since plan '{}' was created (planned='{}', current='{}'). Re-plan before executing.",
                    plan.plan_id, plan.drawing_token, live_token
                ),
            ));
        }

        let fresh_validation = validate_operations(&plan.operations, &self.policy, Some(&live_ctx));
        if !fresh_validation.valid {
            return Err(fresh_validation.first_error().unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Pre-execution live validation failed.",
                )
            }));
        }

        // 5. Persist durable InFlight record BEFORE transmitting write over IPC!
        let execution_id = Uuid::new_v4().to_string();
        let now = chrono::Utc::now();
        let mut record = IdempotentOperationRecord {
            idempotency_key: idempotency_key.clone(),
            execution_id: execution_id.clone(),
            plan_id: Some(plan.plan_id.clone()),
            drawing_id: live_info.drawing_id.clone(),
            input_drawing_token: plan.drawing_token.clone(),
            operations_hash: ops_hash,
            content_hash: content_hash.clone(),
            state: OperationState::InFlight,
            committed_in_cad_session: false,
            persisted_to_disk: false,
            persisted_path: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            batch_result: None,
        };
        self.journal.upsert(record.clone())?;

        let batch_params = ExecuteBatchParams {
            execution_id: execution_id.clone(),
            drawing_token: plan.drawing_token.clone(),
            operations: plan.operations.clone(),
            idempotency_key: Some(idempotency_key.clone()),
            content_hash: Some(content_hash.clone()),
        };

        // 6. Stage 6: Execute atomically inside AutoCAD Transaction (NEVER auto-replay on lost response!)
        let call_outcome: Result<(ExecuteBatchResult, StageTimings), StructuredError> = self
            .bridge_call_timed(
                "execute_batch",
                serde_json::to_value(&batch_params).unwrap(),
                Some(30_000),
            )
            .await;

        let (mut batch_res, timings) = match call_outcome {
            Ok(ok) => ok,
            Err(err) => {
                record.updated_at = chrono::Utc::now();
                record.last_error = Some(err.to_string());
                if Self::is_definitely_pre_commit_error(err.code) {
                    record.state = OperationState::FailedPreCommit;
                    let _ = self.journal.upsert(record);
                    return Err(err);
                }
                // Lost response, timeout, wrong request_id, or pipe drop -> UNCERTAIN + SCOPE LOCKED!
                record.state = OperationState::UncertainPendingReconciliation;
                let _ = self.journal.upsert(record);
                return Err(StructuredError {
                    code: err.code,
                    message: format!(
                        "{} Write '{}' outcome is UNCERTAIN; further writes on drawing '{}' are locked until reconciled via Bridge receipt and live entity read (reads remain allowed).",
                        err.message, idempotency_key, live_info.drawing_id
                    ),
                    handle: err.handle,
                    layer: err.layer,
                    details: Some(serde_json::json!({
                        "idempotency_key": idempotency_key,
                        "execution_id": execution_id,
                        "drawing_id": live_info.drawing_id,
                        "state": "uncertain_pending_reconciliation",
                        "scope_locked": true,
                        "underlying_error_code": err.code,
                        "underlying_details": err.details
                    })),
                });
            }
        };

        batch_res.idempotency_key = Some(idempotency_key.clone());
        batch_res.content_hash = Some(content_hash.clone());
        batch_res.committed_in_cad_session = batch_res.transaction_committed;

        let warnings: Vec<String> = fresh_validation
            .diagnostics
            .into_iter()
            .filter(|d| d.severity == validation::DiagnosticSeverity::Warning)
            .map(|d| d.message)
            .collect();

        // 7. Stage 7: Verify actual post-execution state by re-reading all touched handles!
        let report = match self
            .verify_batch_and_build_report(
                plan.plan_id.clone(),
                batch_res.clone(),
                Some(timings),
                warnings,
                Some(idempotency_key.clone()),
                Some(content_hash.clone()),
                batch_res.idempotent_replay,
                batch_res.persisted_to_disk,
                None,
                Some(&plan.operations),
                Some(&live_ctx.target_entities),
            )
            .await
        {
            Ok(rep) => rep,
            Err(ver_err) => {
                // Bridge reported commit, but post-read verification failed -> keep uncertain & locked!
                record.state = OperationState::UncertainPendingReconciliation;
                record.committed_in_cad_session = batch_res.transaction_committed;
                record.batch_result = Some(batch_res);
                record.last_error = Some(ver_err.to_string());
                record.updated_at = chrono::Utc::now();
                let _ = self.journal.upsert(record);
                return Err(ver_err);
            }
        };

        record.execution_id = report.execution_id.clone();
        record.state = OperationState::CommittedInSession;
        record.committed_in_cad_session = true;
        record.persisted_to_disk = report.persisted_to_disk;
        record.batch_result = Some(batch_res);
        record.last_error = None;
        record.updated_at = chrono::Utc::now();
        self.journal.upsert(record)?;

        self.plans.mark_executed(&plan.plan_id, &report.execution_id)?;
        Ok(report)
    }

    pub async fn rollback_operations(
        &self,
        execution_id: String,
        drawing_token: Option<String>,
        force: bool,
    ) -> Result<RollbackResult, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }
        let params = RollbackParams {
            execution_id: execution_id.clone(),
            drawing_token,
            force,
        };
        let (mut res, timings): (RollbackResult, StageTimings) = self
            .bridge_call_timed(
                "rollback_execution",
                serde_json::to_value(&params).unwrap(),
                Some(30_000),
            )
            .await?;

        // Re-verify erased handles are gone and restored handles exist
        let mut check_handles = Vec::new();
        check_handles.extend(res.erased_created_handles.iter().cloned());
        check_handles.extend(res.restored_modified_handles.iter().cloned());
        check_handles.extend(res.restored_deleted_handles.iter().cloned());

        let mut verified = res.rolled_back;
        if !check_handles.is_empty() {
            let mut present = std::collections::HashSet::new();
            for chunk in check_handles.chunks(200) {
                let insp = self.inspect_entities(chunk.to_vec()).await?;
                for e in insp.entities {
                    present.insert(e.handle.to_uppercase());
                }
            }
            let created_gone = res
                .erased_created_handles
                .iter()
                .all(|h| !present.contains(&h.to_uppercase()));
            let modified_back = res
                .restored_modified_handles
                .iter()
                .all(|h| present.contains(&h.to_uppercase()));
            let deleted_back = res
                .restored_deleted_handles
                .iter()
                .all(|h| present.contains(&h.to_uppercase()));
            verified = res.rolled_back && created_gone && modified_back && deleted_back;
        }
        if verified
            && (!res.removed_created_blocks.is_empty() || !res.restored_blocks.is_empty())
        {
            let live_blocks = self.list_blocks().await?;
            let live_block_names: std::collections::HashSet<String> = live_blocks
                .blocks
                .iter()
                .map(|b| b.name.trim().to_lowercase())
                .collect();
            let created_blocks_gone = res
                .removed_created_blocks
                .iter()
                .all(|b| !live_block_names.contains(&b.trim().to_lowercase()));
            let restored_blocks_back = res
                .restored_blocks
                .iter()
                .all(|b| live_block_names.contains(&b.trim().to_lowercase()));
            verified = verified && created_blocks_gone && restored_blocks_back;
        }
        res.verified = verified;
        res.timings = Some(timings);
        if !verified {
            return Err(StructuredError::new(
                ErrorCode::RollbackFailed,
                format!("Rollback verification failed for execution '{execution_id}'."),
            ));
        }
        self.plans.mark_rolled_back(&execution_id);
        let _ = self.journal.mark_rolled_back(&execution_id);
        Ok(res)
    }

    // -------------------------------------------------------------------------
    // 13..17 Direct Convenience Mutation Tools (Always routed through Pipeline!)
    // -------------------------------------------------------------------------

    async fn run_direct_mutation(
        &self,
        drawing_token: Option<String>,
        description: &str,
        operation: CadOperation,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation_idempotent(
            drawing_token,
            description,
            operation,
            dry_run,
            confirm_high_risk,
            None,
        )
        .await
    }

    pub async fn run_direct_mutation_idempotent(
        &self,
        drawing_token: Option<String>,
        description: &str,
        operation: CadOperation,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_batch_idempotent(
            drawing_token,
            description,
            vec![operation],
            dry_run,
            confirm_high_risk,
            idempotency_key,
        )
        .await
    }

    pub async fn run_direct_batch_idempotent(
        &self,
        drawing_token: Option<String>,
        description: &str,
        ops: Vec<CadOperation>,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        if dry_run || self.policy.permission_mode == PermissionMode::ReadOnly {
            let plan = self
                .plan_operations(drawing_token, Some(description.to_string()), ops)
                .await?;
            return Ok(DirectMutationOutcome::DryRun { plan });
        }

        // Fail-closed if persistent write journal is unavailable/corrupt (reads & dry_run stay active!)
        self.journal.ensure_writable()?;

        let live_info = self.drawing_info().await?;
        let ops_hash = compute_operations_hash(&ops);
        let resolved_key = match idempotency_key {
            Some(raw) => normalize_idempotency_key(&raw)?,
            None => format!("direct:{}", Uuid::new_v4()),
        };

        // Serialize concurrent write clients in-process AND across separate MCP server processes!
        let lock_drawing_id = self
            .journal
            .get(&resolved_key)
            .map(|r| r.drawing_id)
            .unwrap_or_else(|| live_info.drawing_id.clone());
        let lock = self.journal.drawing_write_mutex(&lock_drawing_id);
        let _draw_guard = lock.lock().await;
        let _xp_guard = self.journal.acquire_cross_process_lock().await?;
        self.journal.reload_from_disk()?;

        // Re-read fresh drawing_info under lock in case a concurrent client/process just committed!
        let fresh_info = self.drawing_info().await?;

        // Check existing durable journal record BEFORE plan_operations (so a retry with stale T0 after lost response reconciles instead of failing with DrawingTokenMismatch!)
        if let Some(existing) = self.journal.get(&resolved_key) {
            DurableOperationJournal::validate_same_key_binding(
                &existing,
                &fresh_info.drawing_id,
                &ops_hash,
                drawing_token.as_deref(),
            )?;

            match existing.state {
                OperationState::CommittedInSession
                | OperationState::UncertainPendingReconciliation
                | OperationState::InFlight
                | OperationState::RolledBack => {
                    let stub_plan = OperationPlan {
                        plan_id: existing
                            .plan_id
                            .clone()
                            .unwrap_or_else(|| format!("direct-replay:{resolved_key}")),
                        drawing_token: existing.input_drawing_token.clone(),
                        created_at: existing.created_at,
                        status: PlanStatus::Planned,
                        completed_stages: vec![WorkflowStage::Inspect, WorkflowStage::Plan],
                        description: Some(description.to_string()),
                        operations: ops.clone(),
                        preview: planner::build_preview(&ops),
                        risk: assess_operation_risk(&ops, &self.policy, None),
                        validation: validate_operations(&ops, &self.policy, None),
                        execution_id: Some(existing.execution_id.clone()),
                    };
                    let report = self
                        .execute_plan_under_lock(
                            &stub_plan,
                            confirm_high_risk,
                            resolved_key,
                            existing.drawing_id,
                            ops_hash,
                            drawing_token.as_deref(),
                            &fresh_info,
                        )
                        .await?;
                    return Ok(DirectMutationOutcome::Executed { report });
                }
                OperationState::FailedPreCommit => {
                    // Confirmed pre-commit failure: allow fresh plan+execute below.
                }
            }
        } else if let Some(exp_tok) = drawing_token.as_deref() {
            // Even if server journal was wiped/empty, check Bridge receipt before rejecting stale token on explicit key!
            if exp_tok != fresh_info.drawing_token && !resolved_key.starts_with("direct:") {
                let candidate_hash =
                    compute_content_hash(&fresh_info.drawing_id, exp_tok, &ops_hash);
                if let Ok(lookup) = self
                    .query_bridge_receipt(
                        Some(resolved_key.clone()),
                        None,
                        Some(candidate_hash.clone()),
                        Some(fresh_info.drawing_id.clone()),
                    )
                    .await
                {
                    if lookup.found {
                        if lookup.content_hash_matched == Some(false) {
                            return Err(StructuredError::new(
                                ErrorCode::IdempotencyConflict,
                                format!(
                                    "Idempotency key '{}' already committed on Bridge with different content.",
                                    resolved_key
                                ),
                            ));
                        }
                        if let Some(mut br) = lookup.batch_result {
                            br.idempotency_key = Some(resolved_key.clone());
                            br.content_hash = Some(candidate_hash.clone());
                            br.committed_in_cad_session = true;
                            let report = self
                                .verify_batch_and_build_report(
                                    format!("direct-recovered:{resolved_key}"),
                                    br.clone(),
                                    None,
                                    vec![format!(
                                        "Recovered committed direct write '{}' via Bridge receipt ({}).",
                                        resolved_key,
                                        lookup.source.as_deref().unwrap_or("bridge_receipt")
                                    )],
                                    Some(resolved_key.clone()),
                                    Some(candidate_hash.clone()),
                                    true,
                                    br.persisted_to_disk,
                                    None,
                                    None,
                                    None,
                                )
                                .await?;
                            let now = chrono::Utc::now();
                            self.journal.upsert(IdempotentOperationRecord {
                                idempotency_key: resolved_key,
                                execution_id: br.execution_id.clone(),
                                plan_id: Some(report.plan_id.clone()),
                                drawing_id: fresh_info.drawing_id.clone(),
                                input_drawing_token: exp_tok.to_string(),
                                operations_hash: ops_hash,
                                content_hash: candidate_hash,
                                state: OperationState::CommittedInSession,
                                committed_in_cad_session: true,
                                persisted_to_disk: br.persisted_to_disk,
                                persisted_path: None,
                                last_error: None,
                                created_at: now,
                                updated_at: now,
                                batch_result: Some(br),
                            })?;
                            return Ok(DirectMutationOutcome::Executed { report });
                        }
                    }
                }
            }
        }

        // Scope lock check for unrelated uncertain writes on this drawing
        if let Some(blocker) = self
            .journal
            .find_blocking_uncertain_for_drawing(&fresh_info.drawing_id, Some(&resolved_key))
        {
            return Err(StructuredError::new(
                ErrorCode::OutcomeUncertainScopeLocked,
                format!(
                    "Writes on drawing '{}' are locked because previous operation '{}' has uncertain outcome. Reconcile before new writes.",
                    fresh_info.drawing_id, blocker.idempotency_key
                ),
            )
            .with_details(serde_json::json!({
                "blocking_idempotency_key": blocker.idempotency_key,
                "blocking_execution_id": blocker.execution_id,
                "drawing_id": blocker.drawing_id,
                "scope_locked": true
            })));
        }

        let plan = self
            .plan_operations(drawing_token, Some(description.to_string()), ops)
            .await?;
        if !plan.validation.valid {
            return Ok(DirectMutationOutcome::DryRun { plan });
        }

        let report = self
            .execute_plan_under_lock(
                &plan,
                confirm_high_risk,
                resolved_key,
                fresh_info.drawing_id.clone(),
                ops_hash,
                Some(plan.drawing_token.as_str()),
                &fresh_info,
            )
            .await?;
        Ok(DirectMutationOutcome::Executed { report })
    }

    pub async fn create_lines(
        &self,
        drawing_token: Option<String>,
        lines: Vec<LineSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_lines",
            CadOperation::CreateLines { lines },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_polylines(
        &self,
        drawing_token: Option<String>,
        polylines: Vec<PolylineSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_polylines",
            CadOperation::CreatePolylines { polylines },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_circles(
        &self,
        drawing_token: Option<String>,
        circles: Vec<CircleSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_circles",
            CadOperation::CreateCircles { circles },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn modify_entities(
        &self,
        drawing_token: Option<String>,
        modifications: Vec<EntityModification>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct modify_entities",
            CadOperation::ModifyEntities { modifications },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn delete_entities(
        &self,
        drawing_token: Option<String>,
        handles: Vec<String>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct delete_entities",
            CadOperation::DeleteEntities { handles },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    // -------------------------------------------------------------------------
    // 18..24 v0.2.0 Geometry Engine & Spatial Analysis Tools
    // -------------------------------------------------------------------------

    pub async fn create_arcs(
        &self,
        drawing_token: Option<String>,
        arcs: Vec<ArcSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_arcs",
            CadOperation::CreateArcs { arcs },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_splines(
        &self,
        drawing_token: Option<String>,
        splines: Vec<SplineSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_splines",
            CadOperation::CreateSplines { splines },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    /// Fetch entities across pages up to `max_entities` for spatial/quality/cluster analysis.
    /// Uses the revision-coherent `snapshot_cache` when querying unfiltered full ModelSpace (cuts repeated
    /// AutoCAD bridge reads from ~700 ms down to < 5 ms within the same `drawing_token` revision!).
    async fn fetch_entities_for_analysis(
        &self,
        layers: Option<Vec<String>>,
        window: Option<BoundingBox3D>,
        max_entities: usize,
        expand_blocks: bool,
        max_block_depth: Option<u8>,
    ) -> Result<FetchedAnalysisEntities, StructuredError> {
        let cap = max_entities.clamp(1, 100_000);
        let depth = max_block_depth.unwrap_or(3).clamp(1, 5);

        // Fast revision-coherent cache hit path: check active drawing_token (lightweight ~15ms call)
        // when the snapshot already holds the full ModelSpace for this exact revision!
        if layers.is_none() && window.is_none() {
            if let Ok(info) = self.drawing_info().await {
                if let Ok(guard) = self.snapshot_cache.read() {
                    if let Some(cached) = guard.as_ref() {
                        if cached.drawing_token == info.drawing_token
                            && cached.expand_blocks == expand_blocks
                            && cached.max_block_depth == depth
                        {
                            let mut warnings = Vec::new();
                            let capped = cached.entities.len() > cap;
                            let slice = if capped {
                                cached.entities[..cap].to_vec()
                            } else {
                                cached.entities.clone()
                            };
                            let data_truncated = capped || cached.truncated_by_safety_cap;
                            if capped {
                                warnings.push(format!(
                                    "Analysis input truncated to max_entities={} out of {} available entities.",
                                    cap, cached.total_available_entities
                                ));
                            }
                            if cached.truncated_by_safety_cap {
                                warnings.push(
                                    "Expanded block entities reached the bridge safety cap (25,000); results reflect a partial read."
                                        .to_string(),
                                );
                            }
                            return Ok(FetchedAnalysisEntities {
                                drawing_token: cached.drawing_token.clone(),
                                entities: slice,
                                total_available_entities: cached.total_available_entities,
                                data_truncated,
                                warnings,
                            });
                        }
                    }
                }
            }
        }

        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut drawing_token = String::new();
        let mut hit_eof = false;
        let mut total_available = 0usize;
        let mut hit_safety_cap = false;

        loop {
            let remaining = cap.saturating_sub(all.len());
            if remaining == 0 {
                break;
            }
            let page = self
                .query_entities(EntityQueryFilter {
                    entity_types: None,
                    layers: layers.clone(),
                    window,
                    space: None,
                    limit: remaining.min(5000),
                    offset: 0,
                    cursor: cursor.clone(),
                    max_response_bytes: Some(4 * 1024 * 1024),
                    expand_blocks,
                    max_block_depth: if expand_blocks { Some(depth) } else { None },
                })
                .await?;
            drawing_token = page.drawing_token;
            total_available = total_available.max(page.total_matched);
            if page.truncated_by_safety_cap {
                hit_safety_cap = true;
            }
            all.extend(page.entities);
            if !page.has_more || page.next_cursor.is_none() {
                hit_eof = true;
                break;
            }
            cursor = page.next_cursor;
        }

        total_available = total_available.max(all.len());
        let capped = !hit_eof || all.len() < total_available;
        let data_truncated = capped || hit_safety_cap;
        let mut warnings = Vec::new();
        if capped {
            warnings.push(format!(
                "Analysis input truncated to {} entities (max_entities={}) out of {} total matching entities in the drawing.",
                all.len(),
                cap,
                total_available
            ));
        }
        if hit_safety_cap {
            warnings.push(
                "Expanded block entities reached the bridge safety cap (25,000); results reflect a partial read."
                    .to_string(),
            );
        }

        // Populate cache if we read the full unfiltered ModelSpace snapshot
        if hit_eof && layers.is_none() && window.is_none() && !drawing_token.is_empty() {
            if let Ok(mut guard) = self.snapshot_cache.write() {
                *guard = Some(CachedEntitySnapshot {
                    drawing_token: drawing_token.clone(),
                    expand_blocks,
                    max_block_depth: depth,
                    entities: all.clone(),
                    total_available_entities: total_available,
                    truncated_by_safety_cap: hit_safety_cap,
                });
            }
        }
        Ok(FetchedAnalysisEntities {
            drawing_token,
            entities: all,
            total_available_entities: total_available,
            data_truncated,
            warnings,
        })
    }

    pub async fn measure_geometry(
        &self,
        handles: Vec<String>,
        point_a: Option<Point3D>,
        point_b: Option<Point3D>,
        compute_intersections: bool,
    ) -> Result<MeasureGeometryResult, StructuredError> {
        let drawing_token;
        let mut measurements = Vec::new();
        let mut total_length = 0.0;
        let mut total_area = 0.0;
        let mut entities = Vec::new();

        if !handles.is_empty() {
            let insp = self.inspect_entities(handles).await?;
            drawing_token = insp.drawing_token;
            entities = insp.entities;
            for ent in &entities {
                let len = entity_length(&ent.geometry);
                let area = entity_area(&ent.geometry);
                if let Some(l) = len {
                    total_length += l;
                }
                if let Some(a) = area {
                    total_area += a;
                }
                measurements.push(EntityMeasurement {
                    handle: ent.handle.clone(),
                    layer: ent.layer.clone(),
                    length: len,
                    area,
                    bounds: ent.bounds.or_else(|| compute_bounds(&ent.geometry)),
                });
            }
        } else {
            let info = self.drawing_info().await?;
            drawing_token = info.drawing_token;
        }

        let (point_distance_2d, point_distance_3d) = match (point_a, point_b) {
            (Some(a), Some(b)) => (Some(distance_2d(a, b)), Some(distance_3d(a, b))),
            _ => (None, None),
        };

        let mut intersections = Vec::new();
        if compute_intersections && entities.len() >= 2 {
            for i in 0..entities.len() {
                for j in (i + 1)..entities.len() {
                    let pts = entity_intersections_2d(
                        &entities[i].geometry,
                        &entities[j].geometry,
                        DEFAULT_EPSILON,
                    );
                    if !pts.is_empty() {
                        intersections.push(EntityIntersectionPair {
                            handle_a: entities[i].handle.clone(),
                            handle_b: entities[j].handle.clone(),
                            points: pts,
                        });
                    }
                }
            }
        }

        Ok(MeasureGeometryResult {
            drawing_token,
            point_distance_2d,
            point_distance_3d,
            measurements,
            total_length,
            total_area,
            intersections,
        })
    }

    pub async fn analyze_geometry_quality(
        &self,
        layers: Option<Vec<String>>,
        window: Option<BoundingBox3D>,
        snap_tolerance: f64,
        max_gap_distance: f64,
        same_layer_gaps_only: bool,
        expand_blocks: bool,
        max_entities: usize,
    ) -> Result<AnalyzeGeometryQualityResult, StructuredError> {
        let fetched = self
            .fetch_entities_for_analysis(layers, window, max_entities, expand_blocks, None)
            .await?;
        let t0 = Instant::now();
        let report = analyze_spatial_quality_with_options(
            &fetched.entities,
            snap_tolerance.max(1e-6),
            max_gap_distance.max(snap_tolerance),
            self.policy.large_coordinate_warning,
            same_layer_gaps_only,
        );
        let analysis_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(AnalyzeGeometryQualityResult {
            drawing_token: fetched.drawing_token,
            analyzed_entity_count: fetched.entities.len(),
            total_available_entities: fetched.total_available_entities,
            data_truncated: fetched.data_truncated,
            warnings: fetched.warnings,
            analysis_ms,
            report,
        })
    }

    pub async fn spatial_query(
        &self,
        layers: Option<Vec<String>>,
        window: Option<BoundingBox3D>,
        nearest_point: Option<Point3D>,
        nearest_k: usize,
        exact_geometry_only: bool,
        required_accuracy: Option<SpatialAccuracyMode>,
        expand_blocks: bool,
        max_entities: usize,
    ) -> Result<SpatialQueryResult, StructuredError> {
        let applied_accuracy_mode = match required_accuracy {
            Some(mode) => mode,
            None if exact_geometry_only => SpatialAccuracyMode::ExactOnly,
            None => SpatialAccuracyMode::Any,
        };
        let fetched = self
            .fetch_entities_for_analysis(layers, None, max_entities, expand_blocks, None)
            .await?;
        let drawing_token = fetched.drawing_token;
        let total_available_entities = fetched.total_available_entities;
        let data_truncated = fetched.data_truncated;
        let warnings = fetched.warnings;
        let mut entities = fetched.entities;
        let mut by_handle: HashMap<String, &CadEntity> = HashMap::with_capacity(entities.len());
        for e in &mut entities {
            if e.bounds.is_none() {
                e.bounds = compute_bounds(&e.geometry);
            }
        }
        for e in &entities {
            by_handle.insert(e.handle.clone(), e);
        }

        let t_build = Instant::now();
        let rtree = SpatialIndex::bulk_load(&entities);
        let rtree_build_ms = t_build.elapsed().as_secs_f64() * 1000.0;

        let t_query = Instant::now();
        let broad_window: Vec<SpatialEntry> = if let Some(w) = window {
            rtree
                .query_window(w.min.x, w.min.y, w.max.x, w.max.y)
                .into_iter()
                .cloned()
                .collect()
        } else {
            vec![]
        };
        let rtree_query_ms = t_query.elapsed().as_secs_f64() * 1000.0;

        let t_narrow = Instant::now();
        let broad_phase_window_count = broad_window.len();
        let mut window_matches = Vec::with_capacity(broad_window.len());
        let mut exact_window_match_count = 0usize;
        let mut approximate_window_match_count = 0usize;
        let mut unsupported_window_match_count = 0usize;
        if let Some(w) = window {
            for entry in broad_window {
                let check = by_handle
                    .get(&entry.handle)
                    .map(|e| check_entity_window_intersection_2d(&e.geometry, &w))
                    .unwrap_or(geometry_core::WindowIntersectionCheck {
                        intersects: None,
                        accuracy: GeometryVerificationAccuracy::Unsupported,
                    });
                match (check.accuracy, check.intersects) {
                    (GeometryVerificationAccuracy::Exact, Some(true)) => {
                        exact_window_match_count += 1;
                    }
                    (GeometryVerificationAccuracy::Approximate, Some(true)) => {
                        approximate_window_match_count += 1;
                    }
                    (GeometryVerificationAccuracy::Unsupported, _) => {
                        unsupported_window_match_count += 1;
                    }
                    _ => {}
                }
                let keep_window = match applied_accuracy_mode {
                    SpatialAccuracyMode::Any => true,
                    SpatialAccuracyMode::Verified => check.intersects == Some(true),
                    SpatialAccuracyMode::ExactOnly => {
                        check.accuracy == GeometryVerificationAccuracy::Exact
                            && check.intersects == Some(true)
                    }
                };
                if !keep_window {
                    continue;
                }
                window_matches.push(SpatialWindowMatch {
                    handle: entry.handle,
                    entity_type: entry.entity_type,
                    layer: entry.layer,
                    bounds: entry.bounds,
                    bbox_intersects: true,
                    exact_geometry_intersects: check.intersects,
                    verification_accuracy: check.accuracy,
                });
            }
        }

        // Provably exact branch-and-bound K-nearest using R-tree lower-bound AABB distance ordering.
        // Because `bbox_distance(pt, e) <= exact_distance(pt, e)` for any valid AABB, we can stop
        // as soon as we have `k` candidates and the next R-tree entry's `bbox_distance` exceeds
        // our current k-th best distance.
        let k_clamped = nearest_k.clamp(1, 200);
        let mut nearest_matches: Vec<SpatialNearestMatch> = Vec::with_capacity(k_clamped + 1);
        if let Some(pt) = nearest_point {
            let mut scanned = 0usize;
            const MAX_SCAN: usize = 50_000;
            for (entry, bbox_dist) in rtree.iter_nearest(pt.x, pt.y) {
                if scanned >= MAX_SCAN {
                    break;
                }
                if nearest_matches.len() >= k_clamped {
                    let kth_rank = nearest_matches[k_clamped - 1]
                        .exact_distance
                        .unwrap_or(nearest_matches[k_clamped - 1].bbox_distance);
                    if bbox_dist > kth_rank + 1e-9 {
                        break;
                    }
                }
                scanned += 1;

                let dist_check = by_handle
                    .get(&entry.handle)
                    .map(|e| check_point_to_entity_distance_2d(pt, &e.geometry))
                    .unwrap_or(geometry_core::PointDistanceCheck {
                        distance: None,
                        accuracy: GeometryVerificationAccuracy::Unsupported,
                    });
                let keep_nearest = match applied_accuracy_mode {
                    SpatialAccuracyMode::Any => true,
                    SpatialAccuracyMode::Verified => {
                        dist_check.accuracy != GeometryVerificationAccuracy::Unsupported
                            && dist_check.distance.is_some()
                    }
                    SpatialAccuracyMode::ExactOnly => {
                        dist_check.accuracy == GeometryVerificationAccuracy::Exact
                            && dist_check.distance.is_some()
                    }
                };
                if !keep_nearest {
                    continue;
                }

                nearest_matches.push(SpatialNearestMatch {
                    handle: entry.handle.clone(),
                    entity_type: entry.entity_type.clone(),
                    layer: entry.layer.clone(),
                    bounds: entry.bounds,
                    bbox_distance: bbox_dist,
                    exact_distance: dist_check.distance,
                    verification_accuracy: dist_check.accuracy,
                });
                nearest_matches.sort_by(|a, b| {
                    let da = a.exact_distance.unwrap_or(a.bbox_distance);
                    let db = b.exact_distance.unwrap_or(b.bbox_distance);
                    da.total_cmp(&db).then_with(|| {
                        let ta = match a.verification_accuracy {
                            GeometryVerificationAccuracy::Exact => 0,
                            GeometryVerificationAccuracy::Approximate => 1,
                            GeometryVerificationAccuracy::Unsupported => 2,
                        };
                        let tb = match b.verification_accuracy {
                            GeometryVerificationAccuracy::Exact => 0,
                            GeometryVerificationAccuracy::Approximate => 1,
                            GeometryVerificationAccuracy::Unsupported => 2,
                        };
                        ta.cmp(&tb)
                    })
                });
                if nearest_matches.len() > k_clamped {
                    nearest_matches.truncate(k_clamped);
                }
            }
        }
        let narrow_phase_ms = t_narrow.elapsed().as_secs_f64() * 1000.0;

        Ok(SpatialQueryResult {
            drawing_token,
            index_dimensions: "2d_xy".into(),
            applied_accuracy_mode,
            indexed_entity_count: rtree.len(),
            total_available_entities,
            data_truncated,
            warnings,
            broad_phase_window_count,
            exact_window_match_count,
            approximate_window_match_count,
            unsupported_window_match_count,
            rtree_build_ms,
            rtree_query_ms,
            narrow_phase_ms,
            window_matches,
            nearest_matches,
        })
    }

    fn geometry_op_support_matrix() -> serde_json::Value {
        serde_json::json!({
            "offset": { "LINE": "supported_exact", "ARC": "supported_exact_concentric", "LWPOLYLINE_straight": "supported_exact", "LWPOLYLINE_bulge": "rejected_out_of_scope" },
            "trim": { "LINE_target": "supported_in_place_preserves_handle_xdata", "LINE_and_straight_LWPOLYLINE_cutters": "supported_exact", "ARC_or_LWPOLYLINE_target": "rejected_out_of_scope" },
            "extend": { "LINE_target": "supported_in_place_preserves_handle_xdata", "LINE_and_straight_LWPOLYLINE_boundaries": "supported_exact", "ARC_or_LWPOLYLINE_target": "rejected_out_of_scope" },
            "fillet": { "LINE_LINE_radius_0": "supported_in_place_corner", "LINE_LINE_radius_positive": "supported_in_place_plus_tangent_arc", "ARC_or_LWPOLYLINE_or_bulge": "rejected_out_of_scope" },
            "split": { "LINE": "supported_2_new_segments_plus_delete" },
            "join": { "LINE_chain": "supported_new_polyline" }
        })
    }

    fn extract_straight_segments(ent: &CadEntity) -> Result<Vec<(Point3D, Point3D)>, StructuredError> {
        if let Some(mismatch) = check_geometry_bounds_consistency(ent) {
            return Err(StructuredError::new(ErrorCode::InvalidGeometry, mismatch)
                .with_handle(ent.handle.clone()));
        }
        match &ent.geometry {
            EntityGeometry::Line { start, end } => Ok(vec![(*start, *end)]),
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                normal,
            } => {
                if matches!(
                    classify_ocs_normal(*normal),
                    OcsNormalKind::Tilted | OcsNormalKind::Invalid
                ) {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        format!(
                            "Boundary/cutter polyline '{}' has tilted/non-planar OCS normal ({:.4}, {:.4}, {:.4}) and cannot be used for exact 2D straight-edge trim/extend.",
                            ent.handle, normal.x, normal.y, normal.z
                        ),
                    )
                    .with_handle(ent.handle.clone()));
                }
                if polyline_has_bulge(vertices) {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        format!(
                            "Boundary/cutter polyline '{}' contains arc bulge segments which are out-of-scope for exact straight-edge trim/extend.",
                            ent.handle
                        ),
                    )
                    .with_handle(ent.handle.clone()));
                }
                let mut segs = Vec::new();
                for w in vertices.windows(2) {
                    segs.push((
                        Point3D::new(w[0].x, w[0].y, *elevation),
                        Point3D::new(w[1].x, w[1].y, *elevation),
                    ));
                }
                if *closed && vertices.len() >= 2 {
                    let last = vertices.last().unwrap();
                    let first = vertices.first().unwrap();
                    segs.push((
                        Point3D::new(last.x, last.y, *elevation),
                        Point3D::new(first.x, first.y, *elevation),
                    ));
                }
                Ok(segs)
            }
            _ => Ok(vec![]),
        }
    }

    fn mk_line_endpoint_mod(handle: String, start: Point3D, end: Point3D) -> EntityModification {
        EntityModification {
            handle,
            layer: None,
            color_index: None,
            translate: None,
            rotate_z_deg: None,
            pivot: None,
            scale_factor: None,
            radius: None,
            closed: None,
            text_content: None,
            attributes: None,
            move_vertices: None,
            set_vertices: None,
            set_start_point: Some(start),
            set_end_point: Some(end),
            table_update: None,
            placement_guard: None,
        }
    }

    pub async fn compute_geometry_operation(
        &self,
        req: GeometryOperationRequest,
    ) -> Result<GeometryOperationResult, StructuredError> {
        let matrix = Some(Self::geometry_op_support_matrix());
        match req {
            GeometryOperationRequest::Offset {
                handle,
                distance,
                side,
            } => {
                if !distance.is_finite() || distance.abs() <= DEFAULT_EPSILON {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        "Offset distance must be finite and non-zero.",
                    ));
                }
                let insp = self.inspect_entities(vec![handle.clone()]).await?;
                let ent = insp.entities.first().ok_or_else(|| {
                    StructuredError::new(
                        ErrorCode::HandleNotFound,
                        format!("Handle '{handle}' not found."),
                    )
                })?;
                match &ent.geometry {
                    EntityGeometry::Line { start, end } => {
                        let signed_d = match side {
                            Some(OffsetSide::Left) => distance.abs(),
                            Some(OffsetSide::Right) => -distance.abs(),
                            _ => distance,
                        };
                        let (os, oe) = offset_line_2d(*start, *end, signed_d).ok_or_else(|| {
                            StructuredError::new(
                                ErrorCode::InvalidGeometry,
                                "Cannot offset degenerate line.",
                            )
                        })?;
                        let line_spec = LineSpec {
                            start: os,
                            end: oe,
                            layer: Some(ent.layer.clone()),
                            color_index: ent.color_index,
                        };
                        Ok(GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "offset_line".into(),
                            succeeded: true,
                            summary: format!("Computed offset of line {handle} by {signed_d}."),
                            resulting_lines: vec![line_spec.clone()],
                            resulting_polylines: vec![],
                            resulting_arcs: vec![],
                            resulting_modifications: vec![],
                            planned_operations: vec![CadOperation::CreateLines {
                                lines: vec![line_spec],
                            }],
                            support_matrix: matrix,
                        })
                    }
                    EntityGeometry::Arc {
                        center,
                        radius,
                        start_angle_rad,
                        end_angle_rad,
                        normal,
                    } => {
                        if normal.x.abs() > 1e-4 || normal.y.abs() > 1e-4 || (normal.z.abs() - 1.0).abs() > 1e-4 {
                            return Err(StructuredError::new(
                                ErrorCode::InvalidGeometry,
                                format!("Offset of tilted/non-planar ARC '{handle}' is out-of-scope."),
                            ));
                        }
                        let signed_d = match side {
                            Some(OffsetSide::Outward) => distance.abs(),
                            Some(OffsetSide::Inward) => -distance.abs(),
                            _ => distance,
                        };
                        let (nc, nr, sa, ea) =
                            offset_arc_2d(*center, *radius, *start_angle_rad, *end_angle_rad, signed_d)
                                .ok_or_else(|| {
                                    StructuredError::new(
                                        ErrorCode::InvalidGeometry,
                                        format!("Offset distance {signed_d} produces non-positive arc radius (r={radius})."),
                                    )
                                })?;
                        let arc_spec = ArcSpec {
                            center: nc,
                            radius: nr,
                            start_angle_rad: sa,
                            end_angle_rad: ea,
                            normal: Some(*normal),
                            layer: Some(ent.layer.clone()),
                            color_index: ent.color_index,
                        };
                        Ok(GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "offset_arc".into(),
                            succeeded: true,
                            summary: format!("Computed concentric offset of arc {handle} to r={nr:.3}."),
                            resulting_lines: vec![],
                            resulting_polylines: vec![],
                            resulting_arcs: vec![arc_spec.clone()],
                            resulting_modifications: vec![],
                            planned_operations: vec![CadOperation::CreateArcs {
                                arcs: vec![arc_spec],
                            }],
                            support_matrix: matrix,
                        })
                    }
                    EntityGeometry::Polyline {
                        vertices,
                        closed,
                        elevation,
                        normal,
                    } => {
                        if matches!(
                            classify_ocs_normal(*normal),
                            OcsNormalKind::Tilted | OcsNormalKind::Invalid
                        ) {
                            return Err(StructuredError::new(
                                ErrorCode::InvalidGeometry,
                                format!(
                                    "Polyline '{handle}' has tilted/non-planar OCS normal ({:.4}, {:.4}, {:.4}); exact 2D WCS offset is not supported.",
                                    normal.x, normal.y, normal.z
                                ),
                            )
                            .with_handle(handle));
                        }
                        if let Some(mismatch) = check_geometry_bounds_consistency(ent) {
                            return Err(
                                StructuredError::new(ErrorCode::InvalidGeometry, mismatch)
                                    .with_handle(handle),
                            );
                        }
                        if polyline_has_bulge(vertices) {
                            return Err(StructuredError::new(
                                ErrorCode::InvalidGeometry,
                                format!(
                                    "Polyline '{handle}' contains arc bulge segments; exact bulged polyline offset is out-of-scope and rejected rather than distorted."
                                ),
                            )
                            .with_handle(handle));
                        }
                        let new_verts =
                            offset_polyline_2d_with_side(vertices, *closed, distance, side)
                                .ok_or_else(|| {
                                    StructuredError::new(
                                        ErrorCode::InvalidGeometry,
                                        "Cannot offset degenerate polyline.",
                                    )
                                })?;
                        let poly_spec = PolylineSpec {
                            vertices: new_verts,
                            closed: *closed,
                            elevation: *elevation,
                            layer: Some(ent.layer.clone()),
                            color_index: ent.color_index,
                        };
                        Ok(GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "offset_polyline".into(),
                            succeeded: true,
                            summary: format!("Computed offset of straight polyline {handle} by {distance}."),
                            resulting_lines: vec![],
                            resulting_polylines: vec![poly_spec.clone()],
                            resulting_arcs: vec![],
                            resulting_modifications: vec![],
                            planned_operations: vec![CadOperation::CreatePolylines {
                                polylines: vec![poly_spec],
                            }],
                            support_matrix: matrix,
                        })
                    }
                    _ => Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        "Offset supports LINE, planar ARC, and straight-segment LWPOLYLINE entities.",
                    )),
                }
            }
            GeometryOperationRequest::Trim {
                target_handle,
                cutting_handles,
                keep_point,
            } => {
                let mut all_h = vec![target_handle.clone()];
                all_h.extend(cutting_handles);
                let insp = self.inspect_entities(all_h).await?;
                let target = insp
                    .entities
                    .iter()
                    .find(|e| e.handle.eq_ignore_ascii_case(&target_handle))
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Target handle '{target_handle}' not found."),
                        )
                    })?;
                let EntityGeometry::Line { start, end } = target.geometry else {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        "Trim target currently supports LINE entities (ARC/LWPOLYLINE targets rejected out-of-scope).",
                    ));
                };
                let mut cutters = Vec::new();
                for e in &insp.entities {
                    if e.handle.eq_ignore_ascii_case(&target_handle) {
                        continue;
                    }
                    cutters.extend(Self::extract_straight_segments(e)?);
                }
                let trimmed = trim_line_2d(start, end, &cutters, keep_point);
                Ok(match trimmed {
                    Some((ns, ne)) => {
                        let modification = Self::mk_line_endpoint_mod(target.handle.clone(), ns, ne);
                        GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "trim_line".into(),
                            succeeded: true,
                            summary: format!("Trimmed line {target_handle} in-place against {} cutting segment(s).", cutters.len()),
                            resulting_lines: vec![LineSpec {
                                start: ns,
                                end: ne,
                                layer: Some(target.layer.clone()),
                                color_index: target.color_index,
                            }],
                            resulting_polylines: vec![],
                            resulting_arcs: vec![],
                            resulting_modifications: vec![modification.clone()],
                            planned_operations: vec![CadOperation::ModifyEntities {
                                modifications: vec![modification],
                            }],
                            support_matrix: matrix,
                        }
                    }
                    None => GeometryOperationResult {
                        drawing_token: insp.drawing_token,
                        operation: "trim_line".into(),
                        succeeded: false,
                        summary: "No intersection found with cutting edges.".into(),
                        resulting_lines: vec![],
                        resulting_polylines: vec![],
                        resulting_arcs: vec![],
                        resulting_modifications: vec![],
                        planned_operations: vec![],
                        support_matrix: matrix,
                    },
                })
            }
            GeometryOperationRequest::Extend {
                target_handle,
                boundary_handles,
                extend_end,
            } => {
                let mut all_h = vec![target_handle.clone()];
                all_h.extend(boundary_handles);
                let insp = self.inspect_entities(all_h).await?;
                let target = insp
                    .entities
                    .iter()
                    .find(|e| e.handle.eq_ignore_ascii_case(&target_handle))
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Target handle '{target_handle}' not found."),
                        )
                    })?;
                let EntityGeometry::Line { start, end } = target.geometry else {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        "Extend target currently supports LINE entities (ARC/LWPOLYLINE targets rejected out-of-scope).",
                    ));
                };
                let mut bounds = Vec::new();
                for e in &insp.entities {
                    if e.handle.eq_ignore_ascii_case(&target_handle) {
                        continue;
                    }
                    bounds.extend(Self::extract_straight_segments(e)?);
                }
                let extended = extend_line_2d(start, end, &bounds, extend_end);
                Ok(match extended {
                    Some((ns, ne)) => {
                        let modification = Self::mk_line_endpoint_mod(target.handle.clone(), ns, ne);
                        GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "extend_line".into(),
                            succeeded: true,
                            summary: format!("Extended line {target_handle} in-place to nearest boundary edge."),
                            resulting_lines: vec![LineSpec {
                                start: ns,
                                end: ne,
                                layer: Some(target.layer.clone()),
                                color_index: target.color_index,
                            }],
                            resulting_polylines: vec![],
                            resulting_arcs: vec![],
                            resulting_modifications: vec![modification.clone()],
                            planned_operations: vec![CadOperation::ModifyEntities {
                                modifications: vec![modification],
                            }],
                            support_matrix: matrix,
                        }
                    }
                    None => GeometryOperationResult {
                        drawing_token: insp.drawing_token,
                        operation: "extend_line".into(),
                        succeeded: false,
                        summary: "No boundary edge intersected along extension ray.".into(),
                        resulting_lines: vec![],
                        resulting_polylines: vec![],
                        resulting_arcs: vec![],
                        resulting_modifications: vec![],
                        planned_operations: vec![],
                        support_matrix: matrix,
                    },
                })
            }
            GeometryOperationRequest::Fillet {
                handle_a,
                handle_b,
                radius,
                pick_point_a,
                pick_point_b,
            } => {
                if !radius.is_finite() || radius < 0.0 {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!("Fillet radius ({radius}) must be finite and >= 0."),
                    ));
                }
                let insp = self.inspect_entities(vec![handle_a.clone(), handle_b.clone()]).await?;
                let ent_a = insp
                    .entities
                    .iter()
                    .find(|e| e.handle.eq_ignore_ascii_case(&handle_a))
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Fillet handle_a '{handle_a}' not found."),
                        )
                    })?;
                let ent_b = insp
                    .entities
                    .iter()
                    .find(|e| e.handle.eq_ignore_ascii_case(&handle_b))
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Fillet handle_b '{handle_b}' not found."),
                        )
                    })?;
                let (
                    EntityGeometry::Line { start: a1, end: a2 },
                    EntityGeometry::Line { start: b1, end: b2 },
                ) = (ent_a.geometry.clone(), ent_b.geometry.clone())
                else {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        "Fillet currently supports two non-parallel LINE entities (ARC/LWPOLYLINE rejected out-of-scope).",
                    ));
                };
                let fillet = fillet_lines_2d(a1, a2, b1, b2, radius, pick_point_a, pick_point_b)
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::InvalidGeometry,
                            format!(
                                "Cannot fillet '{handle_a}' and '{handle_b}' with radius={radius} (lines may be parallel/collinear or radius exceeds kept segment lengths)."
                            ),
                        )
                    })?;
                let mod_a = Self::mk_line_endpoint_mod(ent_a.handle.clone(), fillet.line_a.0, fillet.line_a.1);
                let mod_b = Self::mk_line_endpoint_mod(ent_b.handle.clone(), fillet.line_b.0, fillet.line_b.1);
                let mut resulting_arcs = Vec::new();
                let mut planned_ops = vec![CadOperation::ModifyEntities {
                    modifications: vec![mod_a.clone(), mod_b.clone()],
                }];
                if let Some((center, r, sa, ea)) = fillet.arc {
                    let arc_spec = ArcSpec {
                        center,
                        radius: r,
                        start_angle_rad: sa,
                        end_angle_rad: ea,
                        normal: None,
                        layer: Some(ent_a.layer.clone()),
                        color_index: ent_a.color_index,
                    };
                    resulting_arcs.push(arc_spec.clone());
                    planned_ops.push(CadOperation::CreateArcs {
                        arcs: vec![arc_spec],
                    });
                }
                Ok(GeometryOperationResult {
                    drawing_token: insp.drawing_token,
                    operation: if radius <= DEFAULT_EPSILON {
                        "fillet_lines_corner".into()
                    } else {
                        "fillet_lines_arc".into()
                    },
                    succeeded: true,
                    summary: format!(
                        "Computed fillet (r={radius:.3}) between LINE '{handle_a}' and '{handle_b}' (in-place endpoint updates{}).",
                        if resulting_arcs.is_empty() { "" } else { " + tangent ARC" }
                    ),
                    resulting_lines: vec![
                        LineSpec {
                            start: fillet.line_a.0,
                            end: fillet.line_a.1,
                            layer: Some(ent_a.layer.clone()),
                            color_index: ent_a.color_index,
                        },
                        LineSpec {
                            start: fillet.line_b.0,
                            end: fillet.line_b.1,
                            layer: Some(ent_b.layer.clone()),
                            color_index: ent_b.color_index,
                        },
                    ],
                    resulting_polylines: vec![],
                    resulting_arcs,
                    resulting_modifications: vec![mod_a, mod_b],
                    planned_operations: planned_ops,
                    support_matrix: matrix,
                })
            }
            GeometryOperationRequest::Split {
                handle,
                split_point,
                tolerance,
            } => {
                let insp = self.inspect_entities(vec![handle.clone()]).await?;
                let ent = insp.entities.first().ok_or_else(|| {
                    StructuredError::new(
                        ErrorCode::HandleNotFound,
                        format!("Handle '{handle}' not found."),
                    )
                })?;
                let EntityGeometry::Line { start, end } = ent.geometry else {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidGeometry,
                        "Split currently supports LINE entities.",
                    ));
                };
                let split = split_line_at_point(start, end, split_point, tolerance.max(1e-4));
                Ok(match split {
                    Some(((a1, a2), (b1, b2))) => {
                        let lines = vec![
                            LineSpec {
                                start: a1,
                                end: a2,
                                layer: Some(ent.layer.clone()),
                                color_index: ent.color_index,
                            },
                            LineSpec {
                                start: b1,
                                end: b2,
                                layer: Some(ent.layer.clone()),
                                color_index: ent.color_index,
                            },
                        ];
                        GeometryOperationResult {
                            drawing_token: insp.drawing_token,
                            operation: "split_line".into(),
                            succeeded: true,
                            summary: format!("Split line {handle} into 2 segments."),
                            resulting_lines: lines.clone(),
                            resulting_polylines: vec![],
                            resulting_arcs: vec![],
                            resulting_modifications: vec![],
                            planned_operations: vec![
                                CadOperation::CreateLines { lines },
                                CadOperation::DeleteEntities {
                                    handles: vec![ent.handle.clone()],
                                },
                            ],
                            support_matrix: matrix,
                        }
                    }
                    None => GeometryOperationResult {
                        drawing_token: insp.drawing_token,
                        operation: "split_line".into(),
                        succeeded: false,
                        summary: "Split point does not lie strictly on line within tolerance.".into(),
                        resulting_lines: vec![],
                        resulting_polylines: vec![],
                        resulting_arcs: vec![],
                        resulting_modifications: vec![],
                        planned_operations: vec![],
                        support_matrix: matrix,
                    },
                })
            }
            GeometryOperationRequest::Join { handles, tolerance } => {
                let insp = self.inspect_entities(handles).await?;
                let lines: Vec<LineSpec> = insp
                    .entities
                    .iter()
                    .filter_map(|e| match e.geometry {
                        EntityGeometry::Line { start, end } => Some(LineSpec {
                            start,
                            end,
                            layer: Some(e.layer.clone()),
                            color_index: e.color_index,
                        }),
                        _ => None,
                    })
                    .collect();
                let joined = join_connected_lines_to_polylines(&lines, tolerance.max(1e-4));
                let planned = if joined.is_empty() {
                    vec![]
                } else {
                    vec![CadOperation::CreatePolylines {
                        polylines: joined.clone(),
                    }]
                };
                Ok(GeometryOperationResult {
                    drawing_token: insp.drawing_token,
                    operation: "join_lines".into(),
                    succeeded: !joined.is_empty(),
                    summary: format!(
                        "Joined {} line(s) into {} polyline chain(s).",
                        lines.len(),
                        joined.len()
                    ),
                    resulting_lines: vec![],
                    resulting_polylines: joined,
                    resulting_arcs: vec![],
                    resulting_modifications: vec![],
                    planned_operations: planned,
                    support_matrix: matrix,
                })
            }
        }
    }

    /// Compare post-execution geometry operation results directly against both the planned
    /// geometry and the pre-execution source entity's live WCS bounds/position.
    pub fn verify_geometry_operation_result(
        request: &GeometryOperationRequest,
        source_entities: &HashMap<String, CadEntity>,
        computed: &GeometryOperationResult,
        result_entities: &[CadEntity],
    ) -> Vec<String> {
        let mut discrepancies = Vec::new();
        let bbox_xy_gap = |a: BoundingBox3D, b: BoundingBox3D| -> f64 {
            let gx = (a.min.x - b.max.x).max(b.min.x - a.max.x).max(0.0);
            let gy = (a.min.y - b.max.y).max(b.min.y - a.max.y).max(0.0);
            gx.hypot(gy)
        };
        let effective_bb = |ent: &CadEntity| -> Option<BoundingBox3D> {
            ent.bounds.or_else(|| compute_bounds(&ent.geometry))
        };

        for res in result_entities {
            if let Some(err) = check_geometry_bounds_consistency(res) {
                discrepancies.push(err);
            }
        }

        match request {
            GeometryOperationRequest::Offset {
                handle,
                distance,
                side,
            } => {
                let d = distance.abs();
                let Some(src) = source_entities.get(&handle.trim().to_uppercase()) else {
                    discrepancies.push(format!(
                        "Offset verification missing pre-execution source handle '{handle}'."
                    ));
                    return discrepancies;
                };
                let Some(res) = result_entities.first() else {
                    discrepancies.push(format!(
                        "Offset of '{handle}' produced no re-readable result entity."
                    ));
                    return discrepancies;
                };

                // 1. Compare live result position directly against original source WCS bounds.
                if let (Some(src_bb), Some(res_bb)) = (effective_bb(src), effective_bb(res)) {
                    let gap = bbox_xy_gap(res_bb, src_bb);
                    if gap > d + 2.0 {
                        discrepancies.push(format!(
                            "Offset result '{}' XY bounds [{:.2}..{:.2}, {:.2}..{:.2}] are {:.2} away from source '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}] (exceeds offset distance {:.2}).",
                            res.handle,
                            res_bb.min.x,
                            res_bb.max.x,
                            res_bb.min.y,
                            res_bb.max.y,
                            gap,
                            src.handle,
                            src_bb.min.x,
                            src_bb.max.x,
                            src_bb.min.y,
                            src_bb.max.y,
                            d
                        ));
                    }
                    if let EntityGeometry::Polyline { closed: true, .. } = &src.geometry {
                        if matches!(side, Some(OffsetSide::Inward)) {
                            let tol = 2.0;
                            if res_bb.min.x < src_bb.min.x - tol
                                || res_bb.max.x > src_bb.max.x + tol
                                || res_bb.min.y < src_bb.min.y - tol
                                || res_bb.max.y > src_bb.max.y + tol
                            {
                                discrepancies.push(format!(
                                    "Inward offset result '{}' XY bounds [{:.2}..{:.2}, {:.2}..{:.2}] fall outside closed source '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                    res.handle,
                                    res_bb.min.x,
                                    res_bb.max.x,
                                    res_bb.min.y,
                                    res_bb.max.y,
                                    src.handle,
                                    src_bb.min.x,
                                    src_bb.max.x,
                                    src_bb.min.y,
                                    src_bb.max.y
                                ));
                            }
                        }
                    }
                }

                // 2. Compare live result geometry against planned geometry.
                if let (Some(plan_pl), EntityGeometry::Polyline { vertices, .. }) =
                    (computed.resulting_polylines.first(), &res.geometry)
                {
                    if vertices.len() != plan_pl.vertices.len() {
                        discrepancies.push(format!(
                            "Offset polyline '{}' vertex count {} != planned count {}.",
                            res.handle,
                            vertices.len(),
                            plan_pl.vertices.len()
                        ));
                    } else {
                        for (i, (p, a)) in plan_pl.vertices.iter().zip(vertices.iter()).enumerate()
                        {
                            let err = (a.x - p.x).hypot(a.y - p.y);
                            if err > 1.0 {
                                discrepancies.push(format!(
                                    "Offset polyline '{}' vertex[{i}] at ({:.2}, {:.2}) != planned ({:.2}, {:.2}).",
                                    res.handle, a.x, a.y, p.x, p.y
                                ));
                                break;
                            }
                        }
                    }
                } else if let (Some(plan_ln), EntityGeometry::Line { start, end }) =
                    (computed.resulting_lines.first(), &res.geometry)
                {
                    let err = (start.x - plan_ln.start.x)
                        .hypot(start.y - plan_ln.start.y)
                        .max((end.x - plan_ln.end.x).hypot(end.y - plan_ln.end.y));
                    if err > 1.0 {
                        discrepancies.push(format!(
                            "Offset line '{}' endpoints drifted {:.2} from planned geometry.",
                            res.handle, err
                        ));
                    }
                } else if let (
                    Some(plan_arc),
                    EntityGeometry::Arc { center, radius, .. },
                ) = (computed.resulting_arcs.first(), &res.geometry)
                {
                    let err = (center.x - plan_arc.center.x)
                        .hypot(center.y - plan_arc.center.y)
                        .max((radius - plan_arc.radius).abs());
                    if err > 1.0 {
                        discrepancies.push(format!(
                            "Offset arc '{}' center/radius drifted {:.2} from planned geometry.",
                            res.handle, err
                        ));
                    }
                }
            }
            GeometryOperationRequest::Trim { target_handle, .. } => {
                if let (Some(src), Some(res)) = (
                    source_entities.get(&target_handle.trim().to_uppercase()),
                    result_entities
                        .iter()
                        .find(|e| e.handle.eq_ignore_ascii_case(target_handle)),
                ) {
                    if let (Some(src_bb), Some(res_bb)) = (effective_bb(src), effective_bb(res)) {
                        let tol = 2.0;
                        if res_bb.min.x < src_bb.min.x - tol
                            || res_bb.max.x > src_bb.max.x + tol
                            || res_bb.min.y < src_bb.min.y - tol
                            || res_bb.max.y > src_bb.max.y + tol
                        {
                            discrepancies.push(format!(
                                "Trim result '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}] exceed source bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                res.handle, res_bb.min.x, res_bb.max.x, res_bb.min.y, res_bb.max.y, src_bb.min.x, src_bb.max.x, src_bb.min.y, src_bb.max.y
                            ));
                        }
                    }
                }
            }
            GeometryOperationRequest::Extend { target_handle, .. } => {
                if let (Some(src), Some(res)) = (
                    source_entities.get(&target_handle.trim().to_uppercase()),
                    result_entities
                        .iter()
                        .find(|e| e.handle.eq_ignore_ascii_case(target_handle)),
                ) {
                    if let (Some(src_bb), Some(res_bb)) = (effective_bb(src), effective_bb(res)) {
                        let tol = 2.0;
                        if res_bb.min.x > src_bb.min.x + tol
                            || res_bb.max.x < src_bb.max.x - tol
                            || res_bb.min.y > src_bb.min.y + tol
                            || res_bb.max.y < src_bb.max.y - tol
                        {
                            discrepancies.push(format!(
                                "Extend result '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}] do not contain original source bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                res.handle, res_bb.min.x, res_bb.max.x, res_bb.min.y, res_bb.max.y, src_bb.min.x, src_bb.max.x, src_bb.min.y, src_bb.max.y
                            ));
                        }
                    }
                }
            }
            GeometryOperationRequest::Split { handle, .. } => {
                if let Some(src) = source_entities.get(&handle.trim().to_uppercase()) {
                    if let Some(src_bb) = effective_bb(src) {
                        let tol = 2.0;
                        for res in result_entities {
                            if let Some(res_bb) = effective_bb(res) {
                                if res_bb.min.x < src_bb.min.x - tol
                                    || res_bb.max.x > src_bb.max.x + tol
                                    || res_bb.min.y < src_bb.min.y - tol
                                    || res_bb.max.y > src_bb.max.y + tol
                                {
                                    discrepancies.push(format!(
                                        "Split segment '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}] exceed source '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                        res.handle, res_bb.min.x, res_bb.max.x, res_bb.min.y, res_bb.max.y, src.handle, src_bb.min.x, src_bb.max.x, src_bb.min.y, src_bb.max.y
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            GeometryOperationRequest::Join { .. } => {
                let mut src_pts = Vec::new();
                for src in source_entities.values() {
                    if let Some(bb) = effective_bb(src) {
                        src_pts.push(bb.min);
                        src_pts.push(bb.max);
                    }
                }
                if let Some(src_union) = BoundingBox3D::from_points(&src_pts) {
                    let tol = 2.0;
                    for res in result_entities {
                        if let Some(res_bb) = effective_bb(res) {
                            if res_bb.min.x < src_union.min.x - tol
                                || res_bb.max.x > src_union.max.x + tol
                                || res_bb.min.y < src_union.min.y - tol
                                || res_bb.max.y > src_union.max.y + tol
                            {
                                discrepancies.push(format!(
                                    "Joined polyline '{}' bounds [{:.2}..{:.2}, {:.2}..{:.2}] fall outside source envelope [{:.2}..{:.2}, {:.2}..{:.2}].",
                                    res.handle, res_bb.min.x, res_bb.max.x, res_bb.min.y, res_bb.max.y, src_union.min.x, src_union.max.x, src_union.min.y, src_union.max.y
                                ));
                            }
                        }
                    }
                }
            }
            GeometryOperationRequest::Fillet { .. } => {
                // In-place line endpoint checks are enforced by verify_modified_entity_positions;
                // verify any created tangent arc matches planned geometry.
                if let Some(plan_arc) = computed.resulting_arcs.first() {
                    if let Some(res_arc) = result_entities
                        .iter()
                        .find(|e| matches!(e.geometry, EntityGeometry::Arc { .. }))
                    {
                        if let EntityGeometry::Arc { center, radius, .. } = &res_arc.geometry {
                            let err = (center.x - plan_arc.center.x)
                                .hypot(center.y - plan_arc.center.y)
                                .max((radius - plan_arc.radius).abs());
                            if err > 1.0 {
                                discrepancies.push(format!(
                                    "Fillet arc '{}' center/radius drifted {:.2} from planned geometry.",
                                    res_arc.handle, err
                                ));
                            }
                        }
                    }
                }
            }
        }
        discrepancies
    }

    /// Preview-first transactional write-back for `offset`, `trim`, `extend`, `fillet`, `split`, `join`.
    /// Preserves Handle/XDATA/KTS_DATA_ID on in-place LINE edits (`trim`/`extend`/`fillet`) and routes
    /// through the full P0.4 idempotent, token-guarded, verified, rollback-capable pipeline.
    pub async fn apply_geometry_operation(
        &self,
        drawing_token: Option<String>,
        request: GeometryOperationRequest,
        dry_run: bool,
        confirm_high_risk: bool,
        idempotency_key: Option<String>,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        let source_handles: Vec<String> = match &request {
            GeometryOperationRequest::Offset { handle, .. }
            | GeometryOperationRequest::Split { handle, .. } => vec![handle.clone()],
            GeometryOperationRequest::Trim {
                target_handle,
                cutting_handles,
                ..
            } => {
                let mut v = vec![target_handle.clone()];
                v.extend(cutting_handles.iter().cloned());
                v
            }
            GeometryOperationRequest::Extend {
                target_handle,
                boundary_handles,
                ..
            } => {
                let mut v = vec![target_handle.clone()];
                v.extend(boundary_handles.iter().cloned());
                v
            }
            GeometryOperationRequest::Fillet {
                handle_a, handle_b, ..
            } => vec![handle_a.clone(), handle_b.clone()],
            GeometryOperationRequest::Join { handles, .. } => handles.clone(),
        };
        let mut source_entities: HashMap<String, CadEntity> = HashMap::new();
        if !source_handles.is_empty() {
            if let Ok(pre_insp) = self.inspect_entities(source_handles).await {
                for e in pre_insp.entities {
                    source_entities.insert(e.handle.to_uppercase(), e);
                }
            }
        }

        let computed = self.compute_geometry_operation(request.clone()).await?;
        if !computed.succeeded || computed.planned_operations.is_empty() {
            return Err(StructuredError::new(
                ErrorCode::InvalidGeometry,
                format!("Geometry operation '{}' produced no executable edit: {}", computed.operation, computed.summary),
            ));
        }
        let target_token = drawing_token.or(Some(computed.drawing_token.clone()));
        if dry_run || self.policy.permission_mode == PermissionMode::ReadOnly {
            let plan = self
                .plan_operations(
                    target_token,
                    Some(format!("Geometry {}: {}", computed.operation, computed.summary)),
                    computed.planned_operations,
                )
                .await?;
            return Ok(DirectMutationOutcome::DryRun { plan });
        }
        // Single-op shortcut goes through run_direct_mutation_idempotent; multi-op (e.g. Fillet with ARC)
        // goes through plan_operations + execute_operations_idempotent!
        let outcome = if computed.planned_operations.len() == 1 {
            self.run_direct_mutation_idempotent(
                target_token,
                &format!("Geometry {}", computed.operation),
                computed.planned_operations[0].clone(),
                false,
                confirm_high_risk,
                idempotency_key,
            )
            .await?
        } else {
            let plan = self
                .plan_operations(
                    target_token,
                    Some(format!("Geometry {}: {}", computed.operation, computed.summary)),
                    computed.planned_operations.clone(),
                )
                .await?;
            if !plan.validation.valid {
                return Ok(DirectMutationOutcome::DryRun { plan });
            }
            let report = self
                .execute_operations_idempotent(&plan.plan_id, confirm_high_risk, idempotency_key)
                .await?;
            DirectMutationOutcome::Executed { report }
        };

        if let DirectMutationOutcome::Executed { ref report } = outcome {
            let mut touched = Vec::new();
            touched.extend(report.created_handles.iter().cloned());
            touched.extend(report.modified_handles.iter().cloned());
            if !touched.is_empty() {
                let post_insp = self.inspect_entities(touched).await?;
                let pos_errs = Self::verify_geometry_operation_result(
                    &request,
                    &source_entities,
                    &computed,
                    &post_insp.entities,
                );
                if !pos_errs.is_empty() {
                    return Err(StructuredError::new(
                        ErrorCode::VerificationFailed,
                        format!(
                            "Post-execution geometry position verification failed for '{}': {}",
                            computed.operation,
                            pos_errs.join("; ")
                        ),
                    )
                    .with_details(serde_json::json!({
                        "execution_id": report.execution_id,
                        "operation": computed.operation,
                        "discrepancies": pos_errs,
                        "created_handles": report.created_handles,
                        "modified_handles": report.modified_handles
                    })));
                }
            }
        }
        Ok(outcome)
    }

    pub async fn assign_persistent_ids(
        &self,
        handles: Vec<String>,
        remint_duplicates: bool,
        audit_all_model_space: bool,
    ) -> Result<AssignPersistentIdsResult, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }
        if !audit_all_model_space && (handles.is_empty() || handles.len() > 200) {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "assign_persistent_ids requires 1..=200 handles (or audit_all_model_space=true).",
            ));
        }
        let (mut res, timings): (AssignPersistentIdsResult, StageTimings) = self
            .bridge_call_timed(
                "assign_kts_ids",
                serde_json::json!({
                    "handles": handles,
                    "remint_duplicates": remint_duplicates,
                    "audit_all_model_space": audit_all_model_space
                }),
                Some(30_000),
            )
            .await?;
        res.timings = Some(timings);
        Ok(res)
    }

    // -------------------------------------------------------------------------
    // 25..28 v0.2.2 Real-DWG Hardening Tools
    // -------------------------------------------------------------------------

    pub async fn inspect_block_definition(
        &self,
        block_name: Option<String>,
        block_reference_handle: Option<String>,
        max_depth: u8,
        max_entities: usize,
    ) -> Result<InspectBlockDefinitionResult, StructuredError> {
        if block_name.as_deref().unwrap_or("").trim().is_empty()
            && block_reference_handle.as_deref().unwrap_or("").trim().is_empty()
        {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "inspect_block_definition requires either 'block_name' or 'block_reference_handle'.",
            ));
        }
        let (mut res, timings): (InspectBlockDefinitionResult, StageTimings) = self
            .bridge_call_timed(
                "inspect_block_definition",
                serde_json::json!({
                    "block_name": block_name,
                    "block_reference_handle": block_reference_handle,
                    "max_depth": max_depth.clamp(1, 5),
                    "max_entities": max_entities.clamp(1, 10_000)
                }),
                Some(30_000),
            )
            .await?;
        for e in &mut res.entities {
            normalize_entity_texts(e);
        }
        res.timings = Some(timings);
        Ok(res)
    }

    pub async fn list_layouts(&self) -> Result<ListLayoutsResult, StructuredError> {
        let (mut res, timings): (ListLayoutsResult, StageTimings) = self
            .bridge_call_timed("list_layouts", serde_json::json!({}), None)
            .await?;
        res.timings = Some(timings);
        Ok(res)
    }

    pub async fn detect_drawing_clusters(
        &self,
        cluster_gap_distance: f64,
        min_cluster_entities: usize,
        max_entities: usize,
    ) -> Result<DetectDrawingClustersResult, StructuredError> {
        let fetched = self
            .fetch_entities_for_analysis(None, None, max_entities, false, None)
            .await?;
        let t0 = Instant::now();
        let report =
            detect_drawing_clusters(&fetched.entities, cluster_gap_distance, min_cluster_entities);
        let analysis_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(DetectDrawingClustersResult {
            drawing_token: fetched.drawing_token,
            total_available_entities: fetched.total_available_entities,
            data_truncated: fetched.data_truncated,
            warnings: fetched.warnings,
            analysis_ms,
            report,
        })
    }

    pub async fn save_drawing(
        &self,
        save_as_path: Option<String>,
        confirm_overwrite_source: bool,
    ) -> Result<SaveDrawingResult, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }
        let (mut res, timings): (SaveDrawingResult, StageTimings) = self
            .bridge_call_timed(
                "save_drawing",
                serde_json::json!({
                    "save_as_path": save_as_path,
                    "confirm_overwrite_source": confirm_overwrite_source
                }),
                Some(60_000),
            )
            .await?;
        res.timings = Some(timings);
        if res.size_bytes > 0 {
            if let Some(dwg_id) = extract_drawing_id_from_token(&res.drawing_token_after) {
                let _ = self.journal.mark_drawing_persisted(&dwg_id, &res.saved_path);
            }
        }
        Ok(res)
    }

    // -------------------------------------------------------------------------
    // 29..35 v0.2.4 Architectural Drafting Tools (P0 / P1 / P2)
    // -------------------------------------------------------------------------

    pub async fn create_texts(
        &self,
        drawing_token: Option<String>,
        texts: Vec<TextSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_texts",
            CadOperation::CreateTexts { texts },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_mtexts(
        &self,
        drawing_token: Option<String>,
        mtexts: Vec<MTextSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_mtexts",
            CadOperation::CreateMTexts { mtexts },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_mleaders(
        &self,
        drawing_token: Option<String>,
        mleaders: Vec<MLeaderSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_mleaders",
            CadOperation::CreateMLeaders { mleaders },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_hatches(
        &self,
        drawing_token: Option<String>,
        hatches: Vec<HatchSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_hatches",
            CadOperation::CreateHatches { hatches },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn create_dimensions(
        &self,
        drawing_token: Option<String>,
        dimensions: Vec<DimensionSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_dimensions",
            CadOperation::CreateDimensions { dimensions },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn insert_blocks(
        &self,
        drawing_token: Option<String>,
        blocks: Vec<BlockInsertSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct insert_blocks",
            CadOperation::InsertBlocks { blocks },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn manage_layers(
        &self,
        drawing_token: Option<String>,
        layers: Vec<LayerMutationSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct manage_layers",
            CadOperation::ManageLayers { layers },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    pub async fn capture_view(
        &self,
        output_path: String,
        window: Option<BoundingBox3D>,
        layout_name: Option<String>,
        width_px: u32,
        height_px: u32,
    ) -> Result<CaptureViewResult, StructuredError> {
        let trimmed = output_path.trim();
        if trimmed.is_empty() || !trimmed.to_ascii_lowercase().ends_with(".png") {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "capture_view requires output_path ending with '.png'.",
            ));
        }
        let (mut res, timings): (CaptureViewResult, StageTimings) = self
            .bridge_call_timed(
                "capture_view",
                serde_json::json!({
                    "output_path": trimmed,
                    "window": window,
                    "layout_name": layout_name,
                    "width_px": width_px.clamp(320, 4096),
                    "height_px": height_px.clamp(240, 4096)
                }),
                Some(60_000),
            )
            .await?;
        res.timings = Some(timings);
        Ok(res)
    }

    // -------------------------------------------------------------------------
    // 36..37 v0.3.0-alpha.1 Architectural Recognition & Native AutoCAD Tables
    // -------------------------------------------------------------------------

    pub async fn create_tables(
        &self,
        drawing_token: Option<String>,
        tables: Vec<TableSpec>,
        dry_run: bool,
        confirm_high_risk: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_tables",
            CadOperation::CreateTables { tables },
            dry_run,
            confirm_high_risk,
        )
        .await
    }

    /// Preview-first empty-zone & collision planner for CAD tables, existing table relocations,
    /// TEXT, MTEXT, DIM, symbols/blocks, and annotations inside an explicitly authorized rectangular zone.
    /// NEVER writes to the DWG.
    #[allow(clippy::too_many_arguments)]
    pub async fn plan_object_placement(
        &self,
        approved_zone: BoundingBox3D,
        items: Vec<PlacementTargetSpec>,
        paper_margin_mm: Option<f64>,
        sheet_scale: Option<f64>,
        clearance: Option<f64>,
        sheet_rotation_deg: f64,
        owner_space: project_schema::DrawingSpace,
        exclude_handles: Vec<String>,
    ) -> Result<PlanObjectPlacementResult, StructuredError> {
        self.plan_object_placement_with_layout(
            approved_zone,
            items,
            paper_margin_mm,
            sheet_scale,
            clearance,
            sheet_rotation_deg,
            owner_space,
            exclude_handles,
            None,
            None,
            vec![],
            None,
        )
        .await
    }

    /// Extended P0 + P1 preview-first placement planner supporting:
    /// - P0.2 strict `exclude_handles` verification (only verified relocating handles allowed),
    /// - P0.3 fail-closed unmeasurable entity reporting (`unmeasurable_entities`),
    /// - P1 architectural sheet-context recognition (floor plans, titles, floor/option/scale),
    ///   source-plan proximity prioritization, 5-factor layout scorecard, dedicated-sheet
    ///   recommendation, and architect multi-zone selection & side-by-side preview (`candidate_zones`).
    #[allow(clippy::too_many_arguments)]
    pub async fn plan_object_placement_with_layout(
        &self,
        approved_zone: BoundingBox3D,
        items: Vec<PlacementTargetSpec>,
        paper_margin_mm: Option<f64>,
        sheet_scale: Option<f64>,
        clearance: Option<f64>,
        sheet_rotation_deg: f64,
        owner_space: project_schema::DrawingSpace,
        exclude_handles: Vec<String>,
        target_floor: Option<String>,
        target_option: Option<String>,
        candidate_zones: Vec<recognition::NamedPlacementZone>,
        preferred_zone_id: Option<String>,
    ) -> Result<PlanObjectPlacementResult, StructuredError> {
        if owner_space != project_schema::DrawingSpace::ModelSpace {
            return Err(StructuredError::new(
                ErrorCode::UnsupportedSpace,
                format!(
                    "Placement planning in {:?} is not yet supported; refusing to fall back to ModelSpace.",
                    owner_space
                ),
            ));
        }
        if items.is_empty() || items.len() > 25 {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "plan_object_placement requires 1..=25 items.",
            ));
        }
        let eff_scale = sheet_scale.unwrap_or(100.0);
        let eff_clearance = match clearance {
            Some(c) => c,
            None => {
                let pm = paper_margin_mm.unwrap_or(3.0);
                pm * eff_scale
            }
        };
        if !eff_clearance.is_finite() || eff_clearance <= 0.0 || !sheet_rotation_deg.is_finite() {
            return Err(StructuredError::new(
                ErrorCode::InvalidGeometry,
                format!(
                    "Invalid clearance ({eff_clearance}) or sheet_rotation_deg ({sheet_rotation_deg})."
                ),
            ));
        }

        // P0.2 Strict exclude_handles Governance:
        // ONLY handles explicitly declared as relocating (`existing_table_handle` or `relocating_handle`)
        // AND verified to exist in the active drawing may be excluded from obstacle scanning.
        let mut declared_relocating: Vec<String> = Vec::new();
        for it in &items {
            for opt_h in [&it.existing_table_handle, &it.relocating_handle] {
                if let Some(h) = opt_h {
                    let clean = h.trim();
                    if !clean.is_empty()
                        && !declared_relocating
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(clean))
                    {
                        declared_relocating.push(clean.to_string());
                    }
                }
            }
        }
        for eh in &exclude_handles {
            let clean = eh.trim();
            if clean.is_empty() {
                continue;
            }
            if !declared_relocating
                .iter()
                .any(|x| x.eq_ignore_ascii_case(clean))
            {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!(
                        "P0.2: Handle '{clean}' in exclude_handles is not a verified relocating object declared in items[]; arbitrary obstacles cannot be excluded."
                    ),
                )
                .with_handle(clean.to_string()));
            }
        }
        // Verify every declared relocating handle actually exists in the drawing
        let mut existing_table_titles: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        if !declared_relocating.is_empty() {
            let insp = self.inspect_entities(declared_relocating.clone()).await?;
            if !insp.missing_handles.is_empty() {
                return Err(StructuredError::new(
                    ErrorCode::HandleNotFound,
                    format!(
                        "P0.2: Relocating handle(s) {:?} do not exist in the active drawing.",
                        insp.missing_handles
                    ),
                ));
            }
            for e in &insp.entities {
                if let project_schema::EntityGeometry::Table { cells, .. } = &e.geometry {
                    if let Some(row0) = cells.first() {
                        if let Some(title0) = row0.first() {
                            if !title0.trim().is_empty() {
                                existing_table_titles
                                    .insert(e.handle.to_uppercase(), title0.trim().to_string());
                            }
                        }
                    }
                }
            }
        }
        let all_excludes = declared_relocating;

        // 1. Measure all requested items first via dry-run GenerateLayout (zero DWG writes)
        let mut measured_items: Vec<(Point3D, BoundingBox3D, Option<MeasureTableLayoutResult>)> =
            Vec::with_capacity(items.len());
        for (idx, item) in items.iter().enumerate() {
            let measured = if let Some(h) = &item.existing_table_handle {
                let (m, _): (MeasureTableLayoutResult, _) = self
                    .bridge_call_timed(
                        "measure_table_layout",
                        serde_json::json!({
                            "existing_handle": h,
                            "table_update": item.table_update,
                            "translate": item.translate,
                        }),
                        None,
                    )
                    .await?;
                (m.position, m.bounds, Some(m))
            } else if let Some(tbl) = &item.table {
                let (m, _): (MeasureTableLayoutResult, _) = self
                    .bridge_call_timed(
                        "measure_table_layout",
                        serde_json::json!({
                            "table": tbl,
                        }),
                        None,
                    )
                    .await?;
                (m.position, m.bounds, Some(m))
            } else if let Some(fb) = item.footprint_bounds {
                let pos = item
                    .requested_position
                    .unwrap_or(Point3D::new(fb.min.x, fb.max.y, fb.min.z));
                (pos, fb, None)
            } else {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!(
                        "items[{idx}] must supply `table`, `existing_table_handle`, or `footprint_bounds`."
                    ),
                ));
            };
            measured_items.push(measured);
        }

        // Helper to compute scan window covering a zone + optional footprints
        let pad = eff_clearance + 150.0;
        let compute_scan_window = |zone: BoundingBox3D, include_measured: bool| -> BoundingBox3D {
            let zw = (zone.max.x - zone.min.x).abs();
            let zh = (zone.max.y - zone.min.y).abs();
            let mut sw = if sheet_rotation_deg.abs() < 1e-9 {
                BoundingBox3D {
                    min: Point3D::new(zone.min.x - pad, zone.min.y - pad, -1e9),
                    max: Point3D::new(zone.max.x + pad, zone.max.y + pad, 1e9),
                }
            } else {
                let corners_s = [
                    (zone.min.x - pad, zone.min.y - pad),
                    (zone.max.x + pad, zone.min.y - pad),
                    (zone.max.x + pad, zone.max.y + pad),
                    (zone.min.x - pad, zone.max.y + pad),
                ];
                let w_pts: Vec<Point3D> = corners_s
                    .iter()
                    .map(|&(sx, sy)| {
                        let (wx, wy) =
                            geometry_core::sheet_vec_to_world_2d(sx, sy, sheet_rotation_deg);
                        Point3D::xy(wx, wy)
                    })
                    .collect();
                BoundingBox3D::from_points(&w_pts).unwrap_or(BoundingBox3D {
                    min: Point3D::new(zone.min.x - zw - pad, zone.min.y - zh - pad, -1e9),
                    max: Point3D::new(zone.max.x + zw + pad, zone.max.y + zh + pad, 1e9),
                })
            };
            if include_measured {
                for (_, mb, _) in &measured_items {
                    sw.min.x = sw.min.x.min(mb.min.x - pad);
                    sw.min.y = sw.min.y.min(mb.min.y - pad);
                    sw.max.x = sw.max.x.max(mb.max.x + pad);
                    sw.max.y = sw.max.y.max(mb.max.y + pad);
                }
            }
            sw
        };

        // 1b. P1 Architectural Sheet Context Analysis (sheet + broader drawing for multi-frame, multi-option & convention learning)
        let primary_title = items.first().and_then(|it| {
            it.table_update
                .as_ref()
                .and_then(|u| u.title.clone())
                .or_else(|| it.table.as_ref().and_then(|t| t.title.clone()))
                .or_else(|| {
                    it.existing_table_handle
                        .as_ref()
                        .and_then(|h| existing_table_titles.get(&h.to_uppercase()).cloned())
                })
        });
        let primary_text_height = items.first().and_then(|it| {
            it.table_update
                .as_ref()
                .and_then(|u| u.text_height)
                .or_else(|| it.table.as_ref().and_then(|t| t.text_height))
        });
        let sheet_entities = self
            .fetch_entities_for_analysis(None, Some(approved_zone), 5000, false, None)
            .await
            .map(|r| r.entities)
            .unwrap_or_default();
        let drawing_entities = self
            .fetch_entities_for_analysis(None, None, 5000, false, None)
            .await
            .map(|r| r.entities)
            .unwrap_or_else(|_| sheet_entities.clone());
        let sheet_context = recognition::analyze_sheet_context_with_drawing(
            approved_zone,
            &sheet_entities,
            &drawing_entities,
            primary_title.as_deref(),
            target_floor.as_deref(),
            target_option.as_deref(),
            &all_excludes,
        );

        // 2. Complete obstacle scan covering the active sheet and all requested footprints
        let scan_window = compute_scan_window(approved_zone, true);
        let (scan, _): (ScanPlacementObstaclesResult, _) = self
            .bridge_call_timed(
                "scan_placement_obstacles",
                serde_json::json!({
                    "owner_space": "model_space",
                    "approved_zone": approved_zone,
                    "scan_window": scan_window,
                    "exclude_handles": all_excludes,
                }),
                None,
            )
            .await?;
        let base_token = scan.drawing_token.clone();

        // Helper: compute minimum 2D gap from a placed rect to all obstacles in sheet coordinates
        let min_gap_to_obstacles =
            |r: geometry_core::Rect, obs: &[geometry_core::Rect]| -> Option<f64> {
                let mut best = f64::INFINITY;
                for o in obs {
                    let dx = if r.right < o.left {
                        o.left - r.right
                    } else if o.right < r.left {
                        r.left - o.right
                    } else {
                        0.0
                    };
                    let dy = if r.top < o.bottom {
                        o.bottom - r.top
                    } else if o.top < r.bottom {
                        r.bottom - o.top
                    } else {
                        0.0
                    };
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < best {
                        best = d;
                    }
                }
                if best.is_finite() {
                    Some(best)
                } else {
                    None
                }
            };

        let zone_rect = geometry_core::Rect::from_bbox_2d(&approved_zone);
        let mut occupied_rects: Vec<geometry_core::Rect> = scan
            .obstacles
            .iter()
            .map(|o| {
                geometry_core::world_rect_to_sheet_rect(
                    geometry_core::Rect::from_bbox_2d(&o.bounds),
                    sheet_rotation_deg,
                )
            })
            .collect();
        let mut obstacle_meta: Vec<PlacementObstacleMeta> = scan
            .obstacles
            .iter()
            .map(|o| PlacementObstacleMeta {
                handle: o.handle.clone(),
                entity_type: o.entity_type.clone(),
                layer: o.layer.clone(),
                block_name: o.block_name.clone(),
                bounds: o.bounds,
            })
            .collect();

        let mut planned_items = Vec::with_capacity(items.len());

        // 3. Validate and plan each item sequentially inside default approved_zone (reserving batch slots)
        for (idx, (item, (measured_pos, measured_bounds, measured_meta))) in
            items.iter().zip(measured_items.iter()).enumerate()
        {
            let measured_pos = *measured_pos;
            let measured_bounds = *measured_bounds;
            let req_sheet_rect = geometry_core::world_rect_to_sheet_rect(
                geometry_core::Rect::from_bbox_2d(&measured_bounds),
                sheet_rotation_deg,
            );
            let item_text_h = item
                .table_update
                .as_ref()
                .and_then(|u| u.text_height)
                .or_else(|| item.table.as_ref().and_then(|t| t.text_height))
                .or(primary_text_height);

            let scene = geometry_core::Scene {
                zone: Some(zone_rect),
                occupied: &occupied_rects,
                complete: scan.complete,
                clearance: eff_clearance,
            };

            let validate_res = scene.validate(req_sheet_rect);
            let collision_indices = scene.find_all_collisions(req_sheet_rect);
            let collisions: Vec<PlacementCollisionDetail> = collision_indices
                .iter()
                .filter_map(|&ci| obstacle_meta.get(ci))
                .map(|m| PlacementCollisionDetail {
                    handle: m.handle.clone(),
                    entity_type: m.entity_type.clone(),
                    layer: m.layer.clone(),
                    block_name: m.block_name.clone(),
                    bounds: m.bounds,
                })
                .collect();

            let requested_status = match &validate_res {
                Ok(()) => "VALID".to_string(),
                Err(geometry_core::Stop::Collision(_)) => "COLLISION".to_string(),
                Err(geometry_core::Stop::OutsideZone) => "OUTSIDE_ZONE".to_string(),
                Err(geometry_core::Stop::IncompleteScan) => "INCOMPLETE_SCAN".to_string(),
                Err(geometry_core::Stop::MissingZone) => "MISSING_ZONE".to_string(),
                Err(geometry_core::Stop::NoSpace) => "NO_SAFE_TABLE_LOCATION".to_string(),
                Err(geometry_core::Stop::SearchLimit) => "SEARCH_LIMIT".to_string(),
                Err(geometry_core::Stop::InvalidGeometry) => "INVALID_GEOMETRY".to_string(),
            };

            let mut best_prop: Option<(
                geometry_core::Rect,
                recognition::ArchitecturalPlacementEvaluation,
                Point3D,
                BoundingBox3D,
                Point3D,
            )> = None;
            let mut last_stop: Option<geometry_core::Stop> = None;

            let mut trial_rects: Vec<geometry_core::Rect> = Vec::new();
            if sheet_rotation_deg.abs() < 1e-9 && validate_res.is_err() {
                let rw = req_sheet_rect.right - req_sheet_rect.left;
                let rh = req_sheet_rect.top - req_sheet_rect.bottom;
                for (ax, ay) in recognition::preferred_anchors_for_source_plan(
                    &sheet_context,
                    rw,
                    rh,
                    eff_clearance,
                ) {
                    trial_rects.push(geometry_core::Rect {
                        left: ax,
                        bottom: ay,
                        right: ax + rw,
                        top: ay + rh,
                    });
                }
            }
            trial_rects.push(req_sheet_rect);

            for trial in trial_rects {
                match scene.suggest(trial) {
                    Ok(prop) => {
                        let dx_from_req = prop.bounds.left - req_sheet_rect.left;
                        let dy_from_req = prop.bounds.bottom - req_sheet_rect.bottom;
                        let (dx_w, dy_w) = geometry_core::sheet_vec_to_world_2d(
                            dx_from_req,
                            dy_from_req,
                            sheet_rotation_deg,
                        );
                        let new_pos = Point3D::new(
                            measured_pos.x + dx_w,
                            measured_pos.y + dy_w,
                            measured_pos.z,
                        );
                        let new_bounds = BoundingBox3D {
                            min: Point3D::new(
                                measured_bounds.min.x + dx_w,
                                measured_bounds.min.y + dy_w,
                                measured_bounds.min.z,
                            ),
                            max: Point3D::new(
                                measured_bounds.max.x + dx_w,
                                measured_bounds.max.y + dy_w,
                                measured_bounds.max.z,
                            ),
                        };
                        let gap = min_gap_to_obstacles(prop.bounds, &occupied_rects);
                        let eval = recognition::evaluate_placement_layout(
                            &sheet_context,
                            approved_zone,
                            Some(new_bounds),
                            eff_clearance,
                            eff_scale,
                            item_text_h,
                            gap,
                            false,
                        );
                        let is_better = match &best_prop {
                            None => true,
                            Some((_, cur_eval, _, _, _)) => {
                                (!eval.plan_association.risk_of_plan_confusion
                                    && cur_eval.plan_association.risk_of_plan_confusion)
                                    || (eval.plan_association.risk_of_plan_confusion
                                        == cur_eval.plan_association.risk_of_plan_confusion
                                        && eval.scorecard.overall_score
                                            > cur_eval.scorecard.overall_score + 1e-3)
                            }
                        };
                        if is_better {
                            best_prop = Some((
                                prop.bounds,
                                eval,
                                new_pos,
                                new_bounds,
                                Point3D::new(dx_w, dy_w, 0.0),
                            ));
                        }
                    }
                    Err(stop) => {
                        last_stop = Some(stop);
                    }
                }
            }

            let (
                proposed_position,
                proposed_bounds,
                translation_wcs,
                rejection_code,
                rejection_reason,
                arch_eval,
            ) = if let Some((prop_rect, eval, new_pos, new_bounds, delta_wcs)) = best_prop {
                occupied_rects.push(prop_rect);
                obstacle_meta.push(PlacementObstacleMeta {
                    handle: format!("PENDING_BATCH_ITEM_{idx}"),
                    entity_type: "pending_placement".into(),
                    layer: "PENDING".into(),
                    block_name: None,
                    bounds: new_bounds,
                });
                (
                    Some(new_pos),
                    Some(new_bounds),
                    Some(delta_wcs),
                    None,
                    None,
                    eval,
                )
            } else {
                let stop = last_stop.unwrap_or(geometry_core::Stop::NoSpace);
                let (code, msg) = match stop {
                    geometry_core::Stop::NoSpace => (
                        "NO_SAFE_TABLE_LOCATION",
                        "No collision-free location fits inside the approved zone with the required clearance. Keep Excel output, choose another zone, or create a dedicated schedule sheet.",
                    ),
                    geometry_core::Stop::IncompleteScan => (
                        "INCOMPLETE_SCAN",
                        "Obstacle scan was incomplete or contained unmeasurable potentially-affecting entities; placement stopped rather than writing into an unverified area.",
                    ),
                    geometry_core::Stop::SearchLimit => (
                        "SEARCH_LIMIT",
                        "Obstacle search exceeded safety limit; narrow the approved zone scope.",
                    ),
                    geometry_core::Stop::MissingZone => (
                        "MISSING_ZONE",
                        "An explicitly authorized rectangular approved_zone is required.",
                    ),
                    geometry_core::Stop::InvalidGeometry => (
                        "INVALID_GEOMETRY",
                        "Invalid or non-finite geometry/clearance detected.",
                    ),
                    geometry_core::Stop::OutsideZone => (
                        "OUTSIDE_ZONE",
                        "Object exceeds approved zone bounds.",
                    ),
                    geometry_core::Stop::Collision(_) => (
                        "COLLISION",
                        "Object collides with an existing drawing obstacle.",
                    ),
                };
                let eval = recognition::evaluate_placement_layout(
                    &sheet_context,
                    approved_zone,
                    None,
                    eff_clearance,
                    eff_scale,
                    item_text_h,
                    None,
                    false,
                );
                (
                    None,
                    None,
                    None,
                    Some(code.to_string()),
                    Some(msg.to_string()),
                    eval,
                )
            };

            planned_items.push(PlannedObjectPlacement {
                item_index: idx,
                label: item.label.clone(),
                existing_table_handle: item.existing_table_handle.clone(),
                measured_position: measured_pos,
                measured_bounds,
                measured_width: measured_bounds.max.x - measured_bounds.min.x,
                measured_height: measured_bounds.max.y - measured_bounds.min.y,
                measured_table_style: measured_meta.as_ref().map(|m| m.table_style.clone()),
                requested_valid: validate_res.is_ok(),
                requested_status,
                collision_count: collisions.len(),
                collisions,
                proposed_position,
                proposed_bounds,
                translation_wcs,
                rejection_code,
                rejection_reason,
                architectural_evaluation: Some(arch_eval),
            });
        }

        // 4. P0.4 Full-Batch Evaluation Across EVERY Candidate Zone + P0.1/P0.2/P0.3 Strict Synchronization
        let mut candidate_zone_previews: Vec<CandidateZonePreview> = Vec::new();
        let mut effective_approved_zone = approved_zone;
        let mut selected_zone_id: Option<String> = None;
        let selection_status: String;
        let mut execution_blocked_reason: Option<String> = None;
        let selected_guard: Option<project_schema::PlacementGuardSpec>;

        if !candidate_zones.is_empty() {
            // Validate preferred_zone_id exists in candidate_zones when supplied
            if let Some(pid) = &preferred_zone_id {
                if !candidate_zones
                    .iter()
                    .any(|z| z.zone_id.eq_ignore_ascii_case(pid))
                {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!(
                            "preferred_zone_id '{pid}' was not found in candidate_zones[]. Supply a valid zone_id from candidate_zones."
                        ),
                    ));
                }
            }

            for cz in &candidate_zones {
                let cz_scan_win = compute_scan_window(cz.bounds, false);
                let (cz_scan, _): (ScanPlacementObstaclesResult, _) = self
                    .bridge_call_timed(
                        "scan_placement_obstacles",
                        serde_json::json!({
                            "owner_space": "model_space",
                            "approved_zone": cz.bounds,
                            "scan_window": cz_scan_win,
                            "exclude_handles": all_excludes,
                        }),
                        None,
                    )
                    .await?;
                // P0.1 Token Consistency Guard: abort if DWG mutated mid-preview!
                if cz_scan.drawing_token != base_token {
                    return Err(StructuredError::new(
                        ErrorCode::DrawingTokenMismatch,
                        format!(
                            "P0.1: Drawing changed during candidate zone scan '{}' (expected token '{}', observed '{}'); re-run preview.",
                            cz.zone_id, base_token, cz_scan.drawing_token
                        ),
                    ));
                }

                let mut cz_obs: Vec<geometry_core::Rect> = cz_scan
                    .obstacles
                    .iter()
                    .map(|o| {
                        geometry_core::world_rect_to_sheet_rect(
                            geometry_core::Rect::from_bbox_2d(&o.bounds),
                            sheet_rotation_deg,
                        )
                    })
                    .collect();

                // P0.4: Evaluate ALL items[0..N] in the batch sequentially inside `cz` with reservation!
                let mut cz_item_previews: Vec<CandidateZoneItemPreview> =
                    Vec::with_capacity(items.len());
                let mut placed_count = 0usize;
                let mut first_fail_status = "SAFE".to_string();
                let mut any_confusion = false;
                let mut first_confusion_msg: Option<String> = None;

                for (idx, (item, (m_pos, m_bounds, _))) in
                    items.iter().zip(measured_items.iter()).enumerate()
                {
                    let m_pos = *m_pos;
                    let m_bounds = *m_bounds;
                    let m_rect = geometry_core::world_rect_to_sheet_rect(
                        geometry_core::Rect::from_bbox_2d(&m_bounds),
                        sheet_rotation_deg,
                    );
                    let item_text_h = item
                        .table_update
                        .as_ref()
                        .and_then(|u| u.text_height)
                        .or_else(|| item.table.as_ref().and_then(|t| t.text_height))
                        .or(primary_text_height);
                    let m_w = m_rect.right - m_rect.left;
                    let m_h = m_rect.top - m_rect.bottom;

                    let cz_scene = geometry_core::Scene {
                        zone: Some(geometry_core::Rect::from_bbox_2d(&cz.bounds)),
                        occupied: &cz_obs,
                        complete: cz_scan.complete,
                        clearance: eff_clearance,
                    };

                    // Try source-plan anchors (for in-sheet zones) + top-left reading-order anchor
                    let mut anchors: Vec<geometry_core::Rect> = Vec::new();
                    if !cz.is_dedicated_sheet && sheet_rotation_deg.abs() < 1e-9 {
                        for (ax, ay) in recognition::preferred_anchors_for_source_plan(
                            &sheet_context,
                            m_w,
                            m_h,
                            eff_clearance,
                        ) {
                            anchors.push(geometry_core::Rect {
                                left: ax,
                                bottom: ay,
                                right: ax + m_w,
                                top: ay + m_h,
                            });
                        }
                    }
                    anchors.push(geometry_core::Rect {
                        left: cz.bounds.min.x + eff_clearance,
                        bottom: cz.bounds.max.y - eff_clearance - m_h,
                        right: cz.bounds.min.x + eff_clearance + m_w,
                        top: cz.bounds.max.y - eff_clearance,
                    });

                    let mut best_cz_item: Option<(
                        geometry_core::Rect,
                        recognition::ArchitecturalPlacementEvaluation,
                        Point3D,
                        BoundingBox3D,
                        Point3D,
                    )> = None;
                    let mut fail_stop: Option<geometry_core::Stop> = None;

                    for anc in anchors {
                        match cz_scene.suggest(anc) {
                            Ok(prop) => {
                                let dx_req = prop.bounds.left - m_rect.left;
                                let dy_req = prop.bounds.bottom - m_rect.bottom;
                                let (dx_w, dy_w) = geometry_core::sheet_vec_to_world_2d(
                                    dx_req,
                                    dy_req,
                                    sheet_rotation_deg,
                                );
                                let new_pos =
                                    Point3D::new(m_pos.x + dx_w, m_pos.y + dy_w, m_pos.z);
                                let new_bounds = BoundingBox3D {
                                    min: Point3D::new(
                                        m_bounds.min.x + dx_w,
                                        m_bounds.min.y + dy_w,
                                        m_bounds.min.z,
                                    ),
                                    max: Point3D::new(
                                        m_bounds.max.x + dx_w,
                                        m_bounds.max.y + dy_w,
                                        m_bounds.max.z,
                                    ),
                                };
                                let gap = min_gap_to_obstacles(prop.bounds, &cz_obs);
                                let eval = recognition::evaluate_placement_layout(
                                    &sheet_context,
                                    cz.bounds,
                                    Some(new_bounds),
                                    eff_clearance,
                                    eff_scale,
                                    item_text_h,
                                    gap,
                                    cz.is_dedicated_sheet,
                                );
                                let better = match &best_cz_item {
                                    None => true,
                                    Some((_, cur_e, _, _, _)) => {
                                        (!eval.plan_association.risk_of_plan_confusion
                                            && cur_e.plan_association.risk_of_plan_confusion)
                                            || (eval.plan_association.risk_of_plan_confusion
                                                == cur_e.plan_association.risk_of_plan_confusion
                                                && eval.scorecard.overall_score
                                                    > cur_e.scorecard.overall_score + 1e-3)
                                    }
                                };
                                if better {
                                    best_cz_item = Some((
                                        prop.bounds,
                                        eval,
                                        new_pos,
                                        new_bounds,
                                        Point3D::new(dx_w, dy_w, 0.0),
                                    ));
                                }
                            }
                            Err(st) => {
                                fail_stop = Some(st);
                            }
                        }
                    }

                    if let Some((prop_rect, eval, new_pos, new_bounds, delta_wcs)) = best_cz_item {
                        cz_obs.push(prop_rect); // Reserve this table's slot before solving the next table in batch!
                        placed_count += 1;
                        if eval.plan_association.risk_of_plan_confusion {
                            any_confusion = true;
                            if first_confusion_msg.is_none() {
                                first_confusion_msg = Some(eval.plan_association.summary.clone());
                            }
                        }
                        cz_item_previews.push(CandidateZoneItemPreview {
                            item_index: idx,
                            label: item.label.clone(),
                            feasible: true,
                            status: "SAFE".into(),
                            proposed_position: Some(new_pos),
                            proposed_bounds: Some(new_bounds),
                            translation_wcs: Some(delta_wcs),
                            rejection_code: None,
                            rejection_reason: None,
                            architectural_evaluation: eval,
                        });
                    } else {
                        let st = fail_stop.unwrap_or(geometry_core::Stop::NoSpace);
                        let st_code = match st {
                            geometry_core::Stop::IncompleteScan => "INCOMPLETE_SCAN",
                            geometry_core::Stop::NoSpace => "NO_SAFE_TABLE_LOCATION",
                            _ => "REJECTED",
                        };
                        if first_fail_status == "SAFE" {
                            first_fail_status = st_code.to_string();
                        }
                        let eval = recognition::evaluate_placement_layout(
                            &sheet_context,
                            cz.bounds,
                            None,
                            eff_clearance,
                            eff_scale,
                            item_text_h,
                            None,
                            cz.is_dedicated_sheet,
                        );
                        cz_item_previews.push(CandidateZoneItemPreview {
                            item_index: idx,
                            label: item.label.clone(),
                            feasible: false,
                            status: st_code.into(),
                            proposed_position: None,
                            proposed_bounds: None,
                            translation_wcs: None,
                            rejection_code: Some(st_code.into()),
                            rejection_reason: Some(format!(
                                "Bảng #{idx} không đặt vừa trong vùng '{}' ({st_code}); tổng đạt {placed_count}/{}.",
                                cz.zone_id,
                                items.len()
                            )),
                            architectural_evaluation: eval,
                        });
                    }
                }

                let all_fit = placed_count == items.len() && cz_scan.complete;
                let zone_status = if all_fit {
                    "SAFE".to_string()
                } else if placed_count > 0 && placed_count < items.len() {
                    format!("PARTIAL_BATCH_FIT_{placed_count}_OF_{}", items.len())
                } else {
                    first_fail_status
                };

                let primary_eval = cz_item_previews
                    .first()
                    .map(|p| p.architectural_evaluation.clone())
                    .unwrap_or_else(|| {
                        recognition::evaluate_placement_layout(
                            &sheet_context,
                            cz.bounds,
                            None,
                            eff_clearance,
                            eff_scale,
                            primary_text_height,
                            None,
                            cz.is_dedicated_sheet,
                        )
                    });
                let geom_verdict = if all_fit { "PASS" } else { "BLOCKED" }.to_string();
                let arch_verdict = if !all_fit {
                    "INFEASIBLE".to_string()
                } else if any_confusion
                    || cz_item_previews
                        .iter()
                        .any(|i| i.architectural_evaluation.architectural_layout_verdict == "NEEDS_ARCHITECT_DECISION")
                {
                    "NEEDS_ARCHITECT_DECISION".to_string()
                } else if cz_item_previews
                    .iter()
                    .all(|i| i.architectural_evaluation.architectural_layout_verdict == "GOOD")
                {
                    "GOOD".to_string()
                } else {
                    "ACCEPTABLE_WITH_NOTES".to_string()
                };

                let cz_guard = if all_fit {
                    Some(project_schema::PlacementGuardSpec {
                        approved_zone: cz.bounds,
                        clearance: eff_clearance,
                        owner_space,
                        sheet_rotation_deg,
                        paper_margin_mm,
                        sheet_scale,
                        exclude_handles: all_excludes.clone(),
                        selected_zone_id: Some(cz.zone_id.clone()),
                        expected_drawing_token: Some(base_token.clone()),
                        risk_of_plan_confusion: any_confusion,
                        architect_confirmed_confusion_override: false,
                        confusion_warning: first_confusion_msg.clone(),
                    })
                } else {
                    None
                };

                let first_pos = cz_item_previews.first().and_then(|p| p.proposed_position);
                let first_bounds = cz_item_previews.first().and_then(|p| p.proposed_bounds);
                let first_tr = cz_item_previews.first().and_then(|p| p.translation_wcs);

                candidate_zone_previews.push(CandidateZonePreview {
                    zone_id: cz.zone_id.clone(),
                    label: cz.label.clone(),
                    is_dedicated_sheet: cz.is_dedicated_sheet,
                    zone_bounds: cz.bounds,
                    feasible: all_fit,
                    placed_count,
                    total_items_in_batch: items.len(),
                    status: zone_status,
                    obstacle_scan_complete: cz_scan.complete,
                    geometric_safety_verdict: geom_verdict,
                    architectural_layout_verdict: arch_verdict,
                    proposed_position: if all_fit { first_pos } else { None },
                    proposed_bounds: if all_fit { first_bounds } else { None },
                    translation_wcs: if all_fit { first_tr } else { None },
                    items: cz_item_previews,
                    architectural_evaluation: primary_eval,
                    recommended_placement_guard: cz_guard,
                });
            }

            // P0.1 + P0.2 Strict Selection & Synchronization:
            // - If architect specified `preferred_zone_id`: HONOR IT STRICTLY; NEVER silently switch if infeasible!
            // - Synchronize ALL top-level fields + `items[]` + `recommended_placement_guard` + `drawing_token` to that exact single plan!
            if let Some(pid) = &preferred_zone_id {
                let chosen = candidate_zone_previews
                    .iter()
                    .find(|p| p.zone_id.eq_ignore_ascii_case(pid))
                    .expect("validated preferred_zone_id exists");
                selected_zone_id = Some(chosen.zone_id.clone());
                effective_approved_zone = chosen.zone_bounds;
                if chosen.feasible {
                    selection_status = "SELECTED_PREFERRED_ZONE".into();
                    selected_guard = chosen.recommended_placement_guard.clone();
                    // Synchronize every planned item to the EXACT coordinates computed in `chosen`!
                    for (pl, cz_it) in planned_items.iter_mut().zip(chosen.items.iter()) {
                        pl.proposed_position = cz_it.proposed_position;
                        pl.proposed_bounds = cz_it.proposed_bounds;
                        pl.translation_wcs = cz_it.translation_wcs;
                        pl.rejection_code = cz_it.rejection_code.clone();
                        pl.rejection_reason = cz_it.rejection_reason.clone();
                        pl.architectural_evaluation = Some(cz_it.architectural_evaluation.clone());
                    }
                } else {
                    // P0.2: Preferred zone is infeasible -> DO NOT switch zones! Block execution & ask architect to pick again.
                    selection_status = "PREFERRED_ZONE_INFEASIBLE".into();
                    selected_guard = None;
                    let reason = format!(
                        "P0.2: Vùng kiến trúc sư chọn ('{}' — {}) không khả thi ({}): đặt được {}/{} bảng trong batch. Vui lòng chọn lại vùng khả thi khác trong candidate_zone_previews; hệ thống KHÔNG tự ý chuyển vùng để ghi DWG.",
                        chosen.zone_id, chosen.label, chosen.status, chosen.placed_count, chosen.total_items_in_batch
                    );
                    execution_blocked_reason = Some(reason.clone());
                    for (pl, cz_it) in planned_items.iter_mut().zip(chosen.items.iter()) {
                        pl.proposed_position = None;
                        pl.proposed_bounds = None;
                        pl.translation_wcs = None;
                        pl.rejection_code = Some(
                            cz_it
                                .rejection_code
                                .clone()
                                .unwrap_or_else(|| chosen.status.clone()),
                        );
                        pl.rejection_reason = Some(
                            cz_it
                                .rejection_reason
                                .clone()
                                .unwrap_or_else(|| reason.clone()),
                        );
                        pl.architectural_evaluation = Some(cz_it.architectural_evaluation.clone());
                    }
                }
            } else {
                // No preferred_zone_id: pick best feasible zone (strictly preferring no confusion first, then highest average score)
                let best_opt = candidate_zone_previews
                    .iter()
                    .filter(|p| p.feasible)
                    .max_by(|a, b| {
                        let a_conf = a
                            .items
                            .iter()
                            .any(|i| i.architectural_evaluation.plan_association.risk_of_plan_confusion);
                        let b_conf = b
                            .items
                            .iter()
                            .any(|i| i.architectural_evaluation.plan_association.risk_of_plan_confusion);
                        (!a_conf).cmp(&!b_conf).then_with(|| {
                            let a_avg: f64 = a
                                .items
                                .iter()
                                .map(|i| i.architectural_evaluation.scorecard.overall_score)
                                .sum::<f64>()
                                / (a.items.len().max(1) as f64);
                            let b_avg: f64 = b
                                .items
                                .iter()
                                .map(|i| i.architectural_evaluation.scorecard.overall_score)
                                .sum::<f64>()
                                / (b.items.len().max(1) as f64);
                            a_avg.total_cmp(&b_avg)
                        })
                    });
                if let Some(best_cz) = best_opt {
                    selected_zone_id = Some(best_cz.zone_id.clone());
                    effective_approved_zone = best_cz.zone_bounds;
                    selection_status = "AUTO_RANKED_BEST_CANDIDATE".into();
                    selected_guard = best_cz.recommended_placement_guard.clone();
                    for (pl, cz_it) in planned_items.iter_mut().zip(best_cz.items.iter()) {
                        pl.proposed_position = cz_it.proposed_position;
                        pl.proposed_bounds = cz_it.proposed_bounds;
                        pl.translation_wcs = cz_it.translation_wcs;
                        pl.rejection_code = cz_it.rejection_code.clone();
                        pl.rejection_reason = cz_it.rejection_reason.clone();
                        pl.architectural_evaluation = Some(cz_it.architectural_evaluation.clone());
                    }
                } else {
                    selection_status = "NO_FEASIBLE_CANDIDATE_ZONE".into();
                    selected_guard = None;
                    execution_blocked_reason = Some(
                        "Không có vùng ứng viên nào đặt vừa toàn bộ batch bảng; đề xuất sử dụng tờ thống kê riêng theo template hiện hữu.".into(),
                    );
                    for pl in &mut planned_items {
                        pl.proposed_position = None;
                        pl.proposed_bounds = None;
                        pl.translation_wcs = None;
                    }
                }
            }
        } else {
            // Single approved_zone mode (no candidate_zones supplied)
            let all_placed = scan.complete && planned_items.iter().all(|it| it.proposed_position.is_some());
            let any_confusion = planned_items.iter().any(|it| {
                it.architectural_evaluation
                    .as_ref()
                    .is_some_and(|e| e.plan_association.risk_of_plan_confusion)
            });
            let first_conf_msg = planned_items.iter().find_map(|it| {
                it.architectural_evaluation.as_ref().and_then(|e| {
                    if e.plan_association.risk_of_plan_confusion {
                        Some(e.plan_association.summary.clone())
                    } else {
                        None
                    }
                })
            });
            if all_placed {
                selection_status = "APPROVED_ZONE_FEASIBLE".into();
                selected_guard = Some(project_schema::PlacementGuardSpec {
                    approved_zone,
                    clearance: eff_clearance,
                    owner_space,
                    sheet_rotation_deg,
                    paper_margin_mm,
                    sheet_scale,
                    exclude_handles: all_excludes.clone(),
                    selected_zone_id: None,
                    expected_drawing_token: Some(base_token.clone()),
                    risk_of_plan_confusion: any_confusion,
                    architect_confirmed_confusion_override: false,
                    confusion_warning: first_conf_msg,
                });
            } else {
                selection_status = if !scan.complete {
                    "INCOMPLETE_SCAN".into()
                } else {
                    "APPROVED_ZONE_INFEASIBLE".into()
                };
                selected_guard = Some(project_schema::PlacementGuardSpec {
                    approved_zone,
                    clearance: eff_clearance,
                    owner_space,
                    sheet_rotation_deg,
                    paper_margin_mm,
                    sheet_scale,
                    exclude_handles: all_excludes.clone(),
                    selected_zone_id: None,
                    expected_drawing_token: Some(base_token.clone()),
                    risk_of_plan_confusion: any_confusion,
                    architect_confirmed_confusion_override: false,
                    confusion_warning: first_conf_msg,
                });
                execution_blocked_reason = Some(
                    "Vùng approved_zone không thể đặt an toàn toàn bộ batch bảng.".into(),
                );
            }
        }

        // Compute top-level synchronized P0.3 & dual-verdict statuses
        let any_plan_confusion = planned_items.iter().any(|it| {
            it.architectural_evaluation
                .as_ref()
                .is_some_and(|e| e.plan_association.risk_of_plan_confusion)
        });
        let all_proposed =
            scan.complete && planned_items.iter().all(|it| it.proposed_position.is_some());
        let geometric_safety_verdict = if all_proposed && selected_guard.is_some() {
            "PASS".to_string()
        } else {
            "BLOCKED".to_string()
        };
        let architectural_layout_verdict = if !all_proposed {
            "INFEASIBLE".to_string()
        } else if any_plan_confusion
            || planned_items.iter().any(|it| {
                it.architectural_evaluation
                    .as_ref()
                    .is_some_and(|e| e.architectural_layout_verdict == "NEEDS_ARCHITECT_DECISION")
            })
        {
            "NEEDS_ARCHITECT_DECISION".to_string()
        } else if planned_items.iter().all(|it| {
            it.architectural_evaluation
                .as_ref()
                .is_some_and(|e| e.architectural_layout_verdict == "GOOD")
        }) {
            "GOOD".to_string()
        } else {
            "ACCEPTABLE_WITH_NOTES".to_string()
        };

        let requires_architect_confirmation = any_plan_confusion
            || architectural_layout_verdict == "NEEDS_ARCHITECT_DECISION"
            || selection_status == "PREFERRED_ZONE_INFEASIBLE";
        if any_plan_confusion && execution_blocked_reason.is_none() {
            execution_blocked_reason = Some(
                "P0.3: Vị trí có risk_of_plan_confusion=true — hệ thống khóa ghi tự động vào DWG. Đề xuất chọn vùng gần mặt bằng nguồn, dùng tờ thống kê riêng theo template, hoặc kiến trúc sư xác nhận rõ architect_confirmed_confusion_override=true sau khi xem trước.".into(),
            );
        }
        let ready_to_execute =
            all_proposed && selected_guard.is_some() && !any_plan_confusion && execution_blocked_reason.is_none();

        let recommend_dedicated = planned_items.iter().any(|it| {
            it.architectural_evaluation
                .as_ref()
                .is_some_and(|e| e.dedicated_sheet_recommendation.recommended)
        });

        Ok(PlanObjectPlacementResult {
            preview_only: true,
            drawing_token: base_token,
            owner_space,
            units: scan.units,
            approved_zone: effective_approved_zone,
            clearance: eff_clearance,
            paper_margin_mm,
            sheet_scale,
            sheet_rotation_deg,
            obstacle_scan_complete: scan.complete,
            total_obstacles_considered: scan.obstacles.len(),
            unmeasurable_entity_count: scan.unmeasurable_entity_count,
            unmeasurable_entities: scan.unmeasurable_entities,
            expanded_enclosing_blocks: scan.expanded_enclosing_blocks,
            warnings: scan.warnings,
            sheet_context: Some(sheet_context),
            geometric_safety_verdict,
            architectural_layout_verdict,
            selection_status,
            ready_to_execute,
            requires_architect_confirmation,
            execution_blocked_reason,
            recommend_dedicated_schedule_sheet: recommend_dedicated,
            selected_zone_id,
            candidate_zone_previews,
            recommended_placement_guard: selected_guard,
            items: planned_items,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn recognize_architectural_plan(
        &self,
        window: Option<BoundingBox3D>,
        layers: Option<Vec<String>>,
        floor_label: Option<String>,
        option_label: Option<String>,
        blind_mode: bool,
        strip_block_names: bool,
        subdivide_open_plan_by_columns: bool,
        max_entities: usize,
        max_block_depth: Option<u8>,
    ) -> Result<RecognizeArchitecturalPlanResult, StructuredError> {
        let info = self.drawing_info().await?;
        let top = self
            .fetch_entities_for_analysis(layers.clone(), window, max_entities, false, None)
            .await?;
        let expanded = self
            .fetch_entities_for_analysis(
                layers,
                window,
                max_entities,
                true,
                Some(max_block_depth.unwrap_or(3).clamp(1, 5)),
            )
            .await?;

        let mut warnings = top.warnings;
        for w in expanded.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        let data_truncated = top.data_truncated || expanded.data_truncated;

        let opts = RecognitionOptions {
            source_drawing_name: info.name.clone(),
            drawing_id: info.drawing_id.clone(),
            drawing_revision: info.drawing_token.clone(),
            floor_label: floor_label.unwrap_or_default(),
            option_label: option_label.unwrap_or_default(),
            units: info.units,
            scope_window: window,
            blind_mode,
            strip_block_names,
            subdivide_open_plan_by_columns,
        };

        let t0 = Instant::now();
        let report = recognize_plan(
            &top.entities,
            &expanded.entities,
            &opts,
            data_truncated,
            warnings,
        );
        let analysis_ms = t0.elapsed().as_secs_f64() * 1000.0;

        Ok(RecognizeArchitecturalPlanResult {
            drawing_token: info.drawing_token,
            source_drawing_name: info.name,
            units: info.units,
            ucs_is_wcs: info.ucs.kind == project_schema::CoordinateSystemKind::Wcs,
            top_entities_scanned: top.entities.len(),
            expanded_entities_scanned: expanded.entities.len(),
            total_available_top_entities: top.total_available_entities,
            total_available_expanded_entities: expanded.total_available_entities,
            analysis_ms,
            report,
        })
    }

    /// P1 Full-Dossier 7-Stage Architectural Search across active multi-sheet DWG and optional
    /// read-only sibling reference DWGs (other floors, exploded/AcDbTable door schedules, door details,
    /// elevations/sections, and general project notes).
    #[allow(clippy::too_many_arguments)]
    pub async fn search_project_dossier(
        &self,
        active_window: Option<BoundingBox3D>,
        target_floor: Option<String>,
        option_label: Option<String>,
        include_active_drawing: bool,
        reference_dwg_paths: Vec<String>,
        requested_mark_prefixes: Vec<String>,
        max_items_per_drawing: Option<usize>,
    ) -> Result<SearchProjectDossierResult, StructuredError> {
        let t0 = Instant::now();
        let active_rec = if active_window.is_some() {
            Some(
                self.recognize_architectural_plan(
                    active_window,
                    None,
                    target_floor.clone(),
                    option_label,
                    false,
                    false,
                    true,
                    20000,
                    Some(3),
                )
                .await?,
            )
        } else {
            None
        };

        let (scan_res, _): (ScanDossierSheetsBridgeResult, _) = self
            .bridge_call_timed(
                "scan_dossier_sheets",
                serde_json::json!({
                    "include_active_drawing": include_active_drawing,
                    "reference_dwg_paths": reference_dwg_paths,
                    "max_items_per_drawing": max_items_per_drawing.unwrap_or(20000),
                }),
                None,
            )
            .await?;

        let query = DossierSearchQuery {
            active_window,
            target_floor,
            requested_mark_prefixes,
        };
        let report = run_full_dossier_search(
            &scan_res.drawings,
            active_rec.as_ref().map(|r| &r.report),
            &query,
        );
        Ok(SearchProjectDossierResult {
            drawing_token: scan_res.drawing_token,
            warnings: scan_res.warnings,
            analysis_ms: t0.elapsed().as_secs_f64() * 1000.0,
            report,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn plan_drawing_completion(
        &self,
        approved_zone: BoundingBox3D,
        window: Option<BoundingBox3D>,
        floor_label: Option<String>,
        option_label: Option<String>,
        include_review_overlay: bool,
        approved_targets: Vec<recognition::ApprovedCompletionTarget>,
        approved_room_labels: std::collections::BTreeMap<String, String>,
        approved_door_marks: std::collections::BTreeMap<String, String>,
        approved_floor_levels: std::collections::BTreeMap<String, String>,
        text_height_mm: Option<f64>,
        paper_margin_mm: Option<f64>,
        sheet_scale: Option<f64>,
        subdivide_open_plan_by_columns: bool,
    ) -> Result<PlanDrawingCompletionResult, StructuredError> {
        self.plan_drawing_completion_with_tables(
            approved_zone,
            window,
            floor_label,
            option_label,
            include_review_overlay,
            approved_targets,
            approved_room_labels,
            approved_door_marks,
            approved_floor_levels,
            text_height_mm,
            paper_margin_mm,
            sheet_scale,
            subdivide_open_plan_by_columns,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn plan_drawing_completion_with_tables(
        &self,
        approved_zone: BoundingBox3D,
        window: Option<BoundingBox3D>,
        floor_label: Option<String>,
        option_label: Option<String>,
        include_review_overlay: bool,
        approved_targets: Vec<recognition::ApprovedCompletionTarget>,
        approved_room_labels: std::collections::BTreeMap<String, String>,
        approved_door_marks: std::collections::BTreeMap<String, String>,
        approved_floor_levels: std::collections::BTreeMap<String, String>,
        text_height_mm: Option<f64>,
        paper_margin_mm: Option<f64>,
        sheet_scale: Option<f64>,
        subdivide_open_plan_by_columns: bool,
        include_schedule_tables: bool,
    ) -> Result<PlanDrawingCompletionResult, StructuredError> {
        // P0.1 Strict Governance: NEVER accept ephemeral `OP-xx` / `SP-xx` maps as the sole approval key!
        if (!approved_room_labels.is_empty()
            || !approved_door_marks.is_empty()
            || !approved_floor_levels.is_empty())
            && approved_targets.is_empty()
        {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "P0.1: Ephemeral IDs (OP-xx / SP-xx) cannot be used as the sole approval key for drawing edits. Supply `approved_targets[]` bound to `StableTargetId` (drawing_id + revision + handle + block_instance_path / boundary_hash).",
            ));
        }

        let scope_win = window.unwrap_or(approved_zone);
        let rec = self
            .recognize_architectural_plan(
                Some(scope_win),
                None,
                floor_label.clone(),
                option_label.clone(),
                false,
                false,
                subdivide_open_plan_by_columns,
                20000,
                Some(3),
            )
            .await?;

        // Resolve verified `approved_targets[]` against live recognized spaces/openings using StableTargetId!
        // P0.1: Enforce drawing_id + revision + boundary_hash + UNIQUE target match + semantic compatibility!
        let mut resolved_room_labels = std::collections::BTreeMap::new();
        let mut resolved_door_marks = std::collections::BTreeMap::new();
        let mut resolved_floor_levels = std::collections::BTreeMap::new();
        let mut semantic_checks: Vec<recognition::SemanticCompatibilityReport> = Vec::new();
        let active_dwg_id = if rec.report.drawing_id.trim().is_empty() {
            rec.source_drawing_name.clone()
        } else {
            rec.report.drawing_id.clone()
        };

        for tgt in &approved_targets {
            if !tgt.target_id.is_valid_stable() {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!(
                        "P0.1: Invalid StableTargetId '{}' — drawing_id, revision, and non-ephemeral handle/boundary_hash are required.",
                        tgt.target_id.canonical_key()
                    ),
                ));
            }
            // Enforce drawing_id match against active drawing!
            if !tgt.target_id.drawing_id.eq_ignore_ascii_case(&active_dwg_id)
                && !tgt.target_id.drawing_id.eq_ignore_ascii_case(&rec.source_drawing_name)
            {
                return Err(StructuredError::new(
                    ErrorCode::DrawingTokenMismatch,
                    format!(
                        "P0.1: Approved target '{}' belongs to drawing_id '{}' (active drawing is '{}' / '{}').",
                        tgt.target_id.canonical_key(),
                        tgt.target_id.drawing_id,
                        active_dwg_id,
                        rec.source_drawing_name
                    ),
                ));
            }
            // Enforce live drawing_token / revision binding so stale approvals cannot apply to a mutated DWG!
            if !tgt.target_id.revision.eq_ignore_ascii_case(&rec.drawing_token)
                && !tgt.target_id.revision.eq_ignore_ascii_case(&rec.report.drawing_revision)
            {
                return Err(StructuredError::new(
                    ErrorCode::DrawingTokenMismatch,
                    format!(
                        "P0.1: Approved target '{}' is bound to stale revision '{}' (active drawing token is '{}'). Re-inspect and re-approve.",
                        tgt.target_id.canonical_key(),
                        tgt.target_id.revision,
                        rec.drawing_token
                    ),
                ));
            }

            let kind_l = tgt.kind.trim().to_lowercase();
            match kind_l.as_str() {
                "door_mark" => {
                    let matched_ops: Vec<&recognition::RecognizedOpening> = rec
                        .report
                        .openings
                        .iter()
                        .filter(|o| {
                            o.provenance.handle.eq_ignore_ascii_case(&tgt.target_id.handle)
                                && o.provenance.block_instance_path == tgt.target_id.block_instance_path
                        })
                        .collect();
                    if matched_ops.is_empty() {
                        return Err(StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!(
                                "P0.1: StableTargetId '{}' did not match any recognized opening in the active scope.",
                                tgt.target_id.canonical_key()
                            ),
                        ));
                    }
                    if matched_ops.len() > 1 {
                        return Err(StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!(
                                "P0.1 AMBIGUOUS_TARGET: StableTargetId '{}' matched {} openings (must uniquely identify exactly 1 opening).",
                                tgt.target_id.canonical_key(),
                                matched_ops.len()
                            ),
                        ));
                    }
                    let op = matched_ops[0];
                    let sem = recognition::check_door_mark_semantic_compatibility(op, &tgt.value);
                    if !sem.compatible {
                        return Err(StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!("P0.1 SEMANTIC_MISMATCH: {}", sem.reason),
                        ));
                    }
                    semantic_checks.push(sem);
                    resolved_door_marks.insert(op.opening_id.clone(), tgt.value.clone());
                }
                "room_label" | "floor_level_note" => {
                    let Some(bh) = tgt
                        .target_id
                        .boundary_hash
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| s.len() >= 6)
                    else {
                        return Err(StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!(
                                "P0.1: Space target '{}' MUST include a valid boundary_hash before writing room labels or floor levels.",
                                tgt.target_id.canonical_key()
                            ),
                        ));
                    };
                    let matched_sps: Vec<&recognition::RecognizedSpace> = rec
                        .report
                        .spaces
                        .iter()
                        .filter(|s| {
                            if !s.boundary_hash.eq_ignore_ascii_case(bh) {
                                return false;
                            }
                            let h = tgt.target_id.handle.trim();
                            if h.is_empty() || h.to_uppercase().starts_with("SPACE_") {
                                true
                            } else {
                                s.source_handles.iter().any(|sh| sh.eq_ignore_ascii_case(h))
                                    || s.stable_target_id
                                        .as_ref()
                                        .is_some_and(|sid| sid.handle.eq_ignore_ascii_case(h))
                            }
                        })
                        .collect();
                    if matched_sps.is_empty() {
                        return Err(StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!(
                                "P0.1: StableTargetId '{}' did not match any recognized space with boundary_hash '{}' and anchor handle '{}' in the active scope.",
                                tgt.target_id.canonical_key(),
                                bh,
                                tgt.target_id.handle
                            ),
                        ));
                    }
                    if matched_sps.len() > 1 {
                        return Err(StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!(
                                "P0.1 AMBIGUOUS_TARGET: StableTargetId '{}' matched {} spaces (must uniquely identify exactly 1 space).",
                                tgt.target_id.canonical_key(),
                                matched_sps.len()
                            ),
                        ));
                    }
                    let sp = matched_sps[0];
                    let sem = if kind_l == "room_label" {
                        recognition::check_space_label_semantic_compatibility(
                            sp,
                            &rec.report.fixtures,
                            &tgt.value,
                        )
                    } else {
                        recognition::check_floor_level_semantic_compatibility(sp, &tgt.value)
                    };
                    if !sem.compatible {
                        return Err(StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!("P0.1 SEMANTIC_MISMATCH: {}", sem.reason),
                        ));
                    }
                    semantic_checks.push(sem);
                    if kind_l == "room_label" {
                        resolved_room_labels.insert(sp.space_id.clone(), tgt.value.clone());
                    } else {
                        resolved_floor_levels.insert(sp.space_id.clone(), tgt.value.clone());
                    }
                }
                other => {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!(
                            "Unsupported approved_targets[].kind '{other}'; expected 'room_label', 'door_mark', or 'floor_level_note'."
                        ),
                    ));
                }
            }
        }

        let existing = self
            .fetch_entities_for_analysis(None, Some(approved_zone), 20000, false, None)
            .await?;

        let scale = sheet_scale.unwrap_or(100.0).max(1.0);
        let th = text_height_mm.unwrap_or((scale * 1.4).clamp(100.0, 220.0));
        let (mut actions, mut skipped_existing_items) =
            recognition::build_idempotent_completion_proposals(
                &rec.report,
                &existing.entities,
                include_review_overlay,
                &resolved_room_labels,
                &resolved_door_marks,
                &resolved_floor_levels,
                th,
            );

        // Separate review overlay lines from text/MLeader annotations that require collision-free placement_guard
        let mut proposed_review_lines: Vec<LineSpec> = Vec::new();
        let mut text_action_indices: Vec<usize> = Vec::new();

        for (idx, act) in actions.iter().enumerate() {
            if act.kind == "virtual_closure_overlay" {
                proposed_review_lines.push(LineSpec {
                    start: act.estimated_bounds.min,
                    end: act.estimated_bounds.max,
                    layer: Some(act.target_layer.clone()),
                    color_index: Some(30),
                });
            } else {
                text_action_indices.push(idx);
            }
        }

        let mut proposed_texts: Vec<TextSpec> = Vec::new();
        let mut proposed_mleaders: Vec<MLeaderSpec> = Vec::new();
        let mut proposed_tables: Vec<project_schema::TableSpec> = Vec::new();
        let mut obstacle_scan_complete = true;
        let mut placement_guard_out: Option<project_schema::PlacementGuardSpec> = None;
        let mut unplaceable_indices: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        let mut batch_collision_audit: Option<recognition::BatchCollisionAudit> = None;

        if !text_action_indices.is_empty() || (include_schedule_tables && !rec.report.autocad_tables.is_empty()) {
            let pm = paper_margin_mm.unwrap_or(1.0).max(0.5);
            let eff_clearance = (pm * scale).max(50.0);
            let pad = eff_clearance * 2.0 + 500.0;
            let scan_win = BoundingBox3D {
                min: Point3D::new(
                    approved_zone.min.x - pad,
                    approved_zone.min.y - pad,
                    approved_zone.min.z,
                ),
                max: Point3D::new(
                    approved_zone.max.x + pad,
                    approved_zone.max.y + pad,
                    approved_zone.max.z,
                ),
            };
            let (scan, _): (ScanPlacementObstaclesResult, _) = self
                .bridge_call_timed(
                    "scan_placement_obstacles",
                    serde_json::json!({
                        "owner_space": "model_space",
                        "approved_zone": approved_zone,
                        "scan_window": scan_win,
                        "exclude_handles": Vec::<String>::new(),
                    }),
                    None,
                )
                .await?;
            obstacle_scan_complete = scan.complete;
            let full_zone_rect = geometry_core::Rect::from_bbox_2d(&approved_zone);
            let existing_obstacle_bounds: Vec<BoundingBox3D> =
                scan.obstacles.iter().map(|o| o.bounds).collect();
            let mut occupied: Vec<geometry_core::Rect> = scan
                .obstacles
                .iter()
                .map(|o| geometry_core::Rect::from_bbox_2d(&o.bounds))
                .collect();
            let mut newly_placed_bounds: Vec<BoundingBox3D> = Vec::new();
            let mut room_labels_inside_count = 0usize;
            let mut total_leader_crossings = 0usize;

            let guard = if scan.complete && scan.unmeasurable_entity_count == 0 {
                Some(project_schema::PlacementGuardSpec {
                    approved_zone,
                    clearance: eff_clearance,
                    owner_space: project_schema::DrawingSpace::ModelSpace,
                    sheet_rotation_deg: 0.0,
                    paper_margin_mm: Some(pm),
                    sheet_scale: Some(scale),
                    exclude_handles: vec![],
                    selected_zone_id: None,
                    expected_drawing_token: Some(scan.drawing_token.clone()),
                    risk_of_plan_confusion: false,
                    architect_confirmed_confusion_override: false,
                    confusion_warning: None,
                })
            } else {
                None
            };
            placement_guard_out = guard.clone();

            for &a_idx in &text_action_indices {
                let req_pos = actions[a_idx].position;
                let req_bb = actions[a_idx].estimated_bounds;
                let req_rect = geometry_core::Rect::from_bbox_2d(&req_bb);
                let is_room_scoped = matches!(
                    actions[a_idx].kind.as_str(),
                    "room_label" | "floor_level_note"
                );
                let target_space = if is_room_scoped {
                    rec.report
                        .spaces
                        .iter()
                        .find(|s| s.space_id == actions[a_idx].target_id)
                } else {
                    None
                };

                // P0.4 Room-Scope Placement Check:
                // 1) For room labels & floor levels, attempt placement STRICTLY inside `sp.boundary_polygon` first!
                let mut placed_inside_room: Option<geometry_core::Rect> = None;
                if guard.is_some() {
                    if let Some(sp) = target_space {
                        let sp_rect = geometry_core::Rect {
                            left: sp.bounds.min.x.max(full_zone_rect.left),
                            bottom: sp.bounds.min.y.max(full_zone_rect.bottom),
                            right: sp.bounds.max.x.min(full_zone_rect.right),
                            top: sp.bounds.max.y.min(full_zone_rect.top),
                        };
                        if sp_rect.right - sp_rect.left >= (req_rect.right - req_rect.left)
                            && sp_rect.top - sp_rect.bottom >= (req_rect.top - req_rect.bottom)
                        {
                            let scene_in = geometry_core::Scene {
                                zone: Some(sp_rect),
                                occupied: &occupied,
                                complete: scan.complete,
                                clearance: eff_clearance,
                            };
                            if let Ok(prop) = scene_in.suggest(req_rect) {
                                let cand_bb = BoundingBox3D {
                                    min: Point3D::new(prop.bounds.left, prop.bounds.bottom, req_bb.min.z),
                                    max: Point3D::new(prop.bounds.right, prop.bounds.top, req_bb.max.z),
                                };
                                if rect_inside_space_polygon(cand_bb, sp) {
                                    placed_inside_room = Some(prop.bounds);
                                }
                            }
                        }
                    }
                }

                // 2) If room interior has insufficient clearance (or non-room marker), search directional & concentric
                //    pockets in `approved_zone`. For MLeader callouts, evaluate EVERY candidate `(arrow_pt, landing_pocket)`
                //    against DIM, TEXT, symbols, and architectural geometry so the leader line NEVER slashes through DIM/TEXT!
                let mut found_rect: Option<geometry_core::Rect> = placed_inside_room;
                let use_mleader_callout = is_room_scoped && target_space.is_some() && placed_inside_room.is_none();
                let mut best_mleader_pick: Option<(
                    geometry_core::Rect,
                    Point3D,
                    Vec<Point3D>,
                    Point3D,
                    Point3D,
                    bool,
                    recognition::LeaderPathAudit,
                )> = None;

                let is_strict_forbidden_obs = |obs: &BridgePlacementObstacle| -> bool {
                    let et = obs.entity_type.to_lowercase();
                    if matches!(
                        et.as_str(),
                        "dimension" | "text" | "m_text" | "m_leader" | "leader" | "table"
                    ) {
                        return true;
                    }
                    let lyr = obs.layer.to_uppercase();
                    if lyr.contains("DIM")
                        || lyr.contains("KICH")
                        || lyr.contains("TEXT")
                        || lyr.contains("GHICHU")
                        || lyr.contains("GHI CHU")
                        || lyr.contains("KIHIEU")
                        || lyr.contains("KI HIEU")
                        || lyr.contains("ANNO")
                    {
                        return true;
                    }
                    if et == "block_reference" {
                        let w = obs.bounds.max.x - obs.bounds.min.x;
                        let h = obs.bounds.max.y - obs.bounds.min.y;
                        if w.max(h) <= 950.0 {
                            return true;
                        }
                    }
                    false
                };

                let audit_mleader_path =
                    |arrow_pt: Point3D,
                     waypoints: &[Point3D],
                     dogleg_pt: Point3D,
                     text_pt: Point3D,
                     target_handles: &[String]|
                     -> recognition::LeaderPathAudit {
                        let path_pad = (eff_clearance * 0.25).min(40.0);
                        let mut pts = Vec::with_capacity(waypoints.len() + 3);
                        pts.push(arrow_pt);
                        pts.extend_from_slice(waypoints);
                        pts.push(dogleg_pt);
                        pts.push(text_pt);

                        let mut dim_txt_hits = 0usize;
                        let mut arch_hits = 0usize;
                        let mut crossed: Vec<String> = Vec::new();
                        for obs in &scan.obstacles {
                            let ob_r = geometry_core::Rect::from_bbox_2d(&obs.bounds);
                            let hit = pts.windows(2).any(|seg| {
                                geometry_core::segment_intersects_rect(seg[0], seg[1], ob_r, path_pad)
                            });
                            if !hit {
                                continue;
                            }
                            if is_strict_forbidden_obs(obs) {
                                dim_txt_hits += 1;
                                if crossed.len() < 8 {
                                    crossed.push(format!(
                                        "{}({}/{})",
                                        obs.handle, obs.entity_type, obs.layer
                                    ));
                                }
                            } else {
                                let is_own = target_handles
                                    .iter()
                                    .any(|th_h| th_h.eq_ignore_ascii_case(&obs.handle));
                                let ocx = 0.5 * (obs.bounds.min.x + obs.bounds.max.x);
                                let ocy = 0.5 * (obs.bounds.min.y + obs.bounds.max.y);
                                let near_arrow =
                                    (ocx - arrow_pt.x).hypot(ocy - arrow_pt.y) <= 1200.0;
                                if !is_own && !near_arrow {
                                    arch_hits += 1;
                                    if crossed.len() < 8 {
                                        crossed.push(format!(
                                            "{}({}/{})",
                                            obs.handle, obs.entity_type, obs.layer
                                        ));
                                    }
                                }
                            }
                        }
                        // Alpha.12 P3: Also check leader segments against previously placed items in this batch!
                        for (p_idx, pbb) in newly_placed_bounds.iter().enumerate() {
                            let pr = geometry_core::Rect::from_bbox_2d(pbb);
                            if pts.windows(2).any(|seg| {
                                geometry_core::segment_intersects_rect(seg[0], seg[1], pr, path_pad)
                            }) {
                                dim_txt_hits += 1;
                                if crossed.len() < 8 {
                                    crossed.push(format!("BATCH_ITEM_{}", p_idx + 1));
                                }
                            }
                        }
                        let len: f64 = pts
                            .windows(2)
                            .map(|seg| (seg[1].x - seg[0].x).hypot(seg[1].y - seg[0].y))
                            .sum();
                        recognition::LeaderPathAudit {
                            arrow_point: arrow_pt,
                            dogleg_point: dogleg_pt,
                            text_position: text_pt,
                            leader_length_mm: (len * 10.0).round() / 10.0,
                            dim_text_symbol_crossings: dim_txt_hits,
                            architectural_crossings: arch_hits,
                            crossed_handles: crossed,
                            path_clear: dim_txt_hits == 0 && arch_hits <= 2,
                        }
                    };

                if use_mleader_callout && guard.is_some() {
                    let sp = target_space.unwrap();
                    let anchors = recognition::candidate_interior_points_of_space(sp);
                    let w_req = req_rect.width();
                    let h_req = req_rect.height();
                    let gap = (th * 0.8).max(80.0);
                    let mut cand_rects: Vec<geometry_core::Rect> = Vec::new();
                    let offsets: [(f64, f64); 12] = [
                        (0.0, 2200.0),
                        (0.0, -2200.0),
                        (-2800.0, 0.0),
                        (2800.0, 0.0),
                        (-2200.0, 2400.0),
                        (2200.0, 2400.0),
                        (-2200.0, -2400.0),
                        (2200.0, -2400.0),
                        (0.0, 4800.0),
                        (0.0, -4800.0),
                        (-5200.0, 1200.0),
                        (5200.0, 1200.0),
                    ];
                    let scene_full = geometry_core::Scene {
                        zone: Some(full_zone_rect),
                        occupied: &occupied,
                        complete: scan.complete,
                        clearance: eff_clearance,
                    };
                    if let Ok(p) = scene_full.suggest(req_rect) {
                        cand_rects.push(p.bounds);
                    }
                    for (ox, oy) in offsets {
                        let shifted = geometry_core::Rect::new(
                            req_rect.left + ox,
                            req_rect.bottom + oy,
                            req_rect.left + ox + w_req,
                            req_rect.bottom + oy + h_req,
                        );
                        if let Ok(p) = scene_full.suggest(shifted) {
                            if cand_rects.iter().all(|c| {
                                (c.left - p.bounds.left).abs() > 120.0
                                    || (c.bottom - p.bounds.bottom).abs() > 120.0
                            }) {
                                cand_rects.push(p.bounds);
                            }
                        }
                    }

                    let mut best_score = (usize::MAX, usize::MAX, usize::MAX, f64::INFINITY);
                    for pr in cand_rects {
                        let mid_y = 0.5 * (pr.bottom + pr.top);
                        for &ap in &anchors {
                            let from_right = ap.x > pr.right;
                            let text_anchor = if from_right {
                                Point3D::new(pr.right - th * 0.35, mid_y, req_pos.z)
                            } else {
                                Point3D::new(pr.left + th * 0.35, mid_y, req_pos.z)
                            };
                            let dog_x = if from_right {
                                text_anchor.x + gap
                            } else {
                                text_anchor.x - gap
                            };
                            let dog_pt = Point3D::new(dog_x, mid_y, req_pos.z);

                            // P0.5.6: Evaluate straight path PLUS multi-segment L-detour & U-detour waypoints around DIM/TEXT obstacles!
                            let mut route_candidates: Vec<Vec<Point3D>> = vec![
                                vec![],                                                     // direct
                                vec![Point3D::new(dog_pt.x, ap.y, req_pos.z)],             // horizontal-then-vertical L-detour
                                vec![Point3D::new(ap.x, dog_pt.y, req_pos.z)],             // vertical-then-horizontal L-detour
                            ];
                            let mid_x = 0.5 * (ap.x + dog_pt.x);
                            let mid_y_avg = 0.5 * (ap.y + dog_pt.y);
                            for offset in [-900.0_f64, 900.0, -1800.0, 1800.0] {
                                route_candidates.push(vec![
                                    Point3D::new(ap.x, ap.y + offset, req_pos.z),
                                    Point3D::new(dog_pt.x, ap.y + offset, req_pos.z),
                                ]);
                                route_candidates.push(vec![
                                    Point3D::new(ap.x + offset, ap.y, req_pos.z),
                                    Point3D::new(ap.x + offset, dog_pt.y, req_pos.z),
                                ]);
                                route_candidates.push(vec![Point3D::new(mid_x + offset, mid_y_avg, req_pos.z)]);
                            }

                            for wps in route_candidates {
                                let audit = audit_mleader_path(
                                    ap,
                                    &wps,
                                    dog_pt,
                                    text_anchor,
                                    &sp.source_handles,
                                );
                                let sc = (
                                    audit.dim_text_symbol_crossings,
                                    audit.architectural_crossings,
                                    wps.len(),
                                    audit.leader_length_mm,
                                );
                                if audit.path_clear && sc < best_score {
                                    best_score = sc;
                                    best_mleader_pick = Some((
                                        pr,
                                        ap,
                                        wps,
                                        dog_pt,
                                        text_anchor,
                                        from_right,
                                        audit,
                                    ));
                                }
                            }
                        }
                    }
                    if let Some((pr, _, _, _, _, _, _)) = &best_mleader_pick {
                        found_rect = Some(*pr);
                    }
                } else if found_rect.is_none() && guard.is_some() {
                    for radius in [1800.0_f64, 4200.0, 7500.0, f64::INFINITY] {
                        let sub_zone = if radius.is_finite() {
                            geometry_core::Rect {
                                left: (req_rect.left - radius).max(full_zone_rect.left),
                                bottom: (req_rect.bottom - radius).max(full_zone_rect.bottom),
                                right: (req_rect.right + radius).min(full_zone_rect.right),
                                top: (req_rect.top + radius).min(full_zone_rect.top),
                            }
                        } else {
                            full_zone_rect
                        };
                        if sub_zone.right - sub_zone.left < (req_rect.right - req_rect.left)
                            || sub_zone.top - sub_zone.bottom < (req_rect.top - req_rect.bottom)
                        {
                            continue;
                        }
                        let scene = geometry_core::Scene {
                            zone: Some(sub_zone),
                            occupied: &occupied,
                            complete: scan.complete,
                            clearance: eff_clearance,
                        };
                        if let Ok(prop) = scene.suggest(req_rect) {
                            found_rect = Some(prop.bounds);
                            break;
                        }
                    }
                }

                if let Some(prop_r) = found_rect {
                    let dx = prop_r.left - req_rect.left;
                    let dy = prop_r.bottom - req_rect.bottom;
                    let p_pos = Point3D::new(req_pos.x + dx, req_pos.y + dy, req_pos.z);
                    let p_bb = BoundingBox3D {
                        min: Point3D::new(prop_r.left, prop_r.bottom, req_bb.min.z),
                        max: Point3D::new(prop_r.right, prop_r.top, req_bb.max.z),
                    };
                    actions[a_idx].position = p_pos;
                    actions[a_idx].estimated_bounds = p_bb;

                    if let Some((_, arrow_pt, wps, _, text_anchor, from_right, path_audit)) =
                        best_mleader_pick
                    {
                        occupied.push(prop_r);
                        newly_placed_bounds.push(p_bb);
                        total_leader_crossings += path_audit.dim_text_symbol_crossings;
                        actions[a_idx].placement_mode = if wps.is_empty() {
                            "mleader_callout".into()
                        } else {
                            "mleader_detour_callout".into()
                        };
                        actions[a_idx].placement_status = "needs_confirmation".into();
                        actions[a_idx].inside_target_room = Some(false);
                        actions[a_idx].arrow_point = Some(arrow_pt);
                        actions[a_idx].waypoints = wps.clone();
                        actions[a_idx].leader_path_audit = Some(path_audit);
                        proposed_mleaders.push(MLeaderSpec {
                            arrow_point: arrow_pt,
                            waypoints: wps,
                            text_position: text_anchor,
                            content: actions[a_idx].text_or_summary.clone(),
                            text_height: th,
                            landing_gap: Some((th * 0.8).max(80.0)),
                            text_anchor_side: Some(if from_right { "right".into() } else { "left".into() }),
                            text_style: None,
                            layer: Some(actions[a_idx].target_layer.clone()),
                            color_index: Some(7),
                            placement_guard: guard.clone(),
                            check_leader_path: true,
                            target_room_boundary_handles: target_space
                                .map(|s| s.source_handles.clone())
                                .unwrap_or_default(),
                        });
                    } else if use_mleader_callout {
                        // Fail-closed: NEVER emit an MLeader whose leader slashes across DIM/TEXT/symbols!
                        actions[a_idx].placement_status = "no_safe_placement".into();
                        unplaceable_indices.insert(a_idx);
                        skipped_existing_items.push(format!(
                            "no_safe_placement: {} ({}) — no unobstructed straight or detour MLeader path free of DIM/TEXT/symbol crossings inside approved_zone",
                            actions[a_idx].target_id, actions[a_idx].text_or_summary
                        ));
                    } else {
                        occupied.push(prop_r);
                        newly_placed_bounds.push(p_bb);
                        actions[a_idx].placement_status = if actions[a_idx].requires_architect_approval {
                            "needs_confirmation".into()
                        } else {
                            "planned".into()
                        };
                        if let Some(sp) = target_space {
                            actions[a_idx].placement_mode = "inside_room_polygon".into();
                            let is_in = rect_inside_space_polygon(p_bb, sp);
                            actions[a_idx].inside_target_room = Some(is_in);
                            if is_in {
                                room_labels_inside_count += 1;
                            }
                        }
                        proposed_texts.push(TextSpec {
                            content: actions[a_idx].text_or_summary.clone(),
                            position: p_pos,
                            height: th,
                            rotation_rad: 0.0,
                            text_style: None,
                            alignment: None,
                            layer: Some(actions[a_idx].target_layer.clone()),
                            color_index: Some(if actions[a_idx].is_review_only_overlay {
                                1
                            } else {
                                7
                            }),
                            placement_guard: guard.clone(),
                        });
                    }
                } else {
                    unplaceable_indices.insert(a_idx);
                    skipped_existing_items.push(format!(
                        "{} ({}): no collision-free pocket (or clear MLeader path) inside approved_zone — expand approved_zone margin",
                        actions[a_idx].target_id, actions[a_idx].text_or_summary
                    ));
                }
            }

            // Alpha.12 P3: Place schedule AcDbTables inside the exact SAME shared `occupied` grid!
            let mut unplaceable_tables = 0usize;
            if include_schedule_tables && guard.is_some() {
                let row_h = (th * 2.6).max(320.0);
                let scene_tbl = geometry_core::Scene {
                    zone: Some(full_zone_rect),
                    occupied: &occupied,
                    complete: scan.complete,
                    clearance: eff_clearance,
                };
                let _ = scene_tbl; // rebuilt per table below after pushing placed table into `occupied`
                for (t_idx, tbl) in rec.report.autocad_tables.iter().enumerate() {
                    if tbl.headers.is_empty() || tbl.rows.is_empty() {
                        continue;
                    }
                    let col_widths: Vec<f64> = if tbl.recommended_column_widths.len() == tbl.headers.len() {
                        tbl.recommended_column_widths
                            .iter()
                            .map(|&w| (w * (th / 140.0).clamp(0.75, 1.45)).round())
                            .collect()
                    } else {
                        vec![(th * 12.0).max(1600.0); tbl.headers.len()]
                    };
                    let est_w: f64 = col_widths.iter().sum();
                    let total_rows = tbl.rows.len() + 2; // title + header + data rows
                    let est_h: f64 = (total_rows as f64) * row_h * 1.15;
                    let init_rect = geometry_core::Rect::new(
                        scope_win.max.x + eff_clearance,
                        scope_win.max.y - est_h,
                        scope_win.max.x + eff_clearance + est_w,
                        scope_win.max.y,
                    );
                    let cur_scene = geometry_core::Scene {
                        zone: Some(full_zone_rect),
                        occupied: &occupied,
                        complete: scan.complete,
                        clearance: eff_clearance,
                    };
                    if let Ok(prop) = cur_scene.suggest(init_rect) {
                        let pbb = BoundingBox3D {
                            min: Point3D::xy(prop.bounds.left, prop.bounds.bottom),
                            max: Point3D::xy(prop.bounds.right, prop.bounds.top),
                        };
                        let ins_pt = Point3D::xy(prop.bounds.left, prop.bounds.top);
                        occupied.push(prop.bounds);
                        newly_placed_bounds.push(pbb);
                        proposed_tables.push(project_schema::TableSpec {
                            position: ins_pt,
                            title: Some(tbl.title.clone()),
                            headers: tbl.headers.clone(),
                            rows: tbl.rows.clone(),
                            row_height: Some(row_h),
                            column_width: None,
                            column_widths: Some(col_widths),
                            column_alignments: if tbl.column_alignments.is_empty() {
                                None
                            } else {
                                Some(tbl.column_alignments.clone())
                            },
                            text_height: Some(th),
                            table_style: None,
                            layer: Some("KTS_COMPLETED_TABLES".into()),
                            color_index: Some(7),
                            placement_guard: guard.clone(),
                        });
                        actions.push(recognition::ProposedCompletionAction {
                            action_id: format!("ACT-{:02}", actions.len() + 1),
                            kind: "schedule_table".into(),
                            target_id: format!("TBL-{:02}", t_idx + 1),
                            stable_target_id: None,
                            target_layer: "KTS_COMPLETED_TABLES".into(),
                            text_or_summary: tbl.title.clone(),
                            position: ins_pt,
                            estimated_bounds: pbb,
                            placement_mode: "unified_schedule_pocket".into(),
                            inside_target_room: None,
                            arrow_point: None,
                            waypoints: vec![],
                            leader_path_audit: None,
                            placement_status: "needs_confirmation".into(),
                            is_review_only_overlay: false,
                            requires_architect_approval: true,
                            source_handles: vec![],
                        });
                    } else {
                        unplaceable_tables += 1;
                        skipped_existing_items.push(format!(
                            "no_safe_placement: TBL-{:02} ('{}') — insufficient empty pocket ({:.0}x{:.0} mm) inside approved_zone; propose dedicated schedule sheet",
                            t_idx + 1,
                            tbl.title,
                            est_w,
                            est_h
                        ));
                    }
                }
            }

            batch_collision_audit = Some(recognition::audit_unified_annotation_batch(
                &existing_obstacle_bounds,
                &newly_placed_bounds,
                room_labels_inside_count,
                proposed_mleaders.len(),
                proposed_tables.len(),
                unplaceable_indices.len() + unplaceable_tables,
                total_leader_crossings,
                eff_clearance,
            ));
        }

        if !unplaceable_indices.is_empty() {
            let mut kept = Vec::with_capacity(actions.len());
            for (idx, act) in actions.into_iter().enumerate() {
                if !unplaceable_indices.contains(&idx) {
                    kept.push(act);
                }
            }
            actions = kept;
        }

        Ok(PlanDrawingCompletionResult {
            preview_only: true,
            drawing_token: placement_guard_out
                .as_ref()
                .and_then(|g| g.expected_drawing_token.clone())
                .unwrap_or(rec.drawing_token),
            approved_zone,
            obstacle_scan_complete,
            idempotent_no_new_items: actions.is_empty(),
            skipped_existing_items,
            semantic_checks,
            proposed_actions: actions,
            proposed_review_lines,
            proposed_texts,
            proposed_mleaders,
            proposed_tables,
            batch_collision_audit,
            recommended_placement_guard: placement_guard_out,
        })
    }

    /// Stage 1 Native MCP Tool 1: Read-only schema-preserving normalization & boundary/opening audit
    /// for a target room from either a live AutoCAD scan or a previously captured `recognize_architectural_plan` report.
    #[allow(clippy::too_many_arguments)]
    pub async fn normalize_plan_for_audit(
        &self,
        space_id: String,
        raw_plan: Option<serde_json::Value>,
        window: Option<BoundingBox3D>,
        layers: Option<Vec<String>>,
        floor_label: Option<String>,
        option_label: Option<String>,
        blind_mode: bool,
        strip_block_names: bool,
        subdivide_open_plan_by_columns: bool,
        max_entities: usize,
        max_block_depth: Option<u8>,
        boundary_proximity_mm: f64,
        dossier_checked: bool,
    ) -> Result<NormalizePlanForAuditResult, StructuredError> {
        let t0 = Instant::now();
        let (source_mode, drawing_token, plan_val) = if let Some(rp) = raw_plan {
            let inner = rp.get("report").cloned().unwrap_or(rp);
            let tok = inner
                .get("drawing_revision")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            ("provided_raw_plan".to_string(), tok, inner)
        } else {
            let rec = self
                .recognize_architectural_plan(
                    window,
                    layers,
                    floor_label,
                    option_label,
                    blind_mode,
                    strip_block_names,
                    subdivide_open_plan_by_columns,
                    max_entities,
                    max_block_depth,
                )
                .await?;
            let val = serde_json::to_value(&rec.report).map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed to serialize RecognitionReport for normalization: {e}"),
                )
            })?;
            ("live_autocad_scan".to_string(), Some(rec.drawing_token), val)
        };

        let normalized = recognition::audit_and_adapt_space_from_mcp_plan(
            &plan_val,
            &space_id,
            boundary_proximity_mm,
            dossier_checked,
        )
        .map_err(|msg| StructuredError::new(ErrorCode::InvalidParameters, msg))?;

        Ok(NormalizePlanForAuditResult {
            source_mode,
            drawing_token,
            space_id,
            analysis_ms: t0.elapsed().as_secs_f64() * 1000.0,
            normalized_scenario: normalized,
        })
    }

    /// Stage 1 Native MCP Tool 2: Read-only fail-closed architectural feasibility & pre-write guard.
    #[allow(clippy::too_many_arguments)]
    pub async fn evaluate_architectural_feasibility(
        &self,
        scenario: serde_json::Value,
        mode: Option<String>,
        target_desk_size_mm: Option<[f64; 2]>,
        chair_clearance_mm: Option<f64>,
        enforce_chair_glazing_clearance: bool,
    ) -> Result<EvaluateArchitecturalFeasibilityResult, StructuredError> {
        let t0 = Instant::now();
        let desk_sz = target_desk_size_mm.unwrap_or([1050.0, 550.0]);
        let chair_clr = chair_clearance_mm.unwrap_or(750.0);
        let eff_mode = mode
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("partition_feasibility")
            .to_lowercase();

        let evaluation = if eff_mode == "non_invasive_furniture_only" {
            recognition::evaluate_non_invasive_furniture_zones(
                &scenario,
                (desk_sz[0], desk_sz[1]),
                chair_clr,
                50.0,
                enforce_chair_glazing_clearance,
            )
        } else if scenario.get("proposal").is_none() || scenario.get("proposal").is_some_and(|v| v.is_null()) {
            // Fail-closed handling when caller omits `proposal`:
            // - missing/unknown or read/fix intent -> strictly fail-closed with zero design proposals!
            // - add_secondary_function_same_room -> non-invasive furniture scan only (`cad_write_allowed=false`)!
            // - split_enclosed_rooms / full_redesign -> require explicit `proposal.wall_axis_segment` (never invent coordinates!).
            let raw_intent = scenario.get("user_intent").cloned().unwrap_or(serde_json::Value::Null);
            let ui = raw_intent
                .as_str()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty());
            let is_valid = ui
                .as_deref()
                .is_some_and(|i| recognition::VALID_USER_INTENTS.contains(&i));
            if !is_valid {
                serde_json::json!({
                    "feasible": false,
                    "allow_write": false,
                    "permissions": {
                        "geometric_feasibility": "NOT_EVALUATED_NO_PROPOSAL",
                        "design_proposal_allowed": false,
                        "cad_write_allowed": false,
                    },
                    "recommended_action": "KEEP_EXISTING_STATE",
                    "non_invasive_alternative": serde_json::Value::Null,
                    "rejection_count": 1,
                    "rejection_reasons": [{
                        "code": "USER_INTENT_MISSING_OR_UNKNOWN",
                        "severity": "blocking",
                        "supplied_user_intent": raw_intent,
                        "details": format!(
                            "User intent is missing or unrecognized. Clarify explicit intent {:?} before proposing or planning any modification.",
                            recognition::VALID_USER_INTENTS
                        ),
                    }],
                })
            } else if matches!(ui.as_deref(), Some("read_audit_only" | "fix_cad_error")) {
                let ui_s = ui.as_deref().unwrap();
                serde_json::json!({
                    "feasible": false,
                    "allow_write": false,
                    "permissions": {
                        "geometric_feasibility": "NOT_EVALUATED_READ_ONLY",
                        "design_proposal_allowed": false,
                        "cad_write_allowed": false,
                    },
                    "recommended_action": "KEEP_EXISTING_STATE",
                    "non_invasive_alternative": serde_json::Value::Null,
                    "rejection_count": 1,
                    "rejection_reasons": [{
                        "code": "USER_INTENT_FORBIDS_DESIGN_CHANGE",
                        "severity": "blocking",
                        "user_intent": ui_s,
                        "details": format!("User intent '{ui_s}' permits inspection or scoped CAD defect repair only; generating design proposals or partitions is forbidden."),
                    }],
                })
            } else if ui.as_deref() == Some("add_secondary_function_same_room") {
                let nip = recognition::evaluate_non_invasive_furniture_zones(
                    &scenario,
                    (desk_sz[0], desk_sz[1]),
                    chair_clr,
                    50.0,
                    enforce_chair_glazing_clearance,
                );
                serde_json::json!({
                    "feasible": nip.get("feasible_non_invasive_exists").and_then(|v| v.as_bool()).unwrap_or(false),
                    "allow_write": false,
                    "permissions": {
                        "geometric_feasibility": if nip.get("feasible_non_invasive_exists").and_then(|v| v.as_bool()).unwrap_or(false) { "PASS" } else { "FAIL" },
                        "design_proposal_allowed": true,
                        "cad_write_allowed": false,
                    },
                    "recommended_action": "KEEP_EXISTING_STATE",
                    "non_invasive_furniture_evaluation": nip,
                })
            } else {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "proposal.wall_axis_segment is required when evaluating partition feasibility for split_enclosed_rooms or full_redesign (MCP never invents wall coordinates).",
                ));
            }
        } else {
            recognition::evaluate_partition_feasibility(
                &scenario,
                (desk_sz[0], desk_sz[1]),
                chair_clr,
                enforce_chair_glazing_clearance,
            )
            .map_err(|msg| StructuredError::new(ErrorCode::InvalidParameters, msg))?
        };

        Ok(EvaluateArchitecturalFeasibilityResult {
            mode: eff_mode,
            analysis_ms: t0.elapsed().as_secs_f64() * 1000.0,
            evaluation,
        })
    }

    /// Stage 1 Native MCP Tool 3: Read-only source-traced architectural takeoff packager.
    /// Every row carries `drawing_id`, `revision`, `handle`, `block_instance_path`, `measurement_kind`,
    /// and `verification_status` with `boq_release_allowed=false` and `approved_model=0`.
    #[allow(clippy::too_many_arguments)]
    pub async fn export_takeoff_summary(
        &self,
        raw_plan: Option<serde_json::Value>,
        window: Option<BoundingBox3D>,
        layers: Option<Vec<String>>,
        floor_label: Option<String>,
        option_label: Option<String>,
        blind_mode: bool,
        strip_block_names: bool,
        subdivide_open_plan_by_columns: bool,
        max_entities: usize,
        max_block_depth: Option<u8>,
        space_id_filter: Option<String>,
    ) -> Result<ExportTakeoffSummaryResult, StructuredError> {
        let t0 = Instant::now();
        let (source_mode, drawing_token, report) = if let Some(rp) = raw_plan {
            let inner = rp.get("report").cloned().unwrap_or(rp);
            let parsed: RecognitionReport = serde_json::from_value(inner).map_err(|e| {
                StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!("Failed to parse raw_plan as RecognitionReport: {e}"),
                )
            })?;
            let tok = if parsed.drawing_revision.is_empty() {
                None
            } else {
                Some(parsed.drawing_revision.clone())
            };
            ("provided_raw_plan".to_string(), tok, parsed)
        } else {
            let rec = self
                .recognize_architectural_plan(
                    window,
                    layers,
                    floor_label,
                    option_label,
                    blind_mode,
                    strip_block_names,
                    subdivide_open_plan_by_columns,
                    max_entities,
                    max_block_depth,
                )
                .await?;
            ("live_autocad_scan".to_string(), Some(rec.drawing_token), rec.report)
        };

        let summary = recognition::build_takeoff_summary(&report, space_id_filter.as_deref());
        Ok(ExportTakeoffSummaryResult {
            source_mode,
            drawing_token,
            analysis_ms: t0.elapsed().as_secs_f64() * 1000.0,
            summary,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ScanDossierSheetsBridgeResult {
    drawing_token: String,
    #[serde(default)]
    drawings: Vec<DossierDrawingScan>,
    #[serde(default)]
    warnings: Vec<String>,
}

/// Result of P1 `search_project_dossier` (7-stage full-dossier search + P2 7-field claim assessments).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchProjectDossierResult {
    pub drawing_token: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub analysis_ms: f64,
    pub report: DossierSearchReport,
}

/// Result of preview-first, idempotent `plan_drawing_completion`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlanDrawingCompletionResult {
    pub preview_only: bool,
    pub drawing_token: String,
    pub approved_zone: BoundingBox3D,
    pub obstacle_scan_complete: bool,
    pub idempotent_no_new_items: bool,
    pub skipped_existing_items: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_checks: Vec<recognition::SemanticCompatibilityReport>,
    pub proposed_actions: Vec<recognition::ProposedCompletionAction>,
    pub proposed_review_lines: Vec<LineSpec>,
    pub proposed_texts: Vec<TextSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_mleaders: Vec<MLeaderSpec>,
    /// Alpha.12 P3: Collision-free schedule tables planned in the same shared obstacle grid as labels & MLeaders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_tables: Vec<project_schema::TableSpec>,
    /// Alpha.12 P3: Unified batch collision audit verifying 0 obstacle collisions & 0 inter-annotation collisions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_collision_audit: Option<recognition::BatchCollisionAudit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_placement_guard: Option<project_schema::PlacementGuardSpec>,
}

/// Result of `recognize_architectural_plan`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizeArchitecturalPlanResult {
    pub drawing_token: String,
    pub source_drawing_name: String,
    pub units: project_schema::CadUnit,
    pub ucs_is_wcs: bool,
    pub top_entities_scanned: usize,
    pub expanded_entities_scanned: usize,
    pub total_available_top_entities: usize,
    pub total_available_expanded_entities: usize,
    pub analysis_ms: f64,
    pub report: RecognitionReport,
}

/// Result of `detect_drawing_clusters`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DetectDrawingClustersResult {
    pub drawing_token: String,
    pub total_available_entities: usize,
    pub data_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub analysis_ms: f64,
    pub report: DrawingClustersReport,
}

#[derive(Debug, Clone, Deserialize)]
struct MeasureTableLayoutResult {
    #[allow(dead_code)]
    drawing_token: String,
    position: Point3D,
    bounds: BoundingBox3D,
    #[allow(dead_code)]
    width: f64,
    #[allow(dead_code)]
    height: f64,
    #[allow(dead_code)]
    num_rows: usize,
    #[allow(dead_code)]
    num_columns: usize,
    table_style: String,
    #[allow(dead_code)]
    units: String,
}

#[derive(Debug, Clone, Deserialize)]
struct BridgePlacementObstacle {
    handle: String,
    entity_type: String,
    layer: String,
    #[serde(default)]
    block_name: Option<String>,
    bounds: BoundingBox3D,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnmeasurableEntityDetail {
    pub handle: String,
    pub entity_type: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    pub reason: String,
    #[serde(default = "default_true_flag")]
    pub potentially_affects_zone: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct ScanPlacementObstaclesResult {
    drawing_token: String,
    #[allow(dead_code)]
    owner_space: String,
    units: String,
    complete: bool,
    #[allow(dead_code)]
    total_scanned_entities: usize,
    #[serde(default)]
    unmeasurable_entity_count: usize,
    #[serde(default)]
    unmeasurable_entities: Vec<UnmeasurableEntityDetail>,
    #[serde(default)]
    expanded_enclosing_blocks: Vec<String>,
    #[serde(default)]
    obstacles: Vec<BridgePlacementObstacle>,
    #[serde(default)]
    warnings: Vec<String>,
}

struct PlacementObstacleMeta {
    handle: String,
    entity_type: String,
    layer: String,
    block_name: Option<String>,
    bounds: BoundingBox3D,
}

/// One object to measure and plan inside `plan_object_placement` (table, existing table relocation,
/// or any TEXT / MTEXT / DIM / symbol / annotation rectangular footprint).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlacementTargetSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// New `AcDbTable` specification measured via dry-run `GenerateLayout` (aborted transaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableSpec>,
    /// Existing `AcDbTable` handle (e.g. `"EB17"`) to check/relocate in place without duplicating it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_table_handle: Option<String>,
    /// Existing non-table handle (e.g. `TEXT`/`MTEXT`/`DIM`/block) actively being relocated with `footprint_bounds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relocating_handle: Option<String>,
    /// Optional in-place formatting/content update applied transiently during dry-run layout measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_update: Option<project_schema::TableContentUpdateSpec>,
    /// Optional trial translation delta applied transiently during dry-run layout measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate: Option<Point3D>,
    /// Generic measured 2D bounding box for TEXT, MTEXT, DIM, symbols/blocks, or annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_bounds: Option<BoundingBox3D>,
    /// Reference anchor point corresponding to `footprint_bounds` (defaults to top-left corner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_position: Option<Point3D>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlacementCollisionDetail {
    pub handle: String,
    pub entity_type: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    pub bounds: BoundingBox3D,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlannedObjectPlacement {
    pub item_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_table_handle: Option<String>,
    pub measured_position: Point3D,
    pub measured_bounds: BoundingBox3D,
    pub measured_width: f64,
    pub measured_height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_table_style: Option<String>,
    pub requested_valid: bool,
    pub requested_status: String,
    pub collision_count: usize,
    pub collisions: Vec<PlacementCollisionDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_position: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_bounds: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_wcs: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architectural_evaluation: Option<recognition::ArchitecturalPlacementEvaluation>,
}

/// Per-item batch placement preview inside one candidate zone (P0.4 full-batch check).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateZoneItemPreview {
    pub item_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub feasible: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_position: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_bounds: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_wcs: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
    pub architectural_evaluation: recognition::ArchitecturalPlacementEvaluation,
}

/// Side-by-side preview for one architect-selectable candidate zone (evaluates ALL items in batch).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateZonePreview {
    pub zone_id: String,
    pub label: String,
    pub is_dedicated_sheet: bool,
    pub zone_bounds: BoundingBox3D,
    pub feasible: bool,
    pub placed_count: usize,
    pub total_items_in_batch: usize,
    pub status: String,
    pub obstacle_scan_complete: bool,
    pub geometric_safety_verdict: String,
    pub architectural_layout_verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_position: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_bounds: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_wcs: Option<Point3D>,
    pub items: Vec<CandidateZoneItemPreview>,
    pub architectural_evaluation: recognition::ArchitecturalPlacementEvaluation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_placement_guard: Option<project_schema::PlacementGuardSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlanObjectPlacementResult {
    pub preview_only: bool,
    pub drawing_token: String,
    pub owner_space: project_schema::DrawingSpace,
    pub units: String,
    pub approved_zone: BoundingBox3D,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_margin_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_scale: Option<f64>,
    pub sheet_rotation_deg: f64,
    pub obstacle_scan_complete: bool,
    pub total_obstacles_considered: usize,
    pub unmeasurable_entity_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmeasurable_entities: Vec<UnmeasurableEntityDetail>,
    pub expanded_enclosing_blocks: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_context: Option<recognition::SheetContextReport>,
    /// Separate geometric safety verdict (`"PASS"` | `"BLOCKED"`). Never sole acceptance criterion!
    pub geometric_safety_verdict: String,
    /// Separate architectural layout verdict (`"GOOD"` | `"ACCEPTABLE_WITH_NOTES"` | `"NEEDS_ARCHITECT_DECISION"` | `"INFEASIBLE"`).
    pub architectural_layout_verdict: String,
    /// Selection status (`SELECTED_PREFERRED_ZONE`, `PREFERRED_ZONE_INFEASIBLE`, `AUTO_RANKED_BEST_CANDIDATE`, `APPROVED_ZONE_FEASIBLE`, etc.).
    pub selection_status: String,
    /// True ONLY when all items fit safely, preferred zone (if any) is feasible, AND no unconfirmed plan-confusion lock applies.
    pub ready_to_execute: bool,
    /// True when architect must explicitly confirm an exception or choose another zone before writing DWG.
    pub requires_architect_confirmation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_blocked_reason: Option<String>,
    pub recommend_dedicated_schedule_sheet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_zone_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidate_zone_previews: Vec<CandidateZonePreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_placement_guard: Option<project_schema::PlacementGuardSpec>,
    pub items: Vec<PlannedObjectPlacement>,
}

/// Result of read-only `normalize_plan_for_audit` (Stage 1 native MCP adapter).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NormalizePlanForAuditResult {
    /// Whether the input came from `"live_autocad_scan"` or `"provided_raw_plan"`.
    pub source_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_token: Option<String>,
    pub space_id: String,
    pub analysis_ms: f64,
    /// Schema-preserving normalized audit bundle (`verified_cad_walls`, `derived_boundary_walls`,
    /// `accepted_openings`, `adapted_fixtures`, `opening_audit_ledger`, `boundary_integrity_audit`, `scan_completeness`).
    pub normalized_scenario: serde_json::Value,
}

/// Result of read-only `evaluate_architectural_feasibility` (Stage 1 fail-closed pre-write gate).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvaluateArchitecturalFeasibilityResult {
    pub mode: String,
    pub analysis_ms: f64,
    /// Complete fail-closed feasibility & pre-write audit (`feasible`, `allow_write`, `permissions`,
    /// `rejection_reasons`, `user_intent_audit`, `functional_area_audit`, `environmental_and_design_intent_audit`,
    /// `minimal_intervention_audit`, `wall_ends_audit`, `furniture_visible_geometry_audit`, `door_assembly_audit`,
    /// `circulation_audit`, `usability_and_privacy_audit`, `separated_verdicts`).
    pub evaluation: serde_json::Value,
}

/// Result of read-only `export_takeoff_summary` (Stage 1 source-traced takeoff packager).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExportTakeoffSummaryResult {
    pub source_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_token: Option<String>,
    pub analysis_ms: f64,
    /// Source-traced takeoff summary with per-entity handles, block paths, measurement kinds,
    /// verification statuses, and explicit BOQ lock (`boq_release_allowed=false`, `approved_model=0`).
    pub summary: recognition::TakeoffSummary,
}
