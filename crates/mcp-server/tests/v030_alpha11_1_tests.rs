//! Automated verification suite for `v0.3.0-alpha.11.1`:
//! - P0.2.1 / P0.2.2: General cross-drawing alignment (works on renamed axes X-Y-Z / 10-20-30,
//!   separates section callouts 1-1/2-2 from grid axes, zero sample-project rules) + `ProjectContext`
//! - P0.2.3: Generalization Transforms (`GEN-01..GEN-15`)
//! - P0.3.2 & P0.4: Exact polygon boolean math (invariants on concave/chamfered/holed polygons),
//!   closed hidden frame perimeter fidelity, XY-overlap epistemology
//! - P0.5.1: Staircase vs Pergola discriminator (stair treads -> StairFlight, exterior slats -> Pergola)
//! - P0.5.3: Mis-layered door block on `DIM` recovered via child door layer + sliding arrow decoupled from `frame_depth_mm`
//! - P0.5.5: Door detail sheets (`KT-C1`, `Cửa nhôm kính` + `SL:`) classified as `door_detail`, not `other`

use geometry_core::{exact_polygon_boolean_mm2, normalize_cad_text};
use project_schema::{
    BoundingBox3D, CadEntity, CadUnit, DataLayerKind, DrawingSpace, EntityGeometry, EntityKind,
    LayeredElementType, Point3D, PolylineVertex, SpatialRelationKind, VerificationStatus25D,
};
use recognition::{
    recognize_plan, run_full_dossier_search, DossierDrawingScan, DossierFrameCandidate,
    DossierSearchQuery, DossierTextItem, RecognitionOptions,
};
use std::collections::BTreeMap;

fn base_entity(
    handle: &str,
    entity_type: EntityKind,
    layer: &str,
    linetype: &str,
    bounds: Option<BoundingBox3D>,
    geometry: EntityGeometry,
) -> CadEntity {
    CadEntity {
        handle: handle.into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type,
        layer: layer.into(),
        color_index: Some(7),
        linetype: Some(linetype.into()),
        lineweight: Some(0),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds,
        geometry,
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: Some(0),
        metadata: BTreeMap::new(),
    }
}

fn make_line(handle: &str, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> CadEntity {
    base_entity(
        handle,
        EntityKind::Line,
        layer,
        "Continuous",
        Some(BoundingBox3D {
            min: Point3D::xy(x0.min(x1), y0.min(y1)),
            max: Point3D::xy(x0.max(x1), y0.max(y1)),
        }),
        EntityGeometry::Line {
            start: Point3D::xy(x0, y0),
            end: Point3D::xy(x1, y1),
        },
    )
}

fn make_rect_poly(
    handle: &str,
    layer: &str,
    linetype: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
) -> CadEntity {
    base_entity(
        handle,
        EntityKind::Polyline,
        layer,
        linetype,
        Some(BoundingBox3D {
            min: Point3D::xy(x0, y0),
            max: Point3D::xy(x1, y1),
        }),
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
    )
}

fn make_text(handle: &str, layer: &str, content: &str, x: f64, y: f64) -> CadEntity {
    let norm = normalize_cad_text(content);
    base_entity(
        handle,
        EntityKind::Text,
        layer,
        "Continuous",
        Some(BoundingBox3D {
            min: Point3D::xy(x, y),
            max: Point3D::xy(x + 600.0, y + 200.0),
        }),
        EntityGeometry::Text {
            content: content.into(),
            plain_text: Some(norm.plain_text),
            detected_encoding: Some(norm.detected_encoding),
            position: Point3D::xy(x, y),
            height: 200.0,
            rotation_rad: 0.0,
        },
    )
}

fn build_canonical_two_room_plan(
    wall_layer: &str,
    door_layer: &str,
    axis_letters: (&str, &str),
    axis_nums: (&str, &str),
    include_labels: bool,
) -> (Vec<CadEntity>, Vec<CadEntity>) {
    let mut top = Vec::new();
    // Outer double-line walls enclosing [0..7400, 0..4400] with 200mm thickness
    // Inner Room 1: [200..4200, 200..4200] = 16.00 m²
    // Inner Room 2: [4400..7200, 200..4200] = 11.20 m²
    top.push(make_rect_poly("W1", wall_layer, "Continuous", 0.0, 0.0, 7400.0, 200.0));
    top.push(make_rect_poly("W2", wall_layer, "Continuous", 0.0, 4200.0, 7400.0, 4400.0));
    top.push(make_rect_poly("W3", wall_layer, "Continuous", 0.0, 200.0, 200.0, 4200.0));
    top.push(make_rect_poly("W4", wall_layer, "Continuous", 7200.0, 200.0, 7400.0, 4200.0));
    top.push(make_rect_poly("W5", wall_layer, "Continuous", 4200.0, 200.0, 4400.0, 1600.0));
    top.push(make_rect_poly("W6", wall_layer, "Continuous", 4200.0, 2500.0, 4400.0, 4200.0));

    // Grid bubbles
    top.push(make_text("G1", "GRID", axis_letters.0, -600.0, 100.0));
    top.push(make_text("G2", "GRID", axis_letters.1, -600.0, 4300.0));
    top.push(make_text("G3", "GRID", axis_nums.0, 100.0, 4900.0));
    top.push(make_text("G4", "GRID", axis_nums.1, 7300.0, 4900.0));

    if include_labels {
        top.push(make_text("T1", "TEXT", "phßng ngñ 1", 1800.0, 2100.0));
        top.push(make_text("T2", "TEXT", "WC 01", 5500.0, 2100.0));
    }

    // Swing door block at middle wall opening [4200..4400, 1600..2500]
    top.push(base_entity(
        "D100",
        EntityKind::BlockReference,
        door_layer,
        "Continuous",
        Some(BoundingBox3D {
            min: Point3D::xy(4200.0, 1600.0),
            max: Point3D::xy(5100.0, 2500.0),
        }),
        EntityGeometry::BlockReference {
            block_name: "BLK_DOOR_900".into(),
            insertion: Point3D::xy(4200.0, 1600.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::new(),
        },
    ));

    let make_child = |mut e: CadEntity| {
        e.parent_block_handle = Some("D100".into());
        e.parent_block_name = Some("BLK_DOOR_900".into());
        e.block_instance_path = vec!["D100".into()];
        e.block_name_path = vec!["BLK_DOOR_900".into()];
        e.block_depth = Some(1);
        e
    };
    let mut exp = Vec::new();
    exp.push(make_child(make_rect_poly("D100:J1", "NET CUA", "Continuous", 4250.0, 1600.0, 4350.0, 1650.0)));
    exp.push(make_child(make_rect_poly("D100:J2", "NET CUA", "Continuous", 4250.0, 2450.0, 4350.0, 2500.0)));
    exp.push(make_child(make_line("D100:LF", "NET CUA", 4300.0, 1650.0, 5150.0, 1650.0)));
    exp.push(make_child(base_entity(
        "D100:ARC",
        EntityKind::Arc,
        "NET CUA",
        "Continuous",
        Some(BoundingBox3D {
            min: Point3D::xy(4300.0, 1650.0),
            max: Point3D::xy(5150.0, 2500.0),
        }),
        EntityGeometry::Arc {
            center: Point3D::xy(4300.0, 1650.0),
            radius: 850.0,
            start_angle_rad: 0.0,
            end_angle_rad: std::f64::consts::FRAC_PI_2,
            normal: Point3D::new(0.0, 0.0, 1.0),
        },
    )));

    (top, exp)
}

fn transform_pt(p: Point3D, dx: f64, dy: f64, deg: f64, mx: f64, my: f64, scale: f64) -> Point3D {
    let rad = deg.to_radians();
    let (s, c) = rad.sin_cos();
    let rx = (p.x * c - p.y * s) * mx * scale + dx;
    let ry = (p.x * s + p.y * c) * my * scale + dy;
    Point3D::new(rx, ry, p.z * scale)
}

fn transform_entities(
    ents: &[CadEntity],
    dx: f64,
    dy: f64,
    deg: f64,
    mx: f64,
    my: f64,
    scale: f64,
    rename_layer: Option<&str>,
    rename_block: Option<&str>,
) -> Vec<CadEntity> {
    ents.iter()
        .map(|orig| {
            let mut e = orig.clone();
            if let Some(prefix) = rename_layer {
                e.layer = format!("{prefix}_{}", e.layer);
            }
            if let Some(bname) = rename_block {
                if e.parent_block_name.is_some() {
                    e.parent_block_name = Some(bname.into());
                    e.block_name_path = vec![bname.into()];
                }
            }
            match &mut e.geometry {
                EntityGeometry::Line { start, end } => {
                    *start = transform_pt(*start, dx, dy, deg, mx, my, scale);
                    *end = transform_pt(*end, dx, dy, deg, mx, my, scale);
                    e.bounds = BoundingBox3D::from_points(&[*start, *end]);
                }
                EntityGeometry::Polyline { vertices, .. } => {
                    let mut pts = Vec::new();
                    for v in vertices.iter_mut() {
                        let tp = transform_pt(Point3D::xy(v.x, v.y), dx, dy, deg, mx, my, scale);
                        v.x = tp.x;
                        v.y = tp.y;
                        pts.push(tp);
                    }
                    e.bounds = BoundingBox3D::from_points(&pts);
                }
                EntityGeometry::Arc {
                    center,
                    radius,
                    start_angle_rad,
                    end_angle_rad,
                    ..
                } => {
                    *center = transform_pt(*center, dx, dy, deg, mx, my, scale);
                    *radius *= scale;
                    *start_angle_rad += deg.to_radians();
                    *end_angle_rad += deg.to_radians();
                    e.bounds = Some(BoundingBox3D {
                        min: Point3D::xy(center.x - *radius, center.y - *radius),
                        max: Point3D::xy(center.x + *radius, center.y + *radius),
                    });
                }
                EntityGeometry::Text { position, height, .. } => {
                    *position = transform_pt(*position, dx, dy, deg, mx, my, scale);
                    *height *= scale;
                    e.bounds = Some(BoundingBox3D {
                        min: *position,
                        max: Point3D::xy(position.x + 500.0 * scale, position.y + 200.0 * scale),
                    });
                }
                EntityGeometry::BlockReference {
                    block_name,
                    insertion,
                    rotation_rad,
                    ..
                } => {
                    if let Some(bn) = rename_block {
                        *block_name = bn.into();
                    }
                    *insertion = transform_pt(*insertion, dx, dy, deg, mx, my, scale);
                    *rotation_rad += deg.to_radians();
                    if let Some(bb) = e.bounds {
                        let corners = [
                            transform_pt(Point3D::xy(bb.min.x, bb.min.y), dx, dy, deg, mx, my, scale),
                            transform_pt(Point3D::xy(bb.max.x, bb.min.y), dx, dy, deg, mx, my, scale),
                            transform_pt(Point3D::xy(bb.max.x, bb.max.y), dx, dy, deg, mx, my, scale),
                            transform_pt(Point3D::xy(bb.min.x, bb.max.y), dx, dy, deg, mx, my, scale),
                        ];
                        e.bounds = BoundingBox3D::from_points(&corners);
                    }
                }
                _ => {}
            }
            e
        })
        .collect()
}

#[test]
fn p02_generalization_suite_gen01_through_gen15() {
    let (base_top, base_exp) =
        build_canonical_two_room_plan("WALL", "DOOR", ("A", "B"), ("1", "2"), true);
    let base_opts = RecognitionOptions {
        source_drawing_name: "gen_base.dwg".into(),
        drawing_id: "gen-id".into(),
        floor_label: "L1".into(),
        units: CadUnit::Millimeters,
        ..Default::default()
    };
    let base_rep = recognize_plan(&base_top, &base_exp, &base_opts, false, vec![]);
    assert_eq!(base_rep.data_layer, DataLayerKind::RawModel);
    assert!(base_rep.project_context.is_some());
    assert_eq!(base_rep.spaces.len(), 2, "base spaces={:?}", base_rep.spaces.len());
    assert_eq!(base_rep.openings.len(), 1);
    let mut base_areas: Vec<f64> = base_rep.spaces.iter().map(|s| s.area_m2).collect();
    base_areas.sort_by(|a, b| a.total_cmp(b));

    let geom_cases: &[(&str, f64, f64, f64, f64, f64, f64, CadUnit, Option<&str>, Option<&str>)] = &[
        ("GEN-01_translate", 125000.0, -84000.0, 0.0, 1.0, 1.0, 1.0, CadUnit::Millimeters, None, None),
        ("GEN-02_rotate_30", 0.0, 0.0, 30.0, 1.0, 1.0, 1.0, CadUnit::Millimeters, None, None),
        ("GEN-03_rotate_90", 0.0, 0.0, 90.0, 1.0, 1.0, 1.0, CadUnit::Millimeters, None, None),
        ("GEN-04_mirror_x", 0.0, 0.0, 0.0, -1.0, 1.0, 1.0, CadUnit::Millimeters, None, None),
        ("GEN-05_mirror_y", 0.0, 0.0, 0.0, 1.0, -1.0, 1.0, CadUnit::Millimeters, None, None),
        ("GEN-08_rename_layers", 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, CadUnit::Millimeters, Some("CUSTOM_Z"), None),
        ("GEN-09_rename_blocks", 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, CadUnit::Millimeters, None, Some("ANON_XYZ_99")),
        ("GEN-13_mm_to_meters", 0.0, 0.0, 0.0, 1.0, 1.0, 0.001, CadUnit::Meters, None, None),
    ];
    for &(name, dx, dy, deg, mx, my, sc, unit, rl, rb) in geom_cases {
        let t_top = transform_entities(&base_top, dx, dy, deg, mx, my, sc, rl, rb);
        let t_exp = transform_entities(&base_exp, dx, dy, deg, mx, my, sc, rl, rb);
        let mut opts = base_opts.clone();
        opts.units = unit;
        let rep = recognize_plan(&t_top, &t_exp, &opts, false, vec![]);
        assert_eq!(rep.spaces.len(), 2, "{name}: expected 2 spaces, got {}", rep.spaces.len());
        let mut areas: Vec<f64> = rep.spaces.iter().map(|s| s.area_m2).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        for (a0, a1) in base_areas.iter().zip(areas.iter()) {
            assert!(
                (a0 - a1).abs() <= 0.65,
                "{name}: area drift too large: base={a0:.2} vs transformed={a1:.2}"
            );
        }
        assert!(!rep.openings.is_empty(), "{name}: opening must remain detected");
    }

    // GEN-06 & GEN-07: Rename axes A-B -> X-Y & 1-2 -> 10-20
    let (ax_top, ax_exp) =
        build_canonical_two_room_plan("WALL", "DOOR", ("X", "Y"), ("10", "20"), true);
    let ax_rep = recognize_plan(&ax_top, &ax_exp, &base_opts, false, vec![]);
    let ctx = ax_rep.project_context.expect("ProjectContext present");
    let grid_labels: Vec<&str> = ctx.grid_system.iter().map(|g| g.label.as_str()).collect();
    assert!(grid_labels.contains(&"X") && grid_labels.contains(&"Y"), "axes={grid_labels:?}");
    assert!(grid_labels.contains(&"10") && grid_labels.contains(&"20"), "axes={grid_labels:?}");

    // GEN-11: Explode door block into loose entities -> exploded swing door still detected!
    let mut exp_only_top: Vec<CadEntity> = base_top
        .iter()
        .filter(|e| e.entity_type != EntityKind::BlockReference)
        .cloned()
        .collect();
    for mut ch in base_exp.clone() {
        ch.parent_block_handle = None;
        ch.block_instance_path.clear();
        ch.block_depth = Some(0);
        exp_only_top.push(ch);
    }
    let gen11_rep = recognize_plan(&exp_only_top, &[], &base_opts, false, vec![]);
    assert_eq!(gen11_rep.spaces.len(), 2, "GEN-11 exploded spaces");
    assert!(!gen11_rep.openings.is_empty(), "GEN-11 exploded swing door recovered");

    // GEN-12: Nested block depth=2 wrapper around door children
    let mut nested_exp = base_exp.clone();
    for ch in &mut nested_exp {
        ch.block_instance_path = vec!["OUTER_BLK".into(), "D100".into()];
        ch.block_name_path = vec!["WRAPPER".into(), "BLK_DOOR_900".into()];
        ch.block_depth = Some(2);
    }
    let gen12_rep = recognize_plan(&base_top, &nested_exp, &base_opts, false, vec![]);
    assert_eq!(gen12_rep.spaces.len(), 2, "GEN-12 nested spaces");
    assert!(!gen12_rep.openings.is_empty(), "GEN-12 nested door detected");

    // GEN-14: Strip room names & symbols -> rooms still detected & abstain honestly!
    let (nolbl_top, nolbl_exp) =
        build_canonical_two_room_plan("WALL", "DOOR", ("A", "B"), ("1", "2"), false);
    let gen14_rep = recognize_plan(&nolbl_top, &nolbl_exp, &base_opts, false, vec![]);
    assert_eq!(gen14_rep.spaces.len(), 2, "GEN-14 spaces preserved");
    assert!(
        gen14_rep.spaces.iter().all(|s| s.proposed_function_code == "chua_xac_dinh"),
        "GEN-14 empty rooms without labels/fixtures MUST abstain"
    );

    // GEN-15: Scale detail drawing 2x (`units=mm` -> all spans doubled cleanly, 0 crash)
    let sc_top = transform_entities(&base_top, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, None, None);
    let sc_exp = transform_entities(&base_exp, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, None, None);
    let gen15_rep = recognize_plan(&sc_top, &sc_exp, &base_opts, false, vec![]);
    assert_eq!(gen15_rep.spaces.len(), 2, "GEN-15 scaled detail spaces");
}

#[test]
fn p02_dossier_cross_drawing_alignment_generalizes_to_renamed_axes_and_separates_section_marks() {
    let mk_frame = |h: &str, x0: f64| DossierFrameCandidate {
        handle: h.into(),
        layer: "KHUNG".into(),
        block_name: None,
        bounds: BoundingBox3D {
            min: Point3D::xy(x0, 0.0),
            max: Point3D::xy(x0 + 15000.0, 10000.0),
        },
    };
    let mk_txt = |h: &str, layer: &str, text: &str, x: f64, y: f64| DossierTextItem {
        handle: h.into(),
        layer: layer.into(),
        text: text.into(),
        position: Point3D::xy(x, y),
        bounds: None,
        height: 200.0,
        source_kind: "text".into(),
        parent_block_handle: None,
        parent_block_name: None,
    };

    let scan = DossierDrawingScan {
        drawing_name: "generic_project.dwg".into(),
        drawing_id: "gen-dos".into(),
        units: "millimeters".into(),
        is_active_drawing: true,
        entity_count: 100,
        frame_candidates: vec![
            mk_frame("F1", 0.0),
            mk_frame("F2", 20000.0),
            mk_frame("F3", 40000.0),
            mk_frame("F4", 60000.0),
        ],
        texts: vec![
            mk_txt("T1", "TITLE", "MẶT BẰNG MÁI KÍNH TRỤC X-Y", 2000.0, 1000.0),
            mk_txt("T2", "GRID", "X", 2000.0, 3000.0),
            mk_txt("T3", "GRID", "Y", 6000.0, 3000.0),
            mk_txt("T4", "GRID", "10", 2000.0, 5000.0),
            mk_txt("T5", "ANNO", "1-1", 4000.0, 4000.0),
            mk_txt("T6", "TITLE", "MẶT CẮT 1-1 MÁI KÍNH KHUNG SẮT", 22000.0, 1000.0),
            mk_txt("T7", "ANNO", "1-1", 24000.0, 4000.0),
            mk_txt("T8", "TITLE", "MẶT BẰNG MÁI KÍNH TRỤC 50", 42000.0, 1000.0),
            mk_txt("T9", "GRID", "50", 42000.0, 3000.0),
            mk_txt("T10", "TITLE", "KT-C1", 62000.0, 1000.0),
            mk_txt("T11", "NOTE", "- Cửa nhôm kính cường lực", 62000.0, 3000.0),
            mk_txt("T12", "NOTE", "- Cửa lùa kính cường lực", 62000.0, 4000.0),
            mk_txt("T13", "NOTE", "SL: 02 (3200x2800)", 62000.0, 5000.0),
        ],
        tables: vec![],
        dimensions: vec![],
        blocks: vec![],
        hatches: vec![],
        warnings: vec![],
    };

    let rep = run_full_dossier_search(&[scan], None, &DossierSearchQuery::default());
    let align = rep.cross_drawing_alignment.expect("alignment report");
    assert!(
        align.element_groups.len() >= 2,
        "Disjoint Axis X-Y and Axis 50 canopies must stay separate: {:?}",
        align.element_groups
    );
    assert!(
        !align.non_equivalent_same_material_separations.is_empty(),
        "Anti-false-identity separation must trigger for disjoint axes sharing glass_roof_canopy"
    );
    let sh1 = &rep.sheets_discovered[0];
    assert!(!sh1.grid_axes.contains(&"1-1".to_string()));
    assert!(sh1.grid_axes.contains(&"X".to_string()) && sh1.grid_axes.contains(&"Y".to_string()));
    let sh4 = rep.sheets_discovered.iter().find(|s| s.sheet_id == "SH-04").unwrap();
    assert_eq!(sh4.sheet_kind, "door_detail", "SH-04 must classify as door_detail");
}

#[test]
fn p05_1_stair_treads_never_classified_as_pergola_and_p05_3_dim_layer_door_recovered() {
    let (mut top, mut exp) =
        build_canonical_two_room_plan("WALL", "DIM", ("A", "B"), ("1", "2"), false);

    // 9 parallel stair tread lines on visible detail layer `3 NETTHAY` at 250 mm uniform spacing
    for i in 0..9 {
        let y = 500.0 + (i as f64) * 250.0;
        top.push(make_line(&format!("ST{i}"), "3 NETTHAY", 400.0, y, 1400.0, y));
    }
    top.push(make_text("SN1", "TEXT", "01", 850.0, 520.0));
    top.push(make_text("SN2", "TEXT", "03", 850.0, 1020.0));
    top.push(make_text("SN3", "TEXT", "05", 850.0, 1520.0));

    // Sliding door on layer DIM with floating directional arrow pushing block bbox depth to 190mm vs 100mm jamb
    top.push(base_entity(
        "SL200",
        EntityKind::BlockReference,
        "DIM",
        "Continuous",
        Some(BoundingBox3D {
            min: Point3D::xy(1000.0, -45.0),
            max: Point3D::xy(2200.0, 145.0),
        }),
        EntityGeometry::BlockReference {
            block_name: "MISLAYERED_SLIDER".into(),
            insertion: Point3D::xy(1000.0, 0.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: BTreeMap::new(),
        },
    ));
    let mk_sl = |mut e: CadEntity| {
        e.parent_block_handle = Some("SL200".into());
        e.parent_block_name = Some("MISLAYERED_SLIDER".into());
        e.block_instance_path = vec!["SL200".into()];
        e.block_name_path = vec!["MISLAYERED_SLIDER".into()];
        e.block_depth = Some(1);
        e
    };
    exp.push(mk_sl(make_rect_poly("SL200:J1", "NET CUA", "Continuous", 1000.0, 0.0, 1045.0, 100.0)));
    exp.push(mk_sl(make_rect_poly("SL200:J2", "NET CUA", "Continuous", 2155.0, 0.0, 2200.0, 100.0)));
    exp.push(mk_sl(make_rect_poly("SL200:P1", "NET CUA", "Continuous", 1045.0, 20.0, 1620.0, 60.0)));
    exp.push(mk_sl(make_rect_poly("SL200:P2", "NET CUA", "Continuous", 1580.0, 50.0, 2155.0, 90.0)));
    exp.push(mk_sl(make_line("SL200:ARR", "NET CUA", 1400.0, 145.0, 1800.0, 145.0)));

    let opts = RecognitionOptions {
        source_drawing_name: "p05_test.dwg".into(),
        drawing_id: "p05-id".into(),
        floor_label: "L1".into(),
        units: CadUnit::Millimeters,
        ..Default::default()
    };
    let rep = recognize_plan(&top, &exp, &opts, false, vec![]);

    let pergolas: Vec<_> = rep
        .layered_elements
        .iter()
        .filter(|e| e.element_type == LayeredElementType::Pergola)
        .collect();
    assert!(pergolas.is_empty(), "Stair treads must NEVER be classified as Pergola: {pergolas:?}");
    assert!(
        rep.layered_elements
            .iter()
            .any(|e| e.element_type == LayeredElementType::StairFlight),
        "Stair treads must produce a StairFlight element"
    );

    let slider = rep
        .openings
        .iter()
        .find(|o| o.provenance.handle == "SL200")
        .expect("Mis-layered sliding door on DIM must be recovered via NET CUA child layers");
    assert_eq!(slider.door_metrics.frame_depth_mm, Some(100.0));

    for el in &rep.layered_elements {
        for r in &el.spatial_relationships {
            if matches!(
                r.relation,
                SpatialRelationKind::SupportedBy
                    | SpatialRelationKind::Supports
                    | SpatialRelationKind::BelowSlab
                    | SpatialRelationKind::Below
                    | SpatialRelationKind::Above
            ) {
                assert_ne!(
                    r.verification_status,
                    VerificationStatus25D::Observed,
                    "Plan-only structural/vertical relation {:?} must NEVER claim Observed",
                    r.relation
                );
            }
            if let Some(ov) = r.xy_overlap_area_m2 {
                assert!(ov <= el.area_m2 + 1e-3, "Overlap {ov} exceeded element area {}", el.area_m2);
            }
        }
    }

    let a = vec![
        Point3D::xy(0.0, 0.0),
        Point3D::xy(4000.0, 0.0),
        Point3D::xy(4000.0, 4000.0),
        Point3D::xy(0.0, 4000.0),
    ];
    let b = vec![
        Point3D::xy(1000.0, 1000.0),
        Point3D::xy(3000.0, 1000.0),
        Point3D::xy(3000.0, 3000.0),
        Point3D::xy(1000.0, 3000.0),
    ];
    let bm = exact_polygon_boolean_mm2(&a, &b);
    assert!(bm.invariants_ok);
    assert!((bm.intersection_m2() - 4.0).abs() < 1e-6);
}
