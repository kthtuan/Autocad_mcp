use crate::model::{
    FixtureCategory, OpeningKind, ProvenanceRef, RecognitionOptions, RecognizedColumn,
    RecognizedFixture, RecognizedOpening, RecognizedWall,
};
use geometry_core::{arc_sweep_angle, compute_bounds, distance_2d, entity_area};
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, Point3D};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct ExtractedElements {
    pub columns: Vec<RecognizedColumn>,
    pub walls: Vec<RecognizedWall>,
    pub openings: Vec<RecognizedOpening>,
    pub fixtures: Vec<RecognizedFixture>,
    pub wall_segments: Vec<(Point3D, Point3D)>,
    pub room_labels: Vec<RoomLabelHint>,
}

/// Room label read from text, MText, or BlockReference attributes (always empty in Pass B blind mode!).
#[derive(Debug, Clone)]
pub struct RoomLabelHint {
    pub text: String,
    pub position: Point3D,
    pub handle: String,
    pub layer: String,
    pub from_block_attribute: bool,
}

fn upper_ascii(s: &str) -> String {
    s.to_uppercase()
}

pub fn is_anonymous_or_meaningless_name(name: &str) -> bool {
    let t = name.trim();
    t.is_empty()
        || t.starts_with('*')
        || t.starts_with("A$C")
        || t.eq_ignore_ascii_case("ANON_BLK")
        || t.len() <= 2
}

fn is_title_or_grid_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("KHUNG")
        || u.contains("TITLE")
        || u.contains("TRUC")
        || u.contains("GRID")
        || u.contains("KICHTHUOC")
        || u.contains("KICH THUOC")
        || u.contains("DIM")
        || u.contains("DEFPOINTS")
}

fn is_annotation_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("GHICHU")
        || u.contains("GHI CHU")
        || u.contains("TEXT")
        || u.contains("ANNO")
        || u.contains("NOTE")
        || u.contains("KI HIEU")
        || u.contains("KIHIEU")
}

fn is_cut_wall_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("NET CAT")
        || u.contains("NETCAT")
        || u.contains("WALL")
        || u.contains("TUONG")
        || u.contains("A-WALL")
        || u.contains("KT-TUONG")
        || u.contains("CAT")
}

fn is_door_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("CUA") || u.contains("DOOR") || u.contains("WIN") || u.contains("GLAZ")
}

fn is_furniture_or_fixture_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("VAT DUNG")
        || u.contains("VATDUNG")
        || u.contains("FURN")
        || u.contains("NOI THAT")
        || u.contains("NOITHAT")
        || u.contains("THIET BI")
        || u.contains("SANITARY")
        || u.contains("EQUIP")
        || u.contains("TBVS")
        || u.contains("THAY")
        || u.contains("BEP")
        || u.contains("KITCHEN")
        || u.contains("NTBI")
}

fn is_greenery_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("CAY") || u.contains("TREE") || u.contains("LAND") || u.contains("PLANT")
}

fn bounds_center(b: &BoundingBox3D) -> Point3D {
    Point3D::new(
        0.5 * (b.min.x + b.max.x),
        0.5 * (b.min.y + b.max.y),
        0.5 * (b.min.z + b.max.z),
    )
}

fn entity_bounds_mm(ent: &CadEntity, to_mm: f64) -> Option<BoundingBox3D> {
    let b = ent.bounds.or_else(|| compute_bounds(&ent.geometry))?;
    Some(BoundingBox3D {
        min: Point3D::new(b.min.x * to_mm, b.min.y * to_mm, b.min.z * to_mm),
        max: Point3D::new(b.max.x * to_mm, b.max.y * to_mm, b.max.z * to_mm),
    })
}

fn make_provenance(ent: &CadEntity, block_name: Option<String>) -> ProvenanceRef {
    ProvenanceRef {
        handle: ent.handle.clone(),
        source_entity_handle: ent.source_entity_handle.clone(),
        block_name: block_name.or_else(|| ent.parent_block_name.clone()),
        block_instance_path: ent.block_instance_path.clone(),
        layer: ent.layer.clone(),
        is_from_xref: ent.is_from_xref,
    }
}

/// Extract parallel segments inside a collection of entities and check for uniform staircase tread spacing.
fn detect_staircase_signature(children: &[&CadEntity], to_mm: f64) -> Option<(usize, f64)> {
    // Collect segments of length 600..2200 mm grouped by orientation (horizontal vs vertical)
    let mut horiz_ys: Vec<f64> = Vec::new();
    let mut vert_xs: Vec<f64> = Vec::new();

    let mut push_seg = |a: Point3D, b: Point3D| {
        let ax = a.x * to_mm;
        let ay = a.y * to_mm;
        let bx = b.x * to_mm;
        let by = b.y * to_mm;
        let dx = (bx - ax).abs();
        let dy = (by - ay).abs();
        let len = dx.hypot(dy);
        if !(600.0..=2200.0).contains(&len) {
            return;
        }
        if dy <= 20.0 && dx >= 600.0 {
            horiz_ys.push(0.5 * (ay + by));
        } else if dx <= 20.0 && dy >= 600.0 {
            vert_xs.push(0.5 * (ax + bx));
        }
    };

    for ch in children {
        match &ch.geometry {
            EntityGeometry::Line { start, end } => push_seg(*start, *end),
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
            } => {
                let n = vertices.len();
                let segs = if *closed && n >= 2 {
                    n
                } else {
                    n.saturating_sub(1)
                };
                for i in 0..segs {
                    let va = &vertices[i];
                    let vb = &vertices[(i + 1) % n];
                    push_seg(
                        Point3D::new(va.x, va.y, *elevation),
                        Point3D::new(vb.x, vb.y, *elevation),
                    );
                }
            }
            _ => {}
        }
    }

    let check_axis = |vals: &mut Vec<f64>| -> Option<(usize, f64)> {
        if vals.len() < 5 {
            return None;
        }
        vals.sort_by(|a, b| a.total_cmp(b));
        // Deduplicate nearly identical tread coordinates (within 40 mm)
        let mut uniq: Vec<f64> = Vec::new();
        for &v in vals.iter() {
            if uniq.last().is_none_or(|&prev| (v - prev).abs() > 40.0) {
                uniq.push(v);
            }
        }
        if uniq.len() < 5 {
            return None;
        }
        let mut tread_steps: Vec<f64> = uniq
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&d| (180.0..=360.0).contains(&d))
            .collect();
        if tread_steps.len() >= 4 {
            tread_steps.sort_by(|a, b| a.total_cmp(b));
            let med = tread_steps[tread_steps.len() / 2];
            return Some((tread_steps.len() + 1, med));
        }
        None
    };

    check_axis(&mut vert_xs).or_else(|| check_axis(&mut horiz_ys))
}

/// Inspect expanded child entities of a BlockReference for geometric signatures.
#[derive(Default)]
struct BlockGeoProfile {
    total_children: usize,
    line_count: usize,
    arc_count: usize,
    ellipse_count: usize,
    bulged_poly_count: usize,
    solid_or_hatch_count: usize,
    swing_arcs_500_1300: Vec<f64>,
    burner_circles_35_165: usize,
    small_drain_circles_12_65: usize,
    drum_circles_160_280: usize,
    bowl_arcs_or_ellipses_90_300: usize,
    closed_rect_count: usize,
    pillow_rect_count: usize,
    chair_rect_count: usize,
    stair_treads: Option<(usize, f64)>,
}

fn analyze_block_children(children: &[&CadEntity], to_mm: f64) -> BlockGeoProfile {
    let mut prof = BlockGeoProfile {
        total_children: children.len(),
        stair_treads: detect_staircase_signature(children, to_mm),
        ..Default::default()
    };

    for ch in children {
        match &ch.geometry {
            EntityGeometry::Line { .. } => {
                prof.line_count += 1;
            }
            EntityGeometry::Solid { .. } | EntityGeometry::Hatch { .. } => {
                prof.solid_or_hatch_count += 1;
            }
            EntityGeometry::Arc {
                radius,
                start_angle_rad,
                end_angle_rad,
                ..
            } => {
                prof.arc_count += 1;
                let r_mm = *radius * to_mm;
                let sweep_deg = arc_sweep_angle(*start_angle_rad, *end_angle_rad).to_degrees();
                if (480.0..=1350.0).contains(&r_mm) && (55.0..=125.0).contains(&sweep_deg) {
                    prof.swing_arcs_500_1300.push(r_mm);
                } else if (90.0..=300.0).contains(&r_mm) {
                    prof.bowl_arcs_or_ellipses_90_300 += 1;
                }
            }
            EntityGeometry::Circle { radius, .. } => {
                let r_mm = *radius * to_mm;
                if (35.0..=165.0).contains(&r_mm) {
                    prof.burner_circles_35_165 += 1;
                }
                if (12.0..=65.0).contains(&r_mm) {
                    prof.small_drain_circles_12_65 += 1;
                }
                if (160.0..=280.0).contains(&r_mm) {
                    prof.drum_circles_160_280 += 1;
                }
            }
            EntityGeometry::Ellipse { major_axis, .. } => {
                prof.ellipse_count += 1;
                let a_mm = major_axis.x.hypot(major_axis.y) * to_mm;
                if (90.0..=350.0).contains(&a_mm) {
                    prof.bowl_arcs_or_ellipses_90_300 += 1;
                }
                if (35.0..=165.0).contains(&a_mm) {
                    prof.burner_circles_35_165 += 1;
                }
            }
            EntityGeometry::Polyline {
                vertices, closed, ..
            } => {
                let has_bulge = vertices.iter().any(|v| v.bulge.abs() > 0.15);
                if has_bulge {
                    prof.bulged_poly_count += 1;
                }
                if let Some(bb) = compute_bounds(&ch.geometry) {
                    let w = (bb.max.x - bb.min.x) * to_mm;
                    let h = (bb.max.y - bb.min.y) * to_mm;
                    let min_s = w.min(h);
                    let max_s = w.max(h);
                    if has_bulge && (180.0..=620.0).contains(&max_s) {
                        prof.bowl_arcs_or_ellipses_90_300 += 1;
                    }
                    if (*closed || vertices.len() >= 4) && min_s >= 80.0 {
                        prof.closed_rect_count += 1;
                        if (220.0..=480.0).contains(&min_s) && (320.0..=760.0).contains(&max_s) {
                            prof.pillow_rect_count += 1;
                        }
                        if (300.0..=580.0).contains(&min_s) && (320.0..=600.0).contains(&max_s) {
                            prof.chair_rect_count += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    prof
}

fn children_union_bounds_mm(children: &[&CadEntity], to_mm: f64) -> Option<BoundingBox3D> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut min_z = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    for ch in children {
        if let Some(b) = entity_bounds_mm(ch, to_mm) {
            min_x = min_x.min(b.min.x);
            min_y = min_y.min(b.min.y);
            min_z = min_z.min(b.min.z);
            max_x = max_x.max(b.max.x);
            max_y = max_y.max(b.max.y);
            max_z = max_z.max(b.max.z);
        }
    }
    if min_x.is_finite() {
        Some(BoundingBox3D {
            min: Point3D::new(min_x, min_y, min_z),
            max: Point3D::new(max_x, max_y, max_z),
        })
    } else {
        None
    }
}

/// Extract columns, walls, doors/windows, fixtures/furniture, and (in Pass A) room label hints.
pub fn extract_elements(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    opts: &RecognitionOptions,
) -> ExtractedElements {
    let mut out = ExtractedElements::default();
    let to_mm = opts.units.to_mm_factor();

    let scope_mm = opts.scope_window.map(|w| BoundingBox3D {
        min: Point3D::new(w.min.x * to_mm, w.min.y * to_mm, w.min.z * to_mm),
        max: Point3D::new(w.max.x * to_mm, w.max.y * to_mm, w.max.z * to_mm),
    });
    let scope_span = scope_mm.map(|w| (w.max.x - w.min.x, w.max.y - w.min.y));

    // Group expanded child entities by outermost parent BlockReference handle (`block_instance_path[0]`)
    let mut children_by_root: HashMap<String, Vec<&CadEntity>> = HashMap::new();
    for ch in expanded_entities {
        if let Some(root_h) = ch.block_instance_path.first() {
            children_by_root
                .entry(root_h.to_uppercase())
                .or_default()
                .push(ch);
        }
    }

    // Track which root block handles were already present in `top_entities`
    let mut seen_top_block_handles: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for ent in top_entities {
        if matches!(ent.geometry, EntityGeometry::BlockReference { .. }) {
            seen_top_block_handles.insert(ent.handle.to_uppercase());
        }
    }

    // Synthesize BlockReference descriptors for blocks whose children appeared in `expanded_entities`
    // inside the scope window even when AutoCAD omitted or mis-bounded the top-level BlockReference
    // (common with ellipse/spline-only anonymous blocks like *U17 toilets!).
    let mut synthetic_blocks: Vec<CadEntity> = Vec::new();
    let mut missing_roots: Vec<String> = children_by_root
        .keys()
        .filter(|h| !seen_top_block_handles.contains(*h))
        .cloned()
        .collect();
    missing_roots.sort();
    for root_h in missing_roots {
        let kids = &children_by_root[&root_h];
        if kids.is_empty() {
            continue;
        }
        let Some(cbb_mm) = children_union_bounds_mm(kids, to_mm) else {
            continue;
        };
        let bname = kids
            .iter()
            .find_map(|k| k.block_name_path.first().cloned())
            .or_else(|| kids.iter().find_map(|k| k.parent_block_name.clone()))
            .unwrap_or_else(|| "SYNTH_BLK".into());
        // Majority child layer (prefer non-"0" layer if available)
        let layer = kids
            .iter()
            .find(|k| k.layer != "0")
            .map(|k| k.layer.clone())
            .unwrap_or_else(|| kids[0].layer.clone());
        let inv = if to_mm.abs() > 1e-9 { 1.0 / to_mm } else { 1.0 };
        let bb_native = BoundingBox3D {
            min: Point3D::new(cbb_mm.min.x * inv, cbb_mm.min.y * inv, cbb_mm.min.z * inv),
            max: Point3D::new(cbb_mm.max.x * inv, cbb_mm.max.y * inv, cbb_mm.max.z * inv),
        };
        let ctr_native = bounds_center(&bb_native);
        synthetic_blocks.push(CadEntity {
            handle: root_h.clone(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: project_schema::EntityKind::BlockReference,
            layer,
            color_index: None,
            linetype: None,
            lineweight: None,
            space: kids[0].space,
            is_from_xref: kids[0].is_from_xref,
            is_on_locked_layer: kids[0].is_on_locked_layer,
            bounds: Some(bb_native),
            geometry: EntityGeometry::BlockReference {
                block_name: bname,
                insertion: ctr_native,
                scale: Point3D::new(1.0, 1.0, 1.0),
                rotation_rad: 0.0,
                attributes: std::collections::BTreeMap::new(),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![root_h],
            block_name_path: vec![],
            block_depth: None,
            metadata: std::collections::BTreeMap::new(),
        });
    }

    let mut col_idx = 0usize;
    let mut wall_idx = 0usize;
    let mut open_idx = 0usize;
    let mut fix_idx = 0usize;

    // Track standalone text labels (Pass A only; already stripped in Pass B) + all blocks (top + synthesized)
    for ent in top_entities.iter().chain(synthetic_blocks.iter()) {
        if is_title_or_grid_layer(&ent.layer) {
            continue;
        }
        if let Some(bb) = entity_bounds_mm(ent, to_mm) {
            if let Some(sw) = scope_mm {
                if !bb.intersects_2d(&sw) {
                    continue;
                }
            }
            if let Some((sw_x, sw_y)) = scope_span {
                if (bb.max.x - bb.min.x) > sw_x * 1.15 || (bb.max.y - bb.min.y) > sw_y * 1.15 {
                    continue; // Skip giant titleblock / full-sheet overlays
                }
            }

            match &ent.geometry {
                EntityGeometry::Text {
                    content,
                    plain_text,
                    position,
                    ..
                } => {
                    let txt = plain_text
                        .as_deref()
                        .unwrap_or(content.as_str())
                        .trim()
                        .to_string();
                    if !txt.is_empty() {
                        out.room_labels.push(RoomLabelHint {
                            text: txt,
                            position: Point3D::new(
                                position.x * to_mm,
                                position.y * to_mm,
                                position.z * to_mm,
                            ),
                            handle: ent.handle.clone(),
                            layer: ent.layer.clone(),
                            from_block_attribute: false,
                        });
                    }
                }
                EntityGeometry::MLeader {
                    text,
                    plain_text,
                    text_position,
                    ..
                } => {
                    let txt = plain_text
                        .as_deref()
                        .unwrap_or(text.as_str())
                        .trim()
                        .to_string();
                    if !txt.is_empty() {
                        let p = text_position.unwrap_or_else(|| bounds_center(&bb));
                        out.room_labels.push(RoomLabelHint {
                            text: txt,
                            position: Point3D::new(p.x * to_mm, p.y * to_mm, p.z * to_mm),
                            handle: ent.handle.clone(),
                            layer: ent.layer.clone(),
                            from_block_attribute: false,
                        });
                    }
                }
                EntityGeometry::BlockReference {
                    block_name,
                    attributes,
                    ..
                } => {
                    let w = bb.max.x - bb.min.x;
                    let h = bb.max.y - bb.min.y;
                    let min_s = w.min(h);
                    let max_s = w.max(h);
                    let ctr = bounds_center(&bb);
                    let blk_u = upper_ascii(block_name);

                    // 1. Check if this BlockReference is a room-label / elevation tag block
                    // (e.g. *U49 with attributes {"P.": "P.", "WATER": "KHÁCH"})
                    let mut tag_texts = Vec::new();
                    for (k, v) in attributes {
                        let ku = upper_ascii(k);
                        let vt = v.trim();
                        if vt.is_empty()
                            || vt.starts_with("%%")
                            || vt.eq_ignore_ascii_case("N1")
                            || vt.eq_ignore_ascii_case("P.")
                            || vt.starts_with('+')
                            || vt.starts_with('-')
                        {
                            continue;
                        }
                        if ku == "WATER"
                            || ku.contains("ROOM")
                            || ku.contains("TEN")
                            || ku.contains("NAME")
                            || is_annotation_layer(&ent.layer)
                        {
                            tag_texts.push(vt.to_string());
                        }
                    }
                    if !tag_texts.is_empty() {
                        let joined = tag_texts.join(" ");
                        let prefix = if attributes
                            .get("P.")
                            .is_some_and(|v| v.trim().eq_ignore_ascii_case("P."))
                            && !upper_ascii(&joined).starts_with("P.")
                            && !upper_ascii(&joined).starts_with("SÂN")
                            && !upper_ascii(&joined).starts_with("SẢNH")
                        {
                            format!("P. {joined}")
                        } else {
                            joined
                        };
                        out.room_labels.push(RoomLabelHint {
                            text: prefix,
                            position: ctr,
                            handle: ent.handle.clone(),
                            layer: ent.layer.clone(),
                            from_block_attribute: true,
                        });
                        continue; // Annotation tag block, not physical fixture
                    }
                    // Skip blinded annotation tag blocks (small rectangular tags on annotation layers)
                    if is_annotation_layer(&ent.layer) && max_s <= 1500.0 && min_s <= 550.0 {
                        continue;
                    }

                    let children = children_by_root
                        .get(&ent.handle.to_uppercase())
                        .map(|v| v.as_slice())
                        .unwrap_or(&[]);
                    let prof = analyze_block_children(children, to_mm);
                    let anon = is_anonymous_or_meaningless_name(block_name);

                    // Prefer tighter union-of-children WCS bbox when the block has >= 3 real primitives
                    // (eliminates inflated AutoCAD block extents on fixtures like *U8 without shrinking minimal blocks).
                    let bb = if children.len() >= 3 {
                        if let Some(cbb) = children_union_bounds_mm(children, to_mm) {
                            let cw = cbb.max.x - cbb.min.x;
                            let ch = cbb.max.y - cbb.min.y;
                            if cw >= 250.0 && ch >= 250.0 && cw <= w * 1.05 && ch <= h * 1.05 {
                                cbb
                            } else {
                                bb
                            }
                        } else {
                            bb
                        }
                    } else {
                        bb
                    };
                    let w = bb.max.x - bb.min.x;
                    let h = bb.max.y - bb.min.y;
                    let min_s = w.min(h);
                    let max_s = w.max(h);
                    let ctr = bounds_center(&bb);

                    // 2. Structural Column detection (works on anonymous blocks like *U12, rejects organic bushes/shrubs!)
                    let aspect = if min_s > 1e-3 { max_s / min_s } else { 99.0 };
                    let is_col_geom = (150.0..=750.0).contains(&min_s)
                        && (150.0..=850.0).contains(&max_s)
                        && aspect <= 2.5
                        && prof.swing_arcs_500_1300.is_empty()
                        && prof.total_children <= 6
                        && prof.arc_count <= 2
                        && prof.ellipse_count == 0
                        && prof.bulged_poly_count == 0
                        && (prof.solid_or_hatch_count >= 1
                            || (prof.closed_rect_count >= 1 && prof.total_children <= 4))
                        && !is_door_layer(&ent.layer)
                        && !is_furniture_or_fixture_layer(&ent.layer)
                        && !is_greenery_layer(&ent.layer);
                    if is_col_geom {
                        col_idx += 1;
                        out.columns.push(RecognizedColumn {
                            column_id: format!("COL-{col_idx:02}"),
                            center: ctr,
                            bounds: bb,
                            width_mm: w,
                            depth_mm: h,
                            area_m2: (w * h) / 1_000_000.0,
                            evidence: vec![format!(
                                "Square/rectangular solid/closed block {:.0}x{:.0} mm (children={}, solid/hatch={})",
                                w, h, prof.total_children, prof.solid_or_hatch_count
                            )],
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: 0.90,
                        });
                        continue;
                    }

                    // 3. Door & Window Opening detection (geometry-first swing arc OR door/window layer)
                    if !prof.swing_arcs_500_1300.is_empty()
                        || (is_door_layer(&ent.layer) && max_s >= 450.0 && max_s <= 5000.0)
                    {
                        open_idx += 1;
                        let (kind, open_w, open_d, conf, mut ev, mut unc) =
                            if prof.swing_arcs_500_1300.len() >= 2 {
                                let sum_r: f64 = prof.swing_arcs_500_1300.iter().take(2).sum();
                                (
                                    OpeningKind::DoubleSwingDoor,
                                    max_s.max(sum_r),
                                    min_s,
                                    0.92,
                                    vec![format!(
                                        "Geometric signature: 2 swing arcs (radii ~{:.0} mm), span {:.0}x{:.0} mm",
                                        prof.swing_arcs_500_1300[0], w, h
                                    )],
                                    vec![],
                                )
                            } else if prof.swing_arcs_500_1300.len() == 1 {
                                let r = prof.swing_arcs_500_1300[0];
                                (
                                    OpeningKind::SingleSwingDoor,
                                    max_s.max(r),
                                    min_s,
                                    0.93,
                                    vec![format!(
                                        "Geometric signature: 1 swing arc (r={:.0} mm), box {:.0}x{:.0} mm",
                                        r, w, h
                                    )],
                                    vec![],
                                )
                            } else if upper_ascii(&ent.layer).contains("WIN")
                                || blk_u.contains("WIN")
                                || blk_u.contains("CS")
                                || (min_s <= 260.0 && max_s >= 600.0)
                            {
                                (
                                    OpeningKind::Window,
                                    max_s,
                                    min_s,
                                    0.78,
                                    vec![format!(
                                        "Thin opening on door/window layer ({:.0}x{:.0} mm, no swing arc)",
                                        w, h
                                    )],
                                    vec!["Xác nhận cao độ bậu cửa sổ và chiều cao ô cửa.".into()],
                                )
                            } else {
                                (
                                    OpeningKind::SlidingOrFoldingDoor,
                                    max_s,
                                    min_s,
                                    0.84,
                                    vec![format!(
                                        "Wide multi-panel/sliding door on layer '{}' ({:.0}x{:.0} mm)",
                                        ent.layer, w, h
                                    )],
                                    vec!["Chưa có thông số chiều cao cửa — cần kiểm tra bảng thống kê cửa.".into()],
                                )
                            };
                        if !anon {
                            ev.push(format!("Block name: '{block_name}'"));
                        } else {
                            ev.push(format!("Anonymous block '{block_name}' classified from geometry/layer"));
                        }
                        if unc.is_empty() {
                            unc.push("Thiếu chiều cao cửa (không thể hiện trên mặt bằng 2D).".into());
                        }
                        out.openings.push(RecognizedOpening {
                            opening_id: format!("OP-{open_idx:02}"),
                            opening_kind: kind,
                            center: ctr,
                            bounds: bb,
                            width_mm: open_w,
                            depth_mm: open_d,
                            adjacent_space_ids: vec![],
                            block_name: Some(block_name.clone()),
                            attributes: attributes.clone(),
                            evidence: ev,
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: conf,
                            uncertainties: unc,
                        });
                        continue;
                    }

                    // 4. Furniture, Fixtures & Vertical Circulation (geometry signatures FIRST!)
                    if let Some((cat, label, basis, ev, conf)) =
                        classify_block_fixture(block_name, &ent.layer, w, h, &prof, anon)
                    {
                        fix_idx += 1;
                        out.fixtures.push(RecognizedFixture {
                            fixture_id: format!("FIX-{fix_idx:02}"),
                            category: cat,
                            label,
                            center: ctr,
                            bounds: bb,
                            width_mm: w,
                            depth_mm: h,
                            space_id: None,
                            detection_basis: basis,
                            evidence: ev,
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: conf,
                            needs_confirmation: conf < 0.75,
                        });
                    }
                }
                EntityGeometry::Polyline {
                    vertices,
                    closed,
                    elevation,
                } => {
                    let w = bb.max.x - bb.min.x;
                    let h = bb.max.y - bb.min.y;
                    let min_s = w.min(h);
                    let max_s = w.max(h);

                    // Collect wall & raw door/window frame segments for room flood-fill
                    if is_cut_wall_layer(&ent.layer) || is_door_layer(&ent.layer) {
                        let n = vertices.len();
                        let segs = if *closed && n >= 2 {
                            n
                        } else {
                            n.saturating_sub(1)
                        };
                        for i in 0..segs {
                            let va = &vertices[i];
                            let vb = &vertices[(i + 1) % n];
                            out.wall_segments.push((
                                Point3D::new(va.x * to_mm, va.y * to_mm, *elevation * to_mm),
                                Point3D::new(vb.x * to_mm, vb.y * to_mm, *elevation * to_mm),
                            ));
                        }
                    }
                    if is_cut_wall_layer(&ent.layer) {
                        // Also recognize closed rectangular column polylines (150..650 mm square/rect)
                        let aspect = if min_s > 1e-3 { max_s / min_s } else { 99.0 };
                        if *closed
                            && vertices.len() <= 5
                            && (150.0..=650.0).contains(&min_s)
                            && (150.0..=650.0).contains(&max_s)
                            && aspect <= 2.2
                        {
                            col_idx += 1;
                            out.columns.push(RecognizedColumn {
                                column_id: format!("COL-{col_idx:02}"),
                                center: bounds_center(&bb),
                                bounds: bb,
                                width_mm: w,
                                depth_mm: h,
                                area_m2: (w * h) / 1_000_000.0,
                                evidence: vec![format!(
                                    "Closed rectangular column polyline {:.0}x{:.0} mm on '{}'",
                                    w, h, ent.layer
                                )],
                                provenance: make_provenance(ent, None),
                                confidence: 0.84,
                            });
                            continue;
                        }
                        // Compute wall takeoff item for cut-wall polylines
                        if max_s >= 250.0 {
                            wall_idx += 1;
                            let area_m2 = entity_area(&ent.geometry)
                                .map(|a| a * to_mm * to_mm / 1_000_000.0)
                                .unwrap_or(0.0);
                            let thick = if *closed && area_m2 > 0.01 && max_s > 0.0 {
                                // Estimate average thickness for closed strip polygons; clamp to architectural wall range
                                let est = (area_m2 * 1_000_000.0) / (max_s.max(min_s));
                                if (80.0..=450.0).contains(&est) {
                                    est
                                } else {
                                    min_s.min(250.0)
                                }
                            } else {
                                min_s.clamp(100.0, 300.0)
                            };
                            out.walls.push(RecognizedWall {
                                wall_id: format!("WALL-{wall_idx:02}"),
                                bounds: bb,
                                length_mm: max_s,
                                thickness_mm: thick,
                                footprint_area_m2: area_m2,
                                height_mm: None,
                                volume_m3: None,
                                evidence: vec![format!(
                                    "Cut-wall polyline on '{}' (closed={}, verts={}, box={:.0}x{:.0} mm)",
                                    ent.layer, closed, vertices.len(), w, h
                                )],
                                provenance: make_provenance(ent, None),
                                confidence: 0.85,
                                uncertainties: vec![
                                    "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                        .into(),
                                ],
                            });
                        }
                    } else if is_furniture_or_fixture_layer(&ent.layer) {
                        // Exploded standalone furniture polylines (e.g. kitchen counter, TV console, dining table, cabinet)
                        if let Some((cat, label, ev, conf)) =
                            classify_exploded_furniture_polyline(&ent.layer, w, h)
                        {
                            fix_idx += 1;
                            out.fixtures.push(RecognizedFixture {
                                fixture_id: format!("FIX-{fix_idx:02}"),
                                category: cat,
                                label,
                                center: bounds_center(&bb),
                                bounds: bb,
                                width_mm: w,
                                depth_mm: h,
                                space_id: None,
                                detection_basis: "exploded_geometry".into(),
                                evidence: ev,
                                provenance: make_provenance(ent, None),
                                confidence: conf,
                                needs_confirmation: conf < 0.75,
                            });
                        }
                    }
                }
                EntityGeometry::Line { start, end } => {
                    if is_cut_wall_layer(&ent.layer) || is_door_layer(&ent.layer) {
                        let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                        let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                        if distance_2d(a, b) >= 50.0 {
                            out.wall_segments.push((a, b));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Post-pass: refine exploded furniture polylines using spatial proximity to geometric anchors
    // (e.g., an L-shaped/long counter polyline adjacent to a Cooktop/KitchenSink is a KitchenCounter!)
    let kitchen_anchors: Vec<Point3D> = out
        .fixtures
        .iter()
        .filter(|f| {
            matches!(
                f.category,
                FixtureCategory::Cooktop | FixtureCategory::KitchenSink
            )
        })
        .map(|f| f.center)
        .collect();
    let sofa_anchors: Vec<Point3D> = out
        .fixtures
        .iter()
        .filter(|f| f.category == FixtureCategory::SofaSet)
        .map(|f| f.center)
        .collect();

    for f in &mut out.fixtures {
        if f.detection_basis == "exploded_geometry" {
            let near_kitchen = kitchen_anchors
                .iter()
                .any(|&p| point_to_box_dist_2d(p, &f.bounds) <= 450.0);
            let near_sofa = sofa_anchors
                .iter()
                .any(|&p| point_to_box_dist_2d(p, &f.bounds) <= 2200.0);
            if near_kitchen && f.width_mm.max(f.depth_mm) >= 1400.0 {
                f.category = FixtureCategory::KitchenCounter;
                f.label = "Hệ tủ bếp (polyline)".into();
                f.confidence = 0.88;
                f.needs_confirmation = false;
                f.evidence
                    .push("Adjacent (<450 mm) to geometric Cooktop/KitchenSink anchor".into());
            } else if near_sofa
                && f.width_mm.min(f.depth_mm) <= 550.0
                && f.width_mm.max(f.depth_mm) >= 1800.0
            {
                f.category = FixtureCategory::TvUnit;
                f.label = "Kệ Tivi / Tủ thấp (polyline)".into();
                f.confidence = 0.80;
                f.needs_confirmation = false;
                f.evidence
                    .push("Opposite/adjacent (<2200 mm) to SofaSet seating group".into());
            }
        }
    }

    // Post-pass 2: if a Refrigerator candidate (`UnclassifiedFixture` ~600..900x600..900) sits within 900 mm of kitchen counter/sink/cooktop, classify it geometrically as Refrigerator!
    let kitchen_boxes: Vec<BoundingBox3D> = out
        .fixtures
        .iter()
        .filter(|f| {
            matches!(
                f.category,
                FixtureCategory::Cooktop
                    | FixtureCategory::KitchenSink
                    | FixtureCategory::KitchenCounter
            )
        })
        .map(|f| f.bounds)
        .collect();
    for f in &mut out.fixtures {
        if f.category == FixtureCategory::UnclassifiedFixture {
            let min_s = f.width_mm.min(f.depth_mm);
            let max_s = f.width_mm.max(f.depth_mm);
            let near_k = kitchen_boxes
                .iter()
                .any(|kb| box_to_box_dist_2d(&f.bounds, kb) <= 950.0);
            if near_k && (550.0..=950.0).contains(&min_s) && (550.0..=950.0).contains(&max_s) {
                f.category = FixtureCategory::Refrigerator;
                f.label = "Tủ lạnh (suy luận hình học + vị trí bếp)".into();
                f.confidence = 0.78;
                f.needs_confirmation = false;
                f.evidence.push(format!(
                    "Appliance-sized box ({:.0}x{:.0} mm) adjacent to kitchen counter/sink",
                    f.width_mm, f.depth_mm
                ));
            }
        }
    }

    // Also include staircase/elevator shaft outer walls in wall_segments if needed? No, stairs/elevators are inside circulation bay.
    // Sort deterministically by x, then y
    out.columns.sort_by(|a, b| {
        a.center
            .x
            .total_cmp(&b.center.x)
            .then_with(|| a.center.y.total_cmp(&b.center.y))
    });
    for (i, c) in out.columns.iter_mut().enumerate() {
        c.column_id = format!("COL-{:02}", i + 1);
    }
    out.openings.sort_by(|a, b| {
        a.center
            .x
            .total_cmp(&b.center.x)
            .then_with(|| a.center.y.total_cmp(&b.center.y))
    });
    for (i, o) in out.openings.iter_mut().enumerate() {
        o.opening_id = format!("OP-{:02}", i + 1);
    }
    out.fixtures.sort_by(|a, b| {
        a.center
            .x
            .total_cmp(&b.center.x)
            .then_with(|| a.center.y.total_cmp(&b.center.y))
    });
    for (i, f) in out.fixtures.iter_mut().enumerate() {
        f.fixture_id = format!("FIX-{:02}", i + 1);
    }

    out
}

fn classify_block_fixture(
    block_name: &str,
    layer: &str,
    w: f64,
    h: f64,
    prof: &BlockGeoProfile,
    anon: bool,
) -> Option<(FixtureCategory, String, String, Vec<String>, f64)> {
    let min_s = w.min(h);
    let max_s = w.max(h);
    let u = upper_ascii(block_name);

    // 1. Staircase (pure geometric parallel-tread signature — exclude furniture/sofa rug fringe!)
    if let Some((treads, step_mm)) = prof.stair_treads {
        if !upper_ascii(layer).contains("FURN")
            && !upper_ascii(layer).contains("NOI THAT")
            && !u.contains("SOFA")
            && !u.contains("SF")
        {
            let mut ev = vec![format!(
                "Geometric signature: {treads} parallel treads spaced ~{step_mm:.0} mm ({w:.0}x{h:.0} mm)"
            )];
            let basis = if !anon && (u.contains("THANG") || u.contains("STAIR")) {
                ev.push(format!("Block name matches stair: '{block_name}'"));
                "geometry_plus_name"
            } else {
                "geometry_signature"
            };
            return Some((
                FixtureCategory::Staircase,
                "Cầu thang bộ".into(),
                basis.into(),
                ev,
                0.94,
            ));
        }
    }

    // 2. Elevator shaft (square 1200..2500 mm shaft on cut-wall/structural layer with nested cabin)
    let aspect = if min_s > 1.0 { max_s / min_s } else { 99.0 };
    if (1200.0..=2500.0).contains(&min_s)
        && (1200.0..=2500.0).contains(&max_s)
        && aspect <= 1.35
        && (is_cut_wall_layer(layer) || u.contains("ELEV") || u.contains("LIFT") || u.contains("THANG MAY"))
        && prof.closed_rect_count >= 2
    {
        return Some((
            FixtureCategory::Elevator,
            "Thang máy".into(),
            "geometry_signature".into(),
            vec![format!(
                "Square shaft {:.0}x{:.0} mm on '{}' with {} nested shaft/cabin rectangles",
                w, h, layer, prof.closed_rect_count
            )],
            0.88,
        ));
    }

    // 3. Greenery / Tree / Indoor Landscape (high-density curved foliage OR organic shrub cluster OR greenery layer)
    if is_greenery_layer(layer)
        || u.contains("TREE")
        || u.contains("CAY")
        || u.contains("NUOC")
        || (prof.total_children >= 30 && min_s >= 300.0 && max_s <= 1800.0 && aspect <= 1.6 && !is_furniture_or_fixture_layer(layer))
        || (prof.total_children >= 10
            && (300.0..=1200.0).contains(&min_s)
            && (300.0..=1200.0).contains(&max_s)
            && aspect <= 1.35
            && !is_furniture_or_fixture_layer(layer)
            && prof.solid_or_hatch_count == 0)
    {
        let basis = if is_greenery_layer(layer) || (!anon && (u.contains("TREE") || u.contains("CAY"))) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::GreeneryOrCourt,
            "Cây xanh / Tiểu cảnh".into(),
            basis.into(),
            vec![format!(
                "Foliage/landscape block '{block_name}' ({w:.0}x{h:.0} mm, children={})",
                prof.total_children
            )],
            0.86,
        ));
    }

    // 4. Cooktop / Stove (2+ burner circles 35..165 mm inside 500..1050 x 350..620 mm)
    if (500.0..=1050.0).contains(&max_s)
        && (320.0..=650.0).contains(&min_s)
        && prof.burner_circles_35_165 >= 2
    {
        return Some((
            FixtureCategory::Cooktop,
            "Bếp nấu".into(),
            "geometry_signature".into(),
            vec![format!(
                "Geometric signature: {} burner circles (r=35..165 mm) in {:.0}x{:.0} mm fixture",
                prof.burner_circles_35_165, w, h
            )],
            0.92,
        ));
    }

    // 5. Kitchen Sink (650..1250 x 360..620 mm with drain circle(s) or basin rectangles)
    if (650.0..=1250.0).contains(&max_s)
        && (350.0..=620.0).contains(&min_s)
        && (prof.small_drain_circles_12_65 >= 1 || (!anon && (u.contains("SINK") || u.contains("CHAU"))))
    {
        let basis = if !anon && u.contains("SINK") {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::KitchenSink,
            "Chậu rửa bếp".into(),
            basis.into(),
            vec![format!(
                "Kitchen sink {:.0}x{:.0} mm (drain_circles={}, basins={})",
                w, h, prof.small_drain_circles_12_65, prof.closed_rect_count
            )],
            0.90,
        ));
    }

    // 6. Sanitary WC fixtures (Toilet / Lavabo / Shower / Combined WC set — works on anonymous *U17 & *U8!)
    let sanitary_name = !anon
        && (u.contains("WC")
            || u.contains("TOILET")
            || u.contains("BON CAU")
            || u.contains("BAN CAU")
            || u.contains("LAVABO")
            || u.contains("BASIN")
            || u.contains("VS")
            || u.contains("VTT")
            || u.contains("SHOWER"));
    let sanitary_geom = (280.0..=1150.0).contains(&max_s)
        && (260.0..=1050.0).contains(&min_s)
        && (prof.bowl_arcs_or_ellipses_90_300 >= 1
            || prof.ellipse_count >= 4
            || prof.arc_count >= 6
            || (is_furniture_or_fixture_layer(layer)
                && prof.small_drain_circles_12_65 >= 1
                && prof.total_children >= 6));
    if sanitary_name || (sanitary_geom && is_furniture_or_fixture_layer(layer)) {
        let (cat, lbl) = if u.contains("VTT") || u.contains("SHOWER") || max_s <= 400.0 {
            (FixtureCategory::ShowerOrBathtub, "Vòi sen / Thiết bị tắm")
        } else if u.contains("LAVABO")
            || u.contains("BASIN")
            || (max_s <= 660.0 && min_s <= 520.0 && prof.ellipse_count < 6 && prof.arc_count < 12)
        {
            (FixtureCategory::Lavabo, "Lavabo rửa mặt")
        } else if max_s >= 720.0 && min_s >= 650.0 && prof.bowl_arcs_or_ellipses_90_300 >= 2 {
            (FixtureCategory::SanitarySet, "Thiết bị vệ sinh (Bàn cầu / Lavabo)")
        } else {
            (FixtureCategory::Toilet, "Bàn cầu WC")
        };
        let basis = if sanitary_name {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            cat,
            lbl.into(),
            basis.into(),
            vec![format!(
                "Sanitary curve/bowl signature ({:.0}x{:.0} mm, bowl_curves={}, drains={}, children={})",
                w, h, prof.bowl_arcs_or_ellipses_90_300, prof.small_drain_circles_12_65, prof.total_children
            )],
            0.88,
        ));
    }

    // 7. Washing Machine (520..720 square with circular drum)
    if (500.0..=750.0).contains(&min_s)
        && (500.0..=750.0).contains(&max_s)
        && (prof.drum_circles_160_280 >= 1 || (!anon && (u.contains("GIAT") || u.contains("WASH"))))
    {
        return Some((
            FixtureCategory::WashingMachine,
            "Máy giặt".into(),
            "geometry_signature".into(),
            vec![format!("Square appliance {:.0}x{:.0} mm with drum circle", w, h)],
            0.86,
        ));
    }

    // 8. Bed (1150..2350 x 1750..2450 with pillow rectangles or name — never misclassify door blocks!)
    let is_door_named = !anon && (u.contains("CUA") || u.contains("DOOR") || u.contains("SLID") || u.contains("TRUOT"));
    if !is_door_named
        && (1150.0..=2350.0).contains(&min_s)
        && (1750.0..=2450.0).contains(&max_s)
        && (prof.pillow_rect_count >= 2
            || (!anon && (u.contains("GIUONG") || u.contains("BED")))
            || (is_furniture_or_fixture_layer(layer) && prof.closed_rect_count >= 2 && prof.chair_rect_count < 4 && !u.contains("BANAN") && !u.contains("SOFA")))
    {
        let basis = if !anon && (u.contains("GIUONG") || u.contains("BED")) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::Bed,
            "Giường ngủ".into(),
            basis.into(),
            vec![format!(
                "Bed footprint {:.0}x{:.0} mm (pillow_rects={}, closed_rects={})",
                w, h, prof.pillow_rect_count, prof.closed_rect_count
            )],
            0.91,
        ));
    }

    // 9. Dining Table + Chairs Set (check BEFORE SofaSet so dining tables with curved chairs aren't grabbed by Sofa!)
    if (!anon && (u.contains("BANGHE") || u.contains("BANAN") || u.contains("BAN AN") || u.contains("DINING")))
        || (is_furniture_or_fixture_layer(layer)
            && (1400.0..=3000.0).contains(&max_s)
            && (1100.0..=2400.0).contains(&min_s)
            && (prof.chair_rect_count >= 4 || (prof.line_count >= 24 && prof.arc_count <= 4)))
    {
        let basis = if !anon && (u.contains("BANGHE") || u.contains("BANAN") || u.contains("DINING")) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::DiningSet,
            "Bộ bàn ghế ăn".into(),
            basis.into(),
            vec![format!(
                "Dining table + chairs {:.0}x{:.0} mm (chair_rects={}, lines={})",
                w, h, prof.chair_rect_count, prof.line_count
            )],
            0.90,
        ));
    }

    // 10. Sofa / Lounge Set (1800..4200 x 1200..2800 seating cluster — geometry-first even when block name stripped!)
    if (!anon && (u.contains("SALOON") || u.contains("SOFA") || u.contains("LOUNGE") || u == "SF3" || u.starts_with("SF")))
        || (is_furniture_or_fixture_layer(layer)
            && (2200.0..=4200.0).contains(&max_s)
            && (1200.0..=2800.0).contains(&min_s)
            && ((prof.closed_rect_count >= 3 && prof.chair_rect_count < 4)
                || (prof.line_count >= 40 && prof.arc_count >= 8)))
    {
        let basis = if !anon && (u.contains("SALOON") || u.contains("SOFA") || u.starts_with("SF")) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::SofaSet,
            "Bộ Sofa phòng khách".into(),
            basis.into(),
            vec![format!(
                "Lounge seating group {:.0}x{:.0} mm (lines={}, arcs={}, children={})",
                w, h, prof.line_count, prof.arc_count, prof.total_children
            )],
            0.90,
        ));
    }

    // 11. TV Wall Unit / Screen
    if (!anon && (u.contains("TIVI") || u.contains("TV")))
        || (is_furniture_or_fixture_layer(layer) && (800.0..=1800.0).contains(&max_s) && (30.0..=180.0).contains(&min_s))
    {
        let basis = if !anon && (u.contains("TIVI") || u.contains("TV")) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::TvUnit,
            "Tivi treo tường".into(),
            basis.into(),
            vec![format!("Thin display profile {:.0}x{:.0} mm", w, h)],
            0.86,
        ));
    }

    // 12. Wardrobe / Closet (e.g. moc ao, tu ao)
    if !anon && (u.contains("MOC AO") || u.contains("TU AO") || u.contains("WARDROBE") || u.contains("CLOSET")) {
        return Some((
            FixtureCategory::WardrobeOrCabinet,
            "Tủ quần áo".into(),
            "geometry_plus_name".into(),
            vec![format!("Wardrobe/hanger block '{block_name}' ({w:.0}x{h:.0} mm)")],
            0.86,
        ));
    }

    // 13. Fallback for unclassified physical fixture blocks on furniture/fixture layers (e.g., anonymous fridge A$C62765E2F)
    if is_furniture_or_fixture_layer(layer) && max_s >= 400.0 && max_s <= 3500.0 && min_s >= 250.0 {
        return Some((
            FixtureCategory::UnclassifiedFixture,
            format!("Vật dụng chưa phân loại ({:.0}x{:.0} mm)", w, h),
            "geometry_signature".into(),
            vec![format!(
                "Block '{block_name}' on '{layer}' ({w:.0}x{h:.0} mm, children={}) — cần xác nhận công năng",
                prof.total_children
            )],
            0.50,
        ));
    }

    None
}

fn classify_exploded_furniture_polyline(
    layer: &str,
    w: f64,
    h: f64,
) -> Option<(FixtureCategory, String, Vec<String>, f64)> {
    let min_s = w.min(h);
    let max_s = w.max(h);
    let u = upper_ascii(layer);
    // Ignore thin decorative borders and giant room outlines
    if min_s < 320.0 || max_s < 850.0 || max_s > 4500.0 || (w > 4000.0 && h > 1500.0) {
        return None;
    }
    if u.contains("VAT DUNG CD") && max_s >= 1500.0 && min_s >= 500.0 {
        return Some((
            FixtureCategory::KitchenCounter,
            "Hệ tủ cố định / Bếp (polyline)".into(),
            vec![format!(
                "Fixed-fixture polyline on '{layer}' ({w:.0}x{h:.0} mm)"
            )],
            0.78,
        ));
    }
    if u.contains("VAT DUNG") && (350.0..=550.0).contains(&min_s) && (900.0..=4200.0).contains(&max_s) {
        return Some((
            FixtureCategory::WardrobeOrCabinet,
            format!("Tủ / Kệ nội thất ({:.0}x{:.0} mm)", w, h),
            vec![format!("Exploded cabinet/console polyline on '{layer}' ({w:.0}x{h:.0} mm)")],
            0.68,
        ));
    }
    None
}

pub fn point_to_box_dist_2d(p: Point3D, b: &BoundingBox3D) -> f64 {
    let cx = p.x.clamp(b.min.x, b.max.x);
    let cy = p.y.clamp(b.min.y, b.max.y);
    (p.x - cx).hypot(p.y - cy)
}

pub fn box_to_box_dist_2d(a: &BoundingBox3D, b: &BoundingBox3D) -> f64 {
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
    dx.hypot(dy)
}
