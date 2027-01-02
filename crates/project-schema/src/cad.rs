use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 3D point in CAD coordinate space (default: WCS).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point3D {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub z: f64,
}

impl Point3D {
    pub const ORIGIN: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn xy(x: f64, y: f64) -> Self {
        Self { x, y, z: 0.0 }
    }

    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// 2D vertex for LWPolyline with optional bulge (tan(theta/4)) and segment widths.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolylineVertex {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub bulge: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_width: Option<f64>,
}

/// Axis-aligned 3D bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoundingBox3D {
    pub min: Point3D,
    pub max: Point3D,
}

impl BoundingBox3D {
    pub fn from_points(points: &[Point3D]) -> Option<Self> {
        let first = *points.first()?;
        let mut min = first;
        let mut max = first;
        for p in &points[1..] {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            min.z = min.z.min(p.z);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
            max.z = max.z.max(p.z);
        }
        Some(Self { min, max })
    }

    pub fn size(&self) -> Point3D {
        Point3D::new(
            self.max.x - self.min.x,
            self.max.y - self.min.y,
            self.max.z - self.min.z,
        )
    }

    pub fn intersects_2d(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }
}

/// Drawing length units corresponding to AutoCAD INSUNITS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CadUnit {
    Unitless,
    Inches,
    Feet,
    Millimeters,
    Centimeters,
    Meters,
}

impl CadUnit {
    /// Conversion factor to millimeters (standard KTS Data exchange unit).
    pub fn to_mm_factor(self) -> f64 {
        match self {
            Self::Unitless | Self::Millimeters => 1.0,
            Self::Centimeters => 10.0,
            Self::Meters => 1000.0,
            Self::Inches => 25.4,
            Self::Feet => 304.8,
        }
    }
}

/// Coordinate system descriptor (WCS or active UCS basis).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CoordinateSystem {
    pub kind: CoordinateSystemKind,
    pub origin: Point3D,
    pub x_axis: Point3D,
    pub y_axis: Point3D,
    pub z_axis: Point3D,
}

impl Default for CoordinateSystem {
    fn default() -> Self {
        Self {
            kind: CoordinateSystemKind::Wcs,
            origin: Point3D::ORIGIN,
            x_axis: Point3D::new(1.0, 0.0, 0.0),
            y_axis: Point3D::new(0.0, 1.0, 0.0),
            z_axis: Point3D::new(0.0, 0.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSystemKind {
    Wcs,
    Ucs,
    Ocs,
}

/// Permission mode enforced by the MCP server / bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    ReadOnly,
    ReadWrite,
}

/// AutoCAD entity primitive category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Line,
    Polyline,
    Circle,
    Arc,
    Spline,
    Table,
    BlockReference,
    Text,
    MText,
    Dimension,
    Hatch,
    Ellipse,
    Leader,
    MLeader,
    Solid,
    Other(String),
}

/// Typed geometric payload of a CAD entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntityGeometry {
    Line {
        start: Point3D,
        end: Point3D,
    },
    Polyline {
        vertices: Vec<PolylineVertex>,
        closed: bool,
        #[serde(default)]
        elevation: f64,
        #[serde(default = "default_z_axis")]
        normal: Point3D,
    },
    Circle {
        center: Point3D,
        radius: f64,
        #[serde(default = "default_z_axis")]
        normal: Point3D,
    },
    Arc {
        center: Point3D,
        radius: f64,
        start_angle_rad: f64,
        end_angle_rad: f64,
        #[serde(default = "default_z_axis")]
        normal: Point3D,
    },
    Spline {
        degree: u32,
        #[serde(default)]
        closed: bool,
        #[serde(default)]
        control_points: Vec<Point3D>,
        #[serde(default)]
        fit_points: Vec<Point3D>,
    },
    Text {
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plain_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detected_encoding: Option<String>,
        position: Point3D,
        height: f64,
        #[serde(default)]
        rotation_rad: f64,
    },
    Ellipse {
        center: Point3D,
        major_axis: Point3D,
        radius_ratio: f64,
        #[serde(default)]
        start_angle_rad: f64,
        #[serde(default)]
        end_angle_rad: f64,
        #[serde(default = "default_z_axis")]
        normal: Point3D,
    },
    Leader {
        #[serde(default)]
        vertices: Vec<Point3D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        annotation_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plain_text: Option<String>,
    },
    MLeader {
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plain_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_position: Option<Point3D>,
        #[serde(default)]
        leader_lines: Vec<Vec<Point3D>>,
    },
    Solid {
        #[serde(default)]
        vertices: Vec<Point3D>,
    },
    Table {
        position: Point3D,
        rows: usize,
        columns: usize,
        #[serde(default)]
        cells: Vec<Vec<String>>,
    },
    Hatch {
        pattern_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<f64>,
        #[serde(default)]
        loop_count: usize,
    },
    Dimension {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        measurement: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_override: Option<String>,
        dim_type: String,
    },
    BlockReference {
        block_name: String,
        insertion: Point3D,
        scale: Point3D,
        rotation_rad: f64,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, String>,
    },
    Generic {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
}

fn default_z_axis() -> Point3D {
    Point3D::new(0.0, 0.0, 1.0)
}

/// Rich representation of a single AutoCAD entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CadEntity {
    /// Hexadecimal DWG handle (persistent within a drawing).
    pub handle: String,
    /// Cross-application persistent identifier (`kts:<uuid>` if assigned in Xrecord, else `dwg:<fp_guid>:<handle>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_id: Option<String>,
    /// Explicit KTS Data UUID stored in AutoCAD ExtensionDictionary (`KTS_DATA_ID` Xrecord), surviving SAVEAS/WBLOCK.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kts_object_id: Option<String>,
    pub entity_type: EntityKind,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linetype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineweight: Option<i32>,
    #[serde(default)]
    pub space: DrawingSpace,
    #[serde(default)]
    pub is_from_xref: bool,
    #[serde(default)]
    pub is_on_locked_layer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
    pub geometry: EntityGeometry,
    /// When extracted via `expand_blocks=true` or `inspect_block_definition`, the raw leaf DWG entity handle inside the innermost block definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_entity_handle: Option<String>,
    /// Immediate parent BlockReference handle containing this expanded entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_block_handle: Option<String>,
    /// Immediate parent block definition name containing this expanded entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_block_name: Option<String>,
    /// Full nested chain of BlockReference handles from outermost ModelSpace instance to innermost parent (e.g. `["100", "201"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_instance_path: Vec<String>,
    /// Full nested chain of block definition names along `block_instance_path` (e.g. `["PARENT_BLK", "CHILD_BLK"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_name_path: Vec<String>,
    /// Nesting depth (`1` = direct child of top-level BlockReference).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawingSpace {
    #[default]
    ModelSpace,
    PaperSpace,
}

/// Layer table entry summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerInfo {
    pub name: String,
    pub color_index: i32,
    pub linetype: String,
    pub lineweight: i32,
    pub is_off: bool,
    pub is_frozen: bool,
    pub is_locked: bool,
    pub is_plottable: bool,
    #[serde(default)]
    pub is_xref_dependent: bool,
    #[serde(default)]
    pub entity_count: u64,
}

/// Block definition summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlockInfo {
    pub name: String,
    pub handle: String,
    pub is_anonymous: bool,
    pub is_layout: bool,
    pub is_from_xref: bool,
    #[serde(default)]
    pub is_overlay_xref: bool,
    pub is_dynamic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub entity_count: u64,
    pub reference_count: u64,
    #[serde(default)]
    pub model_space_reference_count: u64,
    #[serde(default)]
    pub layout_reference_count: u64,
    #[serde(default)]
    pub nested_reference_count: u64,
    #[serde(default)]
    pub total_affected_reference_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_layer_reference_handles: Vec<String>,
    #[serde(default)]
    pub attribute_tags: Vec<String>,
    #[serde(default)]
    pub nested_block_names: Vec<String>,
}

/// Open drawing metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrawingInfo {
    pub drawing_id: String,
    /// Safety token bound to session + drawing + revision; required for edits.
    pub drawing_token: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub is_active: bool,
    pub is_read_only: bool,
    pub is_modified: bool,
    pub units: CadUnit,
    pub active_space: DrawingSpace,
    pub model_space_entity_count: u64,
    pub layer_count: u64,
    pub block_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extents: Option<BoundingBox3D>,
    #[serde(default)]
    pub ucs: CoordinateSystem,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_guid: Option<String>,
    #[serde(default)]
    pub undo_recording_enabled: bool,
}

/// Specification for creating a LINE entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LineSpec {
    pub start: Point3D,
    pub end: Point3D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

/// Specification for creating an LWPOLYLINE entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolylineSpec {
    pub vertices: Vec<PolylineVertex>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub elevation: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

/// Specification for creating a CIRCLE entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CircleSpec {
    pub center: Point3D,
    pub radius: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

/// Specification for creating an ARC entity (angles in radians, CCW in XY plane).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArcSpec {
    pub center: Point3D,
    pub radius: f64,
    pub start_angle_rad: f64,
    pub end_angle_rad: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

/// Specification for creating a SPLINE entity from fit points (AutoCAD cubic spline).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SplineSpec {
    /// Ordered 3D fit points (>= 2 points).
    pub fit_points: Vec<Point3D>,
    #[serde(default = "default_spline_degree")]
    pub degree: u32,
    #[serde(default)]
    pub closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

fn default_spline_degree() -> u32 {
    3
}

/// Single-line DBText alignment preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
    Middle,
    MiddleCenter,
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Specification for creating a single-line `DBText` entity (reusing existing drawing TextStyle).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextSpec {
    pub content: String,
    pub position: Point3D,
    pub height: f64,
    #[serde(default)]
    pub rotation_rad: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<TextAlignment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional verified placement zone & clearance guard checked transactionally post-layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Multi-line MText attachment point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MTextAttachment {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleCenter,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Specification for creating a multi-line `MText` entity (reusing existing drawing TextStyle).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MTextSpec {
    pub content: String,
    pub position: Point3D,
    pub height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default)]
    pub rotation_rad: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<MTextAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional verified placement zone & clearance guard checked transactionally post-layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Specification for creating a `Hatch` entity bound to closed boundary handles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HatchSpec {
    /// Standard AutoCAD hatch pattern name (e.g. `"ANSI31"`, `"SOLID"`, `"AR-B816"`).
    pub pattern_name: String,
    #[serde(default = "default_one_f64")]
    pub scale: f64,
    #[serde(default)]
    pub angle_rad: f64,
    /// Hexadecimal DWG handles forming the outermost closed boundary loop.
    pub outer_boundary_handles: Vec<String>,
    /// Optional inner island boundary loops (each loop is a list of closed curve handles).
    #[serde(default)]
    pub island_boundary_handles: Vec<Vec<String>>,
    #[serde(default = "default_true_bool")]
    pub associative: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
}

fn default_one_f64() -> f64 {
    1.0
}

fn default_true_bool() -> bool {
    true
}

/// Dimension primitive type supported by `create_dimensions`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DimensionKind {
    /// Horizontal, vertical, or rotated linear dimension (`AcDbRotatedDimension`).
    #[default]
    Linear,
    /// Point-to-point aligned dimension (`AcDbAlignedDimension`).
    Aligned,
}

/// Specification for creating a geometric `Dimension` (reusing existing drawing DimStyle).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DimensionSpec {
    #[serde(default)]
    pub dim_kind: DimensionKind,
    /// First extension-line origin point in WCS.
    pub point1: Point3D,
    /// Second extension-line origin point in WCS.
    pub point2: Point3D,
    /// Point through which the dimension line passes in WCS.
    pub dim_line_point: Point3D,
    /// Dimension line rotation in radians (used for `linear` dimensions: `0.0` = horizontal, `PI/2` = vertical).
    #[serde(default)]
    pub rotation_rad: f64,
    /// Existing drawing DimStyle name to reuse (defaults to active `DIMSTYLE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim_style: Option<String>,
    /// Optional explicit text override; leave `None` so AutoCAD measures directly from geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional verified placement zone & clearance guard checked transactionally post-layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Specification for inserting an existing block definition (`BlockReference`) with optional attributes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlockInsertSpec {
    pub block_name: String,
    pub insertion: Point3D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Point3D>,
    #[serde(default)]
    pub rotation_rad: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional verified placement zone & clearance guard checked transactionally post-layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Action kind for scoped `manage_layers` operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerMutationAction {
    Create,
    Modify,
    Rename,
    /// Move all entities (ModelSpace, PaperSpace, and non-Xref BlockTableRecords) from `name`
    /// onto existing writable `target_layer`, then remove `name` if unreferenced (rollback-capable).
    Merge,
    /// Explicitly remove a single named unreferenced non-protected layer (NEVER purges unlisted layers).
    Purge,
}

/// Specification for creating, modifying, renaming, merging, or purging a single non-Xref AutoCAD layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerMutationSpec {
    pub action: LayerMutationAction,
    pub name: String,
    /// Required target layer name when `action == "rename"`. Renaming a `LayerTableRecord` updates
    /// both top-level entities and entities nested inside block definitions atomically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// Required existing writable destination layer when `action == "merge"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linetype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineweight: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_off: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_frozen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_locked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_plottable: Option<bool>,
}

/// Specification for copying an existing entity by handle (preserves original, remints KTS_DATA_ID on clones).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopyEntitySpec {
    pub handle: String,
    /// Translation vector applied per step (clone `k` is displaced by `k * displacement`, for `k = 1..=copy_count`).
    pub displacement: Point3D,
    /// Optional writable destination layer (defaults to source entity's layer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_layer: Option<String>,
    /// Number of sequential copies to create (`1..=20`, default `1`).
    #[serde(default = "default_copy_count")]
    pub copy_count: u8,
}

fn default_copy_count() -> u8 {
    1
}

/// Specification for mirroring an existing entity across a 2D WCS axis line (`axis_point1` -> `axis_point2`).
/// Preserves the original entity by default (`erase_source = false`) and preserves readable text orientation (`mirrtext = false`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MirrorEntitySpec {
    pub handle: String,
    pub axis_point1: Point3D,
    pub axis_point2: Point3D,
    /// When false (default), preserves the original entity; when true, erases the original inside the same rollback-capable transaction.
    #[serde(default)]
    pub erase_source: bool,
    /// When false (default), keeps DBText/MText/Block attributes upright and readable instead of mirrored backwards.
    #[serde(default)]
    pub mirrtext: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_layer: Option<String>,
}

/// Hard maximum total copies created by a single `array_entities` call (never truncated).
pub const MAX_ARRAY_COPIES_PER_CALL: usize = 500;

fn default_polar_fill_angle_deg() -> f64 {
    360.0
}

/// Array pattern geometry for non-associative `array_entities`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArrayPattern {
    /// 2D rectangular grid array in the WCS XY plane.
    /// The original entity occupies `(row = 0, col = 0)`.
    /// Each copy `(r, c) != (0, 0)` is translated by `(c * column_spacing, r * row_spacing)`
    /// rotated CCW by `grid_angle_deg`.
    Rectangular {
        /// Total number of rows including the source row (`>= 1`).
        rows: u32,
        /// Total number of columns including the source column (`>= 1`).
        columns: u32,
        /// Distance between adjacent rows in drawing units (negative values allowed).
        row_spacing: f64,
        /// Distance between adjacent columns in drawing units (negative values allowed).
        column_spacing: f64,
        /// Optional CCW rotation angle of the rectangular grid axes in degrees (default `0.0`).
        #[serde(default)]
        grid_angle_deg: f64,
    },
    /// 2D polar array around a WCS center point.
    /// `count` includes the original entity (`>= 2`).
    /// For full 360° sweeps (`|fill_angle_deg| == 360`), copies are placed at `k * (fill_angle_deg / count)`
    /// for `k = 1..count` so no copy overlaps the original at 0°.
    /// For partial sweeps (`0 < |fill_angle_deg| < 360`), copies are placed at `k * (fill_angle_deg / (count - 1))`.
    Polar {
        /// 2D/3D WCS center point of the polar array.
        center: Point3D,
        /// Total item count INCLUDING the original entity (`>= 2`).
        count: u32,
        /// Total angular sweep in degrees (`0 < |fill_angle_deg| <= 360`; positive = CCW, negative = CW; default `360.0`).
        #[serde(default = "default_polar_fill_angle_deg")]
        fill_angle_deg: f64,
        /// When true (default), rotates each copy around `center`. When false, translates each copy along the orbit without rotating it.
        #[serde(default = "default_true_bool")]
        rotate_items: bool,
        /// Optional shared WCS reference point for the entire group when `rotate_items = false`.
        /// When omitted, defaults to the center of the combined WCS bounds of all `handles` (single shared point for the whole group so multi-entity groups stay rigidly aligned).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_point: Option<Point3D>,
    },
}

impl ArrayPattern {
    /// Returns the number of NEW copies created per source handle (excluding the original), or `None` on overflow/invalid counts.
    pub fn per_handle_copy_count(&self) -> Option<usize> {
        match self {
            ArrayPattern::Rectangular { rows, columns, .. } => {
                let total = (*rows as u64).checked_mul(*columns as u64)?;
                let copies = total.checked_sub(1)?;
                usize::try_from(copies).ok()
            }
            ArrayPattern::Polar { count, .. } => {
                let copies = (*count as u64).checked_sub(1)?;
                usize::try_from(copies).ok()
            }
        }
    }

    /// Computes the ordered list of rectangular 2D WCS displacements `(dx, dy)` in row-major order,
    /// skipping `(row = 0, col = 0)`.
    pub fn rectangular_displacements(&self) -> Option<Vec<(f64, f64)>> {
        let ArrayPattern::Rectangular {
            rows,
            columns,
            row_spacing,
            column_spacing,
            grid_angle_deg,
        } = *self
        else {
            return None;
        };
        let cap = self.per_handle_copy_count()?;
        let rad = grid_angle_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let mut out = Vec::with_capacity(cap.min(MAX_ARRAY_COPIES_PER_CALL));
        for r in 0..rows {
            for c in 0..columns {
                if r == 0 && c == 0 {
                    continue;
                }
                let lx = (c as f64) * column_spacing;
                let ly = (r as f64) * row_spacing;
                let dx = lx * cos_a - ly * sin_a;
                let dy = lx * sin_a + ly * cos_a;
                out.push((dx, dy));
            }
        }
        Some(out)
    }

    /// Computes the ordered list of polar angular steps in degrees for copies `k = 1..count`.
    /// When `|fill_angle_deg| == 360` (within 1e-6 deg), divides by `count` so no copy overlaps 0°.
    pub fn polar_step_angles_deg(&self) -> Option<Vec<f64>> {
        let ArrayPattern::Polar {
            count,
            fill_angle_deg,
            ..
        } = *self
        else {
            return None;
        };
        if count < 2 {
            return Some(Vec::new());
        }
        let is_full_circle = (fill_angle_deg.abs() - 360.0).abs() <= 1e-6;
        let denom = if is_full_circle {
            count as f64
        } else {
            (count - 1) as f64
        };
        let step = fill_angle_deg / denom;
        let mut out = Vec::with_capacity((count as usize - 1).min(MAX_ARRAY_COPIES_PER_CALL));
        for k in 1..count {
            out.push(step * (k as f64));
        }
        Some(out)
    }
}

/// Specification for creating independent (non-associative) arrayed copies of existing ModelSpace entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArrayEntitiesSpec {
    /// Source entity handles in ModelSpace to array.
    pub handles: Vec<String>,
    /// Rectangular or Polar pattern definition.
    pub pattern: ArrayPattern,
    /// Optional writable destination layer override (defaults to each source entity's own layer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_layer: Option<String>,
}

impl ArrayEntitiesSpec {
    /// Computes exact total new copies (`handles.len() * per_handle_copies`), returning `None` on overflow.
    pub fn total_copy_count(&self) -> Option<usize> {
        let per = self.pattern.per_handle_copy_count()?;
        self.handles.len().checked_mul(per)
    }
}

fn default_attdef_height() -> f64 {
    200.0
}

fn default_origin_point() -> Point3D {
    Point3D::ORIGIN
}

/// Validates a user-authored CAD block definition name (rejects empty, anonymous `*...`, layout names, and illegal symbol chars).
pub fn is_valid_block_symbol_name(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Block name must not be empty.".to_string());
    }
    if trimmed.len() > 255 {
        return Err(format!("Block name length ({}) exceeds 255 characters.", trimmed.len()));
    }
    if trimmed.starts_with('*') {
        return Err(format!(
            "Block name '{}' starts with '*' (reserved for anonymous/layout blocks).",
            trimmed
        ));
    }
    let lower = trimmed.to_lowercase();
    if lower == "model_space" || lower == "paper_space" || lower.starts_with("paper_space") {
        return Err(format!(
            "Block name '{}' is a reserved layout block name.",
            trimmed
        ));
    }
    const ILLEGAL: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', '=', '`'];
    if let Some(bad) = trimmed.chars().find(|c| c.is_control() || ILLEGAL.contains(c)) {
        return Err(format!(
            "Block name '{}' contains illegal CAD symbol character '{}'.",
            trimmed, bad
        ));
    }
    Ok(())
}

/// Specification for an AutoCAD `AttributeDefinition` (`ATTDEF`) inside a block definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttributeDefinitionSpec {
    /// Attribute tag name (non-empty, no whitespace or illegal symbol chars).
    pub tag: String,
    /// Prompt shown when inserting the block.
    #[serde(default)]
    pub prompt: String,
    /// Default text value assigned to newly created `AttributeReference`s (supports Vietnamese Unicode).
    #[serde(default)]
    pub default_value: String,
    /// Position of the attribute definition (in WCS shifted by `-base_point`, or block-local if `position_is_block_local=true`).
    #[serde(default = "default_origin_point")]
    pub position: Point3D,
    /// When true, `position` is already in block-local coordinates relative to `(0,0,0)`.
    /// When false (default), `position` is in WCS and shifted by `-base_point`.
    #[serde(default)]
    pub position_is_block_local: bool,
    /// Text height in drawing units (`> 0`, default `200.0`).
    #[serde(default = "default_attdef_height")]
    pub height: f64,
    /// Rotation angle in radians (default `0.0`).
    #[serde(default)]
    pub rotation_rad: f64,
    /// Optional layer name inside the block definition (default `"0"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// Optional ACI color index (`0..=256`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional existing TextStyle name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    /// When true, attribute is invisible on screen (default `false`).
    #[serde(default)]
    pub invisible: bool,
}

/// Specification for creating a new named block definition from ModelSpace handles.
/// Rejects duplicate names (never overwrites existing definitions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CreateBlockDefinitionSpec {
    /// Unique block name (rejected if already exists, empty, anonymous `*...`, or layout name).
    pub name: String,
    /// 1..=500 ModelSpace entity handles cloned into the block definition (shifted by `-base_point`).
    pub source_handles: Vec<String>,
    /// WCS base point mapped to `(0, 0, 0)` inside the block definition.
    pub base_point: Point3D,
    /// Optional block description (`BlockTableRecord.Comments`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional attribute definitions (`ATTDEF`) added to the block definition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attribute_definitions: Vec<AttributeDefinitionSpec>,
    /// When true, replaces source ModelSpace entities with a single `BlockReference` at `base_point`.
    /// Defaults to `false` (preserves original source entities).
    #[serde(default)]
    pub replace_source_with_reference: bool,
    /// Optional writable layer for the replacement `BlockReference` when `replace_source_with_reference=true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_layer: Option<String>,
}

/// Specification for editing an existing user block definition (rename, description, replacement geometry,
/// and/or attribute definitions) while preserving all existing inserted BlockReferences' transforms, layers,
/// and existing attribute values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EditBlockDefinitionSpec {
    /// Existing block definition name to edit (rejects Xref, anonymous, layout, and dynamic blocks).
    pub name: String,
    /// Optional new unique block name to rename this definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// Optional updated description (`BlockTableRecord.Comments`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional replacement content: 1..=500 ModelSpace entity handles whose clones replace the block's geometry
    /// (shifted by `-base_point`; rejects self-referencing or transitive nested cycles).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_handles: Option<Vec<String>>,
    /// Required WCS base point mapped to `(0, 0, 0)` whenever `replacement_handles` is provided (rejected if omitted; never silently defaults to `(0,0,0)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_point: Option<Point3D>,
    /// Optional updated attribute definitions (`ATTDEF`).
    /// Existing `AttributeReference` values on inserted references are NEVER auto-deleted;
    /// newly added tags are appended with their default values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute_definitions: Option<Vec<AttributeDefinitionSpec>>,
}

/// Specification for importing 1..=20 named block definitions from an external DWG/DWT library file
/// into the active drawing without overwriting existing definitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBlockFromDwgSpec {
    /// Absolute path to an existing external `.dwg` or `.dwt` library file.
    pub source_dwg_path: String,
    /// 1..=20 user block names inside `source_dwg_path` to import.
    pub block_names: Vec<String>,
    /// Optional prefix prepended to each imported block name (ignored for names explicitly mapped in `rename_map`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Optional explicit mapping `source_block_name -> target_block_name`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rename_map: BTreeMap<String, String>,
    /// When true, skips blocks whose target name already exists in the active drawing instead of failing.
    #[serde(default)]
    pub skip_existing: bool,
    /// When true, normalizes top-level entities inside each newly imported block to layer `"0"` and color `ByLayer` (256).
    #[serde(default)]
    pub normalize_layers_to_zero: bool,
}

/// Explicit source-to-new handle mapping reported whenever entities are copied, mirrored, or split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandleLineageMapping {
    pub source_handle: String,
    pub new_handles: Vec<String>,
    pub operation: String,
    #[serde(default)]
    pub kts_id_reminted: bool,
}

/// In-place vertex coordinate update for an existing `LWPOLYLINE` (preserves Handle, XDATA, and KTS_DATA_ID).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VertexMoveSpec {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bulge: Option<f64>,
}

/// Specification for modifying an existing entity by handle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityModification {
    pub handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate_z_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_factor: Option<f64>,
    /// Optional radius override for Circle entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Optional closed flag override for Polyline entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    /// Optional text string override for DBText / MText entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_content: Option<String>,
    /// Optional attribute tag -> text string updates for existing `BlockReference` entities
    /// (preserves Handle, XDATA, KTS_DATA_ID, and supports full rollback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<BTreeMap<String, String>>,
    /// In-place Polyline vertex coordinate edits by 0-based index (preserves Handle, XDATA, KTS_DATA_ID, and rollback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_vertices: Option<Vec<VertexMoveSpec>>,
    /// In-place Polyline full vertex replacement (preserves Handle, XDATA, KTS_DATA_ID, and rollback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_vertices: Option<Vec<PolylineVertex>>,
    /// In-place LINE start point update (preserves Handle, XDATA, and KTS_DATA_ID; used by Trim/Extend/Fillet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_start_point: Option<Point3D>,
    /// In-place LINE end point update (preserves Handle, XDATA, and KTS_DATA_ID; used by Trim/Extend/Fillet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_end_point: Option<Point3D>,
    /// Optional in-place AcDbTable content/formatting update (preserves exact Handle, XDATA, and full rollback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_update: Option<TableContentUpdateSpec>,
    /// Optional placement guard enforced transactionally post-transform / post-layout (required for safe relocations).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Authorized rectangular placement zone & collision-check context applied to tables, TEXT, MTEXT, DIM,
/// symbols/blocks, and annotations so no new or relocated object is ever placed into an unverified region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlacementGuardSpec {
    /// Explicitly authorized rectangular placement zone in WCS (or sheet-rotated frame if `sheet_rotation_deg != 0`).
    /// NEVER inferred from drawing extents.
    pub approved_zone: BoundingBox3D,
    /// Required minimum clearance in drawing units (e.g. `paper_margin_mm * sheet_scale`). Must be finite and > 0.
    pub clearance: f64,
    /// Target owner space (defaults to ModelSpace; PaperSpace is explicitly rejected with UNSUPPORTED_SPACE until supported).
    #[serde(default)]
    pub owner_space: DrawingSpace,
    /// Sheet rotation angle in degrees (CCW around origin, default 0.0) for rotated sheet layouts.
    #[serde(default)]
    pub sheet_rotation_deg: f64,
    /// Optional paper-space margin in mm (metadata/audit record; `clearance` carries the converted drawing units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_margin_mm: Option<f64>,
    /// Optional sheet scale denominator (e.g. 100.0 for 1:100; metadata/audit record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_scale: Option<f64>,
    /// Entity handles explicitly excluded from obstacle collision checks (ONLY the verified table/entity being relocated).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_handles: Vec<String>,
    /// Selected candidate zone identifier synchronized with the preview plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_zone_id: Option<String>,
    /// Drawing token captured when this placement guard was planned (synchronized with preview).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_drawing_token: Option<String>,
    /// True when placement evaluation detected risk of confusion with another floor plan or design option.
    #[serde(default)]
    pub risk_of_plan_confusion: bool,
    /// Explicit architect override required before committing any placement with `risk_of_plan_confusion == true`.
    #[serde(default)]
    pub architect_confirmed_confusion_override: bool,
    /// Human-readable plan-confusion warning recorded at preview time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confusion_warning: Option<String>,
}

/// In-place content/presentation update for an existing `AcDbTable` (preserves Handle & rollback snapshot).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TableContentUpdateSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_widths: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_alignments: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_style: Option<String>,
}

/// Specification for creating a native AutoCAD `AcDbTable` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TableSpec {
    /// Upper-left insertion point in WCS (actual post-layout extents are measured via GenerateLayout, never assumed).
    pub position: Point3D,
    /// Optional merged title row text (row 0). When omitted, row 0 is the header row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Column header strings (1..=32 columns).
    pub headers: Vec<String>,
    /// Data rows; each row should have `<= headers.len()` cells.
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
    /// Uniform row height in drawing units (default 350.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_height: Option<f64>,
    /// Uniform column width in drawing units (default 1800.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_width: Option<f64>,
    /// Optional per-column widths in drawing units (overrides `column_width` per column).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_widths: Option<Vec<f64>>,
    /// Optional per-column alignments (`"left"`, `"center"`, `"right"`) applied to data rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_alignments: Option<Vec<String>>,
    /// Cell text height in drawing units (default 150.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_height: Option<f64>,
    /// Optional existing AutoCAD TableStyle name (defaults to active `CTABLESTYLE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Mandatory verified placement zone & clearance context checked transactionally post-GenerateLayout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
}

/// Persistent, revision-bound target identity for architectural entities and spaces.
/// Replaces ephemeral `OP-xx` / `SP-xx` list indices when approving or applying CAD edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StableTargetId {
    /// Active drawing identifier (or fingerprint GUID / drawing token prefix).
    pub drawing_id: String,
    /// Exact drawing revision or `drawing_token` observed when this target was recognized.
    pub revision: String,
    /// Native hexadecimal DWG handle of the target entity (or primary anchor handle for spaces).
    pub handle: String,
    /// Full nested chain of BlockReference handles when the target originates inside a block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_instance_path: Vec<String>,
    /// Optional deterministic boundary polygon hash (required when approving space-level edits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_hash: Option<String>,
    /// Human-readable display label (e.g. `"OP-04"` or `"SP-05"`) — informational ONLY, never sole approval key!
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_ref: Option<String>,
}

impl StableTargetId {
    /// Canonical deterministic string key combining drawing, revision, handle, block path, and optional boundary hash.
    pub fn canonical_key(&self) -> String {
        let path_part = if self.block_instance_path.is_empty() {
            "-".to_string()
        } else {
            self.block_instance_path.join("/")
        };
        if let Some(bh) = &self.boundary_hash {
            format!(
                "dwg:{}|rev:{}|h:{}|path:{}|bhash:{}",
                self.drawing_id.trim(),
                self.revision.trim(),
                self.handle.trim().to_uppercase(),
                path_part,
                bh.trim()
            )
        } else {
            format!(
                "dwg:{}|rev:{}|h:{}|path:{}",
                self.drawing_id.trim(),
                self.revision.trim(),
                self.handle.trim().to_uppercase(),
                path_part
            )
        }
    }

    /// True ONLY when drawing_id, revision, and a non-ephemeral handle (or boundary_hash) are supplied.
    pub fn is_valid_stable(&self) -> bool {
        let has_dwg = !self.drawing_id.trim().is_empty();
        let has_rev = !self.revision.trim().is_empty();
        let h = self.handle.trim();
        let valid_hex_handle = !h.is_empty()
            && !h.to_uppercase().starts_with("OP-")
            && !h.to_uppercase().starts_with("SP-")
            && h.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '/');
        let has_bhash = self
            .boundary_hash
            .as_deref()
            .is_some_and(|b| b.trim().len() >= 6);
        has_dwg && has_rev && (valid_hex_handle || has_bhash)
    }
}

/// Specification for creating a native AutoCAD `MLeader` callout (arrow inside crowded room/object,
/// landing text box placed cleanly inside an approved collision-free pocket).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MLeaderSpec {
    /// Arrowhead target point in WCS (typically inside a small room polygon or pointing at a door/gap).
    pub arrow_point: Point3D,
    /// Optional intermediate leader bend waypoints in WCS (P0.5.6 multi-segment detour routing around DIM/TEXT/obstacles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<Point3D>,
    /// Landing text position in WCS (verified collision-free via `placement_guard`).
    pub text_position: Point3D,
    /// Callout MText content string.
    pub content: String,
    /// Text height in drawing units (> 0).
    pub text_height: f64,
    /// Optional dogleg / landing gap length in drawing units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing_gap: Option<f64>,
    /// Optional explicit landing text anchor side (`"left"` -> text flows right from `text_position`; `"right"` -> text flows left from `text_position`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_anchor_side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_index: Option<i32>,
    /// Optional verified placement zone & clearance guard checked transactionally on the MLeader text box and leader path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_guard: Option<PlacementGuardSpec>,
    /// When true (default), also checks the leader path segments (`arrow -> dogleg -> text`) against
    /// DIM, TEXT, MTEXT, MLeader, symbols, and non-target architectural geometry inside `EnforcePlacementGuardInTransaction`.
    #[serde(default = "default_true_bool")]
    pub check_leader_path: bool,
    /// Optional target room boundary handles that the leader is permitted to exit across once near `arrow_point`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_room_boundary_handles: Vec<String>,
}

/// Typed, whitelisted CAD mutation operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CadOperation {
    CreateLines { lines: Vec<LineSpec> },
    CreatePolylines { polylines: Vec<PolylineSpec> },
    CreateCircles { circles: Vec<CircleSpec> },
    CreateArcs { arcs: Vec<ArcSpec> },
    CreateSplines { splines: Vec<SplineSpec> },
    CreateTexts { texts: Vec<TextSpec> },
    #[serde(rename = "create_mtexts")]
    CreateMTexts { mtexts: Vec<MTextSpec> },
    #[serde(rename = "create_mleaders")]
    CreateMLeaders { mleaders: Vec<MLeaderSpec> },
    CreateHatches { hatches: Vec<HatchSpec> },
    CreateDimensions { dimensions: Vec<DimensionSpec> },
    CreateTables { tables: Vec<TableSpec> },
    InsertBlocks { blocks: Vec<BlockInsertSpec> },
    CreateBlockDefinition { block: CreateBlockDefinitionSpec },
    EditBlockDefinition { block: EditBlockDefinitionSpec },
    ImportBlockFromDwg { import: ImportBlockFromDwgSpec },
    ManageLayers { layers: Vec<LayerMutationSpec> },
    CopyEntities { copies: Vec<CopyEntitySpec> },
    MirrorEntities { mirrors: Vec<MirrorEntitySpec> },
    ArrayEntities { array: ArrayEntitiesSpec },
    ModifyEntities { modifications: Vec<EntityModification> },
    DeleteEntities { handles: Vec<String> },
}

/// Filter criteria for `query_entities`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityQueryFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_types: Option<Vec<EntityKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<DrawingSpace>,
    #[serde(default = "default_query_limit")]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    /// Optional opaque cursor returned by a previous page (`offset:<n>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Soft JSON payload byte budget per page to stay safely below the 32 MiB IPC frame limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_response_bytes: Option<usize>,
    /// When true, recursively expands `BlockReference` entities into WCS primitives with `parent_block_handle` provenance.
    #[serde(default)]
    pub expand_blocks: bool,
    /// Maximum nesting depth when `expand_blocks=true` (1..=5, default 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_block_depth: Option<u8>,
}

fn default_query_limit() -> usize {
    200
}
