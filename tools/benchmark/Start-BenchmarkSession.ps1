<#
.SYNOPSIS
  Runs the off and on protocol of docs/BENCHMARK.md from a hotkey, so you
  never leave the game (GO-072).

.DESCRIPTION
  Start this first, then the game. Go to the start of your route and press
  Ctrl+Alt+F9. A voice counts you in, the run is recorded, and the voice says
  when it is done. Go back to the start and press the keys again.

  Runs alternate off, on, off, on. The script starts and stops the Game
  Optimizer session itself between runs, with the app's default switches
  (throttle background apps, hold updates) and your keep-online list.
  -BlockInternet also turns on the network block in the "on" runs.

  It leaves the session stopped when it ends. It opens no handle on the game
  and hooks no keys: it asks Windows for one hotkey.

.EXAMPLE
  .\Start-BenchmarkSession.ps1 -Scenario 'Firing range, same route'
#>
param(
  [Parameter(Mandatory)][string]$Scenario,
  [string[]]$Game = @('r5apex_dx12.exe', 'r5apex.exe'),
  [int]$Pairs = 3,
  [int]$Seconds = 60,
  [switch]$BlockInternet,
  # More than 0: no hotkey, each run starts this many seconds after the last.
  [int]$AutoGap = 0,
  [int]$WaitMinutes = 60,
  [string]$OutDir = (Join-Path $env:LOCALAPPDATA 'GameOptimizerBench')
)
$ErrorActionPreference = 'Stop'
$pipeModule = Join-Path $PSScriptRoot '..\GameOptimizerPipe.psm1'
Add-Type -AssemblyName System.Speech
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class GoHotkey {
  [StructLayout(LayoutKind.Sequential)]
  struct Msg { public IntPtr hwnd; public uint message; public IntPtr wParam; public IntPtr lParam; public uint time; public int x; public int y; }
  [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint key);
  [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr hWnd, int id);
  [DllImport("user32.dll")] static extern bool PeekMessage(out Msg msg, IntPtr hWnd, uint min, uint max, uint remove);
  // Ctrl+Alt+F9. 1 pressed, 0 time ran out, -1 another program holds it.
  // Registered and read on one thread, and only while waiting.
  public static int Wait(int milliseconds) {
    if (!RegisterHotKey(IntPtr.Zero, 1, 0x0001 | 0x0002 | 0x4000, 0x78)) return -1;
    try {
      DateTime end = DateTime.UtcNow.AddMilliseconds(milliseconds);
      Msg m;
      while (DateTime.UtcNow < end) {
        if (PeekMessage(out m, IntPtr.Zero, 0x0312, 0x0312, 1)) return 1;
        Thread.Sleep(50);
      }
      return 0;
    } finally { UnregisterHotKey(IntPtr.Zero, 1); }
  }
}
'@

$voice = New-Object System.Speech.Synthesis.SpeechSynthesizer
$voice.Volume = 100
function Say([string]$Text) { Write-Host "$(Get-Date -Format HH:mm:ss) $Text"; $voice.Speak($Text) }

# The keep-online list the app would send.
$keep = @()
$settings = Join-Path $env:APPDATA 'GameOptimizer\ui-settings.json'
if (Test-Path $settings) { $keep = @((Get-Content $settings -Raw | ConvertFrom-Json).keep_online | Where-Object { $_ }) }

function Set-Session([bool]$On) {
  # Here, not at the top: the run script reloads the module with -Force, which
  # takes its functions away from this script.
  Import-Module $pipeModule
  $go = Get-GoStatus
  if ($null -eq $go) { throw 'The Game Optimizer service does not answer.' }
  if ($On) {
    if ($go.state -eq 'idle') {
      $options = @{
        throttle_background = $true; hold_updates = $true; block_network = [bool]$BlockInternet; keep_online = $keep
        high_performance_power = $false; disable_nagle = $false; wifi_max_performance = $false
        gpu_high_performance = $false; keep_disks_spinning = $false; trim_background_memory = $false
      }
      $null = Invoke-GoService @{ start_session = $options } -TimeoutMs 30000
    }
    if (-not (Wait-GoState 'active' 30)) { throw 'The session did not start.' }
  } elseif ($go.state -ne 'idle') {
    $null = Invoke-GoService 'stop_session' -TimeoutMs 30000
    if (-not (Wait-GoState 'idle' 60)) { throw 'The session did not stop.' }
  }
}

# Process names only: no handle is opened on the game.
function Get-RunningGame {
  foreach ($g in $Game) {
    $n = [IO.Path]::GetFileNameWithoutExtension($g)
    if (Get-Process -Name $n -ErrorAction SilentlyContinue) { return "$n.exe" }
  }
}

$plan = @(for ($i = 0; $i -lt $Pairs; $i++) { 'off'; 'on' })
$notes = 'Start-BenchmarkSession; on = throttle background apps and hold updates' + $(if ($BlockInternet) { ' and block the internet' } else { '' })
$run = Join-Path $PSScriptRoot 'Invoke-BenchmarkRun.ps1'

Write-Host "Waiting up to $WaitMinutes minutes for $($Game -join ' or ')."
$deadline = (Get-Date).AddMinutes($WaitMinutes)
while (-not (Get-RunningGame)) {
  if ((Get-Date) -gt $deadline) { throw 'The game did not start in time.' }
  Start-Sleep -Seconds 3
}

$done = 0
$failed = 0
try {
  while ($done -lt $plan.Count -and $failed -lt 2) {
    $state = $plan[$done]
    if (-not (Get-RunningGame)) { Say 'The game closed. Stopping the benchmark.'; break }
    Set-Session ($state -eq 'on')
    $ask = "Run $($done + 1) of $($plan.Count). Optimizer $state."
    if ($AutoGap -gt 0) {
      Say "$ask Starting in $AutoGap seconds."
      Start-Sleep -Seconds $AutoGap
    } else {
      Say "$ask Press control, alt, F 9 at the start of your route."
      $key = [GoHotkey]::Wait($WaitMinutes * 60000)
      if ($key -lt 0) { throw 'Another program holds Ctrl+Alt+F9. Run again with -AutoGap 20.' }
      if ($key -eq 0) { Say 'No key press. Stopping the benchmark.'; break }
      $voice.Speak('Get ready.')
    }
    $name = Get-RunningGame
    if (-not $name) { Say 'The game closed. Stopping the benchmark.'; break }
    # The game may have closed and ended the session while we waited.
    Set-Session ($state -eq 'on')
    try {
      & $run -Game $name -Scenario $Scenario -State $state -Seconds $Seconds -Notes $notes -TrackPcLatency -OutDir $OutDir | ForEach-Object {
        Write-Host $_
        # Printed as PresentMon starts, which records after 3 more seconds.
        if ($_ -like 'Recording *') { $null = $voice.SpeakAsync('Three. Two. One. Go.') }
      }
      $done++
      $failed = 0
      Say "Run $done done."
    } catch {
      $failed++
      Write-Host "Run failed: $($_.Exception.Message)"
      Say 'That run failed.'
    }
  }
} finally {
  Set-Session $false
}
Say "Benchmark finished, $done of $($plan.Count) runs. Optimizer is off."
if ($done -ge 2) { & (Join-Path $PSScriptRoot 'Compare-Benchmark.ps1') -Dir $OutDir }
