// vox ui: 모든 설정을 탭별 박스 화면에서 키보드로 바꾸는 설정 TUI

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use vox_core::configuration::BriefingSetting;
use vox_core::tts_engine::TtsEngine;
use vox_core::{
    ConfigurationCommandError, ConfigurationCommands, VoxCommand, VoxConfiguration, VoxMode,
    VoxPaths, VoxVersion,
};

const MODES: [VoxMode; 5] = [
    VoxMode::Normal,
    VoxMode::Focus,
    VoxMode::Quiet,
    VoxMode::Verbose,
    VoxMode::Night,
];
const SAVE_FAILED: &str = "설정을 저장하지 못했습니다. vox doctor로 확인해 주세요.";
const CORRUPT: &str =
    "설정 파일을 읽지 못했습니다. ~/.vox/config.json의 JSON 형식을 확인해 주세요.";

const STYLES: [&str; 4] = ["summary", "explain", "learn", "review"];
const LEVELS: [&str; 3] = ["A2", "B1", "B2"];
const PROGRESS_STEP: u64 = 10;
const PROGRESS_MAX: u64 = 600;
const SHADOWING_STEP: u64 = 100;
const SHADOWING_MAX: u64 = 5000;
/// 영어 속도는 0.01 단위 정수로 다뤄 부동소수 오차 없이 0.05씩 움직인다.
const SPEED_STEP: i64 = 5;
const SPEED_RANGE: (i64, i64) = (70, 200);
const MAX_TAB_ITEMS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Basic,
    Briefing,
    English,
    Voice,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Basic, Tab::Briefing, Tab::English, Tab::Voice];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Basic => "기본",
            Tab::Briefing => "브리핑",
            Tab::English => "영어",
            Tab::Voice => "음성",
        }
    }

    pub fn items(self) -> &'static [Item] {
        match self {
            Tab::Basic => &[
                Item::Mute,
                Item::Mode,
                Item::Companion,
                Item::Dnd,
                Item::Mic,
            ],
            Tab::Briefing => &[
                Item::BriefingStyle,
                Item::BriefingStart,
                Item::BriefingResume,
                Item::Progress,
            ],
            Tab::English => &[
                Item::English,
                Item::EnglishSpeed,
                Item::EnglishLevel,
                Item::Terms,
                Item::Repeat,
                Item::Bilingual,
                Item::Shadowing,
            ],
            Tab::Voice => &[
                Item::KoreanEngine,
                Item::Voice,
                Item::EnglishEngine,
                Item::EnglishVoice,
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Mute,
    Mode,
    Companion,
    Dnd,
    Mic,
    BriefingStyle,
    BriefingStart,
    BriefingResume,
    Progress,
    English,
    EnglishSpeed,
    EnglishLevel,
    Terms,
    Repeat,
    Bilingual,
    Shadowing,
    KoreanEngine,
    Voice,
    EnglishEngine,
    EnglishVoice,
}

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Item::Mute => "음소거",
            Item::Mode => "모드",
            Item::Companion => "도우미 음성",
            Item::Dnd => "방해금지 연동",
            Item::Mic => "마이크 연동",
            Item::BriefingStyle => "방식",
            Item::BriefingStart => "시작 브리핑",
            Item::BriefingResume => "압축 후 브리핑",
            Item::Progress => "진행 알림 간격",
            Item::English => "영어 듣기",
            Item::EnglishSpeed => "속도",
            Item::EnglishLevel => "수준",
            Item::Terms => "용어 설명",
            Item::Repeat => "반복",
            Item::Bilingual => "영한",
            Item::Shadowing => "문장 사이 쉼",
            Item::KoreanEngine => "한국어 모델",
            Item::Voice => "한국어 목소리",
            Item::EnglishEngine => "영어 모델",
            Item::EnglishVoice => "영어 목소리",
        }
    }

    /// 켜짐/꺼짐이 아니라 여러 값 중 하나를 고르는 항목은 ‹ › 로 감싼다.
    fn cycles(self) -> bool {
        matches!(
            self,
            Item::Mode
                | Item::BriefingStyle
                | Item::BriefingStart
                | Item::Progress
                | Item::EnglishSpeed
                | Item::EnglishLevel
                | Item::Shadowing
                | Item::KoreanEngine
                | Item::Voice
                | Item::EnglishEngine
                | Item::EnglishVoice
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Next,
    Prev,
    NextTab,
    PrevTab,
    GoTab(usize),
    Preview,
    Restart,
    Install,
    Quit,
}

pub fn action_for(key: KeyEvent) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Some(Action::Quit);
    }
    Some(match key.code {
        KeyCode::Up | KeyCode::Char('k') => Action::Up,
        KeyCode::Down | KeyCode::Char('j') => Action::Down,
        KeyCode::Right | KeyCode::Char('l') | KeyCode::Enter | KeyCode::Char(' ') => Action::Next,
        KeyCode::Left | KeyCode::Char('h') => Action::Prev,
        KeyCode::Tab => Action::NextTab,
        KeyCode::BackTab => Action::PrevTab,
        KeyCode::Char(c @ '1'..='4') => Action::GoTab(c as usize - '1' as usize),
        KeyCode::Char('p') => Action::Preview,
        KeyCode::Char('r') => Action::Restart,
        KeyCode::Char('i') => Action::Install,
        KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
        _ => return None,
    })
}

pub struct QuickSettings {
    pub tab: usize,
    pub selected: usize,
    pub config: VoxConfiguration,
    pub message: Option<String>,
    home: PathBuf,
}

impl QuickSettings {
    pub fn load(home: &Path) -> Self {
        // 깨진 파일을 기본값으로 조용히 보여 주지 않도록 엄격하게 읽는다.
        let loaded = VoxConfiguration::load_strict(&VoxPaths::for_home(home).config_url);
        Self {
            tab: 0,
            selected: 0,
            message: loaded.is_err().then(|| CORRUPT.to_string()),
            config: loaded.unwrap_or_default(),
            home: home.to_path_buf(),
        }
    }

    pub fn current_tab(&self) -> Tab {
        Tab::ALL[self.tab]
    }

    pub fn item(&self) -> Item {
        self.current_tab().items()[self.selected]
    }

    pub fn value_text(&self, item: Item) -> String {
        let on_off = |on: bool| if on { "켜짐" } else { "꺼짐" }.to_string();
        let c = &self.config;
        match item {
            Item::Mute => on_off(c.muted),
            Item::Mode => c.mode.as_str().to_string(),
            Item::Companion => on_off(c.companion_enabled),
            Item::Dnd => on_off(c.dnd_sync),
            Item::Mic => on_off(c.mic_sync),
            Item::BriefingStyle => c.briefing_style.clone(),
            Item::BriefingStart => match (c.briefing_start, c.briefing_start_always) {
                (true, true) => "매번",
                (true, false) => "복잡한 작업",
                (false, _) => "꺼짐",
            }
            .to_string(),
            Item::BriefingResume => on_off(c.briefing_resume),
            Item::Progress => match c.progress_interval_seconds {
                0 => "꺼짐".to_string(),
                seconds => format!("{seconds}초"),
            },
            Item::English => on_off(c.english),
            Item::EnglishSpeed => format!("{:.2}", c.english_speed),
            Item::EnglishLevel => c.english_level.clone(),
            Item::Terms => on_off(c.english_terms),
            Item::Repeat => on_off(c.english_repeat),
            Item::Bilingual => on_off(c.english_bilingual),
            Item::Shadowing => format!("{}ms", c.shadowing_ms),
            Item::KoreanEngine => self.engine_text(c.korean_engine),
            Item::EnglishEngine => self.engine_text(c.english_engine),
            Item::Voice => c
                .companion_voice
                .clone()
                .unwrap_or_else(|| "세션마다 순환".to_string()),
            Item::EnglishVoice => match c.english_voice.as_str() {
                "rotate" => "순환".to_string(),
                voice => voice.to_string(),
            },
        }
    }

    /// 모델이 아직 없으면 다음 재시작 때 받는다는 것을 함께 보인다.
    fn engine_text(&self, engine: TtsEngine) -> String {
        if engine == TtsEngine::Qwen || engine.model_ready(&self.home) {
            engine.label().to_string()
        } else {
            format!("{} · 재시작 때 받음", engine.label())
        }
    }

    /// `p`로 들려줄 목소리: 영어 목소리 줄이면 영어 목소리, 아니면 도우미 목소리.
    pub fn preview_voice(&self) -> String {
        let first = || VoxCommand::english_voices()[0].to_string();
        if self.item() == Item::EnglishVoice {
            match self.config.english_voice.as_str() {
                "rotate" => first(),
                voice => voice.to_string(),
            }
        } else {
            self.config.companion_voice.clone().unwrap_or_else(first)
        }
    }

    /// 화면을 계속 띄울지 돌려준다(Quit이면 false).
    pub fn apply(&mut self, action: Action) -> bool {
        let len = self.current_tab().items().len();
        let tabs = Tab::ALL.len();
        match action {
            Action::Quit => return false,
            Action::Up => self.selected = (self.selected + len - 1) % len,
            Action::Down => self.selected = (self.selected + 1) % len,
            Action::Next => self.change(true),
            Action::Prev => self.change(false),
            Action::NextTab => self.go_tab((self.tab + 1) % tabs),
            Action::PrevTab => self.go_tab((self.tab + tabs - 1) % tabs),
            Action::GoTab(tab) if tab < tabs => self.go_tab(tab),
            Action::GoTab(_) | Action::Preview | Action::Restart | Action::Install => {}
        }
        true
    }

    fn go_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.selected = 0;
    }

    fn change(&mut self, forward: bool) {
        let home = self.home.as_path();
        let toggle = Some("toggle");
        let c = &self.config;
        let briefing = |setting| ConfigurationCommands::apply_briefing(setting, home);
        let cycle = |values: &[&str], current: &str| {
            let at = values.iter().position(|v| *v == current).unwrap_or(0);
            values[step(at, values.len(), forward)].to_string()
        };
        let nudge = |value: u64, by: u64, max: u64| {
            if forward {
                (value + by).min(max)
            } else {
                value.saturating_sub(by)
            }
        };
        let result = match self.item() {
            Item::Mute => ConfigurationCommands::apply_mute(toggle, home),
            Item::Companion => ConfigurationCommands::apply_companion(toggle, home),
            Item::English => ConfigurationCommands::apply_english(toggle, home),
            Item::Dnd => ConfigurationCommands::apply_dnd(toggle, home),
            Item::Mic => ConfigurationCommands::apply_mic(toggle, home),
            Item::Mode => {
                let at = MODES.iter().position(|m| *m == c.mode).unwrap_or(0);
                let next = MODES[step(at, MODES.len(), forward)];
                ConfigurationCommands::apply_mode(Some(next.as_str()), home)
            }
            Item::BriefingStyle => {
                briefing(BriefingSetting::Style(cycle(&STYLES, &c.briefing_style)))
            }
            Item::BriefingStart => {
                // 매번 → 복잡한 작업 → 꺼짐 순서로 돈다.
                let at = match (c.briefing_start, c.briefing_start_always) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, _) => 2,
                };
                briefing(match step(at, 3, forward) {
                    0 => BriefingSetting::StartAlways,
                    1 => BriefingSetting::Start(true),
                    _ => BriefingSetting::Start(false),
                })
            }
            Item::BriefingResume => briefing(BriefingSetting::Resume(!c.briefing_resume)),
            Item::Progress => briefing(BriefingSetting::Progress(nudge(
                c.progress_interval_seconds,
                PROGRESS_STEP,
                PROGRESS_MAX,
            ))),
            Item::EnglishSpeed => {
                let hundredths = (c.english_speed * 100.0).round() as i64;
                let delta = if forward { SPEED_STEP } else { -SPEED_STEP };
                let next = (hundredths + delta).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
                ConfigurationCommands::apply_english_speed(
                    &format!("{:.2}", next as f64 / 100.0),
                    home,
                )
            }
            Item::EnglishLevel => {
                briefing(BriefingSetting::Level(cycle(&LEVELS, &c.english_level)))
            }
            Item::Terms => briefing(BriefingSetting::Terms(!c.english_terms)),
            Item::Repeat => briefing(BriefingSetting::Repeat(!c.english_repeat)),
            Item::Bilingual => briefing(BriefingSetting::Bilingual(!c.english_bilingual)),
            Item::Shadowing => briefing(BriefingSetting::Shadowing(nudge(
                c.shadowing_ms,
                SHADOWING_STEP,
                SHADOWING_MAX,
            ))),
            Item::Voice => {
                // 0번은 세션마다 순환(None), 그 뒤는 한국어 엔진의 목소리.
                let mut choices: Vec<Option<String>> = vec![None];
                choices.extend(c.korean_engine.voices().iter().map(|v| Some(v.to_string())));
                let at = choices
                    .iter()
                    .position(|v| *v == c.companion_voice)
                    .unwrap_or(0);
                let next = choices[step(at, choices.len(), forward)].clone();
                briefing(BriefingSetting::CompanionVoice(next))
            }
            Item::KoreanEngine => {
                let next = TtsEngine::ALL[step(engine_index(c.korean_engine), 3, forward)];
                briefing(BriefingSetting::KoreanEngine(next))
            }
            Item::EnglishEngine => {
                let next = TtsEngine::ALL[step(engine_index(c.english_engine), 3, forward)];
                briefing(BriefingSetting::EnglishEngine(next))
            }
            Item::EnglishVoice => {
                let mut choices = vec!["rotate"];
                choices.extend(c.english_engine.voices());
                briefing(BriefingSetting::EnglishVoice(cycle(
                    &choices,
                    &c.english_voice,
                )))
            }
        };
        match result {
            Ok(config) => {
                self.config = config;
                self.message = None;
            }
            Err(ConfigurationCommandError::CorruptConfig(_)) => {
                self.message = Some(CORRUPT.to_string())
            }
            Err(_) => self.message = Some(SAVE_FAILED.to_string()),
        }
    }
}

fn engine_index(engine: TtsEngine) -> usize {
    TtsEngine::ALL
        .iter()
        .position(|e| *e == engine)
        .unwrap_or(0)
}

fn step(at: usize, len: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }
}

pub type Preview = fn(&Path, String) -> Result<(), &'static str>;
/// 결과를 터미널에 직접 출력하는 기존 CLI 명령(`vox restart`, `vox install`).
pub type Command = fn(&Path) -> i32;

const RESTART_PROMPT: &str =
    "vox 데몬을 다시 시작합니다. 재생 중인 말과 다시 듣기 기록이 사라집니다. 계속할까요? [y/N] ";
const INSTALL_PROMPT: &str =
    "Claude·Codex·Grok 설정에 vox 훅과 MCP를 다시 설치합니다. 계속할까요? [y/N] ";

/// `status`는 그릴 때마다 불러 설정을 바꾼 뒤에도 위 박스가 맞게 한다.
pub fn run(
    home: &Path,
    status: impl Fn() -> Vec<(&'static str, String)>,
    preview: Preview,
    restart: Command,
    install: Command,
) -> i32 {
    if !std::io::stdout().is_terminal() {
        eprintln!("vox ui는 터미널에서 실행해 주세요.");
        return 1;
    }
    let mut state = QuickSettings::load(home);
    // init은 패닉 훅까지 걸어 패닉 때도 터미널을 되돌린다.
    let mut terminal = ratatui::init();
    let result = loop {
        if let Err(error) = terminal.draw(|frame| draw(frame, &state, &status())) {
            break Err(error);
        }
        let key = match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => key,
            Ok(_) => continue,
            Err(error) => break Err(error),
        };
        let Some(action) = action_for(key) else {
            continue;
        };
        if action == Action::Preview {
            state.message = preview(home, state.preview_voice())
                .err()
                .map(str::to_string);
        }
        let outside = match action {
            Action::Restart => Some((RESTART_PROMPT, restart)),
            Action::Install => Some((INSTALL_PROMPT, install)),
            _ => None,
        };
        if let Some((prompt, command)) = outside {
            if let Err(error) = run_outside(&mut terminal, home, prompt, command) {
                break Err(error);
            }
        }
        if !state.apply(action) {
            break Ok(());
        }
    };
    ratatui::restore();
    match result {
        Ok(()) => 0,
        Err(_) => {
            eprintln!("화면을 표시하지 못했습니다.");
            1
        }
    }
}

/// 박스 화면을 잠시 내려 확인을 받고 기존 명령의 출력을 그대로 보여 준 뒤 돌아온다.
fn run_outside(
    terminal: &mut ratatui::DefaultTerminal,
    home: &Path,
    prompt: &str,
    command: Command,
) -> std::io::Result<()> {
    ratatui::restore();
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if matches!(answer.trim(), "y" | "Y" | "yes") {
        command(home);
    } else {
        println!("취소했습니다.");
    }
    print!("Enter를 누르면 돌아갑니다.");
    std::io::stdout().flush()?;
    std::io::stdin().read_line(&mut answer)?;
    // init을 다시 부르면 패닉 훅이 겹치므로 raw 모드와 대체 화면만 되살린다.
    terminal::enable_raw_mode()?;
    execute!(std::io::stdout(), terminal::EnterAlternateScreen)?;
    terminal.clear()
}

/// 60칸에 다 들어가지 않아 두 줄로 나눈다.
const HELP: [&str; 2] = [
    "↑↓ 이동 · ←→ 변경 · Tab 탭 · p 듣기",
    "r 재시작 · i 설치 · q 닫기",
];
const STATUS_LABEL_WIDTH: usize = 9;
const LABEL_WIDTH: usize = 16;

pub fn draw(frame: &mut Frame, state: &QuickSettings, status: &[(&str, String)]) {
    let [status_area, tab_area, settings_area, help_area] = Layout::vertical([
        Constraint::Length(status.len() as u16 + 2),
        Constraint::Length(1),
        // 가장 긴 탭에 맞춰 고정해 탭을 바꿔도 화면이 흔들리지 않게 한다.
        Constraint::Length(MAX_TAB_ITEMS as u16 + 2),
        Constraint::Length(HELP.len() as u16),
    ])
    .areas(frame.area());

    let status_lines: Vec<Line> = status
        .iter()
        .map(|(label, value)| {
            let pad = STATUS_LABEL_WIDTH.saturating_sub(Line::from(*label).width());
            Line::from(format!(" {label}{}{value}", " ".repeat(pad)))
        })
        .collect();
    let title = format!(" vox {} ", VoxVersion::CURRENT);
    frame.render_widget(
        Paragraph::new(status_lines).block(Block::bordered().title(title)),
        status_area,
    );

    let tabs: Vec<Span> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            if index == state.tab {
                Span::styled(
                    format!(" [{}] ", tab.title()),
                    Style::new().add_modifier(Modifier::REVERSED),
                )
            } else {
                Span::raw(format!("  {}  ", tab.title()))
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(tabs)), tab_area);

    let rows: Vec<Line> = state
        .current_tab()
        .items()
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let selected = index == state.selected;
            let label = item.label();
            // 한글은 두 칸이라 글자 수가 아니라 표시 폭으로 맞춘다.
            let pad = LABEL_WIDTH.saturating_sub(Line::from(label).width());
            let value = state.value_text(*item);
            let value = if item.cycles() {
                format!("‹ {value} ›")
            } else {
                value
            };
            let line = Line::from(format!(
                "{} {label}{}{value}",
                if selected { "▸" } else { " " },
                " ".repeat(pad)
            ));
            if selected {
                line.style(Style::new().add_modifier(Modifier::REVERSED))
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(
        Paragraph::new(rows)
            .block(Block::bordered().title(format!(" {} ", state.current_tab().title()))),
        settings_area,
    );

    let help: Vec<Line> = match &state.message {
        Some(message) => vec![Line::from(format!(" {message}"))],
        None => HELP
            .iter()
            .map(|line| Line::from(format!(" {line}")))
            .collect(),
    };
    frame.render_widget(Paragraph::new(help), help_area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use vox_core::{VoxCommand, VoxConfiguration, VoxPaths};

    fn state_at(home: &Path, item: Item) -> QuickSettings {
        let mut state = QuickSettings::load(home);
        state.tab = Tab::ALL
            .iter()
            .position(|t| t.items().contains(&item))
            .unwrap();
        state.selected = Tab::ALL[state.tab]
            .items()
            .iter()
            .position(|i| *i == item)
            .unwrap();
        state
    }

    fn saved(home: &Path) -> VoxConfiguration {
        VoxConfiguration::load(&VoxPaths::for_home(home).config_url)
    }

    fn set(home: &Path, setting: BriefingSetting) {
        ConfigurationCommands::apply_briefing(setting, home).unwrap();
    }

    fn write_broken(home: &Path) {
        let url = VoxPaths::for_home(home).config_url;
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        std::fs::write(&url, "{").unwrap();
    }

    #[test]
    fn max_tab_items_matches_longest_tab() {
        let longest = Tab::ALL.iter().map(|t| t.items().len()).max().unwrap();
        assert_eq!(MAX_TAB_ITEMS, longest);
    }

    #[test]
    fn down_wraps_after_last_item() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 4;
        state.apply(Action::Down);
        assert_eq!(state.selected, 0);
        state.apply(Action::Up);
        assert_eq!(state.selected, 4);
    }

    #[test]
    fn tab_switch_resets_selection() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 4;
        state.apply(Action::NextTab);
        assert_eq!((state.tab, state.selected), (1, 0));
        state.apply(Action::PrevTab);
        state.apply(Action::PrevTab);
        assert_eq!(state.tab, 3);
        state.apply(Action::GoTab(2));
        assert_eq!(state.tab, 2);
    }

    #[test]
    fn digit_and_tab_keys_map_to_tab_actions() {
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(action_for(key(KeyCode::Char('3'))), Some(Action::GoTab(2)));
        assert_eq!(action_for(key(KeyCode::Tab)), Some(Action::NextTab));
        assert_eq!(action_for(key(KeyCode::BackTab)), Some(Action::PrevTab));
    }

    #[test]
    fn next_on_mute_saves_toggle() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(state.config.muted);
        assert!(saved(home.path()).muted);
    }

    #[test]
    fn mode_cycles_forward_and_back() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Mode);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).mode.as_str(), "focus");
        state.apply(Action::Prev);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).mode.as_str(), "night");
    }

    #[test]
    fn voice_cycles_from_rotation_to_first_speaker() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Voice);
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).companion_voice.as_deref(),
            Some(VoxCommand::english_voices()[0])
        );
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).companion_voice, None);
    }

    #[test]
    fn briefing_style_cycles() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::BriefingStyle);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).briefing_style, "learn");
        state.apply(Action::Prev);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).briefing_style, "summary");
    }

    #[test]
    fn briefing_start_cycles_three_states() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::BriefingStart);
        assert_eq!(state.value_text(Item::BriefingStart), "복잡한 작업");
        state.apply(Action::Next);
        assert!(!saved(home.path()).briefing_start);
        state.apply(Action::Next);
        let config = saved(home.path());
        assert!(config.briefing_start && config.briefing_start_always);
        assert_eq!(state.value_text(Item::BriefingStart), "매번");
    }

    #[test]
    fn progress_stops_at_bounds() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).progress_interval_seconds, 100);
        set(home.path(), BriefingSetting::Progress(0));
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).progress_interval_seconds, 0);
        assert_eq!(state.value_text(Item::Progress), "꺼짐");
        set(home.path(), BriefingSetting::Progress(600));
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).progress_interval_seconds, 600);
    }

    #[test]
    fn english_speed_steps_and_clamps() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_speed, 0.95);
        assert_eq!(state.value_text(Item::EnglishSpeed), "0.95");
        ConfigurationCommands::apply_english_speed("2.0", home.path()).unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_speed, 2.0);
        ConfigurationCommands::apply_english_speed("0.7", home.path()).unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).english_speed, 0.7);
    }

    #[test]
    fn shadowing_steps_and_clamps() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Shadowing);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).shadowing_ms, 1900);
        set(home.path(), BriefingSetting::Shadowing(5000));
        let mut state = state_at(home.path(), Item::Shadowing);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).shadowing_ms, 5000);
    }

    #[test]
    fn english_level_cycles() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::EnglishLevel);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_level, "B2");
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_level, "A2");
    }

    #[test]
    fn english_voice_cycles_from_rotate() {
        let home = tempfile::tempdir().unwrap();
        set(home.path(), BriefingSetting::EnglishVoice("rotate".into()));
        let mut state = state_at(home.path(), Item::EnglishVoice);
        assert_eq!(state.value_text(Item::EnglishVoice), "순환");
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).english_voice,
            VoxCommand::english_voices()[0]
        );
    }

    #[test]
    fn korean_engine_cycles_and_its_voice_list_follows() {
        use vox_core::tts_engine::TtsEngine;
        let home = tempfile::tempdir().unwrap();
        set(
            home.path(),
            BriefingSetting::CompanionVoice(Some("ryan".into())),
        );
        let mut state = state_at(home.path(), Item::KoreanEngine);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).korean_engine, TtsEngine::Ming);
        state.apply(Action::Next);
        let config = saved(home.path());
        assert_eq!(config.korean_engine, TtsEngine::Supertonic);
        assert_eq!(config.companion_voice, None);
        let mut state = state_at(home.path(), Item::Voice);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).companion_voice.as_deref(), Some("F1"));
    }

    #[test]
    fn english_voice_list_follows_the_english_engine() {
        use vox_core::tts_engine::TtsEngine;
        let home = tempfile::tempdir().unwrap();
        set(home.path(), BriefingSetting::EnglishEngine(TtsEngine::Ming));
        let mut state = state_at(home.path(), Item::EnglishVoice);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_voice, "US_Emma");
    }

    #[test]
    fn engine_without_a_model_says_it_downloads_on_restart() {
        use vox_core::tts_engine::TtsEngine;
        let home = tempfile::tempdir().unwrap();
        let state = QuickSettings::load(home.path());
        assert_eq!(state.value_text(Item::KoreanEngine), "Qwen3");
        set(home.path(), BriefingSetting::KoreanEngine(TtsEngine::Ming));
        let state = QuickSettings::load(home.path());
        assert_eq!(
            state.value_text(Item::KoreanEngine),
            "Ming · 재시작 때 받음"
        );
        TtsEngine::Ming.mark_model_ready(home.path()).unwrap();
        assert_eq!(state.value_text(Item::KoreanEngine), "Ming");
    }

    #[test]
    fn broken_config_shows_message_and_keeps_value() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(!state.config.muted);
        assert!(state.message.is_some());
    }

    #[test]
    fn broken_config_blocks_every_tab() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let url = VoxPaths::for_home(home.path()).config_url;
        let mut state = QuickSettings::load(home.path());
        for tab in 0..Tab::ALL.len() {
            state.apply(Action::GoTab(tab));
            state.message = None;
            state.apply(Action::Next);
            assert_eq!(std::fs::read_to_string(&url).unwrap(), "{");
            assert!(state.message.as_deref().unwrap().contains("JSON 형식"));
        }
    }

    #[test]
    fn broken_config_warns_as_soon_as_screen_opens() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let state = QuickSettings::load(home.path());
        assert!(state.message.as_deref().unwrap().contains("JSON 형식"));
    }

    #[test]
    fn r_and_i_ask_for_restart_and_install() {
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(action_for(key('r')), Some(Action::Restart));
        assert_eq!(action_for(key('i')), Some(Action::Install));
    }

    #[test]
    fn quit_returns_false() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        assert!(!state.apply(Action::Quit));
        assert!(state.apply(Action::Down));
    }

    fn render(state: &QuickSettings) -> ratatui::buffer::Buffer {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
        let rows = vec![
            ("데몬", "실행 중 · 소켓 응답".to_string()),
            ("모델", "mlx-community/Qwen3".to_string()),
        ];
        terminal.draw(|f| draw(f, state, &rows)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// 두 칸 글자 뒤의 자리 채움 셀은 건너뛰어 화면에 보이는 문자열을 만든다.
    fn row_text(buffer: &ratatui::buffer::Buffer, y: u16) -> String {
        let mut text = String::new();
        let mut x = 0;
        while x < buffer.area.width {
            let symbol = buffer[(x, y)].symbol();
            text.push_str(symbol);
            x += Line::from(symbol).width().max(1) as u16;
        }
        text
    }

    fn all_text(buffer: &ratatui::buffer::Buffer) -> String {
        (0..buffer.area.height)
            .map(|y| row_text(buffer, y))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn render_tab(tab: usize) -> ratatui::buffer::Buffer {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.apply(Action::GoTab(tab));
        render(&state)
    }

    #[test]
    fn renders_boxes_and_status() {
        let home = tempfile::tempdir().unwrap();
        let text = all_text(&render(&QuickSettings::load(home.path())));
        for needle in [
            "실행 중 · 소켓 응답",
            "mlx-community/Qwen3",
            "Tab 탭",
            "r 재시작",
            "i 설치",
            "q 닫기",
        ] {
            assert!(text.contains(needle), "{needle} 없음:\n{text}");
        }
    }

    #[test]
    fn tab_bar_marks_current_tab() {
        let text = all_text(&render_tab(1));
        assert!(text.contains("[브리핑]"), "{text}");
        assert!(text.contains(" 기본 "), "{text}");
        assert!(!text.contains("[기본]"), "{text}");
    }

    #[test]
    fn every_tab_shows_its_labels() {
        for (index, tab) in Tab::ALL.iter().enumerate() {
            let text = all_text(&render_tab(index));
            for item in tab.items() {
                assert!(
                    text.contains(item.label()),
                    "{} 없음:\n{text}",
                    item.label()
                );
            }
        }
    }

    #[test]
    fn every_tab_keeps_right_border() {
        for tab in 0..Tab::ALL.len() {
            let buffer = render_tab(tab);
            for (top, bottom) in [(0, 3), (5, 13)] {
                assert_eq!(buffer[(59, top)].symbol(), "┐", "tab {tab}");
                for y in top + 1..bottom {
                    let row = row_text(&buffer, y);
                    assert_eq!(buffer[(59, y)].symbol(), "│", "tab {tab} row {y}: {row}");
                }
                assert_eq!(buffer[(59, bottom)].symbol(), "┘", "tab {tab}");
            }
        }
    }

    #[test]
    fn message_replaces_help_line() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.message = Some("저장 실패".into());
        let text = all_text(&render(&state));
        assert!(text.contains("저장 실패"));
        assert!(!text.contains("q 닫기"));
    }
}
