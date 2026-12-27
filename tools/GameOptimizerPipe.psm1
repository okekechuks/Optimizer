# Talks to the Game Optimizer service over its named pipe, as the app does:
# a 4-byte little-endian length, then UTF-8 JSON (optimizer-core::frame).
# One fresh connection per request, so a timed-out read never swallows a
# later frame. Used by the measurement and benchmark scripts in tools\.

$script:RequestId = [int](Get-Random -Minimum 100000 -Maximum 900000)
$script:MaxFrame = 64 * 1024   # optimizer-core::frame::MAX_FRAME_LEN

# Reads exactly $n bytes before $deadline, or returns $null. A read still
# pending at the deadline is left on a pipe the caller then closes, so it can
# never take bytes meant for a later frame.
function Read-Exact($pipe, [int]$n, [datetime]$deadline) {
  $buf = New-Object byte[] $n; $got = 0
  while ($got -lt $n) {
    $left = [int][math]::Max(0, ($deadline - (Get-Date)).TotalMilliseconds)
    $t = $pipe.ReadAsync($buf, $got, $n - $got)
    if (-not $t.Wait($left) -or $t.Result -le 0) { return $null }
    $got += $t.Result
  }
  return , $buf
}

function Read-Frame($pipe, [datetime]$deadline) {
  $len = Read-Exact $pipe 4 $deadline
  if ($null -eq $len) { return $null }
  $n = [BitConverter]::ToUInt32($len, 0)
  if ($n -gt $script:MaxFrame) { return $null }
  $body = Read-Exact $pipe ([int]$n) $deadline
  if ($null -eq $body) { return $null }
  return ([Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json)
}

<#
.SYNOPSIS
  Sends one command and returns @{ response; status }, where status is the
  last status the service sent up to its response. $null fields mean no
  answer in time.
.EXAMPLE
  Invoke-GoService 'get_status'
  Invoke-GoService @{ start_session = @{ throttle_background = $true; ... } }
#>
function Invoke-GoService {
  param($Command, [int]$TimeoutMs = 15000, [int]$ProtocolVersion = 12)
  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'GameOptimizer.Service.v1',
    [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  try {
    # The service not running is "no answer", not an error.
    try { $pipe.Connect(3000) } catch { return @{ response = $null; status = $null } }
    $script:RequestId++
    $id = $script:RequestId
    $json = @{ protocol_version = $ProtocolVersion; request_id = $id; command = $Command } | ConvertTo-Json -Depth 10 -Compress
    $body = [Text.Encoding]::UTF8.GetBytes($json)
    $pipe.Write([BitConverter]::GetBytes([uint32]$body.Length), 0, 4)
    $pipe.Write($body, 0, $body.Length)
    $pipe.Flush()
    $status = $null
    $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
    while ((Get-Date) -lt $deadline) {
      $f = Read-Frame $pipe $deadline
      # Time is up, the pipe closed, or a frame was too long: either way
      # this connection is done.
      if ($null -eq $f) { break }
      if ($f.kind -eq 'status') { $status = $f.status }
      if ($f.kind -eq 'response' -and $f.request_id -eq $id) { return @{ response = $f.outcome; status = $status } }
    }
    return @{ response = $null; status = $status }
  } finally { $pipe.Dispose() }
}

<# Waits until the service reports this state; returns that status, or $null. #>
function Wait-GoState {
  param([string]$State, [int]$Seconds = 30)
  $deadline = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $deadline) {
    $r = Invoke-GoService 'get_status' 5000
    if ($r.status -and $r.status.state -eq $State) { return $r.status }
    Start-Sleep -Milliseconds 500
  }
  return $null
}

<# The service's status now, or $null when it does not answer. #>
function Get-GoStatus { (Invoke-GoService 'get_status' 5000).status }

<# A game or anti-cheat known to this project is running. Whole process
   names only: "BEService" must not match "WindscribeService". #>
function Test-GameRunning {
  [bool](Get-Process | Where-Object { $_.ProcessName -match '^(FortniteClient.*|EasyAntiCheat.*|BEService|vgc|VALORANT.*|cs2|r5apex.*)$' })
}

Export-ModuleMember -Function Invoke-GoService, Wait-GoState, Get-GoStatus, Test-GameRunning
