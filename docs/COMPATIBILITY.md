# Compatibility Matrix (v0.2.2)

## Host CAD & Runtime Compatibility

| Component | Version / Target | Status | Notes |
|---|---|---|---|
| **Autodesk AutoCAD 2026** | `R25.1` (`.NET 8.0` / `net8.0-windows`) | **Live-verified** (Sandboxed & real architectural DWG suites, `NO --mock`) | Verified against `accoremgd.dll`, `acdbmgd.dll`, `acmgd.dll` `25.1.164.0.0` (`acdbmgd.runtimeconfig.json` -> `tfm: net8.0`). |
| **Autodesk AutoCAD 2025** | `R25.0` (`.NET 8.0` / `net8.0-windows`) | **Expected compatible** (not yet tested on hardware) | Same `.NET 8.0` runtime ABI and registry auto-discovery entry (`R25.0\ACAD-8101:409`). |
| **Autodesk AutoCAD 2021–2024** | `.NET Framework 4.8` (`net48`) | **Not supported in v0.2.2** | Planned as optional multi-target (`net48`) once validated on AutoCAD 2024. |
| **Windows OS** | Windows 10/11 x64 | **Supported** | Required for Autodesk AutoCAD Desktop and Windows Named Pipe ACL transport. |
| **Rust Toolchain** | `rustc >= 1.88` (`1.100.1` verified) | **Verified** | Requires MSVC build tools (`x86_64-pc-windows-msvc`). |
| **.NET SDK (Build-time)** | `.NET 8.0 SDK` (`8.0.428` verified) | **Verified** | Required only to compile `AutoCadMcpBridge.dll`; runtime is hosted by AutoCAD 2025/2026. |
| **MCP SDK (Rust)** | `rmcp 3.17.0` (`stdio` transport) | **Verified** | Compatible with MCP clients supporting stdio JSON-RPC (Claude Desktop, Claude Code, Codex, Google Antigravity, local LLM MCP hosts). |
| **IPC Bridge Protocol** | `v1` (4-byte LE length-prefixed UTF-8 JSON over Named Pipe) | **Verified** | Enforces strict `protocol_version` handshake, `request_id` correlation, and strictly disjoint `StageTimings`. |
| **MCP_Sketchup Interop** | `KtsCadObject` (`project-schema v0.2.2`) | **Schema-ready** | Data contract prepared for v0.7 2D-to-3D sync; `MCP_Sketchup` source untouched. |
