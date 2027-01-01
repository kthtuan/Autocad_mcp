use project_schema::{BoundingBox3D, CadUnit, Point3D, StableTargetId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Input options controlling scoped architectural recognition and Pass A / Pass B blinding.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognitionOptions {
    #[serde(default)]
    pub source_drawing_name: String,
    #[serde(default)]
    pub drawing_id: String,
    #[serde(default)]
    pub drawing_revision: String,
    #[serde(default)]
    pub floor_label: String,
    #[serde(default)]
    pub option_label: String,
    #[serde(default = "default_mm")]
    pub units: CadUnit,
    #[serde(default)]
    pub scope_window: Option<BoundingBox3D>,
    /// Pass B mode: strips ALL text, MText, MLeader, Table text, and BlockReference attributes before recognition.
    #[serde(default)]
    pub blind_mode: bool,
    /// Strict stress test: also anonymizes all block names in addition to stripping all text/attributes.
    #[serde(default)]
    pub strip_block_names: bool,
    /// When true (default), subdivides large continuous open-plan interiors along structural column bays
    /// and flags those virtual boundaries for architect confirmation.
    #[serde(default = "default_true")]
    pub subdivide_open_plan_by_columns: bool,
}

fn default_mm() -> CadUnit {
    CadUnit::Millimeters
}

fn default_true() -> bool {
    true
}

impl Default for RecognitionOptions {
    fn default() -> Self {
        Self {
            source_drawing_name: String::new(),
            drawing_id: String::new(),
            drawing_revision: String::new(),
            floor_label: String::new(),
            option_label: String::new(),
            units: CadUnit::Millimeters,
            scope_window: None,
            blind_mode: false,
            strip_block_names: false,
            subdivide_open_plan_by_columns: true,
        }
    }
}

/// Traceable provenance link back to the source DWG entity and nested block/Xref path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProvenanceRef {
    pub handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_entity_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_instance_path: Vec<String>,
    pub layer: String,
    #[serde(default)]
    pub is_from_xref: bool,
}

/// Statistics proving what text/attribute inputs were stripped in Pass B (`blind_mode = true`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct BlindFilterStats {
    pub blind_mode_active: bool,
    pub block_names_stripped: bool,
    pub stripped_text_entities: usize,
    pub stripped_block_attributes: usize,
    pub stripped_leader_texts: usize,
    pub stripped_table_cells: usize,
}

/// Explicit distinction between directly measured CAD vector quantities and inferred/clamped/grid estimates.
/// Any quantity relying on heuristic clamping, fallback bounds, or missing 2D dimensions MUST NOT use `DirectMeasurement`.
/// Missing fields in deserialized payloads MUST default to `Unknown` (never silently `DirectMeasurement`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementKind {
    /// Measured directly from exact CAD vector vertices/primitives without clamping, AABB fallback, or assumption.
    DirectMeasurement,
    /// Inferred or clamped using a heuristic rule (e.g. open wall polyline thickness clamped to 100..300 mm,
    /// non-uniform stepped cross-section, AABB fallback without expanded children, or arc-radius width substitution) — NEVER eligible as DirectMeasurement.
    HeuristicEstimate,
    /// Estimated via 2D rasterized flood-fill grid (e.g. 25 mm resolution) — NEVER DirectMeasurement.
    GridEstimate,
    /// Estimated across an open-plan virtual line or semi-open exterior boundary — NEVER DirectMeasurement.
    OpenBoundaryEstimate,
    /// Source measurement kind is missing, unverified, or excluded due to conflict/duplication — NEVER eligible for confirmed totals.
    Unknown,
}

fn default_unknown_measurement() -> MeasurementKind {
    MeasurementKind::Unknown
}

fn default_raw_layer() -> project_schema::DataLayerKind {
    project_schema::DataLayerKind::RawModel
}

fn default_grid_estimate() -> MeasurementKind {
    MeasurementKind::GridEstimate
}

/// Traceable reference to an exact geometric edge/segment contributing to a recognized wall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WallSegmentRef {
    pub handle: String,
    pub segment_index: usize,
    pub layer: String,
    #[serde(default)]
    pub elevation_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_instance_path: Vec<String>,
}

/// Per-attribute measurement provenance for walls so footprint area, length, thickness, and height are never conflated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WallAttributeMeasurements {
    #[serde(default = "default_unknown_measurement")]
    pub footprint_area: MeasurementKind,
    #[serde(default = "default_unknown_measurement")]
    pub length: MeasurementKind,
    #[serde(default = "default_unknown_measurement")]
    pub thickness: MeasurementKind,
    #[serde(default = "default_unknown_measurement")]
    pub height: MeasurementKind,
}

impl Default for WallAttributeMeasurements {
    fn default() -> Self {
        Self {
            footprint_area: MeasurementKind::Unknown,
            length: MeasurementKind::Unknown,
            thickness: MeasurementKind::Unknown,
            height: MeasurementKind::Unknown,
        }
    }
}

/// Geometric overlap / deduplication status for a wall segment within its scope & elevation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallOverlapStatus {
    Unique,
    ExactDuplicateExcluded,
    OverlapConflictNeedsReview,
}

fn default_wall_overlap_unique() -> WallOverlapStatus {
    WallOverlapStatus::Unique
}

/// Architectural taxonomy separating enclosed rooms from functional zones, balconies, stair voids,
/// double-height voids (`thong_tang`), skylights (`gieng_troi`), open voids (`khoang_trong`),
/// glass roofs (`mai_kinh`), built-in fixtures (wardrobes/cabinets — NEVER counted as rooms),
/// and merged conflict regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpaceCategory {
    Room,
    FunctionalZone,
    BalconyTerrace,
    StairVoid,
    Void,
    SkylightVoid,
    OpenVoid,
    GlassRoof,
    BuiltInFixture,
    MergedNeedsReview,
}

fn default_space_category() -> SpaceCategory {
    SpaceCategory::Room
}

/// Recognized structural column (e.g. 200x200 RC column, including anonymous blocks).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedColumn {
    pub column_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub center: Point3D,
    pub bounds: BoundingBox3D,
    pub width_mm: f64,
    pub depth_mm: f64,
    pub area_m2: f64,
    #[serde(default = "default_unknown_measurement")]
    pub measurement_kind: MeasurementKind,
    pub evidence: Vec<String>,
    pub provenance: ProvenanceRef,
    /// Model confidence in [0.0, 1.0] (distinct from measured accuracy against ground truth).
    pub confidence: f64,
}

/// Recognized cut wall segment (height and volume intentionally left None unless present in source).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedWall {
    pub wall_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub bounds: BoundingBox3D,
    /// Elevation (Z coordinate in mm) used to distinguish stacked floors/levels cleanly.
    #[serde(default)]
    pub elevation_mm: f64,
    /// Exact 2D wall strip footprint polygon in WCS (mm) for overlap detection & geometric verification.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footprint_polygon: Vec<Point3D>,
    pub length_mm: f64,
    pub thickness_mm: f64,
    pub footprint_area_m2: f64,
    #[serde(default = "default_unknown_measurement")]
    pub measurement_kind: MeasurementKind,
    #[serde(default)]
    pub attribute_measurements: WallAttributeMeasurements,
    #[serde(default = "default_wall_overlap_unique")]
    pub overlap_status: WallOverlapStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of_wall_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicting_wall_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_m3: Option<f64>,
    pub evidence: Vec<String>,
    pub provenance: ProvenanceRef,
    /// All contributing CAD segment handles & segment indices (never truncated to a single handle).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_segment_refs: Vec<WallSegmentRef>,
    pub confidence: f64,
    #[serde(default)]
    pub uncertainties: Vec<String>,
}

/// Opening classification distinguishing doors, windows, fixed glazing partitions, and rough opening candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningKind {
    SingleSwingDoor,
    DoubleSwingDoor,
    SlidingOrFoldingDoor,
    Window,
    GlazingPartition,
    UnclassifiedOpening,
}

/// P0.2 / P0.5.3: Separated door/window geometric measurements so swing-arc bounding depth,
/// face-mounted rail width, floating sliding arrows, or host wall thickness are NEVER conflated
/// with structural frame depth or clear masonry opening width.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DoorMetrics {
    /// Structural masonry/wall opening width between wall jambs (mm), when directly measurable from wall faces or outer jambs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_width_mm: Option<f64>,
    /// Explicit rough masonry opening width alias (mm) separated from clear/leaf/block bbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rough_opening_width_mm: Option<f64>,
    /// Net clear passage width (mm) between inner jambs / clear leaf opening (None when frame/jamb detail is absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_width_mm: Option<f64>,
    /// Door leaf width (mm) measured from swing arc radius / leaf line / sliding leaf panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_width_mm: Option<f64>,
    /// Structural outer frame width (mm) when directly measurable from jamb profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_width_mm: Option<f64>,
    /// Structural door/window frame depth directly measured from jamb/frame geometry (mm) —
    /// NEVER populated from swing-arc bounding box, floating arrows, or host wall thickness!
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_depth_mm: Option<f64>,
    /// Touching host wall thickness (mm) recorded separately for architectural reference without overwriting `frame_depth_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_wall_thickness_mm: Option<f64>,
    /// Raw block oriented bounding box long span (mm), kept explicitly separate from opening/clear width.
    pub block_bbox_width_mm: f64,
    /// Raw block oriented bounding box short span (mm), kept explicitly separate from `frame_depth_mm`.
    pub block_bbox_depth_mm: f64,
    /// Swing arc sweep depth / envelope (mm) recorded separately for swing doors (None for sliders/windows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swing_envelope_mm: Option<f64>,
    /// Short audit note documenting how each metric was obtained or why an attribute was left `None`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub metric_basis: String,
}

/// Alpha.12 P0.2: Canonical door/window assembly specification separating leaf count,
/// operation mode, fixed glazing / sidelights, overall vs operable dimensions, sill height,
/// fire rating, and internal contradiction checks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DoorAssemblySpec {
    /// `"single_swing_door"` | `"double_swing_door"` | `"four_leaf_door"` | `"sliding_door"` |
    /// `"folding_door"` | `"door_with_fixed_sidelight"` | `"window"` | `"curtain_wall_or_glazing"` |
    /// `"roller_shutter"` | `"rough_opening"`
    #[serde(default)]
    pub assembly_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_count: Option<u8>,
    /// `"swing"` | `"sliding"` | `"folding"` | `"fixed"` | `"swing_plus_fixed"` | `"sliding_plus_fixed"` | `"roller"` | `"unknown"`
    #[serde(default)]
    pub operation_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_fixed_glazing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_glazing_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operable_leaf_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire_rated: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contradictions: Vec<String>,
}

/// Alpha.12 P0.4: Single building-typology & room-function plausibility finding for a fixture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FixturePlausibilityFinding {
    pub fixture_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub fixture_category: String,
    pub space_function: String,
    pub severity: String,
    pub code: String,
    pub reason: String,
}

/// Alpha.12 P0.4: Typology-aware plausibility audit (flags anomalies without mutating room functions).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FixturePlausibilityAudit {
    /// `"commercial_office"` | `"residential_villa_or_house"` | `"apartment"` | `"mixed_or_unknown"`
    pub building_typology: String,
    pub checked_fixture_count: usize,
    pub anomaly_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<FixturePlausibilityFinding>,
}

/// Alpha.12 P3: Unified collision audit across room labels, MLeaders, door marks, floor levels, and tables.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BatchCollisionAudit {
    pub total_planned_items: usize,
    pub room_labels_inside_polygon: usize,
    pub mleader_callouts: usize,
    pub schedule_tables_placed: usize,
    pub unplaceable_count: usize,
    pub obstacle_collisions: usize,
    pub inter_annotation_collisions: usize,
    pub leader_dim_text_crossings: usize,
    pub min_clearance_mm: f64,
    pub all_clear: bool,
}

/// Recognized door, window, glazing partition, or rough opening candidate with stable target ID & provenance.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedOpening {
    pub opening_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub opening_kind: OpeningKind,
    /// Explicit architectural role separating `"door"`, `"window"`, `"glazing_partition"`, and `"rough_opening_candidate"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub opening_role: String,
    pub center: Point3D,
    pub bounds: BoundingBox3D,
    /// Canonical primary width (mm): equals `opening_width_mm` when resolved from wall/jamb geometry, else `leaf_width_mm` or `block_bbox_width_mm`.
    pub width_mm: f64,
    /// Canonical frame/jamb depth (mm): equals `frame_depth_mm` when verified (0.0 when unknown — check `door_metrics.frame_depth_mm`!).
    pub depth_mm: f64,
    /// P0.2: Strictly separated opening, clear, leaf, frame depth, and raw block bounding-box measurements.
    #[serde(default)]
    pub door_metrics: DoorMetrics,
    /// Alpha.12 P0.2: Standardized door/window assembly spec (leaf count, operation, fixed glazing, contradictions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_assembly: Option<DoorAssemblySpec>,
    #[serde(default = "default_unknown_measurement")]
    pub measurement_kind: MeasurementKind,
    /// Exact oriented closure centerline `(p1, p2)` in WCS (mm) derived from true geometry/OBB,
    /// allowing rotated openings (e.g. 45° sliding doors) to seal room shells accurately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_line: Option<(Point3D, Point3D)>,
    #[serde(default)]
    pub adjacent_space_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
    /// Extracted project door/window type mark (e.g. `"Đ4"`, `"D2"`, `"CĐ-01"`, `"VK8"`, `"S1"`), strictly distinct from `opening_id` (`"OP-01"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_mark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark_source_handle: Option<String>,
    /// `"matched"` | `"conflict"` | `"missing"` | `"unknown_width_only"`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mark_status: String,
    /// Standardized evidence codes (`"paired_break"`, `"jambs"`, `"leaf_and_swing"`, `"direct_mark"`, `"schedule_match"`, `"width_only"`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_codes: Vec<String>,
    /// True when detected from a rough paired wall-face break without a physical door block or swing arc.
    #[serde(default)]
    pub is_rough_candidate: bool,
    pub evidence: Vec<String>,
    pub provenance: ProvenanceRef,
    pub confidence: f64,
    #[serde(default)]
    pub uncertainties: Vec<String>,
}

/// Architectural fixture / furniture / circulation equipment category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FixtureCategory {
    Staircase,
    Elevator,
    Toilet,
    Lavabo,
    SanitarySet,
    ShowerOrBathtub,
    Cooktop,
    KitchenSink,
    KitchenCounter,
    Refrigerator,
    SofaSet,
    DiningSet,
    Bed,
    WardrobeOrCabinet,
    TvUnit,
    DeskOrStudy,
    WashingMachine,
    GreeneryOrCourt,
    UnclassifiedFixture,
}

/// Recognized fixture, furniture, or vertical circulation element.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedFixture {
    pub fixture_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub category: FixtureCategory,
    pub label: String,
    pub center: Point3D,
    pub bounds: BoundingBox3D,
    pub width_mm: f64,
    pub depth_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// Explicitly records whether recognition relied purely on geometry or also block/layer hints.
    pub detection_basis: String,
    pub evidence: Vec<String>,
    pub provenance: ProvenanceRef,
    pub confidence: f64,
    pub needs_confirmation: bool,
}

/// Whether a space boundary is enclosed by physical walls/doors, semi-open along an exterior edge,
/// or subdivided across an open-plan bay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpaceBoundaryKind {
    WallEnclosed,
    OpenPlanBaySubdivision,
    SemiOpenBoundary,
}

/// Recognized architectural space / room with traceable boundary, taxonomy, measurement kind,
/// evidence, conflict flags, confidence, and uncertainties.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedSpace {
    pub space_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub floor_label: String,
    pub option_label: String,
    #[serde(default = "default_space_category")]
    pub space_category: SpaceCategory,
    /// True outer boundary polygon traced in CCW order (WCS mm), with collinear points simplified cleanly.
    pub boundary_polygon: Vec<Point3D>,
    /// Any interior hole polygons (e.g. isolated column/wall islands inside the space) in CW order (WCS mm).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boundary_holes: Vec<Vec<Point3D>>,
    /// Deterministic checksum of `boundary_polygon` + `boundary_holes` so geometry edits invalidate stale approvals.
    #[serde(default)]
    pub boundary_hash: String,
    pub bounds: BoundingBox3D,
    pub boundary_kind: SpaceBoundaryKind,
    /// Alpha.12 P0.6: Explicit architectural boundary taxonomy (`physical_room`, `functional_zone`,
    /// `continuous_circulation`, `exterior_space`, `vertical_void_shaft`, `technical_shaft`, `planter_box`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub space_boundary_kind: String,
    #[serde(default = "default_grid_estimate")]
    pub measurement_kind: MeasurementKind,
    /// Adaptive flood-fill grid cell size (mm) when `measurement_kind == GridEstimate`; `None` if not grid-derived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_cell_mm: Option<f64>,
    /// Reported zone area (m²), mathematically consistent with `polygon_area_m2` (within 0.01 m² rounding).
    pub area_m2: f64,
    /// Exact net shoelace area (m²) computed directly from `boundary_polygon` minus `boundary_holes`.
    #[serde(default)]
    pub polygon_area_m2: f64,
    pub perimeter_m: f64,
    pub measurement_rule: String,
    /// Existing room label read from drawing text/attributes (always `None` in Pass B blind mode!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_name: Option<String>,
    /// P0.3: Specific numbered/unique room code when explicitly present on plan or verified geometrically (e.g. `"WC 03"`, `"WC 04"`, `"WC 05"`).
    /// Distinct from `proposed_function_code` (`"wc"`), so multiple WCs on one floor are never conflated!
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_code: Option<String>,
    /// P0.3: Geometric & spatial disambiguation signature (`"3.20m2|1600x2000mm|fx=toilet+lavabo+shower|pos=L-mid"`)
    /// enabling deterministic differentiation between rooms sharing the same function (e.g. `WC03`, `WC04`, `WC05`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub disambiguation_signature: String,
    /// Human-readable proposed architectural function (or `"Chưa xác định"` / `"Vùng gộp / cần kiểm tra"`).
    pub proposed_function: String,
    /// Canonical machine-readable function code (`phong_khach`, `bep_an`, `wc`, `phong_ngu`, `vung_gop_can_kiem_tra`, `chua_xac_dinh`, ...).
    pub proposed_function_code: String,
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflict_evidences: Vec<String>,
    pub source_handles: Vec<String>,
    pub source_refs: Vec<ProvenanceRef>,
    #[serde(default)]
    pub contained_fixture_ids: Vec<String>,
    #[serde(default)]
    pub adjacent_opening_ids: Vec<String>,
    #[serde(default)]
    pub adjacent_space_ids: Vec<String>,
    /// Model confidence in [0.0, 1.0] — explicitly distinct from verified ground-truth accuracy.
    pub confidence: f64,
    #[serde(default)]
    pub uncertainties: Vec<String>,
    pub needs_confirmation: bool,
    pub confirmation_status: String,
    /// Linked floor level in meters (e.g. `0.0`, `3.7`, `3.0`) ONLY when an explicit level datum/note is found inside the space. Never populated from 2D `Entity.Z`!
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_level_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_level_raw: Option<String>,
    /// `"finished_floor"` | `"structural_slab"` | `"unspecified_surface"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_level_surface: Option<String>,
    /// `"verified_note"` | `"conflict"` | `"unknown_missing_datum"`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub floor_level_status: String,
}

/// Explicit item requiring architect review before using in formal BOQ/takeoff.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NeedsConfirmationItem {
    pub item_id: String,
    pub category: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    pub message: String,
    #[serde(default)]
    pub source_handles: Vec<String>,
}

/// Ready-to-insert table payload compatible with native AutoCAD `create_tables` (`AcDbTable`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffTablePayload {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Recommended per-column alignments (`"center"`, `"left"`, `"right"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_alignments: Vec<String>,
    /// Recommended content-aware column widths (in mm at 1:100 sheet scale; adjust to sheet text_height).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_column_widths: Vec<f64>,
}

/// L01: Collinear micro-gap along a wall face (e.g. `5.001 mm` break on outer face while inner face is continuous).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WallMicroGap {
    pub gap_id: String,
    pub handle_a: String,
    pub handle_b: String,
    pub point_a: Point3D,
    pub point_b: Point3D,
    pub gap_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opposite_continuous_handle: Option<String>,
    pub conflict: bool,
    pub competing_interpretations: Vec<String>,
}

/// L01: Standalone single stroke lacking sufficient evidence to classify as a wall, column, or door.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnclassifiedStroke {
    pub stroke_id: String,
    pub handle: String,
    pub layer: String,
    pub start: Point3D,
    pub end: Point3D,
    pub length_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nearest_wall_clearances_mm: Vec<f64>,
    pub status: String,
    pub competing_interpretations: Vec<String>,
}

/// Conditional zone inside a virtual closure scenario (`approved_for_boq` is always `false`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VirtualScenarioZone {
    pub zone_id: String,
    pub area_m2: f64,
    pub perimeter_m: f64,
    pub boundary_polygon: Vec<Point3D>,
}

/// L01: Mutually exclusive virtual closure scenario for rough plans with unconfirmed openings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VirtualClosureScenario {
    pub scenario_id: String,
    pub description: String,
    pub virtual_closures_applied: Vec<(Point3D, Point3D)>,
    pub zones: Vec<VirtualScenarioZone>,
    pub total_conditional_area_m2: f64,
    pub approved_for_boq: bool,
    pub mutually_exclusive: bool,
}

/// L02: Extracted door/window/glazing tag callout on the plan (preserving Vietnamese `D` vs `Đ`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedDoorTag {
    pub tag_id: String,
    /// Exact normalized mark preserving `D` vs `Đ` (e.g. `"Đ4"`, `"D2"`, `"VK8"`, `"CĐ-01"`, `"S1"`).
    pub raw_mark: String,
    /// Tag family (`"door"`, `"window"`, `"glazing_partition"`, `"other"`).
    pub tag_family: String,
    pub position: Point3D,
    pub source_handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_opening_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_to_opening_mm: Option<f64>,
    /// `"matched"` | `"orphan"` | `"duplicate_conflict"`
    pub status: String,
}

/// L02: Reconciliation between physical plan openings, plan door tags, and any schedule `AcDbTable`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DoorScheduleReconciliation {
    pub total_openings: usize,
    pub rough_candidate_openings: usize,
    pub tagged_openings: usize,
    pub missing_mark_opening_ids: Vec<String>,
    pub orphan_tag_ids: Vec<String>,
    pub conflicting_marks: Vec<String>,
    pub schedule_table_found: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_table_handles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_matched_marks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_missing_on_plan: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_unlisted_in_schedule: Vec<String>,
}

/// L03: Summary audit of room labels vs geometric/fixture evidence.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RoomLabelAuditSummary {
    pub total_spaces: usize,
    pub labeled_and_consistent_ids: Vec<String>,
    pub inferred_without_label_ids: Vec<String>,
    pub merged_or_conflicting_ids: Vec<String>,
    pub undetermined_space_ids: Vec<String>,
}

/// L04: Recognized architectural floor level annotation (`±0.000`, `+3.700`, `NT ±0.000`, ...).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognizedFloorLevel {
    pub level_id: String,
    pub raw_text: String,
    pub elevation_m: f64,
    /// `"finished_floor"` (`NT`/`FFL`) | `"structural_slab"` (`KC`/`SSL`) | `"unspecified_surface"`
    pub surface_kind: String,
    pub position: Point3D,
    pub source_handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_space_id: Option<String>,
    pub conflict: bool,
}

/// L04: Floor level audit enforcing that 2D `Entity.Z` never substitutes for a level datum.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct FloorLevelAuditSummary {
    pub entity_z_used_as_floor_level: bool,
    pub level_annotations_found: usize,
    pub spaces_with_verified_level: Vec<String>,
    pub spaces_with_conflicting_levels: Vec<String>,
    pub spaces_missing_level: Vec<String>,
}

/// P0: Paired wall-face break rejected as a false gap (e.g. overlapping an existing physical door/window
/// block or spanned by a solid wall stub), kept transparently out of `openings[]`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RejectedFalseGap {
    pub gap_id: String,
    pub handles: Vec<String>,
    pub center: Point3D,
    pub width_mm: f64,
    pub reason: String,
}

/// P3 (L05): Single-line schematic wall drawn without double-line thickness (`thickness_mm = None`,
/// `measurement_kind = HeuristicEstimate`, never eligible for formal masonry BOQ).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SingleLineWallCandidate {
    pub wall_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub handle: String,
    pub layer: String,
    pub start: Point3D,
    pub end: Point3D,
    pub length_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<f64>,
    #[serde(default = "default_unknown_measurement")]
    pub measurement_kind: MeasurementKind,
}

/// P0: Detected X-crossed architectural void / double-height opening (`"THÔNG TẦNG"` / shaft)
/// formed by intersecting diagonal lines across a bay.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrossedVoidBay {
    pub void_id: String,
    pub diagonal_handles: Vec<String>,
    pub bounds: BoundingBox3D,
    pub area_m2: f64,
    /// Exact X-cross intersection center (mm) for true polygon containment checks (prevents AABB false hits on adjacent curved slabs!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<Point3D>,
    /// Exact diagonal line segments `[(a1, b1), (a2, b2)]` in mm.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagonal_segments: Vec<(Point3D, Point3D)>,
}

/// P0: Architect-approved completion target strictly bound to a `StableTargetId`
/// (drawing + revision + handle + block_instance_path / boundary_hash — NEVER bare `OP-xx`/`SP-xx`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ApprovedCompletionTarget {
    pub target_id: StableTargetId,
    /// `"room_label"` | `"door_mark"` | `"floor_level_note"`
    pub kind: String,
    /// Verified approved annotation string (e.g. `"Phòng vệ sinh (WC)"`, `"D5"`, `"NT +3.000"`).
    pub value: String,
}

/// P0.1: Semantic compatibility audit between an approved annotation text and the live target space/opening.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SemanticCompatibilityReport {
    pub target_id: String,
    pub target_kind: String,
    pub approved_text: String,
    pub detected_category: String,
    pub detected_function_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contained_fixtures: Vec<String>,
    pub compatible: bool,
    pub severity: String,
    pub reason: String,
}

/// P0.1: Audit of an MLeader path (`arrow_point -> dogleg_point -> text_position`) against DIM, TEXT, symbols & geometry.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LeaderPathAudit {
    pub arrow_point: Point3D,
    pub dogleg_point: Point3D,
    pub text_position: Point3D,
    pub leader_length_mm: f64,
    pub dim_text_symbol_crossings: usize,
    pub architectural_crossings: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crossed_handles: Vec<String>,
    pub path_clear: bool,
}

/// P0.3: Topology anomaly audit detecting false-split rooms, merged rooms, and overlapping space polygons.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SpaceTopologyAudit {
    /// Pairs of adjacent spaces suspected of being artificially split by a non-structural line (e.g. section cut, hidden line, projection).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspected_false_split_pairs: Vec<String>,
    /// Space IDs flagged as merged multi-function regions needing split/confirmation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged_space_ids: Vec<String>,
    /// Pairs of spaces whose 2D boundary polygons overlap (`overlap_area_m2 > 0.02 m²`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlapping_polygon_pairs: Vec<String>,
    /// Non-structural line handles excluded from room boundaries (section cuts, axes, HIDDEN/DASHED linetypes, symbols).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_non_boundary_handles: Vec<String>,
    /// Alpha.12 P1: Number of disconnected wall endpoints (gap <= 120 mm) healed locally during flood-fill closure.
    #[serde(default)]
    pub healed_wall_gaps_count: usize,
}

/// Proposed idempotent, preview-first drawing completion action (never executed without explicit approval & `placement_guard`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProposedCompletionAction {
    pub action_id: String,
    /// `"virtual_closure_overlay"` | `"review_marker"` | `"room_label"` | `"door_mark"` | `"floor_level_note"` | `"schedule_table"`
    pub kind: String,
    pub target_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub target_layer: String,
    pub text_or_summary: String,
    pub position: Point3D,
    pub estimated_bounds: BoundingBox3D,
    /// `"inside_room_polygon"` | `"mleader_callout"` | `"local_proximity"` | `"overlay_line"`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placement_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside_target_room: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_point: Option<Point3D>,
    /// P0.5.6: Optional multi-segment leader detour waypoints in WCS.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader_path_audit: Option<LeaderPathAudit>,
    /// P0.5.6: Explicit placement outcome (`"already_exists"` | `"created"` | `"no_safe_placement"` | `"rejected"` | `"needs_confirmation"` | `"planned"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placement_status: String,
    pub is_review_only_overlay: bool,
    pub requires_architect_approval: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_handles: Vec<String>,
}

/// Complete structured output of `recognize_architectural_plan`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecognitionReport {
    /// P0.6.1: Data layer provenance — raw MCP extraction always emits `raw_model`.
    #[serde(default = "default_raw_layer")]
    pub data_layer: project_schema::DataLayerKind,
    /// P0.2.2: Dynamic per-project coordinate, grid, level, layer, block, symbol, material & encoding context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_context: Option<crate::project_context::ProjectContext>,
    pub source_drawing_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drawing_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drawing_revision: String,
    pub floor_label: String,
    pub option_label: String,
    pub units: CadUnit,
    /// Adaptive flood-fill grid resolution (mm) used during space extraction (`None` if no grid spaces were extracted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_cell_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_window: Option<BoundingBox3D>,
    pub blind_stats: BlindFilterStats,
    pub input_top_entity_count: usize,
    pub input_expanded_entity_count: usize,
    pub data_truncated: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub columns: Vec<RecognizedColumn>,
    pub walls: Vec<RecognizedWall>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub single_line_schematic_walls: Vec<SingleLineWallCandidate>,
    pub openings: Vec<RecognizedOpening>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_false_gaps: Vec<RejectedFalseGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crossed_void_bays: Vec<CrossedVoidBay>,
    pub fixtures: Vec<RecognizedFixture>,
    pub spaces: Vec<RecognizedSpace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub micro_gaps: Vec<WallMicroGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unclassified_strokes: Vec<UnclassifiedStroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub virtual_closure_scenarios: Vec<VirtualClosureScenario>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub door_tags: Vec<RecognizedDoorTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_reconciliation: Option<DoorScheduleReconciliation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_label_audit: Option<RoomLabelAuditSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_topology_audit: Option<SpaceTopologyAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floor_levels: Vec<RecognizedFloorLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_level_audit: Option<FloorLevelAuditSummary>,
    /// P0.1: Number of retained `HIDDEN`/`DASHED` projection entities preserved for 2.5D layered analysis after room-wall exclusion.
    #[serde(default)]
    pub hidden_projection_entities_count: usize,
    /// P0.1 / P0.2: Layered 2.5D architectural elements (canopies, glass roofs, pergolas, balconies, slabs, voids, stairs, hidden steel frames)
    /// that may coexist on the same XY footprint at distinct Z elevations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layered_elements: Vec<project_schema::LayeredArchitecturalElement>,
    /// P2: Intermediate `MCP_SketchUp`-compatible payload (data preparation only; `auto_3d_generation_enabled = false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketchup_intermediate: Option<project_schema::SketchUpIntermediateExport>,
    /// Alpha.12 P0.4: Building typology & space-function plausibility audit for recognized fixtures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plausibility_audit: Option<FixturePlausibilityAudit>,
    pub needs_confirmation: Vec<NeedsConfirmationItem>,
    pub autocad_tables: Vec<TakeoffTablePayload>,
}
