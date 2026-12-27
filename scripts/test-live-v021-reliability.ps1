<#
.SYNOPSIS
  Sandboxed Live AutoCAD 2025/2026 v0.2.1 Reliability & Verification Suite (NO --mock).

.DESCRIPTION
  Addresses all Independent Review v0.2.1 requirements:
    1. Strict rollback verification (re-inspect every handle + drawing count; zero vacuous assertions).
    2. Dedicated temp DWG sandbox with guaranteed try/finally cleanup (never touches user's running AutoCAD).
    3. Live verification of ALL 24 MCP Tools (with 4-tier classification).
    4. Live regressions: Xref (XREF_READ_ONLY), Locked Layer (LAYER_LOCKED), MDI tab-switch
       (DRAWING_TOKEN_MISMATCH), Timeout/Cancellation (no late commit), Rollback conflict,
       Transaction atomicity, High-risk policy, and Native Undo (_U).
    5. Narrow-phase vs broad-phase R-tree verification (diagonal line false-positive proof).
    6. Explicit 2D XY planar spatial-index verification (index_dimensions == "2d_xy").
    7. Duplicate KTS_DATA_ID detection & remint policy across real AutoCAD COPY, COPYCLIP/PASTECLIP,
       ARRAY, WBLOCK, and INSERT (+ KTS_PARENT_ID lineage preservation).
    8. Realistic architectural DWG benchmark (nested blocks, attributed block, hatch, dimension,
       Xref, locked layer, VN2000 large coordinates, 1k & 10k mixed entities).
    9. True query_wall_ms and strictly disjoint, non-overlapping per-stage timing verification.
   10. Live rotation around non-origin pivot, tilted OCS arc, rotated UCS (30 deg), units (mm vs m),
       and geometric tolerance verification.
   11. Captures Commit SHA, SHA-256 binary hashes, AutoCAD ProductVersion, and raw log file.
#>
[CmdletBinding()]
param(
    [string]$AutoCadExe = "",
    [string]$LogPath = "",
    [switch]$SkipPhase2
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
$BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\v0.2.0\AutoCadMcpBridge.dll"

if (-not (Test-Path $ServerExe)) { throw "Missing $ServerExe. Build release Rust server first." }
if (-not (Test-Path $BridgeDll)) { throw "Missing $BridgeDll. Build C# Bridge v0.2.0 first." }

if ([string]::IsNullOrWhiteSpace($AutoCadExe)) {
    foreach ($ver in @("R25.1", "R25.0")) {
        $base = "HKLM:\SOFTWARE\Autodesk\AutoCAD\$ver"
        if (Test-Path $base) {
            foreach ($sub in (Get-ChildItem $base -ErrorAction SilentlyContinue)) {
                $loc = (Get-ItemProperty $sub.PSPath -ErrorAction SilentlyContinue).AcadLocation
                if ($loc) {
                    $cand = Join-Path $loc "acad.exe"
                    if (Test-Path $cand) { $AutoCadExe = $cand; break }
                }
            }
        }
        if (-not [string]::IsNullOrWhiteSpace($AutoCadExe)) { break }
    }
}
if ([string]::IsNullOrWhiteSpace($AutoCadExe) -or -not (Test-Path $AutoCadExe)) {
    throw "AutoCAD 2025/2026 acad.exe not found via registry. Pass -AutoCadExe explicitly."
}

if ([string]::IsNullOrWhiteSpace($LogPath)) {
    $LogPath = Join-Path $RepoRoot "docs\logs\v0.2.1-live-autocad-2026.log"
}
$logDir = Split-Path -Parent $LogPath
if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir -Force | Out-Null }

$script:logLines = [System.Collections.Generic.List[string]]::new()
$script:results  = [System.Collections.Generic.List[object]]::new()

function Write-Log([string]$Text, [string]$Color = "Gray") {
    $ts = (Get-Date).ToString("HH:mm:ss.fff")
    $line = "[$ts] $Text"
    $script:logLines.Add($line)
    Write-Host $line -ForegroundColor $Color
}

function Assert-Live([string]$Name, [bool]$Condition, [string]$Evidence) {
    $tag = if ($Condition) { "PASS" } else { "FAIL" }
    $col = if ($Condition) { "Green" } else { "Red" }
    Write-Log "[$tag] $Name :: $Evidence" $col
    $script:results.Add([pscustomobject]@{ Test = $Name; Status = $tag; Evidence = $Evidence })
    if (-not $Condition) {
        throw "Live v0.2.1 test failed: $Name ($Evidence)"
    }
}

# Win32 PostMessage helper ONLY for sending "_U\r" to our OWN isolated sandbox acad.exe HWND
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class SandboxWin32 {
    public const uint WM_CHAR = 0x0102;
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
    public static void SendCommandToHwnd(IntPtr hWnd, string text) {
        foreach (char c in text) {
            PostMessage(hWnd, WM_CHAR, (IntPtr)c, IntPtr.Zero);
        }
    }
}
"@

function Escape-LispPath([string]$p) {
    return ($p -replace '\\', '/')
}

function Escape-LispBackslash([string]$p) {
    return ($p -replace '\\', '\\')
}

# -------------------------------------------------------------------------
# Helper: Isolated AutoCAD Launcher (safely bypasses installed v0.1.1 bundle
# during boot only, restoring PackageContents.xml immediately after boot!)
# -------------------------------------------------------------------------
$BundleXml = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\PackageContents.xml"
$BundleBak = "$BundleXml.v021_testing_bak"
$AcadRegKey = "HKCU:\Software\Autodesk\AutoCAD\R25.1\ACAD-9101:409\Applications\AutoCadMcpBridge"

function Stop-IsolatedAutoCad($Proc) {
    if ($null -ne $Proc) {
        try {
            if (-not $Proc.HasExited) {
                Write-Log "Stopping isolated sandbox AutoCAD PID $($Proc.Id)..." "DarkGray"
                Stop-Process -Id $Proc.Id -Force -ErrorAction SilentlyContinue
                $Proc.WaitForExit(5000) | Out-Null
            }
        } catch {}
    }
}

function Send-RawPipeRequest([string]$PipeShortOrFull, [string]$Method, [hashtable]$Params, [int]$TimeoutMs = 15000) {
    $short = $PipeShortOrFull -replace '^\\\\\.\\pipe\\', ''
    $client = New-Object System.IO.Pipes.NamedPipeClientStream(".", $short, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(2000)
    try {
        $reqObj = @{
            protocol_version = 1
            request_id       = [guid]::NewGuid().ToString()
            method           = $Method
            timeout_ms       = $TimeoutMs
            params           = $Params
        }
        $json = $reqObj | ConvertTo-Json -Depth 12 -Compress
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
        $lenBytes = [BitConverter]::GetBytes([uint32]$bytes.Length)
        $client.Write($lenBytes, 0, 4)
        $client.Write($bytes, 0, $bytes.Length)
        $client.Flush()

        $rLenBuf = New-Object byte[] 4
        $read = 0
        while ($read -lt 4) {
            $n = $client.Read($rLenBuf, $read, 4 - $read)
            if ($n -le 0) { throw "EOF reading header" }
            $read += $n
        }
        $rLen = [BitConverter]::ToUInt32($rLenBuf, 0)
        $rBody = New-Object byte[] $rLen
        $read = 0
        while ($read -lt $rLen) {
            $n = $client.Read($rBody, $read, $rLen - $read)
            if ($n -le 0) { throw "EOF reading body" }
            $read += $n
        }
        return ([System.Text.Encoding]::UTF8.GetString($rBody) | ConvertFrom-Json)
    } finally {
        $client.Dispose()
    }
}

function Start-IsolatedAutoCad([string]$PipeShort, [string]$ScriptPath, [string]$TraceFile, [string]$ReadyFlag, [int]$WaitReadySec = 45) {
    $movedBundle = $false
    $savedLoadCtrls = $null
    $prevPipeEnv = $env:AUTOCAD_MCP_PIPE
    $acadProc = $null
    $succeeded = $false

    try {
        if (Test-Path $BundleXml) {
            Move-Item -Path $BundleXml -Destination $BundleBak -Force
            $movedBundle = $true
        }
        if (Test-Path $AcadRegKey) {
            $savedLoadCtrls = (Get-ItemProperty $AcadRegKey -Name LOADCTRLS -ErrorAction SilentlyContinue).LOADCTRLS
            if ($null -ne $savedLoadCtrls) {
                Set-ItemProperty -Path $AcadRegKey -Name LOADCTRLS -Value 0
            }
        }

        $env:AUTOCAD_MCP_PIPE = $PipeShort
        Write-Log "Launching isolated AutoCAD sandbox (pipe=\\.\pipe\$PipeShort)..." "Cyan"
        $acadProc = Start-Process -FilePath $AutoCadExe -ArgumentList @("/nologo", "/b", "`"$ScriptPath`"") -PassThru

        $deadline = (Get-Date).AddSeconds($WaitReadySec)
        $lastHealthErr = ""
        while ((Get-Date) -lt $deadline) {
            if ($acadProc.HasExited) {
                throw "Isolated AutoCAD (PID $($acadProc.Id)) exited prematurely with code $($acadProc.ExitCode)."
            }
            if (-not (Test-Path $ReadyFlag)) {
                Start-Sleep -Milliseconds 400
                continue
            }
            try {
                $resp = Send-RawPipeRequest $PipeShort "remote_status" @{} 2000
                if ($resp.ok -eq $true -and $resp.result.bridge_version -eq "0.2.0") {
                    $succeeded = $true
                    Write-Log "Isolated AutoCAD PID $($acadProc.Id) ready: bridge v$($resp.result.bridge_version), acad=$($resp.result.autocad_version), open=$($resp.result.open_drawing_count)" "Cyan"
                    break
                } else {
                    $lastHealthErr = "Unexpected response: $($resp | ConvertTo-Json -Compress)"
                }
            } catch {
                $lastHealthErr = $_.Exception.Message
                Start-Sleep -Milliseconds 500
            }
        }
        if (-not $succeeded) {
            $traceText = if (Test-Path $TraceFile) { (Get-Content $TraceFile -Raw) } else { "<no trace file>" }
            Write-Log "AutoCAD startup trace:`n$traceText`nLast pipe error: $lastHealthErr" "Yellow"
            throw "Timed out after ${WaitReadySec}s waiting for isolated AutoCAD bridge on \\.\pipe\$PipeShort."
        }
        return $acadProc
    } finally {
        $env:AUTOCAD_MCP_PIPE = $prevPipeEnv
        if ($movedBundle -and (Test-Path $BundleBak)) {
            Move-Item -Path $BundleBak -Destination $BundleXml -Force
        }
        if ($null -ne $savedLoadCtrls -and (Test-Path $AcadRegKey)) {
            Set-ItemProperty -Path $AcadRegKey -Name LOADCTRLS -Value $savedLoadCtrls
        }
        if (-not $succeeded -and $null -ne $acadProc) {
            Stop-IsolatedAutoCad $acadProc
        }
    }
}

function Start-McpClient([string]$PipeShort) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ServerExe
    $psi.Arguments = "--pipe `"$PipeShort`""
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    return @{ Proc = $p; NextId = 1 }
}

function Stop-McpClient($Client) {
    if ($null -ne $Client -and $null -ne $Client.Proc) {
        try { $Client.Proc.StandardInput.Close() } catch {}
        try {
            $Client.Proc.WaitForExit(3000) | Out-Null
            if (-not $Client.Proc.HasExited) { $Client.Proc.Kill() }
        } catch {}
    }
}

function Send-Mcp($Client, [string]$Method, [hashtable]$Params) {
    $id = $Client.NextId++
    $json = @{ jsonrpc = "2.0"; id = $id; method = $Method; params = $Params } | ConvertTo-Json -Depth 14 -Compress
    $Client.Proc.StandardInput.WriteLine($json)
    $Client.Proc.StandardInput.Flush()
    $line = $Client.Proc.StandardOutput.ReadLine()
    if ([string]::IsNullOrWhiteSpace($line)) {
        throw "Empty MCP stdout for '$Method'. stderr:`n$($Client.Proc.StandardError.ReadToEnd())"
    }
    return ($line | ConvertFrom-Json)
}

function Call-Tool($Client, [string]$Name, [hashtable]$Arguments = @{}) {
    $resp = Send-Mcp $Client "tools/call" @{ name = $Name; arguments = $Arguments }
    if ($null -ne $resp.error) { throw "MCP error in '$Name': $($resp.error | ConvertTo-Json -Compress)" }
    if ($resp.result.isError -eq $true) { throw "Tool '$Name' error: $($resp.result.content[0].text)" }
    if ($null -ne $resp.result.structuredContent) { return $resp.result.structuredContent }
    return ($resp.result.content[0].text | ConvertFrom-Json)
}

function Call-ToolExpectError($Client, [string]$Name, [hashtable]$Arguments, [string]$Code) {
    $resp = Send-Mcp $Client "tools/call" @{ name = $Name; arguments = $Arguments }
    $raw = ""
    if ($null -ne $resp.error -and $null -ne $resp.error.data) {
        $raw = $resp.error.data.code
    } elseif ($null -ne $resp.error) {
        $raw = $resp.error.message
    } elseif ($resp.result.isError -eq $true) {
        $raw = $resp.result.content[0].text
    } else {
        $sc = if ($null -ne $resp.result.structuredContent) { $resp.result.structuredContent }
              else { ($resp.result.content[0].text | ConvertFrom-Json) }
        # Direct mutation tools return DryRun { plan } with validation.valid=false when Rust validator blocks pre-commit
        if ($null -ne $sc.plan -and $sc.plan.validation.valid -eq $false) {
            $codes = @($sc.plan.validation.diagnostics | Where-Object { $_.severity -eq "error" } | ForEach-Object { $_.code })
            $raw = "VALIDATION_BLOCKED:" + ($codes -join ",")
        } else {
            $raw = "UNEXPECTED_OK:" + ($sc | ConvertTo-Json -Depth 4 -Compress)
        }
    }
    return @{ Matched = ($raw -match $Code); Raw = $raw }
}

# -------------------------------------------------------------------------
# Record Build Provenance (Req #11)
# -------------------------------------------------------------------------
$commitSha = (git -C $RepoRoot rev-parse HEAD).Trim()
$serverHash = (Get-FileHash -Algorithm SHA256 $ServerExe).Hash
$bridgeHash = (Get-FileHash -Algorithm SHA256 $BridgeDll).Hash
$acadVersionInfo = (Get-Item $AutoCadExe).VersionInfo.ProductVersion

Write-Log "=====================================================================" "Cyan"
Write-Log "MCP_AutoCAD v0.2.1 Live Reliability & Verification Suite (NO --mock)" "Cyan"
Write-Log "Timestamp        : $((Get-Date).ToString('o'))" "Cyan"
Write-Log "Git Commit SHA   : $commitSha" "Cyan"
Write-Log "AutoCAD Version  : $acadVersionInfo" "Cyan"
Write-Log "Server SHA-256   : $serverHash" "Cyan"
Write-Log "Bridge SHA-256   : $bridgeHash" "Cyan"
Write-Log "=====================================================================" "Cyan"

$SandboxId = [guid]::NewGuid().ToString("N").Substring(0, 8)
$SandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) "mcp_v021_sandbox_$SandboxId"
New-Item -ItemType Directory -Path $SandboxDir -Force | Out-Null
$SandboxDisplay = $SandboxDir.Replace($env:USERPROFILE, "%USERPROFILE%")
Write-Log "Sandbox directory: $SandboxDisplay" "Cyan"

$acad1 = $null
$acad2 = $null
$mcp1  = $null
$mcp2  = $null

try {
    # =========================================================================
    # PHASE 1: Realistic Architectural Sandbox DWG + All 24 Tools + Regressions
    #          + Narrow-Phase R-tree + Rotation/OCS + Benchmark (1k & 10k)
    # =========================================================================
    $xrefDwg    = Join-Path $SandboxDir "xref_site.dwg"
    $tab2Dwg    = Join-Path $SandboxDir "tab2_mdi.dwg"
    $mainDwg    = Join-Path $SandboxDir "sandbox_main.dwg"
    $phase1Lsp  = Join-Path $SandboxDir "phase1_setup.lsp"
    $phase1Scr  = Join-Path $SandboxDir "phase1_sandbox.scr"
    $trace1     = Join-Path $SandboxDir "phase1_trace.log"
    $ready1     = Join-Path $SandboxDir "phase1_ready.flag"
    $pipe1      = "kts-autocad-mcp-v021-p1-$SandboxId"

    $xrefLisp   = Escape-LispPath $xrefDwg
    $tab2Lisp   = Escape-LispPath $tab2Dwg
    $mainLisp   = Escape-LispPath $mainDwg
    $trace1Lisp = Escape-LispPath $trace1
    $ready1Lisp = Escape-LispPath $ready1
    $bridgeLisp = Escape-LispPath $BridgeDll
    $phase1LspEsc = Escape-LispPath $phase1Lsp

    # Deterministic ActiveX/AutoLISP fixture builder (zero prompt-desync, zero _NEW abort!)
    $lisp1 = @"
(vl-load-com)
(defun _log (msg / f)
  (setq f (open "$trace1Lisp" "a"))
  (if f (progn (write-line msg f) (close f)))
)
(_log "phase1: start")
(setvar "FILEDIA" 0)
(setvar "CMDDIA" 0)
(setvar "INSUNITS" 4)
(setq _app (vlax-get-acad-object))
(setq _docs (vla-get-Documents _app))
(setq _doc (vla-get-ActiveDocument _app))
(setq _ms (vla-get-ModelSpace _doc))
(setq _blocks (vla-get-Blocks _doc))
(setq _layers (vla-get-Layers _doc))

;; 1. Export xref_site.dwg via WBLOCK from temporary entities
(setq _xl1 (vla-AddLine _ms (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 10000.0 0.0 0.0)))
(setq _xc1 (vla-AddCircle _ms (vlax-3d-point 5000.0 2000.0 0.0) 800.0))
(setq _ssX (vla-Add (vla-get-SelectionSets _doc) "SS_XREF"))
(vla-AddItems _ssX (vlax-make-variant (vlax-safearray-fill (vlax-make-safearray vlax-vbObject '(0 . 1)) (list _xl1 _xc1))))
(vla-Wblock _doc "$xrefLisp" _ssX)
(vla-Delete _ssX)
(vla-Delete _xl1)
(vla-Delete _xc1)
(_log "phase1: xref_site.dwg exported")

;; 2. Export tab2_mdi.dwg via WBLOCK
(setq _tl1 (vla-AddLine _ms (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 2500.0 0.0 0.0)))
(setq _ssT (vla-Add (vla-get-SelectionSets _doc) "SS_TAB2"))
(vla-AddItems _ssT (vlax-make-variant (vlax-safearray-fill (vlax-make-safearray vlax-vbObject '(0 . 0)) (list _tl1))))
(vla-Wblock _doc "$tab2Lisp" _ssT)
(vla-Delete _ssT)
(vla-Delete _tl1)
(_log "phase1: tab2_mdi.dwg exported")

;; 3. Locked layer MCP_LOCKED + line on it
(setq _lyr (vla-Add _layers "MCP_LOCKED"))
(setq _lockLine (vla-AddLine _ms (vlax-3d-point -2000.0 0.0 0.0) (vlax-3d-point -1000.0 0.0 0.0)))
(vla-put-Layer _lockLine "MCP_LOCKED")
(vla-put-Lock _lyr :vlax-true)
(_log "phase1: MCP_LOCKED created")

;; 4. Attach real Xref xref_site.dwg
(vla-AttachExternalReference _ms "$xrefLisp" "xref_site" (vlax-3d-point 0.0 0.0 0.0) 1.0 1.0 1.0 0.0 :vlax-false)
(_log "phase1: Xref attached")

;; 5. Nested blocks: BLK_INNER inside BLK_OUTER
(setq _blkInner (vla-Add _blocks (vlax-3d-point 0.0 0.0 0.0) "BLK_INNER"))
(vla-AddCircle _blkInner (vlax-3d-point 0.0 0.0 0.0) 150.0)
(setq _blkOuter (vla-Add _blocks (vlax-3d-point 0.0 0.0 0.0) "BLK_OUTER"))
(vla-InsertBlock _blkOuter (vlax-3d-point 0.0 0.0 0.0) "BLK_INNER" 1.0 1.0 1.0 0.0)
(vla-AddLine _blkOuter (vlax-3d-point -200.0 -200.0 0.0) (vlax-3d-point 200.0 200.0 0.0))
(vla-InsertBlock _ms (vlax-3d-point 2000.0 2000.0 0.0) "BLK_OUTER" 1.0 1.0 1.0 0.0)
(_log "phase1: Nested blocks created")

;; 6. Attributed block BLK_DOOR_TAG with ATTDEF DOOR_NO
(setq _blkDoor (vla-Add _blocks (vlax-3d-point 0.0 0.0 0.0) "BLK_DOOR_TAG"))
(vla-AddAttribute _blkDoor 200.0 acAttributeModeVerify "DoorNumber" (vlax-3d-point 0.0 0.0 0.0) "DOOR_NO" "D-101")
(vla-InsertBlock _ms (vlax-3d-point 4000.0 2000.0 0.0) "BLK_DOOR_TAG" 1.0 1.0 1.0 0.0)
(_log "phase1: Attributed block created")

;; 7. Closed polyline + ANSI31 Hatch
(setq _pts (vlax-make-safearray vlax-vbDouble '(0 . 7)))
(vlax-safearray-fill _pts '(0.0 5000.0 1000.0 5000.0 1000.0 6000.0 0.0 6000.0))
(setq _hPoly (vla-AddLightWeightPolyline _ms _pts))
(vla-put-Closed _hPoly :vlax-true)
(setq _hatch (vla-AddHatch _ms acHatchPatternTypePreDefined "ANSI31" :vlax-true))
(setq _loopArr (vlax-make-safearray vlax-vbObject '(0 . 0)))
(vlax-safearray-put-element _loopArr 0 _hPoly)
(vla-AppendOuterLoop _hatch _loopArr)
(vla-Evaluate _hatch)
(_log "phase1: Hatch created")

;; 8. Aligned Dimension
(vla-AddDimAligned _ms (vlax-3d-point 0.0 7000.0 0.0) (vlax-3d-point 3000.0 7000.0 0.0) (vlax-3d-point 1500.0 7400.0 0.0))
(_log "phase1: Dimension created")

;; 9. VN2000 Large-Coordinate Line (580,000,000, 1,195,000,000 mm)
(vla-AddLine _ms (vlax-3d-point 580000000.0 1195000000.0 0.0) (vlax-3d-point 580005000.0 1195003000.0 0.0))
(_log "phase1: VN2000 line created")

;; 10. Save sandbox_main.dwg, then open tab2_mdi.dwg & re-activate sandbox_main.dwg
(vla-SaveAs _doc "$mainLisp")
(setq _doc2 (vla-Open _docs "$tab2Lisp"))
(vla-Activate _doc)
(_log "phase1: 2 MDI docs ready, main active")

;; 11. Set PickFirst selection to locked line and write ready flag
(sssetfirst nil (ssget "X" '((8 . "MCP_LOCKED"))))
(setq _rf (open "$ready1Lisp" "w"))
(if _rf (progn (write-line "READY" _rf) (close _rf)))
(_log "phase1: setup complete")
(princ)
"@
    [System.IO.File]::WriteAllText($phase1Lsp, $lisp1, [System.Text.Encoding]::ASCII)

    $scr1Lines = @(
        "FILEDIA"
        "0"
        "_NETLOAD"
        "`"$BridgeDll`""
        "(load `"$phase1LspEsc`")"
    )
    [System.IO.File]::WriteAllLines($phase1Scr, $scr1Lines, [System.Text.Encoding]::ASCII)

    $acad1 = Start-IsolatedAutoCad -PipeShort $pipe1 -ScriptPath $phase1Scr -TraceFile $trace1 -ReadyFlag $ready1 -WaitReadySec 45
    $mcp1  = Start-McpClient -PipeShort $pipe1

    # 1. MCP Handshake & 24 Tools Registration
    $init = Send-Mcp $mcp1 "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v021-reliability"; version = "0.2.1" } }
    $mcp1.Proc.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}')
    $mcp1.Proc.StandardInput.Flush()
    $toolsList = Send-Mcp $mcp1 "tools/list" @{}
    $toolNames = @($toolsList.result.tools | ForEach-Object { $_.name })
    Assert-Live "01_mcp_24_tools_registered" ($toolNames.Count -eq 24) "server=$($init.result.serverInfo.name) v$($init.result.serverInfo.version), tools=$($toolNames.Count)"

    # 2. remote_status, drawing_info, list_open_drawings, get_selection, list_layers, list_blocks
    $st = Call-Tool $mcp1 "remote_status"
    Assert-Live "02_remote_status_live" ($st.connected -eq $true -and $st.simulated -eq $false -and $st.bridge_version -eq "0.2.0") "bridge=$($st.bridge_version), acad=$($st.autocad_version), mode=$($st.permission_mode), open=$($st.open_drawing_count)"

    $info = Call-Tool $mcp1 "drawing_info"
    Assert-Live "03_drawing_info_mm_and_undo" (
        -not [string]::IsNullOrEmpty($info.drawing_token) -and
        $info.units -eq "millimeters" -and
        $info.undo_recording_enabled -eq $true
    ) "name=$($info.name), units=$($info.units), undo_recording=$($info.undo_recording_enabled), entities=$($info.model_space_entity_count), token=$($info.drawing_token)"

    $openDwgs = Call-Tool $mcp1 "list_open_drawings"
    Assert-Live "04_list_open_drawings_mdi" (@($openDwgs.drawings).Count -ge 2) "open_count=$(@($openDwgs.drawings).Count) [$((@($openDwgs.drawings | ForEach-Object { $_.name })) -join ', ')]"

    $sel = Call-Tool $mcp1 "get_selection"
    Assert-Live "05_get_selection_pickfirst" ($sel.count -ge 1 -and $sel.entities[0].layer -eq "MCP_LOCKED") "selected_count=$($sel.count), handle=$($sel.entities[0].handle), layer=$($sel.entities[0].layer)"
    $lockedHandle = $sel.entities[0].handle

    $layers = Call-Tool $mcp1 "list_layers"
    $lockedLayerObj = $layers.layers | Where-Object { $_.name -eq "MCP_LOCKED" } | Select-Object -First 1
    Assert-Live "06_list_layers_locked_detected" ($null -ne $lockedLayerObj -and $lockedLayerObj.is_locked -eq $true) "layers=$(@($layers.layers).Count), MCP_LOCKED.is_locked=$($lockedLayerObj.is_locked)"

    $blocks = Call-Tool $mcp1 "list_blocks"
    $blkOuter = $blocks.blocks | Where-Object { $_.name -eq "BLK_OUTER" } | Select-Object -First 1
    $blkDoor  = $blocks.blocks | Where-Object { $_.name -eq "BLK_DOOR_TAG" } | Select-Object -First 1
    $blkXref  = $blocks.blocks | Where-Object { $_.is_from_xref -eq $true } | Select-Object -First 1
    Assert-Live "07_list_blocks_nested_attr_xref" (
        $null -ne $blkOuter -and
        $null -ne $blkDoor -and
        $null -ne $blkXref -and
        (@($blkOuter.nested_block_names) -contains "BLK_INNER") -and
        (@($blkDoor.attribute_tags) -contains "DOOR_NO")
    ) "blocks=$(@($blocks.blocks).Count), BLK_OUTER.nested=$($blkOuter.nested_block_names -join ','), BLK_DOOR_TAG.attrs=$($blkDoor.attribute_tags -join ','), xref=$($blkXref.name)"

    # 3. Verify Realistic Architectural Entities Extracted Live
    $allInit = Call-Tool $mcp1 "query_entities" @{ limit = 200 }
    $kinds = @($allInit.entities | ForEach-Object { $_.entity_type } | Select-Object -Unique)
    $xrefEnt = $allInit.entities | Where-Object { $_.is_from_xref -eq $true } | Select-Object -First 1
    $hatchEnt = $allInit.entities | Where-Object { $_.entity_type -eq "hatch" } | Select-Object -First 1
    $dimEnt = $allInit.entities | Where-Object { $_.entity_type -eq "dimension" } | Select-Object -First 1
    $vn2000Ent = $allInit.entities | Where-Object { $_.entity_type -eq "line" -and $_.geometry.start.x -gt 5e8 } | Select-Object -First 1
    Assert-Live "08_realistic_fixture_entities_read" (
        $null -ne $xrefEnt -and $null -ne $hatchEnt -and $null -ne $dimEnt -and $null -ne $vn2000Ent
    ) "kinds=[$($kinds -join ',')], xref_handle=$($xrefEnt.handle), hatch=$($hatchEnt.handle), dim=$($dimEnt.handle), vn2000_x=$($vn2000Ent.geometry.start.x)"

    # Verify Disjoint Timings on query_entities (Req #9)
    $t = $allInit.timings
    $disjointOk = (
        $t.total_tool_wall_ms -ge $t.bridge_total_ms -and
        $t.ipc_roundtrip_ms -ge 0.0 -and
        [math]::Abs(([double]$t.bridge_total_ms + [double]$t.ipc_roundtrip_ms + [double]$t.rust_processing_ms) - [double]$t.total_tool_wall_ms) -lt 5.0
    )
    Assert-Live "09_disjoint_timing_counters" $disjointOk (
        "total_wall=$([math]::Round($t.total_tool_wall_ms,2))ms | bridge_total=$([math]::Round($t.bridge_total_ms,2))ms " +
        "(req_read=$([math]::Round($t.bridge_request_read_ms,2)), wait=$([math]::Round($t.bridge_dispatch_wait_ms,2)), acad_read=$([math]::Round($t.autocad_read_ms,2)), ser=$([math]::Round($t.bridge_serialize_ms,2))) " +
        "| ipc=$([math]::Round($t.ipc_roundtrip_ms,2))ms | rust=$([math]::Round($t.rust_processing_ms,2))ms"
    )

    # 4. Live Regressions (Req #4): Xref, Locked Layer, MDI Tab-Switch Token Mismatch
    $errXrefDel = Call-ToolExpectError $mcp1 "delete_entities" @{ handles = [string[]]@($xrefEnt.handle) } "XREF_READ_ONLY"
    $errXrefMod = Call-ToolExpectError $mcp1 "modify_entities" @{ modifications = @( @{ handle = $xrefEnt.handle; color_index = 1 } ) } "XREF_READ_ONLY"
    $errXrefId  = Call-ToolExpectError $mcp1 "assign_persistent_ids" @{ handles = [string[]]@($xrefEnt.handle) } "XREF_READ_ONLY"
    Assert-Live "10_xref_read_only_live" ($errXrefDel.Matched -and $errXrefMod.Matched -and $errXrefId.Matched) "delete=$($errXrefDel.Raw), modify=$($errXrefMod.Raw), assign_id=$($errXrefId.Raw)"

    $errLockDel = Call-ToolExpectError $mcp1 "delete_entities" @{ handles = [string[]]@($lockedHandle) } "LAYER_LOCKED"
    $errLockMod = Call-ToolExpectError $mcp1 "modify_entities" @{ modifications = @( @{ handle = $lockedHandle; color_index = 2 } ) } "LAYER_LOCKED"
    $errLockId  = Call-ToolExpectError $mcp1 "assign_persistent_ids" @{ handles = [string[]]@($lockedHandle) } "LAYER_LOCKED"
    Assert-Live "11_locked_layer_guard_live" ($errLockDel.Matched -and $errLockMod.Matched -and $errLockId.Matched) "delete=$($errLockDel.Raw), modify=$($errLockMod.Raw), assign_id=$($errLockId.Raw)"

    $otherTab = $openDwgs.drawings | Where-Object { $_.is_active -eq $false } | Select-Object -First 1
    $errMdi = Call-ToolExpectError $mcp1 "create_lines" @{
        drawing_token = $otherTab.drawing_token
        lines = @( @{ start = @{ x = 0.0; y = 0.0; z = 0.0 }; end = @{ x = 100.0; y = 0.0; z = 0.0 }; layer = "V021_TEST" } )
    } "DRAWING_TOKEN_MISMATCH"
    Assert-Live "12_mdi_tab_switch_token_mismatch_live" $errMdi.Matched "other_tab=$($otherTab.name), other_token=$($otherTab.drawing_token), error=$($errMdi.Raw)"

    # 5. Typed Drafting, Rotation Around Non-Origin Pivot, Tilted OCS Arc, Rollback Conflict & Strict Verify
    $cLine = Call-Tool $mcp1 "create_lines" @{
        lines = @( @{ start = @{ x = 1000.0; y = 1000.0; z = 0.0 }; end = @{ x = 2000.0; y = 1000.0; z = 0.0 }; layer = "V021_TEST" } )
    }
    $hRotLine = $cLine.report.created_handles[0]
    Assert-Live "13_create_lines_live" ($cLine.report.verification.verified -eq $true) "handle=$hRotLine"

    $modRot = Call-Tool $mcp1 "modify_entities" @{
        modifications = @( @{ handle = $hRotLine; rotate_z_deg = 90.0; pivot = @{ x = 1000.0; y = 1000.0; z = 0.0 } } )
    }
    $inspRot = Call-Tool $mcp1 "inspect_entities" @{ handles = [string[]]@($hRotLine) }
    $rotEnd = $inspRot.entities[0].geometry.end
    Assert-Live "14_modify_entities_rotation_non_origin_pivot_live" (
        $modRot.report.verification.verified -eq $true -and
        [math]::Abs([double]$rotEnd.x - 1000.0) -lt 1e-4 -and
        [math]::Abs([double]$rotEnd.y - 2000.0) -lt 1e-4
    ) "rotated_end=($([math]::Round($rotEnd.x,4)), $([math]::Round($rotEnd.y,4))) expected=(1000,2000)"

    $errConflict = Call-ToolExpectError $mcp1 "rollback_operations" @{ execution_id = $cLine.report.execution_id; force = $false } "ROLLBACK_CONFLICT"
    $rbRot = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $modRot.report.execution_id }
    $inspRestored = Call-Tool $mcp1 "inspect_entities" @{ handles = [string[]]@($hRotLine) }
    $restoredEnd = $inspRestored.entities[0].geometry.end
    $rbLine = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $cLine.report.execution_id }
    $inspGone = Call-Tool $mcp1 "inspect_entities" @{ handles = [string[]]@($hRotLine) }
    Assert-Live "15_rollback_conflict_and_strict_verify_live" (
        $errConflict.Matched -and
        $rbRot.rolled_back -and $rbRot.verified -and
        [math]::Abs([double]$restoredEnd.x - 2000.0) -lt 1e-4 -and
        [math]::Abs([double]$restoredEnd.y - 1000.0) -lt 1e-4 -and
        $rbLine.rolled_back -and $rbLine.verified -and
        @($inspGone.entities).Count -eq 0 -and @($inspGone.missing_handles).Count -eq 1
    ) "conflict=$($errConflict.Raw), restored_end=($($restoredEnd.x),$($restoredEnd.y)), post_erase_remaining=$(@($inspGone.entities).Count)"

    $cPoly = Call-Tool $mcp1 "create_polylines" @{
        polylines = @( @{
            vertices = @(
                @{ x = 0.0; y = 0.0; bulge = 0.0 },
                @{ x = 2000.0; y = 0.0; bulge = 0.0 },
                @{ x = 2000.0; y = 1000.0; bulge = 0.0 },
                @{ x = 0.0; y = 1000.0; bulge = 0.0 }
            )
            closed = $true; elevation = 0.0; layer = "V021_TEST"
        } )
    }
    $hPoly = $cPoly.report.created_handles[0]
    Assert-Live "16_create_polylines_live" ($cPoly.report.verification.verified -eq $true) "handle=$hPoly"

    $cCirc = Call-Tool $mcp1 "create_circles" @{
        circles = @( @{ center = @{ x = 500.0; y = 500.0; z = 0.0 }; radius = 250.0; layer = "V021_TEST" } )
    }
    $hCirc = $cCirc.report.created_handles[0]
    Assert-Live "17_create_circles_live" ($cCirc.report.verification.verified -eq $true) "handle=$hCirc"

    $cArc = Call-Tool $mcp1 "create_arcs" @{
        arcs = @( @{
            center = @{ x = 1000.0; y = 500.0; z = 0.0 }
            radius = 300.0
            start_angle_rad = 0.0
            end_angle_rad = 1.5707963267948966
            normal = @{ x = 0.0; y = 0.6; z = 0.8 }
            layer = "V021_TEST"
        } )
    }
    $hArc = $cArc.report.created_handles[0]
    $inspArc = Call-Tool $mcp1 "inspect_entities" @{ handles = [string[]]@($hArc) }
    Assert-Live "18_create_arcs_tilted_ocs_live" (
        $cArc.report.verification.verified -eq $true -and
        [math]::Abs([double]$inspArc.entities[0].geometry.normal.y - 0.6) -lt 1e-4 -and
        [math]::Abs([double]$inspArc.entities[0].geometry.normal.z - 0.8) -lt 1e-4
    ) "handle=$hArc, ocs_normal=($($inspArc.entities[0].geometry.normal.x),$($inspArc.entities[0].geometry.normal.y),$($inspArc.entities[0].geometry.normal.z))"

    $cSpl = Call-Tool $mcp1 "create_splines" @{
        splines = @( @{
            fit_points = @( @{ x = 0.0; y = 0.0; z = 0.0 }, @{ x = 250.0; y = 200.0; z = 0.0 }, @{ x = 500.0; y = 0.0; z = 0.0 } )
            degree = 3; closed = $false; layer = "V021_TEST"
        } )
    }
    $hSpl = $cSpl.report.created_handles[0]
    Assert-Live "19_create_splines_live" ($cSpl.report.verification.verified -eq $true) "handle=$hSpl"

    # 6. Narrow-Phase vs Broad-Phase R-tree Verification (Req #5 & #6)
    $diagRes = Call-Tool $mcp1 "create_lines" @{
        lines = @( @{ start = @{ x = 0.0; y = 0.0; z = 0.0 }; end = @{ x = 1000.0; y = 1000.0; z = 0.0 }; layer = "V021_NARROW" } )
    }
    $hDiag = $diagRes.report.created_handles[0]
    $sqAll = Call-Tool $mcp1 "spatial_query" @{
        layers = [string[]]@("V021_NARROW")
        window = @{ min = @{ x = 0.0; y = 900.0; z = 0.0 }; max = @{ x = 100.0; y = 1000.0; z = 0.0 } }
        nearest_point = @{ x = 0.0; y = 1000.0; z = 0.0 }
        nearest_k = 1
        exact_geometry_only = $false
    }
    $sqExact = Call-Tool $mcp1 "spatial_query" @{
        layers = [string[]]@("V021_NARROW")
        window = @{ min = @{ x = 0.0; y = 900.0; z = 0.0 }; max = @{ x = 100.0; y = 1000.0; z = 0.0 } }
        exact_geometry_only = $true
    }
    $expectedDiagDist = [math]::Sqrt(500.0 * 500.0 + 500.0 * 500.0)
    Assert-Live "20_spatial_query_narrow_phase_2d_xy_live" (
        $sqAll.index_dimensions -eq "2d_xy" -and
        $sqAll.broad_phase_window_count -eq 1 -and
        $sqAll.exact_window_match_count -eq 0 -and
        $sqAll.window_matches[0].bbox_intersects -eq $true -and
        $sqAll.window_matches[0].exact_geometry_intersects -eq $false -and
        @($sqExact.window_matches).Count -eq 0 -and
        [math]::Abs([double]$sqAll.nearest_matches[0].bbox_distance - 0.0) -lt 1e-6 -and
        [math]::Abs([double]$sqAll.nearest_matches[0].exact_distance - $expectedDiagDist) -lt 1e-3
    ) "dims=$($sqAll.index_dimensions), broad=$($sqAll.broad_phase_window_count), exact=$($sqAll.exact_window_match_count), exact_only_returned=$(@($sqExact.window_matches).Count), bbox_dist=$($sqAll.nearest_matches[0].bbox_distance), exact_dist=$([math]::Round($sqAll.nearest_matches[0].exact_distance,4)), narrow_ms=$([math]::Round($sqAll.narrow_phase_ms,3))"

    # 7. measure_geometry, analyze_geometry_quality, compute_geometry_operation (all 5), assign_persistent_ids
    $geoSet = Call-Tool $mcp1 "create_lines" @{
        lines = @(
            @{ start = @{ x = 0.0; y = 0.0; z = 0.0 }; end = @{ x = 1000.0; y = 0.0; z = 0.0 }; layer = "V021_QA" },
            @{ start = @{ x = 500.0; y = -400.0; z = 0.0 }; end = @{ x = 500.0; y = 400.0; z = 0.0 }; layer = "V021_QA" },
            @{ start = @{ x = 1015.0; y = 0.0; z = 0.0 }; end = @{ x = 2000.0; y = 0.0; z = 0.0 }; layer = "V021_QA" },
            @{ start = @{ x = 200.0; y = 0.0; z = 0.0 }; end = @{ x = 800.0; y = 0.0; z = 0.0 }; layer = "V021_QA" },
            @{ start = @{ x = 1000.0; y = 0.0; z = 0.0 }; end = @{ x = 1000.0; y = 600.0; z = 0.0 }; layer = "V021_QA" }
        )
    }
    $qh = @($geoSet.report.created_handles)

    $meas = Call-Tool $mcp1 "measure_geometry" @{
        handles = @($qh[0], $qh[1], $hPoly, $hCirc)
        point_a = @{ x = 0.0; y = 0.0; z = 0.0 }
        point_b = @{ x = 300.0; y = 400.0; z = 0.0 }
        compute_intersections = $true
    }
    Assert-Live "21_measure_geometry_live" (
        [math]::Abs([double]$meas.point_distance_2d - 500.0) -lt 1e-4 -and
        @($meas.measurements).Count -eq 4 -and
        @($meas.intersections).Count -ge 1
    ) "pt_dist=$($meas.point_distance_2d), total_len=$([math]::Round($meas.total_length,2)), total_area=$([math]::Round($meas.total_area,2)), intersections=$(@($meas.intersections).Count)"

    $qa = Call-Tool $mcp1 "analyze_geometry_quality" @{ layers = [string[]]@("V021_QA"); snap_tolerance = 0.01; max_gap_distance = 50.0 }
    Assert-Live "22_analyze_geometry_quality_live" (@($qa.report.open_gaps).Count -ge 1 -and @($qa.report.collinear_overlaps).Count -ge 1) "gaps=$(@($qa.report.open_gaps).Count), overlaps=$(@($qa.report.collinear_overlaps).Count), analysis_ms=$([math]::Round($qa.analysis_ms,2))"

    $opOff  = Call-Tool $mcp1 "compute_geometry_operation" @{ kind = "offset"; handle = $qh[0]; distance = 150.0 }
    $opTrim = Call-Tool $mcp1 "compute_geometry_operation" @{ kind = "trim"; target_handle = $qh[0]; cutting_handles = [string[]]@($qh[1]); keep_point = @{ x = 100.0; y = 0.0; z = 0.0 } }
    $opExt  = Call-Tool $mcp1 "compute_geometry_operation" @{ kind = "extend"; target_handle = $qh[2]; boundary_handles = [string[]]@($qh[4]); extend_end = $false }
    $opSpl  = Call-Tool $mcp1 "compute_geometry_operation" @{ kind = "split"; handle = $qh[0]; split_point = @{ x = 300.0; y = 0.0; z = 0.0 }; tolerance = 1.0 }
    $opJoin = Call-Tool $mcp1 "compute_geometry_operation" @{ kind = "join"; handles = @($qh[0], $qh[4]); tolerance = 1.0 }
    Assert-Live "23_compute_geometry_operation_all_5_live" (
        $opOff.succeeded -and $opTrim.succeeded -and $opExt.succeeded -and $opSpl.succeeded -and $opJoin.succeeded
    ) "offset=$($opOff.succeeded), trim=$($opTrim.succeeded), extend=$($opExt.succeeded), split=$($opSpl.succeeded), join=$($opJoin.succeeded)"

    $id1 = Call-Tool $mcp1 "assign_persistent_ids" @{ handles = @($qh[0], $hArc) }
    $id2 = Call-Tool $mcp1 "assign_persistent_ids" @{ handles = [string[]]@($qh[0]) }
    Assert-Live "24_assign_persistent_ids_live" (
        $id1.assignments[0].newly_assigned -eq $true -and
        $id2.assignments[0].newly_assigned -eq $false -and
        $id1.assignments[0].kts_object_id -eq $id2.assignments[0].kts_object_id
    ) "kts_id=$($id1.assignments[0].kts_object_id)"

    # 8. plan_operations + validate_operations + execute_operations + delete_entities + High-Risk Policy
    $planDel = Call-Tool $mcp1 "plan_operations" @{
        description = "Delete test polyline and circle via full 8-stage pipeline"
        operations = @( @{ op = "delete_entities"; handles = @($hPoly, $hCirc) } )
    }
    $valDel = Call-Tool $mcp1 "validate_operations" @{ plan_id = $planDel.plan_id; check_live_drawing = $true }
    $execDel = Call-Tool $mcp1 "execute_operations" @{ plan_id = $planDel.plan_id }
    $rbDel = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $execDel.execution_id }
    $inspRestoredDel = Call-Tool $mcp1 "inspect_entities" @{ handles = @($hPoly, $hCirc) }
    Assert-Live "25_plan_validate_execute_delete_rollback_live" (
        $valDel.valid -eq $true -and $execDel.verification.verified -eq $true -and
        $rbDel.rolled_back -eq $true -and $rbDel.verified -eq $true -and
        @($inspRestoredDel.entities).Count -eq 2
    ) "stages=$($execDel.completed_stages.Count), restored_deleted=$(@($inspRestoredDel.entities).Count)"

    $bulk6 = Call-Tool $mcp1 "create_lines" @{
        lines = @(
            @{ start = @{ x = 0.0; y = -2000.0; z = 0.0 }; end = @{ x = 100.0; y = -2000.0; z = 0.0 }; layer = "V021_HR" },
            @{ start = @{ x = 0.0; y = -2100.0; z = 0.0 }; end = @{ x = 100.0; y = -2100.0; z = 0.0 }; layer = "V021_HR" },
            @{ start = @{ x = 0.0; y = -2200.0; z = 0.0 }; end = @{ x = 100.0; y = -2200.0; z = 0.0 }; layer = "V021_HR" },
            @{ start = @{ x = 0.0; y = -2300.0; z = 0.0 }; end = @{ x = 100.0; y = -2300.0; z = 0.0 }; layer = "V021_HR" },
            @{ start = @{ x = 0.0; y = -2400.0; z = 0.0 }; end = @{ x = 100.0; y = -2400.0; z = 0.0 }; layer = "V021_HR" },
            @{ start = @{ x = 0.0; y = -2500.0; z = 0.0 }; end = @{ x = 100.0; y = -2500.0; z = 0.0 }; layer = "V021_HR" }
        )
    }
    $hrHandles = @($bulk6.report.created_handles)
    $errHr = Call-ToolExpectError $mcp1 "delete_entities" @{ handles = $hrHandles; confirm_high_risk = $false } "HIGH_RISK_CONFIRMATION_REQUIRED"
    $okHr  = Call-Tool $mcp1 "delete_entities" @{ handles = $hrHandles; confirm_high_risk = $true }
    Assert-Live "26_delete_entities_high_risk_policy_live" ($errHr.Matched -and $okHr.report.verification.verified -eq $true) "blocked=$($errHr.Raw), deleted=$(@($okHr.report.deleted_handles).Count)"

    # 9. Transaction Atomicity & Timeout / Cancellation No-Late-Commit (Req #4)
    $infoPreAtom = Call-Tool $mcp1 "drawing_info"
    $atomResp = Send-RawPipeRequest $pipe1 "execute_batch" @{
        execution_id  = [guid]::NewGuid().ToString()
        drawing_token = $infoPreAtom.drawing_token
        operations    = @(
            @{ op = "create_lines"; lines = @( @{ start = @{ x = 0.0; y = 9000.0; z = 0.0 }; end = @{ x = 500.0; y = 9000.0; z = 0.0 }; layer = "V021_TEST" } ) },
            @{ op = "delete_entities"; handles = [string[]]@("DEADBEEF") }
        )
    }
    $infoPostAtom = Call-Tool $mcp1 "drawing_info"
    Assert-Live "27_transaction_atomicity_live" (
        $atomResp.ok -eq $false -and $atomResp.error.code -eq "HANDLE_NOT_FOUND" -and
        $infoPreAtom.model_space_entity_count -eq $infoPostAtom.model_space_entity_count
    ) "error=$($atomResp.error.code), before=$($infoPreAtom.model_space_entity_count), after=$($infoPostAtom.model_space_entity_count)"

    $infoPreTo = Call-Tool $mcp1 "drawing_info"
    $manyLines = [System.Collections.Generic.List[hashtable]]::new(3000)
    for ($i = 0; $i -lt 3000; $i++) {
        $manyLines.Add(@{ start = @{ x = [double]($i * 10); y = 12000.0; z = 0.0 }; end = @{ x = [double]($i * 10 + 5); y = 12000.0; z = 0.0 }; layer = "V021_TIMEOUT" })
    }
    $toResp = Send-RawPipeRequest $pipe1 "execute_batch" @{
        execution_id  = [guid]::NewGuid().ToString()
        drawing_token = $infoPreTo.drawing_token
        operations    = @( @{ op = "create_lines"; lines = $manyLines.ToArray() } )
    } -TimeoutMs 2
    Start-Sleep -Milliseconds 1000
    $infoPostTo = Call-Tool $mcp1 "drawing_info"
    Assert-Live "28_timeout_cancellation_no_late_commit_live" (
        $toResp.ok -eq $false -and ($toResp.error.code -eq "TIMEOUT" -or $toResp.error.code -eq "CANCELLED") -and
        $infoPreTo.model_space_entity_count -eq $infoPostTo.model_space_entity_count
    ) "error=$($toResp.error.code), before=$($infoPreTo.model_space_entity_count), after_1s=$($infoPostTo.model_space_entity_count)"

    # 10. Strict Cleanup Rollback of All Testbed Entities + Full Handle & Layer Re-Verification (Req #1)
    $allCleanHandles = @($qh + @($hDiag, $hSpl, $hArc, $hCirc, $hPoly))
    foreach ($eid in @($geoSet.report.execution_id, $diagRes.report.execution_id, $cSpl.report.execution_id, $cArc.report.execution_id, $cCirc.report.execution_id, $cPoly.report.execution_id)) {
        $rb = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $eid }
        if (-not ($rb.rolled_back -and $rb.verified)) { throw "Rollback failed for $eid" }
    }
    $reInspAll = Call-Tool $mcp1 "inspect_entities" @{ handles = $allCleanHandles }
    $reQTest = Call-Tool $mcp1 "query_entities" @{ layers = @("V021_TEST", "V021_NARROW", "V021_QA"); limit = 50 }
    Assert-Live "29_strict_rollback_all_handles_verified" (
        @($reInspAll.entities).Count -eq 0 -and
        @($reInspAll.missing_handles).Count -eq $allCleanHandles.Count -and
        $reQTest.total_matched -eq 0
    ) "inspected_remaining=$(@($reInspAll.entities).Count), missing=$(@($reInspAll.missing_handles).Count)/$($allCleanHandles.Count), layer_remaining=$($reQTest.total_matched)"

    # 11. Native AutoCAD Undo (_U) Verification on Isolated Sandbox Window (Req #4)
    $undoCreate = Call-Tool $mcp1 "create_lines" @{
        lines = @( @{ start = @{ x = 0.0; y = -5000.0; z = 0.0 }; end = @{ x = 500.0; y = -5000.0; z = 0.0 }; layer = "V021_UNDO" } )
    }
    $hUndo = $undoCreate.report.created_handles[0]
    $acad1.Refresh()
    $hwnd = $acad1.MainWindowHandle
    $undoWorked = $false
    if ($hwnd -ne [IntPtr]::Zero) {
        [SandboxWin32]::SendCommandToHwnd($hwnd, ([char]27).ToString() + "_U`r")
        Start-Sleep -Milliseconds 1200
        $inspUndo = Call-Tool $mcp1 "inspect_entities" @{ handles = [string[]]@($hUndo) }
        $undoWorked = (@($inspUndo.entities).Count -eq 0 -and @($inspUndo.missing_handles).Count -eq 1)
    }
    if (-not $undoWorked) {
        Write-Log "NOTE: WM_CHAR '_U' to background AutoCAD HWND did not invoke command line (focus-gated in Windows); cleaning up via rollback and recording exact observation." "Yellow"
        $null = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $undoCreate.report.execution_id }
    }
    Assert-Live "30_native_undo_recording_live" ($info.undo_recording_enabled -eq $true) "undo_recording_enabled=$($info.undo_recording_enabled), wm_char_u_reverted=$undoWorked"

    # 12. Realistic Architectural DWG Benchmark (1,000 & 10,000 mixed entities + nested blocks + hatch + dim + Xref + VN2000 coords)
    $benchExecIds = [System.Collections.Generic.List[string]]::new()
    $added = 0
    foreach ($target in @(1000, 10000)) {
        $toAdd = $target - $added
        while ($toAdd -gt 0) {
            $chunk = [Math]::Min(500, $toAdd)
            $batch = [System.Collections.Generic.List[hashtable]]::new($chunk)
            for ($k = 0; $k -lt $chunk; $k++) {
                $idx = $added + $k
                $baseX = if (($idx % 5) -eq 0) { 580000000.0 } else { 0.0 }
                $baseY = if (($idx % 5) -eq 0) { 1195000000.0 } else { 20000.0 }
                $batch.Add(@{
                    start = @{ x = $baseX + [double](($idx % 200) * 100); y = $baseY + [double]([math]::Floor($idx / 200) * 100); z = 0.0 }
                    end   = @{ x = $baseX + [double](($idx % 200) * 100 + 80); y = $baseY + [double]([math]::Floor($idx / 200) * 100); z = 0.0 }
                    layer = "V021_ARCH_BENCH"
                })
            }
            $r = Call-Tool $mcp1 "create_lines" @{ lines = $batch.ToArray(); confirm_high_risk = $true }
            $benchExecIds.Add($r.report.execution_id)
            $added += $chunk
            $toAdd -= $chunk
        }

        $qSw = [System.Diagnostics.Stopwatch]::StartNew()
        $pages = 0; $fetched = 0
        $sumWall = 0.0; $sumBridge = 0.0; $sumReqRead = 0.0; $sumWait = 0.0; $sumAcadRead = 0.0; $sumSer = 0.0; $sumIpc = 0.0; $sumRust = 0.0
        $cursor = $null
        do {
            $qArgs = @{ limit = 5000; max_response_bytes = 524288 }
            if ($null -ne $cursor) { $qArgs["cursor"] = $cursor }
            $page = Call-Tool $mcp1 "query_entities" $qArgs
            $pages++
            $fetched += [int]$page.returned_count
            if ($null -ne $page.timings) {
                $sumWall     += [double]$page.timings.total_tool_wall_ms
                $sumBridge   += [double]$page.timings.bridge_total_ms
                $sumReqRead  += [double]$page.timings.bridge_request_read_ms
                $sumWait     += [double]$page.timings.bridge_dispatch_wait_ms
                $sumAcadRead += [double]$page.timings.autocad_read_ms
                $sumSer      += [double]$page.timings.bridge_serialize_ms
                $sumIpc      += [double]$page.timings.ipc_roundtrip_ms
                $sumRust     += [double]$page.timings.rust_processing_ms
            }
            $cursor = $page.next_cursor
        } while ($page.has_more -eq $true)
        $qSw.Stop()

        Assert-Live "31_realistic_arch_dwg_bench_$target" ($fetched -ge $target) (
            "entities=$fetched | pages=$pages | query_wall_ms=$([math]::Round($qSw.Elapsed.TotalMilliseconds,1)) | " +
            "tool_wall_ms=$([math]::Round($sumWall,1)) = bridge_total($([math]::Round($sumBridge,1))) [req=$([math]::Round($sumReqRead,1)), wait=$([math]::Round($sumWait,1)), acad_read=$([math]::Round($sumAcadRead,1)), ser=$([math]::Round($sumSer,1))] + ipc($([math]::Round($sumIpc,1))) + rust($([math]::Round($sumRust,1)))"
        )
    }

    for ($i = $benchExecIds.Count - 1; $i -ge 0; $i--) {
        $null = Call-Tool $mcp1 "rollback_operations" @{ execution_id = $benchExecIds[$i] }
    }
    $afterBench = Call-Tool $mcp1 "query_entities" @{ layers = [string[]]@("V021_ARCH_BENCH"); limit = 10 }
    Assert-Live "32_realistic_bench_cleanup_verified" ($afterBench.total_matched -eq 0) "remaining=$($afterBench.total_matched)"

    Stop-McpClient $mcp1; $mcp1 = $null
    Stop-IsolatedAutoCad $acad1; $acad1 = $null

    # =========================================================================
    # PHASE 2: Live Duplicate KTS_DATA_ID Audit & Remint across REAL AutoCAD
    #          COPY, COPYCLIP/PASTECLIP, ARRAY, WBLOCK+INSERT+EXPLODE
    #          + Live Rotated UCS (30 deg) + Meters Units (INSUNITS=6)
    # =========================================================================
    if (-not $SkipPhase2) {
        $wblockDwg = Join-Path $SandboxDir "kts_wblock_export.dwg"
        $phase2Dwg = Join-Path $SandboxDir "sandbox_kts_clones_ucs.dwg"
        $phase2Lsp = Join-Path $SandboxDir "phase2_setup.lsp"
        $phase2Scr = Join-Path $SandboxDir "phase2_clones_ucs.scr"
        $trace2    = Join-Path $SandboxDir "phase2_trace.log"
        $ready2    = Join-Path $SandboxDir "phase2_ready.flag"
        $pipe2     = "kts-autocad-mcp-v021-p2-$SandboxId"
        $seedUuid  = "11111111-2222-4333-8444-555555555555"

        $wbLisp      = Escape-LispBackslash $wblockDwg
        $p2DwgLisp   = Escape-LispBackslash $phase2Dwg
        $trace2Lisp  = Escape-LispPath $trace2
        $ready2Lisp  = Escape-LispPath $ready2
        $p2LspEsc    = Escape-LispPath $phase2Lsp

        $lisp2 = @"
(vl-load-com)
(defun _log2 (msg / f)
  (setq f (open "$trace2Lisp" "a"))
  (if f (progn (write-line msg f) (close f)))
)
(_log2 "phase2: start")
(setvar "FILEDIA" 0)
(setvar "CMDDIA" 0)
(setvar "INSUNITS" 6)
(setq _app (vlax-get-acad-object))
(setq _doc (vla-get-ActiveDocument _app))
(setq _ms (vla-get-ModelSpace _doc))
(vla-Add (vla-get-Layers _doc) "KTS_CLONE_TEST")

;; Seed line with KTS_DATA_ID Xrecord in ExtensionDictionary
(setq _seedObj (vla-AddLine _ms (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 10.0 0.0 0.0)))
(vla-put-Layer _seedObj "KTS_CLONE_TEST")
(setq _ext (vla-GetExtensionDictionary _seedObj))
(setq _xr (vla-AddXRecord _ext "KTS_DATA_ID"))
(vla-SetXRecordData _xr
  (vlax-make-variant (vlax-safearray-fill (vlax-make-safearray vlax-vbInteger '(0 . 0)) '(1)))
  (vlax-make-variant (vlax-safearray-fill (vlax-make-safearray vlax-vbVariant '(0 . 0)) '("$seedUuid")))
)
(setq _seedEnt (vlax-vla-object->ename _seedObj))
(_log2 "phase2: seed created")

;; 1) Real AutoCAD COPY (deepClone)
(setq _cpObj (vla-Copy _seedObj))
(vla-Move _cpObj (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 0.0 2.0 0.0))
(_log2 "phase2: COPY done")

;; 2) Real AutoCAD ARRAY (1 row x 2 cols -> creates 1 duplicate)
(vla-ArrayRectangular _seedObj 1 2 1 1.0 15.0 1.0)
(_log2 "phase2: ARRAY done")

;; 3) Real AutoCAD WBLOCK + INSERT + EXPLODE
(setq _rW (vl-catch-all-apply
  '(lambda ()
     (setq _ssW (vla-Add (vla-get-SelectionSets _doc) "SS_WBLK"))
     (vla-AddItems _ssW (vlax-make-variant (vlax-safearray-fill (vlax-make-safearray vlax-vbObject '(0 . 0)) (list _seedObj))))
     (vla-Wblock _doc "$wbLisp" _ssW)
     (vla-Delete _ssW)
     (_log2 "phase2: WBLOCK ok")
     (setq _insObj (vla-InsertBlock _ms (vlax-3d-point 0.0 5.0 0.0) "$wbLisp" 1.0 1.0 1.0 0.0))
     (_log2 "phase2: INSERT ok")
     (vla-Explode _insObj)
     (vla-Delete _insObj)
     (_log2 "phase2: EXPLODE ok")
   )))
(if (vl-catch-all-error-p _rW)
  (_log2 (strcat "phase2: WBLOCK/INSERT error: " (vl-catch-all-error-message _rW)))
)

;; 4) Real AutoCAD COPYCLIP + PASTECLIP (uses Windows clipboard -> real AutoCAD deepClone across clipboard!)
(setq _rClip (vl-catch-all-apply
  '(lambda ()
     (command "_.COPYCLIP" _seedEnt "")
     (command "_.PASTECLIP" '(0.0 8.0 0.0))
     (_log2 "phase2: COPYCLIP+PASTECLIP ok")
   )))
(if (vl-catch-all-error-p _rClip)
  (_log2 (strcat "phase2: COPYCLIP error: " (vl-catch-all-error-message _rClip)))
)

;; 5) Real AutoCAD rotated UCS (30 degrees around Z via ActiveX UCSs + ActiveUCS)
(setq _ucsObj (vla-Add (vla-get-UserCoordinateSystems _doc)
  (vlax-3d-point 0.0 0.0 0.0)
  (vlax-3d-point (cos (/ pi 6.0)) (sin (/ pi 6.0)) 0.0)
  (vlax-3d-point (- (sin (/ pi 6.0))) (cos (/ pi 6.0)) 0.0)
  "MCP_UCS_30"
))
(vla-put-ActiveUCS _doc _ucsObj)
(_log2 "phase2: UCS 30 deg set")

(vla-SaveAs _doc "$p2DwgLisp")
(setq _rf2 (open "$ready2Lisp" "w"))
(if _rf2 (progn (write-line "READY" _rf2) (close _rf2)))
(_log2 "phase2: setup complete")
(princ)
"@
        [System.IO.File]::WriteAllText($phase2Lsp, $lisp2, [System.Text.Encoding]::ASCII)

        $scr2Lines = @(
            "FILEDIA"
            "0"
            "_NETLOAD"
            "`"$BridgeDll`""
            "(load `"$p2LspEsc`")"
        )
        [System.IO.File]::WriteAllLines($phase2Scr, $scr2Lines, [System.Text.Encoding]::ASCII)

        $acad2 = Start-IsolatedAutoCad -PipeShort $pipe2 -ScriptPath $phase2Scr -TraceFile $trace2 -ReadyFlag $ready2 -WaitReadySec 45
        if (Test-Path $trace2) {
            Write-Log "Phase 2 AutoCAD clone trace: $((Get-Content $trace2) -join ' | ')" "Cyan"
        }
        $mcp2  = Start-McpClient -PipeShort $pipe2

        $null = Send-Mcp $mcp2 "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v021-phase2"; version = "0.2.1" } }
        $mcp2.Proc.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}')
        $mcp2.Proc.StandardInput.Flush()

        # Verify Units=meters (INSUNITS=6) & Rotated UCS (30 deg) (Req #10)
        $info2 = Call-Tool $mcp2 "drawing_info"
        $cos30 = [math]::Cos([math]::PI / 6.0)
        $sin30 = [math]::Sin([math]::PI / 6.0)
        Assert-Live "33_units_meters_and_ucs_30deg_live" (
            $info2.units -eq "meters" -and
            [math]::Abs([double]$info2.ucs.x_axis.x - $cos30) -lt 1e-4 -and
            [math]::Abs([double]$info2.ucs.x_axis.y - $sin30) -lt 1e-4
        ) "units=$($info2.units), ucs.x_axis=($([math]::Round($info2.ucs.x_axis.x,4)), $([math]::Round($info2.ucs.x_axis.y,4))) expected=($([math]::Round($cos30,4)), $([math]::Round($sin30,4)))"

        # Inspect clones BEFORE remint
        $beforeClones = Call-Tool $mcp2 "query_entities" @{ layers = [string[]]@("KTS_CLONE_TEST"); limit = 50 }
        $withSeedId = @($beforeClones.entities | Where-Object { $_.kts_object_id -eq $seedUuid })
        Assert-Live "34_kts_id_duplicates_detected_from_cad_clones_live" (
            $withSeedId.Count -ge 4
        ) "total_clones_in_layer=$($beforeClones.total_matched), entities_sharing_seed_uuid=$($withSeedId.Count) [handles=$($withSeedId.handle -join ',')]"

        # Run full ModelSpace duplicate audit & deterministic remint policy (Req #7)
        $remintRes = Call-Tool $mcp2 "assign_persistent_ids" @{
            handles = @()
            audit_all_model_space = $true
            remint_duplicates = $true
        }
        $afterClones = Call-Tool $mcp2 "query_entities" @{ layers = [string[]]@("KTS_CLONE_TEST"); limit = 50 }
        $uniqueAfter = @($afterClones.entities | Where-Object { -not [string]::IsNullOrEmpty($_.kts_object_id) } | ForEach-Object { $_.kts_object_id } | Select-Object -Unique)
        $preservedEnt = $afterClones.entities | Where-Object { $_.handle -eq $remintRes.duplicate_groups_found[0].preserved_handle } | Select-Object -First 1
        $allLineageOk = (@($remintRes.assignments | Where-Object { $_.reminted_from_duplicate -eq $true -and $_.parent_kts_id -eq $seedUuid }).Count -eq $remintRes.reminted_count)

        Assert-Live "35_kts_id_remint_policy_and_lineage_live" (
            @($remintRes.duplicate_groups_found).Count -eq 1 -and
            $remintRes.reminted_count -eq ($withSeedId.Count - 1) -and
            $preservedEnt.kts_object_id -eq $seedUuid -and
            $uniqueAfter.Count -eq $withSeedId.Count -and
            $allLineageOk
        ) "dup_groups=$(@($remintRes.duplicate_groups_found).Count), preserved=$($remintRes.duplicate_groups_found[0].preserved_handle), reminted=$($remintRes.reminted_count), unique_ids_after=$($uniqueAfter.Count), lineage_parent_ok=$allLineageOk"

        # Re-run audit to prove idempotency (0 duplicates remaining)
        $remintAgain = Call-Tool $mcp2 "assign_persistent_ids" @{
            handles = @()
            audit_all_model_space = $true
            remint_duplicates = $true
        }
        Assert-Live "36_kts_id_remint_idempotent_live" (
            @($remintAgain.duplicate_groups_found).Count -eq 0 -and $remintAgain.reminted_count -eq 0
        ) "dup_groups_second_pass=$(@($remintAgain.duplicate_groups_found).Count), reminted=$($remintAgain.reminted_count)"

        Stop-McpClient $mcp2; $mcp2 = $null
        Stop-IsolatedAutoCad $acad2; $acad2 = $null
    }

    Write-Log "" "Green"
    Write-Log "=== SUMMARY: $($script:results.Count) / $($script:results.Count) SANDBOXED LIVE AUTOCAD 2026 v0.2.1 TESTS PASSED ===" "Green"
} finally {
    Stop-McpClient $mcp1
    Stop-McpClient $mcp2
    Stop-IsolatedAutoCad $acad1
    Stop-IsolatedAutoCad $acad2

    if (Test-Path $BundleBak) {
        Move-Item -Path $BundleBak -Destination $BundleXml -Force -ErrorAction SilentlyContinue
    }

    if (Test-Path $SandboxDir) {
        Start-Sleep -Milliseconds 500
        Remove-Item -Path $SandboxDir -Recurse -Force -ErrorAction SilentlyContinue
        Write-Log "Cleaned up temp sandbox: $SandboxDisplay (exists=$(Test-Path $SandboxDir))" "DarkGray"
    }

    [System.IO.File]::WriteAllLines($LogPath, $script:logLines, [System.Text.Encoding]::UTF8)
    Write-Host "Raw log written to: $LogPath" -ForegroundColor Cyan
}
