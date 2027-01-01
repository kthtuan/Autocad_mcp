use project_schema::{
    BoundingBox3D, CadEntity, CadUnit, DrawingSpace, EntityGeometry, EntityKind, Point3D,
    PolylineVertex,
};
use recognition::{
    rebuild_spatial_topology, recognize_plan, FixtureCategory, OpeningKind, RecognitionOptions,
};
use std::collections::BTreeMap;

fn make_ent(
    handle: &str,
    entity_type: EntityKind,
    layer: &str,
    bounds: BoundingBox3D,
    geometry: EntityGeometry,
    path: Vec<String>,
) -> CadEntity {
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type,
        layer: layer.into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(bounds),
        geometry,
        source_entity_handle: None,
        parent_block_handle: path.first().cloned(),
        parent_block_name: None,
        block_depth: if path.is_empty() { None } else { Some(path.len() as u8) },
        block_instance_path: path,
        block_name_path: vec![],
        metadata: BTreeMap::new(),
    }
}

fn rect_poly(
    handle: &str,
    layer: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    path: Vec<String>,
) -> CadEntity {
    make_ent(
        handle,
        EntityKind::Polyline,
        layer,
        BoundingBox3D {
            min: Point3D::xy(x0.min(x1), y0.min(y1)),
            max: Point3D::xy(x0.max(x1), y0.max(y1)),
        },
        EntityGeometry::Polyline {
            vertices: vec![
                PolylineVertex { x: x0, y: y0, bulge: 0.0, start_width: None, end_width: None },
                PolylineVertex { x: x1, y: y0, bulge: 0.0, start_width: None, end_width: None },
                PolylineVertex { x: x1, y: y1, bulge: 0.0, start_width: None, end_width: None },
                PolylineVertex { x: x0, y: y1, bulge: 0.0, start_width: None, end_width: None },
            ],
            closed: true,
            elevation: 0.0,
            normal: Point3D::new(0.0, 0.0, 1.0),
        },
        path,
    )
}

fn line_ent(
    handle: &str,
    layer: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    path: Vec<String>,
) -> CadEntity {
    make_ent(
        handle,
        EntityKind::Line,
        layer,
        BoundingBox3D {
            min: Point3D::xy(x0.min(x1), y0.min(y1)),
            max: Point3D::xy(x0.max(x1), y0.max(y1)),
        },
        EntityGeometry::Line {
            start: Point3D::xy(x0, y0),
            end: Point3D::xy(x1, y1),
        },
        path,
    )
}

fn arc_ent(
    handle: &str,
    layer: &str,
    cx: f64,
    cy: f64,
    r: f64,
    start_rad: f64,
    end_rad: f64,
    path: Vec<String>,
) -> CadEntity {
    make_ent(
        handle,
        EntityKind::Arc,
        layer,
        BoundingBox3D {
            min: Point3D::xy(cx - r, cy - r),
            max: Point3D::xy(cx + r, cy + r),
        },
        EntityGeometry::Arc {
            center: Point3D::xy(cx, cy),
            radius: r,
            start_angle_rad: start_rad,
            end_angle_rad: end_rad,
            normal: Point3D::new(0.0, 0.0, 1.0),
        },
        path,
    )
}

fn block_ref(
    handle: &str,
    layer: &str,
    block_name: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
) -> CadEntity {
    make_ent(
        handle,
        EntityKind::BlockReference,
        layer,
        BoundingBox3D {
            min: Point3D::xy(x0, y0),
            max: Point3D::xy(x1, y1),
        },
        EntityGeometry::BlockReference {
            block_name: block_name.into(),
            insertion: Point3D::xy(0.5 * (x0 + x1), 0.5 * (y0 + y1)),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::new(),
        },
        vec![],
    )
}

fn text_ent(handle: &str, layer: &str, x: f64, y: f64, txt: &str) -> CadEntity {
    make_ent(
        handle,
        EntityKind::Text,
        layer,
        BoundingBox3D {
            min: Point3D::xy(x, y),
            max: Point3D::xy(x + 400.0, y + 150.0),
        },
        EntityGeometry::Text {
            position: Point3D::xy(x, y),
            content: txt.into(),
            plain_text: Some(txt.into()),
            detected_encoding: None,
            height: 150.0,
            rotation_rad: 0.0,
        },
        vec![],
    )
}

fn base_opts() -> RecognitionOptions {
    RecognitionOptions {
        units: CadUnit::Millimeters,
        source_drawing_name: "stage1_unit_test.dwg".into(),
        drawing_id: "stage1_test".into(),
        drawing_revision: "rev:test".into(),
        floor_label: "Tầng 2".into(),
        option_label: "PA1".into(),
        blind_mode: false,
        strip_block_names: false,
        scope_window: None,
        subdivide_open_plan_by_columns: false,
    }
}

/// Stage 1 Fix 1A: A balcony sliding door block with a floating directional arrow protruding 350 mm
/// south of the masonry wall MUST emit an exact wall-aligned `closure_line` across its jambs,
/// MUST seal the bedroom flush with the masonry wall (even on a coarse 105 mm multi-plan grid),
/// and MUST NOT swallow the exterior "ban công" label south of the door!
#[test]
fn stage1_1a_sliding_door_floating_arrow_seals_balcony_and_excludes_exterior_label() {
    let top: Vec<CadEntity> = vec![
        // Bedroom clear interior: X = 200..4200 (4000 mm), Y = 200..3700 (3500 mm) -> exact clear area = 14.00 m²
        rect_poly("W_WEST", "NETCAT", 0.0, 0.0, 200.0, 3900.0, vec![]),
        rect_poly("W_NORTH", "NETCAT", 0.0, 3700.0, 4400.0, 3900.0, vec![]),
        rect_poly("W_EAST", "NETCAT", 4200.0, 0.0, 4400.0, 3900.0, vec![]),
        // South wall split by 3000 mm balcony sliding door (X = 700..3700, Y = 0..200)
        rect_poly("W_SOUTH_L", "NETCAT", 0.0, 0.0, 700.0, 200.0, vec![]),
        rect_poly("W_SOUTH_R", "NETCAT", 3700.0, 0.0, 4400.0, 200.0, vec![]),
        // Sliding door block whose bbox protrudes to Y = -350 due to floating sliding arrow on balcony
        block_ref("SLIDE_01", "NCUA", "cualua3canh", 700.0, -350.0, 3700.0, 150.0),
        // Room name inside bedroom + exterior balcony label south of sliding door
        text_ent("TXT_BED", "GHICHU", 1800.0, 2000.0, "P. NGỦ 1"),
        text_ent("TXT_BAL", "GHICHU", 2000.0, -280.0, "ban công"),
        // Far dummy wall at X = 95,000 mm to force large multi-plan envelope (`cell_mm ≈ 106 mm`)!
        rect_poly("W_FAR_1", "NETCAT", 95000.0, 0.0, 95200.0, 3000.0, vec![]),
    ];

    // Expanded children of SLIDE_01: 2 matched jambs at Y=50..150, 3 glazing panels, + floating arrow at Y=-350..-150
    let mut exp: Vec<CadEntity> = vec![
        rect_poly("SLIDE_01:J1", "NTBI", 700.0, 50.0, 760.0, 150.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:J2", "NTBI", 3640.0, 50.0, 3700.0, 150.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P1", "LAYER5", 760.0, 65.0, 1740.0, 125.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P2", "LAYER5", 1740.0, 85.0, 2660.0, 145.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P3", "LAYER5", 2660.0, 65.0, 3640.0, 125.0, vec!["SLIDE_01".into()]),
        line_ent("SLIDE_01:ARR", "NET THAY", 2000.0, -350.0, 2400.0, -150.0, vec!["SLIDE_01".into()]),
    ];
    exp.extend(top.clone());

    let rep = recognize_plan(&top, &exp, &base_opts(), false, vec![]);

    let slider = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "SLIDE_01")
        .expect("SLIDE_01 must be recognized");
    assert_eq!(slider.opening_kind, OpeningKind::SlidingOrFoldingDoor);
    let (cp1, cp2) = slider
        .closure_line
        .expect("Axis-aligned sliding door with jambs must emit closure_line");
    assert!(
        (0.5 * (cp1.y + cp2.y) - 100.0).abs() <= 25.0,
        "Closure line Y must align with jamb rail (~100 mm), NOT floating arrow (-350 mm): got {:?}",
        (cp1, cp2)
    );

    let bed = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
        .expect("Bedroom must be recognized");
    let ex_low = bed.existing_name.as_deref().unwrap_or("").to_lowercase();
    assert!(
        !ex_low.contains("ban công"),
        "Exterior balcony label south of sliding door must NEVER attach to bedroom: {:?}",
        bed.existing_name
    );
    assert!(
        bed.bounds.min.y >= -20.0,
        "Bedroom must not leak south across sliding door: min_y={}",
        bed.bounds.min.y
    );
    assert!(
        bed.boundary_polygon.len() <= 8,
        "Orthogonal bedroom on 106 mm grid must snap cleanly without stair-step teeth: verts={}",
        bed.boundary_polygon.len()
    );
    assert!(
        (bed.area_m2 - 14.0).abs() <= 0.85,
        "Bedroom area should track true ~14.0 m² clear area (no balcony leak): got {}",
        bed.area_m2
    );
}

/// Stage 1 Fix 1A: An axis-aligned WC swing door containing TWO matched jamb rects AND a glass
/// panel rect inside the open door leaf MUST emit a horizontal threshold `closure_line` connecting
/// the two jambs (NOT a diagonal to the leaf panel), separating Bedroom from WC and keeping the WC
/// lavabo strictly inside the WC!
#[test]
fn stage1_1a_swing_door_jamb_pair_seals_wc_and_prevents_lavabo_leak() {
    let top: Vec<CadEntity> = vec![
        // Outer shell: X = 0..4200, Y = 0..5200
        rect_poly("W_W", "NETCAT", 0.0, 0.0, 200.0, 5200.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 5000.0, 4200.0, 5200.0, vec![]),
        rect_poly("W_E", "NETCAT", 4000.0, 0.0, 4200.0, 5200.0, vec![]),
        rect_poly("W_S", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        // Interior partition separating Bedroom (Y=200..3200) and WC (Y=3300..5000) with 780 mm doorway X=2200..2980
        rect_poly("W_MID_L", "NETCAT", 200.0, 3200.0, 2200.0, 3300.0, vec![]),
        rect_poly("W_MID_R", "NETCAT", 2980.0, 3200.0, 4000.0, 3300.0, vec![]),
        // Swing door swinging NORTH into WC (Y=3200..4000), containing 2 jambs (48x96) + 1 leaf glass panel (48x212)
        block_ref("WC_DOOR", "NCUA", "sdd", 2200.0, 3200.0, 2980.0, 4000.0),
        // Lavabo strictly inside WC (Y=3800)
        block_ref("LAV_01", "TBVS", "lavabo", 3400.0, 3600.0, 3950.0, 4100.0),
        text_ent("TXT_BED", "GHICHU", 1500.0, 1500.0, "PHÒNG NGỦ"),
        text_ent("TXT_WC", "GHICHU", 1000.0, 4200.0, "WC 03"),
    ];
    let mut exp: Vec<CadEntity> = vec![
        // Two matched 48x96 jamb rects at Y = 3204..3300
        rect_poly("WC_DOOR:J1", "NCUA", 2200.0, 3204.0, 2248.0, 3300.0, vec!["WC_DOOR".into()]),
        rect_poly("WC_DOOR:J2", "NCUA", 2932.0, 3204.0, 2980.0, 3300.0, vec!["WC_DOOR".into()]),
        // Leaf glass panel (48x212) inside open door leaf swinging north -> must NOT be paired with J2!
        rect_poly("WC_DOOR:LEAF_GL", "NCUA", 2238.0, 3420.0, 2286.0, 3632.0, vec!["WC_DOOR".into()]),
        line_ent("WC_DOOR:LEAF", "NCUA", 2248.0, 3300.0, 2248.0, 4000.0, vec!["WC_DOOR".into()]),
        arc_ent(
            "WC_DOOR:ARC",
            "NCUA",
            2248.0,
            3300.0,
            700.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            vec!["WC_DOOR".into()],
        ),
        // Lavabo inner oval/rect geometry
        rect_poly("LAV_01:BASIN", "TBVS", 3450.0, 3650.0, 3900.0, 4050.0, vec!["LAV_01".into()]),
    ];
    exp.extend(top.clone());

    let rep = recognize_plan(&top, &exp, &base_opts(), false, vec![]);

    let door = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "WC_DOOR")
        .expect("WC_DOOR must be recognized");
    let (cp1, cp2) = door
        .closure_line
        .expect("Axis-aligned swing door with matched jambs must emit closure_line");
    assert!(
        (cp1.y - cp2.y).abs() <= 5.0 && (0.5 * (cp1.y + cp2.y) - 3252.0).abs() <= 30.0,
        "Swing door closure_line must be horizontal across jambs (NOT diagonal to leaf glass): {:?}",
        (cp1, cp2)
    );

    let bed = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
        .expect("Bedroom must be separated");
    let wc = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("WC"))
        .expect("WC must be separated");
    assert_ne!(bed.space_id, wc.space_id);
    assert!(
        bed.bounds.max.y <= 3320.0,
        "Bedroom must not bulge north through WC swing door: max_y={}",
        bed.bounds.max.y
    );

    let lav = rep
        .fixtures
        .iter()
        .find(|f| f.provenance.handle == "LAV_01" || f.category == FixtureCategory::Lavabo)
        .expect("Lavabo must be recognized");
    assert_eq!(lav.space_id.as_deref(), Some(wc.space_id.as_str()));
    assert!(
        !bed.contained_fixture_ids.contains(&lav.fixture_id),
        "WC lavabo must NEVER leak into bedroom fixtures!"
    );
}

/// Stage 1 Fix 1B: Exploded 600 mm perimeter windows inside collinear wall gaps (both concentric
/// short-pane glass inside a 600x200 frame AND wall-gap frame with inner parallel glazing line)
/// MUST be recognized as `OpeningKind::Window` with real handles, exact `closure_line`, and
/// `operation_type = "unknown"`, while a floating non-gap box emits ZERO false windows!
#[test]
fn stage1_1b_exploded_perimeter_windows_detected_inside_collinear_wall_gaps() {
    let top: Vec<CadEntity> = vec![
        // West perimeter wall split into 3 collinear piers with TWO 600 mm gaps:
        // Gap 1: Y = 600..1200; Gap 2: Y = 2800..3400
        rect_poly("W_WEST_1", "NETCAT", 0.0, 0.0, 200.0, 600.0, vec![]),
        rect_poly("W_WEST_2", "NETCAT", 0.0, 1200.0, 200.0, 2800.0, vec![]),
        rect_poly("W_WEST_3", "NETCAT", 0.0, 3400.0, 200.0, 4200.0, vec![]),
        // Remaining room perimeter (clear X=200..4000, Y=200..4000)
        rect_poly("W_N", "NETCAT", 0.0, 4000.0, 4200.0, 4200.0, vec![]),
        rect_poly("W_E", "NETCAT", 4000.0, 0.0, 4200.0, 4200.0, vec![]),
        rect_poly("W_S", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        // Gap 1 exploded window: 600x200 NCUA sill frame + concentric 280x50 & 280x10 LAYER5 glass panes!
        rect_poly("WIN_FRM_1", "NCUA", 0.0, 600.0, 200.0, 1200.0, vec![]),
        rect_poly("WIN_GL1_OUT", "LAYER5", 100.0, 760.0, 150.0, 1040.0, vec![]),
        rect_poly("WIN_GL1_IN", "LAYER5", 120.0, 760.0, 130.0, 1040.0, vec![]),
        // Gap 2 exploded window (fallback without concentric glass): 600x200 NCUA frame + inner line
        rect_poly("WIN_FRM_2", "NCUA", 0.0, 2800.0, 200.0, 3400.0, vec![]),
        line_ent("WIN_GL2_LN", "NCUA", 100.0, 2860.0, 100.0, 3340.0, vec![]),
        // Decoy floating 600x200 box inside room NOT bridging any wall gap -> must emit 0 false windows!
        rect_poly("DECOY_BOX", "NOI THAT", 2000.0, 2000.0, 2200.0, 2600.0, vec![]),
        text_ent("TXT_R", "GHICHU", 2000.0, 1200.0, "PHÒNG NGỦ"),
    ];

    let rep = recognize_plan(&top, &top, &base_opts(), false, vec![]);

    let w1 = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "WIN_FRM_1")
        .expect("Exploded window WIN_FRM_1 with 280 mm concentric glass inside 600 mm frame must be detected!");
    assert_eq!(w1.opening_kind, OpeningKind::Window);
    assert_eq!(w1.opening_role, "window");
    assert!((w1.width_mm - 600.0).abs() <= 2.0);
    assert!(w1.closure_line.is_some());
    assert_eq!(
        w1.door_assembly.as_ref().map(|a| a.operation_type.as_str()),
        Some("unknown")
    );
    assert_eq!(w1.adjacent_space_ids.len(), 1);

    let w2 = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "WIN_FRM_2")
        .expect("Exploded wall-gap window WIN_FRM_2 must be detected!");
    assert_eq!(w2.opening_kind, OpeningKind::Window);
    assert!((w2.width_mm - 600.0).abs() <= 2.0);
    assert!(w2.closure_line.is_some());
    assert_eq!(w2.adjacent_space_ids.len(), 1);

    assert!(
        !rep.openings.iter().any(|o| o.provenance.handle == "DECOY_BOX"),
        "Floating furniture box must NEVER emit a false window!"
    );
}

/// Stage 1 Fix 1C: A window sitting on Room B's South exterior wall just 180 mm East of the
/// perpendicular dividing wall (`WALL_DIV`) between Room A and Room B MUST link ONLY to Room B
/// — NEVER across `WALL_DIV` into Room A (verified both initially AND after `rebuild_spatial_topology`)!
#[test]
fn stage1_1c_cross_wall_window_never_links_across_perpendicular_solid_wall() {
    let top: Vec<CadEntity> = vec![
        // Room A (West: X = 200..3000, Y = 200..3200), WALL_DIV (X = 3000..3200), Room B (East: X = 3200..6200, Y = 200..3200)
        rect_poly("W_W", "NETCAT", 0.0, 0.0, 200.0, 3400.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 3200.0, 6400.0, 3400.0, vec![]),
        rect_poly("W_E", "NETCAT", 6200.0, 0.0, 6400.0, 3400.0, vec![]),
        rect_poly("W_DIV", "NETCAT", 3000.0, 0.0, 3200.0, 3400.0, vec![]),
        // South wall of Room A (solid) + Room B with 680 mm window starting 180 mm East of W_DIV (X = 3380..4060)
        rect_poly("W_SA", "NETCAT", 0.0, 0.0, 3380.0, 200.0, vec![]),
        rect_poly("W_SB", "NETCAT", 4060.0, 0.0, 6400.0, 200.0, vec![]),
        // Horizontal concentric window on Room B South wall (OP-13 pattern!)
        rect_poly("WIN_B_OUT", "LAYER5", 3380.0, 75.0, 4060.0, 125.0, vec![]),
        rect_poly("WIN_B_IN", "LAYER5", 3380.0, 95.0, 4060.0, 105.0, vec![]),
        text_ent("TXT_A", "GHICHU", 1200.0, 1600.0, "PHÒNG NGỦ"),
        text_ent("TXT_B", "GHICHU", 4600.0, 1600.0, "SẢNH THANG"),
    ];

    let mut rep = recognize_plan(&top, &top, &base_opts(), false, vec![]);

    let room_a = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
        .expect("Room A must exist")
        .space_id
        .clone();
    let room_b = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("SẢNH"))
        .expect("Room B must exist")
        .space_id
        .clone();

    let win_b = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "WIN_B_OUT")
        .expect("WIN_B_OUT must be recognized");
    assert_eq!(
        win_b.adjacent_space_ids,
        vec![room_b.clone()],
        "Initial linking must link WIN_B_OUT ONLY to Room B, NEVER across W_DIV into Room A!"
    );

    // Also verify after `rebuild_spatial_topology`!
    let _audit = rebuild_spatial_topology(&mut rep);
    let win_b_after = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "WIN_B_OUT")
        .unwrap();
    assert_eq!(
        win_b_after.adjacent_space_ids,
        vec![room_b.clone()],
        "rebuild_spatial_topology must also refuse linking WIN_B_OUT across W_DIV into Room A!"
    );
    let sp_a_after = rep.spaces.iter().find(|s| s.space_id == room_a).unwrap();
    assert!(
        !sp_a_after.adjacent_opening_ids.contains(&win_b_after.opening_id),
        "Room A must NOT list WIN_B_OUT in adjacent_opening_ids!"
    );
}

// ============================================================================
// Stage 1 Review Remediation (r2): Honest Boundary Verification, Missing-Flag
// Fail-Closed, Adaptive `grid_cell_mm`, and Rotation/Mirror Regression Tests
// ============================================================================

fn transform_xy(x: f64, y: f64, rot_deg: f64, mirror_x: bool, mirror_y: bool) -> (f64, f64) {
    let mut px = if mirror_x { -x } else { x };
    let mut py = if mirror_y { -y } else { y };
    if rot_deg.abs() > 1e-9 {
        let r = rot_deg.to_radians();
        let (c, s) = (r.cos(), r.sin());
        let nx = px * c - py * s;
        let ny = px * s + py * c;
        px = nx;
        py = ny;
    }
    (px, py)
}

fn transform_ent(ent: &CadEntity, rot_deg: f64, mirror_x: bool, mirror_y: bool) -> CadEntity {
    let mut out = ent.clone();
    let tpt = |p: Point3D| {
        let (nx, ny) = transform_xy(p.x, p.y, rot_deg, mirror_x, mirror_y);
        Point3D::new(nx, ny, p.z)
    };
    let flipped = mirror_x ^ mirror_y;
    let t_ang = |a: f64| -> f64 {
        let (vx, vy) = transform_xy(a.cos(), a.sin(), rot_deg, mirror_x, mirror_y);
        vy.atan2(vx)
    };
    let mut pts: Vec<Point3D> = Vec::new();
    match &mut out.geometry {
        EntityGeometry::Line { start, end } => {
            *start = tpt(*start);
            *end = tpt(*end);
            pts.push(*start);
            pts.push(*end);
        }
        EntityGeometry::Polyline { vertices, .. } => {
            for v in vertices.iter_mut() {
                let (nx, ny) = transform_xy(v.x, v.y, rot_deg, mirror_x, mirror_y);
                v.x = nx;
                v.y = ny;
                if flipped {
                    v.bulge = -v.bulge;
                }
                pts.push(Point3D::xy(nx, ny));
            }
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } => {
            *center = tpt(*center);
            let a0 = t_ang(*start_angle_rad);
            let a1 = t_ang(*end_angle_rad);
            if flipped {
                *start_angle_rad = a1;
                *end_angle_rad = a0;
            } else {
                *start_angle_rad = a0;
                *end_angle_rad = a1;
            }
            pts.push(Point3D::xy(center.x - *radius, center.y - *radius));
            pts.push(Point3D::xy(center.x + *radius, center.y + *radius));
        }
        EntityGeometry::Text {
            position,
            rotation_rad,
            ..
        } => {
            *position = tpt(*position);
            *rotation_rad += rot_deg.to_radians();
            pts.push(*position);
            pts.push(Point3D::xy(position.x + 200.0, position.y + 100.0));
        }
        EntityGeometry::BlockReference {
            insertion,
            rotation_rad,
            scale,
            ..
        } => {
            *insertion = tpt(*insertion);
            *rotation_rad += rot_deg.to_radians();
            if mirror_x {
                scale.x = -scale.x;
            }
            if mirror_y {
                scale.y = -scale.y;
            }
            if let Some(bb) = &ent.bounds {
                for (cx, cy) in [
                    (bb.min.x, bb.min.y),
                    (bb.max.x, bb.min.y),
                    (bb.max.x, bb.max.y),
                    (bb.min.x, bb.max.y),
                ] {
                    let (nx, ny) = transform_xy(cx, cy, rot_deg, mirror_x, mirror_y);
                    pts.push(Point3D::xy(nx, ny));
                }
            }
        }
        _ => {}
    }
    if !pts.is_empty() {
        out.bounds = BoundingBox3D::from_points(&pts);
    }
    out
}

fn clean_vector_room_plan(
    measurement_kind: &str,
    grid_cell_mm: Option<f64>,
    room_polygon: serde_json::Value,
    rot_deg: f64,
    mirror_x: bool,
) -> serde_json::Value {
    let t = |x: f64, y: f64| -> serde_json::Value {
        let (nx, ny) = transform_xy(x, y, rot_deg, mirror_x, false);
        serde_json::json!({"x": (nx * 100.0).round() / 100.0, "y": (ny * 100.0).round() / 100.0})
    };
    let t_poly = |pts: &[(f64, f64)]| -> serde_json::Value {
        serde_json::Value::Array(pts.iter().map(|&(x, y)| t(x, y)).collect())
    };
    let bb_of = |pts: &[(f64, f64)]| -> serde_json::Value {
        let tpts: Vec<(f64, f64)> = pts
            .iter()
            .map(|&(x, y)| transform_xy(x, y, rot_deg, mirror_x, false))
            .collect();
        let x0 = tpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let y0 = tpts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let x1 = tpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let y1 = tpts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        serde_json::json!({"min": {"x": x0, "y": y0}, "max": {"x": x1, "y": y1}})
    };
    let make_wall = |id: &str, h: &str, x0: f64, y0: f64, x1: f64, y1: f64, thk: f64| {
        let fp = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        serde_json::json!({
            "wall_id": id,
            "thickness_mm": thk,
            "length_mm": (x1 - x0).abs().max((y1 - y0).abs()),
            "bounds": bb_of(&fp),
            "footprint_polygon": t_poly(&fp),
            "provenance": {"handle": h, "layer": "NETCAT"}
        })
    };

    // Room clear interior: [0..4000] x [0..3600], surrounded by 200 mm walls + South door [500..1400] + NE column [3800..4000, 3400..3600]
    let walls = serde_json::json!([
        make_wall("W_WEST", "HW1", -200.0, 0.0, 0.0, 3600.0, 200.0),
        make_wall("W_EAST", "HW2", 4000.0, 0.0, 4200.0, 3600.0, 200.0),
        make_wall("W_NORTH", "HW3", 0.0, 3600.0, 4000.0, 3800.0, 200.0),
        make_wall("W_SOUTH_L", "HW4", 0.0, -200.0, 500.0, 0.0, 200.0),
        make_wall("W_SOUTH_R", "HW5", 1400.0, -200.0, 4000.0, 0.0, 200.0),
    ]);
    let door_fp = [(500.0, -200.0), (1400.0, -200.0), (1400.0, 0.0), (500.0, 0.0)];
    let openings = serde_json::json!([{
        "opening_id": "OP-01",
        "opening_kind": "single_swing_door",
        "opening_role": "door",
        "width_mm": 900.0,
        "bounds": bb_of(&door_fp),
        "closure_line": [t(500.0, 0.0), t(1400.0, 0.0)],
        "adjacent_space_ids": ["SP-01"],
        "provenance": {"handle": "HOP1", "layer": "NCUA"}
    }]);

    let mut sp = serde_json::json!({
        "space_id": "SP-01",
        "existing_name": "PHÒNG NGỦ 1",
        "proposed_function": "Phòng Ngủ",
        "proposed_function_code": "phong_ngu",
        "boundary_kind": "wall_enclosed",
        "measurement_kind": measurement_kind,
        "area_m2": 14.4,
        "boundary_polygon": room_polygon,
    });
    if let Some(g) = grid_cell_mm {
        sp["grid_cell_mm"] = serde_json::json!(g);
    }

    let mut plan = serde_json::json!({
        "drawing_id": "dwg_bnd_audit",
        "drawing_revision": "rev:1",
        "units": "millimeters",
        "data_truncated": false,
        "spaces": [sp],
        "walls": walls,
        "columns": [],
        "openings": openings,
        "fixtures": []
    });
    if let Some(g) = grid_cell_mm {
        plan["grid_cell_mm"] = serde_json::json!(g);
    }
    plan
}

/// Review §3 Test 1: Exact 3 short stair-step edges (40..160 mm) MUST NEVER pass as `boundary_verified = true`
/// — neither under `grid_estimate` (SP-06 pattern!) nor under `direct_measurement` with unaligned steps!
#[test]
fn stage1_r2_boundary_01_exact_3_short_step_edges_unverified() {
    // 18-vertex-like polygon with EXACTLY 3 short stair-step edges (105 mm each, 40..160 mm range!)
    let stepped_poly = serde_json::json!([
        {"x": 0.0, "y": 0.0},
        {"x": 4000.0, "y": 0.0},
        {"x": 4000.0, "y": 3495.0},
        {"x": 3895.0, "y": 3495.0}, // short step 1: 105 mm
        {"x": 3895.0, "y": 3600.0}, // short step 2: 105 mm
        {"x": 105.0, "y": 3600.0},
        {"x": 105.0, "y": 3495.0},  // short step 3: 105 mm
        {"x": 0.0, "y": 3495.0}     // wait: 0..105 is also 105 mm -> adjust to 220 mm so EXACTLY 3 short edges!
    ]);
    let exact_3_short_poly = serde_json::json!([
        {"x": 0.0, "y": 0.0},
        {"x": 4000.0, "y": 0.0},
        {"x": 4000.0, "y": 3495.0},
        {"x": 3895.0, "y": 3495.0}, // short edge 1: 105 mm
        {"x": 3895.0, "y": 3600.0}, // short edge 2: 105 mm
        {"x": 220.0, "y": 3600.0},
        {"x": 220.0, "y": 3495.0},  // short edge 3: 105 mm
        {"x": 0.0, "y": 3495.0}     // 220 mm (> 160 mm)
    ]);
    let _ = stepped_poly;

    // Case A: grid_estimate with exact 3 short edges + grid_cell_mm = 105.0
    let plan_grid = clean_vector_room_plan("grid_estimate", Some(105.0), exact_3_short_poly.clone(), 0.0, false);
    let out_grid = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan_grid, "SP-01", 350.0, false)
        .expect("adapter must succeed");
    let ba = &out_grid["boundary_integrity_audit"];
    assert_eq!(ba["short_raster_step_edges"], serde_json::json!(3));
    assert_eq!(ba["appears_enclosed"], serde_json::json!(true));
    assert_eq!(ba["no_leak_heuristics_triggered"], serde_json::json!(true));
    assert_eq!(ba["is_grid_estimate"], serde_json::json!(true));
    assert_eq!(ba["is_grid_raster_polygon"], serde_json::json!(true));
    assert_eq!(ba["grid_cell_mm"], serde_json::json!(105.0));
    assert_eq!(ba["boundary_verified"], serde_json::json!(false));
    assert_eq!(ba["boundary_verification_status"], serde_json::json!("unverified_grid_estimate"));
    let issues: Vec<&str> = ba["issues"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(issues.contains(&"BOUNDARY_MEASUREMENT_IS_GRID_ESTIMATE_NOT_DIRECT_VECTOR"));
    assert!(issues.contains(&"GRID_RASTER_STAIRSTEP_POLYGON_UNVERIFIED"));

    // Case B: even if labeled direct_measurement, 3 unaligned short steps deviating > 25 mm MUST STILL FAIL verification!
    let plan_dir = clean_vector_room_plan("direct_measurement", None, exact_3_short_poly, 0.0, false);
    let out_dir = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan_dir, "SP-01", 350.0, false)
        .expect("adapter must succeed");
    let ba_d = &out_dir["boundary_integrity_audit"];
    assert_eq!(ba_d["short_raster_step_edges"], serde_json::json!(3));
    assert_eq!(ba_d["boundary_verified"], serde_json::json!(false));
    assert_eq!(ba_d["boundary_verification_status"], serde_json::json!("unverified_alignment_deviation"));
    let d_issues: Vec<&str> = ba_d["issues"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(d_issues.contains(&"BOUNDARY_DEVIATES_FROM_VERIFIED_WALL_FACES"));
    assert!(d_issues.contains(&"BOUNDARY_HAS_UNEXPLAINED_SHORT_STEP_EDGES"));
}

/// Review §3 Test 2: Polygon missing a small sub-area (recessed inward 250 mm from verified wall inner face)
/// MUST be rejected as `unverified_alignment_deviation` with exact measured deviation!
#[test]
fn stage1_r2_boundary_02_recessed_missing_subarea_unverified() {
    // Missing a 900x500 mm sub-area in the NE corner (edges recessed 500..900 mm away from real walls)
    let recessed_poly = serde_json::json!([
        {"x": 0.0, "y": 0.0},
        {"x": 4000.0, "y": 0.0},
        {"x": 4000.0, "y": 3100.0},
        {"x": 3100.0, "y": 3100.0},
        {"x": 3100.0, "y": 3600.0},
        {"x": 0.0, "y": 3600.0}
    ]);
    let plan = clean_vector_room_plan("direct_measurement", None, recessed_poly, 0.0, false);
    let out = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan, "SP-01", 350.0, false)
        .expect("adapter must succeed");
    let ba = &out["boundary_integrity_audit"];
    let wa = &ba["wall_alignment_audit"];
    assert_eq!(ba["boundary_verified"], serde_json::json!(false));
    assert_eq!(ba["boundary_verification_status"], serde_json::json!("unverified_alignment_deviation"));
    assert_eq!(wa["alignment_status"], serde_json::json!("deviates_from_verified_references"));
    assert!(wa["max_edge_deviation_mm"].as_f64().unwrap() >= 450.0);
    assert!(wa["unaligned_edges_count"].as_u64().unwrap() >= 2);
}

/// Review §3 Test 3: Polygon protruding PAST a verified wall's inner face (both 80 mm partial intrusion
/// AND 200 mm full protrusion to outer face) MUST fail with `failed_protrudes_past_wall_inner_face`!
#[test]
fn stage1_r2_boundary_03_protrudes_past_wall_inner_face_failed() {
    for (label, east_x, exp_min_intr) in [
        ("partial_80mm_into_wall", 4080.0, 75.0),
        ("full_200mm_to_outer_face", 4200.0, 195.0),
    ] {
        let prot_poly = serde_json::json!([
            {"x": 0.0, "y": 0.0},
            {"x": east_x, "y": 0.0},
            {"x": east_x, "y": 3600.0},
            {"x": 0.0, "y": 3600.0}
        ]);
        let plan = clean_vector_room_plan("direct_measurement", None, prot_poly, 0.0, false);
        let out = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan, "SP-01", 350.0, false)
            .expect("adapter must succeed");
        let ba = &out["boundary_integrity_audit"];
        let wa = &ba["wall_alignment_audit"];
        assert_eq!(ba["boundary_verified"], serde_json::json!(false), "{label} must NOT verify");
        assert_eq!(
            ba["boundary_verification_status"],
            serde_json::json!("failed_protrudes_past_wall_inner_face"),
            "{label} wrong status: {ba}"
        );
        assert_eq!(wa["alignment_status"], serde_json::json!("protrudes_past_wall_inner_face"));
        assert!(
            wa["max_wall_intrusion_mm"].as_f64().unwrap() >= exp_min_intr,
            "{label} intrusion too small: {}",
            wa["max_wall_intrusion_mm"]
        );
        assert!(wa["wall_overlap_area_m2"].as_f64().unwrap() > 0.2);
        let issues: Vec<&str> = ba["issues"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(issues.contains(&"BOUNDARY_PROTRUDES_PAST_VERIFIED_WALL_INNER_FACE"));
    }
}

/// Review §3 Test 4: Clean vector polygon aligned <= 25 mm to verified CAD wall inner faces + opening
/// `closure_line` with `direct_measurement` MUST pass as `boundary_verified = true` — invariant under
/// 0°, 37° rotation, and X-mirror! Also verify missing walls yields `unverified_missing_evidence`!
#[test]
fn stage1_r2_boundary_04_clean_aligned_direct_measurement_verified_and_transform_invariant() {
    for (rot, mx) in [(0.0, false), (37.0, false), (0.0, true), (37.0, true)] {
        let base_pts = [(0.0, 0.0), (4000.0, 0.0), (4000.0, 3600.0), (0.0, 3600.0)];
        let poly = serde_json::Value::Array(
            base_pts
                .iter()
                .map(|&(x, y)| {
                    let (nx, ny) = transform_xy(x, y, rot, mx, false);
                    serde_json::json!({"x": (nx * 100.0).round() / 100.0, "y": (ny * 100.0).round() / 100.0})
                })
                .collect(),
        );
        let plan = clean_vector_room_plan("direct_measurement", None, poly, rot, mx);
        let out = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan, "SP-01", 350.0, false)
            .expect("adapter must succeed");
        let ba = &out["boundary_integrity_audit"];
        let wa = &ba["wall_alignment_audit"];
        assert_eq!(
            ba["boundary_verified"],
            serde_json::json!(true),
            "Clean aligned direct_measurement (rot={rot}, mx={mx}) must verify! audit={ba}"
        );
        assert_eq!(ba["boundary_verification_status"], serde_json::json!("verified"));
        assert_eq!(wa["alignment_status"], serde_json::json!("aligned_to_verified_references"));
        assert!(wa["aligned_perimeter_ratio"].as_f64().unwrap() >= 0.99);
        assert!(wa["max_edge_deviation_mm"].as_f64().unwrap() <= 1.0);
        assert_eq!(ba["issues"].as_array().unwrap().len(), 0);
    }

    // Missing verified CAD walls even with direct_measurement -> unverified_missing_evidence!
    let mut plan_no_walls = clean_vector_room_plan(
        "direct_measurement",
        None,
        serde_json::json!([{"x": 0.0, "y": 0.0}, {"x": 4000.0, "y": 0.0}, {"x": 4000.0, "y": 3600.0}, {"x": 0.0, "y": 3600.0}]),
        0.0,
        false,
    );
    plan_no_walls["walls"] = serde_json::json!([]);
    let out_nw = recognition::plan_adapter::audit_and_adapt_space_from_mcp_plan(&plan_no_walls, "SP-01", 350.0, false)
        .expect("adapter must succeed");
    assert_eq!(out_nw["boundary_integrity_audit"]["boundary_verified"], serde_json::json!(false));
    assert_eq!(
        out_nw["boundary_integrity_audit"]["boundary_verification_status"],
        serde_json::json!("unverified_missing_evidence")
    );
}

/// Review §3 Test 5: Omitting `boundary_verified` in `evaluate_partition_feasibility` MUST NOT
/// default to `true`; it MUST reflect `null` / `unverified_not_provided` and block write!
#[test]
fn stage1_r2_boundary_05_feasibility_missing_boundary_verified_blocks_write() {
    let sc = serde_json::json!({
        "user_intent": "split_enclosed_rooms",
        "existing_room_function": "bedroom",
        "room_polygon": [[0.0, 0.0], [4500.0, 0.0], [4500.0, 4800.0], [0.0, 4800.0]],
        "host_solid_walls": [
            {"id": "W1", "segment": [[0.0, 0.0], [0.0, 4800.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": true, "source_handles": ["H1"]},
            {"id": "W2", "segment": [[4500.0, 0.0], [4500.0, 4800.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": true, "source_handles": ["H2"]}
        ],
        "host_openings": [
            {"id": "E1", "kind": "swing_door", "role": "room_entrance", "is_exterior": false, "segment": [[0.0, 400.0], [0.0, 1300.0]], "access_point": [400.0, 850.0]},
            {"id": "E2", "kind": "swing_door", "role": "room_entrance", "is_exterior": false, "segment": [[0.0, 3400.0], [0.0, 4300.0]], "access_point": [400.0, 3850.0]},
            {"id": "WS", "kind": "window", "role": "exterior_window", "is_exterior": true, "operable": true, "provides_daylight": true, "provides_ventilation": true, "provides_view": true, "segment": [[1200.0, 0.0], [3200.0, 0.0]]},
            {"id": "WN", "kind": "window", "role": "exterior_window", "is_exterior": true, "operable": true, "provides_daylight": true, "provides_ventilation": true, "provides_view": true, "segment": [[1200.0, 4800.0], [3200.0, 4800.0]]}
        ],
        "furniture": [
            {"id": "BED", "kind": "bed", "movable": true, "center": [2600.0, 1000.0], "access_point": [1200.0, 1000.0], "visible_polygons": [[[1800.0, 200.0], [3400.0, 200.0], [3400.0, 1800.0], [1800.0, 1800.0]]], "visible_segments": []}
        ],
        "scan_completeness": {
            "openings_scan_status": "complete_verified",
            "dossier_checked": true,
            "unrecognized_wall_gaps_count": 0,
            "no_exterior_opening_verified": false
        },
        "proposal": {
            "wall_axis_segment": [[0.0, 2600.0], [4500.0, 2600.0]],
            "wall_thickness_mm": 100.0,
            "door_opening_segment": [[1200.0, 2600.0], [2050.0, 2600.0]],
            "door_swing_target_point": [1625.0, 3300.0],
            "door_spec": {"rough_opening_width_mm": 850.0, "jamb_width_mm": 40.0, "clear_width_mm": 770.0, "frame_depth_mm": 110.0, "swing_radius_mm": 770.0},
            "secondary_space_function": "workspace",
            "pass_through_privacy_confirmed": true,
            "max_functional_loss_ratio_pct": 15.0
        }
    });

    let ev = recognition::feasibility::evaluate_partition_feasibility(&sc, (1050.0, 550.0), 750.0, true)
        .expect("feasibility evaluation must succeed");
    assert_eq!(ev["feasible"], serde_json::json!(false));
    assert_eq!(ev["allow_write"], serde_json::json!(false));
    assert!(ev["functional_area_audit"]["boundary_verified"].is_null());
    assert_eq!(
        ev["functional_area_audit"]["boundary_verification_status"],
        serde_json::json!("unverified_not_provided")
    );
    let codes: Vec<&str> = ev["rejection_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["code"].as_str())
        .collect();
    assert!(
        codes.contains(&"ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED"),
        "Missing boundary_verified must block with ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED, got: {codes:?}"
    );
}

/// Review §4 Test: Real adaptive `grid_cell_mm` MUST be emitted from recognition -> takeoff summary
/// (`25 mm` on a small 4m room vs `>= 105 mm` on a 95m multi-plan layout — NEVER hardcoded 25 mm!).
#[test]
fn stage1_r2_grid_cell_mm_emitted_adaptively_small_vs_large_envelope() {
    let small_top: Vec<CadEntity> = vec![
        rect_poly("W1", "NETCAT", 0.0, 0.0, 200.0, 4000.0, vec![]),
        rect_poly("W2", "NETCAT", 4000.0, 0.0, 4200.0, 4000.0, vec![]),
        rect_poly("W3", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        rect_poly("W4", "NETCAT", 0.0, 3800.0, 4200.0, 4000.0, vec![]),
        text_ent("T1", "GHICHU", 1500.0, 1800.0, "PHÒNG NGỦ"),
    ];
    let rep_small = recognize_plan(&small_top, &small_top, &base_opts(), false, vec![]);
    assert_eq!(rep_small.grid_cell_mm, Some(25.0));
    assert_eq!(rep_small.spaces[0].grid_cell_mm, Some(25.0));
    assert!(rep_small.spaces[0].needs_confirmation, "GridEstimate space must keep needs_confirmation=true!");
    let sum_small = recognition::takeoff_summary::build_takeoff_summary(&rep_small, None);
    assert_eq!(sum_small.provenance_summary.grid_cell_mm, Some(25.0));
    assert_eq!(sum_small.spaces[0].grid_cell_mm, Some(25.0));
    assert_eq!(sum_small.provenance_summary.confirmed_eligible_space_count, 0);

    let mut large_top = small_top;
    large_top.push(rect_poly("W_FAR", "NETCAT", 94000.0, 0.0, 94200.0, 3000.0, vec![]));
    let rep_large = recognize_plan(&large_top, &large_top, &base_opts(), false, vec![]);
    let g_large = rep_large.grid_cell_mm.expect("Large plan must emit adaptive grid_cell_mm");
    assert!(g_large >= 100.0, "Expected adaptive grid_cell_mm >= 100 mm on 94m plan, got {g_large}");
    assert_eq!(rep_large.spaces[0].grid_cell_mm, Some(g_large));
    let sum_large = recognition::takeoff_summary::build_takeoff_summary(&rep_large, None);
    assert_eq!(sum_large.provenance_summary.grid_cell_mm, Some(g_large));
    assert_eq!(sum_large.spaces[0].grid_cell_mm, Some(g_large));
}

/// Review §6 Transform Regression: Sliding door closure, swing door jamb WC seal, exploded wall-gap
/// windows, and cross-wall opening barrier under 90° / 180° rotation and X / Y mirror!
#[test]
fn stage1_r2_transform_regression_rotations_and_mirrors_on_vector_fixes() {
    let transforms: &[(&str, f64, bool, bool)] = &[
        ("rot90", 90.0, false, false),
        ("rot180", 180.0, false, false),
        ("mirror_x", 0.0, true, false),
        ("mirror_y", 0.0, false, true),
    ];

    // 1. Sliding door closure + exterior balcony label isolation
    let slide_top: Vec<CadEntity> = vec![
        rect_poly("W_WEST", "NETCAT", 0.0, 0.0, 200.0, 3900.0, vec![]),
        rect_poly("W_NORTH", "NETCAT", 0.0, 3700.0, 4400.0, 3900.0, vec![]),
        rect_poly("W_EAST", "NETCAT", 4200.0, 0.0, 4400.0, 3900.0, vec![]),
        rect_poly("W_SOUTH_L", "NETCAT", 0.0, 0.0, 700.0, 200.0, vec![]),
        rect_poly("W_SOUTH_R", "NETCAT", 3700.0, 0.0, 4400.0, 200.0, vec![]),
        block_ref("SLIDE_01", "NCUA", "cualua3canh", 700.0, -350.0, 3700.0, 150.0),
        text_ent("TXT_BED", "GHICHU", 1800.0, 2000.0, "P. NGỦ 1"),
        text_ent("TXT_BAL", "GHICHU", 2000.0, -280.0, "ban công"),
    ];
    let mut slide_exp: Vec<CadEntity> = vec![
        rect_poly("SLIDE_01:J1", "NTBI", 700.0, 50.0, 760.0, 150.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:J2", "NTBI", 3640.0, 50.0, 3700.0, 150.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P1", "LAYER5", 760.0, 65.0, 1740.0, 125.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P2", "LAYER5", 1740.0, 85.0, 2660.0, 145.0, vec!["SLIDE_01".into()]),
        rect_poly("SLIDE_01:P3", "LAYER5", 2660.0, 65.0, 3640.0, 125.0, vec!["SLIDE_01".into()]),
        line_ent("SLIDE_01:ARR", "NET THAY", 2000.0, -350.0, 2400.0, -150.0, vec!["SLIDE_01".into()]),
    ];
    slide_exp.extend(slide_top.clone());

    // 2. Exploded wall-gap windows + cross-wall barrier
    let win_top: Vec<CadEntity> = vec![
        rect_poly("W_WEST_1", "NETCAT", 0.0, 0.0, 200.0, 600.0, vec![]),
        rect_poly("W_WEST_2", "NETCAT", 0.0, 1200.0, 200.0, 2800.0, vec![]),
        rect_poly("W_WEST_3", "NETCAT", 0.0, 3400.0, 200.0, 4200.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 4000.0, 6400.0, 4200.0, vec![]),
        rect_poly("W_E", "NETCAT", 6200.0, 0.0, 6400.0, 4200.0, vec![]),
        rect_poly("W_DIV", "NETCAT", 3000.0, 0.0, 3200.0, 4200.0, vec![]),
        rect_poly("W_SA", "NETCAT", 0.0, 0.0, 3380.0, 200.0, vec![]),
        rect_poly("W_SB", "NETCAT", 4060.0, 0.0, 6400.0, 200.0, vec![]),
        rect_poly("WIN_FRM_1", "NCUA", 0.0, 600.0, 200.0, 1200.0, vec![]),
        rect_poly("WIN_GL1_OUT", "LAYER5", 100.0, 760.0, 150.0, 1040.0, vec![]),
        rect_poly("WIN_GL1_IN", "LAYER5", 120.0, 760.0, 130.0, 1040.0, vec![]),
        rect_poly("WIN_FRM_2", "NCUA", 0.0, 2800.0, 200.0, 3400.0, vec![]),
        line_ent("WIN_GL2_LN", "NCUA", 100.0, 2860.0, 100.0, 3340.0, vec![]),
        rect_poly("WIN_B_OUT", "LAYER5", 3380.0, 75.0, 4060.0, 125.0, vec![]),
        rect_poly("WIN_B_IN", "LAYER5", 3380.0, 95.0, 4060.0, 105.0, vec![]),
        text_ent("TXT_A", "GHICHU", 1400.0, 2000.0, "PHÒNG NGỦ"),
        text_ent("TXT_B", "GHICHU", 4600.0, 2000.0, "SẢNH THANG"),
    ];

    // 3. WC swing door jamb pair + lavabo separation
    let wc_top: Vec<CadEntity> = vec![
        rect_poly("W_W", "NETCAT", 0.0, 0.0, 200.0, 5200.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 5000.0, 4200.0, 5200.0, vec![]),
        rect_poly("W_E", "NETCAT", 4000.0, 0.0, 4200.0, 5200.0, vec![]),
        rect_poly("W_S", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        rect_poly("W_MID_L", "NETCAT", 200.0, 3200.0, 2200.0, 3300.0, vec![]),
        rect_poly("W_MID_R", "NETCAT", 2980.0, 3200.0, 4000.0, 3300.0, vec![]),
        block_ref("WC_DOOR", "NCUA", "sdd", 2200.0, 3200.0, 2980.0, 4000.0),
        block_ref("LAV_01", "TBVS", "lavabo", 3400.0, 3600.0, 3950.0, 4100.0),
        text_ent("TXT_BED", "GHICHU", 1500.0, 1500.0, "PHÒNG NGỦ"),
        text_ent("TXT_WC", "GHICHU", 1000.0, 4200.0, "WC 03"),
    ];
    let mut wc_exp: Vec<CadEntity> = vec![
        rect_poly("WC_DOOR:J1", "NCUA", 2200.0, 3204.0, 2248.0, 3300.0, vec!["WC_DOOR".into()]),
        rect_poly("WC_DOOR:J2", "NCUA", 2932.0, 3204.0, 2980.0, 3300.0, vec!["WC_DOOR".into()]),
        rect_poly("WC_DOOR:LEAF_GL", "NCUA", 2238.0, 3420.0, 2286.0, 3632.0, vec!["WC_DOOR".into()]),
        line_ent("WC_DOOR:LEAF", "NCUA", 2248.0, 3300.0, 2248.0, 4000.0, vec!["WC_DOOR".into()]),
        arc_ent("WC_DOOR:ARC", "NCUA", 2248.0, 3300.0, 700.0, 0.0, std::f64::consts::FRAC_PI_2, vec!["WC_DOOR".into()]),
        rect_poly("LAV_01:BASIN", "TBVS", 3450.0, 3650.0, 3900.0, 4050.0, vec!["LAV_01".into()]),
    ];
    wc_exp.extend(wc_top.clone());

    for &(tag, rot, mx, my) in transforms {
        // Test sliding door closure & balcony isolation
        let st: Vec<CadEntity> = slide_top.iter().map(|e| transform_ent(e, rot, mx, my)).collect();
        let se: Vec<CadEntity> = slide_exp.iter().map(|e| transform_ent(e, rot, mx, my)).collect();
        let rep_s = recognize_plan(&st, &se, &base_opts(), false, vec![]);
        let slider = rep_s
            .openings
            .iter()
            .find(|o| o.provenance.handle == "SLIDE_01")
            .unwrap_or_else(|| panic!("{tag}: SLIDE_01 missing"));
        assert!(slider.closure_line.is_some(), "{tag}: SLIDE_01 missing closure_line");
        let bed = rep_s
            .spaces
            .iter()
            .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
            .unwrap_or_else(|| panic!("{tag}: bedroom missing"));
        assert!(
            !bed.existing_name.as_deref().unwrap_or("").to_lowercase().contains("ban công"),
            "{tag}: balcony label leaked into bedroom: {:?}",
            bed.existing_name
        );

        // Test WC swing door jamb closure & lavabo isolation
        let wct: Vec<CadEntity> = wc_top.iter().map(|e| transform_ent(e, rot, mx, my)).collect();
        let wce: Vec<CadEntity> = wc_exp.iter().map(|e| transform_ent(e, rot, mx, my)).collect();
        let rep_wc = recognize_plan(&wct, &wce, &base_opts(), false, vec![]);
        let wc_door = rep_wc
            .openings
            .iter()
            .find(|o| o.provenance.handle == "WC_DOOR")
            .unwrap_or_else(|| panic!("{tag}: WC_DOOR missing"));
        assert!(wc_door.closure_line.is_some(), "{tag}: WC_DOOR missing closure_line");
        let bed_wc = rep_wc
            .spaces
            .iter()
            .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
            .unwrap_or_else(|| panic!("{tag}: WC test bedroom missing"));
        let wc_sp = rep_wc
            .spaces
            .iter()
            .find(|s| s.existing_name.as_deref().unwrap_or("").contains("WC"))
            .unwrap_or_else(|| panic!("{tag}: WC space missing"));
        assert_ne!(bed_wc.space_id, wc_sp.space_id, "{tag}: bedroom & WC must be separate");
        let lav = rep_wc
            .fixtures
            .iter()
            .find(|f| f.provenance.handle == "LAV_01" || f.category == FixtureCategory::Lavabo)
            .unwrap_or_else(|| panic!("{tag}: LAV_01 missing"));
        assert_eq!(lav.space_id.as_deref(), Some(wc_sp.space_id.as_str()), "{tag}: lavabo must stay in WC");

        // Test exploded wall-gap windows + cross-wall barrier
        let wt: Vec<CadEntity> = win_top.iter().map(|e| transform_ent(e, rot, mx, my)).collect();
        let rep_w = recognize_plan(&wt, &wt, &base_opts(), false, vec![]);
        let w1 = rep_w
            .openings
            .iter()
            .find(|o| o.provenance.handle == "WIN_FRM_1")
            .unwrap_or_else(|| panic!("{tag}: exploded window WIN_FRM_1 missing"));
        assert_eq!(w1.opening_kind, OpeningKind::Window, "{tag}: WIN_FRM_1 kind");
        let w2 = rep_w
            .openings
            .iter()
            .find(|o| o.provenance.handle == "WIN_FRM_2")
            .unwrap_or_else(|| panic!("{tag}: exploded window WIN_FRM_2 missing"));
        assert_eq!(w2.opening_kind, OpeningKind::Window, "{tag}: WIN_FRM_2 kind");
        let room_a = rep_w
            .spaces
            .iter()
            .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
            .unwrap_or_else(|| panic!("{tag}: Room A missing"))
            .space_id
            .clone();
        let room_b = rep_w
            .spaces
            .iter()
            .find(|s| s.existing_name.as_deref().unwrap_or("").contains("SẢNH"))
            .unwrap_or_else(|| panic!("{tag}: Room B missing"))
            .space_id
            .clone();
        let wb = rep_w
            .openings
            .iter()
            .find(|o| o.provenance.handle == "WIN_B_OUT")
            .unwrap_or_else(|| panic!("{tag}: WIN_B_OUT missing"));
        assert_eq!(
            wb.adjacent_space_ids,
            vec![room_b],
            "{tag}: WIN_B_OUT must NOT link across dividing wall into {room_a}: got {:?}",
            wb.adjacent_space_ids
        );
    }

    // Also test 37° arbitrary-angle cross-wall opening barrier & room separation!
    let wt37: Vec<CadEntity> = win_top.iter().map(|e| transform_ent(e, 37.0, false, false)).collect();
    let rep_37 = recognize_plan(&wt37, &wt37, &base_opts(), false, vec![]);
    let ra37 = rep_37
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
        .expect("37deg: Room A must exist");
    let rb37 = rep_37
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("SẢNH"))
        .expect("37deg: Room B must exist");
    assert_ne!(ra37.space_id, rb37.space_id, "37deg: dividing wall must separate rooms");
    if let Some(wb37) = rep_37.openings.iter().find(|o| o.provenance.handle == "WIN_B_OUT") {
        assert!(
            !wb37.adjacent_space_ids.contains(&ra37.space_id),
            "37deg: WIN_B_OUT must NOT link across 37-deg rotated dividing wall into Room A!"
        );
    }
}

/// Corpus-C live regression guard: a swing door block with a hinge jamb AND a same-sized
/// stile/handle rect shifted 43 mm sideways near the tip of the OPEN door leaf MUST NEVER
/// emit a `closure_line` running along the open door leaf (90° wrong!), and MUST still seal
/// the horizontal doorway separating WC from Hall!
#[test]
fn stage1_r2_corpus_c_swing_door_never_pairs_hinge_with_open_leaf_tip_rect() {
    let top: Vec<CadEntity> = vec![
        rect_poly("W_W", "NETCAT", 0.0, 0.0, 200.0, 5000.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 4800.0, 4200.0, 5000.0, vec![]),
        rect_poly("W_E", "NETCAT", 4000.0, 0.0, 4200.0, 5000.0, vec![]),
        rect_poly("W_S", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        // Horizontal wall separating Hall (Y=200..2600) and WC (Y=2700..4800) with 780 mm doorway at X=1500..2280
        rect_poly("W_DIV_L", "NETCAT", 200.0, 2600.0, 1500.0, 2700.0, vec![]),
        rect_poly("W_DIV_R", "NETCAT", 2280.0, 2600.0, 4000.0, 2700.0, vec![]),
        // Swing door swinging NORTH into WC (X=1500..2280, Y=2600..3380)
        block_ref("DR_C", "CUA DI", "123123141", 1500.0, 2600.0, 2280.0, 3380.0),
        text_ent("TXT_HALL", "GHICHU", 1600.0, 1200.0, "SẢNH TẦNG"),
        text_ent("TXT_WC", "GHICHU", 1600.0, 3900.0, "WC 03"),
    ];
    let mut exp: Vec<CadEntity> = vec![
        // Hinge jamb at bottom-left (1500..1550, 2600..2690)
        rect_poly("DR_C:H1", "CUA DI", 1500.0, 2600.0, 1550.0, 2690.0, vec!["DR_C".into()]),
        // Decoy same-sized stile rect shifted +43 mm in X near the TOP of the open door leaf (1543..1593, 3290..3380)!
        rect_poly("DR_C:LEAF_TIP", "CUA DI", 1543.0, 3290.0, 1593.0, 3380.0, vec!["DR_C".into()]),
        // Open leaf vertical line (X=1550, Y=2690..3370) + quarter-circle swing arc (r=680, 0..90 deg)
        line_ent("DR_C:LEAF", "CUA DI", 1550.0, 2690.0, 1550.0, 3370.0, vec!["DR_C".into()]),
        arc_ent(
            "DR_C:ARC",
            "CUA DI",
            1550.0,
            2690.0,
            680.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            vec!["DR_C".into()],
        ),
    ];
    exp.extend(top.clone());

    let rep = recognize_plan(&top, &exp, &base_opts(), false, vec![]);
    let dr = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "DR_C")
        .expect("DR_C must be recognized");
    if let Some((p1, p2)) = dr.closure_line {
        let dx = (p2.x - p1.x).abs();
        let dy = (p2.y - p1.y).abs();
        assert!(
            dx > dy * 3.0,
            "DR_C closure_line must be HORIZONTAL across doorway, NEVER vertical along open leaf! got {:?}",
            (p1, p2)
        );
    }
    let hall = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("SẢNH"))
        .expect("Hall must be separate");
    let wc = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("WC"))
        .expect("WC 03 must be separate (not merged with Hall!)");
    assert_ne!(hall.space_id, wc.space_id);
}

/// Corpus-B/K/E live regression guard:
/// (1) A single-swing door block that ALSO draws a horizontal threshold line between two aligned jambs
///     MUST keep its exact horizontal jamb-pair `closure_line` and separate the adjacent rooms;
/// (2) An Xref-expanded opening whose `handle` already carries the Xref block prefix (`"404F22:4A3B"`)
///     MUST NEVER double the prefix in `autocad_tables` (`"404F22:4A3B [OP-01]"`, NOT `"404F22:404F22:4A3B [OP-01]"`).
#[test]
fn stage1_r2_swing_door_threshold_line_and_xref_cad_table_trace_id_no_double_prefix() {
    let mut xref_door = block_ref("404F22:4A3B", "CUA DI", "sdd", 1500.0, 2600.0, 2300.0, 3400.0);
    xref_door.block_instance_path = vec!["404F22".into()];

    let top: Vec<CadEntity> = vec![
        rect_poly("W_W", "NETCAT", 0.0, 0.0, 200.0, 5000.0, vec![]),
        rect_poly("W_N", "NETCAT", 0.0, 4800.0, 4200.0, 5000.0, vec![]),
        rect_poly("W_E", "NETCAT", 4000.0, 0.0, 4200.0, 5000.0, vec![]),
        rect_poly("W_S", "NETCAT", 0.0, 0.0, 4200.0, 200.0, vec![]),
        rect_poly("W_DIV_L", "NETCAT", 200.0, 2600.0, 1500.0, 2700.0, vec![]),
        rect_poly("W_DIV_R", "NETCAT", 2300.0, 2600.0, 4000.0, 2700.0, vec![]),
        xref_door,
        text_ent("TXT_HALL", "GHICHU", 1600.0, 1200.0, "SẢNH"),
        text_ent("TXT_BED", "GHICHU", 1600.0, 3900.0, "PHÒNG NGỦ"),
    ];
    let mut exp: Vec<CadEntity> = vec![
        // Two aligned horizontal jambs at X=1500..1550 and X=2250..2300, Y=2600..2700
        rect_poly("404F22:4A3B:J1", "CUA DI", 1500.0, 2600.0, 1550.0, 2700.0, vec!["404F22".into(), "4A3B".into()]),
        rect_poly("404F22:4A3B:J2", "CUA DI", 2250.0, 2600.0, 2300.0, 2700.0, vec!["404F22".into(), "4A3B".into()]),
        // Horizontal threshold line drawn BEFORE the open leaf line (previously tricked open_leaf_unit!)
        line_ent("404F22:4A3B:THRESH", "CUA DI", 1550.0, 2690.0, 2250.0, 2690.0, vec!["404F22".into(), "4A3B".into()]),
        // Open door leaf + swing arc
        line_ent("404F22:4A3B:LEAF", "CUA DI", 1550.0, 2690.0, 1550.0, 3390.0, vec!["404F22".into(), "4A3B".into()]),
        arc_ent(
            "404F22:4A3B:ARC",
            "CUA DI",
            1550.0,
            2690.0,
            700.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            vec!["404F22".into(), "4A3B".into()],
        ),
    ];
    exp.extend(top.clone());

    let rep = recognize_plan(&top, &exp, &base_opts(), false, vec![]);
    let dr = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "404F22:4A3B")
        .expect("Xref door 404F22:4A3B must be recognized");
    let (p1, p2) = dr.closure_line.expect("Threshold-line swing door MUST keep jamb closure_line");
    assert!(
        (p2.x - p1.x).abs() > 700.0 && (p2.y - p1.y).abs() < 20.0,
        "Jamb closure_line must be horizontal across jambs, got {:?}",
        (p1, p2)
    );
    let hall = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("SẢNH"))
        .expect("Hall must exist");
    let bed = rep
        .spaces
        .iter()
        .find(|s| s.existing_name.as_deref().unwrap_or("").contains("NGỦ"))
        .expect("Bedroom must be separate from Hall");
    assert_ne!(hall.space_id, bed.space_id);

    let door_tbl = rep
        .autocad_tables
        .iter()
        .find(|t| t.title.to_uppercase().contains("CỬA"))
        .expect("Door CAD table must exist");
    let row = door_tbl
        .rows
        .iter()
        .find(|r| r.last().map(|s| s.contains("404F22:4A3B")).unwrap_or(false))
        .expect("Door CAD table must contain 404F22:4A3B row");
    let trace_cell = row.last().unwrap();
    assert!(
        !trace_cell.contains("404F22:404F22"),
        "CAD table trace_id MUST NOT double Xref prefix! got: {trace_cell}"
    );
    assert!(
        trace_cell.starts_with("404F22:4A3B ["),
        "CAD table trace_id should be '404F22:4A3B [OP-xx]', got: {trace_cell}"
    );
}
