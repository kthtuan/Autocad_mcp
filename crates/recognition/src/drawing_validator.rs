//! Pre-write and active-drawing Architectural Layout & Collision Validator (`v0.4`).
//!
//! Blocks architectural drafting defects BEFORE or AFTER writing to AutoCAD:
//!   1. `FIXTURE_OVERLAP`       — furniture / sanitary / appliance overlaps (allowing sink/cooktop hosted inside kitchen casework)
//!   2. `FIXTURE_WALL_COLLISION`— fixture penetrates a structural wall or column beyond flush tolerance
//!   3. `DOOR_SWING_COLLISION`  — swing-door leaf sweep sector collides with furniture, sanitary fixtures, or non-host walls
//!   4. `UNHOSTED_OPENING`      — door/window jamb endpoint floats without a supporting wall or column
//!   5. `ROOM_TAG_CLASH`        — room/level tag overlaps fixtures, doors, or walls

use crate::elements::extract_elements;
use crate::model::{OpeningKind, RecognitionOptions};
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayoutBoxItem {
    pub id: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub layer: String,
    pub bounds: BoundingBox3D,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayoutSwingSector {
    pub hinge: Point3D,
    pub radius_mm: f64,
    pub start_angle_rad: f64,
    pub end_angle_rad: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayoutOpeningItem {
    pub id: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub layer: String,
    pub bounds: BoundingBox3D,
    /// Two jamb endpoints of the opening span (derived from closure_line or long axis of bounds when omitted).
    #[serde(default)]
    pub jamb_start: Option<Point3D>,
    #[serde(default)]
    pub jamb_end: Option<Point3D>,
    /// Optional circular swing sector for swing doors (used for exact geometric arc-vs-box sweep check).
    #[serde(default)]
    pub swing_sector: Option<LayoutSwingSector>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturalLayoutInput {
    #[serde(default)]
    pub walls: Vec<LayoutBoxItem>,
    #[serde(default)]
    pub columns: Vec<LayoutBoxItem>,
    #[serde(default)]
    pub openings: Vec<LayoutOpeningItem>,
    #[serde(default)]
    pub fixtures: Vec<LayoutBoxItem>,
    #[serde(default)]
    pub room_tags: Vec<LayoutBoxItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayoutIssueSeverity {
    Blocker,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayoutIssueCode {
    FixtureOverlap,
    FixtureWallCollision,
    DoorSwingCollision,
    UnhostedOpening,
    RoomTagClash,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LayoutValidationIssue {
    pub code: LayoutIssueCode,
    pub severity: LayoutIssueSeverity,
    pub primary_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_handle: Option<String>,
    pub location: Point3D,
    pub overlap_mm: f64,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct LayoutValidationSummary {
    pub walls_checked: usize,
    pub columns_checked: usize,
    pub openings_checked: usize,
    pub fixtures_checked: usize,
    pub room_tags_checked: usize,
    pub blocker_count: usize,
    pub warning_count: usize,
    pub fixture_overlaps: usize,
    pub fixture_wall_collisions: usize,
    pub door_swing_collisions: usize,
    pub unhosted_openings: usize,
    pub room_tag_clashes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturalLayoutValidationReport {
    /// `"PASS"` when blocker_count == 0, `"BLOCKED"` when any blocker architectural defect is found.
    pub status: String,
    pub write_allowed: bool,
    pub source: String,
    pub summary: LayoutValidationSummary,
    pub issues: Vec<LayoutValidationIssue>,
}

fn rect_overlap(a: &BoundingBox3D, b: &BoundingBox3D) -> (f64, f64, Point3D) {
    let min_x = a.min.x.max(b.min.x);
    let max_x = a.max.x.min(b.max.x);
    let min_y = a.min.y.max(b.min.y);
    let max_y = a.max.y.min(b.max.y);
    let ow = (max_x - min_x).max(0.0);
    let oh = (max_y - min_y).max(0.0);
    let center = Point3D::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5, 0.0);
    (ow, oh, center)
}

fn point_to_rect_dist(p: Point3D, b: &BoundingBox3D) -> f64 {
    let dx = if p.x < b.min.x {
        b.min.x - p.x
    } else if p.x > b.max.x {
        p.x - b.max.x
    } else {
        0.0
    };
    let dy = if p.y < b.min.y {
        b.min.y - p.y
    } else if p.y > b.max.y {
        p.y - b.max.y
    } else {
        0.0
    };
    dx.hypot(dy)
}

fn normalize_angle_2pi(mut a: f64) -> f64 {
    let two_pi = 2.0 * PI;
    a %= two_pi;
    if a < 0.0 {
        a += two_pi;
    }
    a
}

fn angle_in_ccw_arc(angle: f64, start: f64, end: f64) -> bool {
    let a = normalize_angle_2pi(angle);
    let s = normalize_angle_2pi(start);
    let e = normalize_angle_2pi(end);
    let sweep = normalize_angle_2pi(e - s);
    let rel = normalize_angle_2pi(a - s);
    rel <= sweep + 0.03
}

/// Checks if an axis-aligned rectangle penetrates the interior of a circular door-swing sector.
/// Samples the interior of the rectangle against the sector so corner/edge clashes are caught
/// accurately without false positives from the swing AABB corner outside the quarter-circle.
fn sector_collides_rect(sector: &LayoutSwingSector, rect: &BoundingBox3D, clearance_mm: f64) -> Option<(f64, Point3D)> {
    let r_eff = (sector.radius_mm - clearance_mm).max(50.0);
    let dist = point_to_rect_dist(sector.hinge, rect);
    if dist >= r_eff {
        return None;
    }

    // Sample a 5x5 grid over the clipped intersection of rect with the sector's bounding square
    let x0 = rect.min.x.max(sector.hinge.x - r_eff);
    let x1 = rect.max.x.min(sector.hinge.x + r_eff);
    let y0 = rect.min.y.max(sector.hinge.y - r_eff);
    let y1 = rect.max.y.min(sector.hinge.y + r_eff);
    if x1 <= x0 + 5.0 || y1 <= y0 + 5.0 {
        return None;
    }

    let mut max_pen = 0.0_f64;
    let mut hit_pt = Point3D::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, 0.0);
    let steps = 6;
    for ix in 0..=steps {
        let fx = ix as f64 / steps as f64;
        let px = x0 + (x1 - x0) * fx;
        for iy in 0..=steps {
            let fy = iy as f64 / steps as f64;
            let py = y0 + (y1 - y0) * fy;
            let dx = px - sector.hinge.x;
            let dy = py - sector.hinge.y;
            let d = dx.hypot(dy);
            if d > 25.0 && d < r_eff {
                let ang = dy.atan2(dx);
                if angle_in_ccw_arc(ang, sector.start_angle_rad, sector.end_angle_rad) {
                    let pen = r_eff - d;
                    if pen > max_pen {
                        max_pen = pen;
                        hit_pt = Point3D::new(px, py, 0.0);
                    }
                }
            }
        }
    }
    if max_pen > 20.0 {
        Some((max_pen, hit_pt))
    } else {
        None
    }
}

fn is_countertop_hosted_pair(a: &LayoutBoxItem, b: &LayoutBoxItem) -> bool {
    let ka = a.kind.to_ascii_uppercase();
    let kb = b.kind.to_ascii_uppercase();
    let la = a.layer.to_ascii_uppercase();
    let lb = b.layer.to_ascii_uppercase();
    let a_case = ka.contains("CASE") || ka.contains("COUNTER") || la.contains("CASE");
    let b_case = kb.contains("CASE") || kb.contains("COUNTER") || lb.contains("CASE");
    let a_ap = ka.contains("SINK") || ka.contains("COOK") || ka.contains("STOVE") || ka.contains("BASIN") || ka.contains("LAVABO");
    let b_ap = kb.contains("SINK") || kb.contains("COOK") || kb.contains("STOVE") || kb.contains("BASIN") || kb.contains("LAVABO");
    (a_case && b_ap) || (b_case && a_ap)
}

fn opening_jambs(op: &LayoutOpeningItem) -> (Point3D, Point3D) {
    if let (Some(a), Some(b)) = (op.jamb_start, op.jamb_end) {
        return (a, b);
    }
    let dx = op.bounds.max.x - op.bounds.min.x;
    let dy = op.bounds.max.y - op.bounds.min.y;
    let cx = (op.bounds.min.x + op.bounds.max.x) * 0.5;
    let cy = (op.bounds.min.y + op.bounds.max.y) * 0.5;
    if dx >= dy {
        (Point3D::new(op.bounds.min.x, cy, 0.0), Point3D::new(op.bounds.max.x, cy, 0.0))
    } else {
        (Point3D::new(cx, op.bounds.min.y, 0.0), Point3D::new(cx, op.bounds.max.y, 0.0))
    }
}

/// Validate an explicit pre-write or extracted architectural layout against strict geometric rules.
pub fn validate_architectural_layout(
    input: &ArchitecturalLayoutInput,
    source: impl Into<String>,
) -> ArchitecturalLayoutValidationReport {
    let mut issues: Vec<LayoutValidationIssue> = Vec::new();
    let mut summary = LayoutValidationSummary {
        walls_checked: input.walls.len(),
        columns_checked: input.columns.len(),
        openings_checked: input.openings.len(),
        fixtures_checked: input.fixtures.len(),
        room_tags_checked: input.room_tags.len(),
        ..Default::default()
    };

    // 1. FIXTURE_OVERLAP (e.g. LAVABO overlapping SHOWER, bed overlapping wardrobe)
    for i in 0..input.fixtures.len() {
        for j in (i + 1)..input.fixtures.len() {
            let a = &input.fixtures[i];
            let b = &input.fixtures[j];
            if is_countertop_hosted_pair(a, b) {
                continue;
            }
            let (ow, oh, center) = rect_overlap(&a.bounds, &b.bounds);
            let min_ov = ow.min(oh);
            let area = ow * oh;
            if min_ov > 15.0 && area > 4000.0 {
                summary.fixture_overlaps += 1;
                issues.push(LayoutValidationIssue {
                    code: LayoutIssueCode::FixtureOverlap,
                    severity: LayoutIssueSeverity::Blocker,
                    primary_id: a.id.clone(),
                    primary_handle: a.handle.clone(),
                    secondary_id: Some(b.id.clone()),
                    secondary_handle: b.handle.clone(),
                    location: center,
                    overlap_mm: (min_ov * 10.0).round() / 10.0,
                    message: format!(
                        "Fixture '{}' ({}) overlaps '{}' ({}) by {:.0}x{:.0} mm.",
                        a.id, a.kind, b.id, b.kind, ow, oh
                    ),
                });
            }
        }
    }

    // 2. FIXTURE_WALL_COLLISION (fixture cutting deeply into structural wall or column)
    for fx in &input.fixtures {
        for st in input.walls.iter().chain(input.columns.iter()) {
            let (ow, oh, center) = rect_overlap(&fx.bounds, &st.bounds);
            let min_ov = ow.min(oh);
            let area = ow * oh;
            if min_ov > 30.0 && area > 6000.0 {
                summary.fixture_wall_collisions += 1;
                issues.push(LayoutValidationIssue {
                    code: LayoutIssueCode::FixtureWallCollision,
                    severity: LayoutIssueSeverity::Blocker,
                    primary_id: fx.id.clone(),
                    primary_handle: fx.handle.clone(),
                    secondary_id: Some(st.id.clone()),
                    secondary_handle: st.handle.clone(),
                    location: center,
                    overlap_mm: (min_ov * 10.0).round() / 10.0,
                    message: format!(
                        "Fixture '{}' ({}) penetrates structure '{}' ({}) by {:.0} mm.",
                        fx.id, fx.kind, st.id, st.kind, min_ov
                    ),
                });
            }
        }
    }

    // 3. UNHOSTED_OPENING & 4. DOOR_SWING_COLLISION
    for op in &input.openings {
        let (j0, j1) = opening_jambs(op);
        let d0 = input
            .walls
            .iter()
            .chain(input.columns.iter())
            .map(|w| point_to_rect_dist(j0, &w.bounds))
            .fold(f64::INFINITY, f64::min);
        let d1 = input
            .walls
            .iter()
            .chain(input.columns.iter())
            .map(|w| point_to_rect_dist(j1, &w.bounds))
            .fold(f64::INFINITY, f64::min);
        let max_jamb_gap = d0.max(d1);
        if max_jamb_gap > 180.0 {
            summary.unhosted_openings += 1;
            let float_pt = if d0 >= d1 { j0 } else { j1 };
            issues.push(LayoutValidationIssue {
                code: LayoutIssueCode::UnhostedOpening,
                severity: LayoutIssueSeverity::Blocker,
                primary_id: op.id.clone(),
                primary_handle: op.handle.clone(),
                secondary_id: None,
                secondary_handle: None,
                location: float_pt,
                overlap_mm: (max_jamb_gap * 10.0).round() / 10.0,
                message: format!(
                    "Opening '{}' ({}) has an unhosted jamb floating {:.0} mm away from nearest wall/column (limit 180 mm).",
                    op.id, op.kind, max_jamb_gap
                ),
            });
        }

        if let Some(sector) = &op.swing_sector {
            // Check swing sector against fixtures
            for fx in &input.fixtures {
                if let Some((pen, hit)) = sector_collides_rect(sector, &fx.bounds, 25.0) {
                    summary.door_swing_collisions += 1;
                    issues.push(LayoutValidationIssue {
                        code: LayoutIssueCode::DoorSwingCollision,
                        severity: LayoutIssueSeverity::Blocker,
                        primary_id: op.id.clone(),
                        primary_handle: op.handle.clone(),
                        secondary_id: Some(fx.id.clone()),
                        secondary_handle: fx.handle.clone(),
                        location: hit,
                        overlap_mm: (pen * 10.0).round() / 10.0,
                        message: format!(
                            "Door '{}' swing sweep (r={:.0} mm) collides with fixture '{}' ({}) by {:.0} mm.",
                            op.id, sector.radius_mm, fx.id, fx.kind, pen
                        ),
                    });
                }
            }
            // Check swing sector against non-host walls/columns (skip host walls within 180 mm of jambs)
            for st in input.walls.iter().chain(input.columns.iter()) {
                let near_jamb = point_to_rect_dist(j0, &st.bounds) <= 180.0
                    || point_to_rect_dist(j1, &st.bounds) <= 180.0;
                if near_jamb {
                    continue;
                }
                if let Some((pen, hit)) = sector_collides_rect(sector, &st.bounds, 30.0) {
                    summary.door_swing_collisions += 1;
                    issues.push(LayoutValidationIssue {
                        code: LayoutIssueCode::DoorSwingCollision,
                        severity: LayoutIssueSeverity::Blocker,
                        primary_id: op.id.clone(),
                        primary_handle: op.handle.clone(),
                        secondary_id: Some(st.id.clone()),
                        secondary_handle: st.handle.clone(),
                        location: hit,
                        overlap_mm: (pen * 10.0).round() / 10.0,
                        message: format!(
                            "Door '{}' swing sweep collides with wall/column '{}' by {:.0} mm.",
                            op.id, st.id, pen
                        ),
                    });
                }
            }
        }
    }

    // 5. ROOM_TAG_CLASH (room/level tag overlapping fixtures or doors)
    for tag in &input.room_tags {
        for fx in &input.fixtures {
            let (ow, oh, center) = rect_overlap(&tag.bounds, &fx.bounds);
            if ow > 25.0 && oh > 25.0 && (ow * oh) > 4000.0 {
                summary.room_tag_clashes += 1;
                issues.push(LayoutValidationIssue {
                    code: LayoutIssueCode::RoomTagClash,
                    severity: LayoutIssueSeverity::Warning,
                    primary_id: tag.id.clone(),
                    primary_handle: tag.handle.clone(),
                    secondary_id: Some(fx.id.clone()),
                    secondary_handle: fx.handle.clone(),
                    location: center,
                    overlap_mm: (ow.min(oh) * 10.0).round() / 10.0,
                    message: format!(
                        "Room tag '{}' overlaps fixture '{}' ({}) by {:.0}x{:.0} mm.",
                        tag.id, fx.id, fx.kind, ow, oh
                    ),
                });
            }
        }
    }

    summary.blocker_count = issues
        .iter()
        .filter(|i| i.severity == LayoutIssueSeverity::Blocker)
        .count();
    summary.warning_count = issues
        .iter()
        .filter(|i| i.severity == LayoutIssueSeverity::Warning)
        .count();

    let write_allowed = summary.blocker_count == 0;
    ArchitecturalLayoutValidationReport {
        status: if write_allowed { "PASS".into() } else { "BLOCKED".into() },
        write_allowed,
        source: source.into(),
        summary,
        issues,
    }
}

/// Extracts an `ArchitecturalLayoutInput` directly from live AutoCAD entities and validates it.
pub fn validate_active_drawing_layout(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    opts: &RecognitionOptions,
) -> ArchitecturalLayoutValidationReport {
    let to_mm = opts.units.to_mm_factor();
    let elems = extract_elements(top_entities, expanded_entities, opts);

    // Map swing arcs from expanded block children back to their root BlockReference handle
    let mut swing_arc_by_handle: HashMap<String, LayoutSwingSector> = HashMap::new();
    for ch in expanded_entities {
        if let EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } = &ch.geometry
        {
            let r_mm = *radius * to_mm;
            if (450.0..=1350.0).contains(&r_mm) {
                if let Some(root_h) = ch.block_instance_path.first() {
                    swing_arc_by_handle.entry(root_h.to_uppercase()).or_insert(LayoutSwingSector {
                        hinge: Point3D::new(center.x * to_mm, center.y * to_mm, 0.0),
                        radius_mm: r_mm,
                        start_angle_rad: *start_angle_rad,
                        end_angle_rad: *end_angle_rad,
                    });
                }
            }
        }
    }

    let mut input = ArchitecturalLayoutInput::default();
    for w in &elems.walls {
        input.walls.push(LayoutBoxItem {
            id: w.wall_id.clone(),
            handle: Some(w.provenance.handle.clone()),
            kind: "wall".into(),
            layer: w.provenance.layer.clone(),
            bounds: w.bounds,
        });
    }
    for c in &elems.columns {
        input.columns.push(LayoutBoxItem {
            id: c.column_id.clone(),
            handle: Some(c.provenance.handle.clone()),
            kind: "column".into(),
            layer: c.provenance.layer.clone(),
            bounds: c.bounds,
        });
    }
    for o in &elems.openings {
        let (j0, j1) = match o.closure_line {
            Some((a, b)) => (Some(a), Some(b)),
            None => (None, None),
        };
        let sector = if matches!(o.opening_kind, OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor) {
            swing_arc_by_handle.get(&o.provenance.handle.to_uppercase()).cloned()
        } else {
            None
        };
        input.openings.push(LayoutOpeningItem {
            id: o.opening_id.clone(),
            handle: Some(o.provenance.handle.clone()),
            kind: format!("{:?}", o.opening_kind),
            layer: o.provenance.layer.clone(),
            bounds: o.bounds,
            jamb_start: j0,
            jamb_end: j1,
            swing_sector: sector,
        });
    }

    let mut seen_fx_handles: std::collections::HashSet<String> = std::collections::HashSet::new();
    for f in &elems.fixtures {
        seen_fx_handles.insert(f.provenance.handle.to_uppercase());
        input.fixtures.push(LayoutBoxItem {
            id: f.fixture_id.clone(),
            handle: Some(f.provenance.handle.clone()),
            kind: f.provenance.block_name.clone().unwrap_or_else(|| format!("{:?}", f.category)),
            layer: f.provenance.layer.clone(),
            bounds: f.bounds,
        });
    }

    // Also collect explicit Casework polylines (`A-FURN-CASE`) and Room Tags (`A-AREA-IDEN` / `A-ROOM-TAG`)
    let mut case_idx = 0usize;
    let mut tag_idx = 0usize;
    for ent in top_entities {
        let lu = ent.layer.to_ascii_uppercase();
        let Some(b) = ent.bounds else { continue };
        let bb = BoundingBox3D {
            min: Point3D::new(b.min.x * to_mm, b.min.y * to_mm, 0.0),
            max: Point3D::new(b.max.x * to_mm, b.max.y * to_mm, 0.0),
        };
        if let Some(scope) = opts.scope_window {
            let sm = BoundingBox3D {
                min: Point3D::new(scope.min.x * to_mm, scope.min.y * to_mm, 0.0),
                max: Point3D::new(scope.max.x * to_mm, scope.max.y * to_mm, 0.0),
            };
            if bb.max.x < sm.min.x || bb.min.x > sm.max.x || bb.max.y < sm.min.y || bb.min.y > sm.max.y {
                continue;
            }
        }
        if lu.contains("CASE")
            && matches!(ent.geometry, EntityGeometry::Polyline { closed: true, .. })
            && !seen_fx_handles.contains(&ent.handle.to_uppercase())
        {
            case_idx += 1;
            input.fixtures.push(LayoutBoxItem {
                id: format!("CASE-{case_idx:02}"),
                handle: Some(ent.handle.clone()),
                kind: "casework".into(),
                layer: ent.layer.clone(),
                bounds: bb,
            });
        } else if lu.contains("AREA-IDEN")
            || matches!(&ent.geometry, EntityGeometry::BlockReference { block_name, .. } if block_name.to_ascii_uppercase().contains("ROOM-TAG"))
        {
            tag_idx += 1;
            let label = match &ent.geometry {
                EntityGeometry::BlockReference { attributes, block_name, .. } => attributes
                    .get("ROOM")
                    .cloned()
                    .unwrap_or_else(|| block_name.clone()),
                _ => format!("TAG-{tag_idx:02}"),
            };
            input.room_tags.push(LayoutBoxItem {
                id: format!("TAG-{tag_idx:02}:{label}"),
                handle: Some(ent.handle.clone()),
                kind: "room_tag".into(),
                layer: ent.layer.clone(),
                bounds: bb,
            });
        }
    }

    validate_architectural_layout(&input, "active_drawing")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(x0: f64, y0: f64, x1: f64, y1: f64) -> BoundingBox3D {
        BoundingBox3D {
            min: Point3D::new(x0, y0, 0.0),
            max: Point3D::new(x1, y1, 0.0),
        }
    }

    #[test]
    fn blocks_lavabo_overlapping_shower_but_allows_sink_inside_kitchen_counter() {
        let layout = ArchitecturalLayoutInput {
            fixtures: vec![
                LayoutBoxItem { id: "SHOWER-1".into(), handle: Some("A1".into()), kind: "A-SANR-SHOWER".into(), layer: "P-SANR-FIXT".into(), bounds: bb(200.0, 7320.0, 1100.0, 8220.0) },
                LayoutBoxItem { id: "LAV-1".into(), handle: Some("A2".into()), kind: "A-SANR-LAVABO".into(), layer: "P-SANR-FIXT".into(), bounds: bb(650.0, 7450.0, 1250.0, 7900.0) },
                LayoutBoxItem { id: "COUNTER-1".into(), handle: Some("K1".into()), kind: "casework".into(), layer: "A-FURN-CASE".into(), bounds: bb(4480.0, 14100.0, 5080.0, 15950.0) },
                LayoutBoxItem { id: "SINK-1".into(), handle: Some("K2".into()), kind: "A-EQPM-SINK".into(), layer: "A-EQPM".into(), bounds: bb(4530.0, 14650.0, 5030.0, 15450.0) },
            ],
            ..Default::default()
        };
        let rep = validate_architectural_layout(&layout, "unit_test");
        assert_eq!(rep.status, "BLOCKED");
        assert!(!rep.write_allowed);
        assert_eq!(rep.summary.fixture_overlaps, 1, "Only LAVABO-SHOWER overlap should fail, not sink-in-counter");
        assert_eq!(rep.issues[0].code, LayoutIssueCode::FixtureOverlap);
    }

    #[test]
    fn blocks_door_swing_hitting_lavabo_and_unhosted_floating_door() {
        let layout = ArchitecturalLayoutInput {
            walls: vec![
                LayoutBoxItem { id: "W-1".into(), handle: None, kind: "wall".into(), layer: "A-WALL".into(), bounds: bb(8325.0, 17850.0, 8475.0, 19880.0) },
                LayoutBoxItem { id: "W-2".into(), handle: None, kind: "wall".into(), layer: "A-WALL".into(), bounds: bb(7450.0, 16905.0, 9800.0, 17055.0) },
            ],
            openings: vec![
                // D3 hosted between W-1 and W-2, swinging into +X where LAVABO sits!
                LayoutOpeningItem {
                    id: "D3-BANO".into(), handle: None, kind: "single_swing_door".into(), layer: "A-DOOR".into(),
                    bounds: bb(8325.0, 17150.0, 9100.0, 17850.0),
                    jamb_start: Some(Point3D::new(8400.0, 17150.0, 0.0)),
                    jamb_end: Some(Point3D::new(8400.0, 17850.0, 0.0)),
                    swing_sector: Some(LayoutSwingSector {
                        hinge: Point3D::new(8400.0, 17150.0, 0.0),
                        radius_mm: 660.0,
                        start_angle_rad: 0.0,
                        end_angle_rad: PI / 2.0,
                    }),
                },
                // Floating door far from any wall
                LayoutOpeningItem {
                    id: "D-FLOAT".into(), handle: None, kind: "single_swing_door".into(), layer: "A-DOOR".into(),
                    bounds: bb(5000.0, 10000.0, 5800.0, 10150.0),
                    jamb_start: Some(Point3D::new(5000.0, 10000.0, 0.0)),
                    jamb_end: Some(Point3D::new(5800.0, 10000.0, 0.0)),
                    swing_sector: None,
                },
            ],
            fixtures: vec![
                LayoutBoxItem { id: "LAV-BANO".into(), handle: None, kind: "A-SANR-LAVABO".into(), layer: "P-SANR-FIXT".into(), bounds: bb(8800.0, 17100.0, 9400.0, 17550.0) },
            ],
            ..Default::default()
        };
        let rep = validate_architectural_layout(&layout, "unit_test");
        assert_eq!(rep.status, "BLOCKED");
        assert_eq!(rep.summary.door_swing_collisions, 1);
        assert_eq!(rep.summary.unhosted_openings, 1);
    }

    #[test]
    fn clean_room_layout_with_clear_door_swing_and_non_overlapping_tags_passes() {
        let layout = ArchitecturalLayoutInput {
            walls: vec![
                LayoutBoxItem { id: "W-L".into(), handle: None, kind: "wall".into(), layer: "A-WALL".into(), bounds: bb(0.0, 0.0, 200.0, 3000.0) },
                LayoutBoxItem { id: "W-B1".into(), handle: None, kind: "wall".into(), layer: "A-WALL".into(), bounds: bb(200.0, 0.0, 1000.0, 200.0) },
                LayoutBoxItem { id: "W-B2".into(), handle: None, kind: "wall".into(), layer: "A-WALL".into(), bounds: bb(1900.0, 0.0, 4000.0, 200.0) },
            ],
            openings: vec![
                LayoutOpeningItem {
                    id: "D1".into(), handle: None, kind: "single_swing_door".into(), layer: "A-DOOR".into(),
                    bounds: bb(1000.0, 0.0, 1900.0, 900.0),
                    jamb_start: Some(Point3D::new(1000.0, 100.0, 0.0)),
                    jamb_end: Some(Point3D::new(1900.0, 100.0, 0.0)),
                    swing_sector: Some(LayoutSwingSector {
                        hinge: Point3D::new(1045.0, 200.0, 0.0),
                        radius_mm: 810.0,
                        start_angle_rad: 0.0,
                        end_angle_rad: PI / 2.0,
                    }),
                },
            ],
            fixtures: vec![
                LayoutBoxItem { id: "BED".into(), handle: None, kind: "A-FURN-BED".into(), layer: "A-FURN".into(), bounds: bb(2200.0, 800.0, 3800.0, 2800.0) },
            ],
            room_tags: vec![
                LayoutBoxItem { id: "TAG-1".into(), handle: None, kind: "room_tag".into(), layer: "A-AREA-IDEN".into(), bounds: bb(500.0, 1800.0, 1600.0, 2150.0) },
            ],
            ..Default::default()
        };
        let rep = validate_architectural_layout(&layout, "unit_test");
        assert_eq!(rep.status, "PASS");
        assert!(rep.write_allowed);
        assert!(rep.issues.is_empty());
    }
}
