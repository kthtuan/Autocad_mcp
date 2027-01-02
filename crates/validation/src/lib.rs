//! Safety guardrails, CAD parameter validation, locked-layer/Xref enforcement,
//! and batch policy checks for `MCP_AutoCAD`.

use geometry_core::{classify_ocs_normal, distance_2d, distance_3d, OcsNormalKind, DEFAULT_EPSILON};
use project_schema::{
    is_valid_block_symbol_name, ArcSpec, ArrayPattern, AttributeDefinitionSpec, BlockInfo,
    BlockInsertSpec, CadEntity, CadOperation, CircleSpec, DimensionSpec, DrawingSpace,
    EntityGeometry, EntityModification, ErrorCode, HatchSpec, LayerInfo, LayerMutationAction,
    LayerMutationSpec, LineSpec, MLeaderSpec, MTextSpec, PermissionMode, PlacementGuardSpec,
    Point3D, PolylineSpec, SplineSpec, StructuredError, TableSpec, TextSpec,
    MAX_ARRAY_COPIES_PER_CALL,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Execution risk classification used to gate high-impact CAD mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

/// Risk evaluation attached to every `OperationPlan`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RiskAssessment {
    pub level: RiskLevel,
    pub requires_confirmation: bool,
    pub total_affected_entities: usize,
    pub delete_count: usize,
    pub distinct_layer_count: usize,
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// Configurable safety & execution policies enforced before any AutoCAD mutation.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ValidationPolicy {
    pub max_operations_per_plan: usize,
    pub max_entities_per_operation: usize,
    pub max_abs_coordinate: f64,
    pub large_coordinate_warning: f64,
    pub min_line_length: f64,
    pub min_circle_radius: f64,
    pub max_polyline_vertices: usize,
    pub permission_mode: PermissionMode,
    /// Deletions strictly greater than this count are classified as High risk.
    pub high_risk_delete_threshold: usize,
    /// Total entities mutated/created strictly greater than this count are High risk.
    pub high_risk_entity_threshold: usize,
    /// Destructive mutations touching >= this many distinct layers are High risk.
    pub high_risk_multi_layer_threshold: usize,
    /// When true (default), High-risk plans require `confirm_high_risk: true` to execute.
    pub require_confirmation_for_high_risk: bool,
}

impl Default for ValidationPolicy {
    fn default() -> Self {
        Self {
            max_operations_per_plan: 64,
            max_entities_per_operation: 500,
            max_abs_coordinate: 1.5e10,
            large_coordinate_warning: 1e6,
            min_line_length: 1e-4,
            min_circle_radius: 1e-4,
            max_polyline_vertices: 2048,
            permission_mode: PermissionMode::ReadWrite,
            high_risk_delete_threshold: 5,
            high_risk_entity_threshold: 50,
            high_risk_multi_layer_threshold: 3,
            require_confirmation_for_high_risk: true,
        }
    }
}

/// Evaluate the operational risk level of a batch of CAD operations.
pub fn assess_operation_risk(
    operations: &[CadOperation],
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
) -> RiskAssessment {
    let mut total_affected = 0usize;
    let mut delete_count = 0usize;
    let mut modify_count = 0usize;
    let mut layers = HashSet::new();

    for op in operations {
        match op {
            CadOperation::CreateLines { lines } => {
                total_affected += lines.len();
                for l in lines {
                    if let Some(layer) = &l.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreatePolylines { polylines } => {
                total_affected += polylines.len();
                for p in polylines {
                    if let Some(layer) = &p.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateCircles { circles } => {
                total_affected += circles.len();
                for c in circles {
                    if let Some(layer) = &c.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateArcs { arcs } => {
                total_affected += arcs.len();
                for a in arcs {
                    if let Some(layer) = &a.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateSplines { splines } => {
                total_affected += splines.len();
                for s in splines {
                    if let Some(layer) = &s.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateTexts { texts } => {
                total_affected += texts.len();
                for t in texts {
                    if let Some(layer) = &t.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateMTexts { mtexts } => {
                total_affected += mtexts.len();
                for t in mtexts {
                    if let Some(layer) = &t.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateMLeaders { mleaders } => {
                total_affected += mleaders.len();
                for ml in mleaders {
                    if let Some(layer) = &ml.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateHatches { hatches } => {
                total_affected += hatches.len();
                for h in hatches {
                    if let Some(layer) = &h.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateDimensions { dimensions } => {
                total_affected += dimensions.len();
                for d in dimensions {
                    if let Some(layer) = &d.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateTables { tables } => {
                total_affected += tables.len();
                for t in tables {
                    if let Some(layer) = &t.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::InsertBlocks { blocks } => {
                total_affected += blocks.len();
                for b in blocks {
                    if let Some(layer) = &b.layer {
                        layers.insert(layer.to_lowercase());
                    }
                }
            }
            CadOperation::CreateBlockDefinition { block } => {
                total_affected += block.source_handles.len()
                    + if block.replace_source_with_reference { 1 } else { 0 };
                if block.replace_source_with_reference {
                    delete_count += block.source_handles.len();
                }
                if let Some(rl) = &block.reference_layer {
                    layers.insert(rl.to_lowercase());
                }
                if let Some(live) = ctx {
                    for h in &block.source_handles {
                        if let Some(ent) = live.target_entities.get(&h.to_uppercase()) {
                            layers.insert(ent.layer.to_lowercase());
                        }
                    }
                }
            }
            CadOperation::EditBlockDefinition { block } => {
                let affected_refs = ctx
                    .and_then(|live| live.blocks.get(&block.name.trim().to_lowercase()))
                    .map(|b| b.total_affected_reference_count as usize)
                    .unwrap_or(0);
                total_affected += affected_refs.max(1);
                modify_count += 1 + affected_refs;
            }
            CadOperation::ImportBlockFromDwg { import } => {
                total_affected += import.block_names.len();
            }
            CadOperation::ManageLayers { layers: lspecs } => {
                total_affected += lspecs.len();
                for l in lspecs {
                    if matches!(
                        l.action,
                        LayerMutationAction::Modify
                            | LayerMutationAction::Rename
                            | LayerMutationAction::Merge
                            | LayerMutationAction::Purge
                    ) {
                        modify_count += 1;
                    }
                    if matches!(l.action, LayerMutationAction::Merge | LayerMutationAction::Purge) {
                        delete_count += 1;
                    }
                    layers.insert(l.name.to_lowercase());
                    if let Some(nn) = &l.new_name {
                        layers.insert(nn.trim().to_lowercase());
                    }
                    if let Some(tl) = &l.target_layer {
                        layers.insert(tl.trim().to_lowercase());
                    }
                }
            }
            CadOperation::CopyEntities { copies } => {
                for c in copies {
                    total_affected += (c.copy_count.max(1)) as usize;
                    if let Some(l) = &c.target_layer {
                        layers.insert(l.to_lowercase());
                    }
                }
            }
            CadOperation::MirrorEntities { mirrors } => {
                total_affected += mirrors.len();
                for m in mirrors {
                    if m.erase_source {
                        delete_count += 1;
                    }
                    if let Some(l) = &m.target_layer {
                        layers.insert(l.to_lowercase());
                    }
                }
            }
            CadOperation::ArrayEntities { array } => {
                total_affected += array.total_copy_count().unwrap_or(MAX_ARRAY_COPIES_PER_CALL + 1);
                if let Some(l) = &array.target_layer {
                    layers.insert(l.to_lowercase());
                }
                if let Some(live) = ctx {
                    for h in &array.handles {
                        if let Some(ent) = live.target_entities.get(&h.to_uppercase()) {
                            layers.insert(ent.layer.to_lowercase());
                        }
                    }
                }
            }
            CadOperation::ModifyEntities { modifications } => {
                total_affected += modifications.len();
                modify_count += modifications.len();
                for m in modifications {
                    if let Some(layer) = &m.layer {
                        layers.insert(layer.to_lowercase());
                    }
                    if let Some(live) = ctx {
                        if let Some(ent) = live.target_entities.get(&m.handle.to_uppercase()) {
                            layers.insert(ent.layer.to_lowercase());
                        }
                    }
                }
            }
            CadOperation::DeleteEntities { handles } => {
                total_affected += handles.len();
                delete_count += handles.len();
                if let Some(live) = ctx {
                    for h in handles {
                        if let Some(ent) = live.target_entities.get(&h.to_uppercase()) {
                            layers.insert(ent.layer.to_lowercase());
                        }
                    }
                }
            }
        }
    }

    let mut reasons = Vec::new();
    let mut level = RiskLevel::Low;

    if delete_count > policy.high_risk_delete_threshold {
        level = RiskLevel::High;
        reasons.push(format!(
            "Deletes {delete_count} entities (threshold: {}).",
            policy.high_risk_delete_threshold
        ));
    }
    if total_affected > policy.high_risk_entity_threshold {
        level = RiskLevel::High;
        reasons.push(format!(
            "Affects {total_affected} total entities (threshold: {}).",
            policy.high_risk_entity_threshold
        ));
    }
    if let Some(live) = ctx {
        for op in operations {
            if let CadOperation::EditBlockDefinition { block } = op {
                if let Some(binfo) = live.blocks.get(&block.name.trim().to_lowercase()) {
                    if binfo.total_affected_reference_count > 50 {
                        level = RiskLevel::High;
                        reasons.push(format!(
                            "Editing block '{}' affects {} block reference(s) (ModelSpace={}, Layout={}, Nested={}), exceeding high-risk threshold 50.",
                            binfo.name,
                            binfo.total_affected_reference_count,
                            binfo.model_space_reference_count,
                            binfo.layout_reference_count,
                            binfo.nested_reference_count
                        ));
                    }
                }
            }
        }
    }
    if (delete_count > 0 || modify_count > 0) && layers.len() >= policy.high_risk_multi_layer_threshold
    {
        level = RiskLevel::High;
        reasons.push(format!(
            "Modifies/deletes entities across {} distinct layers (threshold: {}).",
            layers.len(),
            policy.high_risk_multi_layer_threshold
        ));
    }

    if level == RiskLevel::Low && (delete_count > 0 || modify_count > 0 || total_affected > 10) {
        level = RiskLevel::Medium;
        if delete_count > 0 {
            reasons.push(format!("Deletes {delete_count} entity(ies)."));
        }
        if modify_count > 0 {
            reasons.push(format!("Modifies {modify_count} existing entity(ies)."));
        }
        if total_affected > 10 {
            reasons.push(format!("Batch affects {total_affected} entities."));
        }
    }

    let requires_confirmation =
        level == RiskLevel::High && policy.require_confirmation_for_high_risk;

    RiskAssessment {
        level,
        requires_confirmation,
        total_affected_entities: total_affected,
        delete_count,
        distinct_layer_count: layers.len(),
        reasons,
    }
}

/// Severity of a validation finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// Individual validation diagnostic tied to an operation index or entity handle.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ValidationDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: ErrorCode,
    pub operation_index: usize,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
}

/// Aggregated validation report returned by `validate_operations` and `plan_operations`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ValidationReport {
    pub valid: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub diagnostics: Vec<ValidationDiagnostic>,
}

impl ValidationReport {
    pub fn from_diagnostics(diagnostics: Vec<ValidationDiagnostic>) -> Self {
        let error_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count();
        let warning_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count();
        Self {
            valid: error_count == 0,
            error_count,
            warning_count,
            diagnostics,
        }
    }

    pub fn first_error(&self) -> Option<StructuredError> {
        self.diagnostics
            .iter()
            .find(|d| d.severity == DiagnosticSeverity::Error)
            .map(|d| {
                let mut err = StructuredError::new(d.code, d.message.clone());
                if let Some(h) = &d.handle {
                    err = err.with_handle(h.clone());
                }
                if let Some(l) = &d.layer {
                    err = err.with_layer(l.clone());
                }
                err
            })
    }
}

/// Live drawing context used to verify layer locks, frozen layers, block definitions, and Xref safety.
#[derive(Debug, Clone, Default)]
pub struct LiveValidationContext {
    pub layers: HashMap<String, LayerInfo>,
    pub target_entities: HashMap<String, CadEntity>,
    pub blocks: HashMap<String, BlockInfo>,
}

fn validate_attribute_definitions(
    defs: &[AttributeDefinitionSpec],
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    let mut seen_tags = HashSet::new();
    for (idx, att) in defs.iter().enumerate() {
        let tag = att.tag.trim();
        if tag.is_empty() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("attribute_definitions[{idx}].tag must not be empty."),
                handle: None,
                layer: None,
            });
        } else if tag.chars().any(|c| c.is_whitespace() || c.is_control()) {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!(
                    "attribute_definitions[{idx}].tag '{}' must not contain whitespace or control characters.",
                    tag
                ),
                handle: None,
                layer: None,
            });
        } else if !seen_tags.insert(tag.to_uppercase()) {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("Duplicate attribute definition tag '{}'.", tag),
                handle: None,
                layer: None,
            });
        }
        validate_point(att.position, "attribute_definition.position", op_idx, policy, diags);
        if !att.height.is_finite() || att.height <= 0.0 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!(
                    "attribute_definitions[{idx}].height ({}) must be finite and > 0.",
                    att.height
                ),
                handle: None,
                layer: None,
            });
        }
        if !att.rotation_rad.is_finite() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!(
                    "attribute_definitions[{idx}].rotation_rad must be finite."
                ),
                handle: None,
                layer: None,
            });
        }
        validate_color_index(att.color_index, op_idx, diags);
        validate_layer_name(att.layer.as_deref(), op_idx, ctx, diags);
    }
}

fn block_graph_reaches(
    blocks: &HashMap<String, BlockInfo>,
    start_block_lower: &str,
    target_block_lower: &str,
) -> Option<Vec<String>> {
    if start_block_lower == target_block_lower {
        return Some(vec![start_block_lower.to_string()]);
    }
    let mut visited = HashSet::new();
    let mut stack: Vec<(String, Vec<String>)> = vec![(
        start_block_lower.to_string(),
        vec![start_block_lower.to_string()],
    )];
    while let Some((curr, path)) = stack.pop() {
        if !visited.insert(curr.clone()) {
            continue;
        }
        if let Some(info) = blocks.get(&curr) {
            for child in &info.nested_block_names {
                let child_lower = child.trim().to_lowercase();
                let mut next_path = path.clone();
                next_path.push(child.clone());
                if child_lower == target_block_lower {
                    return Some(next_path);
                }
                if !visited.contains(&child_lower) {
                    stack.push((child_lower, next_path));
                }
            }
        }
    }
    None
}

fn validate_point(
    pt: Point3D,
    label: &str,
    op_idx: usize,
    policy: &ValidationPolicy,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if !pt.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("{label} contains non-finite coordinate (NaN/Infinity)."),
            handle: None,
            layer: None,
        });
        return;
    }
    let max_c = pt.x.abs().max(pt.y.abs()).max(pt.z.abs());
    if max_c > policy.max_abs_coordinate {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!(
                "{label} magnitude ({max_c:.3}) exceeds hard coordinate limit ({:.0}).",
                policy.max_abs_coordinate
            ),
            handle: None,
            layer: None,
        });
    } else if max_c > policy.large_coordinate_warning {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!(
                "{label} uses large coordinates ({max_c:.3}); verify WCS/UCS precision."
            ),
            handle: None,
            layer: None,
        });
    }
}

fn validate_color_index(
    color: Option<i32>,
    op_idx: usize,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if let Some(aci) = color {
        if !(0..=256).contains(&aci) {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("ACI color_index {aci} must be between 0 (ByBlock) and 256 (ByLayer)."),
                handle: None,
                layer: None,
            });
        }
    }
}

fn validate_layer_name(
    layer: Option<&str>,
    op_idx: usize,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    let Some(name) = layer else {
        return;
    };
    let trimmed = name.trim();
    let invalid_chars = ['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', '=', '`'];
    if trimmed.is_empty()
        || trimmed.len() > 255
        || trimmed.chars().any(|c| c.is_control() || invalid_chars.contains(&c))
    {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("Invalid AutoCAD layer name '{name}'."),
            handle: None,
            layer: Some(name.to_string()),
        });
        return;
    }

    if let Some(live) = ctx {
        if let Some(info) = live.layers.get(&trimmed.to_lowercase()) {
            if info.is_locked {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::LayerLocked,
                    operation_index: op_idx,
                    message: format!("Target layer '{}' is locked and cannot be modified.", info.name),
                    handle: None,
                    layer: Some(info.name.clone()),
                });
            }
            if info.is_frozen {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: ErrorCode::LayerFrozen,
                    operation_index: op_idx,
                    message: format!("Target layer '{}' is currently frozen.", info.name),
                    handle: None,
                    layer: Some(info.name.clone()),
                });
            }
            if info.is_xref_dependent {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::XrefReadOnly,
                    operation_index: op_idx,
                    message: format!("Target layer '{}' belongs to an Xref and is read-only.", info.name),
                    handle: None,
                    layer: Some(info.name.clone()),
                });
            }
        }
    }
}

fn validate_handle_format(handle: &str, op_idx: usize, diags: &mut Vec<ValidationDiagnostic>) -> bool {
    let valid = !handle.is_empty()
        && handle.len() <= 16
        && handle.chars().all(|c| c.is_ascii_hexdigit());
    if !valid {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("Invalid DWG hexadecimal handle '{handle}'."),
            handle: Some(handle.to_string()),
            layer: None,
        });
    }
    valid
}

fn check_live_entity_mutable(
    handle: &str,
    op_idx: usize,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    let Some(live) = ctx else {
        return;
    };
    let key = handle.to_uppercase();
    match live.target_entities.get(&key) {
        None => {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::HandleNotFound,
                operation_index: op_idx,
                message: format!("Entity handle '{handle}' was not found in the active drawing."),
                handle: Some(handle.to_string()),
                layer: None,
            });
        }
        Some(entity) => {
            if entity.is_from_xref {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::XrefReadOnly,
                    operation_index: op_idx,
                    message: format!(
                        "Entity '{handle}' belongs to an external reference (Xref) and cannot be modified."
                    ),
                    handle: Some(handle.to_string()),
                    layer: Some(entity.layer.clone()),
                });
            }
            let layer_locked = entity.is_on_locked_layer
                || live
                    .layers
                    .get(&entity.layer.to_lowercase())
                    .is_some_and(|l| l.is_locked);
            if layer_locked {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::LayerLocked,
                    operation_index: op_idx,
                    message: format!(
                        "Entity '{handle}' is on locked layer '{}' and cannot be modified or deleted.",
                        entity.layer
                    ),
                    handle: Some(handle.to_string()),
                    layer: Some(entity.layer.clone()),
                });
            }
        }
    }
}

fn validate_line(
    line: &LineSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(line.start, "line.start", op_idx, policy, diags);
    validate_point(line.end, "line.end", op_idx, policy, diags);
    validate_layer_name(line.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(line.color_index, op_idx, diags);
    if line.start.is_finite() && line.end.is_finite() {
        let len = distance_3d(line.start, line.end);
        if len < policy.min_line_length {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!(
                    "Line length ({len:.6}) is below minimum threshold ({}).",
                    policy.min_line_length
                ),
                handle: None,
                layer: line.layer.clone(),
            });
        }
    }
}

fn validate_polyline(
    poly: &PolylineSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if poly.vertices.len() < 2 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "Polyline requires at least 2 vertices.".to_string(),
            handle: None,
            layer: poly.layer.clone(),
        });
        return;
    }
    if poly.closed && poly.vertices.len() < 3 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "Closed polyline requires at least 3 vertices.".to_string(),
            handle: None,
            layer: poly.layer.clone(),
        });
    }
    if poly.vertices.len() > policy.max_polyline_vertices {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!(
                "Polyline vertex count ({}) exceeds limit ({}).",
                poly.vertices.len(),
                policy.max_polyline_vertices
            ),
            handle: None,
            layer: poly.layer.clone(),
        });
    }
    if !poly.elevation.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "Polyline elevation must be finite.".to_string(),
            handle: None,
            layer: poly.layer.clone(),
        });
    }
    for (idx, v) in poly.vertices.iter().enumerate() {
        validate_point(
            Point3D::new(v.x, v.y, poly.elevation),
            &format!("polyline.vertices[{idx}]"),
            op_idx,
            policy,
            diags,
        );
        if !v.bulge.is_finite() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("polyline.vertices[{idx}].bulge must be finite."),
                handle: None,
                layer: poly.layer.clone(),
            });
        }
    }
    validate_layer_name(poly.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(poly.color_index, op_idx, diags);
}

fn validate_circle(
    circle: &CircleSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(circle.center, "circle.center", op_idx, policy, diags);
    if !circle.radius.is_finite() || circle.radius < policy.min_circle_radius {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!(
                "Circle radius ({}) must be finite and >= {}.",
                circle.radius, policy.min_circle_radius
            ),
            handle: None,
            layer: circle.layer.clone(),
        });
    }
    validate_layer_name(circle.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(circle.color_index, op_idx, diags);
}

fn validate_arc(
    arc: &ArcSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(arc.center, "arc.center", op_idx, policy, diags);
    if !arc.radius.is_finite() || arc.radius < policy.min_circle_radius {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!(
                "Arc radius ({}) must be finite and >= {}.",
                arc.radius, policy.min_circle_radius
            ),
            handle: None,
            layer: arc.layer.clone(),
        });
    }
    if !arc.start_angle_rad.is_finite() || !arc.end_angle_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "Arc start_angle_rad and end_angle_rad must be finite.".to_string(),
            handle: None,
            layer: arc.layer.clone(),
        });
    }
    if let Some(n) = arc.normal {
        validate_point(n, "arc.normal", op_idx, policy, diags);
    }
    validate_layer_name(arc.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(arc.color_index, op_idx, diags);
}

fn validate_spline(
    spline: &SplineSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if spline.fit_points.len() < 2 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "Spline requires at least 2 fit_points.".to_string(),
            handle: None,
            layer: spline.layer.clone(),
        });
        return;
    }
    if spline.fit_points.len() > policy.max_polyline_vertices {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!(
                "Spline fit_points count ({}) exceeds limit ({}).",
                spline.fit_points.len(),
                policy.max_polyline_vertices
            ),
            handle: None,
            layer: spline.layer.clone(),
        });
    }
    if !(1..=11).contains(&spline.degree) {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("Spline degree ({}) must be between 1 and 11.", spline.degree),
            handle: None,
            layer: spline.layer.clone(),
        });
    }
    for (idx, pt) in spline.fit_points.iter().enumerate() {
        validate_point(*pt, &format!("spline.fit_points[{idx}]"), op_idx, policy, diags);
    }
    validate_layer_name(spline.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(spline.color_index, op_idx, diags);
}

fn validate_text(
    t: &TextSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(t.position, "text.position", op_idx, policy, diags);
    if t.content.is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "text.content must not be empty.".to_string(),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    if !t.height.is_finite() || t.height <= 1e-4 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("text.height ({}) must be finite and > 0.0001.", t.height),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    if !t.rotation_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "text.rotation_rad must be finite.".to_string(),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    validate_layer_name(t.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(t.color_index, op_idx, diags);
    if let Some(guard) = &t.placement_guard {
        validate_placement_guard(guard, "text.placement_guard", op_idx, policy, None, diags);
    }
}

fn validate_mtext(
    t: &MTextSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(t.position, "mtext.position", op_idx, policy, diags);
    if t.content.is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "mtext.content must not be empty.".to_string(),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    if !t.height.is_finite() || t.height <= 1e-4 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("mtext.height ({}) must be finite and > 0.0001.", t.height),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    if let Some(w) = t.width {
        if !w.is_finite() || w < 0.0 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("mtext.width ({w}) must be finite and >= 0."),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
    if !t.rotation_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "mtext.rotation_rad must be finite.".to_string(),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    validate_layer_name(t.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(t.color_index, op_idx, diags);
    if let Some(guard) = &t.placement_guard {
        validate_placement_guard(guard, "mtext.placement_guard", op_idx, policy, None, diags);
    }
}

fn validate_mleader(
    ml: &MLeaderSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(ml.arrow_point, "mleader.arrow_point", op_idx, policy, diags);
    validate_point(ml.text_position, "mleader.text_position", op_idx, policy, diags);
    if ml.content.trim().is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "mleader.content must not be empty.".to_string(),
            handle: None,
            layer: ml.layer.clone(),
        });
    }
    if !ml.text_height.is_finite() || ml.text_height <= 1e-4 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("mleader.text_height ({}) must be finite and > 0.0001.", ml.text_height),
            handle: None,
            layer: ml.layer.clone(),
        });
    }
    if let Some(g) = ml.landing_gap {
        if !g.is_finite() || g < 0.0 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("mleader.landing_gap ({g}) must be finite and >= 0."),
                handle: None,
                layer: ml.layer.clone(),
            });
        }
    }
    validate_layer_name(ml.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(ml.color_index, op_idx, diags);
    if let Some(guard) = &ml.placement_guard {
        validate_placement_guard(guard, "mleader.placement_guard", op_idx, policy, None, diags);
    }
}

fn validate_hatch(
    h: &HatchSpec,
    op_idx: usize,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if h.pattern_name.trim().is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "hatch.pattern_name must not be empty.".to_string(),
            handle: None,
            layer: h.layer.clone(),
        });
    }
    if !h.scale.is_finite() || h.scale <= 1e-6 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("hatch.scale ({}) must be finite and > 0.", h.scale),
            handle: None,
            layer: h.layer.clone(),
        });
    }
    if !h.angle_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "hatch.angle_rad must be finite.".to_string(),
            handle: None,
            layer: h.layer.clone(),
        });
    }
    if h.outer_boundary_handles.is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "hatch.outer_boundary_handles requires at least 1 boundary handle.".to_string(),
            handle: None,
            layer: h.layer.clone(),
        });
    }
    for bh in &h.outer_boundary_handles {
        if validate_handle_format(bh, op_idx, diags) {
            if let Some(live) = ctx {
                if !live.target_entities.contains_key(&bh.to_uppercase()) {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::HandleNotFound,
                        operation_index: op_idx,
                        message: format!("Hatch outer boundary handle '{bh}' was not found."),
                        handle: Some(bh.clone()),
                        layer: h.layer.clone(),
                    });
                }
            }
        }
    }
    for loop_handles in &h.island_boundary_handles {
        for bh in loop_handles {
            if validate_handle_format(bh, op_idx, diags) {
                if let Some(live) = ctx {
                    if !live.target_entities.contains_key(&bh.to_uppercase()) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::HandleNotFound,
                            operation_index: op_idx,
                            message: format!("Hatch island boundary handle '{bh}' was not found."),
                            handle: Some(bh.clone()),
                            layer: h.layer.clone(),
                        });
                    }
                }
            }
        }
    }
    validate_layer_name(h.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(h.color_index, op_idx, diags);
}

fn validate_dimension(
    d: &DimensionSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(d.point1, "dimension.point1", op_idx, policy, diags);
    validate_point(d.point2, "dimension.point2", op_idx, policy, diags);
    validate_point(d.dim_line_point, "dimension.dim_line_point", op_idx, policy, diags);
    if !d.rotation_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "dimension.rotation_rad must be finite.".to_string(),
            handle: None,
            layer: d.layer.clone(),
        });
    }
    if d.point1.is_finite() && d.point2.is_finite() && distance_3d(d.point1, d.point2) < policy.min_line_length {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: "dimension point1 and point2 must be distinct.".to_string(),
            handle: None,
            layer: d.layer.clone(),
        });
    }
    validate_layer_name(d.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(d.color_index, op_idx, diags);
    if let Some(guard) = &d.placement_guard {
        validate_placement_guard(guard, "dimension.placement_guard", op_idx, policy, None, diags);
    }
}

fn validate_table(
    t: &TableSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    validate_point(t.position, "table.position", op_idx, policy, diags);
    if t.headers.is_empty() || t.headers.len() > 32 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!(
                "table.headers must have 1..=32 columns (got {}).",
                t.headers.len()
            ),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    if t.rows.len() > 500 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("table.rows exceeds limit of 500 rows (got {}).", t.rows.len()),
            handle: None,
            layer: t.layer.clone(),
        });
    }
    for (r_idx, row) in t.rows.iter().enumerate() {
        if row.len() > t.headers.len() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!(
                    "table.rows[{r_idx}] has {} cells which exceeds header column count ({}).",
                    row.len(),
                    t.headers.len()
                ),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
    if let Some(rh) = t.row_height {
        if !rh.is_finite() || rh <= 1e-4 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("table.row_height ({rh}) must be finite and > 0.0001."),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
    if let Some(cw) = t.column_width {
        if !cw.is_finite() || cw <= 1e-4 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("table.column_width ({cw}) must be finite and > 0.0001."),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
    if let Some(cws) = &t.column_widths {
        for (i, &w) in cws.iter().enumerate() {
            if !w.is_finite() || w <= 1e-4 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidGeometry,
                    operation_index: op_idx,
                    message: format!("table.column_widths[{i}] ({w}) must be finite and > 0.0001."),
                    handle: None,
                    layer: t.layer.clone(),
                });
            }
        }
    }
    if let Some(th) = t.text_height {
        if !th.is_finite() || th <= 1e-4 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("table.text_height ({th}) must be finite and > 0.0001."),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
    validate_layer_name(t.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(t.color_index, op_idx, diags);
    // P0 Placement Safety: NEVER allow creating an AcDbTable without an explicitly verified placement zone & clearance!
    match &t.placement_guard {
        Some(guard) => validate_placement_guard(guard, "table.placement_guard", op_idx, policy, None, diags),
        None => {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: "create_tables requires an explicit verified `placement_guard` (approved_zone + positive clearance). Run `plan_object_placement` preview first; never place tables into an unverified area.".to_string(),
                handle: None,
                layer: t.layer.clone(),
            });
        }
    }
}

fn validate_placement_guard(
    guard: &PlacementGuardSpec,
    field: &str,
    op_idx: usize,
    policy: &ValidationPolicy,
    allowed_exclude_handles: Option<&HashSet<String>>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if guard.owner_space != DrawingSpace::ModelSpace {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::UnsupportedSpace,
            operation_index: op_idx,
            message: format!(
                "{field}.owner_space={:?} is not yet supported for automated placement; refusing to fall back to ModelSpace.",
                guard.owner_space
            ),
            handle: None,
            layer: None,
        });
    }
    // P0.3 Plan-Confusion Write Lock: NEVER allow automatic DWG writes when risk_of_plan_confusion=true!
    if guard.risk_of_plan_confusion && !guard.architect_confirmed_confusion_override {
        let detail = guard
            .confusion_warning
            .as_deref()
            .unwrap_or("Placement is closer to a different floor plan or design option than its source plan.");
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::HighRiskConfirmationRequired,
            operation_index: op_idx,
            message: format!(
                "P0.3: Automatic DWG write blocked because {field}.risk_of_plan_confusion=true ({detail}). Choose a zone near the source plan, use a dedicated schedule sheet, or have the architect explicitly confirm `architect_confirmed_confusion_override=true` after reviewing the preview."
            ),
            handle: None,
            layer: None,
        });
    }
    // P0.2 Strict exclude_handles Governance:
    // - On object creation (`allowed_exclude_handles == None`), NO external handle may be excluded.
    // - On modification (`allowed_exclude_handles == Some(set)`), ONLY handles verified as actively relocating in this batch may be excluded.
    for eh in &guard.exclude_handles {
        let trimmed = eh.trim();
        let permitted = match allowed_exclude_handles {
            Some(set) => set.contains(&trimmed.to_uppercase()),
            None => false,
        };
        if !permitted {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!(
                    "P0.2: '{trimmed}' in {field}.exclude_handles is not a verified entity actively being relocated in this operation."
                ),
                handle: Some(trimmed.to_string()),
                layer: None,
            });
        }
    }
    validate_point(guard.approved_zone.min, &format!("{field}.approved_zone.min"), op_idx, policy, diags);
    validate_point(guard.approved_zone.max, &format!("{field}.approved_zone.max"), op_idx, policy, diags);
    if !guard.clearance.is_finite() || guard.clearance <= 0.0 {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("{field}.clearance ({}) must be finite and > 0.", guard.clearance),
            handle: None,
            layer: None,
        });
    }
    if !guard.sheet_rotation_deg.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidGeometry,
            operation_index: op_idx,
            message: format!("{field}.sheet_rotation_deg must be finite."),
            handle: None,
            layer: None,
        });
    }
    let zw = guard.approved_zone.max.x - guard.approved_zone.min.x;
    let zh = guard.approved_zone.max.y - guard.approved_zone.min.y;
    if !zw.is_finite() || !zh.is_finite() || zw <= 2.0 * guard.clearance || zh <= 2.0 * guard.clearance {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::NoSafeTableLocation,
            operation_index: op_idx,
            message: format!(
                "{field}.approved_zone ({zw:.1} x {zh:.1}) is too small for positive clearance ({:.1}).",
                guard.clearance
            ),
            handle: None,
            layer: None,
        });
    }
}

fn validate_block_insert(
    b: &BlockInsertSpec,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if b.block_name.trim().is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "block.block_name must not be empty.".to_string(),
            handle: None,
            layer: b.layer.clone(),
        });
    }
    validate_point(b.insertion, "block.insertion", op_idx, policy, diags);
    if let Some(sc) = b.scale {
        validate_point(sc, "block.scale", op_idx, policy, diags);
        if sc.x.abs() <= 1e-6 || sc.y.abs() <= 1e-6 || sc.z.abs() <= 1e-6 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: "block.scale components must be non-zero.".to_string(),
                handle: None,
                layer: b.layer.clone(),
            });
        }
    }
    if !b.rotation_rad.is_finite() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: "block.rotation_rad must be finite.".to_string(),
            handle: None,
            layer: b.layer.clone(),
        });
    }
    validate_layer_name(b.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(b.color_index, op_idx, diags);
    if let Some(guard) = &b.placement_guard {
        validate_placement_guard(guard, "block.placement_guard", op_idx, policy, None, diags);
    }
}

fn validate_layer_mutation(
    l: &LayerMutationSpec,
    op_idx: usize,
    ctx: Option<&LiveValidationContext>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    let trimmed = l.name.trim();
    let invalid_chars = ['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', '=', '`'];
    if trimmed.is_empty()
        || trimmed.len() > 255
        || trimmed.chars().any(|c| c.is_control() || invalid_chars.contains(&c))
    {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: if trimmed.contains('|') {
                ErrorCode::XrefReadOnly
            } else {
                ErrorCode::InvalidParameters
            },
            operation_index: op_idx,
            message: format!("Invalid or Xref-dependent layer name '{}'.", l.name),
            handle: None,
            layer: Some(l.name.clone()),
        });
        return;
    }
    validate_color_index(l.color_index, op_idx, diags);
    if let Some(live) = ctx {
        let existing = live.layers.get(&trimmed.to_lowercase());
        match l.action {
            LayerMutationAction::Create => {
                if let Some(ex) = existing {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Warning,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Layer '{}' already exists; create will update requested properties.", ex.name),
                        handle: None,
                        layer: Some(ex.name.clone()),
                    });
                }
            }
            LayerMutationAction::Modify => {
                if let Some(ex) = existing {
                    if ex.is_xref_dependent {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::XrefReadOnly,
                            operation_index: op_idx,
                            message: format!("Layer '{}' is Xref-dependent and cannot be modified.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                } else {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Layer '{}' does not exist (use action='create' to create it).", l.name),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
            }
            LayerMutationAction::Rename => {
                if trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints") {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Reserved AutoCAD layer '{}' cannot be renamed.", trimmed),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
                if let Some(ex) = existing {
                    if ex.is_xref_dependent {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::XrefReadOnly,
                            operation_index: op_idx,
                            message: format!("Layer '{}' is Xref-dependent and cannot be renamed.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                } else {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Source layer '{}' does not exist and cannot be renamed.", l.name),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
                if let Some(nn_raw) = &l.new_name {
                    let nn = nn_raw.trim();
                    if !nn.eq_ignore_ascii_case(trimmed) && live.layers.contains_key(&nn.to_lowercase()) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Target layer '{}' already exists; cannot rename '{}' onto an existing layer.", nn, trimmed),
                            handle: None,
                            layer: Some(nn.to_string()),
                        });
                    }
                }
            }
            LayerMutationAction::Merge => {
                if trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints") {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Protected AutoCAD layer '{}' cannot be merged away.", trimmed),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
                if let Some(ex) = existing {
                    if ex.is_xref_dependent {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::XrefReadOnly,
                            operation_index: op_idx,
                            message: format!("Layer '{}' is Xref-dependent and cannot be merged.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                    if ex.is_locked {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::LayerLocked,
                            operation_index: op_idx,
                            message: format!("Source layer '{}' is locked and cannot be merged.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                } else {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Source layer '{}' does not exist and cannot be merged.", l.name),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
                if let Some(tl_raw) = l.target_layer.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if tl_raw.eq_ignore_ascii_case(trimmed) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Cannot merge layer '{}' into itself.", trimmed),
                            handle: None,
                            layer: Some(trimmed.to_string()),
                        });
                    } else if let Some(dst) = live.layers.get(&tl_raw.to_lowercase()) {
                        if dst.is_locked {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::LayerLocked,
                                operation_index: op_idx,
                                message: format!("Merge destination layer '{}' is locked.", dst.name),
                                handle: None,
                                layer: Some(dst.name.clone()),
                            });
                        }
                        if dst.is_xref_dependent {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::XrefReadOnly,
                                operation_index: op_idx,
                                message: format!("Merge destination layer '{}' is Xref-dependent.", dst.name),
                                handle: None,
                                layer: Some(dst.name.clone()),
                            });
                        }
                    } else {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Merge destination layer '{}' does not exist.", tl_raw),
                            handle: None,
                            layer: Some(tl_raw.to_string()),
                        });
                    }
                }
            }
            LayerMutationAction::Purge => {
                if trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints") {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Protected AutoCAD layer '{}' cannot be purged.", trimmed),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
                if let Some(ex) = existing {
                    if ex.is_xref_dependent {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::XrefReadOnly,
                            operation_index: op_idx,
                            message: format!("Layer '{}' is Xref-dependent and cannot be purged.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                    if ex.is_locked {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::LayerLocked,
                            operation_index: op_idx,
                            message: format!("Layer '{}' is locked and cannot be purged.", ex.name),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                    if ex.entity_count > 0 {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Layer '{}' still contains {} entity(ies) and cannot be purged (merge first).", ex.name, ex.entity_count),
                            handle: None,
                            layer: Some(ex.name.clone()),
                        });
                    }
                } else {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!("Layer '{}' does not exist and cannot be purged.", l.name),
                        handle: None,
                        layer: Some(l.name.clone()),
                    });
                }
            }
        }
    }
    if l.action == LayerMutationAction::Merge {
        if trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints") {
            if ctx.is_none() {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidParameters,
                    operation_index: op_idx,
                    message: format!("Protected AutoCAD layer '{}' cannot be merged away.", trimmed),
                    handle: None,
                    layer: Some(l.name.clone()),
                });
            }
        }
        if l.target_layer.as_deref().map(str::trim).unwrap_or("").is_empty() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("manage_layers action='merge' for '{}' requires non-empty 'target_layer'.", l.name),
                handle: None,
                layer: Some(l.name.clone()),
            });
        }
    }
    if l.action == LayerMutationAction::Purge && ctx.is_none() && (trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints")) {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("Protected AutoCAD layer '{}' cannot be purged.", trimmed),
            handle: None,
            layer: Some(l.name.clone()),
        });
    }
    if l.action == LayerMutationAction::Rename {
        if trimmed == "0" || trimmed.eq_ignore_ascii_case("defpoints") {
            if ctx.is_none() {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidParameters,
                    operation_index: op_idx,
                    message: format!("Reserved AutoCAD layer '{}' cannot be renamed.", trimmed),
                    handle: None,
                    layer: Some(l.name.clone()),
                });
            }
        }
        match l.new_name.as_deref().map(str::trim) {
            None | Some("") => {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidParameters,
                    operation_index: op_idx,
                    message: format!("manage_layers action='rename' for '{}' requires a non-empty 'new_name'.", l.name),
                    handle: None,
                    layer: Some(l.name.clone()),
                });
            }
            Some(nn) => {
                if nn.len() > 255
                    || nn.chars().any(|c| c.is_control() || invalid_chars.contains(&c))
                    || nn == "0"
                {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: if nn.contains('|') {
                            ErrorCode::XrefReadOnly
                        } else {
                            ErrorCode::InvalidParameters
                        },
                        operation_index: op_idx,
                        message: format!("Invalid target layer new_name '{}'.", nn),
                        handle: None,
                        layer: Some(nn.to_string()),
                    });
                }
            }
        }
    }
}

fn validate_modification(
    m: &EntityModification,
    op_idx: usize,
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
    verified_relocating_handles: &HashSet<String>,
    diags: &mut Vec<ValidationDiagnostic>,
) {
    if !validate_handle_format(&m.handle, op_idx, diags) {
        return;
    }
    check_live_entity_mutable(&m.handle, op_idx, ctx, diags);
    validate_layer_name(m.layer.as_deref(), op_idx, ctx, diags);
    validate_color_index(m.color_index, op_idx, diags);

    let has_any_change = m.layer.is_some()
        || m.color_index.is_some()
        || m.translate.is_some()
        || m.rotate_z_deg.is_some()
        || m.scale_factor.is_some()
        || m.radius.is_some()
        || m.closed.is_some()
        || m.text_content.is_some()
        || m.attributes.as_ref().is_some_and(|a| !a.is_empty())
        || m.move_vertices.as_ref().is_some_and(|v| !v.is_empty())
        || m.set_vertices.is_some()
        || m.set_start_point.is_some()
        || m.set_end_point.is_some()
        || m.table_update.is_some();
    if let Some(attrs) = &m.attributes {
        if attrs.is_empty() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("Modification for handle '{}' specifies empty 'attributes' map.", m.handle),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        } else if attrs.keys().any(|k| k.trim().is_empty()) {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: format!("Modification for handle '{}' contains a blank attribute tag key.", m.handle),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
    }
    if !has_any_change {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!("Modification for handle '{}' specifies no changes.", m.handle),
            handle: Some(m.handle.clone()),
            layer: None,
        });
    }
    if m.move_vertices.is_some() && m.set_vertices.is_some() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!(
                "Modification for handle '{}' cannot specify both move_vertices and set_vertices.",
                m.handle
            ),
            handle: Some(m.handle.clone()),
            layer: None,
        });
    }
    if m.move_vertices.is_some() || m.set_vertices.is_some() {
        if let Some(live) = ctx {
            if let Some(ent) = live.target_entities.get(&m.handle.to_uppercase()) {
                if let EntityGeometry::Polyline { normal, .. } = &ent.geometry {
                    if matches!(
                        classify_ocs_normal(*normal),
                        OcsNormalKind::Tilted | OcsNormalKind::Invalid
                    ) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidGeometry,
                            operation_index: op_idx,
                            message: format!(
                                "Polyline '{}' has tilted/non-planar OCS normal ({:.4}, {:.4}, {:.4}); 2D WCS vertex modification is not supported.",
                                m.handle, normal.x, normal.y, normal.z
                            ),
                            handle: Some(m.handle.clone()),
                            layer: Some(ent.layer.clone()),
                        });
                    }
                }
            }
        }
    }
    if let Some(moves) = &m.move_vertices {
        if moves.is_empty() {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: "move_vertices must not be empty when provided.".to_string(),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
        for (i, mv) in moves.iter().enumerate() {
            validate_point(
                Point3D::xy(mv.x, mv.y),
                &format!("modify.move_vertices[{i}]"),
                op_idx,
                policy,
                diags,
            );
            if let Some(b) = mv.bulge {
                if !b.is_finite() {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidGeometry,
                        operation_index: op_idx,
                        message: format!("modify.move_vertices[{i}].bulge must be finite."),
                        handle: Some(m.handle.clone()),
                        layer: None,
                    });
                }
            }
        }
    }
    if let Some(verts) = &m.set_vertices {
        if verts.len() < 2 || verts.len() > policy.max_polyline_vertices {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!(
                    "modify.set_vertices requires 2..={} vertices (got {}).",
                    policy.max_polyline_vertices,
                    verts.len()
                ),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
        for (i, v) in verts.iter().enumerate() {
            validate_point(
                Point3D::xy(v.x, v.y),
                &format!("modify.set_vertices[{i}]"),
                op_idx,
                policy,
                diags,
            );
            if !v.bulge.is_finite() {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidGeometry,
                    operation_index: op_idx,
                    message: format!("modify.set_vertices[{i}].bulge must be finite."),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
    }
    if let Some(sp) = m.set_start_point {
        validate_point(sp, "modify.set_start_point", op_idx, policy, diags);
    }
    if let Some(ep) = m.set_end_point {
        validate_point(ep, "modify.set_end_point", op_idx, policy, diags);
    }
    if let Some(delta) = m.translate {
        validate_point(delta, "modify.translate", op_idx, policy, diags);
    }
    if let Some(pivot) = m.pivot {
        validate_point(pivot, "modify.pivot", op_idx, policy, diags);
    }
    if let Some(rot) = m.rotate_z_deg {
        if !rot.is_finite() || !(-360.0..=360.0).contains(&rot) {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: "rotate_z_deg must be finite and within [-360, 360].".to_string(),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
    }
    if let Some(scale) = m.scale_factor {
        if !scale.is_finite() || scale <= DEFAULT_EPSILON || scale > 1e5 {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidParameters,
                operation_index: op_idx,
                message: "scale_factor must be finite, > 0, and <= 100000.".to_string(),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
    }
    if let Some(radius) = m.radius {
        if !radius.is_finite() || radius < policy.min_circle_radius {
            diags.push(ValidationDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: ErrorCode::InvalidGeometry,
                operation_index: op_idx,
                message: format!("Modified radius ({radius}) must be finite and positive."),
                handle: Some(m.handle.clone()),
                layer: None,
            });
        }
    }
    if let Some(tu) = &m.table_update {
        if let Some(headers) = &tu.headers {
            if headers.is_empty() || headers.len() > 32 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidParameters,
                    operation_index: op_idx,
                    message: format!("modify.table_update.headers must have 1..=32 columns (got {}).", headers.len()),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
        if let Some(rows) = &tu.rows {
            if rows.len() > 500 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidParameters,
                    operation_index: op_idx,
                    message: format!("modify.table_update.rows exceeds limit of 500 rows (got {}).", rows.len()),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
        if let Some(rh) = tu.row_height {
            if !rh.is_finite() || rh <= 1e-4 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidGeometry,
                    operation_index: op_idx,
                    message: format!("modify.table_update.row_height ({rh}) must be finite and > 0.0001."),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
        if let Some(cw) = tu.column_width {
            if !cw.is_finite() || cw <= 1e-4 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidGeometry,
                    operation_index: op_idx,
                    message: format!("modify.table_update.column_width ({cw}) must be finite and > 0.0001."),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
        if let Some(cws) = &tu.column_widths {
            for (i, &w) in cws.iter().enumerate() {
                if !w.is_finite() || w <= 1e-4 {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidGeometry,
                        operation_index: op_idx,
                        message: format!("modify.table_update.column_widths[{i}] ({w}) must be finite and > 0.0001."),
                        handle: Some(m.handle.clone()),
                        layer: None,
                    });
                }
            }
        }
        if let Some(th) = tu.text_height {
            if !th.is_finite() || th <= 1e-4 {
                diags.push(ValidationDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: ErrorCode::InvalidGeometry,
                    operation_index: op_idx,
                    message: format!("modify.table_update.text_height ({th}) must be finite and > 0.0001."),
                    handle: Some(m.handle.clone()),
                    layer: None,
                });
            }
        }
    }
    // P0.1: Mandatory placement_guard whenever modifying a Table in a way that can change its bounding box
    let is_known_table = ctx.is_some_and(|live| {
        live.target_entities
            .get(&m.handle.to_uppercase())
            .is_some_and(|e| e.entity_type == project_schema::EntityKind::Table)
    });
    let table_bounds_may_change = m.table_update.is_some()
        || (is_known_table
            && (m.translate.is_some() || m.rotate_z_deg.is_some() || m.scale_factor.is_some()));
    if table_bounds_may_change && m.placement_guard.is_none() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: op_idx,
            message: format!(
                "P0.1: Modifying table '{}' (move/resize/rotate/table_update) can change its bounds and requires a verified `placement_guard`. Run `plan_object_placement` preview first.",
                m.handle
            ),
            handle: Some(m.handle.clone()),
            layer: None,
        });
    }
    if let Some(guard) = &m.placement_guard {
        validate_placement_guard(
            guard,
            "modify.placement_guard",
            op_idx,
            policy,
            Some(verified_relocating_handles),
            diags,
        );
    }
}

/// Validate a batch of typed CAD operations against policy and optional live AutoCAD state.
pub fn validate_operations(
    operations: &[CadOperation],
    policy: &ValidationPolicy,
    ctx: Option<&LiveValidationContext>,
) -> ValidationReport {
    let mut diags = Vec::new();

    if policy.permission_mode == PermissionMode::ReadOnly {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::PermissionDenied,
            operation_index: 0,
            message: "Server is running in read_only permission mode; mutations are disabled."
                .to_string(),
            handle: None,
            layer: None,
        });
        return ValidationReport::from_diagnostics(diags);
    }

    if operations.is_empty() {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: 0,
            message: "Operation list must not be empty.".to_string(),
            handle: None,
            layer: None,
        });
        return ValidationReport::from_diagnostics(diags);
    }

    if operations.len() > policy.max_operations_per_plan {
        diags.push(ValidationDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: ErrorCode::InvalidParameters,
            operation_index: 0,
            message: format!(
                "Operation count ({}) exceeds limit ({}).",
                operations.len(),
                policy.max_operations_per_plan
            ),
            handle: None,
            layer: None,
        });
    }

    for (op_idx, op) in operations.iter().enumerate() {
        match op {
            CadOperation::CreateLines { lines } => {
                if lines.is_empty() || lines.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_lines requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            lines.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for line in lines {
                    validate_line(line, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreatePolylines { polylines } => {
                if polylines.is_empty() || polylines.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_polylines requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            polylines.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for poly in polylines {
                    validate_polyline(poly, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateCircles { circles } => {
                if circles.is_empty() || circles.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_circles requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            circles.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for circle in circles {
                    validate_circle(circle, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateArcs { arcs } => {
                if arcs.is_empty() || arcs.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_arcs requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            arcs.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for arc in arcs {
                    validate_arc(arc, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateSplines { splines } => {
                if splines.is_empty() || splines.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_splines requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            splines.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for spline in splines {
                    validate_spline(spline, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateTexts { texts } => {
                if texts.is_empty() || texts.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_texts requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            texts.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for t in texts {
                    validate_text(t, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateMTexts { mtexts } => {
                if mtexts.is_empty() || mtexts.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_mtexts requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            mtexts.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for t in mtexts {
                    validate_mtext(t, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateMLeaders { mleaders } => {
                if mleaders.is_empty() || mleaders.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_mleaders requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            mleaders.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for ml in mleaders {
                    validate_mleader(ml, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateHatches { hatches } => {
                if hatches.is_empty() || hatches.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_hatches requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            hatches.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for h in hatches {
                    validate_hatch(h, op_idx, ctx, &mut diags);
                }
            }
            CadOperation::CreateDimensions { dimensions } => {
                if dimensions.is_empty() || dimensions.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_dimensions requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            dimensions.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for d in dimensions {
                    validate_dimension(d, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateTables { tables } => {
                if tables.is_empty() || tables.len() > 25 {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_tables requires 1..=25 tables per operation (got {}).",
                            tables.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for t in tables {
                    validate_table(t, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::InsertBlocks { blocks } => {
                if blocks.is_empty() || blocks.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "insert_blocks requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            blocks.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for b in blocks {
                    validate_block_insert(b, op_idx, policy, ctx, &mut diags);
                }
            }
            CadOperation::CreateBlockDefinition { block } => {
                if let Err(msg) = is_valid_block_symbol_name(&block.name) {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: msg,
                        handle: None,
                        layer: None,
                    });
                } else if let Some(live) = ctx {
                    let key = block.name.trim().to_lowercase();
                    if live.blocks.contains_key(&key) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!(
                                "Block definition '{}' already exists; duplicate block names are rejected (overwriting is not allowed).",
                                block.name.trim()
                            ),
                            handle: None,
                            layer: None,
                        });
                    }
                }

                validate_point(block.base_point, "create_block.base_point", op_idx, policy, &mut diags);
                validate_attribute_definitions(&block.attribute_definitions, op_idx, policy, ctx, &mut diags);
                validate_layer_name(block.reference_layer.as_deref(), op_idx, ctx, &mut diags);

                if block.source_handles.is_empty() || block.source_handles.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "create_block_definition requires 1..={} source_handles in ModelSpace (got {}).",
                            policy.max_entities_per_operation,
                            block.source_handles.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                let mut seen = HashSet::new();
                for raw_h in &block.source_handles {
                    if !validate_handle_format(raw_h, op_idx, &mut diags) {
                        continue;
                    }
                    let key = raw_h.trim().to_uppercase();
                    if !seen.insert(key.clone()) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Duplicate source handle '{}' in create_block_definition.", raw_h),
                            handle: Some(raw_h.clone()),
                            layer: None,
                        });
                        continue;
                    }
                    if let Some(live) = ctx {
                        match live.target_entities.get(&key) {
                            None => diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::HandleNotFound,
                                operation_index: op_idx,
                                message: format!("Source handle '{}' not found.", raw_h),
                                handle: Some(raw_h.clone()),
                                layer: None,
                            }),
                            Some(ent) if ent.is_from_xref => diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::XrefReadOnly,
                                operation_index: op_idx,
                                message: format!("Source handle '{}' belongs to an Xref.", raw_h),
                                handle: Some(raw_h.clone()),
                                layer: Some(ent.layer.clone()),
                            }),
                            Some(ent) if ent.space != DrawingSpace::ModelSpace => {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::UnsupportedSpace,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Source handle '{}' is in {:?}; only ModelSpace entities are supported.",
                                        raw_h, ent.space
                                    ),
                                    handle: Some(raw_h.clone()),
                                    layer: Some(ent.layer.clone()),
                                });
                            }
                            Some(ent) => {
                                if block.replace_source_with_reference && ent.is_on_locked_layer {
                                    diags.push(ValidationDiagnostic {
                                        severity: DiagnosticSeverity::Error,
                                        code: ErrorCode::LayerLocked,
                                        operation_index: op_idx,
                                        message: format!(
                                            "Source handle '{}' is on locked layer '{}' and cannot be replaced.",
                                            raw_h, ent.layer
                                        ),
                                        handle: Some(raw_h.clone()),
                                        layer: Some(ent.layer.clone()),
                                    });
                                }
                                if let EntityGeometry::BlockReference { block_name, .. } = &ent.geometry {
                                    if let Some(ref_b) = live.blocks.get(&block_name.trim().to_lowercase()) {
                                        if ref_b.is_from_xref || ref_b.is_overlay_xref {
                                            diags.push(ValidationDiagnostic {
                                                severity: DiagnosticSeverity::Error,
                                                code: ErrorCode::XrefReadOnly,
                                                operation_index: op_idx,
                                                message: format!(
                                                    "Source handle '{}' references Xref block '{}'.",
                                                    raw_h, block_name
                                                ),
                                                handle: Some(raw_h.clone()),
                                                layer: Some(ent.layer.clone()),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            CadOperation::ImportBlockFromDwg { import } => {
                let path = import.source_dwg_path.trim();
                let lower = path.to_ascii_lowercase();
                if path.is_empty() || (!lower.ends_with(".dwg") && !lower.ends_with(".dwt")) {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: "import_block_from_dwg requires 'source_dwg_path' ending in .dwg or .dwt.".into(),
                        handle: None,
                        layer: None,
                    });
                }
                if import.block_names.is_empty() || import.block_names.len() > 20 {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "import_block_from_dwg requires 1..=20 block_names (got {}).",
                            import.block_names.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                let pfx = import.prefix.as_deref().unwrap_or("").trim();
                let mut seen_targets = HashSet::new();
                for raw in &import.block_names {
                    let src = raw.trim();
                    if src.is_empty() || src.starts_with('*') {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Invalid source block name '{raw}' in import_block_from_dwg."),
                            handle: None,
                            layer: None,
                        });
                        continue;
                    }
                    let tgt = import
                        .rename_map
                        .get(src)
                        .map(|s| s.trim().to_string())
                        .unwrap_or_else(|| format!("{pfx}{src}"));
                    if let Err(msg) = is_valid_block_symbol_name(&tgt) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: msg,
                            handle: None,
                            layer: None,
                        });
                        continue;
                    }
                    if !seen_targets.insert(tgt.to_lowercase()) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Duplicate target block name '{tgt}' in import_block_from_dwg."),
                            handle: None,
                            layer: None,
                        });
                    } else if !import.skip_existing {
                        if let Some(live) = ctx {
                            if live.blocks.contains_key(&tgt.to_lowercase()) {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::InvalidParameters,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Target block '{tgt}' already exists in active drawing; pass skip_existing=true or rename_map/prefix."
                                    ),
                                    handle: None,
                                    layer: None,
                                });
                            }
                        }
                    }
                }
            }
            CadOperation::EditBlockDefinition { block } => {
                let target_name = block.name.trim();
                if target_name.is_empty() {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: "edit_block_definition requires a non-empty block name.".to_string(),
                        handle: None,
                        layer: None,
                    });
                }
                if block.new_name.is_none()
                    && block.description.is_none()
                    && block.replacement_handles.is_none()
                    && block.attribute_definitions.is_none()
                {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: "edit_block_definition requires at least one of new_name, description, replacement_handles, or attribute_definitions.".to_string(),
                        handle: None,
                        layer: None,
                    });
                }

                let target_lower = target_name.to_lowercase();
                if target_name.starts_with('*') {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "Block '{}' is an anonymous/layout block (starts with '*') and cannot be edited.",
                            target_name
                        ),
                        handle: None,
                        layer: None,
                    });
                } else if let Some(live) = ctx {
                    match live.blocks.get(&target_lower) {
                        None => diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::HandleNotFound,
                            operation_index: op_idx,
                            message: format!("Block definition '{}' was not found.", target_name),
                            handle: None,
                            layer: None,
                        }),
                        Some(binfo) => {
                            if binfo.is_from_xref || binfo.is_overlay_xref {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::XrefReadOnly,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Block '{}' is an external reference (Xref) and cannot be edited.",
                                        binfo.name
                                    ),
                                    handle: None,
                                    layer: None,
                                });
                            }
                            if binfo.is_anonymous {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::InvalidParameters,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Block '{}' is an anonymous block and cannot be edited.",
                                        binfo.name
                                    ),
                                    handle: None,
                                    layer: None,
                                });
                            }
                            if binfo.is_layout {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::UnsupportedSpace,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Block '{}' is a layout block (ModelSpace/PaperSpace) and cannot be edited.",
                                        binfo.name
                                    ),
                                    handle: None,
                                    layer: None,
                                });
                            }
                            if binfo.is_dynamic {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::InvalidParameters,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Block '{}' is a dynamic block; editing dynamic blocks is out of scope.",
                                        binfo.name
                                    ),
                                    handle: None,
                                    layer: None,
                                });
                            }
                        }
                    }
                }

                if let Some(nn) = &block.new_name {
                    if let Err(msg) = is_valid_block_symbol_name(nn) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Invalid new_name: {msg}"),
                            handle: None,
                            layer: None,
                        });
                    } else if let Some(live) = ctx {
                        let nn_lower = nn.trim().to_lowercase();
                        if nn_lower != target_lower && live.blocks.contains_key(&nn_lower) {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: format!(
                                    "Cannot rename block '{}' to '{}': target block name already exists.",
                                    target_name,
                                    nn.trim()
                                ),
                                handle: None,
                                layer: None,
                            });
                        }
                    }
                }

                if block.replacement_handles.is_some() && block.base_point.is_none() {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: "edit_block_definition requires explicit 'base_point' when 'replacement_handles' is provided (never defaults silently to (0,0,0)).".to_string(),
                        handle: None,
                        layer: None,
                    });
                }
                if let Some(bp) = block.base_point {
                    validate_point(bp, "edit_block.base_point", op_idx, policy, &mut diags);
                }
                if let Some(defs) = &block.attribute_definitions {
                    validate_attribute_definitions(defs, op_idx, policy, ctx, &mut diags);
                    if let Some(live) = ctx {
                        if let Some(binfo) = live.blocks.get(&target_lower) {
                            let existing_set: HashSet<String> = binfo
                                .attribute_tags
                                .iter()
                                .map(|t| t.trim().to_uppercase())
                                .collect();
                            let added_tags: Vec<String> = defs
                                .iter()
                                .map(|d| d.tag.trim().to_string())
                                .filter(|t| !t.is_empty() && !existing_set.contains(&t.to_uppercase()))
                                .collect();
                            if !added_tags.is_empty() && !binfo.locked_layer_reference_handles.is_empty() {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Warning,
                                    code: ErrorCode::LayerLocked,
                                    operation_index: op_idx,
                                    message: format!(
                                        "Skipping attribute sync for newly added tag(s) [{}] on {} BlockReference(s) residing on locked layer(s): [{}]. Unlock those layer(s) to sync new attributes.",
                                        added_tags.join(", "),
                                        binfo.locked_layer_reference_handles.len(),
                                        binfo.locked_layer_reference_handles.join(", ")
                                    ),
                                    handle: binfo.locked_layer_reference_handles.first().cloned(),
                                    layer: None,
                                });
                            }
                        }
                    }
                }
                if let Some(handles) = &block.replacement_handles {
                    if handles.is_empty() || handles.len() > policy.max_entities_per_operation {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!(
                                "edit_block_definition replacement_handles requires 1..={} ModelSpace handles (got {}).",
                                policy.max_entities_per_operation,
                                handles.len()
                            ),
                            handle: None,
                            layer: None,
                        });
                    }
                    let mut seen = HashSet::new();
                    for raw_h in handles {
                        if !validate_handle_format(raw_h, op_idx, &mut diags) {
                            continue;
                        }
                        let key = raw_h.trim().to_uppercase();
                        if !seen.insert(key.clone()) {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: format!(
                                    "Duplicate replacement handle '{}' in edit_block_definition.",
                                    raw_h
                                ),
                                handle: Some(raw_h.clone()),
                                layer: None,
                            });
                            continue;
                        }
                        if let Some(live) = ctx {
                            match live.target_entities.get(&key) {
                                None => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::HandleNotFound,
                                    operation_index: op_idx,
                                    message: format!("Replacement handle '{}' not found.", raw_h),
                                    handle: Some(raw_h.clone()),
                                    layer: None,
                                }),
                                Some(ent) if ent.is_from_xref => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::XrefReadOnly,
                                    operation_index: op_idx,
                                    message: format!("Replacement handle '{}' belongs to an Xref.", raw_h),
                                    handle: Some(raw_h.clone()),
                                    layer: Some(ent.layer.clone()),
                                }),
                                Some(ent) if ent.space != DrawingSpace::ModelSpace => {
                                    diags.push(ValidationDiagnostic {
                                        severity: DiagnosticSeverity::Error,
                                        code: ErrorCode::UnsupportedSpace,
                                        operation_index: op_idx,
                                        message: format!(
                                            "Replacement handle '{}' is in {:?}; only ModelSpace entities are supported.",
                                            raw_h, ent.space
                                        ),
                                        handle: Some(raw_h.clone()),
                                        layer: Some(ent.layer.clone()),
                                    });
                                }
                                Some(ent) => {
                                    if let EntityGeometry::BlockReference { block_name, .. } =
                                        &ent.geometry
                                    {
                                        let ref_lower = block_name.trim().to_lowercase();
                                        if let Some(ref_b) = live.blocks.get(&ref_lower) {
                                            if ref_b.is_from_xref || ref_b.is_overlay_xref {
                                                diags.push(ValidationDiagnostic {
                                                    severity: DiagnosticSeverity::Error,
                                                    code: ErrorCode::XrefReadOnly,
                                                    operation_index: op_idx,
                                                    message: format!(
                                                        "Replacement handle '{}' references Xref block '{}'.",
                                                        raw_h, block_name
                                                    ),
                                                    handle: Some(raw_h.clone()),
                                                    layer: Some(ent.layer.clone()),
                                                });
                                            }
                                        }
                                        let new_lower = block
                                            .new_name
                                            .as_deref()
                                            .map(|n| n.trim().to_lowercase());
                                        if ref_lower == target_lower
                                            || new_lower.as_deref() == Some(ref_lower.as_str())
                                        {
                                            diags.push(ValidationDiagnostic {
                                                severity: DiagnosticSeverity::Error,
                                                code: ErrorCode::InvalidParameters,
                                                operation_index: op_idx,
                                                message: format!(
                                                    "Block '{}' cannot contain itself (replacement handle '{}' inserts '{}').",
                                                    target_name, raw_h, block_name
                                                ),
                                                handle: Some(raw_h.clone()),
                                                layer: None,
                                            });
                                        } else if let Some(cycle_path) =
                                            block_graph_reaches(&live.blocks, &ref_lower, &target_lower)
                                        {
                                            diags.push(ValidationDiagnostic {
                                                severity: DiagnosticSeverity::Error,
                                                code: ErrorCode::InvalidParameters,
                                                operation_index: op_idx,
                                                message: format!(
                                                    "Block '{}' cannot contain itself transitively (replacement handle '{}' forms cycle: {} -> {}).",
                                                    target_name,
                                                    raw_h,
                                                    target_name,
                                                    cycle_path.join(" -> ")
                                                ),
                                                handle: Some(raw_h.clone()),
                                                layer: None,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            CadOperation::ManageLayers { layers } => {
                if layers.is_empty() || layers.len() > 50 {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "manage_layers requires 1..=50 layer mutations (got {}).",
                            layers.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for l in layers {
                    validate_layer_mutation(l, op_idx, ctx, &mut diags);
                }
            }
            CadOperation::CopyEntities { copies } => {
                if copies.is_empty() || copies.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "copy_entities requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            copies.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for c in copies {
                    if validate_handle_format(&c.handle, op_idx, &mut diags) {
                        if let Some(live) = ctx {
                            match live.target_entities.get(&c.handle.to_uppercase()) {
                                None => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::HandleNotFound,
                                    operation_index: op_idx,
                                    message: format!("Copy source handle '{}' not found.", c.handle),
                                    handle: Some(c.handle.clone()),
                                    layer: None,
                                }),
                                Some(ent) if ent.is_from_xref => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::XrefReadOnly,
                                    operation_index: op_idx,
                                    message: format!("Copy source handle '{}' belongs to an Xref.", c.handle),
                                    handle: Some(c.handle.clone()),
                                    layer: Some(ent.layer.clone()),
                                }),
                                Some(_) => {}
                            }
                        }
                    }
                    validate_point(c.displacement, "copy.displacement", op_idx, policy, &mut diags);
                    if c.copy_count == 0 || c.copy_count > 20 {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("copy_count ({}) must be between 1 and 20.", c.copy_count),
                            handle: Some(c.handle.clone()),
                            layer: None,
                        });
                    }
                    validate_layer_name(c.target_layer.as_deref(), op_idx, ctx, &mut diags);
                }
            }
            CadOperation::MirrorEntities { mirrors } => {
                if mirrors.is_empty() || mirrors.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "mirror_entities requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            mirrors.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                for m in mirrors {
                    if validate_handle_format(&m.handle, op_idx, &mut diags) {
                        if m.erase_source {
                            check_live_entity_mutable(&m.handle, op_idx, ctx, &mut diags);
                        } else if let Some(live) = ctx {
                            match live.target_entities.get(&m.handle.to_uppercase()) {
                                None => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::HandleNotFound,
                                    operation_index: op_idx,
                                    message: format!("Mirror source handle '{}' not found.", m.handle),
                                    handle: Some(m.handle.clone()),
                                    layer: None,
                                }),
                                Some(ent) if ent.is_from_xref => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::XrefReadOnly,
                                    operation_index: op_idx,
                                    message: format!("Mirror source handle '{}' belongs to an Xref.", m.handle),
                                    handle: Some(m.handle.clone()),
                                    layer: Some(ent.layer.clone()),
                                }),
                                Some(_) => {}
                            }
                        }
                    }
                    validate_point(m.axis_point1, "mirror.axis_point1", op_idx, policy, &mut diags);
                    validate_point(m.axis_point2, "mirror.axis_point2", op_idx, policy, &mut diags);
                    if m.axis_point1.is_finite()
                        && m.axis_point2.is_finite()
                        && distance_2d(m.axis_point1, m.axis_point2) < policy.min_line_length
                    {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidGeometry,
                            operation_index: op_idx,
                            message: "mirror axis_point1 and axis_point2 must have distinct XY coordinates."
                                .to_string(),
                            handle: Some(m.handle.clone()),
                            layer: None,
                        });
                    }
                    validate_layer_name(m.target_layer.as_deref(), op_idx, ctx, &mut diags);
                }
            }
            CadOperation::ArrayEntities { array } => {
                if array.handles.is_empty() {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: "array_entities requires at least 1 source handle.".to_string(),
                        handle: None,
                        layer: None,
                    });
                }

                let mut seen_handles = HashSet::new();
                for raw_h in &array.handles {
                    if validate_handle_format(raw_h, op_idx, &mut diags) {
                        let key = raw_h.trim().to_uppercase();
                        if !seen_handles.insert(key.clone()) {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: format!("Duplicate source handle '{}' in array_entities.", raw_h),
                                handle: Some(raw_h.clone()),
                                layer: None,
                            });
                            continue;
                        }
                        if let Some(live) = ctx {
                            match live.target_entities.get(&key) {
                                None => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::HandleNotFound,
                                    operation_index: op_idx,
                                    message: format!("Array source handle '{}' not found.", raw_h),
                                    handle: Some(raw_h.clone()),
                                    layer: None,
                                }),
                                Some(ent) if ent.is_from_xref => diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::XrefReadOnly,
                                    operation_index: op_idx,
                                    message: format!("Array source handle '{}' belongs to an Xref.", raw_h),
                                    handle: Some(raw_h.clone()),
                                    layer: Some(ent.layer.clone()),
                                }),
                                Some(ent) if ent.space != DrawingSpace::ModelSpace => {
                                    diags.push(ValidationDiagnostic {
                                        severity: DiagnosticSeverity::Error,
                                        code: ErrorCode::UnsupportedSpace,
                                        operation_index: op_idx,
                                        message: format!(
                                            "Array source handle '{}' is in {:?}; only ModelSpace entities are supported.",
                                            raw_h, ent.space
                                        ),
                                        handle: Some(raw_h.clone()),
                                        layer: Some(ent.layer.clone()),
                                    });
                                }
                                Some(ent) if ent.is_on_locked_layer => {
                                    diags.push(ValidationDiagnostic {
                                        severity: DiagnosticSeverity::Error,
                                        code: ErrorCode::LayerLocked,
                                        operation_index: op_idx,
                                        message: format!(
                                            "Array source handle '{}' is on locked layer '{}'.",
                                            raw_h, ent.layer
                                        ),
                                        handle: Some(raw_h.clone()),
                                        layer: Some(ent.layer.clone()),
                                    });
                                }
                                Some(_) => {}
                            }
                        }
                    }
                }

                match &array.pattern {
                    ArrayPattern::Rectangular {
                        rows,
                        columns,
                        row_spacing,
                        column_spacing,
                        grid_angle_deg,
                    } => {
                        if *rows == 0 || *columns == 0 {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: format!(
                                    "Rectangular array rows ({rows}) and columns ({columns}) must both be >= 1."
                                ),
                                handle: None,
                                layer: None,
                            });
                        } else if (*rows as u64).saturating_mul(*columns as u64) < 2 {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: "Rectangular array must create at least 1 copy (rows * columns >= 2)."
                                    .to_string(),
                                handle: None,
                                layer: None,
                            });
                        }
                        if !row_spacing.is_finite()
                            || !column_spacing.is_finite()
                            || !grid_angle_deg.is_finite()
                        {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidGeometry,
                                operation_index: op_idx,
                                message: "Rectangular array spacing and grid_angle_deg must be finite numbers."
                                    .to_string(),
                                handle: None,
                                layer: None,
                            });
                        } else {
                            if *rows > 1 && row_spacing.abs() < 1e-9 {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::InvalidGeometry,
                                    operation_index: op_idx,
                                    message: "row_spacing must be non-zero when rows > 1.".to_string(),
                                    handle: None,
                                    layer: None,
                                });
                            }
                            if *columns > 1 && column_spacing.abs() < 1e-9 {
                                diags.push(ValidationDiagnostic {
                                    severity: DiagnosticSeverity::Error,
                                    code: ErrorCode::InvalidGeometry,
                                    operation_index: op_idx,
                                    message: "column_spacing must be non-zero when columns > 1."
                                        .to_string(),
                                    handle: None,
                                    layer: None,
                                });
                            }
                        }
                    }
                    ArrayPattern::Polar {
                        center,
                        count,
                        fill_angle_deg,
                        base_point,
                        ..
                    } => {
                        validate_point(*center, "array.polar.center", op_idx, policy, &mut diags);
                        if let Some(bp) = base_point {
                            validate_point(*bp, "array.polar.base_point", op_idx, policy, &mut diags);
                        }
                        if *count < 2 {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidParameters,
                                operation_index: op_idx,
                                message: format!(
                                    "Polar array count ({count}, including original) must be >= 2."
                                ),
                                handle: None,
                                layer: None,
                            });
                        }
                        if !fill_angle_deg.is_finite()
                            || fill_angle_deg.abs() <= 1e-6
                            || fill_angle_deg.abs() > 360.0 + 1e-6
                        {
                            diags.push(ValidationDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: ErrorCode::InvalidGeometry,
                                operation_index: op_idx,
                                message: format!(
                                    "Polar array fill_angle_deg ({fill_angle_deg}) must be finite, non-zero, and within [-360, 360]."
                                ),
                                handle: None,
                                layer: None,
                            });
                        }
                    }
                }

                match array.total_copy_count() {
                    None => {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!(
                                "array_entities copy count overflowed or exceeded hard limit of {} copies per call (requests are never truncated).",
                                MAX_ARRAY_COPIES_PER_CALL
                            ),
                            handle: None,
                            layer: None,
                        });
                    }
                    Some(total_copies) if total_copies > MAX_ARRAY_COPIES_PER_CALL => {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!(
                                "array_entities would create {} copies, exceeding the hard limit of {} copies per call (requests are never truncated).",
                                total_copies, MAX_ARRAY_COPIES_PER_CALL
                            ),
                            handle: None,
                            layer: None,
                        });
                    }
                    Some(_) => {}
                }

                validate_layer_name(array.target_layer.as_deref(), op_idx, ctx, &mut diags);
            }
            CadOperation::ModifyEntities { modifications } => {
                if modifications.is_empty()
                    || modifications.len() > policy.max_entities_per_operation
                {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "modify_entities requires 1..={} items (got {}).",
                            policy.max_entities_per_operation,
                            modifications.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                let verified_relocating_handles: HashSet<String> = modifications
                    .iter()
                    .filter(|m| {
                        m.translate.is_some()
                            || m.rotate_z_deg.is_some()
                            || m.scale_factor.is_some()
                            || m.table_update.is_some()
                    })
                    .map(|m| m.handle.trim().to_uppercase())
                    .collect();
                for m in modifications {
                    validate_modification(
                        m,
                        op_idx,
                        policy,
                        ctx,
                        &verified_relocating_handles,
                        &mut diags,
                    );
                }
            }
            CadOperation::DeleteEntities { handles } => {
                if handles.is_empty() || handles.len() > policy.max_entities_per_operation {
                    diags.push(ValidationDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: ErrorCode::InvalidParameters,
                        operation_index: op_idx,
                        message: format!(
                            "delete_entities requires 1..={} handles (got {}).",
                            policy.max_entities_per_operation,
                            handles.len()
                        ),
                        handle: None,
                        layer: None,
                    });
                }
                let mut seen = HashSet::new();
                for h in handles {
                    if !validate_handle_format(h, op_idx, &mut diags) {
                        continue;
                    }
                    let upper = h.to_uppercase();
                    if !seen.insert(upper) {
                        diags.push(ValidationDiagnostic {
                            severity: DiagnosticSeverity::Warning,
                            code: ErrorCode::InvalidParameters,
                            operation_index: op_idx,
                            message: format!("Duplicate handle '{h}' in delete_entities batch."),
                            handle: Some(h.clone()),
                            layer: None,
                        });
                    }
                    check_live_entity_mutable(h, op_idx, ctx, &mut diags);
                }
            }
        }
    }

    ValidationReport::from_diagnostics(diags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::{EntityGeometry, EntityKind};
    use std::collections::BTreeMap;

    #[test]
    fn rejects_zero_length_and_nan_lines() {
        let ops = vec![CadOperation::CreateLines {
            lines: vec![
                LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::ORIGIN,
                    layer: None,
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::new(f64::NAN, 0.0, 0.0),
                    end: Point3D::xy(100.0, 0.0),
                    layer: None,
                    color_index: None,
                },
            ],
        }];
        let report = validate_operations(&ops, &ValidationPolicy::default(), None);
        assert!(!report.valid);
        assert!(report.error_count >= 2);
    }

    #[test]
    fn rejects_locked_layer_and_xref_mutations() {
        let mut ctx = LiveValidationContext::default();
        ctx.layers.insert(
            "a-wall-locked".into(),
            LayerInfo {
                name: "A-WALL-LOCKED".into(),
                color_index: 7,
                linetype: "Continuous".into(),
                lineweight: -3,
                is_off: false,
                is_frozen: false,
                is_locked: true,
                is_plottable: true,
                is_xref_dependent: false,
                entity_count: 1,
            },
        );
        ctx.target_entities.insert(
            "AB12".into(),
            CadEntity {
                handle: "AB12".into(),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Line,
                layer: "A-WALL-LOCKED".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: true,
                bounds: None,
                geometry: EntityGeometry::Line {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(100.0, 0.0),
                },
                source_entity_handle: None,
                parent_block_handle: None,
                parent_block_name: None,
                block_instance_path: vec![],
                block_name_path: vec![],
                block_depth: None,
                metadata: BTreeMap::new(),
            },
        );
        ctx.target_entities.insert(
            "EF99".into(),
            CadEntity {
                handle: "EF99".into(),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Line,
                layer: "XREF|A-GRID".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: true,
                is_on_locked_layer: false,
                bounds: None,
                geometry: EntityGeometry::Line {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(100.0, 0.0),
                },
                source_entity_handle: None,
                parent_block_handle: None,
                parent_block_name: None,
                block_instance_path: vec![],
                block_name_path: vec![],
                block_depth: None,
                metadata: BTreeMap::new(),
            },
        );

        let ops = vec![CadOperation::DeleteEntities {
            handles: vec!["AB12".into(), "EF99".into()],
        }];
        let report = validate_operations(&ops, &ValidationPolicy::default(), Some(&ctx));
        assert!(!report.valid);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == ErrorCode::LayerLocked));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == ErrorCode::XrefReadOnly));
    }

    #[test]
    fn rejects_mutations_in_read_only_mode() {
        let policy = ValidationPolicy {
            permission_mode: PermissionMode::ReadOnly,
            ..Default::default()
        };
        let ops = vec![CadOperation::CreateCircles {
            circles: vec![CircleSpec {
                center: Point3D::ORIGIN,
                radius: 50.0,
                layer: None,
                color_index: None,
            }],
        }];
        let report = validate_operations(&ops, &policy, None);
        assert!(!report.valid);
        assert_eq!(report.diagnostics[0].code, ErrorCode::PermissionDenied);
    }
}
