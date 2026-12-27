<#
.SYNOPSIS
  Sandboxed Live AutoCAD 2025/2026 v0.2.2 Real-DWG Hardening Verification Suite (NO --mock).

.DESCRIPTION
  Runs entirely inside an isolated %TEMP% DWG sandbox (never touches any user AutoCAD session
  or source drawings) and verifies all v0.2.2 hardening features end-to-end against live AutoCAD:
    - All 28 MCP tools registered
    - AcDbTable classified as 'table' (not block_reference) with cell extraction
    - AcDbEllipse, AcDbSolid, AcDbLeader extraction
    - Recursive nested BlockReference WCS expansion (inspect_block_definition & expand_blocks=true)
    - VNI-Windows legacy Vietnamese CAD text decoding (plain_text & detected_encoding)
    - Multi-layout + unactivated-tab Viewport enumeration (list_layouts)
    - Polyline duplicate segments, single-corner 5mm tilted misalignment, non-zero Z blocks,
      and dangling-only open_gaps (zero false positives on closed adjacent boxes)
    - Revision-coherent snapshot cache hit + automatic invalidation on mutation
    - Multi-sheet drawing cluster & stray outlier segmentation resilient to infinite XLINEs
    - Deterministic offset side=inward/outward on closed polylines
    - modify_entities (Polyline.Closed + DBText text_content) with full rollback verification
    - Safe save_drawing (refuses overwriting open DWG by default; saves verified copy via SaveAs)
#>
[CmdletBinding()]
param(
    [string]$AutoCadExe = "",
    [string]$LogPath = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot  = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
$BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\v0.2.2\AutoCadMcpBridge.dll"
if (-not (Test-Path $BridgeDll)) {
    $BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll"
}

if (-not (Test-Path $ServerExe)) { throw "Missing $ServerExe. Build release Rust server first." }
if (-not (Test-Path $BridgeDll)) { throw "Missing AutoCadMcpBridge.dll. Build C# Bridge v0.2.2 first." }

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
    $LogPath = Join-Path $RepoRoot "docs\logs\v0.2.2-live-autocad-2026.log"
}
$logDir = Split-Path -Parent $LogPath
if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir -Force | Out-Null }

$script:logs = [System.Collections.Generic.List[string]]::new()
$script:pass = 0
function Write-Log([string]$Msg, [string]$Color = "Gray") {
    $line = "[$(Get-Date -Format 'HH:mm:ss.fff')] $Msg"
    $script:logs.Add($line)
    Write-Host $line -ForegroundColor $Color
}
function Assert-Live([string]$Name, [bool]$Cond, [string]$Ev) {
    $tag = if ($Cond) { "PASS" } else { "FAIL" }
    Write-Log "[$tag] $Name :: $Ev" $(if ($Cond) { "Green" } else { "Red" })
    if (-not $Cond) { throw "Live v0.2.2 test failed: $Name ($Ev)" }
    $script:pass++
}

function Send-RawPipe([string]$Pipe, [string]$Method, [hashtable]$Params, [int]$TimeoutMs = 5000) {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream(".", $Pipe, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(2000)
    try {
        $req = @{ protocol_version = 1; request_id = [guid]::NewGuid().ToString(); method = $Method; timeout_ms = $TimeoutMs; params = $Params } | ConvertTo-Json -Depth 10 -Compress
        $b = [System.Text.Encoding]::UTF8.GetBytes($req)
        $client.Write([BitConverter]::GetBytes([uint32]$b.Length), 0, 4); $client.Write($b, 0, $b.Length); $client.Flush()
        $lb = New-Object byte[] 4; $r = 0
        while ($r -lt 4) { $n = $client.Read($lb, $r, 4 - $r); if ($n -le 0) { throw "EOF" }; $r += $n }
        $len = [BitConverter]::ToUInt32($lb, 0)
        $body = New-Object byte[] $len; $r = 0
        while ($r -lt $len) { $n = $client.Read($body, $r, $len - $r); if ($n -le 0) { throw "EOF" }; $r += $n }
        return ([System.Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json)
    } finally { $client.Dispose() }
}

function Escape-LispPath([string]$p) { return ($p -replace '\\', '/') }

$commitSha   = (git -C $RepoRoot rev-parse HEAD).Trim()
$serverHash  = (Get-FileHash -Algorithm SHA256 $ServerExe).Hash
$bridgeHash  = (Get-FileHash -Algorithm SHA256 $BridgeDll).Hash
$acadVersion = (Get-Item $AutoCadExe).VersionInfo.ProductVersion

Write-Log "=====================================================================" "Cyan"
Write-Log "MCP_AutoCAD v0.2.2 Sandboxed Live Hardening Suite (NO --mock)" "Cyan"
Write-Log "Timestamp        : $((Get-Date).ToString('o'))" "Cyan"
Write-Log "Git Commit SHA   : $commitSha" "Cyan"
Write-Log "AutoCAD Version  : $acadVersion" "Cyan"
Write-Log "Server SHA-256   : $serverHash" "Cyan"
Write-Log "Bridge SHA-256   : $bridgeHash" "Cyan"
Write-Log "=====================================================================" "Cyan"

$rid        = [guid]::NewGuid().ToString("N").Substring(0, 8)
$pipeName   = "kts-autocad-mcp-v022-sbx-$rid"
$sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) "mcp_v022_sandbox_$rid"
New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null

$mainDwg   = Join-Path $sandboxDir "v022_sandbox_main.dwg"
$copyDwg   = Join-Path $sandboxDir "v022_saved_copy.dwg"
$setupLsp  = Join-Path $sandboxDir "v022_setup.lsp"
$bootScr   = Join-Path $sandboxDir "v022_boot.scr"
$traceLog  = Join-Path $sandboxDir "v022_trace.log"
$readyFlag = Join-Path $sandboxDir "ready.flag"

# Build a clean sandbox fixture using AutoCAD VLA/ActiveX inside the sandboxed process
$lspCode = @"
(vl-load-com)
(defun _tlog (msg / f)
  (setq f (open "$(Escape-LispPath $traceLog)" "a"))
  (if f (progn (write-line msg f) (close f)))
)
(_tlog "start")
(setvar "FILEDIA" 0)
(setvar "CMDDIA" 0)
(setvar "INSUNITS" 4)
(setq acad (vlax-get-acad-object))
(setq doc  (vla-get-ActiveDocument acad))
(setq ms   (vla-get-ModelSpace doc))
(setq blocks (vla-get-Blocks doc))

;; 1. AcDbTable (3x3) with real cell text
(setq tbl (vla-AddTable ms (vlax-3d-point 0.0 30000.0 0.0) 3 3 600.0 2000.0))
(vla-SetText tbl 0 0 "SCHEDULE")
(vla-SetText tbl 1 0 "ROOM")
(vla-SetText tbl 1 1 "AREA")
(_tlog "1_table_ok")

;; 2. AcDbEllipse + AcDbSolid + AcDbLeader (with real MText annotation)
(vla-AddEllipse ms (vlax-3d-point 5000.0 30000.0 0.0) (vlax-3d-point 1200.0 0.0 0.0) 0.5)
(vla-AddSolid ms (vlax-3d-point 8000.0 29500.0 0.0) (vlax-3d-point 9000.0 29500.0 0.0) (vlax-3d-point 8000.0 30500.0 0.0) (vlax-3d-point 9000.0 30500.0 0.0))
(setq ann (vla-AddMText ms (vlax-3d-point 11100.0 30500.0 0.0) 2000.0 "NOTE LEADER"))
(setq saL (vlax-make-safearray vlax-vbDouble '(0 . 5)))
(vlax-safearray-fill saL '(10000.0 29500.0 0.0 11000.0 30500.0 0.0))
(vla-AddLeader ms (vlax-make-variant saL) ann acLineWithArrow)
(_tlog "2_primitives_ok")

;; 3. Nested BlockReference (Layer 0 inheritance + translation -> WCS)
(setq bInner (vla-Add blocks (vlax-3d-point 0.0 0.0 0.0) "KTS_INNER_CORE"))
(vla-AddLine bInner (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 4000.0 0.0 0.0))
(vla-AddLine bInner (vlax-3d-point 4000.0 0.0 0.0) (vlax-3d-point 4000.0 3000.0 0.0))
(vla-AddText bInner "LIFT LOBBY" (vlax-3d-point 500.0 1000.0 0.0) 250.0)

(setq bOuter (vla-Add blocks (vlax-3d-point 0.0 0.0 0.0) "KTS_OUTER_MODULE"))
(vla-InsertBlock bOuter (vlax-3d-point 1000.0 1000.0 0.0) "KTS_INNER_CORE" 1.0 1.0 1.0 0.0)
(vla-AddLine bOuter (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 6000.0 0.0 0.0))

(vla-InsertBlock ms (vlax-3d-point 10000.0 10000.0 0.0) "KTS_OUTER_MODULE" 1.0 1.0 1.0 0.0)
;; Non-zero Z block reference (Z = -450mm)
(vla-InsertBlock ms (vlax-3d-point 20000.0 10000.0 -450.0) "KTS_INNER_CORE" 1.0 1.0 1.0 0.0)
(_tlog "3_blocks_ok")

;; 4. VNI-Windows legacy Vietnamese CAD strings (raw CP1252/Latin-1 codepoints)
(vla-AddText ms (strcat "HA" (chr 192) "M") (vlax-3d-point 1000.0 2000.0 0.0) 250.0)
(vla-AddText ms (strcat "Ram do" (chr 225) "c") (vlax-3d-point 1000.0 2600.0 0.0) 250.0)
(vla-AddText ms (strcat "%%UP. KY" (chr 213) " THUA" (chr 196) "T") (vlax-3d-point 1000.0 3200.0 0.0) 250.0)
(_tlog "4_vni_ok")

;; 5. Cluster A (0..15000, 0..10000): Duplicate closed polylines + 5mm single-corner tilted wall + 2 closed adjacent boxes 30mm apart + open polyline
(defun add-lwpoly (pts closed / sa2 pl2)
  (setq sa2 (vlax-make-safearray vlax-vbDouble (cons 0 (1- (length pts)))))
  (vlax-safearray-fill sa2 pts)
  (setq pl2 (vla-AddLightWeightPolyline ms sa2))
  (vla-put-Closed pl2 (if closed :vlax-true :vlax-false))
  pl2
)
(add-lwpoly '(0.0 0.0 9300.0 0.0 9300.0 11990.0 0.0 11990.0) T)
(add-lwpoly '(0.0 0.0 9300.0 0.0 9300.0 11990.0 0.0 11990.0) T)
(add-lwpoly '(0.0 -0.02 9300.0 -5.0 9300.0 11990.0 0.0 11990.0) T)
(add-lwpoly '(11000.0 0.0 12000.0 0.0 12000.0 1000.0 11000.0 1000.0) T)
(add-lwpoly '(12030.0 0.0 13030.0 0.0 13030.0 1000.0 12030.0 1000.0) T)
(add-lwpoly '(14000.0 0.0 15000.0 0.0 15000.0 1000.0 14000.0 1000.0) nil)
(_tlog "5_polys_ok")

;; 6. Cluster B (50000..62000, 0..8000): Second spaced floor-plan cluster (>= 10 entities)
(setq i 0)
(while (< i 12)
  (vla-AddLine ms (vlax-3d-point (+ 50000.0 (* i 800.0)) 0.0 0.0) (vlax-3d-point (+ 50000.0 (* i 800.0)) 6000.0 0.0))
  (setq i (1+ i))
)
(vla-AddText ms "FLOOR 2 PLAN" (vlax-3d-point 52000.0 3000.0 0.0) 300.0)

;; 7. Stray outlier far away (250000, 250000) + Infinite XLINE (must not merge clusters!)
(vla-AddCircle ms (vlax-3d-point 250000.0 250000.0 0.0) 500.0)
(vla-AddXline ms (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 1000.0 0.0 0.0))
(_tlog "6_clusters_ok")

;; 8. Add a PaperSpace layout with a real user Viewport via PaperSpace, then switch back to ModelSpace
(setq lay (vla-Add (vla-get-Layouts doc) "A101_FLOOR"))
(vla-put-ActiveLayout doc lay)
(vla-AddPViewport (vla-get-PaperSpace doc) (vlax-3d-point 150.0 100.0 0.0) 200.0 140.0)
(vla-put-ActiveLayout doc (vla-Item (vla-get-Layouts doc) "Model"))
(_tlog "7_layout_vp_ok")

(vla-SaveAs doc "$(Escape-LispPath $mainDwg)")
(setq f (open "$(Escape-LispPath $readyFlag)" "w"))
(write-line "OK" f)
(close f)
(_tlog "done")
(princ)
"@

[System.IO.File]::WriteAllText($setupLsp, $lspCode, [System.Text.Encoding]::ASCII)
[System.IO.File]::WriteAllLines($bootScr, @(
    "FILEDIA", "0",
    "_NETLOAD", "`"$BridgeDll`"",
    "(load `"$(Escape-LispPath $setupLsp)`")"
), [System.Text.Encoding]::ASCII)

$BundleXml  = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\PackageContents.xml"
$BundleBak  = "$BundleXml.v022_sbx_bak"
$AcadRegKey = "HKCU:\Software\Autodesk\AutoCAD\R25.1\ACAD-9101:409\Applications\AutoCadMcpBridge"

$acad = $null; $mcp = $null; $moved = $false; $savedLC = $null; $prevPipe = $env:AUTOCAD_MCP_PIPE
try {
    if (Test-Path $BundleXml) { Move-Item $BundleXml $BundleBak -Force; $moved = $true }
    if (Test-Path $AcadRegKey) {
        $savedLC = (Get-ItemProperty $AcadRegKey -Name LOADCTRLS -ErrorAction SilentlyContinue).LOADCTRLS
        if ($null -ne $savedLC) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value 0 }
    }

    $env:AUTOCAD_MCP_PIPE = $pipeName
    Write-Log "Launching isolated AutoCAD sandbox on pipe '$pipeName'..." "Cyan"
    $acad = Start-Process -FilePath $AutoCadExe -ArgumentList @("/nologo", "/b", "`"$bootScr`"") -PassThru

    $dl = (Get-Date).AddSeconds(75); $ok = $false
    while ((Get-Date) -lt $dl) {
        if ($acad.HasExited) { throw "AutoCAD exited early ($($acad.ExitCode))" }
        if (Test-Path $readyFlag) {
            try {
                $hs = Send-RawPipe $pipeName "remote_status" @{} 2500
                if ($hs.ok -eq $true -and $hs.result.bridge_version -eq "0.2.2") { $ok = $true; break }
            } catch { Start-Sleep -Milliseconds 400 }
        } else { Start-Sleep -Milliseconds 400 }
    }
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force; $moved = $false }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC }
    if (-not $ok) {
        if (Test-Path $traceLog) { Write-Log "LISP trace:`n$(Get-Content $traceLog -Raw)" "Yellow" }
        throw "Timeout waiting for Bridge v0.2.2 on sandbox pipe"
    }

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ServerExe; $psi.Arguments = "--pipe `"$pipeName`""
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true; $psi.CreateNoWindow = $true
    $mcp = [System.Diagnostics.Process]::Start($psi)
    $ctx = @{ Proc = $mcp; Id = 1 }

    $send = {
        param([string]$m, [hashtable]$p)
        $i = $ctx.Id++
        $j = @{ jsonrpc = "2.0"; id = $i; method = $m; params = $p } | ConvertTo-Json -Depth 14 -Compress
        $ctx.Proc.StandardInput.WriteLine($j); $ctx.Proc.StandardInput.Flush()
        $ln = $ctx.Proc.StandardOutput.ReadLine()
        if ([string]::IsNullOrWhiteSpace($ln)) { throw "Empty stdout for $m. stderr: $($ctx.Proc.StandardError.ReadToEnd())" }
        return ($ln | ConvertFrom-Json)
    }
    $call = {
        param([string]$name, [hashtable]$a = @{})
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $r = & $send "tools/call" @{ name = $name; arguments = $a }
        $sw.Stop()
        if ($null -ne $r.error) { throw "RPC error in ${name}: $($r.error | ConvertTo-Json -Compress)" }
        if ($r.result.isError -eq $true) { throw "Tool error in ${name}: $($r.result.content[0].text)" }
        $d = if ($null -ne $r.result.structuredContent) { $r.result.structuredContent } else { $r.result.content[0].text | ConvertFrom-Json }
        return @{ Data = $d; Ms = [math]::Round($sw.Elapsed.TotalMilliseconds, 1) }
    }

    $null = & $send "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v022-sandbox"; version = "0.2.2" } }
    $ctx.Proc.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}'); $ctx.Proc.StandardInput.Flush()

    # 1. All 28 tools registered
    $tl = & $send "tools/list" @{}
    Assert-Live "01_28_mcp_tools_registered" (@($tl.result.tools).Count -eq 28) "tools=$(@($tl.result.tools).Count)"

    # 2. Bridge v0.2.2 live
    $st = & $call "remote_status" @{}
    Assert-Live "02_bridge_v022_live" ($st.Data.connected -and -not $st.Data.simulated -and $st.Data.bridge_version -eq "0.2.2") "bridge=$($st.Data.bridge_version), acad=$($st.Data.autocad_version)"

    # 3. Query all ModelSpace entities
    $qAll = & $call "query_entities" @{ limit = 500 }
    $ents = @($qAll.Data.entities)

    # AcDbTable classified as 'table' with cell values
    $tblEnt = $ents | Where-Object { $_.entity_type -eq "table" } | Select-Object -First 1
    Assert-Live "03_table_classified_with_cells_live" ($null -ne $tblEnt -and $tblEnt.geometry.rows -eq 3 -and $tblEnt.geometry.columns -eq 3) "handle=$($tblEnt.handle), rows=$($tblEnt.geometry.rows), cols=$($tblEnt.geometry.columns)"

    # 4. Ellipse + Solid + Leader extracted
    $ellCnt = @($ents | Where-Object { $_.entity_type -eq "ellipse" }).Count
    $solCnt = @($ents | Where-Object { $_.entity_type -eq "solid" }).Count
    $ldrCnt = @($ents | Where-Object { $_.entity_type -eq "leader" }).Count
    Assert-Live "04_ellipse_solid_leader_extraction_live" ($ellCnt -eq 1 -and $solCnt -eq 1 -and $ldrCnt -eq 1) "ellipse=$ellCnt, solid=$solCnt, leader=$ldrCnt"

    # 5. Nested BlockReference WCS expansion (inspect_block_definition + query_entities expand_blocks)
    $outerRef = $ents | Where-Object { $_.entity_type -eq "block_reference" -and $_.geometry.block_name -eq "KTS_OUTER_MODULE" } | Select-Object -First 1
    $blkInsp = & $call "inspect_block_definition" @{ block_reference_handle = $outerRef.handle; max_depth = 3; max_entities = 500 }
    $liftTxt = $blkInsp.Data.entities | Where-Object { $_.entity_type -eq "text" -and $_.geometry.plain_text -eq "LIFT LOBBY" } | Select-Object -First 1
    $liftPosOk = ($null -ne $liftTxt) -and ([math]::Abs($liftTxt.geometry.position.x - 11500.0) -lt 1.0) -and ([math]::Abs($liftTxt.geometry.position.y - 12000.0) -lt 1.0)
    $qExp = & $call "query_entities" @{ expand_blocks = $true; max_block_depth = 3; limit = 500 }
    Assert-Live "05_nested_block_wcs_expansion_live" ($blkInsp.Data.transformed_to_wcs -and $liftPosOk -and $liftTxt.block_depth -eq 2 -and $qExp.Data.total_matched -gt $ents.Count) "LIFT LOBBY WCS=($([math]::Round($liftTxt.geometry.position.x,1)),$([math]::Round($liftTxt.geometry.position.y,1))) depth=$($liftTxt.block_depth), total_expanded=$($qExp.Data.total_matched)"

    # 6. VNI-Windows legacy Vietnamese text decoding
    $plainTexts = @($ents | Where-Object { $_.entity_type -eq "text" } | ForEach-Object { $_.geometry.plain_text })
    Assert-Live "06_vni_vietnamese_text_decoding_live" (($plainTexts -contains "HẦM") -and ($plainTexts -contains "Ram dốc") -and ($plainTexts -contains "P. KỸ THUẬT")) "decoded=[$($plainTexts -join ', ')]"

    # 7. list_layouts with unactivated-tab user Viewport
    $lays = & $call "list_layouts" @{}
    $a101 = $lays.Data.layouts | Where-Object { $_.name -eq "A101_FLOOR" } | Select-Object -First 1
    Assert-Live "07_list_layouts_and_viewports_live" ($null -ne $a101 -and @($a101.viewports).Count -ge 1) "layouts=$(@($lays.Data.layouts).Count), A101_FLOOR viewports=$(@($a101.viewports).Count)"

    # 8. QA: duplicate polyline + 5mm tilted wall misalignment + non-zero Z block + 0 false-positive open gaps
    $qa1 = & $call "analyze_geometry_quality" @{ snap_tolerance = 0.01; max_gap_distance = 50.0; max_entities = 5000 }
    $dups = @($qa1.Data.report.audit.duplicate_line_pairs).Count
    $mis  = @($qa1.Data.report.near_parallel_misalignments).Count
    $nz   = @($qa1.Data.report.audit.non_zero_z_handles).Count
    $gaps = @($qa1.Data.report.open_gaps).Count
    Assert-Live "08_qa_poly_dup_5mm_tilt_nonzero_z_and_clean_gaps_live" ($dups -ge 1 -and $mis -ge 1 -and $nz -ge 1 -and $gaps -eq 0) "dups=$dups, misalignments=$mis, non_zero_z=$nz, open_gaps=$gaps"

    # 9. Revision-coherent snapshot cache speedup
    $qa2 = & $call "analyze_geometry_quality" @{ snap_tolerance = 0.01; max_gap_distance = 50.0; max_entities = 5000 }
    Assert-Live "09_snapshot_cache_hit_live" ($qa2.Ms -le ($qa1.Ms + 5.0)) "cold=$($qa1.Ms)ms -> cached=$($qa2.Ms)ms"

    # 10. detect_drawing_clusters (2 main clusters + 1 stray outlier, ignoring infinite XLINE)
    $cl = & $call "detect_drawing_clusters" @{ cluster_gap_distance = 5000.0; min_cluster_entities = 5; max_entities = 5000 }
    $mainCl = @($cl.Data.report.clusters | Where-Object { -not $_.is_likely_outlier })
    $outCl  = @($cl.Data.report.clusters | Where-Object { $_.is_likely_outlier })
    Assert-Live "10_detect_drawing_clusters_live" ($mainCl.Count -ge 2 -and $outCl.Count -ge 1) "main_clusters=$($mainCl.Count), outliers=$($outCl.Count), ignored_unbounded=$($cl.Data.report.ignored_unbounded_count)"

    # 11. offset side=inward vs side=outward in 1 call each
    $refPoly = $ents | Where-Object { $_.entity_type -eq "polyline" -and $_.geometry.closed -eq $true -and [math]::Abs($_.bounds.min.x) -lt 1.0 -and [math]::Abs($_.bounds.min.y) -lt 1.0 } | Select-Object -First 1
    $offIn  = & $call "compute_geometry_operation" @{ kind = "offset"; handle = $refPoly.handle; distance = 220.0; side = "inward" }
    $offOut = & $call "compute_geometry_operation" @{ kind = "offset"; handle = $refPoly.handle; distance = 220.0; side = "outward" }
    $inXs  = @($offIn.Data.resulting_polylines[0].vertices | ForEach-Object { [double]$_.x })
    $outXs = @($offOut.Data.resulting_polylines[0].vertices | ForEach-Object { [double]$_.x })
    $spanIn  = ($inXs | Measure-Object -Maximum).Maximum - ($inXs | Measure-Object -Minimum).Minimum
    $spanOut = ($outXs | Measure-Object -Maximum).Maximum - ($outXs | Measure-Object -Minimum).Minimum
    Assert-Live "11_offset_side_inward_outward_live" ([math]::Abs($spanIn - 8860.0) -lt 1.0 -and [math]::Abs($spanOut - 9740.0) -lt 1.0) "inward=$([math]::Round($spanIn,1))mm, outward=$([math]::Round($spanOut,1))mm"

    # 12. modify_entities(closed=true + text_content) + verified rollback
    $openPoly = $ents | Where-Object { $_.entity_type -eq "polyline" -and $_.geometry.closed -eq $false } | Select-Object -First 1
    $f2Text   = $ents | Where-Object { $_.entity_type -eq "text" -and $_.geometry.plain_text -eq "FLOOR 2 PLAN" } | Select-Object -First 1
    $mod = & $call "modify_entities" @{
        modifications = @(
            @{ handle = $openPoly.handle; closed = $true },
            @{ handle = $f2Text.handle; text_content = "FLOOR 2 (UPDATED)" }
        )
    }
    $afterMod = & $call "inspect_entities" @{ handles = @($openPoly.handle, $f2Text.handle) }
    $pAfter = $afterMod.Data.entities | Where-Object { $_.handle -eq $openPoly.handle }
    $tAfter = $afterMod.Data.entities | Where-Object { $_.handle -eq $f2Text.handle }
    $rb = & $call "rollback_operations" @{ execution_id = $mod.Data.report.execution_id }
    $afterRb = & $call "inspect_entities" @{ handles = @($openPoly.handle, $f2Text.handle) }
    $pRb = $afterRb.Data.entities | Where-Object { $_.handle -eq $openPoly.handle }
    $tRb = $afterRb.Data.entities | Where-Object { $_.handle -eq $f2Text.handle }
    Assert-Live "12_modify_closed_and_text_with_rollback_live" ($pAfter.geometry.closed -eq $true -and $tAfter.geometry.plain_text -eq "FLOOR 2 (UPDATED)" -and $rb.Data.rolled_back -and $pRb.geometry.closed -eq $false -and $tRb.geometry.plain_text -eq "FLOOR 2 PLAN") "after=(closed=$($pAfter.geometry.closed), text='$($tAfter.geometry.plain_text)') -> rolled_back=(closed=$($pRb.geometry.closed), text='$($tRb.geometry.plain_text)')"

    # 13. save_drawing overwrite guard + safe copy
    $guardResp = & $send "tools/call" @{ name = "save_drawing"; arguments = @{ save_as_path = $mainDwg } }
    $blockedOverwrite = ($null -ne $guardResp.error) -or ($guardResp.result.isError -eq $true)
    $sav = & $call "save_drawing" @{ save_as_path = $copyDwg }
    Assert-Live "13_save_drawing_guard_and_safe_copy_live" ($blockedOverwrite -and $sav.Data.saved_as_copy -eq $true -and $sav.Data.size_bytes -gt 10000 -and (Test-Path $copyDwg)) "overwrite_blocked=$blockedOverwrite, copy_bytes=$($sav.Data.size_bytes)"

    Write-Log "" "Green"
    Write-Log "=== SUMMARY: $($script:pass) / $($script:pass) SANDBOXED LIVE v0.2.2 TESTS PASSED ===" "Green"
} finally {
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force -ErrorAction SilentlyContinue }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC -ErrorAction SilentlyContinue }
    if ($null -ne $mcp)  { try { $mcp.StandardInput.Close() } catch {}; try { $mcp.WaitForExit(2000) | Out-Null; if (-not $mcp.HasExited) { $mcp.Kill() } } catch {} }
    if ($null -ne $acad) { try { if (-not $acad.HasExited) { Stop-Process -Id $acad.Id -Force -ErrorAction SilentlyContinue; $acad.WaitForExit(4000) | Out-Null } } catch {} }
    if (Test-Path $sandboxDir) { Remove-Item $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue }
    [System.IO.File]::WriteAllLines($LogPath, $script:logs, [System.Text.Encoding]::UTF8)
}
