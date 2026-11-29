# CLAUDE.md

Guidance for agents working in this repository.

## 팀 정보

**팀**: 개발생산성본부  
**오너**: 박상선 책임매니저  
**리포**: github.com/sparktype/debrief

**팀 구성 시 모델**: `claude-sonnet-4-6`(Sonnet 4.6)만 사용합니다.  
HMG 사내 AI에서 Opus는 지원되지 않으며, Agent 파라미터 `model: "sonnet"`으로 지정합니다.

## 프로젝트 개요

debrief는 Codex·Claude Code·Grok용 **로컬 TTS 전용** macOS Apple Silicon 서비스입니다.  
단일 Rust 실행 파일 `debrief`가 모델 설치, 헤드리스 LaunchAgent, MCP (`speak` · `install`), start-family hook/skill 배선, 합성을 담당합니다.

**Python 런타임은 제거되었습니다.** `hook_voice`, `tts_server`, pytest, FastAPI, Whisper, LLM 요약을 재도입하지 마세요.  
**Swift 소스는 제거되었습니다** (`Sources/`, `SwiftTests/`, `Package.swift`). 재도입하지 마세요.

## 툴체인 (필수)

Rust 툴체인(`rustup`)으로 빌드·테스트합니다.

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release
```

| 항목 | 값 |
|------|-----|
| 워크스페이스 | `debrief-core`(lib) · `debrief-tts`(lib) · `debrief`(bin) |
| 플랫폼 | macOS 14+, arm64 |
| 버전 | `DebriefVersion::CURRENT` = `0.8.4` (`CARGO_PKG_VERSION`, 태그 `v0.8.4`) |
| 사용자 설치 | `brew install sparktype/tap/debrief` 다음 `debrief install` (Homebrew가 GitHub Release의 프리빌트 바이너리를 받음, 소스 빌드 불필요). 소스 빌드는 `cargo build --release` |

## 규범 문서

1. `README.md` — 사용자 진입점
2. `DEVELOPER.md` — 개발·빌드·범위
3. `ONBOARDING.md` — 설치·일상 사용
4. `docs/superpowers/specs/2026-07-15-swift-single-binary-tts-design.md` — 승인 설계 (envelope speech contract는 2026-07-19로 대체, 전체 구현은 Rust 재작성으로 대체)
5. `docs/superpowers/specs/2026-07-17-menubar-resident-tts-design.md` — 이전 메뉴바 상주 (패키징은 2026-09-29 데몬 스펙으로 대체)
5a. `docs/superpowers/specs/2026-09-29-daemon-single-binary-design.md` — 헤드리스 데몬 · CLI (구현됨. 본문 식별자는 chorus)
5b. `docs/superpowers/specs/2026-10-14-communication-channels-design.md` — 다시 듣기·끊기, 결정 대기 `intent`, 모드 지침, 효과음, 압축 알림
6. `docs/superpowers/specs/2026-07-19-mcp-speak-tool-design.md` — MCP speak + install + Grok (승인; 상단 errata 참고)
7. `docs/superpowers/specs/2026-07-22-reflective-companion-design.md` — lane · emotion · 도우미 음성 (태도·타이밍은 2026-09-29 턴 브리핑으로 대체)
8. `docs/superpowers/specs/2026-09-30-rust-rewrite-design.md` — Rust 재작성: 크레이트 경계, 동기 동시성 모델, 배포 파이프라인
9. `docs/archive/` — 폐기된 Python 시대 문서 (제품 진실 아님)

## 제품 경계

**포함**

- Supertonic 3 + ONNX Runtime (`ort` crate) + 오디오 재생 (`cpal`)
- MCP `speak` (`text`, 선택 `voice`(기본 F1, companion은 세션 목소리)/`speed`(기본 0.93)/`volume`(기본 0.85)/`priority`/`lane`/`emotion`/`session`/`intent`. 매 턴 출력 토큰을 줄이려 훅 지침은 voice·speed·volume을 적지 않습니다). `intent: "decision"`(main 전용)은 결정 효과음과 함께 quiet·night·도우미 꺼짐을 뚫고 mute만 막습니다. 응답은 `{"ok":true,"mode":…}`(+`muted`, 모드가 올라갔을 때만 `reason`) + MCP `install` (`hosts`, `repair`)
- Unix domain socket + `debrief daemon`의 `ResidentService` (LaunchAgent `com.debrief.tts`, `gui/<uid>`)
- CLI: `install` / `uninstall` / `daemon` / `start` / `stop` / `restart` / `status [--line]` / `doctor` / `mute` / `session off|on|list|clear` / `mode` / `companion` / `dnd` / `mic` / `english` / `skip [--all]` / `replay [n]` / `allow|deny [id]` / `hook` / `mcp` (`speak` CLI 없음). `skip`·`replay`는 데몬 소켓 제어 명령이며, Claude·Codex·Grok의 UserPromptSubmit은 같은 세션의 지난 companion 브리핑(결정 대기 제외)을 자동으로 끊고, replay 기록은 재생된 발화 최대 10개(데몬 메모리). 설치 성공 뒤 작업 레인으로 “설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.”를 한 번 말합니다. 재생에 실패해도 설치는 성공이고 `install/chime_unavailable`을 남깁니다. 화면의 설치·시작·중지 실패는 경어와 코드(`app/command_failed`, `daemon/start_failed`, `daemon/stop_failed`, `daemon/run_failed`)이고 Debug는 `last-error.json`에만 둡니다
- Hooks (Claude/Codex): SessionStart, UserPromptSubmit, SubagentStart — speak 규약 context. PermissionRequest · Stop — 고정 문구 알림(아래). SessionEnd — 세션 상태 정리. Claude 전용 StopFailure · Notification · Elicitation · PermissionDenied · TeammateIdle · TaskCompleted — 고정 문구 알림. Claude·Codex PreCompact · PostCompact — 자동 압축만(시작 고정 문구, 끝 완료음). 사용자 프롬프트를 받은 적 없는 세션(부모 기록을 압축한 채 시작하는 Codex 서브에이전트)은 말하지 않고, 같은 세션은 2분 쿨다운. Codex 전용 Interrupt — 그 세션 브리핑 끊기. 설계는 `docs/superpowers/specs/2026-10-04-hook-notices-design.md`. Codex는 지금 `hooks.json` 인덱스의 `trusted_hash`가 맞을 때만 신뢰로 보고, 없거나 다르면 `/hooks` 검토를 안내합니다(`hooks.codex.untrusted`). `enabled = false`·`[features] hooks = false`·읽기 실패는 각각 `disabled`·`feature_disabled`·`config_unreadable`이며 미신뢰로 부르지 않습니다
- Grok 훅(`~/.grok/hooks/debrief.json`, `--source grok`): SessionStart·UserPromptSubmit·Stop·StopFailure·Notification·PermissionDenied·PreCompact·PostCompact·StopCancelled·SessionEnd. 부작용만 합니다. UserPromptSubmit은 그 세션의 지난 도우미 브리핑을 끊고 stdout은 `{}`입니다. Grok은 허용 훅의 출력을 버리므로 브리핑 계약은 스킬과 MCP에 둡니다. StopCancelled는 `user_interrupt`일 때만 브리핑을 끊습니다. `permission_prompt`는 알림이 아닙니다. PermissionRequest·SubagentStart·Elicitation·TeammateIdle·TaskCompleted·Interrupt는 설치하지 않습니다. `GROK_HOOK_EVENT`가 있으면 `--source claude`는 알림·끊기 없이 `{}`만 돌려 같은 이벤트가 두 번 나가지 않게 합니다. 집 밖 폴더는 `/hooks-trust` 전까지 훅이 돌지 않고, 훅 파일이 있을 때만 `hooks.grok.folder_untrusted`를 냅니다
- 훅 알림(에이전트가 말할 수 없는 순간): Claude 권한 요청(`permission_mode`가 auto·bypassPermissions·dontAsk면 PermissionRequest는 분류기 판정 전이라 말하지 않고, auto에서 실제로 뜬 대화상자는 Notification `permission_prompt`로 알림). Codex PermissionRequest는 자동 심사 및 다른 훅의 결정 전이라 실제 사용자 승인 대기를 확인할 수 없어 말하지 않습니다. API 오류로 중단(StopFailure), 입력 대기(Notification idle_prompt·agent_needs_input / Elicitation), 백그라운드 세션 완료·실패(Notification agent_completed), 자동 모드 거부(PermissionDenied), 에이전트가 말하지 않은 `longTurnSeconds`(기본 60) 이상 턴의 완료. 팀 이벤트(TeammateIdle·TaskCompleted)는 `teamNotices`를 켠 경우만. 잦은 유형은 쿨다운(2~5분). LLM 생성 없는 고정 문구(`lane=work`)이며 `mute`와 그 세션의 `debrief session off`로만 꺼집니다. 알림 앞에 효과음(주의·실패·완료)이 붙고 `earcons: false`로 끌 수 있습니다
- 화면 대체 출력: 데몬 소켓이 응답하지 않으면 `systemMessage`로 `debrief restart`를 안내합니다(Claude·Codex는 SessionStart·UserPromptSubmit, Grok은 SessionStart만, 세션당 10분). 음소거·전송 실패로 소리가 안 나는 훅 알림은 Claude `terminalSequence` 데스크톱 알림(OSC 777/9)
- 브리핑 리마인더(옵트인 `briefingReminder`): 말없이 `longTurnSeconds` 넘은 턴의 Stop을 한 번 되돌려 speak를 요청(Claude·Grok Stop `additionalContext`, Codex `decision: block`, `stop_hook_active`면 기존 완료 알림). quiet·night·음소거 제외. 기본 꺼짐
- 권한 중계(옵트인 `permissionRelay`): `debrief mcp`가 Claude Code 채널 능력(`claude/channel`·`claude/channel/permission`)을 선언하고, 사용자가 `--dangerously-load-development-channels server:debrief`로 고른 세션의 승인 요청을 `Application Support/debrief/permissions`에 남깁니다. `debrief allow|deny [id]` 판정을 같은 MCP 프로세스가 `notifications/claude/channel/permission`으로 돌려줍니다. 채널 이벤트(세션에 텍스트 주입)는 보내지 않습니다
- 멀티 세션: 다른 프로젝트 세션이 30분 안에 활성이면 speak 앞에 `"<프로젝트>. "`를 붙입니다(`sessionLabel`, 기본 켜짐)
- 발음 사전: 설정 `pronunciations`(단어 → 읽을 표기)를 데몬이 합성 직전에 단어 단위·대소문자 무시로 적용합니다. 사용자 항목이 없으면 debrief·Codex·Grok·MCP를 디브리프·코덱스·그록·엠씨피로 읽습니다. 같은 단어의 사용자 표기(단어 그대로 포함)가 이기고 파일은 바꾸지 않습니다
- 대기열 정리: 45초 넘게 기다린 발화는 재생 차례에 버립니다(결정 대기·다시 듣기 제외). 그때 버린 발화에 도우미 레인이 있으면 완료 효과음을 한 번 냅니다. 작업 레인은 조용합니다. 대기 중인 서브에이전트 완료가 겹치면 "서브에이전트 작업 N개가 끝났습니다." 한 줄로 합칩니다
- 방해금지 연동(옵트인 `debrief dnd on`): macOS 방해금지가 켜지면 유효 모드를 최소 quiet로 올립니다(저장된 모드는 그대로, night은 유지). `debrief doctor`의 `dnd.readable`로 판독 여부 확인. `doctor`는 호스트별 훅 이벤트 누락도 `hooks.<host>.missing`으로 알려 줍니다
- 마이크 사용 연동(옵트인 `debrief mic on`): 다른 앱이 마이크 입력을 쓰는 동안(CoreAudio 프로세스 `IsRunningInput`, macOS 14.2+) 유효 모드를 최소 quiet로 올립니다. 오디오를 녹음·분석하지 않습니다. `doctor`의 `mic.readable`·`mic.unreadable`로 판독 여부 확인
- 영어 듣기 모드(옵트인 `debrief english on`, 빠르기 `debrief english speed <0.7–2.0>`, 기본 0.9): 에이전트를 쓰며 영어 듣기에 익숙해지기 위한 모드. Claude·Codex 시작 계열 훅 지침에 쉬운 영어 브리핑을 요청하고, 고정 알림·서브에이전트 합치기·설치 완료 문구를 영어로 냅니다. 데몬은 모든 발화를 `englishSpeed`로 재생하고 발음 사전을 건너뜁니다. 합성 언어 태그는 모드와 무관하게 한글이 있으면 `<ko>`, 없으면 `<en>`. Grok은 훅 지침을 받지 않아 영어 입력 시에만 영어 브리핑. 영어 입력(STT)은 외부 앱 몫
- 세션별 음소거(`debrief session off|on`): CLI가 대기 요청(5분 만료)을 쓰고, 다음 UserPromptSubmit 훅(모든 호스트)이 자기 session id를 `session-mutes.json`에 넣거나 뺍니다(최대 64). 그 세션의 speak(결정 대기 포함)·훅 알림은 `ModePolicy::admit_request`에서 버립니다. `session` 없는 speak는 영향 없음. Claude·Codex만 확인 `systemMessage`, Grok은 `{}` 유지
- 진단·지연: `doctor`는 소켓에 실제 연결해 `socket.unreachable`을 알리고, pid는 실행 파일 이름(`proc_pidpath`)이 자신과 같을 때만 실행 중으로 봅니다(재부팅 뒤 pid 재사용). 데몬은 발화마다 대기·첫 문장 합성·첫 소리 ms를 `~/Library/Caches/debrief/latency.jsonl`(400줄 넘으면 200줄로)에 남기고 `status`가 p50/p95를 보여 줍니다
- 청취 설정: `synthesisSteps`(디노이징 단계 2–16, 기본 8. 2026-11-25 청취에서 4는 이상음, 5를 거쳐 8 유지), `prosodyPunctuation`(relieved·warm의 `.`→`!!`, `?`→`?!`, 2026-11-25 청취로 기본 켬), `nightWhisper`(night 모드 문장마다 `<whisper>`, 2026-11-25 청취 뒤 기본 꺼짐 유지)
- Skills (모든 호스트): `debrief-install` · `debrief-speak` (`debrief-setup`은 물러남: 설치 기록에 있고 내용이 그대로면 설치·복구가 지우고, 고친 파일은 남김)
- Grok: `~/.grok/config.toml` MCP + `~/.grok/hooks/debrief.json` 부작용 훅 + 스킬. 턴 브리핑 문단은 훅이 넣지 않습니다. 도구 이름 `debrief__speak` · `debrief__install`
- Gemini CLI(옵트인 `debrief install --gemini`, 이후 플래그 없는 repair·uninstall에 포함): `~/.gemini/settings.json`에 `mcpServers.debrief` + 훅. 네이티브 이름 매핑 BeforeAgent→UserPromptSubmit, AfterAgent→Stop, Notification(ToolPermission)→PermissionRequest, PreCompress→PreCompact(`HookEventName::native_name`). 훅 timeout은 밀리초(5000). 스킬은 따로 두지 않습니다(Gemini가 `~/.agents/skills` 별칭을 읽음). 도구 이름 `mcp_debrief_speak` · `mcp_debrief_install`
- 제어: `debrief mute` · `debrief companion` · `debrief mode` · `debrief doctor` · `debrief start` · `debrief stop`
- 턴 브리핑 계약: 사용자에게 보이는 턴마다 바뀐 점 + 다음 행동 한 줄 (`lane=companion`). 도우미 목소리는 세션마다 F1–M5를 돌고, 같은 `session`은 같은 목소리를 유지합니다. 설정 `companionVoice`(F1–M5)가 있으면 순환 없이 그 목소리로 고정합니다(훅 지침·알림·MCP 모두). 코드를 개발·분석한 턴의 다음 행동은 사용자가 직접 확인할 핵심(동작 변경·삭제·보안/데이터 경로·에이전트의 가정·확인/되돌리기 방법)으로 삼아 코드 오너십을 지키고 인지 부채를 줄입니다(서브에이전트·사소한 변경 제외). 새 사실도 다음 행동도 없을 때만 침묵. Claude·Codex 시작 계열 훅 context는 유효 모드 지침(focus·quiet·night·muted, quiet는 `(mic)`·`(dnd)`·`(dnd, mic)`)을 덧붙입니다. Grok은 그 문단을 훅으로 받지 않습니다. lane·emotion은 `2026-07-22-reflective-companion-design.md`

**제외**

- STT / Whisper / 마이크 녹음 (사용 중 여부 판독만 예외)
- debrief 자체 텍스트 생성(LLM 호출)이나 외부 판단 모델(`decide` 등)에 의한 요약·브리핑·침묵 판단·추천
- Python / Node / FastAPI / Prometheus / DLQ
- HTML comment speech envelope / Stop·SubagentStop speech extraction
- PreToolUse / PostToolUse
- `debrief speak` CLI와 메뉴바 앱. 실행 파일은 Homebrew 설치면 `/opt/homebrew/bin/debrief`(복사하지 않음), 소스 빌드면 `~/.local/bin/debrief` 복사본입니다. 설정은 `~/.debrief/config.json`, 모델은 `~/.debrief/models`(소켓·세션 상태·매니페스트는 Application Support)

## Speech 흐름 (MCP)

```text
호스트가 /opt/homebrew/bin/debrief(소스 빌드는 ~/.local/bin/debrief) 절대 경로로 spawn
  → debrief mcp
      → tools/call speak { text, voice, speed, volume, priority?, lane?, emotion?, session?, intent? }
      → 검증 후 UDS enqueue (ModePolicy: mute / companionEnabled / subagent / ceiling)
      → tools/call install { hosts?, repair? }  (복구·배선)
  → debrief daemon이 합성·재생 (emotion → EmotionProsody)

Claude / Codex start hooks
  → …/debrief hook --source claude|codex
      → SessionStart / UserPromptSubmit / SubagentStart
          추가 context: 턴 브리핑(what changed, next action; 코드 작업 후엔 ownership 확인) + Silence only + lane/emotion + 역할 보이스
  → PermissionRequest / Stop(+ Claude 전용 알림 이벤트) 훅은 데몬에 고정 문구 알림만 직접 보냄 (Stop에서 문장 추출은 하지 않음)
  → SessionEnd 는 세션 상태만 지움
  → SubagentStop 은 설치하지 않음

Grok
  → ~/.grok/hooks/debrief.json (--source grok): 지난 브리핑 끊기, 고정 알림, SessionStart 데몬 다운 systemMessage
  → 허용 훅 stdout은 버려지므로 턴 브리핑 문단은 넣지 않음 → 스킬 + MCP 도구 설명이 계약
  → /mcps 로 도구 갱신
  → 집 밖 폴더는 /hooks-trust
```

에이전트는 사용자에게 보이는 턴이 끝나면 MCP tool `speak`를 **한 번** 호출합니다 (한 턴에 0–1회).  
두 문장, 사용자 언어: 무엇이 바뀌었는지, 다음에 할 행동 하나(또는 기다림). 문장은 에이전트가 씁니다.  
새 사실도 다음 행동도 없으면 도구를 생략합니다 (Silence only).  
Claude Code: `mcp__debrief__speak` / `mcp__debrief__install`.  
Grok: `debrief__speak` / `debrief__install` (`search_tool` / `use_tool`).  
기본 lane은 `companion`, speed ~0.93, volume ~0.85. 도우미 목소리는 세션마다 F1–M5를 돌고, `session`이 같으면 그 목소리를 유지합니다. `session`이 없으면 이 MCP 프로세스가 받은 목소리를 씁니다. `emotion`은 닫힌 enum이며 속도는 바꾸지 않고, 볼륨(tired 0.75배·concerned 1.05배), 문장 사이 쉼(focused 0.1초~tired 1.1초), Supertonic 표현 태그(relieved `<laugh>`, warm `<breath>`, tired `<sigh>`)를 줍니다. 에이전트가 쓴 `<` `>`는 지웁니다. 재생은 문장 단위로, 첫 문장을 트는 동안 다음 문장을 합성합니다.  
서브에이전트는 사용자에게 브리핑하지 않지만, 작업이 끝나면 한 번 `priority: "subagent"`, `lane: "work"`, 사실 한 줄로 말합니다 (focus/quiet/night에서 subagent 억제).  
본문에 speech JSON·HTML 주석을 넣지 마세요. `debrief companion off`면 companion lane은 재생되지 않습니다.

설치·복구:

```bash
cargo build --release
./target/release/debrief install --repair   # 또는 --claude / --codex / --grok
```

MCP가 이미 되면 `install` 도구로 repair 가능합니다. Hook·MCP command는 HostInstaller가 `executable_url_for`가 고른 절대 경로로 merge합니다.

전송 실패·합성 실패는 `~/Library/Caches/debrief/last-error.json`에 기록되며 `debrief doctor`에 표시됩니다. 에이전트 완료는 막지 않습니다.

## 구현 규칙

1. 동작 변경 전 실패 테스트 먼저 (TDD).
2. Python·shell 런타임 래퍼를 다시 넣지 않습니다.
3. 사용자 노출 문자열은 경어체를 유지합니다.
4. 완료 주장은 `cargo test --workspace`, `cargo clippy --workspace --all-targets`와 release 빌드 성공 이후에만.
