// vox ui: 자주 바꾸는 설정 7개를 박스 화면에서 키보드로 바꾸는 빠른 설정 TUI

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use vox_core::configuration::BriefingSetting;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Mute,
    Mode,
    Companion,
    Voice,
    English,
    Dnd,
    Mic,
}

impl Item {
    pub const ALL: [Item; 7] = [
        Item::Mute,
        Item::Mode,
        Item::Companion,
        Item::Voice,
        Item::English,
        Item::Dnd,
        Item::Mic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Item::Mute => "음소거",
            Item::Mode => "모드",
            Item::Companion => "도우미 음성",
            Item::Voice => "도우미 목소리",
            Item::English => "영어 듣기",
            Item::Dnd => "방해금지 연동",
            Item::Mic => "마이크 연동",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Next,
    Prev,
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
        KeyCode::Char('p') => Action::Preview,
        KeyCode::Char('r') => Action::Restart,
        KeyCode::Char('i') => Action::Install,
        KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
        _ => return None,
    })
}

pub struct QuickSettings {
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
            selected: 0,
            message: loaded.is_err().then(|| CORRUPT.to_string()),
            config: loaded.unwrap_or_default(),
            home: home.to_path_buf(),
        }
    }

    pub fn item(&self) -> Item {
        Item::ALL[self.selected]
    }

    pub fn value_text(&self, item: Item) -> String {
        let on_off = |on: bool| if on { "켜짐" } else { "꺼짐" }.to_string();
        match item {
            Item::Mute => on_off(self.config.muted),
            Item::Mode => self.config.mode.as_str().to_string(),
            Item::Companion => on_off(self.config.companion_enabled),
            Item::Voice => self
                .config
                .companion_voice
                .clone()
                .unwrap_or_else(|| "세션마다 순환".to_string()),
            Item::English => on_off(self.config.english),
            Item::Dnd => on_off(self.config.dnd_sync),
            Item::Mic => on_off(self.config.mic_sync),
        }
    }

    /// 화면을 계속 띄울지 돌려준다(Quit이면 false).
    pub fn apply(&mut self, action: Action) -> bool {
        let len = Item::ALL.len();
        match action {
            Action::Quit => return false,
            Action::Up => self.selected = (self.selected + len - 1) % len,
            Action::Down => self.selected = (self.selected + 1) % len,
            Action::Next => self.change(true),
            Action::Prev => self.change(false),
            Action::Preview | Action::Restart | Action::Install => {}
        }
        true
    }

    fn change(&mut self, forward: bool) {
        let home = self.home.as_path();
        let toggle = Some("toggle");
        let result = match self.item() {
            Item::Mute => ConfigurationCommands::apply_mute(toggle, home),
            Item::Companion => ConfigurationCommands::apply_companion(toggle, home),
            Item::English => ConfigurationCommands::apply_english(toggle, home),
            Item::Dnd => ConfigurationCommands::apply_dnd(toggle, home),
            Item::Mic => ConfigurationCommands::apply_mic(toggle, home),
            Item::Mode => {
                let at = MODES
                    .iter()
                    .position(|m| *m == self.config.mode)
                    .unwrap_or(0);
                let next = MODES[step(at, MODES.len(), forward)];
                ConfigurationCommands::apply_mode(Some(next.as_str()), home)
            }
            Item::Voice => {
                // 0번은 세션마다 순환(None), 그 뒤는 Qwen 화자.
                let mut choices: Vec<Option<String>> = vec![None];
                choices.extend(
                    VoxCommand::english_voices()
                        .into_iter()
                        .map(|v| Some(v.into())),
                );
                let at = choices
                    .iter()
                    .position(|v| *v == self.config.companion_voice)
                    .unwrap_or(0);
                let next = choices[step(at, choices.len(), forward)].clone();
                ConfigurationCommands::apply_briefing(BriefingSetting::CompanionVoice(next), home)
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
            let voice = state
                .config
                .companion_voice
                .clone()
                .unwrap_or_else(|| VoxCommand::english_voices()[0].to_string());
            state.message = preview(home, voice).err().map(str::to_string);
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

const HELP: &str = "↑↓ 이동 · ←→ 변경 · p 듣기 · r 재시작 · i 설치 · q 닫기";
const STATUS_LABEL_WIDTH: usize = 9;
const LABEL_WIDTH: usize = 16;

pub fn draw(frame: &mut Frame, state: &QuickSettings, status: &[(&str, String)]) {
    let [status_area, settings_area, help_area] = Layout::vertical([
        Constraint::Length(status.len() as u16 + 2),
        Constraint::Length(Item::ALL.len() as u16 + 2),
        Constraint::Length(1),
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

    let rows: Vec<Line> = Item::ALL
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let selected = index == state.selected;
            let label = item.label();
            // 한글은 두 칸이라 글자 수가 아니라 표시 폭으로 맞춘다.
            let pad = LABEL_WIDTH.saturating_sub(Line::from(label).width());
            let value = state.value_text(*item);
            let value = if matches!(item, Item::Mode | Item::Voice) {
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
        Paragraph::new(rows).block(Block::bordered().title(" 빠른 설정 ")),
        settings_area,
    );

    frame.render_widget(
        Paragraph::new(format!(" {}", state.message.as_deref().unwrap_or(HELP))),
        help_area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use vox_core::{VoxCommand, VoxConfiguration, VoxPaths};

    fn state_at(home: &Path, item: Item) -> QuickSettings {
        let mut state = QuickSettings::load(home);
        state.selected = Item::ALL.iter().position(|i| *i == item).unwrap();
        state
    }

    fn saved(home: &Path) -> VoxConfiguration {
        VoxConfiguration::load(&VoxPaths::for_home(home).config_url)
    }

    #[test]
    fn down_wraps_after_last_item() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 6;
        state.apply(Action::Down);
        assert_eq!(state.selected, 0);
        state.apply(Action::Up);
        assert_eq!(state.selected, 6);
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
    fn broken_config_shows_message_and_keeps_value() {
        let home = tempfile::tempdir().unwrap();
        let url = VoxPaths::for_home(home.path()).config_url;
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        std::fs::write(&url, "{").unwrap();
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(!state.config.muted);
        assert!(state.message.is_some());
    }

    #[test]
    fn broken_config_warns_as_soon_as_screen_opens() {
        let home = tempfile::tempdir().unwrap();
        let url = VoxPaths::for_home(home.path()).config_url;
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        std::fs::write(&url, "{").unwrap();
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
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 16)).unwrap();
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

    #[test]
    fn renders_boxes_and_all_labels() {
        let home = tempfile::tempdir().unwrap();
        let text = all_text(&render(&QuickSettings::load(home.path())));
        for needle in [
            "빠른 설정",
            "실행 중 · 소켓 응답",
            "mlx-community/Qwen3",
            "r 재시작",
            "i 설치",
            "q 닫기",
        ] {
            assert!(text.contains(needle), "{needle} 없음:\n{text}");
        }
        for item in Item::ALL {
            assert!(text.contains(item.label()), "{} 없음", item.label());
        }
    }

    #[test]
    fn right_border_aligned_with_korean_labels() {
        let home = tempfile::tempdir().unwrap();
        let buffer = render(&QuickSettings::load(home.path()));
        for (top, bottom) in [(0, 3), (4, 12)] {
            assert_eq!(buffer[(59, top)].symbol(), "┐");
            for y in top + 1..bottom {
                let row = row_text(&buffer, y);
                assert_eq!(buffer[(59, y)].symbol(), "│", "row {y}: {row}");
            }
            assert_eq!(buffer[(59, bottom)].symbol(), "┘");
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
