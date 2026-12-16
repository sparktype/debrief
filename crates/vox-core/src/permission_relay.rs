// Claude Code 채널 권한 중계 — MCP 프로세스가 받은 승인 요청과 CLI(`vox allow|deny`) 판정을 파일로 주고받는다
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 답하지 않은 요청은 이 시간(초)이 지나면 버린다. 터미널에서 먼저 답해도 호스트는 알려 주지 않는다.
const EXPIRY_SECONDS: u64 = 10 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPermission {
    pub request_id: String,
    pub tool_name: String,
    pub description: String,
    pub input_preview: String,
    /// 이 요청을 받은 `vox mcp` 프로세스. 판정은 그 프로세스만 호스트에 돌려준다.
    pub owner_pid: u32,
    pub created: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PermissionRelayError {
    InvalidRequestId,
    NotPending,
    /// id 없이 골랐는데 대기 요청이 여럿이다.
    Ambiguous(Vec<PendingPermission>),
    Io,
}

pub struct PermissionRelay {
    directory: PathBuf,
}

impl PermissionRelay {
    pub fn new(directory: PathBuf) -> Self {
        PermissionRelay { directory }
    }

    /// Claude Code의 요청 id는 `l`을 뺀 소문자 다섯 글자다. 파일 이름으로 쓰므로 그 밖은 받지 않는다.
    pub fn is_valid_request_id(id: &str) -> bool {
        id.len() == 5 && id.bytes().all(|b| b.is_ascii_lowercase() && b != b'l')
    }

    /// `notifications/claude/channel/permission_request`의 params를 대기 요청으로 남긴다.
    pub fn record(
        &self,
        params: &serde_json::Value,
        owner_pid: u32,
        now: u64,
    ) -> Result<(), PermissionRelayError> {
        let field = |key: &str| {
            params
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let pending = PendingPermission {
            request_id: field("request_id"),
            tool_name: field("tool_name"),
            description: field("description"),
            input_preview: field("input_preview"),
            owner_pid,
            created: now,
        };
        if !Self::is_valid_request_id(&pending.request_id) {
            return Err(PermissionRelayError::InvalidRequestId);
        }
        let data = serde_json::to_vec(&pending).expect("pending permission always serializes");
        self.write_private(&format!("{}.json", pending.request_id), &data)
    }

    /// 아직 답하지 않은 요청을 오래된 순으로 돌려주고, 만료된 요청과 고아 판정 파일은 지운다.
    pub fn pending(&self, now: u64) -> Vec<PendingPermission> {
        let Ok(entries) = std::fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        let mut pending = Vec::new();
        let mut verdict_files = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            match ext {
                "json" => {
                    if !Self::is_valid_request_id(stem) {
                        continue;
                    }
                    let Ok(bytes) = std::fs::read(&path) else {
                        continue;
                    };
                    let Ok(request) = serde_json::from_slice::<PendingPermission>(&bytes) else {
                        continue;
                    };
                    if !Self::is_valid_request_id(&request.request_id) || request.request_id != stem
                    {
                        continue;
                    }
                    if now.saturating_sub(request.created) > EXPIRY_SECONDS {
                        self.forget(&request.request_id);
                    } else {
                        pending.push(request);
                    }
                }
                "verdict" => {
                    let stem = stem.to_string();
                    verdict_files.push((path, stem));
                }
                _ => {}
            }
        }
        for (verdict_path, stem) in verdict_files {
            if Self::is_valid_request_id(&stem)
                && !self.directory.join(format!("{stem}.json")).exists()
            {
                let _ = std::fs::remove_file(verdict_path);
            }
        }
        pending.sort_by_key(|request| request.created);
        pending
    }

    /// CLI가 판정할 요청을 고른다. id를 주면 그 요청, 안 주면 대기 요청이 하나일 때만 그것.
    /// 두 번째 값은 id 없이 골랐는지(이때 CLI가 내용을 보여 주고 한 번 더 묻는다)다.
    pub fn target(
        &self,
        request_id: Option<&str>,
        now: u64,
    ) -> Result<(PendingPermission, bool), PermissionRelayError> {
        let mut pending = self.pending(now);
        match request_id {
            Some(id) if !Self::is_valid_request_id(id) => {
                Err(PermissionRelayError::InvalidRequestId)
            }
            Some(id) => pending
                .into_iter()
                .find(|request| request.request_id == id)
                .map(|request| (request, false))
                .ok_or(PermissionRelayError::NotPending),
            None if pending.len() > 1 => Err(PermissionRelayError::Ambiguous(pending)),
            None => pending
                .pop()
                .map(|request| (request, true))
                .ok_or(PermissionRelayError::NotPending),
        }
    }

    /// 사람의 판정을 남긴다. 대기 중인 요청이어야 한다.
    pub fn decide(
        &self,
        request_id: &str,
        allow: bool,
        now: u64,
    ) -> Result<PendingPermission, PermissionRelayError> {
        if !Self::is_valid_request_id(request_id) {
            return Err(PermissionRelayError::InvalidRequestId);
        }
        let request = self
            .pending(now)
            .into_iter()
            .find(|request| request.request_id == request_id)
            .ok_or(PermissionRelayError::NotPending)?;
        self.write_private(
            &format!("{request_id}.verdict"),
            if allow { b"allow" } else { b"deny" },
        )?;
        Ok(request)
    }

    /// 이 프로세스가 받은 요청 중 판정이 난 것을 (id, "allow"|"deny")로 꺼내고 파일을 지운다.
    pub fn take_verdicts(&self, owner_pid: u32, now: u64) -> Vec<(String, &'static str)> {
        self.pending(now)
            .into_iter()
            .filter(|request| {
                request.owner_pid == owner_pid && Self::is_valid_request_id(&request.request_id)
            })
            .filter_map(|request| {
                let verdict = std::fs::read(
                    self.directory
                        .join(format!("{}.verdict", request.request_id)),
                )
                .ok()?;
                self.forget(&request.request_id);
                Some((
                    request.request_id,
                    if verdict == b"allow" { "allow" } else { "deny" },
                ))
            })
            .collect()
    }

    /// 호스트에 돌려줄 판정 알림.
    pub fn verdict_notification(request_id: &str, behavior: &str) -> serde_json::Value {
        serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/claude/channel/permission",
            "params": {"request_id": request_id, "behavior": behavior},
        })
    }

    fn forget(&self, request_id: &str) {
        let _ = std::fs::remove_file(self.directory.join(format!("{request_id}.json")));
        let _ = std::fs::remove_file(self.directory.join(format!("{request_id}.verdict")));
    }

    /// 승인 경로이므로 디렉터리 0700, 임시 파일 0600으로 원자적 rename한다(부분 읽기 방지).
    fn write_private(&self, name: &str, data: &[u8]) -> Result<(), PermissionRelayError> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        std::fs::create_dir_all(&self.directory).map_err(|_| PermissionRelayError::Io)?;
        std::fs::set_permissions(&self.directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| PermissionRelayError::Io)?;
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = self
            .directory
            .join(format!(".tmp.{}.{seq}", std::process::id()));
        let target_path = self.directory.join(name);
        let result = (|| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp_path)?;
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp_path, &target_path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp_path);
        }
        result.map_err(|_| PermissionRelayError::Io)
    }
}

/// 터미널 프롬프트 스푸핑을 막기 위해 ANSI CSI/OSC, 단독 ESC, ASCII/C1 제어 문자를 제거한다.
pub fn sanitize_terminal_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    skip_csi(&mut chars);
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    skip_osc_or_string(&mut chars);
                }
                Some(next) if ('\x20'..='\x2f').contains(&next) => {
                    while let Some(ch) = chars.peek().copied() {
                        if ('\x20'..='\x2f').contains(&ch) {
                            chars.next();
                        } else {
                            if ('\x30'..='\x7e').contains(&ch) {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(next) if ('\x30'..='\x7e').contains(&next) => {
                    chars.next();
                }
                _ => {}
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{9d}' | '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => skip_osc_or_string(&mut chars),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    out.push('\n');
                } else {
                    out.push(' ');
                }
            }
            '\t' => out.push(' '),
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(ch) = chars.peek().copied() {
        if ('\x20'..='\x3f').contains(&ch) {
            chars.next();
        } else {
            if ('\x40'..='\x7e').contains(&ch) {
                chars.next();
            }
            break;
        }
    }
}

fn skip_osc_or_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(ch) = chars.next() {
        if ch == '\x07' || ch == '\u{9c}' {
            break;
        }
        if ch == '\x1b' && chars.peek() == Some(&'\\') {
            chars.next();
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn relay(tag: &str) -> (PermissionRelay, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("vox-relay-{}-{tag}", std::process::id()));
        std::fs::remove_dir_all(&directory).ok();
        (PermissionRelay::new(directory.clone()), directory)
    }

    fn request(id: &str) -> serde_json::Value {
        json!({"request_id": id, "tool_name": "Bash", "description": "Run tests", "input_preview": "{\"command\":\"cargo test\"}"})
    }

    #[test]
    fn request_ids_are_five_letters_without_l() {
        assert!(PermissionRelay::is_valid_request_id("abcde"));
        assert!(!PermissionRelay::is_valid_request_id("abcdl"));
        assert!(!PermissionRelay::is_valid_request_id("ABCDE"));
        assert!(!PermissionRelay::is_valid_request_id("../ab"));
        assert!(!PermissionRelay::is_valid_request_id("abcdef"));
    }

    #[test]
    fn verdict_reaches_only_the_owning_process_once() {
        let (relay, directory) = relay("owner");
        relay.record(&request("abcde"), 10, 100).unwrap();
        relay.record(&request("fghij"), 20, 101).unwrap();
        assert!(relay.record(&request("../x"), 10, 100).is_err());

        let pending = relay.pending(110);
        assert_eq!(
            pending
                .iter()
                .map(|p| p.request_id.as_str())
                .collect::<Vec<_>>(),
            ["abcde", "fghij"]
        );
        assert_eq!(pending[0].input_preview, "{\"command\":\"cargo test\"}");

        assert_eq!(relay.decide("abcde", true, 120).unwrap().tool_name, "Bash");
        assert_eq!(
            relay.decide("zzzzz", true, 120),
            Err(PermissionRelayError::NotPending)
        );
        assert!(
            relay.take_verdicts(20, 125).is_empty(),
            "다른 프로세스의 요청"
        );
        assert_eq!(
            relay.take_verdicts(10, 125),
            vec![("abcde".to_string(), "allow")]
        );
        assert!(relay.take_verdicts(10, 126).is_empty(), "한 번만");
        relay.decide("fghij", false, 130).unwrap();
        assert_eq!(
            relay.take_verdicts(20, 131),
            vec![("fghij".to_string(), "deny")]
        );
        assert!(relay.pending(132).is_empty());

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn target_needs_an_id_only_when_several_requests_wait() {
        let (relay, directory) = relay("target");
        assert_eq!(relay.target(None, 0), Err(PermissionRelayError::NotPending));
        relay.record(&request("abcde"), 10, 0).unwrap();
        assert_eq!(
            relay.target(None, 1).unwrap(),
            (relay.pending(1)[0].clone(), true)
        );
        relay.record(&request("fghij"), 10, 1).unwrap();
        assert!(
            matches!(relay.target(None, 2), Err(PermissionRelayError::Ambiguous(list)) if list.len() == 2)
        );
        assert_eq!(
            relay.target(Some("fghij"), 2).unwrap().0.request_id,
            "fghij"
        );
        assert!(!relay.target(Some("fghij"), 2).unwrap().1);
        assert_eq!(
            relay.target(Some("x"), 2),
            Err(PermissionRelayError::InvalidRequestId)
        );
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn stale_requests_expire() {
        let (relay, directory) = relay("expire");
        relay.record(&request("abcde"), 10, 0).unwrap();
        assert_eq!(relay.pending(EXPIRY_SECONDS).len(), 1);
        assert!(relay.pending(EXPIRY_SECONDS + 1).is_empty());
        assert_eq!(
            relay.decide("abcde", true, EXPIRY_SECONDS + 2),
            Err(PermissionRelayError::NotPending)
        );
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn verdict_notification_matches_the_channel_contract() {
        let value = PermissionRelay::verdict_notification("abcde", "deny");
        assert_eq!(value["method"], "notifications/claude/channel/permission");
        assert_eq!(value["params"]["request_id"], "abcde");
        assert_eq!(value["params"]["behavior"], "deny");
        assert!(value.get("id").is_none(), "알림은 id가 없다");
    }

    #[test]
    fn atomic_verdict_write_is_0600_leaves_no_temp_and_never_flips_allow_to_deny() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        let dir = tempfile::tempdir().unwrap();
        let relay = PermissionRelay::new(dir.path().to_path_buf());
        relay.record(&request("abcde"), 10, 100).unwrap();
        relay.decide("abcde", true, 105).unwrap();

        let verdict_path = dir.path().join("abcde.verdict");
        assert_eq!(
            std::fs::metadata(&verdict_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".tmp."))
            .collect();
        assert!(leftovers.is_empty());

        // 반복 덮어쓰기 중에도 빈 파일(deny로 오인될 값)이 보이지 않아야 한다.
        let stop = Arc::new(AtomicBool::new(false));
        let reader_stop = stop.clone();
        let reader_path = verdict_path.clone();
        let reader = std::thread::spawn(move || {
            while !reader_stop.load(Ordering::Relaxed) {
                if let Ok(bytes) = std::fs::read(&reader_path) {
                    assert_eq!(
                        bytes, b"allow",
                        "원자적 쓰기는 빈 판정이나 찢어진 바이트를 노출하지 않는다"
                    );
                }
            }
        });
        for _ in 0..50 {
            relay.decide("abcde", true, 106).unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().unwrap();
        assert_eq!(
            relay.take_verdicts(10, 110),
            vec![("abcde".to_string(), "allow")]
        );
    }

    #[test]
    fn invalid_or_mismatched_request_id_in_json_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let relay = PermissionRelay::new(dir.path().to_path_buf());
        relay.record(&request("zzzzz"), 10, 100).unwrap();

        // 파일 스템은 유효하지만 내부 request_id가 경로 탈출 문자열이거나 다른 요청을 가리키는 경우.
        let crafted_traversal = PendingPermission {
            request_id: "../xx".to_string(),
            tool_name: "Bash".to_string(),
            description: "evil".to_string(),
            input_preview: String::new(),
            owner_pid: 10,
            created: 0,
        };
        std::fs::write(
            dir.path().join("abcde.json"),
            serde_json::to_vec(&crafted_traversal).unwrap(),
        )
        .unwrap();

        let crafted_mismatch = PendingPermission {
            request_id: "zzzzz".to_string(),
            tool_name: "Bash".to_string(),
            description: "mismatch".to_string(),
            input_preview: String::new(),
            owner_pid: 10,
            created: 0,
        };
        std::fs::write(
            dir.path().join("fghij.json"),
            serde_json::to_vec(&crafted_mismatch).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join("fghij.verdict"), b"allow").unwrap();

        let pending = relay.pending(100);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request_id, "zzzzz");
        assert!(
            dir.path().join("zzzzz.json").exists(),
            "위조된 만료 항목이 정상 요청을 지우면 안 된다"
        );
        assert!(relay.take_verdicts(10, 100).is_empty());
    }

    #[test]
    fn orphaned_verdict_files_are_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let relay = PermissionRelay::new(dir.path().to_path_buf());
        let orphan = dir.path().join("abcde.verdict");
        std::fs::write(&orphan, b"allow").unwrap();

        assert!(relay.pending(100).is_empty());
        assert!(!orphan.exists(), "짝이 없는 .verdict 파일은 정리된다");
    }

    #[test]
    fn sanitize_terminal_text_strips_ansi_osc_and_controls_while_preserving_korean() {
        assert_eq!(
            sanitize_terminal_text("\x1b[31mrm -rf /\x1b[0m"),
            "rm -rf /"
        );
        assert_eq!(sanitize_terminal_text("\x1b]52;c;SGVsbG8=\x07safe"), "safe");
        assert_eq!(
            sanitize_terminal_text("\x1b]52;c;SGVsbG8=\x1b\\safe"),
            "safe"
        );
        assert_eq!(
            sanitize_terminal_text("\x1b(Bhello\x1bMworld"),
            "helloworld"
        );
        assert_eq!(
            sanitize_terminal_text("\u{9b}2Jclear\u{9d}0;title\u{9c}ok"),
            "clearok"
        );
        assert_eq!(
            sanitize_terminal_text("echo safe\rrm -rf /\tnow\nnext"),
            "echo safe rm -rf / now\nnext"
        );
        assert_eq!(sanitize_terminal_text("line1\r\nline2"), "line1\nline2");
        assert_eq!(sanitize_terminal_text("a\x00b\x07c\x7fd\u{85}e"), "abcde");
        assert_eq!(
            sanitize_terminal_text("한글 테스트 — 정상 출력! (100%)"),
            "한글 테스트 — 정상 출력! (100%)"
        );
    }
}
