//! P0.2.2 — Dynamic Per-Project Reference Context Extractor (`ProjectContext`).
//!
//! Builds a project-specific coordinate, grid, level, layer, block, symbol, material,
//! and annotation dictionary purely from the active drawing's observed CAD entities —
//! ZERO hardcoded sample-project names, handles, layer names, or axis labels.

use crate::elements::ExtractedElements;
use crate::model::RecognitionOptions;
use geometry_core::normalize_cad_text;
use project_schema::{BoundingBox3D, CadEntity, CadUnit, EntityGeometry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GridAxisInfo {
    pub label: String,
    /// `"horizontal"` | `"vertical"` | `"oblique"` | `"bubble_only"`
    pub orientation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_handles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LevelDatumSummary {
    pub raw_text: String,
    pub elevation_mm: f64,
    pub datum_kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_handles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayerRoleEntry {
    pub inferred_role: String,
    pub entity_count: usize,
    pub linetypes: Vec<String>,
    pub has_hidden_or_dashed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlockRoleEntry {
    pub inferred_role: String,
    pub instance_count: usize,
    pub sample_layers: Vec<String>,
    pub has_attributes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AnnotationConventions {
    pub detected_encodings: BTreeMap<String, usize>,
    pub text_heights_mm: Vec<f64>,
    pub visible_linetypes: Vec<String>,
    pub hidden_linetypes: Vec<String>,
    pub cut_linetypes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CoordinateTransformInfo {
    pub frame: String,
    pub units: CadUnit,
    pub to_mm_factor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dominant_wall_angle_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_bounds_mm: Option<BoundingBox3D>,
}

/// Complete per-project context inferred dynamically from the drawing under inspection.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectContext {
    pub drawing_units: CadUnit,
    pub unit_to_mm_factor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation_deg: Option<f64>,
    pub grid_system: Vec<GridAxisInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grid_spacings_mm: Vec<f64>,
    pub level_system: Vec<LevelDatumSummary>,
    pub sheet_index: Vec<String>,
    pub layer_dictionary: BTreeMap<String, LayerRoleEntry>,
    pub block_dictionary: BTreeMap<String, BlockRoleEntry>,
    pub symbol_dictionary: BTreeMap<String, Vec<String>>,
    pub material_dictionary: BTreeMap<String, usize>,
    pub annotation_conventions: AnnotationConventions,
    pub coordinate_transforms: Vec<CoordinateTransformInfo>,
    pub unresolved_conventions: Vec<String>,
}

fn infer_layer_role(layer: &str, geom_counts: &BTreeMap<&'static str, usize>, has_dashed: bool) -> String {
    let u = layer.to_uppercase();
    if u.contains("DIM") || u.contains("KICH") || geom_counts.get("dimension").copied().unwrap_or(0) > 0 {
        return "dimension".into();
    }
    if u.contains("TEXT") || u.contains("GHICHU") || u.contains("GHI CHU") || u.contains("ANNO") {
        return "annotation_text".into();
    }
    if u.contains("TRUC") || u.contains("GRID") || u.contains("AXIS") {
        return "grid_axis".into();
    }
    if u.contains("TUONG") || u.contains("WALL") || u.contains("NETCAT") || u.contains("NET CAT") {
        return "cut_wall".into();
    }
    if u.contains("COT") || u.contains("COL") {
        return "structural_column".into();
    }
    if u.contains("CUA") || u.contains("DOOR") || u.contains("WIN") || u.contains("KINH") {
        return "opening_or_glazing".into();
    }
    if u.contains("THANG") || u.contains("STAIR") {
        return "staircase".into();
    }
    if u.contains("HATCH") || geom_counts.get("hatch").copied().unwrap_or(0) > 0 {
        return "hatch_or_material".into();
    }
    if u.contains("DUT") || u.contains("HID") || u.contains("DASH") || has_dashed {
        return "hidden_or_overhead_projection".into();
    }
    if u.contains("NOITHAT") || u.contains("FURN") || u.contains("VATDUNG") || u.contains("TBVS") {
        return "furniture_or_fixture".into();
    }
    if u.contains("KHUNG") || u.contains("TITLE") || u.contains("BORDER") {
        return "titleblock_or_frame".into();
    }
    if u.contains("NETTHAY") || u.contains("NET THAY") || u.contains("NTHAY") || u.contains("THAY") {
        return "visible_projection".into();
    }
    "general_geometry".into()
}

fn is_grid_bubble_token(tok: &str) -> bool {
    let t = tok.trim();
    if t.is_empty() || t.len() > 4 {
        return false;
    }
    let single_alpha = t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic());
    let num_or_sub = t.chars().next().is_some_and(|c| c.is_ascii_digit())
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '\'');
    single_alpha || num_or_sub
}

fn is_hidden_lt(lt: &str) -> bool {
    let u = lt.to_uppercase();
    u.contains("HID") || u.contains("DASH") || u.contains("ACAD_ISO02") || u.contains("ACAD_ISO03") || u.contains("DUT")
}

fn is_center_lt(lt: &str) -> bool {
    let u = lt.to_uppercase();
    u.contains("CENTER") || u.contains("CENTRE") || u.contains("ACAD_ISO04") || u.contains("ACAD_ISO08") || u.contains("PHANTOM")
}

/// Extract `ProjectContext` dynamically from top-level + expanded entities and extracted recognition artifacts.
pub fn build_project_context(
    top_entities: &[CadEntity],
    extracted: &ExtractedElements,
    opts: &RecognitionOptions,
) -> ProjectContext {
    let to_mm = opts.units.to_mm_factor();
    let mut layer_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut layer_geoms: BTreeMap<String, BTreeMap<&'static str, usize>> = BTreeMap::new();
    let mut layer_lts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut layer_hidden: BTreeMap<String, bool> = BTreeMap::new();

    let mut block_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut block_layers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut block_has_attrs: BTreeMap<String, bool> = BTreeMap::new();

    let mut enc_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut text_heights: Vec<f64> = Vec::new();
    let mut vis_lts: BTreeSet<String> = BTreeSet::new();
    let mut hid_lts: BTreeSet<String> = BTreeSet::new();
    let mut cut_lts: BTreeSet<String> = BTreeSet::new();
    let mut mat_dict: BTreeMap<String, usize> = BTreeMap::new();
    let mut scale_hint: Option<String> = None;
    let mut sheet_index: BTreeSet<String> = BTreeSet::new();

    // Candidate grid bubbles: short text tokens inside/near small circles or on grid layers
    let mut circle_centers: Vec<(f64, f64, f64)> = Vec::new();
    for e in top_entities {
        if let EntityGeometry::Circle { center, radius, .. } = &e.geometry {
            let r_mm = radius * to_mm;
            if (100.0..=900.0).contains(&r_mm) {
                circle_centers.push((center.x * to_mm, center.y * to_mm, r_mm));
            }
        }
    }

    let mut grid_map: BTreeMap<String, GridAxisInfo> = BTreeMap::new();
    let mut all_min_x = f64::INFINITY;
    let mut all_min_y = f64::INFINITY;
    let mut all_max_x = f64::NEG_INFINITY;
    let mut all_max_y = f64::NEG_INFINITY;

    for e in top_entities {
        if let Some(bb) = e.bounds {
            all_min_x = all_min_x.min(bb.min.x * to_mm);
            all_min_y = all_min_y.min(bb.min.y * to_mm);
            all_max_x = all_max_x.max(bb.max.x * to_mm);
            all_max_y = all_max_y.max(bb.max.y * to_mm);
        }

        *layer_counts.entry(e.layer.clone()).or_insert(0) += 1;
        let gkind: &'static str = match &e.geometry {
            EntityGeometry::Line { .. } => "line",
            EntityGeometry::Polyline { .. } => "polyline",
            EntityGeometry::Circle { .. } => "circle",
            EntityGeometry::Arc { .. } => "arc",
            EntityGeometry::Dimension { .. } => "dimension",
            EntityGeometry::Hatch { .. } => "hatch",
            EntityGeometry::Text { .. } => "text",
            EntityGeometry::BlockReference { .. } => "block",
            _ => "other",
        };
        *layer_geoms.entry(e.layer.clone()).or_default().entry(gkind).or_insert(0) += 1;

        if let Some(lt) = &e.linetype {
            let lt_clean = lt.trim().to_string();
            if !lt_clean.is_empty() {
                layer_lts.entry(e.layer.clone()).or_default().insert(lt_clean.clone());
                if is_hidden_lt(&lt_clean) {
                    hid_lts.insert(lt_clean);
                    layer_hidden.insert(e.layer.clone(), true);
                } else if is_center_lt(&lt_clean) {
                    cut_lts.insert(lt_clean);
                } else {
                    vis_lts.insert(lt_clean);
                }
            }
        }

        match &e.geometry {
            EntityGeometry::Hatch { pattern_name, .. } => {
                if !pattern_name.trim().is_empty() {
                    *mat_dict.entry(pattern_name.trim().to_uppercase()).or_insert(0) += 1;
                }
            }
            EntityGeometry::BlockReference {
                block_name: name, attributes, ..
            } => {
                if !name.starts_with('*') {
                    *block_counts.entry(name.clone()).or_insert(0) += 1;
                    block_layers.entry(name.clone()).or_default().insert(e.layer.clone());
                    if !attributes.is_empty() {
                        block_has_attrs.insert(name.clone(), true);
                    }
                }
                for (k, v) in attributes {
                    let norm = normalize_cad_text(v);
                    *enc_counts.entry(norm.detected_encoding).or_insert(0) += 1;
                    let ku = k.to_uppercase();
                    if scale_hint.is_none() && (ku.contains("SCALE") || ku.contains("TYLE") || ku.contains("TL")) {
                        if !norm.plain_text.trim().is_empty() {
                            scale_hint = Some(norm.plain_text.trim().to_string());
                        }
                    }
                    if ku.contains("SHEET") || ku.contains("SH") || ku.contains("SO_HIEU") || ku.contains("KY_HIEU") {
                        if !norm.plain_text.trim().is_empty() {
                            sheet_index.insert(norm.plain_text.trim().to_string());
                        }
                    }
                }
            }
            EntityGeometry::Text {
                content,
                position,
                height,
                ..
            } => {
                let norm = normalize_cad_text(content);
                *enc_counts.entry(norm.detected_encoding).or_insert(0) += 1;
                let h_mm = (height * to_mm).round();
                if (20.0..=2000.0).contains(&h_mm) {
                    text_heights.push(h_mm);
                }
                let txt = norm.plain_text.trim();
                let up = txt.to_uppercase();
                if scale_hint.is_none() {
                    for pat in ["TL 1/", "TL: 1/", "TL 1:", "1/50", "1/75", "1/100", "1:50", "1:75", "1:100"] {
                        if up.contains(pat) && txt.len() <= 30 {
                            scale_hint = Some(txt.to_string());
                            break;
                        }
                    }
                }
                if is_grid_bubble_token(txt) {
                    let px = position.x * to_mm;
                    let py = position.y * to_mm;
                    let ly_u = e.layer.to_uppercase();
                    let on_grid_layer = ly_u.contains("TRUC") || ly_u.contains("GRID") || ly_u.contains("AXIS");
                    let inside_circle = circle_centers
                        .iter()
                        .any(|&(cx, cy, r)| (px - cx).hypot(py - cy) <= r * 1.15);
                    if on_grid_layer || inside_circle {
                        let entry = grid_map.entry(txt.to_uppercase()).or_insert_with(|| GridAxisInfo {
                            label: txt.to_uppercase(),
                            orientation: "bubble_only".into(),
                            coordinate_mm: None,
                            source_handles: Vec::new(),
                        });
                        if !entry.source_handles.contains(&e.handle) {
                            entry.source_handles.push(e.handle.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Dominant wall orientation (in [0, 90) deg) for rotation-invariant generalization
    let mut angle_bins: BTreeMap<i32, f64> = BTreeMap::new();
    for &(a, b) in &extracted.wall_segments {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len >= 300.0 {
            let deg = dy.atan2(dx).to_degrees().rem_euclid(90.0);
            let bin = (deg.round() as i32).rem_euclid(90);
            *angle_bins.entry(bin).or_insert(0.0) += len;
        }
    }
    let dominant_angle = angle_bins
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(bin, _)| bin as f64);

    let layer_dictionary: BTreeMap<String, LayerRoleEntry> = layer_counts
        .into_iter()
        .map(|(ly, cnt)| {
            let geoms = layer_geoms.get(&ly).cloned().unwrap_or_default();
            let has_hid = layer_hidden.get(&ly).copied().unwrap_or(false);
            let role = infer_layer_role(&ly, &geoms, has_hid);
            let lts = layer_lts
                .get(&ly)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            (
                ly,
                LayerRoleEntry {
                    inferred_role: role,
                    entity_count: cnt,
                    linetypes: lts,
                    has_hidden_or_dashed: has_hid,
                },
            )
        })
        .collect();

    // Map blocks to observed opening/fixture/column roles dynamically
    let mut block_role_hits: BTreeMap<String, String> = BTreeMap::new();
    for op in &extracted.openings {
        if let Some(bn) = &op.block_name {
            block_role_hits.insert(bn.clone(), format!("opening:{}", op.opening_role));
        }
    }
    for fx in &extracted.fixtures {
        if let Some(bn) = &fx.provenance.block_name {
            block_role_hits.insert(bn.clone(), format!("fixture:{:?}", fx.category));
        }
    }
    for col in &extracted.columns {
        if let Some(bn) = &col.provenance.block_name {
            block_role_hits.insert(bn.clone(), "structural_column".into());
        }
    }

    let block_dictionary: BTreeMap<String, BlockRoleEntry> = block_counts
        .into_iter()
        .map(|(bn, cnt)| {
            let role = block_role_hits
                .get(&bn)
                .cloned()
                .unwrap_or_else(|| "unclassified_block".into());
            let layers = block_layers
                .get(&bn)
                .map(|s| s.iter().take(6).cloned().collect())
                .unwrap_or_default();
            let has_a = block_has_attrs.get(&bn).copied().unwrap_or(false);
            (
                bn,
                BlockRoleEntry {
                    inferred_role: role,
                    instance_count: cnt,
                    sample_layers: layers,
                    has_attributes: has_a,
                },
            )
        })
        .collect();

    let mut symbol_dictionary: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut door_marks: BTreeSet<String> = BTreeSet::new();
    for op in &extracted.openings {
        if let Some(m) = &op.project_mark {
            door_marks.insert(m.clone());
        }
    }
    if !door_marks.is_empty() {
        symbol_dictionary.insert("opening_marks".into(), door_marks.into_iter().collect());
    }

    let level_system: Vec<LevelDatumSummary> = extracted
        .room_labels
        .iter()
        .filter_map(|t| {
            let s = t.text.trim();
            if s.starts_with('+') || s.starts_with('-') || s.starts_with('±') {
                let cleaned = s.replace("±", "").replace("+", "");
                if let Ok(val) = cleaned.trim().parse::<f64>() {
                    if (-20.0..=150.0).contains(&val) {
                        return Some(LevelDatumSummary {
                            raw_text: s.to_string(),
                            elevation_mm: (val * 1000.0).round(),
                            datum_kind: "unspecified_plan_datum".into(),
                            source_handles: vec![t.handle.clone()],
                        });
                    }
                }
            }
            None
        })
        .collect();

    text_heights.sort_by(|a, b| a.total_cmp(b));
    text_heights.dedup();
    text_heights.truncate(12);

    let scope_bounds_mm = opts.scope_window.map(|w| BoundingBox3D {
        min: project_schema::Point3D::new(w.min.x * to_mm, w.min.y * to_mm, w.min.z * to_mm),
        max: project_schema::Point3D::new(w.max.x * to_mm, w.max.y * to_mm, w.max.z * to_mm),
    }).or_else(|| {
        if all_min_x.is_finite() && all_max_x.is_finite() {
            Some(BoundingBox3D {
                min: project_schema::Point3D::xy(all_min_x, all_min_y),
                max: project_schema::Point3D::xy(all_max_x, all_max_y),
            })
        } else {
            None
        }
    });

    let mut unresolved = Vec::new();
    if opts.units == CadUnit::Unitless {
        unresolved.push("drawing_units_unitless_requires_confirmation".into());
    }
    if grid_map.is_empty() {
        unresolved.push("grid_system_not_detected_in_scope".into());
    }
    if level_system.is_empty() {
        unresolved.push("elevation_datums_absent_in_scope".into());
    }
    if scale_hint.is_none() {
        unresolved.push("drawing_scale_not_declared_in_scope".into());
    }
    unresolved.push("front_vs_rear_orientation_requires_street_or_facade_evidence".into());

    ProjectContext {
        drawing_units: opts.units,
        unit_to_mm_factor: to_mm,
        scale_hint,
        orientation_deg: dominant_angle,
        grid_system: grid_map.into_values().collect(),
        grid_spacings_mm: Vec::new(),
        level_system,
        sheet_index: sheet_index.into_iter().collect(),
        layer_dictionary,
        block_dictionary,
        symbol_dictionary,
        material_dictionary: mat_dict,
        annotation_conventions: AnnotationConventions {
            detected_encodings: enc_counts,
            text_heights_mm: text_heights,
            visible_linetypes: vis_lts.into_iter().collect(),
            hidden_linetypes: hid_lts.into_iter().collect(),
            cut_linetypes: cut_lts.into_iter().collect(),
        },
        coordinate_transforms: vec![CoordinateTransformInfo {
            frame: "WCS".into(),
            units: opts.units,
            to_mm_factor: to_mm,
            dominant_wall_angle_deg: dominant_angle,
            scope_bounds_mm,
        }],
        unresolved_conventions: unresolved,
    }
}
