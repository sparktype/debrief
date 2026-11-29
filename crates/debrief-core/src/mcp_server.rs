// MCP stdio JSON-RPC 서버 (speak + install 도구)
use crate::debrief_version::DebriefVersion;
use crate::mcp_speak_tool::McpToolCallResult;
use crate::speech_request::SpeechPriority;
use serde_json::{json, Value};

/// 순수 JSON-RPC 메소드 디스패치 (FileHandle 없이 테스트 가능).
pub struct McpJsonRpc;

impl McpJsonRpc {
    pub fn handle(request: &Value, call_tool: impl Fn(&str, &serde_json::Map<String, Value>) -> McpToolCallResult) -> Option<Value> {
        let Value::Object(request) = request else { return None };
        let method = request.get("method").and_then(|v| v.as_str());
        let id = request.get("id").cloned();

        // 알림(id 없음)은 응답 본문이 없다.
        let id = id?;

        let Some(method) = method else {
            return Some(Self::error_response(Some(id), -32600, "Invalid Request"));
        };

        match method {
            "initialize" => {
                let default_params = serde_json::Map::new();
                let params = request.get("params").and_then(|v| v.as_object()).unwrap_or(&default_params);
                let protocol_version = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2024-11-05");
                Some(Self::success_response(
                    Some(id),
                    json!({
                        "protocolVersion": protocol_version,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "debrief", "version": DebriefVersion::CURRENT},
                    }),
                ))
            }
            "notifications/initialized" => None,
            "tools/list" => Some(Self::success_response(
                Some(id),
                json!({"tools": [Self::speak_tool_definition(), Self::install_tool_definition()]}),
            )),
            "tools/call" => {
                let empty = serde_json::Map::new();
                let params = request.get("params").and_then(|v| v.as_object()).unwrap_or(&empty);
                let name = params.get("name").and_then(|v| v.as_str());
                let Some(name) = name.filter(|n| *n == "speak" || *n == "install") else {
                    return Some(Self::error_response(
                        Some(id),
                        -32601,
                        &format!("Method not found: tool {}", name.unwrap_or("(nil)")),
                    ));
                };
                let arguments = params.get("arguments").and_then(|v| v.as_object()).cloned().unwrap_or_default();
                let tool_result = call_tool(name, &arguments);
                Some(Self::success_response(
                    Some(id),
                    json!({
                        "content": [{"type": "text", "text": tool_result.message}],
                        "isError": tool_result.is_error,
                    }),
                ))
            }
            "ping" => Some(Self::success_response(Some(id), json!({}))),
            other => Some(Self::error_response(Some(id), -32601, &format!("Method not found: {other}"))),
        }
    }

    fn speak_tool_definition() -> Value {
        json!({
            "name": "speak",
            "description":
                "At the end of each user-visible turn, speak once: two short sentences — what changed, then the one next action. \
The agent writes the line. After code work, the next action names what the user must verify to keep code ownership. \
Silence only if nothing new. \
lane=companion rotates one voice per session across F1–M5 (pass session to keep it) or work uses the voice you pass; emotion sets sentence pauses, a softer tired volume, and a soft cue (relieved laugh, warm breath, tired sigh); speed stays as sent. \
On Claude Code: mcp__debrief__speak; on Grok: debrief__speak (search_tool/use_tool). \
Do not put HTML comments or JSON speech metadata in the assistant message body.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string"},
                    "voice": {"type": "string", "description": "Omit for companion (session voice is used); pass F1–M5 for work"},
                    "speed": {"type": "number", "description": "default 0.93"},
                    "volume": {"type": "number", "description": "default 0.85"},
                    "priority": {
                        "type": "string",
                        "description": "main (default) or subagent; focus/quiet/night suppress subagent",
                        "enum": ["main", "subagent"],
                    },
                    "lane": {
                        "type": "string",
                        "description": "companion (default briefing) or work (factual report)",
                        "enum": ["companion", "work"],
                    },
                    "emotion": {
                        "type": "string",
                        "description": "restrained affect for companion: neutral (default), warm (after long work), focused (mid-task), concerned (blocked or failing), relieved (a blocker clears), tired (rarely)",
                        "enum": ["neutral", "warm", "focused", "concerned", "relieved", "tired"],
                    },
                    "session": {
                        "type": "string",
                        "description": "Host session id. Companion voice rotates across F1–M5 and stays on this id. Omit to use this MCP process.",
                    },
                    "intent": {
                        "type": "string",
                        "description": "decision: the user must decide or approve before work can continue; plays through quiet/night/companion-off (not mute)",
                        "enum": ["decision"],
                    },
                },
                "required": ["text"],
            },
        })
    }

    fn install_tool_definition() -> Value {
        json!({
            "name": "install",
            "description":
                "Install or repair the debrief daemon (MCP registration, start-family hooks, skills, LaunchAgent). \
On Claude Code this may appear as mcp__debrief__install; on Grok as debrief__install (search_tool / use_tool). \
Prefer repair=true for fixes. First-time model download can be slow — use shell install if the tool times out. \
After install: Claude restart; Grok run /mcps to refresh tools.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hosts": {
                        "type": "array",
                        "description": "Hosts to wire: codex, claude, grok, gemini. Omit for codex, claude, and grok.",
                        "items": {"type": "string", "enum": ["codex", "claude", "grok", "gemini"]},
                    },
                    "repair": {
                        "type": "boolean",
                        "description": "Reinstall owned files and re-verify model (default true).",
                    },
                },
                "required": [],
            },
        })
    }

    fn success_response(id: Option<Value>, result: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": result})
    }

    pub fn parse_error_response() -> Value {
        Self::error_response(None, -32700, "Parse error")
    }

    fn error_response(id: Option<Value>, code: i64, message: &str) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": {"code": code, "message": message},
        })
    }
}

/// Content-Length 프레이밍 한도 (FrameReader와 공유).
pub struct McpFraming;

impl McpFraming {
    pub const MAX_CONTENT_LENGTH: i64 = 1_000_000;

    pub fn validated_content_length(length: i64) -> Option<i64> {
        if (0..=Self::MAX_CONTENT_LENGTH).contains(&length) {
            Some(length)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpWireFormat {
    ContentLength,
    NewlineDelimited,
}

/// stdio 프레임 하나(Content-Length 헤더가 있는 블록 또는 한 줄 NDJSON).
pub struct Frame {
    pub body: Vec<u8>,
    pub format: McpWireFormat,
}

/// stdin 스트림에서 MCP 프레임을 누적·추출하는 버퍼드 리더.
pub struct FrameReader<R: std::io::Read> {
    reader: R,
    buffer: Vec<u8>,
}

impl<R: std::io::Read> FrameReader<R> {
    pub fn new(reader: R) -> Self {
        FrameReader { reader, buffer: Vec::new() }
    }

    pub fn read_frame(&mut self) -> Option<Frame> {
        loop {
            if let Some(frame) = self.try_extract_frame() {
                return Some(frame);
            }
            let mut chunk = [0u8; 4096];
            let n = loop {
                match self.reader.read(&mut chunk) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return None,
                }
            };
            if n == 0 {
                return None;
            }
            self.buffer.extend_from_slice(&chunk[..n]);
        }
    }

    fn try_extract_frame(&mut self) -> Option<Frame> {
        self.skip_leading_whitespace();
        let first = *self.buffer.first()?;

        if first == b'{' || first == b'[' {
            let nl = self.buffer.iter().position(|&b| b == b'\n')?;
            let body_end = if nl > 0 && self.buffer[nl - 1] == b'\r' { nl - 1 } else { nl };
            let body = self.buffer[..body_end].to_vec();
            self.buffer.drain(..=nl);
            if body.is_empty() {
                return None;
            }
            return Some(Frame { body, format: McpWireFormat::NewlineDelimited });
        }

        let header_end = Self::index_of_header_terminator(&self.buffer)?;
        let header_data = &self.buffer[..header_end];
        let body_start = header_end + 4;
        let Some(length) = Self::content_length_from(header_data) else {
            self.buffer.clear();
            return None;
        };
        let length = length as usize;
        if self.buffer.len() < body_start + length {
            return None;
        }
        let body = self.buffer[body_start..body_start + length].to_vec();
        self.buffer.drain(..body_start + length);
        Some(Frame { body, format: McpWireFormat::ContentLength })
    }

    fn skip_leading_whitespace(&mut self) {
        let mut i = 0;
        while i < self.buffer.len() {
            match self.buffer[i] {
                0x20 | 0x09 | 0x0A | 0x0D => i += 1,
                _ => break,
            }
        }
        if i > 0 {
            self.buffer.drain(..i);
        }
    }

    fn index_of_header_terminator(data: &[u8]) -> Option<usize> {
        let pattern = [0x0D, 0x0A, 0x0D, 0x0A];
        data.windows(4).position(|window| window == pattern)
    }

    fn content_length_from(header_data: &[u8]) -> Option<i64> {
        let header = std::str::from_utf8(header_data).ok()?;
        for line in header.lines() {
            let trimmed = line.trim();
            let Some(colon) = trimmed.find(':') else { continue };
            let name = trimmed[..colon].trim().to_lowercase();
            if name != "content-length" {
                continue;
            }
            let value = trimmed[colon + 1..].trim();
            let raw: i64 = value.parse().ok()?;
            return McpFraming::validated_content_length(raw);
        }
        None
    }
}

pub fn write_frame<W: std::io::Write>(output: &mut W, value: &Value, format: McpWireFormat) {
    let Ok(mut data) = serde_json::to_vec(value) else { return };
    // 한 번에 쓴다 — 권한 중계 스레드도 같은 stdout에 프레임을 쓰므로 섞이면 안 된다.
    match format {
        McpWireFormat::ContentLength => {
            let mut frame = format!("Content-Length: {}\r\n\r\n", data.len()).into_bytes();
            frame.append(&mut data);
            let _ = output.write_all(&frame);
        }
        McpWireFormat::NewlineDelimited => {
            data.push(b'\n');
            let _ = output.write_all(&data);
        }
    }
    let _ = output.flush();
}

/// 호스트가 spawn하는 stdio MCP 서버; 도구: speak + install.
pub struct McpServer<Sink: crate::mcp_speak_tool::SpeechSink, Runner: crate::mcp_install_tool::McpInstallRunning> {
    home: std::path::PathBuf,
    sink: Sink,
    diagnostics: crate::diagnostics::Diagnostics<'static>,
    install_runner: Runner,
}

impl<Sink, Runner> McpServer<Sink, Runner>
where
    Sink: crate::mcp_speak_tool::SpeechSink,
    Runner: crate::mcp_install_tool::McpInstallRunning,
{
    pub fn new(home: std::path::PathBuf, sink: Sink, install_runner: Runner) -> Self {
        let diagnostics = crate::diagnostics::Diagnostics::new(&home);
        McpServer { home, sink, diagnostics, install_runner }
    }

    /// 도우미 레인은 로테이션된 보이스를 쓴다. 명시적 세션 id가 우선하고, 없으면 이 프로세스가
    /// 보이스 하나를 유지한다.
    fn companion_voice(&self, arguments: &crate::mcp_speak_tool::McpSpeakArguments) -> Option<String> {
        if !matches!(arguments.lane, crate::speech_lane::SpeechLane::Companion) {
            return None;
        }
        let paths = crate::paths::DebriefPaths::for_home(&self.home);
        if let Some(voice) = crate::configuration::DebriefConfiguration::load(&paths.config_url).fixed_companion_voice() {
            return Some(voice);
        }
        let key = arguments.session.clone().unwrap_or_else(|| format!("mcp:{}", std::process::id()));
        let store = crate::session_voice_rotation::SessionVoiceStore::new(
            crate::paths::DebriefPaths::for_home(&self.home).session_voices_url,
        );
        store.claim(&key).ok()
    }

    /// 세션 인자가 있을 때만 (저장소, 세션 id, 현재 시각)을 돌려준다.
    fn session_state(
        &self,
        arguments: &crate::mcp_speak_tool::McpSpeakArguments,
    ) -> Option<(crate::session_state::SessionStateStore, String, u64)> {
        let session = arguments.session.clone()?;
        let store = crate::session_state::SessionStateStore::new(
            crate::paths::DebriefPaths::for_home(&self.home).session_state_url,
        );
        Some((store, session, crate::session_state::now_seconds()))
    }

    fn call_tool(&self, name: &str, arguments: &serde_json::Map<String, Value>) -> McpToolCallResult {
        match name {
            "speak" => match crate::mcp_speak_tool::McpSpeakTool::parse_arguments(arguments) {
                Ok(mut parsed) => {
                    let session_state = self.session_state(&parsed);
                    if let Some((store, session, now)) = &session_state {
                        let configuration = crate::configuration::DebriefConfiguration::load(
                            &crate::paths::DebriefPaths::for_home(&self.home).config_url,
                        );
                        if configuration.session_label {
                            if let Ok(Some(label)) = store.update(*now, |states| states.label_for(session, *now)) {
                                parsed.text = format!("{label}. {}", parsed.text);
                            }
                        }
                    }
                    let companion_voice = self.companion_voice(&parsed);
                    let mut result = crate::mcp_speak_tool::McpSpeakTool::execute(
                        &parsed,
                        &self.sink,
                        &self.diagnostics,
                        companion_voice.as_deref(),
                    );
                    // Grok은 훅으로 모드 문단을 받지 않는다. 유효 모드와, 올라갔다면 이유를 돌려준다.
                    if !result.is_error {
                        let (effective, restriction) = crate::configuration::DebriefConfiguration::load_effective_detail(
                            &crate::paths::DebriefPaths::for_home(&self.home).config_url,
                            &self.home,
                        );
                        let mut reply = json!({"ok": true, "mode": effective.mode.as_str()});
                        if effective.muted {
                            reply["muted"] = json!(true);
                        }
                        if let Some(restriction) = restriction {
                            reply["reason"] = json!(restriction.sentence());
                        }
                        result.message = reply.to_string();
                    }
                    // 서브에이전트 발화는 사용자 브리핑이 아니므로 긴 턴 알림을 막지 않는다.
                    if let (false, SpeechPriority::Main, Some((store, session, now))) =
                        (result.is_error, parsed.priority, &session_state)
                    {
                        let _ = store.update(*now, |states| states.mark_spoken(session));
                    }
                    result
                }
                Err(error) => McpToolCallResult { is_error: true, message: format!("{error:?}") },
            },
            "install" => {
                let result = match crate::mcp_install_tool::McpInstallTool::parse_arguments(arguments) {
                    Ok(parsed) => crate::mcp_install_tool::McpInstallTool::execute(&parsed, &self.install_runner, &self.diagnostics),
                    Err(error) => McpToolCallResult { is_error: true, message: format!("{error:?}") },
                };
                if !result.is_error {
                    crate::install_chime::InstallChime::try_play(&self.home);
                }
                result
            }
            _ => McpToolCallResult { is_error: true, message: "unknown tool".to_string() },
        }
    }

    pub const PERMISSION_REQUEST: &'static str = "notifications/claude/channel/permission_request";

    pub fn permission_relay_enabled(&self) -> bool {
        crate::configuration::DebriefConfiguration::load(&crate::paths::DebriefPaths::for_home(&self.home).config_url)
            .permission_relay
    }

    pub fn run<R: std::io::Read, W: std::io::Write>(&self, input: R, mut output: W) {
        let mut reader = FrameReader::new(input);
        #[allow(unused_assignments)]
        let mut wire_format = McpWireFormat::ContentLength;
        while let Some(frame) = reader.read_frame() {
            wire_format = frame.format;
            let Ok(request) = serde_json::from_slice::<Value>(&frame.body) else {
                write_frame(&mut output, &McpJsonRpc::parse_error_response(), wire_format);
                continue;
            };
            let method = request.get("method").and_then(|v| v.as_str());
            if method == Some(Self::PERMISSION_REQUEST) && self.permission_relay_enabled() {
                let relay = crate::permission_relay::PermissionRelay::new(
                    crate::paths::DebriefPaths::for_home(&self.home).permissions_directory,
                );
                let params = request.get("params").cloned().unwrap_or_default();
                if let Err(error) = relay.record(&params, std::process::id(), crate::session_state::now_seconds()) {
                    let _ = self.diagnostics.record_error("mcp", "permission_relay_failed", &format!("{error:?}"));
                }
                continue;
            }
            if let Some(mut response) = McpJsonRpc::handle(&request, |name, args| self.call_tool(name, args)) {
                // 채널 능력은 사용자가 `--channels`로 이 서버를 고른 세션에서만 호스트가 쓴다.
                if method == Some("initialize") && self.permission_relay_enabled() {
                    response["result"]["capabilities"]["experimental"] =
                        json!({"claude/channel": {}, "claude/channel/permission": {}});
                }
                write_frame(&mut output, &response, wire_format);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_returns_server_info() {
        let req = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}},
        });
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult { is_error: true, message: "no".to_string() }).unwrap();
        assert!(res["result"]["protocolVersion"].is_string());
        assert_eq!(res["result"]["serverInfo"]["name"], "debrief");
    }

    #[test]
    fn tools_list_contains_speak_and_install() {
        let req = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult { is_error: false, message: String::new() }).unwrap();
        let tools = res["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "speak"));
        assert!(tools.iter().any(|t| t["name"] == "install"));
        let description = tools.iter().find(|t| t["name"] == "speak").unwrap()["description"].as_str().unwrap();
        assert!(description.contains("what changed"));
        assert!(description.contains("next action"));
        assert!(description.contains("ownership"));
        assert!(!description.to_lowercase().contains("debrief summarizes"));
    }

    #[test]
    fn tools_call_install_invokes_handler() {
        let req = json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "install", "arguments": {"hosts": ["claude"], "repair": true}},
        });
        let seen = std::cell::RefCell::new(String::new());
        let res = McpJsonRpc::handle(&req, |name, args| {
            *seen.borrow_mut() = name.to_string();
            assert_eq!(args.get("hosts").unwrap(), &json!(["claude"]));
            McpToolCallResult { is_error: false, message: "{\"ok\":true}".to_string() }
        })
        .unwrap();
        assert_eq!(*seen.borrow(), "install");
        assert_eq!(res["result"]["isError"], false);
    }

    #[test]
    fn tools_call_speak_invokes_handler() {
        let req = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "speak", "arguments": {"text": "hi", "voice": "F1", "speed": 1.0, "volume": 0.5}},
        });
        let seen = std::cell::RefCell::new(None);
        let res = McpJsonRpc::handle(&req, |_, args| {
            *seen.borrow_mut() = args.get("text").and_then(|v| v.as_str()).map(|s| s.to_string());
            McpToolCallResult { is_error: false, message: "{\"ok\":true}".to_string() }
        })
        .unwrap();
        assert_eq!(seen.borrow().as_deref(), Some("hi"));
        assert_eq!(res["result"]["isError"], false);
    }

    #[test]
    fn notifications_return_nil_response() {
        let req = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult { is_error: false, message: String::new() });
        assert!(res.is_none());
    }

    #[test]
    fn parse_error_response_uses_code_32700_and_null_id() {
        let res = McpJsonRpc::parse_error_response();
        assert_eq!(res["jsonrpc"], "2.0");
        assert!(res["id"].is_null());
        assert_eq!(res["error"]["code"], -32700);
        assert_eq!(res["error"]["message"], "Parse error");
    }

    #[test]
    fn content_length_rejects_negative_and_absurd_large() {
        assert_eq!(McpFraming::validated_content_length(0), Some(0));
        assert_eq!(McpFraming::validated_content_length(42), Some(42));
        assert_eq!(McpFraming::validated_content_length(McpFraming::MAX_CONTENT_LENGTH), Some(McpFraming::MAX_CONTENT_LENGTH));
        assert_eq!(McpFraming::validated_content_length(-1), None);
        assert_eq!(McpFraming::validated_content_length(McpFraming::MAX_CONTENT_LENGTH + 1), None);
    }

    #[test]
    fn frame_reader_extracts_content_length_frame() {
        let body = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let mut input = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        input.extend_from_slice(body);
        let mut reader = FrameReader::new(std::io::Cursor::new(input));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::ContentLength);
        assert_eq!(frame.body, body);
    }

    #[test]
    fn frame_reader_extracts_newline_delimited_frame() {
        let mut input = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_vec();
        input.push(b'\n');
        let mut reader = FrameReader::new(std::io::Cursor::new(input));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::NewlineDelimited);
        assert_eq!(frame.body, br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
    }

    struct NoopSink;
    impl crate::mcp_speak_tool::SpeechSink for NoopSink {
        type Error = ();
        fn submit(&self, _request: crate::speech_request::SpeechRequest) -> Result<(), ()> {
            Ok(())
        }
    }

    struct NoopInstallRunner;
    impl crate::mcp_install_tool::McpInstallRunning for NoopInstallRunner {
        type Error = ();
        fn install(
            &self,
            _hosts: &std::collections::HashSet<crate::hook_event::HostSource>,
            _repair: bool,
        ) -> Result<crate::host_installer::HostInstallResult, ()> {
            Ok(crate::host_installer::HostInstallResult { codex_review_required: false, preserved_modified_files: Vec::new() })
        }
    }

    fn temporary_home() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("debrief-mcp-{nanos}-{counter}"));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn initialize_body(id: i64) -> Vec<u8> {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"t","version":"0"}}}}}}"#
        )
        .into_bytes()
    }

    fn content_length_frame(body: &[u8]) -> Vec<u8> {
        let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        frame.extend_from_slice(body);
        frame
    }

    #[test]
    fn initialize_responds_with_content_length_framing() {
        let home = temporary_home();
        let server = McpServer::new(home.clone(), NoopSink, NoopInstallRunner);
        let request = content_length_frame(&initialize_body(1));
        let mut output = Vec::new();
        server.run(std::io::Cursor::new(request), &mut output);

        let header_end = output.windows(4).position(|w| w == [0x0D, 0x0A, 0x0D, 0x0A]).unwrap();
        let body = &output[header_end + 4..];
        let response: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(response["id"], 1);
        assert_eq!(response["result"]["serverInfo"]["name"], "debrief");

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn permission_relay_is_declared_and_records_requests_only_when_enabled() {
        let home = temporary_home();
        let paths = crate::paths::DebriefPaths::for_home(&home);
        let relay = crate::permission_relay::PermissionRelay::new(paths.permissions_directory.clone());
        let mut input = initialize_body(0);
        input.push(b'\n');
        input.extend_from_slice(br#"{"jsonrpc":"2.0","method":"notifications/claude/channel/permission_request","params":{"request_id":"abcde","tool_name":"Bash","description":"Run tests","input_preview":"cargo test"}}"#);
        input.push(b'\n');
        let run = || {
            let mut output = Vec::new();
            McpServer::new(home.clone(), NoopSink, NoopInstallRunner).run(std::io::Cursor::new(input.clone()), &mut output);
            let nl = output.iter().position(|&b| b == b'\n').unwrap();
            assert_eq!(output.len(), nl + 1, "알림에는 응답하지 않는다");
            serde_json::from_slice::<Value>(&output[..nl]).unwrap()
        };

        let off = run();
        assert!(off["result"]["capabilities"].get("experimental").is_none());
        assert!(relay.pending(crate::session_state::now_seconds()).is_empty());

        crate::configuration::DebriefConfiguration { permission_relay: true, ..Default::default() }.save(&paths.config_url).unwrap();
        let on = run();
        let experimental = &on["result"]["capabilities"]["experimental"];
        assert!(experimental["claude/channel"].is_object() && experimental["claude/channel/permission"].is_object());
        let pending = relay.pending(crate::session_state::now_seconds());
        assert_eq!(pending.len(), 1);
        assert_eq!((pending[0].tool_name.as_str(), pending[0].owner_pid), ("Bash", std::process::id()));

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn initialize_responds_to_newline_delimited_json() {
        let home = temporary_home();
        let server = McpServer::new(home.clone(), NoopSink, NoopInstallRunner);
        let mut request = initialize_body(0);
        request.push(b'\n');
        let mut output = Vec::new();
        server.run(std::io::Cursor::new(request), &mut output);

        assert!(!output.starts_with(b"Content-Length:"));
        let nl = output.iter().position(|&b| b == b'\n').unwrap();
        let response: Value = serde_json::from_slice(&output[..nl]).unwrap();
        assert_eq!(response["id"], 0);
        assert_eq!(response["result"]["serverInfo"]["name"], "debrief");

        std::fs::remove_dir_all(&home).ok();
    }

    struct RecordingSink(std::cell::RefCell<Vec<crate::speech_request::SpeechRequest>>);
    impl crate::mcp_speak_tool::SpeechSink for RecordingSink {
        type Error = ();
        fn submit(&self, request: crate::speech_request::SpeechRequest) -> Result<(), ()> {
            self.0.borrow_mut().push(request);
            Ok(())
        }
    }

    fn speak_args(session: Option<&str>, priority: &str) -> serde_json::Map<String, Value> {
        let mut args = json!({"text": "hi", "voice": "F1", "speed": 1.0, "volume": 0.5, "lane": "work", "priority": priority});
        if let Some(session) = session {
            args["session"] = json!(session);
        }
        args.as_object().unwrap().clone()
    }

    fn state_store(home: &std::path::Path) -> crate::session_state::SessionStateStore {
        crate::session_state::SessionStateStore::new(crate::paths::DebriefPaths::for_home(home).session_state_url)
    }

    #[test]
    fn main_speak_marks_the_turn_as_spoken_but_subagent_does_not() {
        let home = temporary_home();
        let store = state_store(&home);
        let now = crate::session_state::now_seconds();
        store.update(now, |s| s.begin_turn("s1", now)).unwrap();
        let server = McpServer::new(home.clone(), RecordingSink(Default::default()), NoopInstallRunner);

        server.call_tool("speak", &speak_args(Some("s1"), "subagent"));
        assert!(!store.update(now, |s| s.sessions["s1"].spoken).unwrap());

        server.call_tool("speak", &speak_args(Some("s1"), "main"));
        assert!(store.update(now, |s| s.sessions["s1"].spoken).unwrap());

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn speak_prefixes_project_label_only_for_concurrent_projects() {
        let home = temporary_home();
        let store = state_store(&home);
        let now = crate::session_state::now_seconds();
        store.update(now, |s| s.touch("a", Some("debrief".into()), now)).unwrap();
        let server = McpServer::new(home.clone(), RecordingSink(Default::default()), NoopInstallRunner);

        server.call_tool("speak", &speak_args(Some("a"), "main"));
        assert_eq!(server.sink.0.borrow().last().unwrap().envelope.text, "hi", "혼자일 때는 그대로");

        store.update(now, |s| s.touch("b", Some("richell".into()), now)).unwrap();
        server.call_tool("speak", &speak_args(Some("a"), "main"));
        assert_eq!(server.sink.0.borrow().last().unwrap().envelope.text, "debrief. hi");

        server.call_tool("speak", &speak_args(None, "main"));
        assert_eq!(server.sink.0.borrow().last().unwrap().envelope.text, "hi", "세션이 없으면 그대로");

        let config = crate::configuration::DebriefConfiguration { session_label: false, ..Default::default() };
        config.save(&crate::paths::DebriefPaths::for_home(&home).config_url).unwrap();
        server.call_tool("speak", &speak_args(Some("a"), "main"));
        assert_eq!(server.sink.0.borrow().last().unwrap().envelope.text, "hi", "설정으로 끈다");

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn speak_schema_has_intent_and_reply_reports_mode() {
        let tool = McpJsonRpc::speak_tool_definition();
        assert_eq!(tool["inputSchema"]["properties"]["intent"]["enum"], json!(["decision"]));

        let home = temporary_home();
        let server = McpServer::new(home.clone(), NoopSink, NoopInstallRunner);
        let result = server.call_tool("speak", &speak_args(None, "main"));
        let reply: Value = serde_json::from_str(&result.message).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["mode"], "normal");
        assert!(reply.get("muted").is_none());

        crate::configuration::DebriefConfiguration { muted: true, ..Default::default() }
            .save(&crate::paths::DebriefPaths::for_home(&home).config_url)
            .unwrap();
        let reply: Value = serde_json::from_str(&server.call_tool("speak", &speak_args(None, "main")).message).unwrap();
        assert_eq!(reply["muted"], true);
        std::fs::remove_dir_all(&home).ok();
    }
}
