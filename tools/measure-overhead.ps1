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
  [int]$ProtocolVersion = 10
)
$ErrorActionPreference = 'Stop'

$games = 'FortniteClient|EasyAntiCheat|VALORANT|^cs2$|r5apex'
if (Get-Process | Where-Object { $_.ProcessName -match $games }) {
  throw 'A game or anti-cheat is running. Measure with no game running.'
}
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

# --- service pipe: 4-byte little-endian length, then UTF-8 JSON. One fresh
# connection per request, so a timed-out read never swallows a later frame.
function Read-Exact($pipe, [int]$n, [int]$ms) {
  $buf = New-Object byte[] $n; $got = 0
  while ($got -lt $n) {
    $t = $pipe.ReadAsync($buf, $got, $n - $got)
    if (-not $t.Wait($ms) -or $t.Result -le 0) { return $null }
    $got += $t.Result
  }
  return , $buf
}
function Read-Frame($pipe, [int]$ms) {
  $len = Read-Exact $pipe 4 $ms
  if ($null -eq $len) { return $null }
  $body = Read-Exact $pipe ([int][BitConverter]::ToUInt32($len, 0)) $ms
  if ($null -eq $body) { return $null }
  return ([Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json)
}
$script:requestId = [int](Get-Random -Minimum 100000 -Maximum 900000)
function Invoke-Service($command, [int]$ms = 15000) {
  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'GameOptimizer.Service.v1',
    [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  try {
    $pipe.Connect(3000)
    $script:requestId++
    $id = $script:requestId
    $body = [Text.Encoding]::UTF8.GetBytes((@{ protocol_version = $ProtocolVersion; request_id = $id; command = $command } | ConvertTo-Json -Depth 10 -Compress))
    $pipe.Write([BitConverter]::GetBytes([uint32]$body.Length), 0, 4); $pipe.Write($body, 0, $body.Length); $pipe.Flush()
    $status = $null; $deadline = (Get-Date).AddMilliseconds($ms)
    while ((Get-Date) -lt $deadline) {
      $f = Read-Frame $pipe 2000
      if ($null -eq $f) { continue }
      if ($f.kind -eq 'status') { $status = $f.status }
      if ($f.kind -eq 'response' -and $f.request_id -eq $id) { return @{ response = $f.outcome; status = $status } }
    }
    return @{ response = $null; status = $status }
  } finally { $pipe.Dispose() }
}
function Wait-State([string]$state, [int]$seconds) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    $r = Invoke-Service 'get_status' 5000
    if ($r.status -and $r.status.state -eq $state) { return $r.status }
    Start-Sleep -Milliseconds 500
  }
  return $null
}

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
$status = (Invoke-Service 'get_status' 5000).status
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
  $start = Invoke-Service @{ start_session = @{ throttle_background = $true; high_performance_power = $false; block_network = $false; keep_online = @(); hold_updates = $true } } 20000
  "Start: $($start.response | ConvertTo-Json -Compress)"
  if (-not (Wait-State 'active' 30)) { throw 'The session did not become active.' }
  try {
    Measure-Phase 'C session active, window hidden' $app.Id
    "Update pause during: $(Get-UpdatePause)"
  } finally {
    $stop = Invoke-Service 'stop_session' 30000
    "Stop: $($stop.response | ConvertTo-Json -Compress)"
    $idle = Wait-State 'idle' 60
    "Restore: $($idle.restore | ConvertTo-Json -Compress)"
    "Update pause after: $(Get-UpdatePause)"
  }
}

$results | Format-Table -AutoSize | Out-String -Width 250
$results | ConvertTo-Json | Set-Content (Join-Path $OutDir 'overhead_results.json') -Encoding utf8
"Raw samples: $raw. End: $(Get-Date -Format o)"
