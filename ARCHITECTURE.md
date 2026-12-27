# MCP_AutoCAD — System Architecture (v0.2.3)

## 1. Architectural Philosophy: Rust-First, Not Rust-Only

`MCP_AutoCAD` splits responsibilities cleanly along process, memory-safety, and CAD host API boundaries:

```text
+--------------------+      MCP (JSON-RPC 2.0 / stdio)      +-------------------------------+
|  AI / MCP Client   | <----------------------------------> |  Rust MCP Server & Core       |
| (Claude, Codex,    |                                      |  (autocad-mcp-server)         |
|  Antigravity, LLM) |                                      |                               |
+--------------------+                                      |  - project-schema             |
                                                            |  - geometry-core              |
                                                            |  - validation (guardrails)    |
                                                            |  - planner (8-stage workflow) |
                                                            |  - mcp-server (rmcp 3.17)     |
                                                            +---------------+---------------+
                                                                            |
                                           Length-Prefixed UTF-8 JSON-RPC   |
                                           over Local Windows Named Pipe    |
                                           (\\.\pipe\kts-autocad-mcp-<sid>) |
                                           (Current-User DACL, No TCP Port) |
                                                                            v
                                                            +-------------------------------+
                                                            |  C# AutoCAD .NET 8 Bridge     |
                                                            |  (AutoCadMcpBridge.dll)       |
                                                            |                               |
                                                            |  - PipeServer (background)    |
                                                            |  - MainThreadDispatcher       |
                                                            |  - DocumentRouter & Locks     |
                                                            |  - Transaction + Journal      |
                                                            |  - Read/Write Handlers        |
                                                            +---------------+---------------+
                                                                            |
                                                                In-Process .NET 8 API
                                                               (accoremgd / acdbmgd / acmgd)
                                                                            v
                                                            +-------------------------------+
                                                            |  Autodesk AutoCAD 2025/2026   |
                                                            |  (DWG Database / MDI Docs)    |
                                                            +-------------------------------+
```

### Why This Split?
1. **Rust Core (`crates/*`)**:
   - Deterministic, memory-safe CAD math, coordinate transformations (WCS/UCS), validation, planning, and schema normalization.
   - Fast enough to inspect, validate, and analyze 100,000+ entities without blocking the AutoCAD UI thread.
   - Hosts the official MCP Server (`rmcp`) over `stdio` (with future authenticated remote HTTP/SSE transport behind the same router).
   - Fully testable in CI without needing an AutoCAD license via the `BridgeTransport` trait and an in-memory `MockBridge`.
2. **C# AutoCAD Bridge (`bridges/autocad-dotnet`)**:
   - AutoCAD 2025/2026 hosts the **.NET 8.0 (`net8.0-windows`)** runtime in-process (`acdbmgd.runtimeconfig.json` confirms `tfm: net8.0`).
   - Only an in-process `.NET` DLL loaded via `NETLOAD` or an `.bundle` autoloader can safely invoke `DocumentLock`, `TransactionManager`, `BlockTableRecord`, and `Editor.SelectImplied()`.
   - Strictly thin & defensive: executes typed, whitelisted JSON-RPC operations only — **no arbitrary command/LISP/C# execution**.

---

## 2. Mandatory 8-Stage Execution Pipeline

Every mutating operation flows through the enforced 8-stage pipeline implemented in `crates/planner` and `crates/validation`:

1. **Inspect** — Read live AutoCAD state (`drawing_info`, `list_layers`, `query_entities`, `get_selection`) and obtain `drawing_token`.
2. **Analyze** — Parse geometry in `geometry-core` (bounds, lengths, areas, large-coordinate checks, duplicate/degenerate checks).
3. **Recognize** — Classify CAD primitives & architectural semantics (v0.1: primitive & layer/block context; v0.3+: walls, columns, doors, rooms).
4. **Plan** — Build a deterministic `OperationPlan` with unique `plan_id`, bound to a specific `drawing_token`, target handles, and expected side effects.
5. **Preview** — Return structured human- and AI-readable diff/preview summary (created counts, modified handles, warnings, risk level) before mutating DWG.
6. **Execute** — Transmit validated typed operations to the C# Bridge, acquire `DocumentLock`, open a single atomic `Transaction`, capture pre-edit snapshots for rollback, and commit.
7. **Verify** — Re-read affected handles from AutoCAD immediately after commit to confirm actual existence, layer, and coordinates. Never report success on unverified state.
8. **Report** — Return structured `ExecutionReport` containing `execution_id`, verified entity summaries, warnings, rollback handle, and any errors.

---

## 3. IPC Protocol (Rust Core <-> C# AutoCAD Bridge)

- **Transport**: Windows Named Pipe (`\\.\pipe\kts-autocad-mcp-<username-or-override>`).
  - Configured with `PipeAccessRule` restricting access strictly to the current Windows user SID (`WindowsIdentity.GetCurrent().User`) and `PipeOptions.CurrentUserOnly`.
  - No open TCP ports, no Windows Firewall prompts, no file-size ceiling.
- **Framing**: 4-byte unsigned little-endian length prefix (`u32`) + UTF-8 JSON body. Maximum frame size: `32 MiB`.
- **Envelope**:
  - Request: `{ "protocol_version": 1, "request_id": "<uuid>", "method": "<bridge_method>", "timeout_ms": 15000, "params": { ... } }`
  - Response: `{ "protocol_version": 1, "request_id": "<uuid>", "ok": true, "result": { ... }, "error": null, "duration_ms": 12 }`
- **Error Codes**: Structured machine-readable codes (`BRIDGE_OFFLINE`, `NO_ACTIVE_DRAWING`, `DRAWING_TOKEN_MISMATCH`, `LAYER_LOCKED`, `XREF_READ_ONLY`, `HANDLE_NOT_FOUND`, `INVALID_GEOMETRY`, `PERMISSION_DENIED`, `TIMEOUT`, `TRANSACTION_FAILED`, `ROLLBACK_FAILED`).

---

## 4. Threading, Transaction & Rollback Model in AutoCAD

- **Main-Thread Marshalling**:
  - The Named Pipe server runs asynchronously on .NET thread-pool threads so AutoCAD never freezes waiting for I/O.
  - On plugin initialization (`IExtensionApplication.Initialize`), the bridge captures a main-thread WinForms hidden message window (`Control`) and marshals all AutoCAD API calls onto the UI thread via `BeginInvoke`, with per-request cancellation and timeout guards.
- **Document Locking & Transactions**:
  - Multi-drawing safe: requests may specify `drawing_id` or default to `MdiActiveDocument`.
  - Every mutating call validates `drawing_token` (bound to session ID + document database pointer hash + edit revision) so edits never land in the wrong drawing if the user switched tabs.
  - Acquires `using var docLock = doc.LockDocument();` and executes all operations in one `Transaction`. Any exception aborts the entire transaction cleanly.
- **Deterministic Rollback (`rollback_operations`)**:
  - Every committed execution stores a journal entry (`ExecutionJournal`) containing:
    - Created entity handles (rollback erases them).
    - Modified entity pre-edit snapshots (layer, color, coordinates/geometry — rollback restores them).
    - Deleted entity handles (rollback un-erases them via `tr.GetObject(id, OpenMode.ForWrite, openErased: true); ent.Erase(false);`).
  - Native AutoCAD `UNDO` recording remains enabled so users can also press `Ctrl+Z` manually.

---

## 5. KTS Data Cross-App Entity Schema (`project-schema`)

To support future `MCP_Sketchup` 2D-to-3D interoperability without breaking changes, `crates/project-schema` defines `KtsCadObject`:
- `persistent_id`: Stable cross-app UUID / DWG handle composite (`dwg:<doc_guid>:<handle>`).
- `object_type`: Normalized CAD/architectural type (`line`, `polyline`, `circle`, `arc`, `block_ref`, future `wall`, `column`, `door`, `room`).
- `geometry`: Structured WCS coordinates in millimeters (`mm`) alongside source drawing units.
- `units`: Explicit `CadUnit` (`Millimeters`, `Centimeters`, `Meters`, `Inches`, `Feet`, `Unitless`).
- `coordinate_system`: `Wcs` / `Ucs` origin & basis vectors.
- `level`, `material`, `dimensions`, `layer_tag`, `metadata`, `revision`.

---

## 6. Workspace Crates (v0.2.3 Active)

Following the principle of **no empty placeholder modules**:
- `crates/project-schema` — Protocol envelopes (including embedded server/bridge Git commit & working-tree provenance in `RemoteStatusResult`), strictly disjoint `StageTimings`, CAD entity DTOs (`LINE`, `POLYLINE`, `CIRCLE`, `ARC`, `SPLINE`, `ELLIPSE`, `TEXT`/`MTEXT`, `LEADER`/`MLEADER`, `SOLID`, `TABLE`, `HATCH`, `DIMENSION`, `BLOCK_REFERENCE` with `source_entity_handle`, `block_instance_path`, `block_name_path`, `parent_block_handle`/`parent_block_name`/`block_depth`), KTS cross-app schema, error codes.
- `crates/spatial-index` — **2D XY planar** R-tree (`rstar 0.12`) spatial index (STR bulk-load, broad-phase 2D AABB window intersection, and lazy lower-bound `iter_nearest` for exact branch-and-bound K-nearest). Z elevation is explicitly excluded from spatial indexing; this crate does **not** perform exact 3D spatial queries.
- `crates/geometry-core` — 2D/3D primitives, OCS Arbitrary Axis & UCS transforms, metrics (length, area, perimeter, bbox), 3-tier narrow-phase verification (`exact` | `approximate` | `unsupported` with tilted 3D `Circle`/`Arc` & `Ellipse` OCS projection and `-Z` Arbitrary Axis reflection), `offset` (with `inward`/`outward`/`left`/`right` side) / `trim/extend/split/join`, R-tree `LINE`+`POLYLINE` gap/overlap/near-parallel misalignment/loop topology QA, spatial drawing cluster & outlier detection (`detect_drawing_clusters`), and VNI-Windows / TCVN3 → Unicode text normalizer (`vn_text`).
- `crates/validation` — Input guardrails (supporting VN2000/UTM millimeter coordinates up to `1.5e10` mm with `1e6` large-coordinate warnings), batch caps, high-risk execution policies, permission modes, locked-layer/Xref enforcement.
- `crates/planner` — 8-stage workflow engine, `PlanStore`, preview builder, execution journal & verification comparator.
- `crates/mcp-server` — `autocad-mcp-server` binary (`rmcp` stdio), Named Pipe client, revision-coherent entity snapshot cache keyed by `(drawing_token, expand_blocks, max_block_depth)`, `MockBridge`, 28 MCP tools.
- `bridges/autocad-dotnet` — AutoCAD 2025/2026 `.NET 8` plugin DLL (`v0.2.2`) with revision-coherent `ObjectId[]` indexed cursor pagination, recursive `BlockReference` WCS expansion (Layer `"0"` inheritance + mirror-aware arc/bulge transforms), `AcDbTable` cell extraction, `Layout`/`Viewport` enumeration, safe `save_drawing` (`SaveAs` copy by default), disjoint per-stage timing telemetry, and `KTS_DATA_ID` `Xrecord` storage + deterministic duplicate-remint policy (`KTS_PARENT_ID` lineage).

### Disjoint Timing Accounting (`StageTimings`)
Every bridge-backed tool call reports strictly non-overlapping timing buckets so IPC, serialization, and processing are never double-counted:
- `bridge_total_ms ≈ bridge_request_read_ms + bridge_dispatch_wait_ms + autocad_read_ms + autocad_execute_ms + bridge_serialize_ms`
- `ipc_roundtrip_ms = max(0, client_ipc_wall_ms - bridge_total_ms)` (pure OS pipe wire + thread wake-up overhead)
- `total_tool_wall_ms ≈ bridge_total_ms + ipc_roundtrip_ms + rust_processing_ms`

Planned crates (`recognition`, `block-intelligence`, `drawing-diff`, `cad-standards`, `bridges/sketchup-ruby`) will be added in milestones v0.3–v0.7 per `ROADMAP.md`.
