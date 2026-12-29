<#
.SYNOPSIS
  Builds the Game Optimizer package: a folder and a zip holding the app, the
  service, Install.ps1, Uninstall.ps1, VERSION.txt and SHA256SUMS.txt
  (GO-075).

.DESCRIPTION
  Builds both release binaries unless -NoBuild is given, at low priority
  with two jobs so a game on the same PC is not starved. The binaries are
  not signed yet (GO-076); Install.ps1 checks them against SHA256SUMS.txt.

.EXAMPLE
  .\tools\installer\Build-Package.ps1
  .\tools\installer\Build-Package.ps1 -NoBuild -OutDir D:\dist
#>
param(
  [switch]$NoBuild,
  [string]$OutDir = (Join-Path $PSScriptRoot '..\..\dist'),
  [string]$TargetDir = $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot '..\..\target' })
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$version = ((Get-Content (Join-Path $root 'Cargo.toml')) -match '^version\s*=' | Select-Object -First 1) -replace '^version\s*=\s*"([^"]+)".*$', '$1'
if (-not $version) { throw 'No version found in Cargo.toml.' }
# Continue, not Stop: in Windows PowerShell 5.1 any git stderr would
# otherwise end the script, and a missing commit is only a label.
$ErrorActionPreference = 'Continue'
$commit = (git -C $root rev-parse --short HEAD 2>$null)
$dirty = (git -C $root status --porcelain 2>$null)
$ErrorActionPreference = 'Stop'
if ($dirty) { Write-Warning 'The working tree has uncommitted changes; the package will not match a commit.' }

if (-not $NoBuild) {
  $env:CARGO_TARGET_DIR = $TargetDir
  # "start /low" makes cargo Idle priority from its first instruction, so
  # every process it starts inherits that; "/wait" passes its exit code back.
  $p = Start-Process cmd.exe -ArgumentList '/c', 'start', '/low', '/wait', '/b', 'cargo', 'build', '--release', '--locked', '-j', '2', '-p', 'optimizer-service', '-p', 'optimizer-ui' -WorkingDirectory $root -NoNewWindow -PassThru
  # Reading Handle keeps the process handle open; without it ExitCode is
  # empty after -NoNewWindow -PassThru and a good build reads as a failure.
  $null = $p.Handle
  $p.WaitForExit()
  if ($p.ExitCode -ne 0) { throw "cargo build failed ($($p.ExitCode))." }
}
$release = Join-Path $TargetDir 'release'
$name = "GameOptimizer-$version"
$pkg = Join-Path $OutDir $name
if (Test-Path $pkg) { Remove-Item $pkg -Recurse -Force }
New-Item -ItemType Directory -Force $pkg | Out-Null

foreach ($f in 'game-optimizer.exe', 'game-optimizer-service.exe') {
  $from = Join-Path $release $f
  if (-not (Test-Path $from)) { throw "$from is missing. Build first, or drop -NoBuild." }
  # A clean Windows has no Visual C++ runtime, so neither program may ask for
  # it (.cargo\config.toml builds it in).
  $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($from))
  if ($text -match '(?i)(vcruntime|msvcp)\d+\w*\.dll') { throw "$f needs $($Matches[0]), which a clean Windows does not have." }
  Copy-Item $from $pkg
}
Copy-Item (Join-Path $PSScriptRoot 'Install.ps1'), (Join-Path $PSScriptRoot 'Uninstall.ps1'), (Join-Path $PSScriptRoot '..\support\Collect-Diagnostics.ps1') $pkg
# Bill of materials and licence summary next to the package; the notices
# go inside it, because the licences require them to travel with the binaries.
& (Join-Path $PSScriptRoot '..\release\New-ReleaseInventory.ps1') -OutDir $OutDir `
  -Binaries (Join-Path $pkg 'game-optimizer.exe'), (Join-Path $pkg 'game-optimizer-service.exe') `
  -NoticesPath (Join-Path $pkg 'THIRD_PARTY_NOTICES.txt') | Select-Object -First 1 -Last 1
"$version`ncommit $commit$(if ($dirty) { ' (uncommitted changes)' })`nbuilt $((Get-Date).ToString('yyyy-MM-dd HH:mm'))" | Set-Content (Join-Path $pkg 'VERSION.txt') -Encoding ascii
$sums = Get-ChildItem $pkg -File | Where-Object Name -ne 'SHA256SUMS.txt' | Sort-Object Name |
  ForEach-Object { "{0} *{1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name }
$sums | Set-Content (Join-Path $pkg 'SHA256SUMS.txt') -Encoding ascii

$zip = Join-Path $OutDir "$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $pkg '*') -DestinationPath $zip
"Package: $pkg"
"Zip:     $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB), SHA-256 $((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower())"
