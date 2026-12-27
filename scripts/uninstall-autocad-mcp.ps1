<#
.SYNOPSIS
  Uninstalls the MCP_AutoCAD Autodesk Autoloader bundle and per-user MCP server binary.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$BundleRoot = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle"
$InstallBinDir = Join-Path $env:LOCALAPPDATA "KTS-Data\AutoCAD-MCP"

if (Test-Path $BundleRoot) {
    Remove-Item -Recurse -Force $BundleRoot
    Write-Host "[OK] Removed Autodesk bundle: $BundleRoot" -ForegroundColor Green
} else {
    Write-Host "[INFO] Autodesk bundle not found: $BundleRoot"
}

if (Test-Path $InstallBinDir) {
    Remove-Item -Recurse -Force $InstallBinDir
    Write-Host "[OK] Removed MCP server install folder: $InstallBinDir" -ForegroundColor Green
} else {
    Write-Host "[INFO] Install folder not found: $InstallBinDir"
}

# Remove cached AutoCAD DemandLoad application entries if present
Get-ChildItem "HKCU:\Software\Autodesk\AutoCAD" -Recurse -Depth 3 -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -eq "AutoCadMcpBridge" } |
    ForEach-Object {
        Remove-Item -Path $_.PSPath -Recurse -Force -ErrorAction SilentlyContinue
        Write-Host "[OK] Removed AutoCAD registry cache: $($_.Name)" -ForegroundColor Green
    }

Write-Host "Note: Remove 'autocad-mcp' from your MCP client configs if you no longer use it."
