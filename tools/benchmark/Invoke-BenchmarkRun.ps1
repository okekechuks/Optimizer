<#
.SYNOPSIS
  Captures one benchmark run of a game with PresentMon and records the
  conditions it ran under (GO-070).

.DESCRIPTION
  Start the game, get to the start of the scenario, then run this script and
  play the scenario for -Seconds. It writes three files to -OutDir, named
  <time>_<game>_<state>:
    .csv           PresentMon's frames
    .ping.csv      one ping per second to -PingTarget, when given
    .summary.json  the conditions and the results (Get-FrameSummary.ps1)

  Recorded with every run: the PC (maker, model, CPU, memory), each GPU with
  its driver version and date, the display resolution and refresh rate, the
  Windows build, the power source and battery level, the active power plan,
  the background load just before the run, Game Optimizer's state and
  modules, the PresentMon version and file hash, the game, the scenario and
  your notes.

  -State says whether Game Optimizer is meant to be on or off. The script
  checks it against the service: 'on' needs an active session, 'off' needs
  the service idle. It never starts or stops a session itself.

  Reads the game's frames through PresentMon's event tracing. Neither this
  script nor PresentMon injects into the game. The script reads only process
  names; it opens no handle on the game.

.EXAMPLE
  .\Invoke-BenchmarkRun.ps1 -Game r5apex_dx12.exe -Scenario 'Firing range, route A, 60 s' -State off -PingTarget 203.0.113.10
#>
param(
  [Parameter(Mandatory)][string]$Game,
  [Parameter(Mandatory)][string]$Scenario,
  [Parameter(Mandatory)][ValidateSet('on', 'off')][string]$State,
  [int]$Seconds = 60,
  [int]$Delay = 3,
  [string]$PingTarget,
  [string]$Notes = '',
  [switch]$TrackPcLatency,
  [string]$OutDir = (Join-Path $env:LOCALAPPDATA 'GameOptimizerBench'),
  [string]$PresentMon = (Join-Path $env:LOCALAPPDATA 'GameOptimizerTools\PresentMon-2.6.1\PresentMon-2.6.1-x64.exe')
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot '..\GameOptimizerPipe.psm1') -Force
Add-Type -AssemblyName System.Windows.Forms

if (-not (Test-Path $PresentMon)) { throw "PresentMon not found at $PresentMon. See docs/BENCHMARK.md." }
$sig = Get-AuthenticodeSignature $PresentMon
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Intel Corporation') {
  throw "PresentMon's signature is not a valid Intel signature ($($sig.Status)). Download it again."
}
$gameName = [IO.Path]::GetFileNameWithoutExtension($Game)
$gameFile = "$gameName.exe"
# Process names only: no handle is opened on the game.
$procs = @(Get-Process -Name $gameName -ErrorAction SilentlyContinue)
if ($procs.Count -eq 0) { throw "$gameFile is not running. Start the game first." }
# By id when there is one process: without administrator rights PresentMon may
# not be able to read the name of a game that anti-cheat protects.
$target = if ($procs.Count -eq 1) { '--process_id', $procs[0].Id } else { '--process_name', $gameFile }

# Game Optimizer's state must match the run's label.
$go = Get-GoStatus
if ($null -eq $go) { throw 'The Game Optimizer service does not answer. Is it installed and running?' }
if ($State -eq 'on' -and $go.state -ne 'active') { throw "State 'on' needs an active Game Optimizer session; the service is '$($go.state)'." }
if ($State -eq 'off' -and $go.state -ne 'idle') { throw "State 'off' needs Game Optimizer idle; the service is '$($go.state)'. Stop the session first." }

New-Item -ItemType Directory -Force $OutDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$base = Join-Path $OutDir "${stamp}_${gameName}_$State"

# --- conditions
$cs = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$power = [System.Windows.Forms.SystemInformation]::PowerStatus
$scheme = (powercfg /getactivescheme) -join ' '
$load = (Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples 3).CounterSamples | Measure-Object CookedValue -Average
$svcExe = 'C:\Program Files\GameOptimizer\game-optimizer-service.exe'
$conditions = [ordered]@{
  time            = (Get-Date).ToString('o')
  game            = $gameFile
  scenario        = $Scenario
  state           = $State
  notes           = $Notes
  seconds         = $Seconds
  pc              = [ordered]@{
    maker     = $cs.Manufacturer
    model     = $cs.Model
    cpu       = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
    memory_gb = [math]::Round($cs.TotalPhysicalMemory / 1GB, 1)
  }
  gpus            = @(Get-CimInstance Win32_VideoController | ForEach-Object {
      [ordered]@{
        name           = $_.Name
        driver_version = $_.DriverVersion
        driver_date    = if ($_.DriverDate) { $_.DriverDate.ToString('yyyy-MM-dd') } else { $null }
        resolution     = if ($_.CurrentHorizontalResolution) { "$($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" } else { $null }
        refresh_hz     = $_.CurrentRefreshRate
      }
    })
  windows         = "$($os.Caption) build $($os.BuildNumber)"
  power           = [ordered]@{
    source      = "$($power.PowerLineStatus)"
    battery_pct = [math]::Round($power.BatteryLifePercent * 100)
    plan        = ($scheme -replace '^.*:\s*', '').Trim()
  }
  background      = [ordered]@{
    cpu_pct_before  = [math]::Round($load.Average, 1)
    memory_used_pct = [math]::Round(100 * (1 - $os.FreePhysicalMemory / $os.TotalVisibleMemorySize), 1)
    processes       = @(Get-Process).Count
  }
  game_optimizer  = [ordered]@{
    service_state = $go.state
    session_id    = $go.session_id
    following     = if ($go.game) { $go.game.display_name } else { $null }
    modules       = @($go.modules | ForEach-Object { "$($_.module): $($_.outcome), changed $($_.changed), skipped $($_.skipped), failed $($_.failed)" })
    service_hash  = if (Test-Path $svcExe) { (Get-FileHash $svcExe -Algorithm SHA256).Hash } else { $null }
  }
  presentmon      = [ordered]@{
    file   = $PresentMon
    sha256 = (Get-FileHash $PresentMon -Algorithm SHA256).Hash
  }
}

# --- ping to the game server, one per second, in the background
$pingJob = $null
if ($PingTarget) {
  $pingJob = Start-Job -ArgumentList $PingTarget, ($Seconds + $Delay), "$base.ping.csv" -ScriptBlock {
    param($target, $count, $out)
    $p = New-Object System.Net.NetworkInformation.Ping
    $rows = for ($i = 0; $i -lt $count; $i++) {
      $t0 = Get-Date
      try { $r = $p.Send($target, 1000); $ok = $r.Status -eq 'Success'; $ms = if ($ok) { $r.RoundtripTime } else { $null } }
      catch { $ok = $false; $ms = $null }
      [pscustomobject]@{ time = $t0.ToString('o'); ok = $ok; rtt_ms = $ms }
      $left = 1000 - ((Get-Date) - $t0).TotalMilliseconds
      if ($left -gt 0) { Start-Sleep -Milliseconds $left }
    }
    $rows | Export-Csv $out -NoTypeInformation
  }
}

# --- temperatures about every 3 s: the thermal zone the app shows as "CPU temp"
# (ADR-040, not proven to be the CPU) and, when present, nvidia-smi for an
# NVIDIA GPU. Neither touches the game.
$tempJob = Start-Job -ArgumentList ($Seconds + $Delay), "$base.temps.csv" -ScriptBlock {
  param($seconds, $out)
  $smi = Join-Path $env:SystemRoot 'System32\nvidia-smi.exe'
  $end = (Get-Date).AddSeconds($seconds)
  $rows = while ((Get-Date) -lt $end) {
    $zone = $null; $gpu = $null
    try {
      $v = (Get-Counter '\Thermal Zone Information(*)\High Precision Temperature' -ErrorAction Stop).CounterSamples |
        Sort-Object CookedValue -Descending | Select-Object -First 1
      $c = $v.CookedValue / 10.0 - 273.15
      if ($c -ge -40 -and $c -le 125) { $zone = [math]::Round($c, 1) }
    } catch {}
    if (Test-Path $smi) {
      try { $g = (& $smi --query-gpu=temperature.gpu --format=csv,noheader,nounits 2>$null | Select-Object -First 1); if ($g -match '^\d+') { $gpu = [double]$g } } catch {}
    }
    [pscustomobject]@{ time = (Get-Date).ToString('o'); thermal_zone_c = $zone; nvidia_gpu_c = $gpu }
    Start-Sleep -Seconds 2
  }
  $rows | Export-Csv $out -NoTypeInformation
}

# --- capture
$pmArgs = $target + @('--timed', $Seconds, '--delay', $Delay, '--terminate_after_timed',
  '--no_console_stats', '--session_name', 'GameOptimizerBench', '--stop_existing_session', '--output_file', "$base.csv")
if ($TrackPcLatency) { $pmArgs += '--track_pc_latency' }
"Recording $gameFile for $Seconds s after $Delay s. Play the scenario now."
# PresentMon writes its warnings to stderr, which Windows PowerShell turns
# into errors under 'Stop'.
$ErrorActionPreference = 'Continue'
$pmOut = & $PresentMon @pmArgs 2>&1 | ForEach-Object { "$_" }
$ErrorActionPreference = 'Stop'
$pmOut | Where-Object { $_ -cmatch '^(Started|Stopped)|error|lost' } | ForEach-Object { "  $_" }
if (-not (Test-Path "$base.csv")) {
  if ($pmOut -match 'trace session: access denied') {
    throw "Windows refused PresentMon's trace session. Some anti-cheat does this while its game runs; do not work around it. See docs/BENCHMARK.md."
  }
  throw "PresentMon wrote no frames for $gameFile. Was the game in front and drawing?"
}

$ping = $null
if ($pingJob) {
  Wait-Job $pingJob -Timeout ($Seconds + 30) | Out-Null
  Receive-Job $pingJob -ErrorAction SilentlyContinue | Out-Null
  Remove-Job $pingJob -Force
  if (Test-Path "$base.ping.csv") {
    $pr = @(Import-Csv "$base.ping.csv")
    $ok = [double[]]@($pr | Where-Object { $_.ok -eq 'True' } | ForEach-Object { [double]$_.rtt_ms })
    $sorted = [double[]]($ok | Sort-Object)
    $jitter = $null
    if ($ok.Count -gt 1) { $jitter = [math]::Round((@(for ($i = 1; $i -lt $ok.Count; $i++) { [math]::Abs($ok[$i] - $ok[$i - 1]) }) | Measure-Object -Average).Average, 2) }
    $ping = [ordered]@{
      target    = $PingTarget
      sent      = $pr.Count
      loss_pct  = if ($pr.Count) { [math]::Round(100.0 * ($pr.Count - $ok.Count) / $pr.Count, 2) } else { $null }
      median_ms = if ($ok.Count) { $sorted[[int][math]::Floor(($ok.Count - 1) / 2)] } else { $null }
      p95_ms    = if ($ok.Count) { $sorted[[math]::Min([int][math]::Ceiling(0.95 * $ok.Count) - 1, $ok.Count - 1)] } else { $null }
      jitter_ms = $jitter
      note      = 'ICMP echo, not the game''s own UDP traffic: a separate measure (GO-072).'
    }
  }
}

$temps = $null
Wait-Job $tempJob -Timeout 30 | Out-Null
Remove-Job $tempJob -Force
if (Test-Path "$base.temps.csv") {
  $tr = @(Import-Csv "$base.temps.csv")
  $stat = {
    param($col)
    $v = [double[]]@($tr | Where-Object { $_.$col -ne '' } | ForEach-Object { [double]::Parse($_.$col, [Globalization.CultureInfo]::InvariantCulture) })
    if ($v.Count -eq 0) { return $null }
    $s = [double[]]($v | Sort-Object)
    [ordered]@{ samples = $v.Count; median_c = $s[[int][math]::Floor(($s.Count - 1) / 2)]; max_c = $s[-1] }
  }
  $temps = [ordered]@{
    thermal_zone = & $stat 'thermal_zone_c'
    nvidia_gpu   = & $stat 'nvidia_gpu_c'
    note         = 'thermal_zone is the reading the app labels CPU temp; it is not proven to be the CPU (ADR-040).'
  }
}

$summary = & (Join-Path $PSScriptRoot 'Get-FrameSummary.ps1') -CsvPath "$base.csv"
$lost = 0
foreach ($line in $pmOut) { if ($line -match "(\d+) ETW events were lost") { $lost += [int]$Matches[1] } }
$conditions.presentmon.etw_events_lost = $lost
$result = [ordered]@{ conditions = $conditions; frames = $summary; ping = $ping; temperatures = $temps }
$result | ConvertTo-Json -Depth 6 | Set-Content "$base.summary.json" -Encoding utf8
"{0}: {1} frames, {2} fps average, 1% low {3}, p99 {4} ms, {5} stutters" -f $State, $summary.frames, $summary.avg_fps, $summary.low_1pct_fps, $summary.p99_ms, $summary.stutters
"Saved $base.summary.json"
