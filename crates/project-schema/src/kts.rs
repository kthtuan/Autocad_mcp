//! KTS Data cross-application architectural object schema.
//! Designed for future bidirectional interoperability between `MCP_AutoCAD`
//! (2D/3D DWG) and `MCP_Sketchup` (3D SKP).

use crate::cad::{BoundingBox3D, CadEntity, CadUnit, CoordinateSystem, EntityGeometry};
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
    Generic,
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
