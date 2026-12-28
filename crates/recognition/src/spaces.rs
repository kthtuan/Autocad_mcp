use crate::elements::{point_to_box_dist_2d, ExtractedElements};
use crate::model::{
    FixtureCategory, OpeningKind, ProvenanceRef, RecognitionOptions, RecognizedSpace,
    SpaceBoundaryKind,
};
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
        let len = (b.x - a.x).hypot(b.y - a.y);
        let steps = ((len / (cell_mm * 0.4)).ceil() as usize).max(1);
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let px = a.x + (b.x - a.x) * t;
            let py = a.y + (b.y - a.y) * t;
            let gx = to_gx(px);
            let gy = to_gy(py);
            for dy in -radius_cells..=radius_cells {
                for dx in -radius_cells..=radius_cells {
                    set_barrier(grid, gx + dx, gy + dy);
                }
            }
        }
    };

    // Rasterize all wall/glazing segments with 1-cell half-thickness (~50..75 mm total bridges tiny CAD snap gaps without eating small rooms!)
    for (a, b) in &elems.wall_segments {
        rasterize_segment(&mut grid, *a, *b, 1);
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

    // Rasterize door/window closure bars along each opening's true oriented closure_line (if rotated) or wall-snapped axis
    for o in &elems.openings {
        if let Some((cp1, cp2)) = o.closure_line {
            let dx = cp2.x - cp1.x;
            let dy = cp2.y - cp1.y;
            let l = dx.hypot(dy).max(1.0);
            let ext = cell_mm * 3.0;
            let ep1 = Point3D::xy(cp1.x - (dx / l) * ext, cp1.y - (dy / l) * ext);
            let ep2 = Point3D::xy(cp2.x + (dx / l) * ext, cp2.y + (dy / l) * ext);
            rasterize_segment(&mut grid, ep1, ep2, 1);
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
            let mut best_score = -1i32;
            let search_r = (160.0 / cell_mm).ceil() as isize;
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
                if hits > best_score {
                    best_score = hits;
                    best = cand;
                }
            }
            // Extend swing-door jamb bar slightly to seal wall-jamb snap tolerance
            let dx = best.1.x - best.0.x;
            let dy = best.1.y - best.0.y;
            let l = dx.hypot(dy).max(1.0);
            let ext = cell_mm * 2.5;
            rasterize_segment(
                &mut grid,
                Point3D::xy(best.0.x - (dx / l) * ext, best.0.y - (dy / l) * ext),
                Point3D::xy(best.1.x + (dx / l) * ext, best.1.y + (dy / l) * ext),
                1,
            );
        } else if bh >= bw {
            let candidates = [o.bounds.min.x, cx, o.bounds.max.x];
            let mut best_x = snap_x_to_nearest_wall_or_col(cx, o.bounds.min.x, o.bounds.max.x, elems);
            let mut best_hits = -1i32;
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
                if hits > best_hits {
                    best_hits = hits;
                    best_x = cand_x;
                }
            }
            rasterize_segment(
                &mut grid,
                Point3D::xy(best_x, o.bounds.min.y - cell_mm * 3.0),
                Point3D::xy(best_x, o.bounds.max.y + cell_mm * 3.0),
                1,
            );
        } else {
            let candidates = [o.bounds.min.y, cy, o.bounds.max.y];
            let mut best_y = snap_y_to_nearest_wall_or_col(cy, o.bounds.min.y, o.bounds.max.y, elems);
            let mut best_hits = -1i32;
            let search_r = (200.0 / cell_mm).ceil() as isize;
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
                if hits > best_hits {
                    best_hits = hits;
                    best_y = cand_y;
                }
            }
            rasterize_segment(
                &mut grid,
                Point3D::xy(o.bounds.min.x - cell_mm * 3.0, best_y),
                Point3D::xy(o.bounds.max.x + cell_mm * 3.0, best_y),
                1,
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
                if area_m2 >= 0.85 {
                    raw_comps.push(RawComp {
                        cells,
                        min_gx: min_x,
                        max_gx: max_x,
                        min_gy: min_y,
                        max_gy: max_y,
                        subdivided: false,
                    });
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
                        });
                    }
                }
                continue;
            }
        }
        final_comps.push(comp);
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

    // Construct initial RecognizedSpace list with exact cell-area + perimeter
    let mut spaces: Vec<RecognizedSpace> = Vec::with_capacity(final_comps.len());
    for (i, comp) in final_comps.iter().enumerate() {
        let sid = format!("SP-{:02}", i + 1);
        // Compensate 1-cell half-barrier erosion on wall-adjacent boundary cells:
        // Count boundary faces where neighbor != this space
        let mut boundary_edges = 0usize;
        let my_id = i + 1;
        for &(gx, gy) in &comp.cells {
            for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                let xx = gx as isize + dx;
                let yy = gy as isize + dy;
                let neigh = if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                    cell_to_space[(yy as usize) * nx + (xx as usize)]
                } else {
                    0
                };
                if neigh != my_id {
                    boundary_edges += 1;
                }
            }
        }
        let raw_area_m2 = (comp.cells.len() as f64) * cell_mm * cell_mm / 1_000_000.0;
        let perimeter_m = (boundary_edges as f64) * cell_mm / 1000.0;
        // Compensate 0.5*cell_mm inward erosion along rasterized barrier edges (only on wall faces, not virtual splits)
        let erosion_comp_m2 = (perimeter_m * (cell_mm * 0.5 / 1000.0)).min(raw_area_m2 * 0.15);
        let area_m2 = ((raw_area_m2 + erosion_comp_m2) * 100.0).round() / 100.0;
        let perimeter_rounded = (perimeter_m * 100.0).round() / 100.0;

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
        let poly = vec![
            Point3D::xy(bb.min.x, bb.min.y),
            Point3D::xy(bb.max.x, bb.min.y),
            Point3D::xy(bb.max.x, bb.max.y),
            Point3D::xy(bb.min.x, bb.max.y),
        ];

        let boundary_kind = if comp.subdivided {
            SpaceBoundaryKind::OpenPlanBaySubdivision
        } else {
            SpaceBoundaryKind::WallEnclosed
        };
        let rule = match boundary_kind {
            SpaceBoundaryKind::WallEnclosed => {
                "Diện tích thông thủy trong ranh tường cắt và trục đóng cửa (flood-fill 50mm + bù nửa biên tường)".into()
            }
            SpaceBoundaryKind::OpenPlanBaySubdivision => {
                "Diện tích thông thủy phân vùng không gian mở theo lưới trục cột kết cấu (không có tường ngăn thực — cần KTS xác nhận)".into()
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
            floor_label: opts.floor_label.clone(),
            option_label: opts.option_label.clone(),
            boundary_polygon: poly,
            bounds: bb,
            boundary_kind,
            area_m2,
            perimeter_m: perimeter_rounded,
            measurement_rule: rule,
            existing_name: None,
            proposed_function: "Chưa xác định".into(),
            proposed_function_code: "chua_xac_dinh".into(),
            evidence: vec![],
            source_handles: src_handles.into_iter().collect(),
            source_refs: src_refs,
            contained_fixture_ids: vec![],
            adjacent_opening_ids: vec![],
            adjacent_space_ids: vec![],
            confidence: 0.0,
            uncertainties: vec![],
            needs_confirmation: true,
            confirmation_status: "chờ_xác_nhận".into(),
        });
    }

    // Assign fixtures to containing spaces
    for fix in &mut elems.fixtures {
        if let Some(sidx) = lookup_space_at(fix.center) {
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

    // Assign openings to adjacent spaces (sample 4 points offset around opening center)
    for open in &mut elems.openings {
        let mut adj = BTreeSet::new();
        let off = 450.0;
        for pt in [
            Point3D::xy(open.bounds.min.x - off, open.center.y),
            Point3D::xy(open.bounds.max.x + off, open.center.y),
            Point3D::xy(open.center.x, open.bounds.min.y - off),
            Point3D::xy(open.center.x, open.bounds.max.y + off),
            open.center,
        ] {
            if let Some(sidx) = lookup_space_at(pt) {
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
    if !opts.blind_mode {
        for lbl in &elems.room_labels {
            // Skip furniture-item callouts (like "TỦ GIÀY", "KỆ TIVI", "TƯỜNG TRANG TRÍ") from overwriting room names
            let lu = lbl.text.to_uppercase();
            if lu.contains("TỦ GIÀY")
                || lu.contains("KỆ TIVI")
                || lu.contains("TƯỜNG TRANG TRÍ")
                || lu.contains("TỶ LỆ")
                || lu.contains("MẶT BẰNG")
            {
                continue;
            }
            if let Some(sidx) = lookup_space_at(lbl.position) {
                let sp = &mut spaces[sidx];
                match &mut sp.existing_name {
                    None => sp.existing_name = Some(lbl.text.clone()),
                    Some(cur) if !cur.to_uppercase().contains(&lu) => {
                        cur.push_str(" / ");
                        cur.push_str(&lbl.text);
                    }
                    _ => {}
                }
                if !sp.source_handles.contains(&lbl.handle) {
                    sp.source_handles.push(lbl.handle.clone());
                }
            }
        }
    }

    // Run evidence-based function inference on every space
    let env_min_x = env.min.x;
    let env_max_x = env.max.x;
    for sp in &mut spaces {
        infer_space_function(sp, elems, env_min_x, env_max_x, opts.blind_mode);
    }

    spaces
}

fn infer_space_function(
    sp: &mut RecognizedSpace,
    elems: &ExtractedElements,
    env_min_x: f64,
    env_max_x: f64,
    blind_mode: bool,
) {
    let mut scores: Vec<(&'static str, &'static str, f64, Vec<String>)> = Vec::new();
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

    let at_front_edge = (sp.bounds.min.x - env_min_x).abs() <= 450.0;
    let at_rear_edge = (env_max_x - sp.bounds.max.x).abs() <= 450.0;
    let wide_gate = my_openings
        .iter()
        .any(|o| o.width_mm >= 2200.0 && o.opening_kind == OpeningKind::SlidingOrFoldingDoor);
    let small_door = my_openings
        .iter()
        .any(|o| o.width_mm <= 850.0 && o.opening_kind == OpeningKind::SingleSwingDoor);

    // 1. WC / Bathroom (do NOT confuse an exterior courtyard with only a sink/lavabo + greenery for a WC!)
    if has_toilet || has_shower || (has_lavabo && greenery_cnt < 2) {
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
        if sp.area_m2 <= 8.5 {
            s += 0.12;
            ev.push(format!("Diện tích gọn ({:.2} m²) phù hợp WC", sp.area_m2));
        }
        if small_door {
            s += 0.08;
            ev.push("Cửa đi mở quay hẹp (<=850 mm)".into());
        }
        scores.push(("wc", "Phòng vệ sinh (WC)", s.min(0.96), ev));
    }

    // 2. Kitchen / Dining (combined or individual)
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
        scores.push((code, lbl, s.min(0.96), ev));
    }

    // 3. Living Room (Sofa + TV + front entrance)
    if has_sofa || (has_tv && !has_bed) {
        let mut s: f64 = 0.0;
        let mut ev = Vec::new();
        if has_sofa {
            s += 0.65;
            ev.push("Có cụm ghế Sofa phòng khách".into());
        }
        if has_tv {
            s += 0.22;
            ev.push("Có Tivi / kệ Tivi đối diện".into());
        }
        if wide_gate {
            s += 0.10;
            ev.push("Tiếp cận trực tiếp cửa chính rộng (>=2200 mm)".into());
        }
        scores.push(("phong_khach", "Phòng Khách", s.min(0.95), ev));
    }

    // 4. Bedroom (Bed + Wardrobe)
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
        scores.push(("phong_ngu", "Phòng Ngủ", s.min(0.95), ev));
    }

    // 5. Stair Hall / Vertical Circulation Core
    if has_stair || has_elev {
        let mut s: f64 = 0.0;
        let mut ev = Vec::new();
        if has_stair {
            s += 0.55;
            ev.push("Có cầu thang bộ (nhận diện bậc thang song song)".into());
        }
        if has_elev {
            s += 0.35;
            ev.push("Có hố thang máy".into());
        }
        if greenery_cnt > 0 {
            s += 0.05;
            ev.push("Kết hợp tiểu cảnh / thông tầng cạnh thang".into());
        }
        scores.push(("sanh_thang", "Sảnh tầng / Giao thông thang", s.min(0.95), ev));
    }

    // 6. Laundry / Utility
    if has_wash && !has_toilet && !has_cooktop {
        scores.push((
            "giat_phoi",
            "Khu Giặt phơi",
            0.84,
            vec!["Có máy giặt nhận diện hình học".into()],
        ));
    }

    // 7. Front Yard / Courtyard (perimeter bay with wide gate and/or greenery and NO interior furniture)
    let has_interior_furn = has_sofa || has_bed || has_cooktop || has_sink || has_dining || has_stair || has_toilet;
    if !has_interior_furn && at_front_edge && (wide_gate || greenery_cnt > 0) {
        let mut s: f64 = 0.50;
        let mut ev = vec!["Nằm ở biên mặt tiền công trình, không có nội thất trong nhà".into()];
        if wide_gate {
            s += 0.32;
            ev.push("Có cửa cổng / cửa đi mặt tiền rộng (>=2200 mm)".into());
        }
        if greenery_cnt > 0 {
            s += 0.12;
            ev.push(format!("Có {greenery_cnt} cụm cây xanh/bồn cây"));
        }
        scores.push(("san_truoc", "Sân trước / Hiến sân", s.min(0.90), ev));
    }

    // 8. Rear Courtyard / Lightwell (rear perimeter + greenery + NO main interior fixtures)
    if !has_interior_furn && at_rear_edge && (greenery_cnt >= 2 || (!my_openings.is_empty() && sp.area_m2 <= 10.0)) {
        let mut s: f64 = 0.48;
        let mut ev = vec!["Nằm ở biên sau công trình, tiếp cận từ cửa hậu".into()];
        if greenery_cnt >= 2 {
            s += 0.34;
            ev.push(format!("Có {greenery_cnt} cụm cây xanh / tiểu cảnh ngoài trời"));
        }
        if has_lavabo {
            ev.push("Có lavabo phụ ngoài sân sau".into());
        }
        scores.push(("san_sau", "Sân sau / Tiểu cảnh", s.min(0.88), ev));
    }

    // Pass A ONLY: boost with explicit drawing text label if present
    if !blind_mode {
        if let Some(ex) = &sp.existing_name {
            let eu = ex.to_uppercase();
            let mapped: Option<(&'static str, &'static str)> = if eu.contains("KHÁCH") {
                Some(("phong_khach", "Phòng Khách"))
            } else if eu.contains("BẾP") && eu.contains("ĂN") {
                Some(("bep_an", "Phòng Bếp & Phòng Ăn"))
            } else if eu.contains("BẾP") {
                Some(("bep", "Phòng Bếp"))
            } else if eu.contains("ĂN") {
                Some(("phong_an", "Phòng Ăn"))
            } else if eu.contains("WC") || eu.contains("VỆ SINH") {
                Some(("wc", "Phòng vệ sinh (WC)"))
            } else if eu.contains("NGỦ") {
                Some(("phong_ngu", "Phòng Ngủ"))
            } else if eu.contains("SẢNH") || eu.contains("THANG") {
                Some(("sanh_thang", "Sảnh tầng / Giao thông thang"))
            } else if eu.contains("SÂN TRƯỚC") {
                Some(("san_truoc", "Sân trước"))
            } else if eu.contains("SÂN SAU") {
                Some(("san_sau", "Sân sau"))
            } else if eu.contains("THỜ") {
                Some(("phong_tho", "Phòng Thờ"))
            } else if eu.contains("SÂN THƯỢNG") {
                Some(("san_thuong", "Sân thượng"))
            } else if eu.contains("KHO") {
                Some(("kho", "Phòng Kho"))
            } else {
                None
            };
            if let Some((code, lbl)) = mapped {
                if let Some(entry) = scores.iter_mut().find(|e| e.0 == code) {
                    entry.2 = (entry.2 + 0.15).min(0.99);
                    entry
                        .3
                        .push(format!("Khớp nhãn chữ trực tiếp trên bản vẽ: '{ex}'"));
                } else {
                    scores.push((
                        code,
                        lbl,
                        0.90,
                        vec![format!("Nhãn chữ trực tiếp trên bản vẽ: '{ex}'")],
                    ));
                }
            }
        }
    }

    // Pick highest-scoring function if >= 0.45 threshold; else explicitly abstain ("Chưa xác định")!
    scores.sort_by(|a, b| b.2.total_cmp(&a.2));
    if let Some((code, lbl, conf, ev)) = scores.first() {
        if *conf >= 0.45 {
            sp.proposed_function_code = (*code).to_string();
            sp.proposed_function = (*lbl).to_string();
            sp.confidence = (*conf * 100.0).round() / 100.0;
            sp.evidence = ev.clone();
            if sp.boundary_kind == SpaceBoundaryKind::OpenPlanBaySubdivision {
                sp.uncertainties.push(
                    "Ranh không gian mở (phân tách theo lưới trục cột, không có tường ngăn thực) — cần KTS xác nhận diện tích."
                        .into(),
                );
                sp.needs_confirmation = true;
            } else if blind_mode {
                sp.uncertainties.push(
                    "Công năng suy luận ở chế độ ẩn tên phòng (Pass B) — chưa tự ghi vào DWG khi chưa duyệt."
                        .into(),
                );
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

    // Abstention when evidence is missing/insufficient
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
    best_y
}

fn box_expanded_intersects(a: &BoundingBox3D, b: &BoundingBox3D, pad: f64) -> bool {
    a.min.x - pad <= b.max.x
        && a.max.x + pad >= b.min.x
        && a.min.y - pad <= b.max.y
        && a.max.y + pad >= b.min.y
}

#[allow(dead_code)]
fn _unused_helper_check(p: Point3D, b: &BoundingBox3D) -> f64 {
    point_to_box_dist_2d(p, b)
}
