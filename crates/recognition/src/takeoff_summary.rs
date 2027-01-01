//! Read-Only Source-Traced Architectural Takeoff Summary Packager.
//!
//! Produces a structured, auditable, per-entity source-traced takeoff payload directly over MCP
//! (usable by ChatGPT, Claude, Antigravity, or downstream Excel exporters) while strictly enforcing
//! BOQ governance:
//!   - `boq_release_allowed = false`, `approved_model = 0` (draft/preliminary until architect sign-off).
//!   - Every row traces back to `drawing_id`, `revision`, `handle`, `block_instance_path`,
//!     `measurement_kind`, and `verification_status`.
//!   - Missing parameters (e.g. wall height, volume, door height) stay `null` — NEVER silently 0!

use crate::model::{
    MeasurementKind, NeedsConfirmationItem, RecognitionReport, TakeoffTablePayload,
    WallOverlapStatus,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffProvenanceSummary {
    pub drawing_id: String,
    pub drawing_revision: String,
    pub source_drawing_name: String,
    pub units: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_cell_mm: Option<f64>,
    pub floor_label: String,
    pub option_label: String,
    /// Explicit scope of this summary: `"full_floor"` or `"filtered_space"`.
    #[serde(default)]
    pub scope_kind: String,
    /// Explicit `space_id` filter when `scope_kind == "filtered_space"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id_filter: Option<String>,
    pub data_truncated: bool,
    /// Explicitly locked `false` — MCP draft takeoff MUST be verified by an architect before BOQ release.
    pub boq_release_allowed: bool,
    /// Explicitly `0` — zero quantities are auto-approved as release BOQ.
    pub approved_model: u32,
    pub total_spaces: usize,
    pub confirmed_eligible_space_count: usize,
    pub pending_review_space_count: usize,
    pub total_openings: usize,
    pub total_walls: usize,
    pub unique_direct_wall_count: usize,
    pub pending_review_wall_count: usize,
    pub total_fixtures: usize,
    pub needs_confirmation_count: usize,
    pub governance_notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffSpaceRow {
    pub space_id: String,
    pub existing_name: Option<String>,
    pub proposed_function: String,
    pub proposed_function_code: String,
    pub space_category: String,
    pub area_m2: f64,
    pub polygon_area_m2: f64,
    pub perimeter_m: f64,
    pub boundary_vertex_count: usize,
    pub boundary_kind: String,
    pub measurement_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_cell_mm: Option<f64>,
    pub boundary_hash: String,
    pub verification_status: String,
    pub needs_confirmation: bool,
    pub drawing_id: String,
    pub revision: String,
    pub anchor_handle: Option<String>,
    pub source_handles: Vec<String>,
    pub adjacent_opening_ids: Vec<String>,
    pub contained_fixture_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffOpeningRow {
    pub opening_id: String,
    pub opening_kind: String,
    pub opening_role: String,
    pub project_mark: Option<String>,
    pub mark_status: String,
    pub operation_type: String,
    pub width_mm: f64,
    pub clear_width_mm: Option<f64>,
    pub frame_depth_mm: Option<f64>,
    pub host_wall_thickness_mm: Option<f64>,
    pub has_closure_line: bool,
    pub adjacent_space_ids: Vec<String>,
    pub measurement_kind: String,
    pub verification_status: String,
    pub drawing_id: String,
    pub revision: String,
    pub handle: String,
    pub source_entity_handle: Option<String>,
    pub block_name: Option<String>,
    pub block_instance_path: Vec<String>,
    pub layer: String,
    pub is_from_xref: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffWallRow {
    pub wall_id: String,
    pub length_mm: f64,
    pub thickness_mm: f64,
    pub footprint_area_m2: f64,
    pub height_mm: Option<f64>,
    pub volume_m3: Option<f64>,
    pub overlap_status: String,
    pub measurement_kind: String,
    pub verification_status: String,
    pub drawing_id: String,
    pub revision: String,
    pub handle: String,
    pub source_entity_handle: Option<String>,
    pub block_instance_path: Vec<String>,
    pub layer: String,
    pub is_from_xref: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffFixtureRow {
    pub fixture_id: String,
    pub category: String,
    pub label: String,
    pub space_id: Option<String>,
    pub measurement_kind: String,
    pub verification_status: String,
    pub drawing_id: String,
    pub revision: String,
    pub handle: String,
    pub block_name: Option<String>,
    pub block_instance_path: Vec<String>,
    pub layer: String,
    pub is_from_xref: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TakeoffSummary {
    pub provenance_summary: TakeoffProvenanceSummary,
    pub spaces: Vec<TakeoffSpaceRow>,
    pub openings: Vec<TakeoffOpeningRow>,
    pub walls: Vec<TakeoffWallRow>,
    pub fixtures: Vec<TakeoffFixtureRow>,
    pub needs_confirmation: Vec<NeedsConfirmationItem>,
    pub autocad_tables: Vec<TakeoffTablePayload>,
}

fn enum_snake<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|j| j.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "unknown".into())
}

pub fn build_takeoff_summary(
    report: &RecognitionReport,
    space_id_filter: Option<&str>,
) -> TakeoffSummary {
    let dwg_id = report.drawing_id.clone();
    let rev = report.drawing_revision.clone();
    let filter_norm = space_id_filter.map(|s| s.trim().to_uppercase());

    let mut spaces_out: Vec<TakeoffSpaceRow> = Vec::new();
    let mut confirmed_sp = 0usize;
    let mut pending_sp = 0usize;
    let mut kept_space_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for sp in &report.spaces {
        if let Some(ref f) = filter_norm {
            if sp.space_id.to_uppercase() != *f {
                continue;
            }
        }
        kept_space_ids.insert(sp.space_id.clone());
        let is_eligible = !sp.needs_confirmation
            && sp.measurement_kind == MeasurementKind::DirectMeasurement;
        if is_eligible {
            confirmed_sp += 1;
        } else {
            pending_sp += 1;
        }
        let sp_grid_cell = sp.grid_cell_mm.or_else(|| {
            if sp.measurement_kind == MeasurementKind::GridEstimate {
                report.grid_cell_mm
            } else {
                None
            }
        });
        let verif_status = if sp.measurement_kind == MeasurementKind::GridEstimate {
            "grid_estimate_pending_boundary_verification".into()
        } else if sp.needs_confirmation {
            "pending_architect_confirmation".into()
        } else {
            "preliminary_observed_pending_signoff".into()
        };
        spaces_out.push(TakeoffSpaceRow {
            space_id: sp.space_id.clone(),
            existing_name: sp.existing_name.clone(),
            proposed_function: sp.proposed_function.clone(),
            proposed_function_code: sp.proposed_function_code.clone(),
            space_category: enum_snake(&sp.space_category),
            area_m2: sp.area_m2,
            polygon_area_m2: sp.polygon_area_m2,
            perimeter_m: sp.perimeter_m,
            boundary_vertex_count: sp.boundary_polygon.len(),
            boundary_kind: enum_snake(&sp.boundary_kind),
            measurement_kind: enum_snake(&sp.measurement_kind),
            grid_cell_mm: sp_grid_cell,
            boundary_hash: sp.boundary_hash.clone(),
            verification_status: verif_status,
            needs_confirmation: sp.needs_confirmation || sp.measurement_kind == MeasurementKind::GridEstimate,
            drawing_id: dwg_id.clone(),
            revision: rev.clone(),
            anchor_handle: sp
                .stable_target_id
                .as_ref()
                .map(|st| st.handle.clone())
                .or_else(|| sp.source_handles.first().cloned()),
            source_handles: sp.source_handles.clone(),
            adjacent_opening_ids: sp.adjacent_opening_ids.clone(),
            contained_fixture_ids: sp.contained_fixture_ids.clone(),
        });
    }

    let mut openings_out: Vec<TakeoffOpeningRow> = Vec::new();
    for op in &report.openings {
        if filter_norm.is_some()
            && !op
                .adjacent_space_ids
                .iter()
                .any(|sid| kept_space_ids.contains(sid))
        {
            continue;
        }
        let op_type = op
            .door_assembly
            .as_ref()
            .map(|a| a.operation_type.clone())
            .unwrap_or_else(|| "unknown".into());
        let verif = if op.is_rough_candidate {
            "rough_candidate_needs_confirmation"
        } else if op.measurement_kind == MeasurementKind::DirectMeasurement
            && op.closure_line.is_some()
        {
            "geometry_measured_height_unknown"
        } else {
            "partial_geometry_needs_confirmation"
        };
        openings_out.push(TakeoffOpeningRow {
            opening_id: op.opening_id.clone(),
            opening_kind: enum_snake(&op.opening_kind),
            opening_role: op.opening_role.clone(),
            project_mark: op.project_mark.clone(),
            mark_status: op.mark_status.clone(),
            operation_type: op_type,
            width_mm: op.width_mm,
            clear_width_mm: op.door_metrics.clear_width_mm,
            frame_depth_mm: op.door_metrics.frame_depth_mm,
            host_wall_thickness_mm: op.door_metrics.host_wall_thickness_mm,
            has_closure_line: op.closure_line.is_some(),
            adjacent_space_ids: op.adjacent_space_ids.clone(),
            measurement_kind: enum_snake(&op.measurement_kind),
            verification_status: verif.into(),
            drawing_id: dwg_id.clone(),
            revision: rev.clone(),
            handle: op.provenance.handle.clone(),
            source_entity_handle: op.provenance.source_entity_handle.clone(),
            block_name: op.block_name.clone().or_else(|| op.provenance.block_name.clone()),
            block_instance_path: op.provenance.block_instance_path.clone(),
            layer: op.provenance.layer.clone(),
            is_from_xref: op.provenance.is_from_xref,
        });
    }

    let mut walls_out: Vec<TakeoffWallRow> = Vec::new();
    let mut unique_direct_walls = 0usize;
    let mut pending_walls = 0usize;
    let filtered_space_handles: std::collections::BTreeSet<String> = spaces_out
        .iter()
        .flat_map(|s| s.source_handles.iter().map(|h| h.to_uppercase()))
        .collect();
    for w in &report.walls {
        if filter_norm.is_some()
            && !filtered_space_handles.contains(&w.provenance.handle.to_uppercase())
        {
            continue;
        }
        let is_unique_direct = w.overlap_status == WallOverlapStatus::Unique
            && w.measurement_kind == MeasurementKind::DirectMeasurement;
        if is_unique_direct {
            unique_direct_walls += 1;
        } else {
            pending_walls += 1;
        }
        let verif = if w.overlap_status != WallOverlapStatus::Unique {
            "duplicate_or_overlapping_excluded"
        } else if w.height_mm.is_none() || w.volume_m3.is_none() {
            "footprint_measured_height_and_opening_deduction_missing"
        } else {
            "preliminary_measured_pending_signoff"
        };
        walls_out.push(TakeoffWallRow {
            wall_id: w.wall_id.clone(),
            length_mm: (w.length_mm * 10.0).round() / 10.0,
            thickness_mm: (w.thickness_mm * 10.0).round() / 10.0,
            footprint_area_m2: (w.footprint_area_m2 * 10000.0).round() / 10000.0,
            height_mm: w.height_mm,
            volume_m3: w.volume_m3,
            overlap_status: enum_snake(&w.overlap_status),
            measurement_kind: enum_snake(&w.measurement_kind),
            verification_status: verif.into(),
            drawing_id: dwg_id.clone(),
            revision: rev.clone(),
            handle: w.provenance.handle.clone(),
            source_entity_handle: w.provenance.source_entity_handle.clone(),
            block_instance_path: w.provenance.block_instance_path.clone(),
            layer: w.provenance.layer.clone(),
            is_from_xref: w.provenance.is_from_xref,
        });
    }

    let mut fixtures_out: Vec<TakeoffFixtureRow> = Vec::new();
    for fx in &report.fixtures {
        if filter_norm.is_some()
            && fx
                .space_id
                .as_ref()
                .is_none_or(|sid| !kept_space_ids.contains(sid))
        {
            continue;
        }
        fixtures_out.push(TakeoffFixtureRow {
            fixture_id: fx.fixture_id.clone(),
            category: enum_snake(&fx.category),
            label: fx.label.clone(),
            space_id: fx.space_id.clone(),
            measurement_kind: if fx.width_mm > 0.0 && fx.depth_mm > 0.0 {
                "direct_measurement".into()
            } else {
                "unknown".into()
            },
            verification_status: "observed_pending_signoff".into(),
            drawing_id: dwg_id.clone(),
            revision: rev.clone(),
            handle: fx.provenance.handle.clone(),
            block_name: fx.provenance.block_name.clone(),
            block_instance_path: fx.provenance.block_instance_path.clone(),
            layer: fx.provenance.layer.clone(),
            is_from_xref: fx.provenance.is_from_xref,
        });
    }

    let summary_grid_cell = report
        .grid_cell_mm
        .or_else(|| spaces_out.iter().find_map(|s| s.grid_cell_mm))
        .or_else(|| report.spaces.iter().find_map(|s| s.grid_cell_mm));

    let explicit_filter_id = filter_norm
        .as_ref()
        .map(|f| {
            spaces_out
                .first()
                .map(|s| s.space_id.clone())
                .unwrap_or_else(|| f.clone())
        });
    let scope_kind = if filter_norm.is_some() {
        "filtered_space".to_string()
    } else {
        "full_floor".to_string()
    };

    let summary = TakeoffProvenanceSummary {
        drawing_id: dwg_id,
        drawing_revision: rev,
        source_drawing_name: report.source_drawing_name.clone(),
        units: format!("{:?}", report.units),
        grid_cell_mm: summary_grid_cell,
        floor_label: report.floor_label.clone(),
        option_label: report.option_label.clone(),
        scope_kind,
        space_id_filter: explicit_filter_id,
        data_truncated: report.data_truncated,
        boq_release_allowed: false,
        approved_model: 0,
        total_spaces: spaces_out.len(),
        confirmed_eligible_space_count: confirmed_sp,
        pending_review_space_count: pending_sp,
        total_openings: openings_out.len(),
        total_walls: walls_out.len(),
        unique_direct_wall_count: unique_direct_walls,
        pending_review_wall_count: pending_walls,
        total_fixtures: fixtures_out.len(),
        needs_confirmation_count: report.needs_confirmation.len(),
        governance_notice: "Draft MCP takeoff summary with per-entity CAD handle provenance. boq_release_allowed=false and approved_model=0 until an architect confirms heights, opening deductions, room boundaries, and non-billable exclusions.".into(),
    };

    TakeoffSummary {
        provenance_summary: summary,
        spaces: spaces_out,
        openings: openings_out,
        walls: walls_out,
        fixtures: fixtures_out,
        needs_confirmation: report.needs_confirmation.clone(),
        autocad_tables: report.autocad_tables.clone(),
    }
}
