# 설정 UI 전환 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** CLI 설정 명령을 없애고 모든 설정을 `vox ui`의 탭 네 개(기본·브리핑·영어·음성)에서 바꾸게 한다.

**Architecture:** `crates/vox/src/ui.rs`의 `Item`을 탭별 항목으로 넓히고 `Tab`을 더한다. 값 변경은 계속 `ConfigurationCommands::apply_*`. CLI 파서는 없앤 명령 이름을 `VoxCommand::MovedToUi`로 돌려 안내 후 64로 끝낸다.

**Tech Stack:** Rust, ratatui 0.30, `TestBackend`, `tempfile`.

**Spec:** `docs/superpowers/specs/2026-12-17-settings-ui-design.md`

## Global Constraints

- 사용자 노출 문자열은 경어체. 옛 명령 안내 문구는 정확히 `이 설정은 vox ui에서 바꿔 주세요.` 종료 코드 64.
- 남기는 명령: `session`, `ui`, `status`, `doctor`, `start`, `stop`, `restart`, `skip`, `replay`, `allow`, `deny`, `install`, `init`, `uninstall`, `hook`, `mcp`, `daemon`, `help`.
- 없애는 명령 이름: `mute`, `mode`, `companion`, `dnd`, `mic`, `voice`, `briefing`, `english`.
- 화면 폭 60칸에서 모든 탭의 오른쪽 테두리가 정렬된다.
- 완료 전: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build --release`.

## Review Focus

1. 탭을 바꿀 때 선택 줄 → 새 탭의 0번으로. 항목 수가 다른 탭에서 범위를 벗어나지 않는다. Task 1 테스트.
2. 숫자 항목이 범위 끝에서 멈춘다(속도 0.7·2.0, 쉼 0·5000, 진행 0·600). Task 1 테스트.
3. 깨진 설정 파일에서 어느 탭의 변경도 값을 바꾸지 않고 하단에 JSON 안내. 기존 테스트가 모든 항목 경로를 타는지 Task 1에서 하나 더.
4. 옛 명령에 인자가 붙어 있어도(`vox english level B1`) 같은 안내와 64. Task 3 테스트.
5. 훅 지침에 옛 명령 이름이 남지 않는다(`vox mute` 등). Task 4 테스트.

---

### Task 1: 탭과 모든 설정 항목 (상태·키 처리)

**Files:** Modify `crates/vox/src/ui.rs`

**Interfaces:**
- Produces:
  - `pub enum Tab { Basic, Briefing, English, Voice }`, `Tab::ALL: [Tab; 4]`, `fn title(self) -> &'static str`("기본"·"브리핑"·"영어"·"음성"), `fn items(self) -> &'static [Item]`
  - `Item`을 다음으로 바꾼다(라벨): 기본 `Mute`("음소거") `Mode`("모드") `Companion`("도우미 음성") `Dnd`("방해금지 연동") `Mic`("마이크 연동") / 브리핑 `BriefingStyle`("방식") `BriefingStart`("시작 브리핑") `BriefingResume`("압축 후 브리핑") `Progress`("진행 알림 간격") / 영어 `English`("영어 듣기") `EnglishSpeed`("속도") `EnglishLevel`("수준") `Terms`("용어 설명") `Repeat`("반복") `Bilingual`("영한") `Shadowing`("문장 사이 쉼") / 음성 `Voice`("도우미 목소리") `EnglishVoice`("영어 목소리"). `Item::ALL`은 없앤다.
  - `QuickSettings`에 `pub tab: usize` 추가. `selected`는 그 탭 안의 위치. `fn item(&self) -> Item`은 `Tab::ALL[tab].items()[selected]`.
  - `Action`에 `NextTab`, `PrevTab`, `GoTab(usize)` 추가. 키: `Tab` → NextTab, `Shift+Tab`(`KeyCode::BackTab`) → PrevTab, `'1'..='4'` → GoTab(0..=3). 탭이 바뀌면 `selected = 0`.
- 값 규칙(Next/Prev):
  - 방식: summary→explain→learn→review 순환 → `apply_briefing(Style(v))`
  - 시작 브리핑: 매번(`briefing_start && briefing_start_always`)→복잡한 작업(`briefing_start && !always`)→꺼짐 순환 → `StartAlways` / `Start(true)` / `Start(false)`. 표시 "매번"·"복잡한 작업"·"꺼짐"
  - 압축 후 브리핑·용어 설명·반복·영한: 켜짐/꺼짐 → `Resume`·`Terms`·`Repeat`·`Bilingual`
  - 진행 알림 간격: ±10, 0..=600에서 멈춤 → `Progress`. 표시 "꺼짐" 또는 "90초"
  - 영어 듣기: `apply_english(Some("toggle"))`
  - 속도: ±0.05, 0.7..=2.0에서 멈춤, 소수 둘째 자리로 반올림 → `apply_english_speed(&format!("{v:.2}"))`. 표시 "0.90"
  - 수준: A2→B1→B2 순환 → `Level`
  - 문장 사이 쉼: ±100, 0..=5000에서 멈춤 → `Shadowing`. 표시 "1800ms"
  - 영어 목소리: `["rotate"] + VoxCommand::english_voices()` 순환 → `EnglishVoice`. 표시 rotate는 "순환"
  - 나머지는 지금 그대로.
- `p` 미리 듣기 목소리: 선택 항목이 `EnglishVoice`면 영어 목소리(rotate면 `english_voices()[0]`), 아니면 지금 규칙.

- [ ] **Step 1: 실패 테스트** (기존 테스트는 `Item::ALL` 대신 탭을 쓰도록 고친다)
  - `tab_switch_resets_selection`: Basic에서 selected 4 → NextTab → `tab == 1 && selected == 0`; PrevTab 두 번 → `tab == 3`; GoTab(2) → `tab == 2`
  - `briefing_style_cycles`: 기본 explain에서 Next → 저장값 "learn", Prev 두 번 → "summary"
  - `briefing_start_cycles_three_states`: 기본(start true, always false)에서 Next → 꺼짐(start false), Next → 매번(start true, always true)
  - `progress_stops_at_bounds`: 저장값 0에서 Prev → 0, 600에서 Next → 600, 90에서 Next → 100
  - `english_speed_steps_and_clamps`: 0.9 Next → 0.95, 2.0 Next → 2.0, 0.7 Prev → 0.7
  - `shadowing_steps_and_clamps`: 1800 Next → 1900, 5000 Next → 5000
  - `english_level_cycles`: B1 Next → B2, Next → A2
  - `english_voice_cycles_from_rotate`: rotate Next → `english_voices()[0]`
  - `broken_config_blocks_every_tab`: 깨진 파일에서 탭마다 첫 항목 Next → 파일 내용이 `"{"` 그대로, `message`에 "JSON 형식"
  - `digit_and_tab_keys_map_to_tab_actions`: `'3'` → `GoTab(2)`, `KeyCode::Tab` → NextTab, `KeyCode::BackTab` → PrevTab
- [ ] **Step 2: 실패 확인** — `cargo test -p vox ui::` 컴파일 실패
- [ ] **Step 3: 구현** — 위 규칙. 숫자 범위 상수는 ui.rs 안에.
- [ ] **Step 4: 통과 확인** — `cargo test -p vox ui::` PASS
- [ ] **Step 5: 커밋** — `feat(ui): 탭과 모든 설정 항목`

### Task 2: 탭 막대 그리기

**Files:** Modify `crates/vox/src/ui.rs`

**Interfaces:**
- Consumes: Task 1의 `Tab`, `QuickSettings.tab`
- `draw`: 상태 박스 아래 한 줄 탭 막대 ` [기본]  브리핑   영어   음성` (현재 탭만 대괄호 + 반전), 그 아래 설정 박스 제목은 현재 탭 이름, 높이는 가장 긴 탭(영어 7개) + 2로 고정해 탭을 바꿔도 화면이 흔들리지 않게. 도움말: `↑↓ 이동 · ←→ 변경 · Tab 탭 · p 듣기 · r 재시작 · i 설치 · q 닫기`가 60칸을 넘으면 `p 듣기`를 빼지 말고 두 줄로(하단 2줄).

- [ ] **Step 1: 실패 테스트** — `TestBackend::new(60, 20)`
  - `tab_bar_marks_current_tab`: tab 1이면 탭 줄에 "[브리핑]"과 "기본" 포함
  - `every_tab_keeps_right_border`: 탭 0..4마다 설정 박스의 모든 행 59열이 `│`(모서리 `┐`/`┘`)
  - `every_tab_shows_its_labels`: 탭마다 그 탭의 모든 라벨 포함
  - `help_mentions_tab_key`: "Tab 탭" 포함
- [ ] **Step 2: 실패 확인** — `cargo test -p vox ui::`
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인**
- [ ] **Step 5: 커밋** — `feat(ui): 탭 막대와 탭별 설정 박스`

### Task 3: CLI 설정 명령 제거

**Files:** Modify `crates/vox-core/src/vox_command.rs`, `crates/vox/src/main.rs`

**Interfaces:**
- Produces: `VoxCommand::MovedToUi`(인자 없음), `CliMessages::MOVED_TO_UI = "이 설정은 vox ui에서 바꿔 주세요."`
- 지울 것: 변형 `Mute`·`Mode`·`Companion`·`Dnd`·`Mic`·`English`·`EnglishSpeed`·`VoiceList`·`VoicePreview`·`Briefing`, `parse_briefing`, 해당 파서 분기, 도움말의 "음성 설정" 묶음(대신 `vox ui  설정 화면 (모든 설정)` 한 줄과 `vox session …` 줄만), 이것들만 쓰던 `CliMessages` 항목(`MUTED`·`UNMUTED`·`COMPANION_*`·`DND_*`·`MIC_*`·`ENGLISH_OFF`·`current_mode`·`mode_set`·`english_on`·`english_speed_set`·`english_speed_invalid` — 다른 사용처를 `grep`으로 확인하고 남는 것만 지운다). `main.rs`의 해당 분기와, 쓰지 않게 된 `print_configuration_result`(사용처가 남으면 유지).
- 남길 것: `VoxCommand::english_voices()`(ui가 씀), `request_voice_preview`(ui가 씀), `BriefingSetting`·`apply_*`(ui가 씀).
- 파서: 첫 인자가 없앤 이름 8개 중 하나면 꼬리 인자와 상관없이 `Ok(VoxCommand::MovedToUi)`. `main.rs`는 `eprintln!(MOVED_TO_UI)` 후 64.

- [ ] **Step 1: 실패 테스트** — `vox_command.rs` 테스트: 이름 8개 × (인자 없음, `["english","level","B1"]` 같은 인자 있음) → `MovedToUi`; `usage_text()`에 "vox mute"·"vox briefing"·"vox english" 없음, "vox ui"·"vox session" 있음. 기존 설정 명령 파서 테스트는 지운다.
- [ ] **Step 2: 실패 확인** — `cargo test -p vox-core vox_command`
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인** — `cargo test -p vox-core vox_command`, `cargo build -p vox`(main.rs 컴파일)
- [ ] **Step 5: 커밋** — `feat(cli)!: 설정 명령을 없애고 vox ui로 안내`

### Task 4: 훅 지침·스킬 문구

**Files:** Modify `crates/vox-core/src/voice_catalog.rs:344` 주변과 `:685` 테스트, `crates/vox-core/src/embedded_templates.rs:212` 주변과 `:428` 테스트, `crates/vox/src/main.rs:442`(Task 3에서 지워졌으면 생략)

- 훅 지침 끝 문장 → `User controls: vox ui.`
- 스킬 템플릿 Controls 줄 → ``Controls: `vox ui` (settings), `vox skip [--all]`, `vox replay [n]`, `vox doctor`.``

- [ ] **Step 1: 실패 테스트** — 두 테스트의 `contains("vox mute")`를 `contains("vox ui")`와 `!contains("vox mute")`·`!contains("vox mode")`·`!contains("vox companion")`로 바꾼다
- [ ] **Step 2: 실패 확인** — `cargo test -p vox-core voice_catalog embedded_templates`
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인** — `cargo test --workspace`(계약 테스트 `codex_hook_skill_contract` 포함)
- [ ] **Step 5: 커밋** — `feat(hooks): 설정 안내를 vox ui로`

### Task 5: 문서와 최종 확인

**Files:** `README.md`, `ONBOARDING.md`, `CLAUDE.md`, `DEVELOPER.md`

- [ ] **Step 1:** 없앤 명령의 사용 예·표를 `vox ui` 탭 안내로 바꾼다. `CLAUDE.md` CLI 줄에서 없앤 명령을 빼고 `ui` 설명에 탭 네 개를 적는다. "`vox mute`와 그 세션의 `vox session off`로만 꺼집니다" 같은 문장은 "`vox ui`의 음소거와 …"로.
- [ ] **Step 2:** `grep -rn "vox mute\|vox mode\|vox companion\|vox dnd\|vox mic\|vox voice\|vox briefing\|vox english" README.md ONBOARDING.md CLAUDE.md DEVELOPER.md crates` → 남은 것이 없거나 의도한 것(옛 명령 안내 테스트)뿐.
- [ ] **Step 3:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build --release` PASS.
- [ ] **Step 4:** 수동 — 임시 `VOX_HOME`, 창 크기 24x80, 커서 위치 질의(`ESC[6n`)에 응답하는 pty로 `vox ui`: `2`→브리핑 탭, `j`·`l`로 시작 브리핑 변경, `Tab`→영어 탭 속도 `l` → config의 `englishSpeed` 0.95. `vox mute` → 안내 문구와 64.
- [ ] **Step 5: 커밋** — `docs: 설정은 vox ui에서`
