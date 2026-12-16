// 실행 파일·호스트 배선·LaunchAgent를 하나의 install/start/stop/uninstall로 묶는다
use crate::diagnostics::Diagnostics;
use crate::embedded_templates::EmbeddedTemplates;
use crate::hook_event::HostSource;
use crate::host_installer::{HostInstallResult, HostInstaller};
use crate::install_manifest::{InstallManifest, InstallerDigest, OwnedRuntimeFile};
use crate::launch_agent_control::{LaunchAgentControl, LaunchctlError, LaunchctlRunning};
use crate::paths::VoxPaths;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// LaunchAgent가 없다는 사용자 메시지 — CLI 메시지 전체 집합이 포팅되면 `VoxCommand`의
/// `CliMessages`로 옮긴다.
pub const LAUNCH_AGENT_MISSING_MESSAGE: &str = "LaunchAgent가 없습니다. vox install을 실행하세요.";
pub const EXECUTABLE_PATH_IS_DIRECTORY_MESSAGE: &str =
    "실행 파일 경로가 디렉터리입니다. ~/.local/bin/vox 를 비운 뒤 다시 설치하세요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStartResult {
    Started,
    AlreadyRunning,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RuntimeInstallerError {
    LaunchctlFailed(i32),
    AtomicExecutableReplacementFailed,
    ExecutablePathIsDirectory,
    LaunchAgentMissing,
    /// 실패한 단계와 원인(`hosts: SettingsRootMustBeObject` 등). 원인을 버리면 사용자가 고칠 곳을 모른다.
    Io(String),
}

impl RuntimeInstallerError {
    pub fn description(&self) -> String {
        match self {
            RuntimeInstallerError::LaunchctlFailed(status) => {
                format!("launchctl failed ({status})")
            }
            RuntimeInstallerError::AtomicExecutableReplacementFailed => {
                "실행 파일을 바꾸지 못했습니다.".to_string()
            }
            RuntimeInstallerError::ExecutablePathIsDirectory => {
                EXECUTABLE_PATH_IS_DIRECTORY_MESSAGE.to_string()
            }
            RuntimeInstallerError::LaunchAgentMissing => LAUNCH_AGENT_MISSING_MESSAGE.to_string(),
            RuntimeInstallerError::Io(detail) => format!("입출력 오류가 발생했습니다 ({detail})."),
        }
    }
}

impl From<LaunchctlError> for RuntimeInstallerError {
    fn from(value: LaunchctlError) -> Self {
        match value {
            LaunchctlError::LaunchctlFailed(status) => {
                RuntimeInstallerError::LaunchctlFailed(status)
            }
            LaunchctlError::LaunchctlFailedWithDetail { status, stderr } => {
                RuntimeInstallerError::Io(format!("launchctl ({status}): {stderr}"))
            }
            LaunchctlError::SpawnFailed => RuntimeInstallerError::LaunchctlFailed(-1),
        }
    }
}

pub struct RuntimeInstaller<'a> {
    home: PathBuf,
    codex_paths: crate::CodexPaths,
    source_executable: PathBuf,
    /// 호스트·LaunchAgent가 가리킬 경로. Homebrew면 brew 링크(복사하지 않음), 아니면 `~/.local/bin` 복사본.
    executable_url: PathBuf,
    launchctl: &'a dyn LaunchctlRunning,
    user_id: u32,
}

impl<'a> RuntimeInstaller<'a> {
    pub fn new(
        home: PathBuf,
        source_executable: PathBuf,
        launchctl: &'a dyn LaunchctlRunning,
        user_id: u32,
    ) -> Self {
        let codex_paths = crate::CodexPaths::for_home(&home);
        let executable_url = crate::paths::executable_url_for(&home, &source_executable);
        RuntimeInstaller {
            home,
            codex_paths,
            source_executable,
            executable_url,
            launchctl,
            user_id,
        }
    }

    /// 테스트가 Homebrew 링크 자리를 임시 경로로 바꿀 때 쓴다.
    pub fn with_executable_url(mut self, url: PathBuf) -> Self {
        self.executable_url = url;
        self
    }

    fn is_copied_executable(&self, paths: &VoxPaths) -> bool {
        self.executable_url == paths.local_executable_url
    }

    pub fn with_codex_paths(mut self, paths: crate::CodexPaths) -> Self {
        self.codex_paths = paths;
        self
    }

    pub fn install(
        &self,
        hosts: &HashSet<HostSource>,
    ) -> Result<HostInstallResult, RuntimeInstallerError> {
        let paths = VoxPaths::for_home(&self.home);
        Self::move_legacy_settings(&paths)
            .map_err(|error| RuntimeInstallerError::Io(format!("settings: {error:?}")))?;
        let recorded_executable = InstallManifest::load(&paths.install_manifest_url)
            .ok()
            .and_then(|manifest| {
                manifest
                    .runtime_files
                    .into_iter()
                    .find(|f| Path::new(&f.path) == self.executable_url)
            })
            .map(|owned| owned.sha256);
        if self.is_copied_executable(&paths) {
            self.install_executable(&self.source_executable, &self.executable_url)?;
        }
        let host_result = HostInstaller::new(self.home.clone(), self.executable_url.clone(), None)
            .with_codex_paths(self.codex_paths.clone())
            .install(hosts)
            .map_err(|error| RuntimeInstallerError::Io(format!("hosts: {error:?}")))?;
        let launch_agent_data = EmbeddedTemplates::launch_agent(&self.executable_url);
        // brew upgrade는 install 없이 바이너리를 바꾸므로 파일 비교가 아니라 지난 install 기록과 비교한다.
        let executable_changed = recorded_executable
            != fs::read(&self.executable_url)
                .ok()
                .map(|data| InstallerDigest::data(&data));
        let plist_changed =
            fs::read(&paths.launch_agent_url).ok().as_deref() != Some(launch_agent_data.as_bytes());
        // 바이트가 같아도 plist를 다시 쓰면 mtime이 바뀌고, macOS Background Task Management는
        // 로그인 항목의 plist mtime이 바뀔 때마다 재스캔한다. install을 반복 실행하면(루프 등)
        // BTM 자체의 알림 속도 제한에 걸려 `launchctl bootstrap`이 EIO로 실패한다. 바뀐 게
        // 없으면 재작성과 bootout/bootstrap 재등록을 모두 건너뛴다.
        if plist_changed {
            crate::install_manifest::AtomicInstallerFile::write(
                launch_agent_data.as_bytes(),
                &paths.launch_agent_url,
                0o600,
            )
            .map_err(|error| RuntimeInstallerError::Io(format!("launch_agent: {error:?}")))?;
        }
        self.record_runtime_ownership(&paths)?;
        // 런타임 미준비로 파킹한 데몬은 다시 등록해도 또 파킹만 한다. `vox init`이 재시작하므로 건드리지 않는다.
        if (executable_changed || plist_changed || !self.is_agent_healthy())
            && !self.is_parked_for_runtime()
        {
            self.bootstrap_launch_agent(&paths)?;
        }
        Ok(host_result)
    }

    /// 프로세스는 살아 있고 소켓은 없으며 런타임이 실제로 미준비인 데몬.
    /// last-error 문자열은 훅 전송 실패 등으로 덮어써지거나 낡아 남으므로 판정에 쓰지 않는다.
    fn is_parked_for_runtime(&self) -> bool {
        let snapshot = Diagnostics::new(&self.home)
            .with_codex_paths(self.codex_paths.clone())
            .status();
        matches!(
            snapshot.process,
            crate::diagnostics::DaemonProcessState::Running
        ) && !snapshot.socket_present
            && !crate::runtime_init::RuntimeState::inspect(
                &crate::runtime_init::RuntimePaths::for_home(&self.home),
            )
            .healthy()
    }

    fn is_agent_healthy(&self) -> bool {
        let snapshot = Diagnostics::new(&self.home)
            .with_codex_paths(self.codex_paths.clone())
            .status();
        matches!(
            snapshot.process,
            crate::diagnostics::DaemonProcessState::Running
        ) && snapshot.socket_reachable
    }

    /// 기존 LaunchAgent를 활성화한다. plist를 쓰거나 config.json을 바꾸지 않는다.
    pub fn start(&self) -> Result<ServiceStartResult, RuntimeInstallerError> {
        let paths = VoxPaths::for_home(&self.home);
        if !paths.launch_agent_url.exists() {
            return Err(RuntimeInstallerError::LaunchAgentMissing);
        }
        if matches!(
            Diagnostics::new(&self.home)
                .with_codex_paths(self.codex_paths.clone())
                .status()
                .process,
            crate::diagnostics::DaemonProcessState::Running
        ) {
            return Ok(ServiceStartResult::AlreadyRunning);
        }
        self.bootstrap_launch_agent(&paths)?;
        Ok(ServiceStartResult::Started)
    }

    /// 실행 중이어도 에이전트를 내리고 다시 올린다. plist와 실행 파일은 바꾸지 않는다(새 바이너리는 `install`).
    pub fn restart(&self) -> Result<(), RuntimeInstallerError> {
        let paths = VoxPaths::for_home(&self.home);
        if !paths.launch_agent_url.exists() {
            return Err(RuntimeInstallerError::LaunchAgentMissing);
        }
        self.bootstrap_launch_agent(&paths)
    }

    /// 에이전트를 비활성화하고 부트아웃한다. plist와 실행 파일은 유지한다.
    pub fn stop(&self) -> Result<(), RuntimeInstallerError> {
        self.disable_and_bootout()
    }

    /// enable, 이전 작업 bootout, 그다음 bootstrap. bootstrap I/O 경쟁 시 한 번 재시도한다.
    fn bootstrap_launch_agent(&self, paths: &VoxPaths) -> Result<(), RuntimeInstallerError> {
        let domain = format!("gui/{}", self.user_id);
        let service = format!("{domain}/com.vox.tts");
        // 메뉴 종료는 KeepAlive가 재기동하지 않도록 에이전트를 disable한다 — install에서 재활성화.
        self.launchctl
            .run(&LaunchAgentControl::enable_arguments(self.user_id), true)?;
        self.launchctl
            .run(&["bootout".to_string(), service.clone()], true)?;
        let bootstrap_args = vec![
            "bootstrap".to_string(),
            domain.clone(),
            paths.launch_agent_url.to_string_lossy().to_string(),
        ];
        if self.launchctl.run(&bootstrap_args, false).is_err() {
            // 살아있는 에이전트를 동시에 교체하면 EIO가 한 번 날 수 있다 — bootout 후 재시도.
            self.launchctl
                .run(&["bootout".to_string(), service], true)?;
            std::thread::sleep(std::time::Duration::from_millis(300));
            self.launchctl
                .run(&LaunchAgentControl::enable_arguments(self.user_id), true)?;
            self.launchctl.run(&bootstrap_args, false)?;
        }
        Ok(())
    }

    pub fn uninstall(
        &self,
        hosts: &HashSet<HostSource>,
    ) -> Result<HostInstallResult, RuntimeInstallerError> {
        let paths = VoxPaths::for_home(&self.home);
        let host_result = HostInstaller::new(self.home.clone(), self.executable_url.clone(), None)
            .with_codex_paths(self.codex_paths.clone())
            .uninstall(hosts)
            .map_err(|error| RuntimeInstallerError::Io(format!("hosts: {error:?}")))?;
        let mut preserved = host_result.preserved_modified_files;
        // HostInstaller::uninstall이 저장한 최신 매니페스트를 다시 읽어야 훅·파일 제거 내역을 덮어쓰지 않는다.
        let mut manifest = InstallManifest::load(&paths.install_manifest_url)
            .map_err(|error| RuntimeInstallerError::Io(format!("manifest: {error:?}")))?;

        // 다른 호스트가 남아 있으면 데몬·LaunchAgent·실행 파일은 유지한다.
        if manifest.hooks.is_empty() && manifest.files.is_empty() {
            self.disable_and_bootout()?;
            // Homebrew 링크는 brew 소유이므로 지우지 않는다. 지우는 것은 install이 복사한 `~/.local/bin` 본뿐이다.
            let removable = [
                paths.launch_agent_url.clone(),
                paths.local_executable_url.clone(),
            ];
            for url in &removable {
                let Some(owned) = manifest
                    .runtime_files
                    .iter()
                    .find(|f| Path::new(&f.path) == url.as_path())
                else {
                    continue;
                };
                if !url.exists() || url.is_dir() {
                    continue;
                }
                let Ok(data) = fs::read(url) else { continue };
                let digest = InstallerDigest::data(&data);
                if digest == owned.sha256 {
                    fs::remove_file(url).ok();
                } else {
                    preserved.push(url.to_string_lossy().to_string());
                }
            }
            manifest.runtime_files.retain(|owned| {
                !removable
                    .iter()
                    .chain([&self.executable_url])
                    .any(|url| url.as_path() == Path::new(&owned.path))
            });
            manifest
                .save(&paths.install_manifest_url)
                .map_err(|error| RuntimeInstallerError::Io(format!("manifest: {error:?}")))?;
        }
        preserved.sort();
        Ok(HostInstallResult {
            codex_review_required: false,
            preserved_modified_files: preserved,
        })
    }

    fn disable_and_bootout(&self) -> Result<(), RuntimeInstallerError> {
        self.launchctl
            .run(&LaunchAgentControl::disable_arguments(self.user_id), true)?;
        self.launchctl
            .run(&LaunchAgentControl::bootout_arguments(self.user_id), true)?;
        Ok(())
    }

    fn install_executable(
        &self,
        source: &Path,
        destination: &Path,
    ) -> Result<(), RuntimeInstallerError> {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        if destination.is_dir() {
            return Err(RuntimeInstallerError::ExecutablePathIsDirectory);
        }
        let canonical_source = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
        let canonical_destination =
            fs::canonicalize(destination).unwrap_or_else(|_| destination.to_path_buf());
        if canonical_source == canonical_destination {
            fs::set_permissions(destination, fs::Permissions::from_mode(0o755))
                .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
            return Ok(());
        }

        let directory = destination
            .parent()
            .ok_or(RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
        fs::create_dir_all(directory)
            .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".vox.{}.{counter}.tmp", std::process::id()));

        let result = (|| -> Result<(), RuntimeInstallerError> {
            fs::copy(source, &temporary)
                .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))
                .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
            {
                let file = fs::File::open(&temporary)
                    .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
                file.sync_all()
                    .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
            }

            if destination.exists() {
                let temp_cstr = Self::path_cstr(&temporary)?;
                let dest_cstr = Self::path_cstr(destination)?;
                // SAFETY: `temp_cstr` and `dest_cstr` are valid NUL-terminated C strings from raw OS path bytes;
                // both paths are absolute, so AT_FDCWD is unused.
                let swapped = unsafe {
                    libc::renameatx_np(
                        libc::AT_FDCWD,
                        temp_cstr.as_ptr(),
                        libc::AT_FDCWD,
                        dest_cstr.as_ptr(),
                        libc::RENAME_SWAP,
                    )
                };
                if swapped != 0 {
                    return Err(RuntimeInstallerError::AtomicExecutableReplacementFailed);
                }
                let _ = fs::remove_file(&temporary);
            } else {
                fs::rename(&temporary, destination)
                    .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)?;
            }
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn record_runtime_ownership(&self, paths: &VoxPaths) -> Result<(), RuntimeInstallerError> {
        let mut manifest = InstallManifest::load(&paths.install_manifest_url)
            .map_err(|error| RuntimeInstallerError::Io(format!("manifest: {error:?}")))?;
        // Homebrew로 옮겨 왔으면 이전 install이 복사한 본은 기록과 같을 때만 지운다. 사용자가 고쳐 둔
        // 호스트 MCP 등록이 아직 옛 경로를 가리키면 그 호스트가 깨지므로 남긴다.
        let host_still_uses_old_path = || {
            [
                HostSource::Codex,
                HostSource::Claude,
                HostSource::Grok,
                HostSource::Gemini,
            ]
            .into_iter()
            .any(|host| {
                crate::host_mcp_status::HostMcpProbe::status_for_host(
                    &self.home,
                    &self.executable_url,
                    &self.codex_paths,
                    host,
                )
                .state
                    == crate::host_mcp_status::HostMcpState::StalePath
            })
        };
        if !self.is_copied_executable(paths) && !host_still_uses_old_path() {
            let local = &paths.local_executable_url;
            let owned = manifest
                .runtime_files
                .iter()
                .find(|f| Path::new(&f.path) == local.as_path());
            if let (Some(owned), Ok(data)) = (owned, fs::read(local)) {
                if InstallerDigest::data(&data) == owned.sha256 {
                    fs::remove_file(local).ok();
                }
            }
            manifest
                .runtime_files
                .retain(|owned| Path::new(&owned.path) != local.as_path());
        }
        let urls = [self.executable_url.clone(), paths.launch_agent_url.clone()];
        manifest.runtime_files.retain(|owned| {
            !urls
                .iter()
                .any(|url| url.as_path() == Path::new(&owned.path))
        });
        for url in &urls {
            let data = fs::read(url)
                .map_err(|error| RuntimeInstallerError::Io(format!("runtime_file: {error:?}")))?;
            manifest.runtime_files.push(OwnedRuntimeFile {
                path: url.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(&data),
            });
        }
        manifest
            .save(&paths.install_manifest_url)
            .map_err(|error| RuntimeInstallerError::Io(format!("manifest: {error:?}")))
    }

    /// 0.8.3 이하가 Application Support에 둔 config.json·models를 `~/.vox`로 옮긴다. 새 위치에 이미 있으면 그대로 둔다.
    fn move_legacy_settings(paths: &VoxPaths) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let moves = [
            (&paths.legacy_config_url, &paths.config_url),
            (&paths.legacy_models_directory, &paths.models_directory),
        ];
        if moves.iter().all(|(legacy, _)| !legacy.exists()) {
            return Ok(());
        }
        fs::create_dir_all(&paths.settings_directory)?;
        fs::set_permissions(&paths.settings_directory, fs::Permissions::from_mode(0o700))?;
        for (legacy, current) in moves {
            if legacy.exists() && !current.exists() {
                fs::rename(legacy, current)?;
            }
        }
        Ok(())
    }

    fn path_cstr(path: &Path) -> Result<std::ffi::CString, RuntimeInstallerError> {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| RuntimeInstallerError::AtomicExecutableReplacementFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct EventLog {
        values: Mutex<Vec<String>>,
    }
    impl EventLog {
        fn new() -> Self {
            EventLog {
                values: Mutex::new(Vec::new()),
            }
        }
        fn append(&self, value: &str) {
            self.values.lock().unwrap().push(value.to_string());
        }
        fn values(&self) -> Vec<String> {
            self.values.lock().unwrap().clone()
        }
    }

    struct FakeLaunchctlRunner<'a> {
        events: &'a EventLog,
        executable_to_observe: Option<PathBuf>,
        fail_bootstrap: bool,
    }
    impl<'a> LaunchctlRunning for FakeLaunchctlRunner<'a> {
        fn run(&self, arguments: &[String], _allow_failure: bool) -> Result<(), LaunchctlError> {
            match arguments.first().map(|s| s.as_str()) {
                Some("bootout") => {
                    let suffix = match &self.executable_to_observe {
                        Some(path) if path.exists() => ":binary-present",
                        Some(_) => ":binary-missing",
                        None => "",
                    };
                    self.events.append(&format!("bootout{suffix}"));
                }
                Some("bootstrap") => {
                    self.events.append("bootstrap");
                    if self.fail_bootstrap {
                        return Err(LaunchctlError::LaunchctlFailed(1));
                    }
                }
                Some("enable") => self.events.append("enable"),
                Some("disable") => self.events.append("disable"),
                _ => {}
            }
            Ok(())
        }
    }

    fn temporary_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = std::env::temp_dir().join(format!("vox-runtime-tests-{nanos}-{counter}"));
        fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn install_copies_binary_and_bootstraps_idempotently() {
        let home = temporary_home();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let paths = VoxPaths::for_home(&home);
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        installer.install(&HashSet::new()).unwrap();
        installer.install(&HashSet::new()).unwrap();

        let installed = &paths.executable_url;
        assert!(installed.to_string_lossy().ends_with("/.local/bin/vox"));
        assert_eq!(fs::read(installed).unwrap(), b"binary");
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(installed).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        let recorded = events.values();
        assert_eq!(
            recorded,
            vec![
                "enable",
                "bootout",
                "bootstrap",
                "enable",
                "bootout",
                "bootstrap"
            ]
        );
        let plist = fs::read_to_string(&paths.launch_agent_url).unwrap();
        assert!(plist.contains(&installed.to_string_lossy().to_string()));
        assert!(plist.contains("daemon"));
        assert!(!plist.contains("AssociatedBundleIdentifiers"));
        let manifest = InstallManifest::load(&paths.install_manifest_url).unwrap();
        assert!(manifest
            .runtime_files
            .iter()
            .any(|f| f.path == installed.to_string_lossy()));
        assert!(!manifest
            .runtime_files
            .iter()
            .any(|f| f.path.contains(".app")));

        fs::remove_dir_all(&home).ok();
    }

    /// 유닉스 도메인 소켓 경로 길이 제한(104바이트)을 넘지 않는 짧은 임시 홈.
    fn short_temporary_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let url = PathBuf::from(format!(
            "/tmp/vox-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn install_skips_bootstrap_when_agent_is_already_healthy_and_unchanged() {
        let home = short_temporary_home();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let paths = VoxPaths::for_home(&home);
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        installer.install(&HashSet::new()).unwrap();

        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(&paths.socket_url).unwrap();

        installer.install(&HashSet::new()).unwrap();

        assert_eq!(events.values(), vec!["enable", "bootout", "bootstrap"]);

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn homebrew_install_wires_the_brew_link_without_copying_and_removes_the_old_copy() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let brew_link = home.join("homebrew/bin/vox");
        fs::create_dir_all(brew_link.parent().unwrap()).unwrap();
        fs::write(&brew_link, "brew-binary").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&brew_link, fs::Permissions::from_mode(0o555)).unwrap();
        fs::create_dir_all(paths.local_executable_url.parent().unwrap()).unwrap();
        fs::write(&paths.local_executable_url, "old-copy").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.local_executable_url.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"old-copy"),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), brew_link.clone(), &launchctl, 501)
            .with_executable_url(brew_link.clone());

        installer.install(&HashSet::new()).unwrap();

        assert!(!paths.local_executable_url.exists(), "이전 복사본은 지운다");
        assert_eq!(fs::read(&brew_link).unwrap(), b"brew-binary");
        assert_eq!(
            fs::metadata(&brew_link).unwrap().permissions().mode() & 0o777,
            0o555,
            "brew 파일은 건드리지 않는다"
        );
        assert!(fs::read_to_string(&paths.launch_agent_url)
            .unwrap()
            .contains(&brew_link.to_string_lossy().to_string()));
        let manifest = InstallManifest::load(&paths.install_manifest_url).unwrap();
        assert!(!manifest
            .runtime_files
            .iter()
            .any(|f| Path::new(&f.path) == paths.local_executable_url));

        installer.uninstall(&HashSet::new()).unwrap();
        assert_eq!(
            fs::read(&brew_link).unwrap(),
            b"brew-binary",
            "uninstall은 brew 링크를 지우지 않는다"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn homebrew_install_keeps_the_old_copy_while_a_host_still_points_at_it() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let brew_link = home.join("homebrew/bin/vox");
        fs::create_dir_all(brew_link.parent().unwrap()).unwrap();
        fs::write(&brew_link, "brew-binary").unwrap();
        fs::create_dir_all(paths.local_executable_url.parent().unwrap()).unwrap();
        fs::write(&paths.local_executable_url, "old-copy").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.local_executable_url.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"old-copy"),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        // 사용자가 고쳐 설치기가 건드리지 않는 Codex 등록이 아직 옛 복사본을 가리킨다.
        let codex_config = home.join(".codex/config.toml");
        fs::create_dir_all(codex_config.parent().unwrap()).unwrap();
        fs::write(
            &codex_config,
            format!(
                "[mcp_servers.vox]\ncommand = \"{}\"\nargs = [\"mcp\", \"--custom\"]\n",
                paths.local_executable_url.display()
            ),
        )
        .unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };

        RuntimeInstaller::new(home.clone(), brew_link.clone(), &launchctl, 501)
            .with_executable_url(brew_link.clone())
            .install(&HashSet::new())
            .unwrap();

        assert_eq!(fs::read(&paths.local_executable_url).unwrap(), b"old-copy");
        let manifest = InstallManifest::load(&paths.install_manifest_url).unwrap();
        assert!(
            manifest
                .runtime_files
                .iter()
                .any(|f| Path::new(&f.path) == paths.local_executable_url),
            "다음 install이 정리할 수 있게 기록을 남긴다"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn homebrew_upgrade_restarts_the_agent_once_the_brew_binary_changes() {
        let home = short_temporary_home();
        let paths = VoxPaths::for_home(&home);
        let brew_link = home.join("homebrew/bin/vox");
        fs::create_dir_all(brew_link.parent().unwrap()).unwrap();
        fs::write(&brew_link, "v1").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), brew_link.clone(), &launchctl, 501)
            .with_executable_url(brew_link.clone());
        installer.install(&HashSet::new()).unwrap();
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(&paths.socket_url).unwrap();

        installer.install(&HashSet::new()).unwrap();
        fs::write(&brew_link, "v2").unwrap();
        installer.install(&HashSet::new()).unwrap();

        let bootstraps = events
            .values()
            .iter()
            .filter(|value| *value == "bootstrap")
            .count();
        assert_eq!(bootstraps, 2, "{:?}", events.values());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_moves_the_legacy_config_and_models_into_the_settings_directory() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let model_name = "qwen3-tts-1.7b-customvoice";
        fs::create_dir_all(paths.legacy_models_directory.join(model_name)).unwrap();
        fs::write(
            paths
                .legacy_models_directory
                .join(model_name)
                .join("model.safetensors"),
            "weights",
        )
        .unwrap();
        fs::write(&paths.legacy_config_url, r#"{"mode":"quiet"}"#).unwrap();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };

        RuntimeInstaller::new(home.clone(), source, &launchctl, 501)
            .install(&HashSet::new())
            .unwrap();

        assert_eq!(
            fs::read_to_string(&paths.config_url).unwrap(),
            r#"{"mode":"quiet"}"#
        );
        assert_eq!(
            fs::read(
                paths
                    .models_directory
                    .join(model_name)
                    .join("model.safetensors")
            )
            .unwrap(),
            b"weights"
        );
        assert!(!paths.legacy_config_url.exists());
        assert!(!paths.legacy_models_directory.exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&paths.settings_directory)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_keeps_an_existing_settings_directory_over_the_legacy_files() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.legacy_config_url.parent().unwrap()).unwrap();
        fs::write(&paths.legacy_config_url, "old").unwrap();
        fs::create_dir_all(&paths.settings_directory).unwrap();
        fs::write(&paths.config_url, "new").unwrap();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };

        RuntimeInstaller::new(home.clone(), source, &launchctl, 501)
            .install(&HashSet::new())
            .unwrap();

        assert_eq!(fs::read_to_string(&paths.config_url).unwrap(), "new");
        assert_eq!(fs::read_to_string(&paths.legacy_config_url).unwrap(), "old");

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_boots_out_before_removing_executable() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.executable_url.parent().unwrap()).unwrap();
        fs::write(&paths.executable_url, "binary").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.executable_url.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"binary"),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: Some(paths.executable_url.clone()),
            fail_bootstrap: false,
        };
        let installer =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl, 501);

        installer.uninstall(&HashSet::new()).unwrap();

        assert_eq!(events.values(), vec!["disable", "bootout:binary-present"]);
        assert!(!paths.executable_url.exists());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_keeps_executable_when_digest_differs() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.executable_url.parent().unwrap()).unwrap();
        fs::write(&paths.executable_url, "user-binary").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.executable_url.to_string_lossy().to_string(),
                sha256: "0".repeat(64),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();

        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let result =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl, 501)
                .uninstall(&HashSet::new())
                .unwrap();

        assert_eq!(fs::read(&paths.executable_url).unwrap(), b"user-binary");
        assert_eq!(
            result.preserved_modified_files,
            vec![paths.executable_url.to_string_lossy().to_string()]
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_preserves_modified_launch_agent() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "user modified plist").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.launch_agent_url.to_string_lossy().to_string(),
                sha256: "0".repeat(64),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();

        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let result =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl, 501)
                .uninstall(&HashSet::new())
                .unwrap();

        assert_eq!(
            fs::read(&paths.launch_agent_url).unwrap(),
            b"user modified plist"
        );
        assert_eq!(
            result.preserved_modified_files,
            vec![paths.launch_agent_url.to_string_lossy().to_string()]
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_refuses_an_executable_directory() {
        let blocked = temporary_home();
        let destination = VoxPaths::for_home(&blocked).executable_url;
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("child"), "keep").unwrap();
        let blocked_source = blocked.join("build/vox");
        fs::create_dir_all(blocked_source.parent().unwrap()).unwrap();
        fs::write(&blocked_source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let blocked_installer =
            RuntimeInstaller::new(blocked.clone(), blocked_source, &launchctl, 501);

        let result = blocked_installer.install(&HashSet::new());

        assert_eq!(
            result,
            Err(RuntimeInstallerError::ExecutablePathIsDirectory)
        );
        assert!(destination.join("child").exists());
        assert_eq!(
            RuntimeInstallerError::ExecutablePathIsDirectory.description(),
            EXECUTABLE_PATH_IS_DIRECTORY_MESSAGE
        );

        fs::remove_dir_all(&blocked).ok();
    }

    #[test]
    fn host_wiring_failure_names_the_step_and_cause() {
        let home = temporary_home();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude/settings.json"), "[]").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        let error = installer
            .install(&[HostSource::Claude].into_iter().collect())
            .unwrap_err();
        assert_eq!(
            error,
            RuntimeInstallerError::Io("hosts: SettingsRootMustBeObject".to_string())
        );
        assert!(error
            .description()
            .contains("hosts: SettingsRootMustBeObject"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn failed_bootstrap_throws() {
        let home = temporary_home();
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: true,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        let result = installer.install(&HashSet::new());
        assert!(result.is_err());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn restart_reregisters_even_while_running_and_refuses_without_plist() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl, 501);

        assert_eq!(
            installer.restart(),
            Err(RuntimeInstallerError::LaunchAgentMissing)
        );
        assert!(events.values().is_empty());

        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        assert_eq!(installer.restart(), Ok(()));
        assert_eq!(events.values(), vec!["enable", "bootout", "bootstrap"]);
        assert_eq!(
            fs::read(&paths.launch_agent_url).unwrap(),
            b"plist",
            "plist는 다시 쓰지 않는다"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn start_refuses_missing_plist_and_a_running_process() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        crate::configuration::VoxConfiguration {
            mode: crate::configuration::VoxMode::Focus,
            muted: false,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        let config_before = fs::read(&paths.config_url).unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl, 501);

        assert_eq!(
            installer.start(),
            Err(RuntimeInstallerError::LaunchAgentMissing)
        );
        assert_eq!(fs::read(&paths.config_url).unwrap(), config_before);

        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        let events2 = EventLog::new();
        let launchctl2 = FakeLaunchctlRunner {
            events: &events2,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let running =
            RuntimeInstaller::new(home.clone(), paths.executable_url.clone(), &launchctl2, 501);
        assert_eq!(running.start(), Ok(ServiceStartResult::AlreadyRunning));
        assert!(events2.values().is_empty());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_with_hosts_clears_manifest_and_partial_uninstall_preserves_daemon() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        let both: HashSet<HostSource> =
            [HostSource::Claude, HostSource::Grok].into_iter().collect();
        installer.install(&both).unwrap();
        let events_after_install = events.values().len();

        // Grok만 제거하면 Claude가 남아 있으므로 LaunchAgent·실행 파일·데몬을 유지한다.
        installer
            .uninstall(&[HostSource::Grok].into_iter().collect())
            .unwrap();
        assert_eq!(
            events.values().len(),
            events_after_install,
            "부분 제거에서는 disable/bootout을 호출하지 않는다"
        );
        assert!(paths.launch_agent_url.exists());
        assert!(paths.local_executable_url.exists());
        let manifest = InstallManifest::load(&paths.install_manifest_url).unwrap();
        assert!(!manifest.hooks.iter().any(|h| h.host == HostSource::Grok));
        assert!(!manifest.files.iter().any(|f| f.host == HostSource::Grok));
        assert!(manifest.hooks.iter().any(|h| h.host == HostSource::Claude));
        assert!(manifest.files.iter().any(|f| f.host == HostSource::Claude));

        // 남은 Claude까지 제거하면 LaunchAgent·실행 파일을 지우고 매니페스트를 비운다.
        installer
            .uninstall(&[HostSource::Claude].into_iter().collect())
            .unwrap();
        let recorded = events.values();
        assert_eq!(&recorded[events_after_install..], &["disable", "bootout"]);
        assert!(!paths.launch_agent_url.exists());
        assert!(!paths.local_executable_url.exists());
        let manifest = InstallManifest::load(&paths.install_manifest_url).unwrap();
        assert!(manifest.hooks.is_empty());
        assert!(manifest.files.is_empty());
        assert!(manifest.runtime_files.is_empty());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_does_not_reregister_a_daemon_parked_for_the_runtime() {
        let home = short_temporary_home();
        let paths = VoxPaths::for_home(&home);
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);
        installer.install(&HashSet::new()).unwrap();
        let after_first = events.values().len();

        // 파킹: pid는 살아 있고 소켓은 없으며 last-error가 runtime/not_initialized.
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        let diagnostics = Diagnostics::new(&home);
        diagnostics
            .record_error(
                "runtime",
                "not_initialized",
                "먼저 `vox init`을 실행해 주세요.",
            )
            .unwrap();
        installer.install(&HashSet::new()).unwrap();
        assert_eq!(events.values().len(), after_first, "재등록하지 않는다");

        // 파킹 중 훅 전송 실패가 last-error를 덮어써도 런타임이 미준비면 여전히 재등록하지 않는다.
        diagnostics
            .record_error("hook", "delivery_failed", "x")
            .unwrap();
        installer.install(&HashSet::new()).unwrap();
        assert_eq!(
            events.values().len(),
            after_first,
            "훅 오류로 판정이 풀리지 않는다"
        );

        // 낡은 not_initialized가 남아 있어도 런타임이 정상이면 다시 등록한다(영구 차단 금지).
        diagnostics
            .record_error(
                "runtime",
                "not_initialized",
                "먼저 `vox init`을 실행해 주세요.",
            )
            .unwrap();
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        installer.install(&HashSet::new()).unwrap();
        assert!(
            events.values().len() > after_first,
            "런타임이 정상이면 재등록한다"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn is_agent_healthy_returns_false_when_socket_exists_but_unreachable() {
        let home = short_temporary_home();
        let paths = VoxPaths::for_home(&home);
        let source = home.join("build/vox");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "binary").unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };
        let installer = RuntimeInstaller::new(home.clone(), source, &launchctl, 501);

        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, std::process::id().to_string()).unwrap();
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        // 연결할 수 없는 파일만 남아 있으면 healthy가 아니다.
        fs::write(&paths.socket_url, "stale").unwrap();
        assert!(!installer.is_agent_healthy());

        fs::remove_file(&paths.socket_url).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(&paths.socket_url).unwrap();
        assert!(installer.is_agent_healthy());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn homebrew_install_keeps_the_old_copy_while_gemini_still_points_at_it() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let brew_link = home.join("homebrew/bin/vox");
        fs::create_dir_all(brew_link.parent().unwrap()).unwrap();
        fs::write(&brew_link, "brew-binary").unwrap();
        fs::create_dir_all(paths.local_executable_url.parent().unwrap()).unwrap();
        fs::write(&paths.local_executable_url, "old-copy").unwrap();
        InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![OwnedRuntimeFile {
                path: paths.local_executable_url.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"old-copy"),
            }],
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        let gemini_settings = home.join(".gemini/settings.json");
        fs::create_dir_all(gemini_settings.parent().unwrap()).unwrap();
        fs::write(
            &gemini_settings,
            serde_json::to_vec(&serde_json::json!({
                "mcpServers": {"vox": {"command": paths.local_executable_url.to_string_lossy(), "args": ["mcp"]}}
            }))
            .unwrap(),
        )
        .unwrap();
        let events = EventLog::new();
        let launchctl = FakeLaunchctlRunner {
            events: &events,
            executable_to_observe: None,
            fail_bootstrap: false,
        };

        RuntimeInstaller::new(home.clone(), brew_link.clone(), &launchctl, 501)
            .with_executable_url(brew_link)
            .install(&HashSet::new())
            .unwrap();

        assert_eq!(fs::read(&paths.local_executable_url).unwrap(), b"old-copy");
        fs::remove_dir_all(&home).ok();
    }
}
