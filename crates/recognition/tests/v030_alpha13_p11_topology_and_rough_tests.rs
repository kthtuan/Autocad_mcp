//! P1.1 Rough Linework, Fixture Disambiguation, Corridor/Skylight Taxonomy,
//! Spatial Topology Rebuild (Before/After Wall Move & Room Split), and Corpus-I Đ4/Đ6 Regression Tests.

use project_schema::{
    BoundingBox3D, CadEntity, CadUnit, DrawingSpace, EntityGeometry, EntityKind, Point3D,
    PolylineVertex,
};
use recognition::{
    disambiguate_lavabo_vs_kitchen_sink, heal_disconnected_wall_endpoints_excluding_openings,
    rebuild_spatial_topology, recognize_plan, reconcile_door_plan_vs_detail_spec,
    DoorAssemblySpec, DoorMetrics, FixtureCategory, MeasurementKind, OpeningKind, ProvenanceRef,
    RecognitionOptions, RecognizedFixture, RecognizedOpening,
};
use std::collections::BTreeMap;

fn mk_rect_poly(handle: &str, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> CadEntity {
    let geom = EntityGeometry::Polyline {
        vertices: vec![
            PolylineVertex { x: x0, y: y0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: x1, y: y0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: x1, y: y1, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: x0, y: y1, bulge: 0.0, start_width: None, end_width: None },
        ],
        closed: true,
        elevation: 0.0,
        normal: Point3D::new(0.0, 0.0, 1.0),
    };
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Polyline,
        layer: layer.into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(x0.min(x1), y0.min(y1)),
            max: Point3D::xy(x0.max(x1), y0.max(y1)),
        }),
        geometry: geom,
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    }
}

fn mk_line(handle: &str, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> CadEntity {
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: layer.into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(x0.min(x1), y0.min(y1)),
            max: Point3D::xy(x0.max(x1), y0.max(y1)),
        }),
        geometry: EntityGeometry::Line {
            start: Point3D::xy(x0, y0),
            end: Point3D::xy(x1, y1),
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

fn mk_block(
    handle: &str,
    name: &str,
    layer: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    attrs: BTreeMap<String, String>,
) -> CadEntity {
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::BlockReference,
        layer: layer.into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(x0, y0),
            max: Point3D::xy(x1, y1),
        }),
        geometry: EntityGeometry::BlockReference {
            block_name: name.into(),
            insertion: Point3D::xy(x0, y0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: attrs,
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

fn attach_parent(mut child: CadEntity, parent_handle: &str, parent_name: &str) -> CadEntity {
    child.parent_block_handle = Some(parent_handle.into());
    child.parent_block_name = Some(parent_name.into());
    child.block_instance_path = vec![parent_handle.into()];
    child.block_name_path = vec![parent_name.into()];
    child.block_depth = Some(1);
    child
}

#[test]
fn p11_01_gap_threshold_120mm_heals_micro_gap_but_preserves_openings_and_wider_breaks() {
    // 110 mm collinear gap -> healed; 140 mm gap (> 120 mm) -> NOT healed; 90 mm gap crossing an opening -> NOT healed!
    let segs = vec![
        (Point3D::xy(0.0, 0.0), Point3D::xy(1000.0, 0.0)),
        (Point3D::xy(1110.0, 0.0), Point3D::xy(2000.0, 0.0)), // 110 mm gap
        (Point3D::xy(2140.0, 0.0), Point3D::xy(3000.0, 0.0)), // 140 mm gap (> 120 mm)
        (Point3D::xy(0.0, 2000.0), Point3D::xy(1000.0, 2000.0)),
        (Point3D::xy(1090.0, 2000.0), Point3D::xy(2000.0, 2000.0)), // 90 mm gap INSIDE an opening
    ];
    let op = RecognizedOpening {
        opening_id: "OP-01".into(),
        stable_target_id: None,
        opening_kind: OpeningKind::SlidingOrFoldingDoor,
        opening_role: "door".into(),
        center: Point3D::xy(1045.0, 2000.0),
        bounds: BoundingBox3D {
            min: Point3D::xy(1000.0, 1950.0),
            max: Point3D::xy(1090.0, 2050.0),
        },
        width_mm: 90.0,
        depth_mm: 100.0,
        door_metrics: DoorMetrics::default(),
        door_assembly: None,
        measurement_kind: MeasurementKind::DirectMeasurement,
        closure_line: None,
        adjacent_space_ids: vec![],
        block_name: None,
        attributes: BTreeMap::new(),
        project_mark: None,
        mark_source_handle: None,
        mark_status: String::new(),
        evidence_codes: vec![],
        is_rough_candidate: false,
        evidence: vec![],
        provenance: ProvenanceRef {
            handle: "OP1".into(),
            source_entity_handle: None,
            block_name: None,
            block_instance_path: vec![],
            layer: "A-DOOR".into(),
            is_from_xref: false,
        },
        confidence: 0.9,
        uncertainties: vec![],
    };

    let (out, healed) = heal_disconnected_wall_endpoints_excluding_openings(&segs, &[op], 120.0);
    assert_eq!(healed, 1, "Only the 110 mm non-opening gap should be healed");
    assert_eq!(out.len(), segs.len() + 1);
}

#[test]
fn p11_02_hidden_defpoints_child_never_bloats_door_bbox_and_compact_pocket_door_detected() {
    // 720x120 mm compact pocket sliding door on neutral layer "0" with a stray DEFPOINTS construction dot 10 m away!
    let blk = mk_block("BLK_POCKET", "*U99", "0", 1000.0, 0.0, 11000.0, 120.0, BTreeMap::new());
    let children = vec![
        attach_parent(mk_rect_poly("C1", "0", 1000.0, 0.0, 1720.0, 120.0), "BLK_POCKET", "*U99"),
        attach_parent(mk_rect_poly("C2", "0", 1040.0, 35.0, 1680.0, 85.0), "BLK_POCKET", "*U99"),
        attach_parent(mk_line("C3", "0", 1000.0, 60.0, 1720.0, 60.0), "BLK_POCKET", "*U99"),
        attach_parent(mk_line("C4", "DEFPOINTS", 10990.0, 0.0, 11000.0, 10.0), "BLK_POCKET", "*U99"),
    ];
    let opts = RecognitionOptions {
        units: CadUnit::Millimeters,
        blind_mode: true,
        strip_block_names: true,
        ..Default::default()
    };
    let rep = recognize_plan(&[blk], &children, &opts, false, vec![]);
    assert_eq!(rep.openings.len(), 1, "Compact 720 mm pocket sliding door must be detected");
    let op = &rep.openings[0];
    assert!(
        (op.width_mm - 720.0).abs() <= 5.0,
        "Stray DEFPOINTS child 10m away must NOT inflate opening_width_mm (got {})",
        op.width_mm
    );
}

#[test]
fn p11_03_bed_vs_dining_and_lavabo_vs_kitchen_sink_disambiguation() {
    // 1) Dining table (1800x1400 with 4 surrounding chairs) vs Ambiguous bare rectangle (1800x1400, 0 pillows, 0 chairs)
    let b_dining = mk_block("B_DIN", "*U1", "A-FURN", 0.0, 0.0, 1800.0, 1400.0, BTreeMap::new());
    let mut exp = vec![
        attach_parent(mk_rect_poly("D0", "A-FURN", 200.0, 300.0, 1600.0, 1100.0), "B_DIN", "*U1"),
        attach_parent(mk_rect_poly("D1", "A-FURN", 350.0, 0.0, 750.0, 300.0), "B_DIN", "*U1"),
        attach_parent(mk_rect_poly("D2", "A-FURN", 1050.0, 0.0, 1450.0, 300.0), "B_DIN", "*U1"),
        attach_parent(mk_rect_poly("D3", "A-FURN", 350.0, 1100.0, 750.0, 1400.0), "B_DIN", "*U1"),
        attach_parent(mk_rect_poly("D4", "A-FURN", 1050.0, 1100.0, 1450.0, 1400.0), "B_DIN", "*U1"),
    ];
    let b_ambig = mk_block("B_AMB", "*U2", "A-FURN", 5000.0, 0.0, 6800.0, 1400.0, BTreeMap::new());
    exp.push(attach_parent(mk_rect_poly("A1", "A-FURN", 5000.0, 0.0, 6800.0, 1400.0), "B_AMB", "*U2"));
    exp.push(attach_parent(mk_rect_poly("A2", "A-FURN", 5050.0, 50.0, 6750.0, 1350.0), "B_AMB", "*U2"));

    let opts = RecognitionOptions {
        units: CadUnit::Millimeters,
        blind_mode: true,
        strip_block_names: true,
        ..Default::default()
    };
    let rep = recognize_plan(&[b_dining, b_ambig], &exp, &opts, false, vec![]);
    let din_fix = rep.fixtures.iter().find(|f| f.provenance.handle == "B_DIN").unwrap();
    assert_eq!(din_fix.category, FixtureCategory::DiningSet);

    let amb_fix = rep.fixtures.iter().find(|f| f.provenance.handle == "B_AMB").unwrap();
    assert_eq!(amb_fix.category, FixtureCategory::UnclassifiedFixture);
    assert!(amb_fix.needs_confirmation);
    assert!(amb_fix.evidence.iter().any(|e| e.contains("giuong_ngu") && e.contains("ban_an")));

    // 2) Lavabo vs KitchenSink co-occurrence disambiguation (800 mm double vanity next to toilet -> Lavabo!)
    let mk_fix = |id: &str, cat: FixtureCategory, sid: &str, w: f64| RecognizedFixture {
        fixture_id: id.into(),
        stable_target_id: None,
        category: cat,
        label: "test".into(),
        center: Point3D::ORIGIN,
        bounds: BoundingBox3D { min: Point3D::ORIGIN, max: Point3D::xy(w, 500.0) },
        width_mm: w,
        depth_mm: 500.0,
        space_id: Some(sid.into()),
        detection_basis: "geometry_signature".into(),
        evidence: vec![],
        provenance: ProvenanceRef {
            handle: id.into(),
            source_entity_handle: None,
            block_name: None,
            block_instance_path: vec![],
            layer: "A-FURN".into(),
            is_from_xref: false,
        },
        confidence: 0.85,
        needs_confirmation: false,
    };
    let mut fixtures = vec![
        mk_fix("F1", FixtureCategory::Toilet, "SP-WC", 400.0),
        mk_fix("F2", FixtureCategory::KitchenSink, "SP-WC", 820.0), // 820 mm vanity mis-seeded by size!
        mk_fix("F3", FixtureCategory::Cooktop, "SP-KIT", 700.0),
        mk_fix("F4", FixtureCategory::Lavabo, "SP-KIT", 620.0), // 620 mm compact kitchen sink!
        mk_fix("F5", FixtureCategory::Lavabo, "SP-ISO", 750.0), // isolated basin!
    ];
    disambiguate_lavabo_vs_kitchen_sink(&mut fixtures);
    assert_eq!(fixtures[1].category, FixtureCategory::Lavabo);
    assert_eq!(fixtures[3].category, FixtureCategory::KitchenSink);
    assert!(fixtures[4].needs_confirmation);
}

#[test]
fn p11_04_rebuild_spatial_topology_before_after_room_split_and_exterior_door() {
    // Build a 6000x4000 room with 1 exterior door on South wall, 1 Bed on West half, 1 Sofa on East half.
    let wall_outer = mk_rect_poly("W_OUT", "A-WALL", 0.0, 0.0, 6000.0, 4000.0);
    let mut rep = recognize_plan(&[wall_outer], &[], &RecognitionOptions::default(), false, vec![]);
    assert_eq!(rep.spaces.len(), 1);
    let orig_hash = rep.spaces[0].boundary_hash.clone();

    // Inject 1 exterior door (South wall x=1500, y=0) + 1 interior partition door (x=3000, y=2000) + 2 fixtures
    let mk_op = |id: &str, x: f64, y: f64| RecognizedOpening {
        opening_id: id.into(),
        stable_target_id: None,
        opening_kind: OpeningKind::SingleSwingDoor,
        opening_role: "door".into(),
        center: Point3D::xy(x, y),
        bounds: BoundingBox3D { min: Point3D::xy(x - 450.0, y - 100.0), max: Point3D::xy(x + 450.0, y + 100.0) },
        width_mm: 900.0,
        depth_mm: 100.0,
        door_metrics: DoorMetrics::default(),
        door_assembly: None,
        measurement_kind: MeasurementKind::DirectMeasurement,
        closure_line: None,
        adjacent_space_ids: vec!["STALE-SP-99".into()],
        block_name: None,
        attributes: BTreeMap::new(),
        project_mark: None,
        mark_source_handle: None,
        mark_status: String::new(),
        evidence_codes: vec![],
        is_rough_candidate: false,
        evidence: vec![],
        provenance: ProvenanceRef {
            handle: id.into(),
            source_entity_handle: None,
            block_name: None,
            block_instance_path: vec![],
            layer: "A-DOOR".into(),
            is_from_xref: false,
        },
        confidence: 0.9,
        uncertainties: vec![],
    };
    rep.openings.push(mk_op("OP-EXT", 1500.0, 0.0));
    rep.openings.push(mk_op("OP-INT", 3000.0, 2000.0));

    let mk_fx = |id: &str, cat: FixtureCategory, x: f64, y: f64| RecognizedFixture {
        fixture_id: id.into(),
        stable_target_id: None,
        category: cat,
        label: id.into(),
        center: Point3D::xy(x, y),
        bounds: BoundingBox3D { min: Point3D::xy(x - 400.0, y - 400.0), max: Point3D::xy(x + 400.0, y + 400.0) },
        width_mm: 800.0,
        depth_mm: 800.0,
        space_id: Some("STALE-SP-99".into()),
        detection_basis: "test".into(),
        evidence: vec![],
        provenance: ProvenanceRef {
            handle: id.into(),
            source_entity_handle: None,
            block_name: None,
            block_instance_path: vec![],
            layer: "A-FURN".into(),
            is_from_xref: false,
        },
        confidence: 0.9,
        needs_confirmation: false,
    };
    rep.fixtures.push(mk_fx("FIX-BED", FixtureCategory::Bed, 1500.0, 2000.0));
    rep.fixtures.push(mk_fx("FIX-SOFA", FixtureCategory::SofaSet, 4500.0, 2000.0));

    // Now SPLIT SP-01 at X=3000 into SP-01A [0..2900] and SP-01B [3100..6000] (200 mm partition wall)
    let mut sp_right = rep.spaces[0].clone();
    rep.spaces[0].space_id = "SP-01A".into();
    rep.spaces[0].boundary_polygon = vec![
        Point3D::xy(0.0, 0.0), Point3D::xy(2900.0, 0.0), Point3D::xy(2900.0, 4000.0), Point3D::xy(0.0, 4000.0),
    ];
    sp_right.space_id = "SP-01B".into();
    sp_right.boundary_polygon = vec![
        Point3D::xy(3100.0, 0.0), Point3D::xy(6000.0, 0.0), Point3D::xy(6000.0, 4000.0), Point3D::xy(3100.0, 4000.0),
    ];
    rep.spaces.push(sp_right);

    let audit = rebuild_spatial_topology(&mut rep);
    assert_eq!(audit.spaces_recomputed, 2);
    assert!(audit.invalidated_space_ids.contains(&"SP-01A".to_string()));
    assert!(rep.spaces[0].stable_target_id.is_none(), "Invalidated space must clear stale stable_target_id");
    assert_ne!(rep.spaces[0].boundary_hash, orig_hash);
    assert!((rep.spaces[0].area_m2 - 11.6).abs() < 0.05);
    assert!((rep.spaces[1].area_m2 - 11.6).abs() < 0.05);

    // Zero duplicate fixture counts & exact ownership
    assert_eq!(rep.fixtures[0].space_id.as_deref(), Some("SP-01A"));
    assert_eq!(rep.fixtures[1].space_id.as_deref(), Some("SP-01B"));
    assert_eq!(rep.spaces[0].contained_fixture_ids, vec!["FIX-BED"]);
    assert_eq!(rep.spaces[1].contained_fixture_ids, vec!["FIX-SOFA"]);

    // Exterior door touches ONLY 1 room; interior door touches BOTH rooms; zero stale links!
    assert_eq!(rep.openings[0].adjacent_space_ids, vec!["SP-01A"]);
    assert_eq!(rep.openings[1].adjacent_space_ids, vec!["SP-01A", "SP-01B"]);
    assert_eq!(audit.exterior_single_room_opening_ids, vec!["OP-EXT"]);
    assert_eq!(audit.duplicate_opening_links_prevented, 0);
    assert_eq!(audit.duplicate_fixture_links_prevented, 0);

    // Synchronized room schedule table reflects split areas!
    let room_tbl = rep.autocad_tables.iter().find(|t| t.title.contains("PHÒNG")).unwrap();
    assert_eq!(room_tbl.rows.len(), 2);
    assert_eq!(room_tbl.rows[0][3], "11.60");
    assert_eq!(room_tbl.rows[1][3], "11.60");
}

#[test]
fn p11_05_corpus_i_d4_d6_door_assembly_plan_vs_detail_preserves_both_sources_and_conflicts() {
    // Corpus-I Đ4 / Đ6 style: Plan shows 2-leaf swing (2200 mm) while detail shows 4-leaf folding + fixed glazing (2400 mm)
    let plan_spec = DoorAssemblySpec {
        assembly_kind: "double_swing_door".into(),
        leaf_count: Some(2),
        operation_type: "swing".into(),
        has_fixed_glazing: Some(false),
        fixed_glazing_width_mm: None,
        overall_width_mm: Some(2200.0),
        overall_height_mm: None,
        operable_leaf_width_mm: Some(2100.0),
        sill_height_mm: None,
        fire_rated: None,
        contradictions: vec![],
    };
    let detail_spec = DoorAssemblySpec {
        assembly_kind: "four_leaf_door".into(),
        leaf_count: Some(4),
        operation_type: "folding".into(),
        has_fixed_glazing: Some(true),
        fixed_glazing_width_mm: Some(400.0),
        overall_width_mm: Some(2400.0),
        overall_height_mm: Some(2600.0),
        operable_leaf_width_mm: Some(2000.0),
        sill_height_mm: None,
        fire_rated: None,
        contradictions: vec![],
    };
    let merged = reconcile_door_plan_vs_detail_spec(&plan_spec, &detail_spec, "SH-01:D4", "SH-DT:D4");
    assert!(merged.contradictions.iter().any(|c| c.contains("LEAF_COUNT_PLAN_VS_DETAIL_CONFLICT")));
    assert!(merged.contradictions.iter().any(|c| c.contains("OPERATION_TYPE_PLAN_VS_DETAIL_CONFLICT")));
    assert!(merged.contradictions.iter().any(|c| c.contains("FIXED_GLAZING_PLAN_VS_DETAIL_CONFLICT")));
    assert!(merged.contradictions.iter().any(|c| c.contains("WIDTH_PLAN_VS_DETAIL_CONFLICT")));
    assert!(merged.contradictions.iter().all(|c| c.contains("SH-01:D4") && c.contains("SH-DT:D4")));
}
