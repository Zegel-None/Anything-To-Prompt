use crate::elevation::{is_elevated, spawn_medium};
use crate::win32_util::{current_user_sid_string, to_wide, KillOnDropJob};
use anyhow::{anyhow, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_PENDING,
    ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
    CREATE_NO_WINDOW, PROCESS_SYNCHRONIZE,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerChannel {
    OfficeSta,
    CadSta,
    ShellMisc,
}

impl BrokerChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OfficeSta => "office_sta",
            Self::CadSta => "cad_sta",
            Self::ShellMisc => "shell_misc",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComScriptReq {
    pub prog_id: String,
    pub target_pid: Option<u32>,
    pub script: String,
    pub timeout_ms: u64,
    #[serde(default)]
    pub cache_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BrokerRequest {
    Ping,
    OfficeCom(ComScriptReq),
    VisioCom(ComScriptReq),
    AutoCadCom(ComScriptReq),
    ShellSelection {
        hwnd: isize,
        class_name: String,
    },
    ExplorerFolder {
        hwnd: isize,
        class_name: String,
    },
    RunPs51 {
        script: String,
        timeout_ms: u64,
    },
    SolidWorksPick {
        screen_x: Option<i32>,
        screen_y: Option<i32>,
        allow_viewport_ray: bool,
        #[serde(default)]
        pick_mode: String,
        timeout_ms: u64,
    },
    Spawn {
        exe: String,
        args: Vec<String>,
        cwd: Option<String>,
        hidden: bool,
    },
    SpawnWithLog {
        exe: String,
        args: Vec<String>,
        cwd: Option<String>,
        log_path: String,
        hidden: bool,
    },
    OpenShellPath {
        path: String,
    },
    StartHarnessTurn {
        turn_id: String,
        harness: String,
        exe: String,
        #[serde(default)]
        acp_args: Vec<String>,
        cwd: Option<String>,
        project_id: Option<String>,
        session_id: Option<String>,
        #[serde(default)]
        session_title: Option<String>,
        #[serde(default)]
        permission_mode: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        sandbox_mode: Option<String>,
        #[serde(default)]
        execution_mode: Option<String>,
        #[serde(default)]
        fast_speed: Option<bool>,
        #[serde(default)]
        plan_mode: Option<bool>,
        #[serde(default)]
        chrome_enabled: Option<bool>,
        #[serde(default)]
        enabled_plugins: Vec<String>,
        #[serde(default)]
        attachments: Vec<crate::harness::TurnAttachment>,
        prompt: String,
        out_pipe: String,
    },
    CancelHarnessTurn {
        turn_id: String,
    },
    RespondHarnessApproval {
        approval_id: String,
        decision: String,
    },
}

impl BrokerRequest {
    /// Returns the channel pool assignment for requests routed through STA / shell channels.
    /// Returns `None` for SolidWorks, Spawn, Ping, and Harness control requests so they never
    /// enter the PowerShell STA host pool and retain their original non-blocking semantics.
    pub fn channel(&self) -> Option<BrokerChannel> {
        match self {
            Self::OfficeCom(_) | Self::VisioCom(_) => Some(BrokerChannel::OfficeSta),
            Self::AutoCadCom(_) => Some(BrokerChannel::CadSta),
            Self::ExplorerFolder { .. }
            | Self::ShellSelection { .. }
            | Self::RunPs51 { .. } => Some(BrokerChannel::ShellMisc),
            Self::Ping
            | Self::SolidWorksPick { .. }
            | Self::Spawn { .. }
            | Self::SpawnWithLog { .. }
            | Self::OpenShellPath { .. }
            | Self::StartHarnessTurn { .. }
            | Self::CancelHarnessTurn { .. }
            | Self::RespondHarnessApproval { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipeSlot {
    Channel(BrokerChannel),
    SolidWorks,
    Control,
}

impl PipeSlot {
    fn tag(self) -> &'static str {
        match self {
            Self::Channel(ch) => ch.as_str(),
            Self::SolidWorks => "solidworks",
            Self::Control => "control",
        }
    }

    fn for_request(req: &BrokerRequest) -> Self {
        if let Some(ch) = req.channel() {
            Self::Channel(ch)
        } else if matches!(req, BrokerRequest::SolidWorksPick { .. }) {
            Self::SolidWorks
        } else {
            Self::Control
        }
    }

    fn for_request_on(channel: BrokerChannel, req: &BrokerRequest) -> Self {
        match req {
            BrokerRequest::Spawn { .. }
            | BrokerRequest::SpawnWithLog { .. }
            | BrokerRequest::OpenShellPath { .. }
            | BrokerRequest::StartHarnessTurn { .. }
            | BrokerRequest::CancelHarnessTurn { .. }
            | BrokerRequest::RespondHarnessApproval { .. } => Self::Control,
            BrokerRequest::SolidWorksPick { .. } => Self::SolidWorks,
            _ => Self::Channel(channel),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerResponse {
    pub ok: bool,
    pub paths: Vec<String>,
    pub text: String,
    pub pid: Option<u32>,
    pub error: Option<String>,
}

impl BrokerResponse {
    pub fn ok_text(text: String) -> Self {
        Self {
            ok: true,
            paths: Vec::new(),
            text,
            pid: None,
            error: None,
        }
    }

    pub fn ok_paths(paths: Vec<String>) -> Self {
        Self {
            ok: true,
            paths,
            text: String::new(),
            pid: None,
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            paths: Vec::new(),
            text: String::new(),
            pid: None,
            error: Some(msg.into()),
        }
    }
}

fn encode_powershell_utf16le(script: &str) -> String {
    let utf16: Vec<u16> = std::ffi::OsStr::new(script).encode_wide().collect();
    let mut bytes = Vec::with_capacity(utf16.len() * 2);
    for u in utf16 {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Conservative threshold below Windows `CreateProcessW` 32,767-char command-line limit.
/// Scripts whose UTF-16LE + Base64 `-EncodedCommand` exceeds this are transparently run via a
/// RAII-cleaned UTF-8-with-BOM temp `.ps1` file so large COM scripts (e.g. Excel range / PPT
/// multi-shape pickers) never fail with `os error 206`.
const PS51_ENCODED_CMD_MAX_CHARS: usize = 20_000;

static PS51_TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn should_use_temp_ps1_file(encoded_len: usize) -> bool {
    encoded_len > PS51_ENCODED_CMD_MAX_CHARS
}

struct TempPs1Guard(std::path::PathBuf);

impl Drop for TempPs1Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_temp_ps1_utf8_bom(content: &str) -> Result<TempPs1Guard> {
    let seq = PS51_TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("dsb-ps51-{pid}-{seq}-{ts}.ps1"));
    let mut bytes = Vec::with_capacity(3 + content.len());
    // UTF-8 BOM ensures Windows PowerShell 5.1 parses CJK & Unicode literals as UTF-8.
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(content.as_bytes());
    std::fs::write(&path, &bytes)
        .with_context(|| format!("failed to write temp ps1: {}", path.display()))?;
    Ok(TempPs1Guard(path))
}

pub fn execute_ps51_local(script: &str, timeout_ms: u64) -> Result<String> {
    let wrapped = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $ErrorActionPreference = 'Stop'; {}",
        script
    );
    let encoded = encode_powershell_utf16le(&wrapped);
    let use_file = should_use_temp_ps1_file(encoded.len());
    let _temp_guard = if use_file {
        Some(write_temp_ps1_utf8_bom(&wrapped)?)
    } else {
        None
    };

    let mut cmd = Command::new("powershell.exe");
    if let Some(ref guard) = _temp_guard {
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&guard.0);
    } else {
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ]);
    }
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!(
                "failed to spawn powershell.exe (encoded_len={}, via_file={})",
                encoded.len(),
                use_file
            )
        })?;

    // Drain stdout & stderr concurrently on background threads so large Explorer multi-select
    // outputs (>4KB pipe buffer) NEVER deadlock PowerShell before `try_wait()` completes!
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = out_pipe {
            let _ = std::io::Read::read_to_end(r, &mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = err_pipe {
            let _ = std::io::Read::read_to_end(r, &mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(250));
    loop {
        match child.try_wait()? {
            Some(status) => {
                let out_bytes = out_thread.join().unwrap_or_default();
                let err_bytes = err_thread.join().unwrap_or_default();
                let stdout = String::from_utf8_lossy(&out_bytes).trim().to_string();
                if !stdout.is_empty() || status.success() {
                    return Ok(stdout);
                }
                let stderr = String::from_utf8_lossy(&err_bytes).trim().to_string();
                return Err(anyhow!("powershell error: {stderr}"));
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_thread.join();
                    let _ = err_thread.join();
                    return Err(anyhow!("powershell script timed out after {timeout_ms}ms"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

const STA_READY_SENTINEL: &str = "__ATP_STA_READY__";
const STA_RESP_SENTINEL: &str = "__ATP_STA_RESP__ ";
const STA_HOST_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const STA_STDERR_MAX_BYTES: usize = 4096;

/// Single-line bootstrap injected into `powershell.exe ... -STA -Command -`.
/// Reads base64-encoded UTF-8 JSON request frames line-by-line, dot-sources each script in
/// global scope so `$global:` COM caches survive across calls, and writes UTF-8 no-BOM
/// sentinel-prefixed JSON response frames back to stdout.
const PS51_STA_BOOTSTRAP_SCRIPT: &str = concat!(
    "$__atp_u = New-Object System.Text.UTF8Encoding($false); ",
    "[Console]::InputEncoding = $__atp_u; ",
    "[Console]::OutputEncoding = $__atp_u; ",
    "$OutputEncoding = $__atp_u; ",
    "$__atp_w = New-Object System.IO.StreamWriter([Console]::OpenStandardOutput(), $__atp_u); ",
    "$__atp_w.AutoFlush = $true; ",
    "$global:ATP_COM_CACHE = @{}; ",
    "$__atp_w.WriteLine('__ATP_STA_READY__'); ",
    "while ($null -ne ($__atp_line = [Console]::In.ReadLine())) { ",
    "if ([string]::IsNullOrWhiteSpace($__atp_line)) { continue }; ",
    "$__atp_id = 0; $__atp_ok = $true; $__atp_out = ''; $__atp_err = $null; ",
    "try { ",
    "$__atp_raw = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String($__atp_line)); ",
    "$__atp_req = $__atp_raw | ConvertFrom-Json; ",
    "$__atp_id = [int64]$__atp_req.id; ",
    "$global:ATP_PROG_ID = $__atp_req.prog_id; ",
    "$global:ATP_TARGET_PID = $__atp_req.target_pid; ",
    "$global:ATP_CACHE_KEY = $__atp_req.cache_key; ",
    "$ErrorActionPreference = 'Stop'; ",
    "$__atp_items = @(. ([ScriptBlock]::Create([string]$__atp_req.script))); ",
    "$__atp_parts = New-Object System.Collections.Generic.List[string]; ",
    "foreach ($__atp_it in $__atp_items) { if ($null -ne $__atp_it) { $__atp_parts.Add([string]$__atp_it) } }; ",
    "$__atp_out = [string]::Join(\"`n\", $__atp_parts.ToArray()) ",
    "} catch { ",
    "$__atp_ok = $false; ",
    "$__atp_err = if ($_.Exception -and $_.Exception.Message) { [string]$_.Exception.Message } else { [string]$_ } ",
    "}; ",
    "$__atp_payload = ConvertTo-Json -InputObject ([ordered]@{ id = $__atp_id; ok = $__atp_ok; stdout = [string]$__atp_out; error = $__atp_err }) -Compress -Depth 2; ",
    "$__atp_w.WriteLine('__ATP_STA_RESP__ ' + $__atp_payload) ",
    "}"
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StaRequestFrame {
    id: u64,
    prog_id: String,
    target_pid: Option<u32>,
    #[serde(default)]
    cache_key: Option<String>,
    script: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StaResponseFrame {
    id: u64,
    ok: bool,
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    error: Option<String>,
}

fn encode_sta_request_frame(frame: &StaRequestFrame) -> Result<String> {
    let json = serde_json::to_vec(frame).context("failed to serialize STA request frame")?;
    Ok(base64::engine::general_purpose::STANDARD.encode(json))
}

#[cfg(test)]
fn decode_sta_request_frame(encoded_line: &str) -> Result<StaRequestFrame> {
    let trimmed = encoded_line.trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .context("failed to base64-decode STA request frame")?;
    serde_json::from_slice::<StaRequestFrame>(&bytes)
        .context("failed to parse STA request frame json")
}

#[cfg(test)]
fn encode_sta_response_line(frame: &StaResponseFrame) -> Result<String> {
    let json = serde_json::to_string(frame).context("failed to serialize STA response frame")?;
    Ok(format!("{STA_RESP_SENTINEL}{json}"))
}

fn decode_sta_response_line(line: &str) -> Option<Result<StaResponseFrame>> {
    let cleaned = line
        .trim_start_matches('\u{feff}')
        .trim_end_matches(['\r', '\n']);
    let payload = cleaned.strip_prefix(STA_RESP_SENTINEL)?;
    Some(
        serde_json::from_str::<StaResponseFrame>(payload)
            .context("failed to parse STA response frame json"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StaExecError {
    Timeout(u64),
    HostExited(String),
    Protocol(String),
    Io(String),
}

impl std::fmt::Display for StaExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(ms) => write!(f, "STA host timed out after {ms}ms"),
            Self::HostExited(msg) => write!(f, "STA host exited unexpectedly: {msg}"),
            Self::Protocol(msg) => write!(f, "STA host protocol error: {msg}"),
            Self::Io(msg) => write!(f, "STA host I/O error: {msg}"),
        }
    }
}

trait StaHostBackend: Send {
    fn execute(
        &mut self,
        frame: &StaRequestFrame,
        timeout: Duration,
    ) -> std::result::Result<StaResponseFrame, StaExecError>;
    fn kill(&mut self);
}

struct Ps51StaProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout_rx: mpsc::Receiver<std::io::Result<String>>,
    stderr_tail: Arc<Mutex<String>>,
    _job: Option<KillOnDropJob>,
    killed: bool,
}

impl Ps51StaProcess {
    fn spawn(channel: BrokerChannel) -> Result<Self> {
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "-",
            ])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "failed to spawn persistent PS 5.1 STA host for {}",
                    channel.as_str()
                )
            })?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("STA host stdin pipe unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("STA host stdout pipe unavailable"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("STA host stderr pipe unavailable"))?;

        let (stdout_tx, stdout_rx) = mpsc::channel::<std::io::Result<String>>();
        let tag = channel.as_str();
        std::thread::Builder::new()
            .name(format!("atp-sta-out-{tag}"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::with_capacity(4096);
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf).into_owned();
                            if stdout_tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = stdout_tx.send(Err(e));
                            break;
                        }
                    }
                }
            })
            .context("failed to spawn STA stdout reader thread")?;

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        let stderr_tail_bg = Arc::clone(&stderr_tail);
        std::thread::Builder::new()
            .name(format!("atp-sta-err-{tag}"))
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut buf = [0u8; 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunk = String::from_utf8_lossy(&buf[..n]);
                            let mut guard = match stderr_tail_bg.lock() {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                            guard.push_str(&chunk);
                            if guard.len() > STA_STDERR_MAX_BYTES {
                                let mut cut = guard.len() - STA_STDERR_MAX_BYTES;
                                while cut < guard.len() && !guard.is_char_boundary(cut) {
                                    cut += 1;
                                }
                                guard.drain(..cut);
                            }
                        }
                    }
                }
            })
            .context("failed to spawn STA stderr drain thread")?;

        let job = KillOnDropJob::create_kill_on_close();
        if let Some(ref j) = job {
            let _ = j.assign(&child);
        }

        let bootstrap_line = format!("{PS51_STA_BOOTSTRAP_SCRIPT}\n");
        if let Err(e) = stdin
            .write_all(bootstrap_line.as_bytes())
            .and_then(|()| stdin.flush())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!("failed to inject STA bootstrap loop: {e}"));
        }

        let mut proc = Self {
            child,
            stdin: Some(stdin),
            stdout_rx,
            stderr_tail,
            _job: job,
            killed: false,
        };

        let deadline = Instant::now() + STA_HOST_STARTUP_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let err_hint = proc.stderr_snapshot();
                proc.kill_inner();
                return Err(anyhow!(
                    "STA host startup timed out after {}ms (stderr: {})",
                    STA_HOST_STARTUP_TIMEOUT.as_millis(),
                    err_hint
                ));
            }
            match proc.stdout_rx.recv_timeout(remaining) {
                Ok(Ok(line)) => {
                    let cleaned = line.trim_start_matches('\u{feff}').trim();
                    if cleaned == STA_READY_SENTINEL {
                        return Ok(proc);
                    }
                }
                Ok(Err(e)) => {
                    proc.kill_inner();
                    return Err(anyhow!("STA host stdout read failed during startup: {e}"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let err_hint = proc.stderr_snapshot();
                    proc.kill_inner();
                    return Err(anyhow!(
                        "STA host startup timed out after {}ms (stderr: {})",
                        STA_HOST_STARTUP_TIMEOUT.as_millis(),
                        err_hint
                    ));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let err_hint = proc.stderr_snapshot();
                    proc.kill_inner();
                    return Err(anyhow!(
                        "STA host exited before ready sentinel (stderr: {err_hint})"
                    ));
                }
            }
        }
    }

    fn stderr_snapshot(&self) -> String {
        let guard = match self.stderr_tail.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.trim().to_string()
    }

    fn kill_inner(&mut self) {
        if self.killed {
            return;
        }
        self.killed = true;
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Ps51StaProcess {
    fn drop(&mut self) {
        self.kill_inner();
    }
}

impl StaHostBackend for Ps51StaProcess {
    fn execute(
        &mut self,
        frame: &StaRequestFrame,
        timeout: Duration,
    ) -> std::result::Result<StaResponseFrame, StaExecError> {
        let encoded =
            encode_sta_request_frame(frame).map_err(|e| StaExecError::Protocol(e.to_string()))?;
        let line_out = format!("{encoded}\n");
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| StaExecError::HostExited("stdin closed".to_string()))?;
        stdin
            .write_all(line_out.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| StaExecError::Io(format!("write stdin failed: {e}")))?;

        let timeout_ms = timeout.as_millis().min(u64::MAX as u128) as u64;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(StaExecError::Timeout(timeout_ms));
            }
            match self.stdout_rx.recv_timeout(remaining) {
                Ok(Ok(line)) => {
                    if let Some(parsed) = decode_sta_response_line(&line) {
                        let resp = parsed.map_err(|e| StaExecError::Protocol(e.to_string()))?;
                        if resp.id != frame.id {
                            return Err(StaExecError::Protocol(format!(
                                "frame id mismatch: expected {}, got {}",
                                frame.id, resp.id
                            )));
                        }
                        return Ok(resp);
                    }
                }
                Ok(Err(e)) => return Err(StaExecError::Io(format!("read stdout failed: {e}"))),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(StaExecError::Timeout(timeout_ms));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let hint = self.stderr_snapshot();
                    return Err(StaExecError::HostExited(if hint.is_empty() {
                        "stdout EOF".to_string()
                    } else {
                        hint
                    }));
                }
            }
        }
    }

    fn kill(&mut self) {
        self.kill_inner();
    }
}

type StaHostFactory = Box<dyn Fn(BrokerChannel) -> Result<Box<dyn StaHostBackend>> + Send>;

struct StaHostSlot {
    channel: BrokerChannel,
    host: Option<Box<dyn StaHostBackend>>,
    needs_restart: bool,
    spawn_count: u64,
    next_req_id: u64,
    factory: StaHostFactory,
}

impl StaHostSlot {
    fn new(
        channel: BrokerChannel,
        factory: impl Fn(BrokerChannel) -> Result<Box<dyn StaHostBackend>> + Send + 'static,
    ) -> Self {
        Self {
            channel,
            host: None,
            needs_restart: false,
            spawn_count: 0,
            next_req_id: 1,
            factory: Box::new(factory),
        }
    }

    fn new_ps51(channel: BrokerChannel) -> Self {
        Self::new(channel, |ch| {
            let proc = Ps51StaProcess::spawn(ch)?;
            Ok(Box::new(proc) as Box<dyn StaHostBackend>)
        })
    }

    #[cfg(test)]
    fn needs_restart(&self) -> bool {
        self.needs_restart
    }

    #[cfg(test)]
    fn is_running(&self) -> bool {
        self.host.is_some()
    }

    #[cfg(test)]
    fn spawn_count(&self) -> u64 {
        self.spawn_count
    }

    fn execute_com(&mut self, req: &ComScriptReq) -> Result<StaResponseFrame> {
        if self.needs_restart {
            self.kill_and_clear(false);
        }

        if self.host.is_none() {
            let backend = (self.factory)(self.channel).with_context(|| {
                format!(
                    "failed to start persistent PS 5.1 STA host for channel {}",
                    self.channel.as_str()
                )
            })?;
            self.host = Some(backend);
            self.needs_restart = false;
            self.spawn_count += 1;
        }

        let req_id = self.next_req_id;
        self.next_req_id = self.next_req_id.wrapping_add(1).max(1);
        let frame = StaRequestFrame {
            id: req_id,
            prog_id: req.prog_id.clone(),
            target_pid: req.target_pid,
            cache_key: req.cache_key.clone(),
            script: req.script.clone(),
        };
        let timeout = Duration::from_millis(req.timeout_ms.max(1));

        let res = match self.host.as_mut() {
            Some(host) => host.execute(&frame, timeout),
            None => Err(StaExecError::HostExited("host missing".to_string())),
        };

        match res {
            Ok(resp) => Ok(resp),
            Err(err) => {
                // Immediately kill the host and defer restart until the next request.
                self.kill_and_clear(true);
                Err(anyhow!("channel {} {}", self.channel.as_str(), err))
            }
        }
    }

    fn kill_and_clear(&mut self, mark_needs_restart: bool) {
        if let Some(mut host) = self.host.take() {
            host.kill();
        }
        self.needs_restart = mark_needs_restart;
    }

    fn shutdown(&mut self) {
        self.kill_and_clear(false);
    }
}

struct StaHostPool {
    office_sta: Mutex<StaHostSlot>,
    cad_sta: Mutex<StaHostSlot>,
    shell_misc: Mutex<StaHostSlot>,
}

impl StaHostPool {
    fn new() -> Self {
        Self {
            office_sta: Mutex::new(StaHostSlot::new_ps51(BrokerChannel::OfficeSta)),
            cad_sta: Mutex::new(StaHostSlot::new_ps51(BrokerChannel::CadSta)),
            shell_misc: Mutex::new(StaHostSlot::new_ps51(BrokerChannel::ShellMisc)),
        }
    }

    fn slot(&self, channel: BrokerChannel) -> &Mutex<StaHostSlot> {
        match channel {
            BrokerChannel::OfficeSta => &self.office_sta,
            BrokerChannel::CadSta => &self.cad_sta,
            BrokerChannel::ShellMisc => &self.shell_misc,
        }
    }

    fn execute_com(&self, channel: BrokerChannel, req: &ComScriptReq) -> BrokerResponse {
        let mut guard = match self.slot(channel).lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match guard.execute_com(req) {
            Ok(resp) if resp.ok => BrokerResponse::ok_text(resp.stdout.trim().to_string()),
            Ok(resp) => BrokerResponse::err(
                resp.error
                    .unwrap_or_else(|| "STA host script execution failed".to_string()),
            ),
            Err(e) => BrokerResponse::err(e.to_string()),
        }
    }

    fn shutdown_all(&self) {
        for ch in [
            BrokerChannel::OfficeSta,
            BrokerChannel::CadSta,
            BrokerChannel::ShellMisc,
        ] {
            let mut guard = match self.slot(ch).lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.shutdown();
        }
    }
}

fn sta_host_pool() -> &'static StaHostPool {
    static POOL: OnceLock<StaHostPool> = OnceLock::new();
    POOL.get_or_init(StaHostPool::new)
}

fn shutdown_sta_hosts() {
    sta_host_pool().shutdown_all();
}

struct StaPoolShutdownGuard;

impl Drop for StaPoolShutdownGuard {
    fn drop(&mut self) {
        shutdown_sta_hosts();
    }
}

fn handle_request_in_medium(req: BrokerRequest) -> BrokerResponse {
    handle_request_in_medium_on(None, req)
}

fn handle_request_in_medium_on(
    channel_override: Option<BrokerChannel>,
    req: BrokerRequest,
) -> BrokerResponse {
    match req {
        BrokerRequest::Ping => BrokerResponse::ok_text("pong".to_string()),

        BrokerRequest::OfficeCom(com_req) => {
            let ch = channel_override.unwrap_or(BrokerChannel::OfficeSta);
            sta_host_pool().execute_com(ch, &com_req)
        }

        BrokerRequest::VisioCom(com_req) => {
            let ch = channel_override.unwrap_or(BrokerChannel::OfficeSta);
            sta_host_pool().execute_com(ch, &com_req)
        }

        BrokerRequest::AutoCadCom(com_req) => {
            let ch = channel_override.unwrap_or(BrokerChannel::CadSta);
            sta_host_pool().execute_com(ch, &com_req)
        }

        BrokerRequest::ShellSelection { hwnd, class_name } => {
            let is_desktop = matches!(class_name.as_str(), "Progman" | "WorkerW");
            let script = if is_desktop {
                r#"
$wins = $null
try {
  if ($null -eq $global:atp_shell_app) { $global:atp_shell_app = New-Object -ComObject Shell.Application }
  $wins = $global:atp_shell_app.Windows()
} catch {
  $global:atp_shell_app = New-Object -ComObject Shell.Application
  $wins = $global:atp_shell_app.Windows()
}
$loc = [ref]$null
$win = $wins.FindWindowSW(0, 0, 8, $loc, 1)
if ($null -ne $win -and $null -ne $win.Document) {
  $items = @($win.Document.SelectedItems() | ForEach-Object { $_.Path } | Where-Object { $_ })
  ConvertTo-Json -InputObject $items -Compress
} else {
  '[]'
}
"#
                .to_string()
            } else {
                format!(
                    r#"
$targetHwnd = [int64]{hwnd}
$wins = $null
try {{
  if ($null -eq $global:atp_shell_app) {{ $global:atp_shell_app = New-Object -ComObject Shell.Application }}
  $wins = $global:atp_shell_app.Windows()
}} catch {{
  $global:atp_shell_app = New-Object -ComObject Shell.Application
  $wins = $global:atp_shell_app.Windows()
}}
$out = @()
foreach ($w in $wins) {{
  try {{
    if ([int64]$w.HWND -eq $targetHwnd -and $null -ne $w.Document) {{
      $out = @($w.Document.SelectedItems() | ForEach-Object {{ $_.Path }} | Where-Object {{ $_ }})
      break
    }}
  }} catch {{}}
}}
ConvertTo-Json -InputObject $out -Compress
"#
                )
            };

            let ch = channel_override.unwrap_or(BrokerChannel::ShellMisc);
            let resp = sta_host_pool().execute_com(
                ch,
                &ComScriptReq {
                    prog_id: "Shell.Application".to_string(),
                    target_pid: None,
                    script,
                    timeout_ms: 1400,
                    cache_key: Some("shell_application".to_string()),
                },
            );
            if resp.ok {
                let paths = parse_json_string_list(&resp.text);
                BrokerResponse::ok_paths(paths)
            } else {
                resp
            }
        }

        BrokerRequest::ExplorerFolder { hwnd, class_name } => {
            if matches!(class_name.as_str(), "Progman" | "WorkerW") {
                if let Some(desktop) = dirs::desktop_dir() {
                    return BrokerResponse::ok_text(desktop.to_string_lossy().to_string());
                }
            }
            let script = format!(
                r#"
$targetHwnd = [int64]{hwnd}
$wins = $null
try {{
  if ($null -eq $global:atp_shell_app) {{ $global:atp_shell_app = New-Object -ComObject Shell.Application }}
  $wins = $global:atp_shell_app.Windows()
}} catch {{
  $global:atp_shell_app = New-Object -ComObject Shell.Application
  $wins = $global:atp_shell_app.Windows()
}}
foreach ($w in $wins) {{
  try {{
    if ([int64]$w.HWND -eq $targetHwnd -and $null -ne $w.Document -and $null -ne $w.Document.Folder) {{
      Write-Output $w.Document.Folder.Self.Path
      break
    }}
  }} catch {{}}
}}
"#
            );
            let ch = channel_override.unwrap_or(BrokerChannel::ShellMisc);
            sta_host_pool().execute_com(
                ch,
                &ComScriptReq {
                    prog_id: "Shell.Application".to_string(),
                    target_pid: None,
                    script,
                    timeout_ms: 1200,
                    cache_key: Some("shell_application".to_string()),
                },
            )
        }

        BrokerRequest::RunPs51 { script, timeout_ms } => {
            match execute_ps51_local(&script, timeout_ms) {
                Ok(text) => BrokerResponse::ok_text(text),
                Err(e) => BrokerResponse::err(e.to_string()),
            }
        }

        BrokerRequest::SolidWorksPick {
            screen_x,
            screen_y,
            allow_viewport_ray,
            pick_mode,
            timeout_ms,
        } => {
            let pos = screen_x.zip(screen_y);
            let mode = if !pick_mode.trim().is_empty() {
                crate::pick::adapters::solidworks::SwPickMode::parse(&pick_mode)
            } else if allow_viewport_ray {
                crate::pick::adapters::solidworks::SwPickMode::Auto
            } else {
                crate::pick::adapters::solidworks::SwPickMode::CurrentSelectionOnly
            };
            let outcome = crate::pick::adapters::solidworks_com::probe_solidworks_in_medium(
                pos,
                mode,
                timeout_ms,
            );
            match serde_json::to_string(&outcome) {
                Ok(json) => BrokerResponse::ok_text(json),
                Err(e) => BrokerResponse::err(format!("solidworks serialize failed: {e}")),
            }
        }

        BrokerRequest::Spawn {
            exe,
            args,
            cwd,
            hidden,
        } => {
            let cwd_path = cwd.as_deref().map(Path::new);
            match spawn_medium(Path::new(&exe), &args, cwd_path, hidden) {
                Ok(pid) => BrokerResponse {
                    ok: true,
                    paths: Vec::new(),
                    text: String::new(),
                    pid: Some(pid),
                    error: None,
                },
                Err(e) => BrokerResponse::err(e.to_string()),
            }
        }

        BrokerRequest::SpawnWithLog {
            exe,
            args,
            cwd,
            log_path,
            hidden,
        } => {
            let mut cmd = match crate::win32_util::build_safe_command(Path::new(&exe), &args) {
                Ok(c) => c,
                Err(e) => return BrokerResponse::err(e.to_string()),
            };
            if let Some(ref dir) = cwd {
                if !dir.trim().is_empty() {
                    cmd.current_dir(dir);
                }
            }
            if hidden {
                cmd.creation_flags(CREATE_NO_WINDOW.0);
            }
            let log_p = Path::new(&log_path);
            if let Some(parent) = log_p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let log_file = match OpenOptions::new().create(true).append(true).open(log_p) {
                Ok(f) => f,
                Err(e) => return BrokerResponse::err(format!("open log failed: {e}")),
            };
            let log_err = match log_file.try_clone() {
                Ok(f) => f,
                Err(e) => return BrokerResponse::err(format!("clone log handle failed: {e}")),
            };
            cmd.stdin(Stdio::null())
                .stdout(Stdio::from(log_file))
                .stderr(Stdio::from(log_err));
            match cmd.spawn() {
                Ok(child) => BrokerResponse {
                    ok: true,
                    paths: Vec::new(),
                    text: String::new(),
                    pid: Some(child.id()),
                    error: None,
                },
                Err(e) => BrokerResponse::err(format!("spawn failed: {e}")),
            }
        }

        BrokerRequest::OpenShellPath { path } => {
            let trimmed = path.trim();
            if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
                return BrokerResponse::err("无效路径");
            }
            let p = Path::new(trimmed);
            if !p.exists() {
                return BrokerResponse::err("目标路径不存在");
            }
            let verb_w = to_wide("open");
            let target_w = to_wide(trimmed);
            let cwd_w = p
                .parent()
                .filter(|parent| parent.is_dir())
                .map(|parent| to_wide(&parent.to_string_lossy()));
            let res = unsafe {
                windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    PCWSTR(verb_w.as_ptr()),
                    PCWSTR(target_w.as_ptr()),
                    PCWSTR::null(),
                    cwd_w
                        .as_ref()
                        .map(|v| PCWSTR(v.as_ptr()))
                        .unwrap_or(PCWSTR::null()),
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                )
            };
            if (res.0 as isize) > 32 {
                BrokerResponse::ok_text(String::new())
            } else {
                BrokerResponse::err(format!("ShellExecuteW failed (code={})", res.0 as isize))
            }
        }

        BrokerRequest::StartHarnessTurn {
            turn_id,
            harness,
            exe,
            acp_args,
            cwd,
            project_id,
            session_id,
            session_title,
            permission_mode,
            model,
            effort,
            sandbox_mode,
            execution_mode,
            fast_speed,
            plan_mode,
            chrome_enabled,
            enabled_plugins,
            attachments,
            prompt,
            out_pipe,
        } => {
            match std::thread::Builder::new()
                .name(format!("med-harness-{harness}"))
                .spawn(move || {
                    crate::harness::execute_harness_turn_in_medium(
                        crate::harness::MediumTurnParams {
                            turn_id,
                            harness,
                            exe,
                            acp_args,
                            cwd,
                            project_id,
                            session_id,
                            session_title,
                            permission_mode,
                            model,
                            effort,
                            sandbox_mode,
                            execution_mode,
                            fast_speed,
                            plan_mode,
                            chrome_enabled,
                            enabled_plugins,
                            attachments,
                            prompt,
                            out_pipe,
                        },
                    );
                }) {
                Ok(_) => BrokerResponse::ok_text("started".to_string()),
                Err(e) => BrokerResponse::err(format!("failed to spawn harness worker: {e}")),
            }
        }

        BrokerRequest::CancelHarnessTurn { turn_id } => {
            let killed = crate::harness::kill_turn_pid_in_medium(&turn_id);
            BrokerResponse::ok_text(if killed { "killed" } else { "not_found" }.to_string())
        }

        BrokerRequest::RespondHarnessApproval {
            approval_id,
            decision,
        } => {
            let ok = crate::harness::resolve_approval_in_medium(&approval_id, &decision);
            if ok {
                BrokerResponse::ok_text("resolved".to_string())
            } else {
                BrokerResponse::err("approval request not found or expired")
            }
        }
    }
}

fn parse_json_string_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Vec::new();
    }
    if let Ok(vec) = serde_json::from_str::<Vec<String>>(trimmed) {
        return vec;
    }
    if let Ok(single) = serde_json::from_str::<String>(trimmed) {
        if !single.is_empty() {
            return vec![single];
        }
    }
    Vec::new()
}

/// Entry point when invoked as `anything-to-prompt.exe --broker <pipe_name>` at medium integrity.
pub fn run_broker_client(pipe_name: &str) -> Result<()> {
    let _sta_shutdown_guard = StaPoolShutdownGuard;
    // Ensure the medium-integrity broker sees identical Per-Monitor DPI physical pixel coordinates
    // as the elevated main process (critical for SolidWorks 3D viewport ray-pick at 125–200% DPI).
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    let full_pipe = if pipe_name.starts_with(r"\\.\pipe\") {
        pipe_name.to_string()
    } else {
        format!(r"\\.\pipe\{pipe_name}")
    };

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(0)
        .open(&full_pipe)
        .with_context(|| format!("failed to connect broker pipe {full_pipe}"))?;

    let writer_file = file.try_clone().context("failed to clone pipe handle")?;
    let mut reader = BufReader::new(file);
    let mut writer = writer_file;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<BrokerRequest>(trimmed) {
            Ok(req) => handle_request_in_medium(req),
            Err(e) => BrokerResponse::err(format!("invalid broker json: {e}")),
        };
        let encoded = serde_json::to_string(&resp)? + "\n";
        writer.write_all(encoded.as_bytes())?;
        writer.flush()?;
    }
    Ok(())
}

struct ActivePipeConn {
    raw_handle: HANDLE,
    read_event: HANDLE,
    write_event: HANDLE,
    read_buf: Vec<u8>,
    _job: Option<KillOnDropJob>,
}

impl ActivePipeConn {
    fn write_all_timeout(&mut self, mut data: &[u8], timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        while !data.is_empty() {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(anyhow!("broker pipe write timed out"));
            }
            let rem_ms = rem.as_millis().min(u32::MAX as u128) as u32;
            unsafe {
                let _ = ResetEvent(self.write_event);
                let mut ov = OVERLAPPED {
                    hEvent: self.write_event,
                    ..Default::default()
                };
                let mut written = 0u32;
                let wait = match WriteFile(self.raw_handle, Some(data), None, Some(&mut ov)) {
                    Ok(()) => false,
                    Err(e) if is_win32_err(&e, ERROR_IO_PENDING) => true,
                    Err(e) => return Err(anyhow!("broker pipe WriteFile failed: {e}")),
                };
                if wait {
                    let w = WaitForSingleObject(self.write_event, rem_ms);
                    if w != WAIT_OBJECT_0 {
                        let _ = CancelIoEx(self.raw_handle, Some(&ov));
                        let mut cancelled = 0u32;
                        let _ = GetOverlappedResult(self.raw_handle, &ov, &mut cancelled, true);
                        return Err(anyhow!("broker pipe write timed out after {rem_ms}ms"));
                    }
                }
                GetOverlappedResult(self.raw_handle, &ov, &mut written, false)
                    .map_err(|e| anyhow!("broker pipe GetOverlappedResult(write) failed: {e}"))?;
                if written == 0 {
                    return Err(anyhow!("broker pipe wrote 0 bytes"));
                }
                data = &data[written as usize..];
            }
        }
        Ok(())
    }

    fn read_line_timeout(&mut self, timeout: Duration) -> Result<String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(nl_pos) = self.read_buf.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = self.read_buf.drain(..=nl_pos).collect();
                return String::from_utf8(line_bytes)
                    .map_err(|e| anyhow!("broker pipe non-utf8 response: {e}"));
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(anyhow!("broker pipe read timed out"));
            }
            let rem_ms = rem.as_millis().min(u32::MAX as u128) as u32;
            let mut chunk = [0u8; 8192];
            unsafe {
                let _ = ResetEvent(self.read_event);
                let mut ov = OVERLAPPED {
                    hEvent: self.read_event,
                    ..Default::default()
                };
                let mut bytes_read = 0u32;
                let wait = match ReadFile(self.raw_handle, Some(&mut chunk), None, Some(&mut ov)) {
                    Ok(()) => false,
                    Err(e) if is_win32_err(&e, ERROR_IO_PENDING) => true,
                    Err(e) if is_pipe_eof_err(&e) => {
                        if self.read_buf.is_empty() {
                            return Err(anyhow!("broker pipe closed EOF"));
                        }
                        let rest = std::mem::take(&mut self.read_buf);
                        return String::from_utf8(rest)
                            .map_err(|err| anyhow!("broker pipe non-utf8 response: {err}"));
                    }
                    Err(e) => return Err(anyhow!("broker pipe ReadFile failed: {e}")),
                };
                if wait {
                    let w = WaitForSingleObject(self.read_event, rem_ms);
                    if w != WAIT_OBJECT_0 {
                        let _ = CancelIoEx(self.raw_handle, Some(&ov));
                        let mut cancelled = 0u32;
                        let _ = GetOverlappedResult(self.raw_handle, &ov, &mut cancelled, true);
                        return Err(anyhow!("broker pipe read timed out after {rem_ms}ms"));
                    }
                }
                match GetOverlappedResult(self.raw_handle, &ov, &mut bytes_read, false) {
                    Ok(()) => {
                        if bytes_read == 0 {
                            if self.read_buf.is_empty() {
                                return Err(anyhow!("broker pipe closed EOF"));
                            }
                            let rest = std::mem::take(&mut self.read_buf);
                            return String::from_utf8(rest)
                                .map_err(|err| anyhow!("broker pipe non-utf8 response: {err}"));
                        }
                        self.read_buf.extend_from_slice(&chunk[..bytes_read as usize]);
                    }
                    Err(e) if is_pipe_eof_err(&e) => {
                        if self.read_buf.is_empty() {
                            return Err(anyhow!("broker pipe closed EOF"));
                        }
                        let rest = std::mem::take(&mut self.read_buf);
                        return String::from_utf8(rest)
                            .map_err(|err| anyhow!("broker pipe non-utf8 response: {err}"));
                    }
                    Err(e) => return Err(anyhow!("broker pipe GetOverlappedResult(read) failed: {e}")),
                }
            }
        }
    }
}

impl Drop for ActivePipeConn {
    fn drop(&mut self) {
        unsafe {
            let _ = CancelIoEx(self.raw_handle, None);
            let _ = DisconnectNamedPipe(self.raw_handle);
            let _ = CloseHandle(self.read_event);
            let _ = CloseHandle(self.write_event);
            let _ = CloseHandle(self.raw_handle);
        }
    }
}

const ONESHOT_PIPE_ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);

fn is_win32_err(err: &windows::core::Error, win_code: windows::Win32::Foundation::WIN32_ERROR) -> bool {
    let expected = windows::core::HRESULT::from_win32(win_code.0);
    err.code() == expected
}

fn is_pipe_eof_err(err: &windows::core::Error) -> bool {
    is_win32_err(err, ERROR_BROKEN_PIPE)
        || is_win32_err(err, ERROR_HANDLE_EOF)
        || is_win32_err(err, ERROR_PIPE_NOT_CONNECTED)
}

fn win32_error_to_io(err: windows::core::Error) -> std::io::Error {
    let raw = err.code().0 as u32;
    let os_code = if (raw & 0xFFFF_0000) == 0x8007_0000 {
        (raw & 0xFFFF) as i32
    } else {
        err.code().0
    };
    std::io::Error::from_raw_os_error(os_code)
}

/// Win32 overlapped reader wrapper for a `FILE_FLAG_OVERLAPPED` Named Pipe handle.
/// Using `ReadFile` with `lpNumberOfBytesRead = None` and an explicit `OVERLAPPED` +
/// manual-reset event + `GetOverlappedResult` satisfies Win32 overlapped I/O rules.
pub struct OverlappedPipeReader {
    raw_handle: HANDLE,
    event: HANDLE,
}

unsafe impl Send for OverlappedPipeReader {}

impl Read for OverlappedPipeReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        unsafe {
            let _ = ResetEvent(self.event);
            let mut ov = OVERLAPPED {
                hEvent: self.event,
                ..Default::default()
            };
            let mut bytes_read = 0u32;
            let wait = match ReadFile(self.raw_handle, Some(buf), None, Some(&mut ov)) {
                Ok(()) => false,
                Err(e) if is_win32_err(&e, ERROR_IO_PENDING) => true,
                Err(e) if is_pipe_eof_err(&e) => return Ok(0),
                Err(e) => return Err(win32_error_to_io(e)),
            };
            match GetOverlappedResult(self.raw_handle, &ov, &mut bytes_read, wait) {
                Ok(()) => Ok(bytes_read as usize),
                Err(e) if is_pipe_eof_err(&e) => Ok(0),
                Err(e) => Err(win32_error_to_io(e)),
            }
        }
    }
}

impl Drop for OverlappedPipeReader {
    fn drop(&mut self) {
        unsafe {
            let _ = DisconnectNamedPipe(self.raw_handle);
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.raw_handle);
        }
    }
}

pub struct OneshotReadPipe {
    raw_handle: HANDLE,
}

unsafe impl Send for OneshotReadPipe {}

impl OneshotReadPipe {
    pub fn accept_and_read(self) -> Result<BufReader<OverlappedPipeReader>> {
        self.accept_and_read_timeout(ONESHOT_PIPE_ACCEPT_TIMEOUT)
    }

    pub fn accept_and_read_timeout(self, timeout: Duration) -> Result<BufReader<OverlappedPipeReader>> {
        let handle = self.raw_handle;
        std::mem::forget(self);
        unsafe {
            let event = match CreateEventW(None, true, false, None) {
                Ok(ev) => ev,
                Err(e) => {
                    let _ = CloseHandle(handle);
                    return Err(anyhow!("CreateEventW(stream pipe) failed: {e}"));
                }
            };
            let mut ov = OVERLAPPED {
                hEvent: event,
                ..Default::default()
            };
            let connect_res = ConnectNamedPipe(handle, Some(&mut ov));
            let connected = match connect_res {
                Ok(()) => Ok(()),
                Err(e) if is_win32_err(&e, ERROR_PIPE_CONNECTED) => Ok(()),
                Err(e) if is_win32_err(&e, ERROR_IO_PENDING) => {
                    let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
                    let wait = WaitForSingleObject(event, timeout_ms);
                    if wait == WAIT_OBJECT_0 {
                        let mut transferred = 0u32;
                        GetOverlappedResult(handle, &ov, &mut transferred, false)
                            .map_err(|err| anyhow!("GetOverlappedResult(ConnectNamedPipe) failed: {err}"))
                    } else {
                        // Cancel pending overlapped I/O and wait until kernel drops `ov` before returning.
                        let _ = CancelIoEx(handle, Some(&ov));
                        let mut transferred = 0u32;
                        let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                        Err(anyhow!(
                            "ConnectNamedPipe(stream) timed out after {timeout_ms}ms"
                        ))
                    }
                }
                Err(e) => Err(anyhow!("ConnectNamedPipe(stream) failed: {e}")),
            };
            if let Err(err) = connected {
                let _ = CloseHandle(event);
                let _ = CloseHandle(handle);
                return Err(err);
            }
            let _ = ResetEvent(event);
            Ok(BufReader::new(OverlappedPipeReader {
                raw_handle: handle,
                event,
            }))
        }
    }
}

impl Drop for OneshotReadPipe {
    fn drop(&mut self) {
        if self.raw_handle != INVALID_HANDLE_VALUE && !self.raw_handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.raw_handle);
            }
        }
    }
}

pub struct BrokerClient {
    elevated: bool,
    office_sta_conn: Mutex<Option<ActivePipeConn>>,
    cad_sta_conn: Mutex<Option<ActivePipeConn>>,
    shell_misc_conn: Mutex<Option<ActivePipeConn>>,
    solidworks_conn: Mutex<Option<ActivePipeConn>>,
    control_conn: Mutex<Option<ActivePipeConn>>,
}

unsafe impl Send for BrokerClient {}
unsafe impl Sync for BrokerClient {}

impl Default for BrokerClient {
    fn default() -> Self {
        Self::new()
    }
}

impl BrokerClient {
    pub fn new() -> Self {
        Self {
            elevated: if cfg!(test) { false } else { is_elevated() },
            office_sta_conn: Mutex::new(None),
            cad_sta_conn: Mutex::new(None),
            shell_misc_conn: Mutex::new(None),
            solidworks_conn: Mutex::new(None),
            control_conn: Mutex::new(None),
        }
    }

    fn slot_conn(&self, slot: PipeSlot) -> &Mutex<Option<ActivePipeConn>> {
        match slot {
            PipeSlot::Channel(BrokerChannel::OfficeSta) => &self.office_sta_conn,
            PipeSlot::Channel(BrokerChannel::CadSta) => &self.cad_sta_conn,
            PipeSlot::Channel(BrokerChannel::ShellMisc) => &self.shell_misc_conn,
            PipeSlot::SolidWorks => &self.solidworks_conn,
            PipeSlot::Control => &self.control_conn,
        }
    }

    pub fn shutdown_all(&self) {
        for slot in [
            &self.office_sta_conn,
            &self.cad_sta_conn,
            &self.shell_misc_conn,
            &self.solidworks_conn,
            &self.control_conn,
        ] {
            if let Ok(mut guard) = slot.lock() {
                *guard = None;
            }
        }
        shutdown_sta_hosts();
    }

    pub fn create_oneshot_read_pipe(&self, tag: &str) -> Result<(String, OneshotReadPipe)> {
        static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);
        let safe_tag: String = tag
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(32)
            .collect();
        let seq = PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pipe_short = format!(
            "anything-to-prompt-stream-{}-{}-{}-{seq}",
            std::process::id(),
            safe_tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let full_pipe = format!(r"\\.\pipe\{pipe_short}");
        let pipe_w = to_wide(&full_pipe);
        let trustee = current_user_sid_string().unwrap_or_else(|| "AU".to_string());
        let sddl = format!("D:(A;;GA;;;{trustee})S:(ML;;NW;;;ME)");
        let sddl_w = to_wide(&sddl);

        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl_w.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .context("ConvertStringSecurityDescriptorToSecurityDescriptorW failed for stream pipe")?;

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };

            let pipe_handle = CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                5000,
                Some(&sa),
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));

            if pipe_handle == INVALID_HANDLE_VALUE || pipe_handle.0.is_null() {
                return Err(anyhow!("CreateNamedPipeW failed for {full_pipe}"));
            }

            Ok((
                pipe_short,
                OneshotReadPipe {
                    raw_handle: pipe_handle,
                },
            ))
        }
    }

    pub fn call(&self, req: BrokerRequest) -> BrokerResponse {
        let slot = PipeSlot::for_request(&req);
        self.call_slot(slot, req)
    }

    pub fn call_on(&self, channel: BrokerChannel, req: BrokerRequest) -> BrokerResponse {
        let slot = PipeSlot::for_request_on(channel, &req);
        self.call_slot(slot, req)
    }

    pub fn call_office_com(&self, req: ComScriptReq) -> BrokerResponse {
        self.call_on(BrokerChannel::OfficeSta, BrokerRequest::OfficeCom(req))
    }

    pub fn call_visio_com(&self, req: ComScriptReq) -> BrokerResponse {
        self.call_on(BrokerChannel::OfficeSta, BrokerRequest::VisioCom(req))
    }

    pub fn call_autocad_com(&self, req: ComScriptReq) -> BrokerResponse {
        self.call_on(BrokerChannel::CadSta, BrokerRequest::AutoCadCom(req))
    }

    fn call_slot(&self, slot: PipeSlot, req: BrokerRequest) -> BrokerResponse {
        if !self.elevated {
            let channel_override = match slot {
                PipeSlot::Channel(ch) => Some(ch),
                PipeSlot::SolidWorks | PipeSlot::Control => None,
            };
            return handle_request_in_medium_on(channel_override, req);
        }

        let mut guard = match self.slot_conn(slot).lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        let is_non_idempotent = matches!(req, BrokerRequest::StartHarnessTurn { .. });
        let max_attempts = if is_non_idempotent { 1 } else { 2 };

        for attempt in 0..max_attempts {
            if guard.is_none() {
                match Self::spawn_and_connect_pipe(slot.tag()) {
                    Ok(c) => *guard = Some(c),
                    Err(e) => {
                        log::warn!(
                            "Failed to start medium broker [{}] (attempt {attempt}): {e}",
                            slot.tag()
                        );
                        if attempt + 1 >= max_attempts {
                            return BrokerResponse::err(e.to_string());
                        }
                        continue;
                    }
                }
            }

            if let Some(conn) = guard.as_mut() {
                match Self::roundtrip(conn, &req) {
                    Ok(resp) => return resp,
                    Err(e) => {
                        log::warn!(
                            "Broker pipe [{}] roundtrip failed (restarting): {e}",
                            slot.tag()
                        );
                        *guard = None;
                        if is_non_idempotent {
                            return BrokerResponse::err(format!("broker roundtrip error: {e}"));
                        }
                    }
                }
            }
        }

        BrokerResponse::err("medium broker unavailable")
    }

    fn roundtrip_timeout_for(req: &BrokerRequest) -> Duration {
        let base_ms = match req {
            BrokerRequest::OfficeCom(c)
            | BrokerRequest::VisioCom(c)
            | BrokerRequest::AutoCadCom(c) => c.timeout_ms,
            BrokerRequest::RunPs51 { timeout_ms, .. }
            | BrokerRequest::SolidWorksPick { timeout_ms, .. } => *timeout_ms,
            BrokerRequest::StartHarnessTurn { .. } => 120_000,
            _ => 15_000,
        };
        Duration::from_millis(base_ms.saturating_add(15_000).clamp(20_000, 180_000))
    }

    fn roundtrip(conn: &mut ActivePipeConn, req: &BrokerRequest) -> Result<BrokerResponse> {
        let line_out = serde_json::to_string(req)? + "\n";
        conn.write_all_timeout(line_out.as_bytes(), Duration::from_secs(5))?;
        let line_in = conn.read_line_timeout(Self::roundtrip_timeout_for(req))?;
        let resp = serde_json::from_str::<BrokerResponse>(line_in.trim())?;
        Ok(resp)
    }

    fn spawn_and_connect_pipe(slot_tag: &str) -> Result<ActivePipeConn> {
        static BROKER_PIPE_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = BROKER_PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pipe_short = format!(
            "anything-to-prompt-broker-{}-{slot_tag}-{}-{seq}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let full_pipe = format!(r"\\.\pipe\{pipe_short}");
        let pipe_w = to_wide(&full_pipe);

        // Build SDDL granting current user SID (or Authenticated Users) + Medium Mandatory Label
        let trustee = current_user_sid_string().unwrap_or_else(|| "AU".to_string());
        let sddl = format!("D:(A;;GA;;;{trustee})S:(ML;;NW;;;ME)");
        let sddl_w = to_wide(&sddl);

        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl_w.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .context("ConvertStringSecurityDescriptorToSecurityDescriptorW failed")?;

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };

            let pipe_handle = CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                3000,
                Some(&sa),
            );
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0)));

            if pipe_handle == INVALID_HANDLE_VALUE || pipe_handle.0.is_null() {
                return Err(anyhow!("CreateNamedPipeW failed for {full_pipe}"));
            }

            let connect_event = match CreateEventW(None, true, false, None) {
                Ok(ev) => ev,
                Err(e) => {
                    let _ = CloseHandle(pipe_handle);
                    return Err(anyhow!("CreateEventW(broker connect) failed: {e}"));
                }
            };

            let exe = std::env::current_exe().context("current_exe failed for broker")?;
            let args = vec!["--broker".to_string(), pipe_short];
            let child_pid = match spawn_medium(&exe, &args, None, true) {
                Ok(pid) => pid,
                Err(e) => {
                    let _ = CloseHandle(connect_event);
                    let _ = CloseHandle(pipe_handle);
                    return Err(e);
                }
            };

            let job = KillOnDropJob::create_kill_on_close();
            if let Some(ref j) = job {
                let _ = j.assign_pid(child_pid);
            }

            let child_proc = OpenProcess(PROCESS_SYNCHRONIZE, false, child_pid).ok();
            let mut ov = OVERLAPPED {
                hEvent: connect_event,
                ..Default::default()
            };

            let connect_res = match ConnectNamedPipe(pipe_handle, Some(&mut ov)) {
                Ok(()) => Ok(()),
                Err(e) if is_win32_err(&e, ERROR_PIPE_CONNECTED) => Ok(()),
                Err(e) if is_win32_err(&e, ERROR_IO_PENDING) => {
                    let wait_res = if let Some(proc_h) = child_proc {
                        let handles = [connect_event, proc_h];
                        WaitForMultipleObjects(&handles, false, 5000)
                    } else {
                        WaitForSingleObject(connect_event, 5000)
                    };
                    if wait_res == WAIT_OBJECT_0 {
                        let mut transferred = 0u32;
                        GetOverlappedResult(pipe_handle, &ov, &mut transferred, false)
                            .map_err(|err| anyhow!("GetOverlappedResult(broker connect) failed: {err}"))
                    } else {
                        let _ = CancelIoEx(pipe_handle, Some(&ov));
                        let mut cancelled = 0u32;
                        let _ = GetOverlappedResult(pipe_handle, &ov, &mut cancelled, true);
                        if wait_res == windows::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                            Err(anyhow!("medium broker child (pid={child_pid}) exited before connecting"))
                        } else if wait_res == WAIT_TIMEOUT {
                            Err(anyhow!("ConnectNamedPipe(broker) timed out after 5000ms"))
                        } else {
                            Err(anyhow!("ConnectNamedPipe(broker) wait failed: {:?}", wait_res))
                        }
                    }
                }
                Err(e) => Err(anyhow!("ConnectNamedPipe failed: {e}")),
            };

            if let Some(proc_h) = child_proc {
                let _ = CloseHandle(proc_h);
            }
            if let Err(err) = connect_res {
                let _ = CloseHandle(connect_event);
                let _ = CloseHandle(pipe_handle);
                return Err(err);
            }

            let write_event = match CreateEventW(None, true, false, None) {
                Ok(ev) => ev,
                Err(e) => {
                    let _ = DisconnectNamedPipe(pipe_handle);
                    let _ = CloseHandle(connect_event);
                    let _ = CloseHandle(pipe_handle);
                    return Err(anyhow!("CreateEventW(broker write) failed: {e}"));
                }
            };
            let _ = ResetEvent(connect_event);

            Ok(ActivePipeConn {
                raw_handle: pipe_handle,
                read_event: connect_event,
                write_event,
                read_buf: Vec::with_capacity(4096),
                _job: job,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps51_temp_file_threshold_guards_32kb_cmdline_limit() {
        assert!(!should_use_temp_ps1_file(1024));
        assert!(!should_use_temp_ps1_file(PS51_ENCODED_CMD_MAX_CHARS));
        assert!(should_use_temp_ps1_file(PS51_ENCODED_CMD_MAX_CHARS + 1));
    }

    #[test]
    fn ps51_large_script_executes_via_raii_temp_file_with_utf8_cjk() {
        // Build a ~13KB script whose UTF-16LE + Base64 exceeds 35,000 chars (> Win32 32KB limit)
        let pad = "# ".to_string() + &"x".repeat(120) + "
";
        let mut big_script = pad.repeat(110);
        big_script.push_str("Write-Output 'OK:表格与PPT多选正常'
");
        let encoded_len = encode_powershell_utf16le(&big_script).len();
        assert!(encoded_len > 33_000, "expected >33k encoded chars, got {encoded_len}");
        assert!(should_use_temp_ps1_file(encoded_len));

        let out = execute_ps51_local(&big_script, 5000)
            .expect("large PS5.1 script should succeed via temp .ps1 file");
        assert_eq!(out.trim(), "OK:表格与PPT多选正常");
    }

    #[test]
    fn oneshot_read_pipe_times_out_cleanly_when_no_client_connects() {
        let broker = BrokerClient::new();
        let (_pipe_short, pipe) = broker
            .create_oneshot_read_pipe("timeout-test")
            .expect("create_oneshot_read_pipe");
        let started = Instant::now();
        let err = pipe
            .accept_and_read_timeout(Duration::from_millis(120))
            .err()
            .expect("accept without client must time out");
        let elapsed = started.elapsed();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected error message: {err}"
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "timeout hung too long: {elapsed:?}"
        );
    }

    #[test]
    fn oneshot_read_pipe_streams_overlapped_lines_and_reaches_eof() {
        let broker = BrokerClient::new();
        let (pipe_short, pipe) = broker
            .create_oneshot_read_pipe("stream-test")
            .expect("create_oneshot_read_pipe");
        let full_pipe = format!(r"\\.\pipe\{pipe_short}");
        let writer_thread = std::thread::spawn(move || {
            let mut client = OpenOptions::new()
                .write(true)
                .open(&full_pipe)
                .expect("client open oneshot pipe");
            client
                .write_all("alpha\nbeta-中文\n".as_bytes())
                .expect("write lines");
            client.flush().expect("flush lines");
        });

        let reader = pipe
            .accept_and_read_timeout(Duration::from_secs(3))
            .expect("server accept");
        let lines: Vec<String> = reader.lines().map(|r| r.expect("read line")).collect();
        writer_thread.join().expect("client join");
        assert_eq!(lines, vec!["alpha".to_string(), "beta-中文".to_string()]);
    }

    #[test]
    fn sta_frame_encode_decode_roundtrip_preserves_utf8_cjk_and_ignores_noise() {
        let req = StaRequestFrame {
            id: 42,
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: Some(12345),
            cache_key: Some("ppt:演示文稿.pptx".to_string()),
            script: "$global:pptApp = '测试'\nWrite-Output \"OK:表格与PPT多选\"".to_string(),
        };
        let encoded = encode_sta_request_frame(&req).expect("encode request frame");
        assert!(encoded.is_ascii());
        assert!(!encoded.contains('\n'));
        assert!(!encoded.contains('\r'));
        let decoded = decode_sta_request_frame(&encoded).expect("decode request frame");
        assert_eq!(decoded, req);

        let resp_ok = StaResponseFrame {
            id: 42,
            ok: true,
            stdout: "{\"slide\":4,\"title\":\"PPT·第4页\"}".to_string(),
            error: None,
        };
        let wire_ok = encode_sta_response_line(&resp_ok).expect("encode response frame");
        assert!(wire_ok.starts_with(STA_RESP_SENTINEL));
        assert!(!wire_ok.starts_with('\u{feff}'));
        assert!(!wire_ok.contains('\n'));
        let parsed_ok = decode_sta_response_line(&format!("{wire_ok}\r\n"))
            .expect("sentinel matched")
            .expect("valid json");
        assert_eq!(parsed_ok, resp_ok);

        // Defensively strips UTF-8 BOM if emitted by external host.
        let parsed_bom = decode_sta_response_line(&format!("\u{feff}{wire_ok}"))
            .expect("bom sentinel matched")
            .expect("valid bom json");
        assert_eq!(parsed_bom, resp_ok);

        // Non-sentinel noise lines on stdout are ignored.
        assert!(decode_sta_response_line("COM warning: benign noise").is_none());
        assert!(decode_sta_response_line("").is_none());

        let resp_err = StaResponseFrame {
            id: 43,
            ok: false,
            stdout: String::new(),
            error: Some("RPC_E_CALL_REJECTED (0x80010001)".to_string()),
        };
        let wire_err = encode_sta_response_line(&resp_err).expect("encode error response");
        let parsed_err = decode_sta_response_line(&wire_err)
            .expect("err sentinel matched")
            .expect("valid err json");
        assert_eq!(parsed_err, resp_err);
    }

    #[test]
    fn broker_request_channel_routing_table_keeps_harness_spawn_and_sw_off_sta() {
        let sample_com = ComScriptReq {
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: Some(100),
            script: "Write-Output 'ok'".to_string(),
            timeout_ms: 500,
            cache_key: None,
        };

        let office_req = BrokerRequest::OfficeCom(sample_com.clone());
        let visio_req = BrokerRequest::VisioCom(sample_com.clone());
        let cad_req = BrokerRequest::AutoCadCom(sample_com);
        let explorer_req = BrokerRequest::ExplorerFolder {
            hwnd: 1,
            class_name: "CabinetWClass".to_string(),
        };
        let shell_sel_req = BrokerRequest::ShellSelection {
            hwnd: 1,
            class_name: "Progman".to_string(),
        };
        let ps51_req = BrokerRequest::RunPs51 {
            script: "Write-Output 'hi'".to_string(),
            timeout_ms: 500,
        };
        let sw_req = BrokerRequest::SolidWorksPick {
            screen_x: Some(10),
            screen_y: Some(20),
            allow_viewport_ray: true,
            pick_mode: "auto".to_string(),
            timeout_ms: 1500,
        };
        let spawn_req = BrokerRequest::Spawn {
            exe: "notepad.exe".to_string(),
            args: Vec::new(),
            cwd: None,
            hidden: false,
        };
        let start_turn_req = BrokerRequest::StartHarnessTurn {
            turn_id: "t1".to_string(),
            harness: "codex".to_string(),
            exe: "codex.exe".to_string(),
            acp_args: Vec::new(),
            cwd: None,
            project_id: None,
            session_id: None,
            session_title: None,
            permission_mode: None,
            model: None,
            effort: None,
            sandbox_mode: None,
            execution_mode: None,
            fast_speed: None,
            plan_mode: None,
            chrome_enabled: None,
            enabled_plugins: Vec::new(),
            attachments: Vec::new(),
            prompt: "hi".to_string(),
            out_pipe: "pipe".to_string(),
        };
        let cancel_turn_req = BrokerRequest::CancelHarnessTurn {
            turn_id: "t1".to_string(),
        };
        let approval_req = BrokerRequest::RespondHarnessApproval {
            approval_id: "a1".to_string(),
            decision: "accept".to_string(),
        };

        assert_eq!(office_req.channel(), Some(BrokerChannel::OfficeSta));
        assert_eq!(visio_req.channel(), Some(BrokerChannel::OfficeSta));
        assert_eq!(cad_req.channel(), Some(BrokerChannel::CadSta));
        assert_eq!(explorer_req.channel(), Some(BrokerChannel::ShellMisc));
        assert_eq!(shell_sel_req.channel(), Some(BrokerChannel::ShellMisc));
        assert_eq!(ps51_req.channel(), Some(BrokerChannel::ShellMisc));

        assert_eq!(BrokerRequest::Ping.channel(), None);
        assert_eq!(sw_req.channel(), None);
        assert_eq!(spawn_req.channel(), None);
        assert_eq!(start_turn_req.channel(), None);
        assert_eq!(cancel_turn_req.channel(), None);
        assert_eq!(approval_req.channel(), None);

        assert_eq!(PipeSlot::for_request(&sw_req), PipeSlot::SolidWorks);
        assert_eq!(PipeSlot::for_request(&spawn_req), PipeSlot::Control);
        assert_eq!(PipeSlot::for_request(&start_turn_req), PipeSlot::Control);
        assert_eq!(PipeSlot::for_request(&cancel_turn_req), PipeSlot::Control);
        assert_eq!(PipeSlot::for_request(&approval_req), PipeSlot::Control);

        // Even explicit `call_on(OfficeSta, ...)` keeps Spawn / Harness / SolidWorks off STA channels.
        assert_eq!(
            PipeSlot::for_request_on(BrokerChannel::OfficeSta, &spawn_req),
            PipeSlot::Control
        );
        assert_eq!(
            PipeSlot::for_request_on(BrokerChannel::OfficeSta, &start_turn_req),
            PipeSlot::Control
        );
        assert_eq!(
            PipeSlot::for_request_on(BrokerChannel::OfficeSta, &cancel_turn_req),
            PipeSlot::Control
        );
        assert_eq!(
            PipeSlot::for_request_on(BrokerChannel::OfficeSta, &approval_req),
            PipeSlot::Control
        );
        assert_eq!(
            PipeSlot::for_request_on(BrokerChannel::OfficeSta, &sw_req),
            PipeSlot::SolidWorks
        );
    }

    #[test]
    fn broker_client_channel_locks_are_independent_so_office_never_blocks_explorer() {
        let client = BrokerClient::new();
        let _office_guard = client
            .slot_conn(PipeSlot::Channel(BrokerChannel::OfficeSta))
            .lock()
            .expect("lock office_sta");

        assert!(
            client
                .slot_conn(PipeSlot::Channel(BrokerChannel::ShellMisc))
                .try_lock()
                .is_ok(),
            "ShellMisc must not be blocked while OfficeSta holds its pipe lock"
        );
        assert!(
            client
                .slot_conn(PipeSlot::Channel(BrokerChannel::CadSta))
                .try_lock()
                .is_ok(),
            "CadSta must not be blocked while OfficeSta holds its pipe lock"
        );
        assert!(
            client.slot_conn(PipeSlot::SolidWorks).try_lock().is_ok(),
            "SolidWorks must not be blocked while OfficeSta holds its pipe lock"
        );
        assert!(
            client.slot_conn(PipeSlot::Control).try_lock().is_ok(),
            "Control (Spawn/Harness) must not be blocked while OfficeSta holds its pipe lock"
        );
    }

    #[test]
    fn checkpoint_b_com_script_req_and_broker_request_serde_frozen() {
        let office_req = ComScriptReq {
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: Some(4321),
            script: "Write-Output 'ppt'".to_string(),
            timeout_ms: 800,
            cache_key: Some("ppt:4321".to_string()),
        };
        let office_val =
            serde_json::to_value(BrokerRequest::OfficeCom(office_req.clone())).expect("ser office");
        assert_eq!(office_val["op"], "office_com");
        assert_eq!(office_val["prog_id"], "PowerPoint.Application");
        assert_eq!(office_val["target_pid"], 4321);
        assert_eq!(office_val["script"], "Write-Output 'ppt'");
        assert_eq!(office_val["timeout_ms"], 800);
        assert_eq!(office_val["cache_key"], "ppt:4321");
        match serde_json::from_value::<BrokerRequest>(office_val).expect("de office") {
            BrokerRequest::OfficeCom(parsed) => assert_eq!(parsed, office_req),
            other => panic!("expected OfficeCom, got {other:?}"),
        }

        let visio_req = ComScriptReq {
            prog_id: "Visio.Application".to_string(),
            target_pid: None,
            script: "Write-Output 'visio'".to_string(),
            timeout_ms: 900,
            cache_key: None,
        };
        let visio_val =
            serde_json::to_value(BrokerRequest::VisioCom(visio_req.clone())).expect("ser visio");
        assert_eq!(visio_val["op"], "visio_com");
        match serde_json::from_value::<BrokerRequest>(visio_val).expect("de visio") {
            BrokerRequest::VisioCom(parsed) => assert_eq!(parsed, visio_req),
            other => panic!("expected VisioCom, got {other:?}"),
        }

        let cad_req = ComScriptReq {
            prog_id: "AutoCAD.Application".to_string(),
            target_pid: Some(7777),
            script: "Write-Output 'cad'".to_string(),
            timeout_ms: 1200,
            cache_key: Some("acad:7777".to_string()),
        };
        let cad_val =
            serde_json::to_value(BrokerRequest::AutoCadCom(cad_req.clone())).expect("ser cad");
        assert_eq!(cad_val["op"], "auto_cad_com");
        match serde_json::from_value::<BrokerRequest>(cad_val).expect("de cad") {
            BrokerRequest::AutoCadCom(parsed) => assert_eq!(parsed, cad_req),
            other => panic!("expected AutoCadCom, got {other:?}"),
        }

        // Verify `#[serde(default)]` on `cache_key` when omitted from wire JSON.
        let minimal_json = r#"{"op":"office_com","prog_id":"Word.Application","target_pid":null,"script":"1","timeout_ms":300}"#;
        match serde_json::from_str::<BrokerRequest>(minimal_json).expect("de minimal office_com") {
            BrokerRequest::OfficeCom(parsed) => {
                assert_eq!(parsed.prog_id, "Word.Application");
                assert_eq!(parsed.target_pid, None);
                assert_eq!(parsed.script, "1");
                assert_eq!(parsed.timeout_ms, 300);
                assert_eq!(parsed.cache_key, None);
            }
            other => panic!("expected OfficeCom, got {other:?}"),
        }
    }

    #[test]
    fn sta_host_slot_kills_and_marks_needs_restart_on_timeout_then_lazy_restarts() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};

        struct FakeStaHost {
            instance_id: usize,
            timeout_first: bool,
            killed: Arc<AtomicBool>,
        }

        impl StaHostBackend for FakeStaHost {
            fn execute(
                &mut self,
                frame: &StaRequestFrame,
                timeout: Duration,
            ) -> std::result::Result<StaResponseFrame, StaExecError> {
                if self.timeout_first {
                    return Err(StaExecError::Timeout(timeout.as_millis() as u64));
                }
                Ok(StaResponseFrame {
                    id: frame.id,
                    ok: true,
                    stdout: format!("instance-{}:ok", self.instance_id),
                    error: None,
                })
            }

            fn kill(&mut self) {
                self.killed.store(true, Ordering::SeqCst);
            }
        }

        let next_instance = Arc::new(AtomicUsize::new(0));
        let killed_flags: Arc<Mutex<Vec<Arc<AtomicBool>>>> = Arc::new(Mutex::new(Vec::new()));
        let next_instance_factory = Arc::clone(&next_instance);
        let killed_flags_factory = Arc::clone(&killed_flags);

        let mut slot = StaHostSlot::new(BrokerChannel::OfficeSta, move |_ch| {
            let id = next_instance_factory.fetch_add(1, Ordering::SeqCst) + 1;
            let killed = Arc::new(AtomicBool::new(false));
            killed_flags_factory
                .lock()
                .expect("lock killed_flags")
                .push(Arc::clone(&killed));
            Ok(Box::new(FakeStaHost {
                instance_id: id,
                timeout_first: id == 1,
                killed,
            }) as Box<dyn StaHostBackend>)
        });

        let req = ComScriptReq {
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: None,
            script: "Start-Sleep -Seconds 5".to_string(),
            timeout_ms: 50,
            cache_key: None,
        };

        let err = slot
            .execute_com(&req)
            .expect_err("first request must time out");
        assert!(
            err.to_string().contains("timed out"),
            "unexpected timeout err: {err}"
        );
        assert!(
            slot.needs_restart(),
            "host must be marked needs_restart after timeout"
        );
        assert!(
            !slot.is_running(),
            "timed-out host must be killed and cleared immediately"
        );
        assert_eq!(
            slot.spawn_count(),
            1,
            "restart must be lazy (not spawned before next request)"
        );
        {
            let flags = killed_flags.lock().expect("lock flags");
            assert_eq!(flags.len(), 1);
            assert!(
                flags[0].load(Ordering::SeqCst),
                "timed-out host process must be killed immediately"
            );
        }

        let resp = slot
            .execute_com(&req)
            .expect("second request must lazily restart host and succeed");
        assert!(resp.ok);
        assert_eq!(resp.stdout, "instance-2:ok");
        assert!(!slot.needs_restart());
        assert!(slot.is_running());
        assert_eq!(slot.spawn_count(), 2);
    }

    #[test]
    #[ignore = "spawns real persistent PowerShell 5.1 STA host"]
    fn persistent_ps51_sta_host_reuses_global_state_and_warms_up_second_call() {
        let mut slot = StaHostSlot::new_ps51(BrokerChannel::OfficeSta);

        let req1 = ComScriptReq {
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: Some(std::process::id()),
            script: "$global:atp_m4_sta_cache = 'PPT·第4页-cached'; Write-Output ([string][System.Threading.Thread]::CurrentThread.ApartmentState + '|' + $global:atp_m4_sta_cache)".to_string(),
            timeout_ms: 5000,
            cache_key: Some("ppt:test".to_string()),
        };
        let t1 = Instant::now();
        let resp1 = slot
            .execute_com(&req1)
            .expect("first persistent STA call must succeed");
        let d1 = t1.elapsed();
        assert!(resp1.ok, "resp1 failed: {:?}", resp1.error);
        assert_eq!(resp1.stdout, "STA|PPT·第4页-cached");

        let req2 = ComScriptReq {
            prog_id: "PowerPoint.Application".to_string(),
            target_pid: Some(std::process::id()),
            script: "Write-Output ('reuse:' + $global:atp_m4_sta_cache + '|prog=' + $global:ATP_PROG_ID)".to_string(),
            timeout_ms: 2000,
            cache_key: Some("ppt:test".to_string()),
        };
        let t2 = Instant::now();
        let resp2 = slot
            .execute_com(&req2)
            .expect("second persistent STA call must succeed");
        let d2 = t2.elapsed();
        assert!(resp2.ok, "resp2 failed: {:?}", resp2.error);
        assert_eq!(
            resp2.stdout,
            "reuse:PPT·第4页-cached|prog=PowerPoint.Application"
        );
        assert_eq!(
            slot.spawn_count(),
            1,
            "both requests must reuse the same persistent STA host"
        );
        assert!(
            d2 < d1,
            "warm second call ({d2:?}) must be faster than cold first call ({d1:?})"
        );
        eprintln!("persistent PS 5.1 STA timings: cold={d1:?}, warm={d2:?}");
        slot.shutdown();
    }
}
