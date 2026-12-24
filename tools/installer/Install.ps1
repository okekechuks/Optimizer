<#
.SYNOPSIS
  Installs or upgrades Game Optimizer from this package (GO-075).

.DESCRIPTION
  Run from the unpacked package folder. Asks for administrator rights if it
  does not have them.

  1. Checks every file against SHA256SUMS.txt.
  2. Refuses while a game is running, because an upgrade stops the service
     and that restores an active session (-Force to go ahead anyway).
  3. Closes the app if it runs from the install folder, so its file can be
     replaced. Closing it ends nothing else; the service keeps any session
     until step 4 stops it.
  4. Installs or upgrades the service with its own "install" command: it
     stops the old service, which restores any active session, copies itself
     to %ProgramFiles%\GameOptimizer, and starts again. Changes the journal
     still lists are restored by the new service at its start.
  5. Copies the app and Uninstall.ps1 to %ProgramFiles%\GameOptimizer, adds
     a Start menu entry for all users and an entry in Installed apps.
  6. Starts the app as the signed-in user, without administrator rights,
     unless -NoLaunch is given.

  It never turns on launch at startup and never starts an optimisation. User
  settings, the game list, logs and the recovery journal are kept across
  upgrades (docs/INSTALL.md).
#>
param(
  [switch]$NoLaunch,
  [switch]$Force
)
$ErrorActionPreference = 'Stop'

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
  $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
  if ($NoLaunch) { $argList += '-NoLaunch' }
  if ($Force) { $argList += '-Force' }
  Start-Process powershell.exe -Verb RunAs -ArgumentList $argList -Wait
  exit
}

$src = $PSScriptRoot
$dir = Join-Path $env:ProgramFiles 'GameOptimizer'
$app = 'game-optimizer.exe'
$svc = 'game-optimizer-service.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Game Optimizer.lnk'
$uninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GameOptimizer'

# 1. Files.
$sums = Join-Path $src 'SHA256SUMS.txt'
if (-not (Test-Path $sums)) { throw 'SHA256SUMS.txt is missing: this is not a complete package.' }
foreach ($line in Get-Content $sums) {
  if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') { continue }
  $file = Join-Path $src $Matches[2].Trim()
  if (-not (Test-Path $file)) { throw "Missing from the package: $($Matches[2])" }
  $hash = (Get-FileHash $file -Algorithm SHA256).Hash
  if ($hash -ne $Matches[1].ToUpper()) { throw "$($Matches[2]) does not match SHA256SUMS.txt. Download the package again." }
}
$version = (Get-Content (Join-Path $src 'VERSION.txt') -ErrorAction SilentlyContinue | Select-Object -First 1)
if (-not $version) { $version = '0.0.0' }
"Installing Game Optimizer $version to $dir"

# 2. No game.
$games = Get-Process | Where-Object { $_.ProcessName -match '^(FortniteClient.*|EasyAntiCheat.*|BEService|vgc|VALORANT.*|cs2|r5apex.*)$' }
if ($games -and -not $Force) {
  throw "A game or anti-cheat is running ($(($games.ProcessName | Sort-Object -Unique) -join ', ')). Close it first: an upgrade restores any active session. Use -Force to install anyway."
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
