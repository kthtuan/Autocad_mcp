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

/// Detected near-parallel slight misalignment (e.g., 2–25 mm offset between wall/GFA boundaries).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NearParallelMisalignment {
    pub handle_a: String,
    pub handle_b: String,
    pub layer_a: String,
    pub layer_b: String,
    pub offset_distance: f64,
    pub overlap_length: f64,
}

/// Genuine degree-1 dangling endpoint with source handle, layer, and WCS coordinates.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DanglingEndpoint {
    pub handle: String,
    pub layer: String,
    pub point: Point3D,
}

/// Combined v0.2 geometry & spatial quality report.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpatialQualityReport {
    pub audit: GeometryAuditReport,
    pub open_gaps: Vec<OpenGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dangling_endpoints: Vec<DanglingEndpoint>,
    pub collinear_overlaps: Vec<CollinearOverlap>,
    #[serde(default)]
    pub near_parallel_misalignments: Vec<NearParallelMisalignment>,
    pub topology: TopologySummary,
}

fn segment_parallel_offset_and_overlap(
    a1: Point3D,
    a2: Point3D,
    b1: Point3D,
    b2: Point3D,
    min_offset: f64,
    max_offset: f64,
    min_overlap: f64,
) -> Option<(f64, f64)> {
    let dx = a2.x - a1.x;
    let dy = a2.y - a1.y;
    let len_a = (dx * dx + dy * dy).sqrt();
    if len_a < min_overlap {
        return None;
    }
    let ux = dx / len_a;
    let uy = dy / len_a;

    let bdx = b2.x - b1.x;
    let bdy = b2.y - b1.y;
    let len_b = (bdx * bdx + bdy * bdy).sqrt();
    if len_b < min_overlap {
        return None;
    }
    // Check parallel within ~0.5 deg (|cross| <= 0.0087)
    let cross = ((ux * bdy - uy * bdx) / len_b).abs();
    if cross > 0.0087 {
        return None;
    }

    let tb1 = (b1.x - a1.x) * ux + (b1.y - a1.y) * uy;
    let tb2 = (b2.x - a1.x) * ux + (b2.y - a1.y) * uy;
    let ov_start = tb1.min(tb2).max(0.0);
    let ov_end = tb1.max(tb2).min(len_a);
    let ov_len = ov_end - ov_start;
    if ov_len < min_overlap {
        return None;
    }

    // Perpendicular signed distance of segment B endpoints to line A, interpolated onto [ov_start, ov_end]
    let d1 = (b1.x - a1.x) * (-uy) + (b1.y - a1.y) * ux;
    let d2 = (b2.x - a1.x) * (-uy) + (b2.y - a1.y) * ux;
    let interp_d = |t: f64| -> f64 {
        let denom = tb2 - tb1;
        if denom.abs() < 1e-9 {
            0.5 * (d1 + d2)
        } else {
            let s = ((t - tb1) / denom).clamp(0.0, 1.0);
            d1 + s * (d2 - d1)
        }
    };
    let da = interp_d(ov_start).abs();
    let db = interp_d(ov_end).abs();
    let max_perp = da.max(db);
    let avg_perp = 0.5 * (da + db);

    // Report both constant parallel offsets (e.g. 5mm/10mm) AND single-corner drifted walls (0mm -> 5mm)
    if max_perp < min_offset || max_perp > max_offset || avg_perp < 0.45 * min_offset {
        return None;
    }

    Some((max_perp, ov_len))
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
/// Backwards-compatible wrapper defaulting `same_layer_gaps_only = true`.
pub fn analyze_spatial_quality(
    entities: &[CadEntity],
    snap_tolerance: f64,
    max_gap_distance: f64,
    large_coord_threshold: f64,
) -> SpatialQualityReport {
    analyze_spatial_quality_with_options(
        entities,
        snap_tolerance,
        max_gap_distance,
        large_coord_threshold,
        true,
    )
}

/// Full configurable spatial & topological QA across BOTH `LINE` and `POLYLINE` segments.
pub fn analyze_spatial_quality_with_options(
    entities: &[CadEntity],
    snap_tolerance: f64,
    max_gap_distance: f64,
    large_coord_threshold: f64,
    same_layer_gaps_only: bool,
) -> SpatialQualityReport {
    let audit = audit_entities(entities, snap_tolerance, large_coord_threshold);

    // Collect Arc endpoints (door swings!) so open_gaps doesn't false-positive on door leaves/frames
    let mut arc_endpoints: Vec<Point3D> = Vec::new();
    for e in entities {
        if let EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } = e.geometry
        {
            arc_endpoints.push(Point3D::new(
                center.x + radius * start_angle_rad.cos(),
                center.y + radius * start_angle_rad.sin(),
                center.z,
            ));
            arc_endpoints.push(Point3D::new(
                center.x + radius * end_angle_rad.cos(),
                center.y + radius * end_angle_rad.sin(),
                center.z,
            ));
        }
    }

    // Explode BOTH Line and Polyline straight edges into segment-level indexable units
    struct SegInfo {
        source_handle: String,
        layer: String,
        a: Point3D,
        b: Point3D,
        free_a: bool,
        free_b: bool,
    }

    let mut seg_entities: Vec<CadEntity> = Vec::with_capacity(entities.len() * 2);
    let mut seg_map: HashMap<String, SegInfo> = HashMap::with_capacity(entities.len() * 2);

    // Build snapped endpoint graph first so open_gaps only evaluates genuinely dangling (degree <= 1) endpoints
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
                let key = e.handle.clone();
                let mut clone = e.clone();
                if clone.bounds.is_none() {
                    clone.bounds = compute_bounds(&clone.geometry);
                }
                seg_entities.push(clone);
                seg_map.insert(
                    key,
                    SegInfo {
                        source_handle: e.handle.clone(),
                        layer: e.layer.clone(),
                        a: *start,
                        b: *end,
                        free_a: true,
                        free_b: true,
                    },
                );
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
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

                let seg_count = if *closed && vertices.len() >= 2 {
                    vertices.len()
                } else {
                    vertices.len().saturating_sub(1)
                };
                for idx in 0..seg_count {
                    let va = &vertices[idx];
                    let vb = &vertices[(idx + 1) % vertices.len()];
                    if va.bulge.abs() > 1e-6 {
                        continue;
                    }
                    let pa = Point3D::new(va.x, va.y, *elevation);
                    let pb = Point3D::new(vb.x, vb.y, *elevation);
                    if distance_2d(pa, pb) <= snap_tolerance {
                        continue;
                    }
                    let seg_key = format!("{}#{}", e.handle, idx);
                    let mut seg_ent = e.clone();
                    seg_ent.handle = seg_key.clone();
                    seg_ent.geometry = EntityGeometry::Line { start: pa, end: pb };
                    seg_ent.bounds = compute_bounds(&seg_ent.geometry);
                    seg_entities.push(seg_ent);
                    seg_map.insert(
                        seg_key,
                        SegInfo {
                            source_handle: e.handle.clone(),
                            layer: e.layer.clone(),
                            a: pa,
                            b: pb,
                            free_a: !*closed && idx == 0,
                            free_b: !*closed && (idx + 1 == seg_count),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    let rtree = SpatialIndex::bulk_load(&seg_entities);
    let candidate_pairs = rtree.find_proximity_pairs(max_gap_distance.max(25.0));

    let mut open_gaps = Vec::new();
    let mut collinear_overlaps = Vec::new();
    let mut near_parallel_misalignments = Vec::new();
    let mut seen_ov_pairs: HashSet<(String, String)> = HashSet::new();
    let mut seen_mis_pairs: HashSet<(String, String)> = HashSet::new();
    let mut seen_gap_pairs: HashSet<(String, String)> = HashSet::new();

    let near_arc_endpoint = |p: Point3D| -> bool {
        arc_endpoints
            .iter()
            .any(|ap| distance_2d(p, *ap) <= max_gap_distance + 10.0)
    };
    let is_dangling = |p: Point3D, is_free: bool| -> bool {
        if !is_free {
            return false;
        }
        adj.get(&quant(p)).is_none_or(|nbrs| nbrs.len() <= 1)
    };

    for (ka, kb) in candidate_pairs {
        let (Some(sa), Some(sb)) = (seg_map.get(&ka), seg_map.get(&kb)) else {
            continue;
        };
        if sa.source_handle == sb.source_handle {
            continue;
        }

        let canon_pair = if sa.source_handle < sb.source_handle {
            (sa.source_handle.clone(), sb.source_handle.clone())
        } else {
            (sb.source_handle.clone(), sa.source_handle.clone())
        };

        // 1. Check collinear overlap (covers both LINE-LINE, LINE-POLYLINE, and POLYLINE-POLYLINE!)
        if let Some(ov_len) =
            segment_collinear_overlap_length(sa.a, sa.b, sb.a, sb.b, snap_tolerance)
        {
            if collinear_overlaps.len() < 1000 && seen_ov_pairs.insert(canon_pair) {
                collinear_overlaps.push(CollinearOverlap {
                    handle_a: sa.source_handle.clone(),
                    handle_b: sb.source_handle.clone(),
                    overlap_length: ov_len,
                });
            }
            continue;
        }

        // 2. Check near-parallel slight misalignment (e.g. 1.0..=25.0 mm wall/GFA offset across >= 200 mm span)
        if near_parallel_misalignments.len() < 500 {
            if let Some((perp, ov_len)) = segment_parallel_offset_and_overlap(
                sa.a,
                sa.b,
                sb.a,
                sb.b,
                snap_tolerance.max(1.0),
                25.0,
                200.0,
            ) {
                if seen_mis_pairs.insert(canon_pair.clone()) {
                    near_parallel_misalignments.push(NearParallelMisalignment {
                        handle_a: sa.source_handle.clone(),
                        handle_b: sb.source_handle.clone(),
                        layer_a: sa.layer.clone(),
                        layer_b: sb.layer.clone(),
                        offset_distance: perp,
                        overlap_length: ov_len,
                    });
                }
                continue;
            }
        }

        // 3. Check genuine dangling endpoint near-miss gaps (skip closed corners, interior polyline vertices, cross-layer noise, and door-arc endpoints)
        if same_layer_gaps_only && !sa.layer.eq_ignore_ascii_case(&sb.layer) {
            continue;
        }
        let mut best_gap: Option<(Point3D, Point3D, f64)> = None;
        for (pa, fa) in [(sa.a, sa.free_a), (sa.b, sa.free_b)] {
            if !is_dangling(pa, fa) {
                continue;
            }
            for (pb, fb) in [(sb.a, sb.free_a), (sb.b, sb.free_b)] {
                if !is_dangling(pb, fb) {
                    continue;
                }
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
            if near_arc_endpoint(pa) || near_arc_endpoint(pb) {
                continue;
            }
            if open_gaps.len() < 500 && seen_gap_pairs.insert(canon_pair) {
                open_gaps.push(OpenGap {
                    handle_a: sa.source_handle.clone(),
                    handle_b: sb.source_handle.clone(),
                    point_a: pa,
                    point_b: pb,
                    gap_distance: d,
                });
            }
        }
    }

    let node_count = adj.len();
    let dangling_endpoint_count = adj.values().filter(|nbrs| nbrs.len() == 1).count();

    let mut dangling_endpoints: Vec<DanglingEndpoint> = Vec::new();
    let mut seen_dangling: HashSet<(String, i64, i64)> = HashSet::new();
    for seg in seg_map.values() {
        for (pt, is_free) in [(seg.a, seg.free_a), (seg.b, seg.free_b)] {
            if is_dangling(pt, is_free) {
                let q = quant(pt);
                if dangling_endpoints.len() < 500
                    && seen_dangling.insert((seg.source_handle.clone(), q.0, q.1))
                {
                    dangling_endpoints.push(DanglingEndpoint {
                        handle: seg.source_handle.clone(),
                        layer: seg.layer.clone(),
                        point: pt,
                    });
                }
            }
        }
    }
    dangling_endpoints.sort_by(|a, b| a.handle.cmp(&b.handle));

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
        dangling_endpoints,
        collinear_overlaps,
        near_parallel_misalignments,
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

    #[test]
    fn detects_single_corner_5mm_tilted_wall_misalignment_and_skips_closed_corners() {
        let ents = vec![
            // Reference 15m wall edge at y=0
            mk_line("W1", 0.0, 0.0, 15000.0, 0.0),
            // Drifted wall edge: left corner 0.02mm, right corner 5.00mm off
            mk_line("W2", 0.0, -0.02, 15000.0, -5.00),
            // Two cleanly closed adjacent boxes 30mm apart (should NOT report open_gaps!)
            mk_line("B1", 0.0, 5000.0, 1000.0, 5000.0),
            mk_line("B2", 1000.0, 5000.0, 1000.0, 6000.0),
            mk_line("B3", 1000.0, 6000.0, 0.0, 6000.0),
            mk_line("B4", 0.0, 6000.0, 0.0, 5000.0),
            mk_line("C1", 1030.0, 5000.0, 2030.0, 5000.0),
            mk_line("C2", 2030.0, 5000.0, 2030.0, 6000.0),
            mk_line("C3", 2030.0, 6000.0, 1030.0, 6000.0),
            mk_line("C4", 1030.0, 6000.0, 1030.0, 5000.0),
        ];
        let rep = analyze_spatial_quality(&ents, 0.5, 50.0, 1e6);
        assert!(
            rep.near_parallel_misalignments.iter().any(|m| {
                (m.handle_a == "W1" && m.handle_b == "W2")
                    || (m.handle_a == "W2" && m.handle_b == "W1")
            }),
            "Expected 5mm tilted misalignment W1<->W2 to be detected"
        );
        assert_eq!(
            rep.open_gaps.len(),
            0,
            "Closed boxes 30mm apart must NOT produce false-positive open_gaps"
        );
    }
}
