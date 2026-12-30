<#
.SYNOPSIS
  1-click installer for MCP_AutoCAD (KTS Data):
    1. Installs Autodesk Autoloader bundle into %APPDATA%\Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\
       so AutoCAD 2025/2026 automatically loads AutoCadMcpBridge.dll on every startup (no manual NETLOAD).
    2. Copies autocad-mcp-server.exe into %LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\.
    3. Optionally registers the 'autocad-mcp' stdio server in detected local MCP clients:
       - Google Antigravity (~/.gemini/config/mcp_config.json)
       - Claude Desktop (%APPDATA%\Claude\claude_desktop_config.json)
       - Codex CLI (~/.codex/config.toml)
#>
[CmdletBinding()]
param(
    [switch]$ReadOnly,
    [switch]$SkipClientConfig,
    [switch]$BuildIfMissing
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$ServerSrc = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
$DllSrc = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll"
$PkgXmlSrc = Join-Path $RepoRoot "packaging\KtsAutoCadMcp.bundle\PackageContents.xml"

if ((-not (Test-Path $ServerSrc) -or -not (Test-Path $DllSrc)) -and $BuildIfMissing) {
    & (Join-Path $PSScriptRoot "build-all.ps1")
}

if (-not (Test-Path $ServerSrc)) {
    throw "Missing $ServerSrc. Run scripts\build-all.ps1 first (or pass -BuildIfMissing)."
}
if (-not (Test-Path $DllSrc)) {
    throw "Missing $DllSrc. Run scripts\build-all.ps1 first (or pass -BuildIfMissing)."
}
if (-not (Test-Path $PkgXmlSrc)) {
    throw "Missing $PkgXmlSrc."
}

$ModeStr = if ($ReadOnly) { "read_only" } else { "read_write" }

$BundleRoot = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle"
$BundleContents = Join-Path $BundleRoot "Contents"
$DllDest = Join-Path $BundleContents "AutoCadMcpBridge.dll"
$InstallBinDir = Join-Path $env:LOCALAPPDATA "KTS-Data\AutoCAD-MCP"
$ServerDest = Join-Path $InstallBinDir "autocad-mcp-server.exe"

# 0. Atomic Preflight Lock Check: verify BOTH binaries are unlocked BEFORE overwriting either
#    (prevents partial "new Bridge + old Server" version skew!).
function Test-FileWritable([string]$TargetPath) {
    if (-not (Test-Path $TargetPath)) { return $true }
    try {
        $fs = [System.IO.File]::Open($TargetPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $fs.Close()
        return $true
    } catch {
        return $false
    }
}

$lockBlockers = @()
if (-not (Test-FileWritable $DllDest)) {
    $lockBlockers += "AutoCadMcpBridge.dll is locked by AutoCAD ($DllDest). Save any open work and close AutoCAD first."
}
if (-not (Test-FileWritable $ServerDest)) {
    $lockBlockers += "autocad-mcp-server.exe is locked by an active AI MCP client ($ServerDest). Reload/close your MCP client (Antigravity/Claude/ChatGPT) first."
}
if ($lockBlockers.Count -gt 0) {
    Write-Host "[ABORTED] Preflight lock check prevented a partial (version-skewed) install:" -ForegroundColor Red
    foreach ($b in $lockBlockers) { Write-Host "  - $b" -ForegroundColor Yellow }
    throw "Close the locking application(s) above and re-run scripts\install-autocad-mcp.ps1 so Server and Bridge install atomically together."
}

# 1. Install Autodesk Autoloader .bundle
New-Item -ItemType Directory -Force $BundleContents | Out-Null
Copy-Item -Path $PkgXmlSrc -Destination (Join-Path $BundleRoot "PackageContents.xml") -Force
Copy-Item -Path $DllSrc -Destination $DllDest -Force
$PdbSrc = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.pdb"
if (Test-Path $PdbSrc) {
    Copy-Item -Path $PdbSrc -Destination (Join-Path $BundleContents "AutoCadMcpBridge.pdb") -Force
}
Write-Host "[OK] Installed Autodesk Autoloader bundle:" -ForegroundColor Green
Write-Host "     $BundleRoot"

# 2. Install Rust MCP Server binary to stable per-user LocalAppData path
New-Item -ItemType Directory -Force $InstallBinDir | Out-Null
Copy-Item -Path $ServerSrc -Destination $ServerDest -Force
Write-Host "[OK] Installed Rust MCP Server binary:" -ForegroundColor Green
Write-Host "     $ServerDest"

# 3. Verify bit-identical SHA-256 parity and write INSTALL_MANIFEST.json
$ServerSrcHash = (Get-FileHash -Path $ServerSrc -Algorithm SHA256).Hash
$ServerDstHash = (Get-FileHash -Path $ServerDest -Algorithm SHA256).Hash
$DllSrcHash = (Get-FileHash -Path $DllSrc -Algorithm SHA256).Hash
$DllDstHash = (Get-FileHash -Path $DllDest -Algorithm SHA256).Hash
if ($ServerSrcHash -ne $ServerDstHash -or $DllSrcHash -ne $DllDstHash) {
    throw "SHA-256 parity verification failed after copy!"
}
$GitCommit = try { (git -C $RepoRoot rev-parse HEAD 2>$null).Trim() } catch { "unknown" }
$GitDirty = try { [bool](git -C $RepoRoot status --porcelain 2>$null) } catch { $false }
$Manifest = [ordered]@{
    installed_at_utc     = (Get-Date).ToUniversalTime().ToString("o")
    git_commit           = $GitCommit
    git_tree_state       = if ($GitDirty) { "dirty" } else { "clean" }
    mode                 = $ModeStr
    server_exe_path      = $ServerDest
    server_exe_sha256    = $ServerDstHash
    bridge_dll_path      = $DllDest
    bridge_dll_sha256    = $DllDstHash
    parity_verified      = $true
}
$ManifestPath = Join-Path $InstallBinDir "INSTALL_MANIFEST.json"
$utf8NoBomInit = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($ManifestPath, ($Manifest | ConvertTo-Json -Depth 6), $utf8NoBomInit)
Write-Host "[OK] Verified SHA-256 parity & wrote $ManifestPath" -ForegroundColor Green
Write-Host "     Server SHA-256: $($ServerDstHash.Substring(0,16))... | Bridge SHA-256: $($DllDstHash.Substring(0,16))..."

$ServerJsonPath = $ServerDest -replace '\\', '/'
$ServerArgs = if ($ReadOnly) { ,@("--read-only") } else { ,@() }

function Register-JsonMcpClient([string]$Label, [string]$ConfigPath) {
    if (-not (Test-Path $ConfigPath)) {
        Write-Host "[SKIP] $Label config not found ($ConfigPath)" -ForegroundColor DarkGray
        return
    }
    $backupPath = "$ConfigPath.bak"
    Copy-Item -Path $ConfigPath -Destination $backupPath -Force

    $raw = Get-Content -Path $ConfigPath -Raw -Encoding UTF8
    $doc = if ([string]::IsNullOrWhiteSpace($raw)) {
        [pscustomobject]@{ mcpServers = [pscustomobject]@{} }
    } else {
        $raw | ConvertFrom-Json
    }
    if ($null -eq $doc.mcpServers) {
        $doc | Add-Member -MemberType NoteProperty -Name "mcpServers" -Value ([pscustomobject]@{})
    }

    $entry = [ordered]@{
        command = $ServerJsonPath
        args    = [string[]]@($ServerArgs)
        env     = [ordered]@{
            RUST_LOG         = "info"
            AUTOCAD_MCP_MODE = $ModeStr
        }
    }

    if ($doc.mcpServers.PSObject.Properties.Name -contains "autocad-mcp") {
        $doc.mcpServers."autocad-mcp" = $entry
    } else {
        $doc.mcpServers | Add-Member -MemberType NoteProperty -Name "autocad-mcp" -Value $entry
    }

    $jsonText = ($doc | ConvertTo-Json -Depth 12)
    # PowerShell 5.1 can serialize an empty array inside an OrderedDictionary as {}; normalize `"args": {}` -> `"args": []`.
    $jsonText = [regex]::Replace($jsonText, '"args"\s*:\s*\{\s*\}', '"args": []')
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ConfigPath, $jsonText, $utf8NoBom)
    Write-Host "[OK] Registered 'autocad-mcp' in $Label ($ConfigPath) [mode=$ModeStr]" -ForegroundColor Green
}

function Register-CodexToml([string]$ConfigPath) {
    if (-not (Test-Path $ConfigPath)) {
        Write-Host "[SKIP] Codex CLI config not found ($ConfigPath)" -ForegroundColor DarkGray
        return
    }
    Copy-Item -Path $ConfigPath -Destination "$ConfigPath.bak" -Force
    $content = Get-Content -Path $ConfigPath -Raw -Encoding UTF8
    $argsToml = if ($ReadOnly) { '["--read-only"]' } else { '[]' }
    $block = @"

[mcp_servers.autocad-mcp]
command = "$ServerJsonPath"
args = $argsToml
env_vars = ["USERNAME", "USER", "AUTOCAD_MCP_PIPE"]
env = { RUST_LOG = "info", AUTOCAD_MCP_MODE = "$ModeStr" }
"@
    if ($content -match '\[mcp_servers\.autocad-mcp\]') {
        $content = [regex]::Replace(
            $content,
            '(?ms)\r?\n?\[mcp_servers\.autocad-mcp\].*?(?=(\r?\n#|\r?\n\[|\z))',
            "`r`n" + $block.TrimStart()
        )
    } else {
        $content = $content.TrimEnd() + "`r`n" + $block + "`r`n"
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ConfigPath, $content, $utf8NoBom)
    Write-Host "[OK] Registered 'autocad-mcp' in Codex CLI ($ConfigPath) [mode=$ModeStr]" -ForegroundColor Green
}

if (-not $SkipClientConfig) {
    Write-Host ""
    Write-Host "=== Registering MCP Clients ===" -ForegroundColor Cyan
    Register-JsonMcpClient "Google Antigravity (antigravity)" (Join-Path $env:USERPROFILE ".gemini\antigravity\mcp_config.json")
    Register-JsonMcpClient "Google Antigravity (config)" (Join-Path $env:USERPROFILE ".gemini\config\mcp_config.json")
    Register-JsonMcpClient "Claude Desktop" (Join-Path $env:APPDATA "Claude\claude_desktop_config.json")
    Register-CodexToml (Join-Path $env:USERPROFILE ".codex\config.toml")
}

Write-Host ""
Write-Host "Installation complete!" -ForegroundColor Green
Write-Host "Next steps:"
Write-Host "  1. Restart AutoCAD 2025/2026 -> plugin loads automatically (no NETLOAD needed)."
Write-Host "  2. Reload MCP servers (or restart) in Antigravity / Claude Desktop / Codex CLI."
Write-Host "  3. For Claude Code CLI, run:"
Write-Host "     claude mcp add --transport stdio --scope user autocad-mcp -- `"$ServerDest`""
