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
    let mut seen_dup_pairs: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();

    for entity in entities {
        let mut is_non_zero_z = false;
        let mut local_max_coord = 0.0_f64;

        // Check entity bounds for non-zero Z and large coordinates across ALL entity kinds (incl. BlockReference!)
        if let Some(b) = entity.bounds {
            if b.min.z.abs() > tolerance || b.max.z.abs() > tolerance {
                is_non_zero_z = true;
            }
            local_max_coord = local_max_coord
                .max(b.min.x.abs())
                .max(b.min.y.abs())
                .max(b.min.z.abs())
                .max(b.max.x.abs())
                .max(b.max.y.abs())
                .max(b.max.z.abs());
        }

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
                local_max_coord = local_max_coord.max(max_c);
                if start.z.abs() > tolerance || end.z.abs() > tolerance {
                    is_non_zero_z = true;
                }
                if distance_3d(*start, *end) <= tolerance {
                    report.zero_length_handles.push(entity.handle.clone());
                } else {
                    let key = canonical_segment_key(*start, *end, tolerance);
                    if let Some(first_handle) = line_buckets.get(&key) {
                        if first_handle != &entity.handle {
                            let pair = if first_handle < &entity.handle {
                                (first_handle.clone(), entity.handle.clone())
                            } else {
                                (entity.handle.clone(), first_handle.clone())
                            };
                            if seen_dup_pairs.insert(pair.clone()) {
                                report.duplicate_line_pairs.push(pair);
                            }
                        }
                    } else {
                        line_buckets.insert(key, entity.handle.clone());
                    }
                }
            }
            EntityGeometry::Circle { center, radius, .. } => {
                local_max_coord = local_max_coord
                    .max(center.x.abs())
                    .max(center.y.abs())
                    .max(center.z.abs());
                if center.z.abs() > tolerance {
                    is_non_zero_z = true;
                }
                if *radius <= tolerance {
                    report.zero_length_handles.push(entity.handle.clone());
                }
            }
            EntityGeometry::Arc { center, radius, .. } => {
                local_max_coord = local_max_coord
                    .max(center.x.abs())
                    .max(center.y.abs())
                    .max(center.z.abs());
                if center.z.abs() > tolerance {
                    is_non_zero_z = true;
                }
                if *radius <= tolerance {
                    report.zero_length_handles.push(entity.handle.clone());
                }
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
            } => {
                if elevation.abs() > tolerance {
                    is_non_zero_z = true;
                }
                local_max_coord = local_max_coord.max(elevation.abs());
                for v in vertices {
                    local_max_coord = local_max_coord.max(v.x.abs()).max(v.y.abs());
                }
                // Check straight polyline edges for exact duplicate segments across distinct handles
                let seg_count = if *closed && vertices.len() >= 2 {
                    vertices.len()
                } else {
                    vertices.len().saturating_sub(1)
                };
                for i in 0..seg_count {
                    let va = &vertices[i];
                    let vb = &vertices[(i + 1) % vertices.len()];
                    if va.bulge.abs() > 1e-6 {
                        continue;
                    }
                    let pa = Point3D::new(va.x, va.y, *elevation);
                    let pb = Point3D::new(vb.x, vb.y, *elevation);
                    if distance_3d(pa, pb) <= tolerance {
                        continue;
                    }
                    let key = canonical_segment_key(pa, pb, tolerance);
                    if let Some(first_handle) = line_buckets.get(&key) {
                        if first_handle != &entity.handle {
                            let pair = if first_handle < &entity.handle {
                                (first_handle.clone(), entity.handle.clone())
                            } else {
                                (entity.handle.clone(), first_handle.clone())
                            };
                            if seen_dup_pairs.insert(pair.clone()) {
                                report.duplicate_line_pairs.push(pair);
                            }
                        }
                    } else {
                        line_buckets.insert(key, entity.handle.clone());
                    }
                }
            }
            EntityGeometry::BlockReference { insertion, .. } => {
                local_max_coord = local_max_coord
                    .max(insertion.x.abs())
                    .max(insertion.y.abs())
                    .max(insertion.z.abs());
                if insertion.z.abs() > tolerance {
                    is_non_zero_z = true;
                }
            }
            EntityGeometry::Text { position, .. } | EntityGeometry::Table { position, .. } => {
                local_max_coord = local_max_coord
                    .max(position.x.abs())
                    .max(position.y.abs())
                    .max(position.z.abs());
                if position.z.abs() > tolerance {
                    is_non_zero_z = true;
                }
            }
            _ => {}
        }

        if local_max_coord > report.max_abs_coordinate {
            report.max_abs_coordinate = local_max_coord;
        }
        if local_max_coord > large_coord_threshold {
            report.large_coordinate_handles.push(entity.handle.clone());
        }
        if is_non_zero_z {
            report.non_zero_z_handles.push(entity.handle.clone());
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
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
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
