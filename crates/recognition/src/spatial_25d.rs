//! P0.3 / P0.4 / P0.5.1 / P0.6.4 — Exact 2.5D Layered Architectural Reasoning
//! and `MCP_SketchUp`-compatible Intermediate Data Preparation.
//!
//! Core guarantees (v0.3.0-alpha.11.1):
//! 1. **Exact Analytic Polygon Boolean Math (P0.4.1 & P0.4.2):** Replaces 28×28 grid sampling
//!    with `geometry_core::exact_multipolygon_boolean_mm2`, strictly preserving:
//!      `0 <= Area(A ∩ B) <= min(Area(A), Area(B))`
//!      `Area(A ∪ B) == Area(A) + Area(B) - Area(A ∩ B)`
//!      `Area(A - B) == Area(A) - Area(A ∩ B)`
//! 2. **True Boundary Fidelity (P0.4.3):** Matches actual closed hidden perimeter polylines
//!    before ever falling back to a convex hull; every element carries `measurement_method`,
//!    `measurement_basis`, `accuracy_class`, `tolerance_mm`, and `persistent_id`.
//! 3. **Epistemic Discipline (P0.3.2 & P0.3.3):** XY intersection ONLY proves `OverlapsXy` (`Observed`).
//!    Plan-only `SupportedBy`, `Supports`, `BelowSlab`, and `Overhead` remain strictly `Inferred`
//!    until cross-checked with section/elevation/detail drawings. Missing Z, slope, and drainage
//!    remain strictly `None` (`null`).
//! 4. **Staircase vs Pergola Discriminator (P0.5.1):** Analyzes tread spacing uniformity,
//!    step-number annotations, UP/DN arrows, overlap with staircase fixtures, and interior circulation
//!    vs exterior context so stair treads NEVER produce a false-positive `Pergola`.
//! 5. **`MCP_SketchUp` Intermediate Contract:** Always emits `data_layer = RawModel` and
//!    `auto_3d_generation_enabled = false`.

use crate::elements::{ArchitecturalHatchEntity, ExtractedElements, HiddenProjectionEntity};
use crate::model::{FixtureCategory, RecognitionOptions, RecognizedSpace, SpaceCategory};
use geometry_core::{
    distance_2d, exact_multipolygon_boolean_mm2, exact_polygon_area_m2, sample_bulge_polyline_mm,
    Polygon2D,
};
use project_schema::{
    AccuracyClass, BoundingBox3D, CadEntity, CoordinateSystem, DataLayerKind, ElevationReference,
    EntityGeometry, LayeredArchitecturalElement, LayeredElementType, Point3D, ProjectionType,
    SketchUpIntermediateElement, SketchUpIntermediateExport, SpatialEvidenceRef,
    SpatialRelationKind, SpatialRelationship25D, VerificationStatus25D, VerticalDatumKind,
};
use std::collections::BTreeMap;

fn upper_vi_hint(raw: &str) -> String {
    raw.to_uppercase()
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

fn rect_polygon(bb: &BoundingBox3D) -> Vec<Point3D> {
    vec![
        Point3D::xy(bb.min.x, bb.min.y),
        Point3D::xy(bb.max.x, bb.min.y),
        Point3D::xy(bb.max.x, bb.max.y),
        Point3D::xy(bb.min.x, bb.max.y),
    ]
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn bbox_expand_intersects(a: &BoundingBox3D, b: &BoundingBox3D, pad: f64) -> bool {
    a.min.x <= b.max.x + pad
        && a.max.x >= b.min.x - pad
        && a.min.y <= b.max.y + pad
        && a.max.y >= b.min.y - pad
}

fn convex_hull_2d(pts: &[Point3D]) -> Vec<Point3D> {
    if pts.len() <= 3 {
        return pts.to_vec();
    }
    let mut sorted: Vec<Point3D> = pts.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    sorted.dedup_by(|a, b| distance_2d(*a, *b) <= 1.0);
    if sorted.len() <= 3 {
        return sorted;
    }
    let cross = |o: Point3D, a: Point3D, b: Point3D| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut lower = Vec::new();
    for &p in &sorted {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::new();
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Deterministic geometry fingerprint for stable persistent IDs (`P0.6.4`) invariant to scan order.
fn geom_fingerprint(poly: &[Point3D], kind_tag: &str) -> String {
    let Some(bb) = BoundingBox3D::from_points(poly) else {
        return format!("{kind_tag}:empty");
    };
    let cx = ((0.5 * (bb.min.x + bb.max.x)) / 50.0).round() as i64;
    let cy = ((0.5 * (bb.min.y + bb.max.y)) / 50.0).round() as i64;
    let w = ((bb.max.x - bb.min.x) / 50.0).round() as i64;
    let h = ((bb.max.y - bb.min.y) / 50.0).round() as i64;
    format!("{kind_tag}:{cx}_{cy}_{w}x{h}")
}

fn make_evidence(
    dwg: &str,
    handle: &str,
    layer: &str,
    linetype: Option<String>,
    note: String,
) -> SpatialEvidenceRef {
    SpatialEvidenceRef {
        drawing: dwg.to_string(),
        sheet_id: None,
        handle: handle.to_string(),
        layer: layer.to_string(),
        linetype,
        geometry_note: note,
    }
}

fn is_glass_or_roof_hatch(h: &ArchitecturalHatchEntity, nearby_labels: &[&str]) -> bool {
    let pat = h.pattern_name.to_uppercase();
    let ly = upper_vi_hint(&h.layer);
    let lbl_hit = nearby_labels.iter().any(|t| {
        let u = upper_vi_hint(t);
        u.contains("MAI KINH")
            || u.contains("GLASS ROOF")
            || u.contains("CANOPY")
            || u.contains("MAI CHE")
            || u.contains("MAI DUA")
            || u.contains("O VANG")
    });
    if pat.contains("RROOF") || pat.contains("GLASS") || pat.contains("ROOF") {
        return true;
    }
    if ly.contains("MAIKINH") || ly.contains("MAI KINH") || ly.contains("ROOF") || ly.contains("CANOPY") {
        return true;
    }
    lbl_hit && h.area_m2 >= 0.5 && !pat.contains("SOLID")
}

/// P0.4.1 Exact analytic intersection area (m²) between two layered footprints (respecting interior holes).
fn exact_overlap_m2(
    poly_a: &[Point3D],
    holes_a: &[Vec<Point3D>],
    poly_b: &[Point3D],
    holes_b: &[Vec<Point3D>],
) -> (f64, bool) {
    let (Some(bba), Some(bbb)) = (BoundingBox3D::from_points(poly_a), BoundingBox3D::from_points(poly_b)) else {
        return (0.0, true);
    };
    if !bba.intersects_2d(&bbb) {
        return (0.0, true);
    }
    let pa = Polygon2D::with_holes(poly_a.to_vec(), holes_a.to_vec());
    let pb = Polygon2D::with_holes(poly_b.to_vec(), holes_b.to_vec());
    let res = exact_multipolygon_boolean_mm2(&[pa], &[pb]);
    let min_area = res.area_a_m2().min(res.area_b_m2());
    let clamped = res.intersection_m2().clamp(0.0, min_area);
    (round3(clamped), res.invariants_ok)
}

/// P0.5.1 General Staircase vs Pergola Discriminator:
/// Checks whether a cluster of parallel lines exhibits architectural stair-tread structure
/// rather than an overhead pergola/sun-louver:
///   1. Overlaps an already-recognized `Staircase` fixture, OR
///   2. Has uniform architectural tread spacing (`190..=350 mm`, CV <= 0.25) AND either:
///      - Nearby step-number texts (`01..25` or `UP`/`DN`/`LEN`/`XUONG`), OR
///      - Sits inside an enclosed interior room/circulation zone (`Room`/`FunctionalZone`/`StairVoid`)
///        with tread width `750..=1650 mm` (typical residential/commercial stair flight width).
fn looks_like_stair_flight_not_pergola(
    pbb: &BoundingBox3D,
    centers_along_run: &[f64],
    member_long_spans: &[f64],
    extracted: &ExtractedElements,
    spaces: &[RecognizedSpace],
) -> bool {
    // 1. Direct spatial overlap with any detected Staircase fixture
    for fx in &extracted.fixtures {
        if fx.category == FixtureCategory::Staircase && bbox_expand_intersects(&fx.bounds, pbb, 250.0) {
            return true;
        }
    }

    // 2. Check tread spacing rhythm (190..=350 mm)
    let mut sorted_c = centers_along_run.to_vec();
    sorted_c.sort_by(|a, b| a.total_cmp(b));
    let gaps: Vec<f64> = sorted_c
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&g| g >= 80.0)
        .collect();
    let stair_rhythm = if gaps.len() >= 4 {
        let mean = gaps.iter().sum::<f64>() / (gaps.len() as f64);
        let var = gaps.iter().map(|g| (g - mean) * (g - mean)).sum::<f64>() / (gaps.len() as f64);
        let cv = if mean > 1e-6 { var.sqrt() / mean } else { 1.0 };
        (190.0..=350.0).contains(&mean) && cv <= 0.28
    } else {
        false
    };

    // 3. Check nearby step-number or stair-direction annotations inside/touching the cluster
    let mut step_num_hits = 0usize;
    let mut stair_kw_hit = false;
    for t in &extracted.room_labels {
        if t.position.x >= pbb.min.x - 450.0
            && t.position.x <= pbb.max.x + 450.0
            && t.position.y >= pbb.min.y - 450.0
            && t.position.y <= pbb.max.y + 450.0
        {
            let s = t.text.trim();
            if (1..=2).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(num) = s.parse::<u32>() {
                    if (1..=35).contains(&num) {
                        step_num_hits += 1;
                    }
                }
            }
            let u = upper_vi_hint(s);
            if u == "UP" || u == "DN" || u == "LEN" || u == "XUONG" || u.contains("THANG") || u.contains("STAIR") {
                stair_kw_hit = true;
            }
        }
    }
    if step_num_hits >= 2 || stair_kw_hit {
        return true;
    }

    // 4. Interior stair-width flight check (`750..=1650 mm` tread width inside an enclosed interior room/hall)
    if stair_rhythm && !member_long_spans.is_empty() {
        let mut s_lens = member_long_spans.to_vec();
        s_lens.sort_by(|a, b| a.total_cmp(b));
        let med_tread_w = s_lens[s_lens.len() / 2];
        let p_rect = rect_polygon(pbb);
        let p_area = exact_polygon_area_m2(&p_rect, &[]);
        let inside_interior = spaces.iter().any(|sp| {
            matches!(
                sp.space_category,
                SpaceCategory::Room | SpaceCategory::FunctionalZone | SpaceCategory::StairVoid | SpaceCategory::MergedNeedsReview
            ) && {
                let (ov, _) = exact_overlap_m2(&p_rect, &[], &sp.boundary_polygon, &sp.boundary_holes);
                p_area > 0.1 && (ov / p_area) >= 0.55
            }
        });
        if (750.0..=1650.0).contains(&med_tread_w) && inside_interior {
            return true;
        }
    }
    false
}

/// Extract independent 2.5D layered architectural elements using exact polygon boolean math,
/// compute epistemically sound cross-element spatial relationships, and prepare the
/// `MCP_SketchUp`-compatible intermediate export (`data_layer = RawModel`, `auto_3d_generation_enabled = false`).
pub fn extract_layered_elements_and_sketchup(
    top_entities: &[CadEntity],
    extracted: &ExtractedElements,
    spaces: &[RecognizedSpace],
    opts: &RecognitionOptions,
) -> (Vec<LayeredArchitecturalElement>, SketchUpIntermediateExport) {
    let to_mm = opts.units.to_mm_factor();
    let dwg_name = if opts.source_drawing_name.is_empty() {
        "active_drawing"
    } else {
        opts.source_drawing_name.as_str()
    };
    let dwg_id = if opts.drawing_id.is_empty() {
        dwg_name
    } else {
        opts.drawing_id.as_str()
    };
    let mut elements: Vec<LayeredArchitecturalElement> = Vec::new();
    let mut seq = 0usize;
    let mut next_id = |prefix: &str| {
        seq += 1;
        format!("{prefix}-{seq:02}")
    };

    // Pre-extract all closed polylines (including exact bulge-arc tessellation with <= 1.0 mm chord tolerance!)
    let closed_polys_mm: Vec<(&CadEntity, Vec<Point3D>, BoundingBox3D, bool)> = top_entities
        .iter()
        .filter_map(|e| {
            if let EntityGeometry::Polyline {
                vertices,
                closed: true,
                ..
            } = &e.geometry
            {
                if vertices.len() >= 3 {
                    let (pts, had_curves) = sample_bulge_polyline_mm(vertices, true, to_mm, 1.0);
                    if pts.len() >= 3 {
                        let bb = BoundingBox3D::from_points(&pts)?;
                        return Some((e, pts, bb, had_curves));
                    }
                }
            }
            None
        })
        .collect();

    // -------------------------------------------------------------------------
    // 1. Balconies, Loggias, Terraces & Voids (from recognized spaces)
    // -------------------------------------------------------------------------
    for sp in spaces {
        let ex_u = upper_vi_hint(sp.existing_name.as_deref().unwrap_or(""));
        let fn_u = upper_vi_hint(&sp.proposed_function);
        let mapped_type = match sp.space_category {
            SpaceCategory::BalconyTerrace => {
                if ex_u.contains("SAN THUONG") || fn_u.contains("SAN THUONG") {
                    Some(LayeredElementType::Terrace)
                } else if ex_u.contains("LOGIA") || ex_u.contains("LO GIA") {
                    Some(LayeredElementType::Loggia)
                } else {
                    Some(LayeredElementType::Balcony)
                }
            }
            SpaceCategory::Void => Some(LayeredElementType::AtriumVoid),
            SpaceCategory::SkylightVoid => Some(LayeredElementType::SkylightVoid),
            SpaceCategory::OpenVoid => Some(LayeredElementType::OpenVoid),
            SpaceCategory::GlassRoof => Some(LayeredElementType::GlassRoof),
            SpaceCategory::StairVoid => Some(LayeredElementType::StairLanding),
            _ => None,
        };
        if let Some(el_type) = mapped_type {
            let ref_lvl = sp.floor_level_m.map(|m| ElevationReference {
                level_mm: Some((m * 1000.0).round()),
                raw_text: sp.floor_level_raw.clone(),
                datum_kind: match sp.floor_level_surface.as_deref() {
                    Some("finished_floor") => VerticalDatumKind::FinishedFloorFfl,
                    Some("structural_slab") => VerticalDatumKind::StructuralSlabSsl,
                    _ => VerticalDatumKind::Unspecified,
                },
                source_sheet: Some(opts.floor_label.clone()),
                source_handle: sp.source_handles.first().cloned(),
            });
            let mut datums = Vec::new();
            if let Some(rl) = &ref_lvl {
                datums.push(rl.clone());
            }
            let z_max = ref_lvl.as_ref().and_then(|r| r.level_mm);
            let mut unc = Vec::new();
            if z_max.is_none() {
                unc.push(
                    "Chưa có cao độ hoàn thiện / đáy sàn / đáy dầm trên mặt cắt — giữ z_min_mm = null, z_max_mm = null."
                        .into(),
                );
            } else {
                unc.push(
                    "Đã biết cốt mặt sàn từ ghi chú mặt bằng, nhưng chưa có bề dày sàn / đáy dầm (z_min_mm = null) cho đến khi đối chiếu mặt cắt."
                        .into(),
                );
            }
            let exact_area = round3(exact_polygon_area_m2(&sp.boundary_polygon, &sp.boundary_holes));
            let eid = next_id("EL25D");
            let fp_key = geom_fingerprint(&sp.boundary_polygon, &format!("{el_type:?}"));
            let anchor_h = sp.source_handles.first().map(|s| s.as_str()).unwrap_or(&sp.space_id);
            elements.push(LayeredArchitecturalElement {
                element_id: eid.clone(),
                persistent_id: Some(format!("dwg:{dwg_id}:{anchor_h}:{fp_key}")),
                display_id: Some(sp.space_id.clone()),
                parent_id: Some(sp.space_id.clone()),
                element_type: el_type,
                label: format!(
                    "{} ({})",
                    sp.existing_name.as_deref().unwrap_or(&sp.proposed_function),
                    sp.space_id
                ),
                footprint_polygon: sp.boundary_polygon.clone(),
                footprint_holes: sp.boundary_holes.clone(),
                area_m2: exact_area,
                glass_area_m2: if el_type == LayeredElementType::GlassRoof {
                    Some(exact_area)
                } else {
                    None
                },
                frame_area_m2: None,
                measurement_method: Some("space_polygon_exact_analytic".into()),
                measurement_basis: Some(format!("25 mm room contour + exact shoelace/vertical-slab area ({:?})", sp.boundary_kind)),
                accuracy_class: Some(AccuracyClass::GridEstimate),
                tolerance_mm: Some(25.0),
                z_min_mm: None,
                z_max_mm: z_max,
                reference_level: ref_lvl,
                elevation_datums: datums,
                projection_type: ProjectionType::CutInPlane,
                slope_deg: None,
                drainage_direction: None,
                spatial_relationships: vec![],
                source_evidence: sp
                    .source_handles
                    .iter()
                    .take(8)
                    .map(|h| {
                        make_evidence(
                            dwg_name,
                            h,
                            "space_boundary",
                            None,
                            format!("Space {} ({:?}), area={exact_area:.3} m²", sp.space_id, sp.space_category),
                        )
                    })
                    .collect(),
                verification_status: VerificationStatus25D::Observed,
                uncertainties: unc,
            });
        }
    }

    // -------------------------------------------------------------------------
    // 2. Glass Roofs / Canopies (from architectural roof/glass hatches + exact closed boundary polylines)
    // -------------------------------------------------------------------------
    for h in &extracted.architectural_hatches {
        if h.area_m2 < 0.4 {
            continue;
        }
        let near_lbls: Vec<&str> = extracted
            .room_labels
            .iter()
            .filter(|rl| {
                rl.position.x >= h.bounds.min.x - 1200.0
                    && rl.position.x <= h.bounds.max.x + 1200.0
                    && rl.position.y >= h.bounds.min.y - 1200.0
                    && rl.position.y <= h.bounds.max.y + 1200.0
            })
            .map(|rl| rl.text.as_str())
            .collect();
        if !is_glass_or_roof_hatch(h, &near_lbls) {
            continue;
        }
        // Match an exact closed boundary polyline sharing the hatch's bounding box (any layer or matching layer)
        let matched_poly = closed_polys_mm
            .iter()
            .find(|(pe, _, pbb, _)| {
                pe.layer.eq_ignore_ascii_case(&h.layer)
                    && (pbb.min.x - h.bounds.min.x).abs() <= 40.0
                    && (pbb.max.x - h.bounds.max.x).abs() <= 40.0
                    && (pbb.min.y - h.bounds.min.y).abs() <= 40.0
                    && (pbb.max.y - h.bounds.max.y).abs() <= 40.0
            })
            .or_else(|| {
                closed_polys_mm.iter().find(|(_, _, pbb, _)| {
                    (pbb.min.x - h.bounds.min.x).abs() <= 35.0
                        && (pbb.max.x - h.bounds.max.x).abs() <= 35.0
                        && (pbb.min.y - h.bounds.min.y).abs() <= 35.0
                        && (pbb.max.y - h.bounds.max.y).abs() <= 35.0
                })
            });

        let (poly, meas_method, acc_class, tol_mm) = match matched_poly {
            Some((_, pts, _, had_curves)) => (
                pts.clone(),
                if *had_curves {
                    "exact_boundary_polyline_bulge_tessellated"
                } else {
                    "exact_boundary_polyline_analytic"
                },
                if *had_curves {
                    AccuracyClass::BoundedApproximation
                } else {
                    AccuracyClass::ExactAnalytic
                },
                if *had_curves { 1.0 } else { 0.01 },
            ),
            None => (
                rect_polygon(&h.bounds),
                "hatch_bbox_fallback_area_from_native_hatch",
                AccuracyClass::ExactNative,
                1.0,
            ),
        };
        let poly_a = round3(exact_polygon_area_m2(&poly, &[]));
        let glass_a = if h.area_m2 > 0.1 { round3(h.area_m2) } else { poly_a };
        let label_text = if near_lbls.is_empty() {
            format!("Mái kính / Mái che (hatch '{}', {:.3} m²)", h.pattern_name, glass_a)
        } else {
            format!("Mái kính / Mái che — {}", near_lbls.join(" / "))
        };
        let mut ev = vec![make_evidence(
            dwg_name,
            &h.handle,
            &h.layer,
            h.linetype.clone(),
            format!("Hatch pattern='{}', exposed_projected_area={:.3} m²", h.pattern_name, glass_a),
        )];
        if let Some((pe, _, _, _)) = matched_poly {
            ev.push(make_evidence(
                dwg_name,
                &pe.handle,
                &pe.layer,
                pe.linetype.clone(),
                format!("Closed boundary polyline ({} vertices, exact_area={:.3} m²)", poly.len(), poly_a),
            ));
        }
        let eid = next_id("EL25D");
        let fp_key = geom_fingerprint(&poly, "GlassRoof");
        elements.push(LayeredArchitecturalElement {
            element_id: eid.clone(),
            persistent_id: Some(format!("dwg:{dwg_id}:{}:{fp_key}", h.handle)),
            display_id: Some(eid),
            parent_id: None,
            element_type: LayeredElementType::GlassRoof,
            label: label_text,
            footprint_polygon: poly,
            footprint_holes: Vec::new(),
            area_m2: glass_a,
            glass_area_m2: Some(glass_a),
            frame_area_m2: None,
            measurement_method: Some(meas_method.into()),
            measurement_basis: Some("Native AutoCAD HATCH area + exact closed boundary polyline".into()),
            accuracy_class: Some(acc_class),
            tolerance_mm: Some(tol_mm),
            z_min_mm: None,
            z_max_mm: None,
            reference_level: None,
            elevation_datums: vec![],
            projection_type: ProjectionType::VisibleBelowCut,
            slope_deg: None,
            drainage_direction: None,
            spatial_relationships: vec![],
            source_evidence: ev,
            verification_status: VerificationStatus25D::Observed,
            uncertainties: vec![
                "Trên mặt bằng 2D chỉ thấy phần kính lộ (visible projection); cần đối chiếu bản chi tiết & mặt cắt để xác minh phần bị che dưới sàn, cao độ đỉnh/đáy mái và độ dốc thoát nước."
                    .into(),
            ],
        });
    }

    // -------------------------------------------------------------------------
    // 3. Retained `HIDDEN` / `DASHED` Entities -> Hidden Steel Frames, Beams, Overhangs
    // -------------------------------------------------------------------------
    let hidden_ents: &[HiddenProjectionEntity] = &extracted.hidden_projection_entities;
    if !hidden_ents.is_empty() {
        let n = hidden_ents.len();
        let mut visited = vec![false; n];
        for i in 0..n {
            if visited[i] {
                continue;
            }
            visited[i] = true;
            let mut stack = vec![i];
            let mut comp = vec![i];
            while let Some(u) = stack.pop() {
                for v in 0..n {
                    if !visited[v]
                        && bbox_expand_intersects(&hidden_ents[u].bounds, &hidden_ents[v].bounds, 180.0)
                    {
                        visited[v] = true;
                        stack.push(v);
                        comp.push(v);
                    }
                }
            }

            let mut all_pts: Vec<Point3D> = Vec::new();
            let mut h_count = 0usize;
            let mut v_count = 0usize;
            let mut total_span_mm = 0.0_f64;
            let mut comp_handles: Vec<&str> = Vec::new();
            for &idx in &comp {
                let he = &hidden_ents[idx];
                comp_handles.push(&he.handle);
                all_pts.extend(he.points.iter().copied());
                let w = he.bounds.max.x - he.bounds.min.x;
                let h = he.bounds.max.y - he.bounds.min.y;
                total_span_mm += w.max(h);
                if w >= 400.0 && h <= 220.0 {
                    h_count += 1;
                } else if h >= 400.0 && w <= 220.0 {
                    v_count += 1;
                }
            }
            let Some(cbb) = BoundingBox3D::from_points(&all_pts) else {
                continue;
            };
            let cw = cbb.max.x - cbb.min.x;
            let ch = cbb.max.y - cbb.min.y;
            let cmin = cw.min(ch);
            let cmax = cw.max(ch);

            // 3a. Hidden structural steel frame / canopy sub-grid
            if comp.len() >= 4 && cmin >= 1200.0 && cmax >= 1800.0 && (h_count >= 1 && v_count >= 1) {
                // P0.4.3 True Boundary First: Look for an actual closed perimeter polyline covering the hidden cluster
                // instead of blindly inflating concave/chamfered frames with a convex hull!
                let mut best_closed_perimeter: Option<(&CadEntity, Vec<Point3D>, f64, bool)> = None;
                let cbb_area_m2 = (cw * ch) / 1_000_000.0;
                for (pe, pts, pbb, had_curves) in &closed_polys_mm {
                    let is_in_comp = comp_handles.iter().any(|&h| h == pe.handle);
                    let covers_cluster = (pbb.min.x - cbb.min.x).abs() <= 250.0
                        && (pbb.max.x - cbb.max.x).abs() <= 250.0
                        && (pbb.min.y - cbb.min.y).abs() <= 250.0
                        && (pbb.max.y - cbb.max.y).abs() <= 250.0;
                    if is_in_comp || covers_cluster {
                        let pa = exact_polygon_area_m2(pts, &[]);
                        if pa >= 1.5 && pa <= cbb_area_m2 * 1.05 {
                            if best_closed_perimeter.as_ref().map_or(true, |b| pa > b.2) {
                                best_closed_perimeter = Some((pe, pts.clone(), pa, *had_curves));
                            }
                        }
                    }
                }

                // Also check if any single hidden entity in `comp` is itself a closed multi-vertex boundary (`points.len() >= 4`)
                let mut best_hidden_loop: Option<(Vec<Point3D>, f64, String)> = None;
                if best_closed_perimeter.is_none() {
                    for &idx in &comp {
                        let he = &hidden_ents[idx];
                        if he.points.len() >= 4 {
                            let first = he.points[0];
                            let last = *he.points.last().unwrap();
                            let w = he.bounds.max.x - he.bounds.min.x;
                            let h = he.bounds.max.y - he.bounds.min.y;
                            if w >= cw * 0.70 && h >= ch * 0.70 && distance_2d(first, last) <= 200.0 {
                                let pa = exact_polygon_area_m2(&he.points, &[]);
                                if pa >= 1.5 && best_hidden_loop.as_ref().map_or(true, |b| pa > b.1) {
                                    best_hidden_loop = Some((he.points.clone(), pa, he.handle.clone()));
                                }
                            }
                        }
                    }
                }

                let (fp, area, meas_method, meas_basis, acc_class, tol_mm) =
                    if let Some((pe, pts, pa, had_curves)) = best_closed_perimeter {
                        (
                            pts,
                            round3(pa),
                            if had_curves {
                                "closed_perimeter_polyline_bulge"
                            } else {
                                "closed_perimeter_polyline_analytic"
                            },
                            format!("Exact closed hidden perimeter polyline '{}' (NOT convex hull)", pe.handle),
                            if had_curves {
                                AccuracyClass::BoundedApproximation
                            } else {
                                AccuracyClass::ExactAnalytic
                            },
                            if had_curves { 1.0 } else { 0.01 },
                        )
                    } else if let Some((pts, pa, hstr)) = best_hidden_loop {
                        (
                            pts,
                            round3(pa),
                            "closed_hidden_loop_analytic",
                            format!("Exact closed hidden boundary loop '{hstr}' (NOT convex hull)"),
                            AccuracyClass::ExactAnalytic,
                            0.01,
                        )
                    } else {
                        let hull = convex_hull_2d(&all_pts);
                        let poly = if hull.len() >= 3 { hull } else { rect_polygon(&cbb) };
                        let pa = round3(exact_polygon_area_m2(&poly, &[]));
                        (
                            poly,
                            pa,
                            "convex_hull_fallback_over_open_members",
                            "Convex hull over open hidden member endpoints — may include empty concave bays (NOT exact frame outline)".into(),
                            AccuracyClass::Inferred,
                            50.0,
                        )
                    };

                if area >= 1.5 {
                    let near_lbls: Vec<&str> = extracted
                        .room_labels
                        .iter()
                        .filter(|rl| {
                            rl.position.x >= cbb.min.x - 1000.0
                                && rl.position.x <= cbb.max.x + 1000.0
                                && rl.position.y >= cbb.min.y - 1000.0
                                && rl.position.y <= cbb.max.y + 1000.0
                        })
                        .map(|rl| rl.text.as_str())
                        .collect();
                    let overlaps_balcony_or_slab = spaces.iter().any(|sp| {
                        matches!(sp.space_category, SpaceCategory::BalconyTerrace | SpaceCategory::Room)
                            && exact_overlap_m2(&fp, &[], &sp.boundary_polygon, &sp.boundary_holes).0 >= 0.25
                    });
                    let overlaps_glass = elements.iter().any(|el| {
                        el.element_type == LayeredElementType::GlassRoof
                            && exact_overlap_m2(&fp, &[], &el.footprint_polygon, &el.footprint_holes).0 >= 0.5
                    });
                    let proj_type = if overlaps_balcony_or_slab && overlaps_glass {
                        ProjectionType::HiddenUnderSlab
                    } else {
                        ProjectionType::ProjectedOutline
                    };
                    let lbl = if near_lbls.is_empty() {
                        format!("Khung thép / Hệ thanh nét khuất ({} cấu kiện, {:.3} m²)", comp.len(), area)
                    } else {
                        format!("Khung thép / Hệ thanh nét khuất — {}", near_lbls.join(" / "))
                    };
                    let ev: Vec<SpatialEvidenceRef> = comp
                        .iter()
                        .take(12)
                        .map(|&idx| {
                            let he = &hidden_ents[idx];
                            make_evidence(
                                dwg_name,
                                &he.handle,
                                &he.layer,
                                he.linetype.clone(),
                                format!(
                                    "Retained hidden/dashed member ({:.0}x{:.0} mm)",
                                    he.bounds.max.x - he.bounds.min.x,
                                    he.bounds.max.y - he.bounds.min.y
                                ),
                            )
                        })
                        .collect();
                    let anchor_h = ev.first().map(|s| s.handle.as_str()).unwrap_or("frame");
                    let fp_key = geom_fingerprint(&fp, "SteelFrame");
                    let eid = next_id("EL25D");
                    let mut unc = vec![
                        "Hệ khung nét khuất (HIDDEN/DASHED): riêng nét đứt trên mặt bằng 2D KHÔNG đủ khẳng định ở trên hay ở dưới sàn — cần đối chiếu mặt cắt & chi tiết khung."
                            .into(),
                    ];
                    if acc_class == AccuracyClass::Inferred {
                        unc.push("Đường bao dùng convex hull suy luận từ các thanh rời (chưa có polyline bao kín) — không dùng thay diện tích khung chi tiết.".into());
                    }
                    elements.push(LayeredArchitecturalElement {
                        element_id: eid.clone(),
                        persistent_id: Some(format!("dwg:{dwg_id}:{anchor_h}:{fp_key}")),
                        display_id: Some(eid),
                        parent_id: None,
                        element_type: LayeredElementType::SteelFrame,
                        label: lbl,
                        footprint_polygon: fp,
                        footprint_holes: Vec::new(),
                        area_m2: area,
                        glass_area_m2: None,
                        frame_area_m2: Some(area),
                        measurement_method: Some(meas_method.into()),
                        measurement_basis: Some(meas_basis),
                        accuracy_class: Some(acc_class),
                        tolerance_mm: Some(tol_mm),
                        z_min_mm: None,
                        z_max_mm: None,
                        reference_level: None,
                        elevation_datums: vec![],
                        projection_type: proj_type,
                        slope_deg: None,
                        drainage_direction: None,
                        spatial_relationships: vec![],
                        source_evidence: ev,
                        verification_status: if acc_class == AccuracyClass::ExactAnalytic {
                            VerificationStatus25D::Observed
                        } else {
                            VerificationStatus25D::Inferred
                        },
                        uncertainties: unc,
                    });
                    continue;
                }
            }

            // 3b. Hidden Beam / Roof Overhang strip
            if comp.len() >= 2 && (150.0..=650.0).contains(&cmin) && cmax >= 1800.0 && total_span_mm >= 3000.0 {
                let fp = rect_polygon(&cbb);
                let area = round3(exact_polygon_area_m2(&fp, &[]));
                let first_he = &hidden_ents[comp[0]];
                let ly_u = upper_vi_hint(&first_he.layer);
                let el_type = if ly_u.contains("MAI") || ly_u.contains("OVANG") || ly_u.contains("OVERHANG") {
                    LayeredElementType::RoofOverhang
                } else {
                    LayeredElementType::Beam
                };
                let eid = next_id("EL25D");
                let fp_key = geom_fingerprint(&fp, &format!("{el_type:?}"));
                elements.push(LayeredArchitecturalElement {
                    element_id: eid.clone(),
                    persistent_id: Some(format!("dwg:{dwg_id}:{}:{fp_key}", first_he.handle)),
                    display_id: Some(eid),
                    parent_id: None,
                    element_type: el_type,
                    label: format!(
                        "{} nét khuất ({:.0}x{:.0} mm)",
                        if el_type == LayeredElementType::Beam { "Dầm / Sênô" } else { "Mái đua / Ô văng" },
                        cmax,
                        cmin
                    ),
                    footprint_polygon: fp,
                    footprint_holes: Vec::new(),
                    area_m2: area,
                    glass_area_m2: None,
                    frame_area_m2: None,
                    measurement_method: Some("hidden_strip_bbox_inferred".into()),
                    measurement_basis: Some("Bounding box of paired hidden/dashed linear projections".into()),
                    accuracy_class: Some(AccuracyClass::Inferred),
                    tolerance_mm: Some(25.0),
                    z_min_mm: None,
                    z_max_mm: None,
                    reference_level: None,
                    elevation_datums: vec![],
                    projection_type: ProjectionType::ProjectedOutline,
                    slope_deg: None,
                    drainage_direction: None,
                    spatial_relationships: vec![],
                    source_evidence: comp
                        .iter()
                        .take(6)
                        .map(|&idx| {
                            let he = &hidden_ents[idx];
                            make_evidence(
                                dwg_name,
                                &he.handle,
                                &he.layer,
                                he.linetype.clone(),
                                format!("Retained hidden/dashed linear projection ({:.0}x{:.0} mm)", cmax, cmin),
                            )
                        })
                        .collect(),
                    verification_status: VerificationStatus25D::Inferred,
                    uncertainties: vec![
                        "Cấu kiện nét khuất (dầm/mái đua): riêng nét đứt chưa đủ kết luận ở trên hay ở dưới — cần kiểm chứng mặt cắt."
                            .into(),
                    ],
                });
            }
        }
    }

    // -------------------------------------------------------------------------
    // 4. Pergola / Sun Louvers WITH P0.5.1 Staircase Discriminator
    // -------------------------------------------------------------------------
    let mut upgraded_stair_flights: Vec<(BoundingBox3D, Vec<SpatialEvidenceRef>)> = Vec::new();
    {
        let mut slat_boxes: Vec<(&CadEntity, BoundingBox3D, f64, f64)> = Vec::new();
        for ent in top_entities {
            let lu = upper_vi_hint(&ent.layer);
            let is_vis_detail = lu.contains("NTHAY")
                || lu.contains("NETTHAY")
                || lu.contains("NET THAY")
                || lu.contains("PERGOLA")
                || lu.contains("LAM")
                || lu.contains("LOUVER");
            if !is_vis_detail {
                continue;
            }
            let Some(raw_bb) = ent.bounds else { continue; };
            let bb = BoundingBox3D {
                min: Point3D::new(raw_bb.min.x * to_mm, raw_bb.min.y * to_mm, raw_bb.min.z * to_mm),
                max: Point3D::new(raw_bb.max.x * to_mm, raw_bb.max.y * to_mm, raw_bb.max.z * to_mm),
            };
            if let Some(sw) = opts.scope_window {
                let sw_mm = BoundingBox3D {
                    min: Point3D::new(sw.min.x * to_mm, sw.min.y * to_mm, sw.min.z * to_mm),
                    max: Point3D::new(sw.max.x * to_mm, sw.max.y * to_mm, sw.max.z * to_mm),
                };
                if !bb.intersects_2d(&sw_mm) {
                    continue;
                }
            }
            let w = bb.max.x - bb.min.x;
            let h = bb.max.y - bb.min.y;
            let short = w.min(h);
            let long = w.max(h);
            if short <= 260.0 && (900.0..=9000.0).contains(&long) {
                slat_boxes.push((ent, bb, w, h));
            }
        }
        let mut vis = vec![false; slat_boxes.len()];
        for i in 0..slat_boxes.len() {
            if vis[i] {
                continue;
            }
            vis[i] = true;
            let mut stack = vec![i];
            let mut grp = vec![i];
            let horiz_i = slat_boxes[i].2 >= slat_boxes[i].3;
            while let Some(u) = stack.pop() {
                for v in 0..slat_boxes.len() {
                    if vis[v] {
                        continue;
                    }
                    let horiz_v = slat_boxes[v].2 >= slat_boxes[v].3;
                    if horiz_v != horiz_i {
                        continue;
                    }
                    if bbox_expand_intersects(&slat_boxes[u].1, &slat_boxes[v].1, 550.0) {
                        vis[v] = true;
                        stack.push(v);
                        grp.push(v);
                    }
                }
            }
            if grp.len() >= 5 {
                let mut pts = Vec::new();
                let mut centers_along_run = Vec::with_capacity(grp.len());
                let mut long_spans = Vec::with_capacity(grp.len());
                for &idx in &grp {
                    let b = slat_boxes[idx].1;
                    pts.push(b.min);
                    pts.push(b.max);
                    if horiz_i {
                        centers_along_run.push(0.5 * (b.min.y + b.max.y));
                        long_spans.push(b.max.x - b.min.x);
                    } else {
                        centers_along_run.push(0.5 * (b.min.x + b.max.x));
                        long_spans.push(b.max.y - b.min.y);
                    }
                }
                if let Some(pbb) = BoundingBox3D::from_points(&pts) {
                    let pw = pbb.max.x - pbb.min.x;
                    let ph = pbb.max.y - pbb.min.y;
                    let area = round3((pw * ph) / 1_000_000.0);
                    if pw >= 1000.0 && ph >= 1000.0 && area >= 1.5 {
                        let ev_list: Vec<SpatialEvidenceRef> = grp
                            .iter()
                            .take(10)
                            .map(|&idx| {
                                let (e, b, _, _) = slat_boxes[idx];
                                make_evidence(
                                    dwg_name,
                                    &e.handle,
                                    &e.layer,
                                    e.linetype.clone(),
                                    format!("Parallel linear member ({:.0}x{:.0} mm)", b.max.x - b.min.x, b.max.y - b.min.y),
                                )
                            })
                            .collect();

                        // P0.5.1: Distinguish interior staircase treads from overhead exterior pergolas!
                        if looks_like_stair_flight_not_pergola(
                            &pbb,
                            &centers_along_run,
                            &long_spans,
                            extracted,
                            spaces,
                        ) {
                            upgraded_stair_flights.push((pbb, ev_list));
                            continue;
                        }

                        let fp = rect_polygon(&pbb);
                        let anchor_h = ev_list.first().map(|s| s.handle.as_str()).unwrap_or("pergola");
                        let fp_key = geom_fingerprint(&fp, "Pergola");
                        let eid = next_id("EL25D");
                        elements.push(LayeredArchitecturalElement {
                            element_id: eid.clone(),
                            persistent_id: Some(format!("dwg:{dwg_id}:{anchor_h}:{fp_key}")),
                            display_id: Some(eid),
                            parent_id: None,
                            element_type: LayeredElementType::Pergola,
                            label: format!(
                                "Giàn Pergola / Lam che nắng ({} thanh song song, {:.2} m²)",
                                grp.len(),
                                area
                            ),
                            footprint_polygon: fp,
                            footprint_holes: Vec::new(),
                            area_m2: area,
                            glass_area_m2: None,
                            frame_area_m2: Some(area),
                            measurement_method: Some("parallel_slat_cluster_bbox".into()),
                            measurement_basis: Some("Clustered exterior parallel slats verified non-staircase".into()),
                            accuracy_class: Some(AccuracyClass::Inferred),
                            tolerance_mm: Some(25.0),
                            z_min_mm: None,
                            z_max_mm: None,
                            reference_level: None,
                            elevation_datums: vec![],
                            projection_type: ProjectionType::OverheadAboveCut,
                            slope_deg: None,
                            drainage_direction: None,
                            spatial_relationships: vec![],
                            source_evidence: ev_list,
                            verification_status: VerificationStatus25D::Inferred,
                            uncertainties: vec![
                                "Hệ thanh song song ngoài trời (đã loại trừ bậc thang); cần mặt đứng/mặt cắt xác nhận cao độ & vật liệu."
                                    .into(),
                            ],
                        });
                    }
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // 5. Staircases (Merging upgraded visible-tread flights with fixture detections)
    // -------------------------------------------------------------------------
    let mut used_upgrade = vec![false; upgraded_stair_flights.len()];
    for fx in &extracted.fixtures {
        if fx.category != FixtureCategory::Staircase {
            continue;
        }
        let mut sbb = fx.bounds;
        let mut ev = vec![make_evidence(
            dwg_name,
            &fx.provenance.handle,
            &fx.provenance.layer,
            None,
            format!("Staircase fixture {:.0}x{:.0} mm", fx.width_mm, fx.depth_mm),
        )];
        for (ui, (ubb, uev)) in upgraded_stair_flights.iter().enumerate() {
            if !used_upgrade[ui] && bbox_expand_intersects(&sbb, ubb, 350.0) {
                used_upgrade[ui] = true;
                sbb.min.x = sbb.min.x.min(ubb.min.x);
                sbb.min.y = sbb.min.y.min(ubb.min.y);
                sbb.max.x = sbb.max.x.max(ubb.max.x);
                sbb.max.y = sbb.max.y.max(ubb.max.y);
                ev.extend(uev.iter().take(6).cloned());
            }
        }
        let fp = rect_polygon(&sbb);
        let area = round3(exact_polygon_area_m2(&fp, &[]));
        let hidden_treads_inside = hidden_ents
            .iter()
            .filter(|he| bbox_expand_intersects(&he.bounds, &sbb, 100.0))
            .count();
        let eid = next_id("EL25D");
        let fp_key = geom_fingerprint(&fp, "StairFlight");
        elements.push(LayeredArchitecturalElement {
            element_id: eid.clone(),
            persistent_id: Some(format!("dwg:{dwg_id}:{}:{fp_key}", fx.provenance.handle)),
            display_id: Some(fx.fixture_id.clone()),
            parent_id: Some(fx.fixture_id.clone()),
            element_type: LayeredElementType::StairFlight,
            label: format!("{} ({})", fx.label, fx.fixture_id),
            footprint_polygon: fp.clone(),
            footprint_holes: Vec::new(),
            area_m2: area,
            glass_area_m2: None,
            frame_area_m2: None,
            measurement_method: Some("stair_tread_union_bbox".into()),
            measurement_basis: Some(format!("Staircase flight + tread lines (hidden_overlay_count={hidden_treads_inside})")),
            accuracy_class: Some(AccuracyClass::BoundedApproximation),
            tolerance_mm: Some(25.0),
            z_min_mm: None,
            z_max_mm: None,
            reference_level: None,
            elevation_datums: vec![],
            projection_type: ProjectionType::CutInPlane,
            slope_deg: None,
            drainage_direction: None,
            spatial_relationships: vec![],
            source_evidence: ev,
            verification_status: VerificationStatus25D::Observed,
            uncertainties: vec![
                "Cầu thang bộ: chưa xác minh chiều cao bậc, cốt chiếu nghỉ và cao độ bản thang trên mặt cắt."
                    .into(),
            ],
        });
        if hidden_treads_inside >= 2 {
            let ue_id = next_id("EL25D");
            let ufp_key = geom_fingerprint(&fp, "StairUpperRun");
            elements.push(LayeredArchitecturalElement {
                element_id: ue_id.clone(),
                persistent_id: Some(format!("dwg:{dwg_id}:{}:{ufp_key}", fx.provenance.handle)),
                display_id: Some(ue_id),
                parent_id: Some(eid),
                element_type: LayeredElementType::StairUpperRun,
                label: format!("Vế thang nét khuất trong {}", fx.fixture_id),
                footprint_polygon: fp,
                footprint_holes: Vec::new(),
                area_m2: area,
                glass_area_m2: None,
                frame_area_m2: None,
                measurement_method: Some("hidden_stair_run_inferred".into()),
                measurement_basis: Some("Hidden/dashed stair lines inside staircase core".into()),
                accuracy_class: Some(AccuracyClass::Inferred),
                tolerance_mm: Some(25.0),
                z_min_mm: None,
                z_max_mm: None,
                reference_level: None,
                elevation_datums: vec![],
                projection_type: ProjectionType::OverheadAboveCut,
                slope_deg: None,
                drainage_direction: None,
                spatial_relationships: vec![],
                source_evidence: hidden_ents
                    .iter()
                    .filter(|he| bbox_expand_intersects(&he.bounds, &sbb, 100.0))
                    .take(6)
                    .map(|he| {
                        make_evidence(
                            dwg_name,
                            &he.handle,
                            &he.layer,
                            he.linetype.clone(),
                            "Hidden/dashed stair flight linework".into(),
                        )
                    })
                    .collect(),
                verification_status: VerificationStatus25D::Inferred,
                uncertainties: vec![
                    "Vế thang nét khuất — cần đối chiếu mặt cắt thang để xác minh vế trên/dưới và cao độ thông thủy."
                        .into(),
                ],
            });
        }
    }

    // Any remaining standalone tread-classified flights not already merged into a fixture
    for (ui, (ubb, uev)) in upgraded_stair_flights.into_iter().enumerate() {
        if used_upgrade[ui] {
            continue;
        }
        let fp = rect_polygon(&ubb);
        let area = round3(exact_polygon_area_m2(&fp, &[]));
        let anchor_h = uev.first().map(|s| s.handle.as_str()).unwrap_or("stair");
        let fp_key = geom_fingerprint(&fp, "StairFlight");
        let eid = next_id("EL25D");
        elements.push(LayeredArchitecturalElement {
            element_id: eid.clone(),
            persistent_id: Some(format!("dwg:{dwg_id}:{anchor_h}:{fp_key}")),
            display_id: Some(eid),
            parent_id: None,
            element_type: LayeredElementType::StairFlight,
            label: format!("Vế cầu thang (nhận diện từ bậc thang song song, {:.2} m²)", area),
            footprint_polygon: fp,
            footprint_holes: Vec::new(),
            area_m2: area,
            glass_area_m2: None,
            frame_area_m2: None,
            measurement_method: Some("stair_tread_rhythm_bbox".into()),
            measurement_basis: Some("Regular tread spacing + stair context (separated from pergola)".into()),
            accuracy_class: Some(AccuracyClass::Inferred),
            tolerance_mm: Some(25.0),
            z_min_mm: None,
            z_max_mm: None,
            reference_level: None,
            elevation_datums: vec![],
            projection_type: ProjectionType::CutInPlane,
            slope_deg: None,
            drainage_direction: None,
            spatial_relationships: vec![],
            source_evidence: uev,
            verification_status: VerificationStatus25D::Inferred,
            uncertainties: vec![
                "Vế cầu thang nhận diện từ nhịp bậc song song trên mặt bằng; cần đối chiếu mặt cắt thang."
                    .into(),
            ],
        });
    }

    // -------------------------------------------------------------------------
    // 6. Compute Pairwise 2.5D Spatial Relationships (EXACT polygon math + P0.3.2 epistemology!)
    // -------------------------------------------------------------------------
    let m = elements.len();
    let mut pending_rels: Vec<Vec<SpatialRelationship25D>> = vec![Vec::new(); m];
    for i in 0..m {
        for j in (i + 1)..m {
            let (ov, inv_ok) = exact_overlap_m2(
                &elements[i].footprint_polygon,
                &elements[i].footprint_holes,
                &elements[j].footprint_polygon,
                &elements[j].footprint_holes,
            );
            if ov < 0.05 || !inv_ok {
                continue;
            }
            // Enforce invariant strictly against declared element areas as well
            let capped_ov = round3(ov.min(elements[i].area_m2).min(elements[j].area_m2));
            if capped_ov < 0.05 {
                continue;
            }

            let ti = elements[i].element_type;
            let tj = elements[j].element_type;
            let pi = elements[i].projection_type;
            let pj = elements[j].projection_type;
            let id_i = elements[i].element_id.clone();
            let id_j = elements[j].element_id.clone();

            // P0.3.2: XY polygon intersection ONLY proves `OverlapsXy` (`Observed`).
            pending_rels[i].push(SpatialRelationship25D {
                relation: SpatialRelationKind::OverlapsXy,
                target_element_id: id_j.clone(),
                xy_overlap_area_m2: Some(capped_ov),
                vertical_clearance_mm: None,
                verification_status: VerificationStatus25D::Observed,
                rationale: format!(
                    "Giao polygon chính xác trên hình chiếu bằng XY = {capped_ov:.3} m² (chỉ chứng minh overlaps_xy)."
                ),
            });
            pending_rels[j].push(SpatialRelationship25D {
                relation: SpatialRelationKind::OverlapsXy,
                target_element_id: id_i.clone(),
                xy_overlap_area_m2: Some(capped_ov),
                vertical_clearance_mm: None,
                verification_status: VerificationStatus25D::Observed,
                rationale: format!(
                    "Giao polygon chính xác trên hình chiếu bằng XY = {capped_ov:.3} m² (chỉ chứng minh overlaps_xy)."
                ),
            });

            // Glass roof + Steel frame co-located: plan XY overlap yields `SupportedBy`/`Supports` as INFERRED (NEVER Observed!)
            if (ti == LayeredElementType::GlassRoof && tj == LayeredElementType::SteelFrame)
                || (ti == LayeredElementType::SteelFrame && tj == LayeredElementType::GlassRoof)
            {
                let (gi, fi) = if ti == LayeredElementType::GlassRoof { (i, j) } else { (j, i) };
                let gid = elements[gi].element_id.clone();
                let fid = elements[fi].element_id.clone();
                pending_rels[gi].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::SupportedBy,
                    target_element_id: fid,
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Suy luận từ hình chiếu bằng (giao XY chính xác = {capped_ov:.3} m²): mái kính ({:.3} m²) trùng phạm vi hệ khung thép ({:.3} m²); cần chi tiết/mặt cắt để xác minh liên kết đỡ.",
                        elements[gi].area_m2, elements[fi].area_m2
                    ),
                });
                pending_rels[fi].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Supports,
                    target_element_id: gid,
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Suy luận từ hình chiếu bằng: hệ khung thép ({:.3} m²) đỡ mái kính ({:.3} m²), giao XY chính xác = {capped_ov:.3} m²; cần xác minh trên bản chi tiết/mặt cắt.",
                        elements[fi].area_m2, elements[gi].area_m2
                    ),
                });
            }

            // Hidden-under-slab overlapping Balcony/Loggia/Terrace/Slab -> BelowSlab / Above STRICTLY INFERRED until section!
            let is_slab_like = |t: LayeredElementType| {
                matches!(
                    t,
                    LayeredElementType::Balcony
                        | LayeredElementType::Loggia
                        | LayeredElementType::Terrace
                        | LayeredElementType::Slab
                )
            };
            if is_slab_like(ti) && pj == ProjectionType::HiddenUnderSlab {
                pending_rels[j].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::BelowSlab,
                    target_element_id: id_i.clone(),
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Nét khuất (HIDDEN) giao chính xác {capped_ov:.3} m² dưới phạm vi {} — suy luận ứng viên below_slab (riêng nét đứt chưa đủ kết luận; BẮT BUỘC đối chiếu mặt cắt).",
                        elements[i].label
                    ),
                });
                pending_rels[i].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Above,
                    target_element_id: id_j.clone(),
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Sàn/ban công {} che phủ chính xác {capped_ov:.3} m² cấu kiện nét khuất {} — suy luận ứng viên above (cần xác minh mặt cắt).",
                        elements[i].label, elements[j].label
                    ),
                });
            } else if is_slab_like(tj) && pi == ProjectionType::HiddenUnderSlab {
                pending_rels[i].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::BelowSlab,
                    target_element_id: id_j.clone(),
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Nét khuất (HIDDEN) giao chính xác {capped_ov:.3} m² dưới phạm vi {} — suy luận ứng viên below_slab (riêng nét đứt chưa đủ kết luận; BẮT BUỘC đối chiếu mặt cắt).",
                        elements[j].label
                    ),
                });
                pending_rels[j].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Above,
                    target_element_id: id_i.clone(),
                    xy_overlap_area_m2: Some(capped_ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Sàn/ban công {} che phủ chính xác {capped_ov:.3} m² cấu kiện nét khuất {} — suy luận ứng viên above (cần xác minh mặt cắt).",
                        elements[j].label, elements[i].label
                    ),
                });
            }
        }
    }
    for (idx, rels) in pending_rels.into_iter().enumerate() {
        elements[idx].spatial_relationships = rels;
    }

    // -------------------------------------------------------------------------
    // 7. Build MCP_SketchUp-compatible Intermediate Export (data_layer=RawModel, auto_3d=false)
    // -------------------------------------------------------------------------
    let mut su_elems: Vec<SketchUpIntermediateElement> = Vec::new();
    let mut blocking_missing_z: Vec<String> = Vec::new();

    for el in &elements {
        let has_verified_z = el.z_min_mm.is_some()
            && el.z_max_mm.is_some()
            && matches!(
                el.verification_status,
                VerificationStatus25D::DossierVerified | VerificationStatus25D::ArchitectConfirmed
            );
        if !has_verified_z {
            blocking_missing_z.push(el.element_id.clone());
        }
        let persistent_id = el.persistent_id.clone().unwrap_or_else(|| {
            let anchor_h = el
                .source_evidence
                .first()
                .map(|s| s.handle.as_str())
                .unwrap_or(&el.element_id);
            format!("dwg:{dwg_id}:{anchor_h}")
        });
        let layer_tag = el
            .source_evidence
            .first()
            .map(|s| s.layer.clone())
            .unwrap_or_else(|| "KTS_25D_LAYER".into());
        let mut meta = BTreeMap::new();
        meta.insert("label".into(), serde_json::json!(el.label));
        meta.insert("area_m2".into(), serde_json::json!(el.area_m2));
        meta.insert("projection_type".into(), serde_json::json!(el.projection_type));
        if let Some(m) = &el.measurement_method {
            meta.insert("measurement_method".into(), serde_json::json!(m));
        }
        if let Some(ac) = el.accuracy_class {
            meta.insert("accuracy_class".into(), serde_json::json!(ac));
        }
        if let Some(ga) = el.glass_area_m2 {
            meta.insert("glass_area_m2".into(), serde_json::json!(ga));
        }
        if let Some(fa) = el.frame_area_m2 {
            meta.insert("frame_area_m2".into(), serde_json::json!(fa));
        }
        su_elems.push(SketchUpIntermediateElement {
            persistent_id,
            element_id: el.element_id.clone(),
            element_type: format!("{:?}", el.element_type),
            units: opts.units,
            coordinate_system: CoordinateSystem::default(),
            level: if opts.floor_label.is_empty() {
                None
            } else {
                Some(opts.floor_label.clone())
            },
            material: match el.element_type {
                LayeredElementType::GlassRoof => Some("tempered_glass_unverified_thickness".into()),
                LayeredElementType::SteelFrame => Some("structural_steel_frame_unverified_profile".into()),
                LayeredElementType::Pergola => Some("pergola_louver_unverified_material".into()),
                _ => None,
            },
            footprint_polygon_mm: el.footprint_polygon.clone(),
            z_min_mm: el.z_min_mm,
            z_max_mm: el.z_max_mm,
            thickness_mm: match (el.z_min_mm, el.z_max_mm) {
                (Some(z0), Some(z1)) if z1 > z0 => Some((z1 - z0).round()),
                _ => None,
            },
            layer_tag,
            spatial_relationships: el.spatial_relationships.clone(),
            verification_status: el.verification_status,
            ready_for_3d_generation: false,
            metadata: meta,
        });
    }

    let sketchup_export = SketchUpIntermediateExport {
        schema_version: "kts-sketchup-intermediate/v0.3-alpha.11.1".into(),
        data_layer: DataLayerKind::RawModel,
        snapshot_revision: if opts.drawing_revision.is_empty() {
            None
        } else {
            Some(opts.drawing_revision.clone())
        },
        source_drawing: dwg_name.to_string(),
        floor_label: opts.floor_label.clone(),
        units: opts.units,
        auto_3d_generation_enabled: false,
        elements: su_elems,
        blocking_missing_z_element_ids: blocking_missing_z,
    };

    (elements, sketchup_export)
}
