#[tokio::test]
async fn enforces_high_risk_policy_and_detects_rollback_conflicts() {
    use mcp_server::mock_bridge::MockAutoCadBridge;
    use mcp_server::service::AutoCadMcpService;
    use project_schema::{CadOperation, EntityModification, ErrorCode, LineSpec, Point3D};
    use std::sync::Arc;
    use validation::{RiskLevel, ValidationPolicy};

    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // 1. Create 7 lines
    let lines: Vec<LineSpec> = (0..7)
        .map(|i| LineSpec {
            start: Point3D::xy(i as f64 * 100.0, 0.0),
            end: Point3D::xy(i as f64 * 100.0 + 50.0, 0.0),
            layer: Some("A-WALL".into()),
            color_index: None,
        })
        .collect();
    let create_plan = svc
        .plan_operations(None, Some("Seed 7 lines".into()), vec![CadOperation::CreateLines { lines }])
        .await
        .unwrap();
    let create_exec = svc.execute_operations(&create_plan.plan_id, false).await.unwrap();
    assert_eq!(create_exec.created_handles.len(), 7);

    // 2. Modify one of those created lines in a second execution -> creates rollback conflict for exec #1!
    let mod_plan = svc
        .plan_operations(
            None,
            Some("Edit line 0".into()),
            vec![CadOperation::ModifyEntities {
                modifications: vec![EntityModification {
                    handle: create_exec.created_handles[0].clone(),
                    layer: None,
                    color_index: Some(5),
                    translate: Some(Point3D::xy(10.0, 0.0)),
                    rotate_z_deg: None,
                    pivot: None,
                    scale_factor: None,
                    radius: None,
                    closed: None,
                    text_content: None,
                    attributes: None,
                    move_vertices: None,
                    set_vertices: None,
                    set_start_point: None,
                    set_end_point: None,
                    table_update: None,
                    placement_guard: None,
                }],
            }],
        )
        .await
        .unwrap();
    let _mod_exec = svc.execute_operations(&mod_plan.plan_id, false).await.unwrap();

    // Rolling back exec #1 without force MUST fail with ROLLBACK_CONFLICT
    let conflict_err = svc
        .rollback_operations(create_exec.execution_id.clone(), None, false)
        .await
        .unwrap_err();
    assert_eq!(conflict_err.code, ErrorCode::RollbackConflict);

    // 3. Deleting all 7 lines (> 5 threshold) MUST be classified as HIGH RISK & require confirmation
    let del_plan = svc
        .plan_operations(
            None,
            Some("Bulk delete 7 lines".into()),
            vec![CadOperation::DeleteEntities {
                handles: create_exec.created_handles.clone(),
            }],
        )
        .await
        .unwrap();
    assert_eq!(del_plan.risk.level, RiskLevel::High);
    assert!(del_plan.risk.requires_confirmation);

    let blocked = svc.execute_operations(&del_plan.plan_id, false).await.unwrap_err();
    assert_eq!(blocked.code, ErrorCode::HighRiskConfirmationRequired);

    // With explicit confirm_high_risk=true it executes and verifies cleanly
    let deleted = svc.execute_operations(&del_plan.plan_id, true).await.unwrap();
    assert!(deleted.success && deleted.verification.verified);
    assert_eq!(deleted.deleted_handles.len(), 7);
}
