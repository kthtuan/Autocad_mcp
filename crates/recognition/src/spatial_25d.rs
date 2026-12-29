//! P0.1 & P0.2 — Layered Architectural Element Recognition (2.5D Spatial Reasoning)
//! and `MCP_SketchUp`-compatible Intermediate Data Preparation.
//!
//! Core guarantees:
//! 1. Multiple architectural elements MAY coexist on the same `(X, Y)` footprint at distinct `Z`
//!    (e.g., ground-floor glass canopy + hidden steel frame extending beneath an upper-floor balcony slab).
//! 2. `HIDDEN` / `DASHED` entities excluded from 2D room walls are RETAINED and analyzed here as
//!    projected/hidden architectural structures (`HiddenUnderSlab`, `OverheadAboveCut`, `ProjectedOutline`).
//! 3. Elevations (`z_min_mm`, `z_max_mm`, `vertical_clearance_mm`) and slopes (`slope_deg`, `drainage_direction`)
//!    without verified elevation/section evidence MUST remain `None` (`null`) — NEVER fabricated from 2D `Entity.Z`.
//! 4. `SketchUpIntermediateExport` always emits `auto_3d_generation_enabled = false` in `alpha.11`.

use crate::elements::{ArchitecturalHatchEntity, ExtractedElements, HiddenProjectionEntity};
use crate::model::{
    FixtureCategory, RecognitionOptions, RecognizedSpace, SpaceCategory,
};
use geometry_core::distance_2d;
use project_schema::{
    BoundingBox3D, CadEntity, CoordinateSystem, ElevationReference, EntityGeometry,
    LayeredArchitecturalElement, LayeredElementType, Point3D, ProjectionType,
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

fn poly_area_m2(poly: &[Point3D]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    (0.5 * sum.abs() / 1_000_000.0 * 1000.0).round() / 1000.0
}

fn point_in_poly(p: Point3D, poly: &[Point3D]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let pi = poly[i];
        let pj = poly[j];
        let intersect = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y + 1e-12) + pi.x);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Deterministic 2D polygon intersection area (m²) via uniform grid sampling over the overlapping bbox.
fn estimate_polygon_overlap_m2(a: &[Point3D], b: &[Point3D]) -> f64 {
    let (Some(bba), Some(bbb)) = (BoundingBox3D::from_points(a), BoundingBox3D::from_points(b)) else {
        return 0.0;
    };
    let ix0 = bba.min.x.max(bbb.min.x);
    let ix1 = bba.max.x.min(bbb.max.x);
    let iy0 = bba.min.y.max(bbb.min.y);
    let iy1 = bba.max.y.min(bbb.max.y);
    if ix1 <= ix0 + 5.0 || iy1 <= iy0 + 5.0 {
        return 0.0;
    }
    let nx = 28usize;
    let ny = 28usize;
    let dx = (ix1 - ix0) / (nx as f64);
    let dy = (iy1 - iy0) / (ny as f64);
    let mut hits = 0usize;
    for ix in 0..nx {
        let x = ix0 + (ix as f64 + 0.5) * dx;
        for iy in 0..ny {
            let y = iy0 + (iy as f64 + 0.5) * dy;
            let p = Point3D::xy(x, y);
            if point_in_poly(p, a) && point_in_poly(p, b) {
                hits += 1;
            }
        }
    }
    let cell_m2 = (dx * dy) / 1_000_000.0;
    ((hits as f64 * cell_m2) * 1000.0).round() / 1000.0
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

/// Extract independent 2.5D layered architectural elements, compute cross-element spatial relationships,
/// and prepare the `MCP_SketchUp`-compatible intermediate export (with `auto_3d_generation_enabled = false`).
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
    let mut elements: Vec<LayeredArchitecturalElement> = Vec::new();
    let mut seq = 0usize;
    let mut next_id = |prefix: &str| {
        seq += 1;
        format!("{prefix}-{seq:02}")
    };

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
            let status = if ref_lvl.is_some() {
                VerificationStatus25D::Observed
            } else {
                VerificationStatus25D::Observed
            };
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
            elements.push(LayeredArchitecturalElement {
                element_id: next_id("EL25D"),
                element_type: el_type,
                label: format!(
                    "{} ({})",
                    sp.existing_name.as_deref().unwrap_or(&sp.proposed_function),
                    sp.space_id
                ),
                footprint_polygon: sp.boundary_polygon.clone(),
                area_m2: sp.polygon_area_m2.max(sp.area_m2),
                glass_area_m2: if el_type == LayeredElementType::GlassRoof {
                    Some(sp.polygon_area_m2.max(sp.area_m2))
                } else {
                    None
                },
                frame_area_m2: None,
                z_min_mm: None, // Slab/beam soffit requires section verification!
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
                            format!("Space {} ({:?}), area={:.2} m²", sp.space_id, sp.space_category, sp.area_m2),
                        )
                    })
                    .collect(),
                verification_status: status,
                uncertainties: unc,
            });
        }
    }

    // -------------------------------------------------------------------------
    // 2. Glass Roofs / Canopies (from architectural roof/glass hatches + matching closed boundary polylines)
    // -------------------------------------------------------------------------
    let closed_polys_mm: Vec<(&CadEntity, Vec<Point3D>, BoundingBox3D)> = top_entities
        .iter()
        .filter_map(|e| {
            if let EntityGeometry::Polyline {
                vertices,
                closed: true,
                elevation,
            } = &e.geometry
            {
                if vertices.len() >= 3 {
                    let pts: Vec<Point3D> = vertices
                        .iter()
                        .map(|v| Point3D::new(v.x * to_mm, v.y * to_mm, *elevation * to_mm))
                        .collect();
                    let bb = BoundingBox3D::from_points(&pts)?;
                    return Some((e, pts, bb));
                }
            }
            None
        })
        .collect();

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
        // Try to match an exact closed polyline sharing the hatch's bounding box (e.g. `11146F4F` matching `11146F4E`!)
        let matched_poly = closed_polys_mm.iter().find(|(pe, _, pbb)| {
            pe.layer.eq_ignore_ascii_case(&h.layer)
                && (pbb.min.x - h.bounds.min.x).abs() <= 40.0
                && (pbb.max.x - h.bounds.max.x).abs() <= 40.0
                && (pbb.min.y - h.bounds.min.y).abs() <= 40.0
                && (pbb.max.y - h.bounds.max.y).abs() <= 40.0
        });
        let poly = matched_poly
            .map(|(_, pts, _)| pts.clone())
            .unwrap_or_else(|| rect_polygon(&h.bounds));
        let poly_a = poly_area_m2(&poly);
        let glass_a = if h.area_m2 > 0.1 {
            (h.area_m2 * 1000.0).round() / 1000.0
        } else {
            poly_a
        };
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
        if let Some((pe, _, _)) = matched_poly {
            ev.push(make_evidence(
                dwg_name,
                &pe.handle,
                &pe.layer,
                pe.linetype.clone(),
                format!("Closed canopy/glass boundary polyline ({} vertices, area={:.3} m²)", poly.len(), poly_a),
            ));
        }
        elements.push(LayeredArchitecturalElement {
            element_id: next_id("EL25D"),
            element_type: LayeredElementType::GlassRoof,
            label: label_text,
            footprint_polygon: poly,
            area_m2: glass_a,
            glass_area_m2: Some(glass_a),
            frame_area_m2: None,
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
        // Connected-component spatial clustering of retained HIDDEN/DASHED entities (within 180 mm gap)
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

            // Compute aggregate cluster bounds & hull
            let mut all_pts: Vec<Point3D> = Vec::new();
            let mut h_count = 0usize;
            let mut v_count = 0usize;
            let mut total_span_mm = 0.0_f64;
            for &idx in &comp {
                let he = &hidden_ents[idx];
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

            // 3a. Hidden structural steel frame / canopy sub-grid (`>= 4` members, both H & V or enclosing >= 1.5m x 1.5m)
            if comp.len() >= 4 && cmin >= 1200.0 && cmax >= 1800.0 && (h_count >= 1 && v_count >= 1) {
                let hull = convex_hull_2d(&all_pts);
                let fp = if hull.len() >= 3 { hull } else { rect_polygon(&cbb) };
                let area = poly_area_m2(&fp);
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
                            && estimate_polygon_overlap_m2(&fp, &sp.boundary_polygon) >= 0.25
                    });
                    let overlaps_glass = elements.iter().any(|el| {
                        el.element_type == LayeredElementType::GlassRoof
                            && estimate_polygon_overlap_m2(&fp, &el.footprint_polygon) >= 0.5
                    });
                    let proj_type = if overlaps_balcony_or_slab && overlaps_glass {
                        ProjectionType::HiddenUnderSlab
                    } else if overlaps_balcony_or_slab {
                        ProjectionType::ProjectedOutline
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
                    elements.push(LayeredArchitecturalElement {
                        element_id: next_id("EL25D"),
                        element_type: LayeredElementType::SteelFrame,
                        label: lbl,
                        footprint_polygon: fp,
                        area_m2: area,
                        glass_area_m2: None,
                        frame_area_m2: Some(area),
                        z_min_mm: None,
                        z_max_mm: None,
                        reference_level: None,
                        elevation_datums: vec![],
                        projection_type: proj_type,
                        slope_deg: None,
                        drainage_direction: None,
                        spatial_relationships: vec![],
                        source_evidence: ev,
                        verification_status: VerificationStatus25D::Observed,
                        uncertainties: vec![
                            "Hệ khung nét khuất (HIDDEN/DASHED): chưa biết cao độ đáy khung thép, liên kết dầm/cột và khoảng hở dưới sàn trên riêng mặt bằng 2D — cần đối chiếu mặt cắt & chi tiết khung."
                                .into(),
                        ],
                    });
                    continue;
                }
            }

            // 3b. Overhead Beam / Roof Overhang strip (narrow long hidden/dashed pair `150..650 mm` x `>= 1800 mm`)
            if comp.len() >= 2 && (150.0..=650.0).contains(&cmin) && cmax >= 1800.0 && total_span_mm >= 3000.0 {
                let fp = rect_polygon(&cbb);
                let area = poly_area_m2(&fp);
                let first_he = &hidden_ents[comp[0]];
                let ly_u = upper_vi_hint(&first_he.layer);
                let el_type = if ly_u.contains("MAI") || ly_u.contains("OVANG") || ly_u.contains("OVERHANG") {
                    LayeredElementType::RoofOverhang
                } else {
                    LayeredElementType::Beam
                };
                elements.push(LayeredArchitecturalElement {
                    element_id: next_id("EL25D"),
                    element_type: el_type,
                    label: format!(
                        "{} nét khuất ({:.0}x{:.0} mm)",
                        if el_type == LayeredElementType::Beam { "Dầm / Sênô" } else { "Mái đua / Ô văng" },
                        cmax,
                        cmin
                    ),
                    footprint_polygon: fp,
                    area_m2: area,
                    glass_area_m2: None,
                    frame_area_m2: None,
                    z_min_mm: None,
                    z_max_mm: None,
                    reference_level: None,
                    elevation_datums: vec![],
                    projection_type: ProjectionType::OverheadAboveCut,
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
                        "Cấu kiện nét khuất (dầm/mái đua): cần kiểm chứng mặt cắt để phân biệt dầm phía trên vs cấu kiện che khuất phía dưới."
                            .into(),
                    ],
                });
            }
        }
    }

    // -------------------------------------------------------------------------
    // 4. Pergola / Sun Louvers (clusters of `>= 4` parallel evenly-spaced visible non-cut-wall slats)
    // -------------------------------------------------------------------------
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
                for &idx in &grp {
                    pts.push(slat_boxes[idx].1.min);
                    pts.push(slat_boxes[idx].1.max);
                }
                if let Some(pbb) = BoundingBox3D::from_points(&pts) {
                    let pw = pbb.max.x - pbb.min.x;
                    let ph = pbb.max.y - pbb.min.y;
                    let area = ((pw * ph) / 1_000_000.0 * 1000.0).round() / 1000.0;
                    if pw >= 1000.0 && ph >= 1000.0 && area >= 1.5 {
                        elements.push(LayeredArchitecturalElement {
                            element_id: next_id("EL25D"),
                            element_type: LayeredElementType::Pergola,
                            label: format!(
                                "Giàn Pergola / Lam che nắng ({} thanh song song, {:.2} m²)",
                                grp.len(),
                                area
                            ),
                            footprint_polygon: rect_polygon(&pbb),
                            area_m2: area,
                            glass_area_m2: None,
                            frame_area_m2: Some(area),
                            z_min_mm: None,
                            z_max_mm: None,
                            reference_level: None,
                            elevation_datums: vec![],
                            projection_type: ProjectionType::OverheadAboveCut,
                            slope_deg: None,
                            drainage_direction: None,
                            spatial_relationships: vec![],
                            source_evidence: grp
                                .iter()
                                .take(8)
                                .map(|&idx| {
                                    let (e, b, _, _) = slat_boxes[idx];
                                    make_evidence(
                                        dwg_name,
                                        &e.handle,
                                        &e.layer,
                                        e.linetype.clone(),
                                        format!("Parallel pergola/louver slat ({:.0}x{:.0} mm)", b.max.x - b.min.x, b.max.y - b.min.y),
                                    )
                                })
                                .collect(),
                            verification_status: VerificationStatus25D::Inferred,
                            uncertainties: vec![
                                "Hệ thanh song song trên layer nét thấy/lam (loại khỏi ô mở cửa tường xây); cần mặt đứng/mặt cắt xác nhận cao độ & vật liệu."
                                    .into(),
                            ],
                        });
                    }
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // 5. Staircases (Flights + Upper Hidden Runs vs Lower Visible Runs)
    // -------------------------------------------------------------------------
    for fx in &extracted.fixtures {
        if fx.category != FixtureCategory::Staircase {
            continue;
        }
        let fp = rect_polygon(&fx.bounds);
        let area = poly_area_m2(&fp);
        let hidden_treads_inside = hidden_ents
            .iter()
            .filter(|he| bbox_expand_intersects(&he.bounds, &fx.bounds, 100.0))
            .count();
        elements.push(LayeredArchitecturalElement {
            element_id: next_id("EL25D"),
            element_type: LayeredElementType::StairFlight,
            label: format!("{} ({})", fx.label, fx.fixture_id),
            footprint_polygon: fp.clone(),
            area_m2: area,
            glass_area_m2: None,
            frame_area_m2: None,
            z_min_mm: None,
            z_max_mm: None,
            reference_level: None,
            elevation_datums: vec![],
            projection_type: ProjectionType::CutInPlane,
            slope_deg: None,
            drainage_direction: None,
            spatial_relationships: vec![],
            source_evidence: vec![make_evidence(
                dwg_name,
                &fx.provenance.handle,
                &fx.provenance.layer,
                None,
                format!("Staircase fixture {:.0}x{:.0} mm (hidden_overlay_count={hidden_treads_inside})", fx.width_mm, fx.depth_mm),
            )],
            verification_status: VerificationStatus25D::Observed,
            uncertainties: vec![
                "Cầu thang bộ: chưa xác minh chiều cao bậc, cốt chiếu nghỉ và cao độ bản thang trên mặt cắt."
                    .into(),
            ],
        });
        if hidden_treads_inside >= 2 {
            elements.push(LayeredArchitecturalElement {
                element_id: next_id("EL25D"),
                element_type: LayeredElementType::StairUpperRun,
                label: format!("Vế thang phía trên (nét khuất trong {})", fx.fixture_id),
                footprint_polygon: fp,
                area_m2: area,
                glass_area_m2: None,
                frame_area_m2: None,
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
                    .filter(|he| bbox_expand_intersects(&he.bounds, &fx.bounds, 100.0))
                    .take(6)
                    .map(|he| {
                        make_evidence(
                            dwg_name,
                            &he.handle,
                            &he.layer,
                            he.linetype.clone(),
                            "Hidden/dashed upper stair flight linework".into(),
                        )
                    })
                    .collect(),
                verification_status: VerificationStatus25D::Inferred,
                uncertainties: vec![
                    "Vế thang nét khuất phía trên mặt cắt ngang — cần đối chiếu mặt cắt thang để xác minh cao độ thông thủy."
                        .into(),
                ],
            });
        }
    }

    // -------------------------------------------------------------------------
    // 6. Compute Pairwise 2.5D Spatial Relationships Across Coexisting XY Elements
    // -------------------------------------------------------------------------
    let m = elements.len();
    let mut pending_rels: Vec<Vec<SpatialRelationship25D>> = vec![Vec::new(); m];
    for i in 0..m {
        for j in (i + 1)..m {
            let ov = estimate_polygon_overlap_m2(
                &elements[i].footprint_polygon,
                &elements[j].footprint_polygon,
            );
            if ov < 0.05 {
                continue;
            }
            let ti = elements[i].element_type;
            let tj = elements[j].element_type;
            let pi = elements[i].projection_type;
            let pj = elements[j].projection_type;
            let id_i = elements[i].element_id.clone();
            let id_j = elements[j].element_id.clone();

            // Always record exact XY overlap
            pending_rels[i].push(SpatialRelationship25D {
                relation: SpatialRelationKind::OverlapsXy,
                target_element_id: id_j.clone(),
                xy_overlap_area_m2: Some(ov),
                vertical_clearance_mm: None,
                verification_status: VerificationStatus25D::Observed,
                rationale: format!("Hai cấu kiện chồng lấn trên hình chiếu bằng XY với diện tích giao ≈ {ov:.3} m²."),
            });
            pending_rels[j].push(SpatialRelationship25D {
                relation: SpatialRelationKind::OverlapsXy,
                target_element_id: id_i.clone(),
                xy_overlap_area_m2: Some(ov),
                vertical_clearance_mm: None,
                verification_status: VerificationStatus25D::Observed,
                rationale: format!("Hai cấu kiện chồng lấn trên hình chiếu bằng XY với diện tích giao ≈ {ov:.3} m²."),
            });

            // Glass roof + Steel frame co-located
            if (ti == LayeredElementType::GlassRoof && tj == LayeredElementType::SteelFrame)
                || (ti == LayeredElementType::SteelFrame && tj == LayeredElementType::GlassRoof)
            {
                let (gi, fi) = if ti == LayeredElementType::GlassRoof { (i, j) } else { (j, i) };
                let gid = elements[gi].element_id.clone();
                let fid = elements[fi].element_id.clone();
                pending_rels[gi].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::SupportedBy,
                    target_element_id: fid,
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Observed,
                    rationale: format!(
                        "Mái kính (DT lộ {:.3} m²) tựa trên hệ khung thép ({:.3} m²); diện tích giao XY ≈ {ov:.3} m².",
                        elements[gi].area_m2, elements[fi].area_m2
                    ),
                });
                pending_rels[fi].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Covers,
                    target_element_id: gid,
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Observed,
                    rationale: format!(
                        "Hệ khung thép ({:.3} m²) đỡ mái kính và vươn rộng hơn phần kính lộ ({:.3} m²).",
                        elements[fi].area_m2, elements[gi].area_m2
                    ),
                });
            }

            // Hidden-under-slab element overlapping CutInPlane Balcony/Loggia/Terrace/Slab -> Below/Above (Inferred until section!)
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
                    relation: SpatialRelationKind::Below,
                    target_element_id: id_i.clone(),
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Cấu kiện nét khuất (HIDDEN) ăn sâu {ov:.3} m² dưới phạm vi sàn/ban công {} trên mặt bằng — suy luận nằm phía dưới đáy sàn; BẮT BUỘC đối chiếu mặt cắt (Section) để xác nhận cao độ & khoảng hở đứng.",
                        elements[i].label
                    ),
                });
                pending_rels[i].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Above,
                    target_element_id: id_j.clone(),
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Sàn/ban công {} che phủ {ov:.3} m² cấu kiện nét khuất {} phía dưới (cần xác minh mặt cắt).",
                        elements[i].label, elements[j].label
                    ),
                });
            } else if is_slab_like(tj) && pi == ProjectionType::HiddenUnderSlab {
                pending_rels[i].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Below,
                    target_element_id: id_j.clone(),
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Cấu kiện nét khuất (HIDDEN) ăn sâu {ov:.3} m² dưới phạm vi sàn/ban công {} trên mặt bằng — suy luận nằm phía dưới đáy sàn; BẮT BUỘC đối chiếu mặt cắt (Section) để xác nhận cao độ & khoảng hở đứng.",
                        elements[j].label
                    ),
                });
                pending_rels[j].push(SpatialRelationship25D {
                    relation: SpatialRelationKind::Above,
                    target_element_id: id_i.clone(),
                    xy_overlap_area_m2: Some(ov),
                    vertical_clearance_mm: None,
                    verification_status: VerificationStatus25D::Inferred,
                    rationale: format!(
                        "Sàn/ban công {} che phủ {ov:.3} m² cấu kiện nét khuất {} phía dưới (cần xác minh mặt cắt).",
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
    // 7. Build MCP_SketchUp-compatible Intermediate Export (NO automatic 3D build!)
    // -------------------------------------------------------------------------
    let mut su_elems: Vec<SketchUpIntermediateElement> = Vec::new();
    let mut blocking_missing_z: Vec<String> = Vec::new();
    let dwg_id = if opts.drawing_id.is_empty() {
        dwg_name
    } else {
        opts.drawing_id.as_str()
    };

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
        let anchor_h = el
            .source_evidence
            .first()
            .map(|s| s.handle.as_str())
            .unwrap_or(&el.element_id);
        let layer_tag = el
            .source_evidence
            .first()
            .map(|s| s.layer.clone())
            .unwrap_or_else(|| "KTS_25D_LAYER".into());
        let mut meta = BTreeMap::new();
        meta.insert("label".into(), serde_json::json!(el.label));
        meta.insert("area_m2".into(), serde_json::json!(el.area_m2));
        meta.insert("projection_type".into(), serde_json::json!(el.projection_type));
        if let Some(ga) = el.glass_area_m2 {
            meta.insert("glass_area_m2".into(), serde_json::json!(ga));
        }
        if let Some(fa) = el.frame_area_m2 {
            meta.insert("frame_area_m2".into(), serde_json::json!(fa));
        }
        su_elems.push(SketchUpIntermediateElement {
            persistent_id: format!("dwg:{dwg_id}:{anchor_h}"),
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
            // Strictly false unless verified Z exists (and global auto_3d_generation_enabled is always false in alpha.11)
            ready_for_3d_generation: false,
            metadata: meta,
        });
    }

    let sketchup_export = SketchUpIntermediateExport {
        schema_version: "kts-sketchup-intermediate/v0.3-alpha.11".into(),
        source_drawing: dwg_name.to_string(),
        floor_label: opts.floor_label.clone(),
        units: opts.units,
        auto_3d_generation_enabled: false,
        elements: su_elems,
        blocking_missing_z_element_ids: blocking_missing_z,
    };

    (elements, sketchup_export)
}
