# Elevated part of the GO-073 crash test: count this product's WFP filters,
# kill the service process, wait for the service control manager to restart
# it, count again. Writes JSON to the given path.
param([string]$Out)
$ErrorActionPreference = 'Continue'
$provider = 'df0f60c3-8020-416f-b0ca-b963f1ae932e'
$dir = Split-Path $Out
function Get-OwnFilterCount([string]$tag) {
  $f = Join-Path $dir "wfp_$tag.xml"
  Push-Location $dir
  netsh wfp show filters file="$f" | Out-Null
  Pop-Location
  if (-not (Test-Path $f)) { return -1 }
  return ([regex]::Matches((Get-Content $f -Raw), $provider, 'IgnoreCase')).Count
}
$r = [ordered]@{ started = (Get-Date).ToString('o') }
try {
  $svc = Get-CimInstance Win32_Service -Filter "Name='GameOptimizerSvc'"
  $r.pid_before = $svc.ProcessId
  $r.filters_before = Get-OwnFilterCount 'before'
  $r.killed_at = (Get-Date).ToString('o')
  Stop-Process -Id $svc.ProcessId -Force -ErrorAction Stop
  # Filters are dynamic: they should be gone as soon as the process is.
  Start-Sleep -Milliseconds 500
  $r.filters_after_kill = Get-OwnFilterCount 'after_kill'
  $deadline = (Get-Date).AddSeconds(40)
  do {
    Start-Sleep -Milliseconds 250
    $svc = Get-CimInstance Win32_Service -Filter "Name='GameOptimizerSvc'"
  } while ((Get-Date) -lt $deadline -and ($svc.State -ne 'Running' -or $svc.ProcessId -eq 0 -or $svc.ProcessId -eq $r.pid_before))
  $r.running_again_at = (Get-Date).ToString('o')
  $r.state_after = $svc.State
  $r.pid_after = $svc.ProcessId
  Start-Sleep -Seconds 5
  $r.filters_after_restart = Get-OwnFilterCount 'after_restart'
} catch {
  $r.error = "$_"
}
$r | ConvertTo-Json | Set-Content $Out -Encoding utf8
