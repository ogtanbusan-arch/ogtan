# ogtan - job wrapper that applies the resource policy
# usage: run-job.ps1 -Class light|heavy|gpu|perf -Command "cargo build --release" [-WorkDir path]
# Policy: 00_docs/specs/resource-partitioning.md
param(
  [Parameter(Mandatory)][ValidateSet('light','heavy','gpu','perf')][string]$Class,
  [Parameter(Mandatory)][string]$Command,
  [string]$WorkDir = (Get-Location).Path,
  [int]$WaitSec = 3600
)
$ErrorActionPreference = 'Stop'
$logDir = 'C:\ogtan\08_logs'
$lockDir = "$logDir\locks"
New-Item -ItemType Directory -Force $lockDir | Out-Null
$mode = 'dev'
if (Test-Path "$logDir\mode.json") { $mode = (Get-Content "$logDir\mode.json" -Raw | ConvertFrom-Json).mode }

# --- mode rules ---
if ($Class -eq 'perf' -and $mode -ne 'perf') { throw "perf jobs need mode 'perf' (current: $mode). run: ogmode.ps1 perf" }
if ($mode -eq 'perf' -and $Class -ne 'perf') { throw "mode 'perf' is exclusive; only perf jobs may run" }
if ($Class -eq 'gpu' -and (Test-Path "$lockDir\gpu.lock")) { throw "GPU is held by the LLM server; run: ogmode.ps1 ci" }

# --- memory guard (dev mode) ---
if ($mode -eq 'dev' -and $Class -in 'heavy','gpu') {
  $free = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
  if ($free -lt 3) { throw ("free RAM {0:N1}GB < 3GB; stop other apps or switch to ci mode" -f $free) }
}

# --- CPU / priority per mode ---
$allMask = [Convert]::ToInt64('FFFF', 16)
$buildMask = [Convert]::ToInt64('FF00', 16)   # logical 8-15
$self = Get-Process -Id $PID
if ($mode -eq 'dev') {
  $self.ProcessorAffinity = [IntPtr]$buildMask
  $self.PriorityClass = 'BelowNormal'
  $jobs = 4
} elseif ($mode -eq 'ci') {
  $self.ProcessorAffinity = [IntPtr]$allMask
  $self.PriorityClass = 'BelowNormal'
  $jobs = 12
} else {
  $self.ProcessorAffinity = [IntPtr]$allMask
  $self.PriorityClass = 'Normal'
  $jobs = 16
}
$env:CARGO_BUILD_JOBS = "$jobs"
$env:MAKEFLAGS = "-j$jobs"
$env:CMAKE_BUILD_PARALLEL_LEVEL = "$jobs"
$env:UV_CONCURRENT_BUILDS = "$([math]::Max(1,[int]($jobs/4)))"

# --- serialize heavy-type work: exclusive file lock released automatically if the process dies ---
$fs = $null
if ($Class -in 'heavy','gpu','perf') {
  $lockPath = "$lockDir\heavy.lock"
  $deadline = (Get-Date).AddSeconds($WaitSec)
  while ($true) {
    try { $fs = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None'); break }
    catch { if ((Get-Date) -gt $deadline) { throw 'timed out waiting for heavy lock' }; Start-Sleep 5 }
  }
  Set-Content "$lockDir\heavy.lock.held" "class=$Class pid=$PID cmd=$Command started=$(Get-Date -Format o)"
}

$start = Get-Date
& 'C:\ogtan\07_scripts\snapshot.ps1' -Tag "job-start-$Class" | Out-Null
$code = 0
try {
  Push-Location $WorkDir
  $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($Command))
  & powershell -NoProfile -EncodedCommand $enc
  $code = $LASTEXITCODE
} finally {
  Pop-Location
  if ($fs) { $fs.Close(); Remove-Item "$lockDir\heavy.lock.held" -ErrorAction SilentlyContinue }
  & 'C:\ogtan\07_scripts\snapshot.ps1' -Tag "job-end-$Class" | Out-Null
}
"job done: class=$Class mode=$mode exit=$code time=$([math]::Round(((Get-Date)-$start).TotalSeconds,1))s"
exit $code
