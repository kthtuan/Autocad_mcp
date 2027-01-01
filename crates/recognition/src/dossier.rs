//! P1 — 7-Stage Full-Dossier Architectural Search Engine & P2 7-Field Claim Synthesizer.
//!
//! Actively searches missing information across the entire project dossier (active multi-sheet DWG
//! plus read-only sibling reference DWGs) in the mandatory 7-stage sequence BEFORE concluding `UNKNOWN`:
//!   1. Current entity (`stage_1_current_entity`)
//!   2. Similar peers on the same floor plan (`stage_2_same_plan_peers`)
//!   3. Other floors of the same project (`stage_3_other_floors_same_project`)
//!   4. Door schedule tables — both native `AcDbTable` and exploded `LINE+TEXT` grids (`stage_4_door_schedule_tables`)
//!   5. Door construction detail sheets (`stage_5_door_details`)
//!   6. Elevations and sections (`stage_6_elevations_and_sections`)
//!   7. General project notes and conventions (`stage_7_general_notes_and_conventions`)

use crate::model::{RecognitionReport, RecognizedOpening, RecognizedSpace};
use crate::rough_doors_levels::{
    normalize_vn_door_or_cad_token, parse_door_or_glazing_mark, parse_floor_level_line,
};
use geometry_core::distance_2d;
use project_schema::{BoundingBox3D, Point3D, StableTargetId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierTextItem {
    pub handle: String,
    pub layer: String,
    pub text: String,
    pub position: Point3D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub source_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_block_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_block_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierTableItem {
    pub handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
    #[serde(default)]
    pub cells: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierDimItem {
    pub handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
    pub measurement: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierBlockItem {
    pub handle: String,
    pub block_name: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
    #[serde(default)]
    pub child_layers: Vec<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierHatchItem {
    pub handle: String,
    pub layer: String,
    #[serde(default)]
    pub pattern_name: String,
    #[serde(default)]
    pub area: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBox3D>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierFrameCandidate {
    pub handle: String,
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    pub bounds: BoundingBox3D,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierDrawingScan {
    pub drawing_name: String,
    pub drawing_id: String,
    pub units: String,
    pub is_active_drawing: bool,
    pub entity_count: usize,
    #[serde(default)]
    pub texts: Vec<DossierTextItem>,
    #[serde(default)]
    pub tables: Vec<DossierTableItem>,
    #[serde(default)]
    pub dimensions: Vec<DossierDimItem>,
    #[serde(default)]
    pub blocks: Vec<DossierBlockItem>,
    #[serde(default)]
    pub hatches: Vec<DossierHatchItem>,
    #[serde(default)]
    pub frame_candidates: Vec<DossierFrameCandidate>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DossierSearchQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window: Option<BoundingBox3D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_floor: Option<String>,
    #[serde(default)]
    pub requested_mark_prefixes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ClassifiedDossierSheet {
    pub sheet_id: String,
    pub drawing_name: String,
    pub is_active_drawing: bool,
    /// `"floor_plan"` | `"door_schedule"` | `"door_detail"` | `"architectural_detail"` | `"section"` | `"elevation"` | `"general_notes"` | `"drawing_list"` | `"other"`
    pub sheet_kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_hint: Option<String>,
    pub bounds: BoundingBox3D,
    pub text_count: usize,
    pub table_count: usize,
    /// P0.3: Grid axis labels detected on this sheet (e.g. `1`, `1a`, `2`, `A`, `B`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grid_axes: Vec<String>,
    /// P0.3: Distinct bay/element dimension values (mm) measured on this sheet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key_dimensions_mm: Vec<f64>,
    /// P0.3: Section/elevation cut references (`A-A`, `1-1`, `2-2`, `6-1a`, `A-B`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_callouts: Vec<String>,
    /// P0.3: Detail/sheet reference codes (`KT-10`, `KT-11`, `TL 1/25`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detail_callouts: Vec<String>,
    /// P0.3: Material / construction notes found on this sheet (`mái kính cường lực`, `khung thép`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_notes: Vec<String>,
    /// P0.3: Significant architectural hatches on this sheet (`pattern area_m2 [handle]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hatch_summaries: Vec<String>,
}

/// P0.3: Cross-drawing linked architectural element group verified by grid axes,
/// section/detail callouts, geometry/dimensions, and floor/elevation (NEVER name/material alone!).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrossSheetElementGroup {
    pub group_id: String,
    pub element_kind: String,
    pub location_signature: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_grid_axes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_or_level_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_sheet_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_sheet_titles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_and_detail_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hatch_area_evidence_m2: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key_dimensions_mm: Vec<f64>,
    pub identity_basis: String,
    pub verification_status: String,
}

/// P0.3: Cross-drawing alignment report separating distinct architectural elements
/// even when they share identical names or materials (anti-false-identity guard!).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CrossDrawingAlignmentReport {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub element_groups: Vec<CrossSheetElementGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub non_equivalent_same_material_separations: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierStageTrace {
    pub stage_number: u8,
    pub stage_name: String,
    pub sheets_searched: usize,
    pub hits_found: usize,
    /// `"hit"` | `"searched_no_hit"` | `"no_sheet_available_in_dossier"`
    pub status: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecoveredDoorSpec {
    pub mark: String,
    pub tag_family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_note: Option<String>,
    pub stage_found: u8,
    pub source_drawing: String,
    pub source_sheet: String,
    pub source_handles: Vec<String>,
    pub raw_excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecoveredLevelSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_hint: Option<String>,
    pub raw_text: String,
    pub elevation_m: f64,
    pub surface_kind: String,
    pub stage_found: u8,
    pub source_drawing: String,
    pub source_sheet: String,
    pub source_handle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecoveredConventionNote {
    pub category: String,
    pub text: String,
    pub source_drawing: String,
    pub source_sheet: String,
    pub source_handle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DoorScheduleOriginAudit {
    pub native_acdb_door_tables_found: usize,
    pub exploded_text_door_schedules_found: usize,
    pub door_detail_sheets_found: usize,
    pub discovered_mark_families: Vec<String>,
    pub discovered_marks: Vec<String>,
    pub requested_prefix_audit: BTreeMap<String, String>,
    pub summary: String,
}

/// P2 Mandatory 7-Field Structured Architectural Claim Assessment.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StructuredClaimResolution {
    pub claim_id: String,
    /// `"door_mark"` | `"room_function"` | `"floor_level"`
    pub claim_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_target_id: Option<StableTargetId>,
    pub display_ref: String,
    pub observed_data: Vec<String>,
    pub supporting_evidence: Vec<String>,
    pub contradicting_evidence: Vec<String>,
    pub competing_interpretations: Vec<String>,
    pub next_information_to_search: Vec<String>,
    /// `"verified_from_dossier"` | `"candidate_requires_confirmation"` | `"conflict_needs_architect"` | `"unknown_after_7_stage_search"`
    pub status: String,
    pub conclusion: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_stage: Option<u8>,
    pub confidence: f64,
    pub implementation_conditions: Vec<String>,
}

/// Alpha.12 P2: Ordered floor entry in the building vertical story stack linked across
/// floor plans, elevations, and sections.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StoryStackEntry {
    pub floor_label: String,
    pub canonical_rank: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevation_m: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_to_floor_above_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_sheet_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_elevation_sheets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_handles: Vec<String>,
}

/// Alpha.12 P2: Elevation text format anomaly detected on elevations/sections (e.g. `+5970` missing
/// a decimal point next to meter-formatted peers `+0.000`, `+3.000`, `+6.000`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ElevationFormatAnomaly {
    pub raw_text: String,
    pub parsed_raw_value: f64,
    pub suspected_issue: String,
    pub implied_meter_value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_peer_elevation_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_to_peer_mm: Option<f64>,
    pub source_drawing: String,
    pub source_sheet: String,
    pub source_handle: String,
    pub note: String,
}

/// Alpha.12 P2: Opening height/mark/sill cue recovered directly from an elevation or section sheet.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OpeningElevationLink {
    pub mark: String,
    pub tag_family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill_height_mm: Option<f64>,
    pub source_drawing: String,
    pub source_sheet: String,
    pub source_handle: String,
    pub raw_excerpt: String,
}

/// Alpha.12 P2: Complete multi-floor vertical stack linking `below_floor + target_floor + above_floor`,
/// elevation format anomalies, and opening elevation/section cross-links.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct MultiFloorLinkReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_story_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjacent_below_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjacent_above_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub story_stack: Vec<StoryStackEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elevation_format_anomalies: Vec<ElevationFormatAnomaly>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opening_elevation_links: Vec<OpeningElevationLink>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DossierSearchReport {
    pub drawings_searched: Vec<String>,
    pub sheets_discovered: Vec<ClassifiedDossierSheet>,
    pub stages_trace: Vec<DossierStageTrace>,
    pub door_schedule_origin_audit: DoorScheduleOriginAudit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_drawing_alignment: Option<CrossDrawingAlignmentReport>,
    /// Alpha.12 P2: Multi-floor vertical story stack (`below + target + above`), format anomalies, and elevation opening links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_floor_links: Option<MultiFloorLinkReport>,
    pub recovered_door_specs: Vec<RecoveredDoorSpec>,
    pub recovered_level_specs: Vec<RecoveredLevelSpec>,
    pub recovered_conventions: Vec<RecoveredConventionNote>,
    pub target_resolutions: Vec<StructuredClaimResolution>,
}

fn upper_vi_ascii_hint(raw: &str) -> String {
    normalize_vn_door_or_cad_token(raw)
        .to_uppercase()
        .chars()
        .map(|c| match c {
            'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ầ' | 'Ấ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'Đ' => 'D',
            'È' | 'É' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
            'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ờ' | 'Ớ' | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'Ù' | 'Ú' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
            'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            other => other,
        })
        .collect()
}

fn detect_floor_hint(text: &str) -> Option<String> {
    let u = upper_vi_ascii_hint(text);
    for (pat, canon) in [
        ("TANG HAM", "Tầng Hầm"),
        ("BASEMENT", "Tầng Hầm"),
        ("TANG TRET", "Tầng Trệt"),
        ("MAT BANG TRET", "Tầng Trệt"),
        ("GROUND FLOOR", "Tầng Trệt"),
        ("TANG LUNG", "Tầng Lửng"),
        ("MAT BANG LUNG", "Tầng Lửng"),
        ("MEZZANINE", "Tầng Lửng"),
        ("LAU 1", "Lầu 1"),
        ("LAU 2", "Lầu 2"),
        ("LAU 3", "Lầu 3"),
        ("LAU 4", "Lầu 4"),
        ("TANG 1", "Tầng 1"),
        ("LEVEL 1", "Tầng 1"),
        ("TANG 2", "Tầng 2"),
        ("LEVEL 2", "Tầng 2"),
        ("TANG 3", "Tầng 3"),
        ("LEVEL 3", "Tầng 3"),
        ("TANG 4", "Tầng 4"),
        ("LEVEL 4", "Tầng 4"),
        ("TANG 5", "Tầng 5"),
        ("LEVEL 5", "Tầng 5"),
        ("TANG 6", "Tầng 6"),
        ("TANG THUONG", "Tầng Thượng"),
        ("SAN THUONG", "Sân Thượng"),
        ("ROOF TERRACE", "Sân Thượng"),
        ("TANG TUM", "Tầng Tum"),
        ("TANG MAI", "Tầng Mái"),
        ("ROOF PLAN", "Tầng Mái"),
    ] {
        if u.contains(pat) {
            return Some(canon.to_string());
        }
    }
    // Only match "MAT BANG MAI" when it is NOT "MAT BANG MAI KINH / MAI CHE / MAI DUA / MAI HIEN"!
    if u.contains("MAT BANG MAI")
        && !u.contains("MAT BANG MAI KINH")
        && !u.contains("MAT BANG MAI CHE")
        && !u.contains("MAT BANG MAI DUA")
        && !u.contains("MAT BANG MAI HIEN")
    {
        return Some("Tầng Mái".to_string());
    }
    None
}

fn canonical_floor_rank(floor_label: &str) -> i32 {
    let u = upper_vi_ascii_hint(floor_label);
    if u.contains("HAM") || u.contains("BASEMENT") {
        -10
    } else if u.contains("TRET") || u.contains("GROUND") || u.contains("TANG 1") || u.contains("LEVEL 1") {
        0
    } else if u.contains("LUNG") || u.contains("MEZZ") {
        5
    } else if u.contains("LAU 1") || u.contains("TANG 2") || u.contains("LEVEL 2") {
        10
    } else if u.contains("LAU 2") || u.contains("TANG 3") || u.contains("LEVEL 3") {
        20
    } else if u.contains("LAU 3") || u.contains("TANG 4") || u.contains("LEVEL 4") {
        30
    } else if u.contains("LAU 4") || u.contains("TANG 5") || u.contains("LEVEL 5") {
        40
    } else if u.contains("TANG 6") {
        50
    } else if u.contains("THUONG") || u.contains("TERRACE") {
        80
    } else if u.contains("TUM") {
        85
    } else if u.contains("MAI") || u.contains("ROOF") {
        90
    } else {
        50
    }
}

/// Detect signed 4-5 digit integer elevation callouts without decimal points (e.g. `+5970`, `+3600`, `-150`)
/// on elevations/sections whose sibling datums are written in meters (`+0.000`, `+3.000`, `+6.000`).
fn parse_signed_integer_elevation_mm_token(raw: &str) -> Option<(String, f64)> {
    let trimmed = normalize_vn_door_or_cad_token(raw).trim().to_string();
    let stripped = trimmed
        .trim_start_matches("NT ")
        .trim_start_matches("KC ")
        .trim_start_matches("FFL ")
        .trim_start_matches("SSL ")
        .trim();
    if !(stripped.starts_with('+') || stripped.starts_with('-')) {
        return None;
    }
    let sign = if stripped.starts_with('-') { -1.0 } else { 1.0 };
    let rest = stripped[1..].trim();
    if rest.contains('.') || rest.contains(',') || rest.len() < 4 || rest.len() > 5 {
        return None;
    }
    if !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let val = rest.parse::<f64>().ok()?;
    if (1000.0..=60000.0).contains(&val) {
        Some((trimmed, sign * val))
    } else {
        None
    }
}

fn parse_w_x_h_mm(raw: &str) -> Option<(f64, f64)> {
    let norm = normalize_vn_door_or_cad_token(raw);
    let chars: Vec<char> = norm.chars().collect();
    for i in 0..chars.len() {
        if !matches!(chars[i], 'x' | 'X' | '×') {
            continue;
        }
        // Scan backwards for width digits
        let mut l_end = i;
        while l_end > 0 && chars[l_end - 1].is_whitespace() {
            l_end -= 1;
        }
        let mut l_start = l_end;
        while l_start > 0 && chars[l_start - 1].is_ascii_digit() {
            l_start -= 1;
        }
        // Scan forwards for height digits
        let mut r_start = i + 1;
        while r_start < chars.len() && chars[r_start].is_whitespace() {
            r_start += 1;
        }
        let mut r_end = r_start;
        while r_end < chars.len() && chars[r_end].is_ascii_digit() {
            r_end += 1;
        }
        if l_start < l_end && r_start < r_end {
            let ws: String = chars[l_start..l_end].iter().collect();
            let hs: String = chars[r_start..r_end].iter().collect();
            if let (Ok(w), Ok(h)) = (ws.parse::<f64>(), hs.parse::<f64>()) {
                if (350.0..=6000.0).contains(&w) && (350.0..=4500.0).contains(&h) {
                    return Some((w, h));
                }
            }
        }
    }
    None
}

fn extract_marks_from_heading(raw: &str) -> Vec<(String, String)> {
    let norm = normalize_vn_door_or_cad_token(raw);
    let mut out = Vec::new();
    for piece in norm.split(|c: char| matches!(c, ',' | ';' | ':' | '(' | ')' | ' ' | '\t' | '\r' | '\n')) {
        let p = piece.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((m, fam)) = parse_door_or_glazing_mark(p, "0") {
            if !out.iter().any(|(x, _)| x == &m) {
                out.push((m, fam));
            }
        }
    }
    out
}

fn bbox_iou_2d(a: &BoundingBox3D, b: &BoundingBox3D) -> f64 {
    let ix = (a.max.x.min(b.max.x) - a.min.x.max(b.min.x)).max(0.0);
    let iy = (a.max.y.min(b.max.y) - a.min.y.max(b.min.y)).max(0.0);
    let inter = ix * iy;
    if inter <= 0.0 {
        return 0.0;
    }
    let aa = ((a.max.x - a.min.x).max(0.0)) * ((a.max.y - a.min.y).max(0.0));
    let ba = ((b.max.x - b.min.x).max(0.0)) * ((b.max.y - b.min.y).max(0.0));
    let un = aa + ba - inter;
    if un > 0.0 { inter / un } else { 0.0 }
}

fn point_in_bb_2d(p: Point3D, b: &BoundingBox3D, pad: f64) -> bool {
    p.x >= b.min.x - pad && p.x <= b.max.x + pad && p.y >= b.min.y - pad && p.y <= b.max.y + pad
}

fn extract_sheet_p03_metadata(
    dwg: &DossierDrawingScan,
    text_indices: &[usize],
    frame: &BoundingBox3D,
) -> (Vec<String>, Vec<f64>, Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let mut axes: BTreeSet<String> = BTreeSet::new();
    let mut section_callouts: BTreeSet<String> = BTreeSet::new();
    let mut detail_callouts: BTreeSet<String> = BTreeSet::new();
    let mut material_notes: Vec<String> = Vec::new();
    let mut seen_mat: BTreeSet<String> = BTreeSet::new();

    for &ti in text_indices {
        let t = &dwg.texts[ti];
        let clean = normalize_vn_door_or_cad_token(&t.text).trim().to_string();
        if clean.is_empty() {
            continue;
        }
        let up = upper_vi_ascii_hint(&clean);
        let ly_u = upper_vi_ascii_hint(&t.layer);

        let is_axis_layer = ly_u.contains("TRUC")
            || ly_u.contains("GRID")
            || ly_u.contains("AXIS")
            || ly_u.contains("KIHIEU")
            || ly_u.contains("KI HIEU");
        let trimmed = clean.trim();
        if trimmed.len() <= 4 {
            let is_single_letter = trimmed.len() == 1
                && trimmed.chars().all(|c| ('A'..='Z').contains(&c));
            let is_axis_num = !trimmed.is_empty()
                && trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
                && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || c == '\'');
            if is_axis_layer && (is_single_letter || is_axis_num) {
                axes.insert(trimmed.to_uppercase());
            }
        }
        for kw in ["TRUC ", "AXIS ", "GRID ", "MAT DUNG "] {
            let mut search_from = 0usize;
            while let Some(rel) = up[search_from..].find(kw) {
                let pos = search_from + rel;
                search_from = pos + kw.len();
                // Require strict word boundary before keyword so "KIEN TRUC XAY DUNG" NEVER matches "TRUC "!
                if pos > 0 {
                    let prev_ch = up[..pos].chars().next_back().unwrap_or(' ');
                    if prev_ch.is_ascii_alphanumeric() {
                        continue;
                    }
                }
                let tail = &up[pos + kw.len()..];
                let tail_toks: Vec<&str> = tail.split_whitespace().take(3).collect();
                if let Some(&first_tok) = tail_toks.first() {
                    let combined_tok = if tail_toks.len() >= 3 && matches!(tail_toks[1], "-" | "–" | "/") {
                        format!("{}{}{}", first_tok, tail_toks[1], tail_toks[2])
                    } else {
                        first_tok.to_string()
                    };
                    let clean_tok = combined_tok.trim_matches(|c: char| matches!(c, ',' | '.' | ':' | '(' | ')'));
                    if !clean_tok.is_empty() && clean_tok.len() <= 14 {
                        if kw == "MAT DUNG " {
                            section_callouts.insert(format!("MĐ {clean_tok}"));
                        } else {
                            for part in clean_tok.split(|c: char| matches!(c, '-' | '–' | '/')) {
                                let p = part.trim();
                                // Strict grid-axis token validator: single letter A..Z (+ optional ')
                                // OR 1..2 digits (+ optional single letter/'), rejecting Vietnamese words like XAY/XINH!
                                let is_letter_axis = (p.len() == 1 && p.chars().all(|c| ('A'..='Z').contains(&c)))
                                    || (p.len() == 2
                                        && p.as_bytes()[0].is_ascii_uppercase()
                                        && p.as_bytes()[1] == b'\'');
                                let is_num_axis = !p.is_empty()
                                    && p.len() <= 3
                                    && p.chars().next().is_some_and(|c| c.is_ascii_digit())
                                    && p.chars().filter(|c| c.is_ascii_digit()).count() <= 2
                                    && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '\'');
                                if is_letter_axis || is_num_axis {
                                    axes.insert(p.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        if up.contains("MAT CAT") || up.contains("SECTION") {
            let line = clean.lines().next().unwrap_or("").trim();
            if line.len() <= 80 {
                section_callouts.insert(line.to_string());
            }
        } else if clean.len() <= 7
            && clean.contains('-')
            && clean
                .split('-')
                .collect::<Vec<_>>()
                .windows(2)
                .any(|w| !w[0].is_empty() && w[0].eq_ignore_ascii_case(w[1]))
        {
            // Repeated pair like "A-A", "B-B", "1-1", "2-2" is a SECTION cut mark — NEVER a grid axis!
            section_callouts.insert(clean.clone());
        }

        for tok in clean.split_whitespace() {
            let tu = tok.to_uppercase();
            if (tu.starts_with("KT-") || tu.starts_with("KC-") || tu.starts_with("CT-") || tu.starts_with("ME-"))
                && tu.len() <= 10
            {
                detail_callouts.insert(tok.trim_matches(|c: char| matches!(c, ',' | '.' | ':' | '(' | ')')).to_string());
            }
        }
        if up.contains("TL 1/") || up.contains("TY LE 1/") || up.contains("1/25") || up.contains("1/50") {
            let line = clean.lines().next().unwrap_or("").trim();
            if line.len() <= 45 {
                detail_callouts.insert(line.to_string());
            }
        }

        if clean.len() >= 6
            && (up.contains("MAI KINH")
                || up.contains("KINH CUONG LUC")
                || up.contains("KHUNG THEP")
                || up.contains("KHUNG SAT")
                || up.contains("THEP HOP")
                || up.contains("PERGOLA")
                || up.contains("LAM CHE")
                || up.contains("GIENG TROI")
                || up.contains("O VANG"))
        {
            let snip: String = clean.lines().next().unwrap_or("").trim().chars().take(120).collect();
            let key = upper_vi_ascii_hint(&snip);
            if seen_mat.insert(key) && material_notes.len() < 16 {
                material_notes.push(snip);
            }
        }
    }

    let mut dims: Vec<f64> = dwg
        .dimensions
        .iter()
        .filter_map(|d| {
            let bb = d.bounds?;
            let ctr = Point3D::xy(0.5 * (bb.min.x + bb.max.x), 0.5 * (bb.min.y + bb.max.y));
            if point_in_bb_2d(ctr, frame, 400.0) && (100.0..=15000.0).contains(&d.measurement) {
                Some((d.measurement * 10.0).round() / 10.0)
            } else {
                None
            }
        })
        .collect();
    dims.sort_by(|a, b| b.total_cmp(a));
    dims.dedup_by(|a, b| (*a - *b).abs() <= 10.0);
    dims.truncate(24);

    let mut hatch_summaries: Vec<String> = dwg
        .hatches
        .iter()
        .filter_map(|h| {
            let bb = h.bounds?;
            let ctr = Point3D::xy(0.5 * (bb.min.x + bb.max.x), 0.5 * (bb.min.y + bb.max.y));
            if point_in_bb_2d(ctr, frame, 400.0) && h.area >= 100_000.0 {
                let area_m2 = h.area / 1_000_000.0;
                Some(format!("{} {:.3}m2 [{}]", h.pattern_name, area_m2, h.handle))
            } else {
                None
            }
        })
        .collect();
    hatch_summaries.truncate(16);

    (
        axes.into_iter().collect(),
        dims,
        section_callouts.into_iter().collect(),
        detail_callouts.into_iter().collect(),
        material_notes,
        hatch_summaries,
    )
}

/// Extract dynamic room/zone anchor tokens appearing in a sheet's title or section callouts
/// (e.g. any `WC\d+`, `GIENG TROI`) without hardcoding any sample-project IDs.
fn extract_dynamic_zone_anchor(up_text: &str) -> Option<String> {
    for tok in up_text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tok.starts_with("WC") && tok.len() >= 3 && tok[2..].chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("zone:{tok}"));
        }
    }
    if up_text.contains("GIENG TROI") || up_text.contains("SKYLIGHT") {
        return Some("zone:skylight".into());
    }
    None
}

/// Extract normalized steel/timber structural profile tokens (e.g. `150x150`, `50x100`, `40x80`)
/// from sheet text/material notes so distinct canopy framing specs are never conflated.
fn extract_section_spec_tokens(up_text: &str) -> BTreeSet<String> {
    let mut specs = BTreeSet::new();
    let bytes = up_text.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'X' && i > 0 && i + 1 < bytes.len() && bytes[i - 1].is_ascii_digit() && bytes[i + 1].is_ascii_digit() {
            let mut l = i;
            while l > 0 && bytes[l - 1].is_ascii_digit() {
                l -= 1;
            }
            let mut r = i + 1;
            while r < bytes.len() && bytes[r].is_ascii_digit() {
                r += 1;
            }
            if let (Ok(a), Ok(b)) = (up_text[l..i].parse::<u32>(), up_text[i + 1..r].parse::<u32>()) {
                if (20..=400).contains(&a) && (20..=400).contains(&b) {
                    let lo = a.min(b);
                    let hi = a.max(b);
                    specs.insert(format!("{lo}x{hi}"));
                }
            }
        }
    }
    specs
}

/// P0.2.1 & P0.3 & P1 (r3): General cross-drawing architectural element grouping with strict
/// Anti-False-Identity & Anti-Hub-Transitivity guards.
/// ZERO hardcoded sample-project strings (`WC01`, `TRUC 5`, `TRUC 1-1A`, `SH-03`, etc.).
///   - Distinguishes whole-floor overview hub plans (broad grid coverage, e.g. >= 5 grid axes)
///     from localized detail/section sheets so overview hubs NEVER transitively merge disjoint canopies!
///   - Enforces pairwise consistency across every member of a cluster (disjoint numeric/letter grid
///     axes, conflicting floors, conflicting zone anchors, or disjoint steel profile specs block merges).
///   - Attaches compatible overview hub plans cleanly to matching localized clusters without merging them.
fn build_cross_drawing_alignment(sheets: &[ClassifiedDossierSheet]) -> CrossDrawingAlignmentReport {
    struct Cand<'a> {
        sh: &'a ClassifiedDossierSheet,
        element_kind: &'static str,
        is_overview_hub: bool,
        axes: BTreeSet<String>,
        num_axes: BTreeSet<String>,
        alpha_axes: BTreeSet<String>,
        callouts: BTreeSet<String>,
        floor_bucket: Option<String>,
        zone_anchor: Option<String>,
        steel_specs: BTreeSet<String>,
        major_dims: Vec<f64>,
    }

    let mut cands: Vec<Cand<'_>> = Vec::new();
    for sh in sheets {
        let up_title = upper_vi_ascii_hint(&sh.title);
        let up_callouts = upper_vi_ascii_hint(&sh.section_callouts.join(" | "));
        let up_mat = upper_vi_ascii_hint(&sh.material_notes.join(" | "));
        let up_all = format!("{up_title} | {up_callouts} | {up_mat}");

        let el_kind = if up_all.contains("MAI KINH")
            || up_all.contains("KHUNG SAT")
            || up_all.contains("GLASS ROOF")
            || up_all.contains("CANOPY")
        {
            Some("glass_roof_canopy")
        } else if up_all.contains("PERGOLA") || up_all.contains("LAM CHE") {
            Some("pergola_louver")
        } else if up_all.contains("GIENG TROI") {
            Some("skylight_void")
        } else {
            None
        };
        let Some(kind) = el_kind else { continue; };

        let axes: BTreeSet<String> = sh.grid_axes.iter().map(|a| a.to_uppercase()).collect();
        let num_axes: BTreeSet<String> = axes
            .iter()
            .filter(|a| a.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .cloned()
            .collect();
        let alpha_axes: BTreeSet<String> = axes
            .iter()
            .filter(|a| a.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
            .cloned()
            .collect();

        // A whole-building overview floor plan covers broad grid axes (e.g. >= 5 total axes or >= 4 numeric axes)
        // and its title is a general floor/roof plan rather than a dedicated element detail!
        let title_is_element_specific = up_title.contains("MAI KINH")
            || up_title.contains("KHUNG SAT")
            || up_title.contains("PERGOLA")
            || up_title.contains("GIENG TROI")
            || up_title.contains("CANOPY");
        let is_overview_hub = sh.sheet_kind == "floor_plan"
            && !title_is_element_specific
            && (axes.len() >= 5 || num_axes.len() >= 4);

        let mut callouts: BTreeSet<String> = BTreeSet::new();
        for sc in &sh.section_callouts {
            let u = upper_vi_ascii_hint(sc);
            for tok in u.split_whitespace() {
                if tok.contains('-') && tok.len() <= 7 {
                    callouts.insert(tok.to_string());
                }
            }
        }
        let is_roof_level = up_title.contains("TANG MAI")
            || up_title.contains("SAN THUONG")
            || sh.floor_hint.as_deref().is_some_and(|f| {
                let fu = upper_vi_ascii_hint(f);
                fu.contains("MAI") || fu.contains("SAN THUONG") || fu.contains("THUONG")
            });
        let floor_bucket = if is_roof_level {
            Some("level:roof".to_string())
        } else {
            sh.floor_hint.as_ref().map(|f| format!("level:{}", upper_vi_ascii_hint(f)))
        };
        // Inspect BOTH title AND section callouts so `MẶT CẮT 2-2 MÁI KÍNH WC01` gets `zone:WC01`!
        let zone_anchor = extract_dynamic_zone_anchor(&format!("{up_title} | {up_callouts}"));
        let steel_specs = extract_section_spec_tokens(&up_all);
        let major_dims: Vec<f64> = sh
            .key_dimensions_mm
            .iter()
            .copied()
            .filter(|&d| d >= 1000.0)
            .take(8)
            .collect();

        cands.push(Cand {
            sh,
            element_kind: kind,
            is_overview_hub,
            axes,
            num_axes,
            alpha_axes,
            callouts,
            floor_bucket,
            zone_anchor,
            steel_specs,
            major_dims,
        });
    }

    // Hard pairwise compatibility check (must hold between EVERY pair of localized sheets in a cluster!)
    let pairs_compatible = |a: &Cand<'_>, b: &Cand<'_>| -> bool {
        if a.element_kind != b.element_kind {
            return false;
        }
        if let (Some(fa), Some(fb)) = (&a.floor_bucket, &b.floor_bucket) {
            if fa != fb {
                return false;
            }
        }
        // Asymmetric roof/terrace level vs unspecified non-roof sheet: never pull a dedicated rooftop/terrace
        // element into an unspecified lower-floor canopy detail!
        let a_roof = a.floor_bucket.as_deref() == Some("level:roof");
        let b_roof = b.floor_bucket.as_deref() == Some("level:roof");
        if a_roof != b_roof {
            return false;
        }
        // Distinct zone anchors (including one dedicated zone like `zone:WC01` vs a general non-WC canopy!)
        if a.zone_anchor != b.zone_anchor {
            return false;
        }
        // Disjoint longitudinal (numeric) grid axes -> physically different bays!
        if !a.num_axes.is_empty() && !b.num_axes.is_empty() && a.num_axes.intersection(&b.num_axes).count() == 0 {
            return false;
        }
        // Disjoint transverse (alpha) grid axes -> physically different bays!
        if !a.alpha_axes.is_empty() && !b.alpha_axes.is_empty() && a.alpha_axes.intersection(&b.alpha_axes).count() == 0 {
            return false;
        }
        // Disjoint explicit structural framing section specs (e.g. 40x80 vs 150x150) -> different canopy!
        if !a.steel_specs.is_empty() && !b.steel_specs.is_empty() && a.steel_specs.intersection(&b.steel_specs).count() == 0 {
            return false;
        }
        true
    };

    // Positive evidence linking two localized sheets (never merely "both mention glass roof")
    let localized_can_link = |a: &Cand<'_>, b: &Cand<'_>| -> bool {
        if !pairs_compatible(a, b) {
            return false;
        }
        // 1. Overlapping longitudinal axes, OR overlapping transverse axes when neither carries extra distinct numeric axes
        if !a.axes.is_empty() && !b.axes.is_empty() {
            let shared_num = a.num_axes.intersection(&b.num_axes).count();
            let shared_alpha = a.alpha_axes.intersection(&b.alpha_axes).count();
            if shared_num >= 1 {
                return true;
            }
            if shared_alpha >= 1 && a.num_axes.is_empty() && b.num_axes.is_empty() {
                return true;
            }
            return false;
        }
        // 2. Shared section callouts (when compatible on floor, zone, and framing specs)
        if !a.callouts.is_empty() && !b.callouts.is_empty() && a.callouts.intersection(&b.callouts).count() >= 1 {
            return true;
        }
        // 3. Shared explicit framing specs (e.g. both detail sheets specify 150x150 / 50x100)
        if !a.steel_specs.is_empty() && !b.steel_specs.is_empty() && a.steel_specs.intersection(&b.steel_specs).count() >= 1 {
            return true;
        }
        // 4. Compatible major bay span dimensions (within 4% tolerance) + compatible sheet kinds (plan + section)
        if !a.major_dims.is_empty() && !b.major_dims.is_empty() {
            let dim_matches = a.major_dims.iter().filter(|&&da| {
                b.major_dims.iter().any(|&db| (da - db).abs() <= da.max(db) * 0.04 + 25.0)
            }).count();
            if dim_matches >= 2 {
                return true;
            }
        }
        false
    };

    // Step 1: Cluster ONLY localized (non-hub) detail/section sheets using complete-linkage pairwise consistency!
    let loc_indices: Vec<usize> = (0..cands.len()).filter(|&i| !cands[i].is_overview_hub).collect();
    let hub_indices: Vec<usize> = (0..cands.len()).filter(|&i| cands[i].is_overview_hub).collect();

    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for &idx in &loc_indices {
        let mut placed = false;
        for cl in &mut clusters {
            let all_compat = cl.iter().all(|&m| pairs_compatible(&cands[m], &cands[idx]));
            let any_link = cl.iter().any(|&m| localized_can_link(&cands[m], &cands[idx]));
            if all_compat && any_link {
                cl.push(idx);
                placed = true;
                break;
            }
        }
        if !placed {
            clusters.push(vec![idx]);
        }
    }

    // Step 2: Attach overview hub plans (e.g. full floor/roof plans) to matching localized clusters
    // WITHOUT merging two clusters together (breaks hub transitivity completely!).
    let mut attached_hubs: BTreeSet<usize> = BTreeSet::new();
    let mut final_groups: Vec<(String, String, Vec<&ClassifiedDossierSheet>)> = Vec::new();
    for cl in &clusters {
        let kind = cands[cl[0]].element_kind.to_string();
        let mut comp_axes: BTreeSet<String> = BTreeSet::new();
        let mut comp_floor: Option<String> = None;
        let mut comp_zone: Option<String> = None;
        let mut members: Vec<&ClassifiedDossierSheet> = Vec::new();
        for &idx in cl {
            comp_axes.extend(cands[idx].axes.iter().cloned());
            if comp_floor.is_none() {
                comp_floor = cands[idx].floor_bucket.clone();
            }
            if comp_zone.is_none() {
                comp_zone = cands[idx].zone_anchor.clone();
            }
            members.push(cands[idx].sh);
        }
        // Attach compatible overview hubs (matching element_kind, roof/non-roof floor bucket, and overlapping axes)
        if comp_zone.is_none() {
            for &hidx in &hub_indices {
                let hc = &cands[hidx];
                if hc.element_kind != cands[cl[0]].element_kind {
                    continue;
                }
                let hub_is_roof = hc.floor_bucket.as_deref() == Some("level:roof");
                let cl_is_roof = comp_floor.as_deref() == Some("level:roof");
                if hub_is_roof != cl_is_roof {
                    continue;
                }
                let axes_ok = comp_axes.is_empty()
                    || comp_axes.is_subset(&hc.axes)
                    || comp_axes.intersection(&hc.axes).count() >= 2;
                if axes_ok {
                    members.push(hc.sh);
                    attached_hubs.insert(hidx);
                }
            }
        }
        let loc_desc = if let Some(z) = comp_zone {
            if !comp_axes.is_empty() {
                format!("{z}|axes:{}", comp_axes.into_iter().collect::<Vec<_>>().join("-"))
            } else {
                z
            }
        } else if !comp_axes.is_empty() {
            if let Some(fl) = comp_floor {
                format!("{fl}|axes:{}", comp_axes.into_iter().collect::<Vec<_>>().join("-"))
            } else {
                format!("axes:{}", comp_axes.into_iter().collect::<Vec<_>>().join("-"))
            }
        } else if let Some(fl) = comp_floor {
            fl
        } else {
            format!("sheet:{}", members[0].sheet_id)
        };
        final_groups.push((kind, loc_desc, members));
    }

    // Any overview hub not attached to a localized detail cluster forms its own floor-grouped overview group
    let mut unattached_by_key: BTreeMap<(String, Option<String>), Vec<&ClassifiedDossierSheet>> = BTreeMap::new();
    for &hidx in &hub_indices {
        if !attached_hubs.contains(&hidx) {
            unattached_by_key
                .entry((cands[hidx].element_kind.to_string(), cands[hidx].floor_bucket.clone()))
                .or_default()
                .push(cands[hidx].sh);
        }
    }
    for ((kind, fl), members) in unattached_by_key {
        let loc = fl.unwrap_or_else(|| format!("overview:{}", members[0].sheet_id));
        final_groups.push((kind, loc, members));
    }
    let grouped = final_groups;

    let mut element_groups: Vec<CrossSheetElementGroup> = Vec::new();
    let mut kinds_to_groups: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (idx, (kind, loc, members)) in grouped.into_iter().enumerate() {
        let gid = format!("XEL-{:02}", idx + 1);
        let mut shared_axes: BTreeSet<String> = BTreeSet::new();
        let mut refs: BTreeSet<String> = BTreeSet::new();
        let mut mats: BTreeSet<String> = BTreeSet::new();
        let mut hatches: BTreeSet<String> = BTreeSet::new();
        let mut dims: Vec<f64> = Vec::new();
        let mut floor_hint: Option<String> = None;

        for m in &members {
            for a in &m.grid_axes {
                shared_axes.insert(a.clone());
            }
            for s in &m.section_callouts {
                refs.insert(s.clone());
            }
            for d in &m.detail_callouts {
                refs.insert(d.clone());
            }
            for mt in &m.material_notes {
                mats.insert(mt.clone());
            }
            for h in &m.hatch_summaries {
                hatches.insert(h.clone());
            }
            dims.extend(m.key_dimensions_mm.iter().copied());
            if floor_hint.is_none() {
                floor_hint = m.floor_hint.clone();
            }
        }
        dims.sort_by(|a, b| b.total_cmp(a));
        dims.dedup_by(|a, b| (*a - *b).abs() <= 10.0);
        dims.truncate(12);

        let has_plan_and_sec = members
            .iter()
            .any(|m| m.sheet_kind == "floor_plan" || m.sheet_kind == "architectural_detail")
            && members
                .iter()
                .any(|m| m.sheet_kind == "section" || m.sheet_kind == "elevation");
        let ver_status = if has_plan_and_sec && members.len() >= 2 {
            "dossier_verified"
        } else {
            "observed"
        };

        kinds_to_groups
            .entry(kind.clone())
            .or_default()
            .push(format!(
                "{gid} [{loc}] -> sheets [{}]",
                members
                    .iter()
                    .map(|m| m.sheet_id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));

        element_groups.push(CrossSheetElementGroup {
            group_id: gid,
            element_kind: kind,
            location_signature: loc.clone(),
            shared_grid_axes: shared_axes.into_iter().collect(),
            floor_or_level_hint: floor_hint,
            linked_sheet_ids: members.iter().map(|m| m.sheet_id.clone()).collect(),
            linked_sheet_titles: members.iter().map(|m| m.title.clone()).collect(),
            section_and_detail_refs: refs.into_iter().collect(),
            material_evidence: mats.into_iter().take(10).collect(),
            hatch_area_evidence_m2: hatches.into_iter().take(10).collect(),
            key_dimensions_mm: dims,
            identity_basis: format!(
                "Liên kết {} tờ bản vẽ theo vị trí/trục ({loc}) + ký hiệu chi tiết/mặt cắt + vật liệu; KHÔNG gộp chỉ theo tên vật liệu.",
                members.len()
            ),
            verification_status: ver_status.into(),
        });
    }

    let mut separations: Vec<String> = Vec::new();
    for (kind, descs) in &kinds_to_groups {
        if descs.len() >= 2 {
            separations.push(format!(
                "Anti-False-Identity ({kind}): tách riêng {} cấu kiện độc lập dù cùng tên/vật liệu — {}",
                descs.len(),
                descs.join("  ≠  ")
            ));
        }
    }

    let summary = format!(
        "Đối chiếu liên bản vẽ: gom {} nhóm cấu kiện theo lưới trục/cao độ/chi tiết; phát hiện {} cặp tách biệt cùng vật liệu nhưng khác cấu kiện.",
        element_groups.len(),
        separations.len()
    );

    CrossDrawingAlignmentReport {
        element_groups,
        non_equivalent_same_material_separations: separations,
        summary,
    }
}

/// Partition a scanned drawing into distinct logical sheets (using detected frames when present,
/// or spatial gap clustering of texts when frame blocks are omitted like in synthetic DXFs).
fn segment_drawing_sheets(dwg: &DossierDrawingScan, sheet_seq: &mut usize) -> Vec<(ClassifiedDossierSheet, Vec<usize>, Vec<usize>)> {
    // 1. Deduplicate near-identical overlapping frames
    let mut frames: Vec<BoundingBox3D> = Vec::new();
    let mut sorted_cands = dwg.frame_candidates.clone();
    sorted_cands.sort_by(|a, b| {
        let aa = (a.bounds.max.x - a.bounds.min.x) * (a.bounds.max.y - a.bounds.min.y);
        let ba = (b.bounds.max.x - b.bounds.min.x) * (b.bounds.max.y - b.bounds.min.y);
        ba.total_cmp(&aa)
    });
    for fc in sorted_cands {
        if !frames.iter().any(|f| bbox_iou_2d(f, &fc.bounds) > 0.65) {
            frames.push(fc.bounds);
        }
    }

    // 2. Fallback spatial text clustering when no rectangular title frames exist (e.g. L12 synthetic DXF)
    if frames.is_empty() && !dwg.texts.is_empty() {
        let n = dwg.texts.len();
        let mut vis = vec![false; n];
        for i in 0..n {
            if vis[i] {
                continue;
            }
            vis[i] = true;
            let mut stack = vec![i];
            let mut pts = Vec::new();
            while let Some(u) = stack.pop() {
                pts.push(dwg.texts[u].position);
                for v in 0..n {
                    if !vis[v] && distance_2d(dwg.texts[u].position, dwg.texts[v].position) <= 4500.0 {
                        vis[v] = true;
                        stack.push(v);
                    }
                }
            }
            if let Some(mut bb) = BoundingBox3D::from_points(&pts) {
                bb.min.x -= 1200.0;
                bb.min.y -= 1200.0;
                bb.max.x += 1200.0;
                bb.max.y += 1200.0;
                frames.push(bb);
            }
        }
    }

    if frames.is_empty() {
        // Whole-drawing fallback sheet
        let mut pts: Vec<Point3D> = dwg.texts.iter().map(|t| t.position).collect();
        for tb in &dwg.tables {
            if let Some(bb) = tb.bounds {
                pts.push(bb.min);
                pts.push(bb.max);
            }
        }
        if let Some(bb) = BoundingBox3D::from_points(&pts) {
            frames.push(bb);
        }
    }

    // Assign each text & table to its smallest containing sheet frame (or fallback catch-all)
    let mut text_buckets: Vec<Vec<usize>> = vec![Vec::new(); frames.len()];
    let mut table_buckets: Vec<Vec<usize>> = vec![Vec::new(); frames.len()];
    let mut unassigned_texts: Vec<usize> = Vec::new();

    for (ti, t) in dwg.texts.iter().enumerate() {
        let mut best: Option<(usize, f64)> = None;
        for (fi, fb) in frames.iter().enumerate() {
            if point_in_bb_2d(t.position, fb, 600.0) {
                let area = (fb.max.x - fb.min.x) * (fb.max.y - fb.min.y);
                if best.is_none_or(|(_, ba)| area < ba) {
                    best = Some((fi, area));
                }
            }
        }
        if let Some((fi, _)) = best {
            text_buckets[fi].push(ti);
        } else {
            unassigned_texts.push(ti);
        }
    }

    for (tbi, tb) in dwg.tables.iter().enumerate() {
        let ctr = tb
            .bounds
            .map(|b| Point3D::xy(0.5 * (b.min.x + b.max.x), 0.5 * (b.min.y + b.max.y)))
            .unwrap_or(Point3D::xy(0.0, 0.0));
        if let Some(fi) = frames.iter().position(|fb| point_in_bb_2d(ctr, fb, 1200.0)) {
            table_buckets[fi].push(tbi);
        } else if !table_buckets.is_empty() {
            table_buckets[0].push(tbi);
        }
    }

    if !unassigned_texts.is_empty() {
        // Cluster unassigned texts into one catch-all sheet if substantial
        let pts: Vec<Point3D> = unassigned_texts.iter().map(|&i| dwg.texts[i].position).collect();
        if let Some(bb) = BoundingBox3D::from_points(&pts) {
            frames.push(bb);
            text_buckets.push(unassigned_texts);
            table_buckets.push(Vec::new());
        }
    }

    let mut out = Vec::new();
    for fi in 0..frames.len() {
        if text_buckets[fi].is_empty() && table_buckets[fi].is_empty() {
            continue;
        }
        let mut combined_upper = String::new();
        let mut best_title = String::new();
        let mut best_title_score = 0i32;

        for &ti in &text_buckets[fi] {
            let clean = normalize_vn_door_or_cad_token(&dwg.texts[ti].text);
            let up = upper_vi_ascii_hint(&clean);
            combined_upper.push_str(&up);
            combined_upper.push('\n');

            let score = if up.contains("BANG THONG KE CUA") || up.contains("THONG KE CUA") || up.contains("DOOR SCHEDULE") {
                100
            } else if up.contains("CHI TIET CUA") || up.contains("CHI TIET VACH KINH") || up.contains("DOOR DETAIL") {
                95
            } else if up.contains("BO TRI CUA") || up.contains("MAT BANG CUA") || up.contains("DINH VI CUA") || up.contains("DOOR PLAN") {
                93
            } else if up.contains("MAT CAT") || up.contains("SECTION") {
                90
            } else if up.contains("MAT DUNG") || up.contains("ELEVATION") {
                88
            } else if up.contains("GHI CHU CHUNG") || up.contains("GHI CHU CAU TAO") || up.contains("QUY UOC") || up.contains("GENERAL NOTES") {
                85
            } else if up.contains("MAT BANG") || up.contains("FLOOR PLAN") {
                82
            } else if dwg.texts[ti].source_kind == "block_attr" && clean.len() >= 5 && clean.len() <= 80 && !up.contains("KTS") && !up.contains("CHU DAU TU") {
                45
            } else {
                0
            };
            if score > best_title_score || (score == best_title_score && score > 0 && clean.len() > best_title.len() && clean.len() <= 90) {
                best_title_score = score;
                best_title = clean.lines().next().unwrap_or("").trim().to_string();
            }
        }

        let has_door_acdb_table = table_buckets[fi].iter().any(|&tbi| {
            let flat = upper_vi_ascii_hint(
                &dwg.tables[tbi]
                    .cells
                    .iter()
                    .take(3)
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            flat.contains("CUA") || flat.contains("DOOR")
        });

        // P0.5.5: Detect door construction detail sheets & door layout plans even when titleblock uses custom sheet codes (`KT-C1..C6`, `C1..C6`)
        // or door spec blocks (`CỬA NHÔM KÍNH`, `CỬA LÙA`, `CỬA GỖ` + `SỐ LƯỢNG` / `SL:` / `W x H`)!
        let door_material_hits = text_buckets[fi]
            .iter()
            .filter(|&&ti| {
                let u = upper_vi_ascii_hint(&dwg.texts[ti].text);
                u.contains("CUA NHOM")
                    || u.contains("CUA LUA")
                    || u.contains("CUA GO")
                    || u.contains("CUA KINH")
                    || u.contains("CUA DI")
                    || u.contains("CUA SO")
                    || u.contains("VACH KINH")
            })
            .count();
        let has_door_sheet_code = text_buckets[fi].iter().any(|&ti| {
            let u = upper_vi_ascii_hint(&dwg.texts[ti].text);
            let t = u.trim();
            (t.starts_with("KT-C") || t.starts_with("KTC") || t.starts_with("CD-"))
                && t.len() <= 8
                && t.chars().last().is_some_and(|c| c.is_ascii_digit())
        });
        let has_qty_or_wh = combined_upper.contains("SO LUONG")
            || combined_upper.contains("SL:")
            || combined_upper.contains("SL :")
            || text_buckets[fi].iter().any(|&ti| parse_w_x_h_mm(&dwg.texts[ti].text).is_some());
        let has_door_plan_marks = text_buckets[fi]
            .iter()
            .filter(|&&ti| parse_door_or_glazing_mark(&dwg.texts[ti].text, &dwg.texts[ti].layer).is_some())
            .count();

        let sheet_kind = if combined_upper.contains("DANH MUC BAN VE")
            || combined_upper.contains("MUC LUC BAN VE")
            || combined_upper.contains("DRAWING LIST")
            || combined_upper.contains("SHEET INDEX")
        {
            "drawing_list"
        } else if has_door_acdb_table
            || combined_upper.contains("BANG THONG KE CUA")
            || combined_upper.contains("THONG KE CUA")
            || combined_upper.contains("DOOR SCHEDULE")
        {
            "door_schedule"
        } else if combined_upper.contains("CHI TIET CUA")
            || combined_upper.contains("CHI TIET VACH KINH")
            || combined_upper.contains("KICH THUOC CHI TIET")
            || combined_upper.contains("DOOR DETAIL")
            || (has_door_sheet_code && (door_material_hits >= 1 || has_qty_or_wh))
            || (door_material_hits >= 2 && has_qty_or_wh && !combined_upper.contains("MAT BANG"))
        {
            "door_detail"
        } else if combined_upper.contains("MAT CAT") || combined_upper.contains("SECTION") {
            "section"
        } else if combined_upper.contains("MAT DUNG") || combined_upper.contains("ELEVATION") {
            "elevation"
        } else if combined_upper.contains("GHI CHU CHUNG")
            || combined_upper.contains("GHI CHU CAU TAO")
            || combined_upper.contains("QUY UOC")
            || combined_upper.contains("GENERAL NOTES")
        {
            "general_notes"
        } else if combined_upper.contains("MAT BANG")
            || combined_upper.contains("FLOOR PLAN")
            || combined_upper.contains("BO TRI CUA")
            || combined_upper.contains("DINH VI CUA")
            || (has_door_plan_marks >= 4 && !has_door_sheet_code && !combined_upper.contains("SO LUONG"))
        {
            "floor_plan"
        } else {
            "other"
        };

        let floor_hint = detect_floor_hint(&best_title).or_else(|| detect_floor_hint(&combined_upper));
        *sheet_seq += 1;
        let title = if best_title.is_empty() {
            format!("{} #{}", dwg.drawing_name, *sheet_seq)
        } else {
            best_title
        };
        let (grid_axes, key_dimensions_mm, section_callouts, detail_callouts, material_notes, hatch_summaries) =
            extract_sheet_p03_metadata(dwg, &text_buckets[fi], &frames[fi]);
        let sh = ClassifiedDossierSheet {
            sheet_id: format!("SH-{:02}", *sheet_seq),
            drawing_name: dwg.drawing_name.clone(),
            is_active_drawing: dwg.is_active_drawing,
            sheet_kind: sheet_kind.into(),
            title,
            floor_hint,
            bounds: frames[fi],
            text_count: text_buckets[fi].len(),
            table_count: table_buckets[fi].len(),
            grid_axes,
            key_dimensions_mm,
            section_callouts,
            detail_callouts,
            material_notes,
            hatch_summaries,
        };
        out.push((sh, text_buckets[fi].clone(), table_buckets[fi].clone()));
    }
    out
}

/// Execute the full 7-stage architectural dossier search across active & sibling reference DWGs.
pub fn run_full_dossier_search(
    drawings: &[DossierDrawingScan],
    active_report: Option<&RecognitionReport>,
    query: &DossierSearchQuery,
) -> DossierSearchReport {
    let drawings_searched: Vec<String> = drawings.iter().map(|d| d.drawing_name.clone()).collect();
    let mut sheet_seq = 0usize;
    let mut all_sheets: Vec<(usize, ClassifiedDossierSheet, Vec<usize>, Vec<usize>)> = Vec::new();

    for (di, dwg) in drawings.iter().enumerate() {
        for (sh, tb, tbb) in segment_drawing_sheets(dwg, &mut sheet_seq) {
            all_sheets.push((di, sh, tb, tbb));
        }
    }

    let mut recovered_door_specs: Vec<RecoveredDoorSpec> = Vec::new();
    let mut recovered_level_specs: Vec<RecoveredLevelSpec> = Vec::new();
    let mut recovered_conventions: Vec<RecoveredConventionNote> = Vec::new();
    let mut stages_trace: Vec<DossierStageTrace> = Vec::new();

    // Helper to deduplicate recovered door specs by (mark, stage_found, source_drawing)
    let mut seen_door_keys: BTreeSet<(String, u8, String)> = BTreeSet::new();

    // =========================================================================
    // STAGE 1: Current Entity (Active Plan Observations)
    // =========================================================================
    let (s1_hits, s1_summary) = if let Some(rep) = active_report {
        let tagged = rep.openings.iter().filter(|o| o.project_mark.is_some()).count();
        let leveled = rep.spaces.iter().filter(|s| s.floor_level_m.is_some()).count();
        (
            tagged + leveled,
            format!(
                "Mặt bằng hiện tại có {}/{} cửa đã có mã trực tiếp và {}/{} phòng có cốt trực tiếp.",
                tagged,
                rep.openings.len(),
                leveled,
                rep.spaces.len()
            ),
        )
    } else {
        (0, "Không truyền active_plan_report cho bước 1; tiếp tục quét toàn bộ hồ sơ.".into())
    };
    stages_trace.push(DossierStageTrace {
        stage_number: 1,
        stage_name: "current_entity".into(),
        sheets_searched: usize::from(active_report.is_some()),
        hits_found: s1_hits,
        status: if s1_hits > 0 { "hit" } else { "searched_no_hit" }.into(),
        summary: s1_summary,
    });

    // =========================================================================
    // STAGE 2: Similar Peers on the Same Floor Plan
    // =========================================================================
    let mut s2_peer_map_by_block: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut s2_peer_map_by_width: BTreeMap<(String, i64), BTreeSet<String>> = BTreeMap::new();
    let mut s2_hits = 0usize;
    if let Some(rep) = active_report {
        for op in &rep.openings {
            if let Some(mark) = &op.project_mark {
                if op.mark_status == "matched" {
                    if let Some(bn) = &op.block_name {
                        if !bn.starts_with('*') && bn.len() > 2 {
                            s2_peer_map_by_block.entry(bn.to_uppercase()).or_default().insert(mark.clone());
                        }
                    }
                    let w_bucket = (op.width_mm / 40.0).round() as i64 * 40;
                    s2_peer_map_by_width
                        .entry((op.opening_role.clone(), w_bucket))
                        .or_default()
                        .insert(mark.clone());
                    s2_hits += 1;
                }
            }
        }
    }
    stages_trace.push(DossierStageTrace {
        stage_number: 2,
        stage_name: "same_plan_peers".into(),
        sheets_searched: usize::from(active_report.is_some()),
        hits_found: s2_hits,
        status: if s2_hits > 0 { "hit" } else { "searched_no_hit" }.into(),
        summary: format!(
            "Tìm thấy {} nhóm block cùng loại và {} nhóm bề rộng có mã xác minh trên cùng mặt bằng.",
            s2_peer_map_by_block.len(),
            s2_peer_map_by_width.len()
        ),
    });

    // =========================================================================
    // STAGE 3: Other Floors of the Same Project (Active DWG & Sibling DWGs)
    // =========================================================================
    let mut s3_sheets = 0usize;
    let mut s3_hits = 0usize;
    let mut s3_block_to_marks: BTreeMap<String, BTreeSet<(String, String, String)>> = BTreeMap::new();
    let mut raw_mm_elev_candidates: Vec<(String, f64, String, String, String)> = Vec::new();
    for &(di, ref sh, ref tb, _) in &all_sheets {
        if sh.sheet_kind != "floor_plan" {
            continue;
        }
        // Skip the active floor window itself in Stage 3
        if sh.is_active_drawing {
            if let Some(aw) = query.active_window {
                if bbox_iou_2d(&sh.bounds, &aw) > 0.35 {
                    continue;
                }
            }
        }
        s3_sheets += 1;
        let dwg = &drawings[di];
        // Match tag texts on other floor plans to nearby door/window blocks
        let mut plan_tags: Vec<(String, String, Point3D, String)> = Vec::new();
        for &ti in tb {
            let t = &dwg.texts[ti];
            if let Some((mark, fam)) = parse_door_or_glazing_mark(&t.text, &t.layer) {
                plan_tags.push((mark, fam, t.position, t.handle.clone()));
            }
            for line in t.text.lines() {
                if let Some((raw, elev, surf)) = parse_floor_level_line(line) {
                    recovered_level_specs.push(RecoveredLevelSpec {
                        floor_hint: sh.floor_hint.clone(),
                        raw_text: raw,
                        elevation_m: elev,
                        surface_kind: surf,
                        stage_found: 3,
                        source_drawing: dwg.drawing_name.clone(),
                        source_sheet: sh.title.clone(),
                        source_handle: t.handle.clone(),
                    });
                    s3_hits += 1;
                } else if let Some((raw_tok, val_mm)) = parse_signed_integer_elevation_mm_token(line) {
                    raw_mm_elev_candidates.push((
                        raw_tok,
                        val_mm,
                        dwg.drawing_name.clone(),
                        sh.title.clone(),
                        t.handle.clone(),
                    ));
                }
            }
        }
        for blk in &dwg.blocks {
            let Some(bb) = blk.bounds else { continue };
            let ctr = Point3D::xy(0.5 * (bb.min.x + bb.max.x), 0.5 * (bb.min.y + bb.max.y));
            if !point_in_bb_2d(ctr, &sh.bounds, 400.0) {
                continue;
            }
            if let Some((mark, fam, _, th)) = plan_tags
                .iter()
                .filter(|(_, _, tp, _)| distance_2d(*tp, ctr) <= 1600.0)
                .min_by(|a, b| distance_2d(a.2, ctr).total_cmp(&distance_2d(b.2, ctr)))
            {
                s3_block_to_marks
                    .entry(blk.block_name.to_uppercase())
                    .or_default()
                    .insert((mark.clone(), dwg.drawing_name.clone(), sh.title.clone()));
                let bw = (bb.max.x - bb.min.x).max(bb.max.y - bb.min.y);
                if seen_door_keys.insert((mark.clone(), 3, dwg.drawing_name.clone())) {
                    recovered_door_specs.push(RecoveredDoorSpec {
                        mark: mark.clone(),
                        tag_family: fam.clone(),
                        width_mm: Some((bw * 10.0).round() / 10.0),
                        height_mm: None,
                        quantity_note: None,
                        location_note: sh.floor_hint.clone(),
                        material_note: Some(format!("Block '{}' ở tầng khác", blk.block_name)),
                        stage_found: 3,
                        source_drawing: dwg.drawing_name.clone(),
                        source_sheet: sh.title.clone(),
                        source_handles: vec![blk.handle.clone(), th.clone()],
                        raw_excerpt: format!("{} -> block '{}' (rộng ~{:.0}mm)", mark, blk.block_name, bw),
                    });
                }
                s3_hits += 1;
            }
        }
    }
    stages_trace.push(DossierStageTrace {
        stage_number: 3,
        stage_name: "other_floors_same_project".into(),
        sheets_searched: s3_sheets,
        hits_found: s3_hits,
        status: if s3_sheets == 0 {
            "no_sheet_available_in_dossier"
        } else if s3_hits > 0 {
            "hit"
        } else {
            "searched_no_hit"
        }
        .into(),
        summary: format!(
            "Quét {s3_sheets} mặt bằng tầng khác: tìm thấy {s3_hits} đối chiếu cửa/cốt ({} tên block liên kết mã).",
            s3_block_to_marks.len()
        ),
    });

    // =========================================================================
    // STAGE 4: Door Schedule Tables (BOTH native AcDbTable AND exploded LINE+TEXT grids!)
    // =========================================================================
    let mut native_acdb_door_tables = 0usize;
    let mut exploded_door_schedules = 0usize;
    let mut s4_hits = 0usize;

    for &(di, ref sh, ref tb, ref tbb) in &all_sheets {
        let dwg = &drawings[di];
        // 4a. Native AcDbTable schedules anywhere in the sheet
        for &tbi in tbb {
            let tbl = &dwg.tables[tbi];
            let hdr = tbl
                .cells
                .iter()
                .take(3)
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
                .to_uppercase();
            if hdr.contains("CỬA") || hdr.contains("CUA") || hdr.contains("DOOR") {
                native_acdb_door_tables += 1;
                for row in tbl.cells.iter().skip(1) {
                    let row_str = row.join(" | ");
                    for cell in row.iter().take(2) {
                        if let Some((mark, fam)) = parse_door_or_glazing_mark(cell, "0") {
                            let wh = parse_w_x_h_mm(&row_str).or_else(|| {
                                let nums: Vec<f64> = row
                                    .iter()
                                    .filter_map(|c| c.trim().replace(',', ".").parse::<f64>().ok())
                                    .filter(|&v| (350.0..=6000.0).contains(&v))
                                    .collect();
                                if nums.len() >= 2 { Some((nums[0], nums[1])) } else { None }
                            });
                            if seen_door_keys.insert((mark.clone(), 4, dwg.drawing_name.clone())) {
                                recovered_door_specs.push(RecoveredDoorSpec {
                                    mark,
                                    tag_family: fam,
                                    width_mm: wh.map(|x| x.0),
                                    height_mm: wh.map(|x| x.1),
                                    quantity_note: None,
                                    location_note: None,
                                    material_note: None,
                                    stage_found: 4,
                                    source_drawing: dwg.drawing_name.clone(),
                                    source_sheet: sh.title.clone(),
                                    source_handles: vec![tbl.handle.clone()],
                                    raw_excerpt: row_str.chars().take(140).collect(),
                                });
                                s4_hits += 1;
                            }
                            break;
                        }
                    }
                }
            }
        }

        // 4b. Exploded `LINE + TEXT` schedule grids (e.g. `BẢNG THỐNG KÊ CỬA` in real Vietnamese DWGs & L12!)
        if sh.sheet_kind == "door_schedule" {
            exploded_door_schedules += 1;
            // Group texts into horizontal rows by Y coordinate
            let mut items: Vec<&DossierTextItem> = tb.iter().map(|&i| &dwg.texts[i]).collect();
            items.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
            let mut rows: Vec<Vec<&DossierTextItem>> = Vec::new();
            for it in items {
                let tol = (it.height * 1.4).clamp(110.0, 320.0);
                if let Some(last_row) = rows.last_mut() {
                    if (last_row[0].position.y - it.position.y).abs() <= tol {
                        last_row.push(it);
                        continue;
                    }
                }
                rows.push(vec![it]);
            }
            for row in &mut rows {
                row.sort_by(|a, b| a.position.x.total_cmp(&b.position.x));
                let row_joined = row
                    .iter()
                    .map(|t| normalize_vn_door_or_cad_token(&t.text))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let mut found_mark = None;
                for cell in row.iter().take(3) {
                    if let Some((m, fam)) = parse_door_or_glazing_mark(&cell.text, &cell.layer) {
                        found_mark = Some((m, fam, cell.handle.clone()));
                        break;
                    }
                }
                if let Some((mark, fam, mh)) = found_mark {
                    let wh = parse_w_x_h_mm(&row_joined).or_else(|| {
                        let nums: Vec<f64> = row
                            .iter()
                            .filter_map(|t| t.text.trim().parse::<f64>().ok())
                            .filter(|&v| (350.0..=6000.0).contains(&v))
                            .collect();
                        if nums.len() >= 2 { Some((nums[0], nums[1])) } else { None }
                    });
                    if seen_door_keys.insert((mark.clone(), 4, dwg.drawing_name.clone())) {
                        recovered_door_specs.push(RecoveredDoorSpec {
                            mark,
                            tag_family: fam,
                            width_mm: wh.map(|x| x.0),
                            height_mm: wh.map(|x| x.1),
                            quantity_note: None,
                            location_note: None,
                            material_note: None,
                            stage_found: 4,
                            source_drawing: dwg.drawing_name.clone(),
                            source_sheet: sh.title.clone(),
                            source_handles: vec![mh],
                            raw_excerpt: row_joined.chars().take(160).collect(),
                        });
                        s4_hits += 1;
                    }
                }
            }
        }
    }
    let s4_sheets = native_acdb_door_tables + exploded_door_schedules;
    stages_trace.push(DossierStageTrace {
        stage_number: 4,
        stage_name: "door_schedule_tables".into(),
        sheets_searched: s4_sheets,
        hits_found: s4_hits,
        status: if s4_sheets == 0 {
            "no_sheet_available_in_dossier"
        } else if s4_hits > 0 {
            "hit"
        } else {
            "searched_no_hit"
        }
        .into(),
        summary: format!(
            "Quét {native_acdb_door_tables} bảng AcDbTable và {exploded_door_schedules} bảng thống kê cửa dạng lưới chữ (LINE+TEXT): đọc được {s4_hits} mã cửa."
        ),
    });

    // =========================================================================
    // STAGE 5: Door Construction Detail Sheets (e.g. `03-CHI TIET CUA.dwg`, `Corpus-C` 493B8..498CF)
    // =========================================================================
    let mut s5_sheets = 0usize;
    let mut s5_hits = 0usize;
    for &(di, ref sh, ref tb, _) in &all_sheets {
        if sh.sheet_kind != "door_detail" {
            continue;
        }
        s5_sheets += 1;
        let dwg = &drawings[di];
        let sh_texts: Vec<&DossierTextItem> = tb.iter().map(|&i| &dwg.texts[i]).collect();

        // Collect all standalone door-mark anchors on this detail sheet for Voronoi ownership
        let mark_anchors: Vec<(usize, Vec<(String, String)>)> = sh_texts
            .iter()
            .enumerate()
            .filter_map(|(idx, t)| {
                let mut marks_here: Vec<(String, String)> = Vec::new();
                if let Some(m) = parse_door_or_glazing_mark(&t.text, &t.layer) {
                    marks_here.push(m);
                } else {
                    let up = upper_vi_ascii_hint(&t.text);
                    if up.contains("CHI TIET CUA") || up.contains("CHI TIET VACH") || up.contains("DOOR DETAIL") {
                        marks_here.extend(extract_marks_from_heading(&t.text));
                    }
                }
                if marks_here.is_empty() { None } else { Some((idx, marks_here)) }
            })
            .collect();

        for (anchor_idx, marks_here) in &mark_anchors {
            let t = sh_texts[*anchor_idx];
            // Gather nearby detail notes (`KÍCH THƯỚC CHI TIẾT`, `SỐ LƯỢNG`, `VỊ TRÍ`, `VẬT LIỆU`) within 4200 mm,
            // enforcing nearest-anchor Voronoi ownership so neighboring detail cards never steal each other's WxH.
            let mut wh: Option<(f64, f64)> = None;
            let mut best_wh_dist = f64::INFINITY;
            let mut qty: Option<String> = None;
            let mut loc: Option<String> = None;
            let mut mat: Option<String> = None;
            let mut handles = vec![t.handle.clone()];
            let mut excerpts = vec![normalize_vn_door_or_cad_token(&t.text)];

            for other in &sh_texts {
                if other.handle == t.handle {
                    continue;
                }
                let dist = distance_2d(t.position, other.position);
                if dist > 4200.0 {
                    continue;
                }
                let nearest_other_anchor = mark_anchors
                    .iter()
                    .filter(|(oi, _)| oi != anchor_idx)
                    .map(|(oi, _)| distance_2d(sh_texts[*oi].position, other.position))
                    .fold(f64::INFINITY, f64::min);
                if nearest_other_anchor + 10.0 < dist {
                    continue;
                }
                let clean = normalize_vn_door_or_cad_token(&other.text);
                let up = upper_vi_ascii_hint(&clean);
                if let Some(parsed) = parse_w_x_h_mm(&clean) {
                    if dist < best_wh_dist {
                        best_wh_dist = dist;
                        wh = Some(parsed);
                        handles.push(other.handle.clone());
                        excerpts.push(clean.chars().take(90).collect());
                    }
                }
                if qty.is_none() && up.contains("SO LUONG") {
                    qty = Some(clean.lines().next().unwrap_or("").trim().to_string());
                    handles.push(other.handle.clone());
                }
                if loc.is_none() && up.contains("VI TRI") {
                    loc = Some(clean.lines().next().unwrap_or("").trim().to_string());
                    handles.push(other.handle.clone());
                }
                if mat.is_none() && (up.contains("VAT LIEU") || up.contains("KINH") || up.contains("GO") || up.contains("NHOM") || up.contains("EUROWINDOW")) {
                    mat = Some(clean.lines().take(2).collect::<Vec<_>>().join(" "));
                }
            }

            // Fallback to nearby Dimensions inside the detail sheet if text had no `W x H`
            if wh.is_none() {
                let mut dims_near: Vec<f64> = dwg
                    .dimensions
                    .iter()
                    .filter(|d| {
                        d.bounds.is_some_and(|b| {
                            let dc = Point3D::xy(0.5 * (b.min.x + b.max.x), 0.5 * (b.min.y + b.max.y));
                            distance_2d(dc, t.position) <= 3200.0
                        }) && (450.0..=5000.0).contains(&d.measurement)
                    })
                    .map(|d| (d.measurement * 10.0).round() / 10.0)
                    .collect();
                dims_near.sort_by(|a, b| a.total_cmp(b));
                dims_near.dedup_by(|a, b| (*a - *b).abs() < 15.0);
                if dims_near.len() >= 2 {
                    wh = Some((dims_near[0], *dims_near.last().unwrap()));
                }
            }

            handles.sort();
            handles.dedup();
            for (mark, fam) in marks_here {
                if seen_door_keys.insert((mark.clone(), 5, dwg.drawing_name.clone())) {
                    recovered_door_specs.push(RecoveredDoorSpec {
                        mark: mark.clone(),
                        tag_family: fam.clone(),
                        width_mm: wh.map(|x| x.0),
                        height_mm: wh.map(|x| x.1),
                        quantity_note: qty.clone(),
                        location_note: loc.clone(),
                        material_note: mat.clone(),
                        stage_found: 5,
                        source_drawing: dwg.drawing_name.clone(),
                        source_sheet: sh.title.clone(),
                        source_handles: handles.clone(),
                        raw_excerpt: excerpts.join(" | ").chars().take(160).collect(),
                    });
                    s5_hits += 1;
                }
            }
        }

        // P0.3/alpha.10: Also extract door marks from attributed door-tag/card blocks inside detail sheets (e.g. `khcua`, `VHC4`)!
        for blk in &dwg.blocks {
            if blk.attributes.is_empty() {
                continue;
            }
            let Some(bb) = blk.bounds else { continue; };
            let bctr = Point3D::xy(0.5 * (bb.min.x + bb.max.x), 0.5 * (bb.min.y + bb.max.y));
            if !point_in_bb_2d(bctr, &sh.bounds, 600.0) {
                continue;
            }
            let bnu = upper_vi_ascii_hint(&blk.block_name);
            let is_door_tag_blk = bnu.contains("CUA") || bnu.contains("DOOR") || bnu.contains("VHC") || bnu.contains("KH");
            if !is_door_tag_blk {
                continue;
            }
            for aval in blk.attributes.values() {
                let norm = normalize_vn_door_or_cad_token(aval).trim().to_string();
                let parsed = parse_door_or_glazing_mark(&norm, &blk.layer).or_else(|| {
                    // Also recognize concise project door codes inside explicit door-tag blocks (e.g. L1..L3, DWC, ĐR, DR)
                    let up = norm.to_uppercase();
                    if matches!(up.as_str(), "DWC" | "ĐR" | "DR" | "L1" | "L2" | "L3" | "L4" | "C1" | "C2" | "C3") {
                        Some((norm.clone(), "door".into()))
                    } else {
                        None
                    }
                });
                if let Some((mark, fam)) = parsed {
                    if seen_door_keys.insert((mark.clone(), 5, dwg.drawing_name.clone())) {
                        recovered_door_specs.push(RecoveredDoorSpec {
                            mark,
                            tag_family: fam,
                            width_mm: None,
                            height_mm: None,
                            quantity_note: None,
                            location_note: None,
                            material_note: None,
                            stage_found: 5,
                            source_drawing: dwg.drawing_name.clone(),
                            source_sheet: sh.title.clone(),
                            source_handles: vec![blk.handle.clone()],
                            raw_excerpt: format!("Block '{}' attr '{}'", blk.block_name, norm),
                        });
                        s5_hits += 1;
                    }
                }
            }
        }
    }
    stages_trace.push(DossierStageTrace {
        stage_number: 5,
        stage_name: "door_details".into(),
        sheets_searched: s5_sheets,
        hits_found: s5_hits,
        status: if s5_sheets == 0 {
            "no_sheet_available_in_dossier"
        } else if s5_hits > 0 {
            "hit"
        } else {
            "searched_no_hit"
        }
        .into(),
        summary: format!(
            "Quét {s5_sheets} tờ chi tiết cấu tạo cửa: trích xuất được {s5_hits} hồ sơ mã cửa kèm kích thước/vật liệu."
        ),
    });

    // =========================================================================
    // STAGE 6: Elevations and Sections (`MẶT ĐỨNG`, `MẶT CẮT`) + Alpha.12 P2 Anomalies & Opening Links
    // =========================================================================
    let mut s6_sheets = 0usize;
    let mut s6_hits = 0usize;
    let mut seen_lvl_keys: BTreeSet<(String, i64, String)> = BTreeSet::new();
    let mut opening_elevation_links: Vec<OpeningElevationLink> = Vec::new();
    let mut seen_elev_open_keys: BTreeSet<(String, String, String)> = BTreeSet::new();

    for &(di, ref sh, ref tb, _) in &all_sheets {
        if sh.sheet_kind != "section" && sh.sheet_kind != "elevation" {
            continue;
        }
        s6_sheets += 1;
        let dwg = &drawings[di];
        let sh_texts: Vec<&DossierTextItem> = tb.iter().map(|&i| &dwg.texts[i]).collect();

        for t in &sh_texts {
            for line in t.text.lines() {
                if let Some((raw, elev, surf)) = parse_floor_level_line(line) {
                    // Find nearest floor label on the same horizontal datum line (|dy| <= 1200 mm)
                    let near_floor = sh_texts
                        .iter()
                        .filter(|o| (o.position.y - t.position.y).abs() <= 1200.0)
                        .find_map(|o| detect_floor_hint(&o.text));
                    let ek = (dwg.drawing_name.clone(), (elev * 1000.0).round() as i64, sh.title.clone());
                    if seen_lvl_keys.insert(ek) {
                        recovered_level_specs.push(RecoveredLevelSpec {
                            floor_hint: near_floor.or_else(|| sh.floor_hint.clone()),
                            raw_text: raw,
                            elevation_m: elev,
                            surface_kind: surf,
                            stage_found: 6,
                            source_drawing: dwg.drawing_name.clone(),
                            source_sheet: sh.title.clone(),
                            source_handle: t.handle.clone(),
                        });
                        s6_hits += 1;
                    }
                } else if let Some((raw_tok, val_mm)) = parse_signed_integer_elevation_mm_token(line) {
                    raw_mm_elev_candidates.push((
                        raw_tok,
                        val_mm,
                        dwg.drawing_name.clone(),
                        sh.title.clone(),
                        t.handle.clone(),
                    ));
                }
            }

            // Alpha.12 P2: Cross-link door/window marks visible on elevations/sections with nearby WxH / dims
            if let Some((mark, fam)) = parse_door_or_glazing_mark(&t.text, &t.layer) {
                if seen_elev_open_keys.insert((mark.clone(), dwg.drawing_name.clone(), sh.title.clone())) {
                    let mut wh: Option<(f64, f64)> = None;
                    for other in &sh_texts {
                        if distance_2d(t.position, other.position) <= 2600.0 {
                            if let Some(p) = parse_w_x_h_mm(&other.text) {
                                wh = Some(p);
                                break;
                            }
                        }
                    }
                    let mut height_mm = wh.map(|x| x.1);
                    let mut width_mm = wh.map(|x| x.0);
                    let mut sill_mm: Option<f64> = None;
                    if height_mm.is_none() {
                        let mut near_dims: Vec<f64> = dwg
                            .dimensions
                            .iter()
                            .filter(|d| {
                                d.bounds.is_some_and(|b| {
                                    let dc = Point3D::xy(0.5 * (b.min.x + b.max.x), 0.5 * (b.min.y + b.max.y));
                                    distance_2d(dc, t.position) <= 2500.0
                                }) && (500.0..=4500.0).contains(&d.measurement)
                            })
                            .map(|d| (d.measurement * 10.0).round() / 10.0)
                            .collect();
                        near_dims.sort_by(|a, b| a.total_cmp(b));
                        if let Some(&h) = near_dims.iter().find(|&&v| (1800.0..=3600.0).contains(&v)) {
                            height_mm = Some(h);
                        }
                        if fam == "window" {
                            if let Some(&sill) = near_dims.iter().find(|&&v| (600.0..=1400.0).contains(&v)) {
                                sill_mm = Some(sill);
                            }
                        }
                        if width_mm.is_none() {
                            if let Some(&w) = near_dims.iter().find(|&&v| (600.0..=3600.0).contains(&v) && Some(v) != height_mm && Some(v) != sill_mm) {
                                width_mm = Some(w);
                            }
                        }
                    }
                    opening_elevation_links.push(OpeningElevationLink {
                        mark,
                        tag_family: fam,
                        width_mm,
                        height_mm,
                        sill_height_mm: sill_mm,
                        source_drawing: dwg.drawing_name.clone(),
                        source_sheet: sh.title.clone(),
                        source_handle: t.handle.clone(),
                        raw_excerpt: normalize_vn_door_or_cad_token(&t.text),
                    });
                }
            }
        }
    }
    stages_trace.push(DossierStageTrace {
        stage_number: 6,
        stage_name: "elevations_and_sections".into(),
        sheets_searched: s6_sheets,
        hits_found: s6_hits,
        status: if s6_sheets == 0 {
            "no_sheet_available_in_dossier"
        } else if s6_hits > 0 {
            "hit"
        } else {
            "searched_no_hit"
        }
        .into(),
        summary: format!(
            "Quét {s6_sheets} bản vẽ mặt đứng & mặt cắt: trích xuất được {s6_hits} mốc cao độ tầng/sàn."
        ),
    });

    // =========================================================================
    // STAGE 7: General Project Notes and Conventions (`GHI CHÚ CHUNG`, `QUY ƯỚC`)
    // =========================================================================
    let mut s7_sheets = 0usize;
    let mut seen_notes: BTreeSet<String> = BTreeSet::new();
    for &(di, ref sh, ref tb, _) in &all_sheets {
        let dwg = &drawings[di];
        let is_note_sheet = sh.sheet_kind == "general_notes";
        if is_note_sheet {
            s7_sheets += 1;
        }
        for &ti in tb {
            let t = &dwg.texts[ti];
            let clean = normalize_vn_door_or_cad_token(&t.text);
            let up = clean.to_uppercase();
            if clean.chars().count() < 10 {
                continue;
            }
            let cat = if up.contains("WC") && (up.contains("ÂM") || up.contains("HẠ CỐT") || up.contains("-0.0") || up.contains("50MM") || up.contains("30MM")) {
                Some("wc_floor_drop_rule")
            } else if up.contains("CỐT HOÀN THIỆN") || up.contains("CỐT KẾT CẤU") || up.contains("CAO ĐỘ") || up.contains("FFL") || up.contains("SSL") {
                Some("level_datum_convention")
            } else if up.contains("QUY ƯỚC") || up.contains("GHI CHÚ CHUNG") || up.contains("TIÊU CHUẨN") || up.contains("ĐƠN VỊ TÍNH") {
                Some("project_general_note")
            } else if up.contains("TƯỜNG XÂY") || up.contains("GẠCH ỐNG") || up.contains("BỀ DÀY TƯỜNG") {
                Some("wall_construction_note")
            } else if is_note_sheet && (up.contains("CỬA") || up.contains("KÍNH") || up.contains("SƠN")) {
                Some("material_or_door_convention")
            } else {
                None
            };
            if let Some(c) = cat {
                let key = format!("{c}:{}", up.chars().take(60).collect::<String>());
                if seen_notes.insert(key) {
                    recovered_conventions.push(RecoveredConventionNote {
                        category: c.into(),
                        text: clean.chars().take(240).collect(),
                        source_drawing: dwg.drawing_name.clone(),
                        source_sheet: sh.title.clone(),
                        source_handle: t.handle.clone(),
                    });
                }
            }
        }
    }
    let s7_hits = recovered_conventions.len();
    stages_trace.push(DossierStageTrace {
        stage_number: 7,
        stage_name: "general_notes_and_conventions".into(),
        sheets_searched: s7_sheets.max(all_sheets.len()),
        hits_found: s7_hits,
        status: if s7_hits > 0 { "hit" } else { "searched_no_hit" }.into(),
        summary: format!(
            "Quét ghi chú chung & quy ước dự án trên {} bản vẽ: tìm thấy {s7_hits} quy ước áp dụng.",
            drawings.len()
        ),
    });

    // =========================================================================
    // Door Schedule Origin Audit (P0: reconciles actual project marks vs `CD-01..CD-04`!)
    // =========================================================================
    let discovered_marks: Vec<String> = recovered_door_specs
        .iter()
        .map(|s| s.mark.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let discovered_families: Vec<String> = discovered_marks
        .iter()
        .map(|m| {
            let pfx: String = m.chars().take_while(|c| c.is_alphabetic()).collect();
            format!("{pfx}*")
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut requested_prefix_audit: BTreeMap<String, String> = BTreeMap::new();
    let prefixes_to_check: Vec<String> = if query.requested_mark_prefixes.is_empty() {
        vec!["CD-".into(), "CĐ-".into()]
    } else {
        query.requested_mark_prefixes.clone()
    };
    for pfx in prefixes_to_check {
        let pu = pfx.to_uppercase();
        let matched: Vec<String> = discovered_marks
            .iter()
            .filter(|m| m.to_uppercase().starts_with(&pu))
            .cloned()
            .collect();
        let status = if matched.is_empty() {
            format!(
                "KHÔNG TỒN TẠI trong hồ sơ DWG hiện có (hồ sơ thực tế dùng nhóm mã: {})",
                if discovered_families.is_empty() {
                    "chưa có bảng/chi tiết cửa".to_string()
                } else {
                    discovered_families.join(", ")
                }
            )
        } else {
            format!("TÌM THẤY {} mã trong hồ sơ: {}", matched.len(), matched.join(", "))
        };
        requested_prefix_audit.insert(pfx, status);
    }

    let origin_summary = format!(
        "Hồ sơ có {} bảng cửa AcDbTable, {} bảng cửa lưới chữ (LINE+TEXT) và {} tờ chi tiết cửa; tổng {} mã cửa gốc ({}).",
        native_acdb_door_tables,
        exploded_door_schedules,
        s5_sheets,
        discovered_marks.len(),
        if discovered_families.is_empty() { "không có".into() } else { discovered_families.join(", ") }
    );
    let door_schedule_origin_audit = DoorScheduleOriginAudit {
        native_acdb_door_tables_found: native_acdb_door_tables,
        exploded_text_door_schedules_found: exploded_door_schedules,
        door_detail_sheets_found: s5_sheets,
        discovered_mark_families: discovered_families,
        discovered_marks,
        requested_prefix_audit,
        summary: origin_summary,
    };

    // =========================================================================
    // Synthesize P2 7-Field Resolutions for Missing Targets on the Active Plan
    // =========================================================================
    let mut target_resolutions: Vec<StructuredClaimResolution> = Vec::new();
    let mut claim_seq = 0usize;

    if let Some(rep) = active_report {
        // Resolve untagged physical openings using Stages 2 -> 3 -> 4 -> 5
        for op in &rep.openings {
            if op.project_mark.is_some() && op.mark_status == "matched" {
                continue;
            }
            claim_seq += 1;
            target_resolutions.push(resolve_missing_opening_p2(
                claim_seq,
                op,
                &s2_peer_map_by_block,
                &s2_peer_map_by_width,
                &s3_block_to_marks,
                &recovered_door_specs,
            ));
        }

        // Resolve spaces missing floor levels using Stages 3 -> 6 -> 7
        for sp in &rep.spaces {
            if sp.floor_level_m.is_some() && sp.floor_level_status == "verified_note" {
                continue;
            }
            claim_seq += 1;
            target_resolutions.push(resolve_missing_level_p2(
                claim_seq,
                sp,
                query.target_floor.as_deref().or(if rep.floor_label.is_empty() {
                    None
                } else {
                    Some(rep.floor_label.as_str())
                }),
                &recovered_level_specs,
                &recovered_conventions,
            ));
        }
    }

    let sheets_discovered: Vec<ClassifiedDossierSheet> =
        all_sheets.into_iter().map(|(_, s, _, _)| s).collect();
    let cross_drawing_alignment = Some(build_cross_drawing_alignment(&sheets_discovered));
    let eff_target_floor = query
        .target_floor
        .as_deref()
        .or_else(|| active_report.and_then(|r| if r.floor_label.is_empty() { None } else { Some(r.floor_label.as_str()) }));
    let multi_floor_links = Some(build_multi_floor_link_report(
        eff_target_floor,
        &sheets_discovered,
        &recovered_level_specs,
        &raw_mm_elev_candidates,
        opening_elevation_links,
    ));

    DossierSearchReport {
        drawings_searched,
        sheets_discovered,
        stages_trace,
        door_schedule_origin_audit,
        cross_drawing_alignment,
        multi_floor_links,
        recovered_door_specs,
        recovered_level_specs,
        recovered_conventions,
        target_resolutions,
    }
}

/// Alpha.12 P2: Build ordered vertical story stack (`below_floor + target_floor + above_floor`),
/// detect missing-decimal elevation anomalies (`+5970` vs meter peers `+6.000`), and attach elevation opening links.
fn build_multi_floor_link_report(
    target_floor: Option<&str>,
    sheets: &[ClassifiedDossierSheet],
    levels: &[RecoveredLevelSpec],
    raw_mm_candidates: &[(String, f64, String, String, String)],
    opening_elevation_links: Vec<OpeningElevationLink>,
) -> MultiFloorLinkReport {
    let mut by_floor: BTreeMap<String, StoryStackEntry> = BTreeMap::new();

    for sh in sheets {
        if let Some(fh) = &sh.floor_hint {
            let entry = by_floor.entry(fh.clone()).or_insert_with(|| StoryStackEntry {
                floor_label: fh.clone(),
                canonical_rank: canonical_floor_rank(fh),
                elevation_m: None,
                surface_kind: String::new(),
                floor_to_floor_above_mm: None,
                plan_sheet_ids: vec![],
                section_elevation_sheets: vec![],
                source_handles: vec![],
            });
            if sh.sheet_kind == "floor_plan" && !entry.plan_sheet_ids.contains(&sh.sheet_id) {
                entry.plan_sheet_ids.push(sh.sheet_id.clone());
            } else if (sh.sheet_kind == "section" || sh.sheet_kind == "elevation")
                && !entry.section_elevation_sheets.contains(&sh.sheet_id)
            {
                entry.section_elevation_sheets.push(sh.sheet_id.clone());
            }
        }
    }

    // Prefer Stage 6 (section/elevation) over Stage 3 (floor plan) when assigning floor elevation
    let mut sorted_lvls: Vec<&RecoveredLevelSpec> = levels.iter().collect();
    sorted_lvls.sort_by_key(|lv| if lv.stage_found == 6 { 0 } else { 1 });
    let floor_label_plausible_for_elev = |lbl: &str, elev_m: f64| -> bool {
        let rk = canonical_floor_rank(lbl);
        if rk < 0 && elev_m > 0.5 {
            return false; // Basement cannot sit at +23.25m!
        }
        if rk == 0 && (elev_m > 2.0 || elev_m < -1.0) {
            return false; // Ground floor cannot sit at +12m or -3m!
        }
        if rk >= 10 && elev_m < 1.5 {
            return false; // Upper story cannot sit below +1.5m!
        }
        true
    };
    for lv in sorted_lvls {
        let fl = lv
            .floor_hint
            .as_deref()
            .filter(|fh| floor_label_plausible_for_elev(fh, lv.elevation_m))
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("Cao độ {:+.3}m", lv.elevation_m));
        let entry = by_floor.entry(fl.clone()).or_insert_with(|| StoryStackEntry {
            floor_label: fl.clone(),
            canonical_rank: canonical_floor_rank(&fl),
            elevation_m: None,
            surface_kind: String::new(),
            floor_to_floor_above_mm: None,
            plan_sheet_ids: vec![],
            section_elevation_sheets: vec![],
            source_handles: vec![],
        });
        if entry.elevation_m.is_none() {
            entry.elevation_m = Some(lv.elevation_m);
            entry.surface_kind = lv.surface_kind.clone();
        }
        if !entry.source_handles.contains(&lv.source_handle) {
            entry.source_handles.push(lv.source_handle.clone());
        }
        if lv.stage_found == 6 && !entry.section_elevation_sheets.contains(&lv.source_sheet) {
            entry.section_elevation_sheets.push(lv.source_sheet.clone());
        }
    }

    let mut stack: Vec<StoryStackEntry> = by_floor.into_values().collect();
    stack.sort_by(|a, b| {
        match (a.elevation_m, b.elevation_m) {
            (Some(ea), Some(eb)) => ea.total_cmp(&eb),
            _ => a.canonical_rank.cmp(&b.canonical_rank),
        }
        .then_with(|| a.floor_label.cmp(&b.floor_label))
    });

    for i in 0..stack.len().saturating_sub(1) {
        if let (Some(e0), Some(e1)) = (stack[i].elevation_m, stack[i + 1].elevation_m) {
            let diff_mm = ((e1 - e0) * 1000.0).round();
            if diff_mm > 500.0 {
                stack[i].floor_to_floor_above_mm = Some(diff_mm);
            }
        }
    }

    let target_norm = target_floor.map(upper_vi_ascii_hint);
    let target_rank = target_floor.map(canonical_floor_rank);
    let target_idx = target_norm.as_ref().and_then(|tn| {
        stack
            .iter()
            .position(|e| upper_vi_ascii_hint(&e.floor_label) == *tn)
            .or_else(|| {
                // Match Vietnamese North/South floor aliases via canonical_rank (e.g. "Lầu 1" == "Tầng 2" -> rank 10!)
                target_rank.and_then(|tr| {
                    stack
                        .iter()
                        .position(|e| e.canonical_rank == tr && e.elevation_m.is_some())
                        .or_else(|| stack.iter().position(|e| e.canonical_rank == tr))
                })
            })
    });
    let below = target_idx
        .and_then(|i| if i > 0 { Some(stack[i - 1].floor_label.clone()) } else { None });
    let above = target_idx.and_then(|i| {
        if i + 1 < stack.len() {
            Some(stack[i + 1].floor_label.clone())
        } else {
            None
        }
    });

    // Detect elevation format anomalies when sibling meter-formatted datums exist (`levels.len() >= 1`)
    let mut anomalies: Vec<ElevationFormatAnomaly> = Vec::new();
    let mut seen_anom: BTreeSet<(String, String, String)> = BTreeSet::new();
    let meter_peers: Vec<f64> = levels.iter().map(|l| l.elevation_m).collect();
    if !meter_peers.is_empty() {
        for (raw_txt, val_mm, dwg_name, sheet_title, handle) in raw_mm_candidates {
            if !seen_anom.insert((raw_txt.clone(), dwg_name.clone(), handle.clone())) {
                continue;
            }
            let implied_m = *val_mm / 1000.0;
            let nearest = meter_peers
                .iter()
                .copied()
                .min_by(|a, b| (a - implied_m).abs().total_cmp(&(b - implied_m).abs()));
            let delta_mm = nearest.map(|p| ((implied_m - p) * 1000.0).round());
            anomalies.push(ElevationFormatAnomaly {
                raw_text: raw_txt.clone(),
                parsed_raw_value: *val_mm,
                suspected_issue: "missing_decimal_point_mm_vs_meter".into(),
                implied_meter_value: (implied_m * 1000.0).round() / 1000.0,
                nearest_peer_elevation_m: nearest,
                delta_to_peer_mm: delta_mm,
                source_drawing: dwg_name.clone(),
                source_sheet: sheet_title.clone(),
                source_handle: handle.clone(),
                note: format!(
                    "Mốc cao độ '{}' thiếu dấu chấm thập phân (dạng mm) trong khi các mốc cùng hồ sơ ghi theo mét; quy đổi hàm ý {:+.3} m{}.",
                    raw_txt,
                    implied_m,
                    nearest
                        .map(|p| format!(" (lệch {:+.0} mm so với mốc lân cận {:+.3} m)", (implied_m - p) * 1000.0, p))
                        .unwrap_or_default()
                ),
            });
        }
    }

    let summary = format!(
        "Chuỗi tầng dọc gồm {} tầng ({}); tầng mục tiêu={:?} (dưới={:?}, trên={:?}); phát hiện {} bất thường định dạng cao độ và {} liên kết cửa trên mặt đứng/mặt cắt.",
        stack.len(),
        stack
            .iter()
            .map(|e| match e.elevation_m {
                Some(v) => format!("{} ({:+.3}m)", e.floor_label, v),
                None => e.floor_label.clone(),
            })
            .collect::<Vec<_>>()
            .join(" -> "),
        target_floor,
        below,
        above,
        anomalies.len(),
        opening_elevation_links.len()
    );

    MultiFloorLinkReport {
        target_floor: target_floor.map(|s| s.to_string()),
        target_story_index: target_idx,
        adjacent_below_floor: below,
        adjacent_above_floor: above,
        story_stack: stack,
        elevation_format_anomalies: anomalies,
        opening_elevation_links,
        summary,
    }
}

fn resolve_missing_opening_p2(
    claim_seq: usize,
    op: &RecognizedOpening,
    s2_by_block: &BTreeMap<String, BTreeSet<String>>,
    s2_by_width: &BTreeMap<(String, i64), BTreeSet<String>>,
    s3_by_block: &BTreeMap<String, BTreeSet<(String, String, String)>>,
    dossier_specs: &[RecoveredDoorSpec],
) -> StructuredClaimResolution {
    let mut observed = vec![format!(
        "{} ({}, rộng {:.0} mm, sâu {:.0} mm, handle={}, layer='{}', block={:?})",
        op.opening_id,
        op.opening_role,
        op.width_mm,
        op.depth_mm,
        op.provenance.handle,
        op.provenance.layer,
        op.block_name
    )];
    if op.is_rough_candidate {
        observed.push("Ứng viên ô mở sơ phác (không có cánh/block cửa vật lý).".into());
    }

    let mut support: Vec<String> = Vec::new();
    let mut contra: Vec<String> = Vec::new();
    let mut competing: Vec<String> = Vec::new();
    let mut next_search: Vec<String> = Vec::new();
    let mut candidate_marks: BTreeMap<String, (u8, f64)> = BTreeMap::new();

    if !op.is_rough_candidate {
        // Stage 2: Same-plan exact block peer
        if let Some(bn) = &op.block_name {
            let bnu = bn.to_uppercase();
            if let Some(marks) = s2_by_block.get(&bnu) {
                for m in marks {
                    support.push(format!(
                        "Bước 2 (cùng mặt bằng): block trùng tên '{}' mang mã xác minh '{}'",
                        bn, m
                    ));
                    candidate_marks.entry(m.clone()).or_insert((2, 0.84));
                }
            }
            // Stage 3: Other floors exact block peer
            if let Some(entries) = s3_by_block.get(&bnu) {
                for (m, dwg, sh) in entries {
                    support.push(format!(
                        "Bước 3 (tầng khác): block '{}' mang mã '{}' tại {} / {}",
                        bn, m, dwg, sh
                    ));
                    candidate_marks.entry(m.clone()).or_insert((3, 0.82));
                }
            }
        }
        // Stage 2 width peer (lower confidence unless corroborated)
        let wb = (op.width_mm / 40.0).round() as i64 * 40;
        if let Some(wmarks) = s2_by_width.get(&(op.opening_role.clone(), wb)) {
            if wmarks.len() > 1 {
                contra.push(format!(
                    "Bước 2: cùng bề rộng ~{wb} mm tồn tại nhiều mã khác nhau ({}) — bề rộng đơn lẻ không đủ phân biệt.",
                    wmarks.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            } else if let Some(m) = wmarks.iter().next() {
                support.push(format!(
                    "Bước 2: cửa cùng phân loại '{}' & bề rộng ~{wb} mm trên cùng mặt bằng mang mã '{}'",
                    op.opening_role, m
                ));
                candidate_marks.entry(m.clone()).or_insert((2, 0.68));
            }
        }
        // Stage 4 & 5: Door schedule / detail sheets matching width ± 45 mm and compatible family!
        for sp in dossier_specs {
            if sp.stage_found != 4 && sp.stage_found != 5 {
                continue;
            }
            if sp.tag_family != op.opening_role && !(op.opening_role == "door" && sp.tag_family == "door") {
                continue;
            }
            if let Some(sw) = sp.width_mm {
                if (sw - op.width_mm).abs() <= 45.0 {
                    support.push(format!(
                        "Bước {} ({} / {}): mã '{}' có kích thước rộng {:.0} mm{} (handles: {})",
                        sp.stage_found,
                        sp.source_drawing,
                        sp.source_sheet,
                        sp.mark,
                        sw,
                        sp.height_mm.map(|h| format!(" × cao {:.0} mm", h)).unwrap_or_default(),
                        sp.source_handles.join(",")
                    ));
                    let entry = candidate_marks.entry(sp.mark.clone()).or_insert((sp.stage_found, 0.78));
                    entry.1 = entry.1.max(0.86);
                }
            }
        }
    }

    let (status, conclusion, recovered_val, recovered_stage, confidence) = if op.is_rough_candidate {
        competing.push("Ô chờ lắp cửa đi / cửa sổ chưa vẽ cánh".into());
        competing.push("Lối thông không lắp cửa (open portal)".into());
        next_search.push("Bổ sung chi tiết cánh cửa / bảng thống kê cửa từ KTS.".into());
        (
            "unknown_after_7_stage_search".into(),
            "UNKNOWN — Ô mở sơ phác chỉ đo được bề rộng, không đủ căn cứ gán mã cửa chính thức.".into(),
            None,
            None,
            0.35,
        )
    } else if candidate_marks.len() == 1 {
        let (mark, (st, conf)) = candidate_marks.into_iter().next().unwrap();
        let has_schedule_or_detail = dossier_specs.iter().any(|s| s.mark == mark && (s.stage_found == 4 || s.stage_found == 5));
        let st_str = if has_schedule_or_detail && contra.is_empty() && conf >= 0.82 {
            "verified_from_dossier"
        } else {
            competing.push(format!("Khả năng dùng mã '{}' theo đối chiếu bước {st}", mark));
            competing.push("Khả năng là mã biến thể khác cùng bề rộng nhưng khác vật liệu/chiều cao".into());
            next_search.push("Đối chiếu bản chi tiết cửa & xác nhận KTS trước khi ghi vào DWG.".into());
            "candidate_requires_confirmation"
        };
        (
            st_str.into(),
            format!(
                "{} — Đề xuất khôi phục mã '{}' từ bước {} toàn bộ hồ sơ.",
                if st_str == "verified_from_dossier" { "ĐỦ BẰNG CHỨNG HỒ SƠ" } else { "ỨNG VIÊN CẦN XÁC NHẬN" },
                mark, st
            ),
            Some(mark),
            Some(st),
            conf,
        )
    } else if candidate_marks.len() > 1 {
        let list: Vec<String> = candidate_marks.keys().cloned().collect();
        contra.push(format!(
            "Xung đột nhiều mã ứng viên tương thích cùng bề rộng/block: {}",
            list.join(" vs ")
        ));
        for m in &list {
            competing.push(format!("Có thể là mã '{m}'"));
        }
        next_search.push("Kiểm tra ký hiệu chi tiết cánh, vật liệu hoặc hỏi KTS chọn giữa các mã ứng viên.".into());
        (
            "conflict_needs_architect".into(),
            format!("XUNG ĐỘT — Không tự chọn giữa {} khi thiếu bằng chứng phân biệt.", list.join(" / ")),
            None,
            None,
            0.40,
        )
    } else {
        competing.push("Cửa/vách kính chưa có trong bảng thống kê hoặc bảng chi tiết cửa chưa nạp vào hồ sơ tham chiếu".into());
        next_search.push("Cung cấp tệp bảng thống kê cửa / chi tiết cửa tương ứng (Bước 4–5).".into());
        (
            "unknown_after_7_stage_search".into(),
            "UNKNOWN — Đã tìm đủ 7 bước hồ sơ nhưng không có bằng chứng mã cửa tương ứng.".into(),
            None,
            None,
            0.25,
        )
    };

    StructuredClaimResolution {
        claim_id: format!("CLM-{claim_seq:03}"),
        claim_kind: "door_mark".into(),
        stable_target_id: op.stable_target_id.clone(),
        display_ref: op.opening_id.clone(),
        observed_data: observed,
        supporting_evidence: support,
        contradicting_evidence: contra,
        competing_interpretations: competing,
        next_information_to_search: next_search,
        status,
        conclusion,
        recovered_value: recovered_val,
        recovered_stage,
        confidence,
        implementation_conditions: vec![
            "Chỉ ghi sau khi kiến trúc sư xác nhận mã cửa và đính kèm StableTargetId (drawing + revision + handle + block_instance_path).".into(),
            "Bắt buộc kiểm tra placement_guard không va chạm và chạy lại idempotent 0 trùng lặp.".into(),
        ],
    }
}

fn resolve_missing_level_p2(
    claim_seq: usize,
    sp: &RecognizedSpace,
    target_floor: Option<&str>,
    level_specs: &[RecoveredLevelSpec],
    conventions: &[RecoveredConventionNote],
) -> StructuredClaimResolution {
    let is_wc = sp.proposed_function_code == "wc"
        || sp.proposed_function_code == "phong_tam"
        || sp.existing_name.as_deref().is_some_and(|n| n.to_uppercase().contains("WC"));
    let observed = vec![format!(
        "{} (tên hiện có={:?}, công năng='{}', diện tích={:.2} m², trạng thái cốt='{}')",
        sp.space_id, sp.existing_name, sp.proposed_function, sp.area_m2, sp.floor_level_status
    )];
    let mut support: Vec<String> = Vec::new();
    let mut contra: Vec<String> = Vec::new();
    let mut competing: Vec<String> = Vec::new();
    let mut next_search: Vec<String> = Vec::new();

    // Filter Stage 6 (section/elevation) & Stage 3 level specs matching `target_floor`
    let floor_norm = target_floor.map(upper_vi_ascii_hint).unwrap_or_default();
    let matching_lvls: Vec<&RecoveredLevelSpec> = level_specs
        .iter()
        .filter(|lv| {
            !floor_norm.is_empty()
                && lv
                    .floor_hint
                    .as_deref()
                    .is_some_and(|fh| upper_vi_ascii_hint(fh) == floor_norm)
        })
        .collect();

    let wc_drop_note = conventions.iter().find(|c| c.category == "wc_floor_drop_rule");
    let mut distinct_elevs: BTreeMap<i64, Vec<&RecoveredLevelSpec>> = BTreeMap::new();
    for lv in &matching_lvls {
        distinct_elevs
            .entry((lv.elevation_m * 1000.0).round() as i64)
            .or_default()
            .push(*lv);
    }

    let (status, conclusion, recovered_val, recovered_stage, confidence) = if distinct_elevs.len() == 1 {
        let (&em_mm, srcs) = distinct_elevs.iter().next().unwrap();
        let elev_m = em_mm as f64 / 1000.0;
        let best_src = srcs.iter().min_by_key(|s| if s.stage_found == 6 { 0 } else { 1 }).unwrap();
        support.push(format!(
            "Bước {} ({} / {}): tìm thấy mốc '{}' ({:.3} m, bề mặt={}) cho {}",
            best_src.stage_found,
            best_src.source_drawing,
            best_src.source_sheet,
            best_src.raw_text,
            elev_m,
            best_src.surface_kind,
            target_floor.unwrap_or("tầng mục tiêu")
        ));
        if is_wc {
            if let Some(note) = wc_drop_note {
                support.push(format!(
                    "Bước 7 ({} / {}): quy ước hạ cốt WC '{}'",
                    note.source_drawing, note.source_sheet, note.text
                ));
                let drop_m = if note.text.contains("30") { 0.030 } else { 0.050 };
                let wc_elev = elev_m - drop_m;
                let fmt = format!("{:+.3}", wc_elev);
                (
                    "candidate_requires_confirmation".into(),
                    format!("ỨNG VIÊN CẦN XÁC NHẬN — Cốt sàn WC suy ra {fmt} từ mốc tầng ({:+.3}) và quy ước Bước 7.", elev_m),
                    Some(fmt),
                    Some(7),
                    0.78,
                )
            } else {
                contra.push("Phòng WC thường có chênh cốt hạ sàn (-30/-50 mm) nhưng Bước 6–7 không có ghi chú/mặt cắt hạ cốt WC.".into());
                competing.push(format!("Cốt bằng sàn tầng {:+.3} (sàn phẳng có phễu thu/gờ ngăn)", elev_m));
                competing.push(format!("Cốt hạ sàn WC {:+.3} hoặc {:+.3} chưa ghi trên mặt cắt", elev_m - 0.03, elev_m - 0.05));
                next_search.push("Kiểm tra bản chi tiết vệ sinh / mặt cắt qua khu WC trước khi ghi cốt.".into());
                (
                    "candidate_requires_confirmation".into(),
                    format!("CẦN XÁC NHẬN — Có mốc tầng {:+.3} ở Bước {}, nhưng không tự giả định độ hạ cốt WC.", elev_m, best_src.stage_found),
                    None,
                    Some(best_src.stage_found),
                    0.50,
                )
            }
        } else {
            let surf_pfx = match best_src.surface_kind.as_str() {
                "finished_floor" => "NT ",
                "structural_slab" => "KC ",
                _ => "",
            };
            let fmt = if elev_m.abs() < 1e-4 {
                format!("{surf_pfx}±0.000")
            } else {
                format!("{surf_pfx}{elev_m:+.3}")
            };
            if best_src.surface_kind == "unspecified_surface" {
                contra.push("Mốc cốt trên hồ sơ thiếu tiền tố bề mặt hoàn thiện (NT/FFL) hay kết cấu (KC/SSL).".into());
            }
            let st_s = if best_src.surface_kind != "unspecified_surface" && best_src.stage_found == 6 {
                "verified_from_dossier"
            } else {
                "candidate_requires_confirmation"
            };
            (
                st_s.into(),
                format!("Khôi phục mốc cốt '{fmt}' từ Bước {} ({} / {}).", best_src.stage_found, best_src.source_drawing, best_src.source_sheet),
                Some(fmt),
                Some(best_src.stage_found),
                if st_s == "verified_from_dossier" { 0.88 } else { 0.76 },
            )
        }
    } else if distinct_elevs.len() > 1 {
        let vals: Vec<String> = distinct_elevs.keys().map(|&m| format!("{:+.3}", m as f64 / 1000.0)).collect();
        contra.push(format!("Tồn tại nhiều mốc cao độ khác nhau cho cùng tầng ({}) — cần phân biệt sàn chính, ban công, WC hoặc NT vs KC.", vals.join(" vs ")));
        for v in &vals {
            competing.push(format!("Cốt {v}"));
        }
        next_search.push("Đối chiếu mặt cắt đi qua đúng phòng này để chốt cốt cục bộ.".into());
        (
            "conflict_needs_architect".into(),
            format!("XUNG ĐỘT — Có nhiều cao độ ({}) cho cùng tầng, cần KTS chọn đúng mốc cho {}.", vals.join(", "), sp.space_id),
            None,
            Some(6),
            0.45,
        )
    } else {
        competing.push("Tầng chưa có ghi chú cốt trên mặt bằng lẫn mặt cắt/mặt đứng trong hồ sơ tham chiếu".into());
        next_search.push("Bổ sung bản vẽ mặt cắt / mặt đứng có mốc cao độ tầng (Bước 6).".into());
        (
            "unknown_after_7_stage_search".into(),
            "UNKNOWN — Đã tìm đủ 7 bước hồ sơ vẫn thiếu mốc cao độ; tuyệt đối không dùng tọa độ Z của nét 2D.".into(),
            None,
            None,
            0.20,
        )
    };

    StructuredClaimResolution {
        claim_id: format!("CLM-{claim_seq:03}"),
        claim_kind: "floor_level".into(),
        stable_target_id: sp.stable_target_id.clone(),
        display_ref: sp.space_id.clone(),
        observed_data: observed,
        supporting_evidence: support,
        contradicting_evidence: contra,
        competing_interpretations: competing,
        next_information_to_search: next_search,
        status,
        conclusion,
        recovered_value: recovered_val,
        recovered_stage,
        confidence,
        implementation_conditions: vec![
            "Chỉ ghi sau khi xác nhận bề mặt (NT hoàn thiện hay KC kết cấu) và đính kèm StableTargetId (boundary_hash + revision).".into(),
            "Kiểm tra nhãn nằm trong polygon phòng; nếu thiếu chỗ chuyển sang MLeader có placement_guard.".into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn seven_stage_dossier_recovers_cd01_cd04_from_exploded_schedule_and_section_levels() {
        let mk_txt = |h: &str, x: f64, y: f64, s: &str| DossierTextItem {
            handle: h.into(),
            layer: "TEXT".into(),
            text: s.into(),
            position: Point3D::xy(x, y),
            bounds: None,
            height: 150.0,
            source_kind: "text".into(),
            parent_block_handle: None,
            parent_block_name: None,
        };

        let dwg = DossierDrawingScan {
            drawing_name: "L12_FULL_DOSSIER.dwg".into(),
            drawing_id: "dwg_l12".into(),
            units: "millimeters".into(),
            is_active_drawing: true,
            entity_count: 120,
            texts: vec![
                // Sheet 1: Exploded Door Schedule CD-01..CD-04
                mk_txt("S1", 20000.0, 8000.0, "BẢNG THỐNG KÊ CỬA"),
                mk_txt("S2", 20000.0, 7200.0, "CD-01"),
                mk_txt("S3", 21500.0, 7200.0, "900 x 2200"),
                mk_txt("S4", 20000.0, 6600.0, "CD-02"),
                mk_txt("S5", 21500.0, 6600.0, "780 x 2100"),
                // Sheet 2: Section A-A
                mk_txt("C1", 40000.0, 8000.0, "MẶT CẮT A-A"),
                mk_txt("C2", 40000.0, 4000.0, "TẦNG 1"),
                mk_txt("C3", 41200.0, 4000.0, "NT ±0.000"),
                // Sheet 3: General Notes
                mk_txt("N1", 60000.0, 8000.0, "GHI CHÚ CHUNG"),
                mk_txt("N2", 60000.0, 7000.0, "Sàn WC hạ cốt âm 50mm so với cốt hoàn thiện tầng"),
            ],
            tables: vec![],
            dimensions: vec![],
            blocks: vec![],
            hatches: vec![],
            frame_candidates: vec![],
            warnings: vec![],
        };

        let active_rep = RecognitionReport {
            data_layer: project_schema::DataLayerKind::RawModel,
            project_context: None,
            source_drawing_name: "L12_FULL_DOSSIER.dwg".into(),
            drawing_id: "dwg_l12".into(),
            drawing_revision: "rev:1".into(),
            floor_label: "Tầng 1".into(),
            option_label: String::new(),
            units: project_schema::CadUnit::Millimeters,
            grid_cell_mm: Some(25.0),
            scope_window: None,
            blind_stats: BlindFilterStats::default(),
            input_top_entity_count: 20,
            input_expanded_entity_count: 20,
            data_truncated: false,
            warnings: vec![],
            columns: vec![],
            walls: vec![],
            single_line_schematic_walls: vec![],
            openings: vec![RecognizedOpening {
                opening_id: "OP-01".into(),
                stable_target_id: Some(StableTargetId {
                    drawing_id: "dwg_l12".into(),
                    revision: "rev:1".into(),
                    handle: "A10".into(),
                    block_instance_path: vec![],
                    boundary_hash: None,
                    display_ref: Some("OP-01".into()),
                }),
                opening_kind: OpeningKind::SingleSwingDoor,
                opening_role: "door".into(),
                center: Point3D::xy(2000.0, 2000.0),
                bounds: BoundingBox3D {
                    min: Point3D::xy(1550.0, 1900.0),
                    max: Point3D::xy(2450.0, 2100.0),
                },
                width_mm: 900.0,
                depth_mm: 200.0,
                door_metrics: DoorMetrics {
                    opening_width_mm: Some(900.0),
                    rough_opening_width_mm: Some(900.0),
                    clear_width_mm: None,
                    leaf_width_mm: Some(900.0),
                    frame_width_mm: None,
                    frame_depth_mm: Some(200.0),
                    host_wall_thickness_mm: None,
                    block_bbox_width_mm: 900.0,
                    block_bbox_depth_mm: 900.0,
                    swing_envelope_mm: Some(900.0),
                    metric_basis: "test_fixture".into(),
                },
                door_assembly: None,
                measurement_kind: MeasurementKind::DirectMeasurement,
                closure_line: None,
                adjacent_space_ids: vec!["SP-01".into()],
                block_name: Some("DOOR_900".into()),
                attributes: BTreeMap::new(),
                project_mark: None,
                mark_source_handle: None,
                mark_status: "missing".into(),
                evidence_codes: vec!["leaf_and_swing".into()],
                is_rough_candidate: false,
                evidence: vec![],
                provenance: ProvenanceRef {
                    handle: "A10".into(),
                    source_entity_handle: None,
                    block_name: Some("DOOR_900".into()),
                    block_instance_path: vec![],
                    layer: "CUA".into(),
                    is_from_xref: false,
                },
                confidence: 0.9,
                uncertainties: vec![],
            }],
            rejected_false_gaps: vec![],
            crossed_void_bays: vec![],
            fixtures: vec![],
            spaces: vec![RecognizedSpace {
                space_id: "SP-01".into(),
                stable_target_id: Some(StableTargetId {
                    drawing_id: "dwg_l12".into(),
                    revision: "rev:1".into(),
                    handle: "W1".into(),
                    block_instance_path: vec![],
                    boundary_hash: Some("abcdef123456".into()),
                    display_ref: Some("SP-01".into()),
                }),
                floor_label: "Tầng 1".into(),
                option_label: String::new(),
                space_category: SpaceCategory::Room,
                boundary_polygon: vec![
                    Point3D::xy(0.0, 0.0),
                    Point3D::xy(4000.0, 0.0),
                    Point3D::xy(4000.0, 4000.0),
                    Point3D::xy(0.0, 4000.0),
                ],
                boundary_holes: vec![],
                boundary_hash: "abcdef123456".into(),
                bounds: BoundingBox3D {
                    min: Point3D::xy(0.0, 0.0),
                    max: Point3D::xy(4000.0, 4000.0),
                },
                boundary_kind: SpaceBoundaryKind::WallEnclosed,
                space_boundary_kind: "physical_room".into(),
                measurement_kind: MeasurementKind::GridEstimate,
                grid_cell_mm: Some(25.0),
                area_m2: 16.0,
                polygon_area_m2: 16.0,
                perimeter_m: 16.0,
                measurement_rule: String::new(),
                existing_name: None,
                room_code: None,
                disambiguation_signature: String::new(),
                proposed_function: "Phòng Khách".into(),
                proposed_function_code: "phong_khach".into(),
                evidence: vec![],
                conflict_evidences: vec![],
                source_handles: vec!["W1".into()],
                source_refs: vec![],
                contained_fixture_ids: vec![],
                adjacent_opening_ids: vec!["OP-01".into()],
                adjacent_space_ids: vec![],
                confidence: 0.85,
                uncertainties: vec![],
                needs_confirmation: true,
                confirmation_status: "chờ_xác_nhận".into(),
                floor_level_m: None,
                floor_level_raw: None,
                floor_level_surface: None,
                floor_level_status: "unknown_missing_datum".into(),
            }],
            micro_gaps: vec![],
            unclassified_strokes: vec![],
            virtual_closure_scenarios: vec![],
            door_tags: vec![],
            door_reconciliation: None,
            room_label_audit: None,
            space_topology_audit: None,
            floor_levels: vec![],
            floor_level_audit: None,
            hidden_projection_entities_count: 0,
            layered_elements: vec![],
            sketchup_intermediate: None,
            plausibility_audit: None,
            needs_confirmation: vec![],
            autocad_tables: vec![],
        };

        let rep = run_full_dossier_search(
            &[dwg],
            Some(&active_rep),
            &DossierSearchQuery {
                active_window: None,
                target_floor: Some("Tầng 1".into()),
                requested_mark_prefixes: vec!["CD-".into()],
            },
        );
        assert_eq!(rep.stages_trace.len(), 7);
        assert!(rep.door_schedule_origin_audit.exploded_text_door_schedules_found >= 1);
        assert!(rep.door_schedule_origin_audit.discovered_marks.contains(&"CD-01".to_string()));
        let door_res = rep.target_resolutions.iter().find(|r| r.claim_kind == "door_mark").unwrap();
        assert_eq!(door_res.recovered_value.as_deref(), Some("CD-01"));
        assert_eq!(door_res.status, "verified_from_dossier");
        let lvl_res = rep.target_resolutions.iter().find(|r| r.claim_kind == "floor_level").unwrap();
        assert_eq!(lvl_res.recovered_value.as_deref(), Some("NT ±0.000"));
        assert_eq!(lvl_res.status, "verified_from_dossier");
    }

    #[test]
    fn alpha11_1_r2_kien_truc_phrase_never_pollutes_grid_axes() {
        let mk_txt = |h: &str, s: &str| DossierTextItem {
            handle: h.into(),
            layer: "TEXT".into(),
            text: s.into(),
            position: Point3D::xy(0.0, 0.0),
            bounds: None,
            height: 200.0,
            source_kind: "text".into(),
            parent_block_handle: None,
            parent_block_name: None,
        };
        let dwg = DossierDrawingScan {
            drawing_name: "test.dwg".into(),
            drawing_id: "dwg_test".into(),
            units: "mm".into(),
            is_active_drawing: true,
            entity_count: 4,
            texts: vec![
                mk_txt("T1", "CÔNG TY THIẾT KẾ KIẾN TRÚC XÂY DỰNG XYZ"),
                mk_txt("T2", "KIẾN TRÚC XINH - BẢN VẼ THI CÔNG"),
                mk_txt("T3", "TRỤC 1 - 1A"),
                mk_txt("T4", "TRỤC A-B"),
            ],
            tables: vec![],
            dimensions: vec![],
            blocks: vec![],
            hatches: vec![],
            frame_candidates: vec![],
            warnings: vec![],
        };
        let frame = BoundingBox3D {
            min: Point3D::xy(-1000.0, -1000.0),
            max: Point3D::xy(1000.0, 1000.0),
        };
        let (axes, _, _, _, _, _) = extract_sheet_p03_metadata(&dwg, &[0, 1, 2, 3], &frame);
        assert!(
            !axes.iter().any(|a| a == "XAY" || a == "XINH" || a == "DUNG"),
            "KIEN TRUC XAY/XINH must NEVER pollute grid_axes, got {axes:?}"
        );
        assert!(axes.contains(&"1".to_string()), "axis 1 missing: {axes:?}");
        assert!(axes.contains(&"1A".to_string()), "axis 1A missing: {axes:?}");
        assert!(axes.contains(&"A".to_string()), "axis A missing: {axes:?}");
        assert!(axes.contains(&"B".to_string()), "axis B missing: {axes:?}");
    }

    #[test]
    fn alpha11_1_r3_anti_hub_transitivity_separates_disjoint_canopies() {
        let mk_sh = |id: &str, kind: &str, title: &str, floor: Option<&str>, axes: &[&str], callouts: &[&str], mats: &[&str]| ClassifiedDossierSheet {
            sheet_id: id.into(),
            drawing_name: "arch.dwg".into(),
            sheet_kind: kind.into(),
            title: title.into(),
            floor_hint: floor.map(|s| s.to_string()),
            is_active_drawing: true,
            bounds: BoundingBox3D { min: Point3D::xy(0.0, 0.0), max: Point3D::xy(1000.0, 1000.0) },
            text_count: 10,
            table_count: 0,
            grid_axes: axes.iter().map(|s| s.to_string()).collect(),
            key_dimensions_mm: vec![],
            section_callouts: callouts.iter().map(|s| s.to_string()).collect(),
            detail_callouts: vec![],
            material_notes: mats.iter().map(|s| s.to_string()).collect(),
            hatch_summaries: vec![],
        };

        let sheets = vec![
            mk_sh("S-OV1", "floor_plan", "MẶT BẰNG LẦU 1 TL 1/100", Some("Lầu 1"), &["1", "1A", "2", "3", "4", "5", "A", "B"], &[], &["mái kính cường lực"]),
            mk_sh("S-OVR", "floor_plan", "MẶT BẰNG MÁI TL 1/100", Some("Tầng Mái"), &["2A", "3", "4", "5", "A", "B"], &[], &["mái kính cường lực"]),
            mk_sh("S-C1A", "floor_plan", "MẶT BẰNG MÁI KÍNH KHUNG SẮT TRỤC A-B TL 1/25", None, &["A", "B"], &[], &["KHUNG SẮT 150x150", "MÁI KÍNH"]),
            mk_sh("S-C1B", "section", "MẶT CẮT MÁI KÍNH KHUNG SẮT", None, &[], &["MẶT CẮT 2-2"], &["KHUNG SẮT 150x150", "MÁI KÍNH"]),
            mk_sh("S-WC", "section", "MẶT CẮT MÁI KÍNH KHUNG SẮT 1-1 TL 1/25", None, &[], &["MẶT CẮT 2-2 MÁI KÍNH WC01 TL 1/25"], &["KHUNG SẮT 40x80", "MÁI KÍNH"]),
            mk_sh("S-ROOF", "section", "MẶT CẮT 1-1 MÁI KÍNH 2-2 TL 1/25", Some("Sân Thượng"), &["4", "5", "A", "B"], &["MẶT CẮT 1-1"], &["KHUNG SẮT 50x100", "MÁI KÍNH"]),
        ];

        let rep = build_cross_drawing_alignment(&sheets);
        assert!(
            rep.element_groups.len() >= 3,
            "Hub overview plans must NOT transitively merge 3 distinct canopies into 1 group! Got {:?}",
            rep.element_groups.iter().map(|g| (&g.group_id, &g.linked_sheet_ids)).collect::<Vec<_>>()
        );
        // Ensure S-C1A, S-WC, and S-ROOF are in 3 distinct groups!
        let grp_of = |sid: &str| rep.element_groups.iter().position(|g| g.linked_sheet_ids.iter().any(|x| x == sid)).unwrap();
        assert_ne!(grp_of("S-C1A"), grp_of("S-WC"), "WC01 canopy must be separated from Axis A-B canopy");
        assert_ne!(grp_of("S-C1A"), grp_of("S-ROOF"), "Rooftop Axis 4-5 canopy must be separated from Axis A-B canopy");
        assert_ne!(grp_of("S-WC"), grp_of("S-ROOF"), "WC01 canopy must be separated from Rooftop canopy");
        assert_eq!(grp_of("S-C1A"), grp_of("S-C1B"), "Matching 150x150 detail plan + section should group together");
    }

    #[test]
    fn alpha12_p2_builds_multifloor_story_stack_and_detects_missing_decimal_elevation_anomaly() {
        let mk_txt = |h: &str, x: f64, y: f64, s: &str| DossierTextItem {
            handle: h.into(),
            layer: "TEXT".into(),
            text: s.into(),
            position: Point3D::xy(x, y),
            bounds: None,
            height: 180.0,
            source_kind: "text".into(),
            parent_block_handle: None,
            parent_block_name: None,
        };
        let dwg = DossierDrawingScan {
            drawing_name: "OFFICE_STACK.dwg".into(),
            drawing_id: "dwg_office".into(),
            units: "millimeters".into(),
            is_active_drawing: true,
            entity_count: 60,
            texts: vec![
                // Sheet 1: Section A-A with Mezzanine, Level 2, Level 3 + missing-decimal `+5970` anomaly + door D1
                mk_txt("E1", 0.0, 12000.0, "MẶT CẮT A-A"),
                mk_txt("E2", 0.0, 2000.0, "TẦNG TRỆT"),
                mk_txt("E3", 1200.0, 2000.0, "NT ±0.000"),
                mk_txt("E4", 0.0, 5000.0, "TẦNG LỬNG"),
                mk_txt("E5", 1200.0, 5000.0, "NT +3.000"),
                mk_txt("E6", 0.0, 8000.0, "LẦU 1"),
                mk_txt("E7", 1200.0, 8000.0, "NT +6.000"),
                mk_txt("E8", 2200.0, 7950.0, "+5970"),
                mk_txt("E9", 0.0, 11200.0, "LẦU 2"),
                mk_txt("E10", 1200.0, 11200.0, "NT +9.300"),
                mk_txt("E11", 3500.0, 8200.0, "D1"),
                mk_txt("E12", 4200.0, 8200.0, "1800 x 2400"),
            ],
            tables: vec![],
            dimensions: vec![],
            blocks: vec![],
            hatches: vec![],
            frame_candidates: vec![],
            warnings: vec![],
        };
        let rep = run_full_dossier_search(
            &[dwg],
            None,
            &DossierSearchQuery {
                active_window: None,
                target_floor: Some("Lầu 1".into()),
                requested_mark_prefixes: vec![],
            },
        );
        let mfl = rep.multi_floor_links.expect("multi_floor_links populated");
        assert_eq!(mfl.story_stack.len(), 4);
        assert_eq!(mfl.adjacent_below_floor.as_deref(), Some("Tầng Lửng"));
        assert_eq!(mfl.adjacent_above_floor.as_deref(), Some("Lầu 2"));
        assert_eq!(mfl.story_stack[0].floor_to_floor_above_mm, Some(3000.0));
        assert_eq!(mfl.story_stack[2].floor_to_floor_above_mm, Some(3300.0));

        assert_eq!(mfl.elevation_format_anomalies.len(), 1);
        let anom = &mfl.elevation_format_anomalies[0];
        assert_eq!(anom.raw_text, "+5970");
        assert!((anom.implied_meter_value - 5.97).abs() < 1e-3);
        assert_eq!(anom.nearest_peer_elevation_m, Some(6.0));
        assert_eq!(anom.delta_to_peer_mm, Some(-30.0));

        assert_eq!(mfl.opening_elevation_links.len(), 1);
        assert_eq!(mfl.opening_elevation_links[0].mark, "D1");
        assert_eq!(mfl.opening_elevation_links[0].width_mm, Some(1800.0));
        assert_eq!(mfl.opening_elevation_links[0].height_mm, Some(2400.0));
    }
}
