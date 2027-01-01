//! 8-stage execution workflow planner, preview generator, plan store, and
//! post-execution verification comparator for `MCP_AutoCAD`.
//!
//! Workflow stages enforced on every mutating request:
//! 1. Inspect -> 2. Analyze -> 3. Recognize -> 4. Plan -> 5. Preview ->
//! 6. Execute -> 7. Verify -> 8. Report

use chrono::{DateTime, Utc};
use project_schema::{
    CadEntity, CadOperation, ErrorCode, ExecuteBatchResult, StageTimings, StructuredError,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::RwLock;
use uuid::Uuid;
use validation::{RiskAssessment, ValidationReport};

/// Discrete stages of the mandatory AI-CAD execution workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStage {
    Inspect,
    Analyze,
    Recognize,
    Plan,
    Preview,
    Execute,
    Verify,
    Report,
}

/// Lifecycle state of a stored plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Planned,
    Executed,
    RolledBack,
    Rejected,
}

/// Human- and AI-readable dry-run preview of planned CAD mutations.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlanPreview {
    pub lines_to_create: usize,
    pub polylines_to_create: usize,
    pub circles_to_create: usize,
    #[serde(default)]
    pub arcs_to_create: usize,
    #[serde(default)]
    pub splines_to_create: usize,
    #[serde(default)]
    pub texts_to_create: usize,
    #[serde(default)]
    pub mtexts_to_create: usize,
    #[serde(default)]
    pub mleaders_to_create: usize,
    #[serde(default)]
    pub hatches_to_create: usize,
    #[serde(default)]
    pub dimensions_to_create: usize,
    #[serde(default)]
    pub tables_to_create: usize,
    #[serde(default)]
    pub blocks_to_insert: usize,
    #[serde(default)]
    pub layers_to_manage: usize,
    #[serde(default)]
    pub entities_to_copy: usize,
    #[serde(default)]
    pub entities_to_mirror: usize,
    pub entities_to_modify: usize,
    pub entities_to_delete: usize,
    pub target_layers: Vec<String>,
    pub target_handles: Vec<String>,
    pub destructive: bool,
    pub summary: String,
}

/// Deterministic operation plan created during Stage 4 (Plan) & Stage 5 (Preview).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OperationPlan {
    pub plan_id: String,
    pub drawing_token: String,
    pub created_at: DateTime<Utc>,
    pub status: PlanStatus,
    pub completed_stages: Vec<WorkflowStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub operations: Vec<CadOperation>,
    pub preview: PlanPreview,
    pub risk: RiskAssessment,
    pub validation: ValidationReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
}

/// Verification summary proving actual AutoCAD state matches expected post-execution state.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VerificationSummary {
    pub verified: bool,
    pub expected_created: usize,
    pub verified_created: usize,
    pub expected_modified: usize,
    pub verified_modified: usize,
    pub expected_deleted: usize,
    pub verified_deleted: usize,
    #[serde(default)]
    pub discrepancies: Vec<String>,
}

/// Stage 8 final execution report returned to the MCP client.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExecutionReport {
    pub plan_id: String,
    pub execution_id: String,
    pub completed_stages: Vec<WorkflowStage>,
    pub success: bool,
    pub transaction_committed: bool,
    pub rollback_available: bool,
    pub drawing_token_before: String,
    pub drawing_token_after: String,
    pub created_handles: Vec<String>,
    pub modified_handles: Vec<String>,
    pub deleted_handles: Vec<String>,
    #[serde(default)]
    pub created_layers: Vec<String>,
    #[serde(default)]
    pub modified_layers: Vec<String>,
    #[serde(default)]
    pub removed_layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handle_mappings: Vec<project_schema::HandleLineageMapping>,
    pub verification: VerificationSummary,
    #[serde(default)]
    pub verified_entities: Vec<CadEntity>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<StageTimings>,
    /// Stable write operation idempotency key decoupled from per-attempt IPC request_id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Canonical SHA-256 content hash binding drawing_id, input token, and operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// True when returned from verified reconciliation/replay without duplicating CAD mutations.
    #[serde(default)]
    pub idempotent_replay: bool,
    /// True once committed inside the live AutoCAD session (distinct from disk save).
    #[serde(default)]
    pub committed_in_cad_session: bool,
    /// False until verified written to disk by `save_drawing`; journal alone never proves disk persistence.
    #[serde(default)]
    pub persisted_to_disk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted_path: Option<String>,
}

/// Collect all target handles referenced by Modify/Delete operations.
pub fn collect_referenced_handles(operations: &[CadOperation]) -> Vec<String> {
    let mut set = HashSet::new();
    let mut ordered = Vec::new();
    for op in operations {
        match op {
            CadOperation::CopyEntities { copies } => {
                for c in copies {
                    let key = c.handle.to_uppercase();
                    if set.insert(key) {
                        ordered.push(c.handle.clone());
                    }
                }
            }
            CadOperation::MirrorEntities { mirrors } => {
                for m in mirrors {
                    let key = m.handle.to_uppercase();
                    if set.insert(key) {
                        ordered.push(m.handle.clone());
                    }
                }
            }
            CadOperation::ModifyEntities { modifications } => {
                for m in modifications {
                    let key = m.handle.to_uppercase();
                    if set.insert(key) {
                        ordered.push(m.handle.clone());
                    }
                }
            }
            CadOperation::DeleteEntities { handles } => {
                for h in handles {
                    let key = h.to_uppercase();
                    if set.insert(key) {
                        ordered.push(h.clone());
                    }
                }
            }
            CadOperation::CreateHatches { hatches } => {
                for hatch in hatches {
                    for h in &hatch.outer_boundary_handles {
                        let key = h.to_uppercase();
                        if set.insert(key) {
                            ordered.push(h.clone());
                        }
                    }
                    for loop_h in &hatch.island_boundary_handles {
                        for h in loop_h {
                            let key = h.to_uppercase();
                            if set.insert(key) {
                                ordered.push(h.clone());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    ordered
}

/// Build a Stage 5 preview summary from a list of CAD operations.
pub fn build_preview(operations: &[CadOperation]) -> PlanPreview {
    let mut lines_to_create = 0usize;
    let mut polylines_to_create = 0usize;
    let mut circles_to_create = 0usize;
    let mut arcs_to_create = 0usize;
    let mut splines_to_create = 0usize;
    let mut texts_to_create = 0usize;
    let mut mtexts_to_create = 0usize;
    let mut mleaders_to_create = 0usize;
    let mut hatches_to_create = 0usize;
    let mut dimensions_to_create = 0usize;
    let mut tables_to_create = 0usize;
    let mut blocks_to_insert = 0usize;
    let mut layers_to_manage = 0usize;
    let mut entities_to_copy = 0usize;
    let mut entities_to_mirror = 0usize;
    let mut entities_to_modify = 0usize;
    let mut entities_to_delete = 0usize;
    let mut layer_set = HashSet::new();

    for op in operations {
        match op {
            CadOperation::CreateLines { lines } => {
                lines_to_create += lines.len();
                for l in lines {
                    if let Some(layer) = &l.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreatePolylines { polylines } => {
                polylines_to_create += polylines.len();
                for p in polylines {
                    if let Some(layer) = &p.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateCircles { circles } => {
                circles_to_create += circles.len();
                for c in circles {
                    if let Some(layer) = &c.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateArcs { arcs } => {
                arcs_to_create += arcs.len();
                for a in arcs {
                    if let Some(layer) = &a.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateSplines { splines } => {
                splines_to_create += splines.len();
                for s in splines {
                    if let Some(layer) = &s.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateTexts { texts } => {
                texts_to_create += texts.len();
                for t in texts {
                    if let Some(layer) = &t.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateMTexts { mtexts } => {
                mtexts_to_create += mtexts.len();
                for t in mtexts {
                    if let Some(layer) = &t.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateMLeaders { mleaders } => {
                mleaders_to_create += mleaders.len();
                for ml in mleaders {
                    if let Some(layer) = &ml.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateHatches { hatches } => {
                hatches_to_create += hatches.len();
                for h in hatches {
                    if let Some(layer) = &h.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateDimensions { dimensions } => {
                dimensions_to_create += dimensions.len();
                for d in dimensions {
                    if let Some(layer) = &d.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::CreateTables { tables } => {
                tables_to_create += tables.len();
                for t in tables {
                    if let Some(layer) = &t.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::InsertBlocks { blocks } => {
                blocks_to_insert += blocks.len();
                for b in blocks {
                    if let Some(layer) = &b.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::ManageLayers { layers } => {
                layers_to_manage += layers.len();
                for l in layers {
                    layer_set.insert(l.name.clone());
                    if let Some(tl) = &l.target_layer {
                        layer_set.insert(tl.clone());
                    }
                }
            }
            CadOperation::CopyEntities { copies } => {
                for c in copies {
                    entities_to_copy += (c.copy_count.max(1)) as usize;
                    if let Some(layer) = &c.target_layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::MirrorEntities { mirrors } => {
                entities_to_mirror += mirrors.len();
                for m in mirrors {
                    if m.erase_source {
                        entities_to_delete += 1;
                    }
                    if let Some(layer) = &m.target_layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::ModifyEntities { modifications } => {
                entities_to_modify += modifications.len();
                for m in modifications {
                    if let Some(layer) = &m.layer {
                        layer_set.insert(layer.clone());
                    }
                }
            }
            CadOperation::DeleteEntities { handles } => {
                entities_to_delete += handles.len();
            }
        }
    }

    let mut target_layers: Vec<String> = layer_set.into_iter().collect();
    target_layers.sort();
    let target_handles = collect_referenced_handles(operations);
    let destructive = entities_to_delete > 0;

    let summary = format!(
        "Create {} line(s), {} polyline(s), {} circle(s), {} arc(s), {} spline(s), {} text(s), {} mtext(s), {} mleader(s), {} hatch(es), {} dimension(s), {} table(s), insert {} block(s); manage {} layer(s); modify {} entity(ies); delete {} entity(ies).",
        lines_to_create,
        polylines_to_create,
        circles_to_create,
        arcs_to_create,
        splines_to_create,
        texts_to_create,
        mtexts_to_create,
        mleaders_to_create,
        hatches_to_create,
        dimensions_to_create,
        tables_to_create,
        blocks_to_insert,
        layers_to_manage,
        entities_to_modify,
        entities_to_delete
    );

    PlanPreview {
        lines_to_create,
        polylines_to_create,
        circles_to_create,
        arcs_to_create,
        splines_to_create,
        texts_to_create,
        mtexts_to_create,
        mleaders_to_create,
        hatches_to_create,
        dimensions_to_create,
        tables_to_create,
        blocks_to_insert,
        layers_to_manage,
        entities_to_copy,
        entities_to_mirror,
        entities_to_modify,
        entities_to_delete,
        target_layers,
        target_handles,
        destructive,
        summary,
    }
}

/// Compare actual post-execution AutoCAD entities returned by `inspect_entities`
/// against what the transaction claimed to create, modify, and delete.
pub fn verify_execution_state(
    batch: &ExecuteBatchResult,
    reinspected_present: &[CadEntity],
    reinspected_missing: &[String],
) -> VerificationSummary {
    let present_set: HashSet<String> = reinspected_present
        .iter()
        .map(|e| e.handle.to_uppercase())
        .collect();
    let missing_set: HashSet<String> = reinspected_missing
        .iter()
        .map(|h| h.to_uppercase())
        .collect();

    let mut discrepancies = Vec::new();
    let mut verified_created = 0usize;
    for h in &batch.created_handles {
        if present_set.contains(&h.to_uppercase()) {
            verified_created += 1;
        } else {
            discrepancies.push(format!(
                "Created handle '{h}' was not found during post-execution verification."
            ));
        }
    }

    let mut verified_modified = 0usize;
    for h in &batch.modified_handles {
        if present_set.contains(&h.to_uppercase()) {
            verified_modified += 1;
        } else {
            discrepancies.push(format!(
                "Modified handle '{h}' could not be re-read during post-execution verification."
            ));
        }
    }

    let mut verified_deleted = 0usize;
    for h in &batch.deleted_handles {
        let upper = h.to_uppercase();
        if missing_set.contains(&upper) || !present_set.contains(&upper) {
            verified_deleted += 1;
        } else {
            discrepancies.push(format!(
                "Deleted handle '{h}' still exists in active drawing after commit."
            ));
        }
    }

    VerificationSummary {
        verified: discrepancies.is_empty() && batch.transaction_committed,
        expected_created: batch.created_handles.len(),
        verified_created,
        expected_modified: batch.modified_handles.len(),
        verified_modified,
        expected_deleted: batch.deleted_handles.len(),
        verified_deleted,
        discrepancies,
    }
}

/// Thread-safe in-memory plan & execution registry.
#[derive(Default)]
pub struct PlanStore {
    plans: RwLock<HashMap<String, OperationPlan>>,
    execution_to_plan: RwLock<HashMap<String, String>>,
}

impl PlanStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_plan(
        &self,
        drawing_token: String,
        description: Option<String>,
        operations: Vec<CadOperation>,
        risk: RiskAssessment,
        validation: ValidationReport,
    ) -> OperationPlan {
        let preview = build_preview(&operations);
        let status = if validation.valid {
            PlanStatus::Planned
        } else {
            PlanStatus::Rejected
        };
        let plan = OperationPlan {
            plan_id: Uuid::new_v4().to_string(),
            drawing_token,
            created_at: Utc::now(),
            status,
            completed_stages: vec![
                WorkflowStage::Inspect,
                WorkflowStage::Analyze,
                WorkflowStage::Recognize,
                WorkflowStage::Plan,
                WorkflowStage::Preview,
            ],
            description,
            operations,
            preview,
            risk,
            validation,
            execution_id: None,
        };
        if let Ok(mut guard) = self.plans.write() {
            guard.insert(plan.plan_id.clone(), plan.clone());
        }
        plan
    }

    pub fn get_plan(&self, plan_id: &str) -> Result<OperationPlan, StructuredError> {
        let guard = self
            .plans
            .read()
            .map_err(|_| StructuredError::new(ErrorCode::InternalError, "PlanStore lock poisoned"))?;
        guard.get(plan_id).cloned().ok_or_else(|| {
            StructuredError::new(
                ErrorCode::PlanNotFound,
                format!("Operation plan '{plan_id}' was not found."),
            )
        })
    }

    pub fn mark_executed(
        &self,
        plan_id: &str,
        execution_id: &str,
    ) -> Result<(), StructuredError> {
        let mut guard = self
            .plans
            .write()
            .map_err(|_| StructuredError::new(ErrorCode::InternalError, "PlanStore lock poisoned"))?;
        let plan = guard.get_mut(plan_id).ok_or_else(|| {
            StructuredError::new(
                ErrorCode::PlanNotFound,
                format!("Operation plan '{plan_id}' was not found."),
            )
        })?;
        plan.status = PlanStatus::Executed;
        plan.execution_id = Some(execution_id.to_string());
        plan.completed_stages = vec![
            WorkflowStage::Inspect,
            WorkflowStage::Analyze,
            WorkflowStage::Recognize,
            WorkflowStage::Plan,
            WorkflowStage::Preview,
            WorkflowStage::Execute,
            WorkflowStage::Verify,
            WorkflowStage::Report,
        ];
        if let Ok(mut map) = self.execution_to_plan.write() {
            map.insert(execution_id.to_string(), plan_id.to_string());
        }
        Ok(())
    }

    pub fn mark_rolled_back(&self, execution_id: &str) {
        let plan_id = self
            .execution_to_plan
            .read()
            .ok()
            .and_then(|m| m.get(execution_id).cloned());
        if let Some(pid) = plan_id {
            if let Ok(mut plans) = self.plans.write() {
                if let Some(plan) = plans.get_mut(&pid) {
                    plan.status = PlanStatus::RolledBack;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{LineSpec, Point3D};
    use validation::{assess_operation_risk, validate_operations, ValidationPolicy};

    #[test]
    fn plan_store_lifecycle_and_verification() {
        let store = PlanStore::new();
        let ops = vec![CadOperation::CreateLines {
            lines: vec![LineSpec {
                start: Point3D::ORIGIN,
                end: Point3D::xy(1000.0, 0.0),
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
        }];
        let policy = ValidationPolicy::default();
        let risk = assess_operation_risk(&ops, &policy, None);
        let report = validate_operations(&ops, &policy, None);
        let plan = store.create_plan("sess:dwg:1".into(), Some("Wall test".into()), ops, risk, report);
        assert_eq!(plan.status, PlanStatus::Planned);
        assert_eq!(plan.preview.lines_to_create, 1);
        assert!(!plan.preview.destructive);

        store.mark_executed(&plan.plan_id, "exec-001").unwrap();
        let fetched = store.get_plan(&plan.plan_id).unwrap();
        assert_eq!(fetched.status, PlanStatus::Executed);
        assert_eq!(fetched.completed_stages.len(), 8);

        store.mark_rolled_back("exec-001");
        let rolled = store.get_plan(&plan.plan_id).unwrap();
        assert_eq!(rolled.status, PlanStatus::RolledBack);
    }
}
