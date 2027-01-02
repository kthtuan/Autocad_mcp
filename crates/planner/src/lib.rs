//! 8-stage execution workflow planner, preview generator, plan store, and
//! post-execution verification comparator for `MCP_AutoCAD`.
//!
//! Workflow stages enforced on every mutating request:
//! 1. Inspect -> 2. Analyze -> 3. Recognize -> 4. Plan -> 5. Preview ->
//! 6. Execute -> 7. Verify -> 8. Report

use chrono::{DateTime, Utc};
use project_schema::{
    ArrayPattern, BlockInfo, BoundingBox3D, CadEntity, CadOperation, EntityGeometry, ErrorCode,
    ExecuteBatchResult, Point3D, StageTimings, StructuredError,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::RwLock;
use uuid::Uuid;
use validation::{LiveValidationContext, RiskAssessment, ValidationReport};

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

/// Detailed dry-run impact preview for block definition create/edit operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BlockMutationPreview {
    pub operation: String,
    pub block_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    pub affected_reference_count: u64,
    pub model_space_reference_count: u64,
    pub layout_reference_count: u64,
    pub nested_reference_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub existing_attribute_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resulting_attribute_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_attribute_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_attribute_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_layer_skipped_handles: Vec<String>,
    pub preserves_existing_attribute_values: bool,
    pub requires_high_risk_confirmation: bool,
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
    pub blocks_to_create: usize,
    #[serde(default)]
    pub blocks_to_edit: usize,
    #[serde(default)]
    pub layers_to_manage: usize,
    #[serde(default)]
    pub entities_to_copy: usize,
    #[serde(default)]
    pub entities_to_mirror: usize,
    #[serde(default)]
    pub entities_to_array: usize,
    pub entities_to_modify: usize,
    pub entities_to_delete: usize,
    pub target_layers: Vec<String>,
    pub target_handles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_impacts: Vec<BlockMutationPreview>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
    pub created_blocks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified_blocks: Vec<String>,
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
            CadOperation::ArrayEntities { array } => {
                for h in &array.handles {
                    let key = h.to_uppercase();
                    if set.insert(key) {
                        ordered.push(h.clone());
                    }
                }
            }
            CadOperation::CreateBlockDefinition { block } => {
                for h in &block.source_handles {
                    let key = h.to_uppercase();
                    if set.insert(key) {
                        ordered.push(h.clone());
                    }
                }
            }
            CadOperation::EditBlockDefinition { block } => {
                if let Some(handles) = &block.replacement_handles {
                    for h in handles {
                        let key = h.to_uppercase();
                        if set.insert(key) {
                            ordered.push(h.clone());
                        }
                    }
                }
            }
            CadOperation::ImportBlockFromDwg { .. } => {}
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
    build_preview_with_context(operations, None)
}

/// Build a Stage 5 preview summary enriched with live block impact and attribute tag diff metadata.
pub fn build_preview_with_context(
    operations: &[CadOperation],
    ctx: Option<&LiveValidationContext>,
) -> PlanPreview {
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
    let mut blocks_to_create = 0usize;
    let mut blocks_to_edit = 0usize;
    let mut layers_to_manage = 0usize;
    let mut entities_to_copy = 0usize;
    let mut entities_to_mirror = 0usize;
    let mut entities_to_array = 0usize;
    let mut entities_to_modify = 0usize;
    let mut entities_to_delete = 0usize;
    let mut layer_set = HashSet::new();
    let mut block_impacts = Vec::new();
    let mut preview_warnings = Vec::new();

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
            CadOperation::CreateBlockDefinition { block } => {
                blocks_to_create += 1;
                if block.replace_source_with_reference {
                    blocks_to_insert += 1;
                    entities_to_delete += block.source_handles.len();
                }
                if let Some(rl) = &block.reference_layer {
                    layer_set.insert(rl.clone());
                }
                let resulting_tags: Vec<String> = block
                    .attribute_definitions
                    .iter()
                    .map(|a| a.tag.trim().to_string())
                    .collect();
                block_impacts.push(BlockMutationPreview {
                    operation: "create_block_definition".into(),
                    block_name: block.name.trim().to_string(),
                    new_name: None,
                    affected_reference_count: if block.replace_source_with_reference { 1 } else { 0 },
                    model_space_reference_count: if block.replace_source_with_reference { 1 } else { 0 },
                    layout_reference_count: 0,
                    nested_reference_count: 0,
                    existing_attribute_tags: Vec::new(),
                    resulting_attribute_tags: resulting_tags.clone(),
                    added_attribute_tags: resulting_tags,
                    removed_attribute_tags: Vec::new(),
                    locked_layer_skipped_handles: Vec::new(),
                    preserves_existing_attribute_values: true,
                    requires_high_risk_confirmation: false,
                });
            }
            CadOperation::ImportBlockFromDwg { import } => {
                let pfx = import.prefix.as_deref().unwrap_or("").trim();
                for raw in &import.block_names {
                    let src = raw.trim();
                    let tgt = import
                        .rename_map
                        .get(src)
                        .map(|s| s.trim().to_string())
                        .unwrap_or_else(|| format!("{pfx}{src}"));
                    let exists = ctx
                        .map(|c| c.blocks.contains_key(&tgt.to_lowercase()))
                        .unwrap_or(false);
                    if exists && import.skip_existing {
                        continue;
                    }
                    blocks_to_create += 1;
                    block_impacts.push(BlockMutationPreview {
                        operation: "import_block_from_dwg".into(),
                        block_name: tgt,
                        new_name: None,
                        affected_reference_count: 0,
                        model_space_reference_count: 0,
                        layout_reference_count: 0,
                        nested_reference_count: 0,
                        existing_attribute_tags: Vec::new(),
                        resulting_attribute_tags: Vec::new(),
                        added_attribute_tags: Vec::new(),
                        removed_attribute_tags: Vec::new(),
                        locked_layer_skipped_handles: Vec::new(),
                        preserves_existing_attribute_values: true,
                        requires_high_risk_confirmation: false,
                    });
                }
            }
            CadOperation::EditBlockDefinition { block } => {
                blocks_to_edit += 1;
                let existing_b = ctx.and_then(|c| c.blocks.get(&block.name.trim().to_lowercase()));
                let existing_tags: Vec<String> = existing_b
                    .map(|b| b.attribute_tags.clone())
                    .unwrap_or_default();
                let (resulting_tags, added_tags, removed_tags) =
                    if let Some(new_defs) = &block.attribute_definitions {
                        let res_tags: Vec<String> = new_defs
                            .iter()
                            .map(|a| a.tag.trim().to_string())
                            .collect();
                        let old_set: HashSet<String> =
                            existing_tags.iter().map(|t| t.to_uppercase()).collect();
                        let new_set: HashSet<String> =
                            res_tags.iter().map(|t| t.to_uppercase()).collect();
                        let added: Vec<String> = res_tags
                            .iter()
                            .filter(|t| !old_set.contains(&t.to_uppercase()))
                            .cloned()
                            .collect();
                        let removed: Vec<String> = existing_tags
                            .iter()
                            .filter(|t| !new_set.contains(&t.to_uppercase()))
                            .cloned()
                            .collect();
                        (res_tags, added, removed)
                    } else {
                        (existing_tags.clone(), Vec::new(), Vec::new())
                    };
                let affected = existing_b
                    .map(|b| b.total_affected_reference_count)
                    .unwrap_or(0);
                let ms_refs = existing_b
                    .map(|b| b.model_space_reference_count)
                    .unwrap_or(0);
                let layout_refs = existing_b
                    .map(|b| b.layout_reference_count)
                    .unwrap_or(0);
                let nested_refs = existing_b
                    .map(|b| b.nested_reference_count)
                    .unwrap_or(0);
                let locked_skipped_handles = if !added_tags.is_empty() {
                    existing_b
                        .map(|b| b.locked_layer_reference_handles.clone())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if !locked_skipped_handles.is_empty() {
                    preview_warnings.push(format!(
                        "Skipping attribute sync for newly added tag(s) [{}] on {} BlockReference(s) residing on locked layer(s): [{}]. Unlock those layer(s) to sync new attributes.",
                        added_tags.join(", "),
                        locked_skipped_handles.len(),
                        locked_skipped_handles.join(", ")
                    ));
                }
                block_impacts.push(BlockMutationPreview {
                    operation: "edit_block_definition".into(),
                    block_name: block.name.trim().to_string(),
                    new_name: block.new_name.as_ref().map(|s| s.trim().to_string()),
                    affected_reference_count: affected,
                    model_space_reference_count: ms_refs,
                    layout_reference_count: layout_refs,
                    nested_reference_count: nested_refs,
                    existing_attribute_tags: existing_tags,
                    resulting_attribute_tags: resulting_tags,
                    added_attribute_tags: added_tags,
                    removed_attribute_tags: removed_tags,
                    locked_layer_skipped_handles: locked_skipped_handles,
                    preserves_existing_attribute_values: true,
                    requires_high_risk_confirmation: affected > 50,
                });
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
            CadOperation::ArrayEntities { array } => {
                entities_to_array += array.total_copy_count().unwrap_or(0);
                if let Some(layer) = &array.target_layer {
                    layer_set.insert(layer.clone());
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
        "Create {} line(s), {} polyline(s), {} circle(s), {} arc(s), {} spline(s), {} text(s), {} mtext(s), {} mleader(s), {} hatch(es), {} dimension(s), {} table(s), insert {} block(s); create {} / edit {} block def(s); manage {} layer(s); copy {} / mirror {} / array {} entity(ies); modify {} entity(ies); delete {} entity(ies).",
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
        blocks_to_create,
        blocks_to_edit,
        layers_to_manage,
        entities_to_copy,
        entities_to_mirror,
        entities_to_array,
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
        blocks_to_create,
        blocks_to_edit,
        layers_to_manage,
        entities_to_copy,
        entities_to_mirror,
        entities_to_array,
        entities_to_modify,
        entities_to_delete,
        target_layers,
        target_handles,
        block_impacts,
        warnings: preview_warnings,
        destructive,
        summary,
    }
}

fn mirror_point_2d_exact(p: Point3D, a: Point3D, b: Point3D) -> Point3D {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-18 {
        return p;
    }
    let inv = 1.0 / len2.sqrt();
    let ux = dx * inv;
    let uy = dy * inv;
    let vx = p.x - a.x;
    let vy = p.y - a.y;
    let proj = vx * ux + vy * uy;
    let fx = a.x + proj * ux;
    let fy = a.y + proj * uy;
    Point3D::new(2.0 * fx - p.x, 2.0 * fy - p.y, p.z)
}

pub fn check_geometry_bounds_consistency(ent: &CadEntity) -> Option<String> {
    let reported = ent.bounds?;
    // Only enforce 2D XY consistency on planar XY entities where `compute_bounds` is exact.
    let is_planar_exact = match &ent.geometry {
        EntityGeometry::Line { .. } => true,
        EntityGeometry::Polyline { normal, .. }
        | EntityGeometry::Circle { normal, .. }
        | EntityGeometry::Arc { normal, .. } => matches!(
            geometry_core::classify_ocs_normal(*normal),
            geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
        ),
        _ => false,
    };
    if !is_planar_exact {
        return None;
    }
    let geom_bb = geometry_core::compute_bounds(&ent.geometry)?;
    let dx_span = (reported.max.x - reported.min.x).abs();
    let dy_span = (reported.max.y - reported.min.y).abs();
    let diag = (dx_span * dx_span + dy_span * dy_span).sqrt();
    let tol = 2.0_f64.max(0.01 * diag);
    let max_diff = (reported.min.x - geom_bb.min.x)
        .abs()
        .max((reported.max.x - geom_bb.max.x).abs())
        .max((reported.min.y - geom_bb.min.y).abs())
        .max((reported.max.y - geom_bb.max.y).abs());
    if max_diff > tol {
        Some(format!(
            "Geometry/bounds position mismatch on handle '{}': reported XY [{:.2}..{:.2}, {:.2}..{:.2}] != geometry XY [{:.2}..{:.2}, {:.2}..{:.2}] (max_diff={:.2} > tol={:.2}).",
            ent.handle,
            reported.min.x,
            reported.max.x,
            reported.min.y,
            reported.max.y,
            geom_bb.min.x,
            geom_bb.max.x,
            geom_bb.min.y,
            geom_bb.max.y,
            max_diff,
            tol
        ))
    } else {
        None
    }
}

/// Verify post-execution geometric positions of mirrored entities against their pre-execution
/// source entities (checks exact WCS mirrored vertices/bulges/centers, canonical +Z normal
/// preservation on planar sources, and mirrored bounding envelope for arbitrary entity types).
pub fn verify_mirrored_entity_positions(
    operations: &[CadOperation],
    batch: &ExecuteBatchResult,
    pre_entities: &HashMap<String, CadEntity>,
    reinspected_present: &[CadEntity],
) -> Vec<String> {
    let mut discrepancies = Vec::new();
    let present_by_handle: HashMap<String, &CadEntity> = reinspected_present
        .iter()
        .map(|e| (e.handle.to_uppercase(), e))
        .collect();

    let mut mapping_cursor = 0usize;
    for op in operations {
        let CadOperation::MirrorEntities { mirrors } = op else {
            continue;
        };
        for spec in mirrors {
            let src_upper = spec.handle.trim().to_uppercase();
            let Some(src_ent) = pre_entities.get(&src_upper) else {
                continue;
            };
            // Match handle lineage mapping in order for this mirror_entities item
            let mapped = batch.handle_mappings[mapping_cursor..]
                .iter()
                .enumerate()
                .find(|(_, m)| {
                    m.operation == "mirror_entities"
                        && m.source_handle.trim().eq_ignore_ascii_case(&spec.handle)
                });
            let Some((rel_idx, lineage)) = mapped else {
                continue;
            };
            mapping_cursor += rel_idx + 1;
            let Some(new_handle) = lineage.new_handles.first() else {
                continue;
            };
            let Some(res_ent) = present_by_handle.get(&new_handle.trim().to_uppercase()) else {
                continue;
            };

            let a = spec.axis_point1;
            let b = spec.axis_point2;
            match (&src_ent.geometry, &res_ent.geometry) {
                (
                    EntityGeometry::Polyline {
                        vertices: sv,
                        normal: sn,
                        ..
                    },
                    EntityGeometry::Polyline {
                        vertices: rv,
                        normal: rn,
                        ..
                    },
                ) if matches!(
                    geometry_core::classify_ocs_normal(*sn),
                    geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
                ) =>
                {
                    if geometry_core::classify_ocs_normal(*rn) != geometry_core::OcsNormalKind::PlusZ {
                        discrepancies.push(format!(
                            "Mirrored polyline '{}' (from '{}') did not preserve +Z normal (got {:?}).",
                            res_ent.handle, src_ent.handle, rn
                        ));
                    }
                    if sv.len() != rv.len() {
                        discrepancies.push(format!(
                            "Mirrored polyline '{}' vertex count {} != source '{}' count {}.",
                            res_ent.handle,
                            rv.len(),
                            src_ent.handle,
                            sv.len()
                        ));
                    } else {
                        for (i, (s, r)) in sv.iter().zip(rv.iter()).enumerate() {
                            let exp = mirror_point_2d_exact(Point3D::xy(s.x, s.y), a, b);
                            let dist = ((r.x - exp.x).hypot(r.y - exp.y)).abs();
                            if dist > 1.0 {
                                discrepancies.push(format!(
                                    "Mirrored polyline '{}' vertex[{i}] at ({:.2}, {:.2}) != expected mirrored WCS ({:.2}, {:.2}) (err={:.2}).",
                                    res_ent.handle, r.x, r.y, exp.x, exp.y, dist
                                ));
                                break;
                            }
                            let exp_bulge = -s.bulge;
                            if (r.bulge - exp_bulge).abs() > 1e-3 {
                                discrepancies.push(format!(
                                    "Mirrored polyline '{}' vertex[{i}] bulge {:.4} != expected {:.4}.",
                                    res_ent.handle, r.bulge, exp_bulge
                                ));
                                break;
                            }
                        }
                    }
                }
                (
                    EntityGeometry::Line { start: ss, end: se },
                    EntityGeometry::Line { start: rs, end: re },
                ) => {
                    let es = mirror_point_2d_exact(*ss, a, b);
                    let ee = mirror_point_2d_exact(*se, a, b);
                    let direct_ok =
                        (rs.x - es.x).hypot(rs.y - es.y) <= 1.0 && (re.x - ee.x).hypot(re.y - ee.y) <= 1.0;
                    let swapped_ok =
                        (rs.x - ee.x).hypot(rs.y - ee.y) <= 1.0 && (re.x - es.x).hypot(re.y - es.y) <= 1.0;
                    if !direct_ok && !swapped_ok {
                        discrepancies.push(format!(
                            "Mirrored line '{}' ({:.2},{:.2})->({:.2},{:.2}) != expected ({:.2},{:.2})->({:.2},{:.2}).",
                            res_ent.handle, rs.x, rs.y, re.x, re.y, es.x, es.y, ee.x, ee.y
                        ));
                    }
                }
                (
                    EntityGeometry::Circle {
                        center: sc,
                        radius: sr,
                        normal: sn,
                    },
                    EntityGeometry::Circle {
                        center: rc,
                        radius: rr,
                        normal: rn,
                    },
                ) if matches!(
                    geometry_core::classify_ocs_normal(*sn),
                    geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
                ) =>
                {
                    if geometry_core::classify_ocs_normal(*rn) != geometry_core::OcsNormalKind::PlusZ {
                        discrepancies.push(format!(
                            "Mirrored circle '{}' (from '{}') did not preserve +Z normal (got {:?}).",
                            res_ent.handle, src_ent.handle, rn
                        ));
                    }
                    let ec = mirror_point_2d_exact(*sc, a, b);
                    let d = (rc.x - ec.x).hypot(rc.y - ec.y);
                    if d > 1.0 || (rr - sr).abs() > 1.0 {
                        discrepancies.push(format!(
                            "Mirrored circle '{}' center=({:.2},{:.2}) r={:.2} != expected center=({:.2},{:.2}) r={:.2}.",
                            res_ent.handle, rc.x, rc.y, rr, ec.x, ec.y, sr
                        ));
                    }
                }
                (
                    EntityGeometry::Arc {
                        center: sc,
                        radius: sr,
                        start_angle_rad: s_sa,
                        end_angle_rad: s_ea,
                        normal: sn,
                    },
                    EntityGeometry::Arc {
                        center: rc,
                        radius: rr,
                        start_angle_rad: r_sa,
                        end_angle_rad: r_ea,
                        normal: rn,
                    },
                ) if matches!(
                    geometry_core::classify_ocs_normal(*sn),
                    geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
                ) =>
                {
                    if geometry_core::classify_ocs_normal(*rn) != geometry_core::OcsNormalKind::PlusZ {
                        discrepancies.push(format!(
                            "Mirrored arc '{}' (from '{}') did not preserve +Z normal (got {:?}).",
                            res_ent.handle, src_ent.handle, rn
                        ));
                    }
                    let ec = mirror_point_2d_exact(*sc, a, b);
                    let d = (rc.x - ec.x).hypot(rc.y - ec.y);
                    if d > 1.0 || (rr - sr).abs() > 1.0 {
                        discrepancies.push(format!(
                            "Mirrored arc '{}' center=({:.2},{:.2}) r={:.2} != expected center=({:.2},{:.2}) r={:.2}.",
                            res_ent.handle, rc.x, rc.y, rr, ec.x, ec.y, sr
                        ));
                    } else {
                        let tau = std::f64::consts::TAU;
                        let s_sign_x = if geometry_core::classify_ocs_normal(*sn)
                            == geometry_core::OcsNormalKind::MinusZ
                        {
                            -1.0
                        } else {
                            1.0
                        };
                        let eval_arc = |c: Point3D, r: f64, ang: f64, sx: f64| {
                            Point3D::new(c.x + r * sx * ang.cos(), c.y + r * ang.sin(), c.z)
                        };
                        let s_sweep = {
                            let raw = (*s_ea - *s_sa).rem_euclid(tau);
                            if raw <= 1e-9 { tau } else { raw }
                        };
                        let r_sweep = {
                            let raw = (*r_ea - *r_sa).rem_euclid(tau);
                            if raw <= 1e-9 { tau } else { raw }
                        };
                        let exp_start = mirror_point_2d_exact(eval_arc(*sc, *sr, *s_sa, s_sign_x), a, b);
                        let exp_end = mirror_point_2d_exact(eval_arc(*sc, *sr, *s_ea, s_sign_x), a, b);
                        let exp_mid = mirror_point_2d_exact(
                            eval_arc(*sc, *sr, *s_sa + 0.5 * s_sweep, s_sign_x),
                            a,
                            b,
                        );
                        let act_start = eval_arc(*rc, *rr, *r_sa, 1.0);
                        let act_end = eval_arc(*rc, *rr, *r_ea, 1.0);
                        let act_mid = eval_arc(*rc, *rr, *r_sa + 0.5 * r_sweep, 1.0);
                        let mid_err = (act_mid.x - exp_mid.x).hypot(act_mid.y - exp_mid.y);
                        let end_err_swapped = (act_start.x - exp_end.x)
                            .hypot(act_start.y - exp_end.y)
                            .max((act_end.x - exp_start.x).hypot(act_end.y - exp_start.y));
                        let end_err_direct = (act_start.x - exp_start.x)
                            .hypot(act_start.y - exp_start.y)
                            .max((act_end.x - exp_end.x).hypot(act_end.y - exp_end.y));
                        if mid_err > 1.0 || end_err_swapped.min(end_err_direct) > 1.0 {
                            discrepancies.push(format!(
                                "Mirrored arc '{}' sweep/endpoints did not match mirrored source arc (mid_err={:.2}, end_err={:.2}).",
                                res_ent.handle,
                                mid_err,
                                end_err_swapped.min(end_err_direct)
                            ));
                        }
                    }
                }
                _ => {
                    if let (Some(sb), Some(rb)) = (src_ent.bounds, res_ent.bounds) {
                        let corners = [
                            mirror_point_2d_exact(Point3D::xy(sb.min.x, sb.min.y), a, b),
                            mirror_point_2d_exact(Point3D::xy(sb.max.x, sb.min.y), a, b),
                            mirror_point_2d_exact(Point3D::xy(sb.max.x, sb.max.y), a, b),
                            mirror_point_2d_exact(Point3D::xy(sb.min.x, sb.max.y), a, b),
                        ];
                        if let Some(exp_bb) = BoundingBox3D::from_points(&corners) {
                            let rcx = 0.5 * (rb.min.x + rb.max.x);
                            let rcy = 0.5 * (rb.min.y + rb.max.y);
                            let diag = (sb.max.x - sb.min.x).hypot(sb.max.y - sb.min.y);
                            let pad = 5.0_f64.max(0.15 * diag);
                            if rcx < exp_bb.min.x - pad
                                || rcx > exp_bb.max.x + pad
                                || rcy < exp_bb.min.y - pad
                                || rcy > exp_bb.max.y + pad
                            {
                                discrepancies.push(format!(
                                    "Mirrored entity '{}' centroid ({:.2}, {:.2}) fell outside expected mirrored source bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                    res_ent.handle, rcx, rcy, exp_bb.min.x, exp_bb.max.x, exp_bb.min.y, exp_bb.max.y
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    discrepancies
}

fn rotate_point_2d_exact(p: Point3D, center: Point3D, angle_rad: f64) -> Point3D {
    let dx = p.x - center.x;
    let dy = p.y - center.y;
    let (sin_a, cos_a) = angle_rad.sin_cos();
    Point3D::new(
        center.x + dx * cos_a - dy * sin_a,
        center.y + dx * sin_a + dy * cos_a,
        p.z,
    )
}

fn angle_diff_mod_tau(a: f64, b: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let d = (a - b).rem_euclid(tau);
    d.min(tau - d)
}

/// Deterministic WCS reference point used for polar array with `rotate_items = false`
/// (kept 100% consistent between Rust planner/mock_bridge and C# AutoCAD Bridge).
pub fn array_reference_point_2d(ent: &CadEntity) -> Option<Point3D> {
    match &ent.geometry {
        EntityGeometry::Line { start, end } => Some(Point3D::new(
            0.5 * (start.x + end.x),
            0.5 * (start.y + end.y),
            0.5 * (start.z + end.z),
        )),
        EntityGeometry::Circle { center, .. } | EntityGeometry::Arc { center, .. } => Some(*center),
        EntityGeometry::BlockReference { insertion, .. } => Some(*insertion),
        EntityGeometry::Text { position, .. } => Some(*position),
        EntityGeometry::Ellipse { center, .. } => Some(*center),
        EntityGeometry::Polyline { vertices, .. } if !vertices.is_empty() => {
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for v in vertices {
                min_x = min_x.min(v.x);
                max_x = max_x.max(v.x);
                min_y = min_y.min(v.y);
                max_y = max_y.max(v.y);
            }
            Some(Point3D::xy(0.5 * (min_x + max_x), 0.5 * (min_y + max_y)))
        }
        _ => ent.bounds.map(|b| {
            Point3D::new(
                0.5 * (b.min.x + b.max.x),
                0.5 * (b.min.y + b.max.y),
                0.5 * (b.min.z + b.max.z),
            )
        }),
    }
}

/// Deterministic shared WCS reference point for an entire `array_entities` selection group
/// when `rotate_items = false` and no explicit `base_point` is supplied.
/// - Single entity: uses `array_reference_point_2d`.
/// - Multiple entities: uses the center of the combined WCS XY bounding box across all entities
///   so relative offsets within a group (e.g. table + chairs) stay rigidly invariant.
pub fn array_group_reference_point_2d(entities: &[&CadEntity]) -> Option<Point3D> {
    if entities.is_empty() {
        return None;
    }
    if entities.len() == 1 {
        return array_reference_point_2d(entities[0]);
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for ent in entities {
        if let Some(bb) = ent.bounds.or_else(|| geometry_core::compute_bounds(&ent.geometry)) {
            min_x = min_x.min(bb.min.x);
            max_x = max_x.max(bb.max.x);
            min_y = min_y.min(bb.min.y);
            max_y = max_y.max(bb.max.y);
        } else if let Some(pt) = array_reference_point_2d(ent) {
            min_x = min_x.min(pt.x);
            max_x = max_x.max(pt.x);
            min_y = min_y.min(pt.y);
            max_y = max_y.max(pt.y);
        }
    }
    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        Some(Point3D::xy(0.5 * (min_x + max_x), 0.5 * (min_y + max_y)))
    } else {
        None
    }
}

/// Verify post-execution WCS positions, orientations, properties, attributes, Vietnamese text,
/// and reminted KTS_DATA_IDs of all entities created by `array_entities` against pre-computed expectations.
pub fn verify_arrayed_entity_positions(
    operations: &[CadOperation],
    batch: &ExecuteBatchResult,
    pre_entities: &HashMap<String, CadEntity>,
    reinspected_present: &[CadEntity],
) -> Vec<String> {
    let mut discrepancies = Vec::new();
    let present_by_handle: HashMap<String, &CadEntity> = reinspected_present
        .iter()
        .map(|e| (e.handle.to_uppercase(), e))
        .collect();

    #[derive(Clone, Copy)]
    enum StepTransform {
        Translate(f64, f64),
        RotateAround { center: Point3D, angle_rad: f64 },
    }

    let mut mapping_cursor = 0usize;
    for op in operations {
        let CadOperation::ArrayEntities { array } = op else {
            continue;
        };
        let Some(expected_per_handle) = array.pattern.per_handle_copy_count() else {
            continue;
        };

        // Compute the shared group transform schedule ONCE across all handles in `array.handles`
        // so polar `rotate_items = false` rigidly translates the entire group by the same delta!
        let all_src_ents: Vec<&CadEntity> = array
            .handles
            .iter()
            .filter_map(|h| pre_entities.get(&h.trim().to_uppercase()))
            .collect();
        let step_transforms: Vec<StepTransform> = match &array.pattern {
            ArrayPattern::Rectangular { .. } => array
                .pattern
                .rectangular_displacements()
                .unwrap_or_default()
                .into_iter()
                .map(|(dx, dy)| StepTransform::Translate(dx, dy))
                .collect(),
            ArrayPattern::Polar {
                center,
                rotate_items,
                base_point,
                ..
            } => {
                let angles = array.pattern.polar_step_angles_deg().unwrap_or_default();
                if *rotate_items {
                    angles
                        .into_iter()
                        .map(|deg| StepTransform::RotateAround {
                            center: *center,
                            angle_rad: deg.to_radians(),
                        })
                        .collect()
                } else {
                    let group_ref = base_point
                        .or_else(|| array_group_reference_point_2d(&all_src_ents))
                        .unwrap_or(*center);
                    angles
                        .into_iter()
                        .map(|deg| {
                            let rot = rotate_point_2d_exact(group_ref, *center, deg.to_radians());
                            StepTransform::Translate(rot.x - group_ref.x, rot.y - group_ref.y)
                        })
                        .collect()
                }
            }
        };

        for src_handle in &array.handles {
            let src_upper = src_handle.trim().to_uppercase();
            let Some(src_ent) = pre_entities.get(&src_upper) else {
                discrepancies.push(format!(
                    "Array source handle '{}' missing from pre-execution snapshot.",
                    src_handle
                ));
                continue;
            };
            let mapped = batch.handle_mappings[mapping_cursor..]
                .iter()
                .enumerate()
                .find(|(_, m)| {
                    m.operation == "array_entities"
                        && m.source_handle.trim().eq_ignore_ascii_case(src_handle)
                });
            let Some((rel_idx, lineage)) = mapped else {
                discrepancies.push(format!(
                    "Missing handle_mappings entry for arrayed source handle '{}'.",
                    src_handle
                ));
                continue;
            };
            mapping_cursor += rel_idx + 1;

            if lineage.new_handles.len() != expected_per_handle {
                discrepancies.push(format!(
                    "Array source '{}' produced {} copies != expected {}.",
                    src_handle,
                    lineage.new_handles.len(),
                    expected_per_handle
                ));
                continue;
            }

            let expected_layer = array
                .target_layer
                .as_deref()
                .unwrap_or(src_ent.layer.as_str());
            let mut seen_kts_ids: HashSet<String> = HashSet::new();
            if let Some(src_kts) = &src_ent.kts_object_id {
                seen_kts_ids.insert(src_kts.to_lowercase());
            }

            for (step_idx, (new_h, step_tf)) in lineage
                .new_handles
                .iter()
                .zip(step_transforms.iter())
                .enumerate()
            {
                let Some(res_ent) = present_by_handle.get(&new_h.trim().to_uppercase()) else {
                    discrepancies.push(format!(
                        "Array copy '{}' (source '{}', step {}) not found in post-execution inspect.",
                        new_h, src_handle, step_idx
                    ));
                    continue;
                };

                if !res_ent.layer.eq_ignore_ascii_case(expected_layer) {
                    discrepancies.push(format!(
                        "Array copy '{}' layer '{}' != expected '{}'.",
                        res_ent.handle, res_ent.layer, expected_layer
                    ));
                }
                if let Some(src_aci) = src_ent.color_index {
                    if res_ent.color_index != Some(src_aci) {
                        discrepancies.push(format!(
                            "Array copy '{}' color_index {:?} != source color_index {}.",
                            res_ent.handle, res_ent.color_index, src_aci
                        ));
                    }
                }
                if src_ent.kts_object_id.is_some() {
                    match &res_ent.kts_object_id {
                        None => discrepancies.push(format!(
                            "Array copy '{}' missing reminted KTS_DATA_ID (source '{}' had one).",
                            res_ent.handle, src_handle
                        )),
                        Some(copy_kts) => {
                            if !seen_kts_ids.insert(copy_kts.to_lowercase()) {
                                discrepancies.push(format!(
                                    "Array copy '{}' has duplicate KTS_DATA_ID '{}'.",
                                    res_ent.handle, copy_kts
                                ));
                            }
                        }
                    }
                }

                let apply_pt = |p: Point3D| match *step_tf {
                    StepTransform::Translate(dx, dy) => Point3D::new(p.x + dx, p.y + dy, p.z),
                    StepTransform::RotateAround { center, angle_rad } => {
                        rotate_point_2d_exact(p, center, angle_rad)
                    }
                };
                let delta_rot = match *step_tf {
                    StepTransform::Translate(_, _) => 0.0,
                    StepTransform::RotateAround { angle_rad, .. } => angle_rad,
                };

                match (&src_ent.geometry, &res_ent.geometry) {
                    (
                        EntityGeometry::Polyline {
                            vertices: sv,
                            normal: sn,
                            ..
                        },
                        EntityGeometry::Polyline {
                            vertices: rv,
                            normal: _rn,
                            ..
                        },
                    ) if matches!(
                        geometry_core::classify_ocs_normal(*sn),
                        geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
                    ) =>
                    {
                        if sv.len() != rv.len() {
                            discrepancies.push(format!(
                                "Arrayed polyline '{}' vertex count {} != source '{}' count {}.",
                                res_ent.handle,
                                rv.len(),
                                src_ent.handle,
                                sv.len()
                            ));
                        } else {
                            for (vi, (s, r)) in sv.iter().zip(rv.iter()).enumerate() {
                                let exp = apply_pt(Point3D::xy(s.x, s.y));
                                let dist = (r.x - exp.x).hypot(r.y - exp.y);
                                if dist > 1.0 {
                                    discrepancies.push(format!(
                                        "Arrayed polyline '{}' (step {}) vertex[{vi}] at ({:.2}, {:.2}) != expected WCS ({:.2}, {:.2}) (err={:.2}).",
                                        res_ent.handle, step_idx, r.x, r.y, exp.x, exp.y, dist
                                    ));
                                    break;
                                }
                                if (r.bulge - s.bulge).abs() > 1e-3 {
                                    discrepancies.push(format!(
                                        "Arrayed polyline '{}' (step {}) vertex[{vi}] bulge {:.4} != expected {:.4}.",
                                        res_ent.handle, step_idx, r.bulge, s.bulge
                                    ));
                                    break;
                                }
                            }
                        }
                    }
                    (
                        EntityGeometry::Line { start: ss, end: se },
                        EntityGeometry::Line { start: rs, end: re },
                    ) => {
                        let es = apply_pt(*ss);
                        let ee = apply_pt(*se);
                        let err = (rs.x - es.x)
                            .hypot(rs.y - es.y)
                            .max((re.x - ee.x).hypot(re.y - ee.y));
                        if err > 1.0 {
                            discrepancies.push(format!(
                                "Arrayed line '{}' (step {}) ({:.2},{:.2})->({:.2},{:.2}) != expected ({:.2},{:.2})->({:.2},{:.2}).",
                                res_ent.handle, step_idx, rs.x, rs.y, re.x, re.y, es.x, es.y, ee.x, ee.y
                            ));
                        }
                    }
                    (
                        EntityGeometry::Circle {
                            center: sc,
                            radius: sr,
                            ..
                        },
                        EntityGeometry::Circle {
                            center: rc,
                            radius: rr,
                            ..
                        },
                    ) => {
                        let ec = apply_pt(*sc);
                        let d = (rc.x - ec.x).hypot(rc.y - ec.y);
                        if d > 1.0 || (rr - sr).abs() > 1.0 {
                            discrepancies.push(format!(
                                "Arrayed circle '{}' (step {}) center=({:.2},{:.2}) r={:.2} != expected ({:.2},{:.2}) r={:.2}.",
                                res_ent.handle, step_idx, rc.x, rc.y, rr, ec.x, ec.y, sr
                            ));
                        }
                    }
                    (
                        EntityGeometry::Arc {
                            center: sc,
                            radius: sr,
                            start_angle_rad: s_sa,
                            end_angle_rad: s_ea,
                            normal: sn,
                        },
                        EntityGeometry::Arc {
                            center: rc,
                            radius: rr,
                            start_angle_rad: r_sa,
                            end_angle_rad: r_ea,
                            normal: rn,
                        },
                    ) if matches!(
                        geometry_core::classify_ocs_normal(*sn),
                        geometry_core::OcsNormalKind::PlusZ | geometry_core::OcsNormalKind::MinusZ
                    ) =>
                    {
                        let ec = apply_pt(*sc);
                        let d = (rc.x - ec.x).hypot(rc.y - ec.y);
                        if d > 1.0 || (rr - sr).abs() > 1.0 {
                            discrepancies.push(format!(
                                "Arrayed arc '{}' (step {}) center=({:.2},{:.2}) r={:.2} != expected ({:.2},{:.2}) r={:.2}.",
                                res_ent.handle, step_idx, rc.x, rc.y, rr, ec.x, ec.y, sr
                            ));
                        } else {
                            let tau = std::f64::consts::TAU;
                            let s_sx = if geometry_core::classify_ocs_normal(*sn)
                                == geometry_core::OcsNormalKind::MinusZ
                            {
                                -1.0
                            } else {
                                1.0
                            };
                            let r_sx = if geometry_core::classify_ocs_normal(*rn)
                                == geometry_core::OcsNormalKind::MinusZ
                            {
                                -1.0
                            } else {
                                1.0
                            };
                            let eval = |c: Point3D, r: f64, ang: f64, sx: f64| {
                                Point3D::new(c.x + r * sx * ang.cos(), c.y + r * ang.sin(), c.z)
                            };
                            let s_sw = {
                                let raw = (*s_ea - *s_sa).rem_euclid(tau);
                                if raw <= 1e-9 { tau } else { raw }
                            };
                            let r_sw = {
                                let raw = (*r_ea - *r_sa).rem_euclid(tau);
                                if raw <= 1e-9 { tau } else { raw }
                            };
                            let exp_start = apply_pt(eval(*sc, *sr, *s_sa, s_sx));
                            let exp_mid = apply_pt(eval(*sc, *sr, *s_sa + 0.5 * s_sw, s_sx));
                            let exp_end = apply_pt(eval(*sc, *sr, *s_ea, s_sx));
                            let act_start = eval(*rc, *rr, *r_sa, r_sx);
                            let act_mid = eval(*rc, *rr, *r_sa + 0.5 * r_sw, r_sx);
                            let act_end = eval(*rc, *rr, *r_ea, r_sx);
                            let max_err = (act_start.x - exp_start.x)
                                .hypot(act_start.y - exp_start.y)
                                .max((act_mid.x - exp_mid.x).hypot(act_mid.y - exp_mid.y))
                                .max((act_end.x - exp_end.x).hypot(act_end.y - exp_end.y));
                            if max_err > 1.0 {
                                discrepancies.push(format!(
                                    "Arrayed arc '{}' (step {}) endpoints/midpoint error {:.2} > 1.0.",
                                    res_ent.handle, step_idx, max_err
                                ));
                            }
                        }
                    }
                    (
                        EntityGeometry::BlockReference {
                            insertion: si,
                            rotation_rad: srot,
                            attributes: sattrs,
                            ..
                        },
                        EntityGeometry::BlockReference {
                            insertion: ri,
                            rotation_rad: rrot,
                            attributes: rattrs,
                            ..
                        },
                    ) => {
                        let ei = apply_pt(*si);
                        let dist = (ri.x - ei.x).hypot(ri.y - ei.y);
                        let rot_err = angle_diff_mod_tau(*rrot, *srot + delta_rot);
                        if dist > 1.0 || rot_err > 1e-2 {
                            discrepancies.push(format!(
                                "Arrayed block '{}' (step {}) pos=({:.2},{:.2}) rot={:.4} != expected pos=({:.2},{:.2}) rot={:.4}.",
                                res_ent.handle, step_idx, ri.x, ri.y, rrot, ei.x, ei.y, srot + delta_rot
                            ));
                        }
                        for (k, v) in sattrs {
                            let found = rattrs
                                .iter()
                                .find(|(rk, _)| rk.eq_ignore_ascii_case(k))
                                .map(|(_, rv)| rv.as_str());
                            if found != Some(v.as_str()) {
                                discrepancies.push(format!(
                                    "Arrayed block '{}' (step {}) attribute '{}' value {:?} != source '{}'.",
                                    res_ent.handle, step_idx, k, found, v
                                ));
                            }
                        }
                    }
                    (
                        EntityGeometry::Text {
                            position: sp,
                            content: sc,
                            ..
                        },
                        EntityGeometry::Text {
                            position: rp,
                            content: rc,
                            ..
                        },
                    ) => {
                        let ep = apply_pt(*sp);
                        let dist = (rp.x - ep.x).hypot(rp.y - ep.y);
                        if dist > 1.0 {
                            discrepancies.push(format!(
                                "Arrayed text '{}' (step {}) pos=({:.2},{:.2}) != expected ({:.2},{:.2}).",
                                res_ent.handle, step_idx, rp.x, rp.y, ep.x, ep.y
                            ));
                        }
                        if rc != sc {
                            discrepancies.push(format!(
                                "Arrayed text '{}' (step {}) content '{}' != source '{}'.",
                                res_ent.handle, step_idx, rc, sc
                            ));
                        }
                    }
                    _ => {
                        if let (Some(sb), Some(rb)) = (src_ent.bounds, res_ent.bounds) {
                            let corners = [
                                apply_pt(Point3D::xy(sb.min.x, sb.min.y)),
                                apply_pt(Point3D::xy(sb.max.x, sb.min.y)),
                                apply_pt(Point3D::xy(sb.max.x, sb.max.y)),
                                apply_pt(Point3D::xy(sb.min.x, sb.max.y)),
                            ];
                            if let Some(exp_bb) = BoundingBox3D::from_points(&corners) {
                                let rcx = 0.5 * (rb.min.x + rb.max.x);
                                let rcy = 0.5 * (rb.min.y + rb.max.y);
                                let diag = (sb.max.x - sb.min.x).hypot(sb.max.y - sb.min.y);
                                let pad = 5.0_f64.max(0.15 * diag);
                                if rcx < exp_bb.min.x - pad
                                    || rcx > exp_bb.max.x + pad
                                    || rcy < exp_bb.min.y - pad
                                    || rcy > exp_bb.max.y + pad
                                {
                                    discrepancies.push(format!(
                                        "Arrayed entity '{}' (step {}) centroid ({:.2}, {:.2}) fell outside expected bounds [{:.2}..{:.2}, {:.2}..{:.2}].",
                                        res_ent.handle, step_idx, rcx, rcy, exp_bb.min.x, exp_bb.max.x, exp_bb.min.y, exp_bb.max.y
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    discrepancies
}

/// Verify post-execution block definition state (`list_blocks`) and every affected `BlockReference`
/// re-read from AutoCAD (WCS position, scale, rotation, layer, and preservation of all existing
/// attribute values plus newly added default tags).
pub fn verify_block_definition_mutations(
    operations: &[CadOperation],
    batch: &ExecuteBatchResult,
    live_blocks: &[BlockInfo],
    pre_entities: &HashMap<String, CadEntity>,
    reinspected_present: &[CadEntity],
) -> Vec<String> {
    let mut discrepancies = Vec::new();
    let blocks_by_lower: HashMap<String, &BlockInfo> = live_blocks
        .iter()
        .map(|b| (b.name.trim().to_lowercase(), b))
        .collect();
    let present_by_handle: HashMap<String, &CadEntity> = reinspected_present
        .iter()
        .map(|e| (e.handle.to_uppercase(), e))
        .collect();

    for op in operations {
        match op {
            CadOperation::ImportBlockFromDwg { import } => {
                let pfx = import.prefix.as_deref().unwrap_or("").trim();
                for raw in &import.block_names {
                    let src = raw.trim();
                    let tgt = import
                        .rename_map
                        .get(src)
                        .map(|s| s.trim().to_string())
                        .unwrap_or_else(|| format!("{pfx}{src}"));
                    if !blocks_by_lower.contains_key(&tgt.to_lowercase()) {
                        discrepancies.push(format!(
                            "Imported block definition '{}' was not found in post-execution list_blocks.",
                            tgt
                        ));
                    }
                }
            }
            CadOperation::CreateBlockDefinition { block } => {
                let bname = block.name.trim();
                let Some(binfo) = blocks_by_lower.get(&bname.to_lowercase()) else {
                    discrepancies.push(format!(
                        "Created block definition '{}' was not found in post-execution list_blocks.",
                        bname
                    ));
                    continue;
                };
                if let Some(exp_desc) = &block.description {
                    let act_desc = binfo.description.as_deref().unwrap_or("");
                    if act_desc != exp_desc.as_str() {
                        discrepancies.push(format!(
                            "Created block '{}' description '{}' != expected '{}'.",
                            bname, act_desc, exp_desc
                        ));
                    }
                }
                let act_tags: HashSet<String> =
                    binfo.attribute_tags.iter().map(|t| t.to_uppercase()).collect();
                for att in &block.attribute_definitions {
                    if !act_tags.contains(&att.tag.trim().to_uppercase()) {
                        discrepancies.push(format!(
                            "Created block '{}' missing expected attribute tag '{}'.",
                            bname, att.tag
                        ));
                    }
                }
                if block.replace_source_with_reference {
                    let ref_h = batch
                        .handle_mappings
                        .iter()
                        .find(|m| m.operation == "create_block_definition")
                        .and_then(|m| m.new_handles.first())
                        .or_else(|| batch.created_handles.first());
                    match ref_h.and_then(|h| present_by_handle.get(&h.to_uppercase())) {
                        None => discrepancies.push(format!(
                            "Replacement BlockReference for created block '{}' not found in post-execution inspect.",
                            bname
                        )),
                        Some(ent) => {
                            if let EntityGeometry::BlockReference {
                                block_name,
                                insertion,
                                scale,
                                rotation_rad,
                                attributes,
                            } = &ent.geometry
                            {
                                if !block_name.eq_ignore_ascii_case(bname) {
                                    discrepancies.push(format!(
                                        "Replacement BlockReference '{}' references '{}' != '{}'.",
                                        ent.handle, block_name, bname
                                    ));
                                }
                                let pos_err = (insertion.x - block.base_point.x)
                                    .hypot(insertion.y - block.base_point.y);
                                if pos_err > 1.0 {
                                    discrepancies.push(format!(
                                        "Replacement BlockReference '{}' landed at ({:.2},{:.2}) != base_point ({:.2},{:.2}).",
                                        ent.handle, insertion.x, insertion.y, block.base_point.x, block.base_point.y
                                    ));
                                }
                                if (scale.x - 1.0).abs() > 1e-3
                                    || (scale.y - 1.0).abs() > 1e-3
                                    || angle_diff_mod_tau(*rotation_rad, 0.0) > 1e-3
                                {
                                    discrepancies.push(format!(
                                        "Replacement BlockReference '{}' scale/rotation altered unexpectedly (scale={:?}, rot={:.4}).",
                                        ent.handle, scale, rotation_rad
                                    ));
                                }
                                for att in &block.attribute_definitions {
                                    let val = attributes
                                        .iter()
                                        .find(|(k, _)| k.eq_ignore_ascii_case(att.tag.trim()))
                                        .map(|(_, v)| v.as_str());
                                    if val != Some(att.default_value.as_str()) {
                                        discrepancies.push(format!(
                                            "Replacement BlockReference '{}' attribute '{}' value {:?} != default '{}'.",
                                            ent.handle, att.tag, val, att.default_value
                                        ));
                                    }
                                }
                            } else {
                                discrepancies.push(format!(
                                    "Replacement handle '{}' for created block '{}' is not a BlockReference.",
                                    ent.handle, bname
                                ));
                            }
                        }
                    }
                }
            }
            CadOperation::EditBlockDefinition { block } => {
                let old_name = block.name.trim();
                let final_name = block
                    .new_name
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or(old_name);
                let Some(binfo) = blocks_by_lower.get(&final_name.to_lowercase()) else {
                    discrepancies.push(format!(
                        "Edited block definition '{}' was not found in post-execution list_blocks.",
                        final_name
                    ));
                    continue;
                };
                if !final_name.eq_ignore_ascii_case(old_name)
                    && blocks_by_lower.contains_key(&old_name.to_lowercase())
                {
                    discrepancies.push(format!(
                        "Old block name '{}' still exists after rename to '{}'.",
                        old_name, final_name
                    ));
                }
                if let Some(exp_desc) = &block.description {
                    let act_desc = binfo.description.as_deref().unwrap_or("");
                    if act_desc != exp_desc.as_str() {
                        discrepancies.push(format!(
                            "Edited block '{}' description '{}' != expected '{}'.",
                            final_name, act_desc, exp_desc
                        ));
                    }
                }
                if let Some(new_defs) = &block.attribute_definitions {
                    let act_tags: HashSet<String> =
                        binfo.attribute_tags.iter().map(|t| t.to_uppercase()).collect();
                    let exp_tags: HashSet<String> =
                        new_defs.iter().map(|a| a.tag.trim().to_uppercase()).collect();
                    if act_tags != exp_tags {
                        discrepancies.push(format!(
                            "Edited block '{}' attribute tags {:?} != expected {:?}.",
                            final_name, binfo.attribute_tags, exp_tags
                        ));
                    }
                }

                // Verify every pre-existing BlockReference of this block preserved position/scale/rotation/layer/existing attributes
                for (h_key, pre_ent) in pre_entities {
                    let EntityGeometry::BlockReference {
                        block_name: pre_bname,
                        insertion: pre_ins,
                        scale: pre_sc,
                        rotation_rad: pre_rot,
                        attributes: pre_attrs,
                    } = &pre_ent.geometry
                    else {
                        continue;
                    };
                    if !pre_bname.eq_ignore_ascii_case(old_name) {
                        continue;
                    }
                    let Some(post_ent) = present_by_handle.get(h_key) else {
                        continue;
                    };
                    if !post_ent.layer.eq_ignore_ascii_case(&pre_ent.layer) {
                        discrepancies.push(format!(
                            "Affected BlockReference '{}' layer changed from '{}' to '{}'.",
                            post_ent.handle, pre_ent.layer, post_ent.layer
                        ));
                    }
                    let EntityGeometry::BlockReference {
                        block_name: post_bname,
                        insertion: post_ins,
                        scale: post_sc,
                        rotation_rad: post_rot,
                        attributes: post_attrs,
                    } = &post_ent.geometry
                    else {
                        discrepancies.push(format!(
                            "Affected handle '{}' is no longer a BlockReference.",
                            post_ent.handle
                        ));
                        continue;
                    };
                    if !post_bname.eq_ignore_ascii_case(final_name) {
                        discrepancies.push(format!(
                            "Affected BlockReference '{}' still references '{}' instead of '{}'.",
                            post_ent.handle, post_bname, final_name
                        ));
                    }
                    let pos_err = (post_ins.x - pre_ins.x).hypot(post_ins.y - pre_ins.y);
                    let sc_err = (post_sc.x - pre_sc.x)
                        .abs()
                        .max((post_sc.y - pre_sc.y).abs())
                        .max((post_sc.z - pre_sc.z).abs());
                    let rot_err = angle_diff_mod_tau(*post_rot, *pre_rot);
                    if pos_err > 1e-2 || sc_err > 1e-3 || rot_err > 1e-3 {
                        discrepancies.push(format!(
                            "Affected BlockReference '{}' transform drifted after block edit (pos_err={:.3}, sc_err={:.4}, rot_err={:.4}).",
                            post_ent.handle, pos_err, sc_err, rot_err
                        ));
                    }
                    // Every pre-existing attribute value MUST be preserved (never auto-deleted!)
                    for (tag, old_val) in pre_attrs {
                        let post_val = post_attrs
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                            .map(|(_, v)| v.as_str());
                        if post_val != Some(old_val.as_str()) {
                            discrepancies.push(format!(
                                "Affected BlockReference '{}' lost or altered existing attribute '{}' (expected '{}', got {:?}).",
                                post_ent.handle, tag, old_val, post_val
                            ));
                        }
                    }
                    // Newly added attribute tags (not previously on ref) must be present with default value
                    // UNLESS this reference sits on a locked layer (in which case it is explicitly reported in warnings).
                    if !pre_ent.is_on_locked_layer {
                        if let Some(new_defs) = &block.attribute_definitions {
                            for att in new_defs {
                                let tag = att.tag.trim();
                                let had_before = pre_attrs.keys().any(|k| k.eq_ignore_ascii_case(tag));
                                if !had_before {
                                    let post_val = post_attrs
                                        .iter()
                                        .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                                        .map(|(_, v)| v.as_str());
                                    if post_val != Some(att.default_value.as_str()) {
                                        discrepancies.push(format!(
                                            "Affected BlockReference '{}' missing newly added attribute '{}' default '{}' (got {:?}).",
                                            post_ent.handle, tag, att.default_value, post_val
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    discrepancies
}

/// Verify post-execution positions of entities modified via explicit WCS coordinates
/// (`set_vertices`, `move_vertices`, `set_start_point`, `set_end_point`) when no extra
/// rigid transform (`translate`/`rotate_z_deg`/`scale_factor`) was combined in the same item.
pub fn verify_modified_entity_positions(
    operations: &[CadOperation],
    reinspected_present: &[CadEntity],
) -> Vec<String> {
    let mut discrepancies = Vec::new();
    let present_by_handle: HashMap<String, &CadEntity> = reinspected_present
        .iter()
        .map(|e| (e.handle.to_uppercase(), e))
        .collect();

    for op in operations {
        let CadOperation::ModifyEntities { modifications } = op else {
            continue;
        };
        for m in modifications {
            if m.translate.is_some() || m.rotate_z_deg.is_some() || m.scale_factor.is_some() {
                continue;
            }
            let Some(res_ent) = present_by_handle.get(&m.handle.trim().to_uppercase()) else {
                continue;
            };
            if let Some(expected_verts) = &m.set_vertices {
                if let EntityGeometry::Polyline { vertices, .. } = &res_ent.geometry {
                    if vertices.len() != expected_verts.len() {
                        discrepancies.push(format!(
                            "Modified polyline '{}' vertex count {} != requested set_vertices count {}.",
                            res_ent.handle,
                            vertices.len(),
                            expected_verts.len()
                        ));
                    } else {
                        for (i, (exp, act)) in expected_verts.iter().zip(vertices.iter()).enumerate()
                        {
                            let err = (act.x - exp.x).hypot(act.y - exp.y);
                            if err > 1.0 || (act.bulge - exp.bulge).abs() > 1e-3 {
                                discrepancies.push(format!(
                                    "Modified polyline '{}' set_vertices[{i}] landed at ({:.2}, {:.2}, b={:.4}) != requested ({:.2}, {:.2}, b={:.4}).",
                                    res_ent.handle, act.x, act.y, act.bulge, exp.x, exp.y, exp.bulge
                                ));
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(moves) = &m.move_vertices {
                if let EntityGeometry::Polyline { vertices, .. } = &res_ent.geometry {
                    for mv in moves {
                        if let Some(act) = vertices.get(mv.index) {
                            let err = (act.x - mv.x).hypot(act.y - mv.y);
                            let bulge_bad = mv
                                .bulge
                                .is_some_and(|eb| (act.bulge - eb).abs() > 1e-3);
                            if err > 1.0 || bulge_bad {
                                discrepancies.push(format!(
                                    "Modified polyline '{}' move_vertices[{}] landed at ({:.2}, {:.2}, b={:.4}) != requested ({:.2}, {:.2}, b={:?}).",
                                    res_ent.handle, mv.index, act.x, act.y, act.bulge, mv.x, mv.y, mv.bulge
                                ));
                                break;
                            }
                        }
                    }
                }
            }
            if m.set_start_point.is_some() || m.set_end_point.is_some() {
                if let EntityGeometry::Line { start, end } = &res_ent.geometry {
                    if let Some(es) = m.set_start_point {
                        let err = (start.x - es.x).hypot(start.y - es.y);
                        if err > 1.0 {
                            discrepancies.push(format!(
                                "Modified line '{}' start ({:.2}, {:.2}) != requested ({:.2}, {:.2}).",
                                res_ent.handle, start.x, start.y, es.x, es.y
                            ));
                        }
                    }
                    if let Some(ee) = m.set_end_point {
                        let err = (end.x - ee.x).hypot(end.y - ee.y);
                        if err > 1.0 {
                            discrepancies.push(format!(
                                "Modified line '{}' end ({:.2}, {:.2}) != requested ({:.2}, {:.2}).",
                                res_ent.handle, end.x, end.y, ee.x, ee.y
                            ));
                        }
                    }
                }
            }
        }
    }
    discrepancies
}

/// Compare actual post-execution AutoCAD entities returned by `inspect_entities`
/// against what the transaction claimed to create, modify, and delete, and enforce
/// geometry-vs-bounds spatial consistency on every created/modified planar entity.
pub fn verify_execution_state(
    batch: &ExecuteBatchResult,
    reinspected_present: &[CadEntity],
    reinspected_missing: &[String],
) -> VerificationSummary {
    let present_map: HashMap<String, &CadEntity> = reinspected_present
        .iter()
        .map(|e| (e.handle.to_uppercase(), e))
        .collect();
    let missing_set: HashSet<String> = reinspected_missing
        .iter()
        .map(|h| h.to_uppercase())
        .collect();

    let mut discrepancies = Vec::new();
    let mut verified_created = 0usize;
    for h in &batch.created_handles {
        let up = h.to_uppercase();
        if let Some(ent) = present_map.get(&up) {
            if let Some(err) = check_geometry_bounds_consistency(ent) {
                discrepancies.push(err);
            } else {
                verified_created += 1;
            }
        } else {
            discrepancies.push(format!(
                "Created handle '{h}' was not found during post-execution verification."
            ));
        }
    }

    let mut verified_modified = 0usize;
    for h in &batch.modified_handles {
        let up = h.to_uppercase();
        if let Some(ent) = present_map.get(&up) {
            if let Some(err) = check_geometry_bounds_consistency(ent) {
                discrepancies.push(err);
            } else {
                verified_modified += 1;
            }
        } else {
            discrepancies.push(format!(
                "Modified handle '{h}' could not be re-read during post-execution verification."
            ));
        }
    }

    let mut verified_deleted = 0usize;
    for h in &batch.deleted_handles {
        let upper = h.to_uppercase();
        if missing_set.contains(&upper) || !present_map.contains_key(&upper) {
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
        self.create_plan_with_context(drawing_token, description, operations, risk, validation, None)
    }

    pub fn create_plan_with_context(
        &self,
        drawing_token: String,
        description: Option<String>,
        operations: Vec<CadOperation>,
        risk: RiskAssessment,
        validation: ValidationReport,
        ctx: Option<&LiveValidationContext>,
    ) -> OperationPlan {
        let preview = build_preview_with_context(&operations, ctx);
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
