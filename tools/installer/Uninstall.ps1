<#
.SYNOPSIS
  Removes Game Optimizer (GO-075).

.DESCRIPTION
  Asks for administrator rights if it does not have them.

  1. Closes the app if it runs from the install folder.
  2. Removes the service with its own "uninstall" command. Stopping the
     service restores any active session first. If the recovery journal
     still lists changes it could not restore, the service is not removed
     (it is started again to retry), and this script stops there, unless
     -Force is given.
  3. Checks that Windows holds no network filter of Game Optimizer. Its
     filters are dynamic and end with the service; this proves it.
  4. Removes the app, the Start menu entry, the Installed apps entry, and
     the current user's launch-at-startup entry if it points to the install
     folder.

  Kept unless asked, so a reinstall picks up where it left off
  (docs/INSTALL.md):
    %ProgramData%\GameOptimizer  logs, the game list, the recovery journal.
                                 -RemoveServiceData deletes it, but only
                                 when the journal lists nothing to restore.
    %APPDATA%\GameOptimizer      the current user's app settings and
                                 keep-online list. -RemoveUserData deletes it.
#>
param(
  [switch]$RemoveServiceData,
  [switch]$RemoveUserData,
  [switch]$Force
)
$ErrorActionPreference = 'Stop'

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
  $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
  foreach ($s in 'RemoveServiceData', 'RemoveUserData', 'Force') { if ((Get-Variable $s).Value) { $argList += "-$s" } }
  Start-Process powershell.exe -Verb RunAs -ArgumentList $argList -Wait
  exit
}

$dir = Join-Path $env:ProgramFiles 'GameOptimizer'
$app = 'game-optimizer.exe'
$svc = 'game-optimizer-service.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Game Optimizer.lnk'
$uninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GameOptimizer'
$provider = 'df0f60c3-8020-416f-b0ca-b963f1ae932e'
$serviceData = Join-Path $env:ProgramData 'GameOptimizer'

# 1. The app.
foreach ($p in @(Get-CimInstance Win32_Process -Filter "Name='$app'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase) })) {
  "Closing the app (process $($p.ProcessId))."
  Stop-Process -Id $p.ProcessId -Force
}

# 2. The service. Run from a temporary copy, so that it can delete its own
# installed file.
$installed = Join-Path $dir $svc
if (Test-Path $installed) {
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ("go-uninstall-" + [guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory $tmp | Out-Null
  Copy-Item $installed (Join-Path $tmp $svc)
  $svcArgs = @('uninstall')
  if ($Force) { $svcArgs += '--force' }
  & (Join-Path $tmp $svc) @svcArgs
  $code = $LASTEXITCODE
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  if ($code -ne 0) { throw "The service was not removed (exit code $code): see the message above. Nothing else was changed." }
} elseif (Get-Service GameOptimizerSvc -ErrorAction SilentlyContinue) {
  throw "The service is registered but $installed is missing. Reinstall, then uninstall."
}
if (Get-Service GameOptimizerSvc -ErrorAction SilentlyContinue) { throw 'The service is still registered.' }

# 3. No network filter of the product.
$xml = Join-Path ([IO.Path]::GetTempPath()) ("go-wfp-" + [guid]::NewGuid().ToString('N') + '.xml')
netsh wfp show filters file="$xml" | Out-Null
if (Test-Path $xml) {
  $left = ([regex]::Matches((Get-Content $xml -Raw), $provider, 'IgnoreCase')).Count
  Remove-Item $xml -Force
  if ($left -gt 0) { "Warning: Windows still lists $left reference(s) to Game Optimizer's network filters. Restarting the PC removes them." }
  else { 'No network filter of Game Optimizer is left.' }
}

# 4. Files and entries.
foreach ($f in $app, 'Uninstall.ps1', 'Collect-Diagnostics.ps1', 'VERSION.txt', 'THIRD_PARTY_NOTICES.txt', $svc) {
  Remove-Item (Join-Path $dir $f) -Force -ErrorAction SilentlyContinue
}
Remove-Item $dir -Force -ErrorAction SilentlyContinue   # only if empty
if (Test-Path $dir) { "Note: $dir still holds files this installer did not put there; it was left." }
Remove-Item $shortcut -Force -ErrorAction SilentlyContinue
Remove-Item $uninstallKey -Recurse -Force -ErrorAction SilentlyContinue
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$entry = (Get-ItemProperty $run -Name GameOptimizer -ErrorAction SilentlyContinue).GameOptimizer
if ($entry -and $entry -like "*$dir*") {
  Remove-ItemProperty $run -Name GameOptimizer
  'Launch at startup removed for this user.'
}

# Data.
if ($RemoveServiceData -and $Force) {
  "Kept $serviceData although -RemoveServiceData was given: with -Force the journal may still hold the original state of changes that were not restored."
} elseif ($RemoveServiceData -and (Test-Path $serviceData)) {
  Remove-Item $serviceData -Recurse -Force
  "Removed $serviceData."
} else {
  "Kept $serviceData (logs, game list, recovery journal)."
}
$userData = Join-Path $env:APPDATA 'GameOptimizer'
if ($RemoveUserData -and (Test-Path $userData)) {
  Remove-Item $userData -Recurse -Force
  "Removed $userData."
} elseif (Test-Path $userData) {
  "Kept $userData (your settings)."
}
'Game Optimizer is removed.'
