//! R-tree powered spatial topology analysis:
//! open endpoint gaps, partial collinear overlaps, connected components,
//! dangling endpoints, and closed loop cycle counts.

use crate::analysis::{audit_entities, GeometryAuditReport};
use crate::metrics::{compute_bounds, distance_2d};
use project_schema::{CadEntity, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use spatial_index::SpatialIndex;
use std::collections::{HashMap, HashSet, VecDeque};

/// Detected near-miss open gap between two entity endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OpenGap {
    pub handle_a: String,
    pub handle_b: String,
    pub point_a: Point3D,
    pub point_b: Point3D,
    pub gap_distance: f64,
}

/// Detected partial or full collinear overlap between two distinct line segments.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CollinearOverlap {
    pub handle_a: String,
    pub handle_b: String,
    pub overlap_length: f64,
}

/// Graph topology metrics derived from snapped endpoints.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TopologySummary {
    pub node_count: usize,
    pub edge_count: usize,
    pub connected_components: usize,
    pub dangling_endpoint_count: usize,
    /// Cycle rank `E - V + C` (number of independent closed loops).
    pub independent_closed_loops: usize,
}

/// Combined v0.2 geometry & spatial quality report.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpatialQualityReport {
    pub audit: GeometryAuditReport,
    pub open_gaps: Vec<OpenGap>,
    pub collinear_overlaps: Vec<CollinearOverlap>,
    pub topology: TopologySummary,
}

fn segment_collinear_overlap_length(
    a1: Point3D,
    a2: Point3D,
    b1: Point3D,
    b2: Point3D,
    tol: f64,
) -> Option<f64> {
    let dx = a2.x - a1.x;
    let dy = a2.y - a1.y;
    let len_a = (dx * dx + dy * dy).sqrt();
    if len_a <= tol {
        return None;
    }
    let ux = dx / len_a;
    let uy = dy / len_a;

    // Perpendicular distance from b1 and b2 to infinite line A
    let perp_b1 = ((b1.x - a1.x) * (-uy) + (b1.y - a1.y) * ux).abs();
    let perp_b2 = ((b2.x - a1.x) * (-uy) + (b2.y - a1.y) * ux).abs();
    if perp_b1 > tol || perp_b2 > tol {
        return None;
    }

    // Project b1 and b2 onto line A axis
    let tb1 = (b1.x - a1.x) * ux + (b1.y - a1.y) * uy;
    let tb2 = (b2.x - a1.x) * ux + (b2.y - a1.y) * uy;
    let b_min = tb1.min(tb2);
    let b_max = tb1.max(tb2);

    let ov_start = b_min.max(0.0);
    let ov_end = b_max.min(len_a);
    let ov_len = ov_end - ov_start;
    if ov_len > tol {
        Some(ov_len)
    } else {
        None
    }
}

/// Run comprehensive spatial & topological QA using `spatial-index` R-tree broad-phase.
pub fn analyze_spatial_quality(
    entities: &[CadEntity],
    snap_tolerance: f64,
    max_gap_distance: f64,
    large_coord_threshold: f64,
) -> SpatialQualityReport {
    let audit = audit_entities(entities, snap_tolerance, large_coord_threshold);

    // Ensure bounds are populated for R-tree indexing
    let mut indexed_entities = Vec::with_capacity(entities.len());
    let mut by_handle: HashMap<String, (Point3D, Point3D)> = HashMap::new();
    for e in entities {
        if let EntityGeometry::Line { start, end } = e.geometry {
            by_handle.insert(e.handle.clone(), (start, end));
        }
        let mut clone = e.clone();
        if clone.bounds.is_none() {
            clone.bounds = compute_bounds(&clone.geometry);
        }
        indexed_entities.push(clone);
    }

    let rtree = SpatialIndex::bulk_load(&indexed_entities);
    let candidate_pairs = rtree.find_proximity_pairs(max_gap_distance);

    let mut open_gaps = Vec::new();
    let mut collinear_overlaps = Vec::new();

    for (ha, hb) in candidate_pairs {
        let (Some(&(a1, a2)), Some(&(b1, b2))) = (by_handle.get(&ha), by_handle.get(&hb)) else {
            continue;
        };

        // Check collinear overlap
        if let Some(ov_len) = segment_collinear_overlap_length(a1, a2, b1, b2, snap_tolerance) {
            collinear_overlaps.push(CollinearOverlap {
                handle_a: ha.clone(),
                handle_b: hb.clone(),
                overlap_length: ov_len,
            });
            continue;
        }

        // Check endpoint near-miss gaps (snap_tolerance < d <= max_gap_distance)
        let mut best_gap: Option<(Point3D, Point3D, f64)> = None;
        for pa in [a1, a2] {
            for pb in [b1, b2] {
                let d = distance_2d(pa, pb);
                if d <= snap_tolerance {
                    best_gap = None;
                    break;
                }
                if d <= max_gap_distance {
                    if best_gap.is_none_or(|(_, _, prev)| d < prev) {
                        best_gap = Some((pa, pb, d));
                    }
                }
            }
        }
        if let Some((pa, pb, d)) = best_gap {
            if open_gaps.len() < 500 {
                open_gaps.push(OpenGap {
                    handle_a: ha,
                    handle_b: hb,
                    point_a: pa,
                    point_b: pb,
                    gap_distance: d,
                });
            }
        }
    }

    // Build snapped endpoint graph for topology summary
    let inv = 1.0 / snap_tolerance.max(1e-6);
    let quant = |p: Point3D| ((p.x * inv).round() as i64, (p.y * inv).round() as i64);

    let mut adj: HashMap<(i64, i64), Vec<(i64, i64)>> = HashMap::new();
    let mut edge_count = 0usize;

    for e in entities {
        match &e.geometry {
            EntityGeometry::Line { start, end } => {
                let u = quant(*start);
                let v = quant(*end);
                if u != v {
                    adj.entry(u).or_default().push(v);
                    adj.entry(v).or_default().push(u);
                    edge_count += 1;
                }
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
            } => {
                for w in vertices.windows(2) {
                    let u = quant(Point3D::new(w[0].x, w[0].y, *elevation));
                    let v = quant(Point3D::new(w[1].x, w[1].y, *elevation));
                    if u != v {
                        adj.entry(u).or_default().push(v);
                        adj.entry(v).or_default().push(u);
                        edge_count += 1;
                    }
                }
                if *closed && vertices.len() >= 2 {
                    let u = quant(Point3D::new(
                        vertices.last().unwrap().x,
                        vertices.last().unwrap().y,
                        *elevation,
                    ));
                    let v = quant(Point3D::new(vertices[0].x, vertices[0].y, *elevation));
                    if u != v {
                        adj.entry(u).or_default().push(v);
                        adj.entry(v).or_default().push(u);
                        edge_count += 1;
                    }
                }
            }
            _ => {}
        }
    }

    let node_count = adj.len();
    let dangling_endpoint_count = adj.values().filter(|nbrs| nbrs.len() == 1).count();

    let mut visited: HashSet<(i64, i64)> = HashSet::with_capacity(node_count);
    let mut connected_components = 0usize;
    for &start_node in adj.keys() {
        if !visited.insert(start_node) {
            continue;
        }
        connected_components += 1;
        let mut q = VecDeque::new();
        q.push_back(start_node);
        while let Some(cur) = q.pop_front() {
            if let Some(nbrs) = adj.get(&cur) {
                for &n in nbrs {
                    if visited.insert(n) {
                        q.push_back(n);
                    }
                }
            }
        }
    }

    let independent_closed_loops = (edge_count + connected_components).saturating_sub(node_count);

    SpatialQualityReport {
        audit,
        open_gaps,
        collinear_overlaps,
        topology: TopologySummary {
            node_count,
            edge_count,
            connected_components,
            dangling_endpoint_count,
            independent_closed_loops,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{DrawingSpace, EntityKind};
    use std::collections::BTreeMap;

    fn mk_line(h: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> CadEntity {
        let g = EntityGeometry::Line {
            start: Point3D::xy(x1, y1),
            end: Point3D::xy(x2, y2),
        };
        CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "A-WALL".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: compute_bounds(&g),
            geometry: g,
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn detects_open_gap_overlap_and_closed_loop_topology() {
        let ents = vec![
            // Closed square (4 lines -> 1 independent loop)
            mk_line("1", 0.0, 0.0, 1000.0, 0.0),
            mk_line("2", 1000.0, 0.0, 1000.0, 1000.0),
            mk_line("3", 1000.0, 1000.0, 0.0, 1000.0),
            mk_line("4", 0.0, 1000.0, 0.0, 0.0),
            // Partial collinear overlap on bottom wall [200..800]
            mk_line("5", 200.0, 0.0, 800.0, 0.0),
            // Open gap of 15 mm at (2000, 0) vs (2015, 0)
            mk_line("6", 1500.0, 0.0, 2000.0, 0.0),
            mk_line("7", 2015.0, 0.0, 2500.0, 0.0),
        ];
        let rep = analyze_spatial_quality(&ents, 1e-2, 50.0, 1e6);
        assert_eq!(rep.collinear_overlaps.len(), 1);
        assert!((rep.collinear_overlaps[0].overlap_length - 600.0).abs() < 1e-3);
        assert_eq!(rep.open_gaps.len(), 1);
        assert!((rep.open_gaps[0].gap_distance - 15.0).abs() < 1e-3);
        assert!(rep.topology.independent_closed_loops >= 1);
        assert!(rep.topology.dangling_endpoint_count >= 4);
    }
}
