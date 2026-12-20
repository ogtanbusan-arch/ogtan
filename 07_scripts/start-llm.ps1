# ogtan - main local LLM server (Qwen3.6-35B-A3B UD-Q4_K_M, VRAM+RAM hybrid)
# Bench basis: 02_llm/bench (ncmoe>=30 fits VRAM; 32 keeps headroom for ctx). 4 threads = ~96% of best speed.
# Resource policy: 00_docs/specs/resource-partitioning.md
param(
  [int]$Port = 8080,
  [int]$Ctx = 32768,
  [int]$NCpuMoe = 32,
  [int]$Parallel = 1,
  [int]$Threads = 4,
  [string]$Affinity = '0xFF'   # logical CPU 0-7 (cores 0-3); CI/builds use 8-15
)
$ErrorActionPreference = 'Stop'
$d = 'C:\ogtan\02_llm\runtimes\llama-b13526-cuda13'
$m = 'C:\ogtan\02_llm\models\qwen3.6-35b-a3b\Qwen3.6-35B-A3B-UD-Q4_K_M.gguf'
$lockDir = 'C:\ogtan\08_logs\locks'
New-Item -ItemType Directory -Force $lockDir | Out-Null
$gpuLock = Join-Path $lockDir 'gpu.lock'

# children inherit affinity/priority from this process
$self = Get-Process -Id $PID
$self.ProcessorAffinity = [IntPtr][Convert]::ToInt64($Affinity, 16)
$self.PriorityClass = 'AboveNormal'

Set-Content -Path $gpuLock -Value "llm pid=$PID port=$Port started=$(Get-Date -Format o)"
try {
  $argList = @('-m', $m, '--host', '127.0.0.1', '--port', $Port,
    '-ngl', 99, '--n-cpu-moe', $NCpuMoe,
    '-c', $Ctx, '-np', $Parallel, '-t', $Threads, '-tb', $Threads,
    '-fa', 'on', '-ctk', 'q8_0', '-ctv', 'q8_0',
    '--alias', 'qwen3.6-35b-a3b')
  $srv = Start-Process -FilePath "$d\llama-server.exe" -ArgumentList $argList -NoNewWindow -PassThru
  try { $srv.PriorityClass = 'AboveNormal' } catch {}   # AboveNormal is not inherited, set explicitly
  $srv.WaitForExit()
} finally {
  Remove-Item $gpuLock -ErrorAction SilentlyContinue
}
