# 2026-11-29 새 요구사항 검토와 개선 제안

출처: Obsidian `Personal/프로젝트/Debrief/New Requirements.md` 5개 항목.

## 1. 거짓 "권한 승인을 기다리고 있습니다." — 고침 (`71cb339`)

- 근거: `latency.jsonl`의 작업 레인 17자(=문구)·26자(=`debrief. ` + 문구) 발화가 이 세션의 자동 모드 도구 호출마다 났다. 기록 전체에서 17자 발화가 189회로 가장 많았다.
- 원인: Claude Code 2.1.332는 자동 모드 분류기가 판정하기 전에 PermissionRequest 훅을 돌린다(훅이 먼저 allow/deny할 수 있게). 대화상자가 뜨지 않아도 훅은 돈다.
- 고침: 훅 입력 공통 필드 `permission_mode`가 `auto`·`bypassPermissions`·`dontAsk`면 PermissionRequest 알림을 내지 않는다. `auto`에서 실제로 뜬 대화상자는 Notification `permission_prompt`로 같은 문구를 낸다(기본 모드에서는 PermissionRequest가 맡아 중복 없음).
- 남은 점: Codex `approvals_reviewer = "auto_review"`(자동 검토)도 같은 증상일 수 있지만 로그 증거를 찾지 못했다. Codex 훅 입력의 `permission_mode` 값이 `auto_review`를 드러내는지 실제 페이로드로 확인한 뒤 같은 규칙을 넓힌다.

## 2. 토큰 사용 검토

측정(릴리스 바이너리, Claude 기준).

| 경로 | 크기 | 빈도 | 비고 |
|------|------|------|------|
| SessionStart context | 약 1.1KB(≈280토큰) | 세션 시작·압축 뒤 | 한 번 |
| UserPromptSubmit context | 283B → 248B + UUID(≈60토큰) | 매 프롬프트 | 기록에 누적되어 긴 세션일수록 큼 |
| SubagentStart context | 약 340B | 서브에이전트마다 | |
| MCP 도구 정의 | 약 2.6KB | Claude는 지연 로드, Codex는 항상 | |
| 스킬 | 설명 한 줄만 목록에 | 호출 시 본문 2.4KB | 브리핑에 스킬 호출은 불필요 |
| speak 호출 | 출력 60–100토큰 + 추가 추론 1회 | 매 턴 | **가장 큰 비용** |

- 한 턴의 실제 비용은 주입 문맥보다 speak 도구 호출 자체다. 출력 토큰(인자)과, 도구 결과 뒤 모델이 한 번 더 돈다(캐시 읽기라 싸지만 0은 아님).
- 고침(`8978bee`): `voice`·`speed`·`volume`을 선택 인자로 바꿔 서버가 채운다(companion은 원래 세션 목소리를 씀). 프롬프트마다의 지침과 스킬 표에서 목소리·속도·볼륨을 뺐다. 호출마다 인자 3–4개(≈15–20 출력 토큰)를 줄인다.
- 다음 방향(결정 필요).
  1. `promptReminder` 설정: UserPromptSubmit 줄을 끄거나 N턴마다만 넣기. SessionStart는 압축 뒤에도 다시 돌아 계약을 잃지 않는다. 위험은 긴 세션에서 브리핑을 잊는 것.
  2. Codex용 도구 설명 축약: Codex는 도구 정의를 매 요청에 싣는다. speak 설명(약 700B)을 SessionStart와 겹치지 않게 줄일 수 있다.
  3. Stop 훅에서 마지막 메시지 추출로 speak 호출 자체를 없애는 방법은 토큰이 가장 적지만 제품 경계(Stop 문장 추출 제외)를 바꿔야 한다.

## 3. 스킬·훅 최적화 — 진행함

- 권한 알림 오발화 제거(1번), 프롬프트마다 지침 축약, speak 인자 기본값, 스킬 표 갱신(`plugins/debrief/skills/speak/SKILL.md` 재생성).

## 4. 더 지능적인 인터페이스 제안 (debrief는 LLM을 부르지 않는다는 경계 안에서)

1. **권한 알림에 도구 이름**: 페이로드의 `tool_name`으로 "Bash 명령 권한을 기다리고 있습니다."처럼 무엇을 승인할지 말한다. 화면을 보지 않고도 판단할 수 있다.
2. **세션 요약 다시 듣기(`debrief recap [session]`)**: 그 세션의 지난 브리핑 N개를 이어 읽는다. 생성 없이 기록만 쓴다. 자리를 비웠다 돌아왔을 때 한 번에 따라잡는다.
3. **돌아왔을 때 결정 대기 먼저**: 쌓인 `intent=decision`을 다시 묻는 "결정 대기 N건" 한 줄. 지금은 45초 대기열 정리에서 결정만 남는다.
4. **위험 등급 브리핑**: 에이전트가 `intent`에 `review`(사용자가 직접 확인할 변경)를 더 쓸 수 있게 하고 다른 효과음을 붙인다. 코드 오너십 확인을 귀로 구분한다.
5. **전역 단축키**: `skip`·`replay`를 키 하나로. 메뉴바 앱은 제외 범위이므로 Karabiner·Raycast 예시 설정으로만 안내.

## 5. OpenRouter TTS 검토

- OpenRouter는 OpenAI 호환 `POST /api/v1/audio/speech`(모델 목록 `/api/v1/audio/speech/models`)를 제공한다. GPT-4o Mini TTS, Gemini Flash TTS, Voxtral Mini TTS, Qwen3 TTS, ElevenLabs 등. 가격은 모델별(예: Gemini Flash Lite TTS 입력 $0.50 / 오디오 출력 $6 per 1M 토큰).
- 장점: 목소리 품질·표현(자연어로 어조 지시), 영어 듣기 모드의 원어민 음성.
- 단점: "로컬 TTS 전용" 제품 경계와 충돌. 브리핑 문장(코드 내용 포함 가능)이 외부로 나감, API 키 관리, 네트워크 지연(현재 첫 소리 p50 ≈1.5초보다 느릴 가능성), 오프라인 불가, 비용.
- 권고: 기본으로 채택하지 않는다. 쓴다면 옵트인 `ttsBackend: "openrouter"`(영어 모드 전용 등)로 두고, 실패 시 Supertonic으로 되돌아가는 구조. 경계 변경이므로 사용자 결정이 먼저다.
