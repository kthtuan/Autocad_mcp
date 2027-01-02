//! Official MCP Server (`rmcp`) tool router exposing all 17 v0.1 AutoCAD tools.

use crate::service::{
    AnalyzeGeometryQualityResult, AutoCadMcpService, DetectDrawingClustersResult,
    DirectMutationOutcome, GeometryOperationRequest, GeometryOperationResult,
    MeasureGeometryResult, RecognizeArchitecturalPlanResult, SpatialAccuracyMode,
    SpatialQueryResult,
};
use planner::{ExecutionReport, OperationPlan};
use project_schema::{
    ArcSpec, ArrayEntitiesSpec, ArrayPattern, AssignPersistentIdsResult, AttributeDefinitionSpec,
    BlockInsertSpec, BlocksResult, BoundingBox3D, CadOperation, CaptureViewResult, CircleSpec,
    CopyEntitySpec, CreateBlockDefinitionSpec, DimensionSpec, DrawingInfo,
    EditBlockDefinitionSpec, EntityModification, EntityQueryFilter, HatchSpec,
    ImportBlockFromDwgSpec, InspectBlockDefinitionResult, InspectEntitiesResult, LayerMutationSpec, LayersResult, LineSpec,
    ListLayoutsResult, ListStylesResult, MTextSpec, MirrorEntitySpec, OpenDrawingsResult, Point3D,
    PolylineSpec, QueryEntitiesResult, RemoteStatusResult, RollbackResult, SaveDrawingResult,
    SelectionResult, SplineSpec, StructuredError, TableSpec, TextSpec,
};
use rmcp::{
    handler::server::{
        router::tool::ToolRouter,
        wrapper::{Json, Parameters},
    },
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router, ErrorData, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;
use validation::ValidationReport;

fn to_mcp_error(err: StructuredError) -> ErrorData {
    let data = serde_json::to_value(&err).ok();
    ErrorData::invalid_params(err.to_string(), data)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InspectEntitiesArgs {
    /// List of 1..=200 hexadecimal DWG handles to inspect.
    pub handles: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct QueryEntitiesArgs {
    /// Optional query filter (entity types, layers, 2D bounding window, space, limit, offset).
    #[serde(flatten)]
    pub filter: EntityQueryFilter,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateLinesArgs {
    /// Optional drawing_token from drawing_info to guard against drawing switches.
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 line definitions in WCS coordinates.
    pub lines: Vec<LineSpec>,
    /// If true, run Inspect/Validate/Plan/Preview without mutating AutoCAD.
    #[serde(default)]
    pub dry_run: bool,
    /// Required true when the batch exceeds the high-risk entity threshold.
    #[serde(default)]
    pub confirm_high_risk: bool,
    /// Optional stable client idempotency key preventing duplicate entities on retry after timeout/lost response.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreatePolylinesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 LWPolyline definitions.
    pub polylines: Vec<PolylineSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateCirclesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 Circle definitions.
    pub circles: Vec<CircleSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModifyEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 entity modifications addressed by hexadecimal DWG handle.
    pub modifications: Vec<EntityModification>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 hexadecimal DWG handles to delete (locked layers and Xrefs are protected).
    pub handles: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// Required true when deleting more than 5 entities or across >= 3 layers.
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanOperationsArgs {
    /// Optional drawing_token from drawing_info.
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Human-readable intent of this operation batch.
    #[serde(default)]
    pub description: Option<String>,
    /// Ordered list of typed CAD operations to validate and preview.
    pub operations: Vec<CadOperation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateOperationsArgs {
    /// Validate an existing plan by ID, or omit and supply `operations`.
    #[serde(default)]
    pub plan_id: Option<String>,
    /// Raw CAD operations to validate if `plan_id` is omitted.
    #[serde(default)]
    pub operations: Option<Vec<CadOperation>>,
    /// When true (default), checks live AutoCAD layers and entity handles for locks/Xrefs.
    #[serde(default = "default_true")]
    pub check_live_drawing: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecuteOperationsArgs {
    /// Plan ID returned by `plan_operations`.
    pub plan_id: String,
    /// Set true to confirm execution of a plan classified as HIGH RISK.
    #[serde(default)]
    pub confirm_high_risk: bool,
    /// Optional stable idempotency key (defaults to `plan:<plan_id>`). Reusing a key with different content is rejected.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RollbackOperationsArgs {
    /// Execution ID returned by `execute_operations` or a direct mutation tool.
    pub execution_id: String,
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Set true to override ROLLBACK_CONFLICT if affected entities were modified after execution.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateArcsArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 ARC definitions (angles in radians, CCW).
    pub arcs: Vec<ArcSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateSplinesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 SPLINE definitions by fit points.
    pub splines: Vec<SplineSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MeasureGeometryArgs {
    /// Optional handles to measure lengths, areas, and pairwise intersections.
    #[serde(default)]
    pub handles: Vec<String>,
    #[serde(default)]
    pub point_a: Option<Point3D>,
    #[serde(default)]
    pub point_b: Option<Point3D>,
    #[serde(default)]
    pub compute_intersections: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnalyzeGeometryQualityArgs {
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Endpoint snap tolerance (default 0.01 drawing units).
    #[serde(default = "default_snap_tol")]
    pub snap_tolerance: f64,
    /// Maximum distance to flag near-miss open gaps (default 50.0 drawing units).
    #[serde(default = "default_max_gap")]
    pub max_gap_distance: f64,
    /// When true (default), only flags open gaps between entities on the same layer (avoids door-frame/axis cross-layer false positives).
    #[serde(default = "default_true")]
    pub same_layer_gaps_only: bool,
    /// When true, expands nested BlockReferences into WCS primitives before QA analysis.
    #[serde(default)]
    pub expand_blocks: bool,
    #[serde(default = "default_max_entities")]
    pub max_entities: usize,
}

fn default_snap_tol() -> f64 {
    0.01
}
fn default_max_gap() -> f64 {
    50.0
}
fn default_max_entities() -> usize {
    20_000
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpatialQueryArgs {
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Optional 2D XY bounding window for R-tree broad-phase + narrow-phase exact intersection query.
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional 2D XY query point for exact K-nearest entity lookup.
    #[serde(default)]
    pub nearest_point: Option<Point3D>,
    #[serde(default = "default_nearest_k")]
    pub nearest_k: usize,
    /// Legacy boolean shorthand: when true (and `required_accuracy` is omitted), maps to `required_accuracy: "exact_only"` (strictly analytical exact matches; excludes approximate and unsupported entities).
    #[serde(default)]
    pub exact_geometry_only: bool,
    /// Explicit accuracy filter: `"any"` (all broad-phase annotated), `"verified"` (exact + approximate hits; excludes misses & unsupported), or `"exact_only"` (strictly analytical exact matches; NEVER returns approximate or unsupported).
    #[serde(default)]
    pub required_accuracy: Option<SpatialAccuracyMode>,
    /// When true, recursively expands BlockReferences into WCS primitives before spatial indexing.
    #[serde(default)]
    pub expand_blocks: bool,
    #[serde(default = "default_max_entities")]
    pub max_entities: usize,
}

fn default_nearest_k() -> usize {
    10
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InspectBlockDefinitionArgs {
    /// Block definition name (returns internal entities in block-local coordinates).
    #[serde(default)]
    pub block_name: Option<String>,
    /// Optional DWG handle of an inserted BlockReference (transforms all nested entities into WCS!).
    #[serde(default)]
    pub block_reference_handle: Option<String>,
    /// Maximum recursive nesting depth (1..=5, default 3).
    #[serde(default = "default_block_depth")]
    pub max_depth: u8,
    /// Maximum number of expanded entities to return (1..=10000, default 2000).
    #[serde(default = "default_block_max_ents")]
    pub max_entities: usize,
}

fn default_block_depth() -> u8 {
    3
}
fn default_block_max_ents() -> usize {
    2000
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DetectDrawingClustersArgs {
    /// Proximity gap distance (in drawing units, default 3000 mm) used to merge nearby entities into the same floor-plan/sheet cluster.
    #[serde(default = "default_cluster_gap")]
    pub cluster_gap_distance: f64,
    /// Clusters with fewer than this many entities are flagged `is_likely_outlier=true` (default 5).
    #[serde(default = "default_min_cluster_ents")]
    pub min_cluster_entities: usize,
    #[serde(default = "default_max_entities")]
    pub max_entities: usize,
}

fn default_cluster_gap() -> f64 {
    3000.0
}
fn default_min_cluster_ents() -> usize {
    5
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanDrawingCompletionArgs {
    /// Explicitly authorized placement zone in ModelSpace WCS for proposed review markers or approved annotations.
    pub approved_zone: BoundingBox3D,
    /// Optional recognition scope window (defaults to `approved_zone`).
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    #[serde(default)]
    pub floor_label: Option<String>,
    #[serde(default)]
    pub option_label: Option<String>,
    /// When true (default), includes read-only review overlay proposals (`KTS_REVIEW_VIRTUAL_CLOSURE`, `KTS_REVIEW_CHECK_MARKERS`) for virtual closures, micro-gaps, and unclassified strokes.
    #[serde(default = "default_true_mcp")]
    pub include_review_overlay: bool,
    /// P0.1 Mandatory stable-target approvals bound to `StableTargetId` (drawing_id + revision + handle + block_instance_path / boundary_hash).
    #[serde(default)]
    pub approved_targets: Vec<recognition::ApprovedCompletionTarget>,
    /// DEPRECATED legacy ephemeral map — rejected with `INVALID_PARAMETERS` unless `approved_targets` supplies stable IDs.
    #[serde(default)]
    pub approved_room_labels: std::collections::BTreeMap<String, String>,
    /// DEPRECATED legacy ephemeral map — rejected with `INVALID_PARAMETERS` unless `approved_targets` supplies stable IDs.
    #[serde(default)]
    pub approved_door_marks: std::collections::BTreeMap<String, String>,
    /// DEPRECATED legacy ephemeral map — rejected with `INVALID_PARAMETERS` unless `approved_targets` supplies stable IDs.
    #[serde(default)]
    pub approved_floor_levels: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub text_height_mm: Option<f64>,
    #[serde(default)]
    pub paper_margin_mm: Option<f64>,
    #[serde(default)]
    pub sheet_scale: Option<f64>,
    /// Must match the `subdivide_open_plan_by_columns` setting used when `StableTargetId` was recognized (default `true`).
    #[serde(default = "default_true_mcp")]
    pub subdivide_open_plan_by_columns: bool,
    /// Alpha.12 P3: When true, also places recognized room/door schedule `AcDbTable`s inside the same shared collision-free obstacle grid alongside labels & MLeaders.
    #[serde(default)]
    pub include_schedule_tables: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateMLeadersArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 native AutoCAD `MLeader` callout specifications (arrow inside crowded room/object, text box verified via `placement_guard`).
    pub mleaders: Vec<project_schema::MLeaderSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchProjectDossierArgs {
    /// Optional 2D WCS window of the active floor plan currently missing door marks, room names, or floor levels.
    #[serde(default)]
    pub active_window: Option<BoundingBox3D>,
    /// Optional target floor label (e.g. `"Tầng Lửng"`, `"Lầu 1"`, `"Tầng 1"`).
    #[serde(default)]
    pub target_floor: Option<String>,
    #[serde(default)]
    pub option_label: Option<String>,
    /// When true (default), scans all sheets/frames in the currently open AutoCAD drawing.
    #[serde(default = "default_true_mcp")]
    pub include_active_drawing: bool,
    /// Optional read-only sibling `.dwg` file paths in the same architectural dossier (e.g. door details, sections/elevations, general notes).
    #[serde(default)]
    pub reference_dwg_paths: Vec<String>,
    /// Optional door-mark prefixes to audit across the dossier (defaults to `["CD-", "CĐ-"]`).
    #[serde(default)]
    pub requested_mark_prefixes: Vec<String>,
    #[serde(default)]
    pub max_items_per_drawing: Option<usize>,
}

fn default_true_mcp() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveDrawingArgs {
    /// Target `.dwg` file path to save a copy to (recommended safe workflow). Omit only when saving in-place with `confirm_overwrite_source=true`.
    #[serde(default)]
    pub save_as_path: Option<String>,
    /// Must be explicitly `true` to overwrite an existing file or save in-place over the active source DWG.
    #[serde(default)]
    pub confirm_overwrite_source: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateTextsArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 single-line DBText specs (reusing existing drawing TextStyles).
    pub texts: Vec<TextSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateMTextsArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 multi-line MText specs (reusing existing drawing TextStyles).
    pub mtexts: Vec<MTextSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateHatchesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 Hatch specs with pattern, scale, angle, outer/island boundary handles, and associative flag.
    pub hatches: Vec<HatchSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDimensionsArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 linear or aligned Dimension specs reusing existing drawing DimStyle.
    pub dimensions: Vec<DimensionSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InsertBlocksArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 BlockReference insertion specs referencing existing block definitions.
    pub blocks: Vec<BlockInsertSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ManageLayersArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=50 scoped layer create/modify operations (Xref layers are forbidden; rollback-capable).
    pub layers: Vec<LayerMutationSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureViewArgs {
    /// Target `.png` path where AutoCAD will write the captured view image.
    pub output_path: String,
    /// Optional 2D WCS bounding window to capture; omit to capture current extents.
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional layout name (defaults to active layout, e.g. `"Model"`).
    #[serde(default)]
    pub layout_name: Option<String>,
    /// Target image width in pixels (default 1600).
    #[serde(default = "default_capture_width")]
    pub width_px: u32,
    /// Target image height in pixels (default 1200).
    #[serde(default = "default_capture_height")]
    pub height_px: u32,
}

fn default_capture_width() -> u32 {
    1600
}
fn default_capture_height() -> u32 {
    1200
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateTablesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=25 native AutoCAD `AcDbTable` specifications (each MUST carry a verified `placement_guard`).
    pub tables: Vec<TableSpec>,
    /// Preview-first default (`true`): validates plan without mutating DWG unless explicitly set `false` after preview review.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanObjectPlacementArgs {
    /// Explicitly authorized rectangular placement zone on the target sheet (NEVER inferred from drawing extents).
    pub approved_zone: BoundingBox3D,
    /// 1..=25 objects to measure & plan (new tables, existing table handles to relocate, or TEXT/MTEXT/DIM/symbol footprints).
    pub items: Vec<crate::service::PlacementTargetSpec>,
    /// Optional paper-space margin in mm (converted via `sheet_scale` when `clearance` is omitted; default 3.0 mm).
    #[serde(default)]
    pub paper_margin_mm: Option<f64>,
    /// Optional sheet scale denominator (e.g. 100.0 for 1:100; default 100.0 when `clearance` is omitted).
    #[serde(default)]
    pub sheet_scale: Option<f64>,
    /// Explicit positive clearance in drawing units (overrides `paper_margin_mm * sheet_scale`).
    #[serde(default)]
    pub clearance: Option<f64>,
    /// Sheet rotation angle in degrees (CCW, default 0.0) for rotated sheet layouts.
    #[serde(default)]
    pub sheet_rotation_deg: f64,
    /// Target owner space (defaults to ModelSpace; PaperSpace returns UNSUPPORTED_SPACE rather than falling back).
    #[serde(default)]
    pub owner_space: project_schema::DrawingSpace,
    /// Optional extra handles to exclude from obstacles (ONLY verified objects declared as relocating in `items`).
    #[serde(default)]
    pub exclude_handles: Vec<String>,
    /// Optional target floor label (e.g. `"Tầng 1"`) for plan-to-schedule association; auto-inferred from table title when omitted.
    #[serde(default)]
    pub target_floor: Option<String>,
    /// Optional target option label (e.g. `"Phương án 1"`) for plan-to-schedule association.
    #[serde(default)]
    pub target_option: Option<String>,
    /// Optional architect-selectable candidate placement zones (in-sheet pockets and/or a dedicated schedule sheet) for side-by-side preview.
    #[serde(default)]
    pub candidate_zones: Vec<recognition::NamedPlacementZone>,
    /// Optional zone_id chosen by the architect from `candidate_zones` to bind `recommended_placement_guard`.
    #[serde(default)]
    pub preferred_zone_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecognizeArchitecturalPlanArgs {
    /// Scoped 2D WCS bounding window of the target floor plan / option (strongly recommended on multi-plan drawings).
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional layer filter restricting recognition scope.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Human-readable floor label attached to every output row for provenance (e.g. `"Tầng 1"`).
    #[serde(default)]
    pub floor_label: Option<String>,
    /// Human-readable design option label attached to output rows (e.g. `"Phương án 1"`).
    #[serde(default)]
    pub option_label: Option<String>,
    /// Pass B blind test mode: strips ALL text, MText, MLeader, Table cells, and BlockReference attributes before recognition.
    #[serde(default)]
    pub blind_mode: bool,
    /// Strict stress test: also anonymizes block names in addition to stripping all text and attributes.
    #[serde(default)]
    pub strip_block_names: bool,
    /// When true (default), subdivides continuous open-plan interiors along paired structural columns and flags those virtual edges for confirmation.
    #[serde(default = "default_true")]
    pub subdivide_open_plan_by_columns: bool,
    /// Safety cap on entities read per pass (default 20000).
    #[serde(default = "default_recognition_max_entities")]
    pub max_entities: usize,
    /// Maximum nested block expansion depth (1..=5, default 3).
    #[serde(default)]
    pub max_block_depth: Option<u8>,
}

fn default_recognition_max_entities() -> usize {
    20_000
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ComputeGeometryOpArgs {
    /// Deterministic CAD geometry calculation (offset, trim, extend, fillet, split, join).
    #[serde(flatten)]
    pub request: GeometryOperationRequest,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyGeometryOpArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Deterministic CAD geometry operation to compute & apply (offset, trim, extend, fillet, split, join).
    #[serde(flatten)]
    pub request: GeometryOperationRequest,
    /// Preview-first default (`true`): returns OperationPlan preview without mutating DWG unless explicitly set `false`.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CopyEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 entity copy specs (preserves originals, remints KTS_DATA_ID on every clone, reports source-to-new handle mapping).
    pub copies: Vec<CopyEntitySpec>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MirrorEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 entity mirror specs (preserves originals by default, keeps text readable when mirrtext=false, remints KTS_DATA_ID).
    pub mirrors: Vec<MirrorEntitySpec>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ArrayEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Source entity handles in ModelSpace to array (total generated copies hard-capped at 500 per call; rejected if exceeded, never truncated).
    pub handles: Vec<String>,
    /// Rectangular (rows, columns, row_spacing, column_spacing, grid_angle_deg) or Polar (center, count including original, fill_angle_deg, rotate_items, optional shared base_point) pattern.
    pub pattern: ArrayPattern,
    /// Optional writable destination layer override (defaults to each source entity's own layer).
    #[serde(default)]
    pub target_layer: Option<String>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateWallChainArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Ordered 2D/3D centerline (or left/right face) vertices of the wall chain (>=2 for open, >=3 for closed).
    pub points: Vec<Point3D>,
    /// Wall thickness in millimeters (50..=2000 mm, e.g. 200 or 220 for exterior, 110 for partition).
    pub thickness_mm: f64,
    /// Offset alignment relative to `points`: `"center"` (default), `"left"`, or `"right"`.
    #[serde(default)]
    pub alignment: geometry_core::WallAlignment,
    /// When true, forms a closed perimeter loop (returns outer + inner closed BIM `LWPOLYLINE` rings).
    #[serde(default)]
    pub closed: bool,
    /// Optional target layer (defaults to `"A-WALL"` for thickness >= 180 mm, `"A-WALL-PRTN"` otherwise).
    #[serde(default)]
    pub layer: Option<String>,
    /// Optional miter clamp multiplier for acute wall corners (default 3.0).
    #[serde(default)]
    pub miter_limit: Option<f64>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlaceOpeningInWallArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Hex handle of an existing closed rectangular `LWPOLYLINE` wall segment to split.
    pub wall_handle: String,
    /// Distance in mm along the wall's longitudinal axis from its start end to the opening center (or start).
    pub offset_along_wall_mm: f64,
    /// Whether `offset_along_wall_mm` measures to opening `"center"` (default) or `"start"`.
    #[serde(default)]
    pub offset_mode: geometry_core::OpeningOffsetMode,
    /// Rough opening width in mm (300..=6000 mm, e.g. 900, 800, 1200).
    pub opening_width_mm: f64,
    /// Opening type: `"door"` (default), `"sliding_door"`, `"window"`, or `"cased_opening"`.
    #[serde(default)]
    pub opening_kind: geometry_core::DraftOpeningKind,
    /// Swing / tag side relative to the wall's longitudinal direction: `"left"` (default) or `"right"`.
    #[serde(default)]
    pub swing_side: geometry_core::OpeningSwingSide,
    /// Hinge jamb end along the wall axis: `"start"` (default) or `"end"`.
    #[serde(default)]
    pub hinge_end: geometry_core::OpeningHingeEnd,
    /// Optional existing block name in the drawing to insert aligned to the opening jambs (otherwise draws crisp BIM door/window geometry).
    #[serde(default)]
    pub block_name: Option<String>,
    /// Optional nominal width of `block_name` in mm so X/Y scale matches `opening_width_mm` accurately.
    #[serde(default)]
    pub block_nominal_width_mm: Option<f64>,
    /// Optional verified opening mark (e.g. `"D1"`, `"W1"`) placed on `A-DOOR-IDEN` / `A-GLAZ-IDEN`.
    #[serde(default)]
    pub mark: Option<String>,
    /// Minimum pier warning threshold in mm (default 100 mm).
    #[serde(default)]
    pub min_pier_mm: Option<f64>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateBlockDefinitionArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Unique block definition name (rejected if duplicate, empty, anonymous `*...`, or layout name; never overwrites).
    pub name: String,
    /// 1..=500 ModelSpace entity handles cloned into the block definition relative to `base_point`.
    pub source_handles: Vec<String>,
    /// WCS base point that becomes `(0, 0, 0)` inside the new block definition.
    pub base_point: Point3D,
    /// Optional block description (`BlockTableRecord.Comments`).
    #[serde(default)]
    pub description: Option<String>,
    /// Optional attribute definitions (`tag`, `prompt`, `default_value`, position, height, layer).
    #[serde(default)]
    pub attribute_definitions: Vec<AttributeDefinitionSpec>,
    /// When true, replaces source entities with a single BlockReference at `base_point`. Defaults to `false` (keeps originals).
    #[serde(default)]
    pub replace_source_with_reference: bool,
    /// Optional writable layer for the replacement BlockReference when `replace_source_with_reference=true`.
    #[serde(default)]
    pub reference_layer: Option<String>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditBlockDefinitionArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Existing block definition name to edit (rejects Xref, anonymous, layout, and dynamic blocks).
    pub name: String,
    /// Optional new unique block name to rename this definition.
    #[serde(default)]
    pub new_name: Option<String>,
    /// Optional updated description (`BlockTableRecord.Comments`).
    #[serde(default)]
    pub description: Option<String>,
    /// Optional replacement content: 1..=500 ModelSpace entity handles (rejects self-referencing / cyclic blocks).
    #[serde(default)]
    pub replacement_handles: Option<Vec<String>>,
    /// Required WCS base point corresponding to `(0, 0, 0)` whenever `replacement_handles` is provided (rejected if omitted).
    #[serde(default)]
    pub base_point: Option<Point3D>,
    /// Optional updated attribute definitions. Dry-run reports added/removed tags; existing attribute values on inserted references are never auto-deleted.
    #[serde(default)]
    pub attribute_definitions: Option<Vec<AttributeDefinitionSpec>>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AssignPersistentIdsArgs {
    /// 1..=200 hexadecimal DWG handles to assign durable KTS_DATA_ID UUIDs (ExtensionDictionary Xrecord). May be empty if audit_all_model_space=true.
    #[serde(default)]
    pub handles: Vec<String>,
    /// When true (default), detects duplicate KTS_DATA_ID values created by COPY/COPYCLIP/ARRAY/INSERT, preserves the oldest handle, and remints fresh UUIDs on clones with KTS_PARENT_ID lineage.
    #[serde(default = "default_true")]
    pub remint_duplicates: bool,
    /// When true, audits all ModelSpace entities for duplicate KTS_DATA_ID values across the drawing.
    #[serde(default)]
    pub audit_all_model_space: bool,
}

fn default_boundary_proximity_mm() -> f64 {
    350.0
}

fn default_chair_clearance_mm() -> f64 {
    750.0
}

/// Arguments for `normalize_plan_for_audit` (read-only schema-preserving room & opening audit adapter).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct NormalizePlanForAuditArgs {
    /// Target recognized space ID to normalize and audit (e.g. `"SP-06"`).
    pub space_id: String,
    /// Optional raw `recognize_architectural_plan` JSON report (either full tool response or inner `report` object).
    /// When omitted, the server runs a read-only live AutoCAD recognition scan in `window`.
    #[serde(default)]
    pub raw_plan: Option<serde_json::Value>,
    /// Optional 2D WCS bounding window when scanning live AutoCAD (`raw_plan` omitted).
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional layer filter when scanning live AutoCAD.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Optional floor label metadata when scanning live AutoCAD (e.g. `"Tầng 2"`).
    #[serde(default)]
    pub floor_label: Option<String>,
    /// Optional design option label when scanning live AutoCAD (e.g. `"PA1"`).
    #[serde(default)]
    pub option_label: Option<String>,
    /// Blind mode (strips room labels) when scanning live AutoCAD.
    #[serde(default)]
    pub blind_mode: bool,
    /// Strip block names in blind mode when scanning live AutoCAD.
    #[serde(default)]
    pub strip_block_names: bool,
    /// Subdivide open-plan bays by column grid when scanning live AutoCAD.
    #[serde(default)]
    pub subdivide_open_plan_by_columns: bool,
    /// Maximum entities to fetch when scanning live AutoCAD (default 20000).
    #[serde(default = "default_recognition_max_entities")]
    pub max_entities: usize,
    /// Maximum nested block expansion depth (1..=5, default 3) when scanning live AutoCAD.
    #[serde(default)]
    pub max_block_depth: Option<u8>,
    /// Maximum opening-to-room-boundary distance in mm (default 350.0).
    #[serde(default = "default_boundary_proximity_mm")]
    pub boundary_proximity_mm: f64,
    /// Set true ONLY if full cross-sheet dossier (elevations/sections/schedules) has already been verified.
    #[serde(default)]
    pub dossier_checked: bool,
}

/// Arguments for `evaluate_architectural_feasibility` (read-only fail-closed architectural pre-write gate).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvaluateArchitecturalFeasibilityArgs {
    /// Explicit user intent governing allowed actions. Allowed values:
    /// `"read_audit_only"`, `"fix_cad_error"`, `"add_secondary_function_same_room"`,
    /// `"split_enclosed_rooms"`, `"full_redesign"`.
    /// Missing or unknown values FAIL CLOSED (`USER_INTENT_MISSING_OR_UNKNOWN`, zero design proposals, `allow_write=false`).
    #[serde(default)]
    pub user_intent: Option<String>,
    /// Existing primary function of the room (e.g. `"bedroom"`, `"living"`, `"office"`, or `"unspecified"`).
    #[serde(default)]
    pub existing_room_function: Option<String>,
    /// Closed room boundary polygon as `[[x, y], ...]` in mm.
    pub room_polygon: Vec<[f64; 2]>,
    /// Host wall segments bordering the room (each with `id`, `segment: [[x1,y1],[x2,y2]]`,
    /// `wall_provenance: "verified_cad_wall_entity" | "derived_from_room_boundary"`,
    /// `structural_support_verified: bool`, and `source_handles`).
    #[serde(default)]
    pub host_solid_walls: Vec<serde_json::Value>,
    /// Host openings on the room boundary (from `normalize_plan_for_audit.normalized_scenario.accepted_openings`,
    /// preserving `kind`, `role`, `is_exterior`, `operable`, `provides_daylight`, `provides_ventilation`, `segment`, `source_handles`).
    #[serde(default)]
    pub host_openings: Vec<serde_json::Value>,
    /// Furniture/fixtures inside the room with expanded `visible_polygons` / `visible_segments` and `source_handles`.
    #[serde(default)]
    pub furniture: Vec<serde_json::Value>,
    /// Optional adjacent environmental features (balcony, courtyard, void, atrium, skylight) with provenance.
    #[serde(default)]
    pub environmental_features: Vec<serde_json::Value>,
    /// Optional scan completeness & evidence state (`openings_scan_status`, `unrecognized_wall_gaps_count`,
    /// `dossier_checked`, `boundary_verified`, `no_exterior_opening_verified`).
    #[serde(default)]
    pub scan_completeness: Option<serde_json::Value>,
    /// Optional explicit room boundary verification flag (overrides `scan_completeness.boundary_verified`).
    #[serde(default)]
    pub boundary_verified: Option<bool>,
    /// Optional partition wall proposal (`wall_axis_segment`, `wall_thickness_mm`, `door_opening_segment`,
    /// `door_spec`, `door_swing_target_point`, `secondary_space_function`, `pass_through_privacy_confirmed`,
    /// `max_functional_loss_ratio_pct`). Required only for `"partition_feasibility"` with split intents.
    #[serde(default)]
    pub proposal: Option<serde_json::Value>,
    /// Evaluation mode: `"partition_feasibility"` (default) or `"non_invasive_furniture_only"`.
    #[serde(default)]
    pub mode: Option<String>,
    /// Target non-invasive desk footprint `[width_mm, depth_mm]` (default `[1050.0, 550.0]`).
    #[serde(default)]
    pub target_desk_size_mm: Option<[f64; 2]>,
    /// Required ergonomic chair pull-out clearance depth in mm (default `750.0`).
    #[serde(default = "default_chair_clearance_mm")]
    pub chair_clearance_mm: f64,
    /// When true (default), rejects chair pull-out zones overlapping operable sliding/window glazing strips.
    #[serde(default = "default_true")]
    pub enforce_chair_glazing_clearance: bool,
}

/// Arguments for `export_takeoff_summary` (read-only source-traced architectural quantity takeoff summary).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportTakeoffSummaryArgs {
    /// Optional raw `recognize_architectural_plan` JSON report (either full tool response or inner `report` object).
    /// When omitted, the server runs a read-only live AutoCAD recognition scan in `window`.
    #[serde(default)]
    pub raw_plan: Option<serde_json::Value>,
    /// Optional 2D WCS bounding window when scanning live AutoCAD (`raw_plan` omitted).
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional layer filter when scanning live AutoCAD.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Optional floor label metadata when scanning live AutoCAD.
    #[serde(default)]
    pub floor_label: Option<String>,
    /// Optional option label metadata when scanning live AutoCAD.
    #[serde(default)]
    pub option_label: Option<String>,
    /// Blind mode (strips room labels) when scanning live AutoCAD.
    #[serde(default)]
    pub blind_mode: bool,
    /// Strip block names in blind mode when scanning live AutoCAD.
    #[serde(default)]
    pub strip_block_names: bool,
    /// Subdivide open-plan bays by column grid when scanning live AutoCAD.
    #[serde(default)]
    pub subdivide_open_plan_by_columns: bool,
    /// Maximum entities to fetch when scanning live AutoCAD (default 20000).
    #[serde(default = "default_recognition_max_entities")]
    pub max_entities: usize,
    /// Maximum nested block expansion depth (1..=5, default 3) when scanning live AutoCAD.
    #[serde(default)]
    pub max_block_depth: Option<u8>,
    /// Optional `space_id` filter (e.g. `"SP-06"`) to export rows linked to one target room while keeping full provenance.
    #[serde(default)]
    pub space_id_filter: Option<String>,
}

/// Arguments for `import_block_from_dwg` (browse external library DWG blocks or import 1..=20 blocks into the active drawing).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportBlockFromDwgArgs {
    /// Absolute path to an existing external `.dwg` or `.dwt` library file.
    pub source_dwg_path: String,
    /// When true, lists user blocks inside `source_dwg_path` (plus unit mismatch & suggested scale) without modifying the active drawing.
    #[serde(default)]
    pub list_only: bool,
    /// Optional case-insensitive substring filter used when `list_only=true`.
    #[serde(default)]
    pub filter: Option<String>,
    /// Maximum blocks returned when `list_only=true` (default 100, max 500).
    #[serde(default)]
    pub limit: Option<usize>,
    /// 1..=20 block names to import from `source_dwg_path` (required when `list_only=false`).
    #[serde(default)]
    pub block_names: Vec<String>,
    /// Optional prefix prepended to each imported block name.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Optional explicit mapping `source_block_name -> target_block_name`.
    #[serde(default)]
    pub rename_map: std::collections::BTreeMap<String, String>,
    /// When true, skips blocks whose target name already exists instead of failing.
    #[serde(default)]
    pub skip_existing: bool,
    /// When true, normalizes top-level entities inside newly imported blocks to layer `"0"` and color `ByLayer` (256).
    #[serde(default)]
    pub normalize_layers_to_zero: bool,
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Defaults to `true` (dry-run preview before importing into the active drawing).
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments for `validate_architectural_layout` (pre-write or active-drawing collision & hosting validator).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateArchitecturalLayoutArgs {
    /// Optional explicit pre-write layout (`walls`, `columns`, `openings`, `fixtures`, `room_tags`) to validate BEFORE drawing.
    #[serde(default)]
    pub proposed_layout: Option<recognition::ArchitecturalLayoutInput>,
    /// When true (and `proposed_layout` is omitted), scans and validates the live active AutoCAD drawing in `window`.
    #[serde(default)]
    pub from_active_drawing: bool,
    /// Optional 2D WCS window when `from_active_drawing=true`.
    #[serde(default)]
    pub window: Option<BoundingBox3D>,
    /// Optional layer filter when `from_active_drawing=true`.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Maximum entities to fetch when `from_active_drawing=true` (default 20000).
    #[serde(default = "default_recognition_max_entities")]
    pub max_entities: usize,
}

/// MCP Server handler exposing AutoCAD tools over stdio (or future remote transport).
#[derive(Clone)]
pub struct AutoCadMcpServer {
    service: AutoCadMcpService,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl AutoCadMcpServer {
    pub fn new(service: AutoCadMcpService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }

    pub fn service(&self) -> &AutoCadMcpService {
        &self.service
    }

    pub fn list_tool_names(&self) -> Vec<String> {
        self.tool_router
            .list_all()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect()
    }

    #[tool(
        name = "remote_status",
        description = "Check connection status, AutoCAD version, bridge version, permission mode, and active drawing count."
    )]
    async fn remote_status(&self) -> Result<Json<RemoteStatusResult>, ErrorData> {
        self.service
            .remote_status()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "drawing_info",
        description = "Read metadata for the active AutoCAD drawing including units, extents, UCS, revision, and drawing_token."
    )]
    async fn drawing_info(&self) -> Result<Json<DrawingInfo>, ErrorData> {
        self.service
            .drawing_info()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_open_drawings",
        description = "List all open drawings in the current AutoCAD session with active/read-only/modified status."
    )]
    async fn list_open_drawings(&self) -> Result<Json<OpenDrawingsResult>, ErrorData> {
        self.service
            .list_open_drawings()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "get_selection",
        description = "Read entities currently selected (PickFirst / implied selection) in the active AutoCAD drawing."
    )]
    async fn get_selection(&self) -> Result<Json<SelectionResult>, ErrorData> {
        self.service
            .get_selection()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "inspect_entities",
        description = "Inspect detailed geometry, layer, bounds, lock/Xref flags, and persistent IDs for specific DWG handles."
    )]
    async fn inspect_entities(
        &self,
        Parameters(args): Parameters<InspectEntitiesArgs>,
    ) -> Result<Json<InspectEntitiesResult>, ErrorData> {
        self.service
            .inspect_entities(args.handles)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "query_entities",
        description = "Query entities in the active drawing filtered by type, layer, 2D bounding window, space, limit, and offset."
    )]
    async fn query_entities(
        &self,
        Parameters(args): Parameters<QueryEntitiesArgs>,
    ) -> Result<Json<QueryEntitiesResult>, ErrorData> {
        self.service
            .query_entities(args.filter)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_layers",
        description = "List all layers in the active drawing with color, linetype, lineweight, on/off, frozen, locked, and Xref status."
    )]
    async fn list_layers(&self) -> Result<Json<LayersResult>, ErrorData> {
        self.service
            .list_layers()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_blocks",
        description = "List block definitions in the active drawing including attribute tags, nested blocks, Xref, and dynamic flags."
    )]
    async fn list_blocks(&self) -> Result<Json<BlocksResult>, ErrorData> {
        self.service
            .list_blocks()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_styles",
        description = "Read-only enumeration of active drawing TextStyles, DimStyles, TableStyles, and Linetypes including current active style flags."
    )]
    async fn list_styles(&self) -> Result<Json<ListStylesResult>, ErrorData> {
        self.service
            .list_styles()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "copy_entities",
        description = "Copy existing entities by DWG handle with displacement and optional target layer via the idempotent transactional pipeline (defaults to dry_run=true preview; preserves originals, remints KTS_DATA_ID to avoid duplicate IDs, reports source->new handle mapping, supports rollback)."
    )]
    async fn copy_entities(
        &self,
        Parameters(args): Parameters<CopyEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .copy_entities(
                args.drawing_token,
                args.copies,
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "mirror_entities",
        description = "Mirror existing entities across a 2D WCS axis via the idempotent transactional pipeline (defaults to dry_run=true preview, erase_source=false preserving originals, mirrtext=false keeping text readable, remints KTS_DATA_ID, reports handle mapping, supports rollback)."
    )]
    async fn mirror_entities(
        &self,
        Parameters(args): Parameters<MirrorEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .mirror_entities(
                args.drawing_token,
                args.mirrors,
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "array_entities",
        description = "Create independent non-associative rectangular or polar arrays of ModelSpace entities via the idempotent transactional pipeline (defaults to dry_run=true; preserves layer/color/block attributes/Vietnamese text, remints KTS_DATA_ID, avoids 360-deg overlap, hard-caps at 500 copies without truncation, verifies WCS positions, supports rollback)."
    )]
    async fn array_entities(
        &self,
        Parameters(args): Parameters<ArrayEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .array_entities(
                args.drawing_token,
                ArrayEntitiesSpec {
                    handles: args.handles,
                    pattern: args.pattern,
                    target_layer: args.target_layer,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_block_definition",
        description = "Create a new named AutoCAD block definition from ModelSpace handles with base_point, description, and optional attribute definitions (defaults to dry_run=true and keeps source entities unless replace_source_with_reference=true; rejects duplicate/invalid names, verifies post-exec state, and supports full rollback of definition and reference)."
    )]
    async fn create_block_definition(
        &self,
        Parameters(args): Parameters<CreateBlockDefinitionArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .create_block_definition(
                args.drawing_token,
                CreateBlockDefinitionSpec {
                    name: args.name,
                    source_handles: args.source_handles,
                    base_point: args.base_point,
                    description: args.description,
                    attribute_definitions: args.attribute_definitions,
                    replace_source_with_reference: args.replace_source_with_reference,
                    reference_layer: args.reference_layer,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "edit_block_definition",
        description = "Edit an existing user block definition (rename, description, replacement ModelSpace geometry, and/or attribute definitions) while preserving all existing BlockReferences' position/scale/rotation/layer/attribute values (defaults to dry_run=true reporting added/removed attribute tags and total affected refs across ModelSpace/layouts/nested blocks; requires confirm_high_risk when >50 refs affected; rejects Xref/anonymous/layout/dynamic/self-referencing blocks; full rollback of definition and references)."
    )]
    async fn edit_block_definition(
        &self,
        Parameters(args): Parameters<EditBlockDefinitionArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .edit_block_definition(
                args.drawing_token,
                EditBlockDefinitionSpec {
                    name: args.name,
                    new_name: args.new_name,
                    description: args.description,
                    replacement_handles: args.replacement_handles,
                    base_point: args.base_point,
                    attribute_definitions: args.attribute_definitions,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "apply_geometry_operation",
        description = "Preview-first transactional CAD geometry write-back reusing compute_geometry_operation for Offset (LINE/ARC/straight LWPOLYLINE), Trim (LINE in-place), Extend (LINE in-place), and Fillet (LINE+LINE radius>=0 in-place + optional tangent ARC). Preserves Handle/XDATA/KTS_DATA_ID on in-place edits, rejects out-of-scope bulge/ambiguous cases, and supports idempotent retry and rollback."
    )]
    async fn apply_geometry_operation(
        &self,
        Parameters(args): Parameters<ApplyGeometryOpArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .apply_geometry_operation(
                args.drawing_token,
                args.request,
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_lines",
        description = "Create 1..=500 LINE entities via the validated transactional pipeline (supports dry_run preview, idempotency_key retry safety, and rollback)."
    )]
    async fn create_lines(
        &self,
        Parameters(args): Parameters<CreateLinesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_lines",
                CadOperation::CreateLines { lines: args.lines },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_polylines",
        description = "Create 1..=500 LWPOLYLINE entities (open or closed, optional bulge/elevation) via the validated transactional pipeline."
    )]
    async fn create_polylines(
        &self,
        Parameters(args): Parameters<CreatePolylinesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_polylines",
                CadOperation::CreatePolylines {
                    polylines: args.polylines,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_circles",
        description = "Create 1..=500 CIRCLE entities via the validated transactional pipeline."
    )]
    async fn create_circles(
        &self,
        Parameters(args): Parameters<CreateCirclesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_circles",
                CadOperation::CreateCircles {
                    circles: args.circles,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "modify_entities",
        description = "Modify existing entities by DWG handle (layer, color, translate, rotate_z, scale, circle radius, closed flag, text_content, BlockReference attributes, and in-place Polyline move_vertices/set_vertices preserving Handle, XDATA, and KTS_DATA_ID). Refuses locked layers and Xrefs."
    )]
    async fn modify_entities(
        &self,
        Parameters(args): Parameters<ModifyEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct modify_entities",
                CadOperation::ModifyEntities {
                    modifications: args.modifications,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "delete_entities",
        description = "Delete existing entities by DWG handle inside a rollback-capable transaction. Refuses locked layers and Xrefs."
    )]
    async fn delete_entities(
        &self,
        Parameters(args): Parameters<DeleteEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct delete_entities",
                CadOperation::DeleteEntities {
                    handles: args.handles,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "plan_operations",
        description = "Stage 4-5: Inspect live drawing state, validate a batch of CAD operations, and return a deterministic plan_id and preview without mutating DWG."
    )]
    async fn plan_operations(
        &self,
        Parameters(args): Parameters<PlanOperationsArgs>,
    ) -> Result<Json<OperationPlan>, ErrorData> {
        self.service
            .plan_operations(args.drawing_token, args.description, args.operations)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "validate_operations",
        description = "Validate a plan_id or raw list of CAD operations against geometry, coordinate, locked-layer, and Xref safety rules."
    )]
    async fn validate_operations(
        &self,
        Parameters(args): Parameters<ValidateOperationsArgs>,
    ) -> Result<Json<ValidationReport>, ErrorData> {
        self.service
            .validate_operations_tool(args.plan_id, args.operations, args.check_live_drawing)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "execute_operations",
        description = "Stage 6-8: Atomically execute a validated plan_id inside an AutoCAD Transaction, re-read affected handles to verify actual state, and return an idempotent, rollback-capable report."
    )]
    async fn execute_operations(
        &self,
        Parameters(args): Parameters<ExecuteOperationsArgs>,
    ) -> Result<Json<ExecutionReport>, ErrorData> {
        self.service
            .execute_operations_idempotent(
                &args.plan_id,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "rollback_operations",
        description = "Atomically undo a previously executed batch by execution_id (detects ROLLBACK_CONFLICT if entities changed afterward unless force=true) and verify restoration."
    )]
    async fn rollback_operations(
        &self,
        Parameters(args): Parameters<RollbackOperationsArgs>,
    ) -> Result<Json<RollbackResult>, ErrorData> {
        self.service
            .rollback_operations(args.execution_id, args.drawing_token, args.force)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_arcs",
        description = "Create 1..=500 ARC entities via the validated transactional pipeline (supports dry_run and rollback)."
    )]
    async fn create_arcs(
        &self,
        Parameters(args): Parameters<CreateArcsArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_arcs",
                CadOperation::CreateArcs { arcs: args.arcs },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_splines",
        description = "Create 1..=500 SPLINE entities from fit points via the validated transactional pipeline."
    )]
    async fn create_splines(
        &self,
        Parameters(args): Parameters<CreateSplinesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_splines",
                CadOperation::CreateSplines {
                    splines: args.splines,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "measure_geometry",
        description = "Measure 2D/3D point distances, entity lengths/perimeters/areas (LINE, POLYLINE, CIRCLE, ARC, SPLINE, HATCH), and pairwise intersections."
    )]
    async fn measure_geometry(
        &self,
        Parameters(args): Parameters<MeasureGeometryArgs>,
    ) -> Result<Json<MeasureGeometryResult>, ErrorData> {
        self.service
            .measure_geometry(
                args.handles,
                args.point_a,
                args.point_b,
                args.compute_intersections,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "analyze_geometry_quality",
        description = "Run R-tree spatial topology and geometry QA audit across LINE and POLYLINE edges: duplicates, collinear overlaps, near-parallel misalignments, open endpoint gaps (filtered against door arcs & cross-layer false positives), non-zero Z (including BlockReferences), large coordinates, and closed-loop topology."
    )]
    async fn analyze_geometry_quality(
        &self,
        Parameters(args): Parameters<AnalyzeGeometryQualityArgs>,
    ) -> Result<Json<AnalyzeGeometryQualityResult>, ErrorData> {
        self.service
            .analyze_geometry_quality(
                args.layers,
                args.window,
                args.snap_tolerance,
                args.max_gap_distance,
                args.same_layer_gaps_only,
                args.expand_blocks,
                args.max_entities,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "spatial_query",
        description = "Execute 2D XY R-tree broad-phase + narrow-phase exact geometry window intersection and/or K-nearest neighbor queries against live AutoCAD entities (supports optional expand_blocks=true; Z is ignored for 2D XY indexing)."
    )]
    async fn spatial_query(
        &self,
        Parameters(args): Parameters<SpatialQueryArgs>,
    ) -> Result<Json<SpatialQueryResult>, ErrorData> {
        self.service
            .spatial_query(
                args.layers,
                args.window,
                args.nearest_point,
                args.nearest_k,
                args.exact_geometry_only,
                args.required_accuracy,
                args.expand_blocks,
                args.max_entities,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "compute_geometry_operation",
        description = "Pure deterministic Rust CAD calculation (offset, trim, extend, split, join) on live handles, returning ready-to-plan geometry specs without mutating AutoCAD."
    )]
    async fn compute_geometry_operation(
        &self,
        Parameters(args): Parameters<ComputeGeometryOpArgs>,
    ) -> Result<Json<GeometryOperationResult>, ErrorData> {
        self.service
            .compute_geometry_operation(args.request)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "assign_persistent_ids",
        description = "Assign durable KTS_DATA_ID UUIDs in AutoCAD ExtensionDictionary Xrecords (surviving SAVEAS/WBLOCK) and detect/remint duplicate IDs created by COPY/COPYCLIP/ARRAY/INSERT."
    )]
    async fn assign_persistent_ids(
        &self,
        Parameters(args): Parameters<AssignPersistentIdsArgs>,
    ) -> Result<Json<AssignPersistentIdsResult>, ErrorData> {
        self.service
            .assign_persistent_ids(
                args.handles,
                args.remint_duplicates,
                args.audit_all_model_space,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "inspect_block_definition",
        description = "Inspect internal geometry and text entities inside a BlockTableRecord by block_name (local coordinates) or by an inserted block_reference_handle (recursively transformed to WCS coordinates with VNI/TCVN3 text decoding)."
    )]
    async fn inspect_block_definition(
        &self,
        Parameters(args): Parameters<InspectBlockDefinitionArgs>,
    ) -> Result<Json<InspectBlockDefinitionResult>, ErrorData> {
        self.service
            .inspect_block_definition(
                args.block_name,
                args.block_reference_handle,
                args.max_depth,
                args.max_entities,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_layouts",
        description = "Enumerate all Model Space and Paper Space layouts (e.g., A000..A009, Layout1) including entity counts and Paper Space Viewport definitions."
    )]
    async fn list_layouts(&self) -> Result<Json<ListLayoutsResult>, ErrorData> {
        self.service
            .list_layouts()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "detect_drawing_clusters",
        description = "Spatially cluster ModelSpace entities into distinct floor-plan/sheet zones while ignoring infinite XLINEs and flagging stray outlier entities; returns bounding windows and decoded Vietnamese titles per cluster."
    )]
    async fn detect_drawing_clusters(
        &self,
        Parameters(args): Parameters<DetectDrawingClustersArgs>,
    ) -> Result<Json<DetectDrawingClustersResult>, ErrorData> {
        self.service
            .detect_drawing_clusters(
                args.cluster_gap_distance,
                args.min_cluster_entities,
                args.max_entities,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "save_drawing",
        description = "Safely save the active AutoCAD drawing to a new `.dwg` copy (`save_as_path`) or in-place (requires explicit `confirm_overwrite_source=true`)."
    )]
    async fn save_drawing(
        &self,
        Parameters(args): Parameters<SaveDrawingArgs>,
    ) -> Result<Json<SaveDrawingResult>, ErrorData> {
        self.service
            .save_drawing(args.save_as_path, args.confirm_overwrite_source)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_texts",
        description = "Create 1..=500 single-line DBText entities with style, height, rotation, alignment, and layer via the validated transactional pipeline (supports dry_run and rollback)."
    )]
    async fn create_texts(
        &self,
        Parameters(args): Parameters<CreateTextsArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_texts",
                CadOperation::CreateTexts { texts: args.texts },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_mtexts",
        description = "Create 1..=500 multi-line MText entities with style, height, width, rotation, attachment, and layer via the validated transactional pipeline."
    )]
    async fn create_mtexts(
        &self,
        Parameters(args): Parameters<CreateMTextsArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_mtexts",
                CadOperation::CreateMTexts {
                    mtexts: args.mtexts,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_hatches",
        description = "Create 1..=500 Hatch entities with pattern, scale, angle, outer/island boundary handles, and associative flag via the validated transactional pipeline."
    )]
    async fn create_hatches(
        &self,
        Parameters(args): Parameters<CreateHatchesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_hatches",
                CadOperation::CreateHatches {
                    hatches: args.hatches,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_dimensions",
        description = "Create 1..=500 linear or aligned Dimension entities reusing existing drawing DimStyles and deriving measurements from WCS geometry."
    )]
    async fn create_dimensions(
        &self,
        Parameters(args): Parameters<CreateDimensionsArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_dimensions",
                CadOperation::CreateDimensions {
                    dimensions: args.dimensions,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "insert_blocks",
        description = "Insert 1..=500 BlockReference instances from existing block definitions with insertion point, scale, rotation, attributes, layer, and idempotent retry safety."
    )]
    async fn insert_blocks(
        &self,
        Parameters(args): Parameters<InsertBlocksArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct insert_blocks",
                CadOperation::InsertBlocks {
                    blocks: args.blocks,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "manage_layers",
        description = "Create, modify, or rename specific non-Xref AutoCAD layers (rename updates LayerTableRecord across top-level and nested block entities, plus color, linetype, lineweight, on/off, frozen, locked, plottable) inside a rollback-capable transaction."
    )]
    async fn manage_layers(
        &self,
        Parameters(args): Parameters<ManageLayersArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct manage_layers",
                CadOperation::ManageLayers {
                    layers: args.layers,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "capture_view",
        description = "Export a direct PNG visual verification capture of a WCS window or drawing extents via native AutoCAD .NET plotting (read-only, zero command-line execution)."
    )]
    async fn capture_view(
        &self,
        Parameters(args): Parameters<CaptureViewArgs>,
    ) -> Result<Json<CaptureViewResult>, ErrorData> {
        self.service
            .capture_view(
                args.output_path,
                args.window,
                args.layout_name,
                args.width_px,
                args.height_px,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "plan_object_placement",
        description = "Read-only preview-first empty-zone, collision, and architectural sheet layout planner for CAD tables, existing table relocations, TEXT, MTEXT, DIM, symbols/blocks, and annotations. Enforces strict verified exclude_handles, fails closed on unmeasurable entities, recognizes floor plans/titles/scales on the sheet, prioritizes proximity to the matching floor plan, evaluates alignment/whitespace/reading order/text scale/balance, recommends a dedicated schedule sheet when needed, and previews architect-selectable candidate_zones without mutating the DWG."
    )]
    async fn plan_object_placement(
        &self,
        Parameters(args): Parameters<PlanObjectPlacementArgs>,
    ) -> Result<Json<crate::service::PlanObjectPlacementResult>, ErrorData> {
        self.service
            .plan_object_placement_with_layout(
                args.approved_zone,
                args.items,
                args.paper_margin_mm,
                args.sheet_scale,
                args.clearance,
                args.sheet_rotation_deg,
                args.owner_space,
                args.exclude_handles,
                args.target_floor,
                args.target_option,
                args.candidate_zones,
                args.preferred_zone_id,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_tables",
        description = "Create 1..=25 native AutoCAD AcDbTable entities via the validated transactional pipeline with mandatory placement_guard collision verification and rollback support. Defaults to dry_run=true (preview only); run plan_object_placement first and pass dry_run=false only after reviewing the safe location."
    )]
    async fn create_tables(
        &self,
        Parameters(args): Parameters<CreateTablesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_tables",
                CadOperation::CreateTables {
                    tables: args.tables,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "recognize_architectural_plan",
        description = "Read-only scoped architectural recognition & quantity takeoff engine: detects walls, columns, doors/windows, fixtures (including anonymous blocks & exploded polylines), room boundaries, Pass B blind nameless-room inference, explicit needs-confirmation items, and AcDbTable-ready payloads without mutating the DWG."
    )]
    async fn recognize_architectural_plan(
        &self,
        Parameters(args): Parameters<RecognizeArchitecturalPlanArgs>,
    ) -> Result<Json<RecognizeArchitecturalPlanResult>, ErrorData> {
        self.service
            .recognize_architectural_plan(
                args.window,
                args.layers,
                args.floor_label,
                args.option_label,
                args.blind_mode,
                args.strip_block_names,
                args.subdivide_open_plan_by_columns,
                args.max_entities,
                args.max_block_depth,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "plan_drawing_completion",
        description = "Read-only, preview-first, idempotent architectural completion planner requiring StableTargetId approvals (drawing + revision + handle + block_instance_path / boundary_hash — rejects bare OP-xx/SP-xx keys). Checks room-polygon containment first and falls back to native MLeader callouts with placement_guard when a room is too crowded."
    )]
    async fn plan_drawing_completion(
        &self,
        Parameters(args): Parameters<PlanDrawingCompletionArgs>,
    ) -> Result<Json<crate::service::PlanDrawingCompletionResult>, ErrorData> {
        self.service
            .plan_drawing_completion_with_tables(
                args.approved_zone,
                args.window,
                args.floor_label,
                args.option_label,
                args.include_review_overlay,
                args.approved_targets,
                args.approved_room_labels,
                args.approved_door_marks,
                args.approved_floor_levels,
                args.text_height_mm,
                args.paper_margin_mm,
                args.sheet_scale,
                args.subdivide_open_plan_by_columns,
                args.include_schedule_tables,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_mleaders",
        description = "Create 1..=500 native AutoCAD MLeader callout entities (arrow tip inside crowded room/object, landing MText verified collision-free via placement_guard) inside a rollback-capable transaction."
    )]
    async fn create_mleaders(
        &self,
        Parameters(args): Parameters<CreateMLeadersArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .run_direct_mutation_idempotent(
                args.drawing_token,
                "Direct create_mleaders",
                CadOperation::CreateMLeaders {
                    mleaders: args.mleaders,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "search_project_dossier",
        description = "P1 Read-only 7-stage architectural dossier search across all sheets in the active DWG plus optional read-only sibling reference DWGs (current entity -> same-plan peers -> other floors -> AcDbTable & exploded LINE+TEXT door schedules -> door details -> elevations/sections -> general project notes), returning P2 7-field claim assessments and door-schedule origin audits before concluding UNKNOWN."
    )]
    async fn search_project_dossier(
        &self,
        Parameters(args): Parameters<SearchProjectDossierArgs>,
    ) -> Result<Json<crate::service::SearchProjectDossierResult>, ErrorData> {
        self.service
            .search_project_dossier(
                args.active_window,
                args.target_floor,
                args.option_label,
                args.include_active_drawing,
                args.reference_dwg_paths,
                args.requested_mark_prefixes,
                args.max_items_per_drawing,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "normalize_plan_for_audit",
        description = "Read-only schema-preserving architectural plan adapter for a target space_id (works on either a live AutoCAD scan or a provided recognize_architectural_plan JSON). Preserves opening_kind, opening_role, closure_line, bounds, and CAD provenance handles without fabricating swing_door/0-deg/interior defaults; separates verified_cad_wall_entity from derived_from_room_boundary; audits every opening against wall barriers (opening_audit_ledger); and reports boundary_integrity_audit & scan_completeness."
    )]
    async fn normalize_plan_for_audit(
        &self,
        Parameters(args): Parameters<NormalizePlanForAuditArgs>,
    ) -> Result<Json<crate::service::NormalizePlanForAuditResult>, ErrorData> {
        self.service
            .normalize_plan_for_audit(
                args.space_id,
                args.raw_plan,
                args.window,
                args.layers,
                args.floor_label,
                args.option_label,
                args.blind_mode,
                args.strip_block_names,
                args.subdivide_open_plan_by_columns,
                args.max_entities,
                args.max_block_depth,
                args.boundary_proximity_mm,
                args.dossier_checked,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "evaluate_architectural_feasibility",
        description = "Read-only fail-closed architectural feasibility & pre-write guard (6 pillars: User Intent, Design Intent, Functional Area, Environmental Daylight/Ventilation/View with 4-state present/absent/unknown/not_checked, Furniture Planning, Minimal Intervention). Never mutates DWG; fails closed on missing/unknown user_intent, forbids unsolicited design proposals on read_audit_only/fix_cad_error, rejects derived-only wall support and unverified room/environmental data, and returns separated geometric_feasibility, design_proposal_allowed, and cad_write_allowed verdicts."
    )]
    async fn evaluate_architectural_feasibility(
        &self,
        Parameters(args): Parameters<EvaluateArchitecturalFeasibilityArgs>,
    ) -> Result<Json<crate::service::EvaluateArchitecturalFeasibilityResult>, ErrorData> {
        let mut scenario = serde_json::json!({
            "user_intent": args.user_intent,
            "existing_room_function": args.existing_room_function,
            "room_polygon": args.room_polygon,
            "host_solid_walls": args.host_solid_walls,
            "host_openings": args.host_openings,
            "furniture": args.furniture,
            "environmental_features": args.environmental_features,
        });
        if let Some(sc) = args.scan_completeness {
            scenario["scan_completeness"] = sc;
        }
        if let Some(bv) = args.boundary_verified {
            scenario["boundary_verified"] = serde_json::json!(bv);
        }
        if let Some(prop) = args.proposal {
            scenario["proposal"] = prop;
        }
        self.service
            .evaluate_architectural_feasibility(
                scenario,
                args.mode,
                args.target_desk_size_mm,
                Some(args.chair_clearance_mm),
                args.enforce_chair_glazing_clearance,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "export_takeoff_summary",
        description = "Read-only source-traced architectural takeoff packager (spaces, openings, walls, fixtures, needs_confirmation, and AcDbTable previews) callable on live AutoCAD or a provided recognize_architectural_plan report. Every row carries drawing_id, revision, CAD handle, block_instance_path, measurement_kind, and verification_status with boq_release_allowed=false and approved_model=0 until architect sign-off."
    )]
    async fn export_takeoff_summary(
        &self,
        Parameters(args): Parameters<ExportTakeoffSummaryArgs>,
    ) -> Result<Json<crate::service::ExportTakeoffSummaryResult>, ErrorData> {
        self.service
            .export_takeoff_summary(
                args.raw_plan,
                args.window,
                args.layers,
                args.floor_label,
                args.option_label,
                args.blind_mode,
                args.strip_block_names,
                args.subdivide_open_plan_by_columns,
                args.max_entities,
                args.max_block_depth,
                args.space_id_filter,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "import_block_from_dwg",
        description = "Inspect (`list_only=true`, read-only with unit mismatch & suggested scale) or import 1..=20 named block definitions from an external DWG/DWT library file into the active drawing via WblockCloneObjects (defaults to dry_run=true; rejects overwrite unless skip_existing=true or rename_map/prefix; supports optional normalize_layers_to_zero and full rollback)."
    )]
    async fn import_block_from_dwg(
        &self,
        Parameters(args): Parameters<ImportBlockFromDwgArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        if args.list_only {
            let res = self
                .service
                .inspect_external_dwg_blocks(args.source_dwg_path, args.filter, args.limit)
                .await
                .map_err(to_mcp_error)?;
            return Ok(Json(res));
        }
        let outcome = self
            .service
            .import_block_from_dwg(
                args.drawing_token,
                ImportBlockFromDwgSpec {
                    source_dwg_path: args.source_dwg_path,
                    block_names: args.block_names,
                    prefix: args.prefix,
                    rename_map: args.rename_map,
                    skip_existing: args.skip_existing,
                    normalize_layers_to_zero: args.normalize_layers_to_zero,
                },
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map_err(to_mcp_error)?;
        let val = serde_json::to_value(outcome)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(val))
    }

    #[tool(
        name = "validate_architectural_layout",
        description = "Read-only pre-write & active-drawing architectural layout collision gate. Detects FIXTURE_OVERLAP (e.g. lavabo overlapping shower while allowing sink/cooktop inside kitchen casework), FIXTURE_WALL_COLLISION, DOOR_SWING_COLLISION (exact circular swing sector vs fixtures/walls), UNHOSTED_OPENING (floating door/window jambs), and ROOM_TAG_CLASH. Returns PASS or BLOCKED with exact locations and handles."
    )]
    async fn validate_architectural_layout(
        &self,
        Parameters(args): Parameters<ValidateArchitecturalLayoutArgs>,
    ) -> Result<Json<recognition::ArchitecturalLayoutValidationReport>, ErrorData> {
        self.service
            .validate_architectural_layout_tool(
                args.proposed_layout,
                args.from_active_drawing,
                args.window,
                args.layers,
                args.max_entities,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_wall_chain",
        description = "Architectural BIM wall-chain generator (preview-first dry_run=true). Converts centerline or face-aligned points into clean closed LWPOLYLINE wall solids with analytical miter/bevel corners (auto-routes >=180mm to A-WALL and <180mm to A-WALL-PRTN) with full idempotency and rollback."
    )]
    async fn create_wall_chain(
        &self,
        Parameters(args): Parameters<CreateWallChainArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        self.service
            .create_wall_chain(
                args.drawing_token,
                args.points,
                args.thickness_mm,
                args.alignment,
                args.closed,
                args.layer,
                args.miter_limit,
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "place_opening_in_wall",
        description = "Architectural wall-cutting & hosted opening placement tool (preview-first dry_run=true). Atomically splits an existing closed rectangular LWPOLYLINE wall at any rotation angle into closed left/right wall piers, inserts a hosted door/sliding_door/window/cased_opening (or aligned library block) on BIM layers (A-DOOR/A-DOOR-SWNG/A-GLAZ) with optional mark tag, and supports 1-click full rollback restoring the original unbroken wall."
    )]
    async fn place_opening_in_wall(
        &self,
        Parameters(args): Parameters<PlaceOpeningInWallArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        self.service
            .place_opening_in_wall(
                args.drawing_token,
                args.wall_handle,
                args.offset_along_wall_mm,
                args.offset_mode,
                args.opening_width_mm,
                args.opening_kind,
                args.swing_side,
                args.hinge_end,
                args.block_name,
                args.block_nominal_width_mm,
                args.mark,
                args.min_pier_mm,
                args.dry_run,
                args.confirm_high_risk,
                args.idempotency_key,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for AutoCadMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "mcp-autocad",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "MCP_AutoCAD (KTS Data) connects AI assistants to Autodesk AutoCAD. \
                 Always inspect the active drawing first (`remote_status`, `drawing_info`) \
                 and use `plan_operations` -> `execute_operations` (or `dry_run: true`) for safe, \
                 verified, rollback-capable CAD edits.",
            )
    }
}
