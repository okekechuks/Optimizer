<#
.SYNOPSIS
  Self-test of the benchmark scripts with made-up captures whose answers are
  known (GO-070). Needs no game, no PresentMon and no service.
  Exit code 0 when every check passes.
#>
$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) ("go-bench-test-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $dir | Out-Null
$failed = 0
function Assert-Equal($name, $actual, $expected) {
  if ("$actual" -ne "$expected") { Write-Host "FAIL $name : expected '$expected', got '$actual'"; $script:failed++ }
  else { Write-Host "ok   $name = $actual" }
}

try {
  # 1. Frame summary. 2000 frames of the game: 1980 at 10 ms and 20 at 30 ms;
  # 5 never displayed; every 100th frame followed an input with 25 ms
  # input-to-photon. An overlay swap chain with 10 frames must be left out.
  $rows = New-Object System.Collections.ArrayList
  for ($i = 0; $i -lt 2000; $i++) {
    $ms = if ($i % 100 -eq 50) { 30 } else { 10 }
    [void]$rows.Add([pscustomobject]@{
        Application = 'game.exe'; ProcessID = 42; SwapChainAddress = '0x1'; PresentRuntime = 'DXGI'
        PresentMode = 'Hardware: Independent Flip'; MsBetweenPresents = $ms
        MsBetweenDisplayChange = $(if ($i -lt 5) { 'NA' } else { $ms }); MsUntilDisplayed = $(if ($i -lt 5) { 'NA' } else { '5' })
        MsCPUBusy = 4; MsGPUBusy = 6; MsAllInputToPhotonLatency = $(if ($i % 100 -eq 0) { 25 } else { 'NA' })
      })
  }
  for ($i = 0; $i -lt 10; $i++) {
    [void]$rows.Add([pscustomobject]@{
        Application = 'game.exe'; ProcessID = 42; SwapChainAddress = '0x2'; PresentRuntime = 'DXGI'
        PresentMode = 'Composed: Flip'; MsBetweenPresents = 100; MsBetweenDisplayChange = 100; MsUntilDisplayed = '5'
        MsCPUBusy = 1; MsGPUBusy = 1; MsAllInputToPhotonLatency = 'NA'
      })
  }
  $csv = Join-Path $dir 'frames.csv'
  $rows | Export-Csv $csv -NoTypeInformation
  $s = & (Join-Path $PSScriptRoot 'Get-FrameSummary.ps1') -CsvPath $csv
  Assert-Equal 'frames' $s.frames 2000
  Assert-Equal 'seconds' $s.seconds 20.4
  Assert-Equal 'avg_fps' $s.avg_fps 98.04
  Assert-Equal 'low_1pct_fps (slowest 20 frames, all 30 ms)' $s.low_1pct_fps 33.33
  Assert-Equal 'low_01pct_fps (needs 10000 frames)' $s.low_01pct_fps ''
  Assert-Equal 'p50_ms' $s.p50_ms 10
  Assert-Equal 'p99_ms (rank 1980 of 2000)' $s.p99_ms 10
  Assert-Equal 'p999_ms (rank 1998 of 2000)' $s.p999_ms 30
  Assert-Equal 'stutters' $s.stutters 20
  Assert-Equal 'dropped' $s.dropped 5
  Assert-Equal 'other swap chains' @($s.other_swap_chains).Count 1
  Assert-Equal 'present_mode' $s.present_mode 'Hardware: Independent Flip'
  Assert-Equal 'input_to_photon frames' $s.input_to_photon.frames 20
  Assert-Equal 'input_to_photon median' $s.input_to_photon.median_ms 25
  Assert-Equal 'pc_latency without the column' $s.pc_latency ''

  # 2. Comparison. Average fps: off 100, 101, 102 and on 110, 111, 112, which
  # do not overlap. p99: off 10, 11, 12 and on 10.5, 11.5, 12.5, which do.
  # A second scenario with 2 runs a side is not enough.
  $n = 0
  function New-Run($scenario, $state, $fps, $p99) {
    $script:n++
    $o = [ordered]@{
      conditions = [ordered]@{ game = 'game.exe'; scenario = $scenario; state = $state; power = @{ source = 'Online'; plan = 'Balanced' }; gpus = @(@{ name = 'GPU'; driver_version = '1'; resolution = '1920x1080'; refresh_hz = 144 }) }
      frames     = [ordered]@{ avg_fps = $fps; low_1pct_fps = $fps / 2; p99_ms = $p99; stdev_ms = 1; seconds = 60; stutters = 6; dropped = 0 }
      ping       = $null
    }
    $o | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $dir "run$($script:n).summary.json") -Encoding utf8
  }
  foreach ($k in 0..2) { New-Run 'A' 'off' (100 + $k) (10 + $k); New-Run 'A' 'on' (110 + $k) (10.5 + $k) }
  foreach ($k in 0..1) { New-Run 'B' 'off' 100 10; New-Run 'B' 'on' 120 10 }
  $cmp = & (Join-Path $PSScriptRoot 'Compare-Benchmark.ps1') -Dir $dir
  $get = { param($g, $m) ($cmp | Where-Object { $_.group -eq "game.exe | $g" -and $_.measure -eq $m }) }
  Assert-Equal 'A avg_fps verdict' (& $get 'A' 'avg_fps').verdict 'better with Game Optimizer'
  Assert-Equal 'A avg_fps difference' (& $get 'A' 'avg_fps').difference 10
  Assert-Equal 'A p99 verdict' (& $get 'A' 'p99_ms').verdict 'within run-to-run spread'
  Assert-Equal 'A stutters_per_min' (& $get 'A' 'stutters_per_min').off_median 6
  Assert-Equal 'B avg_fps verdict (2 runs a side)' (& $get 'B' 'avg_fps').verdict 'not enough runs'
  Assert-Equal 'comparison.md written' (Test-Path (Join-Path $dir 'comparison.md')) True
} finally {
  Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { Write-Host "$failed check(s) failed"; exit 1 }
Write-Host 'All checks passed'
exit 0
