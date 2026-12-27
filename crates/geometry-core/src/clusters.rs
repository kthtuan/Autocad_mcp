//! Spatial drawing sheet / floor-plan clustering (`detect_drawing_clusters`)
//! resilient to stray outlier entities and infinite construction lines (`XLINE`).

use crate::metrics::compute_bounds;
use crate::vn_text::normalize_cad_text;
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use spatial_index::SpatialIndex;
use std::collections::{HashMap, HashSet};

/// A spatially coherent architectural drawing zone / floor-plan cluster inside ModelSpace.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DrawingCluster {
    pub cluster_id: usize,
    pub entity_count: usize,
    pub bounds: BoundingBox3D,
    pub center: Point3D,
    pub width: f64,
    pub height: f64,
    pub is_likely_outlier: bool,
    pub dominant_layers: Vec<String>,
    pub sample_titles: Vec<String>,
}

/// Summary of spatial clustering across a ModelSpace drawing.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DrawingClustersReport {
    pub total_entities_analyzed: usize,
    pub excluded_unbounded_count: usize,
    pub excluded_oversized_count: usize,
    pub cluster_gap_distance: f64,
    pub clusters: Vec<DrawingCluster>,
}

/// Partition ModelSpace entities into spatially distinct drawing clusters (e.g., individual
/// floor plans, elevations, sections, title blocks, and stray outliers) using the 2D XY R-tree.
pub fn detect_drawing_clusters(
    entities: &[CadEntity],
    cluster_gap_distance: f64,
    min_cluster_entities: usize,
) -> DrawingClustersReport {
    let gap = cluster_gap_distance.max(100.0);
    let min_ents = min_cluster_entities.max(1);

    // Collect entities with finite, non-astronomical bounds (skip XLINE/RAY/giant 1km+ outlier overlays)
    let mut usable: Vec<(usize, CadEntity, BoundingBox3D)> = Vec::with_capacity(entities.len());
    let mut excluded_unbounded = 0usize;
    let mut excluded_oversized = 0usize;

    // First gather finite entity sizes to compute a robust median span so giant 2.8km background blocks don't bridge all clusters!
    let mut finite_spans: Vec<f64> = Vec::with_capacity(entities.len());
    let mut bounds_cache: Vec<Option<BoundingBox3D>> = Vec::with_capacity(entities.len());

    for e in entities {
        let b = e.bounds.or_else(|| compute_bounds(&e.geometry));
        if let Some(bb) = b {
            if bb.min.is_finite() && bb.max.is_finite() {
                let sz = bb.size();
                let span = sz.x.max(sz.y);
                if span.is_finite() && span < 1e9 {
                    finite_spans.push(span);
                    bounds_cache.push(Some(bb));
                    continue;
                }
            }
        }
        excluded_unbounded += 1;
        bounds_cache.push(None);
    }

    finite_spans.sort_by(|a, b| a.total_cmp(b));
    let p95_span = if finite_spans.is_empty() {
        1e6
    } else {
        finite_spans[(finite_spans.len() as f64 * 0.95) as usize % finite_spans.len()]
    };
    // Any single entity spanning > 20x the 95th-percentile entity (and > 200m) is treated as a sheet/overlay frame, not a bridge
    let oversized_threshold = (p95_span * 20.0).max(200_000.0);

    for (idx, e) in entities.iter().enumerate() {
        let Some(bb) = bounds_cache[idx] else {
            continue;
        };
        let sz = bb.size();
        if sz.x.max(sz.y) > oversized_threshold {
            excluded_oversized += 1;
            continue;
        }
        let mut cloned = e.clone();
        cloned.bounds = Some(bb);
        usable.push((idx, cloned, bb));
    }

    if usable.is_empty() {
        return DrawingClustersReport {
            total_entities_analyzed: entities.len(),
            excluded_unbounded_count: excluded_unbounded,
            excluded_oversized_count: excluded_oversized,
            cluster_gap_distance: gap,
            clusters: vec![],
        };
    }

    // Union-Find over R-tree proximity pairs within `gap`
    let handle_to_local: HashMap<String, usize> = usable
        .iter()
        .enumerate()
        .map(|(li, (_, e, _))| (e.handle.clone(), li))
        .collect();

    let indexed_entities: Vec<CadEntity> = usable.iter().map(|(_, e, _)| e.clone()).collect();
    let rtree = SpatialIndex::bulk_load(&indexed_entities);
    let pairs = rtree.find_proximity_pairs(gap);

    let mut parent: Vec<usize> = (0..usable.len()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }

    for (ha, hb) in pairs {
        if let (Some(&ia), Some(&ib)) = (handle_to_local.get(&ha), handle_to_local.get(&hb)) {
            union(&mut parent, ia, ib);
        }
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..usable.len() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }

    let mut raw_clusters: Vec<DrawingCluster> = Vec::with_capacity(groups.len());
    for members in groups.values() {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut min_z = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut max_z = f64::NEG_INFINITY;
        let mut layer_counts: HashMap<String, usize> = HashMap::new();
        let mut titles: Vec<String> = Vec::new();
        let mut seen_titles: HashSet<String> = HashSet::new();

        for &li in members {
            let (_, ref e, bb) = usable[li];
            min_x = min_x.min(bb.min.x);
            min_y = min_y.min(bb.min.y);
            min_z = min_z.min(bb.min.z);
            max_x = max_x.max(bb.max.x);
            max_y = max_y.max(bb.max.y);
            max_z = max_z.max(bb.max.z);
            *layer_counts.entry(e.layer.clone()).or_insert(0) += 1;

            if titles.len() < 8 {
                let maybe_txt = match &e.geometry {
                    EntityGeometry::Text {
                        content,
                        plain_text,
                        ..
                    } => Some(
                        plain_text
                            .clone()
                            .unwrap_or_else(|| normalize_cad_text(content).plain_text),
                    ),
                    EntityGeometry::MLeader {
                        text, plain_text, ..
                    } if !text.is_empty() => Some(
                        plain_text
                            .clone()
                            .unwrap_or_else(|| normalize_cad_text(text).plain_text),
                    ),
                    _ => None,
                };
                if let Some(t) = maybe_txt {
                    let clean = t.trim().to_string();
                    if clean.len() >= 3 && seen_titles.insert(clean.clone()) {
                        titles.push(clean);
                    }
                }
            }
        }

        let mut layers_sorted: Vec<(String, usize)> = layer_counts.into_iter().collect();
        layers_sorted.sort_by(|a, b| b.1.cmp(&a.1));
        let dominant_layers = layers_sorted
            .into_iter()
            .take(5)
            .map(|(l, _)| l)
            .collect();

        let bounds = BoundingBox3D {
            min: Point3D::new(min_x, min_y, min_z),
            max: Point3D::new(max_x, max_y, max_z),
        };
        let sz = bounds.size();
        raw_clusters.push(DrawingCluster {
            cluster_id: 0,
            entity_count: members.len(),
            bounds,
            center: Point3D::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5, 0.0),
            width: sz.x,
            height: sz.y,
            is_likely_outlier: members.len() < min_ents,
            dominant_layers,
            sample_titles: titles,
        });
    }

    // Sort largest clusters first and assign sequential cluster_id = 1..N
    raw_clusters.sort_by(|a, b| b.entity_count.cmp(&a.entity_count));
    for (idx, c) in raw_clusters.iter_mut().enumerate() {
        c.cluster_id = idx + 1;
    }

    DrawingClustersReport {
        total_entities_analyzed: entities.len(),
        excluded_unbounded_count: excluded_unbounded,
        excluded_oversized_count: excluded_oversized,
        cluster_gap_distance: gap,
        clusters: raw_clusters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{DrawingSpace, EntityKind};
    use std::collections::BTreeMap;

    fn make_line(handle: &str, x: f64, y: f64) -> CadEntity {
        CadEntity {
            handle: handle.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "WALL".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: None,
            geometry: EntityGeometry::Line {
                start: Point3D::xy(x, y),
                end: Point3D::xy(x + 1000.0, y),
            },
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
    fn separates_two_floor_plans_and_flags_stray_outlier() {
        let mut ents = Vec::new();
        for i in 0..10 {
            ents.push(make_line(&format!("F1_{i}"), i as f64 * 200.0, 0.0));
            ents.push(make_line(&format!("F2_{i}"), 50_000.0 + i as f64 * 200.0, 0.0));
        }
        ents.push(make_line("STRAY", -200_000.0, 100_000.0));

        let rep = detect_drawing_clusters(&ents, 2000.0, 3);
        assert_eq!(rep.clusters.len(), 3);
        assert_eq!(rep.clusters[0].entity_count, 10);
        assert_eq!(rep.clusters[1].entity_count, 10);
        assert!(!rep.clusters[0].is_likely_outlier);
        assert!(rep.clusters[2].is_likely_outlier);
    }
}
