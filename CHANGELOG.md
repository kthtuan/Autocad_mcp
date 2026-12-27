# Changelog

All notable changes to `MCP_AutoCAD` will be documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

## [0.2.0] - 2026-12-27

### Added
- **New Crate `crates/spatial-index`:** Pure-Rust R-tree spatial index (`rstar`) with STR bulk-loading, 2D window queries, K-nearest neighbor lookups, and proximity pair broad-phase (verified on 100,000 entities).
- **Expanded `crates/geometry-core`:**
  - AutoCAD Arbitrary Axis Algorithm (OCS <-> WCS transforms).
  - `ARC` and `SPLINE` length, tessellation, and bounding-box calculations.
  - Deterministic 2D CAD operations: `offset` (line & closed/open polyline), `trim`, `extend`, `split`, `join`, line-circle and circle-circle intersections.
  - R-tree spatial topology & QA engine: open endpoint gaps, partial collinear overlaps, connected components, dangling endpoints, and independent closed-loop counts.
- **7 New v0.2 MCP Tools (24 Total):** `create_arcs`, `create_splines`, `measure_geometry`, `analyze_geometry_quality`, `spatial_query`, `compute_geometry_operation`, `assign_persistent_ids`.
- **Upgraded C# AutoCAD .NET 8 Bridge (`v0.2.0`):**
  - Full read extraction for `ARC`, `SPLINE`, `TEXT`/`MTEXT`, `HATCH`, `DIMENSION`, plus transactional creation/rollback for `ARC` and `SPLINE`.
  - **Revision-coherent `ObjectId[]` indexed cursor cache** (`idx:<n>`), accelerating 100,000-entity live AutoCAD paginated reads by **18.2x** (`3,747.6 ms` -> `206.3 ms`).
  - Durable `KTS_DATA_ID` `Xrecord` storage in AutoCAD `ExtensionDictionary` via `assign_persistent_ids`.
- **Live Verification Report:** `docs/TEST_REPORT_v0.2.0.md` and `scripts/test-live-v020-full.ps1` (14/14 live AutoCAD 2026 tests + live locked-layer verification + 100k benchmark).

## [0.1.1] - 2026-12-27

### Fixed (Live AutoCAD 2026 Integration)
- **Named Pipe Startup on .NET 8:** Fixed `ArgumentException` in `PipeServer` caused by passing both `PipeOptions.CurrentUserOnly` and a non-null `PipeSecurity` object; initial OS pipe handle is now created synchronously in `Start()` and errors are surfaced directly via `MCPSTATUS` (`LastError`).
- **AutoCAD .NET Wrapper Identity:** Keyed `DocumentRouter` revision state by native `AcDbDatabase*` (`db.UnmanagedObject`) instead of managed `Database` object reference identity so `drawing_token` remains stable across calls on the same open drawing.
- **CLI `--pipe` Normalization:** Normalized short pipe names in `NamedPipeTransport::new()` to prepend `\\.\pipe\`.

### Added
- **Late-Execution Prevention:** Atomic `RequestExecutionContext` lease (`Interlocked.CompareExchange`) in `MainThreadDispatcher` plus pre-commit cancellation/deadline guards in `WriteHandlers`.
- **Live `Database` & `DocumentManager` Event Hooks:** Automatic `drawing_token` revision invalidation on manual user edits, `UNDO`, `REDO`, MDI tab switches, and close/reopen.
- **Rollback Conflict Detection (`ROLLBACK_CONFLICT`):** Post-execution entity fingerprinting in `ExecutionJournal`; aborts rollback cleanly unless `force: true` is explicitly passed.
- **High-Risk Execution Policies (`HIGH_RISK_CONFIRMATION_REQUIRED`):** Risk classification (`Low` / `Medium` / `High`) in `validation` + `planner`, requiring `confirm_high_risk: true` for high-impact batches.
- **Cursor Pagination & Soft Frame Budget:** `cursor`, `has_more`, `next_cursor`, `max_response_bytes` (default 8 MiB, safely under 32 MiB hard cap) in `query_entities`.
- **Per-Stage Timing Telemetry (`StageTimings`):** Real breakdown of `autocad_read_ms`, `autocad_execute_ms`, `bridge_serialize_ms`, `ipc_roundtrip_ms`, and `rust_processing_ms`, plus `fingerprint_guid`, `version_guid`, and `undo_recording_enabled` in `drawing_info`.
- **Live Verification Suite & Report:** `scripts/test-live-v011-full.ps1` (28/28 live AutoCAD 2026 tests passed including 1k/10k/100k DWG benchmarks) and `docs/TEST_REPORT_v0.1.1.md`.

## [0.1.0] - 2026-12-27

### Added
- **Rust Workspace (`crates/`):**
  - `project-schema`: IPC protocol envelopes, CAD entity/layer/block DTOs, structured error codes, and KTS Data cross-app `KtsCadObject` schema.
  - `geometry-core`: 2D/3D measurements (length, perimeter, area with bulge arcs, segment intersection), WCS/UCS transforms, and fast O(N) geometry audit (duplicates, non-zero Z, large coordinates).
  - `validation`: Coordinate/parameter guardrails, batch caps, `read_only` mode enforcement, locked-layer and Xref protection.
  - `planner`: 8-stage workflow engine (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`), `PlanStore`, preview builder, and post-execution verification comparator.
  - `mcp-server`: `autocad-mcp-server` binary using official `rmcp` (`stdio`), Windows Named Pipe IPC transport, in-memory `MockAutoCadBridge`, and all 17 v0.1 MCP tools.
- **C# AutoCAD .NET 8 Bridge (`bridges/autocad-dotnet/`):**
  - `AutoCadMcpBridge.csproj` targeting `net8.0-windows` (AutoCAD 2025/2026) with zero hardcoded paths (`AutoCadDir` env/registry discovery).
  - `BridgePlugin` (`IExtensionApplication`, `MCPSTART`, `MCPSTOP`, `MCPSTATUS`).
  - Current-user ACL `PipeServer`, UI-thread `MainThreadDispatcher`, `DocumentRouter`, `ReadHandlers`, and transactional `WriteHandlers` with deterministic `rollback_execution` journaling.
- **Tests, Benchmarks & Docs:**
  - Rust unit tests, end-to-end 17-tool integration tests, Named Pipe wire-protocol tests, and 1k / 10k / 100k geometry audit benchmarks.
  - Architecture docs, ADR-001, Compatibility Matrix, MCP Tool API Reference, Install/Debug Guide, and v0.1 Test Report.
