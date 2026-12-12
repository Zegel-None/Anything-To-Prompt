use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::core::{PCWSTR, PWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, LPARAM, STILL_ACTIVE, WPARAM};
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
#[cfg(windows)]
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
#[cfg(windows)]
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

pub const BRIDGE_STATE_FILENAME: &str = "codex-bridge.json";

/// Runtime state published by `atp-codex-bridge.exe` when wrapping Codex Desktop's
/// `codex app-server` instance behind a local authenticated loopback WebSocket server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexBridgeState {
    pub ws_url: String,
    pub token_file: String,
    pub bridge_pid: u32,
    pub codex_pid: u32,
    pub codex_exe: String,
    pub started_at_ms: u64,
}

/// Returns `%LOCALAPPDATA%\AnythingToPrompt`.
pub fn bridge_dir() -> Option<PathBuf> {
    if let Ok(local_override) = std::env::var("ATP_BRIDGE_DIR") {
        let trimmed = local_override.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    dirs::data_local_dir().map(|d| d.join("AnythingToPrompt"))
}

/// Returns `%LOCALAPPDATA%\AnythingToPrompt\codex-bridge.json`.
pub fn bridge_state_path() -> Option<PathBuf> {
    bridge_dir().map(|d| d.join(BRIDGE_STATE_FILENAME))
}

/// Generates `n` cryptographically random bytes using Windows CNG (`BCryptGenRandom`),
/// failing closed on error instead of falling back to weak pseudo-random sources.
pub fn try_random_bytes(len: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; len];
    #[cfg(windows)]
    {
        let status = unsafe {
            BCryptGenRandom(
                None,
                &mut buf,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status.is_ok() {
            return Ok(buf);
        }
        return Err(format!("BCryptGenRandom 失败: {:?}", status));
    }
    #[cfg(not(windows))]
    {
        let _ = &mut buf;
        Err("非 Windows 平台缺少安全随机数源".to_string())
    }
}

fn sha1_digest(input: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (input.len() as u64) * 8;
    let mut msg = input.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub(crate) fn compute_ws_accept(sec_key: &str) -> String {
    let mut accept_src = sec_key.as_bytes().to_vec();
    accept_src.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(sha1_digest(&accept_src))
}

/// Returns `true` when `pid` is non-zero and currently alive (`GetExitCodeProcess == STILL_ACTIVE`).
#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code).is_ok();
        let _ = CloseHandle(handle);
        ok && exit_code == (STILL_ACTIVE.0 as u32)
    }
}

#[cfg(not(windows))]
pub fn is_pid_alive(pid: u32) -> bool {
    pid != 0
}

/// Parses and validates a `ws://127.0.0.1:<port>` loopback WebSocket URL, rejecting all non-loopback hosts.
pub fn parse_loopback_ws_url(ws_url: &str) -> Result<(SocketAddr, String, String), String> {
    let parsed = url::Url::parse(ws_url.trim())
        .map_err(|e| format!("无效 WebSocket URL: {e}"))?;
    if parsed.scheme() != "ws" {
        return Err(format!("仅允许本地明文 ws:// 环回协议，拒绝: {}", parsed.scheme()));
    }
    let host = parsed.host_str().unwrap_or_default();
    if host != "127.0.0.1" {
        return Err(format!("仅允许 127.0.0.1 环回连接，拒绝主机: {host}"));
    }
    let port = parsed
        .port()
        .ok_or_else(|| "WebSocket URL 缺少端口号".to_string())?;
    let addr: SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|e| format!("解析环回地址失败: {e}"))?;
    let path = if parsed.path().is_empty() {
        "/".to_string()
    } else {
        parsed.path().to_string()
    };
    let path_and_query = match parsed.query() {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path,
    };
    Ok((addr, format!("127.0.0.1:{port}"), path_and_query))
}

/// Discovers a live bridge state inside `dir`.
pub fn discover_bridge_in_dir(dir: &Path) -> Option<CodexBridgeState> {
    let path = dir.join(BRIDGE_STATE_FILENAME);
    let raw = fs::read_to_string(&path).ok()?;
    let state: CodexBridgeState = serde_json::from_str(&raw).ok()?;
    if parse_loopback_ws_url(&state.ws_url).is_err() {
        return None;
    }
    if !Path::new(&state.token_file).is_file() {
        return None;
    }
    if !is_pid_alive(state.bridge_pid) || !is_pid_alive(state.codex_pid) {
        return None;
    }
    Some(state)
}

/// Discovers the currently active Codex bridge under `%LOCALAPPDATA%\AnythingToPrompt\codex-bridge.json`.
pub fn discover_active_codex_bridge() -> Option<CodexBridgeState> {
    let dir = bridge_dir()?;
    discover_bridge_in_dir(&dir)
}

/// Connects to the active bridge discovered in `codex-bridge.json` using its capability token.
pub fn connect_active_codex_bridge() -> Option<(LoopbackWsClient, CodexBridgeState)> {
    let state = discover_active_codex_bridge()?;
    let token = fs::read_to_string(&state.token_file).ok()?;
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    match LoopbackWsClient::connect(&state.ws_url, Some(trimmed)) {
        Ok(client) => Some((client, state)),
        Err(err) => {
            log::debug!("[CODEX-BRIDGE] connect {} failed: {err}", state.ws_url);
            None
        }
    }
}

/// Thread-safe sender half of a loopback RFC 6455 WebSocket connection.
#[derive(Clone)]
pub struct LoopbackWsWriter {
    stream: Arc<Mutex<TcpStream>>,
}

impl LoopbackWsWriter {
    pub fn send_text(&self, text: &str) -> Result<(), String> {
        let mask = try_random_bytes(4)?;
        let frame = encode_client_frame(0x1, text.as_bytes(), &mask);
        let mut guard = self
            .stream
            .lock()
            .map_err(|_| "WebSocket 写锁已损坏".to_string())?;
        guard
            .write_all(&frame)
            .and_then(|_| guard.flush())
            .map_err(|e| format!("WebSocket 写入失败: {e}"))
    }

    pub fn send_json(&self, value: &serde_json::Value) -> Result<(), String> {
        let serialized =
            serde_json::to_string(value).map_err(|e| format!("JSON 序列化失败: {e}"))?;
        self.send_text(&serialized)
    }

    pub fn send_pong(&self, payload: &[u8]) -> Result<(), String> {
        let safe_payload = if payload.len() > 125 {
            &payload[..125]
        } else {
            payload
        };
        let mask = try_random_bytes(4)?;
        let frame = encode_client_frame(0xA, safe_payload, &mask);
        let mut guard = self
            .stream
            .lock()
            .map_err(|_| "WebSocket 写锁已损坏".to_string())?;
        guard
            .write_all(&frame)
            .and_then(|_| guard.flush())
            .map_err(|e| format!("WebSocket Pong 失败: {e}"))
    }

    pub fn send_close(&self) {
        let Ok(mask) = try_random_bytes(4) else {
            return;
        };
        let frame = encode_client_frame(0x8, &[], &mask);
        if let Ok(mut guard) = self.stream.lock() {
            let _ = guard.write_all(&frame);
            let _ = guard.flush();
            let _ = guard.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Buffered receiver half of a loopback RFC 6455 WebSocket connection.
pub struct LoopbackWsReader {
    stream: TcpStream,
    writer: LoopbackWsWriter,
    read_buf: Vec<u8>,
    frag_buf: Vec<u8>,
    frag_active: bool,
}

impl LoopbackWsReader {
    /// Polls for the next complete UTF-8 text message up to `timeout` (or blocks indefinitely if `None`).
    /// Returns `Ok(None)` on read timeout with any partial frame safely preserved in `read_buf`.
    pub fn try_recv_text(&mut self, timeout: Option<Duration>) -> Result<Option<String>, String> {
        self.stream
            .set_read_timeout(timeout)
            .map_err(|e| format!("设置 WebSocket 读超时失败: {e}"))?;
        let deadline = timeout.map(|d| Instant::now() + d);

        loop {
            if let Some(outcome) = try_consume_frame(&mut self.read_buf) {
                match outcome? {
                    DecodedFrame {
                        fin,
                        opcode: 0x1, // Text
                        payload,
                    } => {
                        const MAX_WS_FRAG_BYTES: usize = 64 * 1024 * 1024;
                        if fin && !self.frag_active {
                            let s = String::from_utf8(payload)
                                .map_err(|e| format!("WebSocket UTF-8 解码失败: {e}"))?;
                            return Ok(Some(s));
                        }
                        if payload.len() > MAX_WS_FRAG_BYTES {
                            return Err("WebSocket 分片消息超过 64 MiB 上限".to_string());
                        }
                        self.frag_buf.clear();
                        self.frag_buf.extend_from_slice(&payload);
                        self.frag_active = !fin;
                        continue;
                    }
                    DecodedFrame {
                        fin,
                        opcode: 0x0, // Continuation
                        payload,
                    } => {
                        const MAX_WS_FRAG_BYTES: usize = 64 * 1024 * 1024;
                        if !self.frag_active {
                            return Err("收到未预期的前序缺失 WebSocket 分片帧".to_string());
                        }
                        if self.frag_buf.len().saturating_add(payload.len()) > MAX_WS_FRAG_BYTES {
                            self.frag_buf.clear();
                            self.frag_active = false;
                            return Err("WebSocket 分片消息超过 64 MiB 上限".to_string());
                        }
                        self.frag_buf.extend_from_slice(&payload);
                        if fin {
                            self.frag_active = false;
                            let owned = std::mem::take(&mut self.frag_buf);
                            let s = String::from_utf8(owned)
                                .map_err(|e| format!("WebSocket 分片 UTF-8 解码失败: {e}"))?;
                            return Ok(Some(s));
                        }
                        continue;
                    }
                    DecodedFrame {
                        opcode: 0x9, // Ping
                        payload,
                        ..
                    } => {
                        let _ = self.writer.send_pong(&payload);
                        continue;
                    }
                    DecodedFrame {
                        opcode: 0xA, // Pong
                        ..
                    } => continue,
                    DecodedFrame {
                        opcode: 0x8, // Close
                        ..
                    } => return Err("WebSocket 连接已关闭".to_string()),
                    DecodedFrame { opcode, .. } => {
                        return Err(format!("不支持的 WebSocket opcode: 0x{opcode:x}"));
                    }
                }
            }

            if let Some(dl) = deadline {
                let now = Instant::now();
                if now >= dl {
                    return Ok(None);
                }
                let rem = dl - now;
                let _ = self.stream.set_read_timeout(Some(rem));
            }

            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("WebSocket 对端已断开".to_string()),
                Ok(n) => self.read_buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        || e.kind() == io::ErrorKind::TimedOut =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(format!("WebSocket 读取失败: {e}")),
            }
        }
    }
}

/// Full-duplex RFC 6455 loopback WebSocket client for talking to `codex app-server --listen ws://127.0.0.1:<port>`.
pub struct LoopbackWsClient {
    reader: LoopbackWsReader,
    writer: LoopbackWsWriter,
}

impl LoopbackWsClient {
    /// Connects to `ws://127.0.0.1:<port>`, performs HTTP/1.1 Upgrade handshake with optional Bearer token,
    /// and validates `101 Switching Protocols`.
    pub fn connect(ws_url: &str, bearer_token: Option<&str>) -> Result<Self, String> {
        let (addr, host_hdr, path_q) = parse_loopback_ws_url(ws_url)?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .map_err(|e| format!("连接本地 WebSocket {ws_url} 失败: {e}"))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));

        let key = base64::engine::general_purpose::STANDARD.encode(try_random_bytes(16)?);
        let mut req = format!(
            "GET {path_q} HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
        );
        if let Some(tok) = bearer_token.map(str::trim).filter(|t| !t.is_empty()) {
            req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
        }
        req.push_str("\r\n");

        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.flush())
            .map_err(|e| format!("发送 WebSocket 握手失败: {e}"))?;

        let mut hdr_buf = Vec::with_capacity(512);
        let mut temp = [0u8; 2048];
        let split_at = loop {
            if let Some(pos) = hdr_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if hdr_buf.len() > 32 * 1024 {
                return Err("WebSocket 握手响应头过大".to_string());
            }
            let n = stream
                .read(&mut temp)
                .map_err(|e| format!("读取 WebSocket 握手响应失败: {e}"))?;
            if n == 0 {
                return Err("WebSocket 握手期间连接关闭".to_string());
            }
            hdr_buf.extend_from_slice(&temp[..n]);
        };

        let header_text = String::from_utf8_lossy(&hdr_buf[..split_at]);
        let status_line = header_text.lines().next().unwrap_or_default().trim();
        if !status_line.contains(" 101 ") && !status_line.ends_with(" 101") {
            return Err(format!("WebSocket 握手被拒绝: {status_line}"));
        }
        let expected_accept = compute_ws_accept(&key);
        let server_accept = header_text
            .lines()
            .skip(1)
            .find_map(|line| {
                let (name, val) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("sec-websocket-accept")
                    .then(|| val.trim())
            });
        if server_accept != Some(expected_accept.as_str()) {
            return Err("WebSocket 握手 Sec-WebSocket-Accept 校验失败".to_string());
        }

        let leftover = hdr_buf[(split_at + 4)..].to_vec();
        let write_stream = stream
            .try_clone()
            .map_err(|e| format!("复制 WebSocket 流句柄失败: {e}"))?;
        let writer = LoopbackWsWriter {
            stream: Arc::new(Mutex::new(write_stream)),
        };
        let reader = LoopbackWsReader {
            stream,
            writer: writer.clone(),
            read_buf: leftover,
            frag_buf: Vec::new(),
            frag_active: false,
        };
        Ok(Self { reader, writer })
    }

    pub fn send_text(&self, text: &str) -> Result<(), String> {
        self.writer.send_text(text)
    }

    pub fn send_json(&self, value: &serde_json::Value) -> Result<(), String> {
        self.writer.send_json(value)
    }

    pub fn send_close(&self) {
        self.writer.send_close();
    }

    pub fn try_recv_text(&mut self, timeout: Duration) -> Result<Option<String>, String> {
        self.reader.try_recv_text(Some(timeout))
    }

    pub fn into_split(self) -> (LoopbackWsReader, LoopbackWsWriter) {
        (self.reader, self.writer)
    }
}

struct DecodedFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// Encodes one masked client-to-server RFC 6455 frame.
pub fn encode_client_frame(opcode: u8, payload: &[u8], mask_key: &[u8]) -> Vec<u8> {
    let mut mask = [0u8; 4];
    for i in 0..4 {
        mask[i] = *mask_key.get(i).unwrap_or(&0);
    }
    let len = payload.len();
    let mut out = Vec::with_capacity(14 + len);
    out.push(0x80 | (opcode & 0x0f));
    if len < 126 {
        out.push(0x80 | (len as u8));
    } else if len <= 0xffff {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        out.push(b ^ mask[i % 4]);
    }
    out
}

/// Parses and consumes one complete WebSocket frame from the front of `buf`, returning `None` if incomplete.
fn try_consume_frame(buf: &mut Vec<u8>) -> Option<Result<DecodedFrame, String>> {
    if buf.len() < 2 {
        return None;
    }
    let b0 = buf[0];
    let b1 = buf[1];
    let fin = (b0 & 0x80) != 0;
    let opcode = b0 & 0x0f;
    let masked = (b1 & 0x80) != 0;
    let mut off = 2usize;
    let payload_len: usize = match b1 & 0x7f {
        n @ 0..=125 => n as usize,
        126 => {
            if buf.len() < off + 2 {
                return None;
            }
            let v = u16::from_be_bytes([buf[off], buf[off + 1]]) as usize;
            off += 2;
            v
        }
        127 => {
            if buf.len() < off + 8 {
                return None;
            }
            let v64 = u64::from_be_bytes([
                buf[off],
                buf[off + 1],
                buf[off + 2],
                buf[off + 3],
                buf[off + 4],
                buf[off + 5],
                buf[off + 6],
                buf[off + 7],
            ]);
            off += 8;
            if v64 > 64 * 1024 * 1024 {
                return Some(Err(format!("WebSocket 帧超出安全上限 ({v64} bytes)")));
            }
            v64 as usize
        }
        _ => unreachable!(),
    };

    let mask = if masked {
        if buf.len() < off + 4 {
            return None;
        }
        let m = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
        off += 4;
        Some(m)
    } else {
        None
    };

    if buf.len() < off + payload_len {
        return None;
    }

    let mut payload = buf[off..(off + payload_len)].to_vec();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    buf.drain(..(off + payload_len));
    Some(Ok(DecodedFrame {
        fin,
        opcode,
        payload,
    }))
}

#[cfg(windows)]
fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads `HKCU\Environment\CODEX_CLI_PATH` without expanding other variables.
#[cfg(windows)]
pub fn read_user_codex_cli_path_env() -> Option<String> {
    unsafe {
        let subkey = to_wide_z("Environment");
        let name = to_wide_z("CODEX_CLI_PATH");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut val_type = REG_VALUE_TYPE(0);
        let mut byte_len: u32 = 0;
        let query_sz = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut val_type),
            None,
            Some(&mut byte_len),
        );
        if query_sz.is_err() || byte_len == 0 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut raw = vec![0u8; byte_len as usize];
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut val_type),
            Some(raw.as_mut_ptr()),
            Some(&mut byte_len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
            return None;
        }
        let u16s: Vec<u16> = raw[..(byte_len as usize)]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        let val = String::from_utf16_lossy(&u16s).trim().to_string();
        if val.is_empty() {
            None
        } else {
            Some(val)
        }
    }
}

#[cfg(not(windows))]
pub fn read_user_codex_cli_path_env() -> Option<String> {
    None
}

#[cfg(windows)]
fn broadcast_environment_change() {
    let env_w = to_wide_z("Environment");
    let mut _res: usize = 0;
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(env_w.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            400,
            Some(&mut _res),
        );
    }
}

/// Sets `HKCU\Environment\CODEX_CLI_PATH` to `bridge_exe` and broadcasts `WM_SETTINGCHANGE`.
#[cfg(windows)]
pub fn set_user_codex_cli_path_env(bridge_exe: &Path) -> Result<(), String> {
    let text = bridge_exe.to_string_lossy().to_string();
    let wide = to_wide_z(&text);
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    unsafe {
        let subkey = to_wide_z("Environment");
        let name = to_wide_z("CODEX_CLI_PATH");
        let mut hkey = HKEY::default();
        let open_res = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        );
        if let Err(e) = open_res.ok() {
            return Err(format!("打开 HKCU\\Environment 失败: {e}"));
        }
        let set_res = RegSetValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            Some(0),
            REG_SZ,
            Some(bytes),
        );
        let _ = RegCloseKey(hkey);
        if let Err(e) = set_res.ok() {
            return Err(format!("写入 CODEX_CLI_PATH 失败: {e}"));
        }
    }
    broadcast_environment_change();
    Ok(())
}

#[cfg(not(windows))]
pub fn set_user_codex_cli_path_env(_bridge_exe: &Path) -> Result<(), String> {
    Err("仅支持 Windows".to_string())
}

/// Returns `true` when `val` points to `atp-codex-bridge`.
pub fn is_atp_bridge_cli_path(val: &str) -> bool {
    val.trim().to_ascii_lowercase().contains("atp-codex-bridge")
}

/// Returns `Some(conflict)` when the user already configured a custom non-ATP `CODEX_CLI_PATH`.
pub fn inspect_user_codex_cli_path_conflict(cur: Option<&str>) -> Option<String> {
    let trimmed = cur?.trim();
    if trimmed.is_empty() || is_atp_bridge_cli_path(trimmed) {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Locates the deployed `atp-codex-bridge.exe` in `bin\runtime\` (preferred), beside
/// `current_exe\runtime\`, beside `current_exe`, or in legacy `%LOCALAPPDATA%\AnythingToPrompt\bin`.
pub fn resolve_installed_bridge_exe() -> Option<PathBuf> {
    crate::runtime_bundle::resolve_runtime_helper("atp-codex-bridge.exe")
}

/// Resolves `codex.exe` from the parent process directory when spawned by Codex Desktop (`ChatGPT.exe`).
/// Avoids listing `C:\Program Files\WindowsApps`, which lacks directory-read ACLs for standard users.
#[cfg(windows)]
pub fn find_codex_exe_from_parent_process() -> Option<PathBuf> {
    let my_pid = std::process::id();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut parent_pid: Option<u32> = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID == my_pid {
                    parent_pid = Some(entry.th32ParentProcessID);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);

        let ppid = parent_pid.filter(|&p| p > 0)?;
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, ppid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let parent_exe = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
        let parent_dir = parent_exe.parent()?;
        for candidate in [
            parent_dir.join("resources").join("codex.exe"),
            parent_dir.join("codex.exe"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn find_codex_exe_from_parent_process() -> Option<PathBuf> {
    None
}

/// Resolves `codex.exe` via per-user AppModel MSIX registry (`HKCU\...\AppModel\Repository\Packages`),
/// which works on standard Windows 11 machines even when `WindowsApps` cannot be enumerated or lives on another drive.
#[cfg(windows)]
pub fn find_codex_exe_from_appmodel_registry() -> Option<PathBuf> {
    const PACKAGES_SUBKEY: &str =
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    unsafe {
        let subkey_w = to_wide_z(PACKAGES_SUBKEY);
        let mut root_hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            Some(0),
            KEY_READ,
            &mut root_hkey,
        )
        .is_err()
        {
            return None;
        }

        let mut matches: Vec<PathBuf> = Vec::new();
        let mut idx = 0u32;
        let folder_val_w = to_wide_z("PackageRootFolder");
        loop {
            let mut name_buf = [0u16; 512];
            let mut name_len = name_buf.len() as u32;
            if RegEnumKeyExW(
                root_hkey,
                idx,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            idx += 1;

            let pkg_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !pkg_name.to_ascii_lowercase().starts_with("openai.codex_") {
                continue;
            }
            let pkg_subkey_w = to_wide_z(&pkg_name);
            let mut pkg_hkey = HKEY::default();
            if RegOpenKeyExW(
                root_hkey,
                PCWSTR(pkg_subkey_w.as_ptr()),
                Some(0),
                KEY_READ,
                &mut pkg_hkey,
            )
            .is_err()
            {
                continue;
            }

            let mut val_type = REG_VALUE_TYPE::default();
            let mut raw = [0u8; 4096];
            let mut byte_len = raw.len() as u32;
            let q_ok = RegQueryValueExW(
                pkg_hkey,
                PCWSTR(folder_val_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(raw.as_mut_ptr()),
                Some(&mut byte_len),
            )
            .is_ok();
            let _ = RegCloseKey(pkg_hkey);
            if !q_ok || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
                continue;
            }
            let u16s: Vec<u16> = raw[..(byte_len as usize)]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&w| w != 0)
                .collect();
            let pkg_root = String::from_utf16_lossy(&u16s);
            let pkg_root = pkg_root.trim();
            if pkg_root.is_empty() {
                continue;
            }
            let exe = PathBuf::from(pkg_root)
                .join("app")
                .join("resources")
                .join("codex.exe");
            if exe.is_file() {
                matches.push(exe);
            }
        }
        let _ = RegCloseKey(root_hkey);

        matches.sort();
        matches.pop()
    }
}

#[cfg(not(windows))]
pub fn find_codex_exe_from_appmodel_registry() -> Option<PathBuf> {
    None
}

/// Removes `HKCU\Environment\CODEX_CLI_PATH` if present and broadcasts `WM_SETTINGCHANGE`.
#[cfg(windows)]
pub fn clear_user_codex_cli_path_env() -> Result<(), String> {
    unsafe {
        let subkey = to_wide_z("Environment");
        let name = to_wide_z("CODEX_CLI_PATH");
        let mut hkey = HKEY::default();
        let open_res = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        );
        if let Err(e) = open_res.ok() {
            return Err(format!("打开 HKCU\\Environment 失败: {e}"));
        }
        let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
        let _ = RegCloseKey(hkey);
    }
    broadcast_environment_change();
    Ok(())
}

#[cfg(not(windows))]
pub fn clear_user_codex_cli_path_env() -> Result<(), String> {
    Err("仅支持 Windows".to_string())
}

/// Helper used by `PWSTR` silence checks if needed by callers.
#[allow(dead_code)]
fn _unused_pwstr_check(_p: PWSTR) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn reject_non_loopback_ws_urls() {
        assert!(parse_loopback_ws_url("ws://127.0.0.1:4321").is_ok());
        assert!(parse_loopback_ws_url("ws://127.0.0.1:4321/rpc?v=1").is_ok());
        assert!(parse_loopback_ws_url("ws://0.0.0.0:4321").is_err());
        assert!(parse_loopback_ws_url("ws://example.com:4321").is_err());
        assert!(parse_loopback_ws_url("wss://127.0.0.1:4321").is_err());
        assert!(parse_loopback_ws_url("http://127.0.0.1:4321").is_err());
    }

    fn encode_server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            out.push(len as u8);
        } else if len <= 0xffff {
            out.push(126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn frame_codec_handles_small_medium_large_and_masked_roundtrips() {
        for size in [0usize, 12, 125, 126, 2048, 70_000] {
            let payload = vec![b'A'; size];
            let wire = encode_client_frame(0x1, &payload, &[0x12, 0x34, 0x56, 0x78]);
            let mut buf = wire;
            let frame = try_consume_frame(&mut buf)
                .expect("complete frame")
                .expect("valid decode");
            assert!(buf.is_empty());
            assert!(frame.fin);
            assert_eq!(frame.opcode, 0x1);
            assert_eq!(frame.payload, payload);
        }
    }

    #[test]
    fn discover_bridge_in_dir_checks_pid_and_token_file() {
        let tmp = std::env::temp_dir().join(format!(
            "atp_bridge_unit_{}_{}",
            std::process::id(),
            try_random_bytes(2).unwrap()[0]
        ));
        let _ = fs::create_dir_all(&tmp);
        let tok_path = tmp.join("bridge.token");
        fs::write(&tok_path, "secret-token").unwrap();

        let my_pid = std::process::id();
        let valid_state = CodexBridgeState {
            ws_url: "ws://127.0.0.1:59001".to_string(),
            token_file: tok_path.to_string_lossy().to_string(),
            bridge_pid: my_pid,
            codex_pid: my_pid,
            codex_exe: "codex.exe".to_string(),
            started_at_ms: 123456,
        };
        fs::write(
            tmp.join(BRIDGE_STATE_FILENAME),
            serde_json::to_string(&valid_state).unwrap(),
        )
        .unwrap();
        assert_eq!(discover_bridge_in_dir(&tmp), Some(valid_state.clone()));

        let dead_state = CodexBridgeState {
            codex_pid: u32::MAX,
            ..valid_state
        };
        fs::write(
            tmp.join(BRIDGE_STATE_FILENAME),
            serde_json::to_string(&dead_state).unwrap(),
        )
        .unwrap();
        assert_eq!(discover_bridge_in_dir(&tmp), None);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn loopback_ws_client_roundtrip_auth_ping_fragment_and_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req_buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                let n = sock.read(&mut tmp).unwrap();
                if n == 0 {
                    return;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_str = String::from_utf8_lossy(&req_buf);
            assert!(req_str.contains("Authorization: Bearer tok-xyz"));
            let ws_key = req_str
                .lines()
                .find_map(|l| {
                    l.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key"))
                        .map(|(_, v)| v.trim().to_string())
                })
                .unwrap();
            let mut accept_src = ws_key.into_bytes();
            accept_src.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
            let accept = base64::engine::general_purpose::STANDARD.encode(sha1_digest(&accept_src));
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).unwrap();

            // Read one client message and echo ping + fragmented response
            let mut in_buf = Vec::new();
            let client_frame = loop {
                if let Some(res) = try_consume_frame(&mut in_buf) {
                    break res.unwrap();
                }
                let n = sock.read(&mut tmp).unwrap();
                assert!(n > 0);
                in_buf.extend_from_slice(&tmp[..n]);
            };
            assert_eq!(String::from_utf8(client_frame.payload).unwrap(), r#"{"hello":"world"}"#);

            // Send Ping + 2 fragments together in one burst
            let mut burst = encode_server_frame(true, 0x9, b"hb");
            burst.extend_from_slice(&encode_server_frame(false, 0x1, b"part1-"));
            burst.extend_from_slice(&encode_server_frame(true, 0x0, b"part2"));
            sock.write_all(&burst).unwrap();
            sock.flush().unwrap();

            // Expect auto-pong back
            let pong = loop {
                if let Some(res) = try_consume_frame(&mut in_buf) {
                    break res.unwrap();
                }
                let n = sock.read(&mut tmp).unwrap();
                assert!(n > 0);
                in_buf.extend_from_slice(&tmp[..n]);
            };
            assert_eq!(pong.opcode, 0xA);
            assert_eq!(pong.payload, b"hb");

            // Keep socket open briefly so client sees clean read timeout Ok(None)
            std::thread::sleep(Duration::from_millis(260));
            let _ = sock.write_all(&encode_server_frame(true, 0x8, &[]));
        });

        let mut client =
            LoopbackWsClient::connect(&format!("ws://127.0.0.1:{port}"), Some("tok-xyz"))
                .expect("ws connect");
        client
            .send_json(&serde_json::json!({"hello": "world"}))
            .unwrap();
        let msg = client
            .try_recv_text(Duration::from_secs(2))
            .unwrap()
            .expect("reassembled text");
        assert_eq!(msg, "part1-part2");
        let timeout_res = client.try_recv_text(Duration::from_millis(80)).unwrap();
        assert_eq!(timeout_res, None);
        server.join().unwrap();
    }

    #[test]
    fn codex_cli_path_conflict_and_ownership_checks() {
        assert!(is_atp_bridge_cli_path(
            r"C:\Users\Alice\AppData\Local\AnythingToPrompt\bin\atp-codex-bridge.exe"
        ));
        assert!(!is_atp_bridge_cli_path(r"C:\custom\codex.exe"));
        assert_eq!(inspect_user_codex_cli_path_conflict(None), None);
        assert_eq!(inspect_user_codex_cli_path_conflict(Some("   ")), None);
        assert_eq!(
            inspect_user_codex_cli_path_conflict(Some(
                r"C:\Local\AnythingToPrompt\bin\atp-codex-bridge.exe"
            )),
            None
        );
        assert_eq!(
            inspect_user_codex_cli_path_conflict(Some(r" D:\tools\my-codex.exe ")),
            Some(r"D:\tools\my-codex.exe".to_string())
        );
    }

    #[test]
    fn appmodel_registry_codex_lookup_does_not_panic_and_validates_if_present() {
        if let Some(p) = find_codex_exe_from_appmodel_registry() {
            assert!(p.is_file());
            assert_eq!(
                p.file_name().and_then(|n| n.to_str()).map(|s| s.to_ascii_lowercase()),
                Some("codex.exe".to_string())
            );
        }
    }
}
