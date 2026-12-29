//! KTS Data cross-application architectural object schema.
//! Designed for future bidirectional interoperability between `MCP_AutoCAD`
//! (2D/3D DWG) and `MCP_Sketchup` (3D SKP).

use crate::cad::{BoundingBox3D, CadEntity, CadUnit, CoordinateSystem, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Normalized object type shared across KTS Data CAD/BIM/3D tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KtsObjectType {
    Line,
    Polyline,
    Circle,
    Arc,
    BlockInstance,
    Wall,
    Column,
    Door,
    Window,
    Room,
    GridAxis,
    Stair,
    Furniture,
    SiteBoundary,
    GlassRoof,
    Canopy,
    RoofOverhang,
    Pergola,
    Balcony,
    Loggia,
    Terrace,
    Slab,
    Beam,
    Awning,
    SunLouver,
    SkylightVoid,
    AtriumVoid,
    OpenVoid,
    SteelFrame,
    Generic,
}

/// P0.3.3: Distinguishes exact architectural vertical elevation references
/// (never conflating finished floor, structural slab, slab soffit, beam soffit,
/// ceiling, roof top/bottom, steel-frame top/bottom, parapet, window sill, door head, or connection elevation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerticalDatumKind {
    FinishedFloorFfl,
    StructuralSlabSsl,
    SlabSoffit,
    BeamSoffit,
    CeilingLevel,
    RoofTop,
    RoofBottom,
    SteelFrameTop,
    SteelFrameBottom,
    ParapetTop,
    WindowSill,
    DoorHead,
    ConnectionElevation,
    Unspecified,
}

/// P0.2: Explicit elevation datum bound to its source sheet and CAD handle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ElevationReference {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    pub datum_kind: VerticalDatumKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sheet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_handle: Option<String>,
}

/// P0.2: How a 2.5D architectural element is projected onto the 2D cut plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionType {
    CutInPlane,
    VisibleBelowCut,
    HiddenUnderSlab,
    OverheadAboveCut,
    ProjectedOutline,
    Unknown,
}

/// P0.2 / P1: Unified 6-state verification classification for spatial elements & relationships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus25D {
    Observed,
    Inferred,
    DossierVerified,
    ArchitectConfirmed,
    Unknown,
    Conflict,
}

/// P0.3.2: Independent layered architectural element category (multiple elements may share XY footprint at distinct Z).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayeredElementType {
    Wall,
    Slab,
    Beam,
    Column,
    Balcony,
    Loggia,
    Terrace,
    Roof,
    GlassRoof,
    Canopy,
    RoofOverhang,
    SteelFrame,
    Pergola,
    Awning,
    SunLouver,
    StairFlight,
    StairLanding,
    StairUpperRun,
    StairLowerRun,
    SkylightVoid,
    AtriumVoid,
    OpenVoid,
    Railing,
    Parapet,
    Door,
    Window,
    GlazingPartition,
    Ceiling,
    FloorFinish,
}

/// P0.3.2: Directed 2.5D spatial relationship between two layered architectural elements.
/// XY overlap ONLY proves `OverlapsXy`; structural/vertical relations require independent evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpatialRelationKind {
    Above,
    Below,
    BelowSlab,
    Overhead,
    FlushWith,
    OverlapsXy,
    Intersects3d,
    AttachedTo,
    SupportedBy,
    Supports,
    Covers,
    ContainedIn,
    AdjacentTo,
    ConnectedTo,
    Penetrates,
    OpensInto,
    BoundedBy,
    Unknown,
}

/// P0.4.4: Explicit measurement accuracy tier — never promotes estimates to exact numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccuracyClass {
    ExactNative,
    ExactAnalytic,
    BoundedApproximation,
    GridEstimate,
    Inferred,
    Unknown,
}

/// P0.6.1: Explicit 3-layer data provenance separating raw MCP extraction, AI/dossier resolution, and architect sign-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataLayerKind {
    RawModel,
    ResolvedModel,
    ApprovedModel,
}

/// P0.6.2: Auditable resolution change log entry linking raw MCP objects to resolved/approved states.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResolutionChangeEntry {
    pub persistent_id: String,
    pub original_class: String,
    pub resolved_class: String,
    pub resolution_status: VerificationStatus25D,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<SpatialEvidenceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_value: Option<serde_json::Value>,
    pub requires_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialRelationship25D {
    pub relation: SpatialRelationKind,
    pub target_element_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xy_overlap_area_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_clearance_mm: Option<f64>,
    pub verification_status: VerificationStatus25D,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialEvidenceRef {
    pub drawing: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_id: Option<String>,
    pub handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linetype: Option<String>,
    pub geometry_note: String,
}

/// P0.2 / P0.4.4 / P0.6.4: Layered 2.5D architectural element allowing coexisting XY footprints
/// at different Z levels with stable persistent identity and explicit measurement provenance.
/// Missing vertical evidence (`z_min_mm`, `z_max_mm`, `reference_level`) MUST remain `None` (`null`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayeredArchitecturalElement {
    pub element_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub element_type: LayeredElementType,
    pub label: String,
    pub footprint_polygon: Vec<Point3D>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footprint_holes: Vec<Vec<Point3D>>,
    pub area_m2: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass_area_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_area_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_class: Option<AccuracyClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_min_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_max_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_level: Option<ElevationReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elevation_datums: Vec<ElevationReference>,
    pub projection_type: ProjectionType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drainage_direction: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spatial_relationships: Vec<SpatialRelationship25D>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_evidence: Vec<SpatialEvidenceRef>,
    pub verification_status: VerificationStatus25D,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncertainties: Vec<String>,
}

/// P2: Intermediate `MCP_SketchUp`-compatible data transfer record (data preparation ONLY;
/// never auto-builds 3D geometry while `z_min_mm`/`z_max_mm` are unverified).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SketchUpIntermediateElement {
    pub persistent_id: String,
    pub element_id: String,
    pub element_type: String,
    pub units: CadUnit,
    pub coordinate_system: CoordinateSystem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    pub footprint_polygon_mm: Vec<Point3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_min_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_max_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<f64>,
    pub layer_tag: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spatial_relationships: Vec<SpatialRelationship25D>,
    pub verification_status: VerificationStatus25D,
    /// Strictly `false` unless verified `z_min_mm` and `z_max_mm` exist (no automated 3D synthesis in alpha.11).
    pub ready_for_3d_generation: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// P2 / P0.6.3: Complete `MCP_SketchUp`-compatible intermediate envelope prepared from 2.5D recognition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SketchUpIntermediateExport {
    pub schema_version: String,
    pub data_layer: DataLayerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_revision: Option<String>,
    pub source_drawing: String,
    pub floor_label: String,
    pub units: CadUnit,
    pub auto_3d_generation_enabled: bool,
    pub elements: Vec<SketchUpIntermediateElement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocking_missing_z_element_ids: Vec<String>,
}

/// Dimensional summary in millimeters for SketchUp/BIM compatibility.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KtsDimensionsMm {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_mm2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
}

/// Canonical KTS Data interoperable CAD/architectural object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KtsCadObject {
    /// Persistent Object ID (`dwg:<drawing_id>:<handle>` or UUID).
    pub persistent_id: String,
    pub object_type: KtsObjectType,
    pub geometry: EntityGeometry,
    pub units: CadUnit,
    pub coordinate_system: CoordinateSystem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    pub dimensions: KtsDimensionsMm,
    /// AutoCAD layer name (maps to SketchUp Tag).
    pub layer_tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds_mm: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
    pub revision: u64,
}

impl KtsCadObject {
    /// Convert a raw AutoCAD entity into a KTS Data canonical object.
    pub fn from_cad_entity(
        entity: &CadEntity,
        drawing_id: &str,
        units: CadUnit,
        revision: u64,
    ) -> Self {
        let persistent_id = entity
            .persistent_id
            .clone()
            .unwrap_or_else(|| format!("dwg:{drawing_id}:{}", entity.handle));
        let factor = units.to_mm_factor();

        let (object_type, dimensions) = match &entity.geometry {
            EntityGeometry::Line { start, end } => {
                let dx = (end.x - start.x) * factor;
                let dy = (end.y - start.y) * factor;
                let dz = (end.z - start.z) * factor;
                (
                    KtsObjectType::Line,
                    KtsDimensionsMm {
                        length_mm: Some((dx * dx + dy * dy + dz * dz).sqrt()),
                        ..Default::default()
                    },
                )
            }
            EntityGeometry::Polyline { .. } => {
                (KtsObjectType::Polyline, KtsDimensionsMm::default())
            }
            EntityGeometry::Circle { radius, .. } => {
                let r_mm = radius * factor;
                (
                    KtsObjectType::Circle,
                    KtsDimensionsMm {
                        radius_mm: Some(r_mm),
                        area_mm2: Some(std::f64::consts::PI * r_mm * r_mm),
                        ..Default::default()
                    },
                )
            }
            EntityGeometry::Arc { radius, .. } => (
                KtsObjectType::Arc,
                KtsDimensionsMm {
                    radius_mm: Some(radius * factor),
                    ..Default::default()
                },
            ),
            EntityGeometry::Spline { .. } => (KtsObjectType::Polyline, KtsDimensionsMm::default()),
            EntityGeometry::Hatch { area, .. } => (
                KtsObjectType::Generic,
                KtsDimensionsMm {
                    area_mm2: area.map(|a| a * factor * factor),
                    ..Default::default()
                },
            ),
            EntityGeometry::Text { height, .. } => (
                KtsObjectType::Generic,
                KtsDimensionsMm {
                    height_mm: Some(height * factor),
                    ..Default::default()
                },
            ),
            EntityGeometry::Dimension { measurement, .. } => (
                KtsObjectType::Generic,
                KtsDimensionsMm {
                    length_mm: measurement.map(|m| m * factor),
                    ..Default::default()
                },
            ),
            EntityGeometry::BlockReference { .. } => {
                (KtsObjectType::BlockInstance, KtsDimensionsMm::default())
            }
            EntityGeometry::Ellipse {
                major_axis,
                radius_ratio,
                ..
            } => {
                let a_mm = (major_axis.x * major_axis.x + major_axis.y * major_axis.y).sqrt() * factor;
                let b_mm = a_mm * radius_ratio.abs();
                (
                    KtsObjectType::Generic,
                    KtsDimensionsMm {
                        radius_mm: Some(a_mm),
                        area_mm2: Some(std::f64::consts::PI * a_mm * b_mm),
                        ..Default::default()
                    },
                )
            }
            EntityGeometry::Leader { .. }
            | EntityGeometry::MLeader { .. }
            | EntityGeometry::Solid { .. }
            | EntityGeometry::Table { .. }
            | EntityGeometry::Generic { .. } => (KtsObjectType::Generic, KtsDimensionsMm::default()),
        };

        let bounds_mm = entity.bounds.map(|b| BoundingBox3D {
            min: crate::cad::Point3D::new(b.min.x * factor, b.min.y * factor, b.min.z * factor),
            max: crate::cad::Point3D::new(b.max.x * factor, b.max.y * factor, b.max.z * factor),
        });

        Self {
            persistent_id,
            object_type,
            geometry: entity.geometry.clone(),
            units,
            coordinate_system: CoordinateSystem::default(),
            level: None,
            material: None,
            dimensions,
            layer_tag: entity.layer.clone(),
            bounds_mm,
            metadata: entity.metadata.clone(),
            revision,
        }
    }
}
