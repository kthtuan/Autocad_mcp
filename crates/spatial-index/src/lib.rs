//! High-performance **2D XY planar** R-tree spatial index (`rstar`) for CAD entities.
//!
//! **Scope & Dimensionality:** This index operates strictly on 2D XY axis-aligned
//! bounding boxes (`[min_x, max_x] x [min_y, max_y]`). Z elevation is preserved in
//! `SpatialEntry.bounds` for inspection, **not** used in R-tree envelope pruning or
//! distance ranking. Use narrow-phase exact geometry checks in `geometry-core` to
//! distinguish broad-phase AABB hits from exact geometric intersections.

use project_schema::{BoundingBox3D, CadEntity, EntityKind};
use rstar::{PointDistance, RTree, RTreeObject, AABB};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Spatial record stored inside the R-tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialEntry {
    pub handle: String,
    pub entity_type: EntityKind,
    pub layer: String,
    pub bounds: BoundingBox3D,
}

impl RTreeObject for SpatialEntry {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [self.bounds.min.x, self.bounds.min.y],
            [self.bounds.max.x, self.bounds.max.y],
        )
    }
}

impl PointDistance for SpatialEntry {
    fn distance_2(&self, point: &[f64; 2]) -> f64 {
        let dx = if point[0] < self.bounds.min.x {
            self.bounds.min.x - point[0]
        } else if point[0] > self.bounds.max.x {
            point[0] - self.bounds.max.x
        } else {
            0.0
        };
        let dy = if point[1] < self.bounds.min.y {
            self.bounds.min.y - point[1]
        } else if point[1] > self.bounds.max.y {
            point[1] - self.bounds.max.y
        } else {
            0.0
        };
        dx * dx + dy * dy
    }
}

/// Result of a K-nearest neighbor spatial query.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NearestMatch {
    pub handle: String,
    pub entity_type: EntityKind,
    pub layer: String,
    pub bounds: BoundingBox3D,
    /// Euclidean 2D distance from query point to entity bounding box.
    pub bbox_distance: f64,
}

/// R-tree spatial index built via STR bulk-loading (`O(N log N)`).
pub struct SpatialIndex {
    tree: RTree<SpatialEntry>,
}

impl SpatialIndex {
    /// Bulk-load a set of CAD entities into an R-tree. Entities without bounds are skipped.
    pub fn bulk_load(entities: &[CadEntity]) -> Self {
        let entries: Vec<SpatialEntry> = entities
            .iter()
            .filter_map(|e| {
                let bounds = e.bounds?;
                if !bounds.min.is_finite() || !bounds.max.is_finite() {
                    return None;
                }
                Some(SpatialEntry {
                    handle: e.handle.clone(),
                    entity_type: e.entity_type.clone(),
                    layer: e.layer.clone(),
                    bounds,
                })
            })
            .collect();
        Self {
            tree: RTree::bulk_load(entries),
        }
    }

    /// Build from precomputed entries.
    pub fn from_entries(entries: Vec<SpatialEntry>) -> Self {
        Self {
            tree: RTree::bulk_load(entries),
        }
    }

    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Query all entities whose 2D bounding boxes intersect `[min_x, max_x] x [min_y, max_y]`.
    pub fn query_window(&self, min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Vec<&SpatialEntry> {
        let env = AABB::from_corners([min_x.min(max_x), min_y.min(max_y)], [min_x.max(max_x), min_y.max(max_y)]);
        self.tree.locate_in_envelope_intersecting(&env).collect()
    }

    /// Lazily iterate all indexed entries in strictly non-decreasing 2D AABB distance from `(x, y)`.
    /// Enables provably exact branch-and-bound narrow-phase K-nearest search without fixed oversampling caps.
    pub fn iter_nearest(&self, x: f64, y: f64) -> impl Iterator<Item = (&SpatialEntry, f64)> {
        self.tree
            .nearest_neighbor_iter_with_distance_2(&[x, y])
            .map(|(entry, d2)| (entry, d2.max(0.0).sqrt()))
    }

    /// Query up to `k` nearest entities to `(x, y)` ordered by increasing bounding-box distance.
    pub fn query_nearest(&self, x: f64, y: f64, k: usize) -> Vec<NearestMatch> {
        if k == 0 {
            return Vec::new();
        }
        self.tree
            .nearest_neighbor_iter_with_distance_2(&[x, y])
            .take(k)
            .map(|(entry, d2)| NearestMatch {
                handle: entry.handle.clone(),
                entity_type: entry.entity_type.clone(),
                layer: entry.layer.clone(),
                bounds: entry.bounds,
                bbox_distance: d2.max(0.0).sqrt(),
            })
            .collect()
    }

    /// Find all unique entity handle pairs whose expanded 2D bounding boxes intersect within `padding`.
    pub fn find_proximity_pairs(&self, padding: f64) -> Vec<(String, String)> {
        let mut pairs = Vec::new();
        let pad = padding.max(0.0);
        for entry in self.tree.iter() {
            let env = AABB::from_corners(
                [entry.bounds.min.x - pad, entry.bounds.min.y - pad],
                [entry.bounds.max.x + pad, entry.bounds.max.y + pad],
            );
            for other in self.tree.locate_in_envelope_intersecting(&env) {
                if entry.handle < other.handle {
                    pairs.push((entry.handle.clone(), other.handle.clone()));
                }
            }
        }
        pairs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{DrawingSpace, EntityGeometry, Point3D};
    use std::collections::BTreeMap;
    use std::time::Instant;

    fn synth_line(idx: usize, x: f64, y: f64) -> CadEntity {
        let min = Point3D::xy(x, y);
        let max = Point3D::xy(x + 100.0, y + 10.0);
        CadEntity {
            handle: format!("{:X}", 0x1000 + idx),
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
            bounds: Some(BoundingBox3D { min, max }),
            geometry: EntityGeometry::Line { start: min, end: max },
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
    fn window_and_nearest_queries_are_exact() {
        let entities = vec![
            synth_line(0, 0.0, 0.0),
            synth_line(1, 500.0, 500.0),
            synth_line(2, 1000.0, 1000.0),
        ];
        let idx = SpatialIndex::bulk_load(&entities);
        assert_eq!(idx.len(), 3);

        let hits = idx.query_window(450.0, 450.0, 650.0, 650.0);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].handle, "1001");

        let near = idx.query_nearest(510.0, 505.0, 2);
        assert_eq!(near.len(), 2);
        assert_eq!(near[0].handle, "1001");
        assert!(near[0].bbox_distance < 1e-9);
    }

    #[test]
    fn bulk_load_and_query_100k_entities_fast() {
        let count = 100_000usize;
        let entities: Vec<CadEntity> = (0..count)
            .map(|i| {
                let row = (i / 500) as f64;
                let col = (i % 500) as f64;
                synth_line(i, col * 200.0, row * 200.0)
            })
            .collect();
        let t0 = Instant::now();
        let idx = SpatialIndex::bulk_load(&entities);
        let load_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let hits = idx.query_window(1000.0, 1000.0, 2000.0, 2000.0);
        let q_ms = t1.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(idx.len(), count);
        assert!(!hits.is_empty());
        assert!(load_ms < 5000.0, "bulk_load too slow: {load_ms}ms");
        assert!(q_ms < 100.0, "window query too slow: {q_ms}ms");
    }
}
