use crate::elements::{point_to_box_dist_2d, ExtractedElements};
use crate::model::{
    FixtureCategory, MeasurementKind, OpeningKind, ProvenanceRef, RecognitionOptions,
    RecognizedFixture, RecognizedSpace, SpaceBoundaryKind, SpaceCategory, SpaceTopologyAudit,
};
use crate::rough_doors_levels::point_in_polygon_2d;
use project_schema::{BoundingBox3D, Point3D};
use std::collections::{BTreeSet, VecDeque};

/// Extract enclosed and open-plan architectural spaces from walls, openings, and structural columns,
/// then link openings/fixtures and infer room functions (Pass A with labels vs Pass B blind).
pub fn extract_and_infer_spaces(
    elems: &mut ExtractedElements,
    opts: &RecognitionOptions,
) -> Vec<RecognizedSpace> {
    // 1. Determine tight building envelope (in mm) from walls, columns, and openings
    let mut env_pts = Vec::new();
    for (a, b) in &elems.wall_segments {
        env_pts.push(*a);
        env_pts.push(*b);
    }
    for c in &elems.columns {
        env_pts.push(c.bounds.min);
        env_pts.push(c.bounds.max);
    }
    for o in &elems.openings {
        env_pts.push(o.bounds.min);
        env_pts.push(o.bounds.max);
    }
    let Some(env) = BoundingBox3D::from_points(&env_pts) else {
        return vec![];
    };

    let env_w = env.max.x - env.min.x;
    let env_h = env.max.y - env.min.y;
    if env_w < 1000.0 || env_h < 1000.0 {
        return vec![];
    }

    // Adaptive high-precision grid resolution (25 mm typical — halves small-room quantization error!)
    let cell_mm = ((env_w.max(env_h) / 900.0).max(25.0)).ceil();
    let pad = 3usize; // 3-cell exterior margin around building envelope
    let nx = ((env_w / cell_mm).ceil() as usize) + pad * 2 + 1;
    let ny = ((env_h / cell_mm).ceil() as usize) + pad * 2 + 1;
    if nx * ny > 1_200_000 {
        return vec![];
    }

    let x0 = env.min.x - (pad as f64) * cell_mm;
    let y0 = env.min.y - (pad as f64) * cell_mm;

    let to_gx = |x: f64| -> isize { ((x - x0) / cell_mm).floor() as isize };
    let to_gy = |y: f64| -> isize { ((y - y0) / cell_mm).floor() as isize };

    // 0 = empty, 1 = wall/door barrier, 2 = exterior
    let mut grid = vec![0u8; nx * ny];
    let set_barrier = |grid: &mut [u8], gx: isize, gy: isize| {
        if gx >= 0 && gy >= 0 && (gx as usize) < nx && (gy as usize) < ny {
            grid[(gy as usize) * nx + (gx as usize)] = 1;
        }
    };

    let rasterize_segment = |grid: &mut [u8], a: Point3D, b: Point3D, radius_cells: isize| {
        let dx_mm = b.x - a.x;
        let dy_mm = b.y - a.y;
        let len = dx_mm.hypot(dy_mm);
        // Extend endpoints slightly (+35 mm) to seal tiny CAD corner snap gaps without fattening wall thickness
        let (ax, ay, bx, by) = if len > 1e-3 && radius_cells == 0 {
            let ext = 35.0;
            (
                a.x - (dx_mm / len) * ext,
                a.y - (dy_mm / len) * ext,
                b.x + (dx_mm / len) * ext,
                b.y + (dy_mm / len) * ext,
            )
        } else {
            (a.x, a.y, b.x, b.y)
        };
        let ext_len = (bx - ax).hypot(by - ay);
        let steps = ((ext_len / (cell_mm * 0.35)).ceil() as usize).max(1);
        let mut prev_g: Option<(isize, isize)> = None;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let px = ax + (bx - ax) * t;
            let py = ay + (by - ay) * t;
            let gx = to_gx(px);
            let gy = to_gy(py);
            // 4-connected diagonal leak guard: if both gx and gy stepped simultaneously, seal the orthogonal elbow!
            if radius_cells == 0 {
                if let Some((pgx, pgy)) = prev_g {
                    if gx != pgx && gy != pgy {
                        set_barrier(grid, gx, pgy);
                    }
                }
                set_barrier(grid, gx, gy);
            } else {
                for dy in -radius_cells..=radius_cells {
                    for dx in -radius_cells..=radius_cells {
                        set_barrier(grid, gx + dx, gy + dy);
                    }
                }
            }
            prev_g = Some((gx, gy));
        }
    };

    // Alpha.12/13 P1.1: Locally heal disconnected rough-draft wall endpoints (gap <= 120 mm, strictly < 600 mm doorway!)
    // on a local working copy BEFORE flood-fill rasterization, EXCLUDING any gap that crosses a detected opening or
    // intentional doorway break, and leaving `elems.wall_segments` untouched for exact micro-gap reporting (L01)!
    let (healed_wall_segs, healed_cnt) =
        heal_disconnected_wall_endpoints_excluding_openings(&elems.wall_segments, &elems.openings, 120.0);
    elems.healed_wall_gaps_count = healed_cnt;

    // Rasterize all wall/glazing segments as 4-connected 1-cell (25 mm) razor-sharp leak-proof barriers
    // so true polygon shoelace area stays within ~1% of exact clear area with ZERO ad-hoc erosion hacks!
    for (a, b) in &healed_wall_segs {
        rasterize_segment(&mut grid, *a, *b, 0);
    }

    // Rasterize columns as solid barriers
    for c in &elems.columns {
        let gx1 = to_gx(c.bounds.min.x);
        let gx2 = to_gx(c.bounds.max.x);
        let gy1 = to_gy(c.bounds.min.y);
        let gy2 = to_gy(c.bounds.max.y);
        for gy in gy1..=gy2 {
            for gx in gx1..=gx2 {
                set_barrier(&mut grid, gx, gy);
            }
        }
    }

    // Rasterize door/window closure bars along each opening's true oriented closure_line or wall-snapped axis.
    // Stage 1 Fix 1A: Use razor-sharp 1-cell barriers (`radius_cells = 0` with 4-connected elbow guard) when
    // `cell_mm > 40 mm` so large multi-plan envelopes NEVER carve 315 mm wide trenches into rooms!
    // P1: NEVER rasterize interior sanitary shower glass partitions as room-splitting barriers (prevents slicing WCs in half!).
    let open_rad: isize = if cell_mm <= 40.0 { 1 } else { 0 };
    let open_ext_mm: f64 = if cell_mm <= 40.0 {
        (cell_mm * 5.5).max(140.0)
    } else {
        (cell_mm * 2.2).max(150.0)
    };
    for o in &elems.openings {
        if o.opening_role == "sanitary_shower_partition" {
            continue;
        }
        if let Some((cp1, cp2)) = o.closure_line {
            let dx = cp2.x - cp1.x;
            let dy = cp2.y - cp1.y;
            let l = dx.hypot(dy).max(1.0);
            let ep1 = Point3D::xy(cp1.x - (dx / l) * open_ext_mm, cp1.y - (dy / l) * open_ext_mm);
            let ep2 = Point3D::xy(cp2.x + (dx / l) * open_ext_mm, cp2.y + (dy / l) * open_ext_mm);
            rasterize_segment(&mut grid, ep1, ep2, open_rad);
            continue;
        }
        let bw = o.bounds.max.x - o.bounds.min.x;
        let bh = o.bounds.max.y - o.bounds.min.y;
        let cx = 0.5 * (o.bounds.min.x + o.bounds.max.x);
        let cy = 0.5 * (o.bounds.min.y + o.bounds.max.y);
        if o.opening_kind == OpeningKind::SingleSwingDoor
            || o.opening_kind == OpeningKind::DoubleSwingDoor
        {
            let candidates = [
                (
                    Point3D::xy(o.bounds.min.x, o.bounds.min.y),
                    Point3D::xy(o.bounds.min.x, o.bounds.max.y),
                ),
                (
                    Point3D::xy(o.bounds.max.x, o.bounds.min.y),
                    Point3D::xy(o.bounds.max.x, o.bounds.max.y),
                ),
                (
                    Point3D::xy(o.bounds.min.x, o.bounds.min.y),
                    Point3D::xy(o.bounds.max.x, o.bounds.min.y),
                ),
                (
                    Point3D::xy(o.bounds.min.x, o.bounds.max.y),
                    Point3D::xy(o.bounds.max.x, o.bounds.max.y),
                ),
            ];
            let mut best = candidates[0];
            let mut best_score = i32::MIN;
            let search_r = (170.0 / cell_mm).ceil() as isize;
            let wall_hug_r = (110.0 / cell_mm).ceil() as isize;
            for cand in candidates {
                let mut hits = 0i32;
                for ep in [cand.0, cand.1] {
                    let gx = to_gx(ep.x);
                    let gy = to_gy(ep.y);
                    'outer: for dy in -search_r..=search_r {
                        for dx in -search_r..=search_r {
                            let xx = gx + dx;
                            let yy = gy + dy;
                            if xx >= 0
                                && yy >= 0
                                && (xx as usize) < nx
                                && (yy as usize) < ny
                                && grid[(yy as usize) * nx + (xx as usize)] == 1
                            {
                                hits += 1;
                                break 'outer;
                            }
                        }
                    }
                }
                // CRITICAL FIX for Room-WC separation:
                // A genuine doorway threshold connects TWO wall jambs (`hits == 2`) across EMPTY OPEN AIR!
                // Sample strictly in the middle (`t = 0.25..0.75`) so jamb walls at `t=0,1` don't penalize a real doorway,
                // while an edge hugging a side wall (e.g. WC02/WC03 vertical wall 100 mm away) has `wall_mid == 5`!
                let mut empty_mid = 0i32;
                let mut wall_mid = 0i32;
                for k in 0..5 {
                    let t = 0.25 + (k as f64) * 0.125;
                    let mx = cand.0.x + (cand.1.x - cand.0.x) * t;
                    let my = cand.0.y + (cand.1.y - cand.0.y) * t;
                    let gx = to_gx(mx);
                    let gy = to_gy(my);
                    let mut near_wall = false;
                    'mid: for dy in -wall_hug_r..=wall_hug_r {
                        for dx in -wall_hug_r..=wall_hug_r {
                            let xx = gx + dx;
                            let yy = gy + dy;
                            if xx >= 0
                                && yy >= 0
                                && (xx as usize) < nx
                                && (yy as usize) < ny
                                && grid[(yy as usize) * nx + (xx as usize)] == 1
                            {
                                near_wall = true;
                                break 'mid;
                            }
                        }
                    }
                    if near_wall {
                        wall_mid += 1;
                    } else {
                        empty_mid += 1;
                    }
                }
                let score = hits * 100 + empty_mid * 12 - wall_mid * 24;
                if score > best_score {
                    best_score = score;
                    best = cand;
                }
            }
            // Extend swing-door jamb bar to seal wall-jamb snap gaps
            let dx = best.1.x - best.0.x;
            let dy = best.1.y - best.0.y;
            let l = dx.hypot(dy).max(1.0);
            rasterize_segment(
                &mut grid,
                Point3D::xy(best.0.x - (dx / l) * open_ext_mm, best.0.y - (dy / l) * open_ext_mm),
                Point3D::xy(best.1.x + (dx / l) * open_ext_mm, best.1.y + (dy / l) * open_ext_mm),
                open_rad,
            );
        } else if bh >= bw {
            let wall_snap_x = snap_x_to_nearest_wall_or_col(cx, o.bounds.min.x, o.bounds.max.x, elems);
            let candidates = [wall_snap_x, cx, o.bounds.min.x, o.bounds.max.x];
            let mut best_x = wall_snap_x;
            let mut best_score = i32::MIN;
            let search_r = (200.0 / cell_mm).ceil() as isize;
            for cand_x in candidates {
                let mut hits = 0i32;
                for ey in [o.bounds.min.y, o.bounds.max.y] {
                    let gx = to_gx(cand_x);
                    let gy = to_gy(ey);
                    'vout: for dy in -search_r..=search_r {
                        for dx in -search_r..=search_r {
                            let xx = gx + dx;
                            let yy = gy + dy;
                            if xx >= 0
                                && yy >= 0
                                && (xx as usize) < nx
                                && (yy as usize) < ny
                                && grid[(yy as usize) * nx + (xx as usize)] == 1
                            {
                                hits += 1;
                                break 'vout;
                            }
                        }
                    }
                }
                let score = hits * 1000 - (cand_x - wall_snap_x).abs() as i32;
                if score > best_score {
                    best_score = score;
                    best_x = cand_x;
                }
            }
            rasterize_segment(
                &mut grid,
                Point3D::xy(best_x, o.bounds.min.y - open_ext_mm),
                Point3D::xy(best_x, o.bounds.max.y + open_ext_mm),
                open_rad,
            );
        } else {
            let wall_snap_y = snap_y_to_nearest_wall_or_col(cy, o.bounds.min.y, o.bounds.max.y, elems);
            let candidates = [wall_snap_y, cy, o.bounds.min.y, o.bounds.max.y];
            let mut best_y = wall_snap_y;
            let mut best_score = i32::MIN;
            let search_r = (220.0 / cell_mm).ceil() as isize;
            for cand_y in candidates {
                let mut hits = 0i32;
                for ex in [o.bounds.min.x, o.bounds.max.x] {
                    let gx = to_gx(ex);
                    let gy = to_gy(cand_y);
                    'hout: for dy in -search_r..=search_r {
                        for dx in -search_r..=search_r {
                            let xx = gx + dx;
                            let yy = gy + dy;
                            if xx >= 0
                                && yy >= 0
                                && (xx as usize) < nx
                                && (yy as usize) < ny
                                && grid[(yy as usize) * nx + (xx as usize)] == 1
                            {
                                hits += 1;
                                break 'hout;
                            }
                        }
                    }
                }
                let score = hits * 1000 - (cand_y - wall_snap_y).abs() as i32;
                if score > best_score {
                    best_score = score;
                    best_y = cand_y;
                }
            }
            rasterize_segment(
                &mut grid,
                Point3D::xy(o.bounds.min.x - open_ext_mm, best_y),
                Point3D::xy(o.bounds.max.x + open_ext_mm, best_y),
                open_rad,
            );
        }
    }

    // Flood-fill exterior starting from (0, 0)
    let mut queue = VecDeque::new();
    grid[0] = 2;
    queue.push_back((0usize, 0usize));
    while let Some((cx, cy)) = queue.pop_front() {
        for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
            let nx_i = cx as isize + dx;
            let ny_i = cy as isize + dy;
            if nx_i >= 0 && ny_i >= 0 && (nx_i as usize) < nx && (ny_i as usize) < ny {
                let idx = (ny_i as usize) * nx + (nx_i as usize);
                if grid[idx] == 0 {
                    grid[idx] = 2;
                    queue.push_back((nx_i as usize, ny_i as usize));
                }
            }
        }
    }

    // Connected components of interior cells (grid == 0)
    let mut comp_id = vec![0u32; nx * ny];
    let mut next_comp = 1u32;
    struct RawComp {
        cells: Vec<(usize, usize)>,
        min_gx: usize,
        max_gx: usize,
        min_gy: usize,
        max_gy: usize,
        subdivided: bool,
        semi_open: bool,
    }
    let mut raw_comps: Vec<RawComp> = Vec::new();

    for gy in 0..ny {
        for gx in 0..nx {
            let idx = gy * nx + gx;
            if grid[idx] == 0 && comp_id[idx] == 0 {
                let cid = next_comp;
                next_comp += 1;
                let mut cells = Vec::new();
                let mut q = VecDeque::new();
                comp_id[idx] = cid;
                q.push_back((gx, gy));
                let (mut min_x, mut max_x, mut min_y, mut max_y) = (gx, gx, gy, gy);
                while let Some((x, y)) = q.pop_front() {
                    cells.push((x, y));
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                        let xx = x as isize + dx;
                        let yy = y as isize + dy;
                        if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                            let nidx = (yy as usize) * nx + (xx as usize);
                            if grid[nidx] == 0 && comp_id[nidx] == 0 {
                                comp_id[nidx] = cid;
                                q.push_back((xx as usize, yy as usize));
                            }
                        }
                    }
                }
                let area_m2 = (cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
                let span_x_mm = ((max_x - min_x + 1) as f64) * cell_mm;
                let span_y_mm = ((max_y - min_y + 1) as f64) * cell_mm;
                // Reject narrow hollow double-wall cavities (<= 380 mm wide); keep wardrobes (>= 420 mm) for fixture extraction
                if area_m2 >= 0.65 && span_x_mm.min(span_y_mm) >= 380.0 {
                    raw_comps.push(RawComp {
                        cells,
                        min_gx: min_x,
                        max_gx: max_x,
                        min_gy: min_y,
                        max_gy: max_y,
                        subdivided: false,
                        semi_open: false,
                    });
                }
            }
        }
    }

    // Semi-open 3-sided exterior bay detection (e.g. Garage open on street edge, sheltered terrace open on 1 side):
    // Close ONLY straight vertical chords at the outer left/right building envelope where two walls extend out
    // into exterior space, flood-fill again, and extract newly-enclosed sheltered bays >= 4.0 m² as `SemiOpenBoundary`!
    {
        let mut grid_so = grid.clone();
        // Reset previous exterior (2) back to 0 so we can re-flood with outer envelope chords closed
        for v in &mut grid_so {
            if *v == 2 {
                *v = 0;
            }
        }
        // Mark already-found enclosed rooms as barriers (3) so we don't duplicate them
        for rc in &raw_comps {
            for &(gx, gy) in &rc.cells {
                grid_so[gy * nx + gx] = 3;
            }
        }
        // Scan right-side & left-side wall endpoints near outer building envelope (within 1100 mm of env.max.x / env.min.x)
        let mut right_end_ys: Vec<(f64, f64)> = Vec::new();
        let mut left_end_ys: Vec<(f64, f64)> = Vec::new();
        for (a, b) in &elems.wall_segments {
            for p in [*a, *b] {
                if env.max.x - p.x <= 1100.0 && (b.x - a.x).abs() >= 600.0 {
                    right_end_ys.push((p.x, p.y));
                }
                if p.x - env.min.x <= 1100.0 && (b.x - a.x).abs() >= 600.0 {
                    left_end_ys.push((p.x, p.y));
                }
            }
        }
        let close_outer_chord = |g: &mut [u8], pts: &[(f64, f64)]| {
            if pts.len() < 2 {
                return;
            }
            let min_p = pts.iter().min_by(|a, b| a.1.total_cmp(&b.1)).copied().unwrap();
            let max_p = pts.iter().max_by(|a, b| a.1.total_cmp(&b.1)).copied().unwrap();
            let dy = max_p.1 - min_p.1;
            let dx = (max_p.0 - min_p.0).abs();
            if (2200.0..=6000.0).contains(&dy) && dx <= 1200.0 {
                rasterize_segment(
                    g,
                    Point3D::xy(min_p.0, min_p.1),
                    Point3D::xy(max_p.0, max_p.1),
                    1,
                );
            }
        };
        close_outer_chord(&mut grid_so, &right_end_ys);
        close_outer_chord(&mut grid_so, &left_end_ys);

        // Re-flood exterior from (0, 0)
        let mut q2 = VecDeque::new();
        grid_so[0] = 2;
        q2.push_back((0usize, 0usize));
        while let Some((cx, cy)) = q2.pop_front() {
            for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                let nx_i = cx as isize + dx;
                let ny_i = cy as isize + dy;
                if nx_i >= 0 && ny_i >= 0 && (nx_i as usize) < nx && (ny_i as usize) < ny {
                    let idx = (ny_i as usize) * nx + (nx_i as usize);
                    if grid_so[idx] == 0 {
                        grid_so[idx] = 2;
                        q2.push_back((nx_i as usize, ny_i as usize));
                    }
                }
            }
        }
        let mut so_vis = vec![false; nx * ny];
        for gy in 0..ny {
            for gx in 0..nx {
                let idx = gy * nx + gx;
                if grid_so[idx] == 0 && !so_vis[idx] {
                    let mut cells = Vec::new();
                    let mut q = VecDeque::new();
                    so_vis[idx] = true;
                    q.push_back((gx, gy));
                    let (mut min_x, mut max_x, mut min_y, mut max_y) = (gx, gx, gy, gy);
                    while let Some((x, y)) = q.pop_front() {
                        cells.push((x, y));
                        min_x = min_x.min(x);
                        max_x = max_x.max(x);
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                        for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                            let xx = x as isize + dx;
                            let yy = y as isize + dy;
                            if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                                let nidx = (yy as usize) * nx + (xx as usize);
                                if grid_so[nidx] == 0 && !so_vis[nidx] {
                                    so_vis[nidx] = true;
                                    q.push_back((xx as usize, yy as usize));
                                }
                            }
                        }
                    }
                    let area_m2 = (cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
                    let bb_so = BoundingBox3D {
                        min: Point3D::xy(x0 + (min_x as f64) * cell_mm, y0 + (min_y as f64) * cell_mm),
                        max: Point3D::xy(x0 + ((max_x + 1) as f64) * cell_mm, y0 + ((max_y + 1) as f64) * cell_mm),
                    };
                    // Require a real physical cue (e.g. car/vehicle, greenery, outdoor furniture) inside the semi-open bay
                    // so empty exterior corners NEVER become phantom spaces!
                    let has_cue = elems.fixtures.iter().any(|f| {
                        f.center.x >= bb_so.min.x
                            && f.center.x <= bb_so.max.x
                            && f.center.y >= bb_so.min.y
                            && f.center.y <= bb_so.max.y
                    });
                    if area_m2 >= 4.0 && area_m2 <= 35.0 && has_cue {
                        raw_comps.push(RawComp {
                            cells,
                            min_gx: min_x,
                            max_gx: max_x,
                            min_gy: min_y,
                            max_gy: max_y,
                            subdivided: false,
                            semi_open: true,
                        });
                    }
                }
            }
        }
    }

    // Optional open-plan structural column bay subdivision:
    // If a wall-enclosed interior spans > 6500 mm along X (or Y) and has paired structural columns
    // defining interior grid lines, split cleanly along those interior column grid lines!
    let mut final_comps: Vec<RawComp> = Vec::new();
    let col_grid_xs = find_paired_column_lines(&elems.columns, true);
    let col_grid_ys = find_paired_column_lines(&elems.columns, false);

    for comp in raw_comps {
        let span_x = ((comp.max_gx - comp.min_gx + 1) as f64) * cell_mm;
        let span_y = ((comp.max_gy - comp.min_gy + 1) as f64) * cell_mm;
        let comp_min_x = x0 + (comp.min_gx as f64) * cell_mm;
        let comp_max_x = x0 + ((comp.max_gx + 1) as f64) * cell_mm;
        let comp_min_y = y0 + (comp.min_gy as f64) * cell_mm;
        let comp_max_y = y0 + ((comp.max_gy + 1) as f64) * cell_mm;

        if opts.subdivide_open_plan_by_columns && span_x > 6500.0 && span_x >= span_y * 1.4 {
            let splits: Vec<f64> = col_grid_xs
                .iter()
                .copied()
                .filter(|&cx| cx > comp_min_x + 1200.0 && cx < comp_max_x - 1200.0)
                .collect();
            if !splits.is_empty() {
                let mut bounds_x = vec![comp_min_x - 1.0];
                bounds_x.extend(splits);
                bounds_x.push(comp_max_x + 1.0);
                for pair in bounds_x.windows(2) {
                    let sub_cells: Vec<(usize, usize)> = comp
                        .cells
                        .iter()
                        .copied()
                        .filter(|&(gx, _)| {
                            let wx = x0 + (gx as f64 + 0.5) * cell_mm;
                            wx >= pair[0] && wx < pair[1]
                        })
                        .collect();
                    let sub_area = (sub_cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
                    if sub_area >= 1.5 {
                        let (mut mnx, mut mxx, mut mny, mut mxy) =
                            (usize::MAX, 0, usize::MAX, 0);
                        for &(gx, gy) in &sub_cells {
                            mnx = mnx.min(gx);
                            mxx = mxx.max(gx);
                            mny = mny.min(gy);
                            mxy = mxy.max(gy);
                        }
                        final_comps.push(RawComp {
                            cells: sub_cells,
                            min_gx: mnx,
                            max_gx: mxx,
                            min_gy: mny,
                            max_gy: mxy,
                            subdivided: true,
                            semi_open: comp.semi_open,
                        });
                    }
                }
                continue;
            }
        } else if opts.subdivide_open_plan_by_columns && span_y > 6500.0 && span_y > span_x * 1.4 {
            let splits: Vec<f64> = col_grid_ys
                .iter()
                .copied()
                .filter(|&cy| cy > comp_min_y + 1200.0 && cy < comp_max_y - 1200.0)
                .collect();
            if !splits.is_empty() {
                let mut bounds_y = vec![comp_min_y - 1.0];
                bounds_y.extend(splits);
                bounds_y.push(comp_max_y + 1.0);
                for pair in bounds_y.windows(2) {
                    let sub_cells: Vec<(usize, usize)> = comp
                        .cells
                        .iter()
                        .copied()
                        .filter(|&(_, gy)| {
                            let wy = y0 + (gy as f64 + 0.5) * cell_mm;
                            wy >= pair[0] && wy < pair[1]
                        })
                        .collect();
                    let sub_area = (sub_cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
                    if sub_area >= 1.5 {
                        let (mut mnx, mut mxx, mut mny, mut mxy) =
                            (usize::MAX, 0, usize::MAX, 0);
                        for &(gx, gy) in &sub_cells {
                            mnx = mnx.min(gx);
                            mxx = mxx.max(gx);
                            mny = mny.min(gy);
                            mxy = mxy.max(gy);
                        }
                        final_comps.push(RawComp {
                            cells: sub_cells,
                            min_gx: mnx,
                            max_gx: mxx,
                            min_gy: mny,
                            max_gy: mxy,
                            subdivided: true,
                            semi_open: comp.semi_open,
                        });
                    }
                }
                continue;
            }
        }
        final_comps.push(comp);
    }

    // Filter out thin hollow wall-ring cavities (mean hydraulic width < 240 mm) BEFORE building `cell_to_space`
    // so `cell_to_space` indices stay 100% aligned with `spaces`!
    {
        let mut tmp_map = vec![0usize; nx * ny];
        for (idx_s, comp) in final_comps.iter().enumerate() {
            for &(gx, gy) in &comp.cells {
                tmp_map[gy * nx + gx] = idx_s + 1;
            }
        }
        let mut keep_flags = Vec::with_capacity(final_comps.len());
        for (idx_s, comp) in final_comps.iter().enumerate() {
            let my_id = idx_s + 1;
            let mut edges = 0usize;
            for &(gx, gy) in &comp.cells {
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                    let xx = gx as isize + dx;
                    let yy = gy as isize + dy;
                    let neigh = if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                        tmp_map[(yy as usize) * nx + (xx as usize)]
                    } else {
                        0
                    };
                    if neigh != my_id {
                        edges += 1;
                    }
                }
            }
            let raw_a = (comp.cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
            let raw_p = (edges as f64) * cell_mm / 1000.0;
            let hw = if raw_p > 0.1 { 2.0 * raw_a / raw_p } else { 0.0 };
            keep_flags.push(hw >= 0.24);
        }
        let mut keep_iter = keep_flags.into_iter();
        final_comps.retain(|_| keep_iter.next().unwrap_or(false));
    }

    // Sort spaces left-to-right, then top-to-bottom for deterministic SP-01..SP-NN IDs
    final_comps.sort_by(|a, b| a.min_gx.cmp(&b.min_gx).then_with(|| b.max_gy.cmp(&a.max_gy)));

    // Build cell-to-space lookup map for fast fixture/opening/adjacency assignment
    let mut cell_to_space = vec![0usize; nx * ny];
    for (idx_s, comp) in final_comps.iter().enumerate() {
        for &(gx, gy) in &comp.cells {
            cell_to_space[gy * nx + gx] = idx_s + 1;
        }
    }

    let lookup_space_at = |p: Point3D| -> Option<usize> {
        let gx = to_gx(p.x);
        let gy = to_gy(p.y);
        for rad in 0..=4isize {
            for dy in -rad..=rad {
                for dx in -rad..=rad {
                    let xx = gx + dx;
                    let yy = gy + dy;
                    if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                        let sid = cell_to_space[(yy as usize) * nx + (xx as usize)];
                        if sid > 0 {
                            return Some(sid - 1);
                        }
                    }
                }
            }
        }
        None
    };

    // Construct initial RecognizedSpace list with TRUE traced boundary polygon + interior holes
    // and 100% mathematically consistent shoelace area & perimeter (ZERO bbox-rectangle substitution!).
    let mut spaces: Vec<RecognizedSpace> = Vec::with_capacity(final_comps.len());
    for (i, comp) in final_comps.iter().enumerate() {
        let sid = format!("SP-{:02}", i + 1);
        let my_id = i + 1;
        let (poly, holes, net_poly_area_m2, poly_perim_m) =
            trace_cell_boundary_polygons(&comp.cells, &cell_to_space, nx, ny, my_id, x0, y0, cell_mm);
        let boundary_hash = compute_boundary_hash(&poly, &holes);
        let polygon_area_m2 = (net_poly_area_m2 * 10000.0).round() / 10000.0;
        let area_m2 = (net_poly_area_m2 * 100.0).round() / 100.0;
        let perimeter_rounded = (poly_perim_m * 100.0).round() / 100.0;

        let bb = BoundingBox3D {
            min: Point3D::xy(
                x0 + (comp.min_gx as f64) * cell_mm,
                y0 + (comp.min_gy as f64) * cell_mm,
            ),
            max: Point3D::xy(
                x0 + ((comp.max_gx + 1) as f64) * cell_mm,
                y0 + ((comp.max_gy + 1) as f64) * cell_mm,
            ),
        };

        let boundary_kind = if comp.semi_open {
            SpaceBoundaryKind::SemiOpenBoundary
        } else if comp.subdivided {
            SpaceBoundaryKind::OpenPlanBaySubdivision
        } else {
            SpaceBoundaryKind::WallEnclosed
        };
        let measurement_kind = match boundary_kind {
            SpaceBoundaryKind::WallEnclosed => MeasurementKind::GridEstimate,
            SpaceBoundaryKind::OpenPlanBaySubdivision | SpaceBoundaryKind::SemiOpenBoundary => {
                MeasurementKind::OpenBoundaryEstimate
            }
        };
        let rule = match boundary_kind {
            SpaceBoundaryKind::WallEnclosed => {
                format!(
                    "Diện tích phân khu = diện tích shoelace thực của boundary_polygon (trừ lỗ rỗng) trên lưới {:.0}mm (khớp 100% đa giác xuất ra; tách biệt diện tích hoàn thiện; cần KTS xác nhận)",
                    cell_mm
                )
            }
            SpaceBoundaryKind::OpenPlanBaySubdivision => {
                format!(
                    "Diện tích phân khu = diện tích shoelace của boundary_polygon (lưới {:.0}mm, chia lưới trục cột không gian mở — không tính vào KL đã xác nhận)",
                    cell_mm
                )
            }
            SpaceBoundaryKind::SemiOpenBoundary => {
                format!(
                    "Diện tích phân khu = diện tích shoelace của boundary_polygon (lưới {:.0}mm, khép dây cung biên ngoài tại cạnh hở — không tính vào KL đã xác nhận)",
                    cell_mm
                )
            }
        };

        // Gather touching walls/columns as boundary provenance
        let mut src_handles = BTreeSet::new();
        let mut src_refs: Vec<ProvenanceRef> = Vec::new();
        for w in &elems.walls {
            if box_expanded_intersects(&w.bounds, &bb, 250.0)
                && src_handles.insert(w.provenance.handle.clone())
            {
                src_refs.push(w.provenance.clone());
            }
        }
        for c in &elems.columns {
            if box_expanded_intersects(&c.bounds, &bb, 250.0)
                && src_handles.insert(c.provenance.handle.clone())
            {
                src_refs.push(c.provenance.clone());
            }
        }

        spaces.push(RecognizedSpace {
            space_id: sid,
            stable_target_id: None,
            floor_label: opts.floor_label.clone(),
            option_label: opts.option_label.clone(),
            space_category: SpaceCategory::Room,
            boundary_polygon: poly,
            boundary_holes: holes,
            boundary_hash,
            bounds: bb,
            boundary_kind,
            space_boundary_kind: String::new(),
            measurement_kind,
            grid_cell_mm: Some(cell_mm),
            area_m2,
            polygon_area_m2,
            perimeter_m: perimeter_rounded,
            measurement_rule: rule,
            existing_name: None,
            room_code: None,
            disambiguation_signature: String::new(),
            proposed_function: "Chưa xác định".into(),
            proposed_function_code: "chua_xac_dinh".into(),
            evidence: vec![],
            conflict_evidences: vec![],
            source_handles: src_handles.into_iter().collect(),
            source_refs: src_refs,
            contained_fixture_ids: vec![],
            adjacent_opening_ids: vec![],
            adjacent_space_ids: vec![],
            confidence: 0.0,
            uncertainties: vec![],
            needs_confirmation: true,
            confirmation_status: "chờ_xác_nhận".into(),
            floor_level_m: None,
            floor_level_raw: None,
            floor_level_surface: None,
            floor_level_status: "unknown_missing_datum".into(),
        });
    }

    let lookup_space_exact = |p: Point3D| -> Option<usize> {
        let gx = to_gx(p.x);
        let gy = to_gy(p.y);
        if gx >= 0 && gy >= 0 && (gx as usize) < nx && (gy as usize) < ny {
            let sid = cell_to_space[(gy as usize) * nx + (gx as usize)];
            if sid > 0 {
                return Some(sid - 1);
            }
        }
        None
    };

    // Strict interior lookup for fixtures & room labels:
    // - NEVER pull an exterior point (`grid == 2`, e.g. balcony text outside a sliding door) into a room!
    // - NEVER jump `4 * cell_mm` across a solid masonry wall to grab a neighbor room's fixture!
    let is_exterior_cell = |p: Point3D| -> bool {
        let gx = to_gx(p.x);
        let gy = to_gy(p.y);
        if gx >= 0 && gy >= 0 && (gx as usize) < nx && (gy as usize) < ny {
            grid[(gy as usize) * nx + (gx as usize)] == 2
        } else {
            true
        }
    };

    // Assign fixtures to containing spaces using strict interior cell lookup + footprint interior voting.
    for fix in &mut elems.fixtures {
        let matched_sidx = if let Some(sidx) = lookup_space_exact(fix.center) {
            Some(sidx)
        } else {
            let mut votes: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
            let b = fix.bounds;
            let inset_x = (b.max.x - b.min.x) * 0.12;
            let inset_y = (b.max.y - b.min.y) * 0.12;
            let x_lo = b.min.x + inset_x;
            let x_hi = b.max.x - inset_x;
            let y_lo = b.min.y + inset_y;
            let y_hi = b.max.y - inset_y;
            for ix in 0..=2 {
                for iy in 0..=2 {
                    let px = x_lo + (x_hi - x_lo) * (ix as f64 / 2.0);
                    let py = y_lo + (y_hi - y_lo) * (iy as f64 / 2.0);
                    if let Some(sidx) = lookup_space_exact(Point3D::xy(px, py)) {
                        *votes.entry(sidx).or_insert(0) += 1;
                    }
                }
            }
            let min_votes = if fix.category == FixtureCategory::Staircase { 3 } else { 1 };
            votes
                .iter()
                .max_by_key(|&(_, c)| *c)
                .filter(|&(_, &cnt)| cnt >= min_votes)
                .map(|(&best_sidx, _)| best_sidx)
                .or_else(|| {
                    if fix.category == FixtureCategory::Staircase || is_exterior_cell(fix.center) {
                        None
                    } else {
                        // Allow 1-cell fallback ONLY if center landed on an interior barrier touching 1 unambiguous space
                        let gx = to_gx(fix.center.x);
                        let gy = to_gy(fix.center.y);
                        let mut uniq = BTreeSet::new();
                        for dy in -1isize..=1 {
                            for dx in -1isize..=1 {
                                let xx = gx + dx;
                                let yy = gy + dy;
                                if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                                    let sid = cell_to_space[(yy as usize) * nx + (xx as usize)];
                                    if sid > 0 {
                                        uniq.insert(sid - 1);
                                    }
                                }
                            }
                        }
                        if uniq.len() == 1 {
                            uniq.into_iter().next()
                        } else {
                            None
                        }
                    }
                })
        };
        if let Some(sidx) = matched_sidx {
            let sid = spaces[sidx].space_id.clone();
            fix.space_id = Some(sid);
            spaces[sidx].contained_fixture_ids.push(fix.fixture_id.clone());
            if !spaces[sidx]
                .source_handles
                .contains(&fix.provenance.handle)
            {
                spaces[sidx].source_handles.push(fix.provenance.handle.clone());
                spaces[sidx].source_refs.push(fix.provenance.clone());
            }
        }
    }

    // Stage 1 Fix 1C: Assign openings to adjacent spaces using NORMAL-AXIS ray marching with wall-barrier stop!
    // Never probe along the opening's wall axis across perpendicular flanking walls (prevents OP-13 -> SP-06 across WALL-10!).
    // Ignore the opening's own inner sill/frame lines while still inside `open_bounds` (+1 cell margin), then stop
    // immediately if the ray hits a second solid wall barrier or exterior (`grid == 2`) outside the opening!
    let ray_probe_space = |origin: Point3D,
                           dir_x: f64,
                           dir_y: f64,
                           max_dist_mm: f64,
                           open_bounds: &BoundingBox3D|
     -> Option<usize> {
        let step_mm = (cell_mm * 0.5).clamp(20.0, 60.0);
        let steps = (max_dist_mm / step_mm).ceil() as usize;
        let pad = cell_mm * 1.1;
        let mut left_opening_zone = false;
        let mut outside_barrier_run_mm = 0.0_f64;
        for s in 1..=steps {
            let d = (s as f64) * step_mm;
            let px = origin.x + dir_x * d;
            let py = origin.y + dir_y * d;
            let gx = to_gx(px);
            let gy = to_gy(py);
            if gx < 0 || gy < 0 || (gx as usize) >= nx || (gy as usize) >= ny {
                return None;
            }
            let idx = (gy as usize) * nx + (gx as usize);
            let sid = cell_to_space[idx];
            if sid > 0 {
                return Some(sid - 1);
            }
            let inside_own_opening = px >= open_bounds.min.x - pad
                && px <= open_bounds.max.x + pad
                && py >= open_bounds.min.y - pad
                && py <= open_bounds.max.y + pad;
            match grid[idx] {
                2 => {
                    if !inside_own_opening {
                        return None; // Reached exterior outside opening — stop immediately!
                    }
                }
                1 => {
                    if inside_own_opening {
                        continue; // Crossing opening's own sill/frame/glass lines — keep marching!
                    }
                    if left_opening_zone {
                        // Hit a distinct solid wall barrier outside the opening — stop!
                        return None;
                    }
                    outside_barrier_run_mm += step_mm;
                    if outside_barrier_run_mm > (cell_mm * 2.5).max(320.0) {
                        return None;
                    }
                }
                _ => {
                    if !inside_own_opening {
                        left_opening_zone = true;
                    }
                }
            }
        }
        None
    };

    for open in &mut elems.openings {
        let mut adj = BTreeSet::new();
        let bw = open.bounds.max.x - open.bounds.min.x;
        let bh = open.bounds.max.y - open.bounds.min.y;
        // Determine longitudinal segment `(p1, p2)` when opening orientation is known
        let oriented_seg: Option<(Point3D, Point3D)> = if let Some((p1, p2)) = open.closure_line {
            let l = ((p2.x - p1.x).hypot(p2.y - p1.y)).max(1.0);
            if l >= 120.0 { Some((p1, p2)) } else { None }
        } else if bw >= bh * 1.45 && bw >= 350.0 {
            Some((
                Point3D::xy(open.bounds.min.x, open.center.y),
                Point3D::xy(open.bounds.max.x, open.center.y),
            ))
        } else if bh >= bw * 1.45 && bh >= 350.0 {
            Some((
                Point3D::xy(open.center.x, open.bounds.min.y),
                Point3D::xy(open.center.x, open.bounds.max.y),
            ))
        } else {
            None
        };

        if let Some((p1, p2)) = oriented_seg {
            let dx = p2.x - p1.x;
            let dy = p2.y - p1.y;
            let l = dx.hypot(dy).max(1.0);
            let nx_dir = -dy / l;
            let ny_dir = dx / l;
            let max_probe = (cell_mm * 3.5).clamp(360.0, 520.0);
            for t in [0.25, 0.50, 0.75] {
                let st = Point3D::xy(p1.x + dx * t, p1.y + dy * t);
                if let Some(sidx) = ray_probe_space(st, nx_dir, ny_dir, max_probe, &open.bounds) {
                    adj.insert(sidx);
                }
                if let Some(sidx) = ray_probe_space(st, -nx_dir, -ny_dir, max_probe, &open.bounds) {
                    adj.insert(sidx);
                }
            }
        } else {
            // Square/unoriented swing door without closure_line: probe 4 cardinal rays with wall-barrier stop
            let max_probe = (cell_mm * 3.5).clamp(380.0, 520.0);
            for (orig, rx, ry) in [
                (Point3D::xy(open.bounds.min.x, open.center.y), -1.0, 0.0),
                (Point3D::xy(open.bounds.max.x, open.center.y), 1.0, 0.0),
                (Point3D::xy(open.center.x, open.bounds.min.y), 0.0, -1.0),
                (Point3D::xy(open.center.x, open.bounds.max.y), 0.0, 1.0),
            ] {
                if let Some(sidx) = ray_probe_space(orig, rx, ry, max_probe, &open.bounds) {
                    adj.insert(sidx);
                }
            }
            if let Some(sidx) = lookup_space_exact(open.center) {
                adj.insert(sidx);
            }
        }
        for &sidx in &adj {
            open.adjacent_space_ids.push(spaces[sidx].space_id.clone());
            spaces[sidx].adjacent_opening_ids.push(open.opening_id.clone());
        }
        let adj_vec: Vec<usize> = adj.into_iter().collect();
        for a_i in 0..adj_vec.len() {
            for b_i in (a_i + 1)..adj_vec.len() {
                let sa = adj_vec[a_i];
                let sb = adj_vec[b_i];
                let id_b = spaces[sb].space_id.clone();
                let id_a = spaces[sa].space_id.clone();
                if !spaces[sa].adjacent_space_ids.contains(&id_b) {
                    spaces[sa].adjacent_space_ids.push(id_b);
                }
                if !spaces[sb].adjacent_space_ids.contains(&id_a) {
                    spaces[sb].adjacent_space_ids.push(id_a);
                }
            }
        }
    }

    // Also link adjacent open-plan spaces across shared bounding edges
    for i in 0..spaces.len() {
        for j in (i + 1)..spaces.len() {
            if box_expanded_intersects(&spaces[i].bounds, &spaces[j].bounds, 300.0) {
                let id_j = spaces[j].space_id.clone();
                let id_i = spaces[i].space_id.clone();
                if !spaces[i].adjacent_space_ids.contains(&id_j) {
                    spaces[i].adjacent_space_ids.push(id_j);
                }
                if !spaces[j].adjacent_space_ids.contains(&id_i) {
                    spaces[j].adjacent_space_ids.push(id_i);
                }
            }
        }
    }

    // Pass A: Attach existing room labels (empty in Pass B blind mode!)
    // Stage 1 Fix 1A: Strict interior containment — NEVER attach an exterior label (e.g. "ban công" outside
    // a balcony sliding door) to an interior bedroom!
    let _ = &lookup_space_at;
    if !opts.blind_mode {
        for lbl in &elems.room_labels {
            let Some(cleaned_text) =
                crate::rough_doors_levels::clean_room_label_excluding_tags_and_levels(
                    &lbl.text,
                    &lbl.layer,
                )
            else {
                continue;
            };
            // Skip furniture-item callouts (like "TỦ GIÀY", "KỆ TIVI", "TƯỜNG TRANG TRÍ") from overwriting room names
            let lu = cleaned_text.to_uppercase();
            if lu.contains("TỦ GIÀY")
                || lu.contains("KỆ TIVI")
                || lu.contains("TƯỜNG TRANG TRÍ")
                || lu.contains("TỶ LỆ")
                || lu.contains("MẶT BẰNG")
            {
                continue;
            }
            let matched_lbl_space = if let Some(sidx) = lookup_space_exact(lbl.position) {
                Some(sidx)
            } else if !is_exterior_cell(lbl.position) {
                // Anchor landed on an interior 1-cell barrier line (e.g. grid/furniture): accept 1-cell neighbor ONLY if unambiguous
                let gx = to_gx(lbl.position.x);
                let gy = to_gy(lbl.position.y);
                let mut uniq = BTreeSet::new();
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let xx = gx + dx;
                        let yy = gy + dy;
                        if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                            let sid = cell_to_space[(yy as usize) * nx + (xx as usize)];
                            if sid > 0 {
                                uniq.insert(sid - 1);
                            }
                        }
                    }
                }
                if uniq.len() == 1 {
                    uniq.into_iter().next()
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(sidx) = matched_lbl_space {
                let sp = &mut spaces[sidx];
                match &mut sp.existing_name {
                    None => sp.existing_name = Some(cleaned_text.clone()),
                    Some(cur) if !cur.to_uppercase().contains(&lu) => {
                        cur.push_str(" / ");
                        cur.push_str(&cleaned_text);
                    }
                    _ => {}
                }
                if !sp.source_handles.contains(&lbl.handle) {
                    sp.source_handles.push(lbl.handle.clone());
                }
            }
        }
    }

    // Built-In Wardrobe / Closet Filter:
    // Narrow cabinet/wardrobe niches (e.g. 525x1700 mm tủ áo = 0.95 m²) MUST NOT be counted as rooms
    // to inflate recognized space counts! Move them to `elems.fixtures` as `WardrobeOrCabinet`.
    let mut kept_spaces: Vec<RecognizedSpace> = Vec::with_capacity(spaces.len());
    let mut removed_ids: BTreeSet<String> = BTreeSet::new();
    let mut next_fix_num = elems.fixtures.len();
    for sp in spaces {
        let sw = sp.bounds.max.x - sp.bounds.min.x;
        let sh = sp.bounds.max.y - sp.bounds.min.y;
        let min_d = sw.min(sh);
        let max_d = sw.max(sh);
        let sp_fixtures: Vec<_> = elems
            .fixtures
            .iter()
            .filter(|f| f.space_id.as_deref() == Some(sp.space_id.as_str()))
            .collect();
        let has_room_equip = sp_fixtures.iter().any(|f| {
            matches!(
                f.category,
                FixtureCategory::Toilet
                    | FixtureCategory::SanitarySet
                    | FixtureCategory::Lavabo
                    | FixtureCategory::ShowerOrBathtub
                    | FixtureCategory::Staircase
                    | FixtureCategory::Elevator
                    | FixtureCategory::WashingMachine
                    | FixtureCategory::Cooktop
                    | FixtureCategory::KitchenSink
                    | FixtureCategory::Bed
                    | FixtureCategory::SofaSet
            )
        });
        let has_wardrobe_only = !sp_fixtures.is_empty()
            && sp_fixtures.iter().all(|f| {
                matches!(
                    f.category,
                    FixtureCategory::WardrobeOrCabinet | FixtureCategory::UnclassifiedFixture
                ) && f.width_mm.min(f.depth_mm) <= 550.0
            });
        let lbl_u = sp
            .existing_name
            .as_deref()
            .unwrap_or("")
            .to_uppercase();
        let is_non_closet_label = lbl_u.contains("BAN CÔNG")
            || lbl_u.contains("LÔ GIA")
            || lbl_u.contains("SÂN")
            || lbl_u.contains("BATH")
            || lbl_u.contains("WC")
            || lbl_u.contains("GIẶT")
            || lbl_u.contains("THANG")
            || lbl_u.contains("KHO")
            || lbl_u.contains("THÔNG TẦNG")
            || lbl_u.contains("GIẾNG TRỜI")
            || lbl_u.contains("MÁI KÍNH")
            || lbl_u.contains("KHOẢNG TRỐNG")
            || lbl_u.contains("VK");
        let is_builtin_closet = !has_room_equip
            && !is_non_closet_label
            && ((min_d <= 740.0 && sp.area_m2 <= 1.45 && max_d <= 2600.0)
                || (has_wardrobe_only && min_d <= 850.0 && sp.area_m2 <= 1.65)
                || (sp_fixtures.is_empty()
                    && sp.adjacent_opening_ids.is_empty()
                    && sp.area_m2 <= 1.05
                    && min_d <= 850.0));

        if is_builtin_closet {
            removed_ids.insert(sp.space_id.clone());
            next_fix_num += 1;
            let prov = sp
                .source_refs
                .iter()
                .find(|r| !r.handle.trim().is_empty())
                .cloned()
                .or_else(|| {
                    elems
                        .openings
                        .iter()
                        .find(|o| {
                            !o.provenance.handle.trim().is_empty()
                                && box_expanded_intersects(&o.bounds, &sp.bounds, 500.0)
                        })
                        .map(|o| o.provenance.clone())
                })
                .or_else(|| {
                    elems
                        .fixtures
                        .iter()
                        .find(|f| {
                            !f.provenance.handle.trim().is_empty()
                                && box_expanded_intersects(&f.bounds, &sp.bounds, 500.0)
                        })
                        .map(|f| f.provenance.clone())
                })
                .or_else(|| {
                    elems
                        .walls
                        .iter()
                        .find(|w| {
                            !w.provenance.handle.trim().is_empty()
                                && box_expanded_intersects(&w.bounds, &sp.bounds, 1500.0)
                        })
                        .map(|w| w.provenance.clone())
                })
                .or_else(|| {
                    elems
                        .columns
                        .iter()
                        .find(|c| {
                            !c.provenance.handle.trim().is_empty()
                                && box_expanded_intersects(&c.bounds, &sp.bounds, 1500.0)
                        })
                        .map(|c| c.provenance.clone())
                })
                .unwrap_or(ProvenanceRef {
                    handle: sp.source_handles.first().cloned().unwrap_or_default(),
                    source_entity_handle: None,
                    block_name: None,
                    block_instance_path: vec![],
                    layer: "BUILT_IN_FIXTURE".into(),
                    is_from_xref: false,
                });
            let prov_missing = prov.handle.trim().is_empty();
            elems.fixtures.push(RecognizedFixture {
                fixture_id: format!("FIX-{next_fix_num:02}"),
                stable_target_id: None,
                category: FixtureCategory::WardrobeOrCabinet,
                label: format!(
                    "Tủ áo / Hộc tủ âm tường ({:.0}x{:.0} mm — vật dụng, không tính là phòng)",
                    max_d, min_d
                ),
                center: Point3D::xy(
                    0.5 * (sp.bounds.min.x + sp.bounds.max.x),
                    0.5 * (sp.bounds.min.y + sp.bounds.max.y),
                ),
                bounds: sp.bounds,
                width_mm: max_d,
                depth_mm: min_d,
                space_id: None,
                detection_basis: "built_in_niche_filtered_from_spaces".into(),
                evidence: vec![format!(
                    "Hộc tủ hẹp {:.0}x{:.0} mm (DT={:.2} m²) không có thiết bị phòng — tách sang Vật dụng để không làm tăng số phòng nhận diện.",
                    max_d, min_d, sp.area_m2
                )],
                provenance: prov,
                confidence: 0.85,
                needs_confirmation: prov_missing,
            });
        } else if sp.area_m2 >= 0.85 {
            kept_spaces.push(sp);
        } else {
            removed_ids.insert(sp.space_id.clone());
        }
    }

    // Re-index remaining spaces cleanly (SP-01..SP-NN) and remap fixture/opening/adjacency references
    let mut id_remap: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (idx, sp) in kept_spaces.iter_mut().enumerate() {
        let new_id = format!("SP-{:02}", idx + 1);
        id_remap.insert(sp.space_id.clone(), new_id.clone());
        sp.space_id = new_id;
    }
    for sp in &mut kept_spaces {
        sp.adjacent_space_ids = sp
            .adjacent_space_ids
            .iter()
            .filter_map(|old| id_remap.get(old).cloned())
            .collect();
    }
    for fix in &mut elems.fixtures {
        if let Some(old) = &fix.space_id {
            fix.space_id = id_remap.get(old).cloned();
        }
    }
    for open in &mut elems.openings {
        open.adjacent_space_ids = open
            .adjacent_space_ids
            .iter()
            .filter_map(|old| id_remap.get(old).cloned())
            .collect();
    }

    // P1.1 Contextual Lavabo vs KitchenSink disambiguation by fixture co-occurrence within the same space:
    // - Basin co-located with Toilet/Shower (and no Cooktop) -> Lavabo (even for 720..1050 mm double vanity!)
    // - Basin co-located with Cooktop/KitchenCounter/Refrigerator (and no Toilet) -> KitchenSink (even compact 580..720 mm!)
    // - Isolated basin (580..880 mm) with neither sanitary nor kitchen peers -> flag `needs_confirmation=true` with candidates!
    disambiguate_lavabo_vs_kitchen_sink(&mut elems.fixtures);

    // Run evidence-based function inference + conflicting-evidence merge guard + SpaceCategory taxonomy
    let env_min_x = env.min.x;
    let env_max_x = env.max.x;
    let env_min_y = env.min.y;
    let env_max_y = env.max.y;
    for sp in &mut kept_spaces {
        infer_space_function(
            sp,
            elems,
            env_min_x,
            env_max_x,
            env_min_y,
            env_max_y,
            opts.blind_mode,
            Some(opts.floor_label.as_str()),
        );
        let sp_ctr = Point3D::xy(
            0.5 * (sp.bounds.min.x + sp.bounds.max.x),
            0.5 * (sp.bounds.min.y + sp.bounds.max.y),
        );
        // P0.5 #3: Match X-crossed void bays ONLY via exact geometric containment inside `sp.boundary_polygon`
        // (center inside polygon OR diagonal interior points inside polygon) — NEVER raw AABB overlap,
        // which falsely tagged adjacent curved balconies/slabs (e.g. curved edge `SP-08`) as `void`!
        if let Some(vb) = elems.crossed_void_bays.iter().find(|vb| {
            if !sp.contained_fixture_ids.is_empty() || sp.boundary_polygon.len() < 3 {
                return false;
            }
            let center_in = vb
                .center
                .is_some_and(|c| point_in_polygon_2d(c, &sp.boundary_polygon));
            let diag_in = vb.diagonal_segments.iter().any(|&(a, b)| {
                let hits = [0.25_f64, 0.40, 0.50, 0.60, 0.75]
                    .iter()
                    .filter(|&&t| {
                        let p = Point3D::xy(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y));
                        point_in_polygon_2d(p, &sp.boundary_polygon)
                    })
                    .count();
                hits >= 2
            });
            center_in || diag_in
        }) {
            let ex_u = sp.existing_name.as_deref().unwrap_or("").to_uppercase();
            let (cat, fcode, flbl) = if ex_u.contains("GIẾNG TRỜI") || ex_u.contains("GIENG TROI") {
                (SpaceCategory::SkylightVoid, "gieng_troi", "Giếng trời (nét chéo X)")
            } else if ex_u.contains("MÁI KÍNH") || ex_u.contains("MAI KINH") {
                (SpaceCategory::GlassRoof, "mai_kinh", "Mái kính / Khoảng trống (nét chéo X)")
            } else if ex_u.contains("KHOẢNG TRỐNG") || ex_u.contains("KHOANG TRONG") {
                (SpaceCategory::OpenVoid, "khoang_trong", "Khoảng trống (nét chéo X)")
            } else {
                (SpaceCategory::Void, "thong_tang", "Thông tầng / Khoảng trống (nét chéo X)")
            };
            sp.space_category = cat;
            sp.proposed_function_code = fcode.into();
            sp.proposed_function = flbl.into();
            sp.confidence = 0.88;
            sp.evidence.push(format!(
                "Có cặp nét gạch chéo chữ X ({}) đánh dấu khoảng thông tầng / giếng trời / khoảng trống",
                vb.diagonal_handles.join(", ")
            ));
        }

        // P0.3: Populate explicit numbered room_code (distinguishing WC03 vs WC04 vs WC05 even with identical function!)
        // and deterministic geometric disambiguation_signature for every space!
        if !opts.blind_mode {
            sp.room_code = extract_specific_room_code(sp.existing_name.as_deref());
        }
        let fx_codes: Vec<String> = {
            let mut v: Vec<String> = elems
                .fixtures
                .iter()
                .filter(|f| sp.contained_fixture_ids.contains(&f.fixture_id))
                .map(|f| format!("{:?}", f.category).to_lowercase())
                .collect();
            v.sort();
            v
        };
        let rel_x = if env_max_x > env_min_x + 1.0 {
            ((sp_ctr.x - env_min_x) / (env_max_x - env_min_x)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let rel_y = if env_max_y > env_min_y + 1.0 {
            ((sp_ctr.y - env_min_y) / (env_max_y - env_min_y)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let pos_tag = format!(
            "{}-{}",
            if rel_x < 0.33 { "L" } else if rel_x > 0.67 { "R" } else { "C" },
            if rel_y < 0.33 { "B" } else if rel_y > 0.67 { "T" } else { "M" }
        );
        sp.disambiguation_signature = format!(
            "{:.2}m2|{:.0}x{:.0}mm|fx={}|pos={}|open={}",
            sp.area_m2,
            sp.bounds.max.x - sp.bounds.min.x,
            sp.bounds.max.y - sp.bounds.min.y,
            if fx_codes.is_empty() { "none".into() } else { fx_codes.join("+") },
            pos_tag,
            sp.adjacent_opening_ids.len()
        );
        if elems.walls.is_empty() && !elems.single_line_schematic_walls.is_empty() {
            sp.space_category = SpaceCategory::FunctionalZone;
            sp.measurement_kind = MeasurementKind::OpenBoundaryEstimate;
            sp.needs_confirmation = true;
            sp.confirmation_status = "chờ_xác_nhận".into();
            sp.uncertainties.push(
                "Mặt bằng vẽ tường đơn LINE chưa có bề dày tường — diện tích chỉ là ước lượng sơ bộ theo tim/nét đơn, KHÔNG dùng cho khối lượng chính thức."
                    .into(),
            );
        }
        // Alpha.12 P0.6: Classify canonical space_boundary_kind separating physical_room,
        // functional_zone, continuous_circulation, exterior_space, vertical_void_shaft,
        // technical_shaft, and planter_box!
        sp.space_boundary_kind = classify_space_boundary_kind(sp);
    }

    kept_spaces
}

/// P1.1: Contextual disambiguation between bathroom `Lavabo` and `KitchenSink` based on
/// same-space co-occurrence with sanitary fixtures (`Toilet`/`ShowerOrBathtub`) vs kitchen
/// appliances (`Cooktop`/`KitchenCounter`/`Refrigerator`), avoiding naive single-size cutoffs.
pub fn disambiguate_lavabo_vs_kitchen_sink(fixtures: &mut [RecognizedFixture]) {
    let mut space_has_sanitary = std::collections::HashSet::<String>::new();
    let mut space_has_kitchen = std::collections::HashSet::<String>::new();
    for f in fixtures.iter() {
        let Some(sid) = &f.space_id else { continue };
        match f.category {
            FixtureCategory::Toilet
            | FixtureCategory::SanitarySet
            | FixtureCategory::ShowerOrBathtub => {
                space_has_sanitary.insert(sid.clone());
            }
            FixtureCategory::Cooktop
            | FixtureCategory::KitchenCounter
            | FixtureCategory::Refrigerator => {
                space_has_kitchen.insert(sid.clone());
            }
            _ => {}
        }
    }
    for f in fixtures.iter_mut() {
        if !matches!(f.category, FixtureCategory::Lavabo | FixtureCategory::KitchenSink) {
            continue;
        }
        let Some(sid) = f.space_id.clone() else { continue };
        let has_san = space_has_sanitary.contains(&sid);
        let has_kit = space_has_kitchen.contains(&sid);
        if has_san && !has_kit {
            if f.category != FixtureCategory::Lavabo {
                f.category = FixtureCategory::Lavabo;
                f.label = "Lavabo rửa mặt (phân định theo tổ hợp WC)".into();
                f.evidence.push(format!(
                    "P1.1: Chậu rửa ({:.0}x{:.0} mm) nằm cùng phòng {sid} với Bàn cầu/Tắm và không có Bếp nấu -> xác định Lavabo.",
                    f.width_mm, f.depth_mm
                ));
            }
            f.needs_confirmation = false;
        } else if has_kit && !has_san {
            if f.category != FixtureCategory::KitchenSink {
                f.category = FixtureCategory::KitchenSink;
                f.label = "Chậu rửa bếp (phân định theo tổ hợp Bếp)".into();
                f.evidence.push(format!(
                    "P1.1: Chậu rửa ({:.0}x{:.0} mm) nằm cùng phòng {sid} với Bếp nấu/Quầy bếp -> xác định Chậu rửa bếp.",
                    f.width_mm, f.depth_mm
                ));
            }
            f.needs_confirmation = false;
        } else if !has_san && !has_kit {
            let max_s = f.width_mm.max(f.depth_mm);
            if (550.0..=920.0).contains(&max_s) && f.detection_basis != "geometry_plus_name" {
                f.needs_confirmation = true;
                f.confidence = f.confidence.min(0.60);
                f.evidence.push(format!(
                    "P1.1: Chậu rửa đơn lẻ ({:.0}x{:.0} mm) thiếu thiết bị WC và bếp lân cận — ứng viên: [lavabo, chau_rua_bep], cần KTS xác nhận.",
                    f.width_mm, f.depth_mm
                ));
            }
        }
    }
}

/// P1.1: Safe endpoint healing around the 120 mm threshold that NEVER bridges across a detected
/// door/window/glazing opening or intentional doorway break.
pub fn heal_disconnected_wall_endpoints_excluding_openings(
    segments: &[(Point3D, Point3D)],
    openings: &[crate::model::RecognizedOpening],
    max_gap_mm: f64,
) -> (Vec<(Point3D, Point3D)>, usize) {
    let (raw_out, raw_healed) = heal_disconnected_wall_endpoints(segments, max_gap_mm);
    if raw_healed == 0 || openings.is_empty() {
        return (raw_out, raw_healed);
    }
    let orig_len = segments.len();
    let mut kept = segments.to_vec();
    let mut kept_healed = 0usize;
    for &(a, b) in &raw_out[orig_len..] {
        let mid = Point3D::xy(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
        let hits_opening = openings.iter().any(|o| {
            let pad = 60.0;
            mid.x >= o.bounds.min.x - pad
                && mid.x <= o.bounds.max.x + pad
                && mid.y >= o.bounds.min.y - pad
                && mid.y <= o.bounds.max.y + pad
        });
        if !hits_opening {
            kept.push((a, b));
            kept_healed += 1;
        }
    }
    (kept, kept_healed)
}

/// Alpha.12 P1: Heal disconnected rough-plan wall endpoints (collinear or corner shortfall <= `max_gap_mm`,
/// strictly below 600 mm minimum doorway width) by emitting short bridging segments for flood-fill closure.
pub fn heal_disconnected_wall_endpoints(
    segments: &[(Point3D, Point3D)],
    max_gap_mm: f64,
) -> (Vec<(Point3D, Point3D)>, usize) {
    let mut out = segments.to_vec();
    if segments.len() < 2 || max_gap_mm <= 5.0 || segments.len() > 2500 {
        return (out, 0);
    }
    // Extract endpoints with outward unit direction pointing AWAY from the segment
    let mut endpoints: Vec<(Point3D, f64, f64, usize)> = Vec::with_capacity(segments.len() * 2);
    for (idx, &(a, b)) in segments.iter().enumerate() {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len < 80.0 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        endpoints.push((a, -ux, -uy, idx));
        endpoints.push((b, ux, uy, idx));
    }

    // Only heal truly dangling/disconnected endpoints (no other segment endpoint within 20 mm)
    let n = endpoints.len();
    let mut dangling = vec![true; n];
    for i in 0..n {
        for j in (i + 1)..n {
            if endpoints[i].3 == endpoints[j].3 {
                continue;
            }
            let d = (endpoints[i].0.x - endpoints[j].0.x).hypot(endpoints[i].0.y - endpoints[j].0.y);
            if d <= 20.0 {
                dangling[i] = false;
                dangling[j] = false;
            }
        }
    }

    let mut healed = 0usize;
    let mut used = vec![false; n];
    for i in 0..n {
        if !dangling[i] || used[i] {
            continue;
        }
        let (pi, uix, uiy, si) = endpoints[i];
        let mut best_j: Option<(usize, f64, Option<Point3D>)> = None;
        for j in (i + 1)..n {
            if !dangling[j] || used[j] || endpoints[j].3 == si {
                continue;
            }
            let (pj, ujx, ujy, _) = endpoints[j];
            let dx = pj.x - pi.x;
            let dy = pj.y - pi.y;
            let dist = dx.hypot(dy);
            if dist <= 20.0 || dist > max_gap_mm {
                continue;
            }
            // Case 1: Collinear facing endpoints (within ~15 deg & transverse offset <= 35 mm)
            let dot_dir = uix * ujx + uiy * ujy;
            if dot_dir <= -0.95 {
                let fwd_i = dx * uix + dy * uiy;
                let fwd_j = (-dx) * ujx + (-dy) * ujy;
                let perp = (dx * (-uiy) + dy * uix).abs();
                if fwd_i > 0.0 && fwd_j > 0.0 && perp <= 35.0 {
                    if best_j.is_none_or(|(_, bd, _)| dist < bd) {
                        best_j = Some((j, dist, None));
                    }
                    continue;
                }
            }
            // Case 2: Corner L-snap (outward rays intersect forward within max_gap_mm of both endpoints)
            let det = uix * (-ujy) - uiy * (-ujx);
            if det.abs() >= 0.45 {
                let ti = (dx * (-ujy) - dy * (-ujx)) / det;
                let tj = (uix * dy - uiy * dx) / det;
                if ti >= 0.0 && ti <= max_gap_mm && tj >= 0.0 && tj <= max_gap_mm {
                    let corner = Point3D::xy(pi.x + uix * ti, pi.y + uiy * ti);
                    let score = ti + tj;
                    if best_j.is_none_or(|(_, bd, _)| score < bd) {
                        best_j = Some((j, score, Some(corner)));
                    }
                }
            }
        }
        if let Some((j, _, corner_opt)) = best_j {
            used[i] = true;
            used[j] = true;
            let pj = endpoints[j].0;
            if let Some(corner) = corner_opt {
                out.push((pi, corner));
                out.push((corner, pj));
            } else {
                out.push((pi, pj));
            }
            healed += 1;
        }
    }
    (out, healed)
}

/// Alpha.12 P0.6: Map a recognized space to one of the 7 canonical boundary kinds.
pub fn classify_space_boundary_kind(sp: &RecognizedSpace) -> String {
    let fc = sp.proposed_function_code.to_lowercase();
    let nm = sp.existing_name.as_deref().unwrap_or("").to_uppercase();
    if fc.contains("bon_hoa") || nm.contains("BỒN HOA") || nm.contains("BỒN CÂY") || nm.contains("PLANTER") {
        return "planter_box".into();
    }
    if fc.contains("hop_ky_thuat") || fc.contains("ky_thuat") || nm.contains("HỘP GEN") || nm.contains("KỸ THUẬT") || nm.contains("SHAFT") {
        return "technical_shaft".into();
    }
    if matches!(
        sp.space_category,
        SpaceCategory::Void | SpaceCategory::SkylightVoid | SpaceCategory::OpenVoid | SpaceCategory::StairVoid | SpaceCategory::GlassRoof
    ) || matches!(
        fc.as_str(),
        "thong_tang" | "gieng_troi" | "khoang_trong" | "o_thang" | "thang_may" | "mai_kinh"
    ) {
        return "vertical_void_shaft".into();
    }
    if sp.space_category == SpaceCategory::BalconyTerrace
        || matches!(
            fc.as_str(),
            "ban_cong" | "san_vuon" | "san_truoc" | "san_sau" | "san_thuong" | "san_ngoai_troi"
        )
    {
        return "exterior_space".into();
    }
    if matches!(fc.as_str(), "sanh_thang" | "hanh_lang" | "sanh" | "giao_thong")
        || nm.contains("SẢNH")
        || nm.contains("HÀNH LANG")
        || nm.contains("CORRIDOR")
        || nm.contains("LOBBY")
    {
        return "continuous_circulation".into();
    }
    if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision
        || sp.boundary_kind == SpaceBoundaryKind::SemiOpenBoundary
        || sp.space_category == SpaceCategory::FunctionalZone
    {
        return "functional_zone".into();
    }
    "physical_room".into()
}

fn is_upper_floor_label(floor_label: Option<&str>) -> bool {
    let Some(raw) = floor_label else {
        return false;
    };
    let u = raw.to_uppercase();
    if u.contains("TRỆT") || u.contains("TRET") || u.contains("GROUND") || u.contains("TẦNG 1") || u.contains("TANG 1") || u.contains("LEVEL 1") || u.contains("FLOOR 1") {
        return false;
    }
    u.contains("LẦU")
        || u.contains("LAU")
        || u.contains("TẦNG 2")
        || u.contains("TANG 2")
        || u.contains("TẦNG 3")
        || u.contains("TANG 3")
        || u.contains("LEVEL 2")
        || u.contains("LEVEL 3")
        || u.contains("FLOOR 2")
        || u.contains("FLOOR 3")
        || u.contains("LỬNG")
        || u.contains("LUNG")
        || u.contains("MEZZ")
        || u.contains("THƯỢNG")
        || u.contains("THUONG")
        || u.contains("MÁI")
        || u.contains("MAI")
}

#[allow(clippy::too_many_arguments)]
fn infer_space_function(
    sp: &mut RecognizedSpace,
    elems: &ExtractedElements,
    env_min_x: f64,
    env_max_x: f64,
    env_min_y: f64,
    env_max_y: f64,
    blind_mode: bool,
    floor_label: Option<&str>,
) {
    let mut scores: Vec<(&'static str, &'static str, SpaceCategory, f64, Vec<String>)> = Vec::new();
    let my_fixtures: Vec<_> = elems
        .fixtures
        .iter()
        .filter(|f| f.space_id.as_deref() == Some(sp.space_id.as_str()))
        .collect();
    let my_openings: Vec<_> = elems
        .openings
        .iter()
        .filter(|o| o.adjacent_space_ids.contains(&sp.space_id))
        .collect();

    let count_cat = |cat: FixtureCategory| -> usize {
        my_fixtures.iter().filter(|f| f.category == cat).count()
    };

    let has_toilet = count_cat(FixtureCategory::Toilet) > 0
        || count_cat(FixtureCategory::SanitarySet) > 0;
    let has_lavabo = count_cat(FixtureCategory::Lavabo) > 0;
    let has_shower = count_cat(FixtureCategory::ShowerOrBathtub) > 0;
    let has_cooktop = count_cat(FixtureCategory::Cooktop) > 0;
    let has_sink = count_cat(FixtureCategory::KitchenSink) > 0;
    let has_counter = count_cat(FixtureCategory::KitchenCounter) > 0;
    let has_fridge = count_cat(FixtureCategory::Refrigerator) > 0;
    let has_dining = count_cat(FixtureCategory::DiningSet) > 0;
    let has_sofa = count_cat(FixtureCategory::SofaSet) > 0;
    let has_tv = count_cat(FixtureCategory::TvUnit) > 0;
    let has_bed = count_cat(FixtureCategory::Bed) > 0;
    let has_wardrobe = count_cat(FixtureCategory::WardrobeOrCabinet) > 0;
    let has_stair = count_cat(FixtureCategory::Staircase) > 0;
    let has_elev = count_cat(FixtureCategory::Elevator) > 0;
    let has_wash = count_cat(FixtureCategory::WashingMachine) > 0;
    let greenery_cnt = count_cat(FixtureCategory::GreeneryOrCourt);
    let has_car = my_fixtures
        .iter()
        .any(|f| f.label.to_uppercase().contains("XE Ô TÔ") || f.label.to_uppercase().contains("GARAGE"));

    let sw = sp.bounds.max.x - sp.bounds.min.x;
    let sh = sp.bounds.max.y - sp.bounds.min.y;
    let min_dim = sw.min(sh);
    let max_dim = sw.max(sh);

    let at_left_edge = (sp.bounds.min.x - env_min_x).abs() <= 550.0;
    let at_right_edge = (env_max_x - sp.bounds.max.x).abs() <= 550.0;
    let at_bottom_edge = (sp.bounds.min.y - env_min_y).abs() <= 550.0;
    let at_top_edge = (env_max_y - sp.bounds.max.y).abs() <= 550.0;
    let at_any_outer_edge = at_left_edge || at_right_edge || at_bottom_edge || at_top_edge;

    let wide_gate = my_openings
        .iter()
        .any(|o| o.width_mm >= 2200.0 && matches!(o.opening_kind, OpeningKind::SlidingOrFoldingDoor | OpeningKind::DoubleSwingDoor));
    let small_door = my_openings
        .iter()
        .any(|o| o.width_mm <= 850.0 && o.opening_kind == OpeningKind::SingleSwingDoor);

    // -------------------------------------------------------------------------
    // MANDATORY CONFLICTING-EVIDENCE GUARD:
    // If a single region contains mutually-exclusive functional evidence (e.g. Bedroom + WC,
    // Sofa/Living + WC, Kitchen + WC, or two distinct conflicting room labels in Pass A),
    // NEVER silently pick a winner — return `"Vùng gộp / cần kiểm tra"` (`MergedNeedsReview`)!
    // -------------------------------------------------------------------------
    let ex_upper = if !blind_mode {
        sp.existing_name.as_deref().unwrap_or("").to_uppercase()
    } else {
        String::new()
    };
    let mut conflict_groups: Vec<(&'static str, String)> = Vec::new();
    let label_has_wc = ex_upper.contains("WC") || ex_upper.contains("VỆ SINH");
    let label_has_bed = ex_upper.contains("NGỦ");
    let label_has_living = ex_upper.contains("KHÁCH") || ex_upper.contains("ĐA NĂNG");
    let label_has_worship = ex_upper.contains("THỜ");
    let label_has_kitchen = ex_upper.contains("BẾP");
    let label_has_dressing = ex_upper.contains("THAY ĐỒ");
    let label_has_void = ex_upper.contains("THÔNG TẦNG") || ex_upper.contains("SÀN KÍNH");

    if has_toilet || label_has_wc {
        let mut detail = Vec::new();
        if has_toilet {
            detail.push("Bàn cầu/TBVS");
        }
        if label_has_wc {
            detail.push("nhãn WC");
        }
        conflict_groups.push(("WC / Vệ sinh", detail.join(" + ")));
    }
    if has_bed || label_has_bed {
        let mut detail = Vec::new();
        if has_bed {
            detail.push("Giường ngủ");
        }
        if label_has_bed {
            detail.push("nhãn P.Ngủ");
        }
        conflict_groups.push(("Phòng Ngủ", detail.join(" + ")));
    }
    if label_has_void && (has_bed || label_has_bed || has_sofa || label_has_living) {
        conflict_groups.push(("Thông tầng / Sàn kính", "nhãn Thông tầng/Sàn kính".into()));
    }
    // Pure-geometry blind merge-conflict rule 1: a Staircase swallowed into a habitable room
    // (Bedroom, Kitchen, Living, or WC) MUST flag `Vùng gộp / cần kiểm tra` EVEN WHEN ALL ROOM NAMES ARE STRIPPED!
    if has_stair
        && sp.area_m2 >= 10.0
        && (has_bed || has_cooktop || has_sink || has_dining || has_toilet || has_sofa || label_has_bed || label_has_kitchen || label_has_wc)
    {
        conflict_groups.push(("Ô cầu thang / Giao thông đứng", "Cầu thang bộ (hình học bậc thang)".into()));
    }
    if (has_sofa && !has_bed && !label_has_bed) || label_has_living {
        let mut detail = Vec::new();
        if has_sofa {
            detail.push("Bộ Sofa");
        }
        if label_has_living {
            detail.push("nhãn Khách/Đa năng");
        }
        conflict_groups.push(("Phòng Khách / Đa năng", detail.join(" + ")));
    }
    if label_has_worship {
        conflict_groups.push(("Phòng Thờ", "nhãn Phòng Thờ".into()));
    }
    // A sink without a cooktop inside a compact bathroom (< 8 m²) containing a toilet/shower is a
    // bathroom vanity lavabo, NOT a conflicting kitchen!
    let kitchen_conflict_evidence = has_cooktop
        || label_has_kitchen
        || (has_sink && !(sp.area_m2 < 8.0 && (has_toilet || has_shower)));
    if kitchen_conflict_evidence {
        let mut detail = Vec::new();
        if has_cooktop || has_sink {
            detail.push("Bếp/Chậu rửa bếp");
        }
        if label_has_kitchen {
            detail.push("nhãn Bếp");
        }
        conflict_groups.push(("Phòng Bếp", detail.join(" + ")));
    }
    if label_has_dressing && (has_toilet || label_has_wc || label_has_bed) {
        conflict_groups.push(("Phòng Thay đồ", "nhãn Thay đồ".into()));
    }
    // Pure-geometry blind merge-conflict rule 2: a wide sliding/folding door (>= 1800 mm)
    // completely engulfed INSIDE a single space (same space on both sides) proves a leaked interior/exterior boundary!
    let engulfed_wide_slider = my_openings.iter().find(|o| {
        o.width_mm >= 1800.0
            && o.opening_kind == OpeningKind::SlidingOrFoldingDoor
            && o.adjacent_space_ids.len() == 1
            && o.center.x > sp.bounds.min.x + 250.0
            && o.center.x < sp.bounds.max.x - 250.0
            && o.center.y > sp.bounds.min.y + 250.0
            && o.center.y < sp.bounds.max.y - 250.0
    });
    if let Some(op) = engulfed_wide_slider {
        conflict_groups.push((
            "Ranh vượt cửa lùa rộng (nghi gộp trong/ngoài)",
            format!("{} rộng {:.0} mm nằm lọt giữa một vùng duy nhất", op.opening_id, op.width_mm),
        ));
    }
    // Pure-geometry blind merge-conflict rule 3: large undivided multi-zone space (>= 20 m², span >= 6500 mm)
    // containing a Sofa cluster on one side AND >= 2 distinct non-sofa/non-TV fixtures clustered >= 2000 mm away
    // on the far half without a closed partition -> flag multi-function / needs review instead of forcing one label!
    if has_sofa && !has_bed && sp.area_m2 >= 20.0 && max_dim >= 6500.0 {
        if let Some(sofa) = my_fixtures.iter().find(|f| f.category == FixtureCategory::SofaSet) {
            let far_other_cnt = my_fixtures
                .iter()
                .filter(|f| {
                    !matches!(f.category, FixtureCategory::SofaSet | FixtureCategory::TvUnit)
                        && (f.center.x - sofa.center.x).hypot(f.center.y - sofa.center.y) >= 2000.0
                })
                .count();
            if far_other_cnt >= 2 {
                conflict_groups.push((
                    "Khu chức năng tách biệt thứ 2 (cụm vật dụng cách Sofa >= 2,0 m)",
                    format!("{far_other_cnt} cụm vật dụng ở nửa không gian đối diện không có tường ngăn kín"),
                ));
            }
        }
    }

    if conflict_groups.len() >= 2 {
        let summary: Vec<String> = conflict_groups
            .iter()
            .map(|(g, d)| format!("{g} ({d})"))
            .collect();
        sp.space_category = SpaceCategory::MergedNeedsReview;
        sp.proposed_function_code = "vung_gop_can_kiem_tra".into();
        sp.proposed_function = "Vùng gộp / cần kiểm tra".into();
        sp.confidence = 0.0;
        sp.conflict_evidences = summary.clone();
        sp.evidence = vec![format!(
            "Phát hiện bằng chứng công năng xung đột trong cùng một vùng ({:.2} m²): {}",
            sp.area_m2,
            summary.join(" VS ")
        )];
        sp.uncertainties.push(format!(
            "Vùng nghi bị gộp ranh giữa {} — không gán công năng đơn lẻ và loại khỏi khối lượng đã xác nhận.",
            summary.join(" & ")
        ));
        sp.needs_confirmation = true;
        sp.confirmation_status = "vùng_gộp_cần_kiểm_tra".into();
        return;
    }

    // 1. WC / Bathroom / Bath / Massage
    if has_toilet || has_shower || (has_lavabo && greenery_cnt < 2) {
        let is_bathtub_or_shower_only = has_shower && !has_toilet && !has_lavabo;
        let has_jacuzzi = my_fixtures
            .iter()
            .any(|f| f.category == FixtureCategory::ShowerOrBathtub && f.width_mm.max(f.depth_mm) >= 1100.0);
        if is_bathtub_or_shower_only {
            let (code, lbl) = if has_jacuzzi {
                ("massage", "Phòng tắm / Massage")
            } else {
                ("phong_tam", "Khu tắm đứng / Bath")
            };
            scores.push((
                code,
                lbl,
                SpaceCategory::Room,
                0.86,
                vec![format!("Có thiết bị tắm / bồn sục trong vùng {:.2} m²", sp.area_m2)],
            ));
        } else if has_lavabo && !has_toilet && !has_shower && sp.boundary_kind != SpaceBoundaryKind::WallEnclosed {
            scores.push((
                "khu_lavabo",
                "Khu vực Lavabo",
                SpaceCategory::FunctionalZone,
                0.80,
                vec!["Có chậu rửa mặt (lavabo) ở vùng bán mở / không có bàn cầu".into()],
            ));
        } else {
            let mut s: f64 = 0.0;
            let mut ev = Vec::new();
            if has_toilet {
                s += 0.68;
                ev.push("Có bàn cầu/thiết bị vệ sinh nhận diện hình học".into());
            }
            if has_lavabo {
                s += 0.28;
                ev.push("Có chậu rửa mặt (lavabo)".into());
            }
            if has_shower {
                s += 0.14;
                ev.push("Có vòi sen / khu tắm".into());
            }
            if sp.area_m2 <= 8.5 {
                s += 0.12;
                ev.push(format!("Diện tích gọn ({:.2} m²) phù hợp WC", sp.area_m2));
            }
            if small_door {
                s += 0.08;
                ev.push("Cửa đi mở quay hẹp (<=850 mm)".into());
            }
            scores.push(("wc", "Phòng vệ sinh (WC)", SpaceCategory::Room, s.min(0.96), ev));
        }
    }

    // 2. Kitchen / Dining
    if has_cooktop || has_sink || has_counter || has_dining {
        let is_kitchen = has_cooktop || has_sink || has_counter;
        let mut s: f64 = 0.0;
        let mut ev = Vec::new();
        if has_cooktop {
            s += 0.45;
            ev.push("Có bếp nấu (nhận diện vòng tròn bếp)".into());
        }
        if has_sink {
            s += 0.30;
            ev.push("Có chậu rửa bếp".into());
        }
        if has_counter {
            s += 0.15;
            ev.push("Có hệ tủ/quầy bếp liền kề".into());
        }
        if has_fridge {
            s += 0.10;
            ev.push("Có tủ lạnh kề quầy bếp".into());
        }
        if has_dining {
            s += 0.40;
            ev.push("Có bộ bàn ghế ăn".into());
        }
        let (code, lbl) = if is_kitchen && has_dining {
            ("bep_an", "Phòng Bếp & Phòng Ăn")
        } else if is_kitchen {
            ("bep", "Phòng Bếp")
        } else {
            ("phong_an", "Phòng Ăn")
        };
        let cat = if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision {
            SpaceCategory::FunctionalZone
        } else {
            SpaceCategory::Room
        };
        scores.push((code, lbl, cat, s.min(0.96), ev));
    }

    // 3. Living Room (require Sofa — a TV alone can belong to a Bedroom or Living Room, so do NOT misclassify TV-only rooms as Living Room!)
    if has_sofa {
        let mut s: f64 = 0.0;
        let mut ev = Vec::new();
        s += 0.65;
        ev.push("Có cụm ghế Sofa phòng khách".into());
        if has_tv {
            s += 0.18;
            ev.push("Có Tivi / kệ Tivi đối diện".into());
        }
        if wide_gate {
            s += 0.08;
            ev.push("Tiếp cận trực tiếp cửa chính rộng (>=2200 mm)".into());
        }
        let cat = if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision {
            SpaceCategory::FunctionalZone
        } else {
            SpaceCategory::Room
        };
        scores.push(("phong_khach", "Phòng Khách", cat, s.min(0.91), ev));
    }

    // 4. Bedroom
    if has_bed {
        let mut s: f64 = 0.72;
        let mut ev = vec!["Có giường ngủ nhận diện từ hình học".into()];
        if has_wardrobe {
            s += 0.16;
            ev.push("Có tủ quần áo trong phòng".into());
        }
        if has_tv {
            s += 0.06;
            ev.push("Có Tivi trong phòng ngủ".into());
        }
        scores.push(("phong_ngu", "Phòng Ngủ", SpaceCategory::Room, s.min(0.95), ev));
    }

    // 5. Stair Void vs Stair Hall (distinguish treads INSIDE the space vs a compact landing ADJACENT to stairs!)
    let adjacent_to_stair = !has_stair
        && elems.fixtures.iter().any(|f| {
            f.category == FixtureCategory::Staircase
                && box_expanded_intersects(&f.bounds, &sp.bounds, 260.0)
        });
    if has_stair || has_elev {
        let mut s: f64 = 0.0;
        let mut ev = Vec::new();
        if has_stair {
            s += 0.60;
            ev.push("Có cầu thang bộ (bậc thang nằm trực tiếp bên trong ranh vùng)".into());
        }
        if has_elev {
            s += 0.35;
            ev.push("Có hố thang máy".into());
        }
        if greenery_cnt > 0 {
            s += 0.05;
            ev.push("Kết hợp tiểu cảnh / thông tầng cạnh thang".into());
        }
        let is_compact_shaft = sp.area_m2 <= 9.5 && !has_dining && !has_sofa && !has_cooktop;
        if is_compact_shaft {
            scores.push((
                "o_thang",
                "Ô cầu thang",
                SpaceCategory::StairVoid,
                s.min(0.95),
                ev,
            ));
        } else {
            scores.push((
                "sanh_thang",
                "Sảnh tầng / Giao thông thang",
                SpaceCategory::FunctionalZone,
                s.min(0.95),
                ev,
            ));
        }
    } else if adjacent_to_stair
        && !has_bed
        && !has_sofa
        && !has_toilet
        && !has_shower
        && !has_cooktop
        && !has_sink
        && !has_wash
        && (1.5..=7.5).contains(&sp.area_m2)
        && (max_dim / min_dim.max(1.0)) < 2.2
        && my_openings.len() >= 2
    {
        scores.push((
            "sanh_thang",
            "Sảnh thang / Giao thông tầng",
            SpaceCategory::FunctionalZone,
            0.78,
            vec![format!(
                "Vùng giao thông gọn ({:.2} m², tỷ lệ cạnh {:.2}) tiếp giáp trực tiếp cầu thang và kết nối {} cửa phòng",
                sp.area_m2,
                max_dim / min_dim.max(1.0),
                my_openings.len()
            )],
        ));
    } else if !has_stair
        && !has_bed
        && !has_sofa
        && !has_toilet
        && !has_shower
        && !has_cooktop
        && !has_sink
        && !has_dining
        && !has_wash
        && (850.0..=1850.0).contains(&min_dim)
        && (max_dim / min_dim.max(1.0)) >= 2.1
        && my_openings.len() >= 2
        && !at_any_outer_edge
    {
        // P1.1: Distinguish horizontal corridor (`hanh_lang`) from stair hall (`sanh_thang`)!
        scores.push((
            "hanh_lang",
            "Hành lang / Giao thông ngang",
            SpaceCategory::FunctionalZone,
            0.74,
            vec![format!(
                "Dải giao thông nội bộ kéo dài ({:.0}x{:.0} mm, tỷ lệ {:.2}) kết nối {} cửa phòng, không đồng nhất với sảnh thang",
                max_dim,
                min_dim,
                max_dim / min_dim.max(1.0),
                my_openings.len()
            )],
        ));
    }

    // 6. Laundry / Utility
    if has_wash && !has_toilet && !has_cooktop {
        scores.push((
            "giat_phoi",
            "Khu Giặt phơi / Máy giặt",
            SpaceCategory::Room,
            0.84,
            vec!["Có máy giặt nhận diện hình học".into()],
        ));
    }

    // 7. Garage / Vehicle Bay (semi-open or perimeter bay with vehicle footprint!)
    if has_car {
        scores.push((
            "garage",
            "Garage / Sân để xe",
            SpaceCategory::FunctionalZone,
            0.86,
            vec!["Có hình học xe ô tô trong khoang bán mở tiếp giáp cửa chính/cửa cuốn".into()],
        ));
    }

    // 8. Balcony / Exterior Strip / Courtyard / Garden (NO interior furniture)
    let has_interior_furn =
        has_sofa || has_bed || has_cooktop || has_sink || has_dining || has_stair || has_toilet || has_car;
    if !has_interior_furn && at_any_outer_edge {
        if greenery_cnt >= 3 {
            scores.push((
                "san_vuon",
                "Sân vườn / Tiểu cảnh ngoài trời",
                SpaceCategory::BalconyTerrace,
                0.86,
                vec![format!("Vùng ngoài trời có {greenery_cnt} cụm cây xanh")],
            ));
        } else if min_dim <= 1250.0 && max_dim >= 2000.0 && (at_bottom_edge || at_top_edge || at_right_edge) {
            let mut ev = vec![format!(
                "Dải hẹp ngoài biên công trình ({:.0}x{:.0} mm) — đặc trưng ban công/lô gia",
                max_dim, min_dim
            )];
            if greenery_cnt > 0 {
                ev.push(format!("Có {greenery_cnt} cụm cây xanh ban công"));
            }
            scores.push((
                "ban_cong",
                "Ban công / Lô gia",
                SpaceCategory::BalconyTerrace,
                0.72,
                ev,
            ));
        } else if at_left_edge && (greenery_cnt >= 2 || (wide_gate && sp.area_m2 >= 3.0)) {
            let mut s: f64 = 0.52;
            let mut ev = vec!["Nằm ở biên ngoài công trình, không có nội thất trong nhà".into()];
            if greenery_cnt >= 2 {
                s += 0.32;
                ev.push(format!("Có {greenery_cnt} cụm cây xanh / tiểu cảnh"));
            }
            if wide_gate {
                s += 0.25;
                ev.push("Tiếp giáp cửa rộng (>=2200 mm)".into());
            }
            // On an upper floor (Lầu 1+, Level 2+, Mezzanine), an exterior perimeter zone adjacent
            // to a wide door is a balcony/terrace (`ban_cong`), never a ground yard (`san_ngoai_troi`).
            if is_upper_floor_label(floor_label) {
                scores.push((
                    "ban_cong",
                    "Ban công / Lô gia",
                    SpaceCategory::BalconyTerrace,
                    s.min(0.88),
                    ev,
                ));
            } else {
                // Never guess front vs rear yard (`san_truoc` vs `san_sau`) when street/entrance direction is unknown!
                scores.push((
                    "san_ngoai_troi",
                    "Sân ngoài trời / Khoảng thông thoáng",
                    SpaceCategory::BalconyTerrace,
                    s.min(0.88),
                    ev,
                ));
            }
        } else if at_right_edge && (wide_gate || greenery_cnt >= 2) {
            let mut s: f64 = 0.50;
            let mut ev = vec![
                "Nằm ở biên ngoài công trình, không có nội thất trong nhà (chưa khẳng định mặt tiền/mặt sau khi chưa có chứng cứ đường/mặt đứng)".into(),
            ];
            if wide_gate {
                s += 0.28;
                ev.push("Tiếp giáp cửa đi rộng (>=2200 mm)".into());
            }
            if greenery_cnt > 0 {
                s += 0.14;
                ev.push(format!("Có {greenery_cnt} cụm cây xanh"));
            }
            scores.push((
                "ban_cong",
                "Ban công / Lô gia",
                SpaceCategory::BalconyTerrace,
                s.min(0.88),
                ev,
            ));
        }
    }

    // Pass A ONLY: boost with explicit drawing text label if present
    if !blind_mode {
        if let Some(ex) = &sp.existing_name {
            let eu = ex.to_uppercase();
            let mapped: Option<(&'static str, &'static str, SpaceCategory)> = if eu.contains("KHÁCH") {
                Some(("phong_khach", "Phòng Khách", SpaceCategory::Room))
            } else if eu.contains("ĐA NĂNG") {
                Some(("phong_da_nang", "Phòng Đa năng", SpaceCategory::Room))
            } else if eu.contains("THỜ") {
                Some(("phong_tho", "Phòng Thờ", SpaceCategory::Room))
            } else if eu.contains("BẾP") && contains_vi_token(&eu, "ĂN") {
                Some(("bep_an", "Phòng Bếp & Phòng Ăn", SpaceCategory::Room))
            } else if eu.contains("BẾP") {
                Some(("bep", "Phòng Bếp", SpaceCategory::Room))
            } else if contains_vi_token(&eu, "ĂN") {
                Some(("phong_an", "Phòng Ăn", SpaceCategory::Room))
            } else if eu.contains("WC") || eu.contains("VỆ SINH") {
                Some(("wc", "Phòng vệ sinh (WC)", SpaceCategory::Room))
            } else if eu.contains("MASSAGE") {
                Some(("massage", "Phòng Massage / Tắm", SpaceCategory::Room))
            } else if eu.contains("BATH") {
                Some(("phong_tam", "Khu tắm đứng (Bath)", SpaceCategory::Room))
            } else if eu.contains("THAY ĐỒ") {
                Some(("thay_do", "Phòng Thay đồ", SpaceCategory::Room))
            } else if eu.contains("MÁY GIẶT") || eu.contains("GIẶT") {
                Some(("giat_phoi", "Khu Giặt phơi / Máy giặt", SpaceCategory::Room))
            } else if eu.contains("NGỦ") {
                Some(("phong_ngu", "Phòng Ngủ", SpaceCategory::Room))
            } else if eu.contains("GARAGE") {
                Some(("garage", "Garage / Sân để xe", SpaceCategory::FunctionalZone))
            } else if eu.contains("HÀNH LANG") || eu.contains("HANH LANG") || eu.contains("CORRIDOR") {
                Some(("hanh_lang", "Hành lang", SpaceCategory::FunctionalZone))
            } else if eu.contains("SẢNH THANG") || eu.contains("SẢNH") {
                Some(("sanh_thang", "Sảnh tầng / Giao thông thang", SpaceCategory::FunctionalZone))
            } else if eu.contains("GIẾNG TRỜI") || eu.contains("GIENG TROI") || eu.contains("Ô LẤY SÁNG") {
                Some(("gieng_troi", "Giếng trời", SpaceCategory::SkylightVoid))
            } else if eu.contains("MÁI KÍNH") || eu.contains("MAI KINH") {
                Some(("mai_kinh", "Mái kính", SpaceCategory::GlassRoof))
            } else if eu.contains("KHOẢNG TRỐNG") || eu.contains("KHOANG TRONG") || eu.contains("Ô TRỐNG") || eu.contains("VƯỜN KHÔ") {
                Some(("khoang_trong", "Khoảng trống", SpaceCategory::OpenVoid))
            } else if eu.contains("THÔNG TẦNG") || eu.contains("THONG TANG") || eu.contains("SÀN KÍNH") {
                Some(("thong_tang", "Thông tầng", SpaceCategory::Void))
            } else if eu.contains("CẦU THANG") || eu.contains("Ô THANG") {
                Some(("o_thang", "Ô cầu thang", SpaceCategory::StairVoid))
            } else if eu.contains("BAN CÔNG") || eu.contains("LÔ GIA") || eu.contains("LOGIA") {
                Some(("ban_cong", "Ban công / Lô gia", SpaceCategory::BalconyTerrace))
            } else if eu.contains("SÂN VƯỜN") {
                Some(("san_vuon", "Sân vườn", SpaceCategory::BalconyTerrace))
            } else if eu.contains("SÂN TRƯỚC") {
                Some(("san_truoc", "Sân trước", SpaceCategory::BalconyTerrace))
            } else if eu.contains("SÂN SAU") {
                Some(("san_sau", "Sân sau", SpaceCategory::BalconyTerrace))
            } else if eu.contains("SÂN THƯỢNG") || eu.contains("SÂN PHƠI") {
                Some(("san_thuong", "Sân thượng / Sân phơi", SpaceCategory::BalconyTerrace))
            } else if eu.contains("KHO") {
                Some(("kho", "Phòng Kho", SpaceCategory::Room))
            } else {
                None
            };
            if let Some((code, lbl, cat)) = mapped {
                if let Some(entry) = scores.iter_mut().find(|e| e.0 == code) {
                    entry.3 = (entry.3 + 0.18).min(0.99);
                    entry
                        .4
                        .push(format!("Khớp nhãn chữ trực tiếp trên bản vẽ: '{ex}'"));
                } else {
                    scores.push((
                        code,
                        lbl,
                        cat,
                        0.96,
                        vec![format!("Nhãn chữ trực tiếp trên bản vẽ: '{ex}'")],
                    ));
                }
            }
        }
    }

    // Pick highest-scoring function if >= 0.45 threshold; else explicitly abstain ("Chưa xác định")!
    scores.sort_by(|a, b| b.3.total_cmp(&a.3));
    if let Some((code, lbl, cat, conf, ev)) = scores.first() {
        if *conf >= 0.45 {
            sp.proposed_function_code = (*code).to_string();
            sp.proposed_function = (*lbl).to_string();
            sp.space_category = match sp.boundary_kind {
                SpaceBoundaryKind::OpenPlanBaySubdivision | SpaceBoundaryKind::SemiOpenBoundary
                    if *cat == SpaceCategory::Room =>
                {
                    SpaceCategory::FunctionalZone
                }
                _ => *cat,
            };
            sp.confidence = (*conf * 100.0).round() / 100.0;
            sp.evidence = ev.clone();
            if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision {
                sp.uncertainties.push(
                    "Ranh không gian mở (chia theo lưới trục cột, không có tường ngăn thực) — ước lượng, không tính vào KL đã xác nhận."
                        .into(),
                );
                sp.needs_confirmation = true;
            } else if sp.boundary_kind == SpaceBoundaryKind::SemiOpenBoundary {
                sp.uncertainties.push(
                    "Ranh bán mở (khép dây cung biên ngoài tại cạnh hở) — ước lượng, không tính vào KL đã xác nhận."
                        .into(),
                );
                sp.needs_confirmation = true;
            } else if blind_mode {
                sp.uncertainties.push(
                    "Công năng suy luận ở chế độ ẩn tên phòng (Pass B) — chưa tự ghi vào DWG khi chưa duyệt."
                        .into(),
                );
                sp.needs_confirmation = true;
            } else if sp.measurement_kind == MeasurementKind::GridEstimate {
                let res_note = sp
                    .grid_cell_mm
                    .map(|g| format!("lưới {g:.0}mm"))
                    .unwrap_or_else(|| "lưới chưa có độ phân giải".into());
                sp.uncertainties.push(format!(
                    "Biên phân khu trích xuất từ {res_note} (grid_estimate) — chưa phải đo vector trực tiếp mặt tường thực; cần KTS xác nhận ranh phòng."
                ));
                sp.needs_confirmation = true;
            } else {
                sp.needs_confirmation = *conf < 0.85;
            }
            sp.confirmation_status = if sp.needs_confirmation {
                "chờ_xác_nhận".into()
            } else {
                "đủ_bằng_chứng_sơ_bộ".into()
            };
            return;
        }
    }

    // Abstention when evidence is missing/insufficient (still distinguish exterior strip / open bay taxonomy!)
    sp.space_category = if sp.boundary_kind != SpaceBoundaryKind::WallEnclosed {
        SpaceCategory::FunctionalZone
    } else if at_any_outer_edge && min_dim <= 1250.0 && max_dim >= 2000.0 {
        SpaceCategory::BalconyTerrace
    } else {
        SpaceCategory::Room
    };
    sp.proposed_function_code = "chua_xac_dinh".into();
    sp.proposed_function = "Chưa xác định".into();
    sp.confidence = 0.0;
    sp.evidence = vec!["Thiếu vật dụng/thiết bị đặc trưng và nhãn định danh trong vùng phòng.".into()];
    sp.uncertainties
        .push("Không đủ bằng chứng nhận diện công năng — giữ trạng thái Chưa xác định.".into());
    sp.needs_confirmation = true;
    sp.confirmation_status = "chưa_xác_định".into();
}

fn find_paired_column_lines(
    columns: &[crate::model::RecognizedColumn],
    by_x: bool,
) -> Vec<f64> {
    let mut vals: Vec<f64> = columns
        .iter()
        .map(|c| if by_x { c.center.x } else { c.center.y })
        .collect();
    vals.sort_by(|a, b| a.total_cmp(b));
    let mut lines = Vec::new();
    let mut i = 0;
    while i < vals.len() {
        let mut j = i + 1;
        let mut sum = vals[i];
        while j < vals.len() && (vals[j] - vals[i]).abs() <= 250.0 {
            sum += vals[j];
            j += 1;
        }
        let count = j - i;
        if count >= 2 {
            lines.push(sum / count as f64);
        }
        i = j;
    }
    lines
}

fn snap_x_to_nearest_wall_or_col(
    cx: f64,
    min_x: f64,
    max_x: f64,
    elems: &ExtractedElements,
) -> f64 {
    let mut best_x = cx;
    let mut best_d = f64::INFINITY;
    for c in &elems.columns {
        if c.center.x >= min_x - 250.0 && c.center.x <= max_x + 250.0 {
            let d = (c.center.x - cx).abs();
            if d < best_d {
                best_d = d;
                best_x = c.center.x;
            }
        }
    }
    for w in &elems.walls {
        let wdx = w.bounds.max.x - w.bounds.min.x;
        let wdy = w.bounds.max.y - w.bounds.min.y;
        if wdx <= 420.0 && wdy >= wdx {
            let wx = 0.5 * (w.bounds.min.x + w.bounds.max.x);
            if wx >= min_x - 250.0 && wx <= max_x + 250.0 {
                let d = (wx - cx).abs();
                if d < best_d {
                    best_d = d;
                    best_x = wx;
                }
            }
        }
    }
    best_x
}

fn snap_y_to_nearest_wall_or_col(
    cy: f64,
    min_y: f64,
    max_y: f64,
    elems: &ExtractedElements,
) -> f64 {
    let mut best_y = cy;
    let mut best_d = f64::INFINITY;
    for c in &elems.columns {
        if c.center.y >= min_y - 250.0 && c.center.y <= max_y + 250.0 {
            let d = (c.center.y - cy).abs();
            if d < best_d {
                best_d = d;
                best_y = c.center.y;
            }
        }
    }
    for w in &elems.walls {
        let wdx = w.bounds.max.x - w.bounds.min.x;
        let wdy = w.bounds.max.y - w.bounds.min.y;
        if wdy <= 420.0 && wdx >= wdy {
            let wy = 0.5 * (w.bounds.min.y + w.bounds.max.y);
            if wy >= min_y - 250.0 && wy <= max_y + 250.0 {
                let d = (wy - cy).abs();
                if d < best_d {
                    best_d = d;
                    best_y = wy;
                }
            }
        }
    }
    best_y
}

fn box_expanded_intersects(a: &BoundingBox3D, b: &BoundingBox3D, pad: f64) -> bool {
    a.min.x - pad <= b.max.x
        && a.max.x + pad >= b.min.x
        && a.min.y - pad <= b.max.y
        && a.max.y + pad >= b.min.y
}

/// Trace exact CCW outer boundary polygon and any CW interior hole polygons directly from a
/// 4-connected set of grid cells. Simplifies collinear grid-aligned vertices with exact integer
/// arithmetic (ZERO area or perimeter distortion!).
/// Returns `(outer_polygon, interior_holes, net_shoelace_area_m2, total_perimeter_m)`.
#[allow(clippy::too_many_arguments)]
fn trace_cell_boundary_polygons(
    cells: &[(usize, usize)],
    cell_to_space: &[usize],
    nx: usize,
    ny: usize,
    my_id: usize,
    x0: f64,
    y0: f64,
    cell_mm: f64,
) -> (Vec<Point3D>, Vec<Vec<Point3D>>, f64, f64) {
    // Directed unit boundary edges on integer corner grid (vx, vy) in [0..=nx] x [0..=ny].
    // Interior cell always lies strictly to the LEFT of every directed edge!
    // Direction encoding: 0 = East (+x), 1 = North (+y), 2 = West (-x), 3 = South (-y).
    let mut edges: Vec<((usize, usize), (usize, usize), u8)> = Vec::new();
    let is_mine = |gx: isize, gy: isize| -> bool {
        gx >= 0
            && gy >= 0
            && (gx as usize) < nx
            && (gy as usize) < ny
            && cell_to_space[(gy as usize) * nx + (gx as usize)] == my_id
    };

    for &(gx, gy) in cells {
        let ix = gx as isize;
        let iy = gy as isize;
        if !is_mine(ix, iy - 1) {
            edges.push(((gx, gy), (gx + 1, gy), 0));
        }
        if !is_mine(ix + 1, iy) {
            edges.push(((gx + 1, gy), (gx + 1, gy + 1), 1));
        }
        if !is_mine(ix, iy + 1) {
            edges.push(((gx + 1, gy + 1), (gx, gy + 1), 2));
        }
        if !is_mine(ix - 1, iy) {
            edges.push(((gx, gy + 1), (gx, gy), 3));
        }
    }

    let mut outgoing: std::collections::HashMap<(usize, usize), Vec<usize>> =
        std::collections::HashMap::new();
    for (idx, &(start, _, _)) in edges.iter().enumerate() {
        outgoing.entry(start).or_default().push(idx);
    }

    let mut used = vec![false; edges.len()];
    let mut raw_loops: Vec<Vec<(usize, usize)>> = Vec::new();

    for start_idx in 0..edges.len() {
        if used[start_idx] {
            continue;
        }
        let mut loop_pts: Vec<(usize, usize)> = Vec::new();
        let mut cur_idx = start_idx;
        let start_v = edges[start_idx].0;
        loop {
            used[cur_idx] = true;
            let (u, v, in_dir) = edges[cur_idx];
            loop_pts.push(u);
            if v == start_v {
                break;
            }
            // Pick unused outgoing edge from `v` preferring sharpest RIGHT turn `(in_dir + 3) % 4`
            // (keeps interior to the left and prevents figure-8 self-crossings at 4-valent corners!)
            let Some(cands) = outgoing.get(&v) else {
                break;
            };
            let pref = [(in_dir + 3) % 4, in_dir, (in_dir + 1) % 4, (in_dir + 2) % 4];
            let mut next_edge = None;
            for pdir in pref {
                if let Some(&eidx) = cands.iter().find(|&&ei| !used[ei] && edges[ei].2 == pdir) {
                    next_edge = Some(eidx);
                    break;
                }
            }
            match next_edge {
                Some(ne) => cur_idx = ne,
                None => break,
            }
        }
        if loop_pts.len() >= 4 {
            // Simplify strictly collinear grid points (exact integer arithmetic — ZERO area distortion!)
            let mut simp: Vec<(usize, usize)> = Vec::with_capacity(loop_pts.len());
            let m = loop_pts.len();
            for k in 0..m {
                let prev = loop_pts[(k + m - 1) % m];
                let cur = loop_pts[k];
                let next = loop_pts[(k + 1) % m];
                let dx1 = cur.0 as isize - prev.0 as isize;
                let dy1 = cur.1 as isize - prev.1 as isize;
                let dx2 = next.0 as isize - cur.0 as isize;
                let dy2 = next.1 as isize - cur.1 as isize;
                if dx1 * dy2 != dy1 * dx2 {
                    simp.push(cur);
                }
            }
            if simp.len() >= 3 {
                raw_loops.push(simp);
            }
        }
    }

    let mut outer_poly: Vec<Point3D> = Vec::new();
    let mut best_outer_area = 0.0_f64;
    let mut holes: Vec<Vec<Point3D>> = Vec::new();
    let mut total_signed_area_m2 = 0.0_f64;
    let mut total_perim_m = 0.0_f64;

    for lp in raw_loops {
        let pts: Vec<Point3D> = lp
            .into_iter()
            .map(|(vx, vy)| Point3D::xy(x0 + (vx as f64) * cell_mm, y0 + (vy as f64) * cell_mm))
            .collect();
        let sa = polygon_signed_area_m2(&pts);
        let pm = polygon_perimeter_m(&pts);
        total_signed_area_m2 += sa;
        total_perim_m += pm;
        if sa > 0.0 {
            if sa > best_outer_area {
                best_outer_area = sa;
                outer_poly = pts;
            }
        } else if sa < -1e-6 {
            holes.push(pts);
        }
    }

    // Fallback safety (should never trigger on valid 4-connected cell sets)
    if outer_poly.len() < 3 {
        let cell_area = (cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
        return (vec![], vec![], cell_area, total_perim_m);
    }

    (outer_poly, holes, total_signed_area_m2.max(0.0), total_perim_m)
}

pub fn polygon_signed_area_m2(pts: &[Point3D]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum / 1_000_000.0
}

pub fn polygon_perimeter_m(pts: &[Point3D]) -> f64 {
    let n = pts.len();
    if n < 2 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += (b.x - a.x).hypot(b.y - a.y);
    }
    sum / 1000.0
}

/// Check whole-word Vietnamese token match (prevents `"ĐA NĂNG"` from matching `"ĂN"`!).
fn contains_vi_token(haystack: &str, token: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(token) {
        let abs = start + pos;
        let end = abs + token.len();
        let before_ok = haystack[..abs]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphabetic());
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphabetic());
        if before_ok && after_ok {
            return true;
        }
        start = abs + token.len();
    }
    false
}

/// Deterministic 64-bit FNV-1a checksum of rounded boundary polygon + interior holes (1 mm quantization)
/// so geometry edits automatically invalidate prior manual approvals referencing an older `boundary_hash`.
fn compute_boundary_hash(outer: &[Point3D], holes: &[Vec<Point3D>]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed_i64 = |v: i64| {
        for b in v.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed_i64(outer.len() as i64);
    for p in outer {
        feed_i64(p.x.round() as i64);
        feed_i64(p.y.round() as i64);
    }
    feed_i64(holes.len() as i64);
    for hole in holes {
        feed_i64(hole.len() as i64);
        for p in hole {
            feed_i64(p.x.round() as i64);
            feed_i64(p.y.round() as i64);
        }
    }
    format!("{h:016x}")
}

/// P0.3: Extract a specific numbered room code (e.g. `"WC 03"`, `"WC03"`, `"WC 04"`, `"WC 05"`,
/// `"P.NGỦ CON 1"`, `"P.NGỦ ÔNG BÀ"`, `"PN1"`, `"P.01"`) so rooms sharing the same functional class
/// (`wc`, `phong_ngu`) are never conflated across JSON, CAD Tables, Excel, or dossier reconciliation.
pub fn extract_specific_room_code(existing_name: Option<&str>) -> Option<String> {
    let raw = existing_name?.trim();
    if raw.is_empty() {
        return None;
    }
    for segment in raw.split('/') {
        let s = segment.trim();
        let su = s.to_uppercase();
        // Match numbered WC tokens: "WC 03", "WC03", "WC-04", "WC 5", "VS 02"
        if su.starts_with("WC") || su.starts_with("VS") {
            let rest = su[2..].trim_start_matches([' ', '-', '.']);
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()) && rest.chars().any(|c| c.is_ascii_digit()) {
                return Some(s.to_string());
            }
        }
        // Match explicit numbered bedroom / room tokens: "P.NGỦ 1", "P,NGỦ CON 1", "PN1", "P.01"
        if (su.contains("NGỦ") || su.contains("NGU") || su.starts_with("PN") || su.starts_with("P."))
            && s.chars().count() <= 24
            && (s.chars().any(|c| c.is_ascii_digit()) || su.contains("MASTER") || su.contains("ÔNG BÀ") || su.contains("GIA NHÂN"))
        {
            return Some(s.to_string());
        }
    }
    None
}

/// P0.3: Audit recognized spaces for three topological defects:
/// 1) False-split rooms (adjacent spaces separated only by a non-structural thin line / no masonry wall / no door,
///    or sharing an identical numbered room code across a spurious divider);
/// 2) Merged multi-function spaces (`MergedNeedsReview`);
/// 3) Overlapping space polygons (`overlap_area_m2 > 0.02 m²`).
pub fn audit_space_topology(
    spaces: &[RecognizedSpace],
    elems: &ExtractedElements,
) -> SpaceTopologyAudit {
    let mut audit = SpaceTopologyAudit {
        excluded_non_boundary_handles: elems.excluded_non_boundary_handles.clone(),
        healed_wall_gaps_count: elems.healed_wall_gaps_count,
        ..Default::default()
    };

    for sp in spaces {
        if sp.space_category == SpaceCategory::MergedNeedsReview
            || sp.proposed_function_code == "vung_gop_can_kiem_tra"
        {
            audit.merged_space_ids.push(sp.space_id.clone());
        }
    }

    for i in 0..spaces.len() {
        for j in (i + 1)..spaces.len() {
            let a = &spaces[i];
            let b = &spaces[j];

            // 1. Overlapping polygon check (exact 2D point-in-polygon grid sampling inside bbox intersection)
            let ix_min = a.bounds.min.x.max(b.bounds.min.x);
            let ix_max = a.bounds.max.x.min(b.bounds.max.x);
            let iy_min = a.bounds.min.y.max(b.bounds.min.y);
            let iy_max = a.bounds.max.y.min(b.bounds.max.y);
            if ix_max > ix_min + 20.0 && iy_max > iy_min + 20.0 {
                let steps = 12usize;
                let dx = (ix_max - ix_min) / (steps as f64);
                let dy = (iy_max - iy_min) / (steps as f64);
                let cell_area_m2 = (dx * dy) / 1_000_000.0;
                let mut hits = 0usize;
                for gx in 0..steps {
                    for gy in 0..steps {
                        let pt = Point3D::xy(
                            ix_min + (gx as f64 + 0.5) * dx,
                            iy_min + (gy as f64 + 0.5) * dy,
                        );
                        let in_a = crate::rough_doors_levels::point_in_polygon_2d(pt, &a.boundary_polygon)
                            && !a.boundary_holes.iter().any(|h| crate::rough_doors_levels::point_in_polygon_2d(pt, h));
                        let in_b = crate::rough_doors_levels::point_in_polygon_2d(pt, &b.boundary_polygon)
                            && !b.boundary_holes.iter().any(|h| crate::rough_doors_levels::point_in_polygon_2d(pt, h));
                        if in_a && in_b {
                            hits += 1;
                        }
                    }
                }
                let overlap_m2 = (hits as f64) * cell_area_m2;
                if overlap_m2 > 0.02 {
                    audit.overlapping_polygon_pairs.push(format!(
                        "{} ∩ {} (chồng lấn ~{:.2} m²)",
                        a.space_id, b.space_id, overlap_m2
                    ));
                }
            }

            // 2. Suspected false-split check: adjacent spaces separated by <= 120 mm along a substantial shared interface
            //    with ZERO masonry walls (`elems.walls`) and ZERO openings along their interface (typical single thin/section line split!),
            //    OR sharing identical numbered room_code!
            let shared_x_ov = a.bounds.max.x.min(b.bounds.max.x) - a.bounds.min.x.max(b.bounds.min.x);
            let shared_y_ov = a.bounds.max.y.min(b.bounds.max.y) - a.bounds.min.y.max(b.bounds.min.y);
            let gap_x = (a.bounds.min.x - b.bounds.max.x).max(b.bounds.min.x - a.bounds.max.x);
            let gap_y = (a.bounds.min.y - b.bounds.max.y).max(b.bounds.min.y - a.bounds.max.y);

            let interface_bb = if gap_x <= 120.0 && gap_x >= -60.0 && shared_y_ov >= 900.0 {
                let mid_x = 0.5 * (a.bounds.max.x.min(b.bounds.max.x) + a.bounds.min.x.max(b.bounds.min.x));
                Some(BoundingBox3D {
                    min: Point3D::xy(mid_x - 120.0, a.bounds.min.y.max(b.bounds.min.y)),
                    max: Point3D::xy(mid_x + 120.0, a.bounds.max.y.min(b.bounds.max.y)),
                })
            } else if gap_y <= 120.0 && gap_y >= -60.0 && shared_x_ov >= 900.0 {
                let mid_y = 0.5 * (a.bounds.max.y.min(b.bounds.max.y) + a.bounds.min.y.max(b.bounds.min.y));
                Some(BoundingBox3D {
                    min: Point3D::xy(a.bounds.min.x.max(b.bounds.min.x), mid_y - 120.0),
                    max: Point3D::xy(a.bounds.max.x.min(b.bounds.max.x), mid_y + 120.0),
                })
            } else {
                None
            };

            if let Some(ibb) = interface_bb {
                // Skip open-plan column bay subdivisions (already explicitly flagged as `OpenPlanBaySubdivision`)
                if a.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision
                    || b.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision
                {
                    continue;
                }
                let has_wall_between = elems.walls.iter().any(|w| w.bounds.intersects_2d(&ibb));
                let has_opening_between = elems.openings.iter().any(|o| o.bounds.intersects_2d(&ibb));
                let has_thin_between = elems.thin_partition_segments.iter().any(|&(p1, p2)| {
                    BoundingBox3D::from_points(&[p1, p2]).is_some_and(|sbb| sbb.intersects_2d(&ibb))
                });
                let same_code = a.room_code.is_some() && a.room_code == b.room_code;
                if same_code || (!has_wall_between && !has_opening_between && has_thin_between) {
                    let reason = if same_code {
                        format!(
                            "cùng mã phòng '{}' bị tách đôi",
                            a.room_code.as_deref().unwrap_or("")
                        )
                    } else {
                        "ngăn bởi nét đơn mảnh không có tường đôi hoặc cửa".into()
                    };
                    audit.suspected_false_split_pairs.push(format!(
                        "{} + {} ({reason})",
                        a.space_id, b.space_id
                    ));
                }
            }
        }
    }

    audit
}

/// P1.1 Summary returned by `rebuild_spatial_topology` after wall move, hole edit, or room split/merge.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct TopologyRebuildAudit {
    pub spaces_recomputed: usize,
    pub invalidated_space_ids: Vec<String>,
    pub stale_links_cleared: usize,
    pub orphan_opening_ids: Vec<String>,
    pub exterior_single_room_opening_ids: Vec<String>,
    pub out_of_space_fixture_ids: Vec<String>,
    pub duplicate_opening_links_prevented: usize,
    pub duplicate_fixture_links_prevented: usize,
}

fn point_in_space_with_holes(pt: Point3D, sp: &RecognizedSpace) -> bool {
    if sp.boundary_polygon.len() < 3 || !point_in_polygon_2d(pt, &sp.boundary_polygon) {
        return false;
    }
    !sp.boundary_holes
        .iter()
        .any(|h| h.len() >= 3 && point_in_polygon_2d(pt, h))
}

fn point_to_ring_dist_mm(pt: Point3D, ring: &[Point3D]) -> f64 {
    let n = ring.len();
    if n < 2 {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let l2 = dx * dx + dy * dy;
        let d = if l2 <= 1e-12 {
            (pt.x - a.x).hypot(pt.y - a.y)
        } else {
            let t = (((pt.x - a.x) * dx + (pt.y - a.y) * dy) / l2).clamp(0.0, 1.0);
            (pt.x - (a.x + t * dx)).hypot(pt.y - (a.y + t * dy))
        };
        if d < best {
            best = d;
        }
    }
    best
}

/// P1.1 First-class Rust spatial topology rebuild:
/// When a wall moves, a hole/notch is edited, or a room is split/merged:
/// - Recomputes every space's exact shoelace `area_m2`, `polygon_area_m2`, `perimeter_m`, `bounds`,
///   `boundary_hash`, and `space_boundary_kind`.
/// - Detects changed polygons (`old_hash != new_hash`), invalidates stale `stable_target_id`s,
///   and purges ALL stale room/wall/opening/fixture links before rebuilding from scratch!
/// - Ensures each fixture belongs to AT MOST ONE space (zero duplicate fixture counting!),
///   each opening links cleanly to 1 room (exterior door) or 2 rooms (interior door) with zero
///   duplicate links, and rebuilds `autocad_tables` so room & door schedules stay 100% in sync!
pub fn rebuild_spatial_topology(report: &mut crate::model::RecognitionReport) -> TopologyRebuildAudit {
    let mut audit = TopologyRebuildAudit::default();

    // 1. Recompute areas, perimeters, bounds, hashes & detect invalidated spaces
    for sp in &mut report.spaces {
        audit.spaces_recomputed += 1;
        audit.stale_links_cleared += sp.contained_fixture_ids.len()
            + sp.adjacent_opening_ids.len()
            + sp.adjacent_space_ids.len();
        sp.contained_fixture_ids.clear();
        sp.adjacent_opening_ids.clear();
        sp.adjacent_space_ids.clear();

        if sp.boundary_polygon.len() >= 3 {
            let mut net_area = polygon_signed_area_m2(&sp.boundary_polygon).abs();
            let mut perim = polygon_perimeter_m(&sp.boundary_polygon);
            for hole in &sp.boundary_holes {
                if hole.len() >= 3 {
                    net_area = (net_area - polygon_signed_area_m2(hole).abs()).max(0.0);
                    perim += polygon_perimeter_m(hole);
                }
            }
            if let Some(bb) = BoundingBox3D::from_points(&sp.boundary_polygon) {
                sp.bounds = bb;
            }
            sp.polygon_area_m2 = (net_area * 10000.0).round() / 10000.0;
            sp.area_m2 = (net_area * 100.0).round() / 100.0;
            sp.perimeter_m = (perim * 100.0).round() / 100.0;

            let new_hash = compute_boundary_hash(&sp.boundary_polygon, &sp.boundary_holes);
            if !sp.boundary_hash.is_empty() && sp.boundary_hash != new_hash {
                audit.invalidated_space_ids.push(sp.space_id.clone());
                // Do NOT retain a stale StableTargetId bound to the pre-edit boundary_hash!
                sp.stable_target_id = None;
                sp.needs_confirmation = true;
                sp.confirmation_status = "chờ_xác_nhận".into();
            }
            sp.boundary_hash = new_hash;
        }
        sp.space_boundary_kind = classify_space_boundary_kind(sp);
    }

    // 2. Rebuild fixture -> single space ownership (strictly inside polygon minus holes; ZERO duplicates!)
    for fix in &mut report.fixtures {
        fix.space_id = None;
        let mut assigned_idx: Option<usize> = None;
        for (i, sp) in report.spaces.iter().enumerate() {
            if point_in_space_with_holes(fix.center, sp) {
                if assigned_idx.is_none() {
                    assigned_idx = Some(i);
                } else {
                    audit.duplicate_fixture_links_prevented += 1;
                }
            }
        }
        if let Some(idx) = assigned_idx {
            let sid = report.spaces[idx].space_id.clone();
            fix.space_id = Some(sid);
            report.spaces[idx]
                .contained_fixture_ids
                .push(fix.fixture_id.clone());
        } else {
            audit.out_of_space_fixture_ids.push(fix.fixture_id.clone());
        }
    }

    // Re-run lavabo vs kitchen sink contextual disambiguation on the rebuilt fixture ownership
    disambiguate_lavabo_vs_kitchen_sink(&mut report.fixtures);

    // 3. Rebuild opening <-> space links (supports exterior doors touching 1 space AND interior doors touching 2!)
    // Stage 1 Fix 1C: Check normal-axis probes & reject links blocked by a perpendicular solid wall (e.g. OP-13 across WALL-10)!
    let seg_hits_blocking_wall = |a: Point3D, b: Point3D, open_ux: f64, open_uy: f64, walls: &[crate::model::RecognizedWall]| -> bool {
        let abx = b.x - a.x;
        let aby = b.y - a.y;
        let ab_len = abx.hypot(aby);
        if ab_len < 1e-3 {
            return false;
        }
        for w in walls {
            // Skip walls collinear with the opening (those are the opening's own host wall piers, not cross walls)
            let wdx = w.bounds.max.x - w.bounds.min.x;
            let wdy = w.bounds.max.y - w.bounds.min.y;
            let w_ang = if wdx >= wdy { 0.0 } else { std::f64::consts::FRAC_PI_2 };
            let o_ang = open_uy.atan2(open_ux);
            if (w_ang - o_ang).sin().abs() <= 0.25 {
                continue;
            }
            // Check 5 interior samples along segment a->b against the perpendicular wall's footprint/bounds
            for k in 1..=5 {
                let t = (k as f64) / 6.0;
                let px = a.x + abx * t;
                let py = a.y + aby * t;
                let in_wall = if w.footprint_polygon.len() >= 3 {
                    point_in_polygon_2d(Point3D::xy(px, py), &w.footprint_polygon)
                } else {
                    px >= w.bounds.min.x
                        && px <= w.bounds.max.x
                        && py >= w.bounds.min.y
                        && py <= w.bounds.max.y
                };
                if in_wall {
                    return true;
                }
            }
        }
        false
    };

    for op in &mut report.openings {
        op.adjacent_space_ids.clear();
        let bw = op.bounds.max.x - op.bounds.min.x;
        let bh = op.bounds.max.y - op.bounds.min.y;
        let oriented_seg: Option<(Point3D, Point3D)> = if let Some((p1, p2)) = op.closure_line {
            if (p2.x - p1.x).hypot(p2.y - p1.y) >= 120.0 {
                Some((p1, p2))
            } else {
                None
            }
        } else if bw >= bh * 1.45 && bw >= 350.0 {
            Some((
                Point3D::xy(op.bounds.min.x, op.center.y),
                Point3D::xy(op.bounds.max.x, op.center.y),
            ))
        } else if bh >= bw * 1.45 && bh >= 350.0 {
            Some((
                Point3D::xy(op.center.x, op.bounds.min.y),
                Point3D::xy(op.center.x, op.bounds.max.y),
            ))
        } else {
            None
        };

        let mut matched: Vec<usize> = Vec::new();
        for (i, sp) in report.spaces.iter().enumerate() {
            if sp.boundary_polygon.len() < 3 {
                continue;
            }
            let linked = if let Some((p1, p2)) = oriented_seg {
                let dx = p2.x - p1.x;
                let dy = p2.y - p1.y;
                let l = dx.hypot(dy).max(1.0);
                let ux = dx / l;
                let uy = dy / l;
                let nx = -uy;
                let ny = ux;
                // Require at least one station along the opening to probe cleanly along +-normal into `sp`
                // without crossing a blocking perpendicular wall!
                let mut hit = false;
                'probe: for t in [0.25, 0.50, 0.75] {
                    let st = Point3D::xy(p1.x + dx * t, p1.y + dy * t);
                    if point_in_space_with_holes(st, sp) {
                        hit = true;
                        break 'probe;
                    }
                    for sign in [-1.0_f64, 1.0_f64] {
                        for dist in [120.0_f64, 240.0, 380.0] {
                            let pt = Point3D::xy(st.x + sign * nx * dist, st.y + sign * ny * dist);
                            if point_in_space_with_holes(pt, sp)
                                && !seg_hits_blocking_wall(st, pt, ux, uy, &report.walls)
                            {
                                hit = true;
                                break 'probe;
                            }
                        }
                    }
                }
                hit
            } else {
                let d_outer = point_to_ring_dist_mm(op.center, &sp.boundary_polygon);
                let d_holes = sp
                    .boundary_holes
                    .iter()
                    .map(|h| point_to_ring_dist_mm(op.center, h))
                    .fold(f64::INFINITY, f64::min);
                d_outer.min(d_holes) <= 450.0 || point_in_space_with_holes(op.center, sp)
            };
            if linked {
                matched.push(i);
            }
        }
        matched.sort_unstable();
        matched.dedup();
        if matched.is_empty() {
            audit.orphan_opening_ids.push(op.opening_id.clone());
        } else {
            if matched.len() == 1 {
                audit
                    .exterior_single_room_opening_ids
                    .push(op.opening_id.clone());
            }
            for &si in &matched {
                let sid = report.spaces[si].space_id.clone();
                if !op.adjacent_space_ids.contains(&sid) {
                    op.adjacent_space_ids.push(sid);
                } else {
                    audit.duplicate_opening_links_prevented += 1;
                }
                if !report.spaces[si]
                    .adjacent_opening_ids
                    .contains(&op.opening_id)
                {
                    report.spaces[si]
                        .adjacent_opening_ids
                        .push(op.opening_id.clone());
                }
            }
            for a_i in 0..matched.len() {
                for b_i in (a_i + 1)..matched.len() {
                    let sa = matched[a_i];
                    let sb = matched[b_i];
                    let id_b = report.spaces[sb].space_id.clone();
                    let id_a = report.spaces[sa].space_id.clone();
                    if !report.spaces[sa].adjacent_space_ids.contains(&id_b) {
                        report.spaces[sa].adjacent_space_ids.push(id_b);
                    }
                    if !report.spaces[sb].adjacent_space_ids.contains(&id_a) {
                        report.spaces[sb].adjacent_space_ids.push(id_a);
                    }
                }
            }
        }
    }

    // 4. Rebuild space-to-space adjacency across shared walls (within 350 mm)
    let n_sp = report.spaces.len();
    for i in 0..n_sp {
        for j in (i + 1)..n_sp {
            if box_expanded_intersects(&report.spaces[i].bounds, &report.spaces[j].bounds, 350.0) {
                let id_j = report.spaces[j].space_id.clone();
                let id_i = report.spaces[i].space_id.clone();
                if !report.spaces[i].adjacent_space_ids.contains(&id_j) {
                    report.spaces[i].adjacent_space_ids.push(id_j);
                }
                if !report.spaces[j].adjacent_space_ids.contains(&id_i) {
                    report.spaces[j].adjacent_space_ids.push(id_i);
                }
            }
        }
    }

    // 5. Re-synchronize room & door schedule tables (`autocad_tables`) with rebuilt areas & room links!
    for tbl in &mut report.autocad_tables {
        let tu = tbl.title.to_uppercase();
        if tu.contains("PHÒNG") || tu.contains("PHONG") {
            tbl.rows = report
                .spaces
                .iter()
                .map(|s| {
                    vec![
                        s.space_id.clone(),
                        s.existing_name.clone().unwrap_or_else(|| "–".into()),
                        s.proposed_function.clone(),
                        format!("{:.2}", s.area_m2),
                        format!("{:.2}", s.perimeter_m),
                        s.confirmation_status.replace('_', " "),
                    ]
                })
                .collect();
        } else if tu.contains("CỬA") || tu.contains("CUA") {
            for (r_idx, op) in report.openings.iter().enumerate() {
                if let Some(row) = tbl.rows.get_mut(r_idx) {
                    if row.len() >= 9 {
                        row[8] = op.adjacent_space_ids.join(", ");
                    }
                }
            }
        }
    }

    audit
}

#[allow(dead_code)]
fn _unused_helper_check(p: Point3D, b: &BoundingBox3D) -> f64 {
    point_to_box_dist_2d(p, b)
}
