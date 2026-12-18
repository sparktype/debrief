// 세션별 프로젝트 레이블·턴 시작 시각·발화 여부를 훅/MCP 프로세스가 공유하는 상태 저장소
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 이 시간(초) 안에 본 다른 프로젝트 세션이 있으면 다중 세션으로 본다.
const ACTIVE_WINDOW_SECONDS: u64 = 30 * 60;
const RETAINED_SECONDS: u64 = 24 * 60 * 60;
const RETAINED_SESSION_LIMIT: usize = 128;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionEntry {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub last_seen: u64,
    #[serde(default)]
    pub turn_started: Option<u64>,
    #[serde(default)]
    pub turn_generation: u64,
    #[serde(default)]
    pub spoken: bool,
    #[serde(default)]
    pub resume_pending: bool,
    #[serde(default)]
    pub opening_sent: bool,
    /// 사용자 프롬프트를 한 번이라도 받은 세션인지. 서브에이전트는 받지 않는다.
    #[serde(default)]
    pub prompted: bool,
    /// 알림 종류별 마지막 발화 시각(쿨다운 판정용).
    #[serde(default)]
    pub notice_at: HashMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionStates {
    #[serde(default)]
    pub sessions: HashMap<String, SessionEntry>,
}

impl SessionStates {
    pub fn touch(&mut self, session_id: &str, project: Option<String>, now: u64) {
        let entry = self.sessions.entry(session_id.to_string()).or_default();
        if project.is_some() {
            entry.project = project;
        }
        entry.last_seen = now;
    }

    pub fn begin_turn(&mut self, session_id: &str, now: u64) {
        let entry = self.sessions.entry(session_id.to_string()).or_default();
        entry.turn_started = Some(now);
        entry.turn_generation = entry.turn_generation.wrapping_add(1);
        entry.spoken = false;
        entry.opening_sent = false;
        entry.notice_at.remove("BriefingProgress");
        entry.prompted = true;
        entry.last_seen = now;
    }

    pub fn set_resume(&mut self, session_id: &str) {
        if let Some(entry) = self.sessions.get_mut(session_id).filter(|e| e.prompted) {
            entry.resume_pending = true;
        }
    }

    pub fn take_resume(&mut self, session_id: &str) -> bool {
        self.sessions
            .get_mut(session_id)
            .is_some_and(|entry| std::mem::take(&mut entry.resume_pending))
    }

    /// 작업 시작 설명과 압축 후 복원은 같은 턴에서 둘 중 한 번만 허용한다.
    pub fn allow_opening(&mut self, session_id: &str) -> bool {
        self.sessions
            .get_mut(session_id)
            .is_some_and(|entry| !std::mem::replace(&mut entry.opening_sent, true))
    }

    pub fn allow_progress(&mut self, session_id: &str, now: u64, interval: u64) -> bool {
        interval > 0 && self.allow_notice(session_id, "BriefingProgress", now, interval)
    }

    pub fn remove(&mut self, session_id: &str) {
        self.sessions.remove(session_id);
    }

    /// 같은 종류의 알림이 `cooldown_seconds` 안에 이미 나갔으면 `false`. 허용하면 시각을 기록한다.
    pub fn allow_notice(
        &mut self,
        session_id: &str,
        kind: &str,
        now: u64,
        cooldown_seconds: u64,
    ) -> bool {
        let Some(entry) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if entry
            .notice_at
            .get(kind)
            .is_some_and(|at| now.saturating_sub(*at) < cooldown_seconds)
        {
            return false;
        }
        entry.notice_at.insert(kind.to_string(), now);
        true
    }

    pub fn mark_spoken(&mut self, session_id: &str) {
        if let Some(entry) = self.sessions.get_mut(session_id) {
            entry.spoken = true;
        }
    }

    pub(crate) fn active_turn(&self, session_id: &str) -> Option<(u64, u64)> {
        let entry = self.sessions.get(session_id)?;
        Some((entry.turn_started?, entry.turn_generation))
    }

    /// 턴을 닫지 않고 (경과 초, 에이전트가 이미 말했는지)를 본다. 시작 기록이 없으면 `None`.
    pub fn peek_turn(&self, session_id: &str, now: u64) -> Option<(u64, bool)> {
        let entry = self.sessions.get(session_id)?;
        Some((now.saturating_sub(entry.turn_started?), entry.spoken))
    }

    /// 턴을 마무리하고 (경과 초, 에이전트가 이미 말했는지)를 돌려준다. 시작 기록이 없으면 `None`.
    pub fn finish_turn(&mut self, session_id: &str, now: u64) -> Option<(u64, bool)> {
        let entry = self.sessions.get_mut(session_id)?;
        let started = entry.turn_started.take()?;
        let spoken = std::mem::take(&mut entry.spoken);
        Some((now.saturating_sub(started), spoken))
    }

    /// 다른 프로젝트의 세션이 최근에 활성이면 이 세션의 프로젝트 이름을 돌려준다.
    pub fn label_for(&self, session_id: &str, now: u64) -> Option<String> {
        let project = self.sessions.get(session_id)?.project.as_ref()?;
        let others_active = self.sessions.iter().any(|(id, other)| {
            id != session_id
                && now.saturating_sub(other.last_seen) <= ACTIVE_WINDOW_SECONDS
                && other.project.as_ref().is_some_and(|name| name != project)
        });
        others_active.then(|| project.clone())
    }

    fn prune(&mut self, now: u64) {
        self.sessions
            .retain(|_, entry| now.saturating_sub(entry.last_seen) <= RETAINED_SECONDS);
        let overflow = self.sessions.len().saturating_sub(RETAINED_SESSION_LIMIT);
        if overflow > 0 {
            let mut by_age: Vec<_> = self
                .sessions
                .iter()
                .map(|(id, e)| (e.last_seen, id.clone()))
                .collect();
            by_age.sort();
            for (_, id) in by_age.into_iter().take(overflow) {
                self.sessions.remove(&id);
            }
        }
    }
}

pub fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// `cwd`에서 사용자에게 들려줄 프로젝트 이름을 뽑는다. 워크트리(`.claude/worktrees/<이름>`)면
/// 워크트리 이름이 아니라 원래 프로젝트 디렉터리 이름을 쓴다.
pub fn project_label(cwd: &str) -> Option<String> {
    let root = cwd.split("/.claude/worktrees/").next().unwrap_or(cwd);
    root.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionStateError {
    Io,
}

/// `SessionStates`를 파일에 영속화한다. 읽고-수정하고-쓰는 전체를 하나의 배타 잠금 안에서 수행한다.
pub struct SessionStateStore {
    pub url: std::path::PathBuf,
}

impl SessionStateStore {
    pub fn new(url: std::path::PathBuf) -> Self {
        SessionStateStore { url }
    }

    pub fn load(&self) -> SessionStates {
        std::fs::read(&self.url)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    pub fn update<R>(
        &self,
        now: u64,
        change: impl FnOnce(&mut SessionStates) -> R,
    ) -> Result<R, SessionStateError> {
        use std::fs;
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::os::unix::io::AsRawFd;
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        let directory = self
            .url
            .parent()
            .expect("session state url must have a parent directory");
        let directory_existed = directory.exists();
        fs::create_dir_all(directory).map_err(|_| SessionStateError::Io)?;
        if !directory_existed {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
                .map_err(|_| SessionStateError::Io)?;
        } else if directory != std::env::temp_dir() && directory != std::path::Path::new("/tmp") {
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }

        let mut lock_name = self
            .url
            .file_name()
            .expect("session state url must have a file name")
            .to_os_string();
        lock_name.push(".lock");
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(lock_name))
            .map_err(|_| SessionStateError::Io)?;

        loop {
            // SAFETY: `lock_file` stays open for the lifetime of this function.
            if unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                break;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(SessionStateError::Io);
        }

        let data = match fs::read(&self.url) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(SessionStateError::Io),
        };
        let before: SessionStates = serde_json::from_slice(&data).unwrap_or_default();
        let mut states = before.clone();
        let value = change(&mut states);
        states.prune(now);

        if states == before && (!data.is_empty() || states.sessions.is_empty()) {
            drop(lock_file);
            return Ok(value);
        }

        let encoded = serde_json::to_vec(&states).map_err(|_| SessionStateError::Io)?;
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".session-state.{}.{seq}.tmp", std::process::id()));
        let write_result = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.url)
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&temporary);
            drop(lock_file);
            return Err(SessionStateError::Io);
        }

        drop(lock_file);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn briefing_state_is_scoped_to_prompted_turns() {
        let mut states = SessionStates::default();
        states.touch("s", None, 1);
        states.set_resume("s");
        assert!(!states.take_resume("s"));
        states.begin_turn("s", 2);
        assert!(states.allow_opening("s"));
        assert!(!states.allow_opening("s"));
        assert!(!states.allow_progress("s", 3, 0));
        assert!(states.allow_progress("s", 3, 90));
        assert!(!states.allow_progress("s", 92, 90));
        assert!(states.allow_progress("s", 93, 90));
        states.set_resume("s");
        states.begin_turn("s", 94);
        assert!(states.take_resume("s"));
        assert!(!states.take_resume("s"));
        assert!(states.allow_opening("s"));
        assert!(states.allow_progress("s", 94, 90));
    }

    #[test]
    fn project_label_uses_directory_name_and_unwraps_worktrees() {
        assert_eq!(
            project_label("/Users/x/Develop/vox").as_deref(),
            Some("vox")
        );
        assert_eq!(
            project_label("/Users/x/Develop/vox/").as_deref(),
            Some("vox")
        );
        assert_eq!(
            project_label("/Users/x/Develop/vox/.claude/worktrees/feat-a").as_deref(),
            Some("vox")
        );
        assert_eq!(project_label("/"), None);
        assert_eq!(project_label(""), None);
    }

    #[test]
    fn label_only_when_another_project_is_recently_active() {
        let mut states = SessionStates::default();
        states.touch("a", Some("vox".into()), 1000);
        assert_eq!(
            states.label_for("a", 1000),
            None,
            "혼자일 때는 붙이지 않는다"
        );

        states.touch("b", Some("richell".into()), 1100);
        assert_eq!(states.label_for("a", 1100).as_deref(), Some("vox"));
        assert_eq!(states.label_for("b", 1100).as_deref(), Some("richell"));

        states.touch("c", Some("vox".into()), 1200);
        states.sessions.remove("b");
        assert_eq!(
            states.label_for("a", 1200),
            None,
            "같은 프로젝트 세션끼리는 구분하지 않는다"
        );
    }

    #[test]
    fn label_ignores_stale_sessions() {
        let mut states = SessionStates::default();
        states.touch("a", Some("vox".into()), 0);
        states.touch("b", Some("richell".into()), 0);
        assert_eq!(states.label_for("a", ACTIVE_WINDOW_SECONDS + 1), None);
    }

    #[test]
    fn finish_turn_reports_elapsed_and_spoken_once() {
        let mut states = SessionStates::default();
        states.touch("a", None, 100);
        states.begin_turn("a", 100);
        states.mark_spoken("a");
        assert_eq!(states.finish_turn("a", 190), Some((90, true)));
        assert_eq!(
            states.finish_turn("a", 200),
            None,
            "한 턴은 한 번만 마무리된다"
        );

        states.begin_turn("a", 300);
        assert_eq!(
            states.finish_turn("a", 310),
            Some((10, false)),
            "새 턴은 spoken이 초기화된다"
        );
    }

    #[test]
    fn mark_spoken_without_session_is_noop() {
        let mut states = SessionStates::default();
        states.mark_spoken("ghost");
        assert!(states.sessions.is_empty());
    }

    #[test]
    fn store_roundtrips_and_prunes_old_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStateStore::new(dir.path().join("sub").join("session-state.json"));
        store
            .update(1000, |s| s.touch("old", Some("p".into()), 1000))
            .unwrap();
        store
            .update(1000 + RETAINED_SECONDS + 1, |s| {
                s.touch("new", Some("q".into()), 1000 + RETAINED_SECONDS + 1)
            })
            .unwrap();
        let keys = store
            .update(1000 + RETAINED_SECONDS + 1, |s| {
                s.sessions.keys().cloned().collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(keys, vec!["new".to_string()]);
        assert_eq!(
            store.load().sessions.keys().cloned().collect::<Vec<_>>(),
            vec!["new".to_string()]
        );

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.path().join("sub"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&store.url).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn remove_drops_the_session_from_label_decisions() {
        let mut states = SessionStates::default();
        states.touch("a", Some("vox".into()), 10);
        states.touch("b", Some("richell".into()), 10);
        assert!(states.label_for("a", 10).is_some());
        states.remove("b");
        assert_eq!(
            states.label_for("a", 10),
            None,
            "끝난 세션은 다중 세션 판정에서 빠진다"
        );
    }

    #[test]
    fn allow_notice_enforces_a_per_kind_cooldown() {
        let mut states = SessionStates::default();
        states.touch("a", None, 0);
        assert!(states.allow_notice("a", "TaskCompleted", 100, 120));
        assert!(
            !states.allow_notice("a", "TaskCompleted", 219, 120),
            "쿨다운 안"
        );
        assert!(
            states.allow_notice("a", "TeammateIdle", 150, 120),
            "종류별로 따로 센다"
        );
        assert!(
            states.allow_notice("a", "TaskCompleted", 220, 120),
            "쿨다운 뒤"
        );
        assert!(
            !states.allow_notice("ghost", "TaskCompleted", 0, 120),
            "모르는 세션은 허용하지 않는다"
        );
    }
}
