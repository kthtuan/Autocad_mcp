<#
.SYNOPSIS
  Build both the Rust MCP Server (Release) and C# AutoCAD .NET 8 Bridge (Release).
#>
[CmdletBinding()]
param(
    [string]$AutoCadDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")

Push-Location $RepoRoot
try {
    Write-Host "=== 1. Building Rust MCP Server (Release) ===" -ForegroundColor Cyan
    cargo build --release --bin autocad-mcp-server
    if ($LASTEXITCODE -ne 0) { throw "Rust build failed." }

    Write-Host "=== 2. Building C# AutoCAD .NET 8 Bridge (Release) ===" -ForegroundColor Cyan
    $dotnetCmd = Get-Command dotnet -ErrorAction SilentlyContinue
    $dotnetExe = if ($dotnetCmd -and ((& $dotnetCmd.Source --list-sdks 2>$null) -match "^8\.")) {
        $dotnetCmd.Source
    } elseif (Test-Path (Join-Path $env:USERPROFILE ".dotnet\dotnet.exe")) {
        Join-Path $env:USERPROFILE ".dotnet\dotnet.exe"
    } else {
        throw ".NET 8 SDK not found. Install .NET 8 SDK first."
    }

    $msbuildArgs = @("build", "bridges\autocad-dotnet\AutoCadMcpBridge.csproj", "-c", "Release")
    if (-not [string]::IsNullOrWhiteSpace($AutoCadDir)) {
        $msbuildArgs += "-p:AutoCadDir=$AutoCadDir"
    }
    & $dotnetExe @msbuildArgs
    if ($LASTEXITCODE -ne 0) { throw "C# AutoCAD Bridge build failed." }

    Write-Host ""
    Write-Host "Build completed successfully:" -ForegroundColor Green
    Write-Host "  Rust MCP Server : $(Join-Path $RepoRoot 'target\release\autocad-mcp-server.exe')"
    Write-Host "  AutoCAD Plugin  : $(Join-Path $RepoRoot 'bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll')"
} finally {
    Pop-Location
}
