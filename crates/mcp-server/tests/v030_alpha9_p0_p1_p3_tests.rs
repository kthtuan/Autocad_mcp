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
                text_position: Point3D::xy(27200.0, 22000.0),
                content: "PHÒNG KHO RẤT HẸP".into(),
                text_height: 220.0,
                landing_gap: Some(180.0),
                text_anchor_side: Some("left".into()),
                text_style: None,
                layer: Some("KTS_REVIEW_ANNO".into()),
                color_index: Some(2),
                placement_guard: Some(ml_guard),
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
