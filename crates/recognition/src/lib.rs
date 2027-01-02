//! Architectural Intelligence & Quantity Takeoff Engine (`v0.3.0-alpha.1`).
//!
//! Geometry-first recognition of walls, columns, doors/windows, fixtures/furniture,
//! room boundaries, Pass B blind nameless-room inference, explicit needs-confirmation
//! registers, and structured AutoCAD `AcDbTable` / Excel takeoff datasets.

pub mod blind;
pub mod dossier;
pub mod drawing_validator;
pub mod elements;
pub mod feasibility;
pub mod layout;
pub mod model;
pub mod plan_adapter;
pub mod project_context;
pub mod rough_doors_levels;
pub mod spaces;
pub mod spatial_25d;
pub mod takeoff_summary;

pub use drawing_validator::{
    validate_active_drawing_layout, validate_architectural_layout, ArchitecturalLayoutInput,
    ArchitecturalLayoutValidationReport, LayoutBoxItem, LayoutIssueCode, LayoutIssueSeverity,
    LayoutOpeningItem, LayoutSwingSector, LayoutValidationIssue, LayoutValidationSummary,
};
pub use feasibility::{
    evaluate_non_invasive_furniture_zones, evaluate_partition_feasibility,
    scan_parallel_feasible_band, VALID_USER_INTENTS,
};
pub use plan_adapter::{
    adapt_mcp_opening, adapt_mcp_walls_for_room, audit_and_adapt_space_from_mcp_plan,
};
pub use project_context::{build_project_context, ProjectContext};
pub use takeoff_summary::{
    build_takeoff_summary, TakeoffFixtureRow, TakeoffOpeningRow, TakeoffProvenanceSummary,
    TakeoffSpaceRow, TakeoffSummary, TakeoffWallRow,
};

pub use dossier::{
    run_full_dossier_search, CrossDrawingAlignmentReport, CrossSheetElementGroup, DossierBlockItem,
    DossierDimItem, DossierDrawingScan, DossierFrameCandidate, DossierHatchItem,
    DossierSearchQuery, DossierSearchReport, DossierTableItem, DossierTextItem,
    ElevationFormatAnomaly, MultiFloorLinkReport, OpeningElevationLink, StoryStackEntry,
};
pub use rough_doors_levels::{
    build_idempotent_completion_proposals, candidate_interior_points_of_space,
    check_door_mark_semantic_compatibility, check_floor_level_semantic_compatibility,
    check_space_label_semantic_compatibility, clean_room_label_excluding_tags_and_levels,
    interior_point_of_space, normalize_vn_door_or_cad_token, parse_door_or_glazing_mark,
    parse_floor_level_line, point_in_polygon_2d, rect_inside_space_polygon,
};

pub use layout::{
    analyze_sheet_context, analyze_sheet_context_with_drawing, audit_unified_annotation_batch,
    evaluate_placement_layout, preferred_anchors_for_source_plan, ArchitecturalPlacementEvaluation,
    DedicatedScheduleSheetProposal, DedicatedSheetRecommendation, DrawingLayoutConventions,
    NamedPlacementZone, PlanAssociationAssessment, SheetContextReport, SheetFrameInfo,
    SheetLayoutScorecard, SheetPlanView,
};
pub use spaces::{
    classify_space_boundary_kind, disambiguate_lavabo_vs_kitchen_sink,
    heal_disconnected_wall_endpoints, heal_disconnected_wall_endpoints_excluding_openings,
    rebuild_spatial_topology, TopologyRebuildAudit,
};
pub use model::*;

use blind::apply_blind_filter;
use elements::extract_elements;
use project_schema::{CadEntity, CadUnit};
use spaces::extract_and_infer_spaces;

/// Execute full scoped architectural recognition + quantity takeoff preparation.
pub fn recognize_plan(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    opts: &RecognitionOptions,
    data_truncated: bool,
    input_warnings: Vec<String>,
) -> RecognitionReport {
    // Exclude non-architectural diagnostic overlays (`KTS_REVIEW*`) so review lines/markers
    // never alter physical walls, rough openings, micro-gaps, space polygons, or BOQ quantities.
    let mut non_review_top: Vec<CadEntity> = top_entities
        .iter()
        .filter(|e| !e.layer.to_ascii_uppercase().starts_with("KTS_REVIEW"))
        .cloned()
        .collect();
    let non_review_exp: Vec<CadEntity> = expanded_entities
        .iter()
        .filter(|e| !e.layer.to_ascii_uppercase().starts_with("KTS_REVIEW"))
        .cloned()
        .collect();

    // Promote direct ModelSpace entities of attached Xref base plans (`is_from_xref=true`, depth 1)
    // AND large multi-layer architectural floor-plan container blocks (e.g. BIM/Revit exported base-plan
    // blocks spanning >= 5000x4000 mm with >= 40 children across >= 3 distinct layers including walls)
    // into `non_review_top` so architectural walls, interior partitions, room labels, columns, and nested
    // door/fixture blocks are analyzed identically to native ModelSpace entities while preserving full
    // `block_instance_path` provenance and passing cleanly through `apply_blind_filter`!
    let to_mm = opts.units.to_mm_factor();
    let container_root_handles =
        elements::detect_base_plan_container_handles(&non_review_top, &non_review_exp, to_mm);
    if !container_root_handles.is_empty() {
        for ch in &non_review_exp {
            if ch.block_instance_path.len() == 1
                && container_root_handles.contains(&ch.block_instance_path[0].to_uppercase())
            {
                non_review_top.push(ch.clone());
            }
        }
    }

    let (proc_top, proc_exp, blind_stats) = apply_blind_filter(
        &non_review_top,
        &non_review_exp,
        opts.blind_mode,
        opts.strip_block_names,
    );

    let mut extracted = extract_elements(&proc_top, &proc_exp, opts);
    let mut spaces = extract_and_infer_spaces(&mut extracted, opts);
    rough_doors_levels::snap_space_polygons_to_exact_wall_faces_with_openings(
        &mut spaces,
        &extracted.wall_segments,
        &extracted.openings,
    );
    let (micro_gaps, unclassified_strokes, virtual_closure_scenarios, rejected_false_gaps) =
        rough_doors_levels::analyze_rough_plan_features(&proc_top, &mut extracted, &mut spaces, opts);
    let (door_tags, door_reconciliation) = rough_doors_levels::extract_and_reconcile_door_tags(
        &proc_top,
        &proc_exp,
        &mut extracted.openings,
        opts,
    );
    let room_label_audit = rough_doors_levels::build_room_label_audit(&spaces);
    let space_topology_audit = spaces::audit_space_topology(&spaces, &extracted);
    let (floor_levels, floor_level_audit) = rough_doors_levels::extract_and_audit_floor_levels(
        &proc_top,
        &proc_exp,
        &mut spaces,
        opts,
    );

    // Alpha.12 P0.2: Populate canonical DoorAssemblySpec on every recognized opening
    for op in &mut extracted.openings {
        op.door_assembly = Some(derive_door_assembly_spec(op));
    }

    // Alpha.12 P0.4: Audit fixture plausibility against building typology & room function
    // (never silently mutates room functions; routes anomalies to `needs_confirmation[]`!).
    let plausibility_audit = audit_fixture_plausibility(&spaces, &extracted.fixtures);

    // P0.1: Stamp deterministic StableTargetId (drawing + revision + handle + block_instance_path + boundary_hash)
    // onto every recognized element so edits never rely solely on ephemeral `OP-xx` / `SP-xx` indices!
    let dwg_id = if opts.drawing_id.trim().is_empty() {
        opts.source_drawing_name.clone()
    } else {
        opts.drawing_id.clone()
    };
    let rev_str = if opts.drawing_revision.trim().is_empty() {
        "rev:unpinned".to_string()
    } else {
        opts.drawing_revision.clone()
    };
    let make_sid = |handle: &str, path: &[String], bhash: Option<String>, disp: &str| {
        project_schema::StableTargetId {
            drawing_id: dwg_id.clone(),
            revision: rev_str.clone(),
            handle: handle.to_string(),
            block_instance_path: path.to_vec(),
            boundary_hash: bhash,
            display_ref: Some(disp.to_string()),
        }
    };
    for c in &mut extracted.columns {
        c.stable_target_id = Some(make_sid(
            &c.provenance.handle,
            &c.provenance.block_instance_path,
            None,
            &c.column_id,
        ));
    }
    for w in &mut extracted.walls {
        w.stable_target_id = Some(make_sid(
            &w.provenance.handle,
            &w.provenance.block_instance_path,
            None,
            &w.wall_id,
        ));
    }
    for sl in &mut extracted.single_line_schematic_walls {
        sl.stable_target_id = Some(make_sid(&sl.handle, &[], None, &sl.wall_id));
    }
    for o in &mut extracted.openings {
        o.stable_target_id = Some(make_sid(
            &o.provenance.handle,
            &o.provenance.block_instance_path,
            None,
            &o.opening_id,
        ));
    }
    for f in &mut extracted.fixtures {
        f.stable_target_id = Some(make_sid(
            &f.provenance.handle,
            &f.provenance.block_instance_path,
            None,
            &f.fixture_id,
        ));
    }
    for s in &mut spaces {
        let anchor_h = s
            .source_handles
            .first()
            .cloned()
            .unwrap_or_else(|| format!("SPACE_{}", s.boundary_hash));
        s.stable_target_id = Some(make_sid(
            &anchor_h,
            &[],
            Some(s.boundary_hash.clone()),
            &s.space_id,
        ));
    }

    let mut needs_confirmation: Vec<NeedsConfirmationItem> = Vec::new();
    let mut nc_idx = 0usize;
    let mut push_nc = |cat: &str, sev: &str, target: Option<String>, msg: String, handles: Vec<String>| {
        nc_idx += 1;
        needs_confirmation.push(NeedsConfirmationItem {
            item_id: format!("NC-{nc_idx:03}"),
            category: cat.to_string(),
            severity: sev.to_string(),
            target_id: target,
            message: msg,
            source_handles: handles,
        });
    };

    if data_truncated {
        push_nc(
            "partial_coverage",
            "high",
            None,
            "Dữ liệu đầu vào bị giới hạn/cắt bớt (data_truncated=true); không sử dụng kết quả như thống kê toàn bộ hồ sơ."
                .into(),
            vec![],
        );
    }

    if opts.units != CadUnit::Millimeters {
        push_nc(
            "unit_mismatch",
            "high",
            None,
            format!(
                "Bản vẽ có đơn vị INSUNITS={:?} (không phải Millimeters); đã quy đổi sang mm theo hệ số chuẩn nhưng cần kiểm tra chéo với các bộ môn khác.",
                opts.units
            ),
            vec![],
        );
    }

    if !extracted.walls.is_empty() {
        let unique_direct_walls = extracted
            .walls
            .iter()
            .filter(|w| {
                w.overlap_status == WallOverlapStatus::Unique
                    && w.measurement_kind == MeasurementKind::DirectMeasurement
            })
            .count();
        push_nc(
            "missing_parameter",
            "high",
            None,
            format!(
                "Đã đo trực tiếp chiều dài & diện tích mặt bằng của {} đoạn tường cắt duy nhất (trên tổng {} mục tường nhận diện), nhưng mặt bằng 2D thiếu chiều cao tường và quy tắc trừ ô mở — để trống khối tích (m³) và diện tích trát/sơn hoàn thiện.",
                unique_direct_walls,
                extracted.walls.len()
            ),
            extracted.walls.iter().take(10).map(|w| w.provenance.handle.clone()).collect(),
        );
    }

    for w in &extracted.walls {
        let mut handles: Vec<String> = w
            .source_segment_refs
            .iter()
            .map(|r| format!("{}#seg{}", r.handle, r.segment_index))
            .collect();
        if handles.is_empty() {
            handles.push(w.provenance.handle.clone());
        }
        handles.sort();
        handles.dedup();
        match w.overlap_status {
            WallOverlapStatus::ExactDuplicateExcluded => {
                push_nc(
                    "duplicate_wall",
                    "high",
                    Some(w.wall_id.clone()),
                    format!(
                        "{} trùng hình học {:.1}% với {} ở cùng cao độ Z={:.0} mm — đã tự động loại khỏi tổng đo trực tiếp & khối lượng đủ điều kiện.",
                        w.wall_id,
                        w.overlap_ratio.unwrap_or(1.0) * 100.0,
                        w.duplicate_of_wall_id.as_deref().unwrap_or("?"),
                        w.elevation_mm
                    ),
                    handles,
                );
            }
            WallOverlapStatus::OverlapConflictNeedsReview => {
                push_nc(
                    "wall_overlap_conflict",
                    "high",
                    Some(w.wall_id.clone()),
                    format!(
                        "{} giao chồng hình học {:.1}% với {} ở cùng cao độ Z={:.0} mm — loại khỏi tổng đủ điều kiện cho đến khi KTS xác nhận.",
                        w.wall_id,
                        w.overlap_ratio.unwrap_or(0.0) * 100.0,
                        w.conflicting_wall_ids.join(", "),
                        w.elevation_mm
                    ),
                    handles,
                );
            }
            WallOverlapStatus::Unique => {
                if w.attribute_measurements.footprint_area == MeasurementKind::DirectMeasurement
                    && w.attribute_measurements.thickness == MeasurementKind::HeuristicEstimate
                {
                    push_nc(
                        "non_uniform_wall_section",
                        "medium",
                        Some(w.wall_id.clone()),
                        format!(
                            "{}: đa giác tường có tiết diện không đồng đều — diện tích mặt bằng đo trực tiếp ({:.3} m²), nhưng bề dày ({:.0} mm) & chiều dài suy ngược là ước lượng, cần xác nhận trước khi tính khối tích.",
                            w.wall_id, w.footprint_area_m2, w.thickness_mm
                        ),
                        handles,
                    );
                }
            }
        }
    }

    for sp in &spaces {
        if sp.space_category == SpaceCategory::MergedNeedsReview {
            push_nc(
                "merged_conflict",
                "high",
                Some(sp.space_id.clone()),
                format!(
                    "{}: phát hiện bằng chứng công năng xung đột ({}) — nghi ranh bị gộp (vùng gộp / cần kiểm tra), loại trừ khỏi khối lượng đã xác nhận.",
                    sp.space_id,
                    sp.conflict_evidences.join(" vs ")
                ),
                sp.source_handles.clone(),
            );
        } else if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision {
            push_nc(
                "open_boundary",
                "medium",
                Some(sp.space_id.clone()),
                format!(
                    "{} ({}): ranh phòng không gian mở được chia theo lưới trục cột kết cấu, không có tường ngăn thực (ước lượng, chưa đưa vào KL xác nhận).",
                    sp.space_id, sp.proposed_function
                ),
                sp.source_handles.clone(),
            );
        } else if sp.boundary_kind == SpaceBoundaryKind::SemiOpenBoundary {
            push_nc(
                "semi_open_boundary",
                "medium",
                Some(sp.space_id.clone()),
                format!(
                    "{} ({}): không gian bán mở khép biên ngoài tại cạnh hở (ước lượng, chưa đưa vào KL xác nhận).",
                    sp.space_id, sp.proposed_function
                ),
                sp.source_handles.clone(),
            );
        }
        if sp.proposed_function_code == "chua_xac_dinh" {
            push_nc(
                "uncertain_function",
                "high",
                Some(sp.space_id.clone()),
                format!(
                    "{}: không đủ bằng chứng hình học/vật dụng để suy luận công năng.",
                    sp.space_id
                ),
                sp.source_handles.clone(),
            );
        }
    }

    for pair in &space_topology_audit.suspected_false_split_pairs {
        push_nc(
            "suspected_false_split",
            "high",
            None,
            format!("Nghi chia phòng giả: {pair} — cần KTS kiểm tra đường phân tách mảnh/không phải tường đôi."),
            vec![],
        );
    }
    for pair in &space_topology_audit.overlapping_polygon_pairs {
        push_nc(
            "overlapping_space_polygons",
            "high",
            None,
            format!("Phát hiện polygon phòng chồng lấn: {pair} — không đưa vào khối lượng đã xác nhận."),
            vec![],
        );
    }

    for f in &extracted.fixtures {
        if f.needs_confirmation {
            push_nc(
                "uncertain_function",
                "low",
                Some(f.fixture_id.clone()),
                format!(
                    "{} ({}): mức tin cậy mô hình {:.2} < 0.75 — cần KTS kiểm tra.",
                    f.fixture_id, f.label, f.confidence
                ),
                vec![f.provenance.handle.clone()],
            );
        }
    }

    for mg in &micro_gaps {
        push_nc(
            "wall_micro_gap",
            if mg.conflict { "high" } else { "medium" },
            Some(mg.gap_id.clone()),
            format!(
                "{}: khe hở {:.3} mm giữa handle {} và {}{} — không tự động nối (snap), cần KTS xác nhận.",
                mg.gap_id,
                mg.gap_mm,
                mg.handle_a,
                mg.handle_b,
                mg.opposite_continuous_handle
                    .as_ref()
                    .map(|h| format!(" (mặt đối diện {h} liền mạch)"))
                    .unwrap_or_default()
            ),
            vec![mg.handle_a.clone(), mg.handle_b.clone()],
        );
    }

    for st in &unclassified_strokes {
        push_nc(
            "unclassified_stroke",
            "medium",
            Some(st.stroke_id.clone()),
            format!(
                "{} (handle {}): đoạn thẳng đơn rời dài {:.1} mm thiếu bằng chứng để tính thành tường (có thể là đồ đạc, đường gióng hoặc vách vẽ dở).",
                st.stroke_id, st.handle, st.length_mm
            ),
            vec![st.handle.clone()],
        );
    }

    for op in &extracted.openings {
        if op.is_rough_candidate {
            push_nc(
                "rough_opening_candidate",
                "high",
                Some(op.opening_id.clone()),
                format!(
                    "{}: khoảng đứt đôi rộng {:.1} mm có bịt đầu tường nhưng thiếu cánh/cung mở và ký hiệu cửa — chưa biết là cửa đi hay lối thông, chưa gán mã cửa hoặc chiều cao.",
                    op.opening_id, op.width_mm
                ),
                vec![op.provenance.handle.clone()],
            );
        } else if op.mark_status == "conflict" {
            push_nc(
                "door_mark_conflict",
                "high",
                Some(op.opening_id.clone()),
                format!(
                    "{}: xung đột ký hiệu hoặc bề rộng cửa đối với mã '{}'.",
                    op.opening_id,
                    op.project_mark.as_deref().unwrap_or("?")
                ),
                vec![op.provenance.handle.clone()],
            );
        }
    }

    for sid in &floor_level_audit.spaces_with_conflicting_levels {
        push_nc(
            "floor_level_conflict",
            "high",
            Some(sid.clone()),
            format!("{sid}: phát hiện nhiều giá trị cốt sàn khác nhau trong cùng một không gian — cần kiểm tra vạch chênh cốt cục bộ."),
            vec![],
        );
    }

    for pf in &plausibility_audit.findings {
        push_nc(
            "fixture_plausibility",
            &pf.severity,
            pf.space_id.clone().or_else(|| Some(pf.fixture_id.clone())),
            format!(
                "[P0.4 {}] {}: {} ({})",
                pf.code, pf.fixture_id, pf.reason, plausibility_audit.building_typology
            ),
            vec![],
        );
    }

    // Prepare native AutoCAD AcDbTable payloads with proper Vietnamese Unicode display strings,
    // human-readable status labels (keeping machine codes inside `RecognizedSpace.confirmation_status`),
    // clean numeric right-alignment, code center-alignment, and content-aware column widths!
    let display_status_vi = |code: &str| -> String {
        match code {
            "đủ_bằng_chứng_sơ_bộ" => "Đủ bằng chứng sơ bộ".into(),
            "chờ_xác_nhận" => "Chờ xác nhận".into(),
            "vùng_gộp_cần_kiểm_tra" => "Vùng gộp / cần kiểm tra".into(),
            "chưa_xác_định" => "Chưa xác định".into(),
            other => other.replace('_', " "),
        }
    };
    let room_title = match (opts.floor_label.trim(), opts.option_label.trim()) {
        ("", "") => "BẢNG THỐNG KÊ PHÒNG".into(),
        (fl, "") => format!("BẢNG THỐNG KÊ PHÒNG – {fl}"),
        ("", opt) => format!("BẢNG THỐNG KÊ PHÒNG – {opt}"),
        (fl, opt) => format!("BẢNG THỐNG KÊ PHÒNG – {fl} – {opt}"),
    };
    let room_headers = vec![
        "Mã phòng".into(),
        "Tên hiện có".into(),
        "Công năng đề xuất".into(),
        "Diện tích (m²)".into(),
        "Chu vi (m)".into(),
        "Trạng thái".into(),
    ];
    let room_rows: Vec<Vec<String>> = spaces
        .iter()
        .map(|s| {
            vec![
                s.space_id.clone(),
                s.existing_name.clone().unwrap_or_else(|| "–".into()),
                s.proposed_function.clone(),
                format!("{:.2}", s.area_m2),
                format!("{:.2}", s.perimeter_m),
                display_status_vi(&s.confirmation_status),
            ]
        })
        .collect();
    let compute_col_widths = |headers: &[String], rows: &[Vec<String>], min_widths: &[f64]| -> Vec<f64> {
        headers
            .iter()
            .enumerate()
            .map(|(c, h)| {
                let mut max_chars = h.chars().count();
                for r in rows {
                    if let Some(cell) = r.get(c) {
                        max_chars = max_chars.max(cell.chars().count());
                    }
                }
                let est = (max_chars as f64) * 145.0 + 420.0;
                est.max(min_widths.get(c).copied().unwrap_or(1400.0)).min(4200.0)
            })
            .collect()
    };
    let room_col_widths = compute_col_widths(
        &room_headers,
        &room_rows,
        &[1300.0, 1800.0, 2600.0, 1700.0, 1450.0, 2500.0],
    );
    let room_table = TakeoffTablePayload {
        title: room_title,
        headers: room_headers,
        rows: room_rows,
        column_alignments: vec![
            "center".into(),
            "left".into(),
            "left".into(),
            "right".into(),
            "right".into(),
            "left".into(),
        ],
        recommended_column_widths: room_col_widths,
    };

    let door_title = match (opts.floor_label.trim(), opts.option_label.trim()) {
        ("", "") => "BẢNG THỐNG KÊ CỬA".into(),
        (fl, "") => format!("BẢNG THỐNG KÊ CỬA – {fl}"),
        ("", opt) => format!("BẢNG THỐNG KÊ CỬA – {opt}"),
        (fl, opt) => format!("BẢNG THỐNG KÊ CỬA – {fl} – {opt}"),
    };
    let door_headers = vec![
        "Mã cửa gốc".into(),
        "Phân loại".into(),
        "Rộng ô mở (mm)".into(),
        "Thông thủy (mm)".into(),
        "Rộng cánh (mm)".into(),
        "Dày khung (mm)".into(),
        "Dày tường (mm)".into(),
        "BBox Block (mm)".into(),
        "Phòng liên quan".into(),
        "Định danh truy vết".into(),
    ];
    let display_opening_kind_vi = |k: OpeningKind| -> &'static str {
        match k {
            OpeningKind::SingleSwingDoor => "Cửa đi 1 cánh",
            OpeningKind::DoubleSwingDoor => "Cửa đi 2 cánh",
            OpeningKind::SlidingOrFoldingDoor => "Cửa lùa / xếp",
            OpeningKind::Window => "Cửa sổ",
            OpeningKind::GlazingPartition => "Vách kính",
            OpeningKind::UnclassifiedOpening => "Ô mở sơ phác (chưa xác nhận)",
        }
    };
    let fmt_opt_mm = |v: Option<f64>| -> String {
        v.map(|x| format!("{x:.0}")).unwrap_or_else(|| "–".into())
    };
    let door_rows: Vec<Vec<String>> = extracted
        .openings
        .iter()
        .map(|o| {
            // P0.2: NEVER emit ephemeral `OP-xx` as a verified project door mark,
            // and emit separated opening / clear / leaf / frame_depth / block_bbox metrics identical to JSON & Excel!
            let verified_mark_cell = match (o.mark_status.as_str(), o.project_mark.as_deref()) {
                ("matched", Some(m)) => m.to_string(),
                ("conflict", Some(m)) => format!("Xung đột ({m})"),
                _ if o.is_rough_candidate => "Chưa xác nhận (ô mở)".to_string(),
                _ => "Chưa có mã (chờ KTS)".to_string(),
            };
            let dm = &o.door_metrics;
            let bbox_txt = if dm.block_bbox_width_mm > 0.0 {
                format!("{:.0}x{:.0}", dm.block_bbox_width_mm, dm.block_bbox_depth_mm)
            } else {
                format!("{:.0}x{:.0}", o.width_mm, o.depth_mm)
            };
            let trace_id = if o.provenance.block_instance_path.is_empty() {
                format!("{} [{}]", o.provenance.handle, o.opening_id)
            } else {
                let bp_slash = o.provenance.block_instance_path.join("/");
                let bp_colon = o.provenance.block_instance_path.join(":");
                let h = o.provenance.handle.trim();
                let hu = h.to_ascii_uppercase();
                let already_prefixed = h.eq_ignore_ascii_case(&bp_colon)
                    || h.eq_ignore_ascii_case(&bp_slash)
                    || hu.starts_with(&format!("{}:", bp_colon.to_ascii_uppercase()))
                    || hu.starts_with(&format!("{}:", bp_slash.to_ascii_uppercase()));
                if already_prefixed {
                    format!("{h} [{}]", o.opening_id)
                } else {
                    format!("{bp_slash}:{h} [{}]", o.opening_id)
                }
            };
            vec![
                verified_mark_cell,
                display_opening_kind_vi(o.opening_kind).into(),
                fmt_opt_mm(dm.opening_width_mm.or(Some(o.width_mm))),
                fmt_opt_mm(dm.clear_width_mm),
                fmt_opt_mm(dm.leaf_width_mm),
                fmt_opt_mm(dm.frame_depth_mm),
                fmt_opt_mm(dm.host_wall_thickness_mm),
                bbox_txt,
                o.adjacent_space_ids.join(", "),
                trace_id,
            ]
        })
        .collect();
    let door_col_widths = compute_col_widths(
        &door_headers,
        &door_rows,
        &[1900.0, 2200.0, 1450.0, 1450.0, 1400.0, 1450.0, 1450.0, 1650.0, 2000.0, 2200.0],
    );
    let door_table = TakeoffTablePayload {
        title: door_title,
        headers: door_headers,
        rows: door_rows,
        column_alignments: vec![
            "center".into(),
            "left".into(),
            "right".into(),
            "right".into(),
            "right".into(),
            "right".into(),
            "right".into(),
            "center".into(),
            "left".into(),
            "center".into(),
        ],
        recommended_column_widths: door_col_widths,
    };

    // P0.2.2: Build dynamic per-project coordinate, grid, level, layer, block, symbol, material & encoding context
    let project_context = project_context::build_project_context(&proc_top, &extracted, opts);

    // P0.1 / P0.2 / P0.4: Extract layered 2.5D architectural elements with exact analytic polygon math
    // and prepare MCP_SketchUp-compatible intermediate payload (`data_layer = RawModel`, `auto_3d_generation_enabled = false`).
    let hidden_projection_entities_count = extracted.hidden_projection_entities.len();
    let (layered_elements, sketchup_intermediate) =
        spatial_25d::extract_layered_elements_and_sketchup(&proc_top, &extracted, &spaces, opts);

    let report_grid_cell_mm = spaces.iter().find_map(|s| s.grid_cell_mm);

    RecognitionReport {
        data_layer: project_schema::DataLayerKind::RawModel,
        project_context: Some(project_context),
        source_drawing_name: opts.source_drawing_name.clone(),
        drawing_id: dwg_id,
        drawing_revision: rev_str,
        floor_label: opts.floor_label.clone(),
        option_label: opts.option_label.clone(),
        units: opts.units,
        grid_cell_mm: report_grid_cell_mm,
        scope_window: opts.scope_window,
        blind_stats,
        input_top_entity_count: top_entities.len(),
        input_expanded_entity_count: expanded_entities.len(),
        data_truncated,
        warnings: input_warnings,
        columns: extracted.columns,
        walls: extracted.walls,
        single_line_schematic_walls: extracted.single_line_schematic_walls,
        openings: extracted.openings,
        rejected_false_gaps,
        crossed_void_bays: extracted.crossed_void_bays,
        fixtures: extracted.fixtures,
        spaces,
        micro_gaps,
        unclassified_strokes,
        virtual_closure_scenarios,
        door_tags,
        door_reconciliation: Some(door_reconciliation),
        room_label_audit: Some(room_label_audit),
        space_topology_audit: Some(space_topology_audit),
        floor_levels,
        floor_level_audit: Some(floor_level_audit),
        hidden_projection_entities_count,
        layered_elements,
        sketchup_intermediate: Some(sketchup_intermediate),
        plausibility_audit: Some(plausibility_audit),
        needs_confirmation,
        autocad_tables: vec![room_table, door_table],
    }
}

/// Alpha.12 P0.2: Standardize door/window assembly spec from opening geometry, block name, and evidence.
pub fn derive_door_assembly_spec(op: &RecognizedOpening) -> DoorAssemblySpec {
    let overall_w = op.door_metrics.opening_width_mm.or(Some(op.width_mm));
    let operable_w = op.door_metrics.leaf_width_mm;
    let joined_hint = format!(
        "{} {} {}",
        op.block_name.as_deref().unwrap_or(""),
        op.project_mark.as_deref().unwrap_or(""),
        op.evidence.join(" ")
    )
    .to_uppercase();

    let (mut assembly_kind, leaf_count, mut operation_type, mut has_fixed) = if op.is_rough_candidate {
        ("rough_opening".to_string(), None, "unknown".to_string(), None)
    } else {
        match op.opening_kind {
            OpeningKind::SingleSwingDoor => ("single_swing_door".into(), Some(1), "swing".into(), Some(false)),
            OpeningKind::DoubleSwingDoor => ("double_swing_door".into(), Some(2), "swing".into(), Some(false)),
            OpeningKind::SlidingOrFoldingDoor => {
                let is_fold = joined_hint.contains("XẾP") || joined_hint.contains("XEP") || joined_hint.contains("FOLD");
                let lc = if joined_hint.contains("4 CÁNH") || joined_hint.contains("4 CANH") || joined_hint.contains("4 LEAF") {
                    Some(4)
                } else if let (Some(ow), Some(lw)) = (overall_w, operable_w) {
                    if lw >= 350.0 {
                        let est = (ow / lw).round() as u8;
                        Some(est.clamp(2, 6))
                    } else {
                        Some(2)
                    }
                } else {
                    Some(2)
                };
                let ak = if lc == Some(4) {
                    "four_leaf_door".into()
                } else if is_fold {
                    "folding_door".into()
                } else {
                    "sliding_door".into()
                };
                (ak, lc, if is_fold { "folding".into() } else { "sliding".into() }, None)
            }
            OpeningKind::Window => ("window".into(), None, "unknown".into(), None),
            OpeningKind::GlazingPartition => (
                "curtain_wall_or_glazing".into(),
                Some(0),
                "fixed".into(),
                Some(true),
            ),
            OpeningKind::UnclassifiedOpening => ("rough_opening".into(), None, "unknown".into(), None),
        }
    };

    // Detect fixed sidelight / fixed glass panel when overall width meaningfully exceeds operable leaf span
    let mut fixed_w: Option<f64> = None;
    let mentions_fixed = joined_hint.contains("VÁCH KÍNH")
        || joined_hint.contains("VACH KINH")
        || joined_hint.contains("CỐ ĐỊNH")
        || joined_hint.contains("CO DINH")
        || joined_hint.contains("FIXED")
        || joined_hint.contains("SIDELIGHT");
    if mentions_fixed && operation_type != "fixed" {
        has_fixed = Some(true);
        if operation_type == "swing" {
            operation_type = "swing_plus_fixed".into();
            assembly_kind = "door_with_fixed_sidelight".into();
        } else if operation_type == "sliding" {
            operation_type = "sliding_plus_fixed".into();
        }
    }
    if let (Some(ow), Some(lw)) = (overall_w, operable_w) {
        if matches!(op.opening_kind, OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor)
            && ow > lw + 250.0
        {
            has_fixed = Some(true);
            fixed_w = Some(((ow - lw) * 10.0).round() / 10.0);
            if operation_type == "swing" {
                operation_type = "swing_plus_fixed".into();
                assembly_kind = "door_with_fixed_sidelight".into();
            }
        }
    }
    if operation_type == "fixed" && fixed_w.is_none() {
        fixed_w = overall_w;
    }

    let fire_rated = if joined_hint.contains("CHỐNG CHÁY")
        || joined_hint.contains("CHONG CHAY")
        || joined_hint.contains("FIRE")
        || op.project_mark.as_deref().is_some_and(|m| m.to_uppercase().starts_with("DCC"))
    {
        Some(true)
    } else {
        None
    };

    let mut contradictions: Vec<String> = Vec::new();
    if operation_type == "fixed" && leaf_count.is_some_and(|c| c > 0) {
        contradictions.push("FIXED_OPERATION_WITH_NONZERO_LEAVES".into());
    }
    if let (Some(ow), Some(lw), Some(fw)) = (overall_w, operable_w, fixed_w) {
        if (lw + fw - ow).abs() > 120.0 {
            contradictions.push("WIDTH_SUM_MISMATCH".into());
        }
    }

    DoorAssemblySpec {
        assembly_kind,
        leaf_count,
        operation_type,
        has_fixed_glazing: has_fixed,
        fixed_glazing_width_mm: fixed_w,
        overall_width_mm: overall_w,
        overall_height_mm: None,
        operable_leaf_width_mm: operable_w,
        sill_height_mm: None,
        fire_rated,
        contradictions,
    }
}

/// P1.1: Reconcile floor-plan `DoorAssemblySpec` against a construction-detail / schedule spec
/// (e.g. Corpus-I `Đ4` / `Đ6`): NEVER silently overwrite either source or default unknown doors
/// to 1 leaf; preserve BOTH sources and record explicit contradictions whenever leaf count,
/// operation type, fixed glazing, or overall width disagree!
pub fn reconcile_door_plan_vs_detail_spec(
    plan_spec: &DoorAssemblySpec,
    detail_spec: &DoorAssemblySpec,
    plan_source: &str,
    detail_source: &str,
) -> DoorAssemblySpec {
    let mut merged = plan_spec.clone();
    let mut contradictions = plan_spec.contradictions.clone();

    if let (Some(pl), Some(dl)) = (plan_spec.leaf_count, detail_spec.leaf_count) {
        if pl != dl {
            contradictions.push(format!(
                "LEAF_COUNT_PLAN_VS_DETAIL_CONFLICT: plan({plan_source})={pl} vs detail({detail_source})={dl}"
            ));
        }
    } else if merged.leaf_count.is_none() {
        merged.leaf_count = detail_spec.leaf_count;
    }

    if plan_spec.operation_type != "unknown"
        && detail_spec.operation_type != "unknown"
        && plan_spec.operation_type != detail_spec.operation_type
    {
        contradictions.push(format!(
            "OPERATION_TYPE_PLAN_VS_DETAIL_CONFLICT: plan({plan_source})={} vs detail({detail_source})={}",
            plan_spec.operation_type, detail_spec.operation_type
        ));
    } else if merged.operation_type == "unknown" {
        merged.operation_type = detail_spec.operation_type.clone();
    }

    if let (Some(pf), Some(df)) = (plan_spec.has_fixed_glazing, detail_spec.has_fixed_glazing) {
        if pf != df {
            contradictions.push(format!(
                "FIXED_GLAZING_PLAN_VS_DETAIL_CONFLICT: plan({plan_source})={pf} vs detail({detail_source})={df}"
            ));
        }
    } else if merged.has_fixed_glazing.is_none() {
        merged.has_fixed_glazing = detail_spec.has_fixed_glazing;
    }

    if let (Some(pw), Some(dw)) = (plan_spec.overall_width_mm, detail_spec.overall_width_mm) {
        if (pw - dw).abs() > 30.0 {
            contradictions.push(format!(
                "WIDTH_PLAN_VS_DETAIL_CONFLICT: plan({plan_source})={pw:.0}mm vs detail({detail_source})={dw:.0}mm"
            ));
        }
    } else if merged.overall_width_mm.is_none() {
        merged.overall_width_mm = detail_spec.overall_width_mm;
    }

    if merged.fixed_glazing_width_mm.is_none() {
        merged.fixed_glazing_width_mm = detail_spec.fixed_glazing_width_mm;
    }
    if merged.overall_height_mm.is_none() {
        merged.overall_height_mm = detail_spec.overall_height_mm;
    }
    if merged.sill_height_mm.is_none() {
        merged.sill_height_mm = detail_spec.sill_height_mm;
    }
    for c in &detail_spec.contradictions {
        if !contradictions.contains(c) {
            contradictions.push(c.clone());
        }
    }
    merged.contradictions = contradictions;
    merged
}

/// Alpha.12 P0.4: Infer building typology and flag fixture-vs-typology / fixture-vs-function anomalies
/// without silently modifying any space function.
pub fn audit_fixture_plausibility(
    spaces: &[RecognizedSpace],
    fixtures: &[RecognizedFixture],
) -> FixturePlausibilityAudit {
    let mut office_signals = 0usize;
    let mut res_signals = 0usize;
    let mut space_map: std::collections::HashMap<&str, &RecognizedSpace> = std::collections::HashMap::new();
    for sp in spaces {
        space_map.insert(sp.space_id.as_str(), sp);
        let txt = format!(
            "{} {}",
            sp.existing_name.as_deref().unwrap_or(""),
            sp.proposed_function
        )
        .to_uppercase();
        if txt.contains("VĂN PHÒNG")
            || txt.contains("VAN PHONG")
            || txt.contains("OFFICE")
            || txt.contains("HỌP")
            || txt.contains("MEETING")
            || txt.contains("LÀM VIỆC")
            || txt.contains("LAM VIEC")
            || txt.contains("LỄ TÂN")
            || txt.contains("THƯƠNG MẠI")
        {
            office_signals += 1;
        }
        if txt.contains("NGỦ")
            || txt.contains("KHÁCH")
            || txt.contains("BẾP")
            || txt.contains("BEDROOM")
            || txt.contains("LIVING")
            || txt.contains("KITCHEN")
        {
            res_signals += 1;
        }
    }
    let desk_cnt = fixtures.iter().filter(|f| f.category == FixtureCategory::DeskOrStudy).count();
    let bed_cnt = fixtures.iter().filter(|f| f.category == FixtureCategory::Bed).count();
    if desk_cnt >= 3 && bed_cnt == 0 {
        office_signals += 1;
    }
    if bed_cnt >= 2 && office_signals == 0 {
        res_signals += 1;
    }

    let building_typology = if office_signals >= 1 && office_signals >= res_signals {
        "commercial_office".to_string()
    } else if res_signals >= 1 {
        "residential_villa_or_house".to_string()
    } else {
        "mixed_or_unknown".to_string()
    };

    let mut findings: Vec<FixturePlausibilityFinding> = Vec::new();
    for fx in fixtures {
        let sp = fx.space_id.as_deref().and_then(|sid| space_map.get(sid).copied());
        let sp_fn = sp.map(|s| s.proposed_function_code.as_str()).unwrap_or("unassigned");
        let sp_name_u = sp
            .and_then(|s| s.existing_name.as_deref())
            .unwrap_or("")
            .to_uppercase();
        let cat_str = format!("{:?}", fx.category).to_lowercase();

        let mut push_finding = |sev: &str, code: &str, reason: String| {
            findings.push(FixturePlausibilityFinding {
                fixture_id: fx.fixture_id.clone(),
                space_id: fx.space_id.clone(),
                fixture_category: cat_str.clone(),
                space_function: sp_fn.to_string(),
                severity: sev.into(),
                code: code.into(),
                reason,
            });
        };

        // 1. Typology anomaly: Bed inside a commercial office building (often misclassified meeting table!)
        if fx.category == FixtureCategory::Bed
            && (building_typology == "commercial_office"
                || sp_name_u.contains("VĂN PHÒNG")
                || sp_name_u.contains("OFFICE")
                || sp_name_u.contains("HỌP"))
        {
            push_finding(
                "high",
                "TYPOLOGY_MISMATCH_BED_IN_OFFICE",
                format!(
                    "Giường ngủ ({:.0}x{:.0} mm) xuất hiện trong công trình/không gian văn phòng ('{}') — nghi nhận nhầm bàn họp/cụm bàn làm việc.",
                    fx.width_mm, fx.depth_mm, sp_fn
                ),
            );
            continue;
        }
        // 2. Space-function anomalies (Bed in WC/Stair/Lobby, Cooktop in WC/Bedroom, Toilet in Kitchen/Office/Bedroom)
        if fx.category == FixtureCategory::Bed
            && matches!(sp_fn, "wc" | "phong_tam" | "o_thang" | "sanh_thang" | "ban_cong" | "thong_tang")
        {
            push_finding(
                "high",
                "FUNCTION_MISMATCH_BED",
                format!("Vật dụng nhận diện là Giường ngủ nằm trong không gian '{sp_fn}' — cần KTS kiểm tra."),
            );
        } else if fx.category == FixtureCategory::Cooktop
            && matches!(sp_fn, "wc" | "phong_tam" | "phong_ngu" | "o_thang" | "thong_tang")
        {
            push_finding(
                "high",
                "FUNCTION_MISMATCH_COOKTOP",
                format!("Bếp nấu xuất hiện trong không gian '{sp_fn}' — bất hợp lý về công năng."),
            );
        } else if matches!(fx.category, FixtureCategory::Toilet | FixtureCategory::SanitarySet)
            && matches!(sp_fn, "bep" | "bep_an" | "phong_khach" | "phong_an" | "o_thang" | "thong_tang")
        {
            push_finding(
                "high",
                "FUNCTION_MISMATCH_SANITARY",
                format!("Thiết bị vệ sinh (bàn cầu) xuất hiện trong không gian '{sp_fn}' — nghi gộp ranh hoặc nhận nhầm block."),
            );
        } else if fx.category == FixtureCategory::SofaSet
            && matches!(sp_fn, "wc" | "phong_tam" | "o_thang" | "thong_tang")
        {
            push_finding(
                "medium",
                "FUNCTION_MISMATCH_SOFA",
                format!("Bộ sofa nằm trong không gian '{sp_fn}' — cần kiểm tra ranh hoặc phân loại vật dụng."),
            );
        }
    }

    FixturePlausibilityAudit {
        building_typology,
        checked_fixture_count: fixtures.len(),
        anomaly_count: findings.len(),
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{DrawingSpace, EntityGeometry, EntityKind, Point3D, PolylineVertex};
    use std::collections::BTreeMap;

    fn make_poly(handle: &str, layer: &str, pts: &[(f64, f64)], closed: bool) -> CadEntity {
        let vertices: Vec<PolylineVertex> = pts
            .iter()
            .map(|&(x, y)| PolylineVertex {
                x,
                y,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            })
            .collect();
        let geom = EntityGeometry::Polyline {
            vertices,
            closed,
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
            linetype: None,
            lineweight: None,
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

    #[test]
    fn blind_mode_strips_all_text_and_attributes_and_infers_wc_from_anonymous_geometry() {
        // Build a simple 2000 x 1500 mm enclosed WC room + anonymous *U8 toilet block + anonymous *U18 swing door + text label "WC"
        let wall_outer = make_poly(
            "W1",
            "NLM- NET CAT",
            &[
                (0.0, 0.0),
                (2000.0, 0.0),
                (2000.0, 1500.0),
                (0.0, 1500.0),
            ],
            true,
        );
        let text_wc = CadEntity {
            handle: "T1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "NLM- GHICHU".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(900.0, 700.0),
                max: Point3D::xy(1100.0, 820.0),
            }),
            geometry: EntityGeometry::Text {
                content: "WC".into(),
                plain_text: Some("WC".into()),
                detected_encoding: None,
                position: Point3D::xy(1000.0, 750.0),
                height: 120.0,
                rotation_rad: 0.0,
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let mut attrs = BTreeMap::new();
        attrs.insert("ROOM".into(), "WC".into());
        let toilet_blk = CadEntity {
            handle: "B1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "NLM- VAT DUNG CD".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(400.0, 600.0),
                max: Point3D::xy(1100.0, 1300.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "*U8".into(),
                insertion: Point3D::xy(750.0, 950.0),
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
        };
        let toilet_bowl = CadEntity {
            handle: "B1:C1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Ellipse,
            layer: "NLM- VAT DUNG CD".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(550.0, 750.0),
                max: Point3D::xy(950.0, 1150.0),
            }),
            geometry: EntityGeometry::Ellipse {
                center: Point3D::xy(750.0, 950.0),
                major_axis: Point3D::xy(200.0, 0.0),
                radius_ratio: 0.75,
                start_angle_rad: 0.0,
                end_angle_rad: 2.0 * std::f64::consts::PI,
                normal: Point3D::new(0.0, 0.0, 1.0),
            },
            source_entity_handle: Some("C1".into()),
            parent_block_handle: Some("B1".into()),
            parent_block_name: Some("*U8".into()),
            block_instance_path: vec!["B1".into()],
            block_name_path: vec!["*U8".into()],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };

        let top = vec![wall_outer.clone(), text_wc, toilet_blk];
        let exp = vec![wall_outer, toilet_bowl];

        // Pass B (blind_mode=true, strip_block_names=true)
        let opts_b = RecognitionOptions {
            floor_label: "T1".into(),
            blind_mode: true,
            strip_block_names: true,
            ..Default::default()
        };
        let rep_b = recognize_plan(&top, &exp, &opts_b, false, vec![]);
        assert!(rep_b.blind_stats.blind_mode_active);
        assert_eq!(rep_b.blind_stats.stripped_text_entities, 1);
        assert_eq!(rep_b.blind_stats.stripped_block_attributes, 1);
        assert_eq!(rep_b.spaces.len(), 1);
        assert!(rep_b.spaces[0].existing_name.is_none());
        assert_eq!(rep_b.spaces[0].proposed_function_code, "wc");
        assert!((rep_b.spaces[0].area_m2 - 3.0).abs() < 0.35);
    }

    #[test]
    fn empty_room_abstains_with_chua_xac_dinh() {
        let empty_room = make_poly(
            "W1",
            "NLM- NET CAT",
            &[
                (0.0, 0.0),
                (3000.0, 0.0),
                (3000.0, 3000.0),
                (0.0, 3000.0),
            ],
            true,
        );
        let opts = RecognitionOptions {
            blind_mode: true,
            ..Default::default()
        };
        let rep = recognize_plan(&[empty_room.clone()], &[empty_room], &opts, false, vec![]);
        assert_eq!(rep.spaces.len(), 1);
        assert_eq!(rep.spaces[0].proposed_function_code, "chua_xac_dinh");
        assert!(rep.spaces[0].needs_confirmation);
    }

    #[test]
    fn layer_independent_parallel_wall_pairs_enclose_room_without_wall_layer_name() {
        let make_line = |h: &str, layer: &str, x1: f64, y1: f64, x2: f64, y2: f64| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: layer.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(x1.min(x2), y1.min(y2)),
                max: Point3D::xy(x1.max(x2), y1.max(y2)),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::xy(x1, y1),
                end: Point3D::xy(x2, y2),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };

        // 4 double-line walls (200 mm thick) drafted on an arbitrary non-standard layer "LAYER_XYZ"
        let top = vec![
            make_line("L1", "LAYER_XYZ", 0.0, 0.0, 4200.0, 0.0),
            make_line("L2", "LAYER_XYZ", 200.0, 200.0, 4000.0, 200.0),
            make_line("L3", "LAYER_XYZ", 0.0, 3200.0, 4200.0, 3200.0),
            make_line("L4", "LAYER_XYZ", 200.0, 3000.0, 4000.0, 3000.0),
            make_line("L5", "LAYER_XYZ", 0.0, 0.0, 0.0, 3200.0),
            make_line("L6", "LAYER_XYZ", 200.0, 200.0, 200.0, 3000.0),
            make_line("L7", "LAYER_XYZ", 4200.0, 0.0, 4200.0, 3200.0),
            make_line("L8", "LAYER_XYZ", 4000.0, 200.0, 4000.0, 3000.0),
        ];
        let rep = recognize_plan(&top, &top, &RecognitionOptions::default(), false, vec![]);
        assert!(rep.walls.len() >= 4, "expected >=4 wall pairs on arbitrary layer, got {}", rep.walls.len());
        assert_eq!(rep.spaces.len(), 1, "room must close purely from parallel wall pairs");
        assert!((rep.spaces[0].area_m2 - 10.64).abs() < 0.8, "area={}", rep.spaces[0].area_m2);
    }

    #[test]
    fn bed_with_curved_blanket_arc_never_misclassified_as_door_and_rotated_door_uses_true_obb() {
        // 1. Bed block on FURNITURE layer with 9 curved blanket arcs (including r=730 mm) -> MUST be Bed, NOT Opening!
        let bed_blk = CadEntity {
            handle: "BED1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "FURNITURE".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(0.0, 0.0),
                max: Point3D::xy(2110.0, 1340.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "A$C_BED_ANON".into(),
                insertion: Point3D::xy(0.0, 0.0),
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
        let mut exp: Vec<CadEntity> = Vec::new();
        let mut bed_frame = make_poly("BED1:F0", "FURNITURE", &[(0.0, 0.0), (2110.0, 0.0), (2110.0, 1340.0), (0.0, 1340.0)], true);
        bed_frame.parent_block_handle = Some("BED1".into());
        bed_frame.parent_block_name = Some("A$C_BED_ANON".into());
        bed_frame.block_instance_path = vec!["BED1".into()];
        bed_frame.block_name_path = vec!["A$C_BED_ANON".into()];
        bed_frame.block_depth = Some(1);
        exp.push(bed_frame);
        for i in 0..9 {
            exp.push(CadEntity {
                handle: format!("BED1:A{i}"),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Arc,
                layer: "FURNITURE".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: false,
                bounds: Some(project_schema::BoundingBox3D {
                    min: Point3D::xy(100.0, 100.0),
                    max: Point3D::xy(1800.0, 1200.0),
                }),
                geometry: EntityGeometry::Arc {
                    center: Point3D::xy(900.0, 600.0),
                    radius: if i == 0 { 730.0 } else { 150.0 },
                    start_angle_rad: 0.0,
                    end_angle_rad: std::f64::consts::FRAC_PI_2,
                    normal: Point3D::new(0.0, 0.0, 1.0),
                },
                source_entity_handle: Some(format!("A{i}")),
                parent_block_handle: Some("BED1".into()),
                parent_block_name: Some("A$C_BED_ANON".into()),
                block_instance_path: vec!["BED1".into()],
                block_name_path: vec!["A$C_BED_ANON".into()],
                block_depth: Some(1),
                metadata: BTreeMap::new(),
            });
        }

        // 2. 45-degree rotated 3-panel sliding door (true 2800 x 150 mm, distorted AABB ~2086 x 2086 mm) on neutral layer "0"
        let ang = std::f64::consts::FRAC_PI_4;
        let rot_pt = |u: f64, v: f64| -> (f64, f64) {
            (5000.0 + u * ang.cos() - v * ang.sin(), 5000.0 + u * ang.sin() + v * ang.cos())
        };
        let make_panel = |h: &str, u0: f64, u1: f64, v0: f64, v1: f64| {
            let pts = [rot_pt(u0, v0), rot_pt(u1, v0), rot_pt(u1, v1), rot_pt(u0, v1)];
            let mut p = make_poly(h, "0", &pts, true);
            p.parent_block_handle = Some("DOOR45".into());
            p.parent_block_name = Some("ANON_SLIDER".into());
            p.block_instance_path = vec!["DOOR45".into()];
            p.block_name_path = vec!["ANON_SLIDER".into()];
            p.block_depth = Some(1);
            p
        };
        let p1 = make_panel("DOOR45:P1", 0.0, 1400.0, 0.0, 150.0);
        let p2 = make_panel("DOOR45:P2", 1400.0, 2800.0, 0.0, 150.0);
        let door_blk = CadEntity {
            handle: "DOOR45".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "0".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(4890.0, 5000.0),
                max: Point3D::xy(6980.0, 7090.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "ANON_SLIDER".into(),
                insertion: Point3D::xy(5000.0, 5000.0),
                scale: Point3D::new(1.0, 1.0, 1.0),
                rotation_rad: ang,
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
        exp.push(p1);
        exp.push(p2);

        let opts = RecognitionOptions {
            blind_mode: true,
            strip_block_names: true,
            ..Default::default()
        };
        let rep = recognize_plan(&[bed_blk, door_blk], &exp, &opts, false, vec![]);
        assert_eq!(rep.openings.len(), 1, "only rotated slider should be an opening, not bed");
        assert!((rep.openings[0].width_mm - 2800.0).abs() < 25.0, "expected true OBB ~2800mm, got {}", rep.openings[0].width_mm);
        assert!((rep.openings[0].depth_mm - 150.0).abs() < 25.0, "expected true OBB ~150mm, got {}", rep.openings[0].depth_mm);
        assert!(rep.openings[0].closure_line.is_some());
        assert_eq!(rep.fixtures.len(), 1);
        assert_eq!(rep.fixtures[0].category, FixtureCategory::Bed);
    }

    #[test]
    fn conflicting_bed_and_toilet_returns_merged_needs_review_never_picks_winner() {
        let room = make_poly(
            "W1",
            "NETCAT",
            &[(0.0, 0.0), (5000.0, 0.0), (5000.0, 4000.0), (0.0, 4000.0)],
            true,
        );
        let bed_blk = CadEntity {
            handle: "BED1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "FURNITURE".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(500.0, 500.0),
                max: Point3D::xy(2500.0, 2200.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "GIUONG".into(),
                insertion: Point3D::xy(1500.0, 1350.0),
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
        let toilet_blk = CadEntity {
            handle: "WC1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "FURNITURE".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(3800.0, 2800.0),
                max: Point3D::xy(4480.0, 3360.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "TOILET".into(),
                insertion: Point3D::xy(4140.0, 3080.0),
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
        let rep = recognize_plan(
            &[room.clone(), bed_blk, toilet_blk],
            &[room],
            &RecognitionOptions {
                blind_mode: true,
                ..Default::default()
            },
            false,
            vec![],
        );
        assert_eq!(rep.spaces.len(), 1);
        assert_eq!(rep.spaces[0].space_category, SpaceCategory::MergedNeedsReview);
        assert_eq!(rep.spaces[0].proposed_function_code, "vung_gop_can_kiem_tra");
        assert!(rep.spaces[0].conflict_evidences.len() >= 2);
        assert!(rep.needs_confirmation.iter().any(|n| n.category == "merged_conflict"));
    }

    #[test]
    fn builtin_wardrobe_niche_is_moved_to_fixtures_never_counted_as_room() {
        // Main bedroom (3000x3000) + narrow 550x1700 built-in wardrobe niche (0.94 m²)
        let outer = make_poly(
            "W1",
            "NETCAT",
            &[(0.0, 0.0), (3650.0, 0.0), (3650.0, 3000.0), (0.0, 3000.0)],
            true,
        );
        let div_v = make_poly("W2", "NETCAT", &[(3100.0, 0.0), (3100.0, 3000.0)], false);
        let div_h = make_poly("W3", "NETCAT", &[(3100.0, 1700.0), (3650.0, 1700.0)], false);
        let top = vec![outer.clone(), div_v.clone(), div_h.clone()];
        let rep = recognize_plan(&top, &top, &RecognitionOptions::default(), false, vec![]);
        // Only the 3000x3000 main room should remain in spaces; the 550x1700 wardrobe niche is moved to fixtures!
        assert_eq!(rep.spaces.len(), 1, "wardrobe niche must not inflate room count: {:?}", rep.spaces);
        assert!(rep.spaces[0].area_m2 > 8.0);
        assert!(
            rep.fixtures
                .iter()
                .any(|f| f.category == FixtureCategory::WardrobeOrCabinet && f.detection_basis == "built_in_niche_filtered_from_spaces"),
            "wardrobe niche should be recorded as built-in fixture"
        );
    }

    #[test]
    fn swing_door_adjacent_to_side_wall_seals_wc_threshold_separating_room_and_wc() {
        // Exact reproduction of Corpus-B Level 1 WC03 adjoining bedroom:
        // Outer shell: X=[0..4800], Y=[0..4000]
        // WC alcove at top-right: X=[3200..4800], Y=[1300..4000]
        // Vertical left WC wall at X=3200, Y=[1300..4000]
        // Bottom WC wall along Y=1300 with 780mm door gap X=[3300..4080]:
        //   segment 1: X=[3200..3300], Y=1300; segment 2: X=[4080..4800], Y=1300
        // Swing door sits at X=[3300..4080], Y=[1300..2100] (left edge X=3300 is only 100mm from wall X=3200!)
        let outer = make_poly("W0", "NETCAT", &[(0.0, 0.0), (4800.0, 0.0), (4800.0, 4000.0), (0.0, 4000.0)], true);
        let wc_v = make_poly("W1", "NETCAT", &[(3200.0, 1300.0), (3200.0, 4000.0)], false);
        let wc_h1 = make_poly("W2", "NETCAT", &[(3200.0, 1300.0), (3300.0, 1300.0)], false);
        let wc_h2 = make_poly("W3", "NETCAT", &[(4080.0, 1300.0), (4800.0, 1300.0)], false);
        let door = CadEntity {
            handle: "D_WC".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "NCUA".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(3300.0, 1300.0),
                max: Point3D::xy(4080.0, 2100.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "sdd".into(),
                insertion: Point3D::xy(3300.0, 1300.0),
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
        let door_arc = CadEntity {
            handle: "D_WC:A1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Arc,
            layer: "NCUA".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(3300.0, 1300.0),
                max: Point3D::xy(4080.0, 2080.0),
            }),
            geometry: EntityGeometry::Arc {
                center: Point3D::xy(3300.0, 1300.0),
                radius: 780.0,
                start_angle_rad: 0.0,
                end_angle_rad: std::f64::consts::FRAC_PI_2,
                normal: Point3D::new(0.0, 0.0, 1.0),
            },
            source_entity_handle: Some("A1".into()),
            parent_block_handle: Some("D_WC".into()),
            parent_block_name: Some("sdd".into()),
            block_instance_path: vec!["D_WC".into()],
            block_name_path: vec!["sdd".into()],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };
        let top = vec![outer.clone(), wc_v.clone(), wc_h1.clone(), wc_h2.clone(), door];
        let exp = vec![outer, wc_v, wc_h1, wc_h2, door_arc];
        let rep = recognize_plan(&top, &exp, &RecognitionOptions::default(), false, vec![]);
        assert_eq!(
            rep.spaces.len(),
            2,
            "WC swing door must seal horizontal doorway Y=1300 and split Bedroom vs WC into 2 spaces: {:?}",
            rep.spaces.iter().map(|s| (s.space_id.clone(), s.area_m2)).collect::<Vec<_>>()
        );
        let mut areas: Vec<f64> = rep.spaces.iter().map(|s| s.area_m2).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert!((areas[0] - 4.32).abs() < 0.45, "WC area should be ~4.32 m², got {}", areas[0]);
        assert!((areas[1] - 14.88).abs() < 0.65, "Bedroom area should be ~14.88 m², got {}", areas[1]);
    }

    #[test]
    fn exported_true_l_shaped_boundary_polygon_matches_reported_area_and_perimeter() {
        // L-shaped room: 4000x4000 minus 1800x1800 top-right cutout -> true clear area ~12.76 m² (NOT 16.0 m² bbox!)
        let l_wall = make_poly(
            "WL",
            "NETCAT",
            &[
                (0.0, 0.0),
                (4000.0, 0.0),
                (4000.0, 2200.0),
                (2200.0, 2200.0),
                (2200.0, 4000.0),
                (0.0, 4000.0),
            ],
            true,
        );
        let rep = recognize_plan(&[l_wall.clone()], &[l_wall], &RecognitionOptions::default(), false, vec![]);
        assert_eq!(rep.spaces.len(), 1);
        let sp = &rep.spaces[0];
        // True L-shape MUST have >= 6 vertices (never a 4-corner bounding box rectangle!)
        assert!(
            sp.boundary_polygon.len() >= 6,
            "expected true L-shaped polygon (>=6 verts), got {} verts",
            sp.boundary_polygon.len()
        );
        // Verify exact shoelace area consistency against reported area_m2 and polygon_area_m2!
        let mut net_shoelace = crate::spaces::polygon_signed_area_m2(&sp.boundary_polygon);
        for hole in &sp.boundary_holes {
            net_shoelace += crate::spaces::polygon_signed_area_m2(hole);
        }
        assert!(
            (sp.area_m2 - net_shoelace).abs() <= 0.011,
            "reported area_m2 ({}) must match exact polygon shoelace ({})",
            sp.area_m2,
            net_shoelace
        );
        assert!(
            (sp.polygon_area_m2 - net_shoelace).abs() <= 0.001,
            "polygon_area_m2 ({}) must match shoelace ({})",
            sp.polygon_area_m2,
            net_shoelace
        );
        let mut total_perim = crate::spaces::polygon_perimeter_m(&sp.boundary_polygon);
        for hole in &sp.boundary_holes {
            total_perim += crate::spaces::polygon_perimeter_m(hole);
        }
        assert!(
            (sp.perimeter_m - total_perim).abs() <= 0.02,
            "reported perimeter_m ({}) must match polygon perimeter ({})",
            sp.perimeter_m,
            total_perim
        );
        // Must be strictly less than bounding box area (16 m²) and close to true L-shape (~12.4 m²)
        assert!(sp.area_m2 > 11.5 && sp.area_m2 < 13.5, "got {}", sp.area_m2);
    }

    #[test]
    fn clamped_open_wall_never_claims_direct_measurement_while_closed_wall_does() {
        // 1. Open single cut-wall polyline (thickness clamped to 100..300 mm -> MUST be HeuristicEstimate!)
        let open_w = make_poly("W_OPEN", "NETCAT", &[(0.0, 0.0), (3000.0, 0.0)], false);
        // 2. Closed rectangular cut-wall strip 3000x200 mm -> analytical t=200 mm -> DirectMeasurement!
        let closed_w = make_poly(
            "W_CLOSED",
            "NETCAT",
            &[(0.0, 1000.0), (3000.0, 1000.0), (3000.0, 1200.0), (0.0, 1200.0)],
            true,
        );
        let top = vec![open_w.clone(), closed_w.clone()];
        let rep = recognize_plan(&top, &top, &RecognitionOptions::default(), false, vec![]);
        let w_o = rep.walls.iter().find(|w| w.provenance.handle == "W_OPEN").expect("open wall");
        let w_c = rep.walls.iter().find(|w| w.provenance.handle == "W_CLOSED").expect("closed wall");
        assert_eq!(w_o.measurement_kind, MeasurementKind::HeuristicEstimate, "clamped open wall must NOT be DirectMeasurement");
        assert_eq!(w_c.measurement_kind, MeasurementKind::DirectMeasurement, "closed wall polygon should be DirectMeasurement");
    }

    #[test]
    fn blind_mode_flags_merged_kitchen_plus_staircase_without_any_room_names() {
        // Room (6000x4000) containing BOTH geometric Cooktop (burner circles) AND geometric ModelSpace Staircase (6 parallel treads)
        // with blind_mode=true, strip_block_names=true -> MUST flag `vung_gop_can_kiem_tra` with ZERO text!
        let outer = make_poly(
            "W0",
            "NETCAT",
            &[(0.0, 0.0), (6000.0, 0.0), (6000.0, 4000.0), (0.0, 4000.0)],
            true,
        );
        let mut top = vec![outer.clone()];
        let mut exp = vec![outer];
        // 7 parallel staircase treads (1000 mm long, spaced 250 mm) inside right half of room
        for i in 0..7 {
            let y = 1000.0 + (i as f64) * 250.0;
            let t = CadEntity {
                handle: format!("TR{i}"),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Line,
                layer: "NCUA".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: false,
                bounds: Some(project_schema::BoundingBox3D {
                    min: Point3D::xy(4200.0, y),
                    max: Point3D::xy(5200.0, y),
                }),
                geometry: EntityGeometry::Line {
                    start: Point3D::xy(4200.0, y),
                    end: Point3D::xy(5200.0, y),
                },
                source_entity_handle: None,
                parent_block_handle: None,
                parent_block_name: None,
                block_instance_path: vec![],
                block_name_path: vec![],
                block_depth: None,
                metadata: BTreeMap::new(),
            };
            top.push(t.clone());
            exp.push(t);
        }
        // Anonymous cooktop block on left half (2 burner circles r=90 mm)
        let cooktop = CadEntity {
            handle: "CK1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "FURNITURE".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(600.0, 3200.0),
                max: Point3D::xy(1350.0, 3650.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "*U99".into(),
                insertion: Point3D::xy(975.0, 3425.0),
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
        top.push(cooktop);
        let mut ck_frame = make_poly(
            "CK1:P0",
            "FURNITURE",
            &[(600.0, 3200.0), (1350.0, 3200.0), (1350.0, 3650.0), (600.0, 3650.0)],
            true,
        );
        ck_frame.parent_block_handle = Some("CK1".into());
        ck_frame.parent_block_name = Some("*U99".into());
        ck_frame.block_instance_path = vec!["CK1".into()];
        ck_frame.block_name_path = vec!["*U99".into()];
        ck_frame.block_depth = Some(1);
        exp.push(ck_frame);
        for (idx, cx) in [800.0_f64, 1150.0_f64].into_iter().enumerate() {
            exp.push(CadEntity {
                handle: format!("CK1:C{idx}"),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Circle,
                layer: "FURNITURE".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: false,
                bounds: Some(project_schema::BoundingBox3D {
                    min: Point3D::xy(cx - 90.0, 3335.0),
                    max: Point3D::xy(cx + 90.0, 3515.0),
                }),
                geometry: EntityGeometry::Circle {
                    center: Point3D::xy(cx, 3425.0),
                    radius: 90.0,
                    normal: Point3D::new(0.0, 0.0, 1.0),
                },
                source_entity_handle: Some(format!("C{idx}")),
                parent_block_handle: Some("CK1".into()),
                parent_block_name: Some("*U99".into()),
                block_instance_path: vec!["CK1".into()],
                block_name_path: vec!["*U99".into()],
                block_depth: Some(1),
                metadata: BTreeMap::new(),
            });
        }
        let rep = recognize_plan(
            &top,
            &exp,
            &RecognitionOptions {
                blind_mode: true,
                strip_block_names: true,
                ..Default::default()
            },
            false,
            vec![],
        );
        assert_eq!(rep.spaces.len(), 1);
        assert_eq!(
            rep.spaces[0].space_category,
            SpaceCategory::MergedNeedsReview,
            "Kitchen + Staircase must trigger blind merge conflict warning without any text!"
        );
        assert_eq!(rep.spaces[0].proposed_function_code, "vung_gop_can_kiem_tra");
        assert!(rep.spaces[0].existing_name.is_none());
    }

    #[test]
    fn missing_measurement_kind_defaults_to_unknown_never_direct_measurement() {
        let raw_wall = serde_json::json!({
            "wall_id": "WALL-99",
            "bounds": {"min": {"x": 0.0, "y": 0.0, "z": 0.0}, "max": {"x": 2000.0, "y": 200.0, "z": 0.0}},
            "length_mm": 2000.0,
            "thickness_mm": 200.0,
            "footprint_area_m2": 0.4,
            "evidence": [],
            "provenance": {"handle": "H1", "layer": "NETCAT", "is_from_xref": false},
            "confidence": 0.8
        });
        let w: RecognizedWall = serde_json::from_value(raw_wall).unwrap();
        assert_eq!(w.measurement_kind, MeasurementKind::Unknown);

        let raw_col = serde_json::json!({
            "column_id": "COL-99",
            "center": {"x": 100.0, "y": 100.0, "z": 0.0},
            "bounds": {"min": {"x": 0.0, "y": 0.0, "z": 0.0}, "max": {"x": 200.0, "y": 200.0, "z": 0.0}},
            "width_mm": 200.0,
            "depth_mm": 200.0,
            "area_m2": 0.04,
            "evidence": [],
            "provenance": {"handle": "C1", "layer": "COT", "is_from_xref": false},
            "confidence": 0.8
        });
        let c: RecognizedColumn = serde_json::from_value(raw_col).unwrap();
        assert_eq!(c.measurement_kind, MeasurementKind::Unknown);
    }

    #[test]
    fn p02_wall_shapes_deduplication_door_exclusion_and_multi_floor_z() {
        let make_poly_z = |handle: &str, layer: &str, pts: &[(f64, f64)], closed: bool, z: f64| {
            let mut e = make_poly(handle, layer, pts, closed);
            if let EntityGeometry::Polyline { elevation, .. } = &mut e.geometry {
                *elevation = z;
            }
            e.bounds = geometry_core::compute_bounds(&e.geometry);
            e
        };
        let make_line_z = |h: &str, layer: &str, x1: f64, y1: f64, x2: f64, y2: f64, z: f64| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: layer.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::new(x1.min(x2), y1.min(y2), z),
                max: Point3D::new(x1.max(x2), y1.max(y2), z),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::new(x1, y1, z),
                end: Point3D::new(x2, y2, z),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };

        // 1. Uniform L-shaped closed wall (200 mm thick, 6 vertices) -> DirectMeasurement!
        let l_wall = make_poly_z(
            "WL1",
            "NETCAT",
            &[
                (0.0, 0.0),
                (3000.0, 0.0),
                (3000.0, 200.0),
                (200.0, 200.0),
                (200.0, 2500.0),
                (0.0, 2500.0),
            ],
            true,
            0.0,
        );
        // 2. Stepped-thickness closed wall (100 mm -> 260 mm) -> footprint DirectMeasurement, thickness HeuristicEstimate!
        let stepped_wall = make_poly_z(
            "WS1",
            "NETCAT",
            &[
                (5000.0, 0.0),
                (7000.0, 0.0),
                (7000.0, 260.0),
                (6000.0, 260.0),
                (6000.0, 100.0),
                (5000.0, 100.0),
            ],
            true,
            0.0,
        );
        // 3. T-shaped wall (200 mm main + 200 mm branch)
        let t_wall = make_poly_z(
            "WT1",
            "NETCAT",
            &[
                (10000.0, 0.0),
                (13000.0, 0.0),
                (13000.0, 200.0),
                (11600.0, 200.0),
                (11600.0, 1800.0),
                (11400.0, 1800.0),
                (11400.0, 200.0),
                (10000.0, 200.0),
            ],
            true,
            0.0,
        );
        // 4. Two distinct parallel walls (1000 mm apart) -> BOTH Unique & DirectMeasurement!
        let par_a = make_poly_z(
            "WPA",
            "NETCAT",
            &[(0.0, 5000.0), (2500.0, 5000.0), (2500.0, 5200.0), (0.0, 5200.0)],
            true,
            0.0,
        );
        let par_b = make_poly_z(
            "WPB",
            "NETCAT",
            &[(0.0, 6200.0), (2500.0, 6200.0), (2500.0, 6400.0), (0.0, 6400.0)],
            true,
            0.0,
        );
        // 5. Exact duplicate of par_a on SAME Z=0 -> MUST be ExactDuplicateExcluded (Unknown), NOT double-counted!
        let par_a_dup = make_poly_z(
            "WPA_DUP",
            "NETCAT",
            &[(0.0, 5000.0), (2500.0, 5000.0), (2500.0, 5200.0), (0.0, 5200.0)],
            true,
            0.0,
        );
        // 6. Identical instance of par_a on DIFFERENT floor Z=3600 -> MUST stay Unique!
        let par_a_fl2 = make_poly_z(
            "WPA_FL2",
            "NETCAT",
            &[(0.0, 5000.0), (2500.0, 5000.0), (2500.0, 5200.0), (0.0, 5200.0)],
            true,
            3600.0,
        );
        // 7. Partially overlapping walls on same Z=0 (50% collinear overlap) -> OverlapConflictNeedsReview!
        let ov_1 = make_poly_z(
            "WOV1",
            "NETCAT",
            &[(5000.0, 5000.0), (7000.0, 5000.0), (7000.0, 5200.0), (5000.0, 5200.0)],
            true,
            0.0,
        );
        let ov_2 = make_poly_z(
            "WOV2",
            "NETCAT",
            &[(6000.0, 5000.0), (8000.0, 5000.0), (8000.0, 5200.0), (6000.0, 5200.0)],
            true,
            0.0,
        );
        // 8. Door leaf lines 200 mm apart on NCUA -> MUST NOT be counted as masonry walls!
        let door_l1 = make_line_z("DL1", "NCUA", 10000.0, 5000.0, 11200.0, 5000.0, 0.0);
        let door_l2 = make_line_z("DL2", "NCUA", 10000.0, 5200.0, 11200.0, 5200.0, 0.0);

        let top = vec![
            l_wall, stepped_wall, t_wall, par_a, par_b, par_a_dup, par_a_fl2, ov_1, ov_2, door_l1, door_l2,
        ];
        let rep = recognize_plan(&top, &top, &RecognitionOptions::default(), false, vec![]);

        let by_h = |h: &str| rep.walls.iter().find(|w| w.provenance.handle == h);

        // Door leaf lines on NCUA never produce masonry walls
        assert!(by_h("DL1").is_none() && by_h("DL2").is_none(), "NCUA door lines must NOT create walls!");

        // Uniform L-wall -> DirectMeasurement & Unique
        let wl = by_h("WL1").unwrap();
        assert_eq!(wl.overlap_status, WallOverlapStatus::Unique);
        assert_eq!(wl.measurement_kind, MeasurementKind::DirectMeasurement);

        // Stepped wall -> footprint DirectMeasurement, thickness HeuristicEstimate
        let ws = by_h("WS1").unwrap();
        assert_eq!(ws.attribute_measurements.footprint_area, MeasurementKind::DirectMeasurement);
        assert_eq!(ws.attribute_measurements.thickness, MeasurementKind::HeuristicEstimate);
        assert_eq!(ws.measurement_kind, MeasurementKind::HeuristicEstimate);

        // T-wall exists and is Unique
        let wt = by_h("WT1").unwrap();
        assert_eq!(wt.overlap_status, WallOverlapStatus::Unique);

        // Two distinct parallel walls BOTH Unique & DirectMeasurement
        assert_eq!(by_h("WPA").unwrap().overlap_status, WallOverlapStatus::Unique);
        assert_eq!(by_h("WPB").unwrap().overlap_status, WallOverlapStatus::Unique);

        // Exact duplicate on same Z excluded cleanly!
        let dup = by_h("WPA_DUP").unwrap();
        assert_eq!(dup.overlap_status, WallOverlapStatus::ExactDuplicateExcluded);
        assert_eq!(dup.measurement_kind, MeasurementKind::Unknown);
        assert_eq!(dup.duplicate_of_wall_id.as_deref(), Some(by_h("WPA").unwrap().wall_id.as_str()));

        // Identical wall on Z=3600 (floor 2) preserved as Unique!
        let fl2 = by_h("WPA_FL2").unwrap();
        assert_eq!(fl2.overlap_status, WallOverlapStatus::Unique);
        assert_eq!(fl2.measurement_kind, MeasurementKind::DirectMeasurement);

        // Partially overlapping walls flagged as OverlapConflictNeedsReview & excluded from DirectMeasurement!
        assert_eq!(by_h("WOV1").unwrap().overlap_status, WallOverlapStatus::OverlapConflictNeedsReview);
        assert_eq!(by_h("WOV2").unwrap().overlap_status, WallOverlapStatus::OverlapConflictNeedsReview);
        assert_eq!(by_h("WOV1").unwrap().measurement_kind, MeasurementKind::Unknown);
        assert!(rep.needs_confirmation.iter().any(|nc| nc.category == "duplicate_wall"));
        assert!(rep.needs_confirmation.iter().any(|nc| nc.category == "wall_overlap_conflict"));
    }

    #[test]
    fn room_with_standalone_interior_column_subtracts_cw_hole_accurately() {
        // 6000 x 5000 mm room (= 30.0 m²) with a standalone 1000 x 1000 mm structural island (= 1.0 m²) in the center!
        let outer = make_poly(
            "W_OUT",
            "NETCAT",
            &[(0.0, 0.0), (6000.0, 0.0), (6000.0, 5000.0), (0.0, 5000.0)],
            true,
        );
        // Standalone center column/shaft island (drawn as 4 walls enclosing 1000x1000 mm at [2500..3500, 2000..3000])
        let island = make_poly(
            "C_ISL",
            "NETCAT",
            &[
                (2500.0, 2000.0),
                (3500.0, 2000.0),
                (3500.0, 3000.0),
                (2500.0, 3000.0),
            ],
            true,
        );
        let top = vec![outer, island];
        let rep = recognize_plan(&top, &top, &RecognitionOptions::default(), false, vec![]);
        let main_room = rep
            .spaces
            .iter()
            .max_by(|a, b| a.area_m2.total_cmp(&b.area_m2))
            .expect("main room should exist");
        assert_eq!(
            main_room.boundary_holes.len(),
            1,
            "standalone interior island must emit exactly 1 CW boundary hole"
        );
        let hole_signed = crate::spaces::polygon_signed_area_m2(&main_room.boundary_holes[0]);
        assert!(hole_signed < -0.75, "hole must have negative (CW) signed area, got {hole_signed}");
        let outer_area = crate::spaces::polygon_signed_area_m2(&main_room.boundary_polygon);
        let net_area = outer_area + hole_signed;
        assert!((main_room.polygon_area_m2 - net_area).abs() < 0.01);
        assert!(
            main_room.area_m2 < 29.2 && main_room.area_m2 > 27.5,
            "net room area with 1.0 m2 island subtracted should be ~28.5 m2, got {}",
            main_room.area_m2
        );
        assert!(!main_room.boundary_hash.is_empty(), "boundary_hash must be populated");
    }

    #[test]
    fn da_nang_label_never_matches_an_substring() {
        let room = make_poly(
            "W1",
            "NETCAT",
            &[(0.0, 0.0), (4000.0, 0.0), (4000.0, 3500.0), (0.0, 3500.0)],
            true,
        );
        let txt = CadEntity {
            handle: "T_DN".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "GHICHU".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(1800.0, 1600.0),
                max: Point3D::xy(2200.0, 1800.0),
            }),
            geometry: EntityGeometry::Text {
                content: "P.ĐA NĂNG".into(),
                plain_text: Some("P.ĐA NĂNG".into()),
                detected_encoding: None,
                position: Point3D::xy(2000.0, 1700.0),
                height: 150.0,
                rotation_rad: 0.0,
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let top = vec![room.clone(), txt];
        let rep = recognize_plan(&top, &[room], &RecognitionOptions::default(), false, vec![]);
        assert_eq!(rep.spaces.len(), 1);
        assert_eq!(rep.spaces[0].proposed_function_code, "phong_da_nang");
        assert_ne!(rep.spaces[0].proposed_function_code, "phong_an");
    }

    #[test]
    fn xref_plan_promotion_recognizes_spaces_and_respects_blind_mode() {
        let xref_ref = CadEntity {
            handle: "XREF1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "0".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: true,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(-10000.0, -10000.0),
                max: Point3D::xy(20000.0, 20000.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "BASE_PLAN_XREF".into(),
                insertion: Point3D::xy(0.0, 0.0),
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
        let mut wall_in_xref = make_poly(
            "XREF1:W1",
            "BASE_PLAN_XREF|A-WALL",
            &[(0.0, 0.0), (3000.0, 0.0), (3000.0, 2000.0), (0.0, 2000.0)],
            true,
        );
        wall_in_xref.is_from_xref = true;
        wall_in_xref.block_instance_path = vec!["XREF1".into()];
        wall_in_xref.block_name_path = vec!["BASE_PLAN_XREF".into()];
        wall_in_xref.block_depth = Some(1);

        let room_txt_in_xref = CadEntity {
            handle: "XREF1:T1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "BASE_PLAN_XREF|GHICHU".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: true,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(1200.0, 900.0),
                max: Point3D::xy(1800.0, 1100.0),
            }),
            geometry: EntityGeometry::Text {
                content: "WC 02".into(),
                plain_text: Some("WC 02".into()),
                detected_encoding: None,
                position: Point3D::xy(1500.0, 1000.0),
                height: 150.0,
                rotation_rad: 0.0,
            },
            source_entity_handle: Some("T1".into()),
            parent_block_handle: Some("XREF1".into()),
            parent_block_name: Some("BASE_PLAN_XREF".into()),
            block_instance_path: vec!["XREF1".into()],
            block_name_path: vec!["BASE_PLAN_XREF".into()],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };

        let wc_block_in_xref = CadEntity {
            handle: "XREF1:BWC".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "BASE_PLAN_XREF|NOITHAT".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: true,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(200.0, 200.0),
                max: Point3D::xy(650.0, 900.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "WC_TOILET".into(),
                insertion: Point3D::xy(400.0, 550.0),
                scale: Point3D::new(1.0, 1.0, 1.0),
                rotation_rad: 0.0,
                attributes: BTreeMap::new(),
            },
            source_entity_handle: Some("BWC".into()),
            parent_block_handle: Some("XREF1".into()),
            parent_block_name: Some("BASE_PLAN_XREF".into()),
            block_instance_path: vec!["XREF1".into()],
            block_name_path: vec!["BASE_PLAN_XREF".into()],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };

        let opts_a = RecognitionOptions {
            scope_window: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(-500.0, -500.0),
                max: Point3D::xy(3500.0, 2500.0),
            }),
            ..RecognitionOptions::default()
        };
        let rep_a = recognize_plan(
            &[xref_ref.clone()],
            &[wall_in_xref.clone(), room_txt_in_xref.clone(), wc_block_in_xref.clone()],
            &opts_a,
            false,
            vec![],
        );
        assert_eq!(rep_a.spaces.len(), 1, "Xref room polygon must be recognized");
        assert_eq!(rep_a.spaces[0].proposed_function_code, "wc");
        assert_eq!(rep_a.spaces[0].room_code.as_deref(), Some("WC 02"));

        let opts_b = RecognitionOptions {
            blind_mode: true,
            ..opts_a
        };
        let rep_b = recognize_plan(
            &[xref_ref],
            &[wall_in_xref, room_txt_in_xref, wc_block_in_xref],
            &opts_b,
            false,
            vec![],
        );
        assert_eq!(rep_b.spaces.len(), 1);
        assert!(
            rep_b.spaces[0].existing_name.is_none(),
            "blind mode must scrub Xref room text label"
        );
        assert_eq!(
            rep_b.spaces[0].proposed_function_code, "wc",
            "blind mode still infers WC from promoted Xref toilet fixture"
        );
    }

    #[test]
    fn alpha11_p01_p02_retains_hidden_steel_frame_under_balcony_and_keeps_missing_z_null() {
        // Balcony room SP-01 (`x=[0..2500], y=[0..3500]`) + exposed glass roof hatch (`x=[2500..5500]`)
        // + HIDDEN steel frame extending 1200 mm UNDER the balcony (`x=[1300..5500]`)!
        let balc_wall = make_poly(
            "BW1",
            "NETCAT",
            &[(0.0, 0.0), (2500.0, 0.0), (2500.0, 3500.0), (0.0, 3500.0)],
            true,
        );
        let balc_txt = CadEntity {
            handle: "BT1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "GHI CHU".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(800.0, 1500.0),
                max: Point3D::xy(1400.0, 1700.0),
            }),
            geometry: EntityGeometry::Text {
                content: "BAN CÔNG".into(),
                plain_text: Some("BAN CÔNG".into()),
                detected_encoding: None,
                position: Point3D::xy(1000.0, 1600.0),
                height: 150.0,
                rotation_rad: 0.0,
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let glass_hatch = CadEntity {
            handle: "GH1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Hatch,
            layer: "LAYER5".into(),
            color_index: None,
            linetype: Some("Continuous".into()),
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(2500.0, 0.0),
                max: Point3D::xy(5500.0, 3500.0),
            }),
            geometry: EntityGeometry::Hatch {
                pattern_name: "AR-RROOF".into(),
                loop_count: 1,
                area: Some(10_500_000.0),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let mk_hidden = |h: &str, pts: &[(f64, f64)]| {
            let mut p = make_poly(h, "KX-HATCH", pts, false);
            p.linetype = Some("HIDDEN".into());
            p
        };
        let h_perim = mk_hidden("HF1", &[(1300.0, 0.0), (5500.0, 0.0), (5500.0, 3500.0), (1300.0, 3500.0)]);
        let h_bar1 = mk_hidden("HF2", &[(1300.0, 1000.0), (5500.0, 1000.0), (5500.0, 1050.0), (1300.0, 1050.0)]);
        let h_bar2 = mk_hidden("HF3", &[(1300.0, 2200.0), (5500.0, 2200.0), (5500.0, 2250.0), (1300.0, 2250.0)]);
        let h_pur1 = mk_hidden("HF4", &[(2200.0, 0.0), (2250.0, 0.0), (2250.0, 3500.0), (2200.0, 3500.0)]);
        let h_pur2 = mk_hidden("HF5", &[(4000.0, 0.0), (4050.0, 0.0), (4050.0, 3500.0), (4000.0, 3500.0)]);

        let rep = recognize_plan(
            &[balc_wall, balc_txt, glass_hatch, h_perim, h_bar1, h_bar2, h_pur1, h_pur2],
            &[],
            &RecognitionOptions {
                floor_label: "Lầu 1".into(),
                ..RecognitionOptions::default()
            },
            false,
            vec![],
        );
        assert_eq!(rep.hidden_projection_entities_count, 5, "all 5 HIDDEN polylines must be retained");
        assert!(
            rep.layered_elements.iter().any(|e| e.element_type == project_schema::LayeredElementType::GlassRoof),
            "must recognize GlassRoof from AR-RROOF hatch"
        );
        let steel = rep
            .layered_elements
            .iter()
            .find(|e| e.element_type == project_schema::LayeredElementType::SteelFrame)
            .expect("must recognize hidden SteelFrame from retained HIDDEN grid");
        assert_eq!(steel.projection_type, project_schema::ProjectionType::HiddenUnderSlab);
        assert!(steel.z_min_mm.is_none() && steel.z_max_mm.is_none(), "missing Z evidence MUST stay null!");
        assert!(
            steel.spatial_relationships.iter().any(|r| {
                matches!(
                    r.relation,
                    project_schema::SpatialRelationKind::BelowSlab
                        | project_schema::SpatialRelationKind::Below
                ) && r.verification_status == project_schema::VerificationStatus25D::Inferred
            }),
            "SteelFrame overlapping Balcony must emit Inferred BelowSlab/Below spatial relationship (never Observed without section proof)"
        );
        assert!(
            steel.spatial_relationships.iter().any(|r| {
                r.relation == project_schema::SpatialRelationKind::OverlapsXy
                    && r.verification_status == project_schema::VerificationStatus25D::Observed
            }),
            "SteelFrame overlapping Balcony must emit Observed OverlapsXy"
        );
        let su = rep.sketchup_intermediate.as_ref().expect("SketchUp intermediate export present");
        assert!(!su.auto_3d_generation_enabled, "alpha.11 must NEVER auto-build 3D");
        assert!(su.elements.iter().all(|e| !e.ready_for_3d_generation));
    }

    #[test]
    fn alpha11_p03_anti_false_identity_separates_three_distinct_glass_roofs() {
        let mk_t = |h: &str, x: f64, y: f64, ly: &str, txt: &str| DossierTextItem {
            handle: h.into(),
            layer: ly.into(),
            text: txt.into(),
            position: Point3D::xy(x, y),
            bounds: None,
            height: 150.0,
            source_kind: "text".into(),
            parent_block_handle: None,
            parent_block_name: None,
        };
        let dwg = DossierDrawingScan {
            drawing_name: "ARCH.dwg".into(),
            drawing_id: "arch1".into(),
            units: "millimeters".into(),
            is_active_drawing: true,
            entity_count: 50,
            texts: vec![
                // Sheet 1: Front canopy Axis 1-1a / A-B
                mk_t("A1", 1000.0, 1000.0, "TEXT", "MẶT BẰNG MÁI KÍNH KHUNG SẮT TRỤC A-B TL 1/25"),
                mk_t("A2", 1200.0, 900.0, "TRUC", "1a"),
                mk_t("A3", 1300.0, 900.0, "TRUC", "A"),
                mk_t("A4", 1400.0, 900.0, "TRUC", "B"),
                // Sheet 2: Section of same front canopy
                mk_t("B1", 20000.0, 1000.0, "TEXT", "MẶT CẮT MÁI KÍNH KHUNG SẮT 1-1 & 2-2 TL 1/25"),
                mk_t("B2", 20200.0, 900.0, "TRUC", "1a"),
                // Sheet 3: Distinct rear glass roof at Axis 5 / WC01
                mk_t("C1", 40000.0, 1000.0, "TEXT", "CHI TIẾT MÁI KÍNH TRỤC 5 / WC01"),
                mk_t("C2", 40200.0, 900.0, "TRUC", "5"),
                // Sheet 4: Distinct roof skylight on Tầng Mái
                mk_t("D1", 60000.0, 1000.0, "TEXT", "MẶT BẰNG MÁI KÍNH TẦNG MÁI GIẾNG TRỜI"),
            ],
            tables: vec![],
            dimensions: vec![],
            blocks: vec![],
            hatches: vec![],
            frame_candidates: vec![],
            warnings: vec![],
        };
        let rep = run_full_dossier_search(&[dwg], None, &DossierSearchQuery::default());
        let align = rep.cross_drawing_alignment.expect("alignment report present");
        assert_eq!(align.element_groups.len(), 3, "must separate 3 distinct glass roofs despite identical material");
        assert!(
            !align.non_equivalent_same_material_separations.is_empty(),
            "must explicitly log anti-false-identity separation"
        );
        let front = align
            .element_groups
            .iter()
            .find(|g| g.shared_grid_axes.iter().any(|a| a.eq_ignore_ascii_case("1A")))
            .expect("front canopy group by dynamic axis 1A");
        assert_eq!(front.linked_sheet_ids.len(), 2, "plan + section of front canopy must link together");
    }

    #[test]
    fn alpha11_p05_exploded_folding_door_window_frame_no_wall_depth_default_and_no_pergola_false_openings() {
        // 1. Cut masonry wall (200 mm thick) + pergola slats on `NTHAY2` (MUST be rejected from openings!)
        let wall_poly = make_poly(
            "W1",
            "TUONG",
            &[(0.0, 0.0), (5000.0, 0.0), (5000.0, 200.0), (0.0, 200.0)],
            true,
        );
        // Exploded 4-leaf folding door D2 (3600 mm sill LINE + 4 thin leaf polylines on `CUA DI`)
        let sill_line = CadEntity {
            handle: "D2S".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "MB-GOC|CUA DI".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: true,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(500.0, 100.0),
                max: Point3D::xy(4100.0, 100.0),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::xy(500.0, 100.0),
                end: Point3D::xy(4100.0, 100.0),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let lf1 = make_poly("LF1", "MB-GOC|CUA DI", &[(500.0, 100.0), (540.0, 100.0), (540.0, 1000.0), (500.0, 1000.0)], true);
        let lf2 = make_poly("LF2", "MB-GOC|CUA DI", &[(540.0, 100.0), (810.0, 100.0), (810.0, 980.0), (540.0, 980.0)], true);
        // Closed single-rectangle window frame on `MB-GOC|CUA SO` (1000x200)
        let win_s5 = make_poly("WIN1", "MB-GOC|CUA SO", &[(6000.0, 0.0), (7000.0, 0.0), (7000.0, 200.0), (6000.0, 200.0)], true);
        // Pergola paired gap on `MB-GOC|NTHAY2` (MUST be rejected into `rejected_false_gaps`!)
        let pg1 = make_poly("PG1", "MB-GOC|NTHAY2", &[(0.0, 4000.0), (1000.0, 4000.0), (1000.0, 4200.0), (0.0, 4200.0)], true);
        let pg2 = make_poly("PG2", "MB-GOC|NTHAY2", &[(2200.0, 4000.0), (3200.0, 4000.0), (3200.0, 4200.0), (2200.0, 4200.0)], true);

        let rep = recognize_plan(
            &[wall_poly, sill_line, lf1, lf2, win_s5, pg1, pg2],
            &[],
            &RecognitionOptions::default(),
            false,
            vec![],
        );
        let d2 = rep
            .openings
            .iter()
            .find(|o| o.opening_kind == OpeningKind::SlidingOrFoldingDoor && (o.width_mm - 3600.0).abs() < 5.0)
            .expect("must recover exploded 3600mm folding door D2");
        assert!(
            d2.door_metrics.frame_depth_mm.is_none(),
            "P0.5 #4: frame_depth_mm MUST stay None (never defaulted to 200mm host wall thickness!)"
        );
        assert_eq!(d2.door_metrics.host_wall_thickness_mm, Some(200.0));
        assert!(
            rep.openings.iter().any(|o| o.opening_kind == OpeningKind::Window && (o.width_mm - 1000.0).abs() < 5.0),
            "must recover single-frame CUA SO window (1000x200)"
        );
        assert!(
            !rep.openings.iter().any(|o| o.provenance.layer.contains("NTHAY2")),
            "P0.5 #2: NTHAY2 pergola MUST NOT emit rough openings"
        );
        assert!(
            rep.rejected_false_gaps.iter().any(|g| g.reason.contains("pergola") || g.reason.contains("NTHAY2")),
            "pergola break must be recorded transparently in rejected_false_gaps"
        );
    }

    #[test]
    fn alpha11_p05_curved_or_l_shaped_balcony_outside_crossed_void_is_not_misclassified_as_void() {
        // Large square atrium void `[0..4000, 0..4000]` with X-cross diagonals `[0,0]->[4000,4000]` & `[0,4000]->[4000,0]`
        // and an adjacent L-corner balcony pocket `[3200..4400, 0..1200]` whose center lies inside the void's AABB
        // if an oblique/curved atrium cuts off the corner — prove polygon containment NEVER tags the outside pocket as void!
        let atrium_wall = make_poly(
            "AW1",
            "TUONG",
            &[
                (0.0, 0.0),
                (3000.0, 0.0),
                (4000.0, 1200.0),
                (4000.0, 4000.0),
                (0.0, 4000.0),
            ],
            true,
        );
        // Adjacent corner balcony pocket sitting in the triangular cut-off `[3000..4000, 0..1200]` (inside atrium AABB `[0..4000, 0..4000]`!)
        let pocket_wall = make_poly(
            "PW1",
            "TUONG",
            &[
                (3000.0, 0.0),
                (4600.0, 0.0),
                (4600.0, 1600.0),
                (4000.0, 1600.0),
                (4000.0, 1200.0),
            ],
            true,
        );
        let mk_diag = |h: &str, a: (f64, f64), b: (f64, f64)| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "NETMANH".into(),
            color_index: None,
            linetype: Some("HIDDEN".into()),
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(a.0.min(b.0), a.1.min(b.1)),
                max: Point3D::xy(a.0.max(b.0), a.1.max(b.1)),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::xy(a.0, a.1),
                end: Point3D::xy(b.0, b.1),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let d1 = mk_diag("VD1", (100.0, 100.0), (3900.0, 3900.0));
        let d2 = mk_diag("VD2", (100.0, 3900.0), (3900.0, 100.0));

        let rep = recognize_plan(
            &[atrium_wall, pocket_wall, d1, d2],
            &[],
            &RecognitionOptions::default(),
            false,
            vec![],
        );
        assert!(rep.spaces.len() >= 2, "must detect both atrium and adjacent pocket");
        let void_spaces: Vec<_> = rep
            .spaces
            .iter()
            .filter(|s| s.space_category == SpaceCategory::Void)
            .collect();
        assert_eq!(
            void_spaces.len(),
            1,
            "ONLY the true atrium containing the X-cross center/diagonals may be Void — adjacent pocket must NOT be misclassified!"
        );
    }

    #[test]
    fn alpha11_1_r2_bim_container_block_promoted_with_paired_iwall_and_standalone_hidden_excluded() {
        // Non-xref BIM container block `PLAN_BLOCK` (12m x 8m, >=40 children, >=3 layers incl. wall)
        // containing an outer wall enclosure, a paired dashed `I-WALL` interior divider, and an isolated
        // `HIDDEN` ceiling soffit line. Container must be promoted, `I-WALL` divides into 2 rooms,
        // isolated `HIDDEN` line stays excluded!
        let container_ref = CadEntity {
            handle: "BA".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "0".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(0.0, 0.0),
                max: Point3D::xy(12000.0, 8000.0),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: "REVIT_LVL2_PLAN".into(),
                insertion: Point3D::xy(0.0, 0.0),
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
        let child_tag = |mut e: CadEntity, layer: &str, lt: Option<&str>| {
            e.layer = layer.into();
            e.linetype = lt.map(|s| s.to_string());
            e.parent_block_handle = Some("BA".into());
            e.parent_block_name = Some("REVIT_LVL2_PLAN".into());
            e.block_instance_path = vec!["BA".into()];
            e.block_name_path = vec!["REVIT_LVL2_PLAN".into()];
            e.block_depth = Some(1);
            e
        };
        let mut expanded = vec![
            child_tag(
                make_poly("BA:W_OUT", "A-WALL", &[(0.0, 0.0), (10000.0, 0.0), (10000.0, 6000.0), (0.0, 6000.0)], true),
                "A-WALL",
                None,
            ),
            // Paired double-line interior partition on dashed `I-WALL` at x=5000 / x=5120 (120 mm wall)
            child_tag(
                make_poly("BA:IW1", "I-WALL", &[(5000.0, 0.0), (5000.0, 6000.0)], false),
                "I-WALL",
                Some("DASHED"),
            ),
            child_tag(
                make_poly("BA:IW2", "I-WALL", &[(5120.0, 0.0), (5120.0, 6000.0)], false),
                "I-WALL",
                Some("DASHED"),
            ),
            // Isolated HIDDEN overhead soffit line at y=3000 (MUST NOT split rooms!)
            child_tag(
                make_poly("BA:HID1", "NET_KHUAT", &[(0.0, 3000.0), (10000.0, 3000.0)], false),
                "NET_KHUAT",
                Some("HIDDEN"),
            ),
        ];
        // Add >=38 auxiliary non-wall child entities across multiple layers so container passes >=40 children & >=3 layers heuristic
        for i in 0..40 {
            let x = 500.0 + (i as f64) * 200.0;
            expanded.push(child_tag(
                make_poly(
                    &format!("BA:DIM{i}"),
                    if i % 2 == 0 { "A-ANNO-DIMS" } else { "A-GRID" },
                    &[(x, 7000.0), (x + 100.0, 7000.0)],
                    false,
                ),
                if i % 2 == 0 { "A-ANNO-DIMS" } else { "A-GRID" },
                None,
            ));
        }

        let rep = recognize_plan(&[container_ref], &expanded, &RecognitionOptions::default(), false, vec![]);
        assert!(
            rep.fixtures.iter().all(|f| f.provenance.handle != "BA"),
            "promoted BIM container block BA must NOT become a giant fake fixture"
        );
        assert!(
            rep.spaces.len() == 2,
            "paired dashed I-WALL inside promoted container must split enclosure into exactly 2 rooms (isolated HIDDEN ignored), got {}",
            rep.spaces.len()
        );
    }

    #[test]
    fn alpha11_1_r2_topological_facade_trim_filter_preserves_standalone_thin_glazing() {
        // 1. Thick host window block (1400 x 150) + parallel exterior facade molding block (1400 x 50) offset 90 mm outward -> molding filtered, host kept.
        // 2. Standalone interior thin glass partition block (1600 x 45) far away -> MUST be preserved!
        let wall = make_poly("W1", "A-WALL", &[(0.0, 0.0), (8000.0, 0.0), (8000.0, 5000.0), (0.0, 5000.0)], true);
        let mk_open_blk = |h: &str, layer: &str, name: &str, x0: f64, y0: f64, x1: f64, y1: f64| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: layer.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(x0, y0),
                max: Point3D::xy(x1, y1),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: name.into(),
                insertion: Point3D::xy(0.5 * (x0 + x1), 0.5 * (y0 + y1)),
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
        let host_win = mk_open_blk("WIN_HOST", "A-GLAZ-WIND", "WD06_HOST", 1000.0, 0.0, 2400.0, 150.0);
        let trim_molding = mk_open_blk("WIN_TRIM", "A-GLAZ-WIND", "WIN_FACADE_TRIM", 1000.0, -90.0, 2400.0, -40.0);
        let standalone_glass = mk_open_blk("GLAZ_INT", "VACH_KINH", "VK_INT", 4000.0, 2500.0, 5600.0, 2545.0);

        let rep = recognize_plan(&[wall, host_win, trim_molding, standalone_glass], &[], &RecognitionOptions::default(), false, vec![]);
        let handles: Vec<&str> = rep.openings.iter().map(|o| o.provenance.handle.as_str()).collect();
        assert!(handles.contains(&"WIN_HOST"), "host window must be kept: {handles:?}");
        assert!(!handles.contains(&"WIN_TRIM"), "parallel exterior facade trim must be filtered: {handles:?}");
        assert!(handles.contains(&"GLAZ_INT"), "standalone thin interior glass partition must NEVER be discarded: {handles:?}");
    }

    #[test]
    fn alpha11_1_r2_compact_wc_vanity_sink_not_kitchen_conflict_and_upper_floor_balcony() {
        // Compact 3.6 m² bathroom containing a realistic 700x400 toilet + 800x450 vanity sink classified as KitchenSink
        let wc_wall = make_poly("W_WC", "TUONG", &[(0.0, 0.0), (2000.0, 0.0), (2000.0, 1800.0), (0.0, 1800.0)], true);
        let mk_blk = |h: &str, name: &str, x: f64, y: f64, bw: f64, bh: f64| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "NOITHAT".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D {
                min: Point3D::xy(x - 0.5 * bw, y - 0.5 * bh),
                max: Point3D::xy(x + 0.5 * bw, y + 0.5 * bh),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: name.into(),
                insertion: Point3D::xy(x, y),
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
        let toilet = mk_blk("F_WC", "WC_TOILET", 500.0, 900.0, 700.0, 400.0);
        let vanity_sink = mk_blk("F_SINK", "SINK_VANITY", 1450.0, 900.0, 800.0, 450.0);
        let opts = RecognitionOptions {
            floor_label: "Lầu 1".into(),
            ..RecognitionOptions::default()
        };
        let rep = recognize_plan(&[wc_wall, toilet, vanity_sink], &[], &opts, false, vec![]);
        assert_eq!(rep.spaces.len(), 1);
        assert_eq!(
            rep.spaces[0].proposed_function_code, "wc",
            "compact bathroom with toilet + vanity sink must stay wc, not vung_gop_can_kiem_tra: {:?}",
            rep.spaces[0].conflict_evidences
        );
    }

    #[test]
    fn alpha12_p1_heals_disconnected_rough_walls_and_reads_vietnamese_layers_without_bridging_doors() {
        let mk_line = |h: &str, lyr: &str, x1: f64, y1: f64, x2: f64, y2: f64| -> CadEntity {
            let geom = EntityGeometry::Line {
                start: Point3D::xy(x1, y1),
                end: Point3D::xy(x2, y2),
            };
            CadEntity {
                handle: h.into(),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Line,
                layer: lyr.into(),
                color_index: None,
                linetype: None,
                lineweight: None,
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
        };
        // Room 4000x3000 mm drawn on Vietnamese layer `KX- NET TUONG` with TWO disconnected corner/collinear gaps:
        //  - top-right corner gap: (3920, 3000) to (4000, 2930) (shortfall 80 mm + 70 mm <= 120 mm -> MUST heal!)
        //  - bottom collinear gap: (0, 0)-(1500, 0) and (1595, 0)-(4000, 0) (95 mm gap <= 120 mm -> MUST heal!)
        let ents = vec![
            mk_line("L1", "KX- NET TUONG", 0.0, 0.0, 1500.0, 0.0),
            mk_line("L2", "KX- NET TUONG", 1595.0, 0.0, 4000.0, 0.0),
            mk_line("L3", "KX- NET TUONG", 4000.0, 0.0, 4000.0, 2930.0),
            mk_line("L4", "KX- NET TUONG", 3920.0, 3000.0, 0.0, 3000.0),
            mk_line("L5", "KX- NET TUONG", 0.0, 3000.0, 0.0, 0.0),
        ];
        let rep = recognize_plan(&ents, &ents, &RecognitionOptions::default(), false, vec![]);
        assert_eq!(rep.spaces.len(), 1, "Disconnected <= 120mm corner & collinear gaps must heal to enclose the 12 m² room!");
        assert!((rep.spaces[0].area_m2 - 12.0).abs() < 0.35, "expected ~12.0 m², got {}", rep.spaces[0].area_m2);
        assert_eq!(rep.spaces[0].space_boundary_kind, "physical_room");
        assert!(
            rep.space_topology_audit.as_ref().is_some_and(|a| a.healed_wall_gaps_count >= 2),
            "expected >= 2 healed wall gaps recorded transparently"
        );

        // Now widen bottom gap to a real 900 mm doorway (1500 -> 2400) — MUST NOT be bridged by healer!
        let open_ents = vec![
            mk_line("D1", "KX- NET TUONG", 0.0, 0.0, 1500.0, 0.0),
            mk_line("D2", "KX- NET TUONG", 2400.0, 0.0, 4000.0, 0.0),
            mk_line("D3", "KX- NET TUONG", 4000.0, 0.0, 4000.0, 3000.0),
            mk_line("D4", "KX- NET TUONG", 4000.0, 3000.0, 0.0, 3000.0),
            mk_line("D5", "KX- NET TUONG", 0.0, 3000.0, 0.0, 0.0),
        ];
        let open_rep = recognize_plan(&open_ents, &open_ents, &RecognitionOptions::default(), false, vec![]);
        assert_eq!(
            open_rep.spaces.len(),
            0,
            "900 mm doorway must NEVER be falsely bridged by the 120 mm disconnected-endpoint healer!"
        );
    }

    #[test]
    fn alpha12_p02_p04_p06_door_assembly_office_bed_plausibility_and_space_boundary_kind() {
        // Office room (0..5000 x 0..4000) with explicit text "VĂN PHÒNG" + a misclassified Bed block (2000x1600)
        // plus an opening block with fixed sidelight width (overall 2700 mm vs 850 mm leaf).
        let wall = make_poly("W_OFF", "KX- NET TUONG", &[(0.0, 0.0), (5000.0, 0.0), (5000.0, 4000.0), (0.0, 4000.0)], true);
        let txt_office = CadEntity {
            handle: "T_OFF".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "GHICHU".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D { min: Point3D::xy(2000.0, 2000.0), max: Point3D::xy(2800.0, 2200.0) }),
            geometry: EntityGeometry::Text {
                content: "VĂN PHÒNG LÀM VIỆC".into(),
                plain_text: Some("VĂN PHÒNG LÀM VIỆC".into()),
                detected_encoding: None,
                position: Point3D::xy(2100.0, 2100.0),
                height: 150.0,
                rotation_rad: 0.0,
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let bed_blk = CadEntity {
            handle: "B_BED".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "VATDUNG".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D { min: Point3D::xy(1000.0, 800.0), max: Point3D::xy(3000.0, 2400.0) }),
            geometry: EntityGeometry::BlockReference {
                block_name: "BED_DOUBLE".into(),
                insertion: Point3D::xy(2000.0, 1600.0),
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
        let door_blk = CadEntity {
            handle: "B_DR".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "KX- CUA".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D { min: Point3D::xy(500.0, 0.0), max: Point3D::xy(3200.0, 850.0) }),
            geometry: EntityGeometry::BlockReference {
                block_name: "DOOR_SIDELIGHT".into(),
                insertion: Point3D::xy(1850.0, 425.0),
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
        let swing_arc = CadEntity {
            handle: "B_DR:1".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Arc,
            layer: "KX- CUA".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(project_schema::BoundingBox3D { min: Point3D::xy(500.0, 0.0), max: Point3D::xy(1350.0, 850.0) }),
            geometry: EntityGeometry::Arc {
                center: Point3D::xy(500.0, 0.0),
                radius: 850.0,
                start_angle_rad: 0.0,
                end_angle_rad: std::f64::consts::FRAC_PI_2,
                normal: Point3D::new(0.0, 0.0, 1.0),
            },
            source_entity_handle: None,
            parent_block_handle: Some("B_DR".into()),
            parent_block_name: Some("DOOR_SIDELIGHT".into()),
            block_instance_path: vec!["B_DR".into()],
            block_name_path: vec!["DOOR_SIDELIGHT".into()],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };
        let top = vec![wall, txt_office, bed_blk, door_blk];
        let exp = vec![swing_arc];
        let rep = recognize_plan(&top, &exp, &RecognitionOptions::default(), false, vec![]);

        // P0.2 DoorAssemblySpec must detect door_with_fixed_sidelight (2700 overall - 850 leaf = 1850 fixed!)
        let dr = rep.openings.iter().find(|o| o.provenance.handle == "B_DR").expect("B_DR found");
        let asm = dr.door_assembly.as_ref().expect("door_assembly populated");
        assert_eq!(asm.assembly_kind, "door_with_fixed_sidelight");
        assert_eq!(asm.operation_type, "swing_plus_fixed");
        assert_eq!(asm.has_fixed_glazing, Some(true));
        assert_eq!(asm.fixed_glazing_width_mm, Some(1850.0));

        // P0.4 Plausibility audit must flag Bed inside commercial_office WITHOUT erasing needs_confirmation!
        let pa = rep.plausibility_audit.as_ref().expect("plausibility_audit populated");
        assert_eq!(pa.building_typology, "commercial_office");
        assert!(
            pa.findings.iter().any(|f| f.code == "TYPOLOGY_MISMATCH_BED_IN_OFFICE"),
            "expected TYPOLOGY_MISMATCH_BED_IN_OFFICE finding, got {:?}",
            pa.findings
        );
        assert!(
            rep.needs_confirmation.iter().any(|nc| nc.category == "fixture_plausibility"),
            "plausibility anomaly must route to needs_confirmation"
        );
    }
}
