# MCP_AutoCAD Roadmap

This roadmap tracks the staged evolution of `MCP_AutoCAD` within the **KTS Data** ecosystem. Features are only promoted once the underlying foundation is verified and stable.

## v0.1.0 — MCP Connection & Core Bridge (Current Milestone)
- Rust Workspace (`project-schema`, `geometry-core`, `validation`, `planner`, `mcp-server`).
- Official Rust MCP Server (`rmcp`, `stdio` transport) with 17 typed tools.
- C# AutoCAD .NET 8 Bridge (`AutoCadMcpBridge.dll`) for AutoCAD 2025/2026.
- Bidirectional Windows Named Pipe IPC (current-user ACL, length-prefixed UTF-8 JSON).
- Mandatory 8-stage workflow (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`).
- Atomic AutoCAD transactions, `drawing_token` protection, locked-layer/Xref guards, and deterministic `rollback_operations`.
- Automated unit, protocol, safety, and 1k/10k/100k geometry benchmark tests.

## v0.2.0 — Geometry Engine & Spatial Analysis
- Dedicated `crates/spatial-index` (R-tree spatial indexing for sub-millisecond window/nearest queries on 100k+ entities).
- Geometric operations: offset, trim, extend, join, split, intersection graphs, topology extraction.
- Open-gap, micro-segment, and overlapping-geometry detection with repair proposals.
- Extended entity support: `ARC`, `SPLINE`, `HATCH`, `TEXT`/`MTEXT`, `DIMENSION`, OCS/UCS transforms.
- Optional `.NET Framework 4.8` multi-target bridge for AutoCAD 2021–2024 (after hardware verification).

## v0.3.0 — Architectural Recognition
- Dedicated `crates/recognition` engine for schematic floor plans:
  - Parallel wall pair & centerline recognition.
  - Structural columns, doors, windows, stairs, grid axes, site boundaries, and enclosed room polygons.
- Explicit confidence scoring and mandatory confirmation requests when dimensions or architectural semantics are ambiguous.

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
