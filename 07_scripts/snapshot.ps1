# ogtan - append one JSON line of resource state to 08_logs\resource.jsonl
param([string]$Tag = '')
$os = Get-CimInstance Win32_OperatingSystem
$cpu = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
$gpu = $null
try { $gpu = (nvidia-smi --query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu,power.draw --format=csv,noheader,nounits) -split ',\s*' } catch {}
$bat = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue
$mode = 'unknown'
$mf = 'C:\ogtan\08_logs\mode.json'
if (Test-Path $mf) { $mode = (Get-Content $mf -Raw | ConvertFrom-Json).mode }
$rec = [ordered]@{
  ts = (Get-Date -Format o); tag = $Tag; mode = $mode
  ram_free_gb = [math]::Round($os.FreePhysicalMemory/1MB, 1)
  ram_total_gb = [math]::Round($os.TotalVisibleMemorySize/1MB, 1)
  cpu_load_pct = $cpu
  vram_used_mib = if ($gpu) { [int]$gpu[0] } else { $null }
  vram_total_mib = if ($gpu) { [int]$gpu[1] } else { $null }
  gpu_temp_c = if ($gpu) { [int]$gpu[2] } else { $null }
  gpu_util_pct = if ($gpu) { [int]$gpu[3] } else { $null }
  on_ac = if ($bat) { $bat.BatteryStatus -ne 1 } else { $true }
  llm_running = [bool](Get-Process llama-server -ErrorAction SilentlyContinue)
  heavy_lock = Test-Path 'C:\ogtan\08_logs\locks\heavy.lock.held'
}
$line = ($rec | ConvertTo-Json -Compress)
New-Item -ItemType Directory -Force 'C:\ogtan\08_logs' | Out-Null
Add-Content -Path 'C:\ogtan\08_logs\resource.jsonl' -Value $line -Encoding UTF8
$line
