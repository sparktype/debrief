// 세션별 음소거 — CLI가 남긴 대기 요청을 다음 UserPromptSubmit 훅이 그 세션에 적용하는 저장소
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 대기 요청이 유효한 시간(초).
const PENDING_TTL_SECONDS: u64 = 5 * 60;
/// 음소거 세션 집합의 상한. 넘으면 오래된 것부터 버린다.
const MUTED_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingMute {
    /// `true`면 음소거, `false`면 해제 요청.
    pub mute: bool,
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionMutes {
    /// 오래된 순.
    #[serde(default)]
    pub muted: Vec<String>,
    #[serde(default)]
    pub pending: Option<PendingMute>,
}

impl SessionMutes {
    /// 새 요청은 반대 요청을 덮어쓴다(대기는 하나뿐).
    pub fn request(&mut self, mute: bool, now: u64) {
        self.pending = Some(PendingMute { mute, at: now });
    }

    /// 유효한 대기 요청이 있으면 이 세션에 적용하고 (음소거 여부)를 돌려준다. 만료된 요청은 버린다.
    pub fn consume(&mut self, session_id: &str, now: u64) -> Option<bool> {
        let pending = self.pending.take()?;
        if now.saturating_sub(pending.at) > PENDING_TTL_SECONDS {
            return None;
        }
        self.muted.retain(|id| id != session_id);
        if pending.mute {
            self.muted.push(session_id.to_string());
            let overflow = self.muted.len().saturating_sub(MUTED_LIMIT);
            self.muted.drain(..overflow);
        }
        Some(pending.mute)
    }

    pub fn is_muted(&self, session_id: &str) -> bool {
        self.muted.iter().any(|id| id == session_id)
    }

    pub fn remove(&mut self, session_id: &str) {
        self.muted.retain(|id| id != session_id);
    }
}

pub struct SessionMuteStore {
    url: PathBuf,
}

impl SessionMuteStore {
    pub fn new(url: PathBuf) -> Self {
        SessionMuteStore { url }
    }

    pub fn load(&self) -> SessionMutes {
        std::fs::read(&self.url)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    pub fn update<R>(&self, change: impl FnOnce(&mut SessionMutes) -> R) -> std::io::Result<R> {
        use std::fs;
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::os::unix::io::AsRawFd;
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        let directory = self
            .url
            .parent()
            .expect("session mute url must have a parent directory");
        let directory_existed = directory.exists();
        fs::create_dir_all(directory)?;
        if !directory_existed {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        } else if directory != std::env::temp_dir() && directory != std::path::Path::new("/tmp") {
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }

        let mut lock_name = self
            .url
            .file_name()
            .expect("session mute url must have a file name")
            .to_os_string();
        lock_name.push(".lock");
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(lock_name))?;
        loop {
            // SAFETY: `lock_file` stays open for the lifetime of this function.
            if unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(err);
        }

        let before = self.load();
        let mut state = before.clone();
        let value = change(&mut state);
        if state == before {
            drop(lock_file);
            return Ok(value);
        }

        let encoded = serde_json::to_vec(&state).expect("session mutes always serialize");
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".session-mutes.{}.{seq}.tmp", std::process::id()));
        let result = (|| -> std::io::Result<()> {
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
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        drop(lock_file);
        result.map(|_| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_replaces_the_opposite_pending() {
        let mut mutes = SessionMutes::default();
        mutes.request(true, 10);
        mutes.request(false, 20);
        assert_eq!(
            mutes.pending,
            Some(PendingMute {
                mute: false,
                at: 20
            })
        );
    }

    #[test]
    fn consume_applies_mute_and_unmute_once() {
        let mut mutes = SessionMutes::default();
        mutes.request(true, 100);
        assert_eq!(mutes.consume("a", 110), Some(true));
        assert!(mutes.is_muted("a"));
        assert_eq!(mutes.consume("b", 111), None, "대기 요청은 한 번만 쓰인다");
        assert!(!mutes.is_muted("b"));

        mutes.request(false, 200);
        assert_eq!(mutes.consume("a", 201), Some(false));
        assert!(!mutes.is_muted("a"));
    }

    #[test]
    fn pending_expires_after_five_minutes() {
        let mut mutes = SessionMutes::default();
        mutes.request(true, 0);
        assert_eq!(mutes.consume("a", PENDING_TTL_SECONDS + 1), None);
        assert!(!mutes.is_muted("a"));
        assert_eq!(mutes.pending, None, "만료된 요청은 비워진다");

        mutes.request(true, 0);
        assert_eq!(
            mutes.consume("a", PENDING_TTL_SECONDS),
            Some(true),
            "경계는 유효"
        );
    }

    #[test]
    fn muted_set_is_capped_dropping_oldest() {
        let mut mutes = SessionMutes::default();
        for index in 0..MUTED_LIMIT + 2 {
            mutes.request(true, 0);
            mutes.consume(&format!("s{index}"), 0);
        }
        assert_eq!(mutes.muted.len(), MUTED_LIMIT);
        assert!(!mutes.is_muted("s0") && !mutes.is_muted("s1"));
        assert!(mutes.is_muted(&format!("s{}", MUTED_LIMIT + 1)));
    }

    #[test]
    fn store_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionMuteStore::new(dir.path().join("sub").join("session-mutes.json"));
        store.update(|m| m.request(true, 5)).unwrap();
        assert_eq!(
            store.load().pending,
            Some(PendingMute { mute: true, at: 5 })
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
    fn update_skips_disk_write_when_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("session-mutes.json");
        let store = SessionMuteStore::new(url.clone());

        // 변경이 없으면 파일 자체를 만들지 않는다.
        assert_eq!(store.update(|m| m.consume("s1", 10)).unwrap(), None);
        assert!(!url.exists());

        store.update(|m| m.request(true, 10)).unwrap();
        store.update(|m| m.consume("s1", 15)).unwrap();
        assert!(url.exists());

        use std::os::unix::fs::MetadataExt;
        let inode_before = std::fs::metadata(&url).unwrap().ino();
        assert_eq!(store.update(|m| m.consume("s2", 20)).unwrap(), None);
        let inode_after = std::fs::metadata(&url).unwrap().ino();
        assert_eq!(
            inode_before, inode_after,
            "변화가 없으면 원자적 rename을 건너뛴다"
        );

        store.update(|m| m.remove("s1")).unwrap();
        assert!(!store.load().is_muted("s1"));
    }
}
