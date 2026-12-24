<#
.SYNOPSIS
  Summarises one PresentMon 2.x CSV capture (GO-070).

.DESCRIPTION
  Uses the swap chain with the most frames, which is the game's own; other
  swap chains of the process (an overlay, a launcher window) are counted and
  named but not mixed in.

  Definitions, so every run is computed the same way:
    frame time       MsBetweenPresents: the time from one present to the next.
    avg_fps          frames / total frame time.
    low_1pct_fps     1000 / the mean of the slowest 1% of frame times. Only
                     with at least 1000 frames, so the slowest 1% holds at
                     least 10 frames; otherwise null.
    low_01pct_fps    the same for the slowest 0.1%, with at least 10000
                     frames; otherwise null.
    p50..p999_ms     frame-time percentiles, nearest rank.
    stutters         frames longer than twice the median frame time.
    dropped          presents never displayed (MsUntilDisplayed is NA).
    displayed_fps    displayed frames / the time between their display
                     changes (MsBetweenDisplayChange).
    input_to_photon  MsAllInputToPhotonLatency: PresentMon's time from an
                     input event the OS saw to the frame showing it. Measured
                     from OS events, not a hardware click-to-photon test, and
                     only present for frames that followed an input.
    pc_latency       MsPCLatency, only with -TrackPcLatency and a game that
                     sends PC Latency (Reflex) events.

.EXAMPLE
  .\Get-FrameSummary.ps1 -CsvPath run.csv | ConvertTo-Json
#>
param(
  [Parameter(Mandatory)][string]$CsvPath
)
$ErrorActionPreference = 'Stop'

function ConvertTo-Number($v) {
  if ($null -eq $v -or $v -eq '' -or $v -eq 'NA') { return $null }
  return [double]::Parse($v, [Globalization.CultureInfo]::InvariantCulture)
}

# Nearest-rank percentile of an ascending array.
function Get-Percentile([double[]]$sorted, [double]$p) {
  if ($sorted.Count -eq 0) { return $null }
  $rank = [math]::Ceiling($p / 100.0 * $sorted.Count)
  $i = [math]::Min([math]::Max([int]$rank - 1, 0), $sorted.Count - 1)
  return $sorted[$i]
}

function Get-Median([double[]]$values) {
  if ($values.Count -eq 0) { return $null }
  $s = [double[]]($values | Sort-Object)
  return Get-Percentile $s 50
}

function Get-SlowestMeanFps([double[]]$sortedDesc, [double]$fraction, [int]$minFrames) {
  if ($sortedDesc.Count -lt $minFrames) { return $null }
  $n = [math]::Max([int][math]::Floor($sortedDesc.Count * $fraction), 1)
  $mean = ($sortedDesc[0..($n - 1)] | Measure-Object -Average).Average
  return [math]::Round(1000.0 / $mean, 2)
}

function Get-LatencySummary($rows, [string]$column) {
  if ($rows.Count -eq 0 -or -not ($rows[0].PSObject.Properties.Name -contains $column)) { return $null }
  $v = [double[]]@($rows | ForEach-Object { ConvertTo-Number $_.$column } | Where-Object { $null -ne $_ })
  if ($v.Count -eq 0) { return $null }
  $s = [double[]]($v | Sort-Object)
  return [pscustomobject]@{
    frames    = $v.Count
    median_ms = [math]::Round((Get-Percentile $s 50), 2)
    p95_ms    = [math]::Round((Get-Percentile $s 95), 2)
  }
}

$all = @(Import-Csv $CsvPath)
if ($all.Count -eq 0) { throw "No frames in $CsvPath. Was the game drawing, and was its file name right?" }

# The game's swap chain is the one with the most frames.
$chains = $all | Group-Object Application, ProcessID, SwapChainAddress | Sort-Object Count -Descending
$main = @($chains[0].Group)
$others = @($chains | Select-Object -Skip 1 | ForEach-Object { "$($_.Name) ($($_.Count) frames)" })

$ft = [double[]]@($main | ForEach-Object { ConvertTo-Number $_.MsBetweenPresents } | Where-Object { $null -ne $_ -and $_ -gt 0 })
if ($ft.Count -eq 0) { throw "No frame times in $CsvPath." }
$asc = [double[]]($ft | Sort-Object)
$desc = [double[]]($ft | Sort-Object -Descending)
$total = ($ft | Measure-Object -Sum).Sum
$median = Get-Percentile $asc 50

$disp = [double[]]@($main | ForEach-Object { ConvertTo-Number $_.MsBetweenDisplayChange } | Where-Object { $null -ne $_ -and $_ -gt 0 })
$dropped = 0
if ($main[0].PSObject.Properties.Name -contains 'MsUntilDisplayed') {
  $dropped = @($main | Where-Object { $_.MsUntilDisplayed -eq 'NA' }).Count
}

[pscustomobject]@{
  csv               = (Resolve-Path $CsvPath).Path
  application       = $main[0].Application
  present_runtime   = $main[0].PresentRuntime
  present_mode      = ($main | Group-Object PresentMode | Sort-Object Count -Descending | Select-Object -First 1).Name
  other_swap_chains = $others
  frames            = $ft.Count
  seconds           = [math]::Round($total / 1000.0, 2)
  avg_fps           = [math]::Round($ft.Count / ($total / 1000.0), 2)
  low_1pct_fps      = Get-SlowestMeanFps $desc 0.01 1000
  low_01pct_fps     = Get-SlowestMeanFps $desc 0.001 10000
  p50_ms            = [math]::Round($median, 3)
  p90_ms            = [math]::Round((Get-Percentile $asc 90), 3)
  p95_ms            = [math]::Round((Get-Percentile $asc 95), 3)
  p99_ms            = [math]::Round((Get-Percentile $asc 99), 3)
  p999_ms           = [math]::Round((Get-Percentile $asc 99.9), 3)
  max_ms            = [math]::Round($desc[0], 3)
  stdev_ms          = [math]::Round([math]::Sqrt((($ft | ForEach-Object { ($_ - $total / $ft.Count) * ($_ - $total / $ft.Count) }) | Measure-Object -Sum).Sum / $ft.Count), 3)
  stutters          = @($ft | Where-Object { $_ -gt 2 * $median }).Count
  dropped           = $dropped
  displayed_fps     = if ($disp.Count -gt 0) { [math]::Round($disp.Count / (($disp | Measure-Object -Sum).Sum / 1000.0), 2) } else { $null }
  cpu_busy_ms_p50   = Get-Median ([double[]]@($main | ForEach-Object { ConvertTo-Number $_.MsCPUBusy } | Where-Object { $null -ne $_ }))
  gpu_busy_ms_p50   = Get-Median ([double[]]@($main | ForEach-Object { ConvertTo-Number $_.MsGPUBusy } | Where-Object { $null -ne $_ }))
  input_to_photon   = Get-LatencySummary $main 'MsAllInputToPhotonLatency'
  click_to_photon   = Get-LatencySummary $main 'MsClickToPhotonLatency'
  pc_latency        = Get-LatencySummary $main 'MsPCLatency'
}
