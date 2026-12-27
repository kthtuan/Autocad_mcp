# Changelog

All notable changes to `MCP_AutoCAD` will be documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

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
