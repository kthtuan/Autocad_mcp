use crate::model::{
    FixtureCategory, MeasurementKind, OpeningKind, ProvenanceRef, RecognitionOptions,
    RecognizedColumn, RecognizedFixture, RecognizedOpening, RecognizedWall,
};
use geometry_core::{arc_sweep_angle, compute_bounds, distance_2d, entity_area};
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, Point3D};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct ExtractedElements {
    pub columns: Vec<RecognizedColumn>,
    pub walls: Vec<RecognizedWall>,
    pub openings: Vec<RecognizedOpening>,
    pub fixtures: Vec<RecognizedFixture>,
    pub wall_segments: Vec<(Point3D, Point3D)>,
    pub thin_partition_segments: Vec<(Point3D, Point3D)>,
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
    // IMPORTANT: Never match "NETTHAY" / "NET THAY" (Vietnamese "nét thấy" = visible architectural walls/parapets/glass)!
    if u.contains("NETTHAY") || u.contains("NET THAY") {
        return false;
    }
    u.contains("VAT DUNG")
        || u.contains("VATDUNG")
        || u.contains("FURN")
        || u.contains("NOI THAT")
        || u.contains("NOITHAT")
        || u.contains("THIET BI")
        || u.contains("SANITARY")
        || u.contains("EQUIP")
        || u.contains("TBVS")
        || u.contains("BEP")
        || u.contains("KITCHEN")
        || u.contains("NTBI")
}

fn is_visible_or_glazing_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    is_door_layer(layer)
        || u.contains("KINH")
        || u.contains("GLASS")
        || u.contains("LAYER5")
        || u.contains("CHITIET")
}

fn is_greenery_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("CAY") || u.contains("TREE") || u.contains("LAND") || u.contains("PLANT")
}

fn is_non_structural_overlay_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    is_title_or_grid_layer(layer)
        || is_annotation_layer(layer)
        || is_furniture_or_fixture_layer(layer)
        || is_greenery_layer(layer)
        || u.contains("DEN")
        || u.contains("LIGHT")
        || u.contains("ELEC")
        || u.contains("E0-")
        || u.contains("ME-")
        || u.contains("HATCH")
        || u.contains("GACH")
        || u.contains("TILE")
        || u.contains("NETMANH")
        || u.contains("NET MANH")
        || u.contains("NET DUT")
        || u.contains("NETDUT")
        || u.contains("HIDDEN")
}

/// True oriented dimensions of an entity or block in millimeters along its local principal axes,
/// eliminating world-axis AABB distortion on rotated components (e.g. 45° doors/walls/columns).
#[derive(Debug, Clone, Copy)]
struct OrientedBox2D {
    long_mm: f64,
    short_mm: f64,
    axis_angle_rad: f64,
    centerline: (Point3D, Point3D),
}

fn is_annotation_geometry(geom: &EntityGeometry) -> bool {
    matches!(
        geom,
        EntityGeometry::Text { .. }
            | EntityGeometry::MLeader { .. }
            | EntityGeometry::Leader { .. }
            | EntityGeometry::Dimension { .. }
            | EntityGeometry::Table { .. }
    )
}

fn collect_geometry_sample_points_mm(ent: &CadEntity, to_mm: f64, pts: &mut Vec<(f64, f64)>) {
    if is_annotation_geometry(&ent.geometry) {
        return; // Never let text callouts inside a block (e.g. "1060 x 3") distort physical OBB or Pass A vs Pass B bounds!
    }
    match &ent.geometry {
        EntityGeometry::Line { start, end } => {
            pts.push((start.x * to_mm, start.y * to_mm));
            pts.push((end.x * to_mm, end.y * to_mm));
        }
        EntityGeometry::Polyline { vertices, .. } => {
            for v in vertices {
                pts.push((v.x * to_mm, v.y * to_mm));
            }
        }
        EntityGeometry::Circle { center, radius, .. } => {
            let cx = center.x * to_mm;
            let cy = center.y * to_mm;
            let r = radius.abs() * to_mm;
            for k in 0..8 {
                let a = (k as f64) * std::f64::consts::FRAC_PI_4;
                pts.push((cx + r * a.cos(), cy + r * a.sin()));
            }
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => {
            // Use AutoCAD Arbitrary Axis Algorithm so mirrored OCS arcs (normal.z < 0, e.g. mirrored door blocks)
            // evaluate their exact WCS points rather than flipped coordinates!
            let nlen = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
            let (nx, ny, nz) = if nlen > 1e-9 {
                (normal.x / nlen, normal.y / nlen, normal.z / nlen)
            } else {
                (0.0, 0.0, 1.0)
            };
            let (ax, ay, az) = if nx.abs() < (1.0 / 64.0) && ny.abs() < (1.0 / 64.0) {
                // Wy (0,1,0) x N = (nz, 0, -nx)
                let l = (nz * nz + nx * nx).sqrt().max(1e-9);
                (nz / l, 0.0, -nx / l)
            } else {
                // Wz (0,0,1) x N = (-ny, nx, 0)
                let l = (ny * ny + nx * nx).sqrt().max(1e-9);
                (-ny / l, nx / l, 0.0)
            };
            // Ay = N x Ax
            let bx = ny * az - nz * ay;
            let by = nz * ax - nx * az;
            let cx = center.x * to_mm;
            let cy = center.y * to_mm;
            let r = radius.abs() * to_mm;
            let sweep = arc_sweep_angle(*start_angle_rad, *end_angle_rad);
            let eb = entity_bounds_mm(ent, to_mm);
            for k in 0..=4 {
                let a = start_angle_rad + sweep * (k as f64 / 4.0);
                let ca = a.cos();
                let sa = a.sin();
                let px = cx + r * (ca * ax + sa * bx);
                let py = cy + r * (ca * ay + sa * by);
                // Guard against any non-standard OCS offset by falling back to entity_bounds if outside
                if let Some(b) = eb {
                    if px >= b.min.x - 5.0
                        && px <= b.max.x + 5.0
                        && py >= b.min.y - 5.0
                        && py <= b.max.y + 5.0
                    {
                        pts.push((px, py));
                    }
                } else {
                    pts.push((px, py));
                }
            }
            if let Some(b) = eb {
                pts.push((b.min.x, b.min.y));
                pts.push((b.max.x, b.max.y));
            }
        }
        EntityGeometry::Solid { vertices } | EntityGeometry::Leader { vertices, .. } => {
            for v in vertices {
                pts.push((v.x * to_mm, v.y * to_mm));
            }
        }
        _ => {
            if let Some(b) = entity_bounds_mm(ent, to_mm) {
                pts.push((b.min.x, b.min.y));
                pts.push((b.max.x, b.min.y));
                pts.push((b.max.x, b.max.y));
                pts.push((b.min.x, b.max.y));
            }
        }
    }
}

fn measure_oriented_box(
    children: &[&CadEntity],
    fallback_bb: &BoundingBox3D,
    rotation_rad: f64,
    to_mm: f64,
) -> OrientedBox2D {
    let mut pts = Vec::new();
    for ch in children {
        collect_geometry_sample_points_mm(ch, to_mm, &mut pts);
    }
    if pts.len() < 2 {
        let w = fallback_bb.max.x - fallback_bb.min.x;
        let h = fallback_bb.max.y - fallback_bb.min.y;
        let cx = 0.5 * (fallback_bb.min.x + fallback_bb.max.x);
        let cy = 0.5 * (fallback_bb.min.y + fallback_bb.max.y);
        return if w >= h {
            OrientedBox2D {
                long_mm: w,
                short_mm: h,
                axis_angle_rad: 0.0,
                centerline: (
                    Point3D::xy(fallback_bb.min.x, cy),
                    Point3D::xy(fallback_bb.max.x, cy),
                ),
            }
        } else {
            OrientedBox2D {
                long_mm: h,
                short_mm: w,
                axis_angle_rad: std::f64::consts::FRAC_PI_2,
                centerline: (
                    Point3D::xy(cx, fallback_bb.min.y),
                    Point3D::xy(cx, fallback_bb.max.y),
                ),
            }
        };
    }

    // Candidate angles: explicit block rotation, 0 deg, plus longest child segment direction
    let mut candidate_angles = vec![rotation_rad, 0.0];
    let mut best_seg_len = 0.0_f64;
    let mut best_seg_ang = rotation_rad;
    for ch in children {
        match &ch.geometry {
            EntityGeometry::Line { start, end } => {
                let dx = (end.x - start.x) * to_mm;
                let dy = (end.y - start.y) * to_mm;
                let l = dx.hypot(dy);
                if l > best_seg_len {
                    best_seg_len = l;
                    best_seg_ang = dy.atan2(dx);
                }
            }
            EntityGeometry::Polyline { vertices, closed, .. } => {
                let n = vertices.len();
                let segs = if *closed && n >= 2 { n } else { n.saturating_sub(1) };
                for i in 0..segs {
                    let dx = (vertices[(i + 1) % n].x - vertices[i].x) * to_mm;
                    let dy = (vertices[(i + 1) % n].y - vertices[i].y) * to_mm;
                    let l = dx.hypot(dy);
                    if l > best_seg_len {
                        best_seg_len = l;
                        best_seg_ang = dy.atan2(dx);
                    }
                }
            }
            _ => {}
        }
    }
    if best_seg_len > 50.0 {
        candidate_angles.push(best_seg_ang);
    }

    // Pick minimum-area OBB among candidate angles (tightest true physical fit!)
    let mut best_area = f64::INFINITY;
    let mut best_obb: Option<OrientedBox2D> = None;
    for ang in candidate_angles {
        let ca = ang.cos();
        let sa = ang.sin();
        let (mut min_u, mut max_u) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &pts {
            let u = x * ca + y * sa;
            let v = -x * sa + y * ca;
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        let du = (max_u - min_u).max(0.0);
        let dv = (max_v - min_v).max(0.0);
        let area = du * dv;
        if area < best_area {
            best_area = area;
            let mid_u = 0.5 * (min_u + max_u);
            let mid_v = 0.5 * (min_v + max_v);
            let (long_mm, short_mm, axis_ang, p1, p2) = if du >= dv {
                let p1 = Point3D::xy(min_u * ca - mid_v * sa, min_u * sa + mid_v * ca);
                let p2 = Point3D::xy(max_u * ca - mid_v * sa, max_u * sa + mid_v * ca);
                (du, dv, ang, p1, p2)
            } else {
                let p1 = Point3D::xy(mid_u * ca - min_v * sa, mid_u * sa + min_v * ca);
                let p2 = Point3D::xy(mid_u * ca - max_v * sa, mid_u * sa + max_v * ca);
                (dv, du, ang + std::f64::consts::FRAC_PI_2, p1, p2)
            };
            best_obb = Some(OrientedBox2D {
                long_mm,
                short_mm,
                axis_angle_rad: axis_ang,
                centerline: (p1, p2),
            });
        }
    }
    best_obb.unwrap()
}

fn polyline_true_length_mm(vertices: &[project_schema::PolylineVertex], closed: bool, to_mm: f64) -> f64 {
    let n = vertices.len();
    if n < 2 {
        return 0.0;
    }
    let segs = if closed { n } else { n - 1 };
    let mut total = 0.0;
    for i in 0..segs {
        let va = &vertices[i];
        let vb = &vertices[(i + 1) % n];
        total += ((vb.x - va.x) * to_mm).hypot((vb.y - va.y) * to_mm);
    }
    total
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
        if is_annotation_geometry(&ch.geometry) {
            continue; // Physical bounds only — guarantees Pass A and Pass B produce identical physical geometry!
        }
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

    // Pre-scan ModelSpace exploded staircase treads so treads drawn on `NCUA` (or other door/visible layers)
    // are NEVER mistakenly rasterized as solid wall barriers filling the stairwell!
    let stair_tread_handles = detect_modelspace_stair_tread_handles(top_entities, to_mm, scope_mm, scope_span);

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
                    rotation_rad,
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
                    let w_aabb = bb.max.x - bb.min.x;
                    let h_aabb = bb.max.y - bb.min.y;
                    let aabb_long = w_aabb.max(h_aabb);
                    let aabb_short = w_aabb.min(h_aabb);
                    let obb = measure_oriented_box(children, &bb, *rotation_rad, to_mm);
                    let rot_rem = rotation_rad.rem_euclid(std::f64::consts::FRAC_PI_2);
                    let is_blk_rotated = rot_rem > 0.08 && (std::f64::consts::FRAC_PI_2 - rot_rem) > 0.08;
                    // Use true oriented geometry dimensions (OBB) when rotated or when children cover >= 70% of the block span
                    // (prevents shrinking sparse/minimal blocks while measuring rotated doors/walls/beds accurately).
                    let use_obb = children.len() >= 2
                        && obb.long_mm > 10.0
                        && (is_blk_rotated || obb.long_mm >= aabb_long * 0.70);
                    let w = if use_obb { obb.long_mm } else { aabb_long };
                    let h = if use_obb && obb.short_mm > 1.0 { obb.short_mm } else { aabb_short };
                    let min_s = w.min(h);
                    let max_s = w.max(h);
                    let ctr = bounds_center(&bb);

                    // 2. Structural Column detection (layer-independent for anonymous/named blocks, rejects organic shrubs!)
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
                        let col_meas = if use_obb && prof.closed_rect_count >= 1 {
                            MeasurementKind::DirectMeasurement
                        } else {
                            MeasurementKind::HeuristicEstimate
                        };
                        out.columns.push(RecognizedColumn {
                            column_id: format!("COL-{col_idx:02}"),
                            center: ctr,
                            bounds: bb,
                            width_mm: w,
                            depth_mm: h,
                            area_m2: (w * h) / 1_000_000.0,
                            measurement_kind: col_meas,
                            evidence: vec![format!(
                                "Structural column block {:.0}x{:.0} mm (use_obb={}, children={}, closed_rects={})",
                                w, h, use_obb, prof.total_children, prof.closed_rect_count
                            )],
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: 0.90,
                        });
                        continue;
                    }

                    // 3. Door & Window Opening detection with STRICT Bed-vs-Door separation & OBB rotated-door support!
                    let explicit_door_name = !anon
                        && (blk_u.contains("CUA")
                            || blk_u.contains("DOOR")
                            || blk_u.contains("WIN")
                            || blk_u.contains("SLID")
                            || blk_u.contains("TRUOT")
                            || blk_u == "CDI"
                            || blk_u == "SDD");
                    let is_furn_or_green =
                        is_furniture_or_fixture_layer(&ent.layer) || is_greenery_layer(&ent.layer);
                    // A genuine swing door never lives on a furniture layer and never has 31 blanket-fold arcs!
                    let valid_swing_door_geom = !is_furn_or_green
                        && !prof.swing_arcs_500_1300.is_empty()
                        && prof.arc_count <= 6
                        && min_s <= 1450.0
                        && max_s <= 3600.0
                        && prof.swing_arcs_500_1300[0] >= max_s * 0.30;
                    // Pure-geometry thin multi-panel sliding door / window on neutral layer (e.g. 45° rotated 3-panel slider!)
                    let valid_thin_slider_geom = !is_furn_or_green
                        && !is_annotation_layer(&ent.layer)
                        && min_s <= 280.0
                        && (900.0..=4500.0).contains(&max_s)
                        && (max_s / min_s.max(1.0)) >= 5.5
                        && prof.closed_rect_count >= 2;

                    if valid_swing_door_geom
                        || (is_door_layer(&ent.layer) && (450.0..=5000.0).contains(&max_s))
                        || (explicit_door_name && (450.0..=5000.0).contains(&max_s))
                        || valid_thin_slider_geom
                    {
                        open_idx += 1;
                        let is_rotated = {
                            let a = obb.axis_angle_rad.rem_euclid(std::f64::consts::FRAC_PI_2);
                            a > 0.12 && (std::f64::consts::FRAC_PI_2 - a) > 0.12
                        };
                        let (kind, open_w, open_d, conf, mut ev, mut unc) =
                            if prof.swing_arcs_500_1300.len() >= 2 && prof.arc_count <= 6 {
                                let sum_r: f64 = prof.swing_arcs_500_1300.iter().take(2).sum();
                                (
                                    OpeningKind::DoubleSwingDoor,
                                    max_s.max(sum_r),
                                    min_s,
                                    0.92,
                                    vec![format!(
                                        "Geometric signature: 2 swing arcs (r~{:.0} mm), true OBB {:.0}x{:.0} mm",
                                        prof.swing_arcs_500_1300[0], w, h
                                    )],
                                    vec![],
                                )
                            } else if prof.swing_arcs_500_1300.len() == 1 && prof.arc_count <= 6 {
                                let r = prof.swing_arcs_500_1300[0];
                                (
                                    OpeningKind::SingleSwingDoor,
                                    max_s.max(r),
                                    min_s,
                                    0.93,
                                    vec![format!(
                                        "Geometric signature: 1 swing arc (r={:.0} mm), true OBB {:.0}x{:.0} mm",
                                        r, w, h
                                    )],
                                    vec![],
                                )
                            } else if (upper_ascii(&ent.layer).contains("WIN")
                                || blk_u.contains("WIN")
                                || blk_u.contains("CS"))
                                && !blk_u.contains("TRUOT")
                                && !blk_u.contains("SLID")
                            {
                                (
                                    OpeningKind::Window,
                                    max_s,
                                    min_s,
                                    0.80,
                                    vec![format!(
                                        "Window opening true OBB {:.0}x{:.0} mm on '{}'",
                                        w, h, ent.layer
                                    )],
                                    vec!["Xác nhận cao độ bậu cửa sổ và chiều cao ô cửa.".into()],
                                )
                            } else {
                                (
                                    OpeningKind::SlidingOrFoldingDoor,
                                    max_s,
                                    min_s,
                                    0.86,
                                    vec![format!(
                                        "Multi-panel/sliding door true OBB {:.0}x{:.0} mm (rotated={is_rotated}) on '{}'",
                                        w, h, ent.layer
                                    )],
                                    vec!["Chưa có thông số chiều cao cửa — cần kiểm tra bảng thống kê cửa.".into()],
                                )
                            };
                        if !anon {
                            ev.push(format!("Block name: '{block_name}'"));
                        } else {
                            ev.push(format!("Anonymous block '{block_name}' classified from true geometry/layer"));
                        }
                        if unc.is_empty() {
                            unc.push("Thiếu chiều cao cửa (không thể hiện trên mặt bằng 2D).".into());
                        }
                        // Strict MeasurementKind: ONLY DirectMeasurement when true OBB from physical child geometry
                        // was used AND width was not substituted/inferred from an arc-radius fallback or AABB!
                        let open_meas = if use_obb && (open_w - max_s).abs() <= 2.0 {
                            MeasurementKind::DirectMeasurement
                        } else {
                            unc.push(
                                "Kích thước rộng ô cửa suy đoán từ AABB hoặc bán kính cung mở (không phải đo trực tiếp OBB khung cửa)."
                                    .into(),
                            );
                            MeasurementKind::HeuristicEstimate
                        };
                        out.openings.push(RecognizedOpening {
                            opening_id: format!("OP-{open_idx:02}"),
                            opening_kind: kind,
                            center: ctr,
                            bounds: bb,
                            width_mm: open_w,
                            depth_mm: open_d,
                            measurement_kind: open_meas,
                            closure_line: if is_rotated
                                && matches!(
                                    kind,
                                    OpeningKind::SlidingOrFoldingDoor | OpeningKind::Window
                                )
                            {
                                Some(obb.centerline)
                            } else {
                                None
                            },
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

                    // Layer-independent structural column polylines (closed 4-5 vertex rect 150..650 mm on ANY non-overlay layer, including "0"!)
                    let poly_obb = measure_oriented_box(&[ent], &bb, 0.0, to_mm);
                    let true_long = poly_obb.long_mm.max(max_s);
                    let true_short = poly_obb.short_mm.min(min_s);
                    let aspect = if true_short > 1e-3 { true_long / true_short } else { 99.0 };
                    if *closed
                        && vertices.len() <= 5
                        && (150.0..=650.0).contains(&true_short)
                        && (150.0..=650.0).contains(&true_long)
                        && aspect <= 2.2
                        && !is_non_structural_overlay_layer(&ent.layer)
                        && !is_door_layer(&ent.layer)
                    {
                        let ctr = bounds_center(&bb);
                        let dup = out.columns.iter().any(|c| distance_2d(c.center, ctr) < 80.0);
                        if !dup {
                            col_idx += 1;
                            out.columns.push(RecognizedColumn {
                                column_id: format!("COL-{col_idx:02}"),
                                center: ctr,
                                bounds: bb,
                                width_mm: true_long,
                                depth_mm: true_short,
                                area_m2: (true_long * true_short) / 1_000_000.0,
                                measurement_kind: MeasurementKind::DirectMeasurement,
                                evidence: vec![format!(
                                    "Layer-independent closed rectangular column polyline {:.0}x{:.0} mm on '{}'",
                                    true_long, true_short, ent.layer
                                )],
                                provenance: make_provenance(ent, None),
                                confidence: 0.86,
                            });
                            continue;
                        }
                    }

                    // Collect wall & raw door/window frame segments for room flood-fill (excluding exploded stair treads!)
                    let is_stair_tread = stair_tread_handles.contains(&ent.handle.to_uppercase());
                    if is_cut_wall_layer(&ent.layer) || (is_door_layer(&ent.layer) && !is_stair_tread) {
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
                        // Compute wall takeoff item using TRUE centerline/segment length (not diagonal AABB!)
                        // STRICT MeasurementKind: open polylines or clamped wall thickness MUST be `HeuristicEstimate`, NEVER `DirectMeasurement`!
                        let perim_mm = polyline_true_length_mm(vertices, *closed, to_mm);
                        let area_m2 = entity_area(&ent.geometry)
                            .map(|a| a * to_mm * to_mm / 1_000_000.0)
                            .unwrap_or(0.0);
                        let (true_len_mm, thick_mm, wall_meas, mut wall_unc) = if *closed && perim_mm >= 500.0 {
                            let area_mm2 = area_m2 * 1_000_000.0;
                            let disc = (perim_mm * perim_mm - 16.0 * area_mm2).max(0.0);
                            let est_t = 0.25 * (perim_mm - disc.sqrt());
                            if area_m2 > 0.005 && (80.0..=450.0).contains(&est_t) {
                                let l = (0.5 * perim_mm - est_t).max(true_long);
                                (
                                    l,
                                    est_t,
                                    MeasurementKind::DirectMeasurement,
                                    vec![
                                        "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                            .into(),
                                    ],
                                )
                            } else {
                                let t = true_short.clamp(100.0, 300.0);
                                let l = (0.5 * perim_mm - t).max(true_long);
                                (
                                    l,
                                    t,
                                    MeasurementKind::HeuristicEstimate,
                                    vec![
                                        "Bề dày tường phải giới hạn ngưỡng (clamp 100–300 mm) do đa giác không đều — không gắn Đo trực tiếp."
                                            .into(),
                                        "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                            .into(),
                                    ],
                                )
                            }
                        } else {
                            let t = true_short.clamp(100.0, 300.0);
                            (
                                perim_mm.max(true_long),
                                t,
                                MeasurementKind::HeuristicEstimate,
                                vec![
                                    "Polyline tường hở (closed=false): bề dày suy đoán/giới hạn ngưỡng (100–300 mm) và diện tích mặt bằng ước lượng — không gắn Đo trực tiếp."
                                        .into(),
                                    "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                        .into(),
                                ],
                            )
                        };
                        if true_len_mm >= 250.0 {
                            wall_idx += 1;
                            out.walls.push(RecognizedWall {
                                wall_id: format!("WALL-{wall_idx:02}"),
                                bounds: bb,
                                length_mm: true_len_mm,
                                thickness_mm: thick_mm,
                                footprint_area_m2: if *closed && area_m2 > 0.005 {
                                    area_m2
                                } else {
                                    (true_len_mm * thick_mm) / 1_000_000.0
                                },
                                measurement_kind: wall_meas,
                                height_mm: None,
                                volume_m3: None,
                                evidence: vec![format!(
                                    "Cut-wall polyline on '{}' (len={:.0} mm, thick={:.0} mm, closed={}, meas={:?}, verts={})",
                                    ent.layer, true_len_mm, thick_mm, closed, wall_meas, vertices.len()
                                )],
                                provenance: make_provenance(ent, None),
                                confidence: if wall_meas == MeasurementKind::DirectMeasurement { 0.88 } else { 0.72 },
                                uncertainties: {
                                    wall_unc.shrink_to_fit();
                                    wall_unc
                                },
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
                    let is_stair_tread = stair_tread_handles.contains(&ent.handle.to_uppercase());
                    if is_cut_wall_layer(&ent.layer) || (is_door_layer(&ent.layer) && !is_stair_tread) {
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

    // Universal Layer-Independent Pass:
    // 1) Parallel wall-line pairs (85..360 mm gap, any angle, any non-overlay layer)
    // 2) Concentric double-rectangle glazing/window frames (25..125 mm outer + inner glass pane, any layer)
    // 3) ModelSpace exploded staircase flights (6+ parallel treads spaced 200..350 mm)
    extract_layer_independent_structure(
        top_entities,
        to_mm,
        scope_mm,
        scope_span,
        &stair_tread_handles,
        &mut wall_idx,
        &mut open_idx,
        &mut fix_idx,
        &mut out,
    );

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

    // 2.5. Washing Machine (check BEFORE Greenery so washing machine blocks like `mgiat` are never grabbed as greenery!)
    if (460.0..=780.0).contains(&min_s)
        && (480.0..=820.0).contains(&max_s)
        && (prof.drum_circles_160_280 >= 1
            || (!anon && (u.contains("GIAT") || u.contains("MGIAT") || u.contains("WASH"))))
    {
        return Some((
            FixtureCategory::WashingMachine,
            "Máy giặt".into(),
            if prof.drum_circles_160_280 >= 1 {
                "geometry_signature"
            } else {
                "geometry_plus_name"
            }
            .into(),
            vec![format!("Compact square laundry appliance {:.0}x{:.0} mm", w, h)],
            0.86,
        ));
    }

    // 2.6. Corner Bathtub / Jacuzzi / Massage Tub (e.g. `TAM NAM GOC` 1500x1500)
    if (!anon
        && (u.contains("TAM NAM")
            || u.contains("BON TAM")
            || u.contains("BATHTUB")
            || u.contains("JACUZZI")
            || u.contains("MASSAGE")))
        && (700.0..=2200.0).contains(&min_s)
        && (1100.0..=2300.0).contains(&max_s)
    {
        return Some((
            FixtureCategory::ShowerOrBathtub,
            "Bồn tắm / Bồn sục Massage".into(),
            "geometry_plus_name".into(),
            vec![format!("Bathtub/jacuzzi fixture '{block_name}' ({w:.0}x{h:.0} mm)")],
            0.90,
        ));
    }

    // 3. Greenery / Tree / Indoor Landscape (require foliage/curved geometry — NEVER grab straight rectangular appliances like washing machines!)
    if is_greenery_layer(layer)
        || u.contains("TREE")
        || u.contains("CAY")
        || u.contains("NUOC")
        || (prof.total_children >= 30
            && min_s >= 300.0
            && max_s <= 1800.0
            && aspect <= 1.6
            && (prof.arc_count + prof.bulged_poly_count >= 6)
            && !is_furniture_or_fixture_layer(layer))
        || (prof.total_children >= 10
            && (300.0..=1200.0).contains(&min_s)
            && (300.0..=1200.0).contains(&max_s)
            && aspect <= 1.35
            && !is_furniture_or_fixture_layer(layer)
            && prof.solid_or_hatch_count == 0
            && (prof.arc_count + prof.bulged_poly_count >= 4 || (prof.line_count == 0 && prof.total_children >= 10))
            && !u.contains("GIAT")
            && !u.contains("WASH"))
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
    // Reject nearly-circular dressing stools/chairs (e.g. 584x561 aspect=1.04 with no cistern and no drain)
    // unless explicitly named as a sanitary fixture!
    let looks_like_round_stool = !sanitary_name
        && aspect < 1.13
        && prof.closed_rect_count == 0
        && prof.small_drain_circles_12_65 == 0
        && prof.ellipse_count < 4
        && max_s >= 420.0
        && max_s <= 640.0;
    if sanitary_name || (sanitary_geom && is_furniture_or_fixture_layer(layer) && !looks_like_round_stool) {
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

    // 7. Washing Machine (480..750 square/near-square appliance with circular drum or name)
    if (460.0..=760.0).contains(&min_s)
        && (500.0..=780.0).contains(&max_s)
        && (prof.drum_circles_160_280 >= 1 || (!anon && (u.contains("GIAT") || u.contains("MGIAT") || u.contains("WASH"))))
    {
        return Some((
            FixtureCategory::WashingMachine,
            "Máy giặt".into(),
            if prof.drum_circles_160_280 >= 1 { "geometry_signature" } else { "geometry_plus_name" }.into(),
            vec![format!("Compact square laundry appliance {:.0}x{:.0} mm", w, h)],
            0.86,
        ));
    }

    // 8. Bed (Single/Double/Queen/King OR Master Bed + Nightstands ~2200..3350 square-ish footprint — strict Bed-vs-Door separation!)
    let is_door_named = !anon && (u.contains("CUA") || u.contains("DOOR") || u.contains("SLID") || u.contains("TRUOT"));
    let is_standard_bed_size = (1100.0..=2350.0).contains(&min_s) && (1750.0..=2550.0).contains(&max_s);
    let is_master_bed_unit_size = (1950.0..=3200.0).contains(&min_s)
        && (2100.0..=3350.0).contains(&max_s)
        && aspect <= 1.38
        && prof.chair_rect_count < 4;
    if !is_door_named
        && !u.contains("BANAN")
        && !u.contains("BANGHE")
        && !u.contains("SOFA")
        && !u.contains("SALOON")
        && !u.starts_with("SF")
        && ((is_standard_bed_size
            && (prof.pillow_rect_count >= 2
                || (!anon && (u.contains("GIUONG") || u.contains("BED")))
                || (is_furniture_or_fixture_layer(layer)
                    && (prof.closed_rect_count >= 2 || prof.arc_count >= 8)
                    && prof.chair_rect_count < 4)))
            || (is_master_bed_unit_size
                && is_furniture_or_fixture_layer(layer)
                && (prof.closed_rect_count >= 1 || prof.line_count >= 6 || prof.arc_count >= 4)))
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
                "True OBB bed footprint {:.0}x{:.0} mm (pillow_rects={}, closed_rects={}, arcs={})",
                w, h, prof.pillow_rect_count, prof.closed_rect_count, prof.arc_count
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

    // 10. Sofa / Lounge Set (require realistic seating footprint >= 1400 mm even on SF* block names so stools like `sfdsfsd` 584x561 never match!)
    if (!anon
        && max_s >= 1400.0
        && (u.contains("SALOON") || u.contains("SOFA") || u.contains("LOUNGE") || u == "SF3" || (u.starts_with("SF") && u.len() <= 5)))
        || (is_furniture_or_fixture_layer(layer)
            && (2200.0..=4200.0).contains(&max_s)
            && (1200.0..=2450.0).contains(&min_s)
            && aspect >= 1.25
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

    // 12. Wardrobe / Closet / Clothes-hanger rail (e.g. moc ao, tu ao, qa 1271x320 mm)
    if (!anon && (u.contains("MOC AO") || u.contains("TU AO") || u.contains("WARDROBE") || u.contains("CLOSET") || u == "QA"))
        || (is_furniture_or_fixture_layer(layer)
            && (240.0..=420.0).contains(&min_s)
            && (900.0..=2200.0).contains(&max_s)
            && aspect >= 3.0
            && prof.line_count >= 4)
    {
        return Some((
            FixtureCategory::WardrobeOrCabinet,
            "Tủ / Thanh treo quần áo".into(),
            if !anon { "geometry_plus_name" } else { "geometry_signature" }.into(),
            vec![format!("Wardrobe/hanger block '{block_name}' ({w:.0}x{h:.0} mm)")],
            0.84,
        ));
    }

    // 12.5. Car / Vehicle footprint (4000..5400 x 1650..2350 mm — strong geometric cue for Garage!)
    if is_furniture_or_fixture_layer(layer)
        && (3900.0..=5500.0).contains(&max_s)
        && (1600.0..=2400.0).contains(&min_s)
        && aspect >= 1.9
        && prof.total_children >= 10
    {
        return Some((
            FixtureCategory::UnclassifiedFixture,
            format!("Xe ô tô / Phương tiện ({:.0}x{:.0} mm — gợi ý Garage)", w, h),
            "geometry_signature".into(),
            vec![format!(
                "Vehicle-scale geometry block '{block_name}' ({w:.0}x{h:.0} mm, children={})",
                prof.total_children
            )],
            0.82,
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

/// Pre-scan ModelSpace raw lines/polylines to identify exploded staircase tread handles
/// so treads drawn on `NCUA`/door layers are excluded from solid wall barriers (keeping `Ô thang` open!).
fn detect_modelspace_stair_tread_handles(
    top_entities: &[CadEntity],
    to_mm: f64,
    scope_mm: Option<BoundingBox3D>,
    scope_span: Option<(f64, f64)>,
) -> HashSet<String> {
    let mut h_items: Vec<(f64, f64, f64, String)> = Vec::new();
    let mut v_items: Vec<(f64, f64, f64, String)> = Vec::new();

    for ent in top_entities {
        if is_cut_wall_layer(&ent.layer) || is_non_structural_overlay_layer(&ent.layer) {
            continue;
        }
        let Some(bb) = entity_bounds_mm(ent, to_mm) else {
            continue;
        };
        if let Some(sw) = scope_mm {
            if !bb.intersects_2d(&sw) {
                continue;
            }
        }
        if let Some((sw_x, sw_y)) = scope_span {
            if (bb.max.x - bb.min.x) > sw_x * 1.15 || (bb.max.y - bb.min.y) > sw_y * 1.15 {
                continue;
            }
        }
        let mut add_seg = |a: Point3D, b: Point3D| {
            let ax = a.x * to_mm;
            let ay = a.y * to_mm;
            let bx = b.x * to_mm;
            let by = b.y * to_mm;
            let dx = (bx - ax).abs();
            let dy = (by - ay).abs();
            let len = dx.hypot(dy);
            if !(650.0..=2100.0).contains(&len) {
                return;
            }
            if dy <= 25.0 && dx >= 650.0 {
                h_items.push((0.5 * (ay + by), ax.min(bx), ax.max(bx), ent.handle.to_uppercase()));
            } else if dx <= 25.0 && dy >= 650.0 {
                v_items.push((0.5 * (ax + bx), ay.min(by), ay.max(by), ent.handle.to_uppercase()));
            }
        };
        match &ent.geometry {
            EntityGeometry::Line { start, end } => add_seg(*start, *end),
            EntityGeometry::Polyline { vertices, closed, elevation } if !*closed && vertices.len() == 2 => {
                add_seg(
                    Point3D::new(vertices[0].x, vertices[0].y, *elevation),
                    Point3D::new(vertices[1].x, vertices[1].y, *elevation),
                );
            }
            _ => {}
        }
    }

    let mut out = HashSet::new();
    let mut collect_flights = |items: &mut Vec<(f64, f64, f64, String)>| {
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut visited = vec![false; items.len()];
        for i in 0..items.len() {
            if visited[i] {
                continue;
            }
            let (_, smin0, smax0, _) = &items[i];
            let (smin0, smax0) = (*smin0, *smax0);
            let mut cluster = vec![i];
            visited[i] = true;
            for j in (i + 1)..items.len() {
                if visited[j] {
                    continue;
                }
                let ov = smax0.min(items[j].2) - smin0.max(items[j].1);
                if ov >= 550.0 {
                    cluster.push(j);
                    visited[j] = true;
                }
            }
            let mut uniq: Vec<(f64, Vec<usize>)> = Vec::new();
            for &idx in &cluster {
                let p = items[idx].0;
                if let Some(last) = uniq.last_mut() {
                    if (p - last.0).abs() <= 45.0 {
                        last.1.push(idx);
                        continue;
                    }
                }
                uniq.push((p, vec![idx]));
            }
            let mut run_start = 0usize;
            for k in 0..uniq.len() {
                let is_step = k + 1 < uniq.len() && (190.0..=350.0).contains(&(uniq[k + 1].0 - uniq[k].0));
                if !is_step {
                    if k - run_start >= 4 {
                        for item in &uniq[run_start..=k] {
                            for &idx in &item.1 {
                                out.insert(items[idx].3.clone());
                            }
                        }
                    }
                    run_start = k + 1;
                }
            }
        }
    };
    collect_flights(&mut h_items);
    collect_flights(&mut v_items);
    out
}

#[allow(clippy::too_many_arguments)]
fn extract_layer_independent_structure(
    top_entities: &[CadEntity],
    to_mm: f64,
    scope_mm: Option<BoundingBox3D>,
    scope_span: Option<(f64, f64)>,
    stair_tread_handles: &HashSet<String>,
    wall_idx: &mut usize,
    open_idx: &mut usize,
    fix_idx: &mut usize,
    out: &mut ExtractedElements,
) {
    struct ThinRect {
        handle: String,
        layer: String,
        center: Point3D,
        bounds: BoundingBox3D,
        long_mm: f64,
        short_mm: f64,
        angle: f64,
        p1: Point3D,
        p2: Point3D,
        is_from_xref: bool,
    }
    struct SegItem {
        handle: String,
        layer: String,
        a: Point3D,
        b: Point3D,
        len: f64,
        angle: f64,
        ux: f64,
        uy: f64,
        from_cut_layer: bool,
        from_small_closed_box: bool,
        is_from_xref: bool,
    }

    let mut thin_rects: Vec<ThinRect> = Vec::new();
    let mut segs: Vec<SegItem> = Vec::new();

    for ent in top_entities {
        if is_non_structural_overlay_layer(&ent.layer) {
            continue;
        }
        let Some(bb) = entity_bounds_mm(ent, to_mm) else {
            continue;
        };
        if let Some(sw) = scope_mm {
            if !bb.intersects_2d(&sw) {
                continue;
            }
        }
        if let Some((sw_x, sw_y)) = scope_span {
            if (bb.max.x - bb.min.x) > sw_x * 1.15 || (bb.max.y - bb.min.y) > sw_y * 1.15 {
                continue;
            }
        }

        let from_cut = is_cut_wall_layer(&ent.layer);
        match &ent.geometry {
            EntityGeometry::Line { start, end } => {
                let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                let len = distance_2d(a, b);
                if len >= 220.0 {
                    let mut ang = (b.y - a.y).atan2(b.x - a.x);
                    if ang < 0.0 {
                        ang += std::f64::consts::PI;
                    }
                    if ang >= std::f64::consts::PI {
                        ang -= std::f64::consts::PI;
                    }
                    segs.push(SegItem {
                        handle: ent.handle.clone(),
                        layer: ent.layer.clone(),
                        a,
                        b,
                        len,
                        angle: ang,
                        ux: ang.cos(),
                        uy: ang.sin(),
                        from_cut_layer: from_cut,
                        from_small_closed_box: false,
                        is_from_xref: ent.is_from_xref,
                    });
                }
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
            } => {
                let obb = measure_oriented_box(&[ent], &bb, 0.0, to_mm);
                if *closed && vertices.len() <= 5 && obb.short_mm <= 130.0 && obb.long_mm >= 160.0 {
                    thin_rects.push(ThinRect {
                        handle: ent.handle.clone(),
                        layer: ent.layer.clone(),
                        center: bounds_center(&bb),
                        bounds: bb,
                        long_mm: obb.long_mm,
                        short_mm: obb.short_mm,
                        angle: obb.axis_angle_rad.rem_euclid(std::f64::consts::PI),
                        p1: obb.centerline.0,
                        p2: obb.centerline.1,
                        is_from_xref: ent.is_from_xref,
                    });
                }
                let is_small_box =
                    *closed && vertices.len() <= 5 && obb.long_mm <= 750.0 && obb.short_mm <= 260.0;
                let n = vertices.len();
                let sc = if *closed && n >= 2 { n } else { n.saturating_sub(1) };
                for i in 0..sc {
                    let va = &vertices[i];
                    let vb = &vertices[(i + 1) % n];
                    let a = Point3D::new(va.x * to_mm, va.y * to_mm, *elevation * to_mm);
                    let b = Point3D::new(vb.x * to_mm, vb.y * to_mm, *elevation * to_mm);
                    let len = distance_2d(a, b);
                    if len >= 220.0 {
                        let mut ang = (b.y - a.y).atan2(b.x - a.x);
                        if ang < 0.0 {
                            ang += std::f64::consts::PI;
                        }
                        if ang >= std::f64::consts::PI {
                            ang -= std::f64::consts::PI;
                        }
                        segs.push(SegItem {
                            handle: ent.handle.clone(),
                            layer: ent.layer.clone(),
                            a,
                            b,
                            len,
                            angle: ang,
                            ux: ang.cos(),
                            uy: ang.sin(),
                            from_cut_layer: from_cut,
                            from_small_closed_box: is_small_box,
                            is_from_xref: ent.is_from_xref,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    // 1. Concentric Double-Rectangle Glazing / Window / Sliding Door Frames (ANY layer!)
    let mut used_glazing = vec![false; thin_rects.len()];
    for i in 0..thin_rects.len() {
        if used_glazing[i] || thin_rects[i].short_mm < 25.0 || thin_rects[i].short_mm > 130.0 {
            continue;
        }
        let outer = &thin_rects[i];
        let mut matched_inner = None;
        for (j, inner) in thin_rects.iter().enumerate() {
            if i == j || used_glazing[j] {
                continue;
            }
            if inner.short_mm >= outer.short_mm * 0.80 || inner.short_mm < 3.0 {
                continue;
            }
            if (outer.long_mm - inner.long_mm).abs() > outer.long_mm * 0.25 + 80.0 {
                continue;
            }
            if (outer.angle - inner.angle).sin().abs() > 0.08 {
                continue;
            }
            if distance_2d(outer.center, inner.center) <= 45.0 {
                matched_inner = Some(j);
                break;
            }
        }
        if let Some(j) = matched_inner {
            used_glazing[i] = true;
            used_glazing[j] = true;
            let dx = outer.p2.x - outer.p1.x;
            let dy = outer.p2.y - outer.p1.y;
            let l = dx.hypot(dy).max(1.0);
            let ext = 80.0;
            let ep1 = Point3D::xy(outer.p1.x - (dx / l) * ext, outer.p1.y - (dy / l) * ext);
            let ep2 = Point3D::xy(outer.p2.x + (dx / l) * ext, outer.p2.y + (dy / l) * ext);
            out.wall_segments.push((ep1, ep2));

            if outer.long_mm >= 450.0 {
                let overlaps_existing = out
                    .openings
                    .iter()
                    .any(|o| point_to_box_dist_2d(outer.center, &o.bounds) <= 180.0);
                if !overlaps_existing {
                    *open_idx += 1;
                    out.openings.push(RecognizedOpening {
                        opening_id: format!("OP-{:02}", *open_idx),
                        opening_kind: OpeningKind::Window,
                        center: outer.center,
                        bounds: outer.bounds,
                        width_mm: outer.long_mm,
                        depth_mm: outer.short_mm,
                        measurement_kind: MeasurementKind::DirectMeasurement,
                        closure_line: Some((ep1, ep2)),
                        adjacent_space_ids: vec![],
                        block_name: None,
                        attributes: std::collections::BTreeMap::new(),
                        evidence: vec![format!(
                            "Layer-independent concentric glazing frame {:.0}x{:.0} mm on '{}'",
                            outer.long_mm, outer.short_mm, outer.layer
                        )],
                        provenance: ProvenanceRef {
                            handle: outer.handle.clone(),
                            source_entity_handle: None,
                            block_name: None,
                            block_instance_path: vec![],
                            layer: outer.layer.clone(),
                            is_from_xref: outer.is_from_xref,
                        },
                        confidence: 0.80,
                        uncertainties: vec![
                            "Khung cửa kính / cửa sổ vẽ polyline rời — cần xác nhận chiều cao ô cửa và cao độ bậu."
                                .into(),
                        ],
                    });
                }
            }
        }
    }

    // 2. Layer-Independent Parallel Wall-Line Pairs (gap 85..360 mm, overlap >= 220 mm, ANY angle & ANY layer!)
    let mut existing_wall_handles: std::collections::HashSet<String> = out
        .walls
        .iter()
        .map(|w| w.provenance.handle.to_uppercase())
        .collect();
    let n_segs = segs.len().min(600);
    for i in 0..n_segs {
        if segs[i].from_small_closed_box {
            continue;
        }
        let s1 = &segs[i];
        for j in (i + 1)..n_segs {
            if segs[j].from_small_closed_box {
                continue;
            }
            let s2 = &segs[j];
            if s1.from_cut_layer && s2.from_cut_layer {
                continue;
            }
            if (s1.angle - s2.angle).sin().abs() > 0.055 {
                continue;
            }
            let nx = -s1.uy;
            let ny = s1.ux;
            let v1 = s1.a.x * nx + s1.a.y * ny;
            let v2a = s2.a.x * nx + s2.a.y * ny;
            let v2b = s2.b.x * nx + s2.b.y * ny;
            let gap = (0.5 * (v2a + v2b) - v1).abs();
            if !(85.0..=360.0).contains(&gap) {
                continue;
            }
            let u1a = s1.a.x * s1.ux + s1.a.y * s1.uy;
            let u1b = s1.b.x * s1.ux + s1.b.y * s1.uy;
            let (min1, max1) = (u1a.min(u1b), u1a.max(u1b));
            let u2a = s2.a.x * s1.ux + s2.a.y * s1.uy;
            let u2b = s2.b.x * s1.ux + s2.b.y * s1.uy;
            let (min2, max2) = (u2a.min(u2b), u2a.max(u2b));
            let ov_min = min1.max(min2);
            let ov_max = max1.min(max2);
            let overlap = ov_max - ov_min;
            if overlap < 220.0 {
                continue;
            }
            let mid_v = 0.5 * (v1 + 0.5 * (v2a + v2b));
            let c1 = Point3D::xy(ov_min * s1.ux + mid_v * nx, ov_min * s1.uy + mid_v * ny);
            let c2 = Point3D::xy(ov_max * s1.ux + mid_v * nx, ov_max * s1.uy + mid_v * ny);
            out.wall_segments.push((s1.a, s1.b));
            out.wall_segments.push((s2.a, s2.b));
            out.wall_segments.push((c1, c2));

            let h_key = format!("{}+{}", s1.handle.to_uppercase(), s2.handle.to_uppercase());
            if !existing_wall_handles.contains(&s1.handle.to_uppercase())
                && !existing_wall_handles.contains(&s2.handle.to_uppercase())
                && existing_wall_handles.insert(h_key)
                && overlap >= 350.0
            {
                *wall_idx += 1;
                let wbb = BoundingBox3D::from_points(&[s1.a, s1.b, s2.a, s2.b]).unwrap();
                out.walls.push(RecognizedWall {
                    wall_id: format!("WALL-{:02}", *wall_idx),
                    bounds: wbb,
                    length_mm: overlap,
                    thickness_mm: gap,
                    footprint_area_m2: (overlap * gap) / 1_000_000.0,
                    measurement_kind: MeasurementKind::DirectMeasurement,
                    height_mm: None,
                    volume_m3: None,
                    evidence: vec![format!(
                        "Layer-independent parallel wall pair ({}, {} on '{}','{}'): true_len={:.0} mm, thick={:.0} mm",
                        s1.handle, s2.handle, s1.layer, s2.layer, overlap, gap
                    )],
                    provenance: ProvenanceRef {
                        handle: s1.handle.clone(),
                        source_entity_handle: Some(s2.handle.clone()),
                        block_name: None,
                        block_instance_path: vec![],
                        layer: s1.layer.clone(),
                        is_from_xref: s1.is_from_xref,
                    },
                    confidence: 0.80,
                    uncertainties: vec![
                        "Tường phát hiện độc lập tên layer (cặp nét song song) — cần xác nhận ranh, chiều cao & trừ ô mở."
                            .into(),
                    ],
                });
            }
        }
    }

    // 2.5. Bridge collinear glazing frames within 750 mm (seals partially-open sliding glass doors like WC01!)
    let mut glazing_lines: Vec<(Point3D, Point3D)> = Vec::new();
    for i in 0..thin_rects.len() {
        if used_glazing[i] && thin_rects[i].short_mm >= 25.0 {
            glazing_lines.push((thin_rects[i].p1, thin_rects[i].p2));
        }
    }
    for i in 0..glazing_lines.len() {
        for j in (i + 1)..glazing_lines.len() {
            let (a1, a2) = glazing_lines[i];
            let (b1, b2) = glazing_lines[j];
            let ang_a = (a2.y - a1.y).atan2(a2.x - a1.x);
            let ang_b = (b2.y - b1.y).atan2(b2.x - b1.x);
            if (ang_a - ang_b).sin().abs() > 0.08 {
                continue;
            }
            // Check perpendicular offset <= 120 mm and gap <= 750 mm
            let ux = ang_a.cos();
            let uy = ang_a.sin();
            let nx = -uy;
            let ny = ux;
            let perp = ((b1.x - a1.x) * nx + (b1.y - a1.y) * ny).abs();
            if perp <= 120.0 {
                let d_min = distance_2d(a1, b1)
                    .min(distance_2d(a1, b2))
                    .min(distance_2d(a2, b1))
                    .min(distance_2d(a2, b2));
                if d_min <= 750.0 {
                    // Connect closest endpoints
                    let pairs = [(a1, b1), (a1, b2), (a2, b1), (a2, b2)];
                    let best = pairs
                        .iter()
                        .min_by(|x, y| distance_2d(x.0, x.1).total_cmp(&distance_2d(y.0, y.1)))
                        .copied()
                        .unwrap();
                    out.wall_segments.push(best);
                    out.thin_partition_segments.push(best);
                }
            }
        }
    }

    // 2.6. Wall-to-wall single-line Glass / Thin Partitions & Exterior Parapets (`vách kính cường lực`, `NETTHAY`, `NCUA`, `LAYER5`, `CHITIET`)
    // Exclude stair treads! Only add a single-line segment if BOTH endpoints connect cleanly within 180 mm
    // to existing structural walls, columns, glazing, or other confirmed partition endpoints.
    let mut anchor_pts: Vec<Point3D> = Vec::new();
    for (a, b) in &out.wall_segments {
        anchor_pts.push(*a);
        anchor_pts.push(*b);
    }
    for c in &out.columns {
        anchor_pts.push(c.center);
        anchor_pts.push(c.bounds.min);
        anchor_pts.push(c.bounds.max);
    }
    let point_near_wall = |p: Point3D, segs_wall: &[(Point3D, Point3D)], anchors: &[Point3D], tol: f64| -> bool {
        if anchors.iter().any(|&q| distance_2d(p, q) <= tol) {
            return true;
        }
        segs_wall.iter().any(|&(a, b)| point_to_segment_dist_2d(p, a, b) <= tol)
    };
    let mut candidate_thin: Vec<(Point3D, Point3D, String)> = Vec::new();
    for s in &segs {
        if s.from_cut_layer
            || s.from_small_closed_box
            || stair_tread_handles.contains(&s.handle.to_uppercase())
        {
            continue;
        }
        if is_visible_or_glazing_layer(&s.layer) && (550.0..=7500.0).contains(&s.len) {
            candidate_thin.push((s.a, s.b, s.layer.clone()));
        }
    }
    // Also check NETMANH sill/track lines directly bridging cut walls (e.g. WC01 sliding glass track `11146BD1`)
    for ent in top_entities {
        let u = upper_ascii(&ent.layer);
        if (u.contains("NETMANH") || u.contains("NET MANH"))
            && !stair_tread_handles.contains(&ent.handle.to_uppercase())
        {
            if let EntityGeometry::Line { start, end } = &ent.geometry {
                let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                let l = distance_2d(a, b);
                if (900.0..=4500.0).contains(&l) {
                    if let Some(sw) = scope_mm {
                        if let Some(eb) = entity_bounds_mm(ent, to_mm) {
                            if eb.intersects_2d(&sw) {
                                candidate_thin.push((a, b, ent.layer.clone()));
                            }
                        }
                    } else {
                        candidate_thin.push((a, b, ent.layer.clone()));
                    }
                }
            }
        }
    }
    // Two-pass wall-to-wall propagation (so an L-shaped glass partition like `vách kính cường lực` around `sàn kính` closes cleanly!)
    let mut added_thin = vec![false; candidate_thin.len()];
    let mut current_wall_segs = out.wall_segments.clone();
    for _pass in 0..2 {
        let mut any_added = false;
        for (idx_c, (a, b, layer)) in candidate_thin.iter().enumerate() {
            if added_thin[idx_c] {
                continue;
            }
            let u = upper_ascii(layer);
            let is_netmanh = u.contains("NETMANH") || u.contains("NET MANH");
            let tol = if is_netmanh { 95.0 } else { 180.0 };
            let a_ok = point_near_wall(*a, &current_wall_segs, &anchor_pts, tol);
            let b_ok = point_near_wall(*b, &current_wall_segs, &anchor_pts, tol);
            // For NETMANH tracks, require an existing glazing/opening within 250 mm so decorative floor lines never become walls!
            let track_ok = !is_netmanh
                || out.openings.iter().any(|o| point_to_segment_dist_2d(o.center, *a, *b) <= 250.0);
            if a_ok && b_ok && track_ok {
                added_thin[idx_c] = true;
                any_added = true;
                out.wall_segments.push((*a, *b));
                out.thin_partition_segments.push((*a, *b));
                current_wall_segs.push((*a, *b));
                anchor_pts.push(*a);
                anchor_pts.push(*b);
            }
        }
        if !any_added {
            break;
        }
    }

    // 3. ModelSpace Exploded Staircase Flight Detection (raw Lines/Polylines!)
    let has_stair_already = out
        .fixtures
        .iter()
        .any(|f| f.category == FixtureCategory::Staircase);
    if !has_stair_already {
        let mut h_treads: Vec<(f64, f64, f64, &SegItem)> = Vec::new();
        let mut v_treads: Vec<(f64, f64, f64, &SegItem)> = Vec::new();
        for s in &segs {
            if s.from_cut_layer || s.from_small_closed_box || !(700.0..=2100.0).contains(&s.len) {
                continue;
            }
            let dx = (s.b.x - s.a.x).abs();
            let dy = (s.b.y - s.a.y).abs();
            if dy <= 25.0 && dx >= 700.0 {
                h_treads.push((
                    0.5 * (s.a.y + s.b.y),
                    s.a.x.min(s.b.x),
                    s.a.x.max(s.b.x),
                    s,
                ));
            } else if dx <= 25.0 && dy >= 700.0 {
                v_treads.push((
                    0.5 * (s.a.x + s.b.x),
                    s.a.y.min(s.b.y),
                    s.a.y.max(s.b.y),
                    s,
                ));
            }
        }
        let mut find_flight = |items: &mut Vec<(f64, f64, f64, &SegItem)>, horiz: bool| -> bool {
            items.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut visited = vec![false; items.len()];
            for i in 0..items.len() {
                if visited[i] {
                    continue;
                }
                let (_, span_min, span_max, _) = items[i];
                let mut cluster = vec![i];
                visited[i] = true;
                for j in (i + 1)..items.len() {
                    if visited[j] {
                        continue;
                    }
                    let (_, smin, smax, _) = items[j];
                    let ov = span_max.min(smax) - span_min.max(smin);
                    if ov >= 550.0 {
                        cluster.push(j);
                        visited[j] = true;
                    }
                }
                let mut uniq_pos: Vec<f64> = Vec::new();
                for &idx in &cluster {
                    let p = items[idx].0;
                    if uniq_pos.last().is_none_or(|&prev| (p - prev).abs() > 45.0) {
                        uniq_pos.push(p);
                    }
                }
                let mut run = 0usize;
                let mut best_run = 0usize;
                let mut best_end = 0usize;
                for w_idx in 0..uniq_pos.len().saturating_sub(1) {
                    let step = uniq_pos[w_idx + 1] - uniq_pos[w_idx];
                    if (190.0..=350.0).contains(&step) {
                        run += 1;
                        if run > best_run {
                            best_run = run;
                            best_end = w_idx + 1;
                        }
                    } else {
                        run = 0;
                    }
                }
                if best_run >= 5 {
                    let start_pos = uniq_pos[best_end - best_run];
                    let end_pos = uniq_pos[best_end];
                    let first_seg = items[cluster[0]].3;
                    let (min_x, max_x, min_y, max_y) = if horiz {
                        (span_min, span_max, start_pos, end_pos)
                    } else {
                        (start_pos, end_pos, span_min, span_max)
                    };
                    let sbb = BoundingBox3D {
                        min: Point3D::xy(min_x, min_y),
                        max: Point3D::xy(max_x, max_y),
                    };
                    *fix_idx += 1;
                    out.fixtures.push(RecognizedFixture {
                        fixture_id: format!("FIX-{:02}", *fix_idx),
                        category: FixtureCategory::Staircase,
                        label: "Cầu thang bộ (nét rời ModelSpace)".into(),
                        center: bounds_center(&sbb),
                        bounds: sbb,
                        width_mm: max_x - min_x,
                        depth_mm: max_y - min_y,
                        space_id: None,
                        detection_basis: "exploded_geometry".into(),
                        evidence: vec![format!(
                            "ModelSpace exploded staircase: {} parallel treads spaced ~{:.0} mm ({:.0}x{:.0} mm)",
                            best_run + 1,
                            (end_pos - start_pos) / (best_run as f64),
                            max_x - min_x,
                            max_y - min_y
                        )],
                        provenance: ProvenanceRef {
                            handle: first_seg.handle.clone(),
                            source_entity_handle: None,
                            block_name: None,
                            block_instance_path: vec![],
                            layer: first_seg.layer.clone(),
                            is_from_xref: first_seg.is_from_xref,
                        },
                        confidence: 0.88,
                        needs_confirmation: false,
                    });
                    return true;
                }
            }
            false
        };
        if !find_flight(&mut h_treads, true) {
            let _ = find_flight(&mut v_treads, false);
        }
    }
}

pub fn point_to_segment_dist_2d(p: Point3D, a: Point3D, b: Point3D) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let l2 = dx * dx + dy * dy;
    if l2 <= 1e-9 {
        return distance_2d(p, a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / l2).clamp(0.0, 1.0);
    let proj = Point3D::xy(a.x + t * dx, a.y + t * dy);
    distance_2d(p, proj)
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
