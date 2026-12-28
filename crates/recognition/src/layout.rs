//! P1 Architectural Sheet Layout Intelligence:
//! - Recognizes architectural plan views (floor plans, drawing titles, floor/option/scale metadata)
//!   inside a sheet without hardcoding drawing coordinates or file-specific handles.
//! - Evaluates schedule-to-plan association (prioritizing proximity to the matching floor plan and
//!   explicitly flagging risk of confusion with another floor plan on the same sheet).
//! - Scores alignment, whitespace, reading order, text scale consistency, and whole-sheet balance.
//! - Recommends a dedicated schedule sheet whenever the target sheet lacks a clean, unambiguous area.

use geometry_core::vn_text::normalize_cad_text;
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, EntityKind, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One recognized architectural drawing view / floor plan inside a sheet.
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
    pub title_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_bounds: Option<BoundingBox3D>,
    pub bounds: BoundingBox3D,
    pub entity_count: usize,
}

/// Recognized architectural context of the active drawing sheet.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SheetContextReport {
    pub sheet_bounds: BoundingBox3D,
    pub detected_plans: Vec<SheetPlanView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_floor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_option: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_source_plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_annotation_text_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_sheet_scale: Option<f64>,
}

/// Evaluation of how clearly a placed schedule relates to its source floor plan vs other plans.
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
    /// `"near_source_plan"` | `"ambiguous_near_other_plan"` | `"neutral_sheet_margin"` | `"dedicated_schedule_sheet"`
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
}

/// Complete architectural layout evaluation attached to every placement preview/candidate.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturalPlacementEvaluation {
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

/// Extract normalized floor token (e.g. `"tang_1"`, `"tang_2"`, `"tret"`, `"lau_1"`, `"mai"`, `"ham"`).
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
        if t == "MAI" && (f.contains("MAT BANG") || f.contains("ROOF")) {
            return Some(("mai".into(), "Mái".into()));
        }
        if let Some(rest) = t.strip_prefix('T') {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) && (f.contains("MAT BANG") || f.contains("BANG THONG KE")) {
                return Some((format!("tang_{rest}"), format!("Tầng {rest}")));
            }
        }
    }
    None
}

/// Extract normalized option token (e.g. `"Phương án 1"` / `"PA1"` -> `("pa_1", "Phương án 1")`).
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
                    return Some((format!("pa_{}", n.to_ascii_lowercase()), format!("Phương án {n}")));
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
        || f.contains("FLOOR PLAN")
        || f.contains("GROUND FLOOR")
        || f.contains("ROOF PLAN")
        || f.contains("MAT CAT")
        || f.contains("MAT DUNG")
        || (f.contains("TANG") && f.contains("TI LE"))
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
        min: Point3D::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y), a.min.z.min(b.min.z)),
        max: Point3D::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y), a.max.z.max(b.max.z)),
    }
}

fn bbox_size(b: &BoundingBox3D) -> (f64, f64) {
    ((b.max.x - b.min.x).abs(), (b.max.y - b.min.y).abs())
}

/// Analyze visible entities inside a sheet zone to recognize floor plans, drawing titles,
/// floor/option/scale metadata, and annotation text heights.
pub fn analyze_sheet_context(
    sheet_bounds: BoundingBox3D,
    entities: &[CadEntity],
    table_title: Option<&str>,
    explicit_target_floor: Option<&str>,
    explicit_target_option: Option<&str>,
    exclude_handles: &[String],
) -> SheetContextReport {
    let (sw, sh) = bbox_size(&sheet_bounds);
    let sheet_area = (sw * sh).max(1.0);

    // 1. Collect drawing title texts, annotation text heights, and candidate plan-geometry boxes.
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

    for ent in entities {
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
        if !bb.intersects_2d(&sheet_bounds) {
            continue;
        }
        let (ew, eh) = bbox_size(&bb);
        // Ignore sheet outer frames / enclosing titleblock blocks (> 70% of sheet area)
        if ew * eh >= 0.65 * sheet_area {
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
                    } else if height.is_finite() && *height > 10.0 && *height < 400.0 {
                        annot_heights.push(*height);
                    }
                }
            }
            _ => {
                // Physical drawing geometry belonging to a plan view (lines, polylines, blocks, hatches, dims)
                if ew >= 50.0 || eh >= 50.0 {
                    plan_items.push(bb);
                }
            }
        }
    }

    // 2. Cluster plan geometry horizontally/vertically (gap threshold = 900 mm separates floor plans cleanly)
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

    let mut cluster_map: std::collections::BTreeMap<usize, (BoundingBox3D, usize)> =
        std::collections::BTreeMap::new();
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

    // Keep meaningful architectural plan views (at least 3000 mm wide/tall or >= 3 entities with span >= 2000 mm)
    let mut raw_views: Vec<(BoundingBox3D, usize)> = cluster_map
        .into_values()
        .filter(|(b, cnt)| {
            let (w, h) = bbox_size(b);
            (w >= 3000.0 && h >= 1800.0) || (*cnt >= 3 && w.max(h) >= 2500.0)
        })
        .collect();
    // Sort top-to-bottom, then left-to-right (natural reading order on a sheet)
    raw_views.sort_by(|a, b| {
        let ay = 0.5 * (a.0.min.y + a.0.max.y);
        let by = 0.5 * (b.0.min.y + b.0.max.y);
        by.total_cmp(&ay)
            .then_with(|| a.0.min.x.total_cmp(&b.0.min.x))
    });

    // 3. Pair each title candidate with its nearest plan cluster (strongly preferring a plan directly ABOVE the title!)
    let mut detected_plans: Vec<SheetPlanView> = raw_views
        .into_iter()
        .enumerate()
        .map(|(idx, (bounds, entity_count))| SheetPlanView {
            view_id: format!("VIEW-{:02}", idx + 1),
            label: format!("Mặt bằng #{:02}", idx + 1),
            detected_floor: None,
            detected_option: None,
            detected_scale: None,
            title_handle: None,
            title_bounds: None,
            bounds,
            entity_count,
        })
        .collect();

    let mut detected_sheet_scale: Option<f64> = None;
    for tc in &titles {
        if detected_sheet_scale.is_none() {
            detected_sheet_scale = tc.scale;
        }
        let mut best_idx: Option<usize> = None;
        let mut best_score = f64::INFINITY;
        let t_cx = 0.5 * (tc.bounds.min.x + tc.bounds.max.x);
        let t_cy = 0.5 * (tc.bounds.min.y + tc.bounds.max.y);

        for (v_idx, view) in detected_plans.iter().enumerate() {
            let d = bbox_distance_2d(&tc.bounds, &view.bounds);
            // Architectural convention: title sits directly below its plan (`view.min.y >= tc.max.y - 300`)
            // and horizontally within the plan's X span.
            let x_inside = t_cx >= view.bounds.min.x - 1000.0 && t_cx <= view.bounds.max.x + 1000.0;
            let below_plan = view.bounds.min.y >= t_cy - 400.0;
            let mut score = d;
            if !x_inside {
                score += 4000.0;
            }
            if !below_plan {
                score += 2200.0; // penalize matching a title to the plan BELOW it!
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
            view.detected_option = tc.option.as_ref().map(|(_, disp)| disp.clone());
            view.detected_scale = tc.scale;
            view.title_handle = Some(tc.handle.clone());
            view.title_bounds = Some(tc.bounds);
        }
    }

    // 4. Resolve target floor & option from explicit args or table title
    let inferred_floor = explicit_target_floor
        .and_then(extract_floor_token)
        .or_else(|| table_title.and_then(extract_floor_token));
    let inferred_option = explicit_target_option
        .and_then(extract_option_token)
        .or_else(|| table_title.and_then(extract_option_token));

    let matched_source_plan_id = if let Some((ref target_fk, _)) = inferred_floor {
        detected_plans
            .iter()
            .find(|v| {
                v.detected_floor
                    .as_deref()
                    .and_then(extract_floor_token)
                    .is_some_and(|(fk, _)| fk == *target_fk)
            })
            .map(|v| v.view_id.clone())
    } else if detected_plans.len() == 1 {
        Some(detected_plans[0].view_id.clone())
    } else {
        None
    };

    annot_heights.sort_by(|a, b| a.total_cmp(b));
    let median_annotation_text_height_mm = if annot_heights.is_empty() {
        None
    } else {
        Some(annot_heights[annot_heights.len() / 2])
    };

    SheetContextReport {
        sheet_bounds,
        detected_plans,
        target_floor: inferred_floor
            .map(|(_, disp)| disp)
            .or_else(|| explicit_target_floor.map(|s| s.to_string())),
        target_option: inferred_option
            .map(|(_, disp)| disp)
            .or_else(|| explicit_target_option.map(|s| s.to_string())),
        matched_source_plan_id,
        median_annotation_text_height_mm,
        detected_sheet_scale,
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
        // 1. Directly to the right of source plan (top-aligned)
        (sb.max.x + clearance, sb.max.y - table_h),
        // 2. Directly below source plan (left-aligned)
        (sb.min.x, sb.min.y - clearance - table_h),
        // 3. Directly below source plan (right-aligned)
        (sb.max.x - table_w, sb.min.y - clearance - table_h),
        // 4. Directly to the left of source plan (top-aligned)
        (sb.min.x - clearance - table_w, sb.max.y - table_h),
        // 5. Directly above source plan (left-aligned)
        (sb.min.x, sb.max.y + clearance),
    ]
}

/// Evaluate architectural plan-association, presentation quality, and dedicated-sheet recommendation
/// for a proposed placement rectangle inside `zone_bounds`.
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
    // Handle infeasible zone (`NO_SAFE_TABLE_LOCATION`) cleanly
    let Some(pb) = placed_bounds else {
        return ArchitecturalPlacementEvaluation {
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
                summary: "Không còn vùng trống đủ khoảng hở trong khu vực được phép để đặt bảng.".into(),
            },
            scorecard: SheetLayoutScorecard {
                alignment_score: 0.0,
                whitespace_score: 0.0,
                reading_order_score: 0.0,
                text_scale_score: 0.0,
                sheet_balance_score: 0.0,
                overall_score: 0.0,
                table_text_height_mm,
                paper_text_height_mm: table_text_height_mm.map(|h| (h / sheet_scale.max(1.0) * 100.0).round() / 100.0),
                sheet_annotation_median_mm: ctx.median_annotation_text_height_mm,
                text_scale_status: "unknown".into(),
                min_actual_clearance_mm: 0.0,
                table_to_sheet_area_pct: 0.0,
                notes: vec!["Vùng đặt bảng không đủ diện tích hoặc bị chắn hoàn toàn.".into()],
            },
            dedicated_sheet_recommendation: DedicatedSheetRecommendation {
                recommended: true,
                reasons: vec!["Không tồn tại vị trí an toàn đủ khoảng hở trong tờ bản vẽ hiện tại.".into()],
                suggested_action: "Đề xuất tạo tờ thống kê riêng (hoặc chọn vùng đặt rộng hơn do KTS phê duyệt).".into(),
            },
        };
    };

    let mut notes: Vec<String> = Vec::new();
    let mut ded_reasons: Vec<String> = Vec::new();

    // 1. Plan association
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
            summary: "Đặt trên tờ thống kê riêng — hoàn toàn tách bạch, không gây hiểu nhầm với mặt bằng khác.".into(),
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
            if d_other + 500.0 < d_src {
                ded_reasons.push(format!(
                    "Bảng của '{}' đang đặt gần '{}' ({:.0} mm) hơn so với mặt bằng nguồn ({:.0} mm), dễ gây hiểu nhầm khi đọc bản vẽ.",
                    src.label, other.label, d_other, d_src
                ));
                (
                    true,
                    "ambiguous_near_other_plan".to_string(),
                    format!(
                        "CẢNH BÁO LIÊN KẾT MẶT BẰNG: Bảng '{}' nằm cách '{}' chỉ {:.0} mm nhưng cách '{}' tới {:.0} mm — có nguy cơ gây hiểu nhầm giữa hai tầng.",
                        src.label, other.label, d_other, src.label, d_src
                    ),
                )
            } else {
                (
                    false,
                    "near_source_plan".to_string(),
                    format!(
                        "Bảng nằm gần mặt bằng nguồn '{}' ({:.0} mm), rõ ràng và không bị nhầm với '{}'.",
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

    // 2. Alignment score (0..100): alignment to sheet borders or source plan edges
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
    let alignment_score = if is_dedicated_sheet && edge_align_x <= 2500.0 && edge_align_y <= 2500.0 {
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
        // Preferred architectural flow: right of or directly below source plan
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

    // 7. Dedicated schedule sheet recommendation
    if !is_dedicated_sheet && overall_score < 72.0 && ded_reasons.is_empty() {
        ded_reasons.push(format!(
            "Điểm cân đối bố cục toàn tờ thấp ({overall_score:.0}/100) do vùng trống còn lại chật hẹp."
        ));
    }
    let rec_dedicated = !is_dedicated_sheet
        && (plan_association.risk_of_plan_confusion || overall_score < 70.0);
    let suggested_action = if rec_dedicated {
        "Đề xuất tách sang tờ thống kê riêng (hoặc để KTS xác nhận rõ vị trí tạm trong tờ hiện tại kèm tiêu đề ghi rõ tầng/phương án).".to_string()
    } else if is_dedicated_sheet {
        "Tờ thống kê riêng đạt bố cục rõ ràng, sẵn sàng để KTS xác nhận ghi vào DWG.".to_string()
    } else {
        "Vị trí đề xuất trong tờ đạt yêu cầu liên kết mặt bằng và cân đối trình bày; KTS xem trước và xác nhận để thực thi.".to_string()
    };

    ArchitecturalPlacementEvaluation {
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
        },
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

    fn mk_text_ent(handle: &str, text: &str, height: f64, minx: f64, miny: f64, maxx: f64, maxy: f64) -> CadEntity {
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
        assert_eq!(ctx.detected_plans[0].detected_floor.as_deref(), Some("Tầng 1"));
        assert_eq!(ctx.detected_plans[1].detected_floor.as_deref(), Some("Tầng 2"));

        // Table placed below Floor 2 MUST flag risk_of_plan_confusion & recommend dedicated sheet!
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
        assert_eq!(eval_under_f2.plan_association.status, "ambiguous_near_other_plan");
        assert!(eval_under_f2.plan_association.risk_of_plan_confusion);
        assert!(eval_under_f2.dedicated_sheet_recommendation.recommended);

        // Table placed on a dedicated schedule sheet MUST have zero confusion & high score!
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
        assert_eq!(eval_dedicated.plan_association.status, "dedicated_schedule_sheet");
        assert!(!eval_dedicated.plan_association.risk_of_plan_confusion);
        assert!(!eval_dedicated.dedicated_sheet_recommendation.recommended);
        assert!(eval_dedicated.scorecard.overall_score >= 90.0);
    }
}
