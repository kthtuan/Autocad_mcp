//! In-memory simulated AutoCAD bridge for automated unit, integration,
//! protocol, safety (locked layers, Xrefs, drawing switches, disconnect), and
//! 1k/10k/100k performance tests without requiring a live AutoCAD process.

use crate::transport::BridgeTransport;
use async_trait::async_trait;
use geometry_core::{compute_bounds, distance_2d, rotate_point_z, scale_point};
use project_schema::{
    AssignPersistentIdsResult, AssignedPersistentId, BlockInfo, BlocksResult, BridgeRequest,
    BridgeResponse, CadEntity, CadOperation, CadUnit, CaptureViewResult, CoordinateSystem,
    DrawingInfo, DrawingSpace, EntityGeometry, EntityKind, EntityQueryFilter, ErrorCode,
    ExecuteBatchParams, ExecuteBatchResult, InspectBlockDefinitionResult, InspectEntitiesResult,
    LayerInfo, LayerMutationAction, LayersResult, LayoutInfo, ListLayoutsResult,
    OpenDrawingsResult, PermissionMode, Point3D, QueryEntitiesResult, RemoteStatusResult,
    RollbackParams, RollbackResult, SaveDrawingResult, SelectionResult, StructuredError,
    BRIDGE_PROTOCOL_VERSION,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::RwLock;

#[derive(Debug, Clone)]
struct RollbackRecord {
    drawing_id: String,
    created_handles: Vec<String>,
    created_post_states: HashMap<String, CadEntity>,
    modified_snapshots: Vec<CadEntity>,
    modified_post_states: HashMap<String, CadEntity>,
    deleted_snapshots: Vec<CadEntity>,
    created_layers: Vec<String>,
    modified_layer_snapshots: Vec<LayerInfo>,
    /// Pairs of `(old_name, new_name)` for layer renames so rollback restores both layer names and entity references.
    renamed_layers: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
struct MockDrawing {
    info: DrawingInfo,
    layers: HashMap<String, LayerInfo>,
    blocks: Vec<BlockInfo>,
    entities: HashMap<String, CadEntity>,
    selection: Vec<String>,
    next_handle: u64,
}

impl MockDrawing {
    fn new(id: &str, name: &str, active: bool) -> Self {
        let mut layers = HashMap::new();
        layers.insert(
            "0".into(),
            LayerInfo {
                name: "0".into(),
                color_index: 7,
                linetype: "Continuous".into(),
                lineweight: -3,
                is_off: false,
                is_frozen: false,
                is_locked: false,
                is_plottable: true,
                is_xref_dependent: false,
                entity_count: 0,
            },
        );
        layers.insert(
            "a-wall".into(),
            LayerInfo {
                name: "A-WALL".into(),
                color_index: 1,
                linetype: "Continuous".into(),
                lineweight: 35,
                is_off: false,
                is_frozen: false,
                is_locked: false,
                is_plottable: true,
                is_xref_dependent: false,
                entity_count: 0,
            },
        );
        layers.insert(
            "a-locked".into(),
            LayerInfo {
                name: "A-LOCKED".into(),
                color_index: 8,
                linetype: "Continuous".into(),
                lineweight: 25,
                is_off: false,
                is_frozen: false,
                is_locked: true,
                is_plottable: true,
                is_xref_dependent: false,
                entity_count: 0,
            },
        );

        let info = DrawingInfo {
            drawing_id: id.to_string(),
            drawing_token: format!("mock:{id}:1"),
            name: name.to_string(),
            path: None,
            is_active: active,
            is_read_only: false,
            is_modified: false,
            units: CadUnit::Millimeters,
            active_space: DrawingSpace::ModelSpace,
            model_space_entity_count: 0,
            layer_count: layers.len() as u64,
            block_count: 1,
            extents: None,
            ucs: CoordinateSystem::default(),
            revision: 1,
            fingerprint_guid: Some(format!("mock-fp-{id}")),
            version_guid: Some(format!("mock-ver-{id}-1")),
            undo_recording_enabled: true,
        };

        let blocks = vec![BlockInfo {
            name: "DOOR-900".into(),
            handle: "B100".into(),
            is_anonymous: false,
            is_layout: false,
            is_from_xref: false,
            is_dynamic: false,
            entity_count: 4,
            reference_count: 0,
            attribute_tags: vec!["TAG".into(), "WIDTH".into()],
            nested_block_names: vec![],
        }];

        Self {
            info,
            layers,
            blocks,
            entities: HashMap::new(),
            selection: Vec::new(),
            next_handle: 0x1000,
        }
    }

    fn alloc_handle(&mut self) -> String {
        let h = format!("{:X}", self.next_handle);
        self.next_handle += 1;
        h
    }

    fn bump_revision(&mut self) {
        self.info.revision += 1;
        self.info.is_modified = true;
        self.info.drawing_token = format!("mock:{}:{}", self.info.drawing_id, self.info.revision);
        self.info.model_space_entity_count = self.entities.len() as u64;
        self.info.layer_count = self.layers.len() as u64;
        self.recompute_layer_counts();
    }

    fn recompute_layer_counts(&mut self) {
        for layer in self.layers.values_mut() {
            layer.entity_count = 0;
        }
        for ent in self.entities.values() {
            if let Some(layer) = self.layers.get_mut(&ent.layer.to_lowercase()) {
                layer.entity_count += 1;
            }
        }
    }

    fn ensure_layer(&mut self, name: &str) -> Result<String, StructuredError> {
        let key = name.to_lowercase();
        if let Some(existing) = self.layers.get(&key) {
            if existing.is_locked {
                return Err(StructuredError::new(
                    ErrorCode::LayerLocked,
                    format!("Layer '{}' is locked.", existing.name),
                )
                .with_layer(existing.name.clone()));
            }
            if existing.is_xref_dependent {
                return Err(StructuredError::new(
                    ErrorCode::XrefReadOnly,
                    format!("Layer '{}' is Xref-dependent.", existing.name),
                )
                .with_layer(existing.name.clone()));
            }
            return Ok(existing.name.clone());
        }
        let info = LayerInfo {
            name: name.to_string(),
            color_index: 7,
            linetype: "Continuous".into(),
            lineweight: -3,
            is_off: false,
            is_frozen: false,
            is_locked: false,
            is_plottable: true,
            is_xref_dependent: false,
            entity_count: 0,
        };
        self.layers.insert(key, info);
        Ok(name.to_string())
    }
}

#[derive(Debug)]
struct MockState {
    online: bool,
    permission_mode: PermissionMode,
    drawings: Vec<MockDrawing>,
    active_index: Option<usize>,
    journals: HashMap<String, RollbackRecord>,
}

/// Stateful mock AutoCAD bridge used for deterministic testing and `--mock` development.
pub struct MockAutoCadBridge {
    state: RwLock<MockState>,
}

impl Default for MockAutoCadBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl MockAutoCadBridge {
    pub fn new() -> Self {
        let mut d1 = MockDrawing::new("dwg-1", "SamplePlan.dwg", true);
        // Seed one locked entity and one Xref entity for realistic safety testing
        let locked_ent = CadEntity {
            handle: "900".into(),
            persistent_id: Some("dwg:dwg-1:900".into()),
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "A-LOCKED".into(),
            color_index: Some(8),
            linetype: Some("Continuous".into()),
            lineweight: Some(25),
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: true,
            bounds: compute_bounds(&EntityGeometry::Line {
                start: Point3D::ORIGIN,
                end: Point3D::xy(5000.0, 0.0),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::ORIGIN,
                end: Point3D::xy(5000.0, 0.0),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        let xref_ent = CadEntity {
            handle: "901".into(),
            persistent_id: Some("dwg:dwg-1:901".into()),
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: "XREF_SITE|C-PROP".into(),
            color_index: Some(3),
            linetype: Some("DASHED".into()),
            lineweight: Some(18),
            space: DrawingSpace::ModelSpace,
            is_from_xref: true,
            is_on_locked_layer: false,
            bounds: compute_bounds(&EntityGeometry::Line {
                start: Point3D::xy(0.0, 1000.0),
                end: Point3D::xy(5000.0, 1000.0),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::xy(0.0, 1000.0),
                end: Point3D::xy(5000.0, 1000.0),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };
        d1.entities.insert("900".into(), locked_ent);
        d1.entities.insert("901".into(), xref_ent);
        d1.info.model_space_entity_count = d1.entities.len() as u64;
        d1.recompute_layer_counts();

        let d2 = MockDrawing::new("dwg-2", "Elevation.dwg", false);

        Self {
            state: RwLock::new(MockState {
                online: true,
                permission_mode: PermissionMode::ReadWrite,
                drawings: vec![d1, d2],
                active_index: Some(0),
                journals: HashMap::new(),
            }),
        }
    }

    pub fn set_online(&self, online: bool) {
        if let Ok(mut st) = self.state.write() {
            st.online = online;
        }
    }

    pub fn switch_active_drawing(&self, index: Option<usize>) {
        if let Ok(mut st) = self.state.write() {
            st.active_index = index;
            for (i, d) in st.drawings.iter_mut().enumerate() {
                d.info.is_active = Some(i) == index;
            }
        }
    }

    pub fn set_selection(&self, handles: Vec<String>) {
        if let Ok(mut st) = self.state.write() {
            if let Some(idx) = st.active_index {
                if let Some(d) = st.drawings.get_mut(idx) {
                    d.selection = handles;
                }
            }
        }
    }

    fn active_drawing_mut(st: &mut MockState) -> Result<&mut MockDrawing, StructuredError> {
        let idx = st.active_index.ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NoActiveDrawing,
                "No active drawing is currently open in AutoCAD.",
            )
        })?;
        st.drawings.get_mut(idx).ok_or_else(|| {
            StructuredError::new(ErrorCode::NoActiveDrawing, "Active drawing index invalid.")
        })
    }

    fn active_drawing(st: &MockState) -> Result<&MockDrawing, StructuredError> {
        let idx = st.active_index.ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NoActiveDrawing,
                "No active drawing is currently open in AutoCAD.",
            )
        })?;
        st.drawings.get(idx).ok_or_else(|| {
            StructuredError::new(ErrorCode::NoActiveDrawing, "Active drawing index invalid.")
        })
    }

    /// Test helper: inject a visible entity with unmeasurable bounds (`bounds: None`) to test P0.3 fail-closed behavior.
    pub fn inject_unmeasurable_entity(&self, handle: impl Into<String>, layer: impl Into<String>) {
        let mut st = self.state.write().unwrap();
        if let Some(idx) = st.active_index {
            if let Some(d) = st.drawings.get_mut(idx) {
                let h = handle.into().to_uppercase();
                let l = layer.into();
                let _ = d.ensure_layer(&l);
                d.entities.insert(
                    h.clone(),
                    CadEntity {
                        handle: h.clone(),
                        persistent_id: Some(format!("dwg:{}:{}", d.info.drawing_id, h)),
                        kts_object_id: None,
                        entity_type: EntityKind::Other("OLE2Frame".into()),
                        layer: l,
                        color_index: None,
                        linetype: Some("ByLayer".into()),
                        lineweight: Some(-1),
                        space: DrawingSpace::ModelSpace,
                        is_from_xref: false,
                        is_on_locked_layer: false,
                        bounds: None,
                        geometry: EntityGeometry::Generic {
                            summary: Some("Unmeasurable OLE2Frame".into()),
                        },
                        source_entity_handle: None,
                        parent_block_handle: None,
                        parent_block_name: None,
                        block_instance_path: vec![],
                        block_name_path: vec![],
                        block_depth: None,
                        metadata: BTreeMap::new(),
                    },
                );
                d.bump_revision();
            }
        }
    }

    fn enforce_mock_placement_guard(
        drawing: &MockDrawing,
        ent: &CadEntity,
        guard: &project_schema::PlacementGuardSpec,
        verified_relocating_handles: Option<&std::collections::HashSet<String>>,
    ) -> Result<(), StructuredError> {
        if guard.owner_space != DrawingSpace::ModelSpace {
            return Err(StructuredError::new(
                ErrorCode::UnsupportedSpace,
                format!("Unsupported space {:?}", guard.owner_space),
            ));
        }
        if guard.risk_of_plan_confusion && !guard.architect_confirmed_confusion_override {
            return Err(StructuredError::new(
                ErrorCode::HighRiskConfirmationRequired,
                format!(
                    "P0.3: Automatic DWG write blocked because risk_of_plan_confusion=true ({}).",
                    guard
                        .confusion_warning
                        .as_deref()
                        .unwrap_or("plan confusion risk")
                ),
            )
            .with_handle(ent.handle.clone()));
        }
        let bb = ent.bounds.ok_or_else(|| {
            StructuredError::new(ErrorCode::InvalidGeometry, "Placed entity has no bounds.")
        })?;
        let self_upper = ent.handle.to_uppercase();
        let mut excludes = std::collections::HashSet::new();
        excludes.insert(self_upper.clone());
        for eh in &guard.exclude_handles {
            let u = eh.trim().to_uppercase();
            let allowed = u == self_upper
                || verified_relocating_handles.is_some_and(|set| set.contains(&u));
            if !allowed {
                return Err(StructuredError::new(
                    ErrorCode::InvalidParameters,
                    format!("P0.2: Unverified handle '{eh}' in exclude_handles is forbidden."),
                )
                .with_handle(eh.clone()));
            }
            excludes.insert(u);
        }
        let mut occupied = Vec::new();
        let mut complete = true;
        for o in drawing.entities.values() {
            if excludes.contains(&o.handle.to_uppercase()) {
                continue;
            }
            if let Some(b) = o.bounds {
                if let EntityGeometry::Polyline { vertices, closed, elevation } = &o.geometry {
                    if (3..=64).contains(&vertices.len())
                        && (b.max.x - b.min.x) >= 500.0
                        && (b.max.y - b.min.y) >= 500.0
                    {
                        let n = vertices.len();
                        let segs = if *closed { n } else { n.saturating_sub(1) };
                        for i in 0..segs {
                            let va = &vertices[i];
                            let vb = &vertices[(i + 1) % n];
                            let ebb = project_schema::BoundingBox3D {
                                min: Point3D::new(va.x.min(vb.x), va.y.min(vb.y), *elevation),
                                max: Point3D::new(va.x.max(vb.x), va.y.max(vb.y), *elevation),
                            };
                            occupied.push(geometry_core::world_rect_to_sheet_rect(
                                geometry_core::Rect::from_bbox_2d(&ebb),
                                guard.sheet_rotation_deg,
                            ));
                        }
                        continue;
                    }
                }
                occupied.push(geometry_core::world_rect_to_sheet_rect(
                    geometry_core::Rect::from_bbox_2d(&b),
                    guard.sheet_rotation_deg,
                ));
            } else {
                // P0.3 Fail-Closed: visible entity with unmeasurable bounds blocks writes!
                complete = false;
            }
        }
        let ent_rect = geometry_core::world_rect_to_sheet_rect(
            geometry_core::Rect::from_bbox_2d(&bb),
            guard.sheet_rotation_deg,
        );
        let scene = geometry_core::Scene {
            zone: Some(geometry_core::Rect::from_bbox_2d(&guard.approved_zone)),
            occupied: &occupied,
            complete,
            clearance: guard.clearance,
        };
        scene.validate(ent_rect).map_err(|stop| {
            StructuredError::new(
                ErrorCode::PlacementCollision,
                format!("Mock placement guard rejected '{}': {:?}", ent.handle, stop),
            )
            .with_handle(ent.handle.clone())
        })
    }

    fn apply_modification(
        ent: &mut CadEntity,
        m: &project_schema::EntityModification,
    ) -> Result<(), StructuredError> {
        if m.attributes.is_some() && !matches!(ent.geometry, EntityGeometry::BlockReference { .. }) {
            return Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                format!("Handle '{}' is not a BlockReference (attributes requires BlockReference).", m.handle),
            ));
        }

        if let Some(color) = m.color_index {
            ent.color_index = Some(color);
        }
        let pivot = m.pivot.unwrap_or(Point3D::ORIGIN);
        let transform_pt = |mut p: Point3D| {
            if let Some(scale) = m.scale_factor {
                p = scale_point(p, pivot, scale);
            }
            if let Some(deg) = m.rotate_z_deg {
                p = rotate_point_z(p, pivot, deg);
            }
            if let Some(delta) = m.translate {
                p.x += delta.x;
                p.y += delta.y;
                p.z += delta.z;
            }
            p
        };

        match &mut ent.geometry {
            EntityGeometry::Line { start, end } => {
                *start = transform_pt(*start);
                *end = transform_pt(*end);
            }
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
            } => {
                if let Some(new_verts) = &m.set_vertices {
                    *vertices = new_verts.clone();
                } else if let Some(moves) = &m.move_vertices {
                    let vert_len = vertices.len();
                    for mv in moves {
                        let v = vertices.get_mut(mv.index).ok_or_else(|| {
                            StructuredError::new(
                                ErrorCode::InvalidParameters,
                                format!(
                                    "Vertex index {} out of range (len={}).",
                                    mv.index, vert_len
                                ),
                            )
                        })?;
                        v.x = mv.x;
                        v.y = mv.y;
                        if let Some(b) = mv.bulge {
                            v.bulge = b;
                        }
                    }
                }
                if let Some(cl) = m.closed {
                    *closed = cl;
                }
                for v in vertices.iter_mut() {
                    let p = transform_pt(Point3D::new(v.x, v.y, *elevation));
                    v.x = p.x;
                    v.y = p.y;
                }
                if let Some(delta) = m.translate {
                    *elevation += delta.z;
                }
            }
            EntityGeometry::Circle { center, radius, .. } => {
                *center = transform_pt(*center);
                if let Some(scale) = m.scale_factor {
                    *radius *= scale;
                }
                if let Some(r) = m.radius {
                    *radius = r;
                }
            }
            EntityGeometry::Arc { center, radius, .. } => {
                *center = transform_pt(*center);
                if let Some(scale) = m.scale_factor {
                    *radius *= scale;
                }
            }
            EntityGeometry::BlockReference {
                insertion,
                attributes,
                ..
            } => {
                *insertion = transform_pt(*insertion);
                if let Some(new_attrs) = &m.attributes {
                    for (tag, val) in new_attrs {
                        let existing_key = attributes
                            .keys()
                            .find(|k| k.eq_ignore_ascii_case(tag))
                            .cloned();
                        if let Some(k) = existing_key {
                            attributes.insert(k, val.clone());
                        } else {
                            attributes.insert(tag.clone(), val.clone());
                        }
                    }
                }
            }
            EntityGeometry::Spline {
                control_points,
                fit_points,
                ..
            } => {
                for p in control_points.iter_mut() {
                    *p = transform_pt(*p);
                }
                for p in fit_points.iter_mut() {
                    *p = transform_pt(*p);
                }
            }
            EntityGeometry::Text {
                position, content, ..
            } => {
                *position = transform_pt(*position);
                if let Some(new_txt) = &m.text_content {
                    *content = new_txt.clone();
                }
            }
            EntityGeometry::Ellipse { center, .. } => {
                *center = transform_pt(*center);
            }
            EntityGeometry::Leader { vertices, .. } | EntityGeometry::Solid { vertices } => {
                for v in vertices.iter_mut() {
                    *v = transform_pt(*v);
                }
            }
            EntityGeometry::MLeader {
                text_position,
                leader_lines,
                ..
            } => {
                if let Some(tp) = text_position {
                    *tp = transform_pt(*tp);
                }
                for seg in leader_lines.iter_mut() {
                    for p in seg.iter_mut() {
                        *p = transform_pt(*p);
                    }
                }
            }
            EntityGeometry::Table { position, .. } => {
                let old_pos = *position;
                *position = transform_pt(*position);
                let dx = position.x - old_pos.x;
                let dy = position.y - old_pos.y;
                let dz = position.z - old_pos.z;
                if let Some(bb) = &mut ent.bounds {
                    bb.min = Point3D::new(bb.min.x + dx, bb.min.y + dy, bb.min.z + dz);
                    bb.max = Point3D::new(bb.max.x + dx, bb.max.y + dy, bb.max.z + dz);
                }
                return Ok(());
            }
            EntityGeometry::Hatch { .. }
            | EntityGeometry::Dimension { .. }
            | EntityGeometry::Generic { .. } => {}
        }
        ent.bounds = compute_bounds(&ent.geometry);
        Ok(())
    }
}

#[async_trait]
impl BridgeTransport for MockAutoCadBridge {
    async fn call(&self, request: BridgeRequest) -> Result<BridgeResponse, StructuredError> {
        let mut st = self.state.write().map_err(|_| {
            StructuredError::new(ErrorCode::InternalError, "MockAutoCadBridge lock poisoned")
        })?;
        if !st.online {
            return Err(StructuredError::new(
                ErrorCode::BridgeOffline,
                "Simulated AutoCAD bridge is offline.",
            ));
        }

        let res: Result<serde_json::Value, StructuredError> = match request.method.as_str() {
            "remote_status" => {
                let active_name = st
                    .active_index
                    .and_then(|i| st.drawings.get(i))
                    .map(|d| d.info.name.clone());
                let out = RemoteStatusResult {
                    connected: true,
                    bridge_version: "0.3.0-alpha.12-mock".into(),
                    protocol_version: BRIDGE_PROTOCOL_VERSION,
                    autocad_version: "25.1-simulated".into(),
                    autocad_product: "AutoCAD Mock Simulator".into(),
                    pipe_name: "mock://in-memory".into(),
                    permission_mode: st.permission_mode,
                    open_drawing_count: st.drawings.len(),
                    active_drawing_name: active_name,
                    supported_methods: vec![
                        "remote_status".into(),
                        "drawing_info".into(),
                        "list_open_drawings".into(),
                        "get_selection".into(),
                        "inspect_entities".into(),
                        "query_entities".into(),
                        "list_layers".into(),
                        "list_blocks".into(),
                        "inspect_block_definition".into(),
                        "list_layouts".into(),
                        "execute_batch".into(),
                        "rollback_execution".into(),
                        "assign_persistent_ids".into(),
                        "save_drawing".into(),
                        "capture_view".into(),
                        "scan_dossier_sheets".into(),
                    ],
                    capabilities: vec![
                        "manage_layers.rename".into(),
                        "modify_entities.attributes".into(),
                        "placement_guard".into(),
                        "mleader_waypoints".into(),
                        "dossier_multi_floor_stack".into(),
                        "text_style_font_metadata".into(),
                    ],
                    simulated: true,
                    server_version: None,
                    server_git_commit: None,
                    server_git_tree_state: None,
                    bridge_git_commit: Some(env!("MCP_BUILD_GIT_COMMIT").into()),
                    bridge_git_tree_state: Some(env!("MCP_BUILD_GIT_TREE_STATE").into()),
                    version_mismatch: false,
                    version_warning: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "drawing_info" => {
                let d = Self::active_drawing(&st)?;
                Ok(serde_json::to_value(&d.info).unwrap())
            }
            "list_open_drawings" => {
                let out = OpenDrawingsResult {
                    drawings: st.drawings.iter().map(|d| d.info.clone()).collect(),
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "get_selection" => {
                let d = Self::active_drawing(&st)?;
                let entities: Vec<CadEntity> = d
                    .selection
                    .iter()
                    .filter_map(|h| d.entities.get(&h.to_uppercase()).cloned())
                    .collect();
                let out = SelectionResult {
                    drawing_token: d.info.drawing_token.clone(),
                    count: entities.len(),
                    entities,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "inspect_entities" => {
                let handles: Vec<String> = serde_json::from_value(
                    request
                        .params
                        .get("handles")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([])),
                )
                .map_err(|e| {
                    StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!("Invalid handles parameter: {e}"),
                    )
                })?;
                let d = Self::active_drawing(&st)?;
                let mut entities = Vec::new();
                let mut missing_handles = Vec::new();
                for h in handles {
                    if let Some(e) = d.entities.get(&h.to_uppercase()) {
                        entities.push(e.clone());
                    } else {
                        missing_handles.push(h);
                    }
                }
                let out = InspectEntitiesResult {
                    drawing_token: d.info.drawing_token.clone(),
                    entities,
                    missing_handles,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "query_entities" => {
                let filter: EntityQueryFilter =
                    serde_json::from_value(request.params.clone()).unwrap_or_default();
                let d = Self::active_drawing(&st)?;
                let mut matched: Vec<CadEntity> = d
                    .entities
                    .values()
                    .filter(|e| {
                        if let Some(types) = &filter.entity_types {
                            if !types.contains(&e.entity_type) {
                                return false;
                            }
                        }
                        if let Some(layers) = &filter.layers {
                            if !layers.iter().any(|l| l.eq_ignore_ascii_case(&e.layer)) {
                                return false;
                            }
                        }
                        if let Some(space) = filter.space {
                            if e.space != space {
                                return false;
                            }
                        }
                        if let Some(win) = filter.window {
                            if let Some(b) = e.bounds {
                                if !b.intersects_2d(&win) {
                                    return false;
                                }
                            } else {
                                return false;
                            }
                        }
                        true
                    })
                    .cloned()
                    .collect();
                matched.sort_by(|a, b| a.handle.cmp(&b.handle));
                let total_matched = matched.len();
                let limit = filter.limit.clamp(1, 5000);
                let slice: Vec<CadEntity> = matched
                    .into_iter()
                    .skip(filter.offset)
                    .take(limit)
                    .collect();
                let returned_count = slice.len();
                let has_more = filter.offset + returned_count < total_matched;
                let next_offset = if has_more {
                    Some(filter.offset + returned_count)
                } else {
                    None
                };
                let next_cursor = next_offset.map(|n| format!("offset:{n}"));
                let out = QueryEntitiesResult {
                    drawing_token: d.info.drawing_token.clone(),
                    total_matched,
                    returned_count,
                    offset: filter.offset,
                    has_more,
                    next_offset,
                    next_cursor,
                    truncated_for_frame_budget: false,
                    truncated_by_safety_cap: false,
                    timings: None,
                    filter,
                    entities: slice,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "list_layers" => {
                let d = Self::active_drawing(&st)?;
                let mut layers: Vec<LayerInfo> = d.layers.values().cloned().collect();
                layers.sort_by(|a, b| a.name.cmp(&b.name));
                let out = LayersResult {
                    drawing_token: d.info.drawing_token.clone(),
                    layers,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "list_blocks" => {
                let d = Self::active_drawing(&st)?;
                let out = BlocksResult {
                    drawing_token: d.info.drawing_token.clone(),
                    blocks: d.blocks.clone(),
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "execute_batch" => {
                let params: ExecuteBatchParams =
                    serde_json::from_value(request.params.clone()).map_err(|e| {
                        StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!("Invalid execute_batch params: {e}"),
                        )
                    })?;
                let d = Self::active_drawing_mut(&mut st)?;
                if d.info.drawing_token != params.drawing_token {
                    return Err(StructuredError::new(
                        ErrorCode::DrawingTokenMismatch,
                        format!(
                            "Active drawing changed (expected token '{}', current '{}'). Re-inspect drawing_info.",
                            params.drawing_token, d.info.drawing_token
                        ),
                    ));
                }

                // Clone drawing for atomic all-or-nothing transaction simulation
                let mut tx_drawing = d.clone();
                let token_before = tx_drawing.info.drawing_token.clone();
                let mut created_handles = Vec::new();
                let mut modified_handles = Vec::new();
                let mut deleted_handles = Vec::new();
                let mut created_layers = Vec::new();
                let mut modified_layers = Vec::new();
                let mut modified_layer_snapshots = Vec::new();
                let mut renamed_layers = Vec::new();
                let mut modified_snapshots = Vec::new();
                let mut deleted_snapshots = Vec::new();

                for op in &params.operations {
                    match op {
                        CadOperation::CreateLines { lines } => {
                            for l in lines {
                                let layer = tx_drawing.ensure_layer(l.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Line {
                                    start: l.start,
                                    end: l.end,
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Line,
                                    layer,
                                    color_index: l.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreatePolylines { polylines } => {
                            for p in polylines {
                                let layer = tx_drawing.ensure_layer(p.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Polyline {
                                    vertices: p.vertices.clone(),
                                    closed: p.closed,
                                    elevation: p.elevation,
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Polyline,
                                    layer,
                                    color_index: p.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateCircles { circles } => {
                            for c in circles {
                                let layer = tx_drawing.ensure_layer(c.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Circle {
                                    center: c.center,
                                    radius: c.radius,
                                    normal: Point3D::new(0.0, 0.0, 1.0),
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Circle,
                                    layer,
                                    color_index: c.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateArcs { arcs } => {
                            for a in arcs {
                                let layer = tx_drawing.ensure_layer(a.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Arc {
                                    center: a.center,
                                    radius: a.radius,
                                    start_angle_rad: a.start_angle_rad,
                                    end_angle_rad: a.end_angle_rad,
                                    normal: a.normal.unwrap_or(Point3D::new(0.0, 0.0, 1.0)),
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Arc,
                                    layer,
                                    color_index: a.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateSplines { splines } => {
                            for s in splines {
                                let layer = tx_drawing.ensure_layer(s.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Spline {
                                    degree: s.degree,
                                    closed: s.closed,
                                    control_points: s.fit_points.clone(),
                                    fit_points: s.fit_points.clone(),
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Spline,
                                    layer,
                                    color_index: s.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateTexts { texts } => {
                            for t in texts {
                                let layer = tx_drawing.ensure_layer(t.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Text {
                                    content: t.content.clone(),
                                    plain_text: Some(t.content.clone()),
                                    detected_encoding: None,
                                    position: t.position,
                                    height: t.height,
                                    rotation_rad: t.rotation_rad,
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Text,
                                    layer,
                                    color_index: t.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateMTexts { mtexts } => {
                            for t in mtexts {
                                let layer = tx_drawing.ensure_layer(t.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Text {
                                    content: t.content.clone(),
                                    plain_text: Some(t.content.clone()),
                                    detected_encoding: None,
                                    position: t.position,
                                    height: t.height,
                                    rotation_rad: t.rotation_rad,
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::MText,
                                    layer,
                                    color_index: t.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateMLeaders { mleaders } => {
                            for ml in mleaders {
                                let layer = tx_drawing.ensure_layer(ml.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::MLeader {
                                    text: ml.content.clone(),
                                    plain_text: Some(ml.content.clone()),
                                    text_position: Some(ml.text_position),
                                    leader_lines: vec![vec![ml.arrow_point, ml.text_position]],
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::MLeader,
                                    layer,
                                    color_index: ml.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateHatches { hatches } => {
                            for h in hatches {
                                let layer = tx_drawing.ensure_layer(h.layer.as_deref().unwrap_or("0"))?;
                                let mut area = None;
                                for bh in &h.outer_boundary_handles {
                                    let b_ent = tx_drawing.entities.get(&bh.to_uppercase()).ok_or_else(|| {
                                        StructuredError::new(
                                            ErrorCode::HandleNotFound,
                                            format!("Boundary handle '{bh}' not found."),
                                        )
                                        .with_handle(bh.clone())
                                    })?;
                                    if area.is_none() {
                                        area = geometry_core::entity_area(&b_ent.geometry);
                                    }
                                }
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::Hatch {
                                    pattern_name: h.pattern_name.clone(),
                                    area,
                                    loop_count: 1 + h.island_boundary_handles.len(),
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Hatch,
                                    layer,
                                    color_index: h.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: None,
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateDimensions { dimensions } => {
                            for dim in dimensions {
                                let layer = tx_drawing.ensure_layer(dim.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let meas = match dim.dim_kind {
                                    project_schema::DimensionKind::Aligned => {
                                        distance_2d(dim.point1, dim.point2)
                                    }
                                    project_schema::DimensionKind::Linear => {
                                        let dx = dim.point2.x - dim.point1.x;
                                        let dy = dim.point2.y - dim.point1.y;
                                        (dx * dim.rotation_rad.cos() + dy * dim.rotation_rad.sin()).abs()
                                    }
                                };
                                let geom = EntityGeometry::Dimension {
                                    measurement: Some(meas),
                                    text_override: dim.text_override.clone(),
                                    dim_type: match dim.dim_kind {
                                        project_schema::DimensionKind::Linear => "RotatedDimension".into(),
                                        project_schema::DimensionKind::Aligned => "AlignedDimension".into(),
                                    },
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Dimension,
                                    layer,
                                    color_index: dim.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: project_schema::BoundingBox3D::from_points(&[
                                        dim.point1,
                                        dim.point2,
                                        dim.dim_line_point,
                                    ]),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::CreateTables { tables } => {
                            for tbl in tables {
                                let layer = tx_drawing.ensure_layer(tbl.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let mut cells: Vec<Vec<String>> = Vec::new();
                                if let Some(title) = &tbl.title {
                                    if !title.trim().is_empty() {
                                        let mut title_row = vec![String::new(); tbl.headers.len()];
                                        if !title_row.is_empty() {
                                            title_row[0] = title.clone();
                                        }
                                        cells.push(title_row);
                                    }
                                }
                                cells.push(tbl.headers.clone());
                                for row in &tbl.rows {
                                    let mut padded = vec![String::new(); tbl.headers.len()];
                                    for (i, c) in row.iter().enumerate() {
                                        if i < padded.len() {
                                            padded[i] = c.clone();
                                        }
                                    }
                                    cells.push(padded);
                                }
                                let n_rows = cells.len();
                                let n_cols = tbl.headers.len();
                                let rh = tbl.row_height.unwrap_or(350.0);
                                let cw = tbl.column_width.unwrap_or(1800.0);
                                let total_w: f64 = if let Some(cws) = &tbl.column_widths {
                                    (0..n_cols)
                                        .map(|i| cws.get(i).copied().unwrap_or(cw))
                                        .sum()
                                } else {
                                    cw * n_cols as f64
                                };
                                let total_h = rh * n_rows as f64;
                                let geom = EntityGeometry::Table {
                                    position: tbl.position,
                                    rows: n_rows,
                                    columns: n_cols,
                                    cells,
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!(
                                        "dwg:{}:{}",
                                        tx_drawing.info.drawing_id, handle
                                    )),
                                    kts_object_id: None,
                                    entity_type: EntityKind::Table,
                                    layer,
                                    color_index: tbl.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: Some(project_schema::BoundingBox3D {
                                        min: Point3D::new(
                                            tbl.position.x,
                                            tbl.position.y - total_h,
                                            tbl.position.z,
                                        ),
                                        max: Point3D::new(
                                            tbl.position.x + total_w,
                                            tbl.position.y,
                                            tbl.position.z,
                                        ),
                                    }),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                // Enforce mandatory placement_guard in mock bridge too!
                                let guard = tbl.placement_guard.as_ref().ok_or_else(|| {
                                    StructuredError::new(
                                        ErrorCode::InvalidParameters,
                                        "create_tables requires placement_guard.",
                                    )
                                })?;
                                Self::enforce_mock_placement_guard(&tx_drawing, &ent, guard, None)?;
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::InsertBlocks { blocks } => {
                            for b in blocks {
                                if !tx_drawing
                                    .blocks
                                    .iter()
                                    .any(|def| def.name.eq_ignore_ascii_case(&b.block_name))
                                {
                                    return Err(StructuredError::new(
                                        ErrorCode::HandleNotFound,
                                        format!("Block definition '{}' was not found.", b.block_name),
                                    ));
                                }
                                let layer = tx_drawing.ensure_layer(b.layer.as_deref().unwrap_or("0"))?;
                                let handle = tx_drawing.alloc_handle();
                                let geom = EntityGeometry::BlockReference {
                                    block_name: b.block_name.clone(),
                                    insertion: b.insertion,
                                    scale: b.scale.unwrap_or(Point3D::new(1.0, 1.0, 1.0)),
                                    rotation_rad: b.rotation_rad,
                                    attributes: b.attributes.clone(),
                                };
                                let ent = CadEntity {
                                    handle: handle.clone(),
                                    persistent_id: Some(format!("dwg:{}:{}", tx_drawing.info.drawing_id, handle)),
                                    kts_object_id: None,
                                    entity_type: EntityKind::BlockReference,
                                    layer,
                                    color_index: b.color_index,
                                    linetype: Some("ByLayer".into()),
                                    lineweight: Some(-1),
                                    space: DrawingSpace::ModelSpace,
                                    is_from_xref: false,
                                    is_on_locked_layer: false,
                                    bounds: compute_bounds(&geom),
                                    geometry: geom,
                                    source_entity_handle: None,
                                    parent_block_handle: None,
                                    parent_block_name: None,
                                    block_instance_path: vec![],
                                    block_name_path: vec![],
                                    block_depth: None,
                                    metadata: BTreeMap::new(),
                                };
                                tx_drawing.entities.insert(handle.clone(), ent);
                                created_handles.push(handle);
                            }
                        }
                        CadOperation::ManageLayers { layers: lspecs } => {
                            for ls in lspecs {
                                let key = ls.name.trim().to_lowercase();
                                match ls.action {
                                    LayerMutationAction::Create => {
                                        if let Some(ex) = tx_drawing.layers.get(&key).cloned() {
                                            modified_layer_snapshots.push(ex);
                                            let entry = tx_drawing.layers.get_mut(&key).unwrap();
                                            if let Some(c) = ls.color_index { entry.color_index = c; }
                                            if let Some(lt) = &ls.linetype { entry.linetype = lt.clone(); }
                                            if let Some(lw) = ls.lineweight { entry.lineweight = lw; }
                                            if let Some(v) = ls.is_off { entry.is_off = v; }
                                            if let Some(v) = ls.is_frozen { entry.is_frozen = v; }
                                            if let Some(v) = ls.is_locked { entry.is_locked = v; }
                                            if let Some(v) = ls.is_plottable { entry.is_plottable = v; }
                                            modified_layers.push(entry.name.clone());
                                        } else {
                                            let info = LayerInfo {
                                                name: ls.name.trim().to_string(),
                                                color_index: ls.color_index.unwrap_or(7),
                                                linetype: ls.linetype.clone().unwrap_or_else(|| "Continuous".into()),
                                                lineweight: ls.lineweight.unwrap_or(-3),
                                                is_off: ls.is_off.unwrap_or(false),
                                                is_frozen: ls.is_frozen.unwrap_or(false),
                                                is_locked: ls.is_locked.unwrap_or(false),
                                                is_plottable: ls.is_plottable.unwrap_or(true),
                                                is_xref_dependent: false,
                                                entity_count: 0,
                                            };
                                            created_layers.push(info.name.clone());
                                            tx_drawing.layers.insert(key, info);
                                        }
                                    }
                                    LayerMutationAction::Modify => {
                                        let ex = tx_drawing.layers.get(&key).cloned().ok_or_else(|| {
                                            StructuredError::new(
                                                ErrorCode::InvalidParameters,
                                                format!("Layer '{}' not found.", ls.name),
                                            )
                                        })?;
                                        if ex.is_xref_dependent {
                                            return Err(StructuredError::new(
                                                ErrorCode::XrefReadOnly,
                                                format!("Layer '{}' is Xref-dependent.", ex.name),
                                            ));
                                        }
                                        modified_layer_snapshots.push(ex);
                                        let entry = tx_drawing.layers.get_mut(&key).unwrap();
                                        if let Some(c) = ls.color_index { entry.color_index = c; }
                                        if let Some(lt) = &ls.linetype { entry.linetype = lt.clone(); }
                                        if let Some(lw) = ls.lineweight { entry.lineweight = lw; }
                                        if let Some(v) = ls.is_off { entry.is_off = v; }
                                        if let Some(v) = ls.is_frozen { entry.is_frozen = v; }
                                        if let Some(v) = ls.is_locked { entry.is_locked = v; }
                                        if let Some(v) = ls.is_plottable { entry.is_plottable = v; }
                                        modified_layers.push(entry.name.clone());
                                    }
                                    LayerMutationAction::Rename => {
                                        let new_name = ls
                                            .new_name
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .ok_or_else(|| {
                                                StructuredError::new(
                                                    ErrorCode::InvalidParameters,
                                                    format!("Layer rename for '{}' requires non-empty new_name.", ls.name),
                                                )
                                            })?
                                            .to_string();
                                        let ex = tx_drawing.layers.get(&key).cloned().ok_or_else(|| {
                                            StructuredError::new(
                                                ErrorCode::InvalidParameters,
                                                format!("Layer '{}' not found.", ls.name),
                                            )
                                        })?;
                                        if ex.is_xref_dependent {
                                            return Err(StructuredError::new(
                                                ErrorCode::XrefReadOnly,
                                                format!("Layer '{}' is Xref-dependent.", ex.name),
                                            ));
                                        }
                                        let new_key = new_name.to_lowercase();
                                        if new_key != key && tx_drawing.layers.contains_key(&new_key) {
                                            return Err(StructuredError::new(
                                                ErrorCode::InvalidParameters,
                                                format!("Target layer '{}' already exists.", new_name),
                                            ));
                                        }
                                        modified_layer_snapshots.push(ex.clone());
                                        renamed_layers.push((ex.name.clone(), new_name.clone()));
                                        tx_drawing.layers.remove(&key);
                                        let mut updated = ex.clone();
                                        updated.name = new_name.clone();
                                        if let Some(c) = ls.color_index { updated.color_index = c; }
                                        if let Some(lt) = &ls.linetype { updated.linetype = lt.clone(); }
                                        if let Some(lw) = ls.lineweight { updated.lineweight = lw; }
                                        if let Some(v) = ls.is_off { updated.is_off = v; }
                                        if let Some(v) = ls.is_frozen { updated.is_frozen = v; }
                                        if let Some(v) = ls.is_locked { updated.is_locked = v; }
                                        if let Some(v) = ls.is_plottable { updated.is_plottable = v; }
                                        tx_drawing.layers.insert(new_key, updated);
                                        for ent in tx_drawing.entities.values_mut() {
                                            if ent.layer.eq_ignore_ascii_case(&ex.name) {
                                                ent.layer = new_name.clone();
                                            }
                                        }
                                        modified_layers.push(new_name);
                                    }
                                }
                            }
                        }
                        CadOperation::ModifyEntities { modifications } => {
                            let verified_relocating: std::collections::HashSet<String> = modifications
                                .iter()
                                .filter(|m| {
                                    m.translate.is_some()
                                        || m.rotate_z_deg.is_some()
                                        || m.scale_factor.is_some()
                                        || m.table_update.is_some()
                                })
                                .map(|m| m.handle.trim().to_uppercase())
                                .collect();
                            for m in modifications {
                                let key = m.handle.to_uppercase();
                                let target_layer = if let Some(l) = &m.layer {
                                    Some(tx_drawing.ensure_layer(l)?)
                                } else {
                                    None
                                };
                                let ent = tx_drawing.entities.get(&key).cloned().ok_or_else(|| {
                                    StructuredError::new(
                                        ErrorCode::HandleNotFound,
                                        format!("Handle '{}' not found.", m.handle),
                                    )
                                    .with_handle(m.handle.clone())
                                })?;
                                if ent.is_from_xref {
                                    return Err(StructuredError::new(
                                        ErrorCode::XrefReadOnly,
                                        format!("Handle '{}' belongs to an Xref.", m.handle),
                                    )
                                    .with_handle(m.handle.clone()));
                                }
                                if ent.is_on_locked_layer
                                    || tx_drawing
                                        .layers
                                        .get(&ent.layer.to_lowercase())
                                        .is_some_and(|l| l.is_locked)
                                {
                                    return Err(StructuredError::new(
                                        ErrorCode::LayerLocked,
                                        format!("Handle '{}' is on locked layer '{}'.", m.handle, ent.layer),
                                    )
                                    .with_handle(m.handle.clone())
                                    .with_layer(ent.layer.clone()));
                                }
                                // P0.1: Mandatory placement_guard for table move/resize/rotate/table_update
                                if ent.entity_type == EntityKind::Table
                                    && (m.translate.is_some()
                                        || m.rotate_z_deg.is_some()
                                        || m.scale_factor.is_some()
                                        || m.table_update.is_some())
                                    && m.placement_guard.is_none()
                                {
                                    return Err(StructuredError::new(
                                        ErrorCode::InvalidParameters,
                                        format!("P0.1: Table '{}' modification requires verified placement_guard.", m.handle),
                                    )
                                    .with_handle(m.handle.clone()));
                                }
                                modified_snapshots.push(ent.clone());
                                let mut updated = ent;
                                if let Some(l) = target_layer {
                                    updated.layer = l;
                                }
                                Self::apply_modification(&mut updated, m)?;
                                if let Some(guard) = &m.placement_guard {
                                    Self::enforce_mock_placement_guard(
                                        &tx_drawing,
                                        &updated,
                                        guard,
                                        Some(&verified_relocating),
                                    )?;
                                }
                                tx_drawing.entities.insert(key.clone(), updated);
                                modified_handles.push(key);
                            }
                        }
                        CadOperation::DeleteEntities { handles } => {
                            for h in handles {
                                let key = h.to_uppercase();
                                let ent = tx_drawing.entities.get(&key).cloned().ok_or_else(|| {
                                    StructuredError::new(
                                        ErrorCode::HandleNotFound,
                                        format!("Handle '{}' not found.", h),
                                    )
                                    .with_handle(h.clone())
                                })?;
                                if ent.is_from_xref {
                                    return Err(StructuredError::new(
                                        ErrorCode::XrefReadOnly,
                                        format!("Handle '{}' belongs to an Xref.", h),
                                    )
                                    .with_handle(h.clone()));
                                }
                                if ent.is_on_locked_layer
                                    || tx_drawing
                                        .layers
                                        .get(&ent.layer.to_lowercase())
                                        .is_some_and(|l| l.is_locked)
                                {
                                    return Err(StructuredError::new(
                                        ErrorCode::LayerLocked,
                                        format!("Handle '{}' is on locked layer '{}'.", h, ent.layer),
                                    )
                                    .with_handle(h.clone())
                                    .with_layer(ent.layer.clone()));
                                }
                                deleted_snapshots.push(ent);
                                tx_drawing.entities.remove(&key);
                                deleted_handles.push(key);
                            }
                        }
                    }
                }

                // Capture post-execution snapshots for rollback conflict detection
                let mut created_post_states = HashMap::new();
                for h in &created_handles {
                    if let Some(e) = tx_drawing.entities.get(&h.to_uppercase()) {
                        created_post_states.insert(h.to_uppercase(), e.clone());
                    }
                }
                let mut modified_post_states = HashMap::new();
                for h in &modified_handles {
                    if let Some(e) = tx_drawing.entities.get(&h.to_uppercase()) {
                        modified_post_states.insert(h.to_uppercase(), e.clone());
                    }
                }

                // Commit simulated transaction
                tx_drawing.bump_revision();
                let token_after = tx_drawing.info.drawing_token.clone();
                let drawing_id = tx_drawing.info.drawing_id.clone();
                *d = tx_drawing;

                st.journals.insert(
                    params.execution_id.clone(),
                    RollbackRecord {
                        drawing_id,
                        created_handles: created_handles.clone(),
                        created_post_states,
                        modified_snapshots,
                        modified_post_states,
                        deleted_snapshots,
                        created_layers: created_layers.clone(),
                        modified_layer_snapshots,
                        renamed_layers,
                    },
                );

                let out = ExecuteBatchResult {
                    execution_id: params.execution_id,
                    drawing_token_before: token_before,
                    drawing_token_after: token_after,
                    created_handles,
                    modified_handles,
                    deleted_handles,
                    created_layers,
                    modified_layers,
                    transaction_committed: true,
                    rollback_available: true,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "rollback_execution" => {
                let params: RollbackParams =
                    serde_json::from_value(request.params.clone()).map_err(|e| {
                        StructuredError::new(
                            ErrorCode::InvalidParameters,
                            format!("Invalid rollback params: {e}"),
                        )
                    })?;
                let record = st.journals.get(&params.execution_id).cloned().ok_or_else(|| {
                    StructuredError::new(
                        ErrorCode::ExecutionNotFound,
                        format!("No rollback journal found for execution '{}'.", params.execution_id),
                    )
                })?;

                let d = st
                    .drawings
                    .iter_mut()
                    .find(|d| d.info.drawing_id == record.drawing_id)
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::DrawingNotFound,
                            format!("Drawing '{}' is no longer open.", record.drawing_id),
                        )
                    })?;

                // Detect rollback conflicts against post-execution state
                let mut conflicts = Vec::new();
                for (h, expected) in &record.created_post_states {
                    match d.entities.get(h) {
                        None => conflicts.push(format!("{h}: created entity was already deleted externally")),
                        Some(cur) if cur != expected => {
                            conflicts.push(format!("{h}: created entity was modified after execution"))
                        }
                        _ => {}
                    }
                }
                for (h, expected) in &record.modified_post_states {
                    match d.entities.get(h) {
                        None => conflicts.push(format!("{h}: modified entity was deleted after execution")),
                        Some(cur) if cur != expected => {
                            conflicts.push(format!("{h}: modified entity was modified again after execution"))
                        }
                        _ => {}
                    }
                }
                for snap in &record.deleted_snapshots {
                    let h = snap.handle.to_uppercase();
                    if d.entities.contains_key(&h) {
                        conflicts.push(format!("{h}: deleted entity already exists again"));
                    }
                }

                if !conflicts.is_empty() && !params.force {
                    return Err(StructuredError::new(
                        ErrorCode::RollbackConflict,
                        format!(
                            "Rollback aborted due to {} conflict(s): {}. Pass force=true to override.",
                            conflicts.len(),
                            conflicts.join("; ")
                        ),
                    )
                    .with_details(serde_json::json!({ "conflicts": conflicts })));
                }

                // Consume journal only after conflict check passes
                let _ = st.journals.remove(&params.execution_id);
                let d = st
                    .drawings
                    .iter_mut()
                    .find(|d| d.info.drawing_id == record.drawing_id)
                    .expect("drawing exists");

                for h in &record.created_handles {
                    d.entities.remove(&h.to_uppercase());
                }
                let mut restored_modified_handles = Vec::new();
                for snap in record.modified_snapshots.into_iter().rev() {
                    restored_modified_handles.push(snap.handle.clone());
                    d.entities.insert(snap.handle.to_uppercase(), snap);
                }
                let mut restored_deleted_handles = Vec::new();
                for snap in record.deleted_snapshots {
                    restored_deleted_handles.push(snap.handle.clone());
                    d.entities.insert(snap.handle.to_uppercase(), snap);
                }
                let mut restored_layers = Vec::new();
                for (old_name, new_name) in record.renamed_layers.into_iter().rev() {
                    d.layers.remove(&new_name.to_lowercase());
                    for ent in d.entities.values_mut() {
                        if ent.layer.eq_ignore_ascii_case(&new_name) {
                            ent.layer = old_name.clone();
                        }
                    }
                }
                for lsnap in record.modified_layer_snapshots.into_iter().rev() {
                    restored_layers.push(lsnap.name.clone());
                    d.layers.insert(lsnap.name.to_lowercase(), lsnap);
                }
                let mut removed_created_layers = Vec::new();
                for lname in record.created_layers {
                    if d.layers.remove(&lname.to_lowercase()).is_some() {
                        removed_created_layers.push(lname);
                    }
                }
                d.bump_revision();

                let out = RollbackResult {
                    execution_id: params.execution_id,
                    rolled_back: true,
                    erased_created_handles: record.created_handles,
                    restored_modified_handles,
                    restored_deleted_handles,
                    restored_layers,
                    removed_created_layers,
                    conflicts_overridden: conflicts,
                    drawing_token_after: d.info.drawing_token.clone(),
                    verified: true,
                    timings: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "assign_kts_ids" => {
                let handles: Vec<String> = serde_json::from_value(
                    request
                        .params
                        .get("handles")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([])),
                )
                .map_err(|e| {
                    StructuredError::new(
                        ErrorCode::InvalidParameters,
                        format!("Invalid handles parameter: {e}"),
                    )
                })?;
                let d = Self::active_drawing_mut(&mut st)?;
                let mut assignments = Vec::new();
                for h in handles {
                    let key = h.to_uppercase();
                    let ent = d.entities.get_mut(&key).ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Handle '{h}' not found."),
                        )
                        .with_handle(h.clone())
                    })?;
                    if ent.is_from_xref {
                        return Err(StructuredError::new(
                            ErrorCode::XrefReadOnly,
                            format!("Handle '{h}' belongs to an Xref."),
                        )
                        .with_handle(h.clone()));
                    }
                    if ent.is_on_locked_layer {
                        return Err(StructuredError::new(
                            ErrorCode::LayerLocked,
                            format!("Handle '{h}' is on locked layer '{}'.", ent.layer),
                        )
                        .with_handle(h.clone()));
                    }
                    let (kts_id, newly_assigned) = if let Some(existing) = &ent.kts_object_id {
                        (existing.clone(), false)
                    } else {
                        let fresh = uuid::Uuid::new_v4().to_string();
                        ent.kts_object_id = Some(fresh.clone());
                        ent.persistent_id = Some(format!("kts:{fresh}"));
                        (fresh, true)
                    };
                    assignments.push(AssignedPersistentId {
                        handle: ent.handle.clone(),
                        kts_object_id: kts_id.clone(),
                        persistent_id: format!("kts:{kts_id}"),
                        newly_assigned,
                        reminted_from_duplicate: false,
                        parent_kts_id: None,
                    });
                }
                d.bump_revision();
                let out = AssignPersistentIdsResult {
                    drawing_token_after: d.info.drawing_token.clone(),
                    assignments,
                    duplicate_groups_found: vec![],
                    reminted_count: 0,
                    timings: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "list_layouts" => {
                let d = Self::active_drawing(&st)?;
                let out = ListLayoutsResult {
                    drawing_token: d.info.drawing_token.clone(),
                    layouts: vec![
                        LayoutInfo {
                            name: "Model".into(),
                            is_model_space: true,
                            is_active: true,
                            tab_order: 0,
                            entity_count: d.entities.len() as u64,
                            viewports: vec![],
                        },
                        LayoutInfo {
                            name: "Layout1".into(),
                            is_model_space: false,
                            is_active: false,
                            tab_order: 1,
                            entity_count: 1,
                            viewports: vec![],
                        },
                    ],
                    timings: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "inspect_block_definition" => {
                let d = Self::active_drawing(&st)?;
                let blk_name = request
                    .params
                    .get("block_name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let blk_ref = request
                    .params
                    .get("block_reference_handle")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if let Some(name) = blk_name {
                    if !d.blocks.iter().any(|b| b.name.eq_ignore_ascii_case(&name)) {
                        return Err(StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Block definition '{name}' not found."),
                        ));
                    }
                    let out = InspectBlockDefinitionResult {
                        drawing_token: d.info.drawing_token.clone(),
                        block_name: name,
                        block_reference_handle: None,
                        transformed_to_wcs: false,
                        returned_count: 0,
                        truncated: false,
                        entities: vec![],
                        timings: None,
                    };
                    Ok(serde_json::to_value(out).unwrap())
                } else if let Some(h) = blk_ref {
                    let ent = d.entities.get(&h.to_uppercase()).ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("BlockReference handle '{h}' not found."),
                        )
                        .with_handle(h.clone())
                    })?;
                    let bname = match &ent.geometry {
                        EntityGeometry::BlockReference { block_name, .. } => block_name.clone(),
                        _ => {
                            return Err(StructuredError::new(
                                ErrorCode::InvalidParameters,
                                format!("Handle '{h}' is not a BlockReference."),
                            ))
                        }
                    };
                    let out = InspectBlockDefinitionResult {
                        drawing_token: d.info.drawing_token.clone(),
                        block_name: bname,
                        block_reference_handle: Some(h),
                        transformed_to_wcs: true,
                        returned_count: 0,
                        truncated: false,
                        entities: vec![],
                        timings: None,
                    };
                    Ok(serde_json::to_value(out).unwrap())
                } else {
                    Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        "Provide block_name or block_reference_handle.",
                    ))
                }
            }
            "capture_view" => {
                let d = Self::active_drawing(&st)?;
                let output_path = request
                    .params
                    .get("output_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mock_capture.png")
                    .to_string();
                let width_px = request
                    .params
                    .get("width_px")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1600) as u32;
                let height_px = request
                    .params
                    .get("height_px")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1200) as u32;
                let out = CaptureViewResult {
                    drawing_token: d.info.drawing_token.clone(),
                    output_path,
                    layout_name: request
                        .params
                        .get("layout_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Model")
                        .to_string(),
                    width_px,
                    height_px,
                    size_bytes: 1024,
                    capture_method: "mock_simulated".into(),
                    window: request
                        .params
                        .get("window")
                        .and_then(|v| serde_json::from_value(v.clone()).ok()),
                    timings: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "save_drawing" => {
                let d = Self::active_drawing(&st)?;
                let save_as_path = request
                    .params
                    .get("save_as_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::InvalidParameters,
                            "save_as_path is required.",
                        )
                    })?
                    .to_string();
                let out = SaveDrawingResult {
                    saved_path: save_as_path,
                    saved_as_copy: true,
                    dwg_version: "AC1032".into(),
                    size_bytes: 4096,
                    drawing_token_after: d.info.drawing_token.clone(),
                    timings: None,
                };
                Ok(serde_json::to_value(out).unwrap())
            }
            "measure_table_layout" => {
                let d = Self::active_drawing(&st)?;
                if let Some(eh) = request.params.get("existing_handle").and_then(|v| v.as_str()) {
                    let ent = d.entities.get(&eh.to_uppercase()).ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::HandleNotFound,
                            format!("Table handle '{eh}' not found."),
                        )
                    })?;
                    let mut bb = ent.bounds.ok_or_else(|| {
                        StructuredError::new(ErrorCode::InvalidGeometry, "Table has no bounds.")
                    })?;
                    let mut pos = match &ent.geometry {
                        EntityGeometry::Table { position, .. } => *position,
                        _ => Point3D::new(bb.min.x, bb.max.y, bb.min.z),
                    };
                    let (rows, cols) = match &ent.geometry {
                        EntityGeometry::Table { rows, columns, .. } => (*rows, *columns),
                        _ => (0, 0),
                    };
                    if let Some(tr) = request
                        .params
                        .get("translate")
                        .and_then(|v| serde_json::from_value::<Point3D>(v.clone()).ok())
                    {
                        pos = Point3D::new(pos.x + tr.x, pos.y + tr.y, pos.z + tr.z);
                        bb = project_schema::BoundingBox3D {
                            min: Point3D::new(bb.min.x + tr.x, bb.min.y + tr.y, bb.min.z + tr.z),
                            max: Point3D::new(bb.max.x + tr.x, bb.max.y + tr.y, bb.max.z + tr.z),
                        };
                    }
                    Ok(serde_json::json!({
                        "drawing_token": d.info.drawing_token,
                        "position": pos,
                        "bounds": bb,
                        "width": bb.max.x - bb.min.x,
                        "height": bb.max.y - bb.min.y,
                        "num_rows": rows,
                        "num_columns": cols,
                        "table_style": "Standard",
                        "units": "millimeters"
                    }))
                } else if let Some(tbl_val) = request.params.get("table") {
                    let tbl: project_schema::TableSpec =
                        serde_json::from_value(tbl_val.clone()).map_err(|e| {
                            StructuredError::new(ErrorCode::InvalidParameters, e.to_string())
                        })?;
                    let rh = tbl.row_height.unwrap_or(350.0);
                    let cw = tbl.column_width.unwrap_or(1800.0);
                    let ncols = tbl.headers.len();
                    let has_title = tbl.title.as_deref().is_some_and(|s| !s.trim().is_empty());
                    let nrows = usize::from(has_title) + 1 + tbl.rows.len();
                    let total_w: f64 = (0..ncols)
                        .map(|c| {
                            tbl.column_widths
                                .as_ref()
                                .and_then(|w| w.get(c).copied())
                                .unwrap_or(cw)
                        })
                        .sum();
                    let total_h = (nrows as f64) * rh;
                    let bb = project_schema::BoundingBox3D {
                        min: Point3D::new(tbl.position.x, tbl.position.y - total_h, tbl.position.z),
                        max: Point3D::new(tbl.position.x + total_w, tbl.position.y, tbl.position.z),
                    };
                    Ok(serde_json::json!({
                        "drawing_token": d.info.drawing_token,
                        "position": tbl.position,
                        "bounds": bb,
                        "width": total_w,
                        "height": total_h,
                        "num_rows": nrows,
                        "num_columns": ncols,
                        "table_style": tbl.table_style.unwrap_or_else(|| "Standard".into()),
                        "units": "millimeters"
                    }))
                } else {
                    Err(StructuredError::new(
                        ErrorCode::InvalidParameters,
                        "measure_table_layout requires table or existing_handle.",
                    ))
                }
            }
            "scan_placement_obstacles" => {
                let d = Self::active_drawing(&st)?;
                let owner = request
                    .params
                    .get("owner_space")
                    .and_then(|v| v.as_str())
                    .unwrap_or("model_space");
                if owner != "model_space" {
                    return Err(StructuredError::new(
                        ErrorCode::UnsupportedSpace,
                        format!("Unsupported space '{owner}'."),
                    ));
                }
                let excludes: std::collections::HashSet<String> = request
                    .params
                    .get("exclude_handles")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_uppercase()))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut obs = Vec::new();
                let mut unmeasurable_list = Vec::new();
                let mut complete = true;
                let mut warnings = Vec::new();
                for ent in d.entities.values() {
                    if excludes.contains(&ent.handle.to_uppercase()) {
                        continue;
                    }
                    if let Some(bb) = ent.bounds {
                        if let EntityGeometry::Polyline { vertices, closed, elevation } = &ent.geometry {
                            if (3..=64).contains(&vertices.len())
                                && (bb.max.x - bb.min.x) >= 500.0
                                && (bb.max.y - bb.min.y) >= 500.0
                            {
                                let n = vertices.len();
                                let segs = if *closed { n } else { n.saturating_sub(1) };
                                for i in 0..segs {
                                    let va = &vertices[i];
                                    let vb = &vertices[(i + 1) % n];
                                    let ebb = project_schema::BoundingBox3D {
                                        min: Point3D::new(va.x.min(vb.x), va.y.min(vb.y), *elevation),
                                        max: Point3D::new(va.x.max(vb.x), va.y.max(vb.y), *elevation),
                                    };
                                    obs.push(serde_json::json!({
                                        "handle": format!("{}:EDGE:{}", ent.handle, i),
                                        "entity_type": "polyline_edge",
                                        "layer": ent.layer,
                                        "block_name": ent.parent_block_name,
                                        "from_expanded_enclosing_block": false,
                                        "bounds": ebb
                                    }));
                                }
                                continue;
                            }
                        }
                        obs.push(serde_json::json!({
                            "handle": ent.handle,
                            "entity_type": format!("{:?}", ent.entity_type).to_lowercase(),
                            "layer": ent.layer,
                            "block_name": ent.parent_block_name,
                            "from_expanded_enclosing_block": false,
                            "bounds": bb
                        }));
                    } else {
                        complete = false;
                        unmeasurable_list.push(serde_json::json!({
                            "handle": ent.handle,
                            "entity_type": format!("{:?}", ent.entity_type).to_lowercase(),
                            "layer": ent.layer,
                            "block_name": ent.parent_block_name,
                            "reason": "Visible entity GeometricExtents unavailable",
                            "potentially_affects_zone": true
                        }));
                    }
                }
                if !unmeasurable_list.is_empty() {
                    warnings.push(format!(
                        "FAIL-CLOSED: {} potentially-affecting entity/entities had unmeasurable bounds; placement blocked.",
                        unmeasurable_list.len()
                    ));
                }
                Ok(serde_json::json!({
                    "drawing_token": d.info.drawing_token,
                    "owner_space": "model_space",
                    "units": "millimeters",
                    "complete": complete,
                    "total_scanned_entities": d.entities.len(),
                    "unmeasurable_entity_count": unmeasurable_list.len(),
                    "unmeasurable_entities": unmeasurable_list,
                    "expanded_enclosing_blocks": [],
                    "obstacles": obs,
                    "warnings": warnings
                }))
            }
            "scan_dossier_sheets" => {
                let d = Self::active_drawing(&st)?;
                let mut texts = Vec::new();
                let mut tables = Vec::new();
                let mut dimensions = Vec::new();
                let mut blocks = Vec::new();
                let frame_candidates: Vec<serde_json::Value> = Vec::new();
                for ent in d.entities.values() {
                    match &ent.geometry {
                        EntityGeometry::Text { content, plain_text, position, height, .. } => {
                            texts.push(serde_json::json!({
                                "handle": ent.handle,
                                "layer": ent.layer,
                                "text": plain_text.as_deref().unwrap_or(content.as_str()),
                                "position": position,
                                "bounds": ent.bounds,
                                "height": height,
                                "source_kind": "text"
                            }));
                        }
                        EntityGeometry::MLeader { text, plain_text, text_position, .. } => {
                            if let Some(pos) = text_position {
                                texts.push(serde_json::json!({
                                    "handle": ent.handle,
                                    "layer": ent.layer,
                                    "text": plain_text.as_deref().unwrap_or(text.as_str()),
                                    "position": pos,
                                    "bounds": ent.bounds,
                                    "height": 150.0,
                                    "source_kind": "mleader"
                                }));
                            }
                        }
                        EntityGeometry::Table { cells, .. } => {
                            tables.push(serde_json::json!({
                                "handle": ent.handle,
                                "layer": ent.layer,
                                "bounds": ent.bounds,
                                "cells": cells
                            }));
                        }
                        EntityGeometry::Dimension { measurement, text_override, .. } => {
                            dimensions.push(serde_json::json!({
                                "handle": ent.handle,
                                "layer": ent.layer,
                                "bounds": ent.bounds,
                                "measurement": measurement.unwrap_or(0.0),
                                "text_override": text_override
                            }));
                        }
                        EntityGeometry::BlockReference { block_name, attributes, .. } => {
                            blocks.push(serde_json::json!({
                                "handle": ent.handle,
                                "block_name": block_name,
                                "layer": ent.layer,
                                "bounds": ent.bounds,
                                "child_layers": [],
                                "attributes": attributes
                            }));
                        }
                        _ => {}
                    }
                }
                Ok(serde_json::json!({
                    "drawing_token": d.info.drawing_token,
                    "drawings": [{
                        "drawing_name": d.info.name,
                        "drawing_id": d.info.drawing_id,
                        "units": format!("{:?}", d.info.units).to_lowercase(),
                        "is_active_drawing": true,
                        "entity_count": d.entities.len(),
                        "texts": texts,
                        "tables": tables,
                        "dimensions": dimensions,
                        "blocks": blocks,
                        "frame_candidates": frame_candidates,
                        "warnings": []
                    }]
                }))
            }
            other => Err(StructuredError::new(
                ErrorCode::InvalidParameters,
                format!("Unsupported mock bridge method '{other}'."),
            )),
        };

        match res {
            Ok(val) => Ok(BridgeResponse {
                protocol_version: BRIDGE_PROTOCOL_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(val),
                error: None,
                duration_ms: 1,
                timings: None,
            }),
            Err(err) => Ok(BridgeResponse {
                protocol_version: BRIDGE_PROTOCOL_VERSION,
                request_id: request.request_id,
                ok: false,
                result: None,
                error: Some(err),
                duration_ms: 1,
                timings: None,
            }),
        }
    }

    fn endpoint_name(&self) -> String {
        "mock://in-memory".into()
    }

    fn is_simulated(&self) -> bool {
        true
    }
}
