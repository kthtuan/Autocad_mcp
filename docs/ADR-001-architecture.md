# ADR-001: MCP_AutoCAD v0.1 Technology & Protocol Decisions

- **Status:** Accepted
- **Date:** 2026-12-27
- **Milestone:** v0.1.0

## Context

Environment audit on the target Windows development workstation revealed:
- **OS:** Windows 11 x64 (`10.0.26300`)
- **AutoCAD:** AutoCAD 2026 (`R25.1.164.0.0`), hosting **.NET 8.0** (`acdbmgd.runtimeconfig.json` specifies `tfm: net8.0`, `Microsoft.NETCore.App 8.0.0`, `Microsoft.WindowsDesktop.App 8.0.0`).
- **Rust:** `rustc 1.100.1`, `cargo 1.100.1`, `stable-x86_64-pc-windows-msvc` with VS 2022 BuildTools.
- **Official Rust MCP SDK:** `rmcp 3.17.0` (`modelcontextprotocol/rust-sdk`, Apache-2.0, MSRV 1.88).
- **KTS Data sibling project (`MCP_Sketchup`):** Uses `mm` coordinates, explicit `model_token` stale-state protection, strict parameter bounds, and no arbitrary code execution.

## Decisions

### 1. Target `.NET 8.0` (`net8.0-windows`) for `bridges/autocad-dotnet`
- **Decision:** Build the AutoCAD Bridge as an SDK-style C# class library targeting `net8.0-windows` with `<Private>False</Private>` on `accoremgd.dll`, `acdbmgd.dll`, and `acmgd.dll`.
- **Auto-discovery without hardcoded paths:** `.csproj` resolves `AutoCadDir` from `-p:AutoCadDir=...`, `%AUTOCAD_DIR%`, or Windows Registry (`HKLM\SOFTWARE\Autodesk\AutoCAD\...\AcadLocation`).
- **Rationale:** Matches AutoCAD 2025/2026's native CLR host. Legacy AutoCAD 2021–2024 (`net48`) multi-targeting can be added cleanly later via `<TargetFrameworks>net8.0-windows;net48</TargetFrameworks>` once verified against an AutoCAD 2024 install.

### 2. Local Windows Named Pipe IPC (Length-Prefixed UTF-8 JSON)
- **Decision:** Communicate between Rust MCP Server and C# AutoCAD Bridge via a local Windows Named Pipe (`\\.\pipe\kts-autocad-mcp-<user>`), protected by `PipeOptions.CurrentUserOnly` and an explicit current-user SID DACL.
- **Rationale:**
  - Superior to file polling (no 64 KB cap, sub-millisecond latency, supports 100k-entity JSON payloads).
  - Superior to localhost TCP/WebSocket for v0.1 (no port conflicts, no firewall warnings, OS-level user isolation).
  - Abstracted behind `BridgeTransport` trait so authenticated remote transports can be added in future releases.

### 3. Official `rmcp` Crate for MCP Server
- **Decision:** Use `rmcp = "3.17.0"` with `stdio` transport for local AI clients (Claude Desktop, Claude Code, Codex, Antigravity, local LLM MCP hosts).
- **Rationale:** First-party MCP specification compliance, automatic `schemars` JSON Schema generation, and clean async `tokio` integration.

### 4. Strict Guardrails & 8-Stage Pipeline
- **Decision:**
  - Mutating operations require a live `drawing_token` (or explicit plan created against one) to prevent edits hitting the wrong MDI tab.
  - Direct convenience tools (`create_lines`, `create_polylines`, `create_circles`, `modify_entities`, `delete_entities`) internally run the exact same `Validate -> Plan -> Execute -> Verify -> Report` pipeline and support `dry_run: true`.
  - Locked layers (`LayerTableRecord.IsLocked`) and Xref entities are strictly read-only.
  - Zero arbitrary command/LISP/code evaluation endpoints.
  - All logs go to `stderr` so MCP `stdout` JSON-RPC framing is never corrupted.

### 5. No Empty Crates in v0.1
- **Decision:** Implement only the 5 active Rust crates (`project-schema`, `geometry-core`, `validation`, `planner`, `mcp-server`) and 1 C# bridge (`bridges/autocad-dotnet`) for v0.1.0. Defer v0.2–v0.7 crates until their milestones begin.
