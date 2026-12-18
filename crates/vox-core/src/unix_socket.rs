// Unix 도메인 소켓 서버/클라이언트 — SpeechRequest를 길이-프리픽스 프레임으로 전송한다
use crate::daemon_control::{Control, DaemonReply, Inbound};
use crate::mode_policy::SpeechSuppression;
use crate::speech_request::SpeechRequest;
use std::io;
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum UnixSocketError {
    PathTooLong,
    UnsafeExistingPath,
    PayloadTooLarge,
    InvalidFrame,
    Rejected,
    Disconnected,
    SystemCall(String, i32),
}

pub struct UnixSocketServer {
    socket_url: PathBuf,
    file_descriptor: RawFd,
    closed: AtomicBool,
}

impl UnixSocketServer {
    pub const MAXIMUM_PAYLOAD_BYTES: usize = 16 * 1024;

    pub fn new(socket_url: PathBuf) -> Result<Self, UnixSocketError> {
        use std::os::unix::fs::PermissionsExt;

        let directory = socket_url
            .parent()
            .expect("socket url must have a parent directory");
        std::fs::create_dir_all(directory).map_err(|e| {
            UnixSocketError::SystemCall("mkdir".to_string(), e.raw_os_error().unwrap_or(-1))
        })?;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).map_err(
            |e| {
                UnixSocketError::SystemCall(
                    "chmod(dir)".to_string(),
                    e.raw_os_error().unwrap_or(-1),
                )
            },
        )?;
        Self::remove_stale_socket_if_safe(&socket_url)?;

        // SAFETY: `AF_UNIX`/`SOCK_STREAM` is a well-defined libc call; the returned fd is
        // checked for `-1` immediately below before any further use.
        let descriptor = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if descriptor < 0 {
            return Err(UnixSocketError::SystemCall(
                "socket".to_string(),
                Self::errno(),
            ));
        }

        let mut bound = false;
        let result = (|| -> Result<(), UnixSocketError> {
            Self::configure(descriptor)?;
            let address = Self::address_for(&socket_url)?;
            // SAFETY: `address` is a fully-initialized `sockaddr_un` whose size matches the
            // length passed to `bind`; `descriptor` is the socket just created above.
            let bind_result = unsafe {
                libc::bind(
                    descriptor,
                    &address as *const libc::sockaddr_un as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_un>() as u32,
                )
            };
            if bind_result != 0 {
                return Err(UnixSocketError::SystemCall(
                    "bind".to_string(),
                    Self::errno(),
                ));
            }
            bound = true;
            let path_cstr = Self::path_cstring(&socket_url)?;
            // SAFETY: `path_cstr` is a valid null-terminated C string for the lifetime of this call.
            if unsafe { libc::chmod(path_cstr.as_ptr(), 0o600) } != 0 {
                return Err(UnixSocketError::SystemCall(
                    "chmod".to_string(),
                    Self::errno(),
                ));
            }
            // SAFETY: `descriptor` is a valid, bound socket fd.
            if unsafe { libc::listen(descriptor, 8) } != 0 {
                return Err(UnixSocketError::SystemCall(
                    "listen".to_string(),
                    Self::errno(),
                ));
            }
            // SAFETY: `descriptor` is a valid socket fd; F_GETFL/F_SETFL are well-defined fcntl ops.
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags < 0
                || unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK) } != 0
            {
                return Err(UnixSocketError::SystemCall(
                    "fcntl(O_NONBLOCK)".to_string(),
                    Self::errno(),
                ));
            }
            Ok(())
        })();

        if let Err(error) = result {
            // SAFETY: `descriptor` was just opened above and not yet handed to anything else.
            unsafe { libc::close(descriptor) };
            if bound {
                Self::unlink(&socket_url);
            }
            return Err(error);
        }

        Ok(UnixSocketServer {
            socket_url,
            file_descriptor: descriptor,
            closed: AtomicBool::new(false),
        })
    }

    pub fn accept(&self) -> Result<crate::daemon_control::Inbound, UnixSocketError> {
        self.accept_one(None)?.ok_or(UnixSocketError::InvalidFrame)
    }

    pub(crate) fn dispatch(
        &self,
        handler: &mut dyn FnMut(Inbound) -> DaemonReply,
    ) -> Result<(), UnixSocketError> {
        self.accept_one(Some(handler)).map(|_| ())
    }

    pub fn request_close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // SAFETY: `self.file_descriptor` is valid for the lifetime of `self`;
        // shutdown on a listening socket is safe to call from another thread.
        unsafe { libc::shutdown(self.file_descriptor, libc::SHUT_RDWR) };
    }

    fn accept_one(
        &self,
        handler: Option<&mut dyn FnMut(Inbound) -> DaemonReply>,
    ) -> Result<Option<Inbound>, UnixSocketError> {
        let descriptor = loop {
            // SAFETY: `self.file_descriptor` is a valid, non-blocking listening socket.
            let descriptor = unsafe {
                libc::accept(
                    self.file_descriptor,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if descriptor >= 0 {
                break descriptor;
            }
            let errno = Self::errno();
            if errno == libc::EINTR {
                continue;
            }
            if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
                if self.closed.load(Ordering::SeqCst) {
                    return Err(UnixSocketError::Disconnected);
                }
                let mut event = libc::pollfd {
                    fd: self.file_descriptor,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: `event` is a valid, single-element pollfd array on the stack.
                let result = unsafe { libc::poll(&mut event, 1, 100) };
                if result < 0 && Self::errno() != libc::EINTR {
                    return Err(UnixSocketError::SystemCall(
                        "poll".to_string(),
                        Self::errno(),
                    ));
                }
                continue;
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err(UnixSocketError::Disconnected);
            }
            return Err(UnixSocketError::SystemCall("accept".to_string(), errno));
        };

        let outcome = Self::handle_accepted(descriptor, handler);
        // SAFETY: `descriptor` came from the `accept` call above and is closed exactly once here.
        unsafe { libc::close(descriptor) };
        outcome
    }

    fn handle_accepted(
        descriptor: RawFd,
        handler: Option<&mut dyn FnMut(Inbound) -> DaemonReply>,
    ) -> Result<Option<Inbound>, UnixSocketError> {
        let result = (|| {
            // SAFETY: `descriptor` is the freshly accepted connection fd; F_GETFL/F_SETFL are
            // well-defined fcntl ops that only touch this fd's flags.
            let accepted_flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if accepted_flags < 0
                || unsafe {
                    libc::fcntl(
                        descriptor,
                        libc::F_SETFL,
                        accepted_flags & !libc::O_NONBLOCK,
                    )
                } != 0
            {
                return Err(UnixSocketError::SystemCall(
                    "fcntl(blocking)".to_string(),
                    Self::errno(),
                ));
            }
            // 연결 직후 닫힌 클라이언트에는 setsockopt가 EINVAL을 낸다 — 그 클라이언트만의 실패다.
            Self::configure(descriptor)?;
            let header = Self::read_exactly(4, descriptor)?;
            let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
            if length > Self::MAXIMUM_PAYLOAD_BYTES {
                let _ = Self::write_all(&[0x15], descriptor);
                return Err(UnixSocketError::PayloadTooLarge);
            }
            let payload = Self::read_exactly(length, descriptor)?;
            let inbound = Self::decode_inbound(&payload).ok_or(UnixSocketError::InvalidFrame)?;
            let detailed = matches!(
                inbound,
                Inbound::SpeechWithResult(_) | Inbound::Control(Control::ReplaySession { .. })
            );
            match handler {
                Some(handle) if detailed => {
                    Self::write_all(&[handle(inbound).to_byte()], descriptor)?;
                    Ok(None)
                }
                Some(handle) => {
                    Self::write_all(&[DaemonReply::Received.to_byte()], descriptor)?;
                    handle(inbound);
                    Ok(None)
                }
                None => {
                    Self::write_all(&[DaemonReply::Received.to_byte()], descriptor)?;
                    Ok(Some(inbound))
                }
            }
        })();

        match result {
            Ok(inbound) => Ok(inbound),
            Err(UnixSocketError::PayloadTooLarge) => Err(UnixSocketError::PayloadTooLarge),
            Err(_) => {
                // 클라이언트별 실패(EOF, 읽기 타임아웃, 잘못된 JSON)가 리스너 자체의 죽음처럼 보이면 안 된다.
                let _ = Self::write_all(&[0x15], descriptor);
                Err(UnixSocketError::InvalidFrame)
            }
        }
    }

    /// `control` 키가 있으면 제어 명령, 없으면 발화로 읽는다.
    fn decode_inbound(payload: &[u8]) -> Option<crate::daemon_control::Inbound> {
        let value: serde_json::Value = serde_json::from_slice(payload).ok()?;
        let Some(control) = value.get("control") else {
            let request = Self::decode_speech_request(&value)?;
            return Some(if value["wantResult"] == true {
                Inbound::SpeechWithResult(request)
            } else {
                Inbound::Speech(request)
            });
        };
        let control = match control.as_str()? {
            "skip" => Control::Skip,
            "skipAll" => Control::SkipAll,
            "skipSession" => Control::SkipSession(value.get("session")?.as_str()?.to_string()),
            kind @ ("replay" | "replaySession") => {
                let count = value.get("count")?.as_u64()?;
                if !(1..=Control::MAXIMUM_REPLAY as u64).contains(&count) {
                    return None;
                }
                if kind == "replaySession" {
                    let session = value.get("session")?.as_str()?.trim();
                    if session.is_empty() {
                        return None;
                    }
                    Control::ReplaySession {
                        session: session.to_string(),
                        count: count as u8,
                    }
                } else {
                    Control::Replay(count as u8)
                }
            }
            _ => return None,
        };
        Some(Inbound::Control(control))
    }

    fn encode_control(control: &Control) -> Vec<u8> {
        let value = match control {
            Control::Skip => serde_json::json!({"control": "skip"}),
            Control::SkipAll => serde_json::json!({"control": "skipAll"}),
            Control::SkipSession(session) => {
                serde_json::json!({"control": "skipSession", "session": session})
            }
            Control::Replay(count) => serde_json::json!({"control": "replay", "count": count}),
            Control::ReplaySession { session, count } => {
                serde_json::json!({"control": "replaySession", "session": session, "count": count})
            }
        };
        serde_json::to_vec(&value).expect("control always serializes")
    }

    fn decode_speech_request(value: &serde_json::Value) -> Option<SpeechRequest> {
        let envelope = value.get("envelope")?;
        let envelope = crate::speech_envelope::SpeechEnvelope {
            v: envelope.get("v")?.as_i64()?,
            text: envelope.get("text")?.as_str()?.to_string(),
            voice: envelope.get("voice")?.as_str()?.to_string(),
            speed: envelope.get("speed")?.as_f64()?,
            volume: envelope.get("volume")?.as_f64()?,
        };
        let priority = match value.get("priority") {
            None => crate::speech_request::SpeechPriority::Main,
            Some(v) => match v.as_str()? {
                "main" => crate::speech_request::SpeechPriority::Main,
                "subagent" => crate::speech_request::SpeechPriority::Subagent,
                _ => return None,
            },
        };
        let lane = match value.get("lane").and_then(|v| v.as_str()) {
            Some("work") => crate::speech_lane::SpeechLane::Work,
            _ => crate::speech_lane::SpeechLane::Companion,
        };
        let emotion = value
            .get("emotion")
            .and_then(|v| v.as_str())
            .and_then(crate::speech_emotion::SpeechEmotion::from_str_value)
            .unwrap_or(crate::speech_emotion::SpeechEmotion::Neutral);
        let tone = match value.get("tone") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) => {
                let raw = v.as_str()?;
                crate::speech_envelope::validate_tone(raw).ok()?;
                let trimmed = raw.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
        };
        let agent_type = value
            .get("agentType")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let decision = value
            .get("decision")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cue = value
            .get("cue")
            .and_then(|v| v.as_str())
            .and_then(crate::earcon::Earcon::from_str_value);
        let session = value
            .get("session")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let request = SpeechRequest {
            envelope,
            priority,
            lane,
            emotion,
            tone,
            agent_type,
            decision,
            cue,
            replayed: false,
            session,
        };
        if request.is_cue_only() {
            let mut probe = request.envelope.clone();
            probe.text = ".".to_string();
            probe.validate().ok()?;
        } else {
            request.envelope.validate().ok()?;
        }
        Some(request)
    }

    fn encode_speech_request(request: &SpeechRequest) -> Vec<u8> {
        serde_json::to_vec(&Self::speech_request_value(request))
            .expect("speech request always serializes")
    }

    fn speech_request_value(request: &SpeechRequest) -> serde_json::Value {
        serde_json::json!({
            "envelope": {
                "v": request.envelope.v,
                "text": request.envelope.text,
                "voice": request.envelope.voice,
                "speed": request.envelope.speed,
                "volume": request.envelope.volume,
            },
            "priority": request.priority.as_str(),
            "lane": match request.lane {
                crate::speech_lane::SpeechLane::Companion => "companion",
                crate::speech_lane::SpeechLane::Work => "work",
            },
            "emotion": request.emotion.as_str(),
            "tone": request.tone,
            "agentType": request.agent_type,
            "decision": request.decision,
            "cue": request.cue.map(|cue| cue.as_str()),
            "session": request.session,
        })
    }

    fn remove_stale_socket_if_safe(url: &Path) -> Result<(), UnixSocketError> {
        let path_cstr = Self::path_cstring(url)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `path_cstr` is valid for this call; `info` is a stack-local out-param.
        if unsafe { libc::lstat(path_cstr.as_ptr(), &mut info) } != 0 {
            let errno = Self::errno();
            if errno == libc::ENOENT {
                return Ok(());
            }
            return Err(UnixSocketError::SystemCall("lstat".to_string(), errno));
        }
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if (info.st_mode & libc::S_IFMT) != libc::S_IFSOCK || info.st_uid != euid {
            return Err(UnixSocketError::UnsafeExistingPath);
        }
        // SAFETY: `path_cstr` is valid for this call.
        if unsafe { libc::unlink(path_cstr.as_ptr()) } != 0 {
            return Err(UnixSocketError::SystemCall(
                "unlink".to_string(),
                Self::errno(),
            ));
        }
        Ok(())
    }

    fn address_for(path: &Path) -> Result<libc::sockaddr_un, UnixSocketError> {
        let path_cstr = Self::path_cstring(path)?;
        let bytes = path_cstr.as_bytes_with_nul();
        // SAFETY: zero-initializing a C struct of POD fields is always valid.
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        if bytes.len() > address.sun_path.len() {
            return Err(UnixSocketError::PathTooLong);
        }
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (dest, src) in address.sun_path.iter_mut().zip(bytes.iter()) {
            *dest = *src as libc::c_char;
        }
        Ok(address)
    }

    fn configure(descriptor: RawFd) -> Result<(), UnixSocketError> {
        let mut no_signal: i32 = 1;
        // SAFETY: `descriptor` is a valid socket fd; `no_signal` and `timeout` are
        // stack-local values whose address and size match the option being set.
        if unsafe {
            libc::setsockopt(
                descriptor,
                libc::SOL_SOCKET,
                libc::SO_NOSIGPIPE,
                &mut no_signal as *mut _ as *mut libc::c_void,
                std::mem::size_of::<i32>() as u32,
            )
        } != 0
        {
            return Err(UnixSocketError::SystemCall(
                "setsockopt(SO_NOSIGPIPE)".to_string(),
                Self::errno(),
            ));
        }
        let mut timeout = libc::timeval {
            tv_sec: 0,
            tv_usec: 150_000,
        };
        for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
            // SAFETY: same as above — `timeout` is a valid, correctly-sized stack value.
            if unsafe {
                libc::setsockopt(
                    descriptor,
                    libc::SOL_SOCKET,
                    option,
                    &mut timeout as *mut _ as *mut libc::c_void,
                    std::mem::size_of::<libc::timeval>() as u32,
                )
            } != 0
            {
                return Err(UnixSocketError::SystemCall(
                    "setsockopt(timeout)".to_string(),
                    Self::errno(),
                ));
            }
        }
        Ok(())
    }

    fn set_receive_timeout(
        descriptor: RawFd,
        seconds: i64,
        microseconds: i32,
    ) -> Result<(), UnixSocketError> {
        let mut timeout = libc::timeval {
            tv_sec: seconds,
            tv_usec: microseconds,
        };
        // SAFETY: `descriptor` is a valid socket fd; `timeout` is a valid, correctly-sized
        // stack value matching the option being set.
        if unsafe {
            libc::setsockopt(
                descriptor,
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                &mut timeout as *mut _ as *mut libc::c_void,
                std::mem::size_of::<libc::timeval>() as u32,
            )
        } != 0
        {
            return Err(UnixSocketError::SystemCall(
                "setsockopt(timeout)".to_string(),
                Self::errno(),
            ));
        }
        Ok(())
    }

    fn read_exactly(count: usize, descriptor: RawFd) -> Result<Vec<u8>, UnixSocketError> {
        let mut data = vec![0u8; count];
        let mut offset = 0;
        while offset < count {
            // SAFETY: `data[offset..]` is a valid, correctly-sized buffer for `read`.
            let result = unsafe {
                libc::read(
                    descriptor,
                    data[offset..].as_mut_ptr() as *mut libc::c_void,
                    count - offset,
                )
            };
            if result > 0 {
                offset += result as usize;
            } else if result == 0 {
                return Err(UnixSocketError::Disconnected);
            } else if Self::errno() != libc::EINTR {
                return Err(UnixSocketError::SystemCall(
                    "read".to_string(),
                    Self::errno(),
                ));
            }
        }
        Ok(data)
    }

    fn write_all(data: &[u8], descriptor: RawFd) -> Result<(), UnixSocketError> {
        let mut offset = 0;
        while offset < data.len() {
            // SAFETY: `data[offset..]` is a valid, correctly-sized buffer for `write`.
            let result = unsafe {
                libc::write(
                    descriptor,
                    data[offset..].as_ptr() as *const libc::c_void,
                    data.len() - offset,
                )
            };
            if result > 0 {
                offset += result as usize;
            } else if result == 0 {
                return Err(UnixSocketError::Disconnected);
            } else if Self::errno() != libc::EINTR {
                return Err(UnixSocketError::SystemCall(
                    "write".to_string(),
                    Self::errno(),
                ));
            }
        }
        Ok(())
    }

    fn unlink(url: &Path) {
        if let Ok(path_cstr) = Self::path_cstring(url) {
            // SAFETY: `path_cstr` is valid for this call; failure is intentionally ignored
            // (best-effort cleanup matching the Swift `deinit`).
            unsafe { libc::unlink(path_cstr.as_ptr()) };
        }
    }

    fn path_cstring(path: &Path) -> Result<std::ffi::CString, UnixSocketError> {
        std::ffi::CString::new(
            path.as_os_str()
                .to_str()
                .ok_or(UnixSocketError::PathTooLong)?
                .as_bytes(),
        )
        .map_err(|_| UnixSocketError::PathTooLong)
    }

    fn errno() -> i32 {
        io::Error::last_os_error().raw_os_error().unwrap_or(-1)
    }
}

impl Drop for UnixSocketServer {
    fn drop(&mut self) {
        // SAFETY: `self.file_descriptor` is owned by this server and not yet closed.
        unsafe { libc::close(self.file_descriptor) };
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if let Ok(path_cstr) = Self::path_cstring(&self.socket_url) {
            // SAFETY: `path_cstr`/`info` are valid for this call.
            let lstat_ok = unsafe { libc::lstat(path_cstr.as_ptr(), &mut info) } == 0;
            // SAFETY: `geteuid` cannot fail.
            if lstat_ok
                && (info.st_mode & libc::S_IFMT) == libc::S_IFSOCK
                && info.st_uid == unsafe { libc::geteuid() }
            {
                Self::unlink(&self.socket_url);
            }
        }
    }
}

// SAFETY: `UnixSocketServer` only exposes `&self` methods that serialize access to the
// socket fd through blocking syscalls and an atomic `closed` flag — matching the Swift
// original's `@unchecked Sendable` with an `NSLock`-guarded `closed` field.
unsafe impl Send for UnixSocketServer {}
unsafe impl Sync for UnixSocketServer {}

pub struct UnixSocketClient {
    socket_url: PathBuf,
}

impl DaemonReply {
    // 0x06은 구버전 데몬의 접수 확인이며, 0x30..=0x3a는 다시 듣기 개수다.
    fn to_byte(self) -> u8 {
        use SpeechSuppression::*;
        match self {
            Self::Received => 0x06,
            Self::Queued => 0x20,
            Self::Suppressed(Muted) => 0x21,
            Self::Suppressed(SessionMuted) => 0x22,
            Self::Suppressed(CompanionDisabled) => 0x23,
            Self::Suppressed(Mode) => 0x24,
            Self::Suppressed(Invalid) => 0x25,
            Self::Suppressed(DaemonStopping) => 0x26,
            Self::Duplicate => 0x27,
            Self::QueueFull => 0x28,
            Self::Replayed(count) => 0x30 + count,
        }
    }

    fn from_byte(byte: u8) -> Result<Self, UnixSocketError> {
        use SpeechSuppression::*;
        match byte {
            0x06 => Ok(Self::Received),
            0x20 => Ok(Self::Queued),
            0x21 => Ok(Self::Suppressed(Muted)),
            0x22 => Ok(Self::Suppressed(SessionMuted)),
            0x23 => Ok(Self::Suppressed(CompanionDisabled)),
            0x24 => Ok(Self::Suppressed(Mode)),
            0x25 => Ok(Self::Suppressed(Invalid)),
            0x26 => Ok(Self::Suppressed(DaemonStopping)),
            0x27 => Ok(Self::Duplicate),
            0x28 => Ok(Self::QueueFull),
            0x30..=0x3a => Ok(Self::Replayed(byte - 0x30)),
            _ => Err(UnixSocketError::Rejected),
        }
    }
}

impl crate::mcp_speak_tool::SpeechSink for UnixSocketClient {
    type Error = UnixSocketError;
    fn submit(&self, request: SpeechRequest) -> Result<DaemonReply, Self::Error> {
        let mut payload = UnixSocketServer::speech_request_value(&request);
        payload["wantResult"] = true.into();
        let bytes = serde_json::to_vec(&payload).expect("speech request always serializes");
        Self::submit_once(&bytes, &self.socket_url)
    }

    fn replay(&self, session: &str, count: u8) -> Result<DaemonReply, Self::Error> {
        let control = Control::ReplaySession {
            session: session.to_string(),
            count,
        };
        Self::submit_once(
            &UnixSocketServer::encode_control(&control),
            &self.socket_url,
        )
    }
}

impl UnixSocketClient {
    pub fn new(socket_url: PathBuf) -> Self {
        UnixSocketClient { socket_url }
    }

    /// 프레임 없이 데몬이 듣고 있는지만 본다. 쓰기만 닫고 데몬의 NAK(또는 EOF)를 기다려,
    /// 연결 직후 닫힌 클라이언트를 버티지 못하는 구버전 데몬도 멈추지 않게 한다.
    pub fn is_reachable(&self) -> bool {
        use std::io::Read;
        let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&self.socket_url) else {
            return false;
        };
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        loop {
            match stream.read(&mut [0u8; 1]) {
                Ok(_) => return true,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return false
                }
                Err(_) => return false,
            }
        }
    }

    /// 데몬이 모델을 올리고 소켓을 열기까지 1초 안팎 걸린다. 그동안 짧게 되풀이해 확인한다.
    pub fn wait_until_reachable(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.is_reachable() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// 설치·시작·재시작 뒤 데몬이 응답하길 기다리는 상한.
    pub const STARTUP_WAIT: Duration = Duration::from_secs(10);

    pub fn submit(&self, request: &SpeechRequest) -> Result<(), UnixSocketError> {
        self.send_payload(&UnixSocketServer::encode_speech_request(request))
    }

    pub fn send_control(
        &self,
        control: &crate::daemon_control::Control,
    ) -> Result<(), UnixSocketError> {
        self.send_payload(&UnixSocketServer::encode_control(control))
    }

    fn send_payload(&self, payload: &[u8]) -> Result<(), UnixSocketError> {
        let mut last_error = UnixSocketError::Disconnected;
        for attempt in 0..2 {
            match Self::submit_once(payload, &self.socket_url) {
                Ok(_) => return Ok(()),
                Err(
                    error @ (UnixSocketError::Rejected
                    | UnixSocketError::PathTooLong
                    | UnixSocketError::PayloadTooLarge),
                ) => return Err(error),
                Err(error) => {
                    last_error = error;
                    if attempt == 0 {
                        std::thread::sleep(Duration::from_micros(20_000));
                    }
                }
            }
        }
        Err(last_error)
    }

    fn submit_once(payload: &[u8], url: &Path) -> Result<DaemonReply, UnixSocketError> {
        if payload.len() > UnixSocketServer::MAXIMUM_PAYLOAD_BYTES {
            return Err(UnixSocketError::PayloadTooLarge);
        }
        // SAFETY: see UnixSocketServer::new — same well-defined libc socket() call.
        let descriptor = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if descriptor < 0 {
            return Err(UnixSocketError::SystemCall(
                "socket".to_string(),
                UnixSocketServer::errno(),
            ));
        }
        let result = (|| -> Result<DaemonReply, UnixSocketError> {
            UnixSocketServer::configure(descriptor)?;
            let address = UnixSocketServer::address_for(url)?;
            // SAFETY: `address` is a fully-initialized `sockaddr_un`; `descriptor` is the
            // socket just created above.
            let connect_result = unsafe {
                libc::connect(
                    descriptor,
                    &address as *const libc::sockaddr_un as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_un>() as u32,
                )
            };
            if connect_result != 0 {
                return Err(UnixSocketError::SystemCall(
                    "connect".to_string(),
                    UnixSocketServer::errno(),
                ));
            }

            let header = (payload.len() as u32).to_be_bytes();
            UnixSocketServer::write_all(&header, descriptor)?;
            UnixSocketServer::write_all(payload, descriptor)?;
            // 서버가 부하로 느려도 ACK를 기다린다. 짧게 끊고 재시도하면 같은 발화가 두 번
            // 들어갈 수 있다 — 150ms의 쓰기 타임아웃보다 길게 수신만 다시 설정한다.
            UnixSocketServer::set_receive_timeout(descriptor, 2, 0)?;
            let acknowledgement = UnixSocketServer::read_exactly(1, descriptor)?;
            DaemonReply::from_byte(acknowledgement[0])
        })();
        // SAFETY: `descriptor` was opened in this function and not shared elsewhere.
        unsafe { libc::close(descriptor) };
        result
    }
}

/// 리슨 소켓은 건강한데 프레임 단위로만 실패하는 클라이언트 오류.
pub fn is_recoverable_accept_error(error: &UnixSocketError) -> bool {
    matches!(
        error,
        UnixSocketError::InvalidFrame
            | UnixSocketError::PayloadTooLarge
            | UnixSocketError::Rejected
    )
}

#[derive(Debug, PartialEq)]
pub enum DirectSpeechCommandError {
    Envelope(crate::speech_envelope::EnvelopeError),
    Socket(UnixSocketError),
}

pub struct DirectSpeechCommand;

impl DirectSpeechCommand {
    pub fn submit(
        text: &str,
        voice: &str,
        speed: f64,
        volume: f64,
        priority: crate::speech_request::SpeechPriority,
        home: &Path,
    ) -> Result<(), DirectSpeechCommandError> {
        let envelope = crate::speech_envelope::SpeechEnvelope {
            v: 1,
            text: text.to_string(),
            voice: voice.to_string(),
            speed,
            volume,
        };
        envelope
            .validate()
            .map_err(DirectSpeechCommandError::Envelope)?;
        let request = SpeechRequest {
            envelope,
            priority,
            lane: crate::speech_lane::SpeechLane::Companion,
            emotion: crate::speech_emotion::SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };
        let socket_url = crate::paths::VoxPaths::for_home(home).socket_url;
        UnixSocketClient::new(socket_url)
            .submit(&request)
            .map_err(DirectSpeechCommandError::Socket)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech_emotion::SpeechEmotion;
    use crate::speech_envelope::SpeechEnvelope;
    use crate::speech_lane::SpeechLane;
    use crate::speech_request::SpeechPriority;
    use std::fs;

    fn temporary_directory() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = PathBuf::from("/tmp").join(format!("cs-{nanos}-{counter}"));
        fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn wait_until_reachable_waits_for_a_daemon_that_opens_its_socket_late() {
        let socket = temporary_directory().join("late.sock");
        let path = socket.clone();
        let opener = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            let _ = listener.accept();
        });
        assert!(UnixSocketClient::new(socket.clone()).wait_until_reachable(Duration::from_secs(3)));
        let _ = opener.join();
        fs::remove_dir_all(socket.parent().unwrap()).ok();
    }

    #[test]
    fn wait_until_reachable_gives_up_after_the_timeout() {
        let socket = temporary_directory().join("never.sock");
        let started = std::time::Instant::now();
        assert!(
            !UnixSocketClient::new(socket.clone()).wait_until_reachable(Duration::from_millis(300))
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        fs::remove_dir_all(socket.parent().unwrap()).ok();
    }

    fn permissions(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn socket_round_trip_uses_user_only_permissions() {
        let directory = temporary_directory();
        let socket_url = directory.join("cache/vox.sock");
        let server = std::sync::Arc::new(UnixSocketServer::new(socket_url.clone()).unwrap());
        let client = UnixSocketClient::new(socket_url.clone());
        let envelope = SpeechEnvelope {
            v: 1,
            text: "완료".to_string(),
            voice: "F1".to_string(),
            speed: 0.93,
            volume: 0.6,
        };
        let fixture = SpeechRequest {
            envelope,
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };

        let server_clone = server.clone();
        let received = std::thread::spawn(move || server_clone.accept());
        client.submit(&fixture).unwrap();

        assert_eq!(
            received.join().unwrap().unwrap(),
            crate::daemon_control::Inbound::Speech(fixture)
        );
        assert_eq!(permissions(&socket_url), 0o600);
        assert_eq!(permissions(socket_url.parent().unwrap()), 0o700);

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn oversized_payload_is_rejected_before_connect() {
        let client = UnixSocketClient::new(PathBuf::from("/tmp/vox-missing.sock"));
        let request = SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: "x".repeat(20_000),
                voice: "F1".to_string(),
                speed: 1.0,
                volume: 1.0,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };

        let result = client.submit(&request);
        assert_eq!(result, Err(UnixSocketError::PayloadTooLarge));
    }

    #[test]
    fn refuses_to_unlink_an_existing_regular_file() {
        let directory = temporary_directory();
        let socket_url = directory.join("vox.sock");
        fs::write(&socket_url, "owned data").unwrap();

        let result = UnixSocketServer::new(socket_url.clone());
        assert_eq!(result.err(), Some(UnixSocketError::UnsafeExistingPath));
        assert_eq!(fs::read_to_string(&socket_url).unwrap(), "owned data");

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn unavailable_socket_fails_within_bounded_retry() {
        let directory = temporary_directory();
        let client = UnixSocketClient::new(directory.join("missing.sock"));
        let request = SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: "x".to_string(),
                voice: "F1".to_string(),
                speed: 1.0,
                volume: 1.0,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };
        let start = std::time::Instant::now();

        let result = client.submit(&request);
        assert!(result.is_err());
        assert!(start.elapsed() < Duration::from_secs(1));

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn closing_server_unblocks_accept() {
        let directory = temporary_directory();
        let server =
            std::sync::Arc::new(UnixSocketServer::new(directory.join("vox.sock")).unwrap());

        let server_clone = server.clone();
        let stopped = std::thread::spawn(move || server_clone.accept().is_err());
        std::thread::sleep(Duration::from_millis(20));
        server.request_close();

        assert!(stopped.join().unwrap());

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn frame_less_client_is_recoverable() {
        for stall_open in [false, true] {
            let directory = temporary_directory();
            let socket_url = directory.join("vox.sock");
            let server = UnixSocketServer::new(socket_url.clone()).unwrap();

            // SAFETY: standard libc socket creation, checked immediately below.
            let descriptor = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
            assert!(descriptor >= 0);
            let address = UnixSocketServer::address_for(&socket_url).unwrap();
            // SAFETY: `address` is fully initialized; `descriptor` was just created.
            let connected = unsafe {
                libc::connect(
                    descriptor,
                    &address as *const libc::sockaddr_un as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_un>() as u32,
                )
            };
            assert_eq!(connected, 0);
            if !stall_open {
                // SAFETY: `descriptor` is a valid, connected socket fd.
                unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
            }

            let result = server.accept();
            assert!(result.is_err());
            assert!(is_recoverable_accept_error(&result.unwrap_err()));

            // SAFETY: `descriptor` is owned by this test and not shared elsewhere.
            unsafe { libc::close(descriptor) };
            fs::remove_dir_all(&directory).ok();
        }
    }

    #[test]
    fn client_that_closes_before_accept_is_recoverable() {
        let directory = temporary_directory();
        let socket_url = directory.join("vox.sock");
        let server = UnixSocketServer::new(socket_url.clone()).unwrap();
        drop(std::os::unix::net::UnixStream::connect(&socket_url).unwrap());

        let error = server.accept().unwrap_err();
        assert!(is_recoverable_accept_error(&error), "{error:?}");
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn reachability_probe_sees_a_listener_without_sending_a_frame() {
        let directory = temporary_directory();
        let socket_url = directory.join("vox.sock");
        let client = UnixSocketClient::new(socket_url.clone());
        assert!(!client.is_reachable());

        let server = std::sync::Arc::new(UnixSocketServer::new(socket_url).unwrap());
        let accepting = server.clone();
        let accepted = std::thread::spawn(move || accepting.accept());
        assert!(client.is_reachable());
        assert!(is_recoverable_accept_error(
            &accepted.join().unwrap().unwrap_err()
        ));
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn valid_fields_submit_exactly_once() {
        let directory = temporary_directory();
        let home = directory.join("home");
        fs::create_dir_all(&home).unwrap();
        let socket_url = crate::paths::VoxPaths::for_home(&home).socket_url;
        let server = std::sync::Arc::new(UnixSocketServer::new(socket_url).unwrap());

        let server_clone = server.clone();
        let received = std::thread::spawn(move || server_clone.accept());
        DirectSpeechCommand::submit("직접 발화", "M1", 1.1, 0.7, SpeechPriority::Main, &home)
            .unwrap();

        let crate::daemon_control::Inbound::Speech(request) = received.join().unwrap().unwrap()
        else {
            panic!("발화가 아님")
        };
        assert_eq!(
            request.envelope,
            SpeechEnvelope {
                v: 1,
                text: "직접 발화".to_string(),
                voice: "M1".to_string(),
                speed: 1.1,
                volume: 0.7
            }
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn invalid_fields_fail_before_socket_access() {
        let directory = temporary_directory();
        let home = directory.join("home");
        fs::create_dir_all(&home).unwrap();

        let result = DirectSpeechCommand::submit("x", "BAD", 1.0, 1.0, SpeechPriority::Main, &home);
        assert_eq!(
            result,
            Err(DirectSpeechCommandError::Envelope(
                crate::speech_envelope::EnvelopeError::InvalidVoice
            ))
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn unavailable_daemon_returns_transport_failure() {
        let directory = temporary_directory();
        let home = directory.join("home");
        fs::create_dir_all(&home).unwrap();

        let result = DirectSpeechCommand::submit("x", "F1", 1.0, 1.0, SpeechPriority::Main, &home);
        assert!(result.is_err());

        fs::remove_dir_all(&directory).ok();
    }

    fn fixture(text: &str) -> SpeechRequest {
        SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: text.to_string(),
                voice: "F1".to_string(),
                speed: 1.0,
                volume: 0.5,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Work,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        }
    }

    #[test]
    fn speech_codec_round_trips_decision_and_cue_but_not_replayed() {
        let request = SpeechRequest {
            decision: true,
            cue: Some(crate::earcon::Earcon::Decision),
            replayed: true,
            ..fixture("결정")
        };
        let value: serde_json::Value =
            serde_json::from_slice(&UnixSocketServer::encode_speech_request(&request)).unwrap();
        let decoded = UnixSocketServer::decode_speech_request(&value).unwrap();
        assert!(decoded.decision);
        assert_eq!(decoded.cue, Some(crate::earcon::Earcon::Decision));
        assert!(!decoded.replayed, "replayed는 프레임에 실리지 않는다");
    }

    #[test]
    fn legacy_speech_frame_without_new_fields_decodes_with_defaults() {
        let payload = br#"{"envelope":{"v":1,"text":"hi","voice":"F1","speed":1.0,"volume":0.5},"priority":"main","lane":"work","emotion":"neutral"}"#;
        let value: serde_json::Value = serde_json::from_slice(payload).unwrap();
        let decoded = UnixSocketServer::decode_speech_request(&value).unwrap();
        assert!(!decoded.decision);
        assert_eq!(decoded.cue, None);
    }

    #[test]
    fn cue_only_means_empty_text_with_cue() {
        assert!(SpeechRequest {
            cue: Some(crate::earcon::Earcon::Done),
            ..fixture("")
        }
        .is_cue_only());
        assert!(!fixture("").is_cue_only());
        assert!(!SpeechRequest {
            cue: Some(crate::earcon::Earcon::Done),
            ..fixture("x")
        }
        .is_cue_only());
    }

    #[test]
    fn control_frames_round_trip_and_bad_counts_are_rejected() {
        use crate::daemon_control::{Control, Inbound};
        for control in [
            Control::Skip,
            Control::SkipAll,
            Control::Replay(1),
            Control::Replay(10),
            Control::SkipSession("s-1".to_string()),
        ] {
            let payload = UnixSocketServer::encode_control(&control);
            assert_eq!(
                UnixSocketServer::decode_inbound(&payload),
                Some(Inbound::Control(control))
            );
        }
        assert_eq!(
            UnixSocketServer::decode_inbound(br#"{"control":"skipSession"}"#),
            None
        );
        let with_session = SpeechRequest {
            session: Some("s-1".to_string()),
            ..fixture("hi")
        };
        let payload = UnixSocketServer::encode_speech_request(&with_session);
        assert_eq!(
            UnixSocketServer::decode_inbound(&payload),
            Some(Inbound::Speech(with_session))
        );
        for bad in [
            r#"{"control":"replay","count":0}"#,
            r#"{"control":"replay","count":11}"#,
            r#"{"control":"replay"}"#,
            r#"{"control":"rewind"}"#,
        ] {
            assert_eq!(
                UnixSocketServer::decode_inbound(bad.as_bytes()),
                None,
                "{bad}"
            );
        }
        let speech = UnixSocketServer::encode_speech_request(&fixture("hi"));
        assert!(matches!(
            UnixSocketServer::decode_inbound(&speech),
            Some(Inbound::Speech(_))
        ));
    }

    #[test]
    fn client_sends_control_and_server_accepts_it() {
        use crate::daemon_control::{Control, Inbound};
        let directory = temporary_directory();
        let url = directory.join("c.sock");
        let server = std::sync::Arc::new(UnixSocketServer::new(url.clone()).unwrap());
        let accepting = server.clone();
        let handle = std::thread::spawn(move || accepting.accept());
        UnixSocketClient::new(url)
            .send_control(&Control::Replay(3))
            .unwrap();
        assert_eq!(
            handle.join().unwrap().unwrap(),
            Inbound::Control(Control::Replay(3))
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn oversized_text_and_unknown_priority_are_rejected_with_nak() {
        let oversized = fixture(&"가".repeat(801));
        assert_eq!(
            UnixSocketServer::decode_inbound(&UnixSocketServer::encode_speech_request(&oversized)),
            None
        );

        let bad_priority = br#"{"envelope":{"v":1,"text":"hi","voice":"F1","speed":1.0,"volume":0.5},"priority":"urgent"}"#;
        assert_eq!(UnixSocketServer::decode_inbound(bad_priority), None);

        let non_string_priority = br#"{"envelope":{"v":1,"text":"hi","voice":"F1","speed":1.0,"volume":0.5},"priority":123}"#;
        assert_eq!(UnixSocketServer::decode_inbound(non_string_priority), None);

        let empty_without_cue = fixture("");
        assert_eq!(
            UnixSocketServer::decode_inbound(&UnixSocketServer::encode_speech_request(
                &empty_without_cue
            )),
            None
        );

        let invalid_voice = br#"{"envelope":{"v":1,"text":"hi","voice":"BAD","speed":1.0,"volume":0.5},"priority":"main"}"#;
        assert_eq!(UnixSocketServer::decode_inbound(invalid_voice), None);

        // 효과음 전용 프레임은 빈 텍스트를 허용하되 나머지 봉투 필드는 검증한다.
        let cue_only = SpeechRequest {
            cue: Some(crate::earcon::Earcon::Done),
            ..fixture("")
        };
        assert!(
            UnixSocketServer::decode_inbound(&UnixSocketServer::encode_speech_request(&cue_only))
                .is_some()
        );
        let bad_cue_only = br#"{"envelope":{"v":1,"text":"","voice":"BAD","speed":1.0,"volume":0.5},"priority":"main","cue":"done"}"#;
        assert_eq!(UnixSocketServer::decode_inbound(bad_cue_only), None);

        // 실제 소켓으로 보내면 서버는 NAK(InvalidFrame)를 돌려준다.
        let directory = temporary_directory();
        let socket_url = directory.join("reject.sock");
        let server = std::sync::Arc::new(UnixSocketServer::new(socket_url.clone()).unwrap());
        let client = UnixSocketClient::new(socket_url);

        let server_clone = server.clone();
        let handle = std::thread::spawn(move || server_clone.accept());
        assert_eq!(client.submit(&oversized), Err(UnixSocketError::Rejected));
        assert_eq!(handle.join().unwrap(), Err(UnixSocketError::InvalidFrame));

        let server_clone = server.clone();
        let handle = std::thread::spawn(move || server_clone.accept());
        assert_eq!(
            client.send_payload(bad_priority),
            Err(UnixSocketError::Rejected)
        );
        assert_eq!(handle.join().unwrap(), Err(UnixSocketError::InvalidFrame));

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn is_reachable_returns_false_for_hung_listener_and_true_when_accepted() {
        let directory = temporary_directory();
        let hung_url = directory.join("hung.sock");
        let _hung_listener = std::os::unix::net::UnixListener::bind(&hung_url).unwrap();
        // accept()를 호출하지 않는 멈춘 리스너에는 false를 돌려준다.
        assert!(!UnixSocketClient::new(hung_url).is_reachable());

        let live_url = directory.join("live.sock");
        let live_listener = std::os::unix::net::UnixListener::bind(&live_url).unwrap();
        let acceptor = std::thread::spawn(move || {
            let _ = live_listener.accept();
        });
        assert!(UnixSocketClient::new(live_url).is_reachable());
        acceptor.join().unwrap();

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn send_payload_does_not_retry_on_rejected_or_path_too_long() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let directory = temporary_directory();
        let socket_url = directory.join("no-retry.sock");
        let server = std::sync::Arc::new(UnixSocketServer::new(socket_url.clone()).unwrap());
        let accept_count = std::sync::Arc::new(AtomicUsize::new(0));

        let server_clone = server.clone();
        let count_clone = accept_count.clone();
        let handle = std::thread::spawn(move || {
            while let Err(err) = server_clone.accept() {
                if is_recoverable_accept_error(&err) {
                    count_clone.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                break;
            }
        });

        let oversized = fixture(&"가".repeat(801));
        let client = UnixSocketClient::new(socket_url);
        assert_eq!(client.submit(&oversized), Err(UnixSocketError::Rejected));
        std::thread::sleep(Duration::from_millis(50));
        server.request_close();
        handle.join().unwrap();

        assert_eq!(
            accept_count.load(Ordering::SeqCst),
            1,
            "Rejected는 재시도하지 않는다"
        );

        let too_long = PathBuf::from(format!("/tmp/{}.sock", "a".repeat(120)));
        assert_eq!(
            UnixSocketClient::new(too_long).submit(&fixture("hi")),
            Err(UnixSocketError::PathTooLong)
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn speech_codec_round_trips_all_emotions_and_tone_and_rejects_invalid_tone() {
        for emotion in SpeechEmotion::ALL {
            let req = SpeechRequest {
                emotion,
                tone: Some("따뜻하고 경쾌하게".to_string()),
                ..fixture("완료했습니다.")
            };
            let payload = UnixSocketServer::encode_speech_request(&req);
            assert_eq!(
                UnixSocketServer::decode_inbound(&payload),
                Some(crate::daemon_control::Inbound::Speech(req))
            );
        }

        // 공백뿐인 tone은 None으로 정규화된다.
        let whitespace_tone = br#"{"envelope":{"v":1,"text":"hi","voice":"sohee","speed":1.0,"volume":0.5},"priority":"main","lane":"companion","emotion":"excited","tone":"   "}"#;
        let crate::daemon_control::Inbound::Speech(decoded) =
            UnixSocketServer::decode_inbound(whitespace_tone).unwrap()
        else {
            panic!("expected speech")
        };
        assert_eq!(decoded.emotion, SpeechEmotion::Excited);
        assert_eq!(decoded.tone, None);

        // 200자 초과·제어 문자·비문자열 tone은 서버에서 거부된다.
        let oversized_tone = SpeechRequest {
            tone: Some("가".repeat(201)),
            ..fixture("hi")
        };
        assert_eq!(
            UnixSocketServer::decode_inbound(&UnixSocketServer::encode_speech_request(
                &oversized_tone
            )),
            None
        );

        let control_tone = br#"{"envelope":{"v":1,"text":"hi","voice":"sohee","speed":1.0,"volume":0.5},"priority":"main","tone":"warm\ncalm"}"#;
        assert_eq!(UnixSocketServer::decode_inbound(control_tone), None);

        let non_string_tone = br#"{"envelope":{"v":1,"text":"hi","voice":"sohee","speed":1.0,"volume":0.5},"priority":"main","tone":42}"#;
        assert_eq!(UnixSocketServer::decode_inbound(non_string_tone), None);
    }

    #[test]
    fn scoped_replay_is_distinct_from_global_replay_on_the_wire() {
        assert_eq!(
            UnixSocketServer::decode_inbound(
                br#"{"control":"replaySession","session":"s","count":2}"#
            ),
            Some(Inbound::Control(Control::ReplaySession {
                session: "s".into(),
                count: 2
            })),
        );
        for invalid in [
            br#"{"control":"replaySession","session":"","count":2}"#.as_slice(),
            br#"{"control":"replaySession","session":"s","count":11}"#.as_slice(),
        ] {
            assert_eq!(UnixSocketServer::decode_inbound(invalid), None);
        }
    }
}
