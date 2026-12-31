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
