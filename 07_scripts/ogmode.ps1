# ogtan - resource mode switch: status | dev | ci | perf
# dev  : LLM on (4 threads on logical 0-7), builds limited to logical 8-15, BelowNormal
# ci   : LLM stopped, full CPU/RAM for full CI / merge queue / CD
# perf : LLM stopped, exclusive, AC power required, for performance measurement
param([Parameter(Position=0)][ValidateSet('status','dev','ci','perf')][string]$Mode = 'status')
$ErrorActionPreference = 'Stop'
$logDir = 'C:\ogtan\08_logs'
$mf = Join-Path $logDir 'mode.json'
New-Item -ItemType Directory -Force "$logDir\locks" | Out-Null

function Get-Mode { if (Test-Path $mf) { (Get-Content $mf -Raw | ConvertFrom-Json).mode } else { 'dev' } }
function Stop-Llm {
  $p = Get-Process llama-server -ErrorAction SilentlyContinue
  if ($p) { $p | Stop-Process -Force; Start-Sleep 2 }
  Remove-Item "$logDir\locks\gpu.lock" -ErrorAction SilentlyContinue
}
function Start-Llm {
  if (Get-Process llama-server -ErrorAction SilentlyContinue) { return }
  Start-Process powershell -ArgumentList '-NoProfile','-File','C:\ogtan\07_scripts\start-llm.ps1' `
    -RedirectStandardError "$logDir\llm-server.log" -RedirectStandardOutput "$logDir\llm-server.log.out" -WindowStyle Hidden | Out-Null
  for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep 3
    try { if ((Invoke-RestMethod http://127.0.0.1:8080/health -TimeoutSec 2).status -eq 'ok') { return } } catch {}
  }
  throw 'LLM server did not become healthy in 180s (see 08_logs/llm-server.log)'
}

if ($Mode -ne 'status') {
  if (Test-Path "$logDir\locks\heavy.lock.held") {
    throw 'a heavy job holds the lock; finish it before switching modes'
  }
  if ($Mode -eq 'perf') {
    $bat = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue
    if ($bat -and $bat.BatteryStatus -eq 1) { throw 'perf mode requires AC power' }
  }
  if ($Mode -eq 'dev') { Start-Llm } else { Stop-Llm }
  @{ mode = $Mode; since = (Get-Date -Format o) } | ConvertTo-Json | Set-Content $mf -Encoding UTF8
}
"mode: $(Get-Mode)"
& 'C:\ogtan\07_scripts\snapshot.ps1' -Tag "mode-$(Get-Mode)" | Out-Null
Get-Content "$logDir\resource.jsonl" -Tail 1
