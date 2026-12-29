<#
.SYNOPSIS
  Measures the CPU and memory of the Game Optimizer service and app (GO-071).

.DESCRIPTION
  Runs up to three phases of -Seconds each and prints one row per process and
  phase:
    A  service idle, app window open
    B  service idle, app hidden in the tray (the script closes the window,
       which hides it, as the X button does)
    C  a session with the background throttle and the update hold, app hidden.
       Only with -RunSession: it changes the system for the length of the
       phase (EcoQoS and lower priority on background apps, Windows Update
       paused, app updaters cut off the internet), then stops the session and
       prints what was put back and the Windows Update pause values before,
       during and after.

  Reads only the performance counters of the product's own two processes and,
  for the app, its CPU cycle count. Opens no handle on any other process and
  needs no administrator rights.

  Two clocks are reported, because they disagree for timer-driven work:
    cpu_core_mean  "% Processor Time" averaged over 2 s samples, in percent of
                   one logical core. Windows charges a whole 15.6 ms clock tick
                   to the thread running when the tick fires, so work that
                   wakes on a timer and ends before the next tick is often not
                   counted. One sample reads either 0 or about 0.78.
    app_cycle_ms   the app's CPU cycles over the phase, at the nominal clock
                   from the registry. Exact. Not available for the service,
                   which runs as SYSTEM, without administrator rights.

.EXAMPLE
  .\tools\measure-overhead.ps1 -Seconds 60
  .\tools\measure-overhead.ps1 -Seconds 60 -RunSession -OutDir $env:TEMP\overhead
#>
param(
  [int]$Seconds = 60,
  [switch]$RunSession,
  [string]$AppPath = "$env:LOCALAPPDATA\cargo-target\booster\release\game-optimizer.exe",
  [string]$OutDir = (Join-Path $env:TEMP 'game-optimizer-overhead'),
  [int]$ProtocolVersion = 14
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'GameOptimizerPipe.psm1') -Force
if (Test-GameRunning) { throw 'A game or anti-cheat is running. Measure with no game running.' }

New-Item -ItemType Directory -Force $OutDir | Out-Null
$raw = Join-Path $OutDir 'overhead_raw.csv'
Remove-Item $raw -ErrorAction SilentlyContinue

Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class GoMeasure {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  // The app's main window, found by its title. Not Process.MainWindowHandle:
  // while the main window is hidden that can name winit's own helper window,
  // and closing that window breaks the app's event loop.
  public static IntPtr MainWindow(uint pid, string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != pid) return true;
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      if (t.ToString() == title) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint a, bool i, uint pid);
  [DllImport("kernel32.dll")] public static extern bool QueryProcessCycleTime(IntPtr h, out ulong c);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
}
"@

# --- measurement
$cores = [Environment]::ProcessorCount
$mhz = (Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0').'~MHz'
$names = 'game-optimizer-service', 'game-optimizer'
$counters = @(foreach ($n in $names) {
    foreach ($c in '% Processor Time', 'Working Set - Private', 'Working Set', 'Private Bytes', 'Thread Count', 'Handle Count') { "\Process($n)\$c" }
  }) + '\Processor(_Total)\% Processor Time'
$results = New-Object System.Collections.ArrayList

function Get-AppCycles([int]$appId) {
  $h = [GoMeasure]::OpenProcess(0x1000, $false, [uint32]$appId)  # PROCESS_QUERY_LIMITED_INFORMATION
  if ($h -eq [IntPtr]::Zero) { return $null }
  try { $c = [uint64]0; if ([GoMeasure]::QueryProcessCycleTime($h, [ref]$c)) { return $c } else { return $null } }
  finally { [GoMeasure]::CloseHandle($h) | Out-Null }
}

function Measure-Phase([string]$label, [int]$appId) {
  $c0 = Get-AppCycles $appId; $w0 = Get-Date
  $sets = Get-Counter -Counter $counters -SampleInterval 2 -MaxSamples ([int]($Seconds / 2)) -ErrorAction SilentlyContinue
  $c1 = Get-AppCycles $appId; $elapsed = ((Get-Date) - $w0).TotalSeconds
  $rows = foreach ($set in $sets) {
    foreach ($v in $set.CounterSamples) {
      [pscustomobject]@{ phase = $label; time = $set.Timestamp; path = $v.Path; value = $v.CookedValue }
    }
  }
  $rows | Export-Csv $raw -Append -NoTypeInformation
  foreach ($n in $names) {
    $get = { param($c) @($rows | Where-Object { $_.path -like "*\process($n)\$c" } | ForEach-Object value) }
    $cpu = & $get '% processor time'
    if ($cpu.Count -eq 0) { continue }
    $cycleMs = $null
    if ($n -eq 'game-optimizer' -and $null -ne $c0 -and $null -ne $c1) { $cycleMs = [math]::Round(($c1 - $c0) / ($mhz * 1000.0), 1) }
    [void]$results.Add([pscustomobject]@{
        phase            = $label
        process          = $n
        samples          = $cpu.Count
        cpu_core_mean    = [math]::Round(($cpu | Measure-Object -Average).Average, 3)
        app_cycle_ms     = $cycleMs
        app_cycle_core   = if ($null -ne $cycleMs) { [math]::Round($cycleMs / ($elapsed * 10), 4) } else { $null }
        ws_mb_max        = [math]::Round(((& $get 'working set') | Measure-Object -Maximum).Maximum / 1MB, 1)
        private_ws_mb    = [math]::Round(((& $get 'working set - private') | Measure-Object -Maximum).Maximum / 1MB, 1)
        private_bytes_mb = [math]::Round(((& $get 'private bytes') | Measure-Object -Maximum).Maximum / 1MB, 1)
        threads_max      = ((& $get 'thread count') | Measure-Object -Maximum).Maximum
        handles_max      = ((& $get 'handle count') | Measure-Object -Maximum).Maximum
      })
  }
  $sys = @($rows | Where-Object { $_.path -like '*processor(_total)*' } | ForEach-Object value)
  '{0}: {1:N0} s, whole-PC CPU mean {2:N1}%' -f $label, $elapsed, ($sys | Measure-Object -Average).Average
}

function Get-UpdatePause {
  $p = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings' -ErrorAction SilentlyContinue
  if (-not $p) { return '(none)' }
  ($p.PSObject.Properties | Where-Object { $_.Name -like 'Pause*' } | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join '; '
}

"PC: $cores logical cores, nominal $mhz MHz. Start: $(Get-Date -Format o)"
$status = (Invoke-GoService 'get_status' -TimeoutMs 5000 -ProtocolVersion $ProtocolVersion).status
if (-not $status -or $status.state -ne 'idle') { throw "The service must be idle to start (it is '$($status.state)')." }

if (-not (Get-Process game-optimizer -ErrorAction SilentlyContinue)) {
  Start-Process $AppPath -ArgumentList '--minimized'
  Start-Sleep -Seconds 10
}
$app = Get-Process game-optimizer | Select-Object -First 1
$window = [GoMeasure]::MainWindow([uint32]$app.Id, 'Game Optimizer')
if ($window -ne [IntPtr]::Zero -and [GoMeasure]::IsWindowVisible($window)) {
  Measure-Phase 'A idle, window open' $app.Id
  [GoMeasure]::PostMessage($window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null  # WM_CLOSE hides to the tray
  Start-Sleep -Seconds 5
  if ([GoMeasure]::IsWindowVisible($window)) { throw 'The window did not hide.' }
} else {
  'A skipped: the app window is not open (start the app with its window shown to measure it).'
}
Measure-Phase 'B idle, window hidden' $app.Id

if ($RunSession) {
  "Update pause before: $(Get-UpdatePause)"
  $start = Invoke-GoService @{ start_session = @{ throttle_background = $true; high_performance_power = $false; block_network = $false; keep_online = @(); hold_updates = $true; disable_nagle = $false; wifi_max_performance = $false; gpu_high_performance = $false; keep_disks_spinning = $false; trim_background_memory = $false } } -TimeoutMs 20000 -ProtocolVersion $ProtocolVersion
  "Start: $($start.response | ConvertTo-Json -Compress)"
  try {
    # Inside the try, so a session that is slow to start is still stopped.
    if (-not (Wait-GoState 'active' 30)) { throw 'The session did not become active.' }
    Measure-Phase 'C session active, window hidden' $app.Id
    "Update pause during: $(Get-UpdatePause)"
  } finally {
    $stop = Invoke-GoService 'stop_session' -TimeoutMs 30000 -ProtocolVersion $ProtocolVersion
    "Stop: $($stop.response | ConvertTo-Json -Compress)"
    $idle = Wait-GoState 'idle' 60
    "Restore: $($idle.restore | ConvertTo-Json -Compress)"
    "Update pause after: $(Get-UpdatePause)"
  }
}

$results | Format-Table -AutoSize | Out-String -Width 250
$results | ConvertTo-Json | Set-Content (Join-Path $OutDir 'overhead_results.json') -Encoding utf8
"Raw samples: $raw. End: $(Get-Date -Format o)"
