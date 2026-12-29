# MCP_AutoCAD — AI-Powered Architectural CAD Platform

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Milestone: v0.3.0-alpha.11.1](https://img.shields.io/badge/Milestone-v0.3.0--alpha.11.1-orange.svg)](ROADMAP.md)

**MCP_AutoCAD** is an open-source plugin and Rust Core engine connecting **Autodesk AutoCAD** with AI assistants via the **Model Context Protocol (MCP)**. Built within the **KTS Data** ecosystem, it is designed as a foundation for architectural CAD understanding, safe transactional drafting, standards compliance, and future 2D-to-3D interoperability with **MCP_Sketchup**.

---

## Architecture Overview (Rust-First, Not Rust-Only)

- **Rust Core & MCP Server (`crates/`):**
  - `project-schema` — Shared IPC protocol contracts, CAD DTOs (`LINE`, `POLYLINE`, `CIRCLE`, `ARC`, `SPLINE`, `ELLIPSE`, `TEXT`/`MTEXT`, `LEADER`/`MLEADER`, `SOLID`, `TABLE`, `HATCH`, `DIMENSION`, `BLOCK_REFERENCE`), structured error codes, and KTS Data cross-app `KtsCadObject` schema.
  - `spatial-index` — High-performance **2D XY planar** R-tree (`rstar`) spatial index for broad-phase window queries, K-nearest lookups, and proximity discovery (Z is ignored by the index; exact 2D narrow-phase geometry verification runs in `geometry-core`).
  - `geometry-core` — Deterministic 2D/3D CAD math (length, perimeter, area with bulge arcs, intersections, OCS/UCS transforms, `offset` with `inward`/`outward` side, `trim/extend/split/join`, exact 2D narrow-phase window/distance checks, R-tree polyline/line topology QA with near-parallel misalignment detection, drawing cluster/outlier segmentation, and VNI-Windows / TCVN3 → Unicode text normalization).
  - `recognition` — Project-agnostic architectural recognition engine (walls, columns, separated door metrics, spaces with interior holes, layered 2.5D elements with exact polygon clipping, Vietnamese VNI/TCVN3 decoding, sheet layout intelligence, and 7-stage cross-drawing dossier search).
  - `validation` — Coordinate/parameter guardrails, batch limits, execution risk policies, `read_only` enforcement, locked-layer, Xref, semantic, and placement-guard protection.
  - `planner` — Mandatory 8-stage workflow (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`), deterministic `PlanStore`, and post-execution verification.
  - `mcp-server` — Official `rmcp` stdio MCP server (`autocad-mcp-server.exe`) + Windows Named Pipe IPC client + revision-coherent snapshot cache + `MockAutoCadBridge`.
- **C# AutoCAD .NET 8 Bridge (`bridges/autocad-dotnet/`):**
  - `AutoCadMcpBridge.dll` targeting `net8.0-windows` (AutoCAD 2025/2026) with zero third-party NuGet dependencies and zero hardcoded paths.
  - Current-user SID-secured Windows Named Pipe server (`\\.\pipe\kts-autocad-mcp-<user>`).
  - Safe UI-thread marshalling, `DocumentLock`, atomic `Transaction`, `drawing_token` protection, and deterministic `rollback_operations`.
  - **No arbitrary code, command-line, or AutoLISP execution by default.**

See [ARCHITECTURE.md](ARCHITECTURE.md) and [docs/ADR-001-architecture.md](docs/ADR-001-architecture.md) for detailed design decisions.

---

## v0.3.0-alpha.11.1 MCP Tools (41)

| Group | Tools |
|---|---|
| **Inspection, Layouts, Blocks & Capture (11)** | `remote_status`, `drawing_info`, `list_open_drawings`, `get_selection`, `inspect_entities`, `query_entities`, `list_layers`, `list_blocks`, `inspect_block_definition`, `list_layouts`, `capture_view` |
| **Workflow, Safety & Persistence (5)** | `plan_operations`, `validate_operations`, `execute_operations`, `rollback_operations`, `save_drawing` |
| **Typed Drafting & Annotation (15)** | `create_lines`, `create_polylines`, `create_circles`, `create_arcs`, `create_splines`, `create_texts`, `create_mtexts`, `create_mleaders` (with multi-segment detour `waypoints` & path collision check), `create_hatches`, `create_dimensions`, `insert_blocks`, `create_tables`, `manage_layers`, `modify_entities` (incl. in-place polyline vertex & `AcDbTable` edits), `delete_entities` |
| **Geometry, Spatial, Clusters & Identity (6)** | `measure_geometry`, `analyze_geometry_quality`, `spatial_query`, `detect_drawing_clusters`, `compute_geometry_operation`, `assign_persistent_ids` |
| **Architectural Recognition, Placement & Dossier (4)** | `recognize_architectural_plan`, `plan_object_placement`, `plan_drawing_completion`, `search_project_dossier` |

Full parameter and error code reference: [docs/MCP_TOOLS.md](docs/MCP_TOOLS.md).

> **Alpha Governance Note:** `v0.3.0-alpha.11.1` remains in **alpha** (PR #11 open for architect review — not merged). `MCP_SketchUp` integration is strictly data-contract only (`auto_3d_generation_enabled = false`, no automated 3D generation).

---

## Quick Start (1-Click Auto-Load Install)

1. **Build & Install Autodesk Autoloader `.bundle` + MCP Server + Client Configs:**
   ```powershell
   .\scripts\install-autocad-mcp.ps1 -BuildIfMissing
   ```
   - Installs the official Autodesk Autoloader bundle (`%APPDATA%\Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\`) so AutoCAD 2025/2026 **auto-loads the bridge on every startup** (no manual `NETLOAD`).
   - Copies `autocad-mcp-server.exe` to `%LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\`.
   - Auto-registers `autocad-mcp` for **Google Antigravity**, **Claude Desktop**, and **Codex CLI** (with `.bak` backups).
2. **Restart AutoCAD 2025/2026** and verify with `MCPSTATUS`.
3. **Reload MCP servers** in your AI client (see [docs/INSTALL_AND_DEBUG.md](docs/INSTALL_AND_DEBUG.md) for Claude Code, Cursor, Local LLMs, and troubleshooting).

---

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — System architecture, IPC framing, threading, and rollback design
- [docs/ADR-001-architecture.md](docs/ADR-001-architecture.md) — Technical decisions & environment audit
- [docs/MCP_TOOLS.md](docs/MCP_TOOLS.md) — Complete API reference for all 41 `v0.3.0-alpha.11.1` MCP tools
- [docs/EVALUATION_PROTOCOL.md](docs/EVALUATION_PROTOCOL.md) — Zero-hardcode independent evaluator (`EV-01..EV-15`), `T0–T8` masking, holdout freeze & 4-mode protocol
- [docs/ARCHITECTURAL_RECOGNITION.md](docs/ARCHITECTURAL_RECOGNITION.md) — Project-agnostic recognition architecture, `GEN-01..GEN-15` invariants & real-DWG findings
- [docs/SPATIAL_25D.md](docs/SPATIAL_25D.md) — Layered 2.5D model, exact polygon clipping, 6-state vs 5-state audit & `MCP_SketchUp` data contract
- [docs/DATA_PROVENANCE.md](docs/DATA_PROVENANCE.md) — P0.6 three-layer synchronization (`raw`/`resolved`/`approved`), `persistent_id`, `change_log[]` & `SYNC-01..SYNC-10`
- [docs/MEASUREMENT_ACCURACY.md](docs/MEASUREMENT_ACCURACY.md) — `MeasurementKind`, separated `DoorMetrics`, `Corpus-B` 6-number & `Corpus-E` `D2` reconciliations
- [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) — Honest categorized registry of open limitations & backlog items
- [docs/TEST_REPORT_v0.3.0-alpha.md](docs/TEST_REPORT_v0.3.0-alpha.md) — Full `v0.3.0-alpha.1`–`alpha.11.1` verification report, P4.3 delta table, P5 acceptance table & `Corpus-G` holdout evaluation
- [docs/INSTALL_AND_DEBUG.md](docs/INSTALL_AND_DEBUG.md) — Build, NETLOAD, MCP client config, and debugging guide
- [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) — AutoCAD / .NET / Rust / MCP compatibility matrix
- [docs/TEST_REPORT_v0.2.4.md](docs/TEST_REPORT_v0.2.4.md) — Analytical conic bounds, non-uniform block affine ellipses, truncation disclosure, 7 new P0/P1/P2 drafting tools (35 total), 3-source real corpus audit, and fresh-reopen architectural acceptance report (`Δ = 0.0000 mm`)
- [docs/TEST_REPORT_v0.2.3.md](docs/TEST_REPORT_v0.2.3.md) — Tilted OCS Circle/Arc exact scope, strict `required_accuracy` modes, clean-tree embedded binary provenance, and full end-to-end real architectural DWG task report (with dimensional deviations & missing-tool gap analysis)
- [docs/TEST_REPORT_v0.2.2.md](docs/TEST_REPORT_v0.2.2.md) — Real-DWG Hardening verification report (28 MCP tools, recursive WCS block expansion, `Table`/`Ellipse`/`Leader`/`MLeader`/`Solid`, VNI/TCVN3 decoding, polyline/misalignment QA, clusters, safe `save_drawing`, snapshot cache)
- [docs/TEST_REPORT_v0.2.1.md](docs/TEST_REPORT_v0.2.1.md) — Sandboxed Live AutoCAD 2026 v0.2.1 Reliability & Verification report (37/37 live tests, all 24 tools, narrow-phase R-tree, KTS_DATA_ID remint, realistic architectural DWG benchmark, disjoint timings, raw logs)
- [docs/TEST_REPORT_v0.2.0.md](docs/TEST_REPORT_v0.2.0.md) — Live AutoCAD 2026 v0.2.0 baseline report (18.2x indexed-cursor 100k speedup)
- [docs/TEST_REPORT_v0.1.1.md](docs/TEST_REPORT_v0.1.1.md) — Live AutoCAD 2026 v0.1.1 stability report (28/28 passed)
- [docs/TEST_REPORT_v0.1.md](docs/TEST_REPORT_v0.1.md) — Initial v0.1.0 build & simulated test report
- [ROADMAP.md](ROADMAP.md) — Milestone plan from v0.1 through v1.0
- [SECURITY.md](SECURITY.md) — Security model & policy
- [CHANGELOG.md](CHANGELOG.md) — Release history

## License

Licensed under the **GNU General Public License v3.0** — see [LICENSE](LICENSE).
