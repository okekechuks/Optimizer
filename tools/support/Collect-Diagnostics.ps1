<#
.SYNOPSIS
  Gathers Game Optimizer's logs and state into one zip for a support request
  (GO-077). Needs no administrator rights and sends nothing anywhere.

.DESCRIPTION
  The zip holds:
    service.log, service.log.1   the service log (programs it changed, errors)
    profiles.json                your game list
    ui-settings.json             theme, startup and the programs kept online
    VERSION.txt                  the installed version and commit
    system.txt                   Windows build, power source and plan, the
                                 Windows Update pause value, the service's
                                 state, configuration and restart settings,
                                 and the running Game Optimizer processes
  It leaves out the recovery journal, which only SYSTEM and administrators
  can read. Read the files before sending them: they name programs you run.

.EXAMPLE
  & "$env:ProgramFiles\GameOptimizer\Collect-Diagnostics.ps1"
#>
param(
  [string]$OutDir = [Environment]::GetFolderPath('Desktop')
)
$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$work = Join-Path ([IO.Path]::GetTempPath()) "GameOptimizer-diagnostics-$stamp"
New-Item -ItemType Directory -Force $work | Out-Null

$data = Join-Path $env:ProgramData 'GameOptimizer'
$install = Join-Path $env:ProgramFiles 'GameOptimizer'
foreach ($f in (Join-Path $data 'logs\service.log'), (Join-Path $data 'logs\service.log.1'),
  (Join-Path $data 'profiles.json'), (Join-Path $env:APPDATA 'GameOptimizer\ui-settings.json'),
  (Join-Path $install 'VERSION.txt')) {
  if (Test-Path $f) { Copy-Item $f $work -ErrorAction SilentlyContinue }
}

$os = Get-CimInstance Win32_OperatingSystem
$cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$wu = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings' -ErrorAction SilentlyContinue
$lines = @(
  "Collected $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz')"
  "Windows: $($os.Caption) $($cv.DisplayVersion) build $($cv.CurrentBuild).$($cv.UBR), $($os.OSArchitecture)"
  "Power source: $(if ((Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue)) { (Get-CimInstance BatteryStatus -Namespace root\wmi -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object { if ($_.PowerOnline) { 'plugged in' } else { 'battery' } }) } else { 'no battery' })"
  "Active power plan: $((powercfg /getactivescheme) -join ' ')"
  "Windows Update pause expiry (a past date means not paused): $(if ($wu.PauseUpdatesExpiryTime) { $wu.PauseUpdatesExpiryTime } else { 'none set' })"
  ''
  '--- sc query GameOptimizerSvc'
  (sc.exe query GameOptimizerSvc) -join "`n"
  '--- sc qc GameOptimizerSvc'
  (sc.exe qc GameOptimizerSvc) -join "`n"
  '--- sc qfailure GameOptimizerSvc'
  (sc.exe qfailure GameOptimizerSvc) -join "`n"
  '--- Game Optimizer processes'
  (Get-Process game-optimizer* -ErrorAction SilentlyContinue | ForEach-Object { "$($_.ProcessName) pid $($_.Id) started $($_.StartTime)" }) -join "`n"
)
$lines | Set-Content (Join-Path $work 'system.txt') -Encoding utf8

$zip = Join-Path $OutDir "GameOptimizer-diagnostics-$stamp.zip"
Compress-Archive -Path (Join-Path $work '*') -DestinationPath $zip -Force
Remove-Item $work -Recurse -Force
"Saved $zip"
"It contains: $((Get-ChildItem $zip | ForEach-Object { [IO.Compression.ZipFile]::OpenRead($_.FullName) } | ForEach-Object { $n = $_.Entries.Name -join ', '; $_.Dispose(); $n }))"
'Nothing was sent anywhere. Read the files before you share them: they name programs you run.'
