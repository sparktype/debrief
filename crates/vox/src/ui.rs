// vox ui: 자주 바꾸는 설정 7개를 박스 화면에서 키보드로 바꾸는 빠른 설정 TUI

use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vox_core::configuration::BriefingSetting;
use vox_core::{ConfigurationCommands, VoxCommand, VoxConfiguration, VoxMode, VoxPaths};

const MODES: [VoxMode; 5] = [
    VoxMode::Normal,
    VoxMode::Focus,
    VoxMode::Quiet,
    VoxMode::Verbose,
    VoxMode::Night,
];
const SAVE_FAILED: &str = "설정을 저장하지 못했습니다. vox doctor로 확인해 주세요.";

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
        Self {
            selected: 0,
            config: VoxConfiguration::load(&VoxPaths::for_home(home).config_url),
            message: None,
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
            Action::Preview => {}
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
                let at = MODES.iter().position(|m| *m == self.config.mode).unwrap_or(0);
                let next = MODES[step(at, MODES.len(), forward)];
                ConfigurationCommands::apply_mode(Some(next.as_str()), home)
            }
            Item::Voice => {
                // 0번은 세션마다 순환(None), 그 뒤는 Qwen 화자.
                let mut choices: Vec<Option<String>> = vec![None];
                choices.extend(VoxCommand::english_voices().into_iter().map(|v| Some(v.into())));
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
    fn quit_returns_false() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        assert!(!state.apply(Action::Quit));
        assert!(state.apply(Action::Down));
    }
}
