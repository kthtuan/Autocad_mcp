//! Conservative 2D placement validator & nearest-safe-location planner for CAD tables,
//! TEXT, MTEXT, DIM, symbols/blocks, and annotations inside one explicitly approved rectangular zone.
//!
//! Incorporates the verified reference `table_placement` algorithm (`Rect`, `Stop`, `Scene`, `Proposal`)
//! plus sheet-axis rotation transforms and multi-object batch reservation with source-obstacle mapping.
//! No DWG writes or unit assumptions here; call again on actual post-layout bounds before committing.

use project_schema::{BoundingBox3D, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Rect {
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub top: f64,
}

impl Rect {
    pub fn new(left: f64, bottom: f64, right: f64, top: f64) -> Self {
        Self {
            left,
            bottom,
            right,
            top,
        }
    }

    pub fn from_bbox_2d(bb: &BoundingBox3D) -> Self {
        Self::new(bb.min.x, bb.min.y, bb.max.x, bb.max.y)
    }

    pub fn to_bbox_2d(self, z: f64) -> BoundingBox3D {
        BoundingBox3D {
            min: Point3D::new(self.left, self.bottom, z),
            max: Point3D::new(self.right, self.top, z),
        }
    }

    pub fn valid(self) -> bool {
        [
            self.left,
            self.bottom,
            self.right,
            self.top,
            self.width(),
            self.height(),
        ]
        .iter()
        .all(|v| v.is_finite())
            && self.width() >= 0.0
            && self.height() >= 0.0
    }

    pub fn width(self) -> f64 {
        self.right - self.left
    }

    pub fn height(self) -> f64 {
        self.top - self.bottom
    }

    pub fn grow(self, d: f64) -> Self {
        Self::new(self.left - d, self.bottom - d, self.right + d, self.top + d)
    }

    pub fn inside(self, area: Self) -> bool {
        const EPS: f64 = 1e-6;
        self.left >= area.left - EPS
            && self.right <= area.right + EPS
            && self.bottom >= area.bottom - EPS
            && self.top <= area.top + EPS
    }

    pub fn overlaps(self, r: Self) -> bool {
        const EPS: f64 = 1e-6;
        self.left < r.right - EPS
            && self.right > r.left + EPS
            && self.bottom < r.top - EPS
            && self.top > r.bottom + EPS
    }
}

/// Exact 2D Liang-Barsky segment-vs-AABB intersection check (returns `true` if the closed segment `[p1, p2]`
/// enters or crosses `rect` expanded by `pad`, with small numerical tolerance).
pub fn segment_intersects_rect(p1: Point3D, p2: Point3D, rect: Rect, pad: f64) -> bool {
    if !rect.valid() || !pad.is_finite() {
        return false;
    }
    let r = rect.grow(pad.max(0.0));
    let dx = p2.x - p1.x;
    let dy = p2.y - p1.y;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    let p_arr = [-dx, dx, -dy, dy];
    let q_arr = [
        p1.x - r.left,
        r.right - p1.x,
        p1.y - r.bottom,
        r.top - p1.y,
    ];
    for i in 0..4 {
        let p = p_arr[i];
        let q = q_arr[i];
        if p.abs() < 1e-12 {
            if q < -1e-6 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 + 1e-9 {
                    return false;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 - 1e-9 {
                    return false;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    t0 <= t1 + 1e-9
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    MissingZone,
    IncompleteScan,
    InvalidGeometry,
    NoSpace,
    SearchLimit,
    OutsideZone,
    Collision(usize),
}

pub struct Scene<'a> {
    /// Explicitly authorized placement area. Never infer one from drawing extents.
    pub zone: Option<Rect>,
    /// Obstacles including title areas, logos, neighboring sheets, annotation envelopes, and pending tables.
    /// Exclude ONLY the verified object being moved and the empty outer border of the owning frame.
    pub occupied: &'a [Rect],
    pub complete: bool,
    /// Positive paper margin converted to the scene's drawing units by the caller.
    pub clearance: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Proposal {
    pub bounds: Rect,
    pub dx: f64,
    pub dy: f64,
}

impl Scene<'_> {
    fn usable(&self, t: Rect) -> Result<Rect, Stop> {
        if !self.complete {
            return Err(Stop::IncompleteScan);
        }
        let z = self.zone.ok_or(Stop::MissingZone)?;
        let d = self.clearance;
        if !d.is_finite()
            || d <= 0.0
            || !t.valid()
            || t.width() <= 0.0
            || t.height() <= 0.0
            || !z.valid()
            || self
                .occupied
                .iter()
                .any(|r| !r.valid() || !r.grow(d).valid())
        {
            return Err(Stop::InvalidGeometry);
        }
        let a = z.grow(-d);
        if !a.valid() || t.width() > a.width() || t.height() > a.height() {
            return Err(Stop::NoSpace);
        }
        Ok(a)
    }

    fn check_at(&self, t: Rect, area: Rect) -> Result<(), Stop> {
        if !t.valid() || !t.inside(area) {
            return Err(Stop::OutsideZone);
        }
        if let Some(i) = self
            .occupied
            .iter()
            .position(|r| t.overlaps(r.grow(self.clearance)))
        {
            return Err(Stop::Collision(i));
        }
        Ok(())
    }

    /// Collect ALL colliding obstacle indices for preview diagnostics.
    pub fn find_all_collisions(&self, measured: Rect) -> Vec<usize> {
        if !measured.valid() || !self.clearance.is_finite() || self.clearance <= 0.0 {
            return vec![];
        }
        self.occupied
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| {
                if r.valid() && measured.overlaps(r.grow(self.clearance)) {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Exact requested location. Never silently substitute another point.
    pub fn validate(&self, measured: Rect) -> Result<(), Stop> {
        self.check_at(measured, self.usable(measured)?)
    }

    /// Nearest safe preview to the preferred bounds. Search x contact positions
    /// and combine overlapping forbidden y intervals. No fixed grid step.
    pub fn suggest(&self, preferred: Rect) -> Result<Proposal, Stop> {
        let a = self.usable(preferred)?;
        if self.check_at(preferred, a).is_ok() {
            return Ok(Proposal {
                bounds: preferred,
                dx: 0.0,
                dy: 0.0,
            });
        }
        let w = preferred.width();
        let h = preferred.height();
        let xmax = a.right - w;
        let ymax = a.top - h;
        if xmax < a.left || ymax < a.bottom {
            return Err(Stop::NoSpace);
        }
        let x0 = preferred.left.clamp(a.left, xmax);
        let y0 = preferred.bottom.clamp(a.bottom, ymax);
        let blocks: Vec<_> = self
            .occupied
            .iter()
            .map(|r| r.grow(self.clearance))
            .filter(|r| r.overlaps(a))
            .collect();
        let mut xs = vec![x0, a.left, xmax];
        for r in &blocks {
            xs.push((r.left - w).clamp(a.left, xmax));
            xs.push(r.right.clamp(a.left, xmax));
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        // A large drawing should be indexed per zone before invoking the planner.
        if xs.len().saturating_mul(blocks.len()) > 4_000_000 {
            return Err(Stop::SearchLimit);
        }
        let mut best: Option<(f64, Rect)> = None;
        let mut cuts = Vec::<(f64, f64)>::new();
        for x in xs {
            cuts.clear();
            for b in &blocks {
                if x < b.right && x + w > b.left {
                    cuts.push((b.bottom - h, b.top));
                }
            }
            cuts.sort_by(|l, r| l.0.total_cmp(&r.0));
            let mut consider = |lo: f64, hi: f64| {
                if lo > hi {
                    return;
                }
                let y = y0.clamp(lo, hi);
                let rect = Rect::new(x, y, x + w, y + h);
                let dist = (x - preferred.left).hypot(y - preferred.bottom);
                if rect.inside(a)
                    && dist.is_finite()
                    && best.as_ref().map_or(true, |(d, _)| dist < *d)
                {
                    best = Some((dist, rect));
                }
            };
            let mut low = a.bottom;
            for &(start, stop) in &cuts {
                consider(low, start.min(ymax));
                low = low.max(stop);
                if low > ymax {
                    break;
                }
            }
            consider(low, ymax);
        }
        let (_, bounds) = best.ok_or(Stop::NoSpace)?;
        self.check_at(bounds, a)?;
        Ok(Proposal {
            bounds,
            dx: bounds.left - preferred.left,
            dy: bounds.bottom - preferred.bottom,
        })
    }
}

/// Transform a 2D WCS point into a rotated sheet coordinate frame (rotation CCW by `sheet_rotation_deg`).
pub fn world_to_sheet_2d(x: f64, y: f64, sheet_rotation_deg: f64) -> (f64, f64) {
    if sheet_rotation_deg.abs() < 1e-9 {
        return (x, y);
    }
    let rad = -sheet_rotation_deg.to_radians();
    let (s, c) = rad.sin_cos();
    (x * c - y * s, x * s + y * c)
}

/// Transform a 2D translation vector from the rotated sheet frame back into WCS `(dx, dy)`.
pub fn sheet_vec_to_world_2d(dx_s: f64, dy_s: f64, sheet_rotation_deg: f64) -> (f64, f64) {
    if sheet_rotation_deg.abs() < 1e-9 {
        return (dx_s, dy_s);
    }
    let rad = sheet_rotation_deg.to_radians();
    let (s, c) = rad.sin_cos();
    (dx_s * c - dy_s * s, dx_s * s + dy_s * c)
}

/// Conservative AABB in the rotated sheet frame covering all 4 corners of a WCS `Rect`.
pub fn world_rect_to_sheet_rect(r: Rect, sheet_rotation_deg: f64) -> Rect {
    if sheet_rotation_deg.abs() < 1e-9 {
        return r;
    }
    let corners = [
        world_to_sheet_2d(r.left, r.bottom, sheet_rotation_deg),
        world_to_sheet_2d(r.right, r.bottom, sheet_rotation_deg),
        world_to_sheet_2d(r.right, r.top, sheet_rotation_deg),
        world_to_sheet_2d(r.left, r.top, sheet_rotation_deg),
    ];
    let left = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let right = corners.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let bottom = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let top = corners.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    Rect::new(left, bottom, right, top)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: f64, b: f64, x: f64, y: f64) -> Rect {
        Rect::new(l, b, x, y)
    }

    fn scene(obs: &[Rect]) -> Scene<'_> {
        Scene {
            zone: Some(r(0., 0., 100., 80.)),
            occupied: obs,
            complete: true,
            clearance: 2.,
        }
    }

    #[test]
    fn eb17_actual_bounds_with_test_obstacle() {
        let t = r(186000., 47173.96316507503, 200400., 51500.);
        let fake_title_zone = [r(186500., 47500., 189100., 51000.)];
        let s = Scene {
            zone: Some(r(184000., 40000., 203000., 52500.)),
            occupied: &fake_title_zone,
            complete: true,
            clearance: 300.,
        };
        assert_eq!(s.validate(t), Err(Stop::Collision(0)));
        let p = s.suggest(t).unwrap();
        assert!(p.bounds.top <= 47200.0);
        assert_eq!(s.validate(p.bounds), Ok(()));
    }

    #[test]
    fn safe_keeps_position() {
        let t = r(4., 4., 40., 60.);
        let p = scene(&[]).suggest(t).unwrap();
        assert_eq!((p.bounds, p.dx, p.dy), (t, 0., 0.));
    }

    #[test]
    fn empty_insertion_point_does_not_prove_clearance() {
        let b = [r(40., 12., 41., 13.)];
        let s = scene(&b);
        assert_eq!(s.validate(r(10., 10., 50., 30.)), Err(Stop::Collision(0)));
    }

    #[test]
    fn grid_line_and_exact_gap() {
        let b = [r(42., 0., 42., 80.)];
        let s = scene(&b);
        assert_eq!(s.validate(r(10., 10., 40., 30.)), Ok(()));
        assert_eq!(s.validate(r(10., 10., 40.1, 30.)), Err(Stop::Collision(0)));
    }

    #[test]
    fn no_room_no_insertion() {
        assert_eq!(
            scene(&[r(0., 0., 100., 80.)]).suggest(r(1., 1., 4., 4.)),
            Err(Stop::NoSpace)
        );
        assert_eq!(scene(&[]).suggest(r(1., 1., 99., 75.)), Err(Stop::NoSpace));
    }

    #[test]
    fn restricted_owner_or_missing_data() {
        let t = r(4., 4., 20., 20.);
        let mut s = scene(&[]);
        assert_eq!(s.validate(r(90., 3., 105., 22.)), Err(Stop::OutsideZone));
        s.complete = false;
        assert_eq!(s.suggest(t), Err(Stop::IncompleteScan));
        s.complete = true;
        s.zone = None;
        assert_eq!(s.suggest(t), Err(Stop::MissingZone));
    }

    #[test]
    fn invalid_world_coordinates_fail_closed() {
        let t = r(4., 4., 20., 20.);
        assert_eq!(
            scene(&[r(f64::NAN, 0., 2., 3.)]).suggest(t),
            Err(Stop::InvalidGeometry)
        );
        assert_eq!(
            scene(&[]).suggest(r(1., 5., 1., 20.)),
            Err(Stop::InvalidGeometry)
        );
        let mut s = scene(&[]);
        s.clearance = 0.;
        assert_eq!(s.suggest(t), Err(Stop::InvalidGeometry));
    }

    #[test]
    fn reserve_batch_then_recheck_after_wrap() {
        let t = r(10., 20., 40., 40.);
        let first = scene(&[]).suggest(t).unwrap();
        let b = [first.bounds];
        let s = scene(&b);
        let second = s.suggest(t).unwrap();
        assert_ne!(first.bounds, second.bounds);
        assert_eq!(s.validate(second.bounds), Ok(()));
        let with_note = [r(23., 12., 27., 15.)];
        assert_eq!(scene(&with_note).validate(t), Ok(()));
        assert_eq!(
            scene(&with_note).validate(r(10., 10., 40., 40.)),
            Err(Stop::Collision(0))
        );
    }

    #[test]
    fn matches_integer_exhaustive_reference() {
        let mut seed = 83211u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % 18
        };
        for _ in 0..300 {
            let mut obstacles = vec![];
            for _ in 0..6 {
                let (x, y, w, h) = (
                    next() as f64,
                    next() as f64,
                    (next() % 7) as f64,
                    (next() % 7) as f64,
                );
                obstacles.push(r(x, y, x + w, y + h));
            }
            let (x, y) = (next() as f64, next() as f64);
            let t = r(x, y, x + 4., y + 3.);
            let s = Scene {
                zone: Some(r(0., 0., 20., 20.)),
                clearance: 1.,
                complete: true,
                occupied: &obstacles,
            };
            let mut d = f64::INFINITY;
            for a in 1..=15 {
                for b in 1..=16 {
                    let (l, b) = (a as f64, b as f64);
                    if s.validate(r(l, b, l + 4., b + 3.)).is_ok() {
                        d = d.min((x - l).hypot(y - b));
                    }
                }
            }
            match s.suggest(t) {
                Ok(p) => assert!((p.dx.hypot(p.dy) - d).abs() < 1e-9),
                Err(Stop::NoSpace) => assert!(d.is_infinite()),
                e => panic!("{:?}", e),
            }
        }
    }

    #[test]
    fn rotated_sheet_transform_roundtrips_translation_accurately() {
        let ang = 30.0_f64;
        let (dx_s, dy_s) = (1200.0, -450.0);
        let (wx, wy) = sheet_vec_to_world_2d(dx_s, dy_s, ang);
        let (rx, ry) = world_to_sheet_2d(wx, wy, ang);
        assert!((rx - dx_s).abs() < 1e-9);
        assert!((ry - dy_s).abs() < 1e-9);
    }

    #[test]
    fn flush_clearance_roundtrip_tolerates_ieee754_ulp() {
        let obs = [r(
            50150.00000000001,
            20463.27366428209,
            61400.00000000001,
            22484.27366428209,
        )];
        let s = Scene {
            zone: Some(r(34200.0, 500.0, 61700.0, 23800.0)),
            occupied: &obs,
            complete: true,
            clearance: 300.0,
        };
        let t1_flush = r(
            42450.000000000015,
            20463.27366428209,
            49850.000000000015,
            22150.038048092913,
        );
        assert_eq!(s.validate(t1_flush), Ok(()));
        let t1_bad = r(42450.01, 20463.27, 49850.01, 22150.04);
        assert_eq!(s.validate(t1_bad), Err(Stop::Collision(0)));
    }
}
