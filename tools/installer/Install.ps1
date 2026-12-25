<#
.SYNOPSIS
  Installs or upgrades Game Optimizer from this package (GO-075).

.DESCRIPTION
  Run from the unpacked package folder. Asks for administrator rights if it
  does not have them; the elevated window stays open at the end so its
  messages can be read, and this script's exit code is the elevated one's.

  1. Copies the package into %ProgramFiles%\GameOptimizer\.staging, which
     only administrators can change, and checks every copied file against
     SHA256SUMS.txt. Everything after this runs from the checked copies, so
     nothing can be swapped between the check and its use.
  2. Refuses while a session is active or a game is running, because an
     upgrade stops the service and that restores the session (-Force to go
     ahead anyway). Games are the ones in the game list plus known games and
     anti-cheats.
  3. Closes the app if it runs from the install folder, so its file can be
     replaced. Closing it ends nothing else.
  4. Installs or upgrades the service with its own "install" command: it
     stops the old service, which restores any active session, copies itself
     to %ProgramFiles%\GameOptimizer, and starts again. Changes the journal
     still lists are restored by the new service at its start.
  5. Copies the app and the scripts to %ProgramFiles%\GameOptimizer, adds a
     Start menu entry for all users and an entry in Installed apps.
  6. Starts the app as the signed-in user, without administrator rights,
     unless -NoLaunch is given.

  It never turns on launch at startup and never starts an optimisation. User
  settings, the game list, logs and the recovery journal are kept across
  upgrades (docs/INSTALL.md).
#>
param(
  [switch]$NoLaunch,
  [switch]$Force,
  # Set by the script itself when it relaunches with administrator rights.
  [switch]$Elevated
)
$ErrorActionPreference = 'Stop'

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
  $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Elevated')
  if ($NoLaunch) { $argList += '-NoLaunch' }
  if ($Force) { $argList += '-Force' }
  $p = Start-Process powershell.exe -Verb RunAs -ArgumentList $argList -Wait -PassThru
  exit $p.ExitCode
}

$dir = Join-Path $env:ProgramFiles 'GameOptimizer'
$stage = Join-Path $dir '.staging'
function Close-Run([int]$code) {
  Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
  if ($Elevated) { [void](Read-Host 'Press Enter to close this window') }
  exit $code
}
trap {
  Write-Host "Install stopped: $_" -ForegroundColor Red
  Close-Run 1
}

# The service's session state, or $null when it does not answer.
function Get-SessionState {
  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'GameOptimizer.Service.v1',
    [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  try {
    try { $pipe.Connect(2000) } catch { return $null }
    $body = [Text.Encoding]::UTF8.GetBytes((@{ protocol_version = 10; request_id = 1; command = 'get_status' } | ConvertTo-Json -Compress))
    $pipe.Write([BitConverter]::GetBytes([uint32]$body.Length), 0, 4)
    $pipe.Write($body, 0, $body.Length)
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $deadline) {
      $frame = @()
      foreach ($n in 4, 0) {
        if ($n -eq 0) { $n = [BitConverter]::ToUInt32($frame[0], 0); if ($n -gt 65536) { return $null } }
        $buf = New-Object byte[] $n; $got = 0
        while ($got -lt $n) {
          $t = $pipe.ReadAsync($buf, $got, $n - $got)
          if (-not $t.Wait([int][math]::Max(0, ($deadline - (Get-Date)).TotalMilliseconds)) -or $t.Result -le 0) { return $null }
          $got += $t.Result
        }
        $frame += , $buf
      }
      $f = [Text.Encoding]::UTF8.GetString($frame[1]) | ConvertFrom-Json
      if ($f.kind -eq 'status') { return [string]$f.status.state }
    }
    return $null
  } finally { $pipe.Dispose() }
}

$app = 'game-optimizer.exe'
$svc = 'game-optimizer-service.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Game Optimizer.lnk'
$uninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GameOptimizer'

# 1. Files: copy to the admin-only staging folder, then check the copies.
if (-not (Test-Path (Join-Path $PSScriptRoot 'SHA256SUMS.txt'))) { throw 'SHA256SUMS.txt is missing: this is not a complete package.' }
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Get-ChildItem $PSScriptRoot -File | Copy-Item -Destination $stage
$src = $stage
foreach ($line in Get-Content (Join-Path $src 'SHA256SUMS.txt')) {
  if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') { continue }
  $file = Join-Path $src $Matches[2].Trim()
  if (-not (Test-Path $file)) { throw "Missing from the package: $($Matches[2])" }
  $hash = (Get-FileHash $file -Algorithm SHA256).Hash
  if ($hash -ne $Matches[1].ToUpper()) { throw "$($Matches[2]) does not match SHA256SUMS.txt. Download the package again." }
}
$version = (Get-Content (Join-Path $src 'VERSION.txt') -ErrorAction SilentlyContinue | Select-Object -First 1)
if (-not $version) { $version = '0.0.0' }
"Installing Game Optimizer $version to $dir"

# 2. No session and no game.
$names = @('FortniteClient.*', 'EasyAntiCheat.*', 'BEService', 'vgc', 'VALORANT.*', 'cs2', 'r5apex.*')
$profiles = Join-Path $env:ProgramData 'GameOptimizer\profiles.json'
if (Test-Path $profiles) {
  try {
    $listed = (Get-Content $profiles -Raw | ConvertFrom-Json).profiles.executables
    $names += @($listed | Where-Object { $_ } | ForEach-Object { [regex]::Escape(($_ -replace '\.exe$', '')) })
  } catch { "Note: the game list could not be read ($($_.Exception.Message)); only known games are checked." }
}
$pattern = '^(' + ($names -join '|') + ')$'
$games = Get-Process | Where-Object { $_.ProcessName -match $pattern }
$state = Get-SessionState
if (-not $Force) {
  if ($state -and $state -ne 'idle') { throw "An optimisation session is $state. Stop it first: an upgrade restores it. Use -Force to install anyway." }
  if ($games) { throw "A game or anti-cheat is running ($(($games.ProcessName | Sort-Object -Unique) -join ', ')). Close it first. Use -Force to install anyway." }
}

# 3. The app, if it runs from the install folder.
$running = @(Get-CimInstance Win32_Process -Filter "Name='$app'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase) })
foreach ($p in $running) {
  "Closing the app (process $($p.ProcessId)) so it can be replaced."
  Stop-Process -Id $p.ProcessId -Force
}
$hadApp = $running.Count -gt 0

# 4. The service, through its own installer.
& (Join-Path $src $svc) install
if ($LASTEXITCODE -ne 0) { throw "The service installer failed (exit code $LASTEXITCODE). Nothing else was changed." }

# 5. The app, the uninstaller, the Start menu entry, Installed apps.
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item (Join-Path $src $app) (Join-Path $dir $app) -Force
foreach ($f in 'Uninstall.ps1', 'Collect-Diagnostics.ps1') { Copy-Item (Join-Path $src $f) (Join-Path $dir $f) -Force }
foreach ($f in 'VERSION.txt', 'THIRD_PARTY_NOTICES.txt') { Copy-Item (Join-Path $src $f) (Join-Path $dir $f) -Force -ErrorAction SilentlyContinue }

$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($shortcut)
$lnk.TargetPath = Join-Path $dir $app
$lnk.WorkingDirectory = $dir
$lnk.Description = 'Game Optimizer'
$lnk.Save()

New-Item -Path $uninstallKey -Force | Out-Null
$size = [int]((Get-ChildItem $dir -File | Measure-Object Length -Sum).Sum / 1KB)
$props = @{
  DisplayName     = 'Game Optimizer'
  DisplayVersion  = $version
  Publisher       = 'Game Optimizer'
  InstallLocation = $dir
  DisplayIcon     = Join-Path $dir $app
  UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $dir 'Uninstall.ps1')`""
}
foreach ($k in $props.Keys) { Set-ItemProperty -Path $uninstallKey -Name $k -Value $props[$k] }
Set-ItemProperty -Path $uninstallKey -Name NoModify -Value 1 -Type DWord
Set-ItemProperty -Path $uninstallKey -Name NoRepair -Value 1 -Type DWord
Set-ItemProperty -Path $uninstallKey -Name EstimatedSize -Value $size -Type DWord

"Installed: service running, app in $dir, Start menu entry added."

# 6. Start the app as the signed-in user. explorer.exe hands the start to
# the existing desktop shell, so the app does not inherit administrator
# rights.
if (-not $NoLaunch) {
  Start-Process explorer.exe -ArgumentList "`"$(Join-Path $dir $app)`""
  if ($hadApp) { 'The app was restarted.' } else { 'The app was started; it lives in the notification area.' }
}
Close-Run 0
