// vox CLI 진입점 — 서브커맨드 파싱과 실행을 연결한다
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use vox_core::{
    current_executable_url, session_mute::SessionMuteStore, CliMessages, ConfigurationCommands,
    Control, Diagnostics, HookCommandRunner, HostSource, LiveMcpInstallRunner, McpServer,
    PermissionRelay, PermissionRelayError, ProcessLaunchctlRunner, ResidentService,
    ResidentServiceError, RuntimeInstaller, RuntimeInstallerError, ServiceStartResult,
    UnixSocketClient, UnixSocketError, VoxCommand, VoxPaths,
};
mod ui;

use vox_tts::{AudioPlayer, MlxBackend, MlxWorkerCommand};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match VoxCommand::parse(&arguments) {
        Ok(command) => command,
        Err(vox_core::CommandError::Usage(reason)) => {
            eprintln!(
                "명령 형식이 올바르지 않습니다: {reason}\n\n{}",
                VoxCommand::usage_text()
            );
            std::process::exit(64);
        }
    };

    let home = std::env::var("VOX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_home());

    match command {
        VoxCommand::Daemon => run_daemon(&home),
        other => std::process::exit(run_command(other, &home)),
    }
}

/// 상주형 헤드리스 데몬. 신호(SIGTERM/SIGINT)는 서비스를 멈추고 소켓·pid를 지운 뒤 0으로 종료한다.
fn run_daemon(home: &std::path::Path) -> ! {
    if vox_core::is_foreign_host_running(
        home,
        &|pid| unsafe { libc::kill(pid, 0) == 0 } && Diagnostics::is_vox_process(pid),
    ) {
        println!("{}", CliMessages::ALREADY_RUNNING);
        std::process::exit(0);
    }

    // venv·모델·잠금은 정상이고 워커 파일만 낡았으면 네트워크 없이 내장본으로 다시 쓴다.
    let _ = vox_core::runtime_init::repair_stale_worker(home);
    let runtime = vox_core::runtime_init::RuntimePaths::for_home(home);
    let provider_runtime = runtime.clone();
    let log_home = home.to_path_buf();
    let service: Arc<ResidentService<MlxBackend, AudioPlayer>> = Arc::new(ResidentService::new(
        home.to_path_buf(),
        Box::new(move |_paths| {
            // 런타임·모델이 준비되지 않았으면 `vox init`을 안내하며 파킹한다.
            if vox_core::runtime_init::RuntimeState::inspect(&provider_runtime).healthy() {
                Ok(provider_runtime.model_directory.clone())
            } else {
                Err(vox_core::ProvisioningFailed)
            }
        }),
        Box::new(move |model_directory| {
            let mut command = MlxWorkerCommand::new(
                runtime.python.clone(),
                runtime.worker.clone(),
                model_directory.to_path_buf(),
            );
            command.log_path = Some(VoxPaths::for_home(&log_home).worker_log_url);
            let backend = MlxBackend::new(command);
            backend.warm_up_in_background();
            Ok(backend)
        }),
        Box::new(AudioPlayer::new),
        None,
        None,
    ));

    match service.start() {
        Ok(()) => {}
        Err(ResidentServiceError::AlreadyRunning) => {
            println!("{}", CliMessages::ALREADY_RUNNING);
            std::process::exit(0);
        }
        Err(ResidentServiceError::ModelUnavailable) => {
            // 런타임이 준비됐는데도 시작하지 못했다면 미준비로 기록하지 않는다.
            let runtime_ready = vox_core::runtime_init::RuntimeState::inspect(
                &vox_core::runtime_init::RuntimePaths::for_home(home),
            )
            .healthy();
            let (component, code, message) = vox_core::runtime_init::parking_error(runtime_ready);
            match service.park_without_socket(component, code, &message) {
                Ok(()) => {}
                Err(ResidentServiceError::AlreadyRunning) => {
                    println!("{}", CliMessages::ALREADY_RUNNING);
                    std::process::exit(0);
                }
                Err(error) => {
                    let message = format!("{error:?}");
                    let _ = live_diagnostics(home).record_error("daemon", "start_failed", &message);
                    eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
                    std::process::exit(1);
                }
            }
        }
        Err(error) => {
            let message = format!("{error:?}");
            let _ = live_diagnostics(home).record_error("daemon", "start_failed", &message);
            eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
            std::process::exit(1);
        }
    }

    install_termination_handler();
    let watcher_service = service.clone();
    std::thread::spawn(move || loop {
        if TERMINATION_REQUESTED.load(Ordering::SeqCst) {
            watcher_service.stop(true);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    });

    service.wait_until_stopped();
    if let Some(failure) = service.consume_run_failure() {
        let message = format!("{failure:?}");
        let _ = live_diagnostics(home).record_error("daemon", "run_failed", &message);
        eprintln!("{}", CliMessages::daemon_run_failed("daemon/run_failed"));
    }
    std::process::exit(0);
}

static TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_termination_signal(_signal: libc::c_int) {
    TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
}

/// SIGTERM/SIGINT를 신호 안전한 플래그로만 받고, 실제 정리(소켓 종료, pid 제거)는 별도 와처
/// 스레드에서 수행한다 — 시그널 핸들러 안에서 락을 잡지 않기 위함이다.
fn install_termination_handler() {
    // SAFETY: `handle_termination_signal` has the `extern "C" fn(c_int)` signature `signal`
    // expects, and only stores to an `AtomicBool` — safe to call from a signal handler context.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            handle_termination_signal as *const () as usize,
        );
        libc::signal(
            libc::SIGINT,
            handle_termination_signal as *const () as usize,
        );
    }
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

/// 플래그가 없으면 Codex·Claude·Grok에 더해, `gemini_by_default`면 Gemini도 고른다(Gemini는 옵트인).
fn selected_hosts(
    codex: bool,
    claude: bool,
    grok: bool,
    gemini: bool,
    gemini_by_default: bool,
) -> HashSet<HostSource> {
    if !codex && !claude && !grok && !gemini {
        let mut hosts: HashSet<HostSource> =
            [HostSource::Codex, HostSource::Claude, HostSource::Grok]
                .into_iter()
                .collect();
        if gemini_by_default {
            hosts.insert(HostSource::Gemini);
        }
        return hosts;
    }
    let mut hosts = HashSet::new();
    if gemini {
        hosts.insert(HostSource::Gemini);
    }
    if codex {
        hosts.insert(HostSource::Codex);
    }
    if claude {
        hosts.insert(HostSource::Claude);
    }
    if grok {
        hosts.insert(HostSource::Grok);
    }
    hosts
}

fn make_runtime<'a>(
    home: &std::path::Path,
    source_executable: PathBuf,
    launchctl: &'a ProcessLaunchctlRunner,
) -> RuntimeInstaller<'a> {
    // SAFETY: getuid() takes no arguments and cannot fail.
    let user_id = unsafe { libc::getuid() };
    RuntimeInstaller::new(home.to_path_buf(), source_executable, launchctl, user_id)
        .with_codex_paths(vox_core::CodexPaths::from_environment(home))
}

fn live_diagnostics(home: &std::path::Path) -> Diagnostics<'static> {
    Diagnostics::new(home).with_codex_paths(vox_core::CodexPaths::from_environment(home))
}

fn print_preserved_files(paths: &[String]) {
    for path in paths {
        println!("preserved modified file: {path}");
    }
}

/// `vox init [--repair]`. 항상 핸드셰이크하고, `--repair`는 실패 시 venv를 다시 만든다.
/// 성공하면 LaunchAgent가 있을 때 데몬을 다시 띄워 파킹을 푼다(실패해도 init은 성공이다).
fn run_init(home: &std::path::Path, repair: bool) -> i32 {
    let commands = vox_core::LiveRuntimeCommands;
    let progress = |step: &str| println!("{step}");
    let outcome = match vox_core::RuntimeInit::new(home, &commands).run(repair, &progress) {
        Ok(outcome) => outcome,
        Err(error) => {
            let (component, code) = error.record_parts();
            let _ = live_diagnostics(home).record_error(component, code, &error.detail());
            eprintln!("{}", error.message());
            return 1;
        }
    };
    let diagnostics = live_diagnostics(home);
    match outcome {
        vox_core::RuntimeInitOutcome::AlreadyReady => {
            println!("{}", vox_core::runtime_init::ALREADY_READY_MESSAGE);
            let _ = diagnostics.clear_parking_error();
        }
        vox_core::RuntimeInitOutcome::Prepared => {
            let _ = diagnostics.clear_current_error();
            println!("음성 런타임 준비를 마쳤습니다.");
        }
    }
    // 이미 준비돼 있던 경우에는 데몬이 응답하지 않을 때만(파킹됐을 수 있다) 다시 띄운다.
    let daemon_reachable =
        UnixSocketClient::new(VoxPaths::for_home(home).socket_url).is_reachable();
    if outcome == vox_core::RuntimeInitOutcome::Prepared || !daemon_reachable {
        let launchctl = ProcessLaunchctlRunner::new();
        match make_runtime(home, current_executable_url(), &launchctl).restart() {
            Ok(()) => {
                wait_for_daemon(home);
                println!("{}", CliMessages::RESTARTED);
            }
            Err(RuntimeInstallerError::LaunchAgentMissing) => {}
            Err(error) => {
                let _ = diagnostics.record_error("daemon", "start_failed", &format!("{error:?}"));
                eprintln!("{}", CliMessages::INIT_RESTART_FAILED);
            }
        }
    }
    0
}

fn run_command(command: VoxCommand, home: &std::path::Path) -> i32 {
    match command {
        VoxCommand::Help => {
            println!("{}", VoxCommand::usage_text());
            0
        }
        VoxCommand::Install {
            codex,
            claude,
            grok,
            gemini,
            repair: _, // 설치는 늘 멱등이라 따로 하는 일이 없다. 옛 스크립트 호환을 위해 받기만 한다.
        } => {
            let paths = VoxPaths::for_home(home);
            // 이미 Gemini를 배선했다면 플래그 없는 `install --repair`도 함께 고친다.
            let gemini_installed = vox_core::InstallManifest::load(&paths.install_manifest_url)
                .is_ok_and(|manifest| {
                    manifest
                        .hooks
                        .iter()
                        .any(|owned| owned.host == HostSource::Gemini)
                });
            let hosts = selected_hosts(codex, claude, grok, gemini, gemini_installed);
            let source_executable = current_executable_url();
            let launchctl = ProcessLaunchctlRunner::new();
            let runtime = make_runtime(home, source_executable, &launchctl);
            match runtime.install(&hosts) {
                Ok(result) => {
                    let _ = live_diagnostics(home).clear_current_error_keeping_runtime_parking();
                    let mut names: Vec<&str> = hosts.iter().map(|h| h.as_str()).collect();
                    names.sort();
                    println!("installed: {}", names.join(","));
                    println!("binary: {}", paths.executable_url.display());
                    if result.codex_review_required {
                        println!("Codex에서 /hooks를 열어 vox hook을 검토하고 신뢰하세요.");
                    }
                    print_preserved_files(&result.preserved_modified_files);
                    if let Some(next) =
                        vox_core::install_chime::InstallChime::play_or_next_step(home)
                    {
                        println!("{next}");
                    }
                    0
                }
                Err(RuntimeInstallerError::ExecutablePathIsDirectory) => {
                    let _ = live_diagnostics(home).record_error(
                        "app",
                        "command_failed",
                        &RuntimeInstallerError::ExecutablePathIsDirectory.description(),
                    );
                    eprintln!("{}", CliMessages::EXECUTABLE_PATH_IS_DIRECTORY);
                    1
                }
                Err(error) => {
                    let detail = error.description();
                    let _ = live_diagnostics(home).record_error("app", "command_failed", &detail);
                    eprintln!("{}", CliMessages::command_failed("app/command_failed"));
                    1
                }
            }
        }
        VoxCommand::Init { repair } => run_init(home, repair),
        VoxCommand::Uninstall {
            codex,
            claude,
            grok,
            gemini,
        } => {
            let hosts = selected_hosts(codex, claude, grok, gemini, true);
            let source_executable = current_executable_url();
            let launchctl = ProcessLaunchctlRunner::new();
            let runtime = make_runtime(home, source_executable, &launchctl);
            match runtime.uninstall(&hosts) {
                Ok(result) => {
                    let mut names: Vec<&str> = hosts.iter().map(|h| h.as_str()).collect();
                    names.sort();
                    println!("uninstalled: {}", names.join(","));
                    print_preserved_files(&result.preserved_modified_files);
                    0
                }
                Err(error) => {
                    let detail = error.description();
                    let _ = live_diagnostics(home).record_error("app", "command_failed", &detail);
                    eprintln!("{}", CliMessages::command_failed("app/command_failed"));
                    1
                }
            }
        }
        VoxCommand::Allow(id) => run_permission_verdict(home, id.as_deref(), true),
        VoxCommand::Deny(id) => run_permission_verdict(home, id.as_deref(), false),
        VoxCommand::Skip { all } => {
            run_control(home, if all { Control::SkipAll } else { Control::Skip })
        }
        VoxCommand::Replay(count) => run_control(home, Control::Replay(count)),
        VoxCommand::Start => run_start(home),
        VoxCommand::Stop => run_stop(home),
        VoxCommand::Restart => run_restart(home),
        VoxCommand::Status { line: false } => {
            println!("{}", live_diagnostics(home).status_text());
            0
        }
        VoxCommand::Status { line: true } => {
            let reachable =
                UnixSocketClient::new(VoxPaths::for_home(home).socket_url).is_reachable();
            println!("{}", live_diagnostics(home).status_line(reachable));
            0
        }
        VoxCommand::Doctor => {
            let diagnostics = live_diagnostics(home);
            let findings = diagnostics.doctor();
            println!("{}", diagnostics.doctor_report_text_from(&findings));
            if findings.iter().any(|f| !f.ok) {
                1
            } else {
                0
            }
        }
        VoxCommand::Mute(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_mute(action.as_deref(), home)?;
            println!(
                "{}",
                if updated.muted {
                    CliMessages::MUTED
                } else {
                    CliMessages::UNMUTED
                }
            );
            Ok(())
        }),
        VoxCommand::Session(action) => run_session(home, &action),
        VoxCommand::Mode(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_mode(action.as_deref(), home)?;
            if action.is_none() {
                println!("{}", CliMessages::current_mode(updated.mode.as_str()));
            } else {
                println!("{}", CliMessages::mode_set(updated.mode.as_str()));
            }
            Ok(())
        }),
        VoxCommand::Companion(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_companion(action.as_deref(), home)?;
            println!(
                "{}",
                if updated.companion_enabled {
                    CliMessages::COMPANION_ON
                } else {
                    CliMessages::COMPANION_OFF
                }
            );
            Ok(())
        }),
        VoxCommand::Dnd(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_dnd(action.as_deref(), home)?;
            println!(
                "{}",
                if updated.dnd_sync {
                    CliMessages::DND_ON
                } else {
                    CliMessages::DND_OFF
                }
            );
            Ok(())
        }),
        VoxCommand::Mic(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_mic(action.as_deref(), home)?;
            println!(
                "{}",
                if updated.mic_sync {
                    CliMessages::MIC_ON
                } else {
                    CliMessages::MIC_OFF
                }
            );
            Ok(())
        }),
        VoxCommand::VoiceList => {
            println!("Qwen · {}", VoxCommand::english_voices().join(", "));
            println!("rotate · vox voice는 세션마다 순환, vox english voice는 여성 4명 중 순환");
            0
        }
        VoxCommand::VoicePreview(voice) => match request_voice_preview(home, voice) {
            Ok(()) => 0,
            Err(message) => {
                eprintln!("{message}");
                1
            }
        },
        VoxCommand::Briefing(setting) => print_configuration_result(home, || {
            ConfigurationCommands::apply_briefing(setting, home)?;
            println!("설정을 저장했습니다. 현재 설정은 vox status로 확인하세요.");
            Ok(())
        }),
        VoxCommand::English(action) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_english(action.as_deref(), home)?;
            if updated.english {
                println!("{}", CliMessages::english_on(updated.english_speed));
            } else {
                println!("{}", CliMessages::ENGLISH_OFF);
            }
            Ok(())
        }),
        VoxCommand::EnglishSpeed(value) => print_configuration_result(home, || {
            let updated = ConfigurationCommands::apply_english_speed(&value, home)?;
            println!("{}", CliMessages::english_speed_set(updated.english_speed));
            Ok(())
        }),
        VoxCommand::Hook { source } => {
            let Some(host) = (match source.as_str() {
                "codex" => Some(HostSource::Codex),
                "claude" => Some(HostSource::Claude),
                "grok" => Some(HostSource::Grok),
                "gemini" => Some(HostSource::Gemini),
                _ => None,
            }) else {
                eprintln!("--source는 codex, claude, grok, gemini 중 하나여야 합니다.");
                return 64;
            };
            const MAX_HOOK_INPUT_BYTES: u64 = 1024 * 1024;
            let mut input = Vec::new();
            let read_result = std::io::Read::read_to_end(
                &mut std::io::Read::take(std::io::stdin(), MAX_HOOK_INPUT_BYTES),
                &mut input,
            );
            if read_result.is_err() {
                let _ = std::io::stdout().write_all(b"{}");
                return 0;
            }
            let running_inside_grok = std::env::var_os("GROK_HOOK_EVENT").is_some();
            let output = HookCommandRunner::run_with(&input, host, home, running_inside_grok);
            let _ = std::io::stdout().write_all(&output);
            0
        }
        VoxCommand::Mcp => {
            let paths = VoxPaths::for_home(home);
            let sink = UnixSocketClient::new(paths.socket_url);
            let install_runner =
                LiveMcpInstallRunner::new(home.to_path_buf(), current_executable_url());
            let server = McpServer::new(home.to_path_buf(), sink, install_runner);
            server.run_with_permission_relay(std::io::stdin(), std::io::stdout());
            0
        }
        VoxCommand::Ui => ui::run(
            home,
            || live_diagnostics(home).service_rows(),
            request_voice_preview,
            run_restart,
            |home| {
                run_command(
                    VoxCommand::Install {
                        codex: false,
                        claude: false,
                        grok: false,
                        gemini: false,
                        repair: false,
                    },
                    home,
                )
            },
        ),
        VoxCommand::Daemon => unreachable!("handled in main() before run_command"),
    }
}

fn print_configuration_result(
    home: &std::path::Path,
    body: impl FnOnce() -> Result<(), vox_core::ConfigurationCommandError>,
) -> i32 {
    match body() {
        Ok(()) => 0,
        Err(error) => match &error {
            vox_core::ConfigurationCommandError::InvalidEnglishSpeed(raw) => {
                eprintln!("{}", CliMessages::english_speed_invalid(raw));
                64
            }
            vox_core::ConfigurationCommandError::CorruptConfig(_) => {
                let _ = live_diagnostics(home).record_error(
                    "config",
                    "corrupt_config",
                    &format!("{error:?}"),
                );
                eprintln!("설정 파일을 읽지 못했습니다. `~/.vox/config.json`의 JSON 형식을 확인해 주세요. (config/corrupt_config)");
                1
            }
            _ => {
                let _ = live_diagnostics(home).record_error(
                    "config",
                    "save_failed",
                    &format!("{error:?}"),
                );
                eprintln!(
                    "{}",
                    CliMessages::config_save_failed(
                        "`vox doctor`로 확인해 주세요. (config/save_failed)"
                    )
                );
                1
            }
        },
    }
}

fn request_voice_preview(home: &std::path::Path, voice: String) -> Result<(), &'static str> {
    let paths = VoxPaths::for_home(home);
    let config = vox_core::VoxConfiguration::load(&paths.config_url);
    if config.muted {
        return Err("음소거 중입니다.");
    }
    // 영어 듣기 중이면 영어, 아니면 한국어 문장으로 같은 목소리를 들려준다.
    let mut request = vox_core::install_chime::InstallChime::request(config.english);
    request.cue = None;
    request.envelope.voice = voice;
    request.envelope.text = if config.english {
        "Good morning! Let's take a look at your project and plan the next step."
    } else {
        "안녕하세요! 오늘 작업을 함께 살펴보고 다음 단계를 정해 볼게요."
    }
    .into();
    UnixSocketClient::new(paths.socket_url)
        .submit(&request)
        .map_err(|_| "미리 듣기를 요청하지 못했습니다. vox doctor로 연결을 확인하세요.")
}

fn run_start(home: &std::path::Path) -> i32 {
    let source_executable = current_executable_url();
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, source_executable, &launchctl);
    match runtime.start() {
        Ok(ServiceStartResult::AlreadyRunning) => {
            println!("{}", CliMessages::ALREADY_RUNNING);
            0
        }
        Ok(ServiceStartResult::Started) => {
            wait_for_daemon(home);
            println!("{}", CliMessages::STARTED);
            0
        }
        Err(RuntimeInstallerError::LaunchAgentMissing) => {
            eprintln!("{}", CliMessages::LAUNCH_AGENT_MISSING);
            1
        }
        Err(error) => {
            let _ = live_diagnostics(home).record_error(
                "daemon",
                "start_failed",
                &format!("{error:?}"),
            );
            eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
            1
        }
    }
}

/// launchctl은 bootstrap 직후 돌아오지만 데몬은 1초 안팎 뒤에 소켓을 연다. 바로 이어지는 doctor·speak가 실패하지 않도록 기다린다.
fn wait_for_daemon(home: &std::path::Path) {
    let socket = vox_core::VoxPaths::for_home(home).socket_url;
    let _ = vox_core::UnixSocketClient::new(socket)
        .wait_until_reachable(vox_core::UnixSocketClient::STARTUP_WAIT);
}

fn run_restart(home: &std::path::Path) -> i32 {
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, current_executable_url(), &launchctl);
    match runtime.restart() {
        Ok(()) => {
            wait_for_daemon(home);
            println!("{}", CliMessages::RESTARTED);
            0
        }
        Err(RuntimeInstallerError::LaunchAgentMissing) => {
            eprintln!("{}", CliMessages::LAUNCH_AGENT_MISSING);
            1
        }
        Err(error) => {
            let _ = live_diagnostics(home).record_error(
                "daemon",
                "start_failed",
                &format!("{error:?}"),
            );
            eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
            1
        }
    }
}

fn run_stop(home: &std::path::Path) -> i32 {
    let source_executable = current_executable_url();
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, source_executable, &launchctl);
    match runtime.stop() {
        Ok(()) => {
            println!("{}", CliMessages::STOPPED);
            0
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("daemon", "stop_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::stop_failed("daemon/stop_failed"));
            1
        }
    }
}

fn run_session(home: &std::path::Path, action: &str) -> i32 {
    let store = SessionMuteStore::new(VoxPaths::for_home(home).session_mute_url);
    let now = vox_core::session_state::now_seconds();
    let result = match action {
        "off" => store
            .update(|mutes| mutes.request(true, now))
            .map(|_| println!("{}", CliMessages::SESSION_OFF_PENDING)),
        "on" => store
            .update(|mutes| mutes.request(false, now))
            .map(|_| println!("{}", CliMessages::SESSION_ON_PENDING)),
        "clear" => store
            .update(|mutes| *mutes = Default::default())
            .map(|_| println!("{}", CliMessages::SESSION_CLEARED)),
        _ => {
            let mutes = store.load();
            println!(
                "muted sessions: {}",
                if mutes.muted.is_empty() {
                    "none".to_string()
                } else {
                    mutes.muted.join(", ")
                }
            );
            match mutes.pending {
                Some(pending) => println!(
                    "pending: {} (requested {}s ago)",
                    if pending.mute { "off" } else { "on" },
                    now.saturating_sub(pending.at)
                ),
                None => println!("pending: none"),
            }
            Ok(())
        }
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            1
        }
    }
}

fn run_control(home: &std::path::Path, control: Control) -> i32 {
    match UnixSocketClient::new(VoxPaths::for_home(home).socket_url).send_control(&control) {
        Ok(()) => 0,
        // 구버전 데몬은 제어 프레임을 발화로 읽다 실패해 NAK를 돌려준다.
        Err(UnixSocketError::Rejected) => {
            eprintln!("{}", CliMessages::DAEMON_OUTDATED);
            1
        }
        Err(_) => {
            eprintln!("{}", CliMessages::DAEMON_NOT_RUNNING);
            1
        }
    }
}

fn run_permission_verdict(home: &std::path::Path, request_id: Option<&str>, allow: bool) -> i32 {
    use vox_core::permission_relay::sanitize_terminal_text;
    let relay = PermissionRelay::new(VoxPaths::for_home(home).permissions_directory);
    let now = vox_core::session_state::now_seconds();
    let command = if allow { "allow" } else { "deny" };
    let request = match relay.target(request_id, now) {
        Ok((request, false)) => request,
        Ok((request, true)) => {
            // id 없이 골랐으면 무엇을 판정하는지 보여 주고 한 번 더 묻는다.
            let tool = sanitize_terminal_text(&request.tool_name);
            let description = sanitize_terminal_text(&request.description);
            println!("{}", CliMessages::permission_summary(&tool, &description));
            if !request.input_preview.is_empty() {
                println!("{}", sanitize_terminal_text(&request.input_preview));
            }
            print!("{}", CliMessages::confirm_permission(allow));
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            let _ = std::io::stdin().read_line(&mut answer);
            if !matches!(answer.trim(), "y" | "Y" | "yes") {
                println!("{}", CliMessages::CANCELLED);
                return 1;
            }
            request
        }
        Err(PermissionRelayError::Ambiguous(pending)) => {
            for request in pending {
                let tool = sanitize_terminal_text(&request.tool_name);
                let description = sanitize_terminal_text(&request.description);
                println!(
                    "  {}  {}",
                    request.request_id,
                    CliMessages::permission_summary(&tool, &description)
                );
            }
            eprintln!("{}", CliMessages::choose_permission(command));
            return 1;
        }
        Err(PermissionRelayError::NotPending) => {
            eprintln!("{}", CliMessages::NO_PENDING_PERMISSION);
            return 1;
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            return 1;
        }
    };
    let decision_now = vox_core::session_state::now_seconds();
    match relay.decide(&request.request_id, allow, decision_now) {
        Ok(_) => {
            println!(
                "{}",
                if allow {
                    CliMessages::PERMISSION_ALLOWED
                } else {
                    CliMessages::PERMISSION_DENIED
                }
            );
            0
        }
        Err(PermissionRelayError::NotPending) => {
            eprintln!("{}", CliMessages::NO_PENDING_PERMISSION);
            1
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            1
        }
    }
}
