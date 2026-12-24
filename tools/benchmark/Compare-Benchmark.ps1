<#
.SYNOPSIS
  Compares benchmark runs with Game Optimizer off and on (GO-072).

.DESCRIPTION
  Reads every *.summary.json in -Dir written by Invoke-BenchmarkRun.ps1,
  groups them by game and scenario, and for each measure gives the median,
  the lowest and the highest run per state, and the difference of the
  medians.

  It says a difference is real only when the two states' ranges do not
  overlap, with at least -MinRuns runs on each side. Anything else reads
  "within run-to-run spread": a null result is reported as one, and no gain
  is claimed from a single run (TESTING_RELEASE.md section 5).

  It also lists the conditions that differ between runs (GPU driver, power
  source, power plan, display mode), because a difference there can explain
  a result by itself.

  Writes comparison.md next to the runs and returns the rows.
#>
param(
  [string]$Dir = (Join-Path $env:LOCALAPPDATA 'GameOptimizerBench'),
  [int]$MinRuns = 3
)
$ErrorActionPreference = 'Stop'

$runs = @(Get-ChildItem $Dir -Filter '*.summary.json' | ForEach-Object { Get-Content $_.FullName -Raw | ConvertFrom-Json })
if ($runs.Count -eq 0) { throw "No *.summary.json in $Dir." }

# Higher is better for fps; lower is better for times, stutters, latency and loss.
$measures = @(
  @{ name = 'avg_fps'; get = { param($r) $r.frames.avg_fps }; better = 'higher' },
  @{ name = 'low_1pct_fps'; get = { param($r) $r.frames.low_1pct_fps }; better = 'higher' },
  @{ name = 'low_01pct_fps'; get = { param($r) $r.frames.low_01pct_fps }; better = 'higher' },
  @{ name = 'p99_ms'; get = { param($r) $r.frames.p99_ms }; better = 'lower' },
  @{ name = 'stdev_ms'; get = { param($r) $r.frames.stdev_ms }; better = 'lower' },
  @{ name = 'stutters_per_min'; get = { param($r) if ($r.frames.seconds) { 60.0 * $r.frames.stutters / $r.frames.seconds } }; better = 'lower' },
  @{ name = 'dropped_per_min'; get = { param($r) if ($r.frames.seconds) { 60.0 * $r.frames.dropped / $r.frames.seconds } }; better = 'lower' },
  @{ name = 'input_to_photon_ms'; get = { param($r) $r.frames.input_to_photon.median_ms }; better = 'lower' },
  @{ name = 'pc_latency_ms'; get = { param($r) $r.frames.pc_latency.median_ms }; better = 'lower' },
  @{ name = 'ping_ms'; get = { param($r) $r.ping.median_ms }; better = 'lower' },
  @{ name = 'ping_jitter_ms'; get = { param($r) $r.ping.jitter_ms }; better = 'lower' },
  @{ name = 'ping_loss_pct'; get = { param($r) $r.ping.loss_pct }; better = 'lower' },
  @{ name = 'thermal_zone_median_c'; get = { param($r) $r.temperatures.thermal_zone.median_c }; better = 'lower' },
  @{ name = 'nvidia_gpu_max_c'; get = { param($r) $r.temperatures.nvidia_gpu.max_c }; better = 'lower' }
)

function Get-Median([double[]]$v) {
  $s = [double[]]($v | Sort-Object); $n = $s.Count
  if ($n -eq 0) { return $null }
  if ($n % 2) { return $s[($n - 1) / 2] }
  return ($s[$n / 2 - 1] + $s[$n / 2]) / 2
}

$rows = New-Object System.Collections.ArrayList
$md = New-Object System.Text.StringBuilder
[void]$md.AppendLine('# Game Optimizer off and on')
[void]$md.AppendLine('')
foreach ($group in ($runs | Group-Object { "$($_.conditions.game) | $($_.conditions.scenario)" })) {
  $off = @($group.Group | Where-Object { $_.conditions.state -eq 'off' })
  $on = @($group.Group | Where-Object { $_.conditions.state -eq 'on' })
  [void]$md.AppendLine("## $($group.Name)")
  [void]$md.AppendLine('')
  [void]$md.AppendLine("Runs: $($off.Count) off, $($on.Count) on.")
  if ($off.Count -lt $MinRuns -or $on.Count -lt $MinRuns) {
    [void]$md.AppendLine("Fewer than $MinRuns runs on a side: no difference is called real.")
  }
  # Conditions that differ between runs.
  $cond = @{
    'GPU drivers'  = { param($r) ($r.conditions.gpus | ForEach-Object { "$($_.name) $($_.driver_version)" }) -join ', ' }
    'power source' = { param($r) $r.conditions.power.source }
    'power plan'   = { param($r) $r.conditions.power.plan }
    'display mode' = { param($r) ($r.conditions.gpus | Where-Object { $_.resolution } | ForEach-Object { "$($_.resolution) @ $($_.refresh_hz) Hz" }) -join ', ' }
  }
  foreach ($k in $cond.Keys) {
    $values = @($group.Group | ForEach-Object { & $cond[$k] $_ } | Sort-Object -Unique)
    if ($values.Count -gt 1) { [void]$md.AppendLine("Warning: the $k differs between runs: $($values -join ' / ').") }
  }
  $lossy = @($group.Group | Where-Object { $_.conditions.presentmon.etw_events_lost -gt 0 })
  if ($lossy.Count) {
    [void]$md.AppendLine("Warning: PresentMon lost events in $($lossy.Count) run(s), so frames may be missing: $(($lossy | ForEach-Object { "$($_.conditions.time) ($($_.conditions.presentmon.etw_events_lost))" }) -join ', ').")
  }
  [void]$md.AppendLine('')
  [void]$md.AppendLine('| Measure | Off median (range) | On median (range) | On minus off | Verdict |')
  [void]$md.AppendLine('|---|---|---|---|---|')
  foreach ($m in $measures) {
    $a = [double[]]@($off | ForEach-Object { & $m.get $_ } | Where-Object { $null -ne $_ })
    $b = [double[]]@($on | ForEach-Object { & $m.get $_ } | Where-Object { $null -ne $_ })
    if ($a.Count -eq 0 -and $b.Count -eq 0) { continue }
    $ma = Get-Median $a; $mb = Get-Median $b
    $verdict = 'not enough runs'
    $diff = $null
    if ($a.Count -gt 0 -and $b.Count -gt 0) {
      $diff = $mb - $ma
      $aMin = ($a | Measure-Object -Minimum).Minimum; $aMax = ($a | Measure-Object -Maximum).Maximum
      $bMin = ($b | Measure-Object -Minimum).Minimum; $bMax = ($b | Measure-Object -Maximum).Maximum
      if ($a.Count -ge $MinRuns -and $b.Count -ge $MinRuns) {
        $separate = ($bMin -gt $aMax) -or ($bMax -lt $aMin)
        if (-not $separate) { $verdict = 'within run-to-run spread' }
        elseif (($diff -gt 0) -eq ($m.better -eq 'higher')) { $verdict = 'better with Game Optimizer' }
        else { $verdict = 'worse with Game Optimizer' }
      }
    }
    $fmt = { param($med, $v) if ($v.Count -eq 0) { 'n/a' } else { '{0:N2} ({1:N2} to {2:N2})' -f $med, ($v | Measure-Object -Minimum).Minimum, ($v | Measure-Object -Maximum).Maximum } }
    $pct = if ($null -ne $diff -and $ma) { ' ({0:+0.0;-0.0;0}%)' -f (100.0 * $diff / $ma) } else { '' }
    $diffText = if ($null -ne $diff) { '{0:+0.00;-0.00;0}{1}' -f $diff, $pct } else { 'n/a' }
    [void]$md.AppendLine("| $($m.name) | $(& $fmt $ma $a) | $(& $fmt $mb $b) | $diffText | $verdict |")
    [void]$rows.Add([pscustomobject]@{ group = $group.Name; measure = $m.name; off_runs = $a.Count; on_runs = $b.Count; off_median = $ma; on_median = $mb; difference = $diff; verdict = $verdict })
  }
  [void]$md.AppendLine('')
}
[void]$md.AppendLine('Ping is ICMP echo to the address given, not the game''s own UDP traffic, and is a separate measure.')
$md.ToString() | Set-Content (Join-Path $Dir 'comparison.md') -Encoding utf8
$rows
