# 자동 시작 설정 (PC 로그인 시)

설정은 이 PC에만 존재하고 저장소에는 없다. 아래는 재현/점검용 기록이다.

| 대상 | 방법 | 위치 |
|---|---|---|
| Docker Desktop | 앱 설정 `AutoStart=true` + 시작 프로그램 항목 | `%APPDATA%\Docker\settings-store.json`, `HKCU\...\Run` |
| 로컬 LLM 서버 | 작업 스케줄러 `ogtan-llm-autostart` (로그인 90초 후 `07_scripts/ogmode.ps1 dev` 실행) | 작업 스케줄러 라이브러리 |
| Claude 데스크톱 앱 | 시작 폴더 바로가기 `Claude.lnk` (`explorer.exe shell:AppsFolder\<패키지 패밀리>!Claude`) | `shell:startup` |

## WSL/Docker 자원 제한
`%USERPROFILE%\.wslconfig`
```
[wsl2]
memory=6GB
processors=8
swap=2GB

[experimental]
autoMemoryReclaim=gradual
```

## 재현
LLM 자동 시작 작업 등록 (PowerShell, 관리자 권한 불필요):
```powershell
$act = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument '-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File C:\ogtan\07_scripts\ogmode.ps1 dev'
$trg = New-ScheduledTaskTrigger -AtLogOn -User "$env:USERDOMAIN\$env:USERNAME"; $trg.Delay = 'PT90S'
$set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Minutes 10) -StartWhenAvailable
$prn = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName 'ogtan-llm-autostart' -Action $act -Trigger $trg -Settings $set -Principal $prn -Force
```
해제: `Unregister-ScheduledTask -TaskName ogtan-llm-autostart -Confirm:$false`

## 주의
- LLM이 로그인마다 켜지므로 VRAM 약 7.5GB, RAM 약 8GB를 상시 사용한다. GPU 작업·게임 전에는 `07_scripts/ogmode.ps1 ci`로 끈다.
- Docker(6GB 제한)와 LLM이 동시에 올라오면 여유 RAM이 약 12GB로 줄어든다.
- 로그인 후 자동 시작이 실제로 동작하는지는 최초 설정 시점에 로그인 재시작으로 확인하지 않았다. (미확인)

## Windows 가상화 문제 기록 (2026-12-20)
VirtualMachinePlatform 기능이 "사용"으로 표시되었지만 `vmcompute` 서비스가 없어 WSL2/Docker가 시작되지 않았다.
기능을 끄고(`dism /disable-feature`) 다시 켠 뒤(`/enable-feature /all`) **"다시 시작"**(빠른 시작 아님)으로 해결했다.
