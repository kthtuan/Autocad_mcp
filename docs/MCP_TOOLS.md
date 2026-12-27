# MCP_AutoCAD v0.2.1 — Tool API Reference

All 24 tools are exposed by `autocad-mcp-server` over MCP `stdio` with strongly typed `schemars` JSON Schemas and structured error payloads (`ErrorCode`, `message`, optional `handle` and `layer`).

---

## A. Read & Inspection Tools (8)

### 1. `remote_status`
Check bridge connectivity, AutoCAD version, bridge version, effective permission mode (`read_only` / `read_write`), open drawing count, active drawing name, and whether the bridge is live or simulated (`simulated: bool`).
- **Parameters:** none.

### 2. `drawing_info`
Read active AutoCAD drawing metadata: `drawing_id`, `drawing_token`, `name`, `path`, `is_active`, `is_read_only`, `is_modified`, `units`, `active_space`, `model_space_entity_count`, `layer_count`, `block_count`, `extents`, `ucs`, `revision`.
- **Parameters:** none.
- **Note:** Always call `drawing_info` before planning/executing mutations to obtain the current `drawing_token`.

### 3. `list_open_drawings`
List all open MDI drawings in AutoCAD with their individual `drawing_token`, active flag, read-only state, and revision.
- **Parameters:** none.

### 4. `get_selection`
Read the current PickFirst / implied selection set in AutoCAD (`drawing_token`, `count`, `entities[]`).
- **Parameters:** none.

### 5. `inspect_entities`
Deep-inspect specific entities by hexadecimal DWG handle (geometry, layer, color, linetype, lineweight, bounds, `is_from_xref`, `is_on_locked_layer`, `persistent_id`).
- **Parameters:**
  - `handles`: `string[]` (1..=200 hexadecimal handles).

### 6. `query_entities`
Query entities in Model Space or Paper Space with pagination and filtering.
- **Parameters:**
  - `entity_types?`: `EntityKind[]` (`line`, `polyline`, `circle`, `arc`, `spline`, `block_reference`, `text`, `m_text`, `dimension`, `hatch`).
  - `layers?`: `string[]`
  - `window?`: `{ min: Point3D, max: Point3D }` (2D bounding-box intersection)
  - `space?`: `"model_space" | "paper_space"`
  - `limit?`: `number` (default `200`, max `2000`)
  - `offset?`: `number` (default `0`)

### 7. `list_layers`
List all layers in the active drawing with ACI color, linetype, lineweight, `is_off`, `is_frozen`, `is_locked`, `is_plottable`, `is_xref_dependent`, and `entity_count`.
- **Parameters:** none.

### 8. `list_blocks`
List block definitions with handle, anonymous/layout/xref/dynamic flags, entity count, insertion reference count, `attribute_tags`, and `nested_block_names`.
- **Parameters:** none.

---

## B. Workflow, Validation, Execution & Rollback Tools (4)

### 9. `plan_operations`
Stages 4–5 (**Plan & Preview**): inspects live layers and referenced handles, validates all operations, and stores a deterministic `plan_id` bound to the live `drawing_token` without mutating the drawing.
- **Parameters:**
  - `drawing_token?`: `string`
  - `description?`: `string`
  - `operations`: `CadOperation[]` (1..=64 typed operations)
- **Returns:** `OperationPlan` (`plan_id`, `status`, `preview`, `validation`, `completed_stages`).

### 10. `validate_operations`
Validates an existing `plan_id` or a raw `operations` list against geometry rules (finite coordinates, non-degenerate lines/circles/polylines, large-coordinate warnings, ACI color range) and optional live AutoCAD checks (locked layers, Xrefs, missing handles).
- **Parameters:**
  - `plan_id?`: `string`
  - `operations?`: `CadOperation[]`
  - `check_live_drawing?`: `boolean` (default `true`)

### 11. `execute_operations`
Stages 6–8 (**Execute -> Verify -> Report**): re-validates live preconditions and `drawing_token`, commits all operations atomically inside a single AutoCAD `Transaction`, immediately re-reads all created/modified/deleted handles to verify actual post-commit state, and returns `ExecutionReport` with an `execution_id` for rollback.
- **Parameters:**
  - `plan_id`: `string`

### 12. `rollback_operations`
Atomically reverses a previous `execution_id` (erases created handles, restores modified entities from pre-edit snapshots, un-erases deleted entities) and verifies post-rollback state.
- **Parameters:**
  - `execution_id`: `string`
  - `drawing_token?`: `string`

---

## C. Direct Typed Mutation Tools (5)

Every direct mutation tool internally runs the full `Inspect -> Validate -> Plan -> [dry_run Preview] -> Execute -> Verify -> Report` pipeline.

### 13. `create_lines`
- **Parameters:** `drawing_token?`, `lines: LineSpec[]` (1..=500), `dry_run?: boolean`

### 14. `create_polylines`
- **Parameters:** `drawing_token?`, `polylines: PolylineSpec[]` (1..=500), `dry_run?: boolean`

### 15. `create_circles`
- **Parameters:** `drawing_token?`, `circles: CircleSpec[]` (1..=500), `dry_run?: boolean`

### 16. `modify_entities`
- **Parameters:** `drawing_token?`, `modifications: EntityModification[]` (1..=500), `dry_run?: boolean`
- Supports: `layer`, `color_index`, `translate`, `rotate_z_deg`, `pivot`, `scale_factor`, `radius` (for circles). Refuses locked layers and Xrefs.

### 17. `delete_entities`
- **Parameters:** `drawing_token?`, `handles: string[]` (1..=500), `dry_run?: boolean`, `confirm_high_risk?: boolean`
- Refuses locked layers and Xrefs; deleted entities are recoverable via `rollback_operations` or AutoCAD `UNDO`.

---

## D. v0.2.0 Geometry Engine & Spatial Analysis Tools (7)

### 18. `create_arcs`
- **Parameters:** `drawing_token?`, `arcs: ArcSpec[]` (1..=500, angles in radians CCW), `dry_run?: boolean`, `confirm_high_risk?: boolean`

### 19. `create_splines`
- **Parameters:** `drawing_token?`, `splines: SplineSpec[]` (1..=500, `fit_points`, `degree 1..=11`, `closed`), `dry_run?: boolean`, `confirm_high_risk?: boolean`

### 20. `measure_geometry`
- Measure 2D/3D point-to-point distance, entity lengths/perimeters/areas (`LINE`, `POLYLINE`, `CIRCLE`, `ARC`, `SPLINE`, `HATCH`, `DIMENSION`), and pairwise 2D intersections across specified `handles`.
- **Parameters:** `handles?: string[]`, `point_a?: Point3D`, `point_b?: Point3D`, `compute_intersections?: boolean`

### 21. `analyze_geometry_quality`
- Run R-tree spatial topology and CAD quality audit on the active drawing (or layer/window subset): duplicate lines, partial collinear overlaps, near-miss open endpoint gaps, non-zero Z elevations, large coordinates, micro-segments, and closed-loop topology counts.
- **Parameters:** `layers?: string[]`, `window?: BoundingBox3D`, `snap_tolerance?: number` (default `0.01`), `max_gap_distance?: number` (default `50.0`), `max_entities?: number` (default `20000`)

### 22. `spatial_query`
- Execute **2D XY planar** R-tree (`spatial-index`) broad-phase queries followed by **exact 2D narrow-phase geometry verification** (`geometry-core`) against live AutoCAD entities.
- **2D Scope Note:** Indexing, window intersection, and nearest-neighbor distances operate strictly in the **2D XY plane** (`index_dimensions: "2d_xy"`). Z elevation is ignored and exact 3D spatial queries are **not** claimed.
- **Parameters:** `layers?: string[]`, `window?: BoundingBox3D`, `nearest_point?: Point3D`, `nearest_k?: number` (default `10`), `exact_geometry_only?: boolean` (default `false` — when `true`, filters out broad-phase AABB false positives), `max_entities?: number` (default `20000`)
- **Returns:** `index_dimensions: "2d_xy"`, `broad_phase_window_count`, `exact_window_match_count`, `rtree_build_ms`, `rtree_query_ms`, `narrow_phase_ms`, `window_matches[]` (`bbox_intersects`, `exact_geometry_intersects`), `nearest_matches[]` (`bbox_distance`, `exact_distance`).

### 23. `compute_geometry_operation`
- Pure deterministic Rust CAD geometry calculation (`offset`, `trim`, `extend`, `split`, `join`) on live AutoCAD handles. Does not mutate the drawing; returns ready-to-plan `resulting_lines` / `resulting_polylines` specs.
- **Parameters:** discriminated by `kind` (`offset` | `trim` | `extend` | `split` | `join`).

### 24. `assign_persistent_ids`
- Write, read, or audit durable `KTS_DATA_ID` UUIDs stored inside each entity's AutoCAD `ExtensionDictionary` (`Xrecord`), with deterministic duplicate detection and remint policy for clones produced by `COPY`, `COPYCLIP`/`PASTECLIP`, `ARRAY`, `WBLOCK`, and `INSERT`+`EXPLODE`.
- **Remint Policy:** When `remint_duplicates: true` (default), scans ModelSpace for duplicate `KTS_DATA_ID` values, preserves the original UUID on the oldest entity (lowest numeric DWG handle), mints a fresh UUID on every newer clone, and stores the source UUID in a companion `KTS_PARENT_ID` `Xrecord` for lineage tracking. Refuses locked layers and Xrefs.
- **Parameters:** `handles?: string[]` (1..=200 unless `audit_all_model_space: true`), `remint_duplicates?: boolean` (default `true`), `audit_all_model_space?: boolean` (default `false`)

---

## Structured Error Codes

| Code | Meaning |
|---|---|
| `BRIDGE_OFFLINE` | Named Pipe not listening (AutoCAD closed or `MCPSTART` not running). |
| `NO_ACTIVE_DRAWING` | AutoCAD is open with zero active documents. |
| `DRAWING_TOKEN_MISMATCH` | Active drawing changed or was modified since planning. |
| `LAYER_LOCKED` | Target layer or entity's layer is locked. |
| `XREF_READ_ONLY` | Target layer or entity belongs to an External Reference. |
| `HANDLE_NOT_FOUND` | Referenced DWG handle does not exist or is erased. |
| `INVALID_GEOMETRY` | Non-finite coordinates, zero-length line, invalid radius, or out-of-bounds value. |
| `INVALID_PARAMETERS` | Schema/limit violation or unsupported method. |
| `PERMISSION_DENIED` | Server or AutoCAD Bridge is in `read_only` mode, or DWG is read-only. |
| `VERIFICATION_FAILED` | Post-commit re-inspection disagreed with expected transaction outcome. |
| `TIMEOUT` | AutoCAD did not respond within timeout (e.g., modal dialog open). |
