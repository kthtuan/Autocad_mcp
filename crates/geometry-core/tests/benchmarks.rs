//! Reproducible performance benchmark suite for 1,000, 10,000, and 100,000 CAD entities.
//! Run with: `cargo test -p geometry-core --test benchmarks --release -- --nocapture`

use geometry_core::{audit_entities, compute_bounds};
use project_schema::{CadEntity, DrawingSpace, EntityGeometry, EntityKind, Point3D};
use std::collections::BTreeMap;
use std::time::Instant;

fn generate_synthetic_drawing(count: usize) -> Vec<CadEntity> {
    let mut entities = Vec::with_capacity(count);
    for i in 0..count {
        let row = (i / 100) as f64;
        let col = (i % 100) as f64;
        let z = if i % 500 == 0 { 12.5 } else { 0.0 };
        let start = Point3D::new(col * 1000.0, row * 1000.0, z);
        let end = Point3D::new(col * 1000.0 + 800.0, row * 1000.0, z);
        let geom = EntityGeometry::Line { start, end };
        entities.push(CadEntity {
            handle: format!("{:X}", 0x10000 + i),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: if i % 2 == 0 { "A-WALL".into() } else { "A-GRID".into() },
            color_index: Some(7),
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: compute_bounds(&geom),
            geometry: geom,
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        });
    }
    // Inject 10 deliberate duplicate lines for verification
    for dup in 0..10.min(count) {
        let mut clone = entities[dup].clone();
        clone.handle = format!("DUP{:X}", dup);
        entities.push(clone);
    }
    entities
}

#[test]
fn benchmark_geometry_audit_1k_10k_100k() {
    for &size in &[1_000usize, 10_000, 100_000] {
        let entities = generate_synthetic_drawing(size);
        let t0 = Instant::now();
        let report = audit_entities(&entities, 1e-3, 1e6);
        let elapsed = t0.elapsed();

        println!(
            "[BENCHMARK] entities={} | audit_ms={:.2} | duplicates={} | nonzero_z={}",
            report.entity_count,
            elapsed.as_secs_f64() * 1000.0,
            report.duplicate_line_pairs.len(),
            report.non_zero_z_handles.len()
        );

        assert_eq!(report.entity_count, size + 10);
        assert_eq!(report.duplicate_line_pairs.len(), 10);
        // Ensure O(N) performance stays well under 5 seconds even for 100k entities
        assert!(
            elapsed.as_secs_f64() < 5.0,
            "Audit of {size} entities exceeded 5s budget: {:?}",
            elapsed
        );
    }
}
