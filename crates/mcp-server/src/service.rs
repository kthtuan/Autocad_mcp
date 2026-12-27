//! Core application service implementing all 17 v0.1 MCP tools with strict
//! 8-stage workflow enforcement (Inspect -> Analyze -> Recognize -> Plan ->
//! Preview -> Execute -> Verify -> Report).

use crate::transport::BridgeTransport;
use planner::{
    collect_referenced_handles, verify_execution_state, ExecutionReport, OperationPlan, PlanStatus,
    PlanStore, WorkflowStage,
};
use project_schema::{
    BlocksResult, BridgeRequest, CadOperation, CircleSpec, DrawingInfo, EntityModification,
    EntityQueryFilter, ErrorCode, ExecuteBatchParams, ExecuteBatchResult, InspectEntitiesResult,
    LayersResult, LineSpec, OpenDrawingsResult, PermissionMode, PolylineSpec, QueryEntitiesResult,
    RemoteStatusResult, RollbackParams, RollbackResult, SelectionResult, StructuredError,
    BRIDGE_PROTOCOL_VERSION,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;
use validation::{validate_operations, LiveValidationContext, ValidationPolicy, ValidationReport};

/// Unified response for direct write convenience tools (`create_lines`,
/// `create_polylines`, `create_circles`, `modify_entities`, `delete_entities`)
/// supporting both `dry_run: true` (returns `OperationPlan`) and live execution
/// (returns `ExecutionReport`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DirectMutationOutcome {
    DryRun { plan: OperationPlan },
    Executed { report: ExecutionReport },
}

/// Thread-safe application service orchestrating validation, planning,
/// bridge IPC, post-execution verification, and rollback.
#[derive(Clone)]
pub struct AutoCadMcpService {
    transport: Arc<dyn BridgeTransport>,
    plans: Arc<PlanStore>,
    policy: ValidationPolicy,
    default_timeout_ms: u64,
}

impl AutoCadMcpService {
    pub fn new(transport: Arc<dyn BridgeTransport>, policy: ValidationPolicy) -> Self {
        Self {
            transport,
            plans: Arc::new(PlanStore::new()),
            policy,
            default_timeout_ms: 15_000,
        }
    }

    async fn bridge_call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: serde_json::Value,
        timeout_ms: Option<u64>,
    ) -> Result<T, StructuredError> {
        let req = BridgeRequest::new(method, params, timeout_ms.unwrap_or(self.default_timeout_ms));
        let resp = self.transport.call(req).await?;
        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Bridge method '{method}' failed without error details."),
                )
            }));
        }
        let val = resp.result.ok_or_else(|| {
            StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!("Bridge method '{method}' returned ok=true with null result."),
            )
        })?;
        serde_json::from_value(val).map_err(|e| {
            StructuredError::new(
                ErrorCode::ProtocolMismatch,
                format!("Failed decoding '{method}' response: {e}"),
            )
        })
    }

    // -------------------------------------------------------------------------
    // 1..8 Read / Inspection Tools
    // -------------------------------------------------------------------------

    pub async fn remote_status(&self) -> Result<RemoteStatusResult, StructuredError> {
        match self
            .bridge_call::<RemoteStatusResult>("remote_status", serde_json::json!({}), Some(5_000))
            .await
        {
            Ok(mut status) => {
                // Effective permission mode is the strictest between server policy and bridge.
                if self.policy.permission_mode == PermissionMode::ReadOnly {
                    status.permission_mode = PermissionMode::ReadOnly;
                }
                Ok(status)
            }
            Err(err) if err.code == ErrorCode::BridgeOffline => Ok(RemoteStatusResult {
                connected: false,
                bridge_version: "offline".into(),
                protocol_version: BRIDGE_PROTOCOL_VERSION,
                autocad_version: "unknown".into(),
                autocad_product: "AutoCAD (Bridge Offline)".into(),
                pipe_name: self.transport.endpoint_name(),
                permission_mode: self.policy.permission_mode,
                open_drawing_count: 0,
                active_drawing_name: None,
                supported_methods: vec![],
                simulated: self.transport.is_simulated(),
            }),
            Err(e) => Err(e),
        }
    }

    pub async fn drawing_info(&self) -> Result<DrawingInfo, StructuredError> {
        self.bridge_call("drawing_info", serde_json::json!({}), None)
            .await
    }

    pub async fn list_open_drawings(&self) -> Result<OpenDrawingsResult, StructuredError> {
        self.bridge_call("list_open_drawings", serde_json::json!({}), None)
            .await
    }

    pub async fn get_selection(&self) -> Result<SelectionResult, StructuredError> {
        self.bridge_call("get_selection", serde_json::json!({}), None)
            .await
    }

    pub async fn inspect_entities(
        &self,
        handles: Vec<String>,
    ) -> Result<InspectEntitiesResult, StructuredError> {
        if handles.is_empty() || handles.len() > 200 {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                "inspect_entities requires between 1 and 200 handles.",
            ));
        }
        self.bridge_call(
            "inspect_entities",
            serde_json::json!({ "handles": handles }),
            None,
        )
        .await
    }

    pub async fn query_entities(
        &self,
        mut filter: EntityQueryFilter,
    ) -> Result<QueryEntitiesResult, StructuredError> {
        if filter.limit == 0 {
            filter.limit = 200;
        }
        filter.limit = filter.limit.min(2000);
        let params = serde_json::to_value(&filter).map_err(|e| {
            StructuredError::new(ErrorCode::InvalidParameters, format!("Invalid filter: {e}"))
        })?;
        self.bridge_call("query_entities", params, Some(30_000))
            .await
    }

    pub async fn list_layers(&self) -> Result<LayersResult, StructuredError> {
        self.bridge_call("list_layers", serde_json::json!({}), None)
            .await
    }

    pub async fn list_blocks(&self) -> Result<BlocksResult, StructuredError> {
        self.bridge_call("list_blocks", serde_json::json!({}), None)
            .await
    }

    // -------------------------------------------------------------------------
    // Live Context Inspection Helper (Stages 1-3)
    // -------------------------------------------------------------------------

    async fn build_live_validation_context(
        &self,
        operations: &[CadOperation],
    ) -> Result<(String, LiveValidationContext), StructuredError> {
        let layers_res = self.list_layers().await?;
        let mut layers = HashMap::with_capacity(layers_res.layers.len());
        for layer in layers_res.layers {
            layers.insert(layer.name.to_lowercase(), layer);
        }

        let referenced = collect_referenced_handles(operations);
        let mut target_entities = HashMap::new();
        if !referenced.is_empty() {
            // Chunk inspection by 200 handles
            for chunk in referenced.chunks(200) {
                let inspected = self.inspect_entities(chunk.to_vec()).await?;
                for entity in inspected.entities {
                    target_entities.insert(entity.handle.to_uppercase(), entity);
                }
            }
        }

        Ok((
            layers_res.drawing_token,
            LiveValidationContext {
                layers,
                target_entities,
            },
        ))
    }

    // -------------------------------------------------------------------------
    // 9..12 Workflow Tools: validate / plan / execute / rollback
    // -------------------------------------------------------------------------

    pub async fn validate_operations_tool(
        &self,
        plan_id: Option<String>,
        operations: Option<Vec<CadOperation>>,
        check_live_drawing: bool,
    ) -> Result<ValidationReport, StructuredError> {
        let ops = match (plan_id, operations) {
            (Some(pid), _) => self.plans.get_plan(&pid)?.operations,
            (None, Some(ops)) => ops,
            (None, None) => {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Provide either plan_id or operations to validate.",
                ));
            }
        };

        if check_live_drawing {
            let (_token, live_ctx) = self.build_live_validation_context(&ops).await?;
            Ok(validate_operations(&ops, &self.policy, Some(&live_ctx)))
        } else {
            Ok(validate_operations(&ops, &self.policy, None))
        }
    }

    pub async fn plan_operations(
        &self,
        drawing_token: Option<String>,
        description: Option<String>,
        operations: Vec<CadOperation>,
    ) -> Result<OperationPlan, StructuredError> {
        let (live_token, live_ctx) = self.build_live_validation_context(&operations).await?;
        if let Some(expected) = &drawing_token {
            if expected != &live_token {
                return Err(StructuredError::new(
                    ErrorCode::DrawingTokenMismatch,
                    format!(
                        "Provided drawing_token '{}' does not match active drawing '{}'. Call drawing_info first.",
                        expected, live_token
                    ),
                ));
            }
        }
        let report = validate_operations(&operations, &self.policy, Some(&live_ctx));
        let plan = self
            .plans
            .create_plan(live_token, description, operations, report);
        Ok(plan)
    }

    pub async fn execute_operations(&self, plan_id: &str) -> Result<ExecutionReport, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }

        let plan = self.plans.get_plan(plan_id)?;
        if plan.status == PlanStatus::Executed {
            return Err(StructuredError::new(
                ErrorCode::PlanAlreadyExecuted,
                format!("Plan '{plan_id}' has already been executed."),
            ));
        }
        if !plan.validation.valid {
            return Err(plan.validation.first_error().unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Plan failed validation and cannot be executed.",
                )
            }));
        }

        // Re-validate against live drawing right before commit (Stage 6 guard)
        let (live_token, live_ctx) = self.build_live_validation_context(&plan.operations).await?;
        if live_token != plan.drawing_token {
            return Err(StructuredError::new(
                ErrorCode::DrawingTokenMismatch,
                format!(
                    "Drawing state changed since plan '{}' was created (planned='{}', current='{}'). Re-plan before executing.",
                    plan_id, plan.drawing_token, live_token
                ),
            ));
        }
        let fresh_validation = validate_operations(&plan.operations, &self.policy, Some(&live_ctx));
        if !fresh_validation.valid {
            return Err(fresh_validation.first_error().unwrap_or_else(|| {
                StructuredError::new(
                    ErrorCode::InvalidParameters,
                    "Pre-execution live validation failed.",
                )
            }));
        }

        let execution_id = Uuid::new_v4().to_string();
        let batch_params = ExecuteBatchParams {
            execution_id: execution_id.clone(),
            drawing_token: plan.drawing_token.clone(),
            operations: plan.operations.clone(),
        };

        // Stage 6: Execute atomically inside AutoCAD Transaction
        let batch_res: ExecuteBatchResult = self
            .bridge_call(
                "execute_batch",
                serde_json::to_value(&batch_params).unwrap(),
                Some(30_000),
            )
            .await?;

        // Stage 7: Verify actual post-execution state by re-reading all touched handles!
        let mut all_touched: Vec<String> = Vec::new();
        all_touched.extend(batch_res.created_handles.iter().cloned());
        all_touched.extend(batch_res.modified_handles.iter().cloned());
        all_touched.extend(batch_res.deleted_handles.iter().cloned());

        let mut verified_entities = Vec::new();
        let mut missing_handles = Vec::new();
        for chunk in all_touched.chunks(200) {
            let inspect = self.inspect_entities(chunk.to_vec()).await?;
            verified_entities.extend(inspect.entities);
            missing_handles.extend(inspect.missing_handles);
        }

        let verification = verify_execution_state(&batch_res, &verified_entities, &missing_handles);
        if !verification.verified {
            return Err(StructuredError::new(
                ErrorCode::VerificationFailed,
                format!(
                    "Post-execution verification failed: {}",
                    verification.discrepancies.join("; ")
                ),
            )
            .with_details(serde_json::to_value(&verification).unwrap_or_default()));
        }

        self.plans.mark_executed(plan_id, &execution_id)?;

        let warnings: Vec<String> = fresh_validation
            .diagnostics
            .into_iter()
            .filter(|d| d.severity == validation::DiagnosticSeverity::Warning)
            .map(|d| d.message)
            .collect();

        // Stage 8: Report
        Ok(ExecutionReport {
            plan_id: plan_id.to_string(),
            execution_id,
            completed_stages: vec![
                WorkflowStage::Inspect,
                WorkflowStage::Analyze,
                WorkflowStage::Recognize,
                WorkflowStage::Plan,
                WorkflowStage::Preview,
                WorkflowStage::Execute,
                WorkflowStage::Verify,
                WorkflowStage::Report,
            ],
            success: true,
            transaction_committed: batch_res.transaction_committed,
            rollback_available: batch_res.rollback_available,
            drawing_token_before: batch_res.drawing_token_before,
            drawing_token_after: batch_res.drawing_token_after,
            created_handles: batch_res.created_handles,
            modified_handles: batch_res.modified_handles,
            deleted_handles: batch_res.deleted_handles,
            verification,
            verified_entities,
            warnings,
        })
    }

    pub async fn rollback_operations(
        &self,
        execution_id: String,
        drawing_token: Option<String>,
    ) -> Result<RollbackResult, StructuredError> {
        if self.policy.permission_mode == PermissionMode::ReadOnly {
            return Err(StructuredError::new(
                ErrorCode::PermissionDenied,
                "Server is running in read_only mode.",
            ));
        }
        let params = RollbackParams {
            execution_id: execution_id.clone(),
            drawing_token,
        };
        let mut res: RollbackResult = self
            .bridge_call(
                "rollback_execution",
                serde_json::to_value(&params).unwrap(),
                Some(30_000),
            )
            .await?;

        // Re-verify erased handles are gone and restored handles exist
        let mut check_handles = Vec::new();
        check_handles.extend(res.erased_created_handles.iter().cloned());
        check_handles.extend(res.restored_modified_handles.iter().cloned());
        check_handles.extend(res.restored_deleted_handles.iter().cloned());

        let mut verified = res.rolled_back;
        if !check_handles.is_empty() {
            let mut present = std::collections::HashSet::new();
            for chunk in check_handles.chunks(200) {
                let insp = self.inspect_entities(chunk.to_vec()).await?;
                for e in insp.entities {
                    present.insert(e.handle.to_uppercase());
                }
            }
            let created_gone = res
                .erased_created_handles
                .iter()
                .all(|h| !present.contains(&h.to_uppercase()));
            let modified_back = res
                .restored_modified_handles
                .iter()
                .all(|h| present.contains(&h.to_uppercase()));
            let deleted_back = res
                .restored_deleted_handles
                .iter()
                .all(|h| present.contains(&h.to_uppercase()));
            verified = res.rolled_back && created_gone && modified_back && deleted_back;
        }
        res.verified = verified;
        if !verified {
            return Err(StructuredError::new(
                ErrorCode::RollbackFailed,
                format!("Rollback verification failed for execution '{execution_id}'."),
            ));
        }
        self.plans.mark_rolled_back(&execution_id);
        Ok(res)
    }

    // -------------------------------------------------------------------------
    // 13..17 Direct Convenience Mutation Tools (Always routed through Pipeline!)
    // -------------------------------------------------------------------------

    async fn run_direct_mutation(
        &self,
        drawing_token: Option<String>,
        description: &str,
        operation: CadOperation,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        let plan = self
            .plan_operations(drawing_token, Some(description.to_string()), vec![operation])
            .await?;
        if dry_run || !plan.validation.valid {
            return Ok(DirectMutationOutcome::DryRun { plan });
        }
        let report = self.execute_operations(&plan.plan_id).await?;
        Ok(DirectMutationOutcome::Executed { report })
    }

    pub async fn create_lines(
        &self,
        drawing_token: Option<String>,
        lines: Vec<LineSpec>,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_lines",
            CadOperation::CreateLines { lines },
            dry_run,
        )
        .await
    }

    pub async fn create_polylines(
        &self,
        drawing_token: Option<String>,
        polylines: Vec<PolylineSpec>,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_polylines",
            CadOperation::CreatePolylines { polylines },
            dry_run,
        )
        .await
    }

    pub async fn create_circles(
        &self,
        drawing_token: Option<String>,
        circles: Vec<CircleSpec>,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct create_circles",
            CadOperation::CreateCircles { circles },
            dry_run,
        )
        .await
    }

    pub async fn modify_entities(
        &self,
        drawing_token: Option<String>,
        modifications: Vec<EntityModification>,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct modify_entities",
            CadOperation::ModifyEntities { modifications },
            dry_run,
        )
        .await
    }

    pub async fn delete_entities(
        &self,
        drawing_token: Option<String>,
        handles: Vec<String>,
        dry_run: bool,
    ) -> Result<DirectMutationOutcome, StructuredError> {
        self.run_direct_mutation(
            drawing_token,
            "Direct delete_entities",
            CadOperation::DeleteEntities { handles },
            dry_run,
        )
        .await
    }
}
