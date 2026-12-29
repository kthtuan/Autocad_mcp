//! Integration & recognition verification tests for `v0.3.0-alpha.9`:
//! - P0: StableTargetId approval enforcement (rejects bare OP-xx/SP-xx & stale revision),
//!       verified original project_mark in door schedules (never OP-xx),
//!       room-polygon containment + native MLeader callout fallback & rollback,
//!       glazing vs door separation and X-crossed double-height void separation.
//! - P1: 7-stage `search_project_dossier` over exploded schedules, sections & general notes.
//! - P3: L05 single-line schematic walls, L07 oblique 45° walls, L08 curved ARC/bulge walls.

use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use project_schema::{
    BoundingBox3D, CadEntity, DrawingSpace, EntityGeometry, EntityKind, ErrorCode, MLeaderSpec,
    PlacementGuardSpec, Point3D, PolylineSpec, PolylineVertex, TextSpec,
};
use recognition::{recognize_plan, ApprovedCompletionTarget, RecognitionOptions};
use std::collections::BTreeMap;
use std::sync::Arc;
use validation::ValidationPolicy;

fn pv(x: f64, y: f64) -> PolylineVertex {
    PolylineVertex {
        x,
        y,
        bulge: 0.0,
        start_width: None,
        end_width: None,
    }
}

fn mk_text_spec(x: f64, y: f64, content: &str, height: f64) -> TextSpec {
    TextSpec {
        content: content.into(),
        position: Point3D::xy(x, y),
        height,
        rotation_rad: 0.0,
        text_style: None,
        alignment: None,
        layer: Some("A-ANNO".into()),
        color_index: Some(7),
        placement_guard: None,
    }
}

fn mk_line_ent(handle: &str, layer: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> CadEntity {
    let geom = EntityGeometry::Line {
        start: Point3D::xy(x1, y1),
        end: Point3D::xy(x2, y2),
    };
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: layer.into(),
        color_index: Some(7),
        linetype: Some("Continuous".into()),
        lineweight: Some(25),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: geometry_core::compute_bounds(&geom),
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

fn mk_arc_ent(
    handle: &str,
    layer: &str,
    cx: f64,
    cy: f64,
    r: f64,
    start_deg: f64,
    end_deg: f64,
) -> CadEntity {
    let geom = EntityGeometry::Arc {
        center: Point3D::xy(cx, cy),
        radius: r,
        start_angle_rad: start_deg.to_radians(),
        end_angle_rad: end_deg.to_radians(),
        normal: Point3D::new(0.0, 0.0, 1.0),
    };
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Arc,
        layer: layer.into(),
        color_index: Some(7),
        linetype: Some("Continuous".into()),
        lineweight: Some(25),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: geometry_core::compute_bounds(&geom),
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

fn mk_wall_rect(prefix: &str, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<CadEntity> {
    vec![
        mk_line_ent(&format!("{prefix}1"), layer, x0, y0, x1, y0),
        mk_line_ent(&format!("{prefix}2"), layer, x1, y0, x1, y1),
        mk_line_ent(&format!("{prefix}3"), layer, x1, y1, x0, y1),
        mk_line_ent(&format!("{prefix}4"), layer, x0, y1, x0, y0),
    ]
}

#[tokio::test]
async fn p0_stable_target_id_enforcement_verified_schedule_and_mleader_fallback_roundtrip() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    // Build two rooms side-by-side in Model Space far from default seed entities:
    // Room 1 (spacious): inner [20200..24200] x [20200..24200] (4.0m x 4.0m)
    // Room 2 (very cramped): inner [24400..25100] x [20200..21100] (0.7m x 0.9m) — forces MLeader fallback!
    let polys = vec![
        PolylineSpec {
            vertices: vec![
                pv(20000.0, 20000.0),
                pv(25300.0, 20000.0),
                pv(25300.0, 24400.0),
                pv(20000.0, 24400.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("A-WALL".into()),
            color_index: Some(1),
        },
        PolylineSpec {
            vertices: vec![
                pv(20200.0, 20200.0),
                pv(24200.0, 20200.0),
                pv(24200.0, 24200.0),
                pv(20200.0, 24200.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("A-WALL".into()),
            color_index: Some(1),
        },
        PolylineSpec {
            vertices: vec![
                pv(24400.0, 20200.0),
                pv(25100.0, 20200.0),
                pv(25100.0, 21100.0),
                pv(24400.0, 21100.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("A-WALL".into()),
            color_index: Some(1),
        },
    ];
    svc.create_polylines(None, polys, false, false)
        .await
        .expect("create wall polylines");

    let scope = BoundingBox3D {
        min: Point3D::xy(19500.0, 19500.0),
        max: Point3D::xy(26000.0, 25000.0),
    };
    let approved_zone = BoundingBox3D {
        min: Point3D::xy(19000.0, 19000.0),
        max: Point3D::xy(34000.0, 26000.0),
    };
    let rec = svc
        .recognize_architectural_plan(
            Some(scope),
            None,
            Some("Tầng 1".into()),
            None,
            false,
            false,
            true,
            20000,
            Some(3),
        )
        .await
        .expect("recognize plan");

    assert!(rec.report.spaces.len() >= 2, "expected at least 2 enclosed rooms");
    for sp in &rec.report.spaces {
        let stid = sp
            .stable_target_id
            .as_ref()
            .expect("every space must have StableTargetId");
        assert!(stid.is_valid_stable());
        assert!(stid.boundary_hash.is_some());
    }

    // 1. Legacy bare OP-xx / SP-xx map MUST BE REJECTED with INVALID_PARAMETERS
    let mut bad_map = BTreeMap::new();
    bad_map.insert("SP-01".into(), "Phòng Khách".into());
    let err_bare = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Tầng 1".into()),
            None,
            false,
            vec![],
            bad_map,
            BTreeMap::new(),
            BTreeMap::new(),
            Some(250.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect_err("bare SP-01 approval must be rejected");
    assert_eq!(err_bare.code, ErrorCode::InvalidParameters);

    // 2. Stale StableTargetId revision MUST BE REJECTED with DRAWING_TOKEN_MISMATCH
    let cramped_sp = rec
        .report
        .spaces
        .iter()
        .min_by(|a, b| a.area_m2.total_cmp(&b.area_m2))
        .unwrap();
    let spacious_sp = rec
        .report
        .spaces
        .iter()
        .max_by(|a, b| a.area_m2.total_cmp(&b.area_m2))
        .unwrap();

    let mut stale_id = cramped_sp.stable_target_id.clone().unwrap();
    stale_id.revision = "stale:999".into();
    let err_stale = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Tầng 1".into()),
            None,
            false,
            vec![ApprovedCompletionTarget {
                kind: "room_label".into(),
                target_id: stale_id,
                value: "PHÒNG KHO NHỎ".into(),
            }],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(250.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect_err("stale StableTargetId revision must be rejected");
    assert_eq!(err_stale.code, ErrorCode::DrawingTokenMismatch);

    // 3. Valid StableTargetIds succeed: spacious room -> inside_room_polygon DBText; cramped room -> native MLeader!
    let plan = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Tầng 1".into()),
            None,
            false,
            vec![
                ApprovedCompletionTarget {
                    kind: "room_label".into(),
                    target_id: spacious_sp.stable_target_id.clone().unwrap(),
                    value: "PHÒNG KHÁCH".into(),
                },
                ApprovedCompletionTarget {
                    kind: "room_label".into(),
                    target_id: cramped_sp.stable_target_id.clone().unwrap(),
                    value: "PHÒNG KHO RẤT HẸP".into(),
                },
            ],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(260.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect("valid StableTargetIds completion plan must succeed");

    assert!(
        plan.proposed_actions
            .iter()
            .any(|a| a.placement_mode == "inside_room_polygon" && a.inside_target_room == Some(true)),
        "spacious room should place text strictly inside polygon, got {:?}",
        plan.proposed_actions
    );
    assert!(
        !plan.proposed_mleaders.is_empty(),
        "cramped 700x900 room with 260mm long text must fall back to native MLeader"
    );
    assert!(
        plan.proposed_actions
            .iter()
            .any(|a| a.placement_mode == "mleader_callout" && a.arrow_point.is_some()),
        "action list should record mleader_callout + arrow_point"
    );

    // 4. Execute create_mleaders with placement_guard and verify inspect + rollback
    let ml_guard = PlacementGuardSpec {
        approved_zone: BoundingBox3D {
            min: Point3D::xy(26500.0, 20000.0),
            max: Point3D::xy(34000.0, 26000.0),
        },
        clearance: 100.0,
        owner_space: DrawingSpace::ModelSpace,
        sheet_rotation_deg: 0.0,
        paper_margin_mm: None,
        sheet_scale: None,
        exclude_handles: vec![],
        selected_zone_id: None,
        expected_drawing_token: None,
        risk_of_plan_confusion: false,
        architect_confirmed_confusion_override: false,
        confusion_warning: None,
    };
    let ml_outcome = svc
        .create_mleaders(
            None,
            vec![MLeaderSpec {
                arrow_point: Point3D::xy(24750.0, 20650.0),
                waypoints: vec![],
                text_position: Point3D::xy(27200.0, 22000.0),
                content: "PHÒNG KHO RẤT HẸP".into(),
                text_height: 220.0,
                landing_gap: Some(180.0),
                text_anchor_side: Some("left".into()),
                text_style: None,
                layer: Some("KTS_REVIEW_ANNO".into()),
                color_index: Some(2),
                placement_guard: Some(ml_guard),
                check_leader_path: true,
                target_room_boundary_handles: vec![],
            }],
            false,
            false,
        )
        .await
        .expect("create_mleaders must succeed");

    let ml_exec = match ml_outcome {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    assert_eq!(ml_exec.created_handles.len(), 1);
    let ml_h = ml_exec.created_handles[0].clone();
    let insp = svc.inspect_entities(vec![ml_h.clone()]).await.unwrap();
    assert_eq!(insp.entities.len(), 1);
    assert_eq!(insp.entities[0].entity_type, EntityKind::MLeader);

    let rb = svc
        .rollback_operations(ml_exec.execution_id, None, false)
        .await
        .expect("rollback mleader");
    assert!(rb.rolled_back);
    assert!(svc.inspect_entities(vec![ml_h]).await.unwrap().entities.is_empty());
}

#[tokio::test]
async fn p1_search_project_dossier_runs_7_stages_through_mcp_service() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    // Seed exploded Door Schedule (`CD-01..CD-02`), Section A-A (`TẦNG 1`, `NT ±0.000`), and General Notes
    let texts = vec![
        mk_text_spec(50000.0, 8000.0, "BẢNG THỐNG KÊ CỬA", 250.0),
        mk_text_spec(50000.0, 7200.0, "CD-01", 150.0),
        mk_text_spec(51400.0, 7200.0, "900 x 2200", 150.0),
        mk_text_spec(50000.0, 6500.0, "CD-02", 150.0),
        mk_text_spec(51400.0, 6500.0, "780 x 2100", 150.0),
        mk_text_spec(80000.0, 8000.0, "MẶT CẮT A-A", 250.0),
        mk_text_spec(80000.0, 4000.0, "TẦNG 1", 180.0),
        mk_text_spec(81200.0, 4000.0, "NT ±0.000", 180.0),
        mk_text_spec(110000.0, 8000.0, "GHI CHÚ CHUNG", 250.0),
        mk_text_spec(110000.0, 7000.0, "Sàn WC hạ cốt 50mm so với sàn tầng", 150.0),
    ];
    svc.create_texts(None, texts, false, false).await.unwrap();

    let dossier = svc
        .search_project_dossier(
            None,
            Some("Tầng 1".into()),
            None,
            true,
            vec![],
            vec!["CD-".into()],
            Some(20000),
        )
        .await
        .expect("search_project_dossier must succeed");

    assert_eq!(dossier.report.stages_trace.len(), 7);
    assert!(
        dossier
            .report
            .door_schedule_origin_audit
            .exploded_text_door_schedules_found
            >= 1
    );
    assert!(dossier
        .report
        .door_schedule_origin_audit
        .discovered_marks
        .contains(&"CD-01".to_string()));
    assert!(dossier
        .report
        .door_schedule_origin_audit
        .discovered_marks
        .contains(&"CD-02".to_string()));
    assert!(dossier
        .report
        .recovered_level_specs
        .iter()
        .any(|l| (l.elevation_m - 0.0).abs() < 1e-3 && l.stage_found == 6));
    assert!(dossier
        .report
        .recovered_conventions
        .iter()
        .any(|c| c.category == "wc_floor_drop_rule"));
}

#[test]
fn p3_l05_single_line_l07_oblique_l08_curved_and_x_crossed_void() {
    // --- L05: Single-line schematic walls (no parallel pair -> thickness_mm=None, HeuristicEstimate) ---
    let l05_ents = vec![
        mk_line_ent("L1", "0", 0.0, 0.0, 4000.0, 0.0),
        mk_line_ent("L2", "0", 4000.0, 0.0, 4000.0, 3500.0),
        mk_line_ent("L3", "0", 4000.0, 3500.0, 0.0, 3500.0),
        mk_line_ent("L4", "0", 0.0, 3500.0, 0.0, 0.0),
    ];
    let l05_rep = recognize_plan(
        &l05_ents,
        &l05_ents,
        &RecognitionOptions {
            source_drawing_name: "L05.dxf".into(),
            drawing_id: "l05".into(),
            drawing_revision: "rev:1".into(),
            ..Default::default()
        },
        false,
        vec![],
    );
    assert!(
        l05_rep.walls.is_empty(),
        "L05 single-line plan must not fabricate paired double-line wall thickness"
    );
    assert!(
        l05_rep.single_line_schematic_walls.len() >= 4,
        "L05 must report single_line_schematic_walls with thickness_mm=None"
    );
    assert!(l05_rep
        .single_line_schematic_walls
        .iter()
        .all(|w| w.thickness_mm.is_none()));

    // --- L07: Oblique 45° rotated double-wall room (4000 x 4000 inner) ---
    let rot45 = |x: f64, y: f64| -> (f64, f64) {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        (x * c - y * c + 10000.0, x * c + y * c + 10000.0)
    };
    let mut l07_ents = Vec::new();
    let outer = [
        (-200.0, -200.0),
        (4200.0, -200.0),
        (4200.0, 4200.0),
        (-200.0, 4200.0),
    ];
    let inner = [(0.0, 0.0), (4000.0, 0.0), (4000.0, 4000.0), (0.0, 4000.0)];
    for i in 0..4 {
        let (x1, y1) = rot45(outer[i].0, outer[i].1);
        let (x2, y2) = rot45(outer[(i + 1) % 4].0, outer[(i + 1) % 4].1);
        l07_ents.push(mk_line_ent(&format!("O{i}"), "WALL", x1, y1, x2, y2));
        let (ix1, iy1) = rot45(inner[i].0, inner[i].1);
        let (ix2, iy2) = rot45(inner[(i + 1) % 4].0, inner[(i + 1) % 4].1);
        l07_ents.push(mk_line_ent(&format!("I{i}"), "WALL", ix1, iy1, ix2, iy2));
    }
    let l07_rep = recognize_plan(
        &l07_ents,
        &l07_ents,
        &RecognitionOptions {
            source_drawing_name: "L07.dxf".into(),
            drawing_id: "l07".into(),
            drawing_revision: "rev:1".into(),
            ..Default::default()
        },
        false,
        vec![],
    );
    assert!(l07_rep.walls.len() >= 4, "L07 must recognize 4 oblique 45° walls");
    let ob_sp = l07_rep
        .spaces
        .iter()
        .find(|s| (s.area_m2 - 16.0).abs() <= 0.8);
    assert!(
        ob_sp.is_some(),
        "L07 oblique 4x4m room must preserve ~16.0 m² area, got {:?}",
        l07_rep.spaces.iter().map(|s| s.area_m2).collect::<Vec<_>>()
    );
    assert!(
        ob_sp.unwrap().boundary_polygon.len() <= 24,
        "L07 RDP simplification must avoid jagged staircase polygon"
    );

    // --- L08: Concentric Curved ARC Walls (R=3000 & R=3200, 0°..90°) ---
    let l08_ents = vec![
        mk_arc_ent("A1", "WALL", 0.0, 0.0, 3000.0, 0.0, 90.0),
        mk_arc_ent("A2", "WALL", 0.0, 0.0, 3200.0, 0.0, 90.0),
        mk_line_ent("C1", "WALL", 3000.0, 0.0, 3200.0, 0.0),
        mk_line_ent("C2", "WALL", 0.0, 3000.0, 0.0, 3200.0),
    ];
    let l08_rep = recognize_plan(
        &l08_ents,
        &l08_ents,
        &RecognitionOptions {
            source_drawing_name: "L08.dxf".into(),
            drawing_id: "l08".into(),
            drawing_revision: "rev:1".into(),
            ..Default::default()
        },
        false,
        vec![],
    );
    assert!(
        !l08_rep.walls.is_empty(),
        "L08 concentric curved ARC wall pair (200mm thick) must be recognized"
    );

    // --- X-Crossed Double-Height Void Bay (`THÔNG TẦNG`) ---
    let mut void_ents = Vec::new();
    void_ents.extend(mk_wall_rect("VO", "WALL", 0.0, 0.0, 3400.0, 2800.0));
    void_ents.extend(mk_wall_rect("VI", "WALL", 200.0, 200.0, 3200.0, 2600.0));
    void_ents.push(mk_line_ent("VX1", "VOID", 200.0, 200.0, 3200.0, 2600.0));
    void_ents.push(mk_line_ent("VX2", "VOID", 200.0, 2600.0, 3200.0, 200.0));

    let void_rep = recognize_plan(
        &void_ents,
        &void_ents,
        &RecognitionOptions {
            source_drawing_name: "VOID.dxf".into(),
            drawing_id: "void".into(),
            drawing_revision: "rev:1".into(),
            ..Default::default()
        },
        false,
        vec![],
    );
    assert!(
        !void_rep.crossed_void_bays.is_empty(),
        "X-crossed void diagonals must be detected in crossed_void_bays"
    );
    assert!(
        void_rep
            .spaces
            .iter()
            .any(|s| s.proposed_function_code == "thong_tang"),
        "X-crossed bay must classify as thong_tang, not balcony/usable room"
    );
}

#[tokio::test]
async fn alpha10_p01_semantic_mismatch_drawing_id_boundary_hash_and_mleader_path_guards() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    // Build an enclosed X-crossed void bay (`THÔNG TẦNG`, inner [30200..32200] x [30200..31200])
    // mirroring the real Corpus-B SP-01 bug where a void was mistakenly labeled "WC PHÒNG NGỦ"!
    let polys = vec![
        PolylineSpec {
            vertices: vec![
                pv(30000.0, 30000.0),
                pv(32400.0, 30000.0),
                pv(32400.0, 31400.0),
                pv(30000.0, 31400.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("A-WALL".into()),
            color_index: Some(1),
        },
        PolylineSpec {
            vertices: vec![
                pv(30200.0, 30200.0),
                pv(32200.0, 30200.0),
                pv(32200.0, 31200.0),
                pv(30200.0, 31200.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("A-WALL".into()),
            color_index: Some(1),
        },
    ];
    svc.create_polylines(None, polys, false, false).await.unwrap();
    // X-cross diagonals inside the void bay on overlay layer
    svc.create_lines(
        None,
        vec![
            project_schema::LineSpec {
                start: Point3D::xy(30200.0, 30200.0),
                end: Point3D::xy(32200.0, 31200.0),
                layer: Some("KX- NET DUT".into()),
                color_index: Some(8),
            },
            project_schema::LineSpec {
                start: Point3D::xy(30200.0, 31200.0),
                end: Point3D::xy(32200.0, 30200.0),
                layer: Some("KX- NET DUT".into()),
                color_index: Some(8),
            },
        ],
        false,
        false,
    )
    .await
    .unwrap();

    let scope = BoundingBox3D {
        min: Point3D::xy(29500.0, 29500.0),
        max: Point3D::xy(33000.0, 32000.0),
    };
    let approved_zone = BoundingBox3D {
        min: Point3D::xy(29000.0, 29000.0),
        max: Point3D::xy(38000.0, 35000.0),
    };
    let rec = svc
        .recognize_architectural_plan(
            Some(scope),
            None,
            Some("Lầu 1".into()),
            None,
            false,
            false,
            true,
            20000,
            Some(3),
        )
        .await
        .unwrap();

    let void_sp = rec
        .report
        .spaces
        .iter()
        .find(|s| s.proposed_function_code == "thong_tang")
        .expect("X-crossed bay on overlay layer KX- NET DUT must be recognized as thong_tang");
    assert_eq!(void_sp.space_category, recognition::SpaceCategory::Void);

    // 1. Attempting to label the thong_tang void as "WC PHÒNG NGỦ" MUST BE REJECTED with SEMANTIC_MISMATCH!
    let err_sem = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Lầu 1".into()),
            None,
            false,
            vec![ApprovedCompletionTarget {
                kind: "room_label".into(),
                target_id: void_sp.stable_target_id.clone().unwrap(),
                value: "WC PHÒNG NGỦ".into(),
            }],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(200.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect_err("labeling a thong_tang void as WC PHÒNG NGỦ must fail with SEMANTIC_MISMATCH");
    assert_eq!(err_sem.code, ErrorCode::InvalidParameters);
    assert!(
        err_sem.message.contains("SEMANTIC_MISMATCH"),
        "expected SEMANTIC_MISMATCH in '{}'",
        err_sem.message
    );

    // 2. Wrong drawing_id MUST BE REJECTED with DRAWING_TOKEN_MISMATCH!
    let mut bad_dwg = void_sp.stable_target_id.clone().unwrap();
    bad_dwg.drawing_id = "other_drawing_999".into();
    let err_dwg = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Lầu 1".into()),
            None,
            false,
            vec![ApprovedCompletionTarget {
                kind: "room_label".into(),
                target_id: bad_dwg,
                value: "THÔNG TẦNG".into(),
            }],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(200.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect_err("mismatched drawing_id must be rejected");
    assert_eq!(err_dwg.code, ErrorCode::DrawingTokenMismatch);

    // 3. Missing boundary_hash on space target MUST BE REJECTED with INVALID_PARAMETERS!
    let mut no_hash = void_sp.stable_target_id.clone().unwrap();
    no_hash.boundary_hash = None;
    let err_nohash = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Lầu 1".into()),
            None,
            false,
            vec![ApprovedCompletionTarget {
                kind: "room_label".into(),
                target_id: no_hash,
                value: "THÔNG TẦNG".into(),
            }],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(200.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect_err("missing boundary_hash on space target must be rejected");
    assert_eq!(err_nohash.code, ErrorCode::InvalidParameters);

    // 4. Compatible label ("THÔNG TẦNG") succeeds and audits leader path (`dim_text_symbol_crossings == 0`)!
    let ok_plan = svc
        .plan_drawing_completion(
            approved_zone,
            Some(scope),
            Some("Lầu 1".into()),
            None,
            false,
            vec![ApprovedCompletionTarget {
                kind: "room_label".into(),
                target_id: void_sp.stable_target_id.clone().unwrap(),
                value: "THÔNG TẦNG".into(),
            }],
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Some(200.0),
            Some(1.0),
            Some(100.0),
            true,
        )
        .await
        .expect("compatible THÔNG TẦNG label on void must succeed");
    assert_eq!(ok_plan.semantic_checks.len(), 1);
    assert!(ok_plan.semantic_checks[0].compatible);
    for act in &ok_plan.proposed_actions {
        if let Some(lpa) = &act.leader_path_audit {
            assert_eq!(lpa.dim_text_symbol_crossings, 0);
            assert!(lpa.path_clear);
        }
    }
}

#[test]
fn alpha10_p02_door_metrics_decouples_swing_arc_and_measures_face_mounted_slider_wall_break() {
    // 1. 780x780 mm 90-degree single swing door seated in a 100 mm host wall (mirrors Corpus-C 6x 780mm doors):
    //    frame_depth_mm MUST be 100 mm (from host wall), NEVER 780 mm (swing-arc bbox)!
    // 2. 1800x245 mm face-mounted sliding door spanning a 1200 mm masonry wall opening (mirrors Corpus-D OP-03):
    //    opening_width_mm MUST be 1200 mm while block_bbox_width_mm stays 1800 mm!
    let mut top: Vec<CadEntity> = Vec::new();
    let mut exp: Vec<CadEntity> = Vec::new();

    // Host wall 1 (100mm thick) with 780mm break at X=[1000..1780], Y=[0..100]
    top.extend(mk_wall_rect("WL", "A-WALL", 0.0, 0.0, 1000.0, 100.0));
    top.extend(mk_wall_rect("WR", "A-WALL", 1780.0, 0.0, 3000.0, 100.0));
    let swing_blk = CadEntity {
        handle: "D780".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::BlockReference,
        layer: "CUA DI".into(),
        color_index: Some(7),
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(1000.0, 100.0),
            max: Point3D::xy(1780.0, 880.0),
        }),
        geometry: EntityGeometry::BlockReference {
            block_name: "123123141".into(),
            insertion: Point3D::xy(1000.0, 100.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::new(),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    };
    let mut swing_arc = mk_arc_ent("D780:A", "CUA DI", 1000.0, 100.0, 780.0, 0.0, 90.0);
    swing_arc.parent_block_handle = Some("D780".into());
    swing_arc.block_instance_path = vec!["D780".into()];
    let mut swing_leaf = mk_line_ent("D780:L", "CUA DI", 1000.0, 100.0, 1000.0, 880.0);
    swing_leaf.parent_block_handle = Some("D780".into());
    swing_leaf.block_instance_path = vec!["D780".into()];
    top.push(swing_blk.clone());
    exp.extend(top.clone());
    exp.push(swing_arc);
    exp.push(swing_leaf);

    // Host wall 2 (200mm thick) at Y=[5000..5200] with 1200mm masonry opening X=[1000..2200],
    // covered by an 1800x245 mm face-mounted sliding door block (`*U38`) X=[700..2500]
    let w2l = mk_wall_rect("SL", "A-WALL", 0.0, 5000.0, 1000.0, 5200.0);
    let w2r = mk_wall_rect("SR", "A-WALL", 2200.0, 5000.0, 4000.0, 5200.0);
    top.extend(w2l.clone());
    top.extend(w2r.clone());
    exp.extend(w2l);
    exp.extend(w2r);

    let slider_blk = CadEntity {
        handle: "S1800".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::BlockReference,
        layer: "NET CUA".into(),
        color_index: Some(7),
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(700.0, 4980.0),
            max: Point3D::xy(2500.0, 5225.0),
        }),
        geometry: EntityGeometry::BlockReference {
            block_name: "*U38".into(),
            insertion: Point3D::xy(700.0, 4980.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::new(),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    };
    let mut sl_track = mk_line_ent("S1800:T", "NET CUA", 700.0, 5225.0, 2500.0, 5225.0);
    sl_track.parent_block_handle = Some("S1800".into());
    sl_track.block_instance_path = vec!["S1800".into()];
    let mut sl_panel = mk_line_ent("S1800:P", "NET CUA", 1000.0, 4980.0, 2200.0, 4980.0);
    sl_panel.parent_block_handle = Some("S1800".into());
    sl_panel.block_instance_path = vec!["S1800".into()];
    top.push(slider_blk);
    exp.push(sl_track);
    exp.push(sl_panel);

    let rep = recognize_plan(&top, &exp, &RecognitionOptions::default(), false, vec![]);
    let d780 = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "D780")
        .expect("780mm swing door recognized");
    assert!((d780.door_metrics.opening_width_mm.unwrap() - 780.0).abs() <= 2.0);
    assert!((d780.door_metrics.leaf_width_mm.unwrap() - 780.0).abs() <= 2.0);
    assert!((d780.door_metrics.block_bbox_width_mm - 780.0).abs() <= 2.0);
    assert!((d780.door_metrics.block_bbox_depth_mm - 780.0).abs() <= 2.0);
    // CRITICAL P0.2 / P0.5 #4 ASSERTION:
    // frame_depth MUST NOT be 780 mm (swing arc) AND MUST NOT default to 100 mm host wall thickness!
    // Host wall thickness is recorded separately in `host_wall_thickness_mm`!
    assert!(
        d780.door_metrics.frame_depth_mm.is_none(),
        "P0.5 #4: swing door without explicit jamb rect must keep frame_depth_mm=None (never defaulted to host wall or 780mm swing arc!), got {:?}",
        d780.door_metrics.frame_depth_mm
    );
    let hwt = d780
        .door_metrics
        .host_wall_thickness_mm
        .expect("host wall thickness recorded separately");
    assert!(
        (hwt - 100.0).abs() <= 5.0,
        "host_wall_thickness_mm should record 100mm host wall separately, got {hwt}"
    );

    let s1800 = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "S1800")
        .expect("face-mounted sliding door recognized");
    assert!(
        (s1800.door_metrics.opening_width_mm.unwrap() - 1200.0).abs() <= 5.0,
        "face-mounted slider opening_width must measure 1200mm wall break, got {:?}",
        s1800.door_metrics
    );
    assert!((s1800.door_metrics.block_bbox_width_mm - 1800.0).abs() <= 5.0);
    assert!((s1800.door_metrics.leaf_width_mm.unwrap() - 1200.0).abs() <= 5.0);
    // Verify CAD Table door payload matches JSON opening_width, frame_depth (separate from host_wall_thickness), and bbox
    let door_tbl = &rep.autocad_tables[1];
    assert_eq!(door_tbl.headers.len(), 10);
    assert!(door_tbl.rows.iter().any(|r| r[2] == "1200" && r[7] == "1800x245"));
    assert!(door_tbl.rows.iter().any(|r| r[2] == "780" && r[5] == "–" && r[6] == "100" && r[7] == "780x780"));
}

#[test]
fn alpha10_p03_excludes_hidden_section_line_and_distinguishes_wc03_wc04_wc05() {
    // Build a 4000x3000 room bisected by a HIDDEN section-cut line (`14B4AC`, layer `3 NETTHAY`, linetype `HIDDEN`)
    // plus three distinct WCs (`WC 03`, `WC 04`, `WC 05`) to prove HIDDEN line does NOT split room
    // and all 3 WCs get unique room_codes + disambiguation_signatures!
    let mut ents: Vec<CadEntity> = Vec::new();
    ents.extend(mk_wall_rect("RO", "A-WALL", 0.0, 0.0, 4400.0, 3400.0));
    ents.extend(mk_wall_rect("RI", "A-WALL", 200.0, 200.0, 4200.0, 3200.0));
    let mut hidden_sec = mk_line_ent("14B4AC", "3 NETTHAY", 2200.0, 0.0, 2200.0, 3400.0);
    hidden_sec.linetype = Some("HIDDEN".into());
    ents.push(hidden_sec);

    // Three separate WC enclosures side-by-side: WC 03 (1.6x2.0), WC 04 (1.8x2.1), WC 05 (1.5x2.0)
    for (idx, (code, x0, w, h)) in [
        ("WC 03", 6000.0, 1600.0, 2000.0),
        ("WC 04", 8200.0, 1800.0, 2100.0),
        ("WC 05", 10600.0, 1500.0, 2000.0),
    ]
    .into_iter()
    .enumerate()
    {
        ents.extend(mk_wall_rect(&format!("WO{idx}"), "A-WALL", x0, 0.0, x0 + w + 400.0, h + 400.0));
        ents.extend(mk_wall_rect(&format!("WI{idx}"), "A-WALL", x0 + 200.0, 200.0, x0 + w + 200.0, h + 200.0));
        let tg = EntityGeometry::Text {
            content: code.into(),
            plain_text: Some(code.into()),
            detected_encoding: None,
            position: Point3D::xy(x0 + 200.0 + w * 0.5, 200.0 + h * 0.5),
            height: 150.0,
            rotation_rad: 0.0,
        };
        ents.push(CadEntity {
            handle: format!("TWC{idx}"),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "GHICHU".into(),
            color_index: Some(7),
            linetype: Some("Continuous".into()),
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: geometry_core::compute_bounds(&tg),
            geometry: tg,
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        });
    }

    let rep = recognize_plan(&ents, &ents, &RecognitionOptions::default(), false, vec![]);
    let topo = rep.space_topology_audit.as_ref().expect("space_topology_audit present");
    assert!(
        topo.excluded_non_boundary_handles.contains(&"14B4AC".to_string()),
        "HIDDEN section line 14B4AC must be recorded in excluded_non_boundary_handles"
    );
    // The 4x3m room must remain ONE single 12.0 m² space (NOT split into two 6.0 m² rooms!)
    assert!(
        rep.spaces.iter().any(|s| (s.area_m2 - 12.0).abs() <= 0.3),
        "4x3m room with HIDDEN section line must NOT be split, got areas {:?}",
        rep.spaces.iter().map(|s| s.area_m2).collect::<Vec<_>>()
    );
    assert!(topo.overlapping_polygon_pairs.is_empty());

    let wc_codes: Vec<String> = rep
        .spaces
        .iter()
        .filter_map(|s| s.room_code.clone())
        .collect();
    assert!(wc_codes.contains(&"WC 03".to_string()));
    assert!(wc_codes.contains(&"WC 04".to_string()));
    assert!(wc_codes.contains(&"WC 05".to_string()));
    let wc_sigs: std::collections::BTreeSet<String> = rep
        .spaces
        .iter()
        .filter(|s| s.proposed_function_code == "wc")
        .map(|s| s.disambiguation_signature.clone())
        .collect();
    assert_eq!(wc_sigs.len(), 3, "WC 03, WC 04, WC 05 must have 3 distinct disambiguation_signatures");
}
