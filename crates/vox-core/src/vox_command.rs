// 설치·데몬·제어 명령 파싱
use crate::configuration::BriefingSetting;
use crate::mcp_speak_tool::CommandError;
use crate::vox_version::VoxVersion;
use std::collections::HashSet;

/// 프로세스 진입 모드. 에이전트는 `hook`/`mcp`를, 사람은 CLI를 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoxCommand {
    Install {
        codex: bool,
        claude: bool,
        grok: bool,
        gemini: bool,
        repair: bool,
    },
    Uninstall {
        codex: bool,
        claude: bool,
        grok: bool,
        gemini: bool,
    },
    /// MLX 워커 런타임·모델 준비. `repair`는 어긋난 부분만 다시 만든다.
    Init {
        repair: bool,
    },
    Daemon,
    Start,
    Stop,
    Restart,
    Status {
        line: bool,
    },
    Mute(Option<String>),
    /// `off`·`on`·`list`·`clear` 중 하나.
    Session(String),
    Mode(Option<String>),
    Companion(Option<String>),
    Dnd(Option<String>),
    Mic(Option<String>),
    English(Option<String>),
    EnglishSpeed(String),
    VoiceList,
    VoicePreview(String),
    Briefing(BriefingSetting),
    Skip {
        all: bool,
    },
    Replay(u8),
    Allow(Option<String>),
    Deny(Option<String>),
    Doctor,
    Ui,
    Hook {
        source: String,
    },
    Mcp,
    Help,
}

impl VoxCommand {
    pub fn english_voices() -> Vec<&'static str> {
        let mut voices: Vec<_> = crate::VoiceCatalog::allowed_voice_ids()
            .iter()
            .map(String::as_str)
            .filter(|id| id.starts_with(char::is_lowercase))
            .collect();
        voices.sort_unstable();
        voices
    }

    fn parse_briefing(group: &str, key: &str, value: &str) -> Result<Self, CommandError> {
        let invalid = || CommandError::Usage(format!("invalid {group} {key} {value}"));
        let on = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(invalid()),
        };
        Ok(Self::Briefing(match (group, key) {
            ("briefing", "start") => match value {
                "always" => BriefingSetting::StartAlways,
                "complex" | "on" => BriefingSetting::Start(true),
                "off" => BriefingSetting::Start(false),
                _ => return Err(invalid()),
            },
            ("english", "voice") if value == "list" => return Ok(Self::VoiceList),
            ("english", "voice")
                if value == "rotate" || Self::english_voices().contains(&value) =>
            {
                BriefingSetting::EnglishVoice(value.into())
            }
            ("briefing", "resume") => BriefingSetting::Resume(on()?),
            ("briefing", "progress") => {
                BriefingSetting::Progress(value.parse().map_err(|_| invalid())?)
            }
            ("english", "level") if matches!(value, "A2" | "B1" | "B2") => {
                BriefingSetting::Level(value.into())
            }
            ("english", "terms") => BriefingSetting::Terms(on()?),
            ("english", "repeat") => BriefingSetting::Repeat(on()?),
            ("english", "bilingual") => BriefingSetting::Bilingual(on()?),
            ("english", "shadowing") => BriefingSetting::Shadowing(
                value
                    .parse::<u64>()
                    .ok()
                    .filter(|ms| *ms <= 5000)
                    .ok_or_else(invalid)?,
            ),
            _ => return Err(invalid()),
        }))
    }

    pub fn usage_text() -> String {
        format!(
            "vox {version}\n\n{body}",
            version = VoxVersion::CURRENT,
            body = concat!(
                "로컬 음성 브리핑을 관리합니다.\n\n",
                "사용법\n",
                "  vox <명령> [옵션]\n",
                "  vox help                       이 도움말 보기\n\n",
                "서비스\n",
                "  vox status [--line]            상태 확인 (한 줄: --line)\n",
                "  vox doctor                     설치와 연결 진단\n",
                "  vox start                      서비스 시작\n",
                "  vox stop                       서비스 중지\n",
                "  vox restart                    재시작 (재생 기록 초기화)\n",
                "  vox daemon                     데몬 직접 실행\n\n",
                "음성 설정\n",
                "  vox ui                         빠른 설정 화면 (박스 UI)\n",
                "  vox mute [on|off|toggle]       전체 음소거\n",
                "  vox session off|on|list|clear  세션별 음소거 관리\n",
                "    off/on은 5분 안에 다음 프롬프트를 보낸 세션에 적용됩니다.\n",
                "    Claude Code에서는 ! vox session off를 사용하세요.\n",
                "  vox mode [normal|focus|quiet|verbose|night]\n",
                "    발화 모드 확인 또는 변경\n",
                "  vox companion [on|off|toggle]  도우미 음성\n",
                "  vox dnd [on|off|toggle]        방해금지 모드 연동\n",
                "  vox mic [on|off|toggle]        마이크 사용 시 조용히 (녹음 없음)\n",
                "  vox briefing <summary|explain|learn|review>  요약·설명·학습·검토 방식 선택\n",
                "  vox briefing start <always|complex|on|off>  매번·복잡한 작업(on)·꺼짐\n",
                "  vox briefing resume <on|off>               압축 후 브리핑\n",
                "  vox voice <이름|rotate|list>               도우미 목소리 고정·세션 순환·목록\n",
                "  vox voice preview <이름>                   목소리 미리 듣기\n",
                "  vox english voice <이름|rotate|list>       영어 듣기 목소리 선택·순환·목록\n",
                "  vox english voice preview <이름>           Qwen 영어 목소리 미리 듣기\n",
                "  vox briefing progress <초>                 진행 알림 최소 간격 (0은 꺼짐)\n",
                "  vox english level <A2|B1|B2>               영어 듣기 수준\n",
                "  vox english <terms|repeat|bilingual> <on|off>  용어 설명·반복·영한 재생\n",
                "  vox english shadowing <0-5000>             문장 사이 쉼 (밀리초)\n",
                "  vox english [on|off|toggle]    영어 듣기 모드\n",
                "  vox english speed <0.7-2.0>    영어 속도 (기본 0.9)\n",
                "    on/off/toggle을 생략하면 상태가 전환됩니다.\n",
                "    방해금지 또는 마이크 연동 시 최소 quiet 모드가 적용됩니다.\n",
                "    설정은 다음 발화부터 적용됩니다.\n\n",
                "재생\n",
                "  vox skip [--all]               발화 중지 (--all: 대기열 포함)\n",
                "  vox replay [n]                 최근 발화 재생 (1-10, 기본 1)\n\n",
                "설치\n",
                "  vox install [--codex] [--claude] [--grok] [--gemini] [--repair]\n",
                "  vox init [--repair]            음성 런타임과 모델 준비 (uv 필요)\n",
                "  vox uninstall [--codex] [--claude] [--grok] [--gemini]\n",
                "    Gemini CLI는 --gemini로 선택 설치합니다.\n\n",
                "에이전트 연동\n",
                "  vox allow [id]                 Claude 권한 중계 승인\n",
                "  vox deny [id]                  Claude 권한 중계 거부\n",
                "  vox mcp                        MCP 서버 실행\n",
                "  vox hook --source <codex|claude|grok|gemini>\n",
                "    호스트 훅 실행",
            )
        )
    }

    pub fn parse(arguments: &[String]) -> Result<VoxCommand, CommandError> {
        let Some(name) = arguments.first() else {
            return Ok(VoxCommand::Help);
        };
        let tail = &arguments[1..];

        match name.as_str() {
            "--help" | "-h" | "help" => {
                if !tail.is_empty() {
                    return Err(CommandError::Usage("help accepts no arguments".to_string()));
                }
                Ok(VoxCommand::Help)
            }
            "install" => {
                Self::require_only(
                    tail,
                    &["--codex", "--claude", "--grok", "--gemini", "--repair"],
                )?;
                Ok(VoxCommand::Install {
                    codex: tail.iter().any(|a| a == "--codex"),
                    claude: tail.iter().any(|a| a == "--claude"),
                    grok: tail.iter().any(|a| a == "--grok"),
                    gemini: tail.iter().any(|a| a == "--gemini"),
                    repair: tail.iter().any(|a| a == "--repair"),
                })
            }
            "uninstall" => {
                Self::require_only(tail, &["--codex", "--claude", "--grok", "--gemini"])?;
                Ok(VoxCommand::Uninstall {
                    codex: tail.iter().any(|a| a == "--codex"),
                    claude: tail.iter().any(|a| a == "--claude"),
                    grok: tail.iter().any(|a| a == "--grok"),
                    gemini: tail.iter().any(|a| a == "--gemini"),
                })
            }
            "init" => {
                Self::require_only(tail, &["--repair"])?;
                Ok(VoxCommand::Init {
                    repair: !tail.is_empty(),
                })
            }
            "daemon" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Daemon)
            }
            "start" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Start)
            }
            "stop" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Stop)
            }
            "restart" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Restart)
            }
            "status" => {
                Self::require_only(tail, &["--line"])?;
                Ok(VoxCommand::Status {
                    line: !tail.is_empty(),
                })
            }
            "doctor" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Doctor)
            }
            "ui" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Ui)
            }
            "mute" => Ok(VoxCommand::Mute(Self::optional_choice(
                tail,
                &["on", "off", "toggle"],
                name,
            )?)),
            "session" => match tail {
                [action] if ["off", "on", "list", "clear"].contains(&action.as_str()) => {
                    Ok(VoxCommand::Session(action.clone()))
                }
                _ => Err(CommandError::Usage(
                    "session requires one of off, on, list, clear".to_string(),
                )),
            },
            "mode" => {
                let allowed: HashSet<&str> = ["normal", "focus", "quiet", "verbose", "night"]
                    .into_iter()
                    .collect();
                Ok(VoxCommand::Mode(Self::optional_choice_set(
                    tail, &allowed, name,
                )?))
            }
            "companion" => Ok(VoxCommand::Companion(Self::optional_choice(
                tail,
                &["on", "off", "toggle"],
                name,
            )?)),
            "dnd" => Ok(VoxCommand::Dnd(Self::optional_choice(
                tail,
                &["on", "off", "toggle"],
                name,
            )?)),
            "mic" => Ok(VoxCommand::Mic(Self::optional_choice(
                tail,
                &["on", "off", "toggle"],
                name,
            )?)),
            "briefing" => match tail {
                [style] if matches!(style.as_str(), "summary" | "explain" | "learn" | "review") => {
                    Ok(Self::Briefing(BriefingSetting::Style(style.clone())))
                }
                [key, value] => Self::parse_briefing(name, key, value),
                _ => Err(CommandError::Usage(
                    "briefing requires summary, explain, learn, review, start, resume or progress"
                        .into(),
                )),
            },
            "voice" => match tail.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                [] | ["list"] => Ok(Self::VoiceList),
                ["rotate"] => Ok(Self::Briefing(BriefingSetting::CompanionVoice(None))),
                ["preview", voice] if Self::english_voices().contains(&voice) => {
                    Ok(Self::VoicePreview(voice.into()))
                }
                [voice] if Self::english_voices().contains(&voice) => Ok(Self::Briefing(
                    BriefingSetting::CompanionVoice(Some(voice.into())),
                )),
                _ => Err(CommandError::Usage(
                    "voice requires a Qwen speaker, rotate, list or preview <speaker>".into(),
                )),
            },
            "english" => match tail {
                [word, action, voice]
                    if word == "voice"
                        && action == "preview"
                        && Self::english_voices().contains(&voice.as_str()) =>
                {
                    Ok(Self::VoicePreview(voice.clone()))
                }
                [word, value] if word == "speed" => Ok(VoxCommand::EnglishSpeed(value.clone())),
                [key, value] => Self::parse_briefing(name, key, value),
                _ => Ok(VoxCommand::English(Self::optional_choice(
                    tail,
                    &["on", "off", "toggle"],
                    name,
                )?)),
            },
            "skip" => {
                Self::require_only(tail, &["--all"])?;
                if tail.len() > 1 {
                    return Err(CommandError::Usage("skip accepts only --all".to_string()));
                }
                Ok(VoxCommand::Skip {
                    all: !tail.is_empty(),
                })
            }
            "replay" => {
                let count = match tail {
                    [] => 1,
                    [value] => value
                        .parse::<u8>()
                        .ok()
                        .filter(|n| {
                            (1..=crate::daemon_control::Control::MAXIMUM_REPLAY).contains(n)
                        })
                        .ok_or_else(|| {
                            CommandError::Usage("replay count must be 1-10".to_string())
                        })?,
                    _ => return Err(CommandError::Usage("replay accepts one count".to_string())),
                };
                Ok(VoxCommand::Replay(count))
            }
            "allow" | "deny" => {
                let id = match tail {
                    [] => None,
                    [id] if crate::permission_relay::PermissionRelay::is_valid_request_id(id) => {
                        Some(id.clone())
                    }
                    _ => {
                        return Err(CommandError::Usage(format!(
                            "{name} accepts one five-letter request id"
                        )))
                    }
                };
                Ok(if name == "allow" {
                    VoxCommand::Allow(id)
                } else {
                    VoxCommand::Deny(id)
                })
            }
            "mcp" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Mcp)
            }
            "hook" => {
                let source = Self::required_value("--source", tail)?;
                if !["codex", "claude", "grok", "gemini"].contains(&source.as_str()) {
                    return Err(CommandError::Usage(
                        "--source must be codex, claude, grok, or gemini".to_string(),
                    ));
                }
                Self::require_flag_pairs(tail, &["--source"])?;
                Ok(VoxCommand::Hook { source })
            }
            other => Err(CommandError::Usage(format!("unknown command: {other}"))),
        }
    }

    fn optional_choice(
        arguments: &[String],
        allowed: &[&str],
        command: &str,
    ) -> Result<Option<String>, CommandError> {
        Self::optional_choice_set(arguments, &allowed.iter().copied().collect(), command)
    }

    fn optional_choice_set(
        arguments: &[String],
        allowed: &HashSet<&str>,
        command: &str,
    ) -> Result<Option<String>, CommandError> {
        if arguments.is_empty() {
            return Ok(None);
        }
        if arguments.len() != 1 || !allowed.contains(arguments[0].as_str()) {
            return Err(CommandError::Usage(format!(
                "unsupported {command} argument"
            )));
        }
        Ok(Some(arguments[0].clone()))
    }

    fn require_empty(arguments: &[String], command: &str) -> Result<(), CommandError> {
        if !arguments.is_empty() {
            return Err(CommandError::Usage(format!(
                "{command} accepts no arguments"
            )));
        }
        Ok(())
    }

    fn require_only(arguments: &[String], flags: &[&str]) -> Result<(), CommandError> {
        if !arguments.iter().all(|a| flags.contains(&a.as_str())) {
            return Err(CommandError::Usage("unsupported option".to_string()));
        }
        Ok(())
    }

    fn required_value(flag: &str, arguments: &[String]) -> Result<String, CommandError> {
        let Some(index) = arguments.iter().position(|a| a == flag) else {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        };
        let Some(value) = arguments.get(index + 1) else {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        };
        if value.starts_with("--") {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        }
        Ok(value.clone())
    }

    fn require_flag_pairs(arguments: &[String], flags: &[&str]) -> Result<(), CommandError> {
        if !arguments.len().is_multiple_of(2) {
            return Err(CommandError::Usage("invalid options".to_string()));
        }
        let mut seen = HashSet::new();
        for pair in arguments.chunks(2) {
            if !flags.contains(&pair[0].as_str()) || pair[1].starts_with("--") {
                return Err(CommandError::Usage("unsupported option".to_string()));
            }
            if !seen.insert(pair[0].as_str()) {
                return Err(CommandError::Usage(format!(
                    "duplicate option: {}",
                    pair[0]
                )));
            }
        }
        Ok(())
    }
}

/// CLI가 출력하는 한국어 문장들.
pub struct CliMessages;

impl CliMessages {
    pub const MUTED: &'static str = "음소거했습니다.";
    pub const UNMUTED: &'static str = "음소거를 해제했습니다.";
    pub const SESSION_OFF_PENDING: &'static str =
        "다음 프롬프트를 보낸 세션을 음소거합니다. (5분 안에 보내세요)";
    pub const SESSION_ON_PENDING: &'static str =
        "다음 프롬프트를 보낸 세션의 음소거를 해제합니다. (5분 안에 보내세요)";
    pub const SESSION_CLEARED: &'static str = "세션 음소거를 모두 해제했습니다.";
    pub const COMPANION_ON: &'static str = "도우미 음성을 켰습니다.";
    pub const COMPANION_OFF: &'static str = "도우미 음성을 껐습니다.";
    pub const DND_ON: &'static str = "방해금지 연동을 켰습니다.";
    pub const DND_OFF: &'static str = "방해금지 연동을 껐습니다.";
    pub const MIC_ON: &'static str = "마이크 사용 연동을 켰습니다.";
    pub const MIC_OFF: &'static str = "마이크 사용 연동을 껐습니다.";
    pub const ENGLISH_OFF: &'static str = "영어 듣기 모드를 껐습니다.";
    pub const STARTED: &'static str = "서비스를 시작했습니다.";
    pub const STOPPED: &'static str = "서비스를 중지했습니다.";
    pub const RESTARTED: &'static str = "서비스를 다시 시작했습니다.";
    /// `vox init`은 성공했지만 데몬을 다시 띄우지 못했을 때.
    pub const INIT_RESTART_FAILED: &'static str =
        "음성 런타임은 준비되었지만 데몬을 다시 시작하지 못했습니다. `vox restart`를 실행해 주세요.";
    pub const ALREADY_RUNNING: &'static str = "이미 실행 중입니다.";
    pub const DAEMON_NOT_RUNNING: &'static str =
        "vox 데몬이 실행 중이 아닙니다. `vox start`로 시작하세요.";
    pub const DAEMON_OUTDATED: &'static str =
        "데몬이 이 명령을 지원하지 않습니다. `vox restart`로 재시작하세요.";
    pub const LAUNCH_AGENT_MISSING: &'static str =
        crate::runtime_installer::LAUNCH_AGENT_MISSING_MESSAGE;
    pub const EXECUTABLE_PATH_IS_DIRECTORY: &'static str =
        crate::runtime_installer::EXECUTABLE_PATH_IS_DIRECTORY_MESSAGE;

    pub const NO_PENDING_PERMISSION: &'static str = "대기 중인 승인 요청이 없습니다.";
    pub const PERMISSION_ALLOWED: &'static str = "승인했습니다.";
    pub const PERMISSION_DENIED: &'static str = "거부했습니다.";
    pub const CANCELLED: &'static str = "취소했습니다.";

    pub fn permission_summary(tool_name: &str, description: &str) -> String {
        format!("{tool_name}: {description}")
    }

    pub fn choose_permission(command: &str) -> String {
        format!("대기 중인 요청이 여럿입니다. id를 지정하세요. 예: vox {command} <id>")
    }

    pub fn confirm_permission(allow: bool) -> &'static str {
        if allow {
            "승인할까요? [y/N] "
        } else {
            "거부할까요? [y/N] "
        }
    }

    pub fn current_mode(mode: &str) -> String {
        format!("현재 모드는 {mode}입니다.")
    }

    pub fn mode_set(mode: &str) -> String {
        format!("모드를 {mode}로 설정했습니다.")
    }

    pub fn start_failed(code: &str) -> String {
        format!("서비스를 시작하지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn stop_failed(code: &str) -> String {
        format!("서비스를 중지하지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn command_failed(code: &str) -> String {
        format!("명령을 끝내지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn daemon_run_failed(code: &str) -> String {
        format!("데몬이 실행 중 멈췄습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn english_on(speed: f64) -> String {
        format!("영어 듣기 모드를 켰습니다. 빠르기는 {speed}입니다.")
    }

    pub fn english_speed_set(speed: f64) -> String {
        format!("영어 듣기 빠르기를 {speed}로 정했습니다.")
    }

    pub fn english_speed_invalid(raw: &str) -> String {
        format!("영어 듣기 빠르기는 0.7에서 2.0 사이의 숫자여야 합니다. 입력한 값은 {raw}입니다.")
    }

    pub fn config_save_failed(reason: &str) -> String {
        format!("설정을 저장하지 못했습니다. {reason}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<VoxCommand, CommandError> {
        VoxCommand::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn briefing_commands_persist_settings_and_preserve_existing_preferences() {
        use crate::configuration::{ConfigurationCommands, VoxConfiguration};
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::VoxPaths::for_home(home.path()).config_url;
        let original: VoxConfiguration =
            serde_json::from_str(r#"{"english":true,"englishSpeed":1.2}"#).unwrap();
        assert_eq!(original.briefing_style, "explain");
        assert!(original.briefing_start && original.briefing_resume);
        assert_eq!(original.progress_interval_seconds, 90);
        assert_eq!(original.english_level, "B1");
        assert!(original.english_terms);
        assert_eq!(original.shadowing_ms, 1800);
        assert!(!VoxConfiguration::default().english);
        assert_eq!(
            parse(&["english", "voice", "preview", "vivian"]),
            Ok(VoxCommand::VoicePreview("vivian".into()))
        );
        assert!(parse(&["english", "voice", "preview", "rotate"]).is_err());
        assert_eq!(original.english_voice, "vivian");
        assert!(!original.briefing_start_always);
        original.save(&path).unwrap();
        for args in [
            &["briefing", "explain"][..],
            &["briefing", "start", "off"],
            &["briefing", "resume", "off"],
            &["briefing", "progress", "0"],
            &["english", "voice", "serena"],
            &["english", "level", "A2"],
            &["english", "terms", "on"],
            &["english", "repeat", "on"],
            &["english", "bilingual", "on"],
            &["english", "shadowing", "5000"],
        ] {
            let VoxCommand::Briefing(setting) = parse(args).unwrap() else {
                panic!("{args:?}")
            };
            ConfigurationCommands::apply_briefing(setting, home.path()).unwrap();
        }
        assert_eq!(
            VoxConfiguration::load_strict(&path).unwrap(),
            VoxConfiguration {
                briefing_style: "explain".into(),
                briefing_start: false,
                briefing_resume: false,
                progress_interval_seconds: 0,
                english_level: "A2".into(),
                english_voice: "serena".into(),
                english_terms: true,
                english_repeat: true,
                english_bilingual: true,
                shadowing_ms: 5000,
                ..original
            }
        );
    }

    #[test]
    fn english_model_and_start_policies_switch_without_resetting_voice() {
        let home = tempfile::tempdir().unwrap();
        let apply = |args: &[&str]| {
            let VoxCommand::Briefing(setting) = parse(args).unwrap() else {
                panic!()
            };
            crate::configuration::ConfigurationCommands::apply_briefing(setting, home.path())
                .unwrap()
        };
        assert_eq!(
            parse(&["english", "voice", "list"]),
            Ok(VoxCommand::VoiceList)
        );
        assert_eq!(
            apply(&["english", "voice", "rotate"]).english_voice,
            "rotate"
        );
        for value in ["complex", "on", "off"] {
            let config = apply(&["briefing", "start", "always"]);
            assert!(config.briefing_start && config.briefing_start_always);
            let config = apply(&["briefing", "start", value]);
            assert_eq!(config.briefing_start, value != "off");
            assert!(!config.briefing_start_always);
        }
    }

    #[test]
    fn voice_command_fixes_rotates_lists_and_previews_qwen_speakers() {
        let home = tempfile::tempdir().unwrap();
        let apply = |args: &[&str]| {
            let VoxCommand::Briefing(setting) = parse(args).unwrap() else {
                panic!()
            };
            crate::configuration::ConfigurationCommands::apply_briefing(setting, home.path())
                .unwrap()
        };
        assert_eq!(
            apply(&["voice", "ryan"]).companion_voice.as_deref(),
            Some("ryan")
        );
        assert_eq!(apply(&["voice", "rotate"]).companion_voice, None);
        assert_eq!(parse(&["voice"]), Ok(VoxCommand::VoiceList));
        assert_eq!(parse(&["voice", "list"]), Ok(VoxCommand::VoiceList));
        assert_eq!(
            parse(&["voice", "preview", "aiden"]),
            Ok(VoxCommand::VoicePreview("aiden".into()))
        );
        assert_eq!(
            parse(&["english", "voice", "preview", "vivian"]),
            Ok(VoxCommand::VoicePreview("vivian".into()))
        );
        for args in [
            &["voice", "F1"][..],
            &["voice", "unknown"],
            &["voice", "preview", "rotate"],
            &["voice", "ryan", "extra"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn briefing_commands_reject_invalid_settings() {
        for args in [
            &["briefing", "bad"][..],
            &["briefing", "start", "maybe"],
            &["briefing", "progress", "-1"],
            &["english", "model", "nano"],
            &["english", "voice", "F1"],
            &["english", "voice", "unknown"],
            &["english", "level", "C2"],
            &["english", "shadowing", "5001"],
            &["english", "repeat", "invalid"],
            &["english", "resume", "on"],
            &["briefing", "bilingual", "on"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn empty_arguments_print_help() {
        assert_eq!(parse(&[]), Ok(VoxCommand::Help));
    }

    #[test]
    fn help_still_available() {
        assert_eq!(parse(&["help"]), Ok(VoxCommand::Help));
        assert_eq!(parse(&["-h"]), Ok(VoxCommand::Help));
    }

    #[test]
    fn parses_daemon_controls() {
        assert_eq!(parse(&["daemon"]), Ok(VoxCommand::Daemon));
        assert_eq!(parse(&["start"]), Ok(VoxCommand::Start));
        assert_eq!(parse(&["stop"]), Ok(VoxCommand::Stop));
        assert_eq!(parse(&["restart"]), Ok(VoxCommand::Restart));
        assert!(parse(&["restart", "now"]).is_err());
        assert_eq!(parse(&["status"]), Ok(VoxCommand::Status { line: false }));
        assert_eq!(
            parse(&["status", "--line"]),
            Ok(VoxCommand::Status { line: true })
        );
        assert!(parse(&["status", "--json"]).is_err());
        assert_eq!(parse(&["doctor"]), Ok(VoxCommand::Doctor));
        assert_eq!(parse(&["ui"]), Ok(VoxCommand::Ui));
        assert!(parse(&["ui", "x"]).is_err());
        assert!(VoxCommand::usage_text().contains("vox ui"));
        assert_eq!(parse(&["allow"]), Ok(VoxCommand::Allow(None)));
        assert_eq!(
            parse(&["deny", "abcde"]),
            Ok(VoxCommand::Deny(Some("abcde".to_string())))
        );
        assert!(parse(&["allow", "abcdl"]).is_err());
        assert!(parse(&["deny", "abcde", "x"]).is_err());
        assert_eq!(parse(&["mute"]), Ok(VoxCommand::Mute(None)));
        assert_eq!(
            parse(&["mute", "on"]),
            Ok(VoxCommand::Mute(Some("on".to_string())))
        );
        assert_eq!(
            parse(&["mute", "off"]),
            Ok(VoxCommand::Mute(Some("off".to_string())))
        );
        assert_eq!(
            parse(&["mute", "toggle"]),
            Ok(VoxCommand::Mute(Some("toggle".to_string())))
        );
        assert_eq!(parse(&["mode"]), Ok(VoxCommand::Mode(None)));
        assert_eq!(
            parse(&["mode", "night"]),
            Ok(VoxCommand::Mode(Some("night".to_string())))
        );
        assert_eq!(parse(&["companion"]), Ok(VoxCommand::Companion(None)));
        assert_eq!(
            parse(&["companion", "off"]),
            Ok(VoxCommand::Companion(Some("off".to_string())))
        );
        assert_eq!(parse(&["dnd"]), Ok(VoxCommand::Dnd(None)));
        assert_eq!(
            parse(&["dnd", "on"]),
            Ok(VoxCommand::Dnd(Some("on".to_string())))
        );
        assert!(parse(&["dnd", "maybe"]).is_err());
        assert_eq!(
            parse(&["mic", "off"]),
            Ok(VoxCommand::Mic(Some("off".to_string())))
        );
        assert!(parse(&["mic", "maybe"]).is_err());
        assert_eq!(parse(&["english"]), Ok(VoxCommand::English(None)));
        assert_eq!(
            parse(&["english", "on"]),
            Ok(VoxCommand::English(Some("on".to_string())))
        );
        assert!(parse(&["english", "maybe"]).is_err());
        assert_eq!(
            parse(&["english", "speed", "0.8"]),
            Ok(VoxCommand::EnglishSpeed("0.8".to_string()))
        );
        assert!(parse(&["english", "speed"]).is_err());
        assert_eq!(
            parse(&["hook", "--source", "claude"]),
            Ok(VoxCommand::Hook {
                source: "claude".to_string()
            })
        );
        assert_eq!(
            parse(&["hook", "--source", "gemini"]),
            Ok(VoxCommand::Hook {
                source: "gemini".to_string()
            })
        );
        assert!(parse(&["hook", "--source", "claude", "--source", "codex"]).is_err());
    }

    #[test]
    fn help_groups_commands_and_keeps_lines_readable_in_a_terminal() {
        let text = VoxCommand::usage_text();
        for heading in [
            "사용법",
            "서비스",
            "음성 설정",
            "재생",
            "설치",
            "에이전트 연동",
        ] {
            assert!(text.lines().any(|line| line == heading), "{heading}");
        }
        for command in [
            "vox status [--line]",
            "vox session off|on|list|clear",
            "vox replay [n]",
            "vox hook --source",
        ] {
            assert!(text.contains(command), "{command}");
        }
        assert!(!text.contains('\u{1b}'));
        assert!(text.lines().all(|line| line.chars().count() <= 78));
    }

    #[test]
    fn rejects_menubar_and_speak() {
        for name in ["menubar", "speak"] {
            assert!(parse(&[name]).is_err());
        }
    }

    #[test]
    fn rejects_invalid_control_arguments() {
        assert!(parse(&["daemon", "--extra"]).is_err());
        assert!(parse(&["mute", "maybe"]).is_err());
        assert_eq!(
            parse(&["session", "off"]),
            Ok(VoxCommand::Session("off".to_string()))
        );
        assert_eq!(
            parse(&["session", "clear"]),
            Ok(VoxCommand::Session("clear".to_string()))
        );
        assert!(parse(&["session"]).is_err());
        assert!(parse(&["session", "maybe"]).is_err());
        assert!(parse(&["session", "off", "on"]).is_err());
        assert!(parse(&["mode", "loud"]).is_err());
        assert!(parse(&["companion", "maybe"]).is_err());
    }

    #[test]
    fn control_messages_match_the_cli_contract() {
        assert_eq!(CliMessages::MUTED, "음소거했습니다.");
        assert_eq!(CliMessages::UNMUTED, "음소거를 해제했습니다.");
        assert_eq!(CliMessages::COMPANION_ON, "도우미 음성을 켰습니다.");
        assert_eq!(CliMessages::COMPANION_OFF, "도우미 음성을 껐습니다.");
        assert_eq!(
            CliMessages::current_mode("night"),
            "현재 모드는 night입니다."
        );
        assert_eq!(
            CliMessages::mode_set("focus"),
            "모드를 focus로 설정했습니다."
        );
        assert_eq!(CliMessages::STARTED, "서비스를 시작했습니다.");
        assert_eq!(CliMessages::STOPPED, "서비스를 중지했습니다.");
        assert_eq!(CliMessages::RESTARTED, "서비스를 다시 시작했습니다.");
        assert!(CliMessages::INIT_RESTART_FAILED.contains("`vox restart`"));
        assert_eq!(CliMessages::ALREADY_RUNNING, "이미 실행 중입니다.");
        assert_eq!(
            CliMessages::LAUNCH_AGENT_MISSING,
            "LaunchAgent가 없습니다. vox install을 실행하세요."
        );
        assert_eq!(
            CliMessages::start_failed("daemon/start_failed"),
            "서비스를 시작하지 못했습니다. `vox doctor`로 확인해 주세요. (daemon/start_failed)"
        );
        assert_eq!(
            CliMessages::stop_failed("daemon/stop_failed"),
            "서비스를 중지하지 못했습니다. `vox doctor`로 확인해 주세요. (daemon/stop_failed)"
        );
        assert!(CliMessages::command_failed("app/command_failed").contains("app/command_failed"));
        assert!(!CliMessages::command_failed("app/command_failed").contains("Debug"));
        assert_eq!(
            CliMessages::config_save_failed("boom"),
            "설정을 저장하지 못했습니다. boom"
        );
        assert!(CliMessages::DAEMON_OUTDATED.contains("vox restart"));
        assert_eq!(
            CliMessages::english_on(0.9),
            "영어 듣기 모드를 켰습니다. 빠르기는 0.9입니다."
        );
        assert_eq!(
            CliMessages::EXECUTABLE_PATH_IS_DIRECTORY,
            "실행 파일 경로가 디렉터리입니다. ~/.local/bin/vox 를 비운 뒤 다시 설치하세요."
        );
        assert!(!VoxCommand::usage_text().to_lowercase().contains("menu bar"));
        assert!(!VoxCommand::usage_text().contains("menubar"));
    }

    #[test]
    fn parses_mcp() {
        assert_eq!(parse(&["mcp"]), Ok(VoxCommand::Mcp));
    }

    #[test]
    fn mcp_rejects_extra_arguments() {
        assert!(parse(&["mcp", "--extra"]).is_err());
    }

    #[test]
    fn parses_install_grok_flag() {
        assert_eq!(
            parse(&["install", "--grok"]),
            Ok(VoxCommand::Install {
                codex: false,
                claude: false,
                grok: true,
                gemini: false,
                repair: false
            })
        );
        assert_eq!(
            parse(&["install", "--codex", "--claude", "--grok", "--repair"]),
            Ok(VoxCommand::Install {
                codex: true,
                claude: true,
                grok: true,
                gemini: false,
                repair: true
            })
        );
    }

    #[test]
    fn parses_gemini_flags() {
        assert_eq!(
            parse(&["install", "--gemini", "--repair"]),
            Ok(VoxCommand::Install {
                codex: false,
                claude: false,
                grok: false,
                gemini: true,
                repair: true
            })
        );
        assert_eq!(
            parse(&["uninstall", "--gemini"]),
            Ok(VoxCommand::Uninstall {
                codex: false,
                claude: false,
                grok: false,
                gemini: true
            })
        );
    }

    #[test]
    fn parses_init_with_optional_repair() {
        assert_eq!(parse(&["init"]), Ok(VoxCommand::Init { repair: false }));
        assert_eq!(
            parse(&["init", "--repair"]),
            Ok(VoxCommand::Init { repair: true })
        );
        assert!(parse(&["init", "--grok"]).is_err());
    }

    #[test]
    fn parses_uninstall_grok_flag() {
        assert_eq!(
            parse(&["uninstall", "--grok"]),
            Ok(VoxCommand::Uninstall {
                codex: false,
                claude: false,
                grok: true,
                gemini: false
            })
        );
    }

    #[test]
    fn parses_skip_and_replay() {
        let parse =
            |a: &[&str]| VoxCommand::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["skip"]), Ok(VoxCommand::Skip { all: false }));
        assert_eq!(
            parse(&["skip", "--all"]),
            Ok(VoxCommand::Skip { all: true })
        );
        assert!(parse(&["skip", "--now"]).is_err());
        assert_eq!(parse(&["replay"]), Ok(VoxCommand::Replay(1)));
        assert_eq!(parse(&["replay", "3"]), Ok(VoxCommand::Replay(3)));
        assert_eq!(parse(&["replay", "10"]), Ok(VoxCommand::Replay(10)));
        for bad in [["replay", "0"], ["replay", "11"], ["replay", "x"]] {
            assert!(parse(&bad[..]).is_err(), "{bad:?}");
        }
        assert!(parse(&["replay", "1", "2"]).is_err());
        assert!(VoxCommand::usage_text().contains("vox replay [n]"));
    }
}
