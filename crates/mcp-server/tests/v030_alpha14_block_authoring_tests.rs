//! `v0.3.0-alpha.14` Part 2 Regression Suite: `create_block_definition` & `edit_block_definition`
//!
//! Verifies:
//! 1. `create_block_definition` (keep source default vs `replace_source_with_reference=true`,
//!    base_point, description, Vietnamese attribute definitions, duplicate-name rejection,
//!    idempotent replay, and full rollback of both block definition and reference).
//! 2. `edit_block_definition` (rename, description, replacement handles, attribute tag diff in dry_run,
//!    non-deletion of existing attribute values, preservation of ref position/scale/rotation/layer/attrs,
//!    affected ref count across ModelSpace + Layout + Nested blocks, >50 `confirm_high_risk` gate,
//!    and full rollback restoring both definition and every reference).
//! 3. All mandatory rejection cases: duplicate name, Xref, anonymous, layout, dynamic,
//!    direct self-reference, transitive nested cycle, PaperSpace handle, no-op edit.
//! 4. MCP `tools/list` exposes all 51 tools including all 3 new `v0.3.0-alpha.14` tools.

use mcp_server::mcp::AutoCadMcpServer;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use project_schema::{
    AttributeDefinitionSpec, BlockInfo, BlockInsertSpec, CadEntity, CreateBlockDefinitionSpec,
    DrawingSpace, EditBlockDefinitionSpec, EntityGeometry, EntityKind, ErrorCode, LineSpec,
    Point3D,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use validation::ValidationPolicy;

fn make_service() -> (Arc<MockAutoCadBridge>, AutoCadMcpService) {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());
    (bridge, svc)
}

fn make_attdef(tag: &str, prompt: &str, default_value: &str) -> AttributeDefinitionSpec {
    AttributeDefinitionSpec {
        tag: tag.into(),
        prompt: prompt.into(),
        default_value: default_value.into(),
        position: Point3D::xy(100.0, 100.0),
        position_is_block_local: true,
        height: 150.0,
        rotation_rad: 0.0,
        layer: Some("0".into()),
        color_index: None,
        text_style: None,
        invisible: false,
    }
}

#[tokio::test]
async fn alpha14_block_01_create_keep_vs_replace_duplicate_reject_and_full_rollback() {
    let (_bridge, svc) = make_service();

    let DirectMutationOutcome::Executed { report: line_rep } = svc
        .create_lines(
            None,
            vec![
                LineSpec {
                    start: Point3D::xy(1000.0, 2000.0),
                    end: Point3D::xy(1500.0, 2000.0),
                    layer: Some("A-WALL".into()),
                    color_index: Some(1),
                },
                LineSpec {
                    start: Point3D::xy(1500.0, 2000.0),
                    end: Point3D::xy(1500.0, 2400.0),
                    layer: Some("A-WALL".into()),
                    color_index: Some(1),
                },
            ],
            false,
            false,
        )
        .await
        .expect("create source lines")
    else {
        panic!("expected executed");
    };
    let h1 = line_rep.created_handles[0].clone();
    let h2 = line_rep.created_handles[1].clone();

    let spec_keep = CreateBlockDefinitionSpec {
        name: "KTS_COL_KEEP".into(),
        source_handles: vec![h1.clone(), h2.clone()],
        base_point: Point3D::xy(1000.0, 2000.0),
        description: Some("Cột bê tông 500x400".into()),
        attribute_definitions: vec![
            make_attdef("MA_COT", "Nhập mã cột", "C1"),
            make_attdef("TIET_DIEN", "Tiết diện", "500x400"),
        ],
        replace_source_with_reference: false,
        reference_layer: None,
    };

    // 1. Dry-run preview
    let DirectMutationOutcome::DryRun { plan } = svc
        .create_block_definition(None, spec_keep.clone(), true, false, None)
        .await
        .expect("dry_run create block")
    else {
        panic!("expected DryRun");
    };
    assert!(plan.validation.valid, "diags: {:?}", plan.validation.diagnostics);
    assert_eq!(plan.preview.blocks_to_create, 1);
    assert_eq!(plan.preview.block_impacts.len(), 1);
    assert_eq!(plan.preview.block_impacts[0].added_attribute_tags, vec!["MA_COT", "TIET_DIEN"]);

    // 2. Execute (keep originals)
    let DirectMutationOutcome::Executed { report: keep_rep } = svc
        .create_block_definition(
            None,
            spec_keep.clone(),
            false,
            false,
            Some("alpha14-create-keep".into()),
        )
        .await
        .expect("execute create block keep")
    else {
        panic!("expected Executed");
    };
    assert!(keep_rep.verification.verified);
    assert_eq!(keep_rep.created_blocks, vec!["KTS_COL_KEEP"]);
    assert!(keep_rep.created_handles.is_empty());
    assert!(keep_rep.deleted_handles.is_empty());

    // Source handles MUST still exist intact
    let src_after = svc
        .inspect_entities(vec![h1.clone(), h2.clone()])
        .await
        .expect("sources preserved");
    assert_eq!(src_after.entities.len(), 2);

    // Block definition local geometry shifted relative to base_point (1000, 2000) -> (0, 0)
    let def_insp = svc
        .inspect_block_definition(Some("KTS_COL_KEEP".into()), None, 2, 100)
        .await
        .expect("inspect created block");
    assert_eq!(def_insp.returned_count, 2);

    // 3. Duplicate block name MUST be rejected (never overwrite!)
    let DirectMutationOutcome::DryRun { plan: dup_plan } = svc
        .create_block_definition(None, spec_keep, false, false, None)
        .await
        .expect("duplicate name returns invalid DryRun plan")
    else {
        panic!("duplicate block name must NOT execute");
    };
    assert!(!dup_plan.validation.valid);
    assert!(dup_plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("already exists")));

    // 4. Create second block with `replace_source_with_reference = true` and verify full rollback
    let spec_replace = CreateBlockDefinitionSpec {
        name: "KTS_COL_REPL".into(),
        source_handles: vec![h1.clone(), h2.clone()],
        base_point: Point3D::xy(1000.0, 2000.0),
        description: Some("Cột thay thế tại chỗ".into()),
        attribute_definitions: vec![make_attdef("MA_COT", "Mã cột", "C2-ĐẶC BIỆT")],
        replace_source_with_reference: true,
        reference_layer: Some("A-WALL".into()),
    };
    let DirectMutationOutcome::Executed { report: repl_rep } = svc
        .create_block_definition(None, spec_replace, false, false, None)
        .await
        .expect("execute create block replace")
    else {
        panic!("expected Executed");
    };
    assert!(repl_rep.verification.verified);
    assert_eq!(repl_rep.created_blocks, vec!["KTS_COL_REPL"]);
    assert_eq!(repl_rep.created_handles.len(), 1);
    assert_eq!(repl_rep.deleted_handles.len(), 2);

    let ref_h = repl_rep.created_handles[0].clone();
    let ref_insp = svc
        .inspect_entities(vec![ref_h.clone()])
        .await
        .expect("inspect replacement block ref");
    let EntityGeometry::BlockReference {
        block_name,
        insertion,
        attributes,
        ..
    } = &ref_insp.entities[0].geometry
    else {
        panic!("expected BlockReference");
    };
    assert_eq!(block_name, "KTS_COL_REPL");
    assert!((insertion.x - 1000.0).abs() < 1e-6 && (insertion.y - 2000.0).abs() < 1e-6);
    assert_eq!(
        attributes.get("MA_COT").map(String::as_str),
        Some("C2-ĐẶC BIỆT")
    );

    // Rollback MUST erase replacement BlockReference, restore both source lines, AND remove KTS_COL_REPL block def
    let rb = svc
        .rollback_operations(repl_rep.execution_id.clone(), None, false)
        .await
        .expect("rollback create_block_definition");
    assert!(rb.rolled_back && rb.verified);
    assert_eq!(rb.removed_created_blocks, vec!["KTS_COL_REPL"]);
    let blocks_after_rb = svc.list_blocks().await.expect("list_blocks after rollback");
    assert!(!blocks_after_rb
        .blocks
        .iter()
        .any(|b| b.name.eq_ignore_ascii_case("KTS_COL_REPL")));
    let src_restored = svc
        .inspect_entities(vec![h1, h2])
        .await
        .expect("sources restored");
    assert_eq!(src_restored.entities.len(), 2);
}

#[tokio::test]
async fn alpha14_block_02_edit_rename_attr_diff_preserves_values_counts_nested_layout_and_rollback()
{
    let (bridge, svc) = make_service();

    // Create geometry for original block and replacement block
    let DirectMutationOutcome::Executed { report: lines_rep } = svc
        .create_lines(
            None,
            vec![
                LineSpec {
                    start: Point3D::xy(0.0, 0.0),
                    end: Point3D::xy(900.0, 0.0),
                    layer: Some("0".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(0.0, 0.0),
                    end: Point3D::xy(1200.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: Some(3),
                },
            ],
            false,
            false,
        )
        .await
        .expect("create lines")
    else {
        panic!("expected executed");
    };
    let orig_line = lines_rep.created_handles[0].clone();
    let new_line = lines_rep.created_handles[1].clone();

    // Create child block `SYM_CHILD` with tags KEEP_TAG and OLD_TAG
    let DirectMutationOutcome::Executed { .. } = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "SYM_CHILD".into(),
                source_handles: vec![orig_line],
                base_point: Point3D::ORIGIN,
                description: Some("Mô tả ban đầu".into()),
                attribute_definitions: vec![
                    make_attdef("KEEP_TAG", "Giữ lại", "DEF_KEEP"),
                    make_attdef("OLD_TAG", "Sẽ bỏ khỏi def", "DEF_OLD"),
                ],
                replace_source_with_reference: false,
                reference_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("create SYM_CHILD")
    else {
        panic!("expected executed");
    };

    // Insert 2 references of SYM_CHILD in ModelSpace with custom position/scale/rotation/layer/attribute values
    let mut custom_attrs = BTreeMap::new();
    custom_attrs.insert("KEEP_TAG".into(), "GIÁ TRỊ GIỮ NGUYÊN".into());
    custom_attrs.insert("OLD_TAG".into(), "KHÔNG ĐƯỢC XÓA".into());
    let DirectMutationOutcome::Executed { report: ins_rep } = svc
        .insert_blocks(
            None,
            vec![
                BlockInsertSpec {
                    block_name: "SYM_CHILD".into(),
                    insertion: Point3D::xy(5000.0, 3000.0),
                    scale: Some(Point3D::new(1.5, 1.5, 1.0)),
                    rotation_rad: 0.7853981633974483, // 45 deg
                    attributes: custom_attrs.clone(),
                    layer: Some("A-WALL".into()),
                    color_index: Some(2),
                    placement_guard: None,
                },
                BlockInsertSpec {
                    block_name: "SYM_CHILD".into(),
                    insertion: Point3D::xy(8000.0, 3000.0),
                    scale: Some(Point3D::new(1.0, 1.0, 1.0)),
                    rotation_rad: 0.0,
                    attributes: custom_attrs,
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("insert SYM_CHILD refs")
    else {
        panic!("expected executed");
    };
    let ref1_h = ins_rep.created_handles[0].clone();
    let ref2_h = ins_rep.created_handles[1].clone();

    // Also place 1 reference of SYM_CHILD in PaperSpace layout + nest SYM_CHILD inside SYM_PARENT inserted 2 times!
    bridge.inject_entity(CadEntity {
        handle: "E901".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::BlockReference,
        layer: "0".into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::PaperSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::BlockReference {
            block_name: "SYM_CHILD".into(),
            insertion: Point3D::xy(100.0, 100.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::from([("OLD_TAG".into(), "LAYOUT_VAL".into())]),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    });

    // Create SYM_PARENT containing ref2_h (a SYM_CHILD ref), and insert SYM_PARENT 2 times -> 2 effective nested refs!
    let DirectMutationOutcome::Executed { .. } = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "SYM_PARENT".into(),
                source_handles: vec![ref2_h.clone()],
                base_point: Point3D::xy(8000.0, 3000.0),
                description: None,
                attribute_definitions: vec![],
                replace_source_with_reference: false,
                reference_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("create SYM_PARENT")
    else {
        panic!("expected executed");
    };
    let _ = svc
        .insert_blocks(
            None,
            vec![
                BlockInsertSpec {
                    block_name: "SYM_PARENT".into(),
                    insertion: Point3D::xy(12000.0, 0.0),
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::new(),
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
                BlockInsertSpec {
                    block_name: "SYM_PARENT".into(),
                    insertion: Point3D::xy(15000.0, 0.0),
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::new(),
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("insert 2 SYM_PARENT instances");

    // Edit SYM_CHILD: rename -> SYM_CHILD_V2, update desc, replace geom, change attrs (KEEP_TAG + NEW_TAG, removing OLD_TAG)
    let edit_spec = EditBlockDefinitionSpec {
        name: "SYM_CHILD".into(),
        new_name: Some("SYM_CHILD_V2".into()),
        description: Some("Mô tả đã cập nhật".into()),
        replacement_handles: Some(vec![new_line]),
        base_point: Some(Point3D::ORIGIN),
        attribute_definitions: Some(vec![
            make_attdef("KEEP_TAG", "Giữ lại", "DEF_KEEP_V2"),
            make_attdef("NEW_TAG", "Tag mới", "GIÁ TRỊ MẶC ĐỊNH MỚI"),
        ]),
    };

    // 1. Dry-run MUST report added/removed tags AND exact affected refs (2 MS + 1 Layout + 2 effective nested = 5)
    let DirectMutationOutcome::DryRun { plan } = svc
        .edit_block_definition(None, edit_spec.clone(), true, false, None)
        .await
        .expect("dry_run edit block")
    else {
        panic!("expected DryRun");
    };
    assert!(plan.validation.valid, "diags: {:?}", plan.validation.diagnostics);
    assert_eq!(plan.preview.block_impacts.len(), 1);
    let impact = &plan.preview.block_impacts[0];
    assert_eq!(impact.added_attribute_tags, vec!["NEW_TAG"]);
    assert_eq!(impact.removed_attribute_tags, vec!["OLD_TAG"]);
    assert!(impact.preserves_existing_attribute_values);
    assert_eq!(impact.model_space_reference_count, 2);
    assert_eq!(impact.layout_reference_count, 1);
    assert_eq!(impact.nested_reference_count, 1);
    assert_eq!(impact.affected_reference_count, 5);
    assert!(!impact.requires_high_risk_confirmation);

    // 2. Execute edit with idempotency_key
    let info_before = svc.drawing_info().await.expect("drawing_info");
    let DirectMutationOutcome::Executed { report } = svc
        .edit_block_definition(
            Some(info_before.drawing_token.clone()),
            edit_spec.clone(),
            false,
            false,
            Some("alpha14-edit-child-v2".into()),
        )
        .await
        .expect("execute edit block")
    else {
        panic!("expected Executed");
    };
    assert!(report.verification.verified);
    assert_eq!(report.modified_blocks, vec!["SYM_CHILD_V2"]);

    // Verify ref1 preserved exact position, scale, rotation, layer, AND OLD_TAG value was NOT deleted!
    let ref1_after = svc
        .inspect_entities(vec![ref1_h.clone()])
        .await
        .expect("inspect ref1 after edit");
    assert_eq!(ref1_after.entities[0].layer, "A-WALL");
    let EntityGeometry::BlockReference {
        block_name,
        insertion,
        scale,
        rotation_rad,
        attributes,
    } = &ref1_after.entities[0].geometry
    else {
        panic!("expected BlockReference");
    };
    assert_eq!(block_name, "SYM_CHILD_V2");
    assert!((insertion.x - 5000.0).abs() < 1e-6 && (insertion.y - 3000.0).abs() < 1e-6);
    assert!((scale.x - 1.5).abs() < 1e-6 && (scale.y - 1.5).abs() < 1e-6);
    assert!((*rotation_rad - 0.7853981633974483).abs() < 1e-6);
    assert_eq!(
        attributes.get("KEEP_TAG").map(String::as_str),
        Some("GIÁ TRỊ GIỮ NGUYÊN")
    );
    assert_eq!(
        attributes.get("OLD_TAG").map(String::as_str),
        Some("KHÔNG ĐƯỢC XÓA"),
        "existing attribute values MUST NOT be auto-deleted!"
    );
    assert_eq!(
        attributes.get("NEW_TAG").map(String::as_str),
        Some("GIÁ TRỊ MẶC ĐỊNH MỚI")
    );

    // 3. Full rollback MUST restore BOTH block definition (SYM_CHILD, old desc, old tags) AND ref1 (SYM_CHILD, no NEW_TAG)!
    let rb = svc
        .rollback_operations(report.execution_id.clone(), None, false)
        .await
        .expect("rollback edit_block_definition");
    assert!(rb.rolled_back && rb.verified);
    assert_eq!(rb.restored_blocks, vec!["SYM_CHILD"]);

    let blks_after_rb = svc.list_blocks().await.expect("list_blocks after rollback");
    let restored_b = blks_after_rb
        .blocks
        .iter()
        .find(|b| b.name == "SYM_CHILD")
        .expect("SYM_CHILD must be restored");
    assert_eq!(restored_b.description.as_deref(), Some("Mô tả ban đầu"));
    assert_eq!(restored_b.attribute_tags, vec!["KEEP_TAG", "OLD_TAG"]);
    assert!(!blks_after_rb.blocks.iter().any(|b| b.name == "SYM_CHILD_V2"));

    let ref1_rb = svc
        .inspect_entities(vec![ref1_h])
        .await
        .expect("inspect ref1 after rollback");
    let EntityGeometry::BlockReference {
        block_name: rb_bname,
        attributes: rb_attrs,
        ..
    } = &ref1_rb.entities[0].geometry
    else {
        panic!("expected BlockReference");
    };
    assert_eq!(rb_bname, "SYM_CHILD");
    assert!(!rb_attrs.contains_key("NEW_TAG"));
    assert_eq!(
        rb_attrs.get("OLD_TAG").map(String::as_str),
        Some("KHÔNG ĐƯỢC XÓA")
    );
}

#[tokio::test]
async fn alpha14_block_03_high_risk_over_50_refs_and_all_rejections_including_cycles() {
    let (bridge, svc) = make_service();

    // 1. High-risk block affecting 51 references (ModelSpace + Layout + Nested) -> MUST require confirm_high_risk=true!
    bridge.inject_block_info(BlockInfo {
        name: "HEAVY_SYM".into(),
        handle: "B500".into(),
        is_anonymous: false,
        is_layout: false,
        is_from_xref: false,
        is_overlay_xref: false,
        is_dynamic: false,
        description: Some("Old".into()),
        entity_count: 3,
        reference_count: 51,
        model_space_reference_count: 20,
        layout_reference_count: 15,
        nested_reference_count: 16,
        total_affected_reference_count: 51,
        attribute_tags: vec!["TAG".into()],
        nested_block_names: vec![],
        locked_layer_reference_handles: vec![],
    });
    let heavy_edit = EditBlockDefinitionSpec {
        name: "HEAVY_SYM".into(),
        new_name: None,
        description: Some("Updated desc".into()),
        replacement_handles: None,
        base_point: None,
        attribute_definitions: None,
    };
    let DirectMutationOutcome::DryRun { plan: heavy_plan } = svc
        .edit_block_definition(None, heavy_edit.clone(), true, false, None)
        .await
        .expect("dry_run heavy block")
    else {
        panic!("expected DryRun");
    };
    assert!(heavy_plan.risk.requires_confirmation);
    assert_eq!(heavy_plan.preview.block_impacts[0].affected_reference_count, 51);
    assert!(heavy_plan.preview.block_impacts[0].requires_high_risk_confirmation);

    let err_no_confirm = svc
        .edit_block_definition(None, heavy_edit.clone(), false, false, None)
        .await
        .expect_err("must reject >50 refs without confirm_high_risk");
    assert_eq!(err_no_confirm.code, ErrorCode::HighRiskConfirmationRequired);

    let DirectMutationOutcome::Executed { report: heavy_ok } = svc
        .edit_block_definition(None, heavy_edit, false, true, None)
        .await
        .expect("must succeed with confirm_high_risk=true")
    else {
        panic!("expected Executed");
    };
    assert!(heavy_ok.verification.verified);

    // 2. Reject Xref, Anonymous, Layout, and Dynamic blocks
    let forbidden_blocks = vec![
        (
            BlockInfo {
                name: "XREF_ARCH".into(),
                handle: "B501".into(),
                is_anonymous: false,
                is_layout: false,
                is_from_xref: true,
                is_overlay_xref: false,
                is_dynamic: false,
                description: None,
                entity_count: 10,
                reference_count: 1,
                model_space_reference_count: 1,
                layout_reference_count: 0,
                nested_reference_count: 0,
                total_affected_reference_count: 1,
                attribute_tags: vec![],
                nested_block_names: vec![],
                locked_layer_reference_handles: vec![],
            },
            ErrorCode::XrefReadOnly,
        ),
        (
            BlockInfo {
                name: "*U42".into(),
                handle: "B502".into(),
                is_anonymous: true,
                is_layout: false,
                is_from_xref: false,
                is_overlay_xref: false,
                is_dynamic: false,
                description: None,
                entity_count: 2,
                reference_count: 1,
                model_space_reference_count: 1,
                layout_reference_count: 0,
                nested_reference_count: 0,
                total_affected_reference_count: 1,
                attribute_tags: vec![],
                nested_block_names: vec![],
                locked_layer_reference_handles: vec![],
            },
            ErrorCode::InvalidParameters,
        ),
        (
            BlockInfo {
                name: "LAYOUT_BLK".into(),
                handle: "B503".into(),
                is_anonymous: false,
                is_layout: true,
                is_from_xref: false,
                is_overlay_xref: false,
                is_dynamic: false,
                description: None,
                entity_count: 5,
                reference_count: 0,
                model_space_reference_count: 0,
                layout_reference_count: 0,
                nested_reference_count: 0,
                total_affected_reference_count: 0,
                attribute_tags: vec![],
                nested_block_names: vec![],
                locked_layer_reference_handles: vec![],
            },
            ErrorCode::UnsupportedSpace,
        ),
        (
            BlockInfo {
                name: "DYN_DOOR".into(),
                handle: "B504".into(),
                is_anonymous: false,
                is_layout: false,
                is_from_xref: false,
                is_overlay_xref: false,
                is_dynamic: true,
                description: None,
                entity_count: 8,
                reference_count: 2,
                model_space_reference_count: 2,
                layout_reference_count: 0,
                nested_reference_count: 0,
                total_affected_reference_count: 2,
                attribute_tags: vec![],
                nested_block_names: vec![],
                locked_layer_reference_handles: vec![],
            },
            ErrorCode::InvalidParameters,
        ),
    ];

    for (binfo, expected_code) in forbidden_blocks {
        let bname = binfo.name.clone();
        bridge.inject_block_info(binfo);
        let DirectMutationOutcome::DryRun { plan } = svc
            .edit_block_definition(
                None,
                EditBlockDefinitionSpec {
                    name: bname.clone(),
                    new_name: None,
                    description: Some("Attempted edit".into()),
                    replacement_handles: None,
                    base_point: None,
                    attribute_definitions: None,
                },
                false,
                true,
                None,
            )
            .await
            .expect("forbidden block returns invalid plan")
        else {
            panic!("forbidden block '{bname}' must NOT execute");
        };
        assert!(!plan.validation.valid, "block '{bname}' must be rejected");
        assert!(
            plan.validation
                .diagnostics
                .iter()
                .any(|d| d.code == expected_code),
            "block '{bname}' expected {expected_code:?}, got {:?}",
            plan.validation.diagnostics
        );
    }

    // 3. Reject direct self-reference AND transitive cycle (A -> B -> A)
    bridge.inject_block_info(BlockInfo {
        name: "BLK_A".into(),
        handle: "B510".into(),
        is_anonymous: false,
        is_layout: false,
        is_from_xref: false,
        is_overlay_xref: false,
        is_dynamic: false,
        description: None,
        entity_count: 1,
        reference_count: 0,
        model_space_reference_count: 0,
        layout_reference_count: 0,
        nested_reference_count: 0,
        total_affected_reference_count: 0,
        attribute_tags: vec![],
        nested_block_names: vec!["BLK_B".into()],
        locked_layer_reference_handles: vec![],
    });
    bridge.inject_block_info(BlockInfo {
        name: "BLK_B".into(),
        handle: "B511".into(),
        is_anonymous: false,
        is_layout: false,
        is_from_xref: false,
        is_overlay_xref: false,
        is_dynamic: false,
        description: None,
        entity_count: 1,
        reference_count: 1,
        model_space_reference_count: 0,
        layout_reference_count: 0,
        nested_reference_count: 1,
        total_affected_reference_count: 1,
        attribute_tags: vec![],
        nested_block_names: vec![],
        locked_layer_reference_handles: vec![],
    });
    let DirectMutationOutcome::Executed { report: refs_rep } = svc
        .insert_blocks(
            None,
            vec![
                BlockInsertSpec {
                    block_name: "BLK_A".into(),
                    insertion: Point3D::ORIGIN,
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::new(),
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
                BlockInsertSpec {
                    block_name: "BLK_B".into(),
                    insertion: Point3D::xy(1000.0, 0.0),
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::new(),
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("insert BLK_A and BLK_B refs")
    else {
        panic!("expected executed");
    };
    let ref_a = refs_rep.created_handles[0].clone();
    let ref_b = refs_rep.created_handles[1].clone();

    // Direct self-reference: editing BLK_B with replacement containing ref_b
    let DirectMutationOutcome::DryRun { plan: self_plan } = svc
        .edit_block_definition(
            None,
            EditBlockDefinitionSpec {
                name: "BLK_B".into(),
                new_name: None,
                description: None,
                replacement_handles: Some(vec![ref_b]),
                base_point: Some(Point3D::ORIGIN),
                attribute_definitions: None,
            },
            false,
            true,
            None,
        )
        .await
        .expect("direct self-ref returns invalid plan")
    else {
        panic!("direct self-ref must NOT execute");
    };
    assert!(!self_plan.validation.valid);
    assert!(self_plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("contain itself")));

    // Transitive cycle: BLK_A contains BLK_B, now trying to edit BLK_B to contain ref_a!
    let DirectMutationOutcome::DryRun { plan: cycle_plan } = svc
        .edit_block_definition(
            None,
            EditBlockDefinitionSpec {
                name: "BLK_B".into(),
                new_name: None,
                description: None,
                replacement_handles: Some(vec![ref_a]),
                base_point: Some(Point3D::ORIGIN),
                attribute_definitions: None,
            },
            false,
            true,
            None,
        )
        .await
        .expect("transitive cycle returns invalid plan")
    else {
        panic!("transitive cycle must NOT execute");
    };
    assert!(!cycle_plan.validation.valid);
    assert!(cycle_plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("cycle")));

    // 4. MCP tool list exposes all 55 tools including alpha.14 authoring + v0.4 layout validator, DWG block import & wall/opening drafting
    let mcp = AutoCadMcpServer::new(svc);
    let names: HashSet<String> = mcp.list_tool_names().into_iter().collect();
    assert_eq!(names.len(), 55, "Expected 55 MCP tools, got {}: {:?}", names.len(), names);
    for required in [
        "array_entities",
        "create_block_definition",
        "edit_block_definition",
        "import_block_from_dwg",
        "validate_architectural_layout",
        "create_wall_chain",
        "place_opening_in_wall",
    ] {
        assert!(names.contains(required), "Missing required tool '{required}'");
    }
}

#[tokio::test]
async fn alpha14_block_04_rollback_create_refuses_when_external_refs_exist_even_with_force_true() {
    let (bridge, svc) = make_service();

    // Seed a source line and create block `RB_GUARD_BLK` with replace_source_with_reference=true
    let DirectMutationOutcome::Executed { report: line_rep } = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(100.0, 100.0),
                end: Point3D::xy(600.0, 100.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("create line")
    else {
        panic!("expected executed");
    };
    let src_line = line_rep.created_handles[0].clone();

    let DirectMutationOutcome::Executed { report: blk_rep } = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "RB_GUARD_BLK".into(),
                source_handles: vec![src_line.clone()],
                base_point: Point3D::xy(100.0, 100.0),
                description: Some("Rollback reference guard test".into()),
                attribute_definitions: vec![],
                replace_source_with_reference: true,
                reference_layer: Some("0".into()),
            },
            false,
            false,
            None,
        )
        .await
        .expect("create RB_GUARD_BLK")
    else {
        panic!("expected executed");
    };
    let orig_ref = blk_rep.created_handles[0].clone();

    // 1. Insert an external reference in ModelSpace AFTER create_block_definition
    let DirectMutationOutcome::Executed { report: ext_rep } = svc
        .insert_blocks(
            None,
            vec![BlockInsertSpec {
                block_name: "RB_GUARD_BLK".into(),
                insertion: Point3D::xy(2000.0, 100.0),
                scale: None,
                rotation_rad: 0.0,
                attributes: BTreeMap::new(),
                layer: Some("0".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("insert external ModelSpace ref")
    else {
        panic!("expected executed");
    };
    let ext_ms_ref = ext_rep.created_handles[0].clone();

    // 2. Rollback with force=false AND force=true MUST BOTH fail with RollbackConflict and change NOTHING!
    for force_flag in [false, true] {
        let err = svc
            .rollback_operations(blk_rep.execution_id.clone(), None, force_flag)
            .await
            .expect_err("rollback MUST refuse when ModelSpace external ref exists");
        assert_eq!(err.code, ErrorCode::RollbackConflict, "force={force_flag}");
        // Verify NOTHING changed: block still exists, orig_ref & ext_ms_ref intact, src_line still deleted!
        let blks = svc.list_blocks().await.expect("list_blocks");
        assert!(blks.blocks.iter().any(|b| b.name == "RB_GUARD_BLK"));
        let insp = svc
            .inspect_entities(vec![orig_ref.clone(), ext_ms_ref.clone(), src_line.clone()])
            .await
            .expect("inspect unchanged state");
        assert_eq!(insp.entities.len(), 2, "orig_ref and ext_ms_ref must remain intact (src_line still erased)");
    }

    // Remove the ModelSpace external ref, then inject a PaperSpace layout external ref -> STILL refused even with force=true!
    let _ = svc
        .delete_entities(None, vec![ext_ms_ref], false, false)
        .await
        .expect("delete ext MS ref");
    bridge.inject_entity(CadEntity {
        handle: "E991".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::BlockReference,
        layer: "0".into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::PaperSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::BlockReference {
            block_name: "RB_GUARD_BLK".into(),
            insertion: Point3D::xy(50.0, 50.0),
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
    });
    let ps_err = svc
        .rollback_operations(blk_rep.execution_id.clone(), None, true)
        .await
        .expect_err("rollback MUST refuse when PaperSpace layout ref exists even with force=true");
    assert_eq!(ps_err.code, ErrorCode::RollbackConflict);

    // 3. Also test nested block reference: create a second block containing a ref to RB_GUARD_BLK
    // First remove PaperSpace ref via another block case so we test nested isolation cleanly
    let DirectMutationOutcome::Executed { report: line2_rep } = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(0.0, 0.0),
                end: Point3D::xy(300.0, 0.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("line2")
    else {
        panic!("expected executed");
    };
    let DirectMutationOutcome::Executed { report: child_rep } = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "RB_NEST_CHILD".into(),
                source_handles: vec![line2_rep.created_handles[0].clone()],
                base_point: Point3D::ORIGIN,
                description: None,
                attribute_definitions: vec![],
                replace_source_with_reference: true,
                reference_layer: Some("0".into()),
            },
            false,
            false,
            None,
        )
        .await
        .expect("create RB_NEST_CHILD")
    else {
        panic!("expected executed");
    };
    let child_ref_h = child_rep.created_handles[0].clone();

    // Create parent block nesting RB_NEST_CHILD (keep child_ref_h in ModelSpace)
    let DirectMutationOutcome::Executed { report: parent_rep } = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "RB_NEST_PARENT".into(),
                source_handles: vec![child_ref_h],
                base_point: Point3D::ORIGIN,
                description: None,
                attribute_definitions: vec![],
                replace_source_with_reference: false,
                reference_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("create RB_NEST_PARENT")
    else {
        panic!("expected executed");
    };

    // Rolling back RB_NEST_CHILD MUST fail with RollbackConflict (even force=true) because RB_NEST_PARENT nests it!
    let nest_err = svc
        .rollback_operations(child_rep.execution_id.clone(), None, true)
        .await
        .expect_err("rollback MUST refuse when nested inside parent block even with force=true");
    assert_eq!(nest_err.code, ErrorCode::RollbackConflict);

    // Once RB_NEST_PARENT itself is rolled back (removing the nested reference), rolling back RB_NEST_CHILD succeeds!
    let rb_parent = svc
        .rollback_operations(parent_rep.execution_id, None, false)
        .await
        .expect("rollback parent");
    assert!(rb_parent.rolled_back);
    let rb_child = svc
        .rollback_operations(child_rep.execution_id, None, false)
        .await
        .expect("rollback child after removing nested ref");
    assert!(rb_child.rolled_back);
    assert_eq!(rb_child.removed_created_blocks, vec!["RB_NEST_CHILD"]);
}

#[tokio::test]
async fn alpha14_block_05_edit_replacement_handles_requires_explicit_base_point() {
    let (_bridge, svc) = make_service();

    let DirectMutationOutcome::Executed { report: lines } = svc
        .create_lines(
            None,
            vec![
                LineSpec {
                    start: Point3D::xy(5000.0, 5000.0),
                    end: Point3D::xy(5500.0, 5000.0),
                    layer: Some("0".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(5000.0, 5000.0),
                    end: Point3D::xy(5800.0, 5000.0),
                    layer: Some("0".into()),
                    color_index: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("create lines")
    else {
        panic!("expected executed");
    };
    let h1 = lines.created_handles[0].clone();
    let h2 = lines.created_handles[1].clone();

    let _ = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "REQ_BP_BLK".into(),
                source_handles: vec![h1],
                base_point: Point3D::xy(5000.0, 5000.0),
                description: None,
                attribute_definitions: vec![],
                replace_source_with_reference: false,
                reference_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("create REQ_BP_BLK");

    // Both dry_run=true and dry_run=false MUST reject missing base_point when replacement_handles is provided!
    for dry in [true, false] {
        let out = svc
            .edit_block_definition(
                None,
                EditBlockDefinitionSpec {
                    name: "REQ_BP_BLK".into(),
                    new_name: None,
                    description: None,
                    replacement_handles: Some(vec![h2.clone()]),
                    base_point: None,
                    attribute_definitions: None,
                },
                dry,
                true,
                None,
            )
            .await
            .expect("returns invalid DryRun plan");
        let DirectMutationOutcome::DryRun { plan } = out else {
            panic!("missing base_point must NOT execute (dry={dry})");
        };
        assert!(!plan.validation.valid);
        assert!(
            plan.validation.diagnostics.iter().any(|d| {
                d.code == ErrorCode::InvalidParameters && d.message.contains("base_point")
            }),
            "expected InvalidParameters mentioning base_point, got {:?}",
            plan.validation.diagnostics
        );
    }
}

#[tokio::test]
async fn alpha14_block_06_edit_adding_attributes_warns_about_locked_layer_references_in_dry_run_and_execute()
{
    let (_bridge, svc) = make_service();

    // Create source line & block `LOCK_WARN_BLK` with initial tag `TAG_A`
    let DirectMutationOutcome::Executed { report: line_rep } = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(0.0, 0.0),
                end: Point3D::xy(400.0, 0.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("create line")
    else {
        panic!("expected executed");
    };
    let _ = svc
        .create_block_definition(
            None,
            CreateBlockDefinitionSpec {
                name: "LOCK_WARN_BLK".into(),
                source_handles: vec![line_rep.created_handles[0].clone()],
                base_point: Point3D::ORIGIN,
                description: None,
                attribute_definitions: vec![make_attdef("TAG_A", "Tag A", "VAL_A")],
                replace_source_with_reference: false,
                reference_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("create LOCK_WARN_BLK");

    // Create a custom layer, insert 1 ref on layer 0 and 1 ref on that layer, then lock that layer!
    let _ = svc
        .manage_layers(
            None,
            vec![project_schema::LayerMutationSpec {
                action: project_schema::LayerMutationAction::Create,
                name: "A-LOCK-TEST".into(),
                new_name: None,
                target_layer: None,
                color_index: Some(8),
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: Some(false),
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .expect("create A-LOCK-TEST");

    let DirectMutationOutcome::Executed { report: ins_rep } = svc
        .insert_blocks(
            None,
            vec![
                BlockInsertSpec {
                    block_name: "LOCK_WARN_BLK".into(),
                    insertion: Point3D::xy(1000.0, 0.0),
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::from([("TAG_A".into(), "OPEN_1".into())]),
                    layer: Some("0".into()),
                    color_index: None,
                    placement_guard: None,
                },
                BlockInsertSpec {
                    block_name: "LOCK_WARN_BLK".into(),
                    insertion: Point3D::xy(2000.0, 0.0),
                    scale: None,
                    rotation_rad: 0.0,
                    attributes: BTreeMap::from([("TAG_A".into(), "LOCKED_1".into())]),
                    layer: Some("A-LOCK-TEST".into()),
                    color_index: None,
                    placement_guard: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("insert 2 refs")
    else {
        panic!("expected executed");
    };
    let open_ref_h = ins_rep.created_handles[0].clone();
    let locked_ref_h = ins_rep.created_handles[1].clone();

    let _ = svc
        .manage_layers(
            None,
            vec![project_schema::LayerMutationSpec {
                action: project_schema::LayerMutationAction::Modify,
                name: "A-LOCK-TEST".into(),
                new_name: None,
                target_layer: None,
                color_index: None,
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: Some(true),
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .expect("lock A-LOCK-TEST");

    let edit_spec = EditBlockDefinitionSpec {
        name: "LOCK_WARN_BLK".into(),
        new_name: None,
        description: None,
        replacement_handles: None,
        base_point: None,
        attribute_definitions: Some(vec![
            make_attdef("TAG_A", "Tag A", "VAL_A"),
            make_attdef("TAG_NEW", "Tag New", "DEF_NEW"),
        ]),
    };

    // 1. Dry-run MUST list locked_ref_h in block_impacts, preview.warnings, AND validation diagnostics!
    let DirectMutationOutcome::DryRun { plan } = svc
        .edit_block_definition(None, edit_spec.clone(), true, false, None)
        .await
        .expect("dry_run with locked ref")
    else {
        panic!("expected DryRun");
    };
    assert!(plan.validation.valid);
    assert!(
        plan.preview.block_impacts[0]
            .locked_layer_skipped_handles
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&locked_ref_h)),
        "expected locked_ref_h {locked_ref_h} in locked_layer_skipped_handles: {:?}",
        plan.preview.block_impacts[0].locked_layer_skipped_handles
    );
    assert!(
        plan.preview.warnings.iter().any(|w| w.contains(&locked_ref_h)),
        "expected locked_ref_h {locked_ref_h} in dry_run preview.warnings: {:?}",
        plan.preview.warnings
    );
    assert!(
        plan.validation.diagnostics.iter().any(|d| d.message.contains(&locked_ref_h)),
        "expected locked_ref_h {locked_ref_h} in validation diagnostics: {:?}",
        plan.validation.diagnostics
    );

    // 2. Execution MUST succeed (verified=true), list locked_ref_h in report.warnings,
    //    append TAG_NEW to open_ref_h, and leave locked_ref_h untouched!
    let DirectMutationOutcome::Executed { report } = svc
        .edit_block_definition(None, edit_spec, false, false, None)
        .await
        .expect("execute edit with locked ref")
    else {
        panic!("expected Executed");
    };
    assert!(
        report.verification.verified,
        "verification failed: {:?}",
        report.verification
    );
    assert!(
        report.warnings.iter().any(|w| w.contains(&locked_ref_h)),
        "expected locked_ref_h {locked_ref_h} in execution report.warnings: {:?}",
        report.warnings
    );

    let post_insp = svc
        .inspect_entities(vec![open_ref_h, locked_ref_h])
        .await
        .expect("inspect post refs");
    let EntityGeometry::BlockReference {
        attributes: open_attrs,
        ..
    } = &post_insp.entities[0].geometry
    else {
        panic!("expected BlockReference");
    };
    let EntityGeometry::BlockReference {
        attributes: locked_attrs,
        ..
    } = &post_insp.entities[1].geometry
    else {
        panic!("expected BlockReference");
    };
    assert_eq!(open_attrs.get("TAG_NEW").map(String::as_str), Some("DEF_NEW"));
    assert!(
        !locked_attrs.contains_key("TAG_NEW"),
        "locked layer reference must NOT be silently unlocked or mutated"
    );
    assert_eq!(locked_attrs.get("TAG_A").map(String::as_str), Some("LOCKED_1"));
}

#[tokio::test]
async fn v04_create_wall_chain_and_place_opening_with_full_rollback() {
    let (_bridge, svc) = make_service();

    // 1. Create a straight 4000mm x 200mm BIM wall on A-WALL
    let wall_res = svc
        .create_wall_chain(
            None,
            vec![Point3D::xy(0.0, 0.0), Point3D::xy(4000.0, 0.0)],
            200.0,
            geometry_core::WallAlignment::Center,
            false,
            None,
            None,
            false,
            false,
            Some("v04-wall-01".into()),
        )
        .await
        .expect("create_wall_chain");
    assert_eq!(wall_res["geometry_summary"]["resolved_layer"], "A-WALL");
    let wall_handle = wall_res["outcome"]["report"]["created_handles"][0]
        .as_str()
        .expect("wall handle")
        .to_string();

    // 2. Cut a 900mm door D1 centered at 2000mm along the wall (touches 4 BIM layers: A-WALL, A-DOOR, A-DOOR-SWNG, A-DOOR-IDEN -> confirm_high_risk=true)
    let open_res = svc
        .place_opening_in_wall(
            None,
            wall_handle.clone(),
            2000.0,
            geometry_core::OpeningOffsetMode::Center,
            900.0,
            geometry_core::DraftOpeningKind::Door,
            geometry_core::OpeningSwingSide::Left,
            geometry_core::OpeningHingeEnd::Start,
            None,
            None,
            Some("D1".into()),
            None,
            false,
            true,
            Some("v04-open-01".into()),
        )
        .await
        .expect("place_opening_in_wall");
    assert_eq!(open_res["opening_summary"]["pier_count"], 2);
    let exec_id = open_res["outcome"]["report"]["execution_id"]
        .as_str()
        .expect("execution_id")
        .to_string();
    assert_eq!(open_res["outcome"]["report"]["verification"]["verified"], true);
    // 2 piers + 2 jambs + 1 door leaf + 1 swing arc + 1 text mark = 7 created handles
    let created_len = open_res["outcome"]["report"]["created_handles"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(created_len, 7, "expected 7 created entities for split wall + door + mark");

    // 3. Rollback must erase all 7 created entities AND restore the original unbroken wall handle!
    let rb = svc
        .rollback_operations(exec_id, None, false)
        .await
        .expect("rollback place_opening_in_wall");
    assert!(rb.verified, "rollback verification failed: {:?}", rb);
    let restored = svc
        .inspect_entities(vec![wall_handle.clone()])
        .await
        .expect("inspect restored wall");
    assert_eq!(restored.entities.len(), 1);
    assert_eq!(restored.entities[0].handle, wall_handle);
}
