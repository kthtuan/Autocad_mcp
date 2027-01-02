use crate::model::{
    CrossedVoidBay, DoorMetrics, FixtureCategory, MeasurementKind, OpeningKind, ProvenanceRef,
    RecognitionOptions, RecognizedColumn, RecognizedFixture, RecognizedOpening, RecognizedWall,
    SingleLineWallCandidate, WallAttributeMeasurements, WallOverlapStatus, WallSegmentRef,
};
use geometry_core::{arc_sweep_angle, compute_bounds, distance_2d, entity_area};
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, Point3D};
use std::collections::{HashMap, HashSet};

/// Retained `HIDDEN` / `DASHED` / projected entity preserved for P0.1/P0.2 2.5D layered analysis
/// even after exclusion from 2D cut-wall room boundaries.
#[derive(Debug, Clone)]
pub struct HiddenProjectionEntity {
    pub handle: String,
    pub layer: String,
    pub linetype: Option<String>,
    pub bounds: BoundingBox3D,
    pub points: Vec<Point3D>,
    pub is_from_xref: bool,
}

/// Retained architectural hatch (e.g. `AR-RROOF` glass roof, canopy, greenery/planter) for P0.1/P0.5 analysis.
#[derive(Debug, Clone)]
pub struct ArchitecturalHatchEntity {
    pub handle: String,
    pub layer: String,
    pub linetype: Option<String>,
    pub pattern_name: String,
    pub area_m2: f64,
    pub bounds: BoundingBox3D,
    pub is_from_xref: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ExtractedElements {
    pub columns: Vec<RecognizedColumn>,
    pub walls: Vec<RecognizedWall>,
    pub single_line_schematic_walls: Vec<SingleLineWallCandidate>,
    pub crossed_void_bays: Vec<CrossedVoidBay>,
    pub openings: Vec<RecognizedOpening>,
    pub fixtures: Vec<RecognizedFixture>,
    pub wall_segments: Vec<(Point3D, Point3D)>,
    pub thin_partition_segments: Vec<(Point3D, Point3D)>,
    pub excluded_non_boundary_handles: Vec<String>,
    pub healed_wall_gaps_count: usize,
    pub hidden_projection_entities: Vec<HiddenProjectionEntity>,
    pub architectural_hatches: Vec<ArchitecturalHatchEntity>,
    pub greenery_bounds: Vec<BoundingBox3D>,
    pub room_labels: Vec<RoomLabelHint>,
}

/// Tessellate a 2D circular arc into chord segments with bounded sagitta error (`<= max_sagitta_mm`)
/// so curved architectural walls (`ARC` / bulged `LWPOLYLINE`) enclose spaces and measure accurately.
pub(crate) fn tessellate_arc_segments_mm(
    center: Point3D,
    radius_mm: f64,
    start_rad: f64,
    end_rad: f64,
    max_sagitta_mm: f64,
) -> Vec<(Point3D, Point3D)> {
    let r = radius_mm.abs();
    if r < 10.0 {
        return vec![];
    }
    let sweep = arc_sweep_angle(start_rad, end_rad);
    if sweep <= 1e-4 {
        return vec![];
    }
    let cos_half = (1.0 - (max_sagitta_mm / r).clamp(1e-4, 0.5)).clamp(-1.0, 1.0);
    let max_dtheta = (2.0 * cos_half.acos()).max(0.06);
    let steps = ((sweep / max_dtheta).ceil() as usize).clamp(4, 64);
    let mut out = Vec::with_capacity(steps);
    let mut prev = Point3D::new(
        center.x + r * start_rad.cos(),
        center.y + r * start_rad.sin(),
        center.z,
    );
    for k in 1..=steps {
        let a = start_rad + sweep * (k as f64 / steps as f64);
        let cur = Point3D::new(center.x + r * a.cos(), center.y + r * a.sin(), center.z);
        out.push((prev, cur));
        prev = cur;
    }
    out
}

/// Tessellate a bulged LWPOLYLINE segment `(p1 -> p2, bulge = tan(theta / 4))` in mm into chord segments.
pub(crate) fn tessellate_bulge_segments_mm(
    p1: Point3D,
    p2: Point3D,
    bulge: f64,
    max_sagitta_mm: f64,
) -> Vec<(Point3D, Point3D)> {
    if bulge.abs() <= 1e-4 {
        return vec![(p1, p2)];
    }
    let chord = distance_2d(p1, p2);
    if chord < 10.0 {
        return vec![(p1, p2)];
    }
    let theta = 4.0 * bulge.atan(); // signed included angle in (-2pi, 2pi)
    let sin_half = (0.5 * theta).sin();
    if sin_half.abs() < 1e-6 {
        return vec![(p1, p2)];
    }
    let r = (0.5 * chord / sin_half).abs();
    let dx = (p2.x - p1.x) / chord;
    let dy = (p2.y - p1.y) / chord;
    let mid_x = 0.5 * (p1.x + p2.x);
    let mid_y = 0.5 * (p1.y + p2.y);
    let apothem = (r * r - 0.25 * chord * chord).max(0.0).sqrt();
    let sign = if bulge > 0.0 { 1.0 } else { -1.0 };
    // For |theta| > pi (|bulge| > 1), center lies on the opposite side of chord
    let side = if bulge.abs() > 1.0 { -sign } else { sign };
    let cx = mid_x - dy * apothem * side;
    let cy = mid_y + dx * apothem * side;
    let a1 = (p1.y - cy).atan2(p1.x - cx);
    let cos_half = (1.0 - (max_sagitta_mm / r).clamp(1e-4, 0.5)).clamp(-1.0, 1.0);
    let max_dtheta = (2.0 * cos_half.acos()).max(0.06);
    let steps = ((theta.abs() / max_dtheta).ceil() as usize).clamp(4, 64);
    let mut out = Vec::with_capacity(steps);
    let mut prev = p1;
    for k in 1..=steps {
        let a = a1 + theta * (k as f64 / steps as f64);
        let cur = Point3D::new(cx + r * a.cos(), cy + r * a.sin(), p1.z);
        out.push((prev, cur));
        prev = cur;
    }
    out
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

fn is_non_boundary_linetype(lt: Option<&str>) -> bool {
    let Some(raw) = lt else {
        return false;
    };
    let u = raw.trim().to_uppercase();
    if u.is_empty() || u == "BYLAYER" || u == "BYBLOCK" || u == "CONTINUOUS" {
        return false;
    }
    u.contains("HIDDEN")
        || u.contains("DASH")
        || u.contains("CENTER")
        || u.contains("PHANTOM")
        || u.contains("DOT")
        || u.contains("BORDER")
        || u.contains("DIVIDE")
        || u.contains("NETDUT")
        || u.contains("DUT")
        || u.starts_with("ACAD_ISO02")
        || u.starts_with("ACAD_ISO03")
        || u.starts_with("ACAD_ISO04")
        || u.starts_with("ACAD_ISO05")
        || u.starts_with("ACAD_ISO06")
        || u.starts_with("ACAD_ISO07")
        || u.starts_with("ACAD_ISO08")
        || u.starts_with("ACAD_ISO09")
        || u.starts_with("ACAD_ISO10")
}

fn is_section_or_symbol_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("MAT CAT")
        || u.contains("MATCAT")
        || u.contains("SECTION")
        || u.contains("SYMBOL")
        || u.contains("SIGN")
}

fn is_title_or_grid_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("KHUNG")
        || u.contains("TITLE")
        || u.contains("TRUC")
        || u.contains("GRID")
        || u.contains("AXIS")
        || u.contains("KICHTHUOC")
        || u.contains("KICH THUOC")
        || u.contains("DIM")
        || u.contains("DEFPOINTS")
        || is_section_or_symbol_layer(layer)
}

fn is_annotation_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.starts_with("KTS_COMPLETED")
        || u.starts_with("KTS_REVIEW")
        || u.contains("GHICHU")
        || u.contains("GHI CHU")
        || u.contains("TEXT")
        || u.contains("ANNO")
        || u.contains("NOTE")
        || u.contains("KI HIEU")
        || u.contains("KIHIEU")
}

fn is_cut_wall_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    if u.contains("VACH KINH") || u.contains("VACH TAM") || u.contains("KINH") {
        return false;
    }
    u.contains("NET CAT")
        || u.contains("NETCAT")
        || u.contains("WALL")
        || u.contains("TUONG")
        || u.contains("NET TUONG")
        || u.contains("NETTUONG")
        || u.contains("VACH")
        || u.contains("A-WALL")
        || u.contains("KT-TUONG")
        || u.contains("CAT")
}

fn is_door_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("CUA")
        || u.contains("NCUA")
        || u.contains("DOOR")
        || u.contains("WIN")
        || u.contains("GLAZ")
        || u.contains("VACH KINH")
}

fn is_sanitary_fixture_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("SANR")
        || u.contains("SANITARY")
        || u.contains("PLUMB")
        || u.contains("PLMB")
        || u.contains("P-FIXT")
        || u.contains("TBVS")
        || u.contains("SHOWER")
        || u.contains("VACH TAM")
}

fn is_railing_or_balustrade_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("HRAL")
        || u.contains("RAIL")
        || u.contains("LANCAN")
        || u.contains("LAN CAN")
        || u.contains("TAY VIN")
        || u.contains("TAYVIN")
        || u.contains("BALUSTRADE")
        || u.contains("GUARDRAIL")
        || u.contains("PARAPET")
        || u.contains("BALC")
        || u.contains("BANCONG")
        || u.contains("BAN CONG")
        || u.contains("TERRACE")
        || u.contains("LOGIA")
        || u.contains("LO GIA")
}

fn is_column_outline_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("A-COLS") || u.contains("S-COLS") || u.ends_with("COLS") || u.contains("COLUMN") || u == "COT" || u.contains("KT-COT")
}

fn is_stair_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    u.contains("STRS") || u.contains("STAIR") || u.contains("THANG")
}

fn is_furniture_or_fixture_layer(layer: &str) -> bool {
    let u = upper_ascii(layer);
    // IMPORTANT: Never match "NETTHAY" / "NET THAY" (Vietnamese "nét thấy" = visible architectural walls/parapets/glass)!
    if u.contains("NETTHAY") || u.contains("NET THAY") {
        return false;
    }
    is_sanitary_fixture_layer(layer)
        || u.contains("VAT DUNG")
        || u.contains("VATDUNG")
        || u.contains("FURN")
        || u.contains("NOI THAT")
        || u.contains("NOITHAT")
        || u.contains("THIET BI")
        || u.contains("THIETBI")
        || u.contains("DO DUNG")
        || u.contains("DODUNG")
        || u.contains("EQUIP")
        || u.contains("EQPM")
        || u.contains("APPL")
        || u.contains("CASE")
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

fn is_hidden_or_defpoints_layer(layer: &str) -> bool {
    let u = layer.trim().to_ascii_uppercase();
    u == "DEFPOINTS"
        || u.contains("DEFPOINTS")
        || u.contains("NONPLOT")
        || u.contains("NOPLOT")
        || u.contains("NO-PLOT")
        || u.contains("CONSTRUCTION")
        || u.contains("WIPEOUT")
}

fn measure_oriented_box(
    children: &[&CadEntity],
    fallback_bb: &BoundingBox3D,
    rotation_rad: f64,
    to_mm: f64,
) -> OrientedBox2D {
    // P1.1: Filter hidden/Defpoints/non-plot children and stray far-away outlier primitives so
    // invisible/construction points inside a block NEVER bloat its bounding box!
    let mut visible_children: Vec<&CadEntity> = children
        .iter()
        .copied()
        .filter(|ch| !is_hidden_or_defpoints_layer(&ch.layer))
        .collect();
    if visible_children.is_empty() {
        visible_children = children.to_vec();
    }

    let mut child_pts: Vec<Vec<(f64, f64)>> = Vec::with_capacity(visible_children.len());
    let mut child_centers: Vec<(f64, f64)> = Vec::with_capacity(visible_children.len());
    for ch in &visible_children {
        let mut p = Vec::new();
        collect_geometry_sample_points_mm(ch, to_mm, &mut p);
        if !p.is_empty() {
            let cx = p.iter().map(|q| q.0).sum::<f64>() / p.len() as f64;
            let cy = p.iter().map(|q| q.1).sum::<f64>() / p.len() as f64;
            child_centers.push((cx, cy));
            child_pts.push(p);
        }
    }

    let mut pts = Vec::new();
    if child_pts.len() >= 6 {
        let mut xs: Vec<f64> = child_centers.iter().map(|c| c.0).collect();
        let mut ys: Vec<f64> = child_centers.iter().map(|c| c.1).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        ys.sort_by(|a, b| a.total_cmp(b));
        let med_x = xs[xs.len() / 2];
        let med_y = ys[ys.len() / 2];
        let mut dists: Vec<f64> = child_centers
            .iter()
            .map(|&(cx, cy)| (cx - med_x).hypot(cy - med_y))
            .collect();
        dists.sort_by(|a, b| a.total_cmp(b));
        let mad = dists[dists.len() / 2].max(250.0);
        let outlier_limit = (mad * 6.0).max(3500.0);
        for (p, &(cx, cy)) in child_pts.iter().zip(child_centers.iter()) {
            if (cx - med_x).hypot(cy - med_y) <= outlier_limit {
                pts.extend_from_slice(p);
            }
        }
    }
    if pts.len() < 2 {
        for p in &child_pts {
            pts.extend_from_slice(p);
        }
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
        if is_hidden_or_defpoints_layer(&ch.layer) {
            continue;
        }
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
        if is_hidden_or_defpoints_layer(&ch.layer) {
            continue;
        }
        match &ch.geometry {
            EntityGeometry::Line { start, end } => push_seg(*start, *end),
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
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
        if is_hidden_or_defpoints_layer(&ch.layer) {
            continue;
        }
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
                if (440.0..=1350.0).contains(&r_mm) && (55.0..=125.0).contains(&sweep_deg) {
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
                    if (*closed || vertices.len() >= 4) && min_s >= 25.0 {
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
        if is_annotation_geometry(&ch.geometry) || is_hidden_or_defpoints_layer(&ch.layer) {
            continue; // Physical visible bounds only — excludes text callouts and hidden/DEFPOINTS outliers!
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

/// Identify top-level architectural base-plan container blocks:
///   (a) Attached Xref base plans (`is_from_xref = true`), OR
///   (b) Large non-Xref multi-layer architectural floor-plan container blocks (e.g. BIM/Revit exported
///       base-plan blocks spanning >= 5000x4000 mm with >= 40 expanded children across >= 3 distinct
///       non-"0" layers including at least 1 architectural wall/partition layer).
/// Project-agnostic: relies strictly on geometry extents, child count, and layer diversity.
pub(crate) fn detect_base_plan_container_handles(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    to_mm: f64,
) -> HashSet<String> {
    let mut containers: HashSet<String> = top_entities
        .iter()
        .filter(|e| {
            e.is_from_xref
                && e.block_instance_path.is_empty()
                && matches!(e.geometry, EntityGeometry::BlockReference { .. })
        })
        .map(|e| e.handle.to_uppercase())
        .collect();

    let mut kids_by_top: HashMap<String, (usize, HashSet<String>, bool)> = HashMap::new();
    for ch in expanded_entities {
        if let Some(first_h) = ch.block_instance_path.first() {
            let entry = kids_by_top
                .entry(first_h.to_uppercase())
                .or_insert_with(|| (0, HashSet::new(), false));
            entry.0 += 1;
            let lu = upper_ascii(&ch.layer);
            if lu != "0" && !lu.is_empty() {
                entry.1.insert(lu);
            }
            if is_cut_wall_layer(&ch.layer) {
                entry.2 = true;
            }
        }
    }

    for e in top_entities {
        if !e.block_instance_path.is_empty()
            || !matches!(e.geometry, EntityGeometry::BlockReference { .. })
        {
            continue;
        }
        let hu = e.handle.to_uppercase();
        if containers.contains(&hu) {
            continue;
        }
        if let Some((cnt, distinct_layers, has_wall_layer)) = kids_by_top.get(&hu) {
            if *cnt >= 40 && distinct_layers.len() >= 3 && *has_wall_layer {
                if let Some(bb) = entity_bounds_mm(e, to_mm) {
                    let w = bb.max.x - bb.min.x;
                    let h = bb.max.y - bb.min.y;
                    if w.max(h) >= 5000.0 && w.min(h) >= 4000.0 {
                        containers.insert(hu);
                    }
                }
            }
        }
    }
    containers
}

/// Detect wall layers whose dashed/hidden linework forms paired parallel double-line interior partitions
/// (>= 4 segments yielding >= 2 parallel opposing face pairs spaced 80..320 mm apart) inside a promoted
/// architectural container block — separating BIM interior dashed partitions (e.g. `I-WALL`) from isolated
/// single-line `HIDDEN` section cuts (like `14B4AC`) and overhead canopy frames!
fn detect_paired_dashed_partition_layers(
    top_entities: &[CadEntity],
    to_mm: f64,
    scope_mm: Option<BoundingBox3D>,
) -> HashSet<String> {
    let mut segs_by_layer: HashMap<String, Vec<(Point3D, Point3D)>> = HashMap::new();
    for ent in top_entities {
        if ent.block_instance_path.is_empty() {
            continue; // Only evaluate promoted container-hosted interior partitions
        }
        let ly_u = upper_ascii(&ent.layer);
        if !is_cut_wall_layer(&ent.layer)
            || ly_u.contains("HIDDEN")
            || ly_u.contains("NET DUT")
            || ly_u.contains("NETDUT")
            || ly_u.contains("OVERHEAD")
            || ly_u.contains("ROOF")
            || ly_u.contains("CANOPY")
            || is_section_or_symbol_layer(&ent.layer)
        {
            continue;
        }
        if !is_non_boundary_linetype(ent.linetype.as_deref()) {
            continue;
        }
        if let Some(bb) = entity_bounds_mm(ent, to_mm) {
            if let Some(sw) = scope_mm {
                if !bb.intersects_2d(&sw) {
                    continue;
                }
            }
        }
        match &ent.geometry {
            EntityGeometry::Line { start, end } => {
                let a = Point3D::xy(start.x * to_mm, start.y * to_mm);
                let b = Point3D::xy(end.x * to_mm, end.y * to_mm);
                if distance_2d(a, b) >= 250.0 {
                    segs_by_layer.entry(ly_u).or_default().push((a, b));
                }
            }
            EntityGeometry::Polyline { vertices, closed, .. } => {
                let n = vertices.len();
                let cnt = if *closed && n >= 2 { n } else { n.saturating_sub(1) };
                for i in 0..cnt {
                    let a = Point3D::xy(vertices[i].x * to_mm, vertices[i].y * to_mm);
                    let b = Point3D::xy(vertices[(i + 1) % n].x * to_mm, vertices[(i + 1) % n].y * to_mm);
                    if distance_2d(a, b) >= 250.0 {
                        segs_by_layer.entry(ly_u.clone()).or_default().push((a, b));
                    }
                }
            }
            _ => {}
        }
    }

    let mut paired_layers = HashSet::new();
    for (ly_u, segs) in segs_by_layer {
        if segs.len() < 2 {
            continue;
        }
        let mut parallel_wall_pairs = 0usize;
        for i in 0..segs.len() {
            let (a1, a2) = segs[i];
            let l1 = distance_2d(a1, a2);
            let ux = (a2.x - a1.x) / l1;
            let uy = (a2.y - a1.y) / l1;
            for &(b1, b2) in &segs[i + 1..] {
                let l2 = distance_2d(b1, b2);
                let vx = (b2.x - b1.x) / l2;
                let vy = (b2.y - b1.y) / l2;
                if (ux * vx + uy * vy).abs() < 0.985 {
                    continue;
                }
                let perp = ((b1.x - a1.x) * (-uy) + (b1.y - a1.y) * ux).abs();
                if !(75.0..=320.0).contains(&perp) {
                    continue;
                }
                let t1 = (b1.x - a1.x) * ux + (b1.y - a1.y) * uy;
                let t2 = (b2.x - a1.x) * ux + (b2.y - a1.y) * uy;
                let ov = l1.min(t1.max(t2)) - 0.0_f64.max(t1.min(t2));
                if ov >= 200.0 {
                    parallel_wall_pairs += 1;
                    break;
                }
            }
            if parallel_wall_pairs >= 1 {
                paired_layers.insert(ly_u);
                break;
            }
        }
    }
    paired_layers
}

/// Topological decorative exterior facade trim suppression (NOT a fixed-thickness cutoff!):
/// Removes an opening candidate `A` ONLY when another thicker parallel opening `B`
/// (`depth_B >= 2.0 * depth_A && depth_B >= 100 mm`) sits immediately behind `A`
/// (lateral overlap >= 75% of min width, perpendicular offset 40..280 mm).
/// Standalone thin glazing partitions with no parallel host window behind them are 100% preserved!
fn filter_paired_exterior_facade_trims(openings: &mut Vec<RecognizedOpening>) {
    if openings.len() < 2 {
        return;
    }
    let mut drop_indices: HashSet<usize> = HashSet::new();
    for i in 0..openings.len() {
        let a = &openings[i];
        let a_bw = a.bounds.max.x - a.bounds.min.x;
        let a_bh = a.bounds.max.y - a.bounds.min.y;
        let a_horiz = a_bw >= a_bh;
        let a_len = a_bw.max(a_bh);
        let a_dep = a_bw.min(a_bh);
        if a_dep > 85.0 {
            continue;
        }
        for j in 0..openings.len() {
            if i == j {
                continue;
            }
            let b = &openings[j];
            let b_bw = b.bounds.max.x - b.bounds.min.x;
            let b_bh = b.bounds.max.y - b.bounds.min.y;
            let b_horiz = b_bw >= b_bh;
            let b_len = b_bw.max(b_bh);
            let b_dep = b_bw.min(b_bh);
            if a_horiz != b_horiz || b_dep < 100.0 || b_dep < a_dep * 2.0 {
                continue;
            }
            let (lat_ov, perp_dist) = if a_horiz {
                let ov = a.bounds.max.x.min(b.bounds.max.x) - a.bounds.min.x.max(b.bounds.min.x);
                let pd = (a.center.y - b.center.y).abs();
                (ov, pd)
            } else {
                let ov = a.bounds.max.y.min(b.bounds.max.y) - a.bounds.min.y.max(b.bounds.min.y);
                let pd = (a.center.x - b.center.x).abs();
                (ov, pd)
            };
            if lat_ov >= 0.75 * a_len.min(b_len) && (40.0..=280.0).contains(&perp_dist) {
                drop_indices.insert(i);
                break;
            }
        }
    }
    if !drop_indices.is_empty() {
        let mut kept = Vec::with_capacity(openings.len() - drop_indices.len());
        for (idx, op) in openings.drain(..).enumerate() {
            if !drop_indices.contains(&idx) {
                kept.push(op);
            }
        }
        *openings = kept;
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

    // Identify top-level architectural base-plan container blocks (attached Xrefs + giant BIM/Revit containers)
    // so nested door/fixture blocks inside them (`block_instance_path = [root_h, nested_blk_h, ...]`)
    // group under `"{root_h}:{nested_blk_h}"` rather than collapsing into the giant container itself.
    let container_root_handles = detect_base_plan_container_handles(top_entities, expanded_entities, to_mm);
    let paired_dashed_wall_layers = detect_paired_dashed_partition_layers(top_entities, to_mm, scope_mm);
    let has_dedicated_column_layer = top_entities.iter().any(|e| {
        is_column_outline_layer(&e.layer)
            && matches!(
                e.geometry,
                EntityGeometry::Polyline { closed: true, .. } | EntityGeometry::BlockReference { .. }
            )
    });

    // Group expanded child entities by outermost architectural BlockReference handle
    // (or `"{root_h}:{nested_h}"` when hosted inside a base-plan container).
    let mut children_by_root: HashMap<String, Vec<&CadEntity>> = HashMap::new();
    for ch in expanded_entities {
        if let Some(first_h) = ch.block_instance_path.first() {
            let first_u = first_h.to_uppercase();
            if container_root_handles.contains(&first_u) {
                if let Some(second_h) = ch.block_instance_path.get(1) {
                    let key = format!("{}:{}", first_u, second_h.to_uppercase());
                    children_by_root.entry(key).or_default().push(ch);
                }
            } else {
                children_by_root.entry(first_u).or_default().push(ch);
            }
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
        let is_xref_nested = root_h.contains(':');
        let bname = if is_xref_nested {
            kids.iter()
                .find_map(|k| k.block_name_path.get(1).cloned())
                .or_else(|| kids.iter().find_map(|k| k.parent_block_name.clone()))
                .unwrap_or_else(|| "SYNTH_BLK".into())
        } else {
            kids.iter()
                .find_map(|k| k.block_name_path.first().cloned())
                .or_else(|| kids.iter().find_map(|k| k.parent_block_name.clone()))
                .unwrap_or_else(|| "SYNTH_BLK".into())
        };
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
            // P0.5.3: Do NOT drop a BlockReference mistakenly placed on a DIM/KICHTHUOC layer when
            // its expanded child geometry lives on architectural door/window/glazing layers!
            let allow_mislayered_door_block = matches!(ent.geometry, EntityGeometry::BlockReference { .. })
                && children_by_root
                    .get(&ent.handle.to_uppercase())
                    .map(|kids| {
                        let dc = kids
                            .iter()
                            .filter(|c| is_door_layer(&c.layer) || upper_ascii(&c.layer).contains("KINH"))
                            .count();
                        dc >= 2 && dc * 2 >= kids.len()
                    })
                    .unwrap_or(false);
            if !allow_mislayered_door_block {
                continue;
            }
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
                    // Never classify a promoted base-plan container (Xref or giant Revit floor-plan block) as a single fixture/opening!
                    if ent.block_instance_path.is_empty()
                        && container_root_handles.contains(&ent.handle.to_uppercase())
                    {
                        continue;
                    }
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
                    let children = children_by_root
                        .get(&ent.handle.to_uppercase())
                        .map(|v| v.as_slice())
                        .unwrap_or(&[]);
                    let door_child_count = children
                        .iter()
                        .filter(|c| is_door_layer(&c.layer) || upper_ascii(&c.layer).contains("KINH"))
                        .count();
                    let has_door_child_layer = !children.is_empty()
                        && door_child_count >= 2
                        && (door_child_count * 2 >= children.len());
                    // Skip blinded annotation tag blocks (small rectangular tags on annotation layers),
                    // EXCEPT when inner child geometry proves it is a mis-layered door/window/glazing block (P0.5.3)!
                    if is_annotation_layer(&ent.layer)
                        && max_s <= 1500.0
                        && min_s <= 550.0
                        && !has_door_child_layer
                    {
                        continue;
                    }

                    let prof = analyze_block_children(children, to_mm);
                    let anon = is_anonymous_or_meaningless_name(block_name);

                    // Prefer tighter union-of-children WCS bbox when the block has >= 3 real primitives
                    // (eliminates inflated AutoCAD block extents on fixtures like *U8 without shrinking minimal blocks).
                    let bb = if children.len() >= 3 {
                        if let Some(cbb) = children_union_bounds_mm(children, to_mm) {
                            let cw = cbb.max.x - cbb.min.x;
                            let ch = cbb.max.y - cbb.min.y;
                            if cw.max(ch) >= 250.0 && cw.min(ch) >= 20.0 && cw <= w * 1.05 && ch <= h * 1.05 {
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

                    // 2. Structural Column detection (layer-independent for anonymous/named blocks, rejects organic shrubs & square appliances!)
                    let aspect = if min_s > 1e-3 { max_s / min_s } else { 99.0 };
                    let bn_u = upper_ascii(&block_name);
                    let looks_like_equipment_or_sanitary_name = bn_u.contains("WASHER")
                        || bn_u.contains("WASH")
                        || bn_u.contains("COOK")
                        || bn_u.contains("STOVE")
                        || bn_u.contains("SINK")
                        || bn_u.contains("SHOWER")
                        || bn_u.contains("LAVABO")
                        || bn_u.contains("EQPM")
                        || bn_u.contains("SANR")
                        || bn_u.contains("FURN");
                    let is_col_geom = (150.0..=750.0).contains(&min_s)
                        && (150.0..=850.0).contains(&max_s)
                        && aspect <= 2.5
                        && prof.swing_arcs_500_1300.is_empty()
                        && prof.total_children <= 6
                        && prof.arc_count <= 2
                        && prof.ellipse_count == 0
                        && prof.bulged_poly_count == 0
                        && prof.drum_circles_160_280 == 0
                        && prof.burner_circles_35_165 == 0
                        && prof.small_drain_circles_12_65 == 0
                        && !looks_like_equipment_or_sanitary_name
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
                            stable_target_id: None,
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

                    // 2.9 Sanitary Glass Shower Enclosure / Partition detection (P1):
                    // Plumbing/sanitary layers (`P-SANR`, `SANR`, `SHOWER`, etc.) containing a glass shower
                    // swing door/panel (r=450..850 mm) are emitted as `sanitary_shower_partition` + `ShowerOrBathtub`
                    // fixture cue so they are tracked separately from architectural doors and NEVER split WCs!
                    let sanitary_child_cnt = children
                        .iter()
                        .filter(|c| is_sanitary_fixture_layer(&c.layer))
                        .count();
                    let is_sanitary_shower_enclosure = (is_sanitary_fixture_layer(&ent.layer)
                        || (sanitary_child_cnt >= 2 && sanitary_child_cnt * 2 >= children.len()))
                        && !prof.swing_arcs_500_1300.is_empty()
                        && prof.arc_count <= 4
                        && (750.0..=2500.0).contains(&max_s)
                        && min_s <= 1050.0;
                    if is_sanitary_shower_enclosure {
                        open_idx += 1;
                        let r_leaf = prof.swing_arcs_500_1300[0];
                        let round1 = |v: f64| (v * 10.0).round() / 10.0;
                        out.openings.push(RecognizedOpening {
                            opening_id: format!("OP-{open_idx:02}"),
                            stable_target_id: None,
                            opening_kind: OpeningKind::GlazingPartition,
                            opening_role: "sanitary_shower_partition".into(),
                            center: ctr,
                            bounds: bb,
                            width_mm: round1(max_s),
                            depth_mm: 0.0,
                            door_metrics: DoorMetrics {
                                opening_width_mm: Some(round1(max_s)),
                                rough_opening_width_mm: Some(round1(max_s)),
                                clear_width_mm: None,
                                leaf_width_mm: Some(round1(r_leaf)),
                                frame_width_mm: None,
                                frame_depth_mm: None,
                                host_wall_thickness_mm: None,
                                block_bbox_width_mm: round1(max_s),
                                block_bbox_depth_mm: round1(min_s),
                                swing_envelope_mm: Some(round1(min_s)),
                                metric_basis: "sanitary_shower_partition: separated from architectural doors & excluded from WC room splitting".into(),
                            },
                            door_assembly: None,
                            measurement_kind: if use_obb { MeasurementKind::DirectMeasurement } else { MeasurementKind::HeuristicEstimate },
                            closure_line: None,
                            adjacent_space_ids: vec![],
                            block_name: Some(block_name.clone()),
                            attributes: attributes.clone(),
                            project_mark: None,
                            mark_source_handle: None,
                            mark_status: String::new(),
                            evidence_codes: vec!["sanitary_shower_partition".into()],
                            is_rough_candidate: false,
                            evidence: vec![format!(
                                "Sanitary shower glass enclosure {:.0}x{:.0} mm (r={:.0} mm) on '{}' — kept separate from doors & does not split WC",
                                max_s, min_s, r_leaf, ent.layer
                            )],
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: 0.90,
                            uncertainties: vec!["Vách tắm kính vệ sinh — tách khỏi cửa đi/cửa sổ chính và không cắt đôi phòng WC.".into()],
                        });
                        fix_idx += 1;
                        out.fixtures.push(RecognizedFixture {
                            fixture_id: format!("FIX-{fix_idx:02}"),
                            stable_target_id: None,
                            category: FixtureCategory::ShowerOrBathtub,
                            label: "Vách kính tắm đứng (Shower Enclosure)".into(),
                            center: ctr,
                            bounds: bb,
                            width_mm: max_s,
                            depth_mm: min_s,
                            space_id: None,
                            detection_basis: "geometry_plus_layer".into(),
                            evidence: vec![format!("Sanitary shower screen {:.0}x{:.0} mm on '{}'", max_s, min_s, ent.layer)],
                            provenance: make_provenance(ent, Some(block_name.clone())),
                            confidence: 0.90,
                            needs_confirmation: false,
                        });
                        continue;
                    }

                    // 3. Door, Window & Glazing Partition detection with child-layer inspection (catches blocks placed on
                    // `0` or wall layers like `KX- NET TUONG` whose inner geometry lives on `CUA DI` / `KINH`!).
                    let explicit_door_name = !anon
                        && (blk_u.contains("CUA")
                            || blk_u.contains("DOOR")
                            || blk_u.contains("WIN")
                            || blk_u.contains("SLID")
                            || blk_u.contains("TRUOT")
                            || blk_u.contains("VK")
                            || blk_u == "CDI"
                            || blk_u == "SDD");
                    let is_furn_or_green =
                        is_furniture_or_fixture_layer(&ent.layer) || is_greenery_layer(&ent.layer);
                    // A genuine swing door never lives on a furniture/sanitary layer and never has 31 blanket-fold arcs!
                    let valid_swing_door_geom = !is_furn_or_green
                        && !prof.swing_arcs_500_1300.is_empty()
                        && prof.arc_count <= 6
                        && min_s <= 1450.0
                        && max_s <= 3600.0
                        && prof.swing_arcs_500_1300[0] >= max_s * 0.30;
                    // Pure-geometry thin multi-panel sliding / pocket door / window / fixed glazing on neutral layer
                    // P1.1: Lower min span from 900 mm -> 620 mm & aspect from 5.5 -> 3.8 when pocket/track geometry
                    // (closed_rect_count >= 2 or parallel rails) is present so compact drywall pocket doors (e.g. L3) are detected!
                    let valid_thin_slider_geom = !is_furn_or_green
                        && !is_annotation_layer(&ent.layer)
                        && min_s <= 280.0
                        && (620.0..=4500.0).contains(&max_s)
                        && (max_s / min_s.max(1.0)) >= 3.8
                        && (prof.closed_rect_count >= 2 || (prof.line_count >= 4 && max_s >= 650.0 && min_s <= 220.0));
                    // P0.5.3: Allow mis-layered opening blocks even when outer BlockReference sits on an annotation/DIM layer
                    // PROVIDED their actual child geometry lives on door/window/glazing layers (`has_door_child_layer`)
                    // and has physical opening dimensions (recovers mis-layered pocket/sliding doors like OP-07 on DIM!).
                    let valid_child_layer_opening = !is_furn_or_green
                        && has_door_child_layer
                        && min_s <= 360.0
                        && (450.0..=5000.0).contains(&max_s)
                        && (max_s / min_s.max(1.0)) >= 3.0;

                    if valid_swing_door_geom
                        || (is_door_layer(&ent.layer) && (450.0..=5000.0).contains(&max_s))
                        || (explicit_door_name && (450.0..=5000.0).contains(&max_s))
                        || valid_thin_slider_geom
                        || valid_child_layer_opening
                    {
                        open_idx += 1;
                        let is_rotated = {
                            let a = obb.axis_angle_rad.rem_euclid(std::f64::consts::FRAC_PI_2);
                            a > 0.12 && (std::f64::consts::FRAC_PI_2 - a) > 0.12
                        };
                        let ent_ly_u = upper_ascii(&ent.layer);
                        let glaz_child_cnt = children
                            .iter()
                            .filter(|c| {
                                let cu = upper_ascii(&c.layer);
                                cu.contains("GLAZ") || cu.contains("WIND") || cu.contains("WIN")
                            })
                            .count();
                        let door_fram_child_cnt = children
                            .iter()
                            .filter(|c| {
                                let cu = upper_ascii(&c.layer);
                                cu.contains("DOOR") || cu.contains("CUA DI")
                            })
                            .count();
                        let has_glaz_or_win_cue = ent_ly_u.contains("GLAZ")
                            || ent_ly_u.contains("WIN")
                            || blk_u.contains("WIN")
                            || blk_u.contains("CS")
                            || (glaz_child_cnt >= 2 && door_fram_child_cnt == 0);
                        let is_fixed_glazing = prof.swing_arcs_500_1300.is_empty()
                            && ((ent_ly_u.contains("KINH") || blk_u.contains("VK"))
                                || (min_s <= 135.0
                                    && max_s >= 1800.0
                                    && (max_s / min_s.max(1.0)) >= 14.0));
                        let is_narrow_window = prof.swing_arcs_500_1300.is_empty()
                            && !is_fixed_glazing
                            && ((has_glaz_or_win_cue
                                && !ent_ly_u.contains("DOOR")
                                && !blk_u.contains("DOOR")
                                && !blk_u.contains("TRUOT")
                                && !blk_u.contains("SLID")
                                && min_s <= 260.0
                                && (450.0..=2600.0).contains(&max_s))
                                || (valid_child_layer_opening
                                    && door_fram_child_cnt == 0
                                    && min_s <= 210.0
                                    && (480.0..=1650.0).contains(&max_s)));
                        let round1 = |v: f64| (v * 10.0).round() / 10.0;
                        // Inspect child primitives to distinguish explicit jamb/frame rectangles (40..320 mm)
                        // and sliding leaf panels from swing-arc bounding boxes (NEVER treat swing-arc bbox as frame_depth!)
                        let mut explicit_jamb_depths: Vec<f64> = Vec::new();
                        let mut explicit_jamb_widths: Vec<f64> = Vec::new();
                        // (center, short_mm, long_mm, bbox)
                        let mut explicit_jambs: Vec<(Point3D, f64, f64, BoundingBox3D)> = Vec::new();
                        let mut sliding_panel_lengths: Vec<f64> = Vec::new();
                        let mut swing_arc_candidates: Vec<(Point3D, Point3D, Point3D)> = Vec::new();
                        let mut leaf_lines: Vec<(Point3D, Point3D)> = Vec::new();
                        for ch in children {
                            match &ch.geometry {
                                EntityGeometry::Polyline {
                                    vertices,
                                    closed: true,
                                    ..
                                } => {
                                    if let Some(cbb) = entity_bounds_mm(ch, to_mm) {
                                        let cobb = measure_oriented_box(&[ch], &cbb, *rotation_rad, to_mm);
                                        let c_short = cobb.short_mm;
                                        let c_long = cobb.long_mm;
                                        if (18.0..=110.0).contains(&c_short) && (55.0..=320.0).contains(&c_long) {
                                            explicit_jamb_depths.push(c_long);
                                            explicit_jamb_widths.push(c_short);
                                            explicit_jambs.push((bounds_center(&cbb), c_short, c_long, cbb));
                                        } else if c_short <= 95.0 && c_long >= 450.0 {
                                            leaf_lines.push(cobb.centerline);
                                            if c_long < max_s * 0.88 {
                                                sliding_panel_lengths.push(c_long);
                                            }
                                        }
                                        let _ = vertices;
                                    }
                                }
                                EntityGeometry::Polyline {
                                    vertices,
                                    closed: false,
                                    ..
                                } => {
                                    for w_pair in vertices.windows(2) {
                                        let p0 = Point3D::xy(w_pair[0].x * to_mm, w_pair[0].y * to_mm);
                                        let p1 = Point3D::xy(w_pair[1].x * to_mm, w_pair[1].y * to_mm);
                                        let ln = distance_2d(p0, p1);
                                        if ln >= 450.0 {
                                            leaf_lines.push((p0, p1));
                                        }
                                    }
                                }
                                EntityGeometry::Line { start, end } => {
                                    let p0 = Point3D::xy(start.x * to_mm, start.y * to_mm);
                                    let p1 = Point3D::xy(end.x * to_mm, end.y * to_mm);
                                    let ln = distance_2d(p0, p1);
                                    if ln >= 450.0 {
                                        leaf_lines.push((p0, p1));
                                    }
                                    if ln >= 450.0 && ln < max_s * 0.88 {
                                        sliding_panel_lengths.push(ln);
                                    }
                                }
                                EntityGeometry::Arc {
                                    center,
                                    radius,
                                    start_angle_rad,
                                    end_angle_rad,
                                    ..
                                } => {
                                    let r_mm = radius.abs() * to_mm;
                                    let sweep_deg = arc_sweep_angle(*start_angle_rad, *end_angle_rad).to_degrees();
                                    if (480.0..=1350.0).contains(&r_mm) && (55.0..=125.0).contains(&sweep_deg) {
                                        let c = Point3D::xy(center.x * to_mm, center.y * to_mm);
                                        let s = Point3D::xy(
                                            c.x + r_mm * start_angle_rad.cos(),
                                            c.y + r_mm * start_angle_rad.sin(),
                                        );
                                        let e = Point3D::xy(
                                            c.x + r_mm * end_angle_rad.cos(),
                                            c.y + r_mm * end_angle_rad.sin(),
                                        );
                                        swing_arc_candidates.push((c, s, e));
                                    }
                                }
                                _ => {}
                            }
                        }
                        // Compute exact jamb-to-jamb closure_line for BOTH axis-aligned and rotated blocks!
                        // Requires matched jamb dimensions (excludes door-leaf glass panels inside swing leaves)
                        // and tight collinear alignment (<= 15 mm perpendicular offset across jamb centers so
                        // hinge-to-leaf-tip diagonals like 43 mm on Corpus-C never masquerade as a doorway threshold,
                        // while swing doors that also draw a threshold line — Corpus-B OP-08 / Corpus-K OP-03 —
                        // keep their exact 0 mm-collinear jamb closure!).
                        let jamb_pair_closure_line: Option<(Point3D, Point3D)> = if explicit_jambs.len() >= 2 {
                            let ref_axes = [
                                *rotation_rad,
                                *rotation_rad + std::f64::consts::FRAC_PI_2,
                                obb.axis_angle_rad,
                            ];
                            let mut best_pair: Option<(Point3D, Point3D, f64)> = None;
                            for i in 0..explicit_jambs.len() {
                                for j in (i + 1)..explicit_jambs.len() {
                                    let (ca, sa, la, bba) = explicit_jambs[i];
                                    let (cb, sb, lb, bbb) = explicit_jambs[j];
                                    if (sa - sb).abs() > 28.0 || (la - lb).abs() > 50.0 {
                                        continue;
                                    }
                                    let d = distance_2d(ca, cb);
                                    if d < 400.0 {
                                        continue;
                                    }
                                    let ux = (cb.x - ca.x) / d;
                                    let uy = (cb.y - ca.y) / d;
                                    let ang = (cb.y - ca.y).atan2(cb.x - ca.x);
                                    // Require both angular alignment (<= 8 deg) AND tight perpendicular offset (<= 15 mm)
                                    // against at least one principal block/OBB axis!
                                    let axis_aligned = ref_axes.iter().any(|&ra| {
                                        let sin_err = (ang - ra).sin().abs();
                                        sin_err <= 0.14 && (d * sin_err) <= 15.0
                                    });
                                    if !axis_aligned {
                                        continue;
                                    }
                                    // Extend cleanly to outer face of each jamb along the jamb-pair axis
                                    let half_a = 0.5
                                        * ((bba.max.x - bba.min.x) * ux.abs()
                                            + (bba.max.y - bba.min.y) * uy.abs());
                                    let half_b = 0.5
                                        * ((bbb.max.x - bbb.min.x) * ux.abs()
                                            + (bbb.max.y - bbb.min.y) * uy.abs());
                                    let p1 = Point3D::xy(ca.x - ux * half_a, ca.y - uy * half_a);
                                    let p2 = Point3D::xy(cb.x + ux * half_b, cb.y + uy * half_b);
                                    let span = distance_2d(p1, p2);
                                    if best_pair.is_none_or(|(_, _, bd)| span > bd) {
                                        best_pair = Some((p1, p2, span));
                                    }
                                }
                            }
                            best_pair.map(|(p1, p2, _)| (p1, p2))
                        } else {
                            None
                        };
                        // Compute exact doorway threshold closure_line for swing doors (BOTH axis-aligned & rotated!)
                        let swing_closure_line: Option<(Point3D, Point3D)> = if jamb_pair_closure_line.is_some() {
                            jamb_pair_closure_line
                        } else if swing_arc_candidates.len() >= 2 {
                            let mut best_h = (swing_arc_candidates[0].0, swing_arc_candidates[1].0);
                            let mut best_d = 0.0_f64;
                            for i in 0..swing_arc_candidates.len() {
                                for j in (i + 1)..swing_arc_candidates.len() {
                                    let d = distance_2d(swing_arc_candidates[i].0, swing_arc_candidates[j].0);
                                    if d > best_d {
                                        best_d = d;
                                        best_h = (swing_arc_candidates[i].0, swing_arc_candidates[j].0);
                                    }
                                }
                            }
                            if best_d >= 600.0 { Some(best_h) } else { None }
                        } else if !swing_arc_candidates.is_empty() {
                            let (c, s, e) = swing_arc_candidates[0];
                            // Pick the arc radius edge NOT coinciding with the open leaf line/polyline!
                            let is_open_leaf = |p: Point3D| -> bool {
                                leaf_lines.iter().any(|&(la, lb)| {
                                    (distance_2d(la, c) < 150.0 && distance_2d(lb, p) < 180.0)
                                        || (distance_2d(lb, c) < 150.0 && distance_2d(la, p) < 180.0)
                                })
                            };
                            if is_open_leaf(s) && !is_open_leaf(e) {
                                Some((c, e))
                            } else if is_open_leaf(e) && !is_open_leaf(s) {
                                Some((c, s))
                            } else if is_rotated {
                                Some((c, e))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let block_frame_depth: Option<f64> = if !explicit_jamb_depths.is_empty() {
                            explicit_jamb_depths.sort_by(|a, b| a.total_cmp(b));
                            Some(round1(explicit_jamb_depths[explicit_jamb_depths.len() / 2]))
                        } else {
                            None
                        };
                        let block_jamb_thickness: Option<f64> = if explicit_jamb_widths.len() >= 2 {
                            explicit_jamb_widths.sort_by(|a, b| a.total_cmp(b));
                            Some(round1(explicit_jamb_widths[explicit_jamb_widths.len() / 2]))
                        } else {
                            None
                        };

                        let (kind, role, door_metrics, conf, mut ev, mut unc) =
                            if prof.swing_arcs_500_1300.len() >= 2 && prof.arc_count <= 6 {
                                let r0 = prof.swing_arcs_500_1300[0];
                                let r1 = prof.swing_arcs_500_1300[1];
                                let sum_r = round1(r0 + r1);
                                let op_w = round1(max_s.max(sum_r));
                                let clr_w = block_jamb_thickness
                                    .map(|jt| round1((op_w - 2.0 * jt).max(0.0)))
                                    .filter(|&cw| cw >= 400.0 && cw <= op_w);
                                let dm = DoorMetrics {
                                    opening_width_mm: Some(op_w),
                                    rough_opening_width_mm: Some(op_w),
                                    clear_width_mm: clr_w,
                                    leaf_width_mm: Some(sum_r),
                                    frame_width_mm: block_jamb_thickness,
                                    frame_depth_mm: block_frame_depth,
                                    host_wall_thickness_mm: None,
                                    block_bbox_width_mm: round1(max_s),
                                    block_bbox_depth_mm: round1(min_s),
                                    swing_envelope_mm: Some(round1(min_s)),
                                    metric_basis: if block_frame_depth.is_some() {
                                        "double_swing: leaf=2*arc_r, frame_depth from jamb rect (swing_envelope kept separate)".into()
                                    } else {
                                        "double_swing: leaf=2*arc_r, frame_depth=unknown (NEVER swing_envelope or host wall)".into()
                                    },
                                };
                                (
                                    OpeningKind::DoubleSwingDoor,
                                    "door",
                                    dm,
                                    0.92,
                                    vec![format!(
                                        "Geometric signature: 2 swing arcs (r~{:.0} mm), block_bbox {:.0}x{:.0} mm",
                                        r0, w, h
                                    )],
                                    vec![],
                                )
                            } else if prof.swing_arcs_500_1300.len() == 1 && prof.arc_count <= 6 {
                                let r = round1(prof.swing_arcs_500_1300[0]);
                                let op_w = round1(max_s.max(r));
                                // Clear width ONLY when explicit jamb frames distinguish inner passage from outer opening
                                let clr_w = if let Some(jt) = block_jamb_thickness {
                                    let cw = round1((op_w - 2.0 * jt).max(0.0));
                                    if cw >= 400.0 && cw <= op_w { Some(cw) } else { None }
                                } else if op_w > r + 20.0 {
                                    Some(r)
                                } else {
                                    None
                                };
                                let dm = DoorMetrics {
                                    opening_width_mm: Some(op_w),
                                    rough_opening_width_mm: Some(op_w),
                                    clear_width_mm: clr_w,
                                    leaf_width_mm: Some(r),
                                    frame_width_mm: block_jamb_thickness,
                                    frame_depth_mm: block_frame_depth,
                                    host_wall_thickness_mm: None,
                                    block_bbox_width_mm: round1(max_s),
                                    block_bbox_depth_mm: round1(min_s),
                                    swing_envelope_mm: Some(round1(min_s)),
                                    metric_basis: if block_frame_depth.is_some() {
                                        "single_swing: leaf=arc_r, frame_depth from jamb rect (swing_envelope kept separate)".into()
                                    } else {
                                        "single_swing: leaf=arc_r, frame_depth=unknown (NEVER swing_envelope or host wall)".into()
                                    },
                                };
                                (
                                    OpeningKind::SingleSwingDoor,
                                    "door",
                                    dm,
                                    0.93,
                                    vec![format!(
                                        "Geometric signature: 1 swing arc (r={:.0} mm), block_bbox {:.0}x{:.0} mm (frame_depth decoupled from swing arc)",
                                        r, w, h
                                    )],
                                    vec![],
                                )
                            } else if is_fixed_glazing {
                                let dm = DoorMetrics {
                                    opening_width_mm: Some(round1(max_s)),
                                    rough_opening_width_mm: Some(round1(max_s)),
                                    clear_width_mm: None,
                                    leaf_width_mm: None,
                                    frame_width_mm: block_jamb_thickness,
                                    frame_depth_mm: block_frame_depth.or_else(|| if min_s <= 300.0 { Some(round1(min_s)) } else { None }),
                                    host_wall_thickness_mm: None,
                                    block_bbox_width_mm: round1(max_s),
                                    block_bbox_depth_mm: round1(min_s),
                                    swing_envelope_mm: None,
                                    metric_basis: "fixed_glazing: opening_width=obb_long, frame_depth from jamb rect or obb_short".into(),
                                };
                                (
                                    OpeningKind::GlazingPartition,
                                    "glazing_partition",
                                    dm,
                                    0.85,
                                    vec![format!(
                                        "Fixed glazing partition true OBB {:.0}x{:.0} mm on '{}' (door_children={})",
                                        w, h, ent.layer, door_child_count
                                    )],
                                    vec!["Xác nhận chiều cao vách kính cố định và độ dày kính.".into()],
                                )
                            } else if is_narrow_window {
                                let dm = DoorMetrics {
                                    opening_width_mm: Some(round1(max_s)),
                                    rough_opening_width_mm: Some(round1(max_s)),
                                    clear_width_mm: None,
                                    leaf_width_mm: None,
                                    frame_width_mm: block_jamb_thickness,
                                    frame_depth_mm: block_frame_depth.or_else(|| if min_s <= 320.0 { Some(round1(min_s)) } else { None }),
                                    host_wall_thickness_mm: None,
                                    block_bbox_width_mm: round1(max_s),
                                    block_bbox_depth_mm: round1(min_s),
                                    swing_envelope_mm: None,
                                    metric_basis: "window: opening_width=obb_long, frame_depth from jamb rect or obb_short".into(),
                                };
                                (
                                    OpeningKind::Window,
                                    "window",
                                    dm,
                                    0.82,
                                    vec![format!(
                                        "Window opening true OBB {:.0}x{:.0} mm on '{}' (door_children={})",
                                        w, h, ent.layer, door_child_count
                                    )],
                                    vec!["Xác nhận cao độ bậu cửa sổ và chiều cao ô cửa.".into()],
                                )
                            } else {
                                let panel_leaf = sliding_panel_lengths
                                    .iter()
                                    .copied()
                                    .max_by(|a, b| a.total_cmp(b))
                                    .map(round1);
                                // P0.5.3: Prefer explicit jamb/frame depth (`block_frame_depth`) over full block OBB `min_s`,
                                // so floating sliding-direction arrows outside the rail NEVER inflate `frame_depth_mm` (e.g. 190 -> 100 mm)!
                                let slider_frame_depth = block_frame_depth
                                    .or_else(|| if min_s <= 350.0 { Some(round1(min_s)) } else { None });
                                let dm = DoorMetrics {
                                    opening_width_mm: Some(round1(max_s)),
                                    rough_opening_width_mm: Some(round1(max_s)),
                                    clear_width_mm: None,
                                    leaf_width_mm: panel_leaf,
                                    frame_width_mm: block_jamb_thickness,
                                    frame_depth_mm: slider_frame_depth,
                                    host_wall_thickness_mm: None,
                                    block_bbox_width_mm: round1(max_s),
                                    block_bbox_depth_mm: round1(min_s),
                                    swing_envelope_mm: None,
                                    metric_basis: if block_frame_depth.is_some() {
                                        "sliding_or_folding: frame_depth from jamb rect (decoupled from floating arrows/block_bbox)".into()
                                    } else {
                                        "sliding_or_folding: initial opening_width=block_bbox (refined against host wall break)".into()
                                    },
                                };
                                (
                                    OpeningKind::SlidingOrFoldingDoor,
                                    "door",
                                    dm,
                                    0.86,
                                    vec![format!(
                                        "Multi-panel/sliding door true OBB {:.0}x{:.0} mm (rotated={is_rotated}) on '{}'",
                                        w, h, ent.layer
                                    )],
                                    vec!["Chưa có thông số chiều cao cửa — cần kiểm tra bảng thống kê cửa.".into()],
                                )
                            };
                        let open_w = door_metrics.opening_width_mm.unwrap_or(round1(max_s));
                        let open_d = door_metrics.frame_depth_mm.unwrap_or(0.0);
                        if !anon {
                            ev.push(format!("Block name: '{block_name}'"));
                        } else {
                            ev.push(format!("Anonymous block '{block_name}' classified from true geometry/layer"));
                        }
                        if valid_child_layer_opening && !is_door_layer(&ent.layer) {
                            ev.push(format!(
                                "Khôi phục block cửa/vách kính đặt nhầm trên layer '{}' nhờ {}/{} nét con thuộc layer cửa/kính",
                                ent.layer, door_child_count, children.len()
                            ));
                        }
                        if unc.is_empty() {
                            unc.push("Thiếu chiều cao cửa (không thể hiện trên mặt bằng 2D).".into());
                        }
                        // Seal room shells cleanly across wide fixed glazing / mis-layered window panels!
                        if matches!(kind, OpeningKind::GlazingPartition | OpeningKind::Window) {
                            out.wall_segments.push(obb.centerline);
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
                            stable_target_id: None,
                            opening_kind: kind,
                            opening_role: role.into(),
                            center: ctr,
                            bounds: bb,
                            width_mm: open_w,
                            depth_mm: open_d,
                            door_metrics,
                            door_assembly: None,
                            measurement_kind: open_meas,
                            closure_line: if matches!(
                                kind,
                                OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor
                            ) && swing_closure_line.is_some()
                            {
                                swing_closure_line
                            } else if matches!(
                                kind,
                                OpeningKind::SlidingOrFoldingDoor
                                    | OpeningKind::Window
                                    | OpeningKind::GlazingPartition
                            ) && jamb_pair_closure_line
                                .is_some_and(|(p1, p2)| distance_2d(p1, p2) >= max_s * 0.65)
                            {
                                jamb_pair_closure_line
                            } else if (is_rotated
                                && matches!(
                                    kind,
                                    OpeningKind::SlidingOrFoldingDoor | OpeningKind::Window
                                ))
                                || matches!(kind, OpeningKind::GlazingPartition)
                            {
                                Some(obb.centerline)
                            } else {
                                None
                            },
                            adjacent_space_ids: vec![],
                            block_name: Some(block_name.clone()),
                            attributes: attributes.clone(),
                            project_mark: None,
                            mark_source_handle: None,
                            mark_status: String::new(),
                            evidence_codes: vec![if matches!(kind, OpeningKind::GlazingPartition) {
                                "glazing_panel".into()
                            } else {
                                "leaf_and_swing".into()
                            }],
                            is_rough_candidate: false,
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
                            stable_target_id: None,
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
                    ..
                } => {
                    // P0.1: Retain HIDDEN/DASHED polylines for 2.5D layered/projection analysis
                    // BEFORE excluding them from 2D cut-wall room boundaries — EXCEPT paired double-line
                    // interior partition walls hosted inside a promoted container block (e.g. BIM `I-WALL`)!
                    let ly_u = upper_ascii(&ent.layer);
                    let is_paired_dashed_partition = !ent.block_instance_path.is_empty()
                        && paired_dashed_wall_layers.contains(&ly_u);
                    let is_hidden_proj = !is_paired_dashed_partition
                        && (is_non_boundary_linetype(ent.linetype.as_deref())
                            || ly_u.contains("NET DUT")
                            || ly_u.contains("NETDUT")
                            || ly_u.contains("HIDDEN"));
                    if is_hidden_proj && !is_section_or_symbol_layer(&ent.layer) {
                        if !out.excluded_non_boundary_handles.contains(&ent.handle) {
                            out.excluded_non_boundary_handles.push(ent.handle.clone());
                        }
                        let pts: Vec<Point3D> = vertices
                            .iter()
                            .map(|v| Point3D::new(v.x * to_mm, v.y * to_mm, *elevation * to_mm))
                            .collect();
                        out.hidden_projection_entities.push(HiddenProjectionEntity {
                            handle: ent.handle.clone(),
                            layer: ent.layer.clone(),
                            linetype: ent.linetype.clone(),
                            bounds: bb,
                            points: pts,
                            is_from_xref: ent.is_from_xref,
                        });
                        continue;
                    }
                    let w = bb.max.x - bb.min.x;
                    let h = bb.max.y - bb.min.y;
                    let min_s = w.min(h);
                    let max_s = w.max(h);

                    // Layer-independent structural column polylines (closed 4-5 vertex rect 150..650 mm on ANY non-overlay layer, including "0"!)
                    // When the drawing already defines a dedicated column layer (e.g. `S-COLS`), short wall piers on `A-WALL` stay walls instead of false columns.
                    let poly_obb = measure_oriented_box(&[ent], &bb, 0.0, to_mm);
                    let true_long = poly_obb.long_mm.max(max_s);
                    let true_short = poly_obb.short_mm.min(min_s);
                    let aspect = if true_short > 1e-3 { true_long / true_short } else { 99.0 };
                    let wall_pier_on_dedicated_col_drawing = has_dedicated_column_layer
                        && is_cut_wall_layer(&ent.layer)
                        && !is_column_outline_layer(&ent.layer);
                    if *closed
                        && vertices.len() <= 5
                        && (150.0..=650.0).contains(&true_short)
                        && (150.0..=650.0).contains(&true_long)
                        && aspect <= 2.2
                        && !wall_pier_on_dedicated_col_drawing
                        && !is_non_structural_overlay_layer(&ent.layer)
                        && !is_furniture_or_fixture_layer(&ent.layer)
                        && !is_door_layer(&ent.layer)
                    {
                        let ctr = bounds_center(&bb);
                        let dup = out.columns.iter().any(|c| distance_2d(c.center, ctr) < 80.0);
                        if !dup {
                            col_idx += 1;
                            out.columns.push(RecognizedColumn {
                                column_id: format!("COL-{col_idx:02}"),
                                stable_target_id: None,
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

                    // Collect wall, raw door/window frame, and curved balcony parapet/railing segments for room flood-fill
                    let is_stair_tread = stair_tread_handles.contains(&ent.handle.to_uppercase());
                    let is_balcony_curved_poly = {
                        let has_bulge = vertices.iter().any(|v| v.bulge.abs() > 0.08);
                        let ly_u2 = upper_ascii(&ent.layer);
                        has_bulge
                            && max_s >= 1100.0
                            && !is_non_structural_overlay_layer(&ent.layer)
                            && !is_furniture_or_fixture_layer(&ent.layer)
                            && (ly_u2.contains("LAN CAN")
                                || ly_u2.contains("LANCAN")
                                || ly_u2.contains("RAIL")
                                || ly_u2.contains("BAN CONG")
                                || ly_u2.contains("BANCONG")
                                || ly_u2.contains("BALC")
                                || ly_u2.contains("PARAPET")
                                || ly_u2.contains("NET THAY")
                                || ly_u2.contains("NETTHAY")
                                || ly_u2.contains("SAN"))
                    };
                    if is_cut_wall_layer(&ent.layer)
                        || (is_door_layer(&ent.layer) && !is_stair_tread)
                        || is_balcony_curved_poly
                        || is_railing_or_balustrade_layer(&ent.layer)
                        || is_column_outline_layer(&ent.layer)
                    {
                        let n = vertices.len();
                        let segs = if *closed && n >= 2 {
                            n
                        } else {
                            n.saturating_sub(1)
                        };
                        for i in 0..segs {
                            let va = &vertices[i];
                            let vb = &vertices[(i + 1) % n];
                            let pa = Point3D::new(va.x * to_mm, va.y * to_mm, *elevation * to_mm);
                            let pb = Point3D::new(vb.x * to_mm, vb.y * to_mm, *elevation * to_mm);
                            if va.bulge.abs() > 1e-4 {
                                out.wall_segments.extend(tessellate_bulge_segments_mm(pa, pb, va.bulge, 12.0));
                            } else {
                                out.wall_segments.push((pa, pb));
                            }
                        }
                    }
                    if is_cut_wall_layer(&ent.layer) {
                        // Compute wall takeoff item using TRUE centerline/segment length (not diagonal AABB!)
                        // STRICT P0.1 / P0.2 MeasurementKind & per-attribute provenance:
                        // - Open polylines or clamped thickness MUST be `HeuristicEstimate`, NEVER `DirectMeasurement`!
                        // - Multi-vertex closed polylines (>4 cleaned vertices) undergo ray-cast cross-section uniformity check
                        //   so stepped-thickness or T-junction polylines keep exact `footprint_area = DirectMeasurement`
                        //   while honestly downgrading inferred `thickness`/`length` to `HeuristicEstimate`!
                        let elev_mm = *elevation * to_mm;
                        let raw_pts: Vec<Point3D> = vertices
                            .iter()
                            .map(|v| Point3D::new(v.x * to_mm, v.y * to_mm, elev_mm))
                            .collect();
                        let cleaned_pts = simplify_wall_polygon_pts(&raw_pts, *closed);
                        let perim_mm = polyline_true_length_mm(vertices, *closed, to_mm);
                        let area_m2 = entity_area(&ent.geometry)
                            .map(|a| a * to_mm * to_mm / 1_000_000.0)
                            .unwrap_or(0.0);
                        let n_segs = if *closed && vertices.len() >= 2 {
                            vertices.len()
                        } else {
                            vertices.len().saturating_sub(1)
                        };
                        let seg_refs: Vec<WallSegmentRef> = (0..n_segs)
                            .map(|si| WallSegmentRef {
                                handle: ent.handle.clone(),
                                segment_index: si,
                                layer: ent.layer.clone(),
                                elevation_mm: elev_mm,
                                block_instance_path: ent.block_instance_path.clone(),
                            })
                            .collect();

                        let (true_len_mm, thick_mm, wall_meas, attr_meas, fp_poly, mut wall_unc) = if *closed && perim_mm >= 500.0 {
                            let area_mm2 = area_m2 * 1_000_000.0;
                            let disc = (perim_mm * perim_mm - 16.0 * area_mm2).max(0.0);
                            let est_t = 0.25 * (perim_mm - disc.sqrt());
                            if area_m2 > 0.005 && (80.0..=450.0).contains(&est_t) {
                                let l = (0.5 * perim_mm - est_t).max(true_long);
                                // Multi-vertex closed polygon cross-section validation (L/T/U/stepped walls)
                                let section_check = if cleaned_pts.len() > 4 {
                                    validate_closed_wall_cross_section(&cleaned_pts, est_t)
                                } else {
                                    CrossSectionCheck::Uniform
                                };
                                match section_check {
                                    CrossSectionCheck::Uniform => (
                                        l,
                                        est_t,
                                        MeasurementKind::DirectMeasurement,
                                        WallAttributeMeasurements {
                                            footprint_area: MeasurementKind::DirectMeasurement,
                                            length: MeasurementKind::DirectMeasurement,
                                            thickness: MeasurementKind::DirectMeasurement,
                                            height: MeasurementKind::Unknown,
                                        },
                                        cleaned_pts.clone(),
                                        vec![
                                            "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                                .into(),
                                        ],
                                    ),
                                    CrossSectionCheck::NonUniform { min_w, max_w } => (
                                        l,
                                        est_t,
                                        MeasurementKind::HeuristicEstimate,
                                        WallAttributeMeasurements {
                                            footprint_area: MeasurementKind::DirectMeasurement,
                                            length: MeasurementKind::HeuristicEstimate,
                                            thickness: MeasurementKind::HeuristicEstimate,
                                            height: MeasurementKind::Unknown,
                                        },
                                        cleaned_pts.clone(),
                                        vec![
                                            format!(
                                                "Đa giác tường nhiều cạnh ({} đỉnh) có tiết diện thay đổi / nhánh chữ T (bề dày cục bộ {:.0}–{:.0} mm): diện tích mặt bằng đo trực tiếp nhưng bề dày & chiều dài suy ngược là ước lượng — cần xác nhận.",
                                                cleaned_pts.len(), min_w, max_w
                                            ),
                                            "Thiếu chiều cao tường & quy tắc trừ ô mở — chưa đủ dữ liệu tính khối tích (m³)."
                                                .into(),
                                        ],
                                    ),
                                }
                            } else {
                                let t = true_short.clamp(100.0, 300.0);
                                let l = (0.5 * perim_mm - t).max(true_long);
                                (
                                    l,
                                    t,
                                    MeasurementKind::HeuristicEstimate,
                                    WallAttributeMeasurements {
                                        footprint_area: if area_m2 > 0.005 {
                                            MeasurementKind::DirectMeasurement
                                        } else {
                                            MeasurementKind::HeuristicEstimate
                                        },
                                        length: MeasurementKind::HeuristicEstimate,
                                        thickness: MeasurementKind::HeuristicEstimate,
                                        height: MeasurementKind::Unknown,
                                    },
                                    cleaned_pts.clone(),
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
                            let strip_poly = make_open_wall_strip_polygon(&raw_pts, t);
                            (
                                perim_mm.max(true_long),
                                t,
                                MeasurementKind::HeuristicEstimate,
                                WallAttributeMeasurements {
                                    footprint_area: MeasurementKind::HeuristicEstimate,
                                    length: MeasurementKind::DirectMeasurement,
                                    thickness: MeasurementKind::HeuristicEstimate,
                                    height: MeasurementKind::Unknown,
                                },
                                strip_poly,
                                vec![
                                    "Polyline tường hở (closed=false): chiều dài tâm đo trực tiếp nhưng bề dày suy đoán/giới hạn ngưỡng (100–300 mm) và diện tích mặt bằng ước lượng — không gắn Đo trực tiếp."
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
                                stable_target_id: None,
                                bounds: bb,
                                elevation_mm: elev_mm,
                                footprint_polygon: fp_poly,
                                length_mm: true_len_mm,
                                thickness_mm: thick_mm,
                                footprint_area_m2: if *closed && area_m2 > 0.005 {
                                    area_m2
                                } else {
                                    (true_len_mm * thick_mm) / 1_000_000.0
                                },
                                measurement_kind: wall_meas,
                                attribute_measurements: attr_meas,
                                overlap_status: WallOverlapStatus::Unique,
                                duplicate_of_wall_id: None,
                                conflicting_wall_ids: vec![],
                                overlap_ratio: None,
                                height_mm: None,
                                volume_m3: None,
                                evidence: vec![format!(
                                    "Cut-wall polyline on '{}' (len={:.0} mm, thick={:.0} mm, closed={}, meas={:?}, verts={}, cleaned_verts={})",
                                    ent.layer, true_len_mm, thick_mm, closed, wall_meas, vertices.len(), cleaned_pts.len()
                                )],
                                provenance: make_provenance(ent, None),
                                source_segment_refs: seg_refs,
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
                                stable_target_id: None,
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
                    let ly_u = upper_ascii(&ent.layer);
                    let is_paired_dashed_partition = !ent.block_instance_path.is_empty()
                        && paired_dashed_wall_layers.contains(&ly_u);
                    let is_hidden_proj = !is_paired_dashed_partition
                        && (is_non_boundary_linetype(ent.linetype.as_deref())
                            || ly_u.contains("NET DUT")
                            || ly_u.contains("NETDUT")
                            || ly_u.contains("HIDDEN"));
                    if is_hidden_proj || is_section_or_symbol_layer(&ent.layer) {
                        if !out.excluded_non_boundary_handles.contains(&ent.handle) {
                            out.excluded_non_boundary_handles.push(ent.handle.clone());
                        }
                        if is_hidden_proj && !is_section_or_symbol_layer(&ent.layer) {
                            let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                            let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                            if distance_2d(a, b) >= 40.0 {
                                out.hidden_projection_entities.push(HiddenProjectionEntity {
                                    handle: ent.handle.clone(),
                                    layer: ent.layer.clone(),
                                    linetype: ent.linetype.clone(),
                                    bounds: bb,
                                    points: vec![a, b],
                                    is_from_xref: ent.is_from_xref,
                                });
                            }
                        }
                    } else if is_cut_wall_layer(&ent.layer)
                        || (is_door_layer(&ent.layer) && !is_stair_tread)
                        || is_railing_or_balustrade_layer(&ent.layer)
                        || is_column_outline_layer(&ent.layer)
                    {
                        let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                        let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                        if distance_2d(a, b) >= 50.0 {
                            out.wall_segments.push((a, b));
                        }
                    }
                }
                EntityGeometry::Hatch {
                    pattern_name,
                    area,
                    ..
                } => {
                    let area_m2 = area
                        .map(|a| a.abs() * to_mm * to_mm / 1_000_000.0)
                        .unwrap_or_else(|| ((bb.max.x - bb.min.x) * (bb.max.y - bb.min.y)) / 1_000_000.0);
                    let pat_u = upper_ascii(pattern_name);
                    if is_greenery_layer(&ent.layer)
                        || pat_u.contains("GRASS")
                        || pat_u.contains("TREE")
                        || pat_u.contains("GRAVEL")
                    {
                        out.greenery_bounds.push(bb);
                    }
                    out.architectural_hatches.push(ArchitecturalHatchEntity {
                        handle: ent.handle.clone(),
                        layer: ent.layer.clone(),
                        linetype: ent.linetype.clone(),
                        pattern_name: pattern_name.clone(),
                        area_m2,
                        bounds: bb,
                        is_from_xref: ent.is_from_xref,
                    });
                }
                EntityGeometry::Arc {
                    center,
                    radius,
                    start_angle_rad,
                    end_angle_rad,
                    ..
                } => {
                    if !is_non_structural_overlay_layer(&ent.layer) {
                        let ctr = Point3D::new(center.x * to_mm, center.y * to_mm, center.z * to_mm);
                        let r_mm = radius.abs() * to_mm;
                        let ly_u2 = upper_ascii(&ent.layer);
                        let is_balcony_arc = r_mm >= 1100.0
                            && !is_furniture_or_fixture_layer(&ent.layer)
                            && !is_non_boundary_linetype(ent.linetype.as_deref())
                            && (ly_u2.contains("LAN CAN")
                                || ly_u2.contains("LANCAN")
                                || ly_u2.contains("RAIL")
                                || ly_u2.contains("BAN CONG")
                                || ly_u2.contains("BANCONG")
                                || ly_u2.contains("BALC")
                                || ly_u2.contains("PARAPET")
                                || ly_u2.contains("NET THAY")
                                || ly_u2.contains("NETTHAY")
                                || ly_u2.contains("SAN"));
                        if (r_mm >= 250.0 && (is_cut_wall_layer(&ent.layer) || is_door_layer(&ent.layer)))
                            || is_balcony_arc
                        {
                            out.wall_segments.extend(tessellate_arc_segments_mm(
                                ctr,
                                r_mm,
                                *start_angle_rad,
                                *end_angle_rad,
                                12.0,
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Universal Layer-Independent Pass:
    // 1) Parallel wall-line pairs (85..360 mm gap, any angle, any non-overlay / non-door / non-stair-tread layer)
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

    // P0.2 Geometric Wall Strip Overlap & Duplicate Reconciliation:
    // Compares exact 2D footprint polygons within the same elevation band (|dZ| <= 50 mm),
    // deduplicates accidental double-drawn walls, and flags ambiguous overlaps for architect review
    // while keeping perpendicular L/T wall corner junctions and multi-floor Z-stacked instances intact!
    reconcile_wall_overlaps(&mut out.walls);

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
    // Filter decorative exterior facade trim moldings paired parallel outside thicker real windows/doors
    // (pure topological pairing rule — preserves standalone thin glazing partitions!)
    filter_paired_exterior_facade_trims(&mut out.openings);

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

    // P0.2: Refine every opening's structural `opening_width_mm` (especially face-mounted/pocket sliding doors
    // like Corpus-D OP-03 whose block_bbox is 1800 mm over a 1200 mm wall opening!) and `frame_depth_mm`
    // (derived from real host wall thickness — NEVER from 90° swing-arc bounding depth like 780 mm!).
    refine_opening_metrics_against_walls(&mut out);

    out
}

fn refine_opening_metrics_against_walls(out: &mut ExtractedElements) {
    let round1 = |v: f64| (v * 10.0).round() / 10.0;
    let wall_segs: Vec<(Point3D, Point3D)> = out.wall_segments.clone();

    for op in &mut out.openings {
        let bw = op.bounds.max.x - op.bounds.min.x;
        let bh = op.bounds.max.y - op.bounds.min.y;

        // 1. P0.5 #4: Record touching host wall thickness (80..340 mm) separately in `host_wall_thickness_mm`.
        // NEVER overwrite `frame_depth_mm` with host wall thickness or swing-arc bbox when jamb depth was not directly measured!
        {
            let mut host_ts: Vec<f64> = Vec::new();
            for w in &out.walls {
                if !(80.0..=340.0).contains(&w.thickness_mm) {
                    continue;
                }
                let expand = 180.0;
                let near_x = w.bounds.max.x >= op.bounds.min.x - expand
                    && w.bounds.min.x <= op.bounds.max.x + expand;
                let near_y = w.bounds.max.y >= op.bounds.min.y - expand
                    && w.bounds.min.y <= op.bounds.max.y + expand;
                if near_x && near_y {
                    host_ts.push(w.thickness_mm);
                }
            }
            if !host_ts.is_empty() {
                host_ts.sort_by(|a, b| a.total_cmp(b));
                let med_t = round1(host_ts[host_ts.len() / 2]);
                op.door_metrics.host_wall_thickness_mm = Some(med_t);
                if op.door_metrics.frame_depth_mm.is_none() {
                    op.depth_mm = 0.0;
                    op.door_metrics.metric_basis = format!(
                        "{}; frame_depth=unknown (NOT defaulted to host_wall_thickness={med_t:.0}mm)",
                        op.door_metrics.metric_basis
                    );
                }
            } else if op.door_metrics.frame_depth_mm.is_none() {
                op.depth_mm = 0.0;
            }
        }

        // 2. For SlidingOrFoldingDoor (face-mounted / pocket slider whose rail+leaf block_bbox exceeds
        //    the masonry wall break), measure the actual masonry wall-end gap along the slider axis!
        if op.opening_kind == OpeningKind::SlidingOrFoldingDoor {
            let (ux, uy, span_len) = if let Some((p1, p2)) = op.closure_line {
                let dx = p2.x - p1.x;
                let dy = p2.y - p1.y;
                let l = dx.hypot(dy).max(1.0);
                (dx / l, dy / l, l)
            } else if bw >= bh {
                (1.0, 0.0, bw)
            } else {
                (0.0, 1.0, bh)
            };
            let nx = -uy;
            let ny = ux;
            let cx = op.center.x;
            let cy = op.center.y;
            let half = 0.5 * span_len;

            let mut wall_intervals: Vec<(f64, f64)> = Vec::new();
            let mut jamb_cap_us: Vec<f64> = Vec::new();
            for &(a, b) in &wall_segs {
                let dxa = b.x - a.x;
                let dya = b.y - a.y;
                let seg_l = dxa.hypot(dya);
                if seg_l < 60.0 {
                    continue;
                }
                let ua = (a.x - cx) * ux + (a.y - cy) * uy;
                let va = (a.x - cx) * nx + (a.y - cy) * ny;
                let ub = (b.x - cx) * ux + (b.y - cy) * uy;
                let vb = (b.x - cx) * nx + (b.y - cy) * ny;
                let dot = ((dxa * ux + dya * uy) / seg_l).abs();
                if dot >= 0.94 {
                    if va.abs() <= 320.0 && vb.abs() <= 320.0 {
                        let u_lo = ua.min(ub);
                        let u_hi = ua.max(ub);
                        if u_hi >= -half - 450.0 && u_lo <= half + 450.0 {
                            wall_intervals.push((u_lo, u_hi));
                        }
                    }
                } else if dot <= 0.25 && (75.0..=360.0).contains(&seg_l) {
                    let um = 0.5 * (ua + ub);
                    let vm = 0.5 * (va + vb);
                    if vm.abs() <= 320.0 && um.abs() <= half + 120.0 {
                        jamb_cap_us.push(um);
                    }
                }
            }

            wall_intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f64, f64)> = Vec::new();
            for (lo, hi) in wall_intervals {
                if let Some(last) = merged.last_mut() {
                    if lo <= last.1 + 35.0 {
                        last.1 = last.1.max(hi);
                    } else {
                        merged.push((lo, hi));
                    }
                } else {
                    merged.push((lo, hi));
                }
            }

            let mut best_wall_gap: Option<(f64, f64, f64)> = None;
            for pair in merged.windows(2) {
                let left_end = pair[0].1;
                let right_start = pair[1].0;
                let gap = right_start - left_end;
                if gap >= 500.0
                    && gap <= op.door_metrics.block_bbox_width_mm - 120.0
                    && right_start >= -half + 100.0
                    && left_end <= half - 100.0
                    && best_wall_gap.is_none_or(|(bg, _, _)| gap > bg)
                {
                    best_wall_gap = Some((gap, left_end, right_start));
                }
            }

            if best_wall_gap.is_none() && jamb_cap_us.len() >= 2 {
                jamb_cap_us.sort_by(|a, b| a.total_cmp(b));
                let mut dedup_caps: Vec<f64> = Vec::new();
                for u in jamb_cap_us {
                    if dedup_caps.last().is_none_or(|&prev| (u - prev).abs() > 80.0) {
                        dedup_caps.push(u);
                    }
                }
                for pair in dedup_caps.windows(2) {
                    let gap = pair[1] - pair[0];
                    if gap >= 500.0 && gap <= op.door_metrics.block_bbox_width_mm - 120.0 {
                        let mid_u = 0.5 * (pair[0] + pair[1]);
                        let blocked_inside = merged
                            .iter()
                            .any(|&(lo, hi)| lo < mid_u - 40.0 && hi > mid_u + 40.0);
                        if !blocked_inside && best_wall_gap.is_none_or(|(bg, _, _)| gap > bg) {
                            best_wall_gap = Some((gap, pair[0], pair[1]));
                        }
                    }
                }
            }

            if let Some((gap, u_l, u_r)) = best_wall_gap {
                let gap_r = round1(gap);
                op.door_metrics.opening_width_mm = Some(gap_r);
                op.door_metrics.clear_width_mm = Some(gap_r);
                if op.door_metrics.leaf_width_mm.is_none() {
                    op.door_metrics.leaf_width_mm = Some(gap_r);
                }
                op.width_mm = gap_r;
                op.door_metrics.metric_basis = format!(
                    "sliding_door_host_wall_break: opening_width={gap_r:.0}mm (wall ends u=[{u_l:.0},{u_r:.0}]) vs raw block_bbox={:.0}x{:.0}mm",
                    op.door_metrics.block_bbox_width_mm, op.door_metrics.block_bbox_depth_mm
                );
                op.evidence.push(format!(
                    "P0.2 Cửa lùa áp tường / âm tường: ô mở tường xây đo thực = {gap_r:.0} mm (khác kích thước bao block {:.0}x{:.0} mm)",
                    op.door_metrics.block_bbox_width_mm, op.door_metrics.block_bbox_depth_mm
                ));
            }

            // Stage 1 Fix 1A: If a SlidingOrFoldingDoor still lacks closure_line, anchor its longitudinal
            // closure_line onto the median flanking host-wall centerline (decoupling from floating sliding arrows!).
            if op.closure_line.is_none() {
                let mut flank_vs: Vec<f64> = Vec::new();
                for &(a, b) in &wall_segs {
                    let dxa = b.x - a.x;
                    let dya = b.y - a.y;
                    let seg_l = dxa.hypot(dya);
                    if seg_l < 60.0 {
                        continue;
                    }
                    let dot = ((dxa * ux + dya * uy) / seg_l).abs();
                    if dot < 0.94 {
                        continue;
                    }
                    let ua = (a.x - cx) * ux + (a.y - cy) * uy;
                    let ub = (b.x - cx) * ux + (b.y - cy) * uy;
                    let va = (a.x - cx) * nx + (a.y - cy) * ny;
                    let vb = (b.x - cx) * nx + (b.y - cy) * ny;
                    let vm = 0.5 * (va + vb);
                    if vm.abs() <= 320.0 && ua.max(ub) >= -half - 450.0 && ua.min(ub) <= half + 450.0 {
                        flank_vs.push(vm);
                    }
                }
                if flank_vs.len() >= 2 {
                    flank_vs.sort_by(|a, b| a.total_cmp(b));
                    let v_med = flank_vs[flank_vs.len() / 2];
                    let p1 = Point3D::xy(cx - ux * half + nx * v_med, cy - uy * half + ny * v_med);
                    let p2 = Point3D::xy(cx + ux * half + nx * v_med, cy + uy * half + ny * v_med);
                    op.closure_line = Some((p1, p2));
                }
            }
        }
    }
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
        let basis = if !anon && (u.contains("TREE") || u.contains("CAY")) {
            "geometry_plus_name"
        } else if is_greenery_layer(layer) {
            "geometry_plus_layer"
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

    // 8. Dining Table + Chairs Set (checked BEFORE Bed when >= 4 surrounding chair rects or dining cues exist
    // so a 1600..2200 x 1100..2000 dining table with chairs is NEVER misclassified as a double bed!)
    if (!anon && (u.contains("BANGHE") || u.contains("BANAN") || u.contains("BAN AN") || u.contains("DINING")))
        || (is_furniture_or_fixture_layer(layer)
            && !u.contains("GIUONG")
            && !u.contains("BED")
            && (1250.0..=3200.0).contains(&max_s)
            && (950.0..=2400.0).contains(&min_s)
            && (prof.chair_rect_count >= 4 || (prof.line_count >= 24 && prof.arc_count <= 4 && prof.chair_rect_count >= 2)))
    {
        let basis = if !anon && (u.contains("BANGHE") || u.contains("BANAN") || u.contains("BAN AN") || u.contains("DINING")) {
            "geometry_plus_name"
        } else {
            "geometry_signature"
        };
        return Some((
            FixtureCategory::DiningSet,
            "Bộ bàn ghế ăn".into(),
            basis.into(),
            vec![format!(
                "Dining table + chairs {:.0}x{:.0} mm (chair_rects={}, lines={}, pillow_rects={})",
                w, h, prof.chair_rect_count, prof.line_count, prof.pillow_rect_count
            )],
            0.90,
        ));
    }

    // 9. Bed (Single/Double/Queen/King OR Master Bed + Nightstands ~2200..3350 — strict Bed vs Dining & Door separation!)
    let is_door_named = !anon && (u.contains("CUA") || u.contains("DOOR") || u.contains("SLID") || u.contains("TRUOT"));
    let is_standard_bed_size = (1100.0..=2350.0).contains(&min_s) && (1750.0..=2550.0).contains(&max_s);
    let is_master_bed_unit_size = (1950.0..=3200.0).contains(&min_s)
        && (2100.0..=3350.0).contains(&max_s)
        && aspect <= 1.38
        && prof.chair_rect_count < 4;
    if !is_door_named
        && !u.contains("BANAN")
        && !u.contains("BANGHE")
        && !u.contains("DINING")
        && !u.contains("SOFA")
        && !u.contains("SALOON")
        && !u.starts_with("SF")
        && ((is_standard_bed_size
            && (prof.pillow_rect_count >= 2
                || (!anon && (u.contains("GIUONG") || u.contains("BED")))
                || (is_furniture_or_fixture_layer(layer)
                    && (prof.pillow_rect_count >= 1 || prof.arc_count >= 8)
                    && prof.chair_rect_count < 3)))
            || (is_master_bed_unit_size
                && is_furniture_or_fixture_layer(layer)
                && (prof.pillow_rect_count >= 1 || prof.closed_rect_count >= 2 || prof.arc_count >= 4)
                && prof.chair_rect_count < 3))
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
                "True OBB bed footprint {:.0}x{:.0} mm (pillow_rects={}, chair_rects={}, closed_rects={}, arcs={})",
                w, h, prof.pillow_rect_count, prof.chair_rect_count, prof.closed_rect_count, prof.arc_count
            )],
            0.91,
        ));
    }

    // 9b. P1.1 Ambiguous Bed vs Dining footprint (e.g. plain rectangle 1400..2350 x 1100..2200 without pillows or >=4 chairs):
    // return UnclassifiedFixture with explicit candidates instead of forcing Bed or Dining!
    if !is_door_named
        && is_furniture_or_fixture_layer(layer)
        && (1100.0..=2200.0).contains(&min_s)
        && (1400.0..=2450.0).contains(&max_s)
        && prof.pillow_rect_count == 0
        && prof.chair_rect_count < 4
        && prof.closed_rect_count >= 1
    {
        return Some((
            FixtureCategory::UnclassifiedFixture,
            format!("Vật dụng nghi Giường đôi / Bàn ăn ({:.0}x{:.0} mm — cần xác nhận)", w, h),
            "ambiguous_bed_vs_dining_candidates".into(),
            vec![format!(
                "Khung {:.0}x{:.0} mm thiếu gối đặc trưng (pillow_rects=0) và thiếu >=4 ghế quanh bàn (chair_rects={}) — ứng viên: [giuong_ngu, ban_an].",
                w, h, prof.chair_rect_count
            )],
            0.52,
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
            EntityGeometry::Polyline { vertices, closed, elevation, .. } if !*closed && vertices.len() == 2 => {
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
        seg_index: usize,
        layer: String,
        elevation_mm: f64,
        block_instance_path: Vec<String>,
        a: Point3D,
        b: Point3D,
        len: f64,
        angle: f64,
        ux: f64,
        uy: f64,
        from_cut_layer: bool,
        from_door_layer: bool,
        is_stair_tread: bool,
        from_small_closed_box: bool,
        is_from_xref: bool,
    }

    let mut thin_rects: Vec<ThinRect> = Vec::new();
    let mut frame_rects: Vec<ThinRect> = Vec::new();
    let mut segs: Vec<SegItem> = Vec::new();
    let pre_existing_wall_or_col_handles: HashSet<String> = out
        .walls
        .iter()
        .map(|w| w.provenance.handle.to_uppercase())
        .chain(out.columns.iter().map(|c| c.provenance.handle.to_uppercase()))
        .collect();

    for ent in top_entities {
        if is_non_boundary_linetype(ent.linetype.as_deref()) || is_section_or_symbol_layer(&ent.layer) {
            if !out.excluded_non_boundary_handles.contains(&ent.handle) {
                out.excluded_non_boundary_handles.push(ent.handle.clone());
            }
            continue;
        }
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
        let from_door = is_door_layer(&ent.layer);
        let is_stair_tread = stair_tread_handles.contains(&ent.handle.to_uppercase())
            || is_stair_layer(&ent.layer)
            || is_railing_or_balustrade_layer(&ent.layer);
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
                        seg_index: 0,
                        layer: ent.layer.clone(),
                        elevation_mm: 0.5 * (a.z + b.z),
                        block_instance_path: ent.block_instance_path.clone(),
                        a,
                        b,
                        len,
                        angle: ang,
                        ux: ang.cos(),
                        uy: ang.sin(),
                        from_cut_layer: from_cut,
                        from_door_layer: from_door,
                        is_stair_tread,
                        from_small_closed_box: false,
                        is_from_xref: ent.is_from_xref,
                    });
                }
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
            } => {
                let elev_mm = *elevation * to_mm;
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
                } else if *closed
                    && vertices.len() <= 5
                    && !is_stair_tread
                    && (65.0..=360.0).contains(&obb.short_mm)
                    && (380.0..=3500.0).contains(&obb.long_mm)
                    && !pre_existing_wall_or_col_handles.contains(&ent.handle.to_uppercase())
                {
                    frame_rects.push(ThinRect {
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
                    let a = Point3D::new(va.x * to_mm, va.y * to_mm, elev_mm);
                    let b = Point3D::new(vb.x * to_mm, vb.y * to_mm, elev_mm);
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
                            seg_index: i,
                            layer: ent.layer.clone(),
                            elevation_mm: elev_mm,
                            block_instance_path: ent.block_instance_path.clone(),
                            a,
                            b,
                            len,
                            angle: ang,
                            ux: ang.cos(),
                            uy: ang.sin(),
                            from_cut_layer: from_cut,
                            from_door_layer: from_door,
                            is_stair_tread,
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
    let mut used_frames = vec![false; frame_rects.len()];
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

            // Stage 1 Fix 1B: Check if a short concentric glazing leaf (e.g. 280x50 mm glass pane)
            // is nested inside a full-width exploded window sill/frame rectangle (e.g. 600x200 mm)!
            let enclosing_frame_idx = if outer.long_mm < 450.0 && outer.long_mm >= 160.0 {
                frame_rects.iter().enumerate().find_map(|(fi, fr)| {
                    if used_frames[fi]
                        || !(400.0..=3200.0).contains(&fr.long_mm)
                        || !(65.0..=360.0).contains(&fr.short_mm)
                        || (fr.angle - outer.angle).sin().abs() > 0.12
                    {
                        return None;
                    }
                    let pad = 25.0;
                    let contains_ctr = outer.center.x >= fr.bounds.min.x - pad
                        && outer.center.x <= fr.bounds.max.x + pad
                        && outer.center.y >= fr.bounds.min.y - pad
                        && outer.center.y <= fr.bounds.max.y + pad;
                    if contains_ctr { Some(fi) } else { None }
                })
            } else {
                None
            };

            if let Some(fi) = enclosing_frame_idx {
                used_frames[fi] = true;
                let fr = &frame_rects[fi];
                let fdx = fr.p2.x - fr.p1.x;
                let fdy = fr.p2.y - fr.p1.y;
                let fl = fdx.hypot(fdy).max(1.0);
                let fext = 60.0;
                let fep1 = Point3D::xy(fr.p1.x - (fdx / fl) * fext, fr.p1.y - (fdy / fl) * fext);
                let fep2 = Point3D::xy(fr.p2.x + (fdx / fl) * fext, fr.p2.y + (fdy / fl) * fext);
                out.wall_segments.push((fep1, fep2));

                let overlaps_existing = out
                    .openings
                    .iter()
                    .any(|o| point_to_box_dist_2d(fr.center, &o.bounds) <= 180.0);
                if !overlaps_existing {
                    *open_idx += 1;
                    let round1 = |v: f64| (v * 10.0).round() / 10.0;
                    out.openings.push(RecognizedOpening {
                        opening_id: format!("OP-{:02}", *open_idx),
                        stable_target_id: None,
                        opening_kind: if fr.long_mm >= 1800.0 && fr.short_mm <= 130.0 {
                            OpeningKind::GlazingPartition
                        } else {
                            OpeningKind::Window
                        },
                        opening_role: if fr.long_mm >= 1800.0 && fr.short_mm <= 130.0 {
                            "glazing_partition".into()
                        } else {
                            "window".into()
                        },
                        center: fr.center,
                        bounds: fr.bounds,
                        width_mm: round1(fr.long_mm),
                        depth_mm: round1(outer.short_mm),
                        door_metrics: DoorMetrics {
                            opening_width_mm: Some(round1(fr.long_mm)),
                            rough_opening_width_mm: Some(round1(fr.long_mm)),
                            clear_width_mm: None,
                            leaf_width_mm: Some(round1(outer.long_mm)),
                            frame_width_mm: None,
                            frame_depth_mm: Some(round1(outer.short_mm)),
                            host_wall_thickness_mm: Some(round1(fr.short_mm)),
                            block_bbox_width_mm: round1(fr.long_mm),
                            block_bbox_depth_mm: round1(fr.short_mm),
                            swing_envelope_mm: None,
                            metric_basis: "exploded_window_frame_with_concentric_glazing".into(),
                        },
                        door_assembly: None,
                        measurement_kind: MeasurementKind::DirectMeasurement,
                        closure_line: Some((fr.p1, fr.p2)),
                        adjacent_space_ids: vec![],
                        block_name: None,
                        attributes: std::collections::BTreeMap::new(),
                        project_mark: None,
                        mark_source_handle: None,
                        mark_status: String::new(),
                        evidence_codes: vec!["opening_detail".into(), "exploded_window_frame".into()],
                        is_rough_candidate: false,
                        evidence: vec![format!(
                            "Exploded window frame {:.0}x{:.0} mm ('{}', handle {}) enclosing concentric glazing {:.0}x{:.0} mm ('{}', handle {})",
                            fr.long_mm, fr.short_mm, fr.layer, fr.handle,
                            outer.long_mm, outer.short_mm, outer.layer, outer.handle
                        )],
                        provenance: ProvenanceRef {
                            handle: fr.handle.clone(),
                            source_entity_handle: Some(outer.handle.clone()),
                            block_name: None,
                            block_instance_path: vec![],
                            layer: fr.layer.clone(),
                            is_from_xref: fr.is_from_xref,
                        },
                        confidence: 0.85,
                        uncertainties: vec![
                            "Cửa sổ vẽ nổ nét (khung bao + ô kính đồng tâm) — cần xác nhận chiều cao ô cửa, kiểu mở và cao độ bậu."
                                .into(),
                        ],
                    });
                }
            } else if outer.long_mm >= 450.0 {
                let overlaps_existing = out
                    .openings
                    .iter()
                    .any(|o| point_to_box_dist_2d(outer.center, &o.bounds) <= 180.0);
                if !overlaps_existing {
                    *open_idx += 1;
                    out.openings.push(RecognizedOpening {
                        opening_id: format!("OP-{:02}", *open_idx),
                        stable_target_id: None,
                        opening_kind: if outer.long_mm >= 1800.0 && outer.short_mm <= 130.0 {
                            OpeningKind::GlazingPartition
                        } else {
                            OpeningKind::Window
                        },
                        opening_role: if outer.long_mm >= 1800.0 && outer.short_mm <= 130.0 {
                            "glazing_partition".into()
                        } else {
                            "window".into()
                        },
                        center: outer.center,
                        bounds: outer.bounds,
                        width_mm: outer.long_mm,
                        depth_mm: outer.short_mm,
                        door_metrics: DoorMetrics {
                            opening_width_mm: Some((outer.long_mm * 10.0).round() / 10.0),
                            rough_opening_width_mm: Some((outer.long_mm * 10.0).round() / 10.0),
                            clear_width_mm: None,
                            leaf_width_mm: None,
                            frame_width_mm: None,
                            frame_depth_mm: if outer.short_mm <= 320.0 {
                                Some((outer.short_mm * 10.0).round() / 10.0)
                            } else {
                                None
                            },
                            host_wall_thickness_mm: None,
                            block_bbox_width_mm: (outer.long_mm * 10.0).round() / 10.0,
                            block_bbox_depth_mm: (outer.short_mm * 10.0).round() / 10.0,
                            swing_envelope_mm: None,
                            metric_basis: "concentric_glazing_polyline".into(),
                        },
                        door_assembly: None,
                        measurement_kind: MeasurementKind::DirectMeasurement,
                        closure_line: Some((ep1, ep2)),
                        adjacent_space_ids: vec![],
                        block_name: None,
                        attributes: std::collections::BTreeMap::new(),
                        project_mark: None,
                        mark_source_handle: None,
                        mark_status: String::new(),
                        evidence_codes: vec!["opening_detail".into()],
                        is_rough_candidate: false,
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

    // 2. Layer-Independent Parallel Wall-Line Pairs (gap 85..360 mm, overlap >= 220 mm, ANY angle & ANY non-door/non-stair layer!)
    // P0.2 Hardening:
    // - NEVER pair door/window/glazing layers (`NCUA`, `DOOR`, etc.) or exploded stair treads as masonry walls!
    // - NEVER self-pair segments from the SAME entity handle (`s1.handle == s2.handle`)!
    // - Require matching Z elevation (`|z1 - z2| <= 50 mm`) so multi-floor stacked walls stay independent!
    // - Use greedy best-match per segment interval (smallest gap, largest overlap) so one face edge NEVER spawns combinatorial N×M duplicate walls!
    let existing_wall_handles: std::collections::HashSet<String> = out
        .walls
        .iter()
        .map(|w| w.provenance.handle.to_uppercase())
        .collect();
    struct PairCand {
        i: usize,
        j: usize,
        gap: f64,
        overlap: f64,
        ov_min: f64,
        ov_max: f64,
        c1: Point3D,
        c2: Point3D,
        quad: Vec<Point3D>,
    }
    let mut pair_cands: Vec<PairCand> = Vec::new();
    let n_segs = segs.len().min(600);
    for i in 0..n_segs {
        let s1 = &segs[i];
        if s1.from_small_closed_box || s1.is_stair_tread {
            continue;
        }
        for j in (i + 1)..n_segs {
            let s2 = &segs[j];
            if s2.from_small_closed_box || s2.is_stair_tread {
                continue;
            }
            if existing_wall_handles.contains(&s1.handle.to_uppercase())
                && existing_wall_handles.contains(&s2.handle.to_uppercase())
            {
                continue;
            }
            // Prevent open/multi-segment polyline self-pairing (closed cut walls are already extracted above)
            if s1.handle.eq_ignore_ascii_case(&s2.handle) {
                continue;
            }
            // Keep stacked floors/levels separate
            if (s1.elevation_mm - s2.elevation_mm).abs() > 50.0 {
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
            let v2 = 0.5 * (v2a + v2b);
            let gap = (v2 - v1).abs();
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
            let mid_v = 0.5 * (v1 + v2);
            let z = 0.5 * (s1.elevation_mm + s2.elevation_mm);
            let c1 = Point3D::new(ov_min * s1.ux + mid_v * nx, ov_min * s1.uy + mid_v * ny, z);
            let c2 = Point3D::new(ov_max * s1.ux + mid_v * nx, ov_max * s1.uy + mid_v * ny, z);
            // If either side is on a door/glazing layer (`NCUA`), keep the barrier segments for room/bath shell closure
            // ONLY — NEVER emit door/glazing lines as structural masonry walls (`out.walls`)!
            if s1.from_door_layer || s2.from_door_layer {
                out.wall_segments.push((s1.a, s1.b));
                out.wall_segments.push((s2.a, s2.b));
                out.wall_segments.push((c1, c2));
                continue;
            }
            let (v_lo, v_hi) = if v1 <= v2 { (v1, v2) } else { (v2, v1) };
            let quad = vec![
                Point3D::new(ov_min * s1.ux + v_lo * nx, ov_min * s1.uy + v_lo * ny, z),
                Point3D::new(ov_max * s1.ux + v_lo * nx, ov_max * s1.uy + v_lo * ny, z),
                Point3D::new(ov_max * s1.ux + v_hi * nx, ov_max * s1.uy + v_hi * ny, z),
                Point3D::new(ov_min * s1.ux + v_hi * nx, ov_min * s1.uy + v_hi * ny, z),
            ];
            pair_cands.push(PairCand {
                i,
                j,
                gap,
                overlap,
                ov_min,
                ov_max,
                c1,
                c2,
                quad,
            });
        }
    }

    // Prefer tighter wall thickness and longer overlap so the true nearest opposite face wins first
    pair_cands.sort_by(|a, b| {
        a.gap
            .total_cmp(&b.gap)
            .then_with(|| b.overlap.total_cmp(&a.overlap))
    });
    let mut used_intervals: Vec<Vec<(f64, f64)>> = vec![Vec::new(); n_segs];
    let interval_already_paired = |used: &[(f64, f64)], a: f64, b: f64| -> bool {
        let len = (b - a).max(1.0);
        used.iter().any(|&(ua, ub)| {
            let ov = b.min(ub) - a.max(ua);
            ov >= 0.45 * len
        })
    };

    for cand in pair_cands {
        let s1 = &segs[cand.i];
        let s2 = &segs[cand.j];
        if interval_already_paired(&used_intervals[cand.i], cand.ov_min, cand.ov_max)
            || interval_already_paired(&used_intervals[cand.j], cand.ov_min, cand.ov_max)
        {
            continue;
        }
        used_intervals[cand.i].push((cand.ov_min, cand.ov_max));
        used_intervals[cand.j].push((cand.ov_min, cand.ov_max));

        out.wall_segments.push((s1.a, s1.b));
        out.wall_segments.push((s2.a, s2.b));
        out.wall_segments.push((cand.c1, cand.c2));

        if !existing_wall_handles.contains(&s1.handle.to_uppercase())
            && !existing_wall_handles.contains(&s2.handle.to_uppercase())
            && cand.overlap >= 350.0
        {
            *wall_idx += 1;
            let wbb = BoundingBox3D::from_points(&cand.quad).unwrap();
            let elev = 0.5 * (s1.elevation_mm + s2.elevation_mm);
            out.walls.push(RecognizedWall {
                wall_id: format!("WALL-{:02}", *wall_idx),
                stable_target_id: None,
                bounds: wbb,
                elevation_mm: elev,
                footprint_polygon: cand.quad,
                length_mm: cand.overlap,
                thickness_mm: cand.gap,
                footprint_area_m2: (cand.overlap * cand.gap) / 1_000_000.0,
                measurement_kind: MeasurementKind::DirectMeasurement,
                attribute_measurements: WallAttributeMeasurements {
                    footprint_area: MeasurementKind::DirectMeasurement,
                    length: MeasurementKind::DirectMeasurement,
                    thickness: MeasurementKind::DirectMeasurement,
                    height: MeasurementKind::Unknown,
                },
                overlap_status: WallOverlapStatus::Unique,
                duplicate_of_wall_id: None,
                conflicting_wall_ids: vec![],
                overlap_ratio: None,
                height_mm: None,
                volume_m3: None,
                evidence: vec![format!(
                    "Layer-independent parallel wall pair ({}#seg{}, {}#seg{} on '{}','{}'): true_len={:.0} mm, thick={:.0} mm",
                    s1.handle, s1.seg_index, s2.handle, s2.seg_index, s1.layer, s2.layer, cand.overlap, cand.gap
                )],
                provenance: ProvenanceRef {
                    handle: s1.handle.clone(),
                    source_entity_handle: Some(s2.handle.clone()),
                    block_name: None,
                    block_instance_path: s1.block_instance_path.clone(),
                    layer: s1.layer.clone(),
                    is_from_xref: s1.is_from_xref,
                },
                source_segment_refs: vec![
                    WallSegmentRef {
                        handle: s1.handle.clone(),
                        segment_index: s1.seg_index,
                        layer: s1.layer.clone(),
                        elevation_mm: s1.elevation_mm,
                        block_instance_path: s1.block_instance_path.clone(),
                    },
                    WallSegmentRef {
                        handle: s2.handle.clone(),
                        segment_index: s2.seg_index,
                        layer: s2.layer.clone(),
                        elevation_mm: s2.elevation_mm,
                        block_instance_path: s2.block_instance_path.clone(),
                    },
                ],
                confidence: 0.80,
                uncertainties: vec![
                    "Tường phát hiện độc lập tên layer (cặp nét song song) — cần xác nhận ranh, chiều cao & trừ ô mở."
                        .into(),
                ],
            });
        }
    }

    // 2.2. Stage 1 Fix 1B (Fallback): Detect exploded window/glazing frames bridging collinear
    // 400..3000 mm wall-pier gaps even when inner panes were drawn as lines instead of concentric rects!
    let all_wall_handles_now: HashSet<String> = out
        .walls
        .iter()
        .map(|w| w.provenance.handle.to_uppercase())
        .collect();
    for (fi, fr) in frame_rects.iter().enumerate() {
        if used_frames[fi]
            || !(400.0..=3000.0).contains(&fr.long_mm)
            || !(70.0..=360.0).contains(&fr.short_mm)
            || all_wall_handles_now.contains(&fr.handle.to_uppercase())
        {
            continue;
        }
        let overlaps_existing = out
            .openings
            .iter()
            .any(|o| point_to_box_dist_2d(fr.center, &o.bounds) <= 180.0);
        if overlaps_existing {
            continue;
        }
        let fdx = fr.p2.x - fr.p1.x;
        let fdy = fr.p2.y - fr.p1.y;
        let fl = fdx.hypot(fdy).max(1.0);
        let ux = fdx / fl;
        let uy = fdy / fl;
        let nx = -uy;
        let ny = ux;
        // Require verified wall piers touching BOTH ends (`p1` and `p2`) collinearly!
        let mut touches_p1 = false;
        let mut touches_p2 = false;
        let mut host_thk_sum = 0.0_f64;
        let mut host_cnt = 0usize;
        for w in &out.walls {
            let wdx = w.bounds.max.x - w.bounds.min.x;
            let wdy = w.bounds.max.y - w.bounds.min.y;
            let w_short = wdx.min(wdy);
            if w_short > 420.0 {
                continue;
            }
            let w_cx = 0.5 * (w.bounds.min.x + w.bounds.max.x);
            let w_cy = 0.5 * (w.bounds.min.y + w.bounds.max.y);
            let perp = ((w_cx - fr.center.x) * nx + (w_cy - fr.center.y) * ny).abs();
            if perp > 140.0 {
                continue;
            }
            let d1 = point_to_box_dist_2d(fr.p1, &w.bounds);
            let d2 = point_to_box_dist_2d(fr.p2, &w.bounds);
            if d1 <= 65.0 && d2 >= 250.0 {
                touches_p1 = true;
                host_thk_sum += w.thickness_mm;
                host_cnt += 1;
            } else if d2 <= 65.0 && d1 >= 250.0 {
                touches_p2 = true;
                host_thk_sum += w.thickness_mm;
                host_cnt += 1;
            }
        }
        if !(touches_p1 && touches_p2) {
            continue;
        }
        let has_inner_parallel_glazing = segs.iter().any(|s| {
            !s.handle.eq_ignore_ascii_case(&fr.handle)
                && (s.angle - fr.angle).sin().abs() <= 0.10
                && s.len >= 220.0
                && {
                    let mid = Point3D::xy(0.5 * (s.a.x + s.b.x), 0.5 * (s.a.y + s.b.y));
                    mid.x >= fr.bounds.min.x - 15.0
                        && mid.x <= fr.bounds.max.x + 15.0
                        && mid.y >= fr.bounds.min.y - 15.0
                        && mid.y <= fr.bounds.max.y + 15.0
                }
        });
        if !(is_door_layer(&fr.layer) || has_inner_parallel_glazing) {
            continue;
        }
        used_frames[fi] = true;
        let fep1 = Point3D::xy(fr.p1.x - ux * 60.0, fr.p1.y - uy * 60.0);
        let fep2 = Point3D::xy(fr.p2.x + ux * 60.0, fr.p2.y + uy * 60.0);
        out.wall_segments.push((fep1, fep2));
        *open_idx += 1;
        let round1 = |v: f64| (v * 10.0).round() / 10.0;
        let host_t = if host_cnt > 0 {
            Some(round1(host_thk_sum / host_cnt as f64))
        } else {
            Some(round1(fr.short_mm))
        };
        out.openings.push(RecognizedOpening {
            opening_id: format!("OP-{:02}", *open_idx),
            stable_target_id: None,
            opening_kind: OpeningKind::Window,
            opening_role: "window".into(),
            center: fr.center,
            bounds: fr.bounds,
            width_mm: round1(fr.long_mm),
            depth_mm: 0.0,
            door_metrics: DoorMetrics {
                opening_width_mm: Some(round1(fr.long_mm)),
                rough_opening_width_mm: Some(round1(fr.long_mm)),
                clear_width_mm: None,
                leaf_width_mm: None,
                frame_width_mm: None,
                frame_depth_mm: None,
                host_wall_thickness_mm: host_t,
                block_bbox_width_mm: round1(fr.long_mm),
                block_bbox_depth_mm: round1(fr.short_mm),
                swing_envelope_mm: None,
                metric_basis: "exploded_window_frame_bridging_wall_gap".into(),
            },
            door_assembly: None,
            measurement_kind: MeasurementKind::DirectMeasurement,
            closure_line: Some((fr.p1, fr.p2)),
            adjacent_space_ids: vec![],
            block_name: None,
            attributes: std::collections::BTreeMap::new(),
            project_mark: None,
            mark_source_handle: None,
            mark_status: String::new(),
            evidence_codes: vec!["opening_detail".into(), "exploded_wall_gap_window".into()],
            is_rough_candidate: false,
            evidence: vec![format!(
                "Exploded window frame {:.0}x{:.0} mm ('{}', handle {}) bridging collinear wall-pier gap",
                fr.long_mm, fr.short_mm, fr.layer, fr.handle
            )],
            provenance: ProvenanceRef {
                handle: fr.handle.clone(),
                source_entity_handle: None,
                block_name: None,
                block_instance_path: vec![],
                layer: fr.layer.clone(),
                is_from_xref: fr.is_from_xref,
            },
            confidence: 0.82,
            uncertainties: vec![
                "Cửa sổ nổ nét trong khe tường — cần xác nhận chiều cao ô cửa, kiểu mở và cao độ bậu."
                    .into(),
            ],
        });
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

    // 2.6b. P3 (L08): Curved ARC & Bulged-Polyline Parallel Wall Pairs + Curved Barrier Tessellation!
    struct ArcItem {
        handle: String,
        layer: String,
        center: Point3D,
        radius_mm: f64,
        start_rad: f64,
        end_rad: f64,
        sweep: f64,
        is_from_xref: bool,
    }
    let mut curved_arcs: Vec<ArcItem> = Vec::new();
    for ent in top_entities {
        if is_non_structural_overlay_layer(&ent.layer) || is_door_layer(&ent.layer) {
            continue;
        }
        if let Some(bb) = entity_bounds_mm(ent, to_mm) {
            if let Some(sw) = scope_mm {
                if !bb.intersects_2d(&sw) {
                    continue;
                }
            }
        }
        match &ent.geometry {
            EntityGeometry::Arc {
                center,
                radius,
                start_angle_rad,
                end_angle_rad,
                ..
            } => {
                let r_mm = radius.abs() * to_mm;
                let sweep = arc_sweep_angle(*start_angle_rad, *end_angle_rad);
                if r_mm >= 350.0 && sweep >= 0.12 {
                    curved_arcs.push(ArcItem {
                        handle: ent.handle.clone(),
                        layer: ent.layer.clone(),
                        center: Point3D::new(center.x * to_mm, center.y * to_mm, center.z * to_mm),
                        radius_mm: r_mm,
                        start_rad: *start_angle_rad,
                        end_rad: *end_angle_rad,
                        sweep,
                        is_from_xref: ent.is_from_xref,
                    });
                }
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
            } => {
                let n = vertices.len();
                let sc = if *closed && n >= 2 { n } else { n.saturating_sub(1) };
                for i in 0..sc {
                    let va = &vertices[i];
                    if va.bulge.abs() > 1e-4 {
                        let vb = &vertices[(i + 1) % n];
                        let p1 = Point3D::new(va.x * to_mm, va.y * to_mm, *elevation * to_mm);
                        let p2 = Point3D::new(vb.x * to_mm, vb.y * to_mm, *elevation * to_mm);
                        let chords = tessellate_bulge_segments_mm(p1, p2, va.bulge, 12.0);
                        out.wall_segments.extend(chords);
                        // Also add arc representation for concentric pair recognition
                        let chord = distance_2d(p1, p2);
                        let theta = 4.0 * va.bulge.atan();
                        let sin_h = (0.5 * theta).sin();
                        if chord >= 200.0 && sin_h.abs() > 1e-4 {
                            let r = (0.5 * chord / sin_h).abs();
                            if r >= 350.0 {
                                let dx = (p2.x - p1.x) / chord;
                                let dy = (p2.y - p1.y) / chord;
                                let ap = (r * r - 0.25 * chord * chord).max(0.0).sqrt();
                                let sign = if va.bulge > 0.0 { 1.0 } else { -1.0 };
                                let side = if va.bulge.abs() > 1.0 { -sign } else { sign };
                                let cx = 0.5 * (p1.x + p2.x) - dy * ap * side;
                                let cy = 0.5 * (p1.y + p2.y) + dx * ap * side;
                                let a1 = (p1.y - cy).atan2(p1.x - cx);
                                let a2 = (p2.y - cy).atan2(p2.x - cx);
                                let (st, en) = if theta >= 0.0 { (a1, a2) } else { (a2, a1) };
                                curved_arcs.push(ArcItem {
                                    handle: ent.handle.clone(),
                                    layer: ent.layer.clone(),
                                    center: Point3D::new(cx, cy, *elevation * to_mm),
                                    radius_mm: r,
                                    start_rad: st,
                                    end_rad: en,
                                    sweep: theta.abs(),
                                    is_from_xref: ent.is_from_xref,
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut arc_paired = vec![false; curved_arcs.len()];
    for i in 0..curved_arcs.len() {
        if arc_paired[i] {
            continue;
        }
        for j in (i + 1)..curved_arcs.len() {
            if arc_paired[j] {
                continue;
            }
            let a = &curved_arcs[i];
            let b = &curved_arcs[j];
            if distance_2d(a.center, b.center) > 35.0 {
                continue;
            }
            let thick = (a.radius_mm - b.radius_mm).abs();
            if !(75.0..=360.0).contains(&thick) {
                continue;
            }
            if (a.sweep - b.sweep).abs() > 0.35 {
                continue;
            }
            arc_paired[i] = true;
            arc_paired[j] = true;
            let ch_a = tessellate_arc_segments_mm(a.center, a.radius_mm, a.start_rad, a.end_rad, 12.0);
            let ch_b = tessellate_arc_segments_mm(b.center, b.radius_mm, b.start_rad, b.end_rad, 12.0);
            out.wall_segments.extend(ch_a.iter().copied());
            out.wall_segments.extend(ch_b.iter().copied());
            let r_mid = 0.5 * (a.radius_mm + b.radius_mm);
            let sweep = a.sweep.min(b.sweep);
            let len_mm = r_mid * sweep;
            let area_m2 = 0.5 * (a.radius_mm.max(b.radius_mm).powi(2) - a.radius_mm.min(b.radius_mm).powi(2)) * sweep / 1_000_000.0;
            let mut pts: Vec<Point3D> = ch_a.iter().map(|s| s.0).collect();
            if let Some(last) = ch_a.last() {
                pts.push(last.1);
            }
            for s in ch_b.iter().rev() {
                pts.push(s.1);
            }
            if let Some(first) = ch_b.first() {
                pts.push(first.0);
            }
            if let Some(wbb) = BoundingBox3D::from_points(&pts) {
                *wall_idx += 1;
                out.walls.push(RecognizedWall {
                    wall_id: format!("WALL-{:02}", *wall_idx),
                    stable_target_id: None,
                    bounds: wbb,
                    elevation_mm: 0.5 * (a.center.z + b.center.z),
                    footprint_polygon: pts,
                    length_mm: len_mm,
                    thickness_mm: thick,
                    footprint_area_m2: area_m2,
                    measurement_kind: MeasurementKind::DirectMeasurement,
                    attribute_measurements: WallAttributeMeasurements {
                        footprint_area: MeasurementKind::DirectMeasurement,
                        length: MeasurementKind::DirectMeasurement,
                        thickness: MeasurementKind::DirectMeasurement,
                        height: MeasurementKind::Unknown,
                    },
                    overlap_status: WallOverlapStatus::Unique,
                    duplicate_of_wall_id: None,
                    conflicting_wall_ids: vec![],
                    overlap_ratio: None,
                    height_mm: None,
                    volume_m3: None,
                    evidence: vec![format!(
                        "Concentric curved wall arc pair ({}, {}): r_mid={:.0} mm, thick={:.0} mm, arc_len={:.0} mm",
                        a.handle, b.handle, r_mid, thick, len_mm
                    )],
                    provenance: ProvenanceRef {
                        handle: a.handle.clone(),
                        source_entity_handle: Some(b.handle.clone()),
                        block_name: None,
                        block_instance_path: vec![],
                        layer: a.layer.clone(),
                        is_from_xref: a.is_from_xref,
                    },
                    source_segment_refs: vec![
                        WallSegmentRef {
                            handle: a.handle.clone(),
                            segment_index: 0,
                            layer: a.layer.clone(),
                            elevation_mm: a.center.z,
                            block_instance_path: vec![],
                        },
                        WallSegmentRef {
                            handle: b.handle.clone(),
                            segment_index: 0,
                            layer: b.layer.clone(),
                            elevation_mm: b.center.z,
                            block_instance_path: vec![],
                        },
                    ],
                    confidence: 0.85,
                    uncertainties: vec![
                        "Tường cong (ARC / Polyline bulge) — thiếu chiều cao tường và quy tắc trừ ô mở."
                            .into(),
                    ],
                });
            }
        }
    }

    // 2.6c. P0.3/P0.6: Detect X-Crossed Double-Height Void Bays (`"THÔNG TẦNG"` / `"KHOẢNG TRỐNG"` diagonal cross lines)
    // across BOTH standard layers AND overlay/dashed layers (`KX- NET DUT`, `NETTRUC`, `NETMANH`, `HIDDEN`, `0`)
    // without ever turning those diagonal lines into room walls!
    struct DiagCand {
        handle: String,
        a: Point3D,
        b: Point3D,
        len: f64,
    }
    let mut diag_segs: Vec<DiagCand> = Vec::new();
    for s in &segs {
        if s.len >= 900.0 && !s.is_stair_tread && !s.from_small_closed_box {
            let dx = (s.b.x - s.a.x).abs();
            let dy = (s.b.y - s.a.y).abs();
            if dx >= 250.0 && dy >= 250.0 && (dy.min(dx) / dy.max(dx)) >= 0.08 {
                diag_segs.push(DiagCand {
                    handle: s.handle.clone(),
                    a: s.a,
                    b: s.b,
                    len: s.len,
                });
            }
        }
    }
    // Also collect diagonal cross-lines from overlay/dashed/axis layers (excluded from walls, valid as void X-marks!)
    for ent in top_entities {
        let lu = upper_ascii(&ent.layer);
        let is_overlay_or_dashed = is_non_boundary_linetype(ent.linetype.as_deref())
            || lu.contains("NET DUT")
            || lu.contains("NETDUT")
            || lu.contains("NETMANH")
            || lu.contains("NET MANH")
            || lu.contains("NETTRUC")
            || lu.contains("HIDDEN");
        if !is_overlay_or_dashed {
            continue;
        }
        if let Some(sw) = scope_mm {
            if let Some(bb) = entity_bounds_mm(ent, to_mm) {
                if !bb.intersects_2d(&sw) {
                    continue;
                }
            }
        }
        let mut push_diag = |p1: Point3D, p2: Point3D| {
            let a = Point3D::new(p1.x * to_mm, p1.y * to_mm, p1.z * to_mm);
            let b = Point3D::new(p2.x * to_mm, p2.y * to_mm, p2.z * to_mm);
            let len = distance_2d(a, b);
            let dx = (b.x - a.x).abs();
            let dy = (b.y - a.y).abs();
            if (900.0..=12000.0).contains(&len)
                && dx >= 250.0
                && dy >= 250.0
                && (dy.min(dx) / dy.max(dx)) >= 0.08
                && diag_segs.iter().all(|d| !d.handle.eq_ignore_ascii_case(&ent.handle))
            {
                diag_segs.push(DiagCand {
                    handle: ent.handle.clone(),
                    a,
                    b,
                    len,
                });
            }
        };
        match &ent.geometry {
            EntityGeometry::Line { start, end } => push_diag(*start, *end),
            EntityGeometry::Polyline { vertices, closed: false, elevation, .. } if vertices.len() == 2 => {
                push_diag(
                    Point3D::new(vertices[0].x, vertices[0].y, *elevation),
                    Point3D::new(vertices[1].x, vertices[1].y, *elevation),
                );
            }
            _ => {}
        }
    }
    let mut used_diag = vec![false; diag_segs.len()];
    for i in 0..diag_segs.len() {
        if used_diag[i] {
            continue;
        }
        let d1 = &diag_segs[i];
        let m1 = Point3D::xy(0.5 * (d1.a.x + d1.b.x), 0.5 * (d1.a.y + d1.b.y));
        for j in (i + 1)..diag_segs.len() {
            if used_diag[j] {
                continue;
            }
            let d2 = &diag_segs[j];
            if (d1.len - d2.len).abs() > d1.len.max(d2.len) * 0.22 + 150.0 {
                continue;
            }
            let m2 = Point3D::xy(0.5 * (d2.a.x + d2.b.x), 0.5 * (d2.a.y + d2.b.y));
            if distance_2d(m1, m2) > 250.0 {
                continue;
            }
            // Opposite diagonal orientation (forming an X)
            let s1x = d1.b.x - d1.a.x;
            let s1y = d1.b.y - d1.a.y;
            let s2x = d2.b.x - d2.a.x;
            let s2y = d2.b.y - d2.a.y;
            let cross = (s1x * s2y - s1y * s2x).abs() / (d1.len * d2.len);
            if cross < 0.14 {
                continue;
            }
            if let Some(vbb) = BoundingBox3D::from_points(&[d1.a, d1.b, d2.a, d2.b]) {
                let vw = vbb.max.x - vbb.min.x;
                let vh = vbb.max.y - vbb.min.y;
                let varea = (vw * vh) / 1_000_000.0;
                if vw >= 600.0 && vh >= 600.0 && (1.0..=80.0).contains(&varea) {
                    used_diag[i] = true;
                    used_diag[j] = true;
                    // Compute exact 2D intersection of the two diagonals so adjacent curved slabs
                    // overlapping only the rectangular AABB are NEVER misclassified as void!
                    let denom = s1x * s2y - s1y * s2x;
                    let exact_ctr = if denom.abs() > 1e-6 {
                        let rx = d2.a.x - d1.a.x;
                        let ry = d2.a.y - d1.a.y;
                        let t = (rx * s2y - ry * s2x) / denom;
                        Point3D::xy(d1.a.x + t * s1x, d1.a.y + t * s1y)
                    } else {
                        Point3D::xy(0.5 * (m1.x + m2.x), 0.5 * (m1.y + m2.y))
                    };
                    out.crossed_void_bays.push(CrossedVoidBay {
                        void_id: format!("VOID-{:02}", out.crossed_void_bays.len() + 1),
                        diagonal_handles: vec![d1.handle.clone(), d2.handle.clone()],
                        bounds: vbb,
                        area_m2: (varea * 100.0).round() / 100.0,
                        center: Some(exact_ctr),
                        diagonal_segments: vec![(d1.a, d1.b), (d2.a, d2.b)],
                    });
                    // Seal the perimeter of X-crossed void bays so sliding glass adjacent to `"THÔNG TẦNG"`
                    // does NOT merge the void into adjacent usable floor area!
                    let p_bl = Point3D::xy(vbb.min.x, vbb.min.y);
                    let p_br = Point3D::xy(vbb.max.x, vbb.min.y);
                    let p_tr = Point3D::xy(vbb.max.x, vbb.max.y);
                    let p_tl = Point3D::xy(vbb.min.x, vbb.max.y);
                    for edge in [(p_bl, p_br), (p_br, p_tr), (p_tr, p_tl), (p_tl, p_bl)] {
                        out.wall_segments.push(edge);
                        out.thin_partition_segments.push(edge);
                    }
                    break;
                }
            }
        }
    }

    // 2.6d. P3 (L05): Single-Line Schematic Wall Fallback (when plan has 0 double-line walls!)
    if out.walls.is_empty() && out.wall_segments.is_empty() && segs.len() >= 3 {
        let mut connected_count = 0usize;
        for (i, s1) in segs.iter().enumerate() {
            let joined = segs.iter().enumerate().any(|(j, s2)| {
                i != j
                    && (distance_2d(s1.a, s2.a) <= 25.0
                        || distance_2d(s1.a, s2.b) <= 25.0
                        || distance_2d(s1.b, s2.a) <= 25.0
                        || distance_2d(s1.b, s2.b) <= 25.0)
            });
            if joined {
                connected_count += 1;
            }
        }
        if connected_count >= 3 {
            for (idx, s) in segs.iter().enumerate() {
                if !s.is_stair_tread && s.len >= 300.0 {
                    out.wall_segments.push((s.a, s.b));
                    out.single_line_schematic_walls.push(SingleLineWallCandidate {
                        wall_id: format!("SLWALL-{:02}", idx + 1),
                        stable_target_id: None,
                        handle: s.handle.clone(),
                        layer: s.layer.clone(),
                        start: s.a,
                        end: s.b,
                        length_mm: (s.len * 10.0).round() / 10.0,
                        thickness_mm: None,
                        measurement_kind: MeasurementKind::HeuristicEstimate,
                    });
                }
            }
        }
    }

    // 2.6e. Exploded ModelSpace Swing Doors (raw LINE leaf + 65°..110° ARC swing at hinge endpoint, e.g. L06/L12/exploded plans)
    {
        let mut raw_arcs: Vec<(&CadEntity, Point3D, f64, f64, f64, f64)> = Vec::new();
        let mut raw_lines: Vec<(&CadEntity, Point3D, Point3D, f64)> = Vec::new();
        for ent in top_entities {
            if is_non_structural_overlay_layer(&ent.layer) || is_cut_wall_layer(&ent.layer) {
                continue;
            }
            if let Some(bb) = entity_bounds_mm(ent, to_mm) {
                if let Some(sw) = scope_mm {
                    if !bb.intersects_2d(&sw) {
                        continue;
                    }
                }
            }
            match &ent.geometry {
                EntityGeometry::Arc {
                    center,
                    radius,
                    start_angle_rad,
                    end_angle_rad,
                    ..
                } => {
                    let r = radius.abs() * to_mm;
                    let sweep = arc_sweep_angle(*start_angle_rad, *end_angle_rad);
                    if (550.0..=1350.0).contains(&r) && (1.10..=1.95).contains(&sweep) {
                        raw_arcs.push((
                            ent,
                            Point3D::new(center.x * to_mm, center.y * to_mm, center.z * to_mm),
                            r,
                            *start_angle_rad,
                            *end_angle_rad,
                            sweep,
                        ));
                    }
                }
                EntityGeometry::Line { start, end } => {
                    let p1 = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                    let p2 = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                    let ln = distance_2d(p1, p2);
                    if (550.0..=1350.0).contains(&ln) {
                        raw_lines.push((ent, p1, p2, ln));
                    }
                }
                _ => {}
            }
        }
        let mut used_lines = vec![false; raw_lines.len()];
        for (arc_ent, ctr, r, st_rad, en_rad, _sweep) in &raw_arcs {
            // Skip if an existing opening already sits at this arc center
            if out.openings.iter().any(|o| distance_2d(o.center, *ctr) <= *r * 0.85) {
                continue;
            }
            let p_st = Point3D::new(ctr.x + r * st_rad.cos(), ctr.y + r * st_rad.sin(), ctr.z);
            let p_en = Point3D::new(ctr.x + r * en_rad.cos(), ctr.y + r * en_rad.sin(), ctr.z);
            let mut matched_li: Option<(usize, Point3D)> = None;
            for (li, (_lent, l1, l2, llen)) in raw_lines.iter().enumerate() {
                if used_lines[li] || (*llen - *r).abs() > 85.0 {
                    continue;
                }
                let (hinge_ok, tip) = if distance_2d(*l1, *ctr) <= 65.0 {
                    (true, *l2)
                } else if distance_2d(*l2, *ctr) <= 65.0 {
                    (true, *l1)
                } else {
                    (false, *l2)
                };
                if hinge_ok {
                    // Latch point on threshold is the OTHER arc endpoint from the open leaf tip!
                    let latch = if distance_2d(tip, p_st) <= distance_2d(tip, p_en) {
                        p_en
                    } else {
                        p_st
                    };
                    matched_li = Some((li, latch));
                    break;
                }
            }
            if let Some((li, latch)) = matched_li {
                used_lines[li] = true;
                let (leaf_ent, _, _, _) = raw_lines[li];
                let mid = Point3D::new(0.5 * (ctr.x + latch.x), 0.5 * (ctr.y + latch.y), ctr.z);
                if let Some(obb) = BoundingBox3D::from_points(&[*ctr, latch, p_st, p_en]) {
                    *open_idx += 1;
                    out.wall_segments.push((*ctr, latch));
                    out.openings.push(RecognizedOpening {
                        opening_id: format!("OP-{:02}", *open_idx),
                        stable_target_id: None,
                        opening_kind: OpeningKind::SingleSwingDoor,
                        opening_role: "door".into(),
                        center: mid,
                        bounds: obb,
                        width_mm: (*r * 10.0).round() / 10.0,
                        depth_mm: 0.0,
                        door_metrics: DoorMetrics {
                            opening_width_mm: Some((*r * 10.0).round() / 10.0),
                            rough_opening_width_mm: Some((*r * 10.0).round() / 10.0),
                            clear_width_mm: None,
                            leaf_width_mm: Some((*r * 10.0).round() / 10.0),
                            frame_width_mm: None,
                            frame_depth_mm: None,
                            host_wall_thickness_mm: None,
                            block_bbox_width_mm: ((obb.max.x - obb.min.x).max(obb.max.y - obb.min.y) * 10.0).round() / 10.0,
                            block_bbox_depth_mm: ((obb.max.x - obb.min.x).min(obb.max.y - obb.min.y) * 10.0).round() / 10.0,
                            swing_envelope_mm: Some((*r * 10.0).round() / 10.0),
                            metric_basis: "exploded_swing_arc_and_leaf: frame_depth=unknown (NEVER swing bbox or host wall)".into(),
                        },
                        door_assembly: None,
                        measurement_kind: MeasurementKind::DirectMeasurement,
                        closure_line: Some((*ctr, latch)),
                        adjacent_space_ids: vec![],
                        block_name: None,
                        attributes: std::collections::BTreeMap::new(),
                        project_mark: None,
                        mark_source_handle: None,
                        mark_status: "missing".into(),
                        evidence_codes: vec!["leaf_and_swing".into(), "measured_gap".into()],
                        is_rough_candidate: false,
                        evidence: vec![format!(
                            "Exploded swing door (arc {} + leaf {} on '{}'): width={:.0} mm",
                            arc_ent.handle, leaf_ent.handle, arc_ent.layer, r
                        )],
                        provenance: make_provenance(arc_ent, Some(leaf_ent.handle.clone())),
                        confidence: 0.90,
                        uncertainties: vec![],
                    });
                }
            }
        }
    }

    // 2.6e2. P0.5 #1: Exploded Multi-Leaf Folding/Sliding Doors (e.g. sill LINE + >=2 leaf polylines on door layer)
    //        AND Single Closed Rectangular Window / Glazing Polylines on door/window layers (e.g. `CUA SO` frames)!
    {
        struct DoorSill<'a> {
            ent: &'a CadEntity,
            a: Point3D,
            b: Point3D,
            len: f64,
            ux: f64,
            uy: f64,
            bb: BoundingBox3D,
        }
        struct DoorClosedRect<'a> {
            ent: &'a CadEntity,
            bb: BoundingBox3D,
            ctr: Point3D,
            long_mm: f64,
            short_mm: f64,
            centerline: (Point3D, Point3D),
        }
        let mut door_sills: Vec<DoorSill<'_>> = Vec::new();
        let mut door_rects: Vec<DoorClosedRect<'_>> = Vec::new();
        let mut door_detail_pts: Vec<(Point3D, String)> = Vec::new();

        for ent in top_entities {
            if !is_door_layer(&ent.layer) && !upper_ascii(&ent.layer).contains("KINH") {
                continue;
            }
            if stair_tread_handles.contains(&ent.handle.to_uppercase()) {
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
                if (bb.max.x - bb.min.x) > sw_x * 0.9 || (bb.max.y - bb.min.y) > sw_y * 0.9 {
                    continue;
                }
            }
            match &ent.geometry {
                EntityGeometry::Line { start, end } => {
                    let a = Point3D::new(start.x * to_mm, start.y * to_mm, start.z * to_mm);
                    let b = Point3D::new(end.x * to_mm, end.y * to_mm, end.z * to_mm);
                    let len = distance_2d(a, b);
                    door_detail_pts.push((Point3D::xy(0.5 * (a.x + b.x), 0.5 * (a.y + b.y)), ent.handle.clone()));
                    if (700.0..=5500.0).contains(&len) {
                        door_sills.push(DoorSill {
                            ent,
                            a,
                            b,
                            len,
                            ux: (b.x - a.x) / len,
                            uy: (b.y - a.y) / len,
                            bb,
                        });
                    }
                }
                EntityGeometry::Polyline {
                    vertices,
                    closed,
                    elevation,
                    ..
                } => {
                    if *closed && vertices.len() >= 4 && vertices.len() <= 6 {
                        let obb = measure_oriented_box(&[ent], &bb, 0.0, to_mm);
                        let long_mm = obb.long_mm.max((bb.max.x - bb.min.x).max(bb.max.y - bb.min.y));
                        let short_mm = obb.short_mm.min((bb.max.x - bb.min.x).min(bb.max.y - bb.min.y));
                        door_rects.push(DoorClosedRect {
                            ent,
                            bb,
                            ctr: bounds_center(&bb),
                            long_mm,
                            short_mm,
                            centerline: obb.centerline,
                        });
                    } else if !*closed && vertices.len() >= 2 {
                        let a = Point3D::new(vertices[0].x * to_mm, vertices[0].y * to_mm, *elevation * to_mm);
                        let b = Point3D::new(
                            vertices[vertices.len() - 1].x * to_mm,
                            vertices[vertices.len() - 1].y * to_mm,
                            *elevation * to_mm,
                        );
                        door_detail_pts.push((Point3D::xy(0.5 * (a.x + b.x), 0.5 * (a.y + b.y)), ent.handle.clone()));
                        let len = distance_2d(a, b);
                        if vertices.len() == 2 && (700.0..=5500.0).contains(&len) {
                            door_sills.push(DoorSill {
                                ent,
                                a,
                                b,
                                len,
                                ux: (b.x - a.x) / len,
                                uy: (b.y - a.y) / len,
                                bb,
                            });
                        }
                    }
                }
                EntityGeometry::BlockReference { .. } => {
                    door_detail_pts.push((bounds_center(&bb), ent.handle.clone()));
                }
                _ => {}
            }
        }

        // Part A: Exploded Multi-Leaf Folding/Sliding Doors (sill line + >=2 thin leaf rectangles on door layer)
        let mut consumed_leaf_handles: std::collections::HashSet<String> = std::collections::HashSet::new();
        for sill in &door_sills {
            let smid = Point3D::xy(0.5 * (sill.a.x + sill.b.x), 0.5 * (sill.a.y + sill.b.y));
            let already_covered = out.openings.iter().any(|o| {
                distance_2d(o.center, smid) <= 450.0 && (o.width_mm - sill.len).abs() <= 450.0
            });
            if already_covered {
                continue;
            }
            let nx = -sill.uy;
            let ny = sill.ux;
            let mut matched_leaves: Vec<&DoorClosedRect<'_>> = Vec::new();
            for dr in &door_rects {
                if consumed_leaf_handles.contains(&dr.ent.handle) {
                    continue;
                }
                if dr.short_mm > 380.0 || dr.long_mm < 420.0 || dr.long_mm > sill.len * 0.65 {
                    continue;
                }
                // Leaf must project onto sill span and touch/stand within 1000 mm of the sill centerline
                let u_ctr = (dr.ctr.x - sill.a.x) * sill.ux + (dr.ctr.y - sill.a.y) * sill.uy;
                let v_ctr = ((dr.ctr.x - sill.a.x) * nx + (dr.ctr.y - sill.a.y) * ny).abs();
                let touches_sill = point_to_segment_dist_2d(dr.ctr, sill.a, sill.b) <= dr.long_mm * 0.65 + 160.0;
                if u_ctr >= -120.0 && u_ctr <= sill.len + 120.0 && v_ctr <= dr.long_mm + 160.0 && touches_sill {
                    matched_leaves.push(dr);
                }
            }
            if matched_leaves.len() >= 2 {
                let mut pts = vec![sill.a, sill.b];
                let mut max_leaf = 0.0_f64;
                for lf in &matched_leaves {
                    consumed_leaf_handles.insert(lf.ent.handle.clone());
                    pts.push(lf.bb.min);
                    pts.push(lf.bb.max);
                    max_leaf = max_leaf.max(lf.long_mm);
                }
                let obb = BoundingBox3D::from_points(&pts).unwrap_or(sill.bb);
                let round1 = |v: f64| (v * 10.0).round() / 10.0;
                let bw = (obb.max.x - obb.min.x).max(obb.max.y - obb.min.y);
                let bd = (obb.max.x - obb.min.x).min(obb.max.y - obb.min.y);
                *open_idx += 1;
                out.wall_segments.push((sill.a, sill.b));
                out.openings.push(RecognizedOpening {
                    opening_id: format!("OP-{:02}", *open_idx),
                    stable_target_id: None,
                    opening_kind: OpeningKind::SlidingOrFoldingDoor,
                    opening_role: "door".into(),
                    center: smid,
                    bounds: obb,
                    width_mm: round1(sill.len),
                    depth_mm: 0.0,
                    door_metrics: DoorMetrics {
                        opening_width_mm: Some(round1(sill.len)),
                        rough_opening_width_mm: Some(round1(sill.len)),
                        clear_width_mm: None,
                        leaf_width_mm: Some(round1(max_leaf)),
                        frame_width_mm: None,
                        frame_depth_mm: None,
                        host_wall_thickness_mm: None,
                        block_bbox_width_mm: round1(bw),
                        block_bbox_depth_mm: round1(bd),
                        swing_envelope_mm: None,
                        metric_basis: format!(
                            "exploded_multi_leaf_door: sill_len={:.0}mm, {} leaves (max_leaf={:.0}mm), frame_depth=unknown",
                            sill.len,
                            matched_leaves.len(),
                            max_leaf
                        ),
                    },
                    door_assembly: None,
                    measurement_kind: MeasurementKind::DirectMeasurement,
                    closure_line: Some((sill.a, sill.b)),
                    adjacent_space_ids: vec![],
                    block_name: None,
                    attributes: std::collections::BTreeMap::new(),
                    project_mark: None,
                    mark_source_handle: None,
                    mark_status: "missing".into(),
                    evidence_codes: vec!["exploded_multi_leaf".into(), "sill_span".into()],
                    is_rough_candidate: false,
                    evidence: vec![format!(
                        "Exploded multi-leaf folding/sliding door on '{}': sill {} ({:.0} mm) + {} leaf polylines (max leaf {:.0} mm)",
                        sill.ent.layer,
                        sill.ent.handle,
                        sill.len,
                        matched_leaves.len(),
                        max_leaf
                    )],
                    provenance: make_provenance(sill.ent, None),
                    confidence: 0.90,
                    uncertainties: vec![
                        "Cửa xếp/lùa explode — thiếu chiều cao cửa & bề dày khung bao thực trên mặt bằng 2D.".into(),
                    ],
                });
            }
        }

        // Part B: Single Closed Rectangular Window / Glazing Frames on explicit window/door layers (`CUA SO`, `WIN`, `KINH`)
        for dr in &door_rects {
            if consumed_leaf_handles.contains(&dr.ent.handle) {
                continue;
            }
            let lu = upper_ascii(&dr.ent.layer);
            let is_win_or_glaz_layer = lu.contains("CUA SO")
                || lu.contains("CUASO")
                || lu.contains("WIN")
                || lu.contains("KINH")
                || lu.contains("GLAZ");
            if !is_win_or_glaz_layer {
                continue;
            }
            let aspect = if dr.short_mm > 1.0 { dr.long_mm / dr.short_mm } else { 0.0 };
            if !(85.0..=320.0).contains(&dr.short_mm) || !(500.0..=5500.0).contains(&dr.long_mm) || aspect < 2.8 {
                continue;
            }
            // Check whether an equal-or-larger opening already covers this exact frame
            let covered_by_full = out.openings.iter().any(|o| {
                let ov_x = o.bounds.max.x.min(dr.bb.max.x) - o.bounds.min.x.max(dr.bb.min.x);
                let ov_y = o.bounds.max.y.min(dr.bb.max.y) - o.bounds.min.y.max(dr.bb.min.y);
                let touches = ov_x >= -40.0 && ov_y >= -40.0;
                touches && o.width_mm >= dr.long_mm * 0.72
            });
            if covered_by_full {
                continue;
            }
            // Require either explicit `CUA SO`/`WIN` layer or an interior glass/mullion/jamb sub-entity inside the frame
            let has_inner_detail = door_detail_pts.iter().any(|(pt, h)| {
                h != &dr.ent.handle
                    && pt.x >= dr.bb.min.x - 40.0
                    && pt.x <= dr.bb.max.x + 40.0
                    && pt.y >= dr.bb.min.y - 40.0
                    && pt.y <= dr.bb.max.y + 40.0
            });
            if !has_inner_detail && !lu.contains("CUA SO") && !lu.contains("CUASO") {
                continue;
            }
            // Absorb tiny internal sash/mullion block fragments (`block_bbox_depth_mm <= 65 mm`, smaller than outer frame)
            // so we NEVER double-count sub-sashes inside one window frame!
            let mut sub_leaf_w: Option<f64> = None;
            out.openings.retain(|o| {
                let inside = o.center.x >= dr.bb.min.x - 45.0
                    && o.center.x <= dr.bb.max.x + 45.0
                    && o.center.y >= dr.bb.min.y - 45.0
                    && o.center.y <= dr.bb.max.y + 45.0;
                if inside && o.door_metrics.block_bbox_depth_mm <= 65.0 && o.width_mm <= dr.long_mm * 0.72 {
                    sub_leaf_w = Some(sub_leaf_w.map_or(o.width_mm, |prev| prev.max(o.width_mm)));
                    false
                } else {
                    true
                }
            });
            let round1 = |v: f64| (v * 10.0).round() / 10.0;
            let is_glaz = lu.contains("KINH") && dr.long_mm >= 2200.0;
            *open_idx += 1;
            out.wall_segments.push(dr.centerline);
            out.openings.push(RecognizedOpening {
                opening_id: format!("OP-{:02}", *open_idx),
                stable_target_id: None,
                opening_kind: if is_glaz { OpeningKind::GlazingPartition } else { OpeningKind::Window },
                opening_role: if is_glaz { "glazing_partition" } else { "window" }.into(),
                center: dr.ctr,
                bounds: dr.bb,
                width_mm: round1(dr.long_mm),
                depth_mm: round1(dr.short_mm),
                door_metrics: DoorMetrics {
                    opening_width_mm: Some(round1(dr.long_mm)),
                    rough_opening_width_mm: Some(round1(dr.long_mm)),
                    clear_width_mm: None,
                    leaf_width_mm: sub_leaf_w.map(round1),
                    frame_width_mm: None,
                    frame_depth_mm: Some(round1(dr.short_mm)),
                    host_wall_thickness_mm: None,
                    block_bbox_width_mm: round1(dr.long_mm),
                    block_bbox_depth_mm: round1(dr.short_mm),
                    swing_envelope_mm: None,
                    metric_basis: "closed_window_frame_polyline: opening_width=long, frame_depth=short".into(),
                },
                door_assembly: None,
                measurement_kind: MeasurementKind::DirectMeasurement,
                closure_line: Some(dr.centerline),
                adjacent_space_ids: vec![],
                block_name: None,
                attributes: std::collections::BTreeMap::new(),
                project_mark: None,
                mark_source_handle: None,
                mark_status: "missing".into(),
                evidence_codes: vec!["window_frame_polyline".into()],
                is_rough_candidate: false,
                evidence: vec![format!(
                    "Closed window/glazing frame polyline {:.0}x{:.0} mm on '{}' (handle {})",
                    dr.long_mm, dr.short_mm, dr.ent.layer, dr.ent.handle
                )],
                provenance: make_provenance(dr.ent, None),
                confidence: 0.86,
                uncertainties: vec![
                    "Cửa sổ/vách kính polyline rời — cần xác nhận chiều cao ô cửa và cao độ bậu.".into(),
                ],
            });
        }
    }

    // 2.6f. Exploded ModelSpace Furniture & Sanitary Fixtures on furniture/fixture layers (e.g. L10 & exploded plans)
    {
        struct FurnRect<'a> {
            ent: &'a CadEntity,
            bb: BoundingBox3D,
            w: f64,
            h: f64,
        }
        let mut f_rects: Vec<FurnRect<'_>> = Vec::new();
        let mut f_circles: Vec<(&CadEntity, Point3D, f64)> = Vec::new();
        let mut f_arcs: Vec<(&CadEntity, Point3D, f64)> = Vec::new();
        for ent in top_entities {
            if !is_furniture_or_fixture_layer(&ent.layer) {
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
            match &ent.geometry {
                EntityGeometry::Polyline { closed, .. } if *closed => {
                    f_rects.push(FurnRect {
                        ent,
                        bb,
                        w: bb.max.x - bb.min.x,
                        h: bb.max.y - bb.min.y,
                    });
                }
                EntityGeometry::Circle { center, radius, .. } => {
                    f_circles.push((
                        ent,
                        Point3D::new(center.x * to_mm, center.y * to_mm, center.z * to_mm),
                        radius.abs() * to_mm,
                    ));
                }
                EntityGeometry::Arc { center, radius, .. } => {
                    f_arcs.push((
                        ent,
                        Point3D::new(center.x * to_mm, center.y * to_mm, center.z * to_mm),
                        radius.abs() * to_mm,
                    ));
                }
                _ => {}
            }
        }
        let mut used_frect = vec![false; f_rects.len()];
        let box_contains_pt = |bb: &BoundingBox3D, p: Point3D, pad: f64| -> bool {
            p.x >= bb.min.x - pad && p.x <= bb.max.x + pad && p.y >= bb.min.y - pad && p.y <= bb.max.y + pad
        };
        for (i, fr) in f_rects.iter().enumerate() {
            if used_frect[i] {
                continue;
            }
            let min_s = fr.w.min(fr.h);
            let max_s = fr.w.max(fr.h);
            let ctr = bounds_center(&fr.bb);
            if out.fixtures.iter().any(|f| distance_2d(f.center, ctr) <= 150.0) {
                continue;
            }
            let burners = f_circles
                .iter()
                .filter(|(_, p, r)| (35.0..=165.0).contains(r) && box_contains_pt(&fr.bb, *p, 30.0))
                .count();
            let drains = f_circles
                .iter()
                .filter(|(_, p, r)| (12.0..=65.0).contains(r) && box_contains_pt(&fr.bb, *p, 30.0))
                .count();
            // 1) Cooktop: 2+ burner circles inside 500..1100 x 320..650 mm rectangle
            if burners >= 2 && (500.0..=1100.0).contains(&max_s) && (320.0..=650.0).contains(&min_s) {
                used_frect[i] = true;
                *fix_idx += 1;
                out.fixtures.push(RecognizedFixture {
                    fixture_id: format!("FIX-{:02}", *fix_idx),
                    stable_target_id: None,
                    category: FixtureCategory::Cooktop,
                    label: "Bếp nấu (hình học rời)".into(),
                    center: ctr,
                    bounds: fr.bb,
                    width_mm: fr.w,
                    depth_mm: fr.h,
                    space_id: None,
                    detection_basis: "exploded_geometry".into(),
                    evidence: vec![format!("Exploded cooktop: {burners} burner circles inside {:.0}x{:.0} mm polyline", fr.w, fr.h)],
                    provenance: make_provenance(fr.ent, None),
                    confidence: 0.90,
                    needs_confirmation: false,
                });
                continue;
            }
            // 2) Kitchen sink vs Lavabo (drain circle inside basin rectangle)
            if drains >= 1 && (340.0..=680.0).contains(&min_s) && (400.0..=1250.0).contains(&max_s) {
                used_frect[i] = true;
                *fix_idx += 1;
                let is_kitchen_sink = max_s >= 720.0;
                out.fixtures.push(RecognizedFixture {
                    fixture_id: format!("FIX-{:02}", *fix_idx),
                    stable_target_id: None,
                    category: if is_kitchen_sink { FixtureCategory::KitchenSink } else { FixtureCategory::Lavabo },
                    label: if is_kitchen_sink { "Chậu rửa bếp (hình học rời)".into() } else { "Lavabo (hình học rời)".into() },
                    center: ctr,
                    bounds: fr.bb,
                    width_mm: fr.w,
                    depth_mm: fr.h,
                    space_id: None,
                    detection_basis: "exploded_geometry".into(),
                    evidence: vec![format!("Exploded basin with drain circle ({:.0}x{:.0} mm)", fr.w, fr.h)],
                    provenance: make_provenance(fr.ent, None),
                    confidence: 0.88,
                    needs_confirmation: false,
                });
                continue;
            }
            // 3) Toilet: cistern rect (300..550 x 120..280 mm) adjacent to bowl arc (r=120..260 mm)
            if (300.0..=550.0).contains(&max_s) && (120.0..=280.0).contains(&min_s) {
                let near_bowl = f_arcs
                    .iter()
                    .find(|(_, p, r)| (120.0..=260.0).contains(r) && point_to_box_dist_2d(*p, &fr.bb) <= 280.0);
                if let Some((_, bpt, br)) = near_bowl {
                    used_frect[i] = true;
                    *fix_idx += 1;
                    let tbb = BoundingBox3D {
                        min: Point3D::xy(fr.bb.min.x.min(bpt.x - br), fr.bb.min.y.min(bpt.y - br)),
                        max: Point3D::xy(fr.bb.max.x.max(bpt.x + br), fr.bb.max.y.max(bpt.y + br)),
                    };
                    out.fixtures.push(RecognizedFixture {
                        fixture_id: format!("FIX-{:02}", *fix_idx),
                        stable_target_id: None,
                        category: FixtureCategory::Toilet,
                        label: "Bàn cầu WC (hình học rời)".into(),
                        center: bounds_center(&tbb),
                        bounds: tbb,
                        width_mm: tbb.max.x - tbb.min.x,
                        depth_mm: tbb.max.y - tbb.min.y,
                        space_id: None,
                        detection_basis: "exploded_geometry".into(),
                        evidence: vec![format!("Exploded toilet: cistern {:.0}x{:.0} mm + bowl arc r={:.0} mm", fr.w, fr.h, br)],
                        provenance: make_provenance(fr.ent, None),
                        confidence: 0.88,
                        needs_confirmation: false,
                    });
                    continue;
                }
            }
            // 4) Double/Single Bed: 1350..2250 x 1800..2350 mm containing 1..2 pillow rectangles (400..900 x 250..550 mm)
            if (1350.0..=2250.0).contains(&min_s) && (1800.0..=2350.0).contains(&max_s) {
                let pillows = f_rects
                    .iter()
                    .enumerate()
                    .filter(|(j, pr)| {
                        *j != i
                            && (250.0..=550.0).contains(&pr.w.min(pr.h))
                            && (400.0..=900.0).contains(&pr.w.max(pr.h))
                            && box_contains_pt(&fr.bb, bounds_center(&pr.bb), 20.0)
                    })
                    .count();
                if pillows >= 1 {
                    used_frect[i] = true;
                    *fix_idx += 1;
                    out.fixtures.push(RecognizedFixture {
                        fixture_id: format!("FIX-{:02}", *fix_idx),
                        stable_target_id: None,
                        category: FixtureCategory::Bed,
                        label: "Giường ngủ (hình học rời)".into(),
                        center: ctr,
                        bounds: fr.bb,
                        width_mm: fr.w,
                        depth_mm: fr.h,
                        space_id: None,
                        detection_basis: "exploded_geometry".into(),
                        evidence: vec![format!("Exploded bed {:.0}x{:.0} mm containing {pillows} pillow rectangle(s)", fr.w, fr.h)],
                        provenance: make_provenance(fr.ent, None),
                        confidence: 0.90,
                        needs_confirmation: false,
                    });
                    continue;
                }
            }
            // 5) Sofa: 1700..3200 x 750..1150 mm on furniture layer
            if (750.0..=1150.0).contains(&min_s) && (1700.0..=3200.0).contains(&max_s) {
                used_frect[i] = true;
                *fix_idx += 1;
                out.fixtures.push(RecognizedFixture {
                    fixture_id: format!("FIX-{:02}", *fix_idx),
                    stable_target_id: None,
                    category: FixtureCategory::SofaSet,
                    label: "Bộ Sofa (hình học rời)".into(),
                    center: ctr,
                    bounds: fr.bb,
                    width_mm: fr.w,
                    depth_mm: fr.h,
                    space_id: None,
                    detection_basis: "exploded_geometry".into(),
                    evidence: vec![format!("Exploded sofa footprint {:.0}x{:.0} mm on '{}'", fr.w, fr.h, fr.ent.layer)],
                    provenance: make_provenance(fr.ent, None),
                    confidence: 0.80,
                    needs_confirmation: false,
                });
                continue;
            }
            // 6) Long counter/console polyline (1600..4500 x 350..720 mm) -> refined by kitchen/sofa post-pass!
            if (350.0..=720.0).contains(&min_s) && (1600.0..=4500.0).contains(&max_s) {
                used_frect[i] = true;
                *fix_idx += 1;
                out.fixtures.push(RecognizedFixture {
                    fixture_id: format!("FIX-{:02}", *fix_idx),
                    stable_target_id: None,
                    category: FixtureCategory::WardrobeOrCabinet,
                    label: format!("Tủ / Kệ / Bàn dài ({:.0}x{:.0} mm)", fr.w, fr.h),
                    center: ctr,
                    bounds: fr.bb,
                    width_mm: fr.w,
                    depth_mm: fr.h,
                    space_id: None,
                    detection_basis: "exploded_geometry".into(),
                    evidence: vec![format!("Exploded counter/console polyline {:.0}x{:.0} mm on '{}'", fr.w, fr.h, fr.ent.layer)],
                    provenance: make_provenance(fr.ent, None),
                    confidence: 0.68,
                    needs_confirmation: true,
                });
            }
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
                        stable_target_id: None,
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

enum CrossSectionCheck {
    Uniform,
    NonUniform { min_w: f64, max_w: f64 },
}

/// Remove consecutive duplicate and collinear vertices from a wall polygon (in mm).
fn simplify_wall_polygon_pts(pts: &[Point3D], closed: bool) -> Vec<Point3D> {
    let mut dedup: Vec<Point3D> = Vec::with_capacity(pts.len());
    for &p in pts {
        if dedup.last().is_none_or(|&prev| distance_2d(prev, p) > 1.0) {
            dedup.push(p);
        }
    }
    if closed && dedup.len() > 2 && distance_2d(dedup[0], *dedup.last().unwrap()) <= 1.0 {
        dedup.pop();
    }
    if dedup.len() <= 3 || !closed {
        return dedup;
    }
    let mut out: Vec<Point3D> = Vec::with_capacity(dedup.len());
    let n = dedup.len();
    for i in 0..n {
        let prev = dedup[(i + n - 1) % n];
        let curr = dedup[i];
        let next = dedup[(i + 1) % n];
        let v1x = curr.x - prev.x;
        let v1y = curr.y - prev.y;
        let v2x = next.x - curr.x;
        let v2y = next.y - curr.y;
        let l1 = v1x.hypot(v1y);
        let l2 = v2x.hypot(v2y);
        if l1 > 1e-3 && l2 > 1e-3 {
            let cross = (v1x * v2y - v1y * v2x).abs() / (l1 * l2);
            let dot = (v1x * v2x + v1y * v2y) / (l1 * l2);
            if cross < 0.015 && dot > 0.0 {
                continue; // Collinear continuation vertex
            }
        }
        out.push(curr);
    }
    out
}

fn polygon_signed_area_2d(poly: &[Point3D]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

/// Ray-cast cross-section uniformity check for multi-vertex (>4) closed wall polygons
/// (L-walls, T-walls, U-walls, stepped-thickness walls).
/// Measures the inward perpendicular thickness from the midpoint of each major edge (>= 220 mm).
fn validate_closed_wall_cross_section(poly: &[Point3D], est_t: f64) -> CrossSectionCheck {
    let n = poly.len();
    if n <= 4 {
        return CrossSectionCheck::Uniform;
    }
    let ccw = polygon_signed_area_2d(poly) >= 0.0;
    let mut widths: Vec<f64> = Vec::new();

    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len < 220.0 {
            continue;
        }
        // Inward normal for CCW polygon is (-dy/len, dx/len); negate if CW
        let sign = if ccw { 1.0 } else { -1.0 };
        let nx = sign * (-dy / len);
        let ny = sign * (dx / len);

        // Sample 3 interior points along the edge (t = 0.25, 0.5, 0.75) to avoid corner bevel artifacts
        for frac in [0.25, 0.50, 0.75] {
            let ox = a.x + dx * frac;
            let oy = a.y + dy * frac;
            let mut min_hit = f64::INFINITY;
            for j in 0..n {
                if j == i {
                    continue;
                }
                let p = poly[j];
                let q = poly[(j + 1) % n];
                let ex = q.x - p.x;
                let ey = q.y - p.y;
                // Ray O + t*N intersects segment P + u*E
                let denom = nx * ey - ny * ex;
                if denom.abs() < 1e-9 {
                    continue;
                }
                let rx = p.x - ox;
                let ry = p.y - oy;
                let t = (rx * ey - ry * ex) / denom;
                let u = (rx * ny - ry * nx) / denom;
                if t > 5.0 && (0.0..=1.0).contains(&u) && t < min_hit {
                    min_hit = t;
                }
            }
            if min_hit.is_finite() && min_hit <= 800.0 {
                widths.push(min_hit);
            }
        }
    }

    if widths.len() < 3 {
        return CrossSectionCheck::Uniform;
    }
    widths.sort_by(|a, b| a.total_cmp(b));
    // Discard top/bottom 10% outliers (e.g. a ray shooting down the leg of an L-wall from a corner cap)
    let lo_idx = (widths.len() / 10).min(widths.len() - 1);
    let hi_idx = (widths.len() - 1).saturating_sub(widths.len() / 10).max(lo_idx);
    let min_w = widths[lo_idx];
    let max_w = widths[hi_idx];
    let ratio = if min_w > 1.0 { max_w / min_w } else { 99.0 };
    let matches_est = (min_w - est_t).abs() <= (est_t * 0.28).max(30.0)
        && (max_w - est_t).abs() <= (est_t * 0.28).max(30.0);

    if ratio <= 1.28 && matches_est {
        CrossSectionCheck::Uniform
    } else {
        CrossSectionCheck::NonUniform { min_w, max_w }
    }
}

/// Build an approximate footprint polygon for an open wall polyline (for geometric overlap checking).
/// Handles both straight open strips AND nearly-closed multi-vertex unclosed wall loops (`closed=false` with coincident ends)!
fn make_open_wall_strip_polygon(pts: &[Point3D], thickness_mm: f64) -> Vec<Point3D> {
    if pts.len() < 2 {
        return vec![];
    }
    // If multi-vertex open polyline encloses real area (e.g. unclosed CAD wall boundary loop), use its cleaned polygon!
    if pts.len() >= 4 {
        let cleaned = simplify_wall_polygon_pts(pts, true);
        if cleaned.len() >= 3 && polygon_signed_area_2d(&cleaned).abs() >= 10_000.0 {
            return cleaned;
        }
    }
    // Otherwise build an oriented strip around its longest span (or bbox fallback if endpoints coincide)
    let mut best_a = pts[0];
    let mut best_b = *pts.last().unwrap();
    let mut best_len = distance_2d(best_a, best_b);
    for w in pts.windows(2) {
        let d = distance_2d(w[0], w[1]);
        if d > best_len {
            best_len = d;
            best_a = w[0];
            best_b = w[1];
        }
    }
    if best_len < 1.0 {
        return vec![];
    }
    let dx = best_b.x - best_a.x;
    let dy = best_b.y - best_a.y;
    let half = 0.5 * thickness_mm;
    let nx = -dy / best_len * half;
    let ny = dx / best_len * half;
    vec![
        Point3D::new(best_a.x - nx, best_a.y - ny, best_a.z),
        Point3D::new(best_b.x - nx, best_b.y - ny, best_b.z),
        Point3D::new(best_b.x + nx, best_b.y + ny, best_b.z),
        Point3D::new(best_a.x + nx, best_a.y + ny, best_a.z),
    ]
}

fn point_in_polygon_2d(px: f64, py: f64, poly: &[Point3D]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let xi = poly[i].x;
        let yi = poly[i].y;
        let xj = poly[j].x;
        let yj = poly[j].y;
        let intersect = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / (yj - yi + 1e-12) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// High-precision 2D polygon intersection area (mm²) supporting arbitrary convex AND concave L/T wall footprints.
/// Uses adaptive fine grid sampling over ONLY the intersection AABB (typically 10..20 mm step, <= 40,000 samples).
fn polygon_intersection_area_mm2(
    poly_a: &[Point3D],
    bb_a: &BoundingBox3D,
    poly_b: &[Point3D],
    bb_b: &BoundingBox3D,
) -> f64 {
    if poly_a.len() < 3 || poly_b.len() < 3 {
        return 0.0;
    }
    let min_x = bb_a.min.x.max(bb_b.min.x);
    let max_x = bb_a.max.x.min(bb_b.max.x);
    let min_y = bb_a.min.y.max(bb_b.min.y);
    let max_y = bb_a.max.y.min(bb_b.max.y);
    if max_x <= min_x || max_y <= min_y {
        return 0.0;
    }
    let w = max_x - min_x;
    let h = max_y - min_y;
    let step = ((w * h / 25_000.0).sqrt()).clamp(8.0, 35.0);
    let nx = ((w / step).ceil() as usize).clamp(1, 250);
    let ny = ((h / step).ceil() as usize).clamp(1, 250);
    let dx = w / (nx as f64);
    let dy = h / (ny as f64);
    let mut hits = 0usize;
    for iy in 0..ny {
        let py = min_y + (iy as f64 + 0.5) * dy;
        for ix in 0..nx {
            let px = min_x + (ix as f64 + 0.5) * dx;
            if point_in_polygon_2d(px, py, poly_a) && point_in_polygon_2d(px, py, poly_b) {
                hits += 1;
            }
        }
    }
    (hits as f64) * dx * dy
}

fn wall_principal_axis_2d(w: &RecognizedWall) -> Option<(f64, f64)> {
    // Dominant edge direction from footprint polygon (for distinguishing collinear vs perpendicular junction)
    let mut best_len = 0.0;
    let mut best_dir = None;
    let n = w.footprint_polygon.len();
    for i in 0..n {
        let a = w.footprint_polygon[i];
        let b = w.footprint_polygon[(i + 1) % n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let l = dx.hypot(dy);
        if l > best_len {
            best_len = l;
            best_dir = Some((dx / l, dy / l));
        }
    }
    best_dir
}

/// P0.2 Geometric Wall Strip Overlap & Duplicate Reconciliation:
/// - Compares exact 2D wall footprint polygons in the same Z elevation band (`|dZ| <= 50 mm`).
/// - Deduplicates exact/near-exact duplicate walls (`ratio >= 0.72` & similar area) so no physical wall is double-counted.
/// - Flags unresolved partial/collinear overlaps (`ratio >= 0.22`, excluding normal perpendicular corner junctions)
///   as `OverlapConflictNeedsReview` and excludes them from `DirectMeasurement` / eligible totals.
/// - Preserves stacked identical wall instances on different floors (`|dZ| > 50 mm`).
fn reconcile_wall_overlaps(walls: &mut [RecognizedWall]) {
    let n = walls.len();
    if n < 2 {
        return;
    }

    // Track actions to apply after pairwise scan
    let mut exact_dup_of: Vec<Option<(String, f64)>> = vec![None; n];
    let mut conflict_with: Vec<Vec<(String, f64)>> = vec![Vec::new(); n];

    let wall_priority = |w: &RecognizedWall| -> (u8, i64) {
        let mk_rank = match w.measurement_kind {
            MeasurementKind::DirectMeasurement => 2,
            MeasurementKind::HeuristicEstimate => 1,
            _ => 0,
        };
        let conf_i = (w.confidence * 1000.0).round() as i64;
        (mk_rank, conf_i)
    };

    for i in 0..n {
        if exact_dup_of[i].is_some() {
            continue;
        }
        for j in (i + 1)..n {
            if exact_dup_of[j].is_some() {
                continue;
            }
            // Different Z floor/elevation -> independent physical walls, NEVER conflate!
            if (walls[i].elevation_mm - walls[j].elevation_mm).abs() > 50.0 {
                continue;
            }
            // Different nested block/Xref instance path -> check carefully; same physical XY on same Z still flagged
            if !walls[i].bounds.intersects_2d(&walls[j].bounds) {
                continue;
            }
            let inter_mm2 = polygon_intersection_area_mm2(
                &walls[i].footprint_polygon,
                &walls[i].bounds,
                &walls[j].footprint_polygon,
                &walls[j].bounds,
            );
            if inter_mm2 < 2_500.0 {
                continue; // < 50x50 mm grazing touch
            }
            let area_i_mm2 = (walls[i].footprint_area_m2 * 1_000_000.0).max(1.0);
            let area_j_mm2 = (walls[j].footprint_area_m2 * 1_000_000.0).max(1.0);
            let min_a = area_i_mm2.min(area_j_mm2);
            let max_a = area_i_mm2.max(area_j_mm2);
            let ratio = (inter_mm2 / min_a).min(1.0);
            let area_diff_ratio = (area_i_mm2 - area_j_mm2).abs() / max_a;

            // Check whether the two walls are approximately perpendicular (normal L/T corner junction!)
            let is_perpendicular_junction = if let (Some(di), Some(dj)) =
                (wall_principal_axis_2d(&walls[i]), wall_principal_axis_2d(&walls[j]))
            {
                let cos_ang = (di.0 * dj.0 + di.1 * dj.1).abs();
                let corner_area = walls[i].thickness_mm * walls[j].thickness_mm;
                cos_ang < 0.25 && inter_mm2 <= corner_area * 1.45
            } else {
                false
            };
            if is_perpendicular_junction {
                continue;
            }

            if ratio >= 0.72 && area_diff_ratio <= 0.25 {
                // Exact / near-exact duplicate physical wall on same Z -> keep canonical winner, exclude duplicate!
                let (winner, loser) = if wall_priority(&walls[i]) >= wall_priority(&walls[j]) {
                    (i, j)
                } else {
                    (j, i)
                };
                exact_dup_of[loser] = Some((walls[winner].wall_id.clone(), ratio));
                if loser == i {
                    break;
                }
            } else if ratio >= 0.22 {
                // Partial / nested overlap conflict -> flag for review & block from confirmed totals!
                conflict_with[i].push((walls[j].wall_id.clone(), ratio));
                conflict_with[j].push((walls[i].wall_id.clone(), ratio));
            }
        }
    }

    for i in 0..n {
        if let Some((canon_id, ratio)) = &exact_dup_of[i] {
            walls[i].overlap_status = WallOverlapStatus::ExactDuplicateExcluded;
            walls[i].duplicate_of_wall_id = Some(canon_id.clone());
            walls[i].overlap_ratio = Some((*ratio * 1000.0).round() / 1000.0);
            walls[i].measurement_kind = MeasurementKind::Unknown;
            walls[i].uncertainties.push(format!(
                "TRÙNG HÌNH HỌC ({:.1}% diện tích dải tường giao với {} ở cùng cao độ Z={:.0} mm) — đã loại trừ khỏi tổng đo trực tiếp và khối lượng đủ điều kiện để chống bóc trùng.",
                ratio * 100.0, canon_id, walls[i].elevation_mm
            ));
        } else if !conflict_with[i].is_empty() {
            let max_r = conflict_with[i]
                .iter()
                .map(|(_, r)| *r)
                .fold(0.0f64, f64::max);
            let ids: Vec<String> = conflict_with[i].iter().map(|(id, _)| id.clone()).collect();
            walls[i].overlap_status = WallOverlapStatus::OverlapConflictNeedsReview;
            walls[i].conflicting_wall_ids = ids.clone();
            walls[i].overlap_ratio = Some((max_r * 1000.0).round() / 1000.0);
            walls[i].measurement_kind = MeasurementKind::Unknown;
            walls[i].uncertainties.push(format!(
                "XUNG ĐỘT GIAO DẢI TƯỜNG ({:.1}% giao hình học với {} ở cùng cao độ Z={:.0} mm) — đưa vào Can_XacNhan và loại trừ khỏi tổng đủ điều kiện cho đến khi KTS tách rõ.",
                max_r * 100.0,
                ids.join(", "),
                walls[i].elevation_mm
            ));
        }
    }
}

#[cfg(test)]
mod r3_p1_tests {
    use super::*;
    use project_schema::{CadEntity, DrawingSpace, EntityKind};
    use std::collections::BTreeMap;

    fn mk_line(h: &str, ly: &str, x1: f64, y1: f64, x2: f64, y2: f64, path: Vec<&str>) -> CadEntity {
        let mn = Point3D::xy(x1.min(x2), y1.min(y2));
        let mx = Point3D::xy(x1.max(x2), y1.max(y2));
        CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: ly.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D { min: mn, max: mx }),
            geometry: EntityGeometry::Line { start: Point3D::xy(x1, y1), end: Point3D::xy(x2, y2) },
            source_entity_handle: None,
            parent_block_handle: path.first().map(|s| s.to_string()),
            parent_block_name: None,
            block_instance_path: path.into_iter().map(|s| s.to_string()).collect(),
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        }
    }

    fn mk_blk(h: &str, ly: &str, name: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> CadEntity {
        CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::BlockReference,
            layer: ly.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D { min: Point3D::xy(x1, y1), max: Point3D::xy(x2, y2) }),
            geometry: EntityGeometry::BlockReference {
                block_name: name.into(),
                insertion: Point3D::xy(0.5 * (x1 + x2), 0.5 * (y1 + y2)),
                scale: Point3D::new(1.0, 1.0, 1.0),
                rotation_rad: 0.0,
                attributes: BTreeMap::new(),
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
    fn r3_classifies_a_glaz_windows_separates_sanitary_shower_and_encloses_railing_balcony() {
        let mut top = vec![
            // Room walls (0..4000 x 0..3000) + WC interior wall (2200..4000 x 0..3000)
            mk_line("W1", "A-WALL", 0.0, 0.0, 4000.0, 0.0, vec![]),
            mk_line("W2", "A-WALL", 4000.0, 0.0, 4000.0, 3000.0, vec![]),
            mk_line("W3", "A-WALL", 4000.0, 3000.0, 0.0, 3000.0, vec![]),
            mk_line("W4", "A-WALL", 0.0, 3000.0, 0.0, 0.0, vec![]),
            mk_line("W5", "A-WALL", 2200.0, 0.0, 2200.0, 3000.0, vec![]),
            // Balcony outer railing on A-FLOR-HRAL (-1200..0 x 0..3000)
            mk_line("R1", "A-FLOR-HRAL", -1200.0, 0.0, 0.0, 0.0, vec![]),
            mk_line("R2", "A-FLOR-HRAL", -1200.0, 0.0, -1200.0, 3000.0, vec![]),
            mk_line("R3", "A-FLOR-HRAL", -1200.0, 3000.0, 0.0, 3000.0, vec![]),
            // Exterior window block on A-GLAZ (800x150 mm)
            mk_blk("WIN1", "A-GLAZ", "ANON_BLK_W", 800.0, 2925.0, 1600.0, 3075.0),
            // Balcony sliding door on A-DOOR (1400x225 mm)
            mk_blk("DR1", "A-DOOR", "ANON_BLK_D", -112.0, 800.0, 113.0, 2200.0),
            // Sanitary shower glass partition inside WC (2200..4000 at y=1500) on P-SANR-FIXT-HDLN
            mk_blk("SHW1", "P-SANR-FIXT-HDLN", "ANON_BLK_S", 2210.0, 1450.0, 3990.0, 2050.0),
        ];
        let mut exp = vec![
            mk_line("WIN1:1", "A-GLAZ", 800.0, 2925.0, 1600.0, 2925.0, vec!["WIN1"]),
            mk_line("WIN1:2", "A-GLAZ", 800.0, 3075.0, 1600.0, 3075.0, vec!["WIN1"]),
            mk_line("DR1:1", "A-DOOR-FRAM", -112.0, 800.0, -112.0, 2200.0, vec!["DR1"]),
            mk_line("DR1:2", "A-DOOR-FRAM", 113.0, 800.0, 113.0, 2200.0, vec!["DR1"]),
            mk_line("SHW1:1", "P-SANR-FIXT", 2210.0, 1450.0, 3990.0, 1450.0, vec!["SHW1"]),
            CadEntity {
                handle: "SHW1:2".into(),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Arc,
                layer: "P-SANR-FIXT-HDLN".into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: false,
                bounds: Some(BoundingBox3D { min: Point3D::xy(2210.0, 1450.0), max: Point3D::xy(2810.0, 2050.0) }),
                geometry: EntityGeometry::Arc {
                    center: Point3D::xy(2210.0, 1450.0),
                    radius: 600.0,
                    start_angle_rad: 0.0,
                    end_angle_rad: std::f64::consts::FRAC_PI_2,
                    normal: Point3D::new(0.0, 0.0, 1.0),
                },
                source_entity_handle: None,
                parent_block_handle: Some("SHW1".into()),
                parent_block_name: None,
                block_instance_path: vec!["SHW1".into()],
                block_name_path: vec![],
                block_depth: None,
                metadata: BTreeMap::new(),
            },
        ];
        let opts = RecognitionOptions::default();
        let mut elems = extract_elements(&top, &exp, &opts);
        let win = elems.openings.iter().find(|o| o.provenance.handle == "WIN1").expect("WIN1 detected");
        assert_eq!(win.opening_kind, OpeningKind::Window);
        assert_eq!(win.opening_role, "window");

        let dr = elems.openings.iter().find(|o| o.provenance.handle == "DR1").expect("DR1 detected");
        assert_eq!(dr.opening_kind, OpeningKind::SlidingOrFoldingDoor);
        assert_eq!(dr.opening_role, "door");

        let shw = elems.openings.iter().find(|o| o.provenance.handle == "SHW1").expect("SHW1 detected");
        assert_eq!(shw.opening_kind, OpeningKind::GlazingPartition);
        assert_eq!(shw.opening_role, "sanitary_shower_partition");

        // Spaces extraction: MUST produce 3 spaces (Balcony ~3.6 m², Room ~6.6 m², intact WC ~5.4 m² NOT split!)
        let spaces = crate::spaces::extract_and_infer_spaces(&mut elems, &opts);
        assert_eq!(spaces.len(), 3, "Expected 3 spaces (Balcony + Room + intact unsplit WC), got {:?}", spaces.iter().map(|s| (&s.space_id, s.area_m2)).collect::<Vec<_>>());
        let wc_sp = spaces.iter().find(|s| s.bounds.min.x >= 2100.0).expect("WC space present");
        assert!(wc_sp.area_m2 >= 5.0, "WC must stay intact (~5.4 m²), not split by shower screen! got {}", wc_sp.area_m2);
        let _ = (&mut top, &mut exp);
    }

    #[test]
    fn v04_washer_block_and_short_wall_pier_are_not_misclassified_as_columns() {
        let mk_rect_poly = |h: &str, ly: &str, x0: f64, y0: f64, x1: f64, y1: f64, path: Vec<&str>| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Polyline,
            layer: ly.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::new(x0, y0, 0.0),
                max: Point3D::new(x1, y1, 0.0),
            }),
            geometry: EntityGeometry::Polyline {
                vertices: vec![
                    project_schema::PolylineVertex { x: x0, y: y0, bulge: 0.0, start_width: None, end_width: None },
                    project_schema::PolylineVertex { x: x1, y: y0, bulge: 0.0, start_width: None, end_width: None },
                    project_schema::PolylineVertex { x: x1, y: y1, bulge: 0.0, start_width: None, end_width: None },
                    project_schema::PolylineVertex { x: x0, y: y1, bulge: 0.0, start_width: None, end_width: None },
                ],
                closed: true,
                elevation: 0.0,
                normal: Point3D::new(0.0, 0.0, 1.0),
            },
            source_entity_handle: None,
            parent_block_handle: path.first().map(|s| s.to_string()),
            parent_block_name: None,
            block_instance_path: path.into_iter().map(String::from).collect(),
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };

        let col_ent = mk_rect_poly("C1", "S-COLS", 0.0, 0.0, 300.0, 300.0, vec![]);
        let pier_ent = mk_rect_poly("W1", "A-WALL", 300.0, 50.0, 600.0, 250.0, vec![]);
        let washer_blk = mk_blk("EQ1", "A-EQPM", "A-EQPM-WASHER", 2000.0, 2000.0, 2600.0, 2600.0);
        let washer_box = mk_rect_poly("EQ1_R", "0", 2000.0, 2000.0, 2600.0, 2600.0, vec!["EQ1"]);
        let washer_drum = CadEntity {
            handle: "EQ1_C".into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Circle,
            layer: "0".into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::new(2100.0, 2100.0, 0.0),
                max: Point3D::new(2500.0, 2500.0, 0.0),
            }),
            geometry: EntityGeometry::Circle {
                center: Point3D::new(2300.0, 2300.0, 0.0),
                radius: 200.0,
                normal: Point3D::new(0.0, 0.0, 1.0),
            },
            source_entity_handle: None,
            parent_block_handle: Some("EQ1".into()),
            parent_block_name: Some("A-EQPM-WASHER".into()),
            block_instance_path: vec!["EQ1".into()],
            block_name_path: vec![],
            block_depth: Some(1),
            metadata: BTreeMap::new(),
        };

        let top = vec![col_ent.clone(), pier_ent.clone(), washer_blk];
        let exp = vec![col_ent, pier_ent, washer_box, washer_drum];
        let elems = extract_elements(&top, &exp, &RecognitionOptions::default());

        assert_eq!(elems.columns.len(), 1, "Only true S-COLS column should be classified as column, got: {:?}", elems.columns);
        assert_eq!(elems.columns[0].provenance.handle, "C1");
        assert!(elems.walls.iter().any(|w| w.provenance.handle == "W1"), "Short 300x200 A-WALL pier must remain a wall");
        assert!(elems.fixtures.iter().any(|f| f.provenance.handle == "EQ1"), "600x600 A-EQPM-WASHER must be classified as a fixture");
    }
}
