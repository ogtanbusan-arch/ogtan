# 자원 분리·역할 정책 (RAM / VRAM / CPU / 디스크 / 전원)

작성: 2026-12-20 · 대상 PC: HP OMEN 16 (Ryzen AI 7 350 8C/16T, RAM 32GB, RTX 5060 8GB VRAM, NVMe 512GB)
목적: 로컬 LLM, 개발·빌드, 머지큐, full CI, CD, perf 작업이 한 PC에서 충돌하지 않게 한다.

## 1. 측정 근거
| 항목 | 측정값 | 출처 |
|---|---|---|
| LLM VRAM | 약 7.3GB / 8.15GB (ctx 32K, KV q8_0) | `02_llm/bench/SUMMARY-2026-12-20.md` |
| LLM RAM | 모델 로드 후 여유 RAM 약 15GB (로드 전 약 22GB) → 약 7~8GB 상주 | 실측 |
| LLM CPU | 스레드 4개 43.7 tok/s, 6개 45.1, 8개 45.6, 12개 41.8 (ncmoe 32) | `02_llm/bench/bench-threads.txt` |
| 결론 | LLM은 **CPU 4스레드면 충분**하고, 스레드를 늘려도 이득이 없다. 병목은 VRAM과 메모리 대역폭. |

## 2. 자원별 예산
### 정상 개발 모드 (`dev`): LLM 켜 둔 채 개발·빌드
| 자원 | LLM | 개발·빌드·경량 CI | 시스템 |
|---|---|---|---|
| VRAM 8GB | 7.3GB 전용 | **사용 금지** (GPU 작업은 `perf`/`ci` 모드에서) | 0.6GB(화면) |
| RAM 32GB | 약 8GB | WSL/Docker 6GB + 네이티브 빌드 약 6GB | Windows/앱 약 6GB, 여유 약 6GB |
| CPU 16스레드 | 논리 0~7 (4코어), 스레드 4개 | 논리 8~15 (4코어) | |
| 우선순위 | AboveNormal | 빌드/CI 작업은 BelowNormal | |
| 디스크 | 모델 읽기만 | 빌드 산출물 | 여유 100GB 이상 유지 |

### 몰아서 돌리는 모드 (`ci`): full CI·머지큐·CD
- LLM을 **중지**한다. VRAM 7GB와 RAM 약 8GB, CPU 4코어를 되돌려 받는다.
- 모든 코어(16스레드)와 RAM을 쓴다. 단, Docker/WSL은 6GB 제한을 유지한다.

### 성능 측정 모드 (`perf`): perf, 벤치
- LLM 중지, 다른 heavy 작업 금지(잠금으로 차단), AC 전원 필수, 고성능 플랜.
- 측정 시작 전후 상태를 `08_logs/resource.jsonl`에 기록한다.
- 이 모드가 아니면 perf 수치는 비교 근거로 쓰지 않는다.

## 3. 직렬화 규칙 (경합 방지)
1. **heavy 작업은 동시에 1개**: 머지큐 검증, full CI, Docker 빌드, Rust 전체 빌드, CD 패키징. `08_logs/locks/heavy.lock` 파일 잠금으로 강제한다.
2. **GPU는 단독 소유**: LLM 서버가 켜져 있는 동안 `gpu.lock`이 있고, GPU를 쓰는 CI·perf 작업은 이 잠금이 있으면 시작하지 않는다.
3. **머지큐는 FIFO 1개씩**: 큐 항목이 heavy 잠금을 잡고 검증한다. 같은 시간에 full CI와 겹치면 큐가 기다린다.
4. **CD(배포/패키징)는 `ci` 모드에서만**.
5. **LLM 요청은 슬롯 1개**: 동시 요청은 큐에서 순서대로 처리한다. `-np 1`.
6. **메모리 가드**: dev 모드에서 여유 RAM이 3GB 미만이면 heavy 작업을 시작하지 않는다.

## 4. 작업 분류
| 분류 | 예 | 허용 모드 | 우선순위 | 동시 수 |
|---|---|---|---|---|
| light | 린트, 단위 테스트, 문서 빌드 | dev, ci | BelowNormal | 제한 없음(CPU 논리 8~15 한정) |
| heavy | full CI, 머지큐, Docker 빌드, cargo 전체 빌드, CD | dev(스레드 제한), ci | BelowNormal | **1** |
| gpu | GPU 쓰는 테스트 | ci, perf | Normal | 1 |
| perf | 성능·부하 측정 | perf | Normal | 1, 단독 |

작업은 `07_scripts/run-job.ps1`로 실행해 위 규칙을 자동 적용한다.

## 5. 확정 정책 (ADR 002)
- **full CI, 머지큐, CD는 GitHub Actions 호스티드 러너에서 실행한다.** 이 PC는 self-hosted 러너로 쓰지 않는다.
- 로컬은 린트, 단위 테스트, 빠른 검증, 개발 중 빌드만 한다. 로컬 `ci` 모드는 오프라인/장애/로컬 재현이 필요할 때의 예외다.
- perf 측정은 로컬 `perf` 모드에서만 한다.
- 확인 필요: 비공개 저장소의 Actions 사용 시간 한도, 머지큐 지원 요금제. (GitHub 저장소는 아직 미생성)
- 정책 변경은 ADR로 기록한다.

## 6. 디스크·전원·열
- NVMe 단일이므로 빌드 캐시(`target/`, Docker 이미지)가 쌓이면 모델 로드도 느려진다. 주 1회 `docker system df`로 확인하고, 여유 100GB 미만이면 정리한다. 영구 삭제는 대상을 확인한 뒤에 한다.
- 모든 heavy 작업과 `perf`는 AC 전원에서 한다. 전원 플랜은 "OGTAN High Performance".
- 장시간 작업 중에는 `snapshot.ps1`이 GPU/CPU 온도와 사용량을 기록한다.

## 7. 구현물
| 파일 | 역할 |
|---|---|
| `07_scripts/ogmode.ps1` | `status` / `dev` / `ci` / `perf` 모드 전환 (LLM 시작·중지, 상태 기록) |
| `07_scripts/start-llm.ps1` | LLM 서버: 4스레드, 논리 0~7 고정, 우선순위 상향, GPU 잠금 |
| `07_scripts/run-job.ps1` | 작업 래퍼: 분류별 잠금, 우선순위, 코어 제한, 빌드 병렬도 제한 |
| `07_scripts/snapshot.ps1` | 자원 상태를 JSON 한 줄로 기록 |
| `~/.wslconfig` | WSL/Docker 메모리 6GB, 프로세서 8, 유휴 시 메모리 회수 |

## 8. 미확인·후속
- 긴 컨텍스트에서 VRAM/RAM 증가량 (16K, 32K 실사용)
- 병렬 빌드와 LLM 동시 실행 시 tok/s 저하율 (실부하 측정 필요, `dev` 모드 기준선 만들기)
- WSL 프로세스(vmmem)의 코어 고정은 불안정할 수 있어 `.wslconfig` 제한에 의존한다.
