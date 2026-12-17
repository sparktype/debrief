# vox ui 빠른 설정 화면 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `vox ui`로 ratatui 박스 화면을 띄워 상태 한 줄과 빠른 설정 7개를 키보드로 바꾸고 즉시 저장한다.

**Architecture:** `crates/vox/src/ui.rs` 하나에 상태(`QuickSettings`)·키 처리·그리기를 둔다. 값 변경은 모두 `vox_core::ConfigurationCommands::apply_*`를 호출해 CLI와 같은 검증·저장을 쓴다. `main.rs`는 `VoxCommand::Ui`를 받아 터미널을 열고 루프를 돈다.

**Tech Stack:** Rust, ratatui 0.30 (crossterm 0.29 백엔드, ratatui가 re-export하는 `ratatui::crossterm` 사용), 테스트는 `ratatui::backend::TestBackend` + `tempfile`.

**Spec:** `docs/superpowers/specs/2026-12-17-quick-settings-tui-design.md`

## Global Constraints

- 새 의존성은 `crates/vox/Cargo.toml`에만: `ratatui = "0.30"`, dev `tempfile = "3"`. `vox-core`·`vox-tts`는 건드리지 않는다(파서 한 줄 제외).
- 사용자 노출 문자열은 경어체.
- 새 소스 파일 첫 줄은 한 줄 한국어 주석.
- 인자 없는 `vox`는 지금처럼 도움말.
- 완료 주장 전: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build --release`.

## Review Focus

1. 설정 파일이 깨져 있음(`load_strict` 실패) → 화면은 뜨고 하단에 경어체 오류, 값은 안 바뀜. Task 2 테스트로 고정.
2. 한글 라벨 폭 → 박스 오른쪽 테두리가 모든 줄에서 같은 열. Task 3 테스트로 고정.
3. 패닉·Ctrl+C 시 터미널 복구 → `ratatui::init()`이 패닉 훅을 설치하므로 그것을 쓰고, Ctrl+C는 `q`와 같이 처리. Task 4 수동 확인.
4. stdout이 터미널이 아님(`vox ui | cat`) → 화면 없이 안내 후 종료 코드 1. Task 4.
5. 데몬이 꺼져 있을 때 `p` 미리 듣기 → 하단에 실패 문구만, 화면 유지. Task 4.

---

### Task 1: `vox ui` 명령 파싱

**Files:**
- Modify: `crates/vox-core/src/vox_command.rs` (enum `VoxCommand`, `parse`, `usage_text`, 테스트 모듈)

**Interfaces:**
- Produces: `VoxCommand::Ui` (인자 없음)

- [ ] **Step 1: 실패 테스트** — 기존 파서 테스트 옆에
  `assert_eq!(parse(&["ui"]), Ok(VoxCommand::Ui));`, `assert!(parse(&["ui", "x"]).is_err());`, `assert!(VoxCommand::usage_text().contains("vox ui"));`
- [ ] **Step 2: 실패 확인** — `cargo test -p vox-core vox_command` → 컴파일 실패(`Ui` 없음)
- [ ] **Step 3: 구현** — `VoxCommand::Ui` 추가, `"ui"`는 꼬리 인자 없을 때만 허용(다른 무인자 명령과 같은 방식). 도움말 "음성 설정" 맨 위에 `  vox ui                         빠른 설정 화면 (박스 UI)`. `main.rs`의 `run_command` match에는 임시로 `VoxCommand::Ui => 0`을 넣어 컴파일을 맞춘다(Task 4에서 교체).
- [ ] **Step 4: 통과 확인** — `cargo test -p vox-core vox_command` PASS
- [ ] **Step 5: 커밋** — `feat(cli): vox ui 명령 파싱`

### Task 2: 빠른 설정 상태와 키 처리

**Files:**
- Create: `crates/vox/src/ui.rs`
- Modify: `crates/vox/Cargo.toml`(`ratatui = "0.30"`, `[dev-dependencies] tempfile = "3"`), `crates/vox/src/main.rs`(`mod ui;`)

**Interfaces:**
- Produces:
  - `pub enum Item { Mute, Mode, Companion, Voice, English, Dnd, Mic }`, `Item::ALL: [Item; 7]`(화면 순서), `fn label(self) -> &'static str`(“음소거”, “모드”, “도우미 음성”, “도우미 목소리”, “영어 듣기”, “방해금지 연동”, “마이크 연동”)
  - `pub struct QuickSettings { pub selected: usize, pub config: vox_core::VoxConfiguration, pub message: Option<String>, home: PathBuf }`
  - `QuickSettings::load(home: &Path) -> Self` — `VoxConfiguration::load(&VoxPaths::for_home(home).config_url)`
  - `fn value_text(&self, item: Item) -> String` — 불리언은 “켜짐/꺼짐”, 모드는 `mode.as_str()`, 목소리는 `companion_voice` 없으면 “세션마다 순환”
  - `pub enum Action { Up, Down, Next, Prev, Preview, Quit }`, `fn action_for(key: KeyEvent) -> Option<Action>` — ↑/k Up, ↓/j Down, →/l/Enter/Space Next, ←/h Prev, p Preview, q/Esc/Ctrl+C Quit
  - `fn apply(&mut self, action: Action) -> bool` — Quit이면 false, 나머지 true. Up/Down은 7개 안에서 순환.
- Next/Prev 규칙: 불리언 항목은 둘 다 `apply_*(Some("toggle"), home)`. 모드는 `normal→focus→quiet→verbose→night` 순환(Prev는 역방향) 후 `apply_mode(Some(mode))`. 목소리 후보는 `[None] + VoxCommand::english_voices()`를 Some으로, 순환 후 `apply_briefing(BriefingSetting::CompanionVoice(v), home)`. 성공하면 `config`를 반환값으로 교체하고 `message = None`, 실패하면 `config` 유지하고 `message = Some("설정을 저장하지 못했습니다. vox doctor로 확인해 주세요.")`. Preview는 Task 4가 채우므로 여기선 no-op.

- [ ] **Step 1: 실패 테스트** (`ui.rs` `#[cfg(test)]`, `tempfile::tempdir()`를 home으로)
  - `down_wraps_after_last_item`: selected 6에서 Down → 0, 0에서 Up → 6
  - `next_on_mute_saves_toggle`: Mute에서 Next → `config.muted == true`이고 `VoxConfiguration::load(config_url).muted == true`
  - `mode_cycles_forward_and_back`: Mode에서 Next → `focus`, Prev 두 번 → `night`
  - `voice_cycles_from_rotation_to_first_speaker`: Voice에서 Next → `companion_voice == Some(english_voices()[0])`, Prev → `None`
  - `broken_config_shows_message_and_keeps_value`: config 파일에 `"{"` 쓰고 Mute Next → `muted == false`, `message.is_some()`
  - `quit_returns_false`
- [ ] **Step 2: 실패 확인** — `cargo test -p vox ui::` 실패
- [ ] **Step 3: 구현** — 위 Interfaces 그대로
- [ ] **Step 4: 통과 확인** — `cargo test -p vox ui::` PASS
- [ ] **Step 5: 커밋** — `feat(ui): 빠른 설정 상태와 키 처리`

### Task 3: 박스 화면 그리기

**Files:**
- Modify: `crates/vox/src/ui.rs`

**Interfaces:**
- Consumes: `QuickSettings`, `Item`
- Produces: `pub fn draw(frame: &mut ratatui::Frame, state: &QuickSettings, status: &str)`

레이아웃: 세로 3칸 — 상태 `Block::bordered().title(format!(" vox {} ", VoxVersion::CURRENT))` 높이 3에 `status` 한 줄, 설정 `Block::bordered().title(" 빠른 설정 ")` 높이 9에 항목 7줄(선택 줄 앞 `▸ `, 아니면 두 칸, 라벨은 폭 16으로 맞춤, 순환 항목 값은 `‹ 값 ›`, 선택 줄은 반전 스타일), 마지막 한 줄은 `message`가 있으면 그것, 없으면 `↑↓ 이동 · ←→/Enter 변경 · p 목소리 미리 듣기 · q 닫기`. 라벨 폭 맞춤은 문자 수가 아니라 `unicode-width` 표시 폭으로(ratatui `Line::width()` 사용).

- [ ] **Step 1: 실패 테스트** — `TestBackend::new(60, 14)`로 `Terminal::draw(|f| draw(f, &state, "vox normal"))`
  - `renders_boxes_and_all_labels`: 버퍼 문자열에 “빠른 설정”, 7개 라벨, “vox normal”, “q 닫기” 모두 포함
  - `right_border_aligned_with_korean_labels`: 설정 박스 각 행의 59열 심볼이 `│`(위·아래 모서리 행은 `┐`/`┘`)
  - `message_replaces_help_line`: `message = Some("x")`면 마지막 줄에 “x”, “q 닫기” 없음
- [ ] **Step 2: 실패 확인** — `cargo test -p vox ui::` 실패
- [ ] **Step 3: 구현** — 위 레이아웃
- [ ] **Step 4: 통과 확인** — PASS
- [ ] **Step 5: 커밋** — `feat(ui): 박스 화면 그리기`

### Task 4: 터미널 루프와 미리 듣기 연결

**Files:**
- Modify: `crates/vox/src/ui.rs`, `crates/vox/src/main.rs`(`VoxCommand::Ui` 분기, `VoicePreview` 분기)

**Interfaces:**
- Consumes: Task 2·3 전부
- Produces: `pub fn run(home: &Path, status: String, preview: fn(&Path, String) -> Result<(), &'static str>) -> i32`, `main.rs`의 `fn request_voice_preview(home: &Path, voice: String) -> Result<(), &'static str>`

- [ ] **Step 1: 미리 듣기 추출** — `main.rs` `VoicePreview` 분기 본문을 `request_voice_preview`로 옮긴다. 음소거면 `Err("음소거 중입니다.")`, 전송 실패면 `Err("미리 듣기를 요청하지 못했습니다. vox doctor로 연결을 확인하세요.")`. 기존 분기는 이를 호출해 `eprintln!` 후 1/0을 돌려준다(동작 동일). `main.rs`의 `Ui` 분기는 `live_diagnostics(home).status_line(UnixSocketClient::new(paths.socket_url).is_reachable())`를 계산해 `ui::run(home, status, request_voice_preview)`를 호출한다. Preview 액션: `companion_voice`가 있으면 그 목소리, 없으면 `english_voices()[0]`; 실패 문구는 `message`로.
- [ ] **Step 2: `run` 구현** — `std::io::IsTerminal`로 stdout이 터미널이 아니면 `eprintln!("vox ui는 터미널에서 실행해 주세요.")` 후 1. 아니면 `ratatui::init()` → 루프(`status`는 받은 값 그대로, 자동 갱신 없음) → `crossterm::event::read()`의 `KeyEventKind::Press`만 처리 → Quit이면 `ratatui::restore()` 후 0.
- [ ] **Step 3: 테스트·린트** — `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` PASS
- [ ] **Step 4: 수동 확인** — `cargo build --release && ./target/release/vox ui`: 7개 항목 이동·변경, 다른 터미널에서 `vox status`로 값 반영 확인, `p`로 소리, `q`·Esc·Ctrl+C로 깨끗이 종료, `./target/release/vox ui | cat`은 안내 후 종료. 데몬 끈 상태(`vox stop`)에서 `p` → 하단 실패 문구.
- [ ] **Step 5: 문서** — `README.md`·`ONBOARDING.md`의 설정 명령 목록과 `CLAUDE.md` CLI 줄에 `ui` 한 줄 추가
- [ ] **Step 6: 커밋** — `feat(ui): vox ui 터미널 루프와 미리 듣기 연결`
