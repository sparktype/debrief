// 호스트별(Claude/Codex/Grok) 훅·MCP·스킬 설치/제거 — 기존 설정은 보존하고 소유분만 교체
use crate::embedded_templates::EmbeddedTemplates;
use crate::hook_event::{HookEventName, HostSource};
use crate::install_manifest::{
    AtomicInstallerFile, InstallManifest, InstallerDigest, OwnedHook, OwnedInstalledFile,
};
use crate::mcp_toml_config::McpTomlConfig;
use crate::paths::VoxPaths;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum HostInstallerError {
    SettingsRootMustBeObject,
    HooksMustBeObject,
    EventHooksMustBeArray(String),
    McpServersMustBeObject,
    Io,
}

impl From<std::io::Error> for HostInstallerError {
    fn from(_: std::io::Error) -> Self {
        HostInstallerError::Io
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInstallResult {
    pub codex_review_required: bool,
    pub preserved_modified_files: Vec<String>,
}

pub struct HostInstaller {
    home: PathBuf,
    codex_paths: crate::CodexPaths,
    executable: PathBuf,
    manifest_url: PathBuf,
}

impl HostInstaller {
    pub fn new(home: PathBuf, executable: PathBuf, manifest_url: Option<PathBuf>) -> Self {
        let manifest_url =
            manifest_url.unwrap_or_else(|| VoxPaths::for_home(&home).install_manifest_url);
        let codex_paths = crate::CodexPaths::for_home(&home);
        HostInstaller {
            home,
            codex_paths,
            executable,
            manifest_url,
        }
    }

    pub fn with_codex_paths(mut self, paths: crate::CodexPaths) -> Self {
        self.codex_paths = paths;
        self
    }

    /// JSON/TOML MCP 등록 다이제스트를 위한 합성 소유권 경로
    pub fn mcp_ownership_path(host: HostSource) -> String {
        format!("mcp:{}:vox", host.as_str())
    }

    pub fn install(
        &self,
        hosts: &HashSet<HostSource>,
    ) -> Result<HostInstallResult, HostInstallerError> {
        let mut manifest =
            InstallManifest::load(&self.manifest_url).map_err(|_| HostInstallerError::Io)?;
        let mut preserved: Vec<String> = Vec::new();

        let mut sorted_hosts: Vec<_> = hosts.iter().copied().collect();
        sorted_hosts.sort_by_key(|h| h.as_str());

        for host in sorted_hosts {
            let previous_files: Vec<_> = manifest
                .files
                .iter()
                .filter(|f| f.host == host)
                .cloned()
                .collect();
            let previous_hooks: Vec<_> = manifest
                .hooks
                .iter()
                .filter(|h| h.host == host)
                .cloned()
                .collect();
            let mut owned_hooks: Vec<OwnedHook> = Vec::new();
            let mut owned_files: Vec<OwnedInstalledFile> = Vec::new();

            match host {
                HostSource::Codex => {
                    self.install_json_host(
                        host,
                        &previous_files,
                        &previous_hooks,
                        &mut owned_hooks,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                    self.install_toml_mcp(
                        HostSource::Codex,
                        &previous_files,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                }
                HostSource::Claude => {
                    self.install_json_host(
                        host,
                        &previous_files,
                        &previous_hooks,
                        &mut owned_hooks,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                    self.install_json_mcp(
                        host,
                        &self.claude_user_config_url(),
                        &previous_files,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                }
                HostSource::Grok => {
                    self.install_grok_host(
                        &previous_files,
                        &previous_hooks,
                        &mut owned_hooks,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                }
                HostSource::Gemini => {
                    self.install_json_host(
                        host,
                        &previous_files,
                        &previous_hooks,
                        &mut owned_hooks,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                    self.install_json_mcp(
                        host,
                        &self.settings_url(host),
                        &previous_files,
                        &mut owned_files,
                        &mut preserved,
                    )?;
                }
            }

            manifest.hooks.retain(|h| h.host != host);
            manifest.hooks.extend(owned_hooks);
            manifest.files.retain(|f| f.host != host);
            manifest.files.extend(owned_files);
        }
        manifest
            .save(&self.manifest_url)
            .map_err(|_| HostInstallerError::Io)?;
        preserved.sort();
        // 해시가 이미 맞으면 Codex /hooks 검토 문장을 다시 내지 않는다. 파일이 없으면 검토가 필요하다.
        let codex_review_required = hosts.contains(&HostSource::Codex)
            && crate::codex_trust::CodexTrust::review_required_at(&self.codex_paths);
        Ok(HostInstallResult {
            codex_review_required,
            preserved_modified_files: preserved,
        })
    }

    pub fn uninstall(
        &self,
        hosts: &HashSet<HostSource>,
    ) -> Result<HostInstallResult, HostInstallerError> {
        let mut manifest =
            InstallManifest::load(&self.manifest_url).map_err(|_| HostInstallerError::Io)?;
        let mut preserved: Vec<String> = Vec::new();

        let mut sorted_hosts: Vec<_> = hosts.iter().copied().collect();
        sorted_hosts.sort_by_key(|h| h.as_str());

        for host in sorted_hosts {
            match host {
                HostSource::Codex => {
                    self.uninstall_json_host(host, &manifest, &mut preserved)?;
                    self.uninstall_toml_mcp(HostSource::Codex, &manifest, &mut preserved)?;
                }
                HostSource::Claude => {
                    self.uninstall_json_host(host, &manifest, &mut preserved)?;
                    self.uninstall_json_mcp(
                        host,
                        &self.claude_user_config_url(),
                        &manifest,
                        &mut preserved,
                    )?;
                }
                HostSource::Grok => {
                    self.uninstall_grok_host(&manifest, &mut preserved)?;
                }
                HostSource::Gemini => {
                    self.uninstall_json_host(host, &manifest, &mut preserved)?;
                    self.uninstall_json_mcp(
                        host,
                        &self.settings_url(host),
                        &manifest,
                        &mut preserved,
                    )?;
                }
            }
            manifest.hooks.retain(|h| h.host != host);
            manifest.files.retain(|f| f.host != host);
        }
        manifest
            .save(&self.manifest_url)
            .map_err(|_| HostInstallerError::Io)?;
        preserved.sort();
        Ok(HostInstallResult {
            codex_review_required: false,
            preserved_modified_files: preserved,
        })
    }

    // MARK: - JSON hosts (Codex hooks / Claude settings + ~/.claude.json MCP)

    fn install_json_host(
        &self,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        previous_hooks: &[OwnedHook],
        owned_hooks: &mut Vec<OwnedHook>,
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let settings_url = self.settings_url(host);
        let mut root = Self::read_settings(&settings_url)?;
        let mut hooks = Self::hooks_object(&root)?;

        // repair 시 이전에 소유했던 Stop/SubagentStop(및 폐지된 이벤트)과, 실행 파일 경로가 바뀌어
        // 지금 항목과 달라진 이전 항목을 제거한다(남기면 옛 경로 훅이 함께 돈다).
        let host_events = EmbeddedTemplates::hook_events(host);
        let active_events: HashSet<HookEventName> = host_events.iter().copied().collect();
        let current_hook = self.hook_digest(host)?;
        for owned in previous_hooks
            .iter()
            .filter(|owned| !active_events.contains(&owned.event) || owned.sha256 != current_hook)
        {
            let mut entries = Self::event_entries(host, owned.event, &hooks)?;
            entries.retain(|entry| {
                InstallerDigest::json(entry).ok().as_deref() != Some(owned.sha256.as_str())
            });
            if entries.is_empty() {
                hooks.remove(Self::event_key(host, owned.event));
            } else {
                hooks.insert(
                    Self::event_key(host, owned.event).to_string(),
                    Value::Array(entries),
                );
            }
        }

        for event in host_events {
            let entry = EmbeddedTemplates::hook_entry(&self.executable, host);
            let object = Self::hook_entry_json(&entry);
            let digest = InstallerDigest::json(&object).map_err(|_| HostInstallerError::Io)?;
            let mut entries = Self::event_entries(host, event, &hooks)?;
            let already_present = entries.iter().any(|existing| {
                InstallerDigest::json(existing).ok().as_deref() == Some(digest.as_str())
            });
            if !already_present {
                entries.push(object);
            }
            hooks.insert(
                Self::event_key(host, event).to_string(),
                Value::Array(entries),
            );
            owned_hooks.push(OwnedHook {
                host,
                event,
                sha256: digest,
            });
        }
        root.insert("hooks".to_string(), Value::Object(hooks));

        // Claude Code는 settings.json의 mcpServers를 무시한다(사용자 MCP는 ~/.claude.json에
        // 산다) — 과거 설치가 여기 남겼을 vox 항목은 낡은 것이므로 제거한다.
        // Gemini는 같은 settings.json의 mcpServers가 정식 위치다(install_json_mcp가 맡는다).
        if host != HostSource::Gemini {
            self.strip_legacy_json_mcp_if_owned(&mut root, host, previous_files)?;
        }

        Self::backup_if_needed(&settings_url)?;
        Self::write_settings(&root, &settings_url)?;

        // Gemini는 `~/.agents/skills`(Codex 스킬 위치)를 별칭으로 읽으므로 같은 이름 스킬을 또 두지 않는다.
        if host != HostSource::Gemini {
            self.install_skills(host, previous_files, owned_files, preserved)?;
        }
        Ok(())
    }

    /// JSON `mcpServers.vox` — Claude는 `~/.claude.json`, Gemini는 `~/.gemini/settings.json`.
    fn install_json_mcp(
        &self,
        host: HostSource,
        url: &Path,
        previous_files: &[OwnedInstalledFile],
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let mut root = Self::read_settings(url)?;
        self.merge_json_mcp(&mut root, host, previous_files, owned_files, preserved)?;
        Self::backup_if_needed(url)?;
        Self::write_settings(&root, url)?;
        Ok(())
    }

    fn merge_json_mcp(
        &self,
        root: &mut Map<String, Value>,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let mcp_path = Self::mcp_ownership_path(host);
        let registration = Self::mcp_registration_json(&self.executable);
        let digest = InstallerDigest::json(&registration).map_err(|_| HostInstallerError::Io)?;
        let mut mcp_servers = match root.get("mcpServers") {
            None => Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => return Err(HostInstallerError::McpServersMustBeObject),
        };

        if let Some(existing) = mcp_servers.get("vox").cloned() {
            let current = InstallerDigest::json(&existing).map_err(|_| HostInstallerError::Io)?;
            // 호스트가 덧붙인 필드(Claude의 type·env)를 빼고 보면 이전에 쓴 등록 그대로인가.
            let written = Self::json_mcp_written_digest(&existing)?;
            let previously_owned = previous_files
                .iter()
                .any(|f| f.path == mcp_path && (f.sha256 == current || f.sha256 == written));
            if current != digest && !previously_owned {
                preserved.push(mcp_path.clone());
                if let Some(previous) = previous_files.iter().find(|f| f.path == mcp_path) {
                    owned_files.push(previous.clone());
                }
            } else {
                let mut merged = existing.as_object().cloned().unwrap_or_default();
                merged.insert("command".to_string(), registration["command"].clone());
                merged.insert("args".to_string(), registration["args"].clone());
                let merged = Value::Object(merged);
                mcp_servers.insert("vox".to_string(), merged);
                // 호스트가 나중에 type·env를 다시 고쳐도 소유권이 깨지지 않게 command+args 다이제스트를 기록한다.
                owned_files.push(OwnedInstalledFile {
                    host,
                    path: mcp_path,
                    sha256: digest,
                });
            }
        } else {
            mcp_servers.insert("vox".to_string(), registration);
            owned_files.push(OwnedInstalledFile {
                host,
                path: mcp_path,
                sha256: digest,
            });
        }
        root.insert("mcpServers".to_string(), Value::Object(mcp_servers));
        Ok(())
    }

    fn json_mcp_written_digest(existing: &Value) -> Result<String, HostInstallerError> {
        let written =
            serde_json::json!({"command": existing.get("command"), "args": existing.get("args")});
        InstallerDigest::json(&written).map_err(|_| HostInstallerError::Io)
    }

    /// Codex hooks.json / Claude settings.json에 남은 JSON `mcpServers.vox` 항목을 제거한다 —
    /// Codex MCP는 `config.toml`에, Claude MCP는 `~/.claude.json`에 살므로 그런 항목은 낡은 것이다.
    fn strip_legacy_json_mcp_if_owned(
        &self,
        root: &mut Map<String, Value>,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
    ) -> Result<(), HostInstallerError> {
        let Some(Value::Object(mcp_servers)) = root.get("mcpServers").cloned() else {
            return Ok(());
        };
        let mut mcp_servers = mcp_servers;
        let mut changed = false;
        if let Some(existing) = mcp_servers.get("vox").cloned() {
            let mcp_path = Self::mcp_ownership_path(host);
            let current = InstallerDigest::json(&existing).map_err(|_| HostInstallerError::Io)?;
            let registration_digest =
                InstallerDigest::json(&Self::mcp_registration_json(&self.executable))
                    .map_err(|_| HostInstallerError::Io)?;
            let was_owned = previous_files
                .iter()
                .any(|f| f.path == mcp_path && f.sha256 == current);
            if current == registration_digest || was_owned {
                mcp_servers.remove("vox");
                changed = true;
            }
        }
        if changed {
            root.insert("mcpServers".to_string(), Value::Object(mcp_servers));
        }
        Ok(())
    }

    fn uninstall_json_host(
        &self,
        host: HostSource,
        manifest: &InstallManifest,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let settings_url = self.settings_url(host);
        if settings_url.exists() {
            let mut root = Self::read_settings(&settings_url)?;
            let mut hooks = Self::hooks_object(&root)?;
            for owned in manifest.hooks.iter().filter(|owned| owned.host == host) {
                let mut entries = Self::event_entries(host, owned.event, &hooks)?;
                entries.retain(|entry| {
                    InstallerDigest::json(entry).ok().as_deref() != Some(owned.sha256.as_str())
                });
                if entries.is_empty() {
                    hooks.remove(Self::event_key(host, owned.event));
                } else {
                    hooks.insert(
                        Self::event_key(host, owned.event).to_string(),
                        Value::Array(entries),
                    );
                }
            }
            root.insert("hooks".to_string(), Value::Object(hooks));

            if host != HostSource::Gemini {
                let previous: Vec<_> = manifest
                    .files
                    .iter()
                    .filter(|f| f.host == host)
                    .cloned()
                    .collect();
                self.strip_legacy_json_mcp_if_owned(&mut root, host, &previous)?;
            }

            Self::write_settings(&root, &settings_url)?;
        }

        for owned in manifest.files.iter().filter(|f| f.host == host) {
            if owned.path.starts_with("mcp:") {
                continue;
            }
            Self::remove_owned_file(owned, preserved)?;
        }
        Ok(())
    }

    fn uninstall_json_mcp(
        &self,
        host: HostSource,
        url: &Path,
        manifest: &InstallManifest,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let mcp_path = Self::mcp_ownership_path(host);
        if !url.exists() {
            return Ok(());
        }
        let Some(owned) = manifest
            .files
            .iter()
            .find(|f| f.host == host && f.path == mcp_path)
        else {
            return Ok(());
        };
        let mut root = Self::read_settings(url)?;
        let Some(Value::Object(mcp_servers)) = root.get("mcpServers").cloned() else {
            return Ok(());
        };
        let mut mcp_servers = mcp_servers;
        let Some(existing) = mcp_servers.get("vox").cloned() else {
            return Ok(());
        };
        let current = InstallerDigest::json(&existing).map_err(|_| HostInstallerError::Io)?;
        let written = Self::json_mcp_written_digest(&existing)?;
        if current == owned.sha256 || written == owned.sha256 {
            mcp_servers.remove("vox");
            root.insert("mcpServers".to_string(), Value::Object(mcp_servers));
            Self::write_settings(&root, url)?;
        } else {
            preserved.push(mcp_path);
        }
        Ok(())
    }

    // MARK: - TOML MCP (Codex config.toml / Grok config.toml)

    fn install_toml_mcp(
        &self,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let config_url = self.mcp_toml_config_url(host);
        let mcp_path = Self::mcp_ownership_path(host);
        let fragment = EmbeddedTemplates::mcp_toml_fragment(&self.executable)
            .trim_matches('\n')
            .to_string();
        let digest = InstallerDigest::data(fragment.as_bytes());
        let mut existing = if config_url.exists() {
            fs::read_to_string(&config_url)?
        } else {
            String::new()
        };
        let has_install_record = previous_files.iter().any(|f| f.path == mcp_path);

        let mut should_write_config = true;
        let mut loose_table_healed = false;
        if let Some(current_fragment) = McpTomlConfig::owned_fragment(&existing) {
            let current = InstallerDigest::data(current_fragment.as_bytes());
            let previously_owned = previous_files
                .iter()
                .any(|f| f.path == mcp_path && f.sha256 == current);
            // 이전에 설치한 블록에서 경로(command)만 달라졌다면 사용자 수정이 아니라 낡은 경로이므로 고친다.
            let path_drift_only = has_install_record
                && McpTomlConfig::same_except_command(&current_fragment, &fragment);
            if current != digest && !previously_owned && !path_drift_only {
                preserved.push(config_url.to_string_lossy().to_string());
                if let Some(previous) = previous_files.iter().find(|f| f.path == mcp_path) {
                    owned_files.push(previous.clone());
                }
                should_write_config = false;
            }
        } else if McpTomlConfig::has_vox_table(&existing) && !McpTomlConfig::has_markers(&existing)
        {
            // 마커가 깨졌어도 이전에 설치한 기록이 있고 경로만 다른 테이블이면 그 자리에서 복구한다.
            // 그 밖의 테이블은 소유하지 않는 외부 테이블이므로 덮어쓰지 않는다.
            let healed = has_install_record
                .then(|| McpTomlConfig::replace_loose_table(&existing, &fragment))
                .flatten()
                .filter(|(body, _)| McpTomlConfig::same_except_command(body, &fragment));
            if let Some((_, merged)) = healed {
                existing = merged;
                loose_table_healed = true;
            } else {
                preserved.push(config_url.to_string_lossy().to_string());
                if let Some(previous) = previous_files.iter().find(|f| f.path == mcp_path) {
                    owned_files.push(previous.clone());
                }
                should_write_config = false;
            }
        }

        if should_write_config {
            Self::backup_if_needed(&config_url)?;
            let merged = if loose_table_healed {
                existing.clone()
            } else {
                McpTomlConfig::upsert(&existing, &fragment)
            };
            AtomicInstallerFile::write(merged.as_bytes(), &config_url, 0o600)?;
            owned_files.push(OwnedInstalledFile {
                host,
                path: mcp_path,
                sha256: digest,
            });
        }
        Ok(())
    }

    fn uninstall_toml_mcp(
        &self,
        host: HostSource,
        manifest: &InstallManifest,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let config_url = self.mcp_toml_config_url(host);
        let mcp_path = Self::mcp_ownership_path(host);
        if config_url.exists() {
            if let Some(owned) = manifest
                .files
                .iter()
                .find(|f| f.host == host && f.path == mcp_path)
            {
                let existing = fs::read_to_string(&config_url)?;
                let expected_fragment = EmbeddedTemplates::mcp_toml_fragment(&self.executable)
                    .trim_matches('\n')
                    .to_string();
                if let Some(current_fragment) = McpTomlConfig::owned_fragment(&existing) {
                    let current = InstallerDigest::data(current_fragment.as_bytes());
                    if current == owned.sha256
                        || McpTomlConfig::same_except_command(&current_fragment, &expected_fragment)
                    {
                        let cleaned = McpTomlConfig::remove_owned(&existing);
                        AtomicInstallerFile::write(cleaned.as_bytes(), &config_url, 0o600)?;
                    } else {
                        preserved.push(config_url.to_string_lossy().to_string());
                    }
                } else if McpTomlConfig::has_vox_table(&existing)
                    && !McpTomlConfig::has_markers(&existing)
                {
                    // Codex가 마커를 벗겨냈더라도 소유 기록이 있고 경로 외 내용이 같으면 테이블을 지운다.
                    match McpTomlConfig::remove_loose_table(&existing) {
                        Some((body, cleaned))
                            if McpTomlConfig::same_except_command(&body, &expected_fragment) =>
                        {
                            AtomicInstallerFile::write(cleaned.as_bytes(), &config_url, 0o600)?;
                        }
                        _ => {
                            preserved.push(config_url.to_string_lossy().to_string());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    // MARK: - Grok (TOML MCP + full skill set; no hooks)

    fn install_grok_host(
        &self,
        previous_files: &[OwnedInstalledFile],
        previous_hooks: &[OwnedHook],
        owned_hooks: &mut Vec<OwnedHook>,
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        self.install_toml_mcp(HostSource::Grok, previous_files, owned_files, preserved)?;
        // Claude settings와 분리된 파일이다. Grok이 Claude 훅도 실행하므로 여기 복사본을 두면 알림이 두 번 나간다.
        self.install_owned_hooks(
            HostSource::Grok,
            &self.grok_hooks_url(),
            previous_hooks,
            owned_hooks,
        )?;

        // 턴 브리핑 문단은 훅이 아니라 스킬이 담당한다. UserPromptSubmit stdout은 Grok이 버린다.
        let templates: std::collections::HashMap<_, _> =
            EmbeddedTemplates::grok_skills(&self.executable)
                .into_iter()
                .collect();
        for name in EmbeddedTemplates::SKILL_NAMES {
            let Some(text) = templates.get(name) else {
                continue;
            };
            let destination = self
                .skills_directory(HostSource::Grok)
                .join(format!("vox-{name}/SKILL.md"));
            self.install_skill_file(
                text,
                &destination,
                HostSource::Grok,
                previous_files,
                owned_files,
                preserved,
            )?;
        }
        self.retire_skills(HostSource::Grok, previous_files, preserved)
    }

    fn uninstall_grok_host(
        &self,
        manifest: &InstallManifest,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        self.uninstall_toml_mcp(HostSource::Grok, manifest, preserved)?;
        self.uninstall_owned_hooks(HostSource::Grok, &self.grok_hooks_url(), manifest, true)?;

        for owned in manifest.files.iter().filter(|f| f.host == HostSource::Grok) {
            if owned.path.starts_with("mcp:") {
                continue;
            }
            Self::remove_owned_file(owned, preserved)?;
        }
        Ok(())
    }

    /// 한 호스트의 훅 JSON을 병합한다. Grok은 `~/.grok/hooks/vox.json` 한 파일이다.
    fn install_owned_hooks(
        &self,
        host: HostSource,
        settings_url: &Path,
        previous_hooks: &[OwnedHook],
        owned_hooks: &mut Vec<OwnedHook>,
    ) -> Result<(), HostInstallerError> {
        let mut root = Self::read_settings(settings_url)?;
        let mut hooks = Self::hooks_object(&root)?;
        let host_events = EmbeddedTemplates::hook_events(host);
        let active_events: HashSet<HookEventName> = host_events.iter().copied().collect();
        let current_hook = self.hook_digest(host)?;
        for owned in previous_hooks
            .iter()
            .filter(|owned| !active_events.contains(&owned.event) || owned.sha256 != current_hook)
        {
            let mut entries = Self::event_entries(host, owned.event, &hooks)?;
            entries.retain(|entry| {
                InstallerDigest::json(entry).ok().as_deref() != Some(owned.sha256.as_str())
            });
            if entries.is_empty() {
                hooks.remove(Self::event_key(host, owned.event));
            } else {
                hooks.insert(
                    Self::event_key(host, owned.event).to_string(),
                    Value::Array(entries),
                );
            }
        }
        for event in host_events {
            let entry = EmbeddedTemplates::hook_entry(&self.executable, host);
            let object = Self::hook_entry_json(&entry);
            let digest = InstallerDigest::json(&object).map_err(|_| HostInstallerError::Io)?;
            let mut entries = Self::event_entries(host, event, &hooks)?;
            let already_present = entries.iter().any(|existing| {
                InstallerDigest::json(existing).ok().as_deref() == Some(digest.as_str())
            });
            if !already_present {
                entries.push(object);
            }
            hooks.insert(
                Self::event_key(host, event).to_string(),
                Value::Array(entries),
            );
            owned_hooks.push(OwnedHook {
                host,
                event,
                sha256: digest,
            });
        }
        root.insert("hooks".to_string(), Value::Object(hooks));
        Self::backup_if_needed(settings_url)?;
        Self::write_settings(&root, settings_url)
    }

    fn uninstall_owned_hooks(
        &self,
        host: HostSource,
        settings_url: &Path,
        manifest: &InstallManifest,
        delete_when_empty: bool,
    ) -> Result<(), HostInstallerError> {
        if !settings_url.exists() {
            return Ok(());
        }
        let mut root = Self::read_settings(settings_url)?;
        let mut hooks = Self::hooks_object(&root)?;
        for owned in manifest.hooks.iter().filter(|owned| owned.host == host) {
            let mut entries = Self::event_entries(host, owned.event, &hooks)?;
            entries.retain(|entry| {
                InstallerDigest::json(entry).ok().as_deref() != Some(owned.sha256.as_str())
            });
            if entries.is_empty() {
                hooks.remove(Self::event_key(host, owned.event));
            } else {
                hooks.insert(
                    Self::event_key(host, owned.event).to_string(),
                    Value::Array(entries),
                );
            }
        }
        if delete_when_empty && hooks.is_empty() {
            fs::remove_file(settings_url)?;
            return Ok(());
        }
        root.insert("hooks".to_string(), Value::Object(hooks));
        Self::write_settings(&root, settings_url)
    }

    fn grok_hooks_url(&self) -> PathBuf {
        self.home.join(".grok/hooks/vox.json")
    }

    // MARK: - Shared helpers

    fn install_skills(
        &self,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let templates: std::collections::HashMap<_, _> =
            EmbeddedTemplates::skills(&self.executable)
                .into_iter()
                .collect();
        for name in EmbeddedTemplates::SKILL_NAMES {
            let Some(text) = templates.get(name) else {
                continue;
            };
            let destination = self
                .skills_directory(host)
                .join(format!("vox-{name}/SKILL.md"));
            self.install_skill_file(
                text,
                &destination,
                host,
                previous_files,
                owned_files,
                preserved,
            )?;
        }
        self.retire_skills(host, previous_files, preserved)
    }

    /// 물러난 스킬은 설치 기록에 있을 때만 다룬다. 우리가 쓴 그대로면 폴더째 지우고, 고친 파일은 남긴다.
    fn retire_skills(
        &self,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        for name in EmbeddedTemplates::RETIRED_SKILL_NAMES {
            let destination = self
                .skills_directory(host)
                .join(format!("vox-{name}/SKILL.md"));
            let destination_str = destination.to_string_lossy();
            let Some(owned) = previous_files.iter().find(|f| f.path == destination_str) else {
                continue;
            };
            Self::remove_owned_file(owned, preserved)?;
            if !destination.exists() {
                let _ = fs::remove_dir(destination.parent().unwrap_or(&destination));
            }
        }
        Ok(())
    }

    fn install_skill_file(
        &self,
        text: &str,
        destination: &Path,
        host: HostSource,
        previous_files: &[OwnedInstalledFile],
        owned_files: &mut Vec<OwnedInstalledFile>,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let data = text.as_bytes();
        let digest = InstallerDigest::data(data);
        let destination_str = destination.to_string_lossy().to_string();
        if destination.exists() {
            let current = InstallerDigest::data(&fs::read(destination)?);
            let previously_owned = previous_files
                .iter()
                .any(|f| f.path == destination_str && f.sha256 == current);
            if current != digest && !previously_owned {
                preserved.push(destination_str.clone());
                if let Some(previous) = previous_files.iter().find(|f| f.path == destination_str) {
                    owned_files.push(previous.clone());
                }
                return Ok(());
            }
        }
        AtomicInstallerFile::write(data, destination, 0o600)?;
        owned_files.push(OwnedInstalledFile {
            host,
            path: destination_str,
            sha256: digest,
        });
        Ok(())
    }

    fn remove_owned_file(
        owned: &OwnedInstalledFile,
        preserved: &mut Vec<String>,
    ) -> Result<(), HostInstallerError> {
        let path = Path::new(&owned.path);
        if !path.exists() {
            return Ok(());
        }
        let current = InstallerDigest::data(&fs::read(path)?);
        if current == owned.sha256 {
            fs::remove_file(path)?;
            if path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md") {
                if let Some(parent) = path.parent() {
                    let _ = fs::remove_dir(parent);
                }
            }
        } else {
            preserved.push(owned.path.clone());
        }
        Ok(())
    }

    /// 훅/설정 JSON 경로 (Codex hooks, Claude settings). Grok은 TOML만 쓴다.
    fn settings_url(&self, host: HostSource) -> PathBuf {
        match host {
            HostSource::Codex => self.codex_paths.hooks_url.clone(),
            HostSource::Claude => self.home.join(".claude/settings.json"),
            HostSource::Grok => self.home.join(".grok/config.toml"),
            HostSource::Gemini => self.home.join(".gemini/settings.json"),
        }
    }

    /// Codex / Grok 네이티브 MCP 설정 경로 (TOML).
    fn mcp_toml_config_url(&self, host: HostSource) -> PathBuf {
        match host {
            HostSource::Codex => self.codex_paths.config_url.clone(),
            HostSource::Grok => self.home.join(".grok/config.toml"),
            HostSource::Claude => unreachable!("Claude MCP is JSON in ~/.claude.json"),
            HostSource::Gemini => unreachable!("Gemini MCP is JSON in ~/.gemini/settings.json"),
        }
    }

    /// Claude Code 사용자 범위 설정 — 사용자 MCP 서버를 읽는 유일한 곳.
    fn claude_user_config_url(&self) -> PathBuf {
        self.home.join(".claude.json")
    }

    fn skills_directory(&self, host: HostSource) -> PathBuf {
        match host {
            HostSource::Codex => self.home.join(".agents/skills"),
            HostSource::Claude => self.home.join(".claude/skills"),
            HostSource::Grok => self.home.join(".grok/skills"),
            HostSource::Gemini => {
                unreachable!("Gemini reads ~/.agents/skills; vox installs no Gemini skills")
            }
        }
    }

    fn read_settings(url: &Path) -> Result<Map<String, Value>, HostInstallerError> {
        if !url.exists() {
            return Ok(Map::new());
        }
        let data = fs::read(url)?;
        match serde_json::from_slice::<Value>(&data) {
            Ok(Value::Object(root)) => Ok(root),
            _ => Err(HostInstallerError::SettingsRootMustBeObject),
        }
    }

    fn hooks_object(root: &Map<String, Value>) -> Result<Map<String, Value>, HostInstallerError> {
        match root.get("hooks") {
            None => Ok(Map::new()),
            Some(Value::Object(hooks)) => Ok(hooks.clone()),
            Some(_) => Err(HostInstallerError::HooksMustBeObject),
        }
    }

    fn event_key(host: HostSource, event: HookEventName) -> &'static str {
        event.native_name(host)
    }

    fn event_entries(
        host: HostSource,
        event: HookEventName,
        hooks: &Map<String, Value>,
    ) -> Result<Vec<Value>, HostInstallerError> {
        match hooks.get(Self::event_key(host, event)) {
            None => Ok(Vec::new()),
            Some(Value::Array(entries)) => Ok(entries.clone()),
            Some(_) => Err(HostInstallerError::EventHooksMustBeArray(
                Self::event_key(host, event).to_string(),
            )),
        }
    }

    fn hook_entry_json(entry: &crate::embedded_templates::EmbeddedHookEntry) -> Value {
        serde_json::json!({
            "hooks": entry
                .hooks
                .iter()
                .map(|h| serde_json::json!({"type": h.r#type, "command": h.command, "timeout": h.timeout}))
                .collect::<Vec<_>>(),
        })
    }

    fn hook_digest(&self, host: HostSource) -> Result<String, HostInstallerError> {
        InstallerDigest::json(&Self::hook_entry_json(&EmbeddedTemplates::hook_entry(
            &self.executable,
            host,
        )))
        .map_err(|_| HostInstallerError::Io)
    }

    fn mcp_registration_json(executable: &Path) -> Value {
        let (command, args) = EmbeddedTemplates::mcp_registration(executable);
        serde_json::json!({"command": command, "args": args})
    }

    fn backup_if_needed(url: &Path) -> Result<(), HostInstallerError> {
        let mut backup_name = url.file_name().unwrap().to_os_string();
        backup_name.push(".vox-backup");
        let backup = url.with_file_name(backup_name);
        if url.exists() && !backup.exists() {
            AtomicInstallerFile::write(&fs::read(url)?, &backup, 0o600)?;
        }
        Ok(())
    }

    fn write_settings(root: &Map<String, Value>, url: &Path) -> Result<(), HostInstallerError> {
        let data = serde_json::to_vec_pretty(root).map_err(|_| HostInstallerError::Io)?;
        AtomicInstallerFile::write(&data, url, 0o600)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install_manifest::OwnedRuntimeFile;

    fn temporary_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = std::env::temp_dir().join(format!("vox-host-tests-{nanos}-{counter}"));
        fs::create_dir_all(&url).unwrap();
        url
    }

    fn write_json(value: &Value, url: &Path) {
        fs::create_dir_all(url.parent().unwrap()).unwrap();
        fs::write(url, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }

    fn json_at(url: &Path) -> Value {
        serde_json::from_slice(&fs::read(url).unwrap()).unwrap()
    }

    fn all_hosts() -> HashSet<HostSource> {
        [HostSource::Codex, HostSource::Claude, HostSource::Grok]
            .into_iter()
            .collect()
    }

    #[test]
    fn install_preserves_settings_backs_up_and_does_not_duplicate() {
        let home = temporary_home();
        let codex = home.join(".codex/hooks.json");
        let codex_config = home.join(".codex/config.toml");
        let claude = home.join(".claude/settings.json");
        write_json(
            &serde_json::json!({
                "mcpServers": {"keep": {"command": "unrelated"}},
                "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "keep"}]}]},
            }),
            &codex,
        );
        write_json(
            &serde_json::json!({
                "theme": "dark",
                "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "keep"}]}]},
            }),
            &claude,
        );
        let installer =
            HostInstaller::new(home.clone(), VoxPaths::for_home(&home).executable_url, None);

        let first = installer.install(&all_hosts()).unwrap();
        let second = installer.install(&all_hosts()).unwrap();

        assert!(first.codex_review_required);
        assert!(second.codex_review_required);
        assert!(Path::new(&format!("{}.vox-backup", codex.display())).exists());
        assert!(Path::new(&format!("{}.vox-backup", claude.display())).exists());

        let codex_json = json_at(&codex);
        let claude_json = json_at(&claude);
        assert!(codex_json["mcpServers"]["keep"].is_object());
        assert!(codex_json["mcpServers"].get("vox").is_none());
        let codex_toml = fs::read_to_string(&codex_config).unwrap();
        assert!(codex_toml.contains("[mcp_servers.vox]"));
        assert!(codex_toml.contains("# BEGIN vox-mcp"));
        // Claude Code는 ~/.claude.json에서 사용자 MCP를 읽는다 — settings.json엔 들어가지 않는다.
        assert!(claude_json["mcpServers"].get("vox").is_none());
        let claude_mcp = json_at(&home.join(".claude.json"));
        assert!(claude_mcp["mcpServers"]["vox"].is_object());
        assert_eq!(claude_json["theme"], "dark");

        for (root, host) in [
            (&codex_json, HostSource::Codex),
            (&claude_json, HostSource::Claude),
        ] {
            let hooks = &root["hooks"];
            assert!(hooks["PreToolUse"].is_array());
            for event in EmbeddedTemplates::hook_events(host) {
                assert_eq!(hooks[event.as_str()].as_array().unwrap().len(), 1);
            }
            assert!(hooks["Stop"].is_array());
            assert!(hooks["PermissionRequest"].is_array());
            assert!(hooks["SessionEnd"].is_array());
            assert!(hooks.get("SubagentStop").is_none());
        }
        // Claude 전용 이벤트는 Codex 설정에 들어가지 않는다.
        assert!(codex_json["hooks"].get("StopFailure").is_none());
        assert!(claude_json["hooks"]["StopFailure"].is_array());

        for source in [HostSource::Codex, HostSource::Claude] {
            let base = if source == HostSource::Codex {
                home.join(".agents/skills")
            } else {
                home.join(".claude/skills")
            };
            for name in EmbeddedTemplates::SKILL_NAMES {
                assert!(base.join(format!("vox-{name}/SKILL.md")).exists());
            }
            let speak = fs::read_to_string(base.join("vox-speak/SKILL.md")).unwrap();
            assert!(speak.contains("speak"));
            assert!(speak.contains("mcp__vox__speak") || speak.contains("vox__speak"));
        }
        let grok_skills_root = home.join(".grok/skills");
        for name in EmbeddedTemplates::SKILL_NAMES {
            assert!(grok_skills_root
                .join(format!("vox-{name}/SKILL.md"))
                .exists());
        }
        let grok_speak = fs::read_to_string(grok_skills_root.join("vox-speak/SKILL.md")).unwrap();
        assert!(grok_speak.contains("vox__speak"));
        assert!(grok_speak.contains("use_tool") || grok_speak.contains("search_tool"));
        let grok_install =
            fs::read_to_string(grok_skills_root.join("vox-install/SKILL.md")).unwrap();
        assert!(grok_install.contains("vox__install"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_merges_mcp_and_start_hooks_only() {
        let home = temporary_home();
        let codex = home.join(".codex/hooks.json");
        let codex_config = home.join(".codex/config.toml");
        write_json(
            &serde_json::json!({
                "mcpServers": {"keep": {"command": "unrelated"}},
                "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "keep"}]}]},
            }),
            &codex,
        );
        fs::create_dir_all(codex_config.parent().unwrap()).unwrap();
        fs::write(
            &codex_config,
            "[mcp_servers.other]\ncommand = \"/bin/echo\"\nenabled = true",
        )
        .unwrap();
        let grok_config = home.join(".grok/config.toml");
        fs::create_dir_all(grok_config.parent().unwrap()).unwrap();
        fs::write(
            &grok_config,
            "[mcp_servers.other]\ncommand = \"/bin/echo\"\nenabled = true",
        )
        .unwrap();

        let installer = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None);
        installer.install(&all_hosts()).unwrap();

        let codex_json = json_at(&codex);
        let mcp_servers = &codex_json["mcpServers"];
        assert!(mcp_servers["keep"].is_object());
        assert!(mcp_servers.get("vox").is_none());
        let hooks = &codex_json["hooks"];
        assert!(hooks["SessionStart"].is_array());
        assert!(hooks["UserPromptSubmit"].is_array());
        assert!(hooks["SubagentStart"].is_array());
        assert!(hooks["Stop"].is_array());
        assert!(hooks["PermissionRequest"].is_array());
        assert!(hooks.get("SubagentStop").is_none());
        assert!(hooks["PreToolUse"].is_array());

        let codex_toml = fs::read_to_string(&codex_config).unwrap();
        assert!(codex_toml.contains("[mcp_servers.other]"));
        assert!(codex_toml.contains("[mcp_servers.vox]"));
        assert!(codex_toml.contains("# BEGIN vox-mcp"));
        assert!(codex_toml.contains("# END vox-mcp"));
        assert!(codex_toml.contains("/tmp/vox-bin"));

        let toml = fs::read_to_string(&grok_config).unwrap();
        assert!(toml.contains("[mcp_servers.other]"));
        assert!(toml.contains("[mcp_servers.vox]"));
        assert!(toml.contains("# BEGIN vox-mcp"));
        assert!(toml.contains("# END vox-mcp"));
        for name in EmbeddedTemplates::SKILL_NAMES {
            assert!(home
                .join(format!(".grok/skills/vox-{name}/SKILL.md"))
                .exists());
        }

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn gemini_installs_native_hooks_and_mcp_into_its_settings_and_uninstalls_them() {
        let home = temporary_home();
        let settings = home.join(".gemini/settings.json");
        write_json(
            &serde_json::json!({
                "theme": "dark",
                "mcpServers": {"keep": {"command": "unrelated"}},
                "hooks": {"BeforeTool": [{"hooks": [{"type": "command", "command": "keep"}]}]},
            }),
            &settings,
        );
        let gemini: HashSet<HostSource> = [HostSource::Gemini].into_iter().collect();
        let installer = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None);
        installer.install(&gemini).unwrap();
        installer.install(&gemini).unwrap();

        let root = json_at(&settings);
        assert_eq!(root["theme"], "dark");
        assert!(root["mcpServers"]["keep"].is_object());
        assert_eq!(root["mcpServers"]["vox"]["command"], "/tmp/vox-bin");
        let hooks = &root["hooks"];
        for key in [
            "SessionStart",
            "BeforeAgent",
            "AfterAgent",
            "Notification",
            "SessionEnd",
            "PreCompress",
        ] {
            assert_eq!(hooks[key].as_array().map(|a| a.len()), Some(1), "{key}");
            assert_eq!(hooks[key][0]["hooks"][0]["timeout"], 5000, "{key}");
        }
        assert!(hooks.get("UserPromptSubmit").is_none());
        assert!(hooks["BeforeTool"].is_array());
        assert!(
            !home.join(".gemini/skills").exists(),
            "Gemini는 ~/.agents/skills 별칭을 읽어 스킬을 따로 두지 않는다"
        );

        installer.uninstall(&gemini).unwrap();
        let root = json_at(&settings);
        assert!(root["mcpServers"].get("vox").is_none());
        assert!(root["mcpServers"]["keep"].is_object());
        assert!(root["hooks"].get("BeforeAgent").is_none());
        assert!(root["hooks"]["BeforeTool"].is_array());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_removes_mcp_preserves_others() {
        let home = temporary_home();
        let codex = home.join(".codex/hooks.json");
        let codex_config = home.join(".codex/config.toml");
        write_json(
            &serde_json::json!({
                "mcpServers": {"keep": {"command": "unrelated"}},
                "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "keep"}]}]},
            }),
            &codex,
        );
        fs::create_dir_all(codex_config.parent().unwrap()).unwrap();
        fs::write(
            &codex_config,
            "[mcp_servers.other]\ncommand = \"/bin/echo\"\nenabled = true",
        )
        .unwrap();
        let grok_config = home.join(".grok/config.toml");
        fs::create_dir_all(grok_config.parent().unwrap()).unwrap();
        fs::write(
            &grok_config,
            "[mcp_servers.other]\ncommand = \"/bin/echo\"\nenabled = true",
        )
        .unwrap();

        let installer = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None);
        installer.install(&all_hosts()).unwrap();
        installer.uninstall(&all_hosts()).unwrap();

        let codex_json = json_at(&codex);
        let mcp_servers = &codex_json["mcpServers"];
        assert!(mcp_servers["keep"].is_object());
        assert!(mcp_servers.get("vox").is_none());
        let hooks = &codex_json["hooks"];
        assert!(hooks["PreToolUse"].is_array());
        for event in EmbeddedTemplates::hook_events(HostSource::Codex) {
            assert!(hooks.get(event.as_str()).is_none());
        }

        let codex_toml = fs::read_to_string(&codex_config).unwrap();
        assert!(codex_toml.contains("[mcp_servers.other]"));
        assert!(!codex_toml.contains("[mcp_servers.vox]"));
        assert!(!codex_toml.contains("# BEGIN vox-mcp"));

        let toml = fs::read_to_string(&grok_config).unwrap();
        assert!(toml.contains("[mcp_servers.other]"));
        assert!(!toml.contains("[mcp_servers.vox]"));
        assert!(!toml.contains("# BEGIN vox-mcp"));
        for name in EmbeddedTemplates::SKILL_NAMES {
            assert!(!home
                .join(format!(".grok/skills/vox-{name}/SKILL.md"))
                .exists());
        }

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn claude_mcp_lives_in_claude_json_and_migrates_legacy_settings_entry() {
        let home = temporary_home();
        let executable = PathBuf::from("/tmp/vox-bin");
        let settings = home.join(".claude/settings.json");
        let claude_json = home.join(".claude.json");
        let installer = HostInstaller::new(home.clone(), executable.clone(), None);

        // 예전 버전이 settings.json에 남긴 등록 (manifest에 소유로 기록됨).
        let (command, args) = EmbeddedTemplates::mcp_registration(&executable);
        let registration = serde_json::json!({"command": command, "args": args});
        write_json(
            &serde_json::json!({"mcpServers": {"vox": registration.clone()}}),
            &settings,
        );
        InstallManifest {
            hooks: Vec::new(),
            files: vec![OwnedInstalledFile {
                host: HostSource::Claude,
                path: HostInstaller::mcp_ownership_path(HostSource::Claude),
                sha256: InstallerDigest::json(&registration).unwrap(),
            }],
            runtime_files: Vec::<OwnedRuntimeFile>::new(),
        }
        .save(&VoxPaths::for_home(&home).install_manifest_url)
        .unwrap();
        write_json(
            &serde_json::json!({"numStartups": 7, "mcpServers": {"keep": {"command": "unrelated"}}}),
            &claude_json,
        );

        installer
            .install(&[HostSource::Claude].into_iter().collect())
            .unwrap();

        let mcp = json_at(&claude_json)["mcpServers"].clone();
        assert!(mcp["keep"].is_object());
        assert!(mcp["vox"].is_object());
        assert_eq!(json_at(&claude_json)["numStartups"], 7);
        assert!(json_at(&settings)["mcpServers"].get("vox").is_none());

        installer
            .uninstall(&[HostSource::Claude].into_iter().collect())
            .unwrap();

        let after = json_at(&claude_json)["mcpServers"].clone();
        assert!(after["keep"].is_object());
        assert!(after.get("vox").is_none());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn moving_the_executable_rewires_hooks_and_mcp_without_leaving_the_old_path() {
        let home = temporary_home();
        let old = PathBuf::from("/Users/example/.local/bin/vox");
        let new = PathBuf::from("/opt/homebrew/bin/vox");
        let hosts: HashSet<HostSource> = [
            HostSource::Codex,
            HostSource::Claude,
            HostSource::Grok,
            HostSource::Gemini,
        ]
        .into_iter()
        .collect();
        HostInstaller::new(home.clone(), old.clone(), None)
            .install(&hosts)
            .unwrap();
        // Claude Code는 등록 항목에 type·env를 덧붙인다. 사용자 수정이 아니다.
        let claude_json = home.join(".claude.json");
        let mut root = json_at(&claude_json);
        root["mcpServers"]["vox"]["type"] = Value::from("stdio");
        root["mcpServers"]["vox"]["env"] = serde_json::json!({});
        write_json(&root, &claude_json);

        let result = HostInstaller::new(home.clone(), new.clone(), None)
            .install(&hosts)
            .unwrap();

        for file in [
            ".claude.json",
            ".claude/settings.json",
            ".codex/hooks.json",
            ".codex/config.toml",
            ".grok/hooks/vox.json",
            ".grok/config.toml",
            ".gemini/settings.json",
        ] {
            let text = fs::read_to_string(home.join(file)).unwrap();
            assert!(!text.contains(old.to_str().unwrap()), "{file}: {text}");
            assert!(text.contains(new.to_str().unwrap()), "{file}");
        }
        let vox = json_at(&claude_json)["mcpServers"]["vox"].clone();
        assert_eq!(vox["type"], "stdio", "호스트가 붙인 필드는 남긴다");
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );
        let stop = json_at(&home.join(".claude/settings.json"))["hooks"]["Stop"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(stop, 1);

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_user_pointed_mcp_command_is_not_rewired() {
        let home = temporary_home();
        HostInstaller::new(home.clone(), PathBuf::from("/a/vox"), None)
            .install(&[HostSource::Claude].into_iter().collect())
            .unwrap();
        let claude_json = home.join(".claude.json");
        let mut root = json_at(&claude_json);
        root["mcpServers"]["vox"]["args"] = serde_json::json!(["mcp", "--verbose"]);
        write_json(&root, &claude_json);

        let result = HostInstaller::new(home.clone(), PathBuf::from("/b/vox"), None)
            .install(&[HostSource::Claude].into_iter().collect())
            .unwrap();

        assert_eq!(
            json_at(&claude_json)["mcpServers"]["vox"]["command"],
            "/a/vox"
        );
        assert_eq!(
            result.preserved_modified_files,
            vec![HostInstaller::mcp_ownership_path(HostSource::Claude)]
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn repair_removes_the_retired_setup_skill_only_when_unchanged() {
        let home = temporary_home();
        let installer =
            HostInstaller::new(home.clone(), VoxPaths::for_home(&home).executable_url, None);
        let ours = home.join(".claude/skills/vox-setup/SKILL.md");
        let edited = home.join(".agents/skills/vox-setup/SKILL.md");
        for path in [&ours, &edited] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "old setup skill").unwrap();
        }
        fs::write(&edited, "user edit").unwrap();
        let owned = |host, path: &PathBuf| OwnedInstalledFile {
            host,
            path: path.to_string_lossy().to_string(),
            sha256: InstallerDigest::data(b"old setup skill"),
        };
        InstallManifest {
            hooks: Vec::new(),
            files: vec![
                owned(HostSource::Claude, &ours),
                owned(HostSource::Codex, &edited),
            ],
            runtime_files: Vec::<OwnedRuntimeFile>::new(),
        }
        .save(&VoxPaths::for_home(&home).install_manifest_url)
        .unwrap();

        let result = installer
            .install(
                &[HostSource::Claude, HostSource::Codex]
                    .into_iter()
                    .collect(),
            )
            .unwrap();

        assert!(
            !ours.exists() && !ours.parent().unwrap().exists(),
            "우리가 쓴 그대로면 폴더까지 지운다"
        );
        assert!(edited.exists(), "사용자가 고친 파일은 남긴다");
        assert!(result
            .preserved_modified_files
            .contains(&edited.to_string_lossy().to_string()));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_removes_only_unchanged_owned_content() {
        let home = temporary_home();
        let installer =
            HostInstaller::new(home.clone(), VoxPaths::for_home(&home).executable_url, None);
        installer.install(&all_hosts()).unwrap();
        let modified = home.join(".agents/skills/vox-install/SKILL.md");
        fs::write(&modified, "user edit").unwrap();

        let result = installer.uninstall(&all_hosts()).unwrap();

        assert!(modified.exists());
        assert_eq!(
            result.preserved_modified_files,
            vec![modified.to_string_lossy().to_string()]
        );
        for (settings, host) in [
            (home.join(".codex/hooks.json"), HostSource::Codex),
            (home.join(".claude/settings.json"), HostSource::Claude),
        ] {
            let hooks = json_at(&settings)["hooks"].clone();
            for event in EmbeddedTemplates::hook_events(host) {
                assert!(hooks.get(event.as_str()).is_none());
            }
        }
        let codex_toml = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(!codex_toml.contains("[mcp_servers.vox]"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn malformed_settings_are_refused_without_backup_or_replacement() {
        let home = temporary_home();
        let settings = home.join(".codex/hooks.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let original = b"[]".to_vec();
        fs::write(&settings, &original).unwrap();

        let installer =
            HostInstaller::new(home.clone(), VoxPaths::for_home(&home).executable_url, None);
        let result = installer.install(&[HostSource::Codex].into_iter().collect());

        assert_eq!(result, Err(HostInstallerError::SettingsRootMustBeObject));
        assert_eq!(fs::read(&settings).unwrap(), original);
        assert!(!Path::new(&format!("{}.vox-backup", settings.display())).exists());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_removes_retired_owned_subagent_stop_hook_and_keeps_stop_single() {
        let home = temporary_home();
        let executable = PathBuf::from("/tmp/vox-retired-hooks");
        let codex = home.join(".codex/hooks.json");
        let entry = EmbeddedTemplates::hook_entry(&executable, HostSource::Codex);
        let entry_json = HostInstaller::hook_entry_json(&entry);
        let digest = InstallerDigest::json(&entry_json).unwrap();
        write_json(
            &serde_json::json!({"hooks": {"Stop": [entry_json.clone()], "SubagentStop": [entry_json]}}),
            &codex,
        );
        InstallManifest {
            hooks: vec![
                OwnedHook {
                    host: HostSource::Codex,
                    event: HookEventName::Stop,
                    sha256: digest.clone(),
                },
                OwnedHook {
                    host: HostSource::Codex,
                    event: HookEventName::SubagentStop,
                    sha256: digest,
                },
            ],
            files: Vec::new(),
            runtime_files: Vec::<OwnedRuntimeFile>::new(),
        }
        .save(&VoxPaths::for_home(&home).install_manifest_url)
        .unwrap();

        HostInstaller::new(home.clone(), executable, None)
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap();

        let hooks = json_at(&codex)["hooks"].clone();
        assert!(hooks.get("SubagentStop").is_none());
        let keys: HashSet<_> = hooks.as_object().unwrap().keys().cloned().collect();
        let expected: HashSet<_> = EmbeddedTemplates::hook_events(HostSource::Codex)
            .iter()
            .map(|e| e.as_str().to_string())
            .collect();
        assert_eq!(keys, expected);
        for event in EmbeddedTemplates::hook_events(HostSource::Codex) {
            assert_eq!(hooks[event.as_str()].as_array().unwrap().len(), 1);
        }

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_strips_legacy_owned_json_mcp_from_codex_hooks() {
        let home = temporary_home();
        let executable = PathBuf::from("/tmp/vox-bin");
        let codex = home.join(".codex/hooks.json");
        let registration = HostInstaller::mcp_registration_json(&executable);
        let digest = InstallerDigest::json(&registration).unwrap();
        write_json(
            &serde_json::json!({"mcpServers": {"keep": {"command": "unrelated"}, "vox": registration}}),
            &codex,
        );
        InstallManifest {
            hooks: Vec::new(),
            files: vec![OwnedInstalledFile {
                host: HostSource::Codex,
                path: HostInstaller::mcp_ownership_path(HostSource::Codex),
                sha256: digest,
            }],
            runtime_files: Vec::<OwnedRuntimeFile>::new(),
        }
        .save(&VoxPaths::for_home(&home).install_manifest_url)
        .unwrap();

        HostInstaller::new(home.clone(), executable, None)
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap();

        let mcp_servers = json_at(&codex)["mcpServers"].clone();
        assert!(mcp_servers["keep"].is_object());
        assert!(mcp_servers.get("vox").is_none());
        let toml = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(toml.contains("[mcp_servers.vox]"));
        assert!(toml.contains("# BEGIN vox-mcp"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_preserves_foreign_toml_mcp_on_codex() {
        let home = temporary_home();
        let codex_config = home.join(".codex/config.toml");
        fs::create_dir_all(codex_config.parent().unwrap()).unwrap();
        fs::write(
            &codex_config,
            "[mcp_servers.vox]\ncommand = \"/usr/local/bin/other-vox\"\nenabled = false",
        )
        .unwrap();

        let result = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None)
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap();

        let toml = fs::read_to_string(&codex_config).unwrap();
        assert!(toml.contains("command = \"/usr/local/bin/other-vox\""));
        assert!(toml.contains("enabled = false"));
        assert!(!toml.contains("# BEGIN vox-mcp"));
        assert!(
            result
                .preserved_modified_files
                .contains(&codex_config.to_string_lossy().to_string())
                || result
                    .preserved_modified_files
                    .contains(&HostInstaller::mcp_ownership_path(HostSource::Codex))
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_does_not_clobber_unmanaged_grok_vox_table() {
        let home = temporary_home();
        let grok_config = home.join(".grok/config.toml");
        fs::create_dir_all(grok_config.parent().unwrap()).unwrap();
        fs::write(
            &grok_config,
            "[mcp_servers.vox]\ncommand = \"/usr/local/bin/foreign\"\nenabled = false",
        )
        .unwrap();

        let result = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None)
            .install(&[HostSource::Grok].into_iter().collect())
            .unwrap();

        let toml = fs::read_to_string(&grok_config).unwrap();
        assert!(toml.contains("command = \"/usr/local/bin/foreign\""));
        assert!(toml.contains("enabled = false"));
        assert!(!toml.contains("# BEGIN vox-mcp"));
        assert!(result
            .preserved_modified_files
            .contains(&grok_config.to_string_lossy().to_string()));
        for name in EmbeddedTemplates::SKILL_NAMES {
            assert!(home
                .join(format!(".grok/skills/vox-{name}/SKILL.md"))
                .exists());
        }
        let hooks_url = home.join(".grok/hooks/vox.json");
        let hooks = json_at(&hooks_url);
        let keys: HashSet<_> = hooks["hooks"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let expected: HashSet<_> = EmbeddedTemplates::hook_events(HostSource::Grok)
            .iter()
            .map(|event| event.as_str().to_string())
            .collect();
        assert_eq!(keys, expected);
        assert!(hooks["hooks"].get("PermissionRequest").is_none());
        assert!(hooks["hooks"].get("SubagentStart").is_none());
        assert!(hooks["hooks"]["StopCancelled"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("hook --source grok"));
        assert!(!home.join(".claude/settings.json").exists());

        HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None)
            .install(&[HostSource::Grok].into_iter().collect())
            .unwrap();
        assert_eq!(
            json_at(&hooks_url)["hooks"]["Stop"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None)
            .uninstall(&[HostSource::Grok].into_iter().collect())
            .unwrap();
        assert!(!hooks_url.exists());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn codex_review_is_required_only_when_the_current_hash_is_missing() {
        let home = temporary_home();
        let installer = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox-bin"), None);
        let first = installer
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap();
        assert!(first.codex_review_required);

        let hooks_url = home.join(".codex/hooks.json");
        let canonical = hooks_url.canonicalize().unwrap();
        let hooks = json_at(&hooks_url);
        let mut lines = String::new();
        for event in EmbeddedTemplates::hook_events(HostSource::Codex) {
            let command = hooks["hooks"][event.as_str()][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            let timeout = crate::codex_trust::CodexTrust::normalized_timeout(event, Some(5));
            let hash = crate::codex_trust::CodexTrust::identity_hash(
                crate::codex_trust::CodexTrust::event_name(event),
                command,
                timeout,
                false,
            );
            lines.push_str(&format!(
                "[hooks.state.\"{}:{}:0:0\"]\ntrusted_hash = \"{hash}\"\nenabled = true\n\n",
                canonical.display(),
                crate::codex_trust::CodexTrust::event_name(event)
            ));
        }
        fs::write(home.join(".codex/config.toml"), lines).unwrap();
        let second = installer
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap();
        assert!(!second.codex_review_required);

        fs::remove_dir_all(&home).ok();
    }

    fn install_codex(home: &Path, executable: &str) -> HostInstallResult {
        HostInstaller::new(home.to_path_buf(), PathBuf::from(executable), None)
            .install(&[HostSource::Codex].into_iter().collect())
            .unwrap()
    }

    #[test]
    fn install_heals_path_drift_inside_owned_toml_block() {
        let home = temporary_home();
        let codex_config = home.join(".codex/config.toml");
        install_codex(&home, "/tmp/vox-bin");
        let drifted = fs::read_to_string(&codex_config)
            .unwrap()
            .replace("/tmp/vox-bin", "/opt/homebrew/bin/vox");
        fs::write(&codex_config, drifted).unwrap();

        let result = install_codex(&home, "/tmp/vox-bin");

        let toml = fs::read_to_string(&codex_config).unwrap();
        assert!(toml.contains("command = \"/tmp/vox-bin\""));
        assert!(!toml.contains("/opt/homebrew/bin/vox"));
        assert_eq!(toml.matches("[mcp_servers.vox]").count(), 1);
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_heals_markerless_table_left_by_a_previous_install() {
        let home = temporary_home();
        let codex_config = home.join(".codex/config.toml");
        install_codex(&home, "/tmp/vox-bin");
        // 설치 뒤 BEGIN 마커만 사라지고 경로가 바뀐 실제 사례를 재현한다.
        let installed = fs::read_to_string(&codex_config).unwrap();
        let broken = installed
            .replace("# BEGIN vox-mcp\n", "")
            .replace("/tmp/vox-bin", "/opt/homebrew/bin/vox");
        let broken = format!("[mcp_servers.keep]\ncommand = \"keep\"\n\n{broken}\n[mcp_servers.after]\ncommand = \"after\"\n");
        fs::write(&codex_config, broken).unwrap();

        let result = install_codex(&home, "/tmp/vox-bin");

        let toml = fs::read_to_string(&codex_config).unwrap();
        assert_eq!(toml.matches("# BEGIN vox-mcp").count(), 1);
        assert_eq!(toml.matches("# END vox-mcp").count(), 1);
        assert_eq!(toml.matches("[mcp_servers.vox]").count(), 1);
        assert!(toml.contains("command = \"/tmp/vox-bin\""));
        assert!(!toml.contains("/opt/homebrew/bin/vox"));
        assert!(
            toml.contains("[mcp_servers.keep]") && toml.contains("[mcp_servers.after]"),
            "{toml}"
        );
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_heals_a_table_that_codex_reserialized_without_markers() {
        let home = temporary_home();
        let codex_config = home.join(".codex/config.toml");
        install_codex(&home, "/Users/example/.local/bin/vox");
        // 0.8.4 업그레이드에서 실제로 본 모양: 마커 없음, enabled가 앞, 숫자는 15.0·120.0.
        fs::write(
            &codex_config,
            "[mcp_servers.kordoc]\ncommand = \"npx\"\n\n[mcp_servers.vox]\nenabled = true\ncommand = \"/Users/example/.local/bin/vox\"\nargs = [\"mcp\"]\nstartup_timeout_sec = 15.0\ntool_timeout_sec = 120.0\n\n[mcp_servers.graft]\ncommand = \"graft\"\n",
        )
        .unwrap();

        let result = install_codex(&home, "/opt/homebrew/bin/vox");

        let toml = fs::read_to_string(&codex_config).unwrap();
        assert!(
            toml.contains("command = \"/opt/homebrew/bin/vox\""),
            "{toml}"
        );
        assert!(!toml.contains(".local/bin"), "{toml}");
        assert!(toml.contains("[mcp_servers.kordoc]") && toml.contains("[mcp_servers.graft]"));
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_still_preserves_a_customized_owned_toml_block() {
        let home = temporary_home();
        let codex_config = home.join(".codex/config.toml");
        install_codex(&home, "/tmp/vox-bin");
        let customized = fs::read_to_string(&codex_config)
            .unwrap()
            .replace("enabled = true", "enabled = false");
        fs::write(&codex_config, customized).unwrap();

        let result = install_codex(&home, "/tmp/vox-bin");

        let toml = fs::read_to_string(&codex_config).unwrap();
        assert!(
            toml.contains("enabled = false"),
            "사용자가 바꾼 값은 보존한다"
        );
        assert!(result
            .preserved_modified_files
            .contains(&codex_config.to_string_lossy().to_string()));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn claude_uninstall_succeeds_after_host_adds_and_edits_type_and_env() {
        let home = temporary_home();
        let claude: HashSet<HostSource> = [HostSource::Claude].into_iter().collect();
        let claude_json = home.join(".claude.json");

        HostInstaller::new(home.clone(), PathBuf::from("/old/vox"), None)
            .install(&claude)
            .unwrap();
        let mut root = json_at(&claude_json);
        root["mcpServers"]["vox"]["type"] = Value::from("stdio");
        root["mcpServers"]["vox"]["env"] = serde_json::json!({});
        write_json(&root, &claude_json);

        // 업그레이드 후 호스트가 env를 한 번 더 수정해도 uninstall이 정상 제거되어야 한다.
        HostInstaller::new(home.clone(), PathBuf::from("/new/vox"), None)
            .install(&claude)
            .unwrap();
        let mut root = json_at(&claude_json);
        root["mcpServers"]["vox"]["env"] = serde_json::json!({"FOO": "1"});
        write_json(&root, &claude_json);

        let result = HostInstaller::new(home.clone(), PathBuf::from("/new/vox"), None)
            .uninstall(&claude)
            .unwrap();
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );
        assert!(json_at(&claude_json)["mcpServers"].get("vox").is_none());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn codex_uninstall_removes_markerless_table_when_unchanged_and_preserves_customized() {
        let home = temporary_home();
        let codex: HashSet<HostSource> = [HostSource::Codex].into_iter().collect();
        let codex_config = home.join(".codex/config.toml");

        install_codex(&home, "/opt/homebrew/bin/vox");
        fs::write(
            &codex_config,
            "[mcp_servers.keep]\ncommand = \"keep\"\n\n[mcp_servers.vox]\nenabled = true\ncommand = \"/opt/homebrew/bin/vox\"\nargs = [\"mcp\"]\nstartup_timeout_sec = 15.0\ntool_timeout_sec = 120.0\n",
        )
        .unwrap();

        let result = HostInstaller::new(home.clone(), PathBuf::from("/opt/homebrew/bin/vox"), None)
            .uninstall(&codex)
            .unwrap();
        assert!(
            result.preserved_modified_files.is_empty(),
            "{:?}",
            result.preserved_modified_files
        );
        let toml = fs::read_to_string(&codex_config).unwrap();
        assert!(toml.contains("[mcp_servers.keep]"));
        assert!(!toml.contains("mcp_servers.vox"));

        // 사용자가 enabled = false로 고친 마커 없는 테이블은 uninstall이 보존한다.
        install_codex(&home, "/opt/homebrew/bin/vox");
        fs::write(
            &codex_config,
            "[mcp_servers.vox]\nenabled = false\ncommand = \"/opt/homebrew/bin/vox\"\nargs = [\"mcp\"]\nstartup_timeout_sec = 15\ntool_timeout_sec = 120\n",
        )
        .unwrap();
        let result = HostInstaller::new(home.clone(), PathBuf::from("/opt/homebrew/bin/vox"), None)
            .uninstall(&codex)
            .unwrap();
        assert!(result
            .preserved_modified_files
            .contains(&codex_config.to_string_lossy().to_string()));
        assert!(fs::read_to_string(&codex_config)
            .unwrap()
            .contains("enabled = false"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninstall_removes_empty_skill_directories() {
        let home = temporary_home();
        let installer =
            HostInstaller::new(home.clone(), VoxPaths::for_home(&home).executable_url, None);
        installer.install(&all_hosts()).unwrap();
        installer.uninstall(&all_hosts()).unwrap();

        for base in [
            home.join(".agents/skills"),
            home.join(".claude/skills"),
            home.join(".grok/skills"),
        ] {
            for name in EmbeddedTemplates::SKILL_NAMES {
                assert!(
                    !base.join(format!("vox-{name}")).exists(),
                    "{}/vox-{name}",
                    base.display()
                );
            }
        }

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn merge_json_mcp_rejects_non_object_mcp_servers() {
        let home = temporary_home();
        let claude_json = home.join(".claude.json");
        write_json(&serde_json::json!({"mcpServers": ["bad"]}), &claude_json);

        let result = HostInstaller::new(home.clone(), PathBuf::from("/tmp/vox"), None)
            .install(&[HostSource::Claude].into_iter().collect());
        assert_eq!(result, Err(HostInstallerError::McpServersMustBeObject));
        assert_eq!(
            json_at(&claude_json),
            serde_json::json!({"mcpServers": ["bad"]})
        );

        fs::remove_dir_all(&home).ok();
    }
}
