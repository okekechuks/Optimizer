<#
.SYNOPSIS
  Lists what ships in the release binaries: a CycloneDX software bill of
  materials and a licence summary (GO-076).

.DESCRIPTION
  Takes the crate set from `cargo tree` for the Windows target: the normal
  and build dependencies of the two shipped crates (optimizer-ui and
  optimizer-service), as Cargo's feature resolver selects them.
  `cargo metadata` supplies each crate's details. Test-only dependencies are
  left out, because they are not in the binaries. Each component carries its version, package URL,
  licence expression, and the crate's SHA-256 from Cargo.lock.

  Writes to -OutDir:
    sbom.cdx.json   CycloneDX 1.5 JSON
    licenses.md     each licence expression with its crates, and the
                    expressions that need a decision before distribution
  and, with -Binaries, the SHA-256 and Authenticode status of each file.
  With -NoticesPath it also writes the third-party notices: each crate's
  licence, copyright and NOTICE files as shipped in its crate package. A
  text seen before is named instead of repeated.

  Flags: no licence; GPL, LGPL or AGPL (copyleft); and anything outside the
  permissive set (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, MPL-2.0, CC0,
  Unlicense, BSL-1.0), so it is read rather than assumed.
#>
param(
  [string]$OutDir = (Join-Path $PSScriptRoot '..\..\dist'),
  [string[]]$Binaries = @(),
  [string]$NoticesPath
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null

$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc --manifest-path (Join-Path $root 'Cargo.toml') | ConvertFrom-Json
$byId = @{}
foreach ($p in $meta.packages) { $byId[$p.id] = $p }

# Checksums from Cargo.lock.
$sums = @{}
$lock = Get-Content (Join-Path $root 'Cargo.lock') -Raw
foreach ($block in ($lock -split '\[\[package\]\]')) {
  $n = [regex]::Match($block, '(?m)^name = "([^"]+)"')
  $v = [regex]::Match($block, '(?m)^version = "([^"]+)"')
  $c = [regex]::Match($block, '(?m)^checksum = "([0-9a-f]{64})"')
  if ($n.Success -and $v.Success -and $c.Success) { $sums["$($n.Groups[1].Value)@$($v.Groups[1].Value)"] = $c.Groups[1].Value }
}

# The crate set comes from `cargo tree`, which runs Cargo's real feature
# resolver for the Windows target, built the way Build-Package.ps1 builds.
# The metadata graph is not used for this: it keeps edges that the resolver
# drops, such as Slint's Skia renderer, which is only pulled in on Apple
# mobile targets, so walking it listed about 70 crates the binaries lack.
$shipped = @('optimizer-ui', 'optimizer-service')
$treeArgs = @('tree', '--locked', '--manifest-path', (Join-Path $root 'Cargo.toml'),
  '--target', 'x86_64-pc-windows-msvc', '-e', 'normal,build', '--prefix', 'none', '-f', '{p}')
foreach ($s in $shipped) { $treeArgs += @('-p', $s) }
$tree = & cargo @treeArgs
if ($LASTEXITCODE -ne 0) { throw "cargo tree failed ($LASTEXITCODE)" }
$byNameVersion = @{}
foreach ($p in $meta.packages) {
  $key = "$($p.name)@$($p.version)"
  if ($byNameVersion.ContainsKey($key)) { throw "Two packages are named $key; the inventory cannot tell them apart." }
  $byNameVersion[$key] = $p
}
$workspace = @($meta.workspace_members)
$seen = New-Object System.Collections.Generic.HashSet[string]
foreach ($line in $tree) {
  $m = [regex]::Match($line, '^(\S+) v(\S+)')
  if (-not $m.Success) { continue }
  $key = "$($m.Groups[1].Value)@$($m.Groups[2].Value)"
  $p = $byNameVersion[$key]
  if (-not $p) { throw "cargo tree names $key, which cargo metadata does not list." }
  [void]$seen.Add($p.id)
}
foreach ($s in $shipped) {
  if (-not @($meta.packages | Where-Object { $_.name -eq $s -and $seen.Contains($_.id) }).Count) { throw "cargo tree did not list $s." }
}
$components = @($seen | Where-Object { $workspace -notcontains $_ } | ForEach-Object { $byId[$_] } | Sort-Object name, version)

$permissive = '^(MIT|Apache-2\.0|Apache-2\.0 WITH LLVM-exception|BSD-2-Clause|BSD-3-Clause|ISC|Zlib|Unicode-3\.0|Unicode-DFS-2016|MPL-2\.0|CC0-1\.0|Unlicense|BSL-1\.0|0BSD)$'
function Test-Permissive([string]$expr) {
  if (-not $expr) { return $false }
  # An OR expression is fine when one side is permissive; AND needs every part.
  foreach ($alt in ($expr -split '\s+OR\s+|/')) {
    $parts = $alt.Trim('() ') -split '\s+AND\s+'
    if (-not ($parts | Where-Object { $_.Trim('() ') -notmatch $permissive })) { return $true }
  }
  return $false
}

$bom = [ordered]@{
  bomFormat    = 'CycloneDX'
  specVersion  = '1.5'
  serialNumber = "urn:uuid:$([guid]::NewGuid())"
  version      = 1
  metadata     = [ordered]@{
    timestamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    component = [ordered]@{ type = 'application'; name = 'Game Optimizer'; version = @($meta.packages | Where-Object { $_.name -eq 'optimizer-ui' })[0].version }
  }
  components   = @($components | ForEach-Object {
      $c = [ordered]@{
        type    = 'library'
        name    = $_.name
        version = $_.version
        purl    = "pkg:cargo/$($_.name)@$($_.version)"
      }
      if ($_.license) { $c.licenses = @(@{ expression = $_.license }) }
      $sum = $sums["$($_.name)@$($_.version)"]
      if ($sum) { $c.hashes = @(@{ alg = 'SHA-256'; content = $sum }) }
      if ($_.repository) { $c.externalReferences = @(@{ type = 'vcs'; url = $_.repository }) }
      $c
    })
}
$bom | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $OutDir 'sbom.cdx.json') -Encoding utf8

$md = New-Object System.Text.StringBuilder
[void]$md.AppendLine('# Licences of the shipped dependencies')
[void]$md.AppendLine('')
[void]$md.AppendLine("$($components.Count) crates in the Windows release binaries (normal and build dependencies of optimizer-ui and optimizer-service). Generated $(Get-Date -Format 'yyyy-MM-dd') by tools/release/New-ReleaseInventory.ps1.")
[void]$md.AppendLine('')
# Licences the owner chose for crates without a permissive option, each with
# its decision and, in tools\release\licenses, its text.
$chosen = [ordered]@{ 'LicenseRef-Slint-Royalty-free-2.0' = 'ADR-014: attribution by the AboutSlint widget on the About page' }
function Get-Chosen([string]$expr) {
  foreach ($id in $chosen.Keys) { if (" $expr " -match "[\s(]$([regex]::Escape($id))[\s)]") { return $id } }
  return $null
}
$underChoice = @($components | Where-Object { -not (Test-Permissive $_.license) -and (Get-Chosen $_.license) })
$flagged = @($components | Where-Object { -not (Test-Permissive $_.license) -and -not (Get-Chosen $_.license) })
[void]$md.AppendLine('## Needs a decision before distribution')
[void]$md.AppendLine('')
if ($flagged.Count -eq 0) { [void]$md.AppendLine('Nothing: every crate has a permissive licence option or a chosen licence.') }
foreach ($f in $flagged) { [void]$md.AppendLine("- **$($f.name) $($f.version)**: $(if ($f.license) { $f.license } else { 'no licence field' })") }
[void]$md.AppendLine('')
[void]$md.AppendLine('## Used under a chosen licence')
[void]$md.AppendLine('')
if ($underChoice.Count -eq 0) { [void]$md.AppendLine('None.') }
foreach ($g in ($underChoice | Group-Object { Get-Chosen $_.license })) {
  [void]$md.AppendLine("- **$($g.Name)** ($($chosen[$g.Name])): $(($g.Group | ForEach-Object { "$($_.name) $($_.version)" }) -join ', ')")
}
[void]$md.AppendLine('')
[void]$md.AppendLine('## All licence expressions')
[void]$md.AppendLine('')
[void]$md.AppendLine('| Licence expression | Crates |')
[void]$md.AppendLine('|---|---|')
foreach ($g in ($components | Group-Object { if ($_.license) { $_.license } else { '(none)' } } | Sort-Object Count -Descending)) {
  [void]$md.AppendLine("| $($g.Name) | $($g.Count) |")
}
if ($Binaries.Count) {
  [void]$md.AppendLine('')
  [void]$md.AppendLine('## Release files')
  [void]$md.AppendLine('')
  [void]$md.AppendLine('| File | SHA-256 | Signature |')
  [void]$md.AppendLine('|---|---|---|')
  foreach ($b in $Binaries) {
    $sig = Get-AuthenticodeSignature $b
    [void]$md.AppendLine("| $(Split-Path $b -Leaf) | $((Get-FileHash $b -Algorithm SHA256).Hash.ToLower()) | $($sig.Status) |")
  }
}
$md.ToString() | Set-Content (Join-Path $OutDir 'licenses.md') -Encoding utf8

if ($NoticesPath) {
  $nt = New-Object System.Text.StringBuilder
  [void]$nt.AppendLine('Third-party notices for Game Optimizer')
  [void]$nt.AppendLine('')
  [void]$nt.AppendLine("These $($components.Count) open-source crates are built into game-optimizer.exe and game-optimizer-service.exe. Each entry gives the crate's licence and the licence, copyright and notice files from its published package.")
  $firstSeen = @{}
  $chosenText = @{}
  $noFile = New-Object System.Collections.Generic.List[string]
  # Which standard licence a text is, so a crate without its own file can
  # point at the same licence's text elsewhere in this file.
  $kinds = [ordered]@{
    'Apache-2.0'   = 'Apache License\s+Version 2\.0'
    'MIT'          = 'Permission is hereby granted, free of charge'
    'BSD-3-Clause' = 'Neither the name'
    'BSD-2-Clause' = 'Redistributions in binary form'
    'Zlib'         = 'Altered source versions must be plainly marked'
    'Unicode-3.0'  = 'UNICODE LICENSE V3'
    'BSL-1.0'      = 'Boost Software License'
    'ISC'          = 'Permission to use, copy, modify, and/or distribute'
    'Unlicense'    = 'This is free and unencumbered software'
  }
  $standard = @{}
  foreach ($c in $components) {
    $dir = Split-Path $c.manifest_path
    foreach ($f in @(Get-ChildItem $dir -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|UNLICENSE)')) {
      $t = Get-Content $f.FullName -Raw
      foreach ($k in $kinds.Keys) {
        if (-not $standard.ContainsKey($k) -and $t -match $kinds[$k]) { $standard[$k] = "$($f.Name) of $($c.name) $($c.version)"; break }
      }
    }
  }
  foreach ($c in $components) {
    [void]$nt.AppendLine('')
    [void]$nt.AppendLine(('=' * 78))
    [void]$nt.AppendLine("$($c.name) $($c.version)")
    [void]$nt.AppendLine("Licence: $($c.license)")
    if ($c.authors) { [void]$nt.AppendLine("Authors: $($c.authors -join ', ')") }
    if ($c.repository) { [void]$nt.AppendLine("Source: $($c.repository)") }
    [void]$nt.AppendLine(('=' * 78))
    $dir = Split-Path $c.manifest_path
    $files = @(Get-ChildItem $dir -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)' | Sort-Object Name)
    if (-not $files.Count) {
      $noFile.Add("$($c.name) $($c.version)")
      [void]$nt.AppendLine('The crate package has no licence file of its own.')
      $pick = if (-not (Test-Permissive $c.license)) { Get-Chosen $c.license }
      if ($pick) {
        if (-not $chosenText.ContainsKey($pick)) {
          $chosenText[$pick] = "$($c.name) $($c.version)"
          [void]$nt.AppendLine("Used under $pick ($($chosen[$pick])). Its text:")
          [void]$nt.AppendLine((Get-Content (Join-Path $PSScriptRoot "licenses\$pick.md") -Raw).Trim())
        } else {
          [void]$nt.AppendLine("Used under $pick; its text is under $($chosenText[$pick]) above.")
        }
        continue
      }
      $ids = @([regex]::Matches([string]$c.license, '[A-Za-z0-9.\-]+') | ForEach-Object Value | Where-Object { $_ -notin 'OR', 'AND', 'WITH' } | Select-Object -Unique)
      foreach ($id in $ids) {
        if ($standard.ContainsKey($id)) { [void]$nt.AppendLine("$id text: see $($standard[$id]) above.") }
        else { [void]$nt.AppendLine("$id text: not in this file; see the crate's source.") }
      }
      continue
    }
    foreach ($f in $files) {
      $text = (Get-Content $f.FullName -Raw).Trim()
      $key = $text -replace '\s+', ' '
      if ($firstSeen.ContainsKey($key)) {
        [void]$nt.AppendLine("--- $($f.Name): same text as $($firstSeen[$key]) above.")
      } else {
        $firstSeen[$key] = "$($f.Name) of $($c.name) $($c.version)"
        [void]$nt.AppendLine("--- $($f.Name)")
        [void]$nt.AppendLine($text)
      }
    }
  }
  $nt.ToString() | Set-Content $NoticesPath -Encoding utf8
  "Notices: $NoticesPath ($($noFile.Count) crates without a licence file$(if ($noFile.Count) { ': ' + ($noFile -join ', ') }))"
}
"$($components.Count) shipped crates; $($underChoice.Count) under a chosen licence; $($flagged.Count) need a decision:"
$flagged | ForEach-Object { "  $($_.name) $($_.version): $(if ($_.license) { $_.license } else { '(none)' })" }
"Wrote $(Join-Path $OutDir 'sbom.cdx.json') and $(Join-Path $OutDir 'licenses.md')"
