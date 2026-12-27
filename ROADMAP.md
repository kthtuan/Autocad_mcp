# MCP_AutoCAD Roadmap

This roadmap tracks the staged evolution of `MCP_AutoCAD` within the **KTS Data** ecosystem. Features are only promoted once the underlying foundation is verified and stable.

## v0.1.0–v0.1.1 — MCP Connection & Core Bridge (Completed)
- Rust Workspace (`project-schema`, `geometry-core`, `validation`, `planner`, `mcp-server`).
- Official Rust MCP Server (`rmcp`, `stdio` transport) with 17 typed tools.
- C# AutoCAD .NET 8 Bridge (`AutoCadMcpBridge.dll`) for AutoCAD 2025/2026 + 1-click `.bundle` autoloader.
- Bidirectional Windows Named Pipe IPC (current-user ACL, length-prefixed UTF-8 JSON).
- Mandatory 8-stage workflow (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`).
- Atomic AutoCAD transactions, `drawing_token` protection, locked-layer/Xref guards, and deterministic `rollback_operations`.
- Live AutoCAD 2026 verification (28/28 passed) + 1k/10k/100k benchmarks.

## v0.2.0–v0.2.2 — Geometry Engine, Spatial Analysis & Real-DWG Hardening (Current Milestone)
- Dedicated `crates/spatial-index` (**2D XY planar** R-tree spatial index for sub-millisecond broad-phase window/nearest queries on 100k+ entities) + exact 2D narrow-phase verification (`geometry-core`).
- Geometric operations: `offset` (with `inward`/`outward` side), `trim`, `extend`, `join`, `split`, intersection graphs, topology extraction.
- `LINE` + `POLYLINE` duplicate/overlap/near-parallel misalignment/dangling-gap QA & `non_zero_z` across all entities including `BlockReference`.
- Extended entity support: `ARC`, `SPLINE`, `ELLIPSE`, `HATCH`, `TEXT`/`MTEXT`, `LEADER`/`MLEADER`, `SOLID`, `TABLE`, `DIMENSION`, OCS/UCS transforms.
- Recursive `BlockReference` WCS expansion (`inspect_block_definition`, `expand_blocks`), `list_layouts` (+ viewports), `detect_drawing_clusters`, safe `save_drawing`, VNI-Windows/TCVN3 → Unicode text decoding, and revision-coherent snapshot caching.
- Durable `KTS_DATA_ID` `Xrecord` storage + duplicate clone remint policy (`KTS_PARENT_ID` lineage).

## v0.3.0 — Architectural Recognition (Next)
- Dedicated `crates/recognition` engine operating on both ModelSpace and expanded `BlockReference` geometry:
  - Parallel wall pair & centerline recognition.
  - Structural columns, doors, windows, stairs, grid axes, site boundaries, and enclosed room polygons (matched with Unicode/VNI/TCVN3 room labels).
- Explicit `source_handles` (plus `parent_block_handle`), `geometry`, `dimensions`, `confidence`, `rationale`, `uncertainties`, and mandatory Preview + user confirmation before any mutation.

## v0.4.0 — Intelligent Block Management
- Dedicated `crates/block-intelligence` crate:
  - Repeated geometry clustering & automatic block creation proposals.
  - Geometric equivalence matching across blocks.
  - Parent/child block hierarchy, Dynamic Blocks & Attribute inspection/editing.
  - Cross-drawing block conflict detection and safe shared-block updates.

## v0.5.0 — CAD Standards & Quality Control
- Dedicated `crates/cad-standards` crate:
  - Layer, color, lineweight, linetype, text style, dim style, hatch, and DWT template governance.
  - Company/project customizable standard profiles (JSON/YAML).
  - Pre/post-edit QC checks (Z-elevation errors, nested blocks, malformed hatches, unused/garbage entities).

## v0.6.0 — Drawing & Document Management
- Dedicated `crates/drawing-diff` crate for revision comparison (added/removed/modified entities).
- Paper Space layouts, viewports, Xref management, title blocks, drawing registers.
- Area & element quantity schedules, CAD tables, and batch PDF plotting.

## v0.7.0 — MCP_Sketchup Integration
- Cross-application synchronization between `MCP_AutoCAD` (2D/3D DWG) and `MCP_Sketchup` (3D SKP) using `project-schema`'s `KtsCadObject`.
- 2D architectural floorplan-to-3D SketchUp extrusion pipeline and bidirectional revision tracking.

## v1.0.0 — Production Release
- Signed AutoCAD `.bundle` installer and Windows distribution package.
- Hardened remote MCP transport (authenticated TLS/WebSocket) alongside local `stdio`.
- Comprehensive compatibility matrix, regression suite, and production SLA documentation.
