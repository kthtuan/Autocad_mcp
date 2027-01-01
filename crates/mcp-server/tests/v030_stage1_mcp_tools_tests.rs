//! Stage 1 Native MCP Tools Integration Tests:
//! Verifies all 48 registered MCP tools (45 baseline + 3 Stage 1 read-only tools):
//!   1. `normalize_plan_for_audit`
//!   2. `evaluate_architectural_feasibility`
//!   3. `export_takeoff_summary`
//! Plus full schema fidelity, fail-closed `user_intent` governance, derived-wall rejection,
//! 4-state/tri-state environmental verification, and per-entity handle provenance on takeoff!

use mcp_server::mcp::AutoCadMcpServer;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::AutoCadMcpService;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use validation::ValidationPolicy;

fn make_service() -> (AutoCadMcpService, AutoCadMcpServer) {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());
    let mcp = AutoCadMcpServer::new(svc.clone());
    (svc, mcp)
}

#[tokio::test]
async fn stage1_01_mcp_tools_list_exposes_48_tools_including_stage1_read_only_tools() {
    let (_svc, mcp) = make_service();
    let names: HashSet<String> = mcp.list_tool_names().into_iter().collect();
    assert!(
        names.len() >= 48,
        "Expected at least 48 MCP tools (45 alpha.13 + 3 Stage 1 read-only tools), got {}: {:?}",
        names.len(),
        names
    );
    for required in [
        "normalize_plan_for_audit",
        "evaluate_architectural_feasibility",
        "export_takeoff_summary",
    ] {
        assert!(
            names.contains(required),
            "Missing Stage 1 native MCP tool: {required}"
        );
    }
}

#[tokio::test]
async fn stage1_02_normalize_plan_for_audit_preserves_schema_handles_and_rejects_cross_wall_id() {
    let (svc, _mcp) = make_service();
    let raw_plan = json!({
        "drawing_id": "dwg_stage1_unit",
        "drawing_revision": "rev_1",
        "data_truncated": false,
        "spaces": [
            {
                "space_id": "SP-06",
                "existing_name": "PHÒNG NGỦ 1",
                "proposed_function": "Phòng Ngủ",
                "proposed_function_code": "phong_ngu",
                "space_boundary_kind": "physical_room",
                "measurement_kind": "direct_measurement",
                "area_m2": 14.0,
                "boundary_polygon": [
                    {"x": 0.0, "y": 0.0},
                    {"x": 4000.0, "y": 0.0},
                    {"x": 4000.0, "y": 3500.0},
                    {"x": 0.0, "y": 3500.0}
                ]
            },
            {
                "space_id": "SP-16",
                "existing_name": "SẢNH THANG",
                "proposed_function": "Sảnh tầng",
                "proposed_function_code": "sanh_thang",
                "space_boundary_kind": "continuous_circulation",
                "measurement_kind": "direct_measurement",
                "area_m2": 10.0,
                "boundary_polygon": [
                    {"x": 4200.0, "y": 0.0},
                    {"x": 7000.0, "y": 0.0},
                    {"x": 7000.0, "y": 3500.0},
                    {"x": 4200.0, "y": 3500.0}
                ]
            }
        ],
        "walls": [
            {
                "wall_id": "WALL-W",
                "thickness_mm": 200.0,
                "length_mm": 3500.0,
                "bounds": {"min": {"x": -200.0, "y": 0.0}, "max": {"x": 0.0, "y": 3500.0}},
                "provenance": {"handle": "H_WALL_W", "layer": "NETCAT"}
            },
            {
                "wall_id": "WALL-E",
                "thickness_mm": 200.0,
                "length_mm": 3500.0,
                "bounds": {"min": {"x": 4000.0, "y": 0.0}, "max": {"x": 4200.0, "y": 3500.0}},
                "provenance": {"handle": "H_WALL_E", "layer": "NETCAT"}
            }
        ],
        "openings": [
            {
                "opening_id": "OP-SLIDE",
                "opening_kind": "sliding_or_folding_door",
                "opening_role": "door",
                "width_mm": 3000.0,
                "bounds": {"min": {"x": 500.0, "y": -200.0}, "max": {"x": 3500.0, "y": 0.0}},
                "closure_line": [{"x": 500.0, "y": 0.0}, {"x": 3500.0, "y": 0.0}],
                "adjacent_space_ids": ["SP-06"],
                "block_name": "cualua3canh",
                "provenance": {"handle": "H_SLIDE_1", "layer": "NCUA", "block_instance_path": ["BLK_A"]}
            },
            {
                "opening_id": "OP-OUTSIDE",
                "opening_kind": "window",
                "opening_role": "window",
                "width_mm": 680.0,
                "bounds": {"min": {"x": 4400.0, "y": -50.0}, "max": {"x": 5080.0, "y": 50.0}},
                "closure_line": [{"x": 4400.0, "y": 0.0}, {"x": 5080.0, "y": 0.0}],
                "adjacent_space_ids": ["SP-06", "SP-16"],
                "provenance": {"handle": "H_OUT_13", "layer": "LAYER5"}
            }
        ],
        "fixtures": []
    });

    let res = svc
        .normalize_plan_for_audit(
            "SP-06".into(),
            Some(raw_plan),
            None,
            None,
            None,
            None,
            false,
            false,
            false,
            20000,
            None,
            350.0,
            false,
        )
        .await
        .expect("normalize_plan_for_audit must succeed");

    assert_eq!(res.source_mode, "provided_raw_plan");
    let ns = &res.normalized_scenario;
    let accepted = ns["accepted_openings"].as_array().unwrap();
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0]["id"], "OP-SLIDE");
    assert_eq!(accepted[0]["kind"], "sliding_door");
    assert_eq!(accepted[0]["source_handles"], json!(["H_SLIDE_1"]));
    assert_eq!(accepted[0]["block_instance_path"], json!(["BLK_A"]));
    assert_eq!(accepted[0]["is_exterior"], json!(true));
    assert_eq!(
        ns["opening_audit_summary"]["rejected_linked_id_outside_count"],
        json!(1)
    );
    assert_eq!(
        ns["verified_cad_walls"][0]["wall_provenance"],
        json!("verified_cad_wall_entity")
    );
    assert_eq!(
        ns["derived_boundary_walls"][0]["wall_provenance"],
        json!("derived_from_room_boundary")
    );
}

#[tokio::test]
async fn stage1_03_evaluate_architectural_feasibility_enforces_fail_closed_gates() {
    let (svc, _mcp) = make_service();
    let base_room = json!([
        [0.0, 0.0], [4500.0, 0.0], [4500.0, 4000.0], [0.0, 4000.0]
    ]);
    let derived_walls = json!([
        {"id": "D1", "segment": [[0.0, 0.0], [0.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": false},
        {"id": "D2", "segment": [[4500.0, 0.0], [4500.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": false}
    ]);
    let proposal = json!({
        "wall_axis_segment": [[0.0, 2000.0], [4500.0, 2000.0]],
        "wall_thickness_mm": 100.0,
        "secondary_space_function": "workspace"
    });

    // 1. Missing user_intent -> FAIL CLOSED with zero design proposals!
    let r_miss = svc
        .evaluate_architectural_feasibility(
            json!({
                "room_polygon": base_room,
                "host_solid_walls": derived_walls,
                "host_openings": [],
                "furniture": [],
                "proposal": proposal,
            }),
            None,
            None,
            None,
            true,
        )
        .await
        .expect("missing intent call must return fail-closed audit");
    assert_eq!(r_miss.evaluation["allow_write"], json!(false));
    assert_eq!(
        r_miss.evaluation["permissions"]["design_proposal_allowed"],
        json!(false)
    );
    assert!(r_miss.evaluation["non_invasive_alternative"].is_null());
    let miss_codes: Vec<&str> = r_miss.evaluation["rejection_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["code"].as_str())
        .collect();
    assert!(miss_codes.contains(&"USER_INTENT_MISSING_OR_UNKNOWN"));
    assert!(miss_codes.contains(&"WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY"));
    assert!(miss_codes.contains(&"ENVIRONMENTAL_DATA_UNVERIFIED_CANNOT_AUTHORIZE_WRITE"));

    // 2. read_audit_only -> FORBIDS design change & emits null alternative!
    let r_ro = svc
        .evaluate_architectural_feasibility(
            json!({
                "user_intent": "read_audit_only",
                "room_polygon": base_room,
                "host_solid_walls": derived_walls,
                "host_openings": [],
                "furniture": [],
            }),
            None,
            None,
            None,
            true,
        )
        .await
        .expect("read_audit_only without proposal must succeed fail-closed");
    assert_eq!(r_ro.evaluation["allow_write"], json!(false));
    assert_eq!(
        r_ro.evaluation["permissions"]["design_proposal_allowed"],
        json!(false)
    );
    assert_eq!(
        r_ro.evaluation["rejection_reasons"][0]["code"],
        json!("USER_INTENT_FORBIDS_DESIGN_CHANGE")
    );
}

#[tokio::test]
async fn stage1_04_export_takeoff_summary_runs_live_and_preserves_governance_and_provenance() {
    let (svc, _mcp) = make_service();
    let res = svc
        .export_takeoff_summary(None, None, None, Some("Tầng 1".into()), Some("PA1".into()), false, false, false, 20000, None, None)
        .await
        .expect("export_takeoff_summary must succeed on mock bridge");
    assert_eq!(res.source_mode, "live_autocad_scan");
    assert!(res.drawing_token.is_some());
    assert!(!res.summary.provenance_summary.boq_release_allowed);
    assert_eq!(res.summary.provenance_summary.approved_model, 0);
    assert!(!res.summary.provenance_summary.drawing_id.is_empty());
}

#[tokio::test]
async fn stage1_05_grid_cell_mm_and_missing_boundary_verified_fail_closed_via_mcp_service() {
    let (svc, _mcp) = make_service();

    // 1. normalize_plan_for_audit preserves grid_cell_mm=105.0 and NEVER sets boundary_verified=true on grid_estimate!
    let raw_grid_plan = json!({
        "drawing_id": "dwg_stage1_r2",
        "drawing_revision": "rev:2",
        "units": "millimeters",
        "grid_cell_mm": 105.0,
        "data_truncated": false,
        "spaces": [{
            "space_id": "SP-06",
            "existing_name": "P. NGỦ 1",
            "proposed_function": "Phòng Ngủ",
            "proposed_function_code": "phong_ngu",
            "boundary_kind": "wall_enclosed",
            "measurement_kind": "grid_estimate",
            "grid_cell_mm": 105.0,
            "area_m2": 14.43,
            "polygon_area_m2": 14.4286,
            "perimeter_m": 16.0,
            "boundary_hash": "hash_sp06_r2",
            "bounds": {"min": {"x": 0.0, "y": 0.0, "z": 0.0}, "max": {"x": 4000.0, "y": 3600.0, "z": 0.0}},
            "source_handles": ["HW1", "HW2"],
            "source_refs": [],
            "needs_confirmation": true,
            "confirmation_status": "chờ_xác_nhận",
            "floor_label": "Tầng 2",
            "option_label": "PA1",
            "measurement_rule": "lưới 105mm",
            "evidence": [],
            "confidence": 0.9,
            "boundary_polygon": [
                {"x": 0.0, "y": 0.0}, {"x": 4000.0, "y": 0.0},
                {"x": 4000.0, "y": 3495.0}, {"x": 3895.0, "y": 3495.0},
                {"x": 3895.0, "y": 3600.0}, {"x": 220.0, "y": 3600.0},
                {"x": 220.0, "y": 3495.0}, {"x": 0.0, "y": 3495.0}
            ]
        }],
        "walls": [
            {"wall_id": "W1", "thickness_mm": 200.0, "length_mm": 3600.0, "bounds": {"min": {"x": -200.0, "y": 0.0, "z": 0.0}, "max": {"x": 0.0, "y": 3600.0, "z": 0.0}}, "provenance": {"handle": "HW1", "layer": "NETCAT", "is_from_xref": false}, "footprint_area_m2": 0.72, "overlap_status": "unique", "measurement_kind": "direct_measurement", "confidence": 0.9, "evidence": [], "center": {"x": -100.0, "y": 1800.0, "z": 0.0}, "direction": "vertical"},
            {"wall_id": "W2", "thickness_mm": 200.0, "length_mm": 3600.0, "bounds": {"min": {"x": 4000.0, "y": 0.0, "z": 0.0}, "max": {"x": 4200.0, "y": 3600.0, "z": 0.0}}, "provenance": {"handle": "HW2", "layer": "NETCAT", "is_from_xref": false}, "footprint_area_m2": 0.72, "overlap_status": "unique", "measurement_kind": "direct_measurement", "confidence": 0.9, "evidence": [], "center": {"x": 4100.0, "y": 1800.0, "z": 0.0}, "direction": "vertical"}
        ],
        "columns": [],
        "openings": [],
        "fixtures": [],
        "source_drawing_name": "stage1_r2.dwg",
        "floor_label": "Tầng 2",
        "option_label": "PA1",
        "blind_stats": serde_json::to_value(recognition::BlindFilterStats::default()).unwrap(),
        "input_top_entity_count": 3,
        "input_expanded_entity_count": 3,
        "needs_confirmation": [],
        "autocad_tables": []
    });

    let norm = svc
        .normalize_plan_for_audit(
            "SP-06".into(),
            Some(raw_grid_plan.clone()),
            None, None, None, None, false, false, false, 20000, None, 350.0, false,
        )
        .await
        .expect("normalize_plan_for_audit must succeed");
    let ba = &norm.normalized_scenario["boundary_integrity_audit"];
    assert_eq!(ba["boundary_verified"], json!(false));
    assert_eq!(ba["boundary_verification_status"], json!("unverified_grid_estimate"));
    assert_eq!(ba["grid_cell_mm"], json!(105.0));
    assert_eq!(ba["short_raster_step_edges"], json!(3));

    // 2. export_takeoff_summary propagates grid_cell_mm=105.0, explicit scope metadata & locks BOQ
    let sum_full = svc
        .export_takeoff_summary(
            Some(raw_grid_plan.clone()),
            None, None, None, None, false, false, false, 20000, None, None,
        )
        .await
        .expect("full export_takeoff_summary must succeed");
    assert_eq!(sum_full.summary.provenance_summary.scope_kind, "full_floor");
    assert_eq!(sum_full.summary.provenance_summary.space_id_filter, None);

    let sum = svc
        .export_takeoff_summary(
            Some(raw_grid_plan),
            None, None, None, None, false, false, false, 20000, None, Some("SP-06".into()),
        )
        .await
        .expect("export_takeoff_summary must succeed");
    assert_eq!(sum.summary.provenance_summary.scope_kind, "filtered_space");
    assert_eq!(sum.summary.provenance_summary.space_id_filter.as_deref(), Some("SP-06"));
    assert_eq!(sum.summary.provenance_summary.grid_cell_mm, Some(105.0));
    assert_eq!(sum.summary.spaces[0].grid_cell_mm, Some(105.0));
    assert_eq!(sum.summary.spaces[0].verification_status, "grid_estimate_pending_boundary_verification");
    assert!(!sum.summary.provenance_summary.boq_release_allowed);
    assert_eq!(sum.summary.provenance_summary.approved_model, 0);

    // 3. evaluate_architectural_feasibility fails closed when boundary_verified is omitted!
    let ev = svc
        .evaluate_architectural_feasibility(
            json!({
                "user_intent": "split_enclosed_rooms",
                "room_polygon": [[0.0, 0.0], [4500.0, 0.0], [4500.0, 4800.0], [0.0, 4800.0]],
                "host_solid_walls": [
                    {"id": "W1", "segment": [[0.0, 0.0], [0.0, 4800.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": true, "source_handles": ["H1"]},
                    {"id": "W2", "segment": [[4500.0, 0.0], [4500.0, 4800.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": true, "source_handles": ["H2"]}
                ],
                "host_openings": [],
                "furniture": [],
                "proposal": {
                    "wall_axis_segment": [[0.0, 2400.0], [4500.0, 2400.0]],
                    "wall_thickness_mm": 100.0,
                    "secondary_space_function": "workspace"
                }
            }),
            None, None, None, true,
        )
        .await
        .expect("feasibility call must succeed");
    assert_eq!(ev.evaluation["allow_write"], json!(false));
    assert!(ev.evaluation["functional_area_audit"]["boundary_verified"].is_null());
    assert_eq!(
        ev.evaluation["functional_area_audit"]["boundary_verification_status"],
        json!("unverified_not_provided")
    );
    let codes: Vec<&str> = ev.evaluation["rejection_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["code"].as_str())
        .collect();
    assert!(codes.contains(&"ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED"));
}
