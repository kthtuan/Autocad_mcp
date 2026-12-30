//! P1 Architectural Sheet Layout Intelligence:
//! - Recognizes project/building metadata, sheet frames, floor plans, drawing titles, floor/option/scale
//!   metadata, and distinguishes same-floor plans belonging to different design options (`PA1` vs `PA2`).
//! - Learns drawing layout conventions (annotation layers, note/title text heights, existing table/note
//!   patterns, and titleblock/frame template geometry & sheet grid pitch) directly from the live DWG.
//! - Evaluates schedule-to-plan association, flags plan/option confusion risk, scores 5 architectural
//!   presentation factors, and separates `geometric_safety_verdict` from `architectural_layout_verdict`.
//! - Generates a concrete, preview-only `DedicatedScheduleSheetProposal` derived from the drawing's
//!   existing frame template (awaiting architect approval before any sheet creation).

use geometry_core::vn_text::normalize_cad_text;
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, EntityKind, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Detected architectural sheet frame / titleblock in ModelSpace.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SheetFrameInfo {
    pub frame_handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_name: Option<String>,
    pub layer: String,
    pub outer_bounds: BoundingBox3D,
    pub width_mm: f64,
    pub height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred_paper_standard: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_option: Option<String>,
    pub is_target_sheet: bool,
}

/// Layout conventions learned directly from existing frames, tables, notes, and texts in the DWG.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DrawingLayoutConventions {
    pub existing_frame_count: usize,
    pub existing_table_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub existing_table_layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dominant_annotation_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_note_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_title_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_table_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_frame_block_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_frame_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_outer_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_outer_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred_paper_standard: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjacent_sheet_pitch_x_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjacent_sheet_pitch_y_mm: Option<f64>,
    pub notes_placement_summary: String,
}

/// Concrete, preview-only proposal for a dedicated schedule sheet following the DWG's existing template.
/// NEVER auto-created without explicit architect approval.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DedicatedScheduleSheetProposal {
    pub requires_architect_approval: bool,
    pub suggested_sheet_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_block_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_layer: Option<String>,
    pub suggested_frame_bounds: BoundingBox3D,
    pub suggested_printable_zone: BoundingBox3D,
    pub inferred_scale: f64,
    pub notes: Vec<String>,
}

/// One recognized architectural drawing view / floor plan inside a sheet or adjacent sheet.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SheetPlanView {
    pub view_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_option: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_frame_handle: Option<String>,
    pub is_on_target_sheet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_bounds: Option<BoundingBox3D>,
    pub bounds: BoundingBox3D,
    pub entity_count: usize,
}

/// Recognized architectural context of the active drawing sheet and its surrounding frames.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SheetContextReport {
    pub sheet_bounds: BoundingBox3D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_frame_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detected_frames: Vec<SheetFrameInfo>,
    pub detected_plans: Vec<SheetPlanView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_option: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_source_plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_floor_other_option_plan_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_annotation_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_sheet_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned_conventions: Option<DrawingLayoutConventions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedicated_sheet_proposal: Option<DedicatedScheduleSheetProposal>,
}

/// Evaluation of how clearly a placed schedule relates to its source floor plan vs other plans/options.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlanAssociationAssessment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plan_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_to_source_plan_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_other_plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_other_plan_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_to_other_plan_mm: Option<f64>,
    /// `"near_source_plan"` | `"ambiguous_near_other_plan"` | `"cross_option_confusion"` | `"neutral_sheet_margin"` | `"dedicated_schedule_sheet"` | `"no_safe_location"`
    pub status: String,
    pub risk_of_plan_confusion: bool,
    pub summary: String,
}

/// Multi-factor architectural sheet presentation & typography evaluation (0..=100 each).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SheetLayoutScorecard {
    pub alignment_score: f64,
    pub whitespace_score: f64,
    pub reading_order_score: f64,
    pub text_scale_score: f64,
    pub sheet_balance_score: f64,
    pub overall_score: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_annotation_median_mm: Option<f64>,
    /// `"balanced"` | `"too_small"` | `"too_large"` | `"unknown"`
    pub text_scale_status: String,
    pub min_actual_clearance_mm: f64,
    pub table_to_sheet_area_pct: f64,
    pub notes: Vec<String>,
}

/// Explicit recommendation on whether to move the schedule to a dedicated schedule sheet.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DedicatedSheetRecommendation {
    pub recommended: bool,
    pub reasons: Vec<String>,
    pub suggested_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_proposal: Option<DedicatedScheduleSheetProposal>,
}

/// Complete architectural layout evaluation separating geometric safety from architectural quality.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturalPlacementEvaluation {
    /// Separate geometric safety verdict (`"PASS"` | `"BLOCKED"`). Never sufficient alone for acceptance!
    pub geometric_safety_verdict: String,
    /// Separate architectural layout verdict (`"GOOD"` | `"ACCEPTABLE_WITH_NOTES"` | `"NEEDS_ARCHITECT_DECISION"` | `"INFEASIBLE"`).
    pub architectural_layout_verdict: String,
    pub plan_association: PlanAssociationAssessment,
    pub scorecard: SheetLayoutScorecard,
    pub dedicated_sheet_recommendation: DedicatedSheetRecommendation,
}

/// Named candidate zone supplied by the architect (or auto-generated) for side-by-side preview.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NamedPlacementZone {
    pub zone_id: String,
    pub label: String,
    pub bounds: BoundingBox3D,
    /// Set true when this candidate represents a separate dedicated schedule sheet / legend sheet.
    #[serde(default)]
    pub is_dedicated_sheet: bool,
}

/// Normalize AutoCAD MText/DBText formatting codes and legacy Vietnamese encodings.
fn clean_cad_label(raw: &str) -> String {
    normalize_cad_text(raw)
        .plain_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Fold Vietnamese diacritics to uppercase ASCII for robust matching (`Tầng 1` -> `TANG 1`).
fn fold_vi_upper(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let rep = match ch {
            'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ'
            | 'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ'
            | 'É' | 'È' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
            'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' | 'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ'
            | 'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự'
            | 'Ú' | 'Ù' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
            'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            'đ' | 'Đ' => 'D',
            other => other.to_ascii_uppercase(),
        };
        out.push(rep);
    }
    out
}

/// Extract normalized floor token (e.g. `"tang_1"`, `"tang_2"`, `"tang_tret"`, `"lau_1"`, `"tang_thuong"`, `"mai"`).
pub fn extract_floor_token(text: &str) -> Option<(String, String)> {
    let f = fold_vi_upper(text);
    let tokens: Vec<&str> = f
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for i in 0..tokens.len() {
        let t = tokens[i];
        if t == "TANG" || t == "FLOOR" || t == "LEVEL" {
            if let Some(next) = tokens.get(i + 1) {
                if next.chars().all(|c| c.is_ascii_digit()) {
                    return Some((format!("tang_{next}"), format!("Tầng {next}")));
                }
                if *next == "TRET" {
                    return Some(("tang_tret".into(), "Tầng trệt".into()));
                }
                if *next == "LUNG" {
                    return Some(("tang_lung".into(), "Tầng lửng".into()));
                }
                if *next == "THUONG" {
                    return Some(("tang_thuong".into(), "Tầng thượng".into()));
                }
                if *next == "HAM" {
                    return Some(("tang_ham".into(), "Tầng hầm".into()));
                }
                if *next == "MAI" {
                    return Some(("mai".into(), "Mái".into()));
                }
            }
        }
        if t == "SAN" && tokens.get(i + 1) == Some(&"THUONG") {
            return Some(("tang_thuong".into(), "Sân thượng".into()));
        }
        if t == "LAU" {
            if let Some(next) = tokens.get(i + 1) {
                if next.chars().all(|c| c.is_ascii_digit()) {
                    return Some((format!("lau_{next}"), format!("Lầu {next}")));
                }
            }
        }
        if t == "TRET" {
            return Some(("tang_tret".into(), "Tầng trệt".into()));
        }
        if t == "TUM" {
            return Some(("tang_tum".into(), "Tầng tum".into()));
        }
        if t == "MAI" && (f.contains("MAT BANG") || f.contains("ROOF")) {
            return Some(("mai".into(), "Mái".into()));
        }
        if let Some(rest) = t.strip_prefix('T') {
            if !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_digit())
                && (f.contains("MAT BANG") || f.contains("BANG THONG KE"))
            {
                return Some((format!("tang_{rest}"), format!("Tầng {rest}")));
            }
        }
    }
    None
}

/// Extract normalized option token (e.g. `"Phương án 1"` / `"PA1"` / `"Option 2"` -> `("pa_1", "Phương án 1")`).
pub fn extract_option_token(text: &str) -> Option<(String, String)> {
    let f = fold_vi_upper(text);
    let tokens: Vec<&str> = f
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for i in 0..tokens.len() {
        let t = tokens[i];
        if t == "PHUONG" && tokens.get(i + 1) == Some(&"AN") {
            if let Some(n) = tokens.get(i + 2) {
                if n.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Some((
                        format!("pa_{}", n.to_ascii_lowercase()),
                        format!("Phương án {n}"),
                    ));
                }
            }
        }
        if t == "PA" || t == "OPTION" || t == "OPT" {
            if let Some(n) = tokens.get(i + 1) {
                if n.chars().all(|c| c.is_ascii_digit()) {
                    return Some((format!("pa_{n}"), format!("Phương án {n}")));
                }
            }
        }
        if let Some(rest) = t.strip_prefix("PA") {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return Some((format!("pa_{rest}"), format!("Phương án {rest}")));
            }
        }
    }
    None
}

/// Extract drawing scale denominator (e.g. `"TỈ LỆ 1/100"` or `"1:75"` -> `Some(100.0)`).
pub fn extract_scale_denominator(text: &str) -> Option<f64> {
    let f = fold_vi_upper(text);
    for sep in ["1/", "1:"] {
        if let Some(idx) = f.find(sep) {
            let tail = &f[idx + 2..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<f64>() {
                if (10.0..=5000.0).contains(&v) {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn is_plan_title_text(clean_text: &str) -> bool {
    let f = fold_vi_upper(clean_text);
    if f.contains("BANG THONG KE") || f.contains("SCHEDULE") {
        return false;
    }
    f.contains("MAT BANG")
        || f.contains("MB ")
        || f.starts_with("MB ")
        || f.contains("FLOOR PLAN")
        || f.contains("GROUND FLOOR")
        || f.contains("ROOF PLAN")
        || f.contains("MAT CAT")
        || f.contains("MAT DUNG")
        || ((f.contains("TANG") || f.contains("LAU") || f.contains("TRET"))
            && (f.contains("TI LE") || f.contains("TY LE") || f.contains("1/")))
}

fn infer_iso_paper_and_scale(w: f64, h: f64) -> (Option<String>, Option<f64>) {
    let long = w.max(h);
    let short = w.min(h);
    if short <= 100.0 || long / short < 1.15 || long / short > 1.85 {
        return (None, None);
    }
    // Check common ISO paper ratios (~1.414) at architectural scales.
    // Because A4..A0 share the same sqrt(2) aspect ratio, give a small preference to A3/A2/A1
    // at common architectural plan scales (1:50..1:200) over uncommon A0 @ 1:25 matches.
    let candidates = [
        ("ISO A3 (420x297)", 420.0_f64, 297.0_f64, 0.00_f64),
        ("ISO A2 (594x420)", 594.0_f64, 420.0_f64, 0.01_f64),
        ("ISO A1 (841x594)", 841.0_f64, 594.0_f64, 0.02_f64),
        ("ISO A4 (297x210)", 297.0_f64, 210.0_f64, 0.03_f64),
        ("ISO A0 (1189x841)", 1189.0_f64, 841.0_f64, 0.05_f64),
    ];
    let std_scales = [25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 500.0];
    let mut best: Option<(String, f64, f64)> = None;
    for (name, pw, ph, paper_penalty) in candidates {
        let sx = long / pw;
        let sy = short / ph;
        let ratio_err = ((sx - sy).abs()) / sx.max(1.0);
        if ratio_err > 0.25 {
            continue;
        }
        let s_avg = 0.5 * (sx + sy);
        if let Some(&nearest_std) = std_scales
            .iter()
            .min_by(|a, b| (s_avg - **a).abs().total_cmp(&(s_avg - **b).abs()))
        {
            let err = (s_avg - nearest_std).abs() / nearest_std;
            if err < 0.15 {
                let scale_penalty = if (50.0..=200.0).contains(&nearest_std) { 0.0 } else { 0.04 };
                let score = err + ratio_err + paper_penalty + scale_penalty;
                if best.as_ref().is_none_or(|b| score < b.2) {
                    best = Some((format!("{name} @ ~1:{nearest_std:.0}"), nearest_std, score));
                }
            }
        }
    }
    if let Some((label, sc, _)) = best {
        (Some(label), Some(sc))
    } else {
        let s_a3 = (long / 420.0).round();
        if (10.0..=1000.0).contains(&s_a3) {
            (Some(format!("Custom ~{long:.0}x{short:.0} mm")), Some(s_a3))
        } else {
            (None, None)
        }
    }
}

fn bbox_distance_2d(a: &BoundingBox3D, b: &BoundingBox3D) -> f64 {
    let dx = if a.max.x < b.min.x {
        b.min.x - a.max.x
    } else if b.max.x < a.min.x {
        a.min.x - b.max.x
    } else {
        0.0
    };
    let dy = if a.max.y < b.min.y {
        b.min.y - a.max.y
    } else if b.max.y < a.min.y {
        a.min.y - b.max.y
    } else {
        0.0
    };
    (dx * dx + dy * dy).sqrt()
}

fn bbox_expand(a: &BoundingBox3D, b: &BoundingBox3D) -> BoundingBox3D {
    BoundingBox3D {
        min: Point3D::new(
            a.min.x.min(b.min.x),
            a.min.y.min(b.min.y),
            a.min.z.min(b.min.z),
        ),
        max: Point3D::new(
            a.max.x.max(b.max.x),
            a.max.y.max(b.max.y),
            a.max.z.max(b.max.z),
        ),
    }
}

fn bbox_size(b: &BoundingBox3D) -> (f64, f64) {
    ((b.max.x - b.min.x).abs(), (b.max.y - b.min.y).abs())
}

fn bbox_overlap_ratio(inner: &BoundingBox3D, outer: &BoundingBox3D) -> f64 {
    let ix = (inner.max.x.min(outer.max.x) - inner.min.x.max(outer.min.x)).max(0.0);
    let iy = (inner.max.y.min(outer.max.y) - inner.min.y.max(outer.min.y)).max(0.0);
    let (iw, ih) = bbox_size(inner);
    (ix * iy) / (iw * ih).max(1.0)
}

/// Analyze visible entities inside the active sheet and surrounding ModelSpace frames to recognize:
/// - sheet frames, project name, options, and same-floor different-option plans,
/// - drawing layout conventions (annotation layers, text heights, existing tables/frames/pitch),
/// - concrete template-based dedicated schedule sheet proposal.
pub fn analyze_sheet_context(
    sheet_bounds: BoundingBox3D,
    entities: &[CadEntity],
    table_title: Option<&str>,
    explicit_target_floor: Option<&str>,
    explicit_target_option: Option<&str>,
    exclude_handles: &[String],
) -> SheetContextReport {
    analyze_sheet_context_with_drawing(
        sheet_bounds,
        entities,
        entities,
        table_title,
        explicit_target_floor,
        explicit_target_option,
        exclude_handles,
    )
}

/// Full P1 architectural analyzer accepting both target-sheet entities and broader drawing entities
/// (for detecting adjacent frames, same-floor different-option sheets, and drawing-wide conventions).
#[allow(clippy::too_many_arguments)]
pub fn analyze_sheet_context_with_drawing(
    sheet_bounds: BoundingBox3D,
    sheet_entities: &[CadEntity],
    drawing_entities: &[CadEntity],
    table_title: Option<&str>,
    explicit_target_floor: Option<&str>,
    explicit_target_option: Option<&str>,
    exclude_handles: &[String],
) -> SheetContextReport {
    let (sw, sh) = bbox_size(&sheet_bounds);
    let sheet_area = (sw * sh).max(1.0);

    // 1. Detect architectural sheet frames across the broader drawing (titleblock blocks & large border polylines)
    let mut detected_frames: Vec<SheetFrameInfo> = Vec::new();
    let mut existing_table_layers: Vec<String> = Vec::new();
    let mut existing_table_count = 0usize;
    let mut annot_layer_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut note_heights: Vec<f64> = Vec::new();
    let mut title_heights: Vec<f64> = Vec::new();
    let mut all_texts: Vec<(String, String, f64, BoundingBox3D)> = Vec::new();
    let mut drawing_overall_bounds: Option<BoundingBox3D> = None;

    for ent in drawing_entities {
        let Some(bb) = ent.bounds else { continue };
        drawing_overall_bounds = Some(match drawing_overall_bounds {
            Some(cur) => bbox_expand(&cur, &bb),
            None => bb,
        });

        let (ew, eh) = bbox_size(&bb);
        if ent.entity_type == EntityKind::Table {
            existing_table_count += 1;
            if !existing_table_layers
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&ent.layer))
            {
                existing_table_layers.push(ent.layer.clone());
            }
        }

        // Collect texts (including block attributes) for project/sheet/option recognition & convention learning
        match &ent.geometry {
            EntityGeometry::Text {
                content,
                plain_text,
                height,
                ..
            } => {
                let txt = clean_cad_label(plain_text.as_deref().unwrap_or(content));
                if !txt.is_empty() {
                    all_texts.push((ent.handle.clone(), txt.clone(), *height, bb));
                    if is_plan_title_text(&txt) {
                        if height.is_finite() && *height > 10.0 && *height < 2000.0 {
                            title_heights.push(*height);
                        }
                    } else if height.is_finite() && *height > 10.0 && *height < 400.0 {
                        note_heights.push(*height);
                        *annot_layer_counts.entry(ent.layer.clone()).or_insert(0) += 1;
                    }
                }
            }
            EntityGeometry::BlockReference {
                block_name,
                attributes,
                ..
            } => {
                // Sheet frame block heuristic: large titleblock/border block (`>= 12000 x 8000 mm` or layer contains KHUNG/TITLE/BORDER)
                let lu = fold_vi_upper(&ent.layer);
                let is_frame_layer = lu.contains("KHUNG")
                    || lu.contains("TITLE")
                    || lu.contains("BORDER")
                    || lu.contains("SHEET")
                    || lu.contains("FRAME");
                if (ew >= 12000.0 && eh >= 8000.0 && ew / eh.max(1.0) >= 0.7 && ew / eh.max(1.0) <= 2.6)
                    || (is_frame_layer && ew >= 8000.0 && eh >= 5000.0)
                {
                    let (paper_std, sc) = infer_iso_paper_and_scale(ew, eh);
                    let mut proj: Option<String> = None;
                    let mut stitle: Option<String> = None;
                    let mut opt: Option<String> = None;
                    for (k, v) in attributes {
                        let ku = fold_vi_upper(k);
                        let vc = clean_cad_label(v);
                        if vc.is_empty() {
                            continue;
                        }
                        if proj.is_none() && (ku.contains("PROJECT") || ku.contains("CONG_TRINH") || ku.contains("TEN_CT")) {
                            proj = Some(vc.clone());
                        }
                        if stitle.is_none() && (ku.contains("DRAWING") || ku.contains("TEN_BV") || ku.contains("TITLE")) {
                            stitle = Some(vc.clone());
                        }
                        if opt.is_none() {
                            if let Some((_, disp)) = extract_option_token(&vc) {
                                opt = Some(disp);
                            }
                        }
                    }
                    let ov = bbox_overlap_ratio(&sheet_bounds, &bb);
                    detected_frames.push(SheetFrameInfo {
                        frame_handle: ent.handle.clone(),
                        block_name: Some(block_name.clone()),
                        layer: ent.layer.clone(),
                        outer_bounds: bb,
                        width_mm: (ew * 10.0).round() / 10.0,
                        height_mm: (eh * 10.0).round() / 10.0,
                        inferred_paper_standard: paper_std,
                        inferred_scale: sc,
                        project_name: proj,
                        sheet_title: stitle,
                        detected_option: opt,
                        is_target_sheet: ov >= 0.65,
                    });
                }
            }
            _ => {}
        }
    }

    // Deduplicate overlapping frames with identical center/size, sort left-to-right, top-to-bottom
    detected_frames.sort_by(|a, b| {
        let ay = (a.outer_bounds.min.y / 5000.0).round();
        let by = (b.outer_bounds.min.y / 5000.0).round();
        by.total_cmp(&ay)
            .then_with(|| a.outer_bounds.min.x.total_cmp(&b.outer_bounds.min.x))
    });

    // Extract project_name & option hints from cover/title texts inside or directly above frames
    let mut detected_project_name: Option<String> = detected_frames
        .iter()
        .find_map(|f| f.project_name.clone());
    if detected_project_name.is_none() {
        for (_, txt, _, tbb) in &all_texts {
            let fu = fold_vi_upper(txt);
            if fu.contains("NHA O")
                || fu.contains("BIET THU")
                || fu.contains("NHA PHO")
                || fu.contains("CONG TRINH")
                || fu.contains("CHUNG CU")
                || fu.contains("VAN PHONG")
            {
                // Prefer project title near or above the target sheet
                if tbb.min.x >= sheet_bounds.min.x - 5000.0
                    && tbb.max.x <= sheet_bounds.max.x + 15000.0
                    && !fu.starts_with("TEN CONG TRINH")
                {
                    detected_project_name = Some(txt.clone());
                    break;
                }
            }
        }
    }

    // Assign option tags to adjacent same-row frames if explicit option text wasn't inside attributes
    // (e.g. Option 1 on left frame, Option 2 on right frame when both share identical layout height!)
    let mut row_groups: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (idx, fr) in detected_frames.iter().enumerate() {
        let row_key = (fr.outer_bounds.min.y / 5000.0).round() as i64;
        row_groups.entry(row_key).or_default().push(idx);
    }
    for indices in row_groups.values() {
        if indices.len() >= 2 {
            // Count how many frames in this horizontal row share the same floor token.
            // Only assign positional fallback `Phương án k` when multiple frames in the row
            // depict the SAME floor (e.g. PA1 vs PA2 of Tầng 1), NEVER when horizontal adjacent
            // frames depict different floors (e.g. Trệt, Tầng lửng, Tầng 2).
            let mut floor_frame_counts: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            for &fi in indices {
                let fb = detected_frames[fi].outer_bounds;
                let mut seen_floors: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for (_, txt, _, tbb) in &all_texts {
                    if tbb.intersects_2d(&fb) {
                        if let Some((fkey, _)) = extract_floor_token(txt) {
                            seen_floors.insert(fkey);
                        }
                    }
                }
                for fkey in seen_floors {
                    *floor_frame_counts.entry(fkey).or_insert(0) += 1;
                }
            }
            let row_repeats_same_floor = floor_frame_counts.values().any(|&c| c >= 2);

            for (col_pos, &fi) in indices.iter().enumerate() {
                if detected_frames[fi].detected_option.is_none() {
                    let fb = detected_frames[fi].outer_bounds;
                    let explicit_in_frame = all_texts.iter().find_map(|(_, txt, _, tbb)| {
                        if tbb.intersects_2d(&fb) {
                            extract_option_token(txt).map(|(_, disp)| disp)
                        } else {
                            None
                        }
                    });
                    detected_frames[fi].detected_option = explicit_in_frame.or_else(|| {
                        if row_repeats_same_floor {
                            Some(format!("Phương án {}", col_pos + 1))
                        } else {
                            None
                        }
                    });
                }
            }
        }
    }

    let target_frame_handle = detected_frames
        .iter()
        .find(|f| f.is_target_sheet)
        .map(|f| f.frame_handle.clone());

    // 2. Build sheet-wide & adjacent-frame plan view detection
    //    Scan sheet_entities plus any entities inside adjacent frames within 1.5 sheet widths horizontally
    //    so we explicitly detect same-floor different-option plans on neighboring frames!
    let mut neighbor_scan_bounds = sheet_bounds;
    neighbor_scan_bounds.min.x -= sw * 1.25;
    neighbor_scan_bounds.max.x += sw * 1.25;

    struct TitleCandidate {
        handle: String,
        label: String,
        floor: Option<(String, String)>,
        option: Option<(String, String)>,
        scale: Option<f64>,
        bounds: BoundingBox3D,
    }

    let mut titles: Vec<TitleCandidate> = Vec::new();
    let mut annot_heights: Vec<f64> = Vec::new();
    let mut plan_items: Vec<BoundingBox3D> = Vec::new();

    // Use drawing_entities when broader context is available, bounded to neighbor_scan_bounds
    let source_slice = if drawing_entities.len() > sheet_entities.len() {
        drawing_entities
    } else {
        sheet_entities
    };

    for ent in source_slice {
        if exclude_handles
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&ent.handle))
        {
            continue;
        }
        if ent.entity_type == EntityKind::Table {
            continue;
        }
        let Some(bb) = ent.bounds else { continue };
        if !bb.intersects_2d(&neighbor_scan_bounds) {
            continue;
        }
        let (ew, eh) = bbox_size(&bb);
        // Ignore outer sheet frames / enclosing titleblock blocks
        if ew * eh >= 0.65 * sheet_area
            || detected_frames
                .iter()
                .any(|f| f.frame_handle.eq_ignore_ascii_case(&ent.handle))
        {
            continue;
        }

        match &ent.geometry {
            EntityGeometry::Text {
                content,
                plain_text,
                height,
                ..
            } => {
                let txt = clean_cad_label(plain_text.as_deref().unwrap_or(content));
                if !txt.is_empty() {
                    if is_plan_title_text(&txt) {
                        titles.push(TitleCandidate {
                            handle: ent.handle.clone(),
                            floor: extract_floor_token(&txt),
                            option: extract_option_token(&txt),
                            scale: extract_scale_denominator(&txt),
                            label: txt,
                            bounds: bb,
                        });
                    } else if bb.intersects_2d(&sheet_bounds)
                        && height.is_finite()
                        && *height > 10.0
                        && *height < 400.0
                    {
                        annot_heights.push(*height);
                    }
                }
            }
            _ => {
                if ew >= 50.0 || eh >= 50.0 {
                    plan_items.push(bb);
                }
            }
        }
    }

    // 3. Cluster plan geometry (gap threshold = 900 mm separates floor plans and adjacent frames cleanly)
    let cluster_gap = 900.0;
    let n = plan_items.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if bbox_distance_2d(&plan_items[i], &plan_items[j]) <= cluster_gap {
                let ri = find(&mut parent, i);
                let rj = find(&mut parent, j);
                if ri != rj {
                    parent[ri] = rj;
                }
            }
        }
    }

    let mut cluster_map: BTreeMap<usize, (BoundingBox3D, usize)> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        cluster_map
            .entry(r)
            .and_modify(|(b, cnt)| {
                *b = bbox_expand(b, &plan_items[i]);
                *cnt += 1;
            })
            .or_insert((plan_items[i], 1));
    }

    let mut raw_views: Vec<(BoundingBox3D, usize)> = cluster_map
        .into_values()
        .filter(|(b, cnt)| {
            let (w, h) = bbox_size(b);
            (w >= 3000.0 && h >= 1800.0) || (*cnt >= 3 && w.max(h) >= 2500.0)
        })
        .collect();
    // Sort: target sheet plans first, then top-to-bottom, left-to-right
    raw_views.sort_by(|a, b| {
        let a_in = bbox_overlap_ratio(&a.0, &sheet_bounds) >= 0.4;
        let b_in = bbox_overlap_ratio(&b.0, &sheet_bounds) >= 0.4;
        b_in.cmp(&a_in)
            .then_with(|| {
                let ay = 0.5 * (a.0.min.y + a.0.max.y);
                let by = 0.5 * (b.0.min.y + b.0.max.y);
                by.total_cmp(&ay)
            })
            .then_with(|| a.0.min.x.total_cmp(&b.0.min.x))
    });

    let mut detected_plans: Vec<SheetPlanView> = raw_views
        .into_iter()
        .enumerate()
        .map(|(idx, (bounds, entity_count))| {
            let on_target = bbox_overlap_ratio(&bounds, &sheet_bounds) >= 0.4;
            let parent_frame = detected_frames
                .iter()
                .find(|f| bbox_overlap_ratio(&bounds, &f.outer_bounds) >= 0.4);
            SheetPlanView {
                view_id: format!("VIEW-{:02}", idx + 1),
                label: format!("Mặt bằng #{:02}", idx + 1),
                detected_floor: None,
                detected_option: parent_frame.and_then(|f| f.detected_option.clone()),
                detected_scale: parent_frame.and_then(|f| f.inferred_scale),
                parent_frame_handle: parent_frame.map(|f| f.frame_handle.clone()),
                is_on_target_sheet: on_target,
                title_handle: None,
                title_bounds: None,
                bounds,
                entity_count,
            }
        })
        .collect();

    let mut detected_sheet_scale: Option<f64> = None;
    for tc in &titles {
        if detected_sheet_scale.is_none() && tc.bounds.intersects_2d(&sheet_bounds) {
            detected_sheet_scale = tc.scale;
        }
        let mut best_idx: Option<usize> = None;
        let mut best_score = f64::INFINITY;
        let t_cx = 0.5 * (tc.bounds.min.x + tc.bounds.max.x);
        let t_cy = 0.5 * (tc.bounds.min.y + tc.bounds.max.y);

        for (v_idx, view) in detected_plans.iter().enumerate() {
            let d = bbox_distance_2d(&tc.bounds, &view.bounds);
            let x_inside = t_cx >= view.bounds.min.x - 1000.0 && t_cx <= view.bounds.max.x + 1000.0;
            let below_plan = view.bounds.min.y >= t_cy - 400.0;
            let mut score = d;
            if !x_inside {
                score += 4000.0;
            }
            if !below_plan {
                score += 2200.0;
            }
            if score < best_score && d <= 4500.0 {
                best_score = score;
                best_idx = Some(v_idx);
            }
        }
        if let Some(v_idx) = best_idx {
            let view = &mut detected_plans[v_idx];
            view.label = tc.label.clone();
            view.detected_floor = tc.floor.as_ref().map(|(_, disp)| disp.clone());
            if let Some((_, opt_disp)) = &tc.option {
                view.detected_option = Some(opt_disp.clone());
            }
            if tc.scale.is_some() {
                view.detected_scale = tc.scale;
            }
            view.title_handle = Some(tc.handle.clone());
            view.title_bounds = Some(tc.bounds);
        }
    }

    // 4. Match (target_floor, target_option) accurately — distinguishing same-floor different-option plans!
    let inferred_floor = explicit_target_floor
        .and_then(extract_floor_token)
        .or_else(|| table_title.and_then(extract_floor_token));
    let inferred_option = explicit_target_option
        .and_then(extract_option_token)
        .or_else(|| table_title.and_then(extract_option_token));

    let mut matched_source_plan_id: Option<String> = None;
    let mut same_floor_other_option_plan_ids: Vec<String> = Vec::new();

    if let Some((ref target_fk, _)) = inferred_floor {
        let same_floor_views: Vec<&SheetPlanView> = detected_plans
            .iter()
            .filter(|v| {
                v.detected_floor
                    .as_deref()
                    .and_then(extract_floor_token)
                    .is_some_and(|(fk, _)| fk == *target_fk)
            })
            .collect();

        let target_opt_key = inferred_option.as_ref().map(|(ok, _)| ok.clone());

        // Priority 1: Exact floor + exact option + on target sheet
        let best = same_floor_views
            .iter()
            .find(|v| {
                v.is_on_target_sheet
                    && target_opt_key.as_ref().is_some_and(|ok| {
                        v.detected_option
                            .as_deref()
                            .and_then(extract_option_token)
                            .is_some_and(|(vok, _)| vok == *ok)
                    })
            })
            // Priority 2: Exact floor + exact option anywhere
            .or_else(|| {
                same_floor_views.iter().find(|v| {
                    target_opt_key.as_ref().is_some_and(|ok| {
                        v.detected_option
                            .as_deref()
                            .and_then(extract_option_token)
                            .is_some_and(|(vok, _)| vok == *ok)
                    })
                })
            })
            // Priority 3: Exact floor on target sheet (when target_option is unspecified)
            .or_else(|| {
                if target_opt_key.is_none() {
                    same_floor_views.iter().find(|v| v.is_on_target_sheet)
                } else {
                    None
                }
            })
            // Priority 4: Unique match on target sheet when no option tags exist on views
            .or_else(|| {
                same_floor_views
                    .iter()
                    .find(|v| v.is_on_target_sheet && v.detected_option.is_none())
            });

        if let Some(m) = best {
            let matched_id = m.view_id.clone();
            for other in &same_floor_views {
                if other.view_id != matched_id {
                    same_floor_other_option_plan_ids.push(other.view_id.clone());
                }
            }
            matched_source_plan_id = Some(matched_id);
        }
    } else {
        let on_target: Vec<&SheetPlanView> = detected_plans
            .iter()
            .filter(|v| v.is_on_target_sheet)
            .collect();
        if on_target.len() == 1 {
            matched_source_plan_id = Some(on_target[0].view_id.clone());
        }
    }

    // 5. Learn layout conventions from existing drawing entities & frames
    annot_heights.sort_by(|a, b| a.total_cmp(b));
    let median_annotation_text_height_mm = if annot_heights.is_empty() {
        note_heights.sort_by(|a, b| a.total_cmp(b));
        note_heights.get(note_heights.len() / 2).copied()
    } else {
        Some(annot_heights[annot_heights.len() / 2])
    };
    title_heights.sort_by(|a, b| a.total_cmp(b));
    let median_title_h = title_heights.get(title_heights.len() / 2).copied();

    let dominant_annotation_layer = annot_layer_counts
        .into_iter()
        .max_by_key(|(_, cnt)| *cnt)
        .map(|(layer, _)| layer);

    let target_frame = detected_frames
        .iter()
        .find(|f| f.is_target_sheet)
        .or_else(|| detected_frames.first());

    // Learn adjacent sheet grid pitch (X & Y spacing between consecutive frames)
    let mut pitch_xs: Vec<f64> = Vec::new();
    let mut pitch_ys: Vec<f64> = Vec::new();
    for i in 0..detected_frames.len() {
        for j in (i + 1)..detected_frames.len() {
            let dx = (detected_frames[j].outer_bounds.min.x - detected_frames[i].outer_bounds.min.x).abs();
            let dy = (detected_frames[j].outer_bounds.min.y - detected_frames[i].outer_bounds.min.y).abs();
            if dy < 2000.0 && dx > 5000.0 {
                pitch_xs.push(dx);
            }
            if dx < 2000.0 && dy > 5000.0 {
                pitch_ys.push(dy);
            }
        }
    }
    pitch_xs.sort_by(|a, b| a.total_cmp(b));
    pitch_ys.sort_by(|a, b| a.total_cmp(b));
    let pitch_x = pitch_xs.first().copied();
    let pitch_y = pitch_ys.first().copied();

    let eff_scale = detected_sheet_scale
        .or_else(|| target_frame.and_then(|f| f.inferred_scale))
        .unwrap_or(100.0);
    let rec_text_h = median_annotation_text_height_mm
        .map(|m| m.clamp(eff_scale * 1.4, eff_scale * 2.4))
        .unwrap_or(eff_scale * 1.6);

    let notes_summary = if let Some(tf) = target_frame {
        format!(
            "Hồ sơ dùng {} khung bản vẽ ({}{}); cỡ chữ ghi chú trung vị {:.0} mm, đề xuất cỡ chữ bảng {:.0} mm trên layer '{}'.",
            detected_frames.len(),
            tf.block_name.as_deref().unwrap_or("khung tiêu chuẩn"),
            tf.inferred_paper_standard
                .as_deref()
                .map(|s| format!(", {s}"))
                .unwrap_or_default(),
            median_annotation_text_height_mm.unwrap_or(rec_text_h),
            rec_text_h,
            dominant_annotation_layer.as_deref().unwrap_or("0")
        )
    } else {
        format!(
            "Không phát hiện block khung tên chuẩn; học cỡ chữ ghi chú trung vị {:.0} mm trên layer '{}'.",
            median_annotation_text_height_mm.unwrap_or(rec_text_h),
            dominant_annotation_layer.as_deref().unwrap_or("0")
        )
    };

    let learned_conventions = DrawingLayoutConventions {
        existing_frame_count: detected_frames.len(),
        existing_table_count,
        existing_table_layers,
        dominant_annotation_layer,
        median_note_text_height_mm: median_annotation_text_height_mm,
        median_title_text_height_mm: median_title_h,
        recommended_table_text_height_mm: Some((rec_text_h * 10.0).round() / 10.0),
        template_frame_block_name: target_frame.and_then(|f| f.block_name.clone()),
        template_frame_layer: target_frame.map(|f| f.layer.clone()),
        template_outer_width_mm: target_frame.map(|f| f.width_mm),
        template_outer_height_mm: target_frame.map(|f| f.height_mm),
        inferred_paper_standard: target_frame.and_then(|f| f.inferred_paper_standard.clone()),
        adjacent_sheet_pitch_x_mm: pitch_x.map(|v| (v * 10.0).round() / 10.0),
        adjacent_sheet_pitch_y_mm: pitch_y.map(|v| (v * 10.0).round() / 10.0),
        notes_placement_summary: notes_summary,
    };

    // 6. Build concrete preview-only DedicatedScheduleSheetProposal aligned to the learned frame template
    let frame_w = target_frame.map(|f| f.width_mm).unwrap_or(sw * 1.15);
    let frame_h = target_frame.map(|f| f.height_mm).unwrap_or(sh * 1.05);
    let gap_x = pitch_x
        .map(|px| (px - frame_w).max(3000.0))
        .unwrap_or(4000.0);
    // Place the proposed dedicated schedule sheet cleanly to the LEFT of the drawing's leftmost frame
    // (or right of rightmost frame), guaranteed outside existing drawing extents!
    let all_ext = drawing_overall_bounds.unwrap_or(sheet_bounds);
    let prop_min_x = all_ext.min.x - gap_x - frame_w;
    let prop_min_y = target_frame
        .map(|f| f.outer_bounds.min.y)
        .unwrap_or(sheet_bounds.min.y);
    let prop_frame = BoundingBox3D {
        min: Point3D::xy(prop_min_x, prop_min_y),
        max: Point3D::xy(prop_min_x + frame_w, prop_min_y + frame_h),
    };
    let border_inset = (frame_w * 0.03).clamp(300.0, 1200.0);
    let tb_strip_w = (frame_w * 0.14).clamp(3000.0, 6500.0);
    let prop_printable = BoundingBox3D {
        min: Point3D::xy(prop_frame.min.x + border_inset, prop_frame.min.y + border_inset),
        max: Point3D::xy(
            prop_frame.max.x - tb_strip_w,
            prop_frame.max.y - border_inset,
        ),
    };
    let floor_disp = inferred_floor
        .as_ref()
        .map(|(_, d)| d.clone())
        .or_else(|| explicit_target_floor.map(|s| s.to_string()));
    let opt_disp = inferred_option
        .as_ref()
        .map(|(_, d)| d.clone())
        .or_else(|| explicit_target_option.map(|s| s.to_string()));
    let sheet_title = match (&floor_disp, &opt_disp) {
        (Some(f), Some(o)) => format!("TỜ THỐNG KÊ KIẾN TRÚC – {f} – {o}"),
        (Some(f), None) => format!("TỜ THỐNG KÊ KIẾN TRÚC – {f}"),
        _ => "TỜ THỐNG KÊ KIẾN TRÚC".to_string(),
    };
    let dedicated_sheet_proposal = Some(DedicatedScheduleSheetProposal {
        requires_architect_approval: true,
        suggested_sheet_title: sheet_title,
        template_block_name: learned_conventions.template_frame_block_name.clone(),
        template_layer: learned_conventions.template_frame_layer.clone(),
        suggested_frame_bounds: prop_frame,
        suggested_printable_zone: prop_printable,
        inferred_scale: eff_scale,
        notes: vec![
            format!(
                "Đề xuất tạo tờ thống kê riêng theo template hiện hữu ({:.0} × {:.0} mm, tỷ lệ ~1:{:.0}) ở vùng trống bên trái toàn bộ khung bản vẽ hiện có.",
                frame_w, frame_h, eff_scale
            ),
            "Chờ kiến trúc sư phê duyệt trước khi chèn block khung tên và tạo bảng thống kê mới.".into(),
        ],
    });

    SheetContextReport {
        sheet_bounds,
        project_name: detected_project_name,
        target_frame_handle,
        detected_frames,
        detected_plans,
        target_floor: floor_disp,
        target_option: opt_disp,
        matched_source_plan_id,
        same_floor_other_option_plan_ids,
        median_annotation_text_height_mm,
        detected_sheet_scale: detected_sheet_scale.or(Some(eff_scale)),
        learned_conventions: Some(learned_conventions),
        dedicated_sheet_proposal,
    }
}

/// Generate preferred anchor points near the matched source plan (right, below, left, above)
/// so `plan_object_placement` prioritizes empty pockets closest to the matching floor plan first.
pub fn preferred_anchors_for_source_plan(
    ctx: &SheetContextReport,
    table_w: f64,
    table_h: f64,
    clearance: f64,
) -> Vec<(f64, f64)> {
    let Some(src_id) = &ctx.matched_source_plan_id else {
        return vec![];
    };
    let Some(src) = ctx.detected_plans.iter().find(|p| p.view_id == *src_id) else {
        return vec![];
    };
    let sb = src.bounds;
    vec![
        (sb.max.x + clearance, sb.max.y - table_h),
        (sb.min.x, sb.min.y - clearance - table_h),
        (sb.max.x - table_w, sb.min.y - clearance - table_h),
        (sb.min.x - clearance - table_w, sb.max.y - table_h),
        (sb.min.x, sb.max.y + clearance),
    ]
}

/// Evaluate geometric safety AND architectural layout quality separately for a proposed placement.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_placement_layout(
    ctx: &SheetContextReport,
    zone_bounds: BoundingBox3D,
    placed_bounds: Option<BoundingBox3D>,
    clearance: f64,
    sheet_scale: f64,
    table_text_height_mm: Option<f64>,
    min_obstacle_gap_mm: Option<f64>,
    is_dedicated_sheet: bool,
) -> ArchitecturalPlacementEvaluation {
    let Some(pb) = placed_bounds else {
        return ArchitecturalPlacementEvaluation {
            geometric_safety_verdict: "BLOCKED".into(),
            architectural_layout_verdict: "INFEASIBLE".into(),
            plan_association: PlanAssociationAssessment {
                source_plan_id: ctx.matched_source_plan_id.clone(),
                source_plan_label: ctx
                    .matched_source_plan_id
                    .as_ref()
                    .and_then(|id| ctx.detected_plans.iter().find(|p| p.view_id == *id))
                    .map(|p| p.label.clone()),
                distance_to_source_plan_mm: None,
                nearest_other_plan_id: None,
                nearest_other_plan_label: None,
                distance_to_other_plan_mm: None,
                status: "no_safe_location".into(),
                risk_of_plan_confusion: false,
                summary: "Không còn vùng trống đủ khoảng hở trong khu vực được phép để đặt bảng."
                    .into(),
            },
            scorecard: SheetLayoutScorecard {
                alignment_score: 0.0,
                whitespace_score: 0.0,
                reading_order_score: 0.0,
                text_scale_score: 0.0,
                sheet_balance_score: 0.0,
                overall_score: 0.0,
                table_text_height_mm,
                paper_text_height_mm: table_text_height_mm
                    .map(|h| (h / sheet_scale.max(1.0) * 100.0).round() / 100.0),
                sheet_annotation_median_mm: ctx.median_annotation_text_height_mm,
                text_scale_status: "unknown".into(),
                min_actual_clearance_mm: 0.0,
                table_to_sheet_area_pct: 0.0,
                notes: vec!["Vùng đặt bảng không đủ diện tích hoặc bị chắn hoàn toàn.".into()],
            },
            dedicated_sheet_recommendation: DedicatedSheetRecommendation {
                recommended: true,
                reasons: vec![
                    "Không tồn tại vị trí an toàn đủ khoảng hở trong tờ bản vẽ hiện tại.".into(),
                ],
                suggested_action:
                    "Đề xuất tạo tờ thống kê riêng theo template hiện hữu (chờ KTS duyệt trước khi tạo)."
                        .into(),
                template_proposal: ctx.dedicated_sheet_proposal.clone(),
            },
        };
    };

    let mut notes: Vec<String> = Vec::new();
    let mut ded_reasons: Vec<String> = Vec::new();

    // 1. Plan & Option Association (including same-floor different-option cross-check!)
    let source_plan = ctx
        .matched_source_plan_id
        .as_ref()
        .and_then(|id| ctx.detected_plans.iter().find(|p| p.view_id == *id));

    let plan_association = if is_dedicated_sheet {
        PlanAssociationAssessment {
            source_plan_id: source_plan.map(|p| p.view_id.clone()),
            source_plan_label: source_plan.map(|p| p.label.clone()),
            distance_to_source_plan_mm: None,
            nearest_other_plan_id: None,
            nearest_other_plan_label: None,
            distance_to_other_plan_mm: None,
            status: "dedicated_schedule_sheet".into(),
            risk_of_plan_confusion: false,
            summary: "Đặt trên tờ thống kê riêng theo template hiện hữu — hoàn toàn tách bạch, không gây hiểu nhầm với mặt bằng hoặc phương án khác.".into(),
        }
    } else if let Some(src) = source_plan {
        let d_src = bbox_distance_2d(&pb, &src.bounds);
        let mut nearest_other: Option<(&SheetPlanView, f64)> = None;
        for other in &ctx.detected_plans {
            if other.view_id == src.view_id {
                continue;
            }
            let d_other = bbox_distance_2d(&pb, &other.bounds);
            if nearest_other.is_none_or(|(_, best)| d_other < best) {
                nearest_other = Some((other, d_other));
            }
        }

        let (risk_confusion, status, summary) = if let Some((other, d_other)) = nearest_other {
            let is_same_floor_other_opt = ctx
                .same_floor_other_option_plan_ids
                .iter()
                .any(|id| id == &other.view_id);
            if d_other + 500.0 < d_src {
                let kind_label = if is_same_floor_other_opt {
                    "cross_option_confusion"
                } else {
                    "ambiguous_near_other_plan"
                };
                let other_tag = if let Some(opt) = &other.detected_option {
                    format!("{} ({opt})", other.label)
                } else {
                    other.label.clone()
                };
                let src_tag = if let Some(opt) = &src.detected_option {
                    format!("{} ({opt})", src.label)
                } else {
                    src.label.clone()
                };
                ded_reasons.push(format!(
                    "Bảng của '{src_tag}' đang đặt gần '{other_tag}' ({d_other:.0} mm) hơn so với mặt bằng nguồn ({d_src:.0} mm), dễ gây hiểu nhầm khi đọc bản vẽ."
                ));
                (
                    true,
                    kind_label.to_string(),
                    format!(
                        "CẢNH BÁO LIÊN KẾT MẶT BẰNG: Bảng '{src_tag}' nằm cách '{other_tag}' chỉ {d_other:.0} mm nhưng cách mặt bằng nguồn '{src_tag}' tới {d_src:.0} mm — bị khóa ghi tự động do nguy cơ nhầm lẫn."
                    ),
                )
            } else {
                (
                    false,
                    "near_source_plan".to_string(),
                    format!(
                        "Bảng nằm gần mặt bằng nguồn '{}' ({:.0} mm), tách bạch với '{}'.",
                        src.label, d_src, other.label
                    ),
                )
            }
        } else {
            (
                false,
                "near_source_plan".to_string(),
                format!(
                    "Tờ bản vẽ chỉ có 1 mặt bằng nguồn '{}' (khoảng cách {:.0} mm) — liên kết rõ ràng.",
                    src.label, d_src
                ),
            )
        };

        PlanAssociationAssessment {
            source_plan_id: Some(src.view_id.clone()),
            source_plan_label: Some(src.label.clone()),
            distance_to_source_plan_mm: Some((d_src * 10.0).round() / 10.0),
            nearest_other_plan_id: nearest_other.map(|(o, _)| o.view_id.clone()),
            nearest_other_plan_label: nearest_other.map(|(o, _)| o.label.clone()),
            distance_to_other_plan_mm: nearest_other.map(|(_, d)| (d * 10.0).round() / 10.0),
            status,
            risk_of_plan_confusion: risk_confusion,
            summary,
        }
    } else {
        PlanAssociationAssessment {
            source_plan_id: None,
            source_plan_label: None,
            distance_to_source_plan_mm: None,
            nearest_other_plan_id: None,
            nearest_other_plan_label: None,
            distance_to_other_plan_mm: None,
            status: "neutral_sheet_margin".into(),
            risk_of_plan_confusion: false,
            summary: "Không phát hiện mặt bằng cạnh tranh trong vùng đặt bảng.".into(),
        }
    };

    // 2. Alignment score (0..100)
    let ml = (pb.min.x - zone_bounds.min.x).max(0.0);
    let mr = (zone_bounds.max.x - pb.max.x).max(0.0);
    let mb = (pb.min.y - zone_bounds.min.y).max(0.0);
    let mt = (zone_bounds.max.y - pb.max.y).max(0.0);
    let edge_align_x = ml.min(mr);
    let edge_align_y = mb.min(mt);
    let plan_align_x = source_plan
        .map(|s| (pb.min.x - s.bounds.min.x).abs().min((pb.max.x - s.bounds.max.x).abs()))
        .unwrap_or(f64::INFINITY);
    let best_x_err = edge_align_x.min(plan_align_x);
    let alignment_score = if is_dedicated_sheet && edge_align_x <= 2500.0 && edge_align_y <= 2500.0
    {
        92.0
    } else if best_x_err <= clearance * 2.2 && edge_align_y <= clearance * 2.5 {
        92.0
    } else if best_x_err <= clearance * 4.0 {
        80.0
    } else {
        68.0
    };

    // 3. Whitespace score (0..100)
    let border_min = ml.min(mr).min(mb).min(mt);
    let min_actual_clearance = min_obstacle_gap_mm
        .map(|g| g.min(border_min))
        .unwrap_or(border_min);
    let ratio = if clearance > 1e-6 {
        min_actual_clearance / clearance
    } else {
        1.0
    };
    let whitespace_score = if ratio >= 1.5 {
        95.0
    } else if ratio >= 1.15 {
        85.0
    } else if ratio >= 0.99 {
        72.0
    } else {
        25.0
    };
    if ratio < 1.15 {
        notes.push(format!(
            "Khoảng trắng thực tế ({min_actual_clearance:.0} mm) sát ngưỡng tối thiểu ({clearance:.0} mm)."
        ));
    }

    // 4. Reading order score (0..100)
    let reading_order_score = if is_dedicated_sheet {
        96.0
    } else if plan_association.risk_of_plan_confusion {
        42.0
    } else if let Some(src) = source_plan {
        let is_right = pb.min.x >= src.bounds.max.x - 100.0;
        let is_below = pb.max.y <= src.bounds.min.y + 100.0;
        if is_right || is_below {
            92.0
        } else {
            78.0
        }
    } else {
        82.0
    };

    // 5. Text scale consistency score (0..100)
    let paper_th = table_text_height_mm.map(|h| h / sheet_scale.max(1.0));
    let (text_scale_score, text_scale_status) = match paper_th {
        Some(p) if (1.35..=2.60).contains(&p) => {
            if let Some(med) = ctx.median_annotation_text_height_mm {
                let rel = table_text_height_mm.unwrap() / med.max(1.0);
                if (0.75..=1.35).contains(&rel) {
                    (96.0, "balanced".to_string())
                } else {
                    notes.push(format!(
                        "Cỡ chữ bảng ({:.0} mm) hơi lệch so với trung vị chữ ghi chú trên tờ ({:.0} mm).",
                        table_text_height_mm.unwrap(),
                        med
                    ));
                    (82.0, "balanced".to_string())
                }
            } else {
                (92.0, "balanced".to_string())
            }
        }
        Some(p) if p < 1.35 => {
            notes.push(format!(
                "Cỡ chữ trên giấy ({p:.2} mm tại tỷ lệ 1:{sheet_scale:.0}) nhỏ hơn chuẩn dễ đọc (>= 1.4 mm)."
            ));
            (55.0, "too_small".to_string())
        }
        Some(p) => {
            notes.push(format!(
                "Cỡ chữ trên giấy ({p:.2} mm tại tỷ lệ 1:{sheet_scale:.0}) lớn hơn cỡ chữ bảng thông thường (<= 2.6 mm)."
            ));
            (65.0, "too_large".to_string())
        }
        None => (80.0, "unknown".to_string()),
    };

    // 6. Sheet balance score (0..100)
    let (tw, th) = bbox_size(&pb);
    let (zw, zh) = bbox_size(&zone_bounds);
    let area_pct = ((tw * th) / (zw * zh).max(1.0)) * 100.0;
    let sheet_balance_score = if is_dedicated_sheet {
        92.0
    } else if (2.5..=22.0).contains(&area_pct) && !plan_association.risk_of_plan_confusion {
        88.0
    } else if plan_association.risk_of_plan_confusion {
        56.0
    } else if area_pct > 30.0 {
        notes.push(format!(
            "Bảng chiếm {:.1}% diện tích vùng vẽ, làm nặng bố cục tờ.",
            area_pct
        ));
        60.0
    } else {
        78.0
    };

    let overall_score: f64 = (0.20_f64 * alignment_score
        + 0.20_f64 * whitespace_score
        + 0.25_f64 * reading_order_score
        + 0.15_f64 * text_scale_score
        + 0.20_f64 * sheet_balance_score)
        .round();

    // 7. Separate Geometric Safety Verdict vs Architectural Layout Verdict
    let geom_verdict = if min_actual_clearance + 1e-2 >= clearance {
        "PASS"
    } else {
        "BLOCKED"
    };
    let arch_verdict = if plan_association.risk_of_plan_confusion || overall_score < 65.0 {
        "NEEDS_ARCHITECT_DECISION"
    } else if overall_score >= 80.0 {
        "GOOD"
    } else {
        "ACCEPTABLE_WITH_NOTES"
    };

    if !is_dedicated_sheet && overall_score < 72.0 && ded_reasons.is_empty() {
        ded_reasons.push(format!(
            "Điểm cân đối bố cục toàn tờ thấp ({overall_score:.0}/100) do vùng trống còn lại chật hẹp."
        ));
    }
    let rec_dedicated =
        !is_dedicated_sheet && (plan_association.risk_of_plan_confusion || overall_score < 70.0);
    let suggested_action = if rec_dedicated {
        "Đề xuất tách sang tờ thống kê riêng theo template hiện hữu (chờ KTS duyệt trước khi tạo), hoặc KTS xác nhận rõ ràng ghi đè ngoại lệ sau khi xem trước.".to_string()
    } else if is_dedicated_sheet {
        "Tờ thống kê riêng theo template đạt bố cục rõ ràng; chờ KTS duyệt để khởi tạo khung và ghi bảng vào DWG.".to_string()
    } else {
        "Vị trí đề xuất trong tờ đạt cả an toàn hình học lẫn liên kết mặt bằng; KTS xem trước và xác nhận để thực thi.".to_string()
    };

    ArchitecturalPlacementEvaluation {
        geometric_safety_verdict: geom_verdict.into(),
        architectural_layout_verdict: arch_verdict.into(),
        plan_association,
        scorecard: SheetLayoutScorecard {
            alignment_score,
            whitespace_score,
            reading_order_score,
            text_scale_score,
            sheet_balance_score,
            overall_score,
            table_text_height_mm,
            paper_text_height_mm: paper_th.map(|v| (v * 100.0).round() / 100.0),
            sheet_annotation_median_mm: ctx.median_annotation_text_height_mm,
            text_scale_status,
            min_actual_clearance_mm: (min_actual_clearance * 10.0).round() / 10.0,
            table_to_sheet_area_pct: (area_pct * 100.0).round() / 100.0,
            notes,
        },
        dedicated_sheet_recommendation: DedicatedSheetRecommendation {
            recommended: rec_dedicated,
            reasons: ded_reasons,
            suggested_action,
            template_proposal: if rec_dedicated || is_dedicated_sheet {
                ctx.dedicated_sheet_proposal.clone()
            } else {
                None
            },
        },
    }
}

/// Alpha.12 P3: Audit an entire unified annotation batch (room labels, MLeaders, door marks,
/// floor levels, and schedule tables) against both existing DWG obstacles and pairwise overlaps.
#[allow(clippy::too_many_arguments)]
pub fn audit_unified_annotation_batch(
    existing_obstacles: &[BoundingBox3D],
    placed_item_bounds: &[BoundingBox3D],
    room_labels_inside_polygon: usize,
    mleader_callouts: usize,
    schedule_tables_placed: usize,
    unplaceable_count: usize,
    leader_dim_text_crossings: usize,
    required_clearance_mm: f64,
) -> crate::model::BatchCollisionAudit {
    let tol = (required_clearance_mm - 1.0).max(0.0);
    let mut obstacle_collisions = 0usize;
    let mut inter_annotation_collisions = 0usize;
    let mut min_clearance = f64::INFINITY;

    for pb in placed_item_bounds {
        for ob in existing_obstacles {
            let d = bbox_distance_2d(pb, ob);
            if d < min_clearance {
                min_clearance = d;
            }
            if d < tol {
                obstacle_collisions += 1;
            }
        }
    }
    for i in 0..placed_item_bounds.len() {
        for j in (i + 1)..placed_item_bounds.len() {
            let d = bbox_distance_2d(&placed_item_bounds[i], &placed_item_bounds[j]);
            if d < min_clearance {
                min_clearance = d;
            }
            if d < tol {
                inter_annotation_collisions += 1;
            }
        }
    }
    if !min_clearance.is_finite() {
        min_clearance = required_clearance_mm;
    }
    let all_clear = obstacle_collisions == 0
        && inter_annotation_collisions == 0
        && leader_dim_text_crossings == 0;

    crate::model::BatchCollisionAudit {
        total_planned_items: placed_item_bounds.len(),
        room_labels_inside_polygon,
        mleader_callouts,
        schedule_tables_placed,
        unplaceable_count,
        obstacle_collisions,
        inter_annotation_collisions,
        leader_dim_text_crossings,
        min_clearance_mm: (min_clearance * 10.0).round() / 10.0,
        all_clear,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::DrawingSpace;
    use std::collections::BTreeMap;

    fn mk_box_ent(handle: &str, minx: f64, miny: f64, maxx: f64, maxy: f64) -> CadEntity {
        CadEntity {
            handle: handle.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "A-GRID".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::xy(minx, miny),
                max: Point3D::xy(maxx, maxy),
            }),
            geometry: EntityGeometry::Generic { summary: None },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        }
    }

    fn mk_frame_ent(
        handle: &str,
        block_name: &str,
        minx: f64,
        miny: f64,
        maxx: f64,
        maxy: f64,
        attrs: BTreeMap<String, String>,
    ) -> CadEntity {
        CadEntity {
            handle: handle.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: "KHUNG TEN".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::xy(minx, miny),
                max: Point3D::xy(maxx, maxy),
            }),
            geometry: EntityGeometry::BlockReference {
                block_name: block_name.into(),
                insertion: Point3D::xy(minx, miny),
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
        }
    }

    fn mk_text_ent(
        handle: &str,
        text: &str,
        height: f64,
        minx: f64,
        miny: f64,
        maxx: f64,
        maxy: f64,
    ) -> CadEntity {
        CadEntity {
            handle: handle.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Text,
            layer: "A-TEXT".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::xy(minx, miny),
                max: Point3D::xy(maxx, maxy),
            }),
            geometry: EntityGeometry::Text {
                content: text.into(),
                plain_text: Some(text.into()),
                detected_encoding: None,
                position: Point3D::xy(minx, miny),
                height,
                rotation_rad: 0.0,
            },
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
    fn recognizes_dual_floor_sheet_and_flags_floor1_table_under_floor2() {
        let sheet = BoundingBox3D {
            min: Point3D::xy(0.0, 0.0),
            max: Point3D::xy(26000.0, 22000.0),
        };
        let ents = vec![
            mk_box_ent("F1", 1000.0, 12500.0, 24000.0, 20500.0),
            mk_text_ent("T1", "MẶT BẰNG TẦNG 1\\PTỈ LỆ 1/100", 320.0, 10000.0, 11200.0, 14000.0, 12200.0),
            mk_box_ent("F2", 1000.0, 2800.0, 24000.0, 10800.0),
            mk_text_ent("T2", "MẶT BẰNG TẦNG 2\\PTỈ LỆ 1/100", 320.0, 10000.0, 1400.0, 14000.0, 2400.0),
            mk_text_ent("A1", "P. KHÁCH", 120.0, 5000.0, 15000.0, 6000.0, 15200.0),
        ];

        let ctx = analyze_sheet_context(
            sheet,
            &ents,
            Some("BẢNG THỐNG KÊ PHÒNG – Tầng 1 – Phương án 1"),
            None,
            None,
            &[],
        );
        assert_eq!(ctx.detected_plans.len(), 2);
        assert_eq!(ctx.target_floor.as_deref(), Some("Tầng 1"));
        assert_eq!(ctx.target_option.as_deref(), Some("Phương án 1"));
        assert_eq!(ctx.matched_source_plan_id.as_deref(), Some("VIEW-01"));

        let eval_under_f2 = evaluate_placement_layout(
            &ctx,
            sheet,
            Some(BoundingBox3D {
                min: Point3D::xy(500.0, 400.0),
                max: Point3D::xy(9500.0, 2400.0),
            }),
            225.0,
            75.0,
            Some(110.0),
            Some(225.0),
            false,
        );
        assert_eq!(eval_under_f2.geometric_safety_verdict, "PASS");
        assert_eq!(eval_under_f2.architectural_layout_verdict, "NEEDS_ARCHITECT_DECISION");
        assert_eq!(eval_under_f2.plan_association.status, "ambiguous_near_other_plan");
        assert!(eval_under_f2.plan_association.risk_of_plan_confusion);
        assert!(eval_under_f2.dedicated_sheet_recommendation.recommended);
        assert!(eval_under_f2.dedicated_sheet_recommendation.template_proposal.is_some());

        let eval_dedicated = evaluate_placement_layout(
            &ctx,
            BoundingBox3D {
                min: Point3D::xy(30000.0, 0.0),
                max: Point3D::xy(56000.0, 22000.0),
            },
            Some(BoundingBox3D {
                min: Point3D::xy(31000.0, 18000.0),
                max: Point3D::xy(40600.0, 20000.0),
            }),
            225.0,
            75.0,
            Some(110.0),
            Some(1000.0),
            true,
        );
        assert_eq!(eval_dedicated.geometric_safety_verdict, "PASS");
        assert_eq!(eval_dedicated.architectural_layout_verdict, "GOOD");
        assert_eq!(eval_dedicated.plan_association.status, "dedicated_schedule_sheet");
        assert!(!eval_dedicated.plan_association.risk_of_plan_confusion);
        assert!(!eval_dedicated.dedicated_sheet_recommendation.recommended);
        assert!(eval_dedicated.scorecard.overall_score >= 90.0);
    }

    #[test]
    fn distinguishes_same_floor_different_options_and_learns_frame_template() {
        let sheet_opt1 = BoundingBox3D {
            min: Point3D::xy(0.0, 0.0),
            max: Point3D::xy(26000.0, 22000.0),
        };
        let mut attrs1 = BTreeMap::new();
        attrs1.insert("PROJECT".into(), "NHÀ PHỐ GIA ĐÌNH".into());
        let drawing_ents = vec![
            mk_frame_ent("FR1", "KHUNG_A3_STD", 0.0, 0.0, 31500.0, 22275.0, attrs1),
            mk_frame_ent("FR2", "KHUNG_A3_STD", 36000.0, 0.0, 67500.0, 22275.0, BTreeMap::new()),
            mk_box_ent("P1", 1500.0, 12000.0, 23000.0, 20000.0),
            mk_text_ent("T1", "MẶT BẰNG TẦNG 1\\PTỈ LỆ 1/100", 300.0, 10000.0, 10500.0, 14000.0, 11500.0),
            mk_box_ent("P2", 37500.0, 12000.0, 59000.0, 20000.0),
            mk_text_ent("T2", "MẶT BẰNG TẦNG 1\\PTỈ LỆ 1/100", 300.0, 46000.0, 10500.0, 50000.0, 11500.0),
            mk_text_ent("NOTE1", "PHÒNG KHÁCH", 120.0, 4000.0, 15000.0, 5000.0, 15200.0),
        ];

        let ctx = analyze_sheet_context_with_drawing(
            sheet_opt1,
            &drawing_ents,
            &drawing_ents,
            Some("BẢNG THỐNG KÊ PHÒNG – Tầng 1 – Phương án 1"),
            Some("Tầng 1"),
            Some("Phương án 1"),
            &[],
        );

        assert_eq!(ctx.detected_frames.len(), 2);
        assert_eq!(ctx.project_name.as_deref(), Some("NHÀ PHỐ GIA ĐÌNH"));
        assert_eq!(ctx.matched_source_plan_id.as_deref(), Some("VIEW-01"));
        assert_eq!(ctx.same_floor_other_option_plan_ids, vec!["VIEW-02"]);
        let conv = ctx.learned_conventions.as_ref().expect("conventions learned");
        assert_eq!(conv.template_frame_block_name.as_deref(), Some("KHUNG_A3_STD"));
        assert_eq!(conv.adjacent_sheet_pitch_x_mm, Some(36000.0));
        let prop = ctx.dedicated_sheet_proposal.as_ref().expect("template proposal");
        assert!(prop.requires_architect_approval);
        assert!(prop.suggested_frame_bounds.max.x < 0.0); // cleanly left of existing sheets!

        // Placing PA1 table closer to PA2's Tầng 1 plan MUST flag cross_option_confusion!
        let eval_cross = evaluate_placement_layout(
            &ctx,
            BoundingBox3D {
                min: Point3D::xy(30000.0, 0.0),
                max: Point3D::xy(65000.0, 22000.0),
            },
            Some(BoundingBox3D {
                min: Point3D::xy(37500.0, 8000.0),
                max: Point3D::xy(47000.0, 10000.0),
            }),
            225.0,
            75.0,
            Some(120.0),
            Some(500.0),
            false,
        );
        assert_eq!(eval_cross.plan_association.status, "cross_option_confusion");
        assert!(eval_cross.plan_association.risk_of_plan_confusion);
        assert_eq!(eval_cross.architectural_layout_verdict, "NEEDS_ARCHITECT_DECISION");
    }

    #[test]
    fn alpha12_p3_unified_batch_collision_audit_catches_obstacle_and_inter_annotation_overlaps() {
        let obs = vec![BoundingBox3D {
            min: Point3D::xy(0.0, 0.0),
            max: Point3D::xy(5000.0, 4000.0),
        }];
        let clean_items = vec![
            BoundingBox3D { min: Point3D::xy(5500.0, 3000.0), max: Point3D::xy(7200.0, 3400.0) },
            BoundingBox3D { min: Point3D::xy(5500.0, 1200.0), max: Point3D::xy(9500.0, 2600.0) },
        ];
        let clean_audit = audit_unified_annotation_batch(&obs, &clean_items, 0, 1, 1, 0, 0, 150.0);
        assert!(clean_audit.all_clear, "clean batch must pass: {clean_audit:?}");
        assert_eq!(clean_audit.obstacle_collisions, 0);
        assert_eq!(clean_audit.inter_annotation_collisions, 0);
        assert!(clean_audit.min_clearance_mm >= 400.0);

        // Now place a second item colliding with the first item AND close to the obstacle
        let bad_items = vec![
            BoundingBox3D { min: Point3D::xy(5050.0, 3000.0), max: Point3D::xy(7200.0, 3400.0) },
            BoundingBox3D { min: Point3D::xy(6800.0, 3200.0), max: Point3D::xy(9000.0, 3600.0) },
        ];
        let bad_audit = audit_unified_annotation_batch(&obs, &bad_items, 1, 1, 0, 0, 0, 150.0);
        assert!(!bad_audit.all_clear);
        assert_eq!(bad_audit.obstacle_collisions, 1);
        assert_eq!(bad_audit.inter_annotation_collisions, 1);
    }
}
