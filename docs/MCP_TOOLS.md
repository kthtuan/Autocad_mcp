# MCP_AutoCAD v0.1 — Tool API Reference

All 17 tools are exposed by `autocad-mcp-server` over MCP `stdio` with strongly typed `schemars` JSON Schemas and structured error payloads (`ErrorCode`, `message`, optional `handle` and `layer`).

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
- **Parameters:** `drawing_token?`, `handles: string[]` (1..=500), `dry_run?: boolean`
- Refuses locked layers and Xrefs; deleted entities are recoverable via `rollback_operations` or AutoCAD `UNDO`.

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
