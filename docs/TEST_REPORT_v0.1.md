# MCP_AutoCAD v0.1.0 — Test & Verification Report

- **Date:** 2026-12-27
- **Environment:** Windows 11 x64 (`10.0.26300`), Rust `1.100.1` (`x86_64-pc-windows-msvc`), `.NET 8.0.428 SDK`, AutoCAD 2026 `R25.1.164.0.0` (`net8.0-windows`)

> In accordance with project engineering standards, this report strictly distinguishes between **real/live-verified**, **simulated/harness-verified**, and **pending live AutoCAD GUI verification**.

---

## 1. Real / Live-Verified Results

| Area | Verification Method | Result |
|---|---|---|
| **Rust Core Build (Release)** | `cargo build --release --bin autocad-mcp-server` | **PASS** — 0 warnings, 0 errors (`target/release/autocad-mcp-server.exe`, 6.37 MB) |
| **C# AutoCAD .NET 8 Plugin Build (Release)** | `dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Release` against live AutoCAD 2026 `accoremgd.dll` / `acdbmgd.dll` / `acmgd.dll` (`25.1.164.0.0`) discovered via Windows Registry | **PASS** — 0 warnings, 0 errors (`bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`, 72.7 KB) |
| **Rust Core Unit Tests** | `cargo test --workspace` (`geometry-core`: 5, `validation`: 3, `planner`: 1) | **PASS** — 9/9 passed |
| **Windows Named Pipe Wire Protocol** | `real_windows_named_pipe_wire_protocol_roundtrip` over real OS Named Pipe (`\\.\pipe\kts-autocad-mcp-test-*`, 4-byte LE framing + JSON-RPC) | **PASS** — 1/1 passed |
| **Live MCP `stdio` JSON-RPC Handshake** | Spawned compiled `autocad-mcp-server.exe --mock`, sent `initialize`, `notifications/initialized`, `tools/list`, `tools/call (remote_status)` | **PASS** — `mcp-autocad v0.1.0`, `protocolVersion=2025-06-18`, all **17 tools** registered, `remote_status` ok, zero `stdout` log pollution |
| **JSON Schema Export** | `autocad-mcp-server --export-schemas schemas` | **PASS** — generated `bridge-request.schema.json`, `bridge-response.schema.json`, `kts-cad-object.schema.json` |
| **Geometry Audit Benchmarks (Release)** | `cargo test -p geometry-core --test benchmarks --release -- --nocapture` | **PASS** — see table below |

### Measured Geometry Audit Benchmarks (Release)

| Synthetic Drawing Size (+10 deliberate duplicates) | Elapsed Time | Duplicates Found | Non-Zero Z Detected |
|---:|---:|---:|---:|
| **1,010 entities** | **0.13 ms** | 10 / 10 | 3 / 3 |
| **10,010 entities** | **2.11 ms** | 10 / 10 | 21 / 21 |
| **100,010 entities** | **26.66 ms** | 10 / 10 | 201 / 201 |

---

## 2. Simulated / Harness-Verified Results (`MockAutoCadBridge`)

The following end-to-end flows were verified automatically through `AutoCadMcpService` + `MockAutoCadBridge` (`crates/mcp-server/tests/integration_tests.rs`):

- `end_to_end_read_plan_execute_verify_and_rollback`: **PASS** — Full 8-stage pipeline (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`), `create_lines`, `create_polylines`, `create_circles`, `query_entities`, `get_selection`, `modify_entities`, and deterministic `rollback_operations` with post-rollback handle verification.
- `protects_locked_layers_and_xref_entities`: **PASS** — Rejected mutations on locked layer `A-LOCKED` (`LAYER_LOCKED`) and Xref entity (`XREF_READ_ONLY`).
- `handles_offline_bridge_closed_drawing_and_tab_switch`: **PASS** — Verified `DRAWING_TOKEN_MISMATCH` after switching MDI drawing tabs, `NO_ACTIVE_DRAWING` when no drawing is active, and graceful `BRIDGE_OFFLINE` reporting when AutoCAD disconnects.
- `rejects_invalid_ai_parameters_and_read_only_mode`: **PASS** — Verified `PERMISSION_DENIED` under `read_only` mode, plus rejection of empty handles, `Infinity`/`NaN`, negative circle radius, illegal layer characters, out-of-range ACI color, and non-hex handles.

---

## 3. Pending Live Interactive AutoCAD 2026 Verification

AutoCAD 2026 was not launched interactively during this automated build session. The following checklist should be run inside a live AutoCAD 2026 window:

- [ ] Launch AutoCAD 2026, open a sample DWG, and run `NETLOAD` -> `bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`.
- [ ] Run `MCPSTATUS` in AutoCAD command line to confirm Named Pipe endpoint & `drawing_token`.
- [ ] Connect an MCP client (Antigravity / Claude Code / Codex) to `target/release/autocad-mcp-server.exe` (without `--mock`).
- [ ] Verify live `remote_status` (`simulated: false`), `drawing_info`, `list_layers`, `list_blocks`, `get_selection`.
- [ ] Run a live `plan_operations` -> `execute_operations` -> `rollback_operations` roundtrip on a test DWG, plus verify `Ctrl+Z` native Undo.
- [ ] Verify live `LAYER_LOCKED`, `XREF_READ_ONLY`, modal-dialog timeout, and MDI tab-switch rejection on a real multi-tab DWG session.

---

## 4. Known Limitations & Issues in v0.1.0

1. **AutoCAD Version Scope:** Currently targets `.NET 8.0` (`net8.0-windows`) for AutoCAD 2025/2026. AutoCAD 2021–2024 (`net48`) is not yet multi-targeted.
2. **Unsigned Development DLL:** `AutoCadMcpBridge.dll` is unsigned; AutoCAD's `SECURELOAD` prompt will ask the operator to approve loading on first `NETLOAD`.
3. **In-Memory Rollback Journal:** Rollback journals live in AutoCAD process memory for the current session (not persisted across AutoCAD restarts); native AutoCAD `UNDO` remains available inside the DWG session.
4. **Modify Snapshot Granularity:** `EntitySnapshot` captures exact geometric restoration for `Line`, `Circle`, and `Polyline` plus `Layer`/`ColorIndex` for all entities; arbitrary transforms on other entity types (`Spline`, `Hatch`, `BlockReference`) rely on AutoCAD's native `UNDO` in v0.1.
5. **Local IPC Only:** v0.1 intentionally restricts IPC to local Windows Named Pipe with current-user SID ACL. Authenticated remote MCP transport is deferred to later milestones.
6. **Git SHA-256 Repo & .NET 8 SourceLink:** Because `kthtuan/Autocad_mcp` uses Git SHA-256 `objectformat`, `AutoCadMcpBridge.csproj` explicitly disables MSBuild's legacy Git SourceLink query (`EnableSourceControlManagerQueries=false`).

---

## 5. Implementation Plan for v0.2.0 (Geometry Engine & Spatial Analysis)

1. **Add `crates/spatial-index`:** R-tree spatial index over entity bounding boxes for sub-millisecond window/nearest queries on 100k+ entity drawings.
2. **Expand `crates/geometry-core`:**
   - Full `ARC` & `SPLINE` geometry representation and curve tessellation.
   - 2D CAD operations: offset, trim, extend, join, split, and intersection graph extraction.
   - Open-gap, micro-segment, and overlapping-line detection with structured repair plans.
   - Complete OCS (Arbitrary Axis Algorithm) + UCS transform pipelines.
3. **Bridge Enhancements:**
   - Live streaming/chunked entity export for 100k+ entity DWG files with progress & cancellation tokens.
   - Live AutoCAD 2026 automated smoke-test harness (`accoreconsole.exe` headless batch test!).
   - Optional `net48` multi-targeting if AutoCAD 2024 support is prioritized.
