# 설정을 vox ui로 옮기기 (CLI 설정 명령 제거)

2026-12-17 · 승인됨

## 의도

설정은 한 곳, `vox ui`에서만 바꾼다. 지금은 설정마다 `vox mute`, `vox briefing start on`, `vox english level B1` 같은 명령을 외워야 한다. 사용자는 CLI 설정 명령을 없애도 된다고 정했다.

이 작업 다음에 `2026-12-17-multi-engine-tts-design.md`(언어별 모델 선택)를 음성 탭에 붙인다.

## 목표

- CLI로 하던 설정을 모두 `vox ui`의 탭 네 개에서 바꾼다. 저장은 지금처럼 `ConfigurationCommands::apply_*`를 거친다(같은 검증·같은 파일).
- CLI 설정 명령은 없앤다. 옛 명령을 입력하면 "이 설정은 `vox ui`에서 바꿔 주세요."를 출력하고 종료 코드 64.
- 훅 지침·스킬·계약 테스트·문서·도움말을 `vox ui` 기준으로 맞춘다.

## 비목표

- CLI가 없던 설정(`sessionLabel`, `teamNotices`, `longTurnSeconds`, `briefingReminder`, `earcons`, `pronunciations`, `permissionRelay`, `nightWhisper` 등)을 UI에 새로 넣는 것.
- 제어·진단 명령 변경.

## 남기는 명령 (설정이 아님)

- `vox session off|on|list|clear` — Claude Code 안에서 `! vox session off`로 쓰는 세션 제어. `!` 명령은 키 입력을 받지 못해 화면으로 옮길 수 없다.
- `ui`, `status`, `doctor`, `start`, `stop`, `restart`, `skip`, `replay`, `allow`, `deny`, `install`, `init`, `uninstall`, `hook`, `mcp`, `daemon`, `help`.

## 없애는 명령

`mute`, `mode`, `companion`, `dnd`, `mic`, `voice …`(고정·순환·목록·미리 듣기), `briefing …`(방식·시작·압축 후·진행), `english …`(켜기·속도·수준·용어·반복·영한·쉼·목소리).

## 화면

`Tab`/`Shift+Tab`(또는 숫자 `1`–`4`)으로 탭을 넘긴다. 위 상태 박스(데몬·모델·첫 소리)와 아래 도움말 줄은 지금 그대로.

```text
 [기본]  브리핑   영어   음성
┌ 기본 ───────────────────────────────┐
│ ▸ 음소거          꺼짐               │
│   모드            ‹ normal ›        │
│   도우미 음성      켜짐               │
│   방해금지 연동    꺼짐               │
│   마이크 연동      꺼짐               │
└─────────────────────────────────────┘
```

| 탭 | 항목 | 값 바꾸기 (←→) | 저장 경로 |
|----|------|----------------|-----------|
| 기본 | 음소거 · 도우미 음성 · 방해금지 연동 · 마이크 연동 | 켜짐/꺼짐 | `apply_mute`·`apply_companion`·`apply_dnd`·`apply_mic` |
| 기본 | 모드 | normal·focus·quiet·verbose·night 순환 | `apply_mode` |
| 브리핑 | 방식 | summary·explain·learn·review 순환 | `apply_briefing(Style)` |
| 브리핑 | 시작 브리핑 | 매번·복잡한 작업·꺼짐 순환 | `apply_briefing(StartAlways / Start(true) / Start(false))` |
| 브리핑 | 압축 후 브리핑 | 켜짐/꺼짐 | `apply_briefing(Resume)` |
| 브리핑 | 진행 알림 간격 | 10초씩, 0은 꺼짐 (CLI와 같은 범위) | `apply_briefing(Progress)` |
| 영어 | 영어 듣기 | 켜짐/꺼짐 | `apply_english` |
| 영어 | 속도 | 0.05씩, 0.7–2.0 | `apply_english_speed` |
| 영어 | 수준 | A2·B1·B2 순환 | `apply_briefing(Level)` |
| 영어 | 용어 설명 · 반복 · 영한 | 켜짐/꺼짐 | `apply_briefing(Terms / Repeat / Bilingual)` |
| 영어 | 문장 사이 쉼 | 100ms씩, 0–5000 | `apply_briefing(Shadowing)` |
| 음성 | 도우미 목소리 | 세션마다 순환 + Qwen 화자 순환 (지금 `vox ui` 그대로) | `apply_briefing(CompanionVoice)` |
| 음성 | 영어 목소리 | rotate + 영어 목소리 순환 (지금 `vox english voice` 목록) | `apply_briefing(EnglishVoice)` |

- `p` 미리 듣기는 음성 탭에서 선택한 줄의 목소리로(지금 `request_voice_preview`). 다른 탭에서는 도우미 목소리로.
- 숫자 항목은 범위 끝에서 멈춘다(순환하지 않는다).
- 음성 탭은 다음 작업에서 한국어 모델·영어 모델 줄이 더해진다.
- 기본 화면 폭 60칸에서 모든 탭의 테두리가 맞아야 한다(한글 폭).

## 함께 바꾸는 곳

- `VoxCommand`의 설정 변형과 파서, 도움말(`usage_text`), 그것만 쓰던 `CliMessages`.
- 훅 지침 "User controls: vox mute, vox mode, vox companion." → "User controls: vox ui."(`voice_catalog.rs`), 스킬 템플릿(`embedded_templates.rs`), 훅 계약 테스트.
- `vox status`가 안내하는 명령 문구가 있으면 `vox ui`로.
- `README.md`·`ONBOARDING.md`·`CLAUDE.md`·`DEVELOPER.md`.

## 빌더에게 맡김

- 탭·항목 자료 구조, 키 배치의 세부(단, 위 키는 지킨다), 문구(경어체).
