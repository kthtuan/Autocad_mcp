//! 8-stage execution workflow planner, preview generator, plan store, and
//! post-execution verification comparator for `MCP_AutoCAD`.
//!
//! Workflow stages enforced on every mutating request:
//! 1. Inspect -> 2. Analyze -> 3. Recognize -> 4. Plan -> 5. Preview ->
//! 6. Execute -> 7. Verify -> 8. Report

use chrono::{DateTime, Utc};
use project_schema::{
    BoundingBox3D, CadEntity, CadOperation, EntityGeometry, ErrorCode, ExecuteBatchResult, Point3D,
    StageTimings, StructuredError,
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
