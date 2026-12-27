# Build, Install, Configure & Debug Guide (v0.1.0)

## 1. Prerequisites

- **OS:** Windows 10 / 11 (x64)
- **AutoCAD:** Autodesk AutoCAD 2025 or 2026 (`.NET 8.0` runtime host)
- **Rust:** `rustc >= 1.88` + MSVC Build Tools (`x86_64-pc-windows-msvc`)
- **.NET SDK:** `.NET 8.0 SDK` (`dotnet --list-sdks` shows `8.0.x`)

---

## 2. Build from Source

### A. Build Rust MCP Server
```powershell
cargo build --release --bin autocad-mcp-server
```
Output binary:
- `target/release/autocad-mcp-server.exe`

### B. Build C# AutoCAD .NET 8 Bridge
`AutoCadMcpBridge.csproj` auto-detects AutoCAD 2025/2026 via Windows Registry without hardcoded paths. If AutoCAD is installed in a custom location, set `AUTOCAD_DIR` or pass `-p:AutoCadDir=...`:

```powershell
dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Release
# Or with explicit AutoCAD path:
dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Release -p:AutoCadDir="C:\Path\To\AutoCAD 2026"
```
Output plugin:
- `bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`

---

## 3. Load & Run Plugin inside AutoCAD 2025/2026

1. Launch **AutoCAD 2026** and open a DWG file (or start a new drawing).
2. Run command `NETLOAD` in AutoCAD.
3. Select `bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`.
   - On first load, AutoCAD prompts to trust the unsigned development assembly — choose **Load Once** or **Always Load**.
   - By default, the bridge auto-starts on `\\.\pipe\kts-autocad-mcp-<your_username>` and prints:
     ```text
     [MCP_AutoCAD v0.1.0] Bridge listening on \\.\pipe\kts-autocad-mcp-<user> (mode=read_write).
     ```
4. Useful AutoCAD commands:
   - `MCPSTATUS` — Show bridge running state, pipe name, permission mode, and active `drawing_token`.
   - `MCPSTOP` — Stop listening on the Named Pipe.
   - `MCPSTART` — Start listening again.
   - `MCPREADONLY` / `MCPREADWRITE` — Toggle write protection directly inside AutoCAD.

> Tip: Set `AUTOCAD_MCP_AUTOSTART=0` before launching AutoCAD if you prefer starting the bridge manually via `MCPSTART`.

---

## 4. Configure MCP Clients

Replace `<PATH_TO_REPO>` with your local path (use forward slashes in JSON).

### Google Antigravity (`~/.gemini/config/mcp_config.json`) & Claude Desktop
```json
{
  "mcpServers": {
    "autocad-mcp": {
      "command": "<PATH_TO_REPO>/target/release/autocad-mcp-server.exe",
      "args": [],
      "env": {
        "RUST_LOG": "info",
        "AUTOCAD_MCP_MODE": "read_write"
      }
    }
  }
}
```

### Claude Code
```powershell
claude mcp add --transport stdio --scope user autocad-mcp -- "<PATH_TO_REPO>/target/release/autocad-mcp-server.exe"
```

### Codex CLI
```powershell
codex mcp add autocad-mcp -- "<PATH_TO_REPO>/target/release/autocad-mcp-server.exe"
```

### Read-Only Safe Mode
Add `"--read-only"` to `args` or set `"AUTOCAD_MCP_MODE": "read_only"` in `env`.

---

## 5. Debugging & Testing

### Run Full Automated Test Suite
```powershell
cargo test --workspace -- --nocapture
```

### Run 1k / 10k / 100k Geometry Benchmarks
```powershell
cargo test -p geometry-core --test benchmarks --release -- --nocapture
```

### Inspect Logs
- `autocad-mcp-server` writes all structured tracing logs strictly to **`stderr`** (`RUST_LOG=debug` for verbose IPC traces).
- `stdout` is reserved exclusively for MCP JSON-RPC frames.

### Debug C# Bridge inside AutoCAD
1. Build in Debug configuration:
   ```powershell
   dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Debug
   ```
2. Attach Visual Studio / VS Code (`coreclr` debugger) to `acad.exe`, then `NETLOAD` the Debug DLL.
3. Verify Named Pipe responsiveness without an AI client by running:
   ```powershell
   cargo test -p mcp-server --test integration_tests real_windows_named_pipe_wire_protocol_roundtrip
   ```
