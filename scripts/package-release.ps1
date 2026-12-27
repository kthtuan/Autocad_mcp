<#
.SYNOPSIS
  Packages a standalone, zero-SDK end-user Windows x64 release ZIP for MCP_AutoCAD
  along with SHA256SUMS.txt ready for GitHub Releases.
#>
[CmdletBinding()]
param(
    [string]$Version = "0.1.1",
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")

if ($Rebuild) {
    & (Join-Path $PSScriptRoot "build-all.ps1")
}

$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
$BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll"
$PkgXml = Join-Path $RepoRoot "packaging\KtsAutoCadMcp.bundle\PackageContents.xml"
$LicenseFile = Join-Path $RepoRoot "LICENSE"

foreach ($req in @($ServerExe, $BridgeDll, $PkgXml, $LicenseFile)) {
    if (-not (Test-Path $req)) {
        throw "Required release artifact missing: $req. Run scripts\build-all.ps1 first."
    }
}

$DistDir = Join-Path $RepoRoot "dist"
$PkgName = "MCP_AutoCAD-v$Version-win-x64"
$StageDir = Join-Path $DistDir $PkgName
$ZipPath = Join-Path $DistDir "$PkgName.zip"
$SumPath = Join-Path $DistDir "SHA256SUMS.txt"

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
New-Item -ItemType Directory -Force (Join-Path $StageDir "bin") | Out-Null
New-Item -ItemType Directory -Force (Join-Path $StageDir "KtsAutoCadMcp.bundle\Contents") | Out-Null
New-Item -ItemType Directory -Force (Join-Path $StageDir "examples") | Out-Null

# Copy compiled binaries & bundle manifest
Copy-Item -Path $ServerExe -Destination (Join-Path $StageDir "bin\autocad-mcp-server.exe") -Force
Copy-Item -Path $BridgeDll -Destination (Join-Path $StageDir "KtsAutoCadMcp.bundle\Contents\AutoCadMcpBridge.dll") -Force
Copy-Item -Path $PkgXml -Destination (Join-Path $StageDir "KtsAutoCadMcp.bundle\PackageContents.xml") -Force
Copy-Item -Path $LicenseFile -Destination (Join-Path $StageDir "LICENSE") -Force
Copy-Item -Path (Join-Path $RepoRoot "examples\*") -Destination (Join-Path $StageDir "examples\") -Force

# Write standalone installer script (works directly from unzipped ZIP without Rust/.NET SDK!)
$StandaloneInstallPs1 = @'
[CmdletBinding()]
param(
    [switch]$ReadOnly,
    [switch]$SkipClientConfig
)

$ErrorActionPreference = "Stop"
$PkgRoot = $PSScriptRoot
$ServerSrc = Join-Path $PkgRoot "bin\autocad-mcp-server.exe"
$BundleSrc = Join-Path $PkgRoot "KtsAutoCadMcp.bundle"
$ModeStr = if ($ReadOnly) { "read_only" } else { "read_write" }

Write-Host "==============================================" -ForegroundColor Cyan
Write-Host "  MCP_AutoCAD (KTS Data) - Installer" -ForegroundColor Cyan
Write-Host "==============================================" -ForegroundColor Cyan

# 1. Install Autodesk Autoloader .bundle
$BundleDest = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle"
$BundleContentsDest = Join-Path $BundleDest "Contents"
New-Item -ItemType Directory -Force $BundleContentsDest | Out-Null

Copy-Item -Path (Join-Path $BundleSrc "PackageContents.xml") -Destination (Join-Path $BundleDest "PackageContents.xml") -Force
try {
    Copy-Item -Path (Join-Path $BundleSrc "Contents\AutoCadMcpBridge.dll") -Destination (Join-Path $BundleContentsDest "AutoCadMcpBridge.dll") -Force
} catch {
    throw "AutoCadMcpBridge.dll is currently locked by AutoCAD. Close AutoCAD 2025/2026 and run Install-MCP-AutoCAD.cmd again."
}
Write-Host "[OK] AutoCAD 2025/2026 Autoloader bundle installed:" -ForegroundColor Green
Write-Host "     $BundleDest"

# 2. Install Rust MCP Server binary
$InstallBinDir = Join-Path $env:LOCALAPPDATA "KTS-Data\AutoCAD-MCP"
New-Item -ItemType Directory -Force $InstallBinDir | Out-Null
$ServerDest = Join-Path $InstallBinDir "autocad-mcp-server.exe"
try {
    Copy-Item -Path $ServerSrc -Destination $ServerDest -Force
} catch {
    throw "autocad-mcp-server.exe is currently in use. Close your AI MCP client and run Install-MCP-AutoCAD.cmd again."
}
Write-Host "[OK] MCP Server installed:" -ForegroundColor Green
Write-Host "     $ServerDest"

$ServerJsonPath = $ServerDest -replace '\\', '/'
$ServerArgs = if ($ReadOnly) { @("--read-only") } else { @() }

function Register-JsonClient([string]$Label, [string]$ConfigPath) {
    if (-not (Test-Path $ConfigPath)) {
        Write-Host "[SKIP] $Label not detected ($ConfigPath)" -ForegroundColor DarkGray
        return
    }
    Copy-Item -Path $ConfigPath -Destination "$ConfigPath.bak" -Force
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
        args    = $ServerArgs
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
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ConfigPath, ($doc | ConvertTo-Json -Depth 12), $utf8NoBom)
    Write-Host "[OK] Registered 'autocad-mcp' in $Label [mode=$ModeStr]" -ForegroundColor Green
}

function Register-Codex([string]$ConfigPath) {
    if (-not (Test-Path $ConfigPath)) {
        Write-Host "[SKIP] Codex CLI not detected ($ConfigPath)" -ForegroundColor DarkGray
        return
    }
    Copy-Item -Path $ConfigPath -Destination "$ConfigPath.bak" -Force
    $content = Get-Content -Path $ConfigPath -Raw -Encoding UTF8
    $argsToml = if ($ReadOnly) { '["--read-only"]' } else { '[]' }
    $block = @"

[mcp_servers.autocad-mcp]
command = "$ServerJsonPath"
args = $argsToml
env = { RUST_LOG = "info", AUTOCAD_MCP_MODE = "$ModeStr" }
"@
    if ($content -match '\[mcp_servers\.autocad-mcp\]') {
        $content = [regex]::Replace($content, '(?ms)\r?\n?\[mcp_servers\.autocad-mcp\].*?(?=(\r?\n\[|\z))', $block.TrimStart())
    } else {
        $content = $content.TrimEnd() + "`r`n" + $block + "`r`n"
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ConfigPath, $content, $utf8NoBom)
    Write-Host "[OK] Registered 'autocad-mcp' in Codex CLI [mode=$ModeStr]" -ForegroundColor Green
}

if (-not $SkipClientConfig) {
    Write-Host ""
    Write-Host "Registering local AI MCP clients..." -ForegroundColor Cyan
    Register-JsonClient "Google Antigravity" (Join-Path $env:USERPROFILE ".gemini\config\mcp_config.json")
    Register-JsonClient "Claude Desktop" (Join-Path $env:APPDATA "Claude\claude_desktop_config.json")
    Register-Codex (Join-Path $env:USERPROFILE ".codex\config.toml")
}

Write-Host ""
Write-Host "DONE! Next steps:" -ForegroundColor Green
Write-Host "  1. Restart AutoCAD 2025/2026 (plugin auto-loads, no NETLOAD needed). Verify with MCPSTATUS."
Write-Host "  2. Reload MCP servers / restart Antigravity, Claude Desktop, or Codex CLI."
Write-Host "  3. For Claude Code CLI:"
Write-Host "     claude mcp add --transport stdio --scope user autocad-mcp -- `"$ServerDest`""
'@

$StandaloneUninstallPs1 = Get-Content -Path (Join-Path $PSScriptRoot "uninstall-autocad-mcp.ps1") -Raw -Encoding UTF8

$InstallCmd = @"
@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
echo.
pause
"@

$UninstallCmd = @"
@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0uninstall.ps1" %*
echo.
pause
"@

$ReadmeTxt = @"
MCP_AutoCAD v$Version (KTS Data) - Windows x64 Release
Repository: https://github.com/kthtuan/Autocad_mcp
License: GPL-3.0

YEU CAU / REQUIREMENTS
- Windows 10 / 11 (x64)
- Autodesk AutoCAD 2025 or AutoCAD 2026 (.NET 8.0)
- Khong can cai Rust hay .NET SDK (No Rust or .NET SDK required)

CAI DAT NHANH / QUICK INSTALL
1. Dong AutoCAD neu dang mo (Close AutoCAD if currently running).
2. Giai nen file ZIP va nhan dup vao: Install-MCP-AutoCAD.cmd
   - Tu dong cai goi Autodesk Autoloader (.bundle) -> mo AutoCAD la tu nap, khong can NETLOAD.
   - Tu dong cai autocad-mcp-server.exe vao %LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\.
   - Tu dong dang ky cho Google Antigravity, Claude Desktop va Codex CLI (neu da cai).
3. Mo lai AutoCAD 2025/2026 va go lenh MCPSTATUS de kiem tra.
4. Mo lai (hoac Reload MCP) trong Antigravity / Claude Desktop / Codex CLI.

GO CAI DAT / UNINSTALL
- Dong AutoCAD va nhan dup vao: Uninstall-MCP-AutoCAD.cmd
"@

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $StageDir "install.ps1"), $StandaloneInstallPs1, $utf8NoBom)
[System.IO.File]::WriteAllText((Join-Path $StageDir "uninstall.ps1"), $StandaloneUninstallPs1, $utf8NoBom)
[System.IO.File]::WriteAllText((Join-Path $StageDir "Install-MCP-AutoCAD.cmd"), $InstallCmd, [System.Text.Encoding]::ASCII)
[System.IO.File]::WriteAllText((Join-Path $StageDir "Uninstall-MCP-AutoCAD.cmd"), $UninstallCmd, [System.Text.Encoding]::ASCII)
[System.IO.File]::WriteAllText((Join-Path $StageDir "README_INSTALL.txt"), $ReadmeTxt, $utf8NoBom)

Compress-Archive -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal
$hash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
[System.IO.File]::WriteAllText($SumPath, "$hash  $PkgName.zip`n", [System.Text.Encoding]::ASCII)

Write-Host "[OK] Created release package: $ZipPath ($((Get-Item $ZipPath).Length) bytes)" -ForegroundColor Green
Write-Host "[OK] SHA256: $hash" -ForegroundColor Green
