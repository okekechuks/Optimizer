<#
.SYNOPSIS
  Builds the install wizard, GameOptimizer-<version>-Setup.exe (GO-075).

.DESCRIPTION
  Builds the package with Build-Package.ps1, then compiles GameOptimizer.iss
  with Inno Setup 6, and prints the SHA-256 to publish beside the download.
  Inno Setup: winget install -e --id JRSoftware.InnoSetup

.EXAMPLE
  .\tools\installer\Build-Setup.ps1
  .\tools\installer\Build-Setup.ps1 -NoBuild
#>
param(
  [switch]$NoBuild,
  [string]$OutDir = (Join-Path $PSScriptRoot '..\..\dist')
)
$ErrorActionPreference = 'Stop'

$iscc = @(
  (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
  (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
  (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 was not found. Install it with: winget install -e --id JRSoftware.InnoSetup' }

$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$version = ((Get-Content (Join-Path $root 'Cargo.toml')) -match '^version\s*=' | Select-Object -First 1) -replace '^version\s*=\s*"([^"]+)".*$', '$1'
if (-not $version) { throw 'No version found in Cargo.toml.' }
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)

& (Join-Path $PSScriptRoot 'Build-Package.ps1') -OutDir $OutDir -NoBuild:$NoBuild
$package = Join-Path $OutDir "GameOptimizer-$version"

& $iscc /Qp "/DPackage=$package" "/DAppVersion=$version" "/DOutDir=$OutDir" (Join-Path $PSScriptRoot 'GameOptimizer.iss')
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (exit code $LASTEXITCODE)." }

$setup = Join-Path $OutDir "GameOptimizer-$version-Setup.exe"
"Setup:   $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
"SHA-256: $((Get-FileHash $setup -Algorithm SHA256).Hash.ToLower())"
