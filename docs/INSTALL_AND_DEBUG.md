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

## 3. Recommended 1-Click Auto-Load Installation (No Manual `NETLOAD`)

Run the bundled PowerShell installer after building (or pass `-BuildIfMissing` to build automatically):

```powershell
.\scripts\install-autocad-mcp.ps1
# Or read-only safe mode:
.\scripts\install-autocad-mcp.ps1 -ReadOnly
```

What this script installs:
1. **Autodesk Autoloader Bundle** at `%APPDATA%\Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\` (`PackageContents.xml` + `Contents\AutoCadMcpBridge.dll`) — AutoCAD 2025/2026 **automatically loads the bridge on every startup** (verified live on AutoCAD 2026 without manual `NETLOAD`).
2. **Rust MCP Server binary** at `%LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\autocad-mcp-server.exe`.
3. **Automatic MCP Client Registration** (with `.bak` backups) for detected local clients:
   - **Google Antigravity** (`~/.gemini/config/mcp_config.json`)
   - **Claude Desktop** (`%APPDATA%\Claude\claude_desktop_config.json`)
   - **Codex CLI** (`~/.codex/config.toml`)

To uninstall cleanly:
```powershell
.\scripts\uninstall-autocad-mcp.ps1
```

### Manual `NETLOAD` (Development Only)

1. Launch **AutoCAD 2026** and open a DWG file (or start a new drawing).
2. Run command `NETLOAD` in AutoCAD.
3. Select `bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`.
   - On first load, AutoCAD prompts to trust the unsigned development assembly — choose **Load Once** or **Always Load**.
   - By default, the bridge auto-starts on `\\.\pipe\kts-autocad-mcp-<your_username>` and prints:
     ```text
     [MCP_AutoCAD v0.1.1] Bridge listening on \\.\pipe\kts-autocad-mcp-<user> (mode=read_write).
     ```
4. Useful AutoCAD commands:
   - `MCPSTATUS` — Show bridge running state, pipe name, permission mode, active `drawing_token`, and any `LastError`.
   - `MCPSTOP` — Stop listening on the Named Pipe.
   - `MCPSTART` — Start listening again.
   - `MCPREADONLY` / `MCPREADWRITE` — Toggle write protection directly inside AutoCAD.

> Tip: Set `AUTOCAD_MCP_AUTOSTART=0` before launching AutoCAD if you prefer starting the bridge manually via `MCPSTART`.

---

## 4. Supported AI Clients & MCP Configuration

`MCP_AutoCAD` is **LLM-provider agnostic** and exposes a standard local MCP `stdio` server:

| AI Client | Support in v0.1.1 | Connection Method |
|---|---|---|
| **Google Antigravity** | **Supported (Auto-registered)** | `~/.gemini/config/mcp_config.json` (`stdio`) |
| **Claude Desktop** | **Supported (Auto-registered)** | `%APPDATA%\Claude\claude_desktop_config.json` (`stdio`) |
| **Claude Code CLI** | **Supported** | `claude mcp add --transport stdio --scope user autocad-mcp -- "<exe>"` |
| **OpenAI Codex CLI (ChatGPT account)** | **Supported (Auto-registered)** | `~/.codex/config.toml` (`stdio`) |
| **Cursor / VS Code Copilot / Windsurf / Cline** | **Supported** | Standard MCP `stdio` JSON config |
| **Local LLMs (LM Studio / Ollama + MCP client)** | **Supported** | Any local MCP `stdio` host |
| **ChatGPT Web / ChatGPT Desktop (chat UI)** | **Not native local stdio** | ChatGPT Web/App requires an authenticated remote HTTPS MCP server (planned for future milestone); use **Codex CLI** with your ChatGPT account for local `stdio` today. |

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
3. Verify live end-to-end connection against AutoCAD 2025/2026:
   ```powershell
   .\scripts\test-live-autocad.ps1
   .\scripts\test-live-v011-full.ps1
   ```

---

## 6. Troubleshooting Connection & Build Errors

| Symptom / Error | Cause | Resolution |
|---|---|---|
| `BRIDGE_OFFLINE` even after `NETLOAD` | Either AutoCAD Bridge is v0.1.0 (which had a `.NET 8` `CurrentUserOnly`+`PipeSecurity` bug), `MCPSTOP` was run, or AutoCAD and MCP client run under different Windows user/elevation contexts. | Run `MCPSTATUS` in AutoCAD: confirm `v0.1.1`, `Running=True`, and no `LastError`. Verify the pipe exists in PowerShell: `[System.IO.Directory]::GetFiles("\\.\pipe\") \| Where-Object { $_ -match "kts" }`. Ensure AutoCAD and the MCP client run under the **same Windows user account** (avoid running one as Administrator and the other as standard user). |
| `dotnet build` fails with `MSB3021` / locked `AutoCadMcpBridge.dll` | AutoCAD currently has `AutoCadMcpBridge.dll` loaded in memory (`.NET` locks loaded DLLs until `acad.exe` closes). | Close AutoCAD before rebuilding into `bin/Release`, or build to a separate folder (`-o bridges/autocad-dotnet/bin/v0.1.1`). |
| `DRAWING_TOKEN_MISMATCH` | You edited the drawing manually, ran `UNDO`/`REDO`, switched MDI tabs, or closed & reopened the DWG after planning. | Call `drawing_info` again and re-plan with the new `drawing_token`. |
| `HIGH_RISK_CONFIRMATION_REQUIRED` | Batch deletes > 5 entities, affects > 50 entities, or modifies/deletes across >= 3 layers. | Review `plan.preview` and `plan.risk`, then call `execute_operations` with `confirm_high_risk: true`. |
| `ROLLBACK_CONFLICT` | Entities created/modified/deleted by an earlier execution were subsequently changed by another command or user edit. | Inspect the conflicting handles reported in `error.message`; undo later edits first, or call `rollback_operations` with `force: true` only if you intentionally want to overwrite newer changes. |
| `TIMEOUT` / `CANCELLED` | AutoCAD was blocked in a modal dialog (e.g., Layer/Plot/Save dialog) or active interactive command. | Close the modal dialog or press `Esc` in AutoCAD and retry. The v0.1.1 atomic lease guarantees timed-out edits never commit late. |
| Enable verbose MCP server logs | Diagnosing JSON-RPC or IPC framing issues. | Set `"RUST_LOG": "debug"` in the MCP client `env` block; inspect `stderr` logs. |
