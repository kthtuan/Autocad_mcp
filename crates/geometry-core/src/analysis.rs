use crate::metrics::distance_3d;
use project_schema::{CadEntity, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Summary of geometric quality analysis across a set of entities.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct GeometryAuditReport {
    pub entity_count: usize,
    pub duplicate_line_pairs: Vec<(String, String)>,
    pub non_zero_z_handles: Vec<String>,
    pub large_coordinate_handles: Vec<String>,
    pub zero_length_handles: Vec<String>,
    pub max_abs_coordinate: f64,
}

fn quantize_point(p: Point3D, tolerance: f64) -> (i64, i64, i64) {
    let inv = 1.0 / tolerance.max(1e-9);
    (
        (p.x * inv).round() as i64,
        (p.y * inv).round() as i64,
        (p.z * inv).round() as i64,
    )
}

fn canonical_segment_key(
    a: Point3D,
    b: Point3D,
    tolerance: f64,
) -> ((i64, i64, i64), (i64, i64, i64)) {
    let qa = quantize_point(a, tolerance);
    let qb = quantize_point(b, tolerance);
    if qa <= qb {
        (qa, qb)
    } else {
        (qb, qa)
    }
}

/// Fast O(N) spatial-hash geometry audit suitable for 1k–100k+ entities.
pub fn audit_entities(
    entities: &[CadEntity],
    tolerance: f64,
    large_coord_threshold: f64,
) -> GeometryAuditReport {
    let mut report = GeometryAuditReport {
        entity_count: entities.len(),
        ..Default::default()
    };

    let mut line_buckets: HashMap<((i64, i64, i64), (i64, i64, i64)), String> =
        HashMap::with_capacity(entities.len() / 2);

    for entity in entities {
        match &entity.geometry {
            EntityGeometry::Line { start, end } => {
                let max_c = start
                    .x
                    .abs()
                    .max(start.y.abs())
                    .max(start.z.abs())
                    .max(end.x.abs())
                    .max(end.y.abs())
                    .max(end.z.abs());
                if max_c > report.max_abs_coordinate {
                    report.max_abs_coordinate = max_c;
                }
                if max_c > large_coord_threshold {
                    report.large_coordinate_handles.push(entity.handle.clone());
                }
                if start.z.abs() > tolerance || end.z.abs() > tolerance {
                    report.non_zero_z_handles.push(entity.handle.clone());
                }
                if distance_3d(*start, *end) <= tolerance {
                    report.zero_length_handles.push(entity.handle.clone());
                } else {
                    let key = canonical_segment_key(*start, *end, tolerance);
                    if let Some(first_handle) = line_buckets.get(&key) {
                        report
                            .duplicate_line_pairs
                            .push((first_handle.clone(), entity.handle.clone()));
                    } else {
                        line_buckets.insert(key, entity.handle.clone());
                    }
                }
            }
            EntityGeometry::Circle { center, radius, .. } => {
                let max_c = center.x.abs().max(center.y.abs()).max(center.z.abs());
                if max_c > report.max_abs_coordinate {
                    report.max_abs_coordinate = max_c;
                }
                if max_c > large_coord_threshold {
                    report.large_coordinate_handles.push(entity.handle.clone());
                }
                if center.z.abs() > tolerance {
                    report.non_zero_z_handles.push(entity.handle.clone());
                }
                if *radius <= tolerance {
                    report.zero_length_handles.push(entity.handle.clone());
                }
            }
            EntityGeometry::Polyline {
                vertices,
                elevation,
                ..
            } => {
                if elevation.abs() > tolerance {
                    report.non_zero_z_handles.push(entity.handle.clone());
                }
                let mut local_max = elevation.abs();
                for v in vertices {
                    local_max = local_max.max(v.x.abs()).max(v.y.abs());
                }
                if local_max > report.max_abs_coordinate {
                    report.max_abs_coordinate = local_max;
                }
                if local_max > large_coord_threshold {
                    report.large_coordinate_handles.push(entity.handle.clone());
                }
            }
            _ => {}
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{DrawingSpace, EntityKind};
    use std::collections::BTreeMap;

    fn make_line(handle: &str, a: Point3D, b: Point3D) -> CadEntity {
        CadEntity {
            handle: handle.to_string(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "0".to_string(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: None,
            geometry: EntityGeometry::Line { start: a, end: b },
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn detects_duplicate_reversed_line_and_nonzero_z() {
        let entities = vec![
            make_line("1A", Point3D::new(0.0, 0.0, 0.0), Point3D::new(100.0, 0.0, 0.0)),
            make_line("1B", Point3D::new(100.0, 0.0, 0.0), Point3D::new(0.0, 0.0, 0.0)),
            make_line("1C", Point3D::new(0.0, 0.0, 5.0), Point3D::new(100.0, 0.0, 5.0)),
        ];
        let report = audit_entities(&entities, 1e-3, 1e6);
        assert_eq!(report.duplicate_line_pairs.len(), 1);
        assert_eq!(report.duplicate_line_pairs[0], ("1A".into(), "1B".into()));
        assert_eq!(report.non_zero_z_handles, vec!["1C".to_string()]);
    }
}
