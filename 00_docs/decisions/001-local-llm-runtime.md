# ADR 001: 로컬 LLM 런타임과 모델

- 날짜: 2026-12-20
- 상태: 채택 (벤치 후 파라미터 확정)

## 결정
- 런타임: llama.cpp `llama-server`를 Windows에서 직접 실행 (CUDA 13.5 빌드)
- 메인 모델: Qwen3.6-35B-A3B, UD-Q4_K_M, VRAM+RAM 하이브리드(`--n-cpu-moe`)
- 보조 모델: 4B급 소형 모델(분류/라우팅/요약), 벤치 후 선정
- 언어/도구: Python 3.12(uv), 핵심 오케스트레이터와 라우터는 Rust 후보
- Docker는 플랫폼 서비스에만 사용 (GPU 패스스루 안 함)

## 근거
- VRAM 8GB에서 MoE의 expert를 RAM으로 두는 방식이 가장 큰 모델을 현실적 속도로 돌린다.
- Ollama/LM Studio는 MoE 오프로드 제어와 자동화에 불리하고, vLLM/SGLang은 8GB VRAM에 맞지 않는다.

## 위험
- RAM 여유 부족(WSL 6GB 제한 필수), 병렬 처리량 한계, 노트북 발열.

## 재검토 조건
- 벤치 결과가 대화형 속도(약 15 tok/s)에 못 미치면 IQ4_XS 또는 Q3 계열로 낮춘다.
