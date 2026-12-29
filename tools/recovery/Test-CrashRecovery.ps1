<#
.SYNOPSIS
  GO-073 live crash test, run as the normal user.
.DESCRIPTION
  1. Starts a session with the background throttle and the update hold
     (Windows Update paused, app updaters cut off the internet; no game
     needed, and the network block for other programs stays off).
  2. Kills the app mid-session: the session must go on, and a restarted
     app must connect again.
  3. Kills the service process mid-session through an elevated helper (one
     UAC prompt): the product's WFP filters must vanish at once, the service
     control manager must restart the service, and startup recovery must put
     everything back.
  Then checks the Windows Update pause values and every process's priority
  against the values before the run, and prints the service log.
  If the UAC prompt is not answered within 4 minutes, the session is stopped
  normally instead.

  The service's failure actions restart it twice within 24 hours. Do not run
  this more than twice in a day, or the service stays stopped after the
  third kill until it is started by hand.
#>
param(
  [string]$OutDir = (Join-Path $env:TEMP 'game-optimizer-recovery'),
  [string]$AppPath = "$env:LOCALAPPDATA\cargo-target\booster\release\game-optimizer.exe"
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$S = $OutDir
Import-Module (Join-Path $PSScriptRoot '..\GameOptimizerPipe.psm1') -Force
$app = $AppPath
$logPath = 'C:\ProgramData\GameOptimizer\logs\service.log'

function Get-UpdatePause {
  $p = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings' -ErrorAction SilentlyContinue
  ($p.PSObject.Properties | Where-Object { $_.Name -like 'Pause*' } | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join '; '
}
function Get-Priorities {
  $h = @{}
  foreach ($p in Get-Process) {
    if ($p.SessionId -ne (Get-Process -Id $PID).SessionId) { continue }
    try { $h["$($p.Id)"] = "$($p.ProcessName)=$($p.PriorityClass)" } catch {}
  }
  $h
}

if (Test-GameRunning) { throw 'A game is running.' }
if ((Get-GoStatus).state -ne 'idle') { throw 'The service is not idle.' }
"start $(Get-Date -Format o)"
$wuBefore = Get-UpdatePause
$prBefore = Get-Priorities
$logStart = (Get-Content $logPath).Count

# 1. Session.
$r = Invoke-GoService @{ start_session = @{ throttle_background = $true; high_performance_power = $false; block_network = $false; keep_online = @(); hold_updates = $true; disable_nagle = $false; wifi_max_performance = $false; gpu_high_performance = $false; keep_disks_spinning = $false; trim_background_memory = $false } } -TimeoutMs 20000
"start: $($r.response | ConvertTo-Json -Compress)"
# Until step 3 hands the session to the crash, any error stops it, so a
# failed run never leaves Windows Update paused or programs throttled.
trap {
  if (-not (Test-Path (Join-Path $S 'crash_result.json'))) {
    "error: $_. Stopping the session."
    Invoke-GoService 'stop_session' -TimeoutMs 30000 | Out-Null
  }
  break
}
if (-not (Wait-GoState 'active' 30)) { throw 'No active session.' }
Start-Sleep -Seconds 15
$st = Get-GoStatus
"active, session $($st.session_id): $(($st.modules | ForEach-Object { "$($_.module) changed $($_.changed)" }) -join ', ')"
"update pause during: $(Get-UpdatePause)"

# 2. Kill the app mid-session.
$ui = Get-Process game-optimizer -ErrorAction SilentlyContinue
if ($ui) {
  Stop-Process -Id $ui.Id -Force
  "app $($ui.Id) killed"
  Start-Sleep -Seconds 10
  $st2 = Get-GoStatus
  "after app kill: state $($st2.state), session $($st2.session_id) (same: $($st2.session_id -eq $st.session_id))"
  Start-Process $app -ArgumentList '--minimized'
  Start-Sleep -Seconds 5
  $ui2 = Get-Process game-optimizer
  "app restarted: pid $($ui2.Id), responding $($ui2.Responding); service state $((Get-GoStatus).state)"
} else { 'app was not running: step 2 skipped' }

# 3. Kill the service (elevated helper, one UAC prompt).
$out = Join-Path $S 'crash_result.json'
Remove-Item $out -ErrorAction SilentlyContinue
try {
  # Quoted: Start-Process joins the list with spaces, so a path with a space
  # would otherwise split.
  Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $PSScriptRoot 'Stop-ServiceProcess.Elevated.ps1')`"", '-Out', "`"$out`"" | Out-Null
} catch { "elevation refused or failed: $_"; }
$deadline = (Get-Date).AddMinutes(4)
while (-not (Test-Path $out) -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 1 }
if (-not (Test-Path $out)) {
  'no result from the elevated helper (prompt not answered?). Stopping the session normally.'
  $stop = Invoke-GoService 'stop_session' -TimeoutMs 30000
  "stop: $($stop.response | ConvertTo-Json -Compress)"
} else {
  "helper: $(Get-Content $out -Raw)"
}

# 4. After.
$idle = Wait-GoState 'idle' 60
"service state: $($idle.state); restore: $($idle.restore | ConvertTo-Json -Compress)"
$wuAfter = Get-UpdatePause
"update pause back exactly: $($wuAfter -eq $wuBefore)"
if ($wuAfter -ne $wuBefore) { "  before: $wuBefore"; "  after:  $wuAfter" }
$prAfter = Get-Priorities
$diff = @($prBefore.Keys | Where-Object { $prAfter.ContainsKey($_) -and $prAfter[$_] -ne $prBefore[$_] } | ForEach-Object { "$($prBefore[$_]) -> $($prAfter[$_])" })
"processes alive before and after: $(@($prBefore.Keys | Where-Object { $prAfter.ContainsKey($_) }).Count); priority differs: $($diff.Count)"
$diff | ForEach-Object { "  $_" }
'--- service log (filtered)'
Get-Content $logPath | Select-Object -Skip $logStart | Where-Object { $_ -match 'session|recover|restor|start|stop|WARN|ERROR|network' -and $_ -notmatch 'journal record \d+: |: Applied|throttling|skipped' } | Select-Object -First 60
"end $(Get-Date -Format o)"
