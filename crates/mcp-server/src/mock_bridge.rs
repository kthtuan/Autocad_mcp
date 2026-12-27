//! In-memory simulated AutoCAD bridge for automated unit, integration,
//! protocol, safety (locked layers, Xrefs, drawing switches, disconnect), and
//! 1k/10k/100k performance tests without requiring a live AutoCAD process.

use crate::transport::BridgeTransport;
use async_trait::async_trait;
use geometry_core::{compute_bounds, rotate_point_z, scale_point};
use project_schema::{
    AssignPersistentIdsResult, AssignedPersistentId, BlockInfo, BlocksResult, BridgeRequest,
    BridgeResponse, CadEntity, CadOperation, CadUnit, CoordinateSystem, DrawingInfo, DrawingSpace,
    EntityGeometry, EntityKind, EntityQueryFilter, ErrorCode, ExecuteBatchParams,
    ExecuteBatchResult, InspectBlockDefinitionResult, InspectEntitiesResult, LayerInfo,
    LayersResult, LayoutInfo, ListLayoutsResult, OpenDrawingsResult, PermissionMode, Point3D,
    QueryEntitiesResult, RemoteStatusResult, RollbackParams, RollbackResult, SaveDrawingResult,
    SelectionResult, StructuredError, BRIDGE_PROTOCOL_VERSION,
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

    fn apply_modification(
        ent: &mut CadEntity,
        m: &project_schema::EntityModification,
    ) -> Result<(), StructuredError> {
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
                elevation,
                ..
            } => {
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
            EntityGeometry::BlockReference { insertion, .. } => {
                *insertion = transform_pt(*insertion);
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
                *position = transform_pt(*position);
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
                    bridge_version: "0.2.3-mock".into(),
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
                    ],
                    simulated: true,
                    server_version: None,
                    server_git_commit: None,
                    server_git_tree_state: None,
                    bridge_git_commit: Some(env!("MCP_BUILD_GIT_COMMIT").into()),
                    bridge_git_tree_state: Some(env!("MCP_BUILD_GIT_TREE_STATE").into()),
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
                        CadOperation::ModifyEntities { modifications } => {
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
                                modified_snapshots.push(ent.clone());
                                let mut updated = ent;
                                if let Some(l) = target_layer {
                                    updated.layer = l;
                                }
                                Self::apply_modification(&mut updated, m)?;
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
                    },
                );

                let out = ExecuteBatchResult {
                    execution_id: params.execution_id,
                    drawing_token_before: token_before,
                    drawing_token_after: token_after,
                    created_handles,
                    modified_handles,
                    deleted_handles,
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
                d.bump_revision();

                let out = RollbackResult {
                    execution_id: params.execution_id,
                    rolled_back: true,
                    erased_created_handles: record.created_handles,
                    restored_modified_handles,
                    restored_deleted_handles,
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
