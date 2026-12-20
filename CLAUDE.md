# 옥수수프로젝트 (C:\ogtan)

로컬 LLM · 워커풀 · 플랫폼의 개발/구현/검토. 언어: 한국어로 소통.

## 환경 (2026-12-20 기준)
- PC: HP OMEN 16 노트북, Ryzen AI 7 350, RAM 32GB, RTX 5060 Laptop VRAM 8GB, Windows 11 Home
- 상세: `01_env/hardware/pc-spec-2026-12-20.md`
- 도구: git, uv, Python 3.12 (`C:\tools\uv-python`, 환경변수 `UV_PYTHON_INSTALL_DIR`), Docker Desktop(WSL2 6GB 제한, `~/.wslconfig`)
- 로컬 LLM: llama.cpp b13526 CUDA 13.5 (`02_llm/runtimes/llama-b13526-cuda13`), 모델 Qwen3.6-35B-A3B UD-Q4_K_M
- 전원 플랜: "OGTAN High Performance" 사용

## 폴더 규칙
00_docs 문서/ADR · 01_env 환경 · 02_llm 모델/런타임/프롬프트/벤치 · 03_workerpool · 04_platform · 05_review · 06_data · 07_scripts · 08_logs · 09_archive
- 새 파일은 해당 번호 폴더에 둔다. 모델/런타임/데이터/로그는 git에 올리지 않는다.

## 핵심 정책
1. **로컬 우선:** 작업은 기본적으로 로컬 워커풀에서 처리한다.
2. **Claude는 예외:** 안전/보안 등급 작업, 로컬이 실패한 작업만 Claude로 보낸다. 토큰 절감이 목적이다.
3. 로컬 처리 비율, Claude 호출 수, 작업당 토큰을 기록한다.
4. llama-server는 Windows 네이티브로 실행하고 `127.0.0.1`에만 바인딩한다. Docker는 API/큐/DB 같은 서비스용.
5. Rust는 오케스트레이터/라우터/병목 구간에, Python은 워커/LLM 클라이언트/평가에 쓴다.

## 리소스 주의
- VRAM 8GB / RAM 32GB가 빠듯하다. 모델 실행 중 Docker·브라우저 등 메모리 사용을 줄인다.
- GPU 추론 슬롯은 1~2개로 제한한다. 벤치와 장시간 작업은 AC 연결 상태에서 한다.

## 자원 분리 (상세: `00_docs/specs/resource-partitioning.md`)
- 모드 전환: `07_scripts/ogmode.ps1 status|dev|ci|perf` — dev(LLM 켜짐), ci(LLM 중지, 전체 자원), perf(단독 측정)
- heavy 작업(full CI, 머지큐, Docker 빌드, CD)은 반드시 `07_scripts/run-job.ps1 -Class heavy -Command "..."`로 실행 (동시 1개, BelowNormal, 코어 제한)
- **full CI/머지큐/CD는 GitHub Actions에서 실행** (ADR 002). 로컬은 린트·단위 테스트·빠른 검증만. 이 PC를 self-hosted 러너로 쓰지 않는다.
- GPU는 LLM이 점유 중이면 GPU 작업 금지. perf는 perf 모드에서만, AC 전원 필수.
- 상태 로그: `08_logs/resource.jsonl` (`07_scripts/snapshot.ps1`)

## 저장소 정책
- GitHub: `ogtanbusan-arch/ogtan` — **현재 공개(public)**. 결과물 산출이 본격화되면 비공개로 전환하고 GitHub Pro로 올린다(머지큐도 그때 검토).
- 공개이므로 비밀 정보, 개인 식별 정보(IP, 이메일, 계정 정보), 안전/보안 등급 작업 내용은 절대 커밋하지 않는다. 커밋 전에 확인한다.
- `main`은 보호됨: PR 필수, CI(`python`) 통과 필수, 선형 히스토리, 강제 푸시·삭제 금지. 관리자(소유자)는 우회 가능하지만 기본은 기능 브랜치 → PR.
- 외부 기여자의 워크플로는 모두 승인 후 실행. 워크플로 권한은 read 기본.

## 작업 방식
- 파괴적 작업(영구 삭제, 덮어쓰기)과 외부 전송은 실행 전에 확인한다.
- 비밀 정보(`.env`, 키)는 커밋하지 않는다.
- 설계 결정은 `00_docs/decisions`에 ADR로 남긴다.
