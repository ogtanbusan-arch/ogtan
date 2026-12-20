# 워커 계약 (초안 v0.1)

상태: 초안. 관련: [routing-policy.md](routing-policy.md), [task-grades-and-data-handling.md](task-grades-and-data-handling.md)

워커가 작업을 받고 결과를 돌려주는 입출력 형식, 상태, 재시도, 타임아웃을 정한다. 구현 언어와 무관(Python 워커, Rust 오케스트레이터).

## 1. 작업(Task) 형식
```json
{
  "id": "01JABCDEF...",            
  "type": "code_review",
  "grade": "T1",
  "sensitivity": "S1",
  "route_hint": null,
  "input": { "text": "...", "files": [{"path": "src/a.py", "sha256": "..."}] },
  "constraints": {
    "max_tokens": 2048,
    "thinking": true,
    "timeout_sec": 300,
    "allow_escalation": true,
    "output_schema": "code_review.v1"
  },
  "idempotency_key": "pr-1-review-v1",
  "created_at": "2026-12-20T07:00:00Z"
}
```
| 필드 | 필수 | 설명 |
|---|---|---|
| `id` | O | 고유 ID(ULID/UUID) |
| `type` | O | 작업 유형(분류, 요약, 코드 생성, 코드 리뷰, 테스트 작성 …). 유형별 기본 규칙은 routing-policy §4 |
| `grade` | O | `T0`/`T1`/`T2`. 라우터가 **올릴 수는 있어도 내리지 못한다** |
| `sensitivity` | O | `S0`/`S1`/`S2`. `S2`는 Claude 전송 금지 |
| `route_hint` | X | 제안만. 정책이 우선 |
| `input` | O | 본문과 파일 참조(파일은 경로+해시, 본문 복사 최소화) |
| `constraints.allow_escalation` | O | 로컬 실패 시 Claude 승격 허용 여부(기본 `true`, S2는 강제 `false`) |
| `idempotency_key` | O | 같은 키의 작업은 중복 실행하지 않고 기존 결과를 반환 |

## 2. 결과(Result) 형식
```json
{
  "task_id": "01JABCDEF...",
  "status": "succeeded",
  "output": { "...": "output_schema에 맞는 객체" },
  "validation": { "schema_ok": true, "checks": [{"name": "ruff", "ok": true}] },
  "route": { "final": "local-main", "attempts": [
      {"route": "local-main", "thinking": false, "ok": false, "reason": "schema_invalid"},
      {"route": "local-main", "thinking": true,  "ok": true}
  ], "escalated": false },
  "usage": { "prompt_tokens": 812, "completion_tokens": 604, "gen_tokens_per_second": 41.2, "wall_sec": 19.4 },
  "masking": { "applied": false, "rules": [] },
  "error": null,
  "finished_at": "2026-12-20T07:00:20Z"
}
```
- `status`: `succeeded` | `failed` | `cancelled` | `deferred`(자원 모드/예산으로 대기)
- `error`: `{ "code": "...", "message": "..." }`. 메시지에 입력 본문·비밀을 넣지 않는다.
- 오류 코드(초안): `schema_invalid`, `validation_failed`, `timeout`, `sensitive_data`, `budget_exceeded`, `llm_unavailable`, `mode_blocked`, `internal`

## 3. 상태 전이
```
queued ──> running ──> succeeded
   │          │  └──> failed
   │          └──(재시도)──> running
   └──> deferred (LLM 중지 모드 / Claude 예산 초과) ──> queued
queued/running ──> cancelled
```
- 상태는 SQLite 큐(`03_workerpool/queue/`, git 제외)에 영속 저장한다.
- 오케스트레이터가 재시작되면 `running` 상태이던 작업은 `queued`로 되돌린다(멱등키로 중복 방지).

## 4. 재시도·타임아웃
| 항목 | 값(초기) | 비고 |
|---|---|---|
| 로컬 재시도 | 최대 2회 | 2회차는 thinking 켬, 실패 사유를 프롬프트에 첨부 |
| 승격 | 로컬 2회 실패 후 1회 | `allow_escalation`이 true이고 S2가 아닐 때만 |
| 작업 타임아웃 | `timeout_sec` (기본 300) | 초과 시 `timeout`. 재시도 대상 아님 |
| 모델 호출 타임아웃 | 180초 | thinking 길이에 따라 조정 |
| 큐 대기 한도 | ⚠ 미정 | `deferred` 작업의 최대 대기 |

## 5. 워커 규약
1. 워커는 **무상태**다. 필요한 모든 입력은 Task에서 받는다.
2. 외부 부수 효과(파일 쓰기, 푸시, 배포)는 워커가 직접 하지 않고 **결과로만 제안**한다. 실행은 오케스트레이터가 정책 확인 후 수행한다. (T2 작업의 부수 효과는 사용자 승인 필요)
3. 모델 출력은 항상 **스키마 검증** 후에만 사용한다. 실패하면 그대로 다음 단계에 넘기지 않는다.
4. 자원 모드를 따른다: `ci`/`perf` 모드에서는 LLM 작업을 시작하지 않고 `deferred`로 둔다.
5. 로그에는 본문 대신 해시·크기·메타데이터만 남긴다(`08_logs/routing.jsonl`).

## 6. 워커 종류 (MVP 제안)
| 워커 | 입력 | 출력 | 기본 route |
|---|---|---|---|
| `classify` | 텍스트 | 라벨, 신뢰도 | local-small/main |
| `summarize` | 텍스트 | 요약 | local-small/main |
| `code_review` | diff | 지적 목록(`file`, `line`, `severity`, `comment`) | local-main (T2는 Claude) |
| `codegen` | 명세 | 코드 + 테스트 결과 | local-main |

## 7. 열린 질문
1. 큐를 SQLite로 시작하는 것에 동의하는가(필요 시 Redis로 이전).
2. T2 작업의 부수 효과 승인 방식(채팅 승인 vs 별도 승인 단계).
3. `output_schema` 관리 위치(`03_workerpool/tasks/schemas/`).
4. 큐 대기 한도.
