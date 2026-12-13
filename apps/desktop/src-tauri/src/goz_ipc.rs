//! Thin IPC client for the open-source MIT `goz` (`mustafaahci/goz`) NTFS daemon (`\\.\pipe\goz-v1`).
//! Replaces hand-written MFT/USN traversal with `gozd.exe`'s in-memory full-volume index.

use serde::Deserialize;
use std::io::{BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const GOZ_PIPE_NAME: &str = r"\\.\pipe\goz-v1";
pub const MAX_GOZ_CLIENT_FRAME: usize = 1 << 20;
pub const MAX_GOZ_SERVER_FRAME: usize = 16 << 20;

pub const RESP_TAG_JSON: u8 = 0;
pub const RESP_TAG_RESULTS: u8 = 1;

pub const FLAG_MORE: u8 = 1;
pub const FLAG_VOLUMES_INCOMPLETE: u8 = 1 << 1;
pub const FLAG_METADATA_PENDING: u8 = 1 << 2;
pub const FLAG_TOTAL_SIZE: u8 = 1 << 3;

pub const IFLAG_IS_DIR: u8 = 1;
pub const IFLAG_HAS_SIZE: u8 = 1 << 1;
pub const IFLAG_HAS_MTIME: u8 = 1 << 2;
pub const IFLAG_HAS_CTIME: u8 = 1 << 3;
pub const IFLAG_HAS_RTIME: u8 = 1 << 4;
pub const IFLAG_HAS_ATTRIB: u8 = 1 << 5;
pub const IFLAG_HAS_ATIME: u8 = 1 << 6;

const FILETIME_UNIX_DIFF_SECS: i64 = 11_644_473_600;
const ERROR_PIPE_BUSY: i32 = 231;

#[derive(Debug, Clone)]
pub struct GozHit {
    pub is_dir: bool,
    pub name: String,
    pub path: PathBuf,
    pub modified_secs: i64,
}

#[derive(Debug, Clone, Default)]
pub struct GozQueryPage {
    pub hits: Vec<GozHit>,
    pub total_items: u64,
    pub indexing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GozDecodedPage {
    pub total: u64,
    pub generation: u64,
    pub page_flags: u8,
    pub total_size: Option<u64>,
    pub hits: Vec<GozHit>,
}

#[derive(Debug, Clone, Default)]
pub struct GozStatusSummary {
    pub entry_count: usize,
    pub drives: Vec<String>,
    pub indexing: bool,
}

#[derive(Debug, Deserialize)]
struct GozStatusResponse {
    #[serde(default)]
    t: String,
    #[serde(default)]
    volumes: Vec<GozVolumeStatus>,
}

#[derive(Debug, Deserialize)]
struct GozVolumeStatus {
    #[serde(default)]
    mounts: Vec<String>,
    #[serde(default)]
    phase: GozVolumePhase,
    #[serde(default)]
    entries: u64,
}

#[derive(Debug, Default, Deserialize)]
struct GozVolumePhase {
    #[serde(default)]
    phase: String,
}

/// Converts a Windows `FILETIME` (100ns ticks since 1601-01-01) to Unix seconds.
#[inline]
pub fn filetime_to_unix_secs(ft: i64) -> i64 {
    if ft <= 0 {
        return 0;
    }
    (ft / 10_000_000)
        .saturating_sub(FILETIME_UNIX_DIFF_SECS)
        .max(0)
}

/// Encodes one `goz` length-prefixed wire frame (`u32 LE` + payload).
pub fn encode_goz_frame(payload: &[u8]) -> Vec<u8> {
    let len = payload.len() as u32;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Reads one `goz` length-prefixed wire frame (`u32 LE` + payload) from `reader`.
pub fn read_goz_frame(reader: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut hdr = [0u8; 4];
    reader
        .read_exact(&mut hdr)
        .map_err(|e| format!("读取 goz 帧头失败: {e}"))?;
    let len = u32::from_le_bytes(hdr) as usize;
    if len == 0 || len > MAX_GOZ_SERVER_FRAME {
        return Err(format!("goz 帧长度非法或超限: {len}"));
    }
    let mut payload = vec![0u8; len];
    reader
        .read_exact(&mut payload)
        .map_err(|e| format!("读取 goz 帧体失败: {e}"))?;
    Ok(payload)
}

fn read_u32_le(slice: &[u8], cursor: &mut usize) -> Result<u32, String> {
    if *cursor + 4 > slice.len() {
        return Err("goz 二进制分页越界 (u32)".to_string());
    }
    let v = u32::from_le_bytes([
        slice[*cursor],
        slice[*cursor + 1],
        slice[*cursor + 2],
        slice[*cursor + 3],
    ]);
    *cursor += 4;
    Ok(v)
}

fn read_u64_le(slice: &[u8], cursor: &mut usize) -> Result<u64, String> {
    if *cursor + 8 > slice.len() {
        return Err("goz 二进制分页越界 (u64)".to_string());
    }
    let v = u64::from_le_bytes([
        slice[*cursor],
        slice[*cursor + 1],
        slice[*cursor + 2],
        slice[*cursor + 3],
        slice[*cursor + 4],
        slice[*cursor + 5],
        slice[*cursor + 6],
        slice[*cursor + 7],
    ]);
    *cursor += 8;
    Ok(v)
}

fn read_i64_le(slice: &[u8], cursor: &mut usize) -> Result<i64, String> {
    if *cursor + 8 > slice.len() {
        return Err("goz 二进制分页越界 (i64)".to_string());
    }
    let v = i64::from_le_bytes([
        slice[*cursor],
        slice[*cursor + 1],
        slice[*cursor + 2],
        slice[*cursor + 3],
        slice[*cursor + 4],
        slice[*cursor + 5],
        slice[*cursor + 6],
        slice[*cursor + 7],
    ]);
    *cursor += 8;
    Ok(v)
}

/// Decodes a `goz` `RESP_TAG_RESULTS` binary page payload (bytes after the 1-byte frame tag).
pub fn decode_goz_results_page(body: &[u8]) -> Result<GozDecodedPage, String> {
    let mut cur = 0usize;
    let total = read_u64_le(body, &mut cur)?;
    let generation = read_u64_le(body, &mut cur)?;
    if cur >= body.len() {
        return Err("goz 结果头缺少 page_flags".to_string());
    }
    let page_flags = body[cur];
    cur += 1;
    let count = read_u32_le(body, &mut cur)? as usize;
    let total_size = if (page_flags & FLAG_TOTAL_SIZE) != 0 {
        Some(read_u64_le(body, &mut cur)?)
    } else {
        None
    };

    let mut hits = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let path_len = read_u32_le(body, &mut cur)? as usize;
        if cur + path_len > body.len() {
            return Err("goz 条目路径越界".to_string());
        }
        let path_str = String::from_utf8_lossy(&body[cur..cur + path_len]).into_owned();
        cur += path_len;

        if cur >= body.len() {
            return Err("goz 条目缺少 iflags".to_string());
        }
        let iflags = body[cur];
        cur += 1;

        if (iflags & IFLAG_HAS_SIZE) != 0 {
            let _ = read_u64_le(body, &mut cur)?;
        }
        let modified_secs = if (iflags & IFLAG_HAS_MTIME) != 0 {
            filetime_to_unix_secs(read_i64_le(body, &mut cur)?)
        } else {
            0
        };
        if (iflags & IFLAG_HAS_CTIME) != 0 {
            let _ = read_i64_le(body, &mut cur)?;
        }
        if (iflags & IFLAG_HAS_RTIME) != 0 {
            let _ = read_i64_le(body, &mut cur)?;
        }
        if (iflags & IFLAG_HAS_ATTRIB) != 0 {
            let _ = read_u32_le(body, &mut cur)?;
        }
        if (iflags & IFLAG_HAS_ATIME) != 0 {
            let _ = read_i64_le(body, &mut cur)?;
        }

        let path = PathBuf::from(&path_str);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| path_str.clone());

        hits.push(GozHit {
            is_dir: (iflags & IFLAG_IS_DIR) != 0,
            name,
            path,
            modified_secs,
        });
    }

    Ok(GozDecodedPage {
        total,
        generation,
        page_flags,
        total_size,
        hits,
    })
}

/// Sanitizes arbitrary user search keywords into a syntax-safe `goz` Everything-compatible query.
/// Plain tokens are quoted so unbalanced `<`/`>` or `:`/`!` never cause query syntax errors, while
/// wildcards (`*`, `?`) and path separators (`\`, `/`) remain active.
pub fn sanitize_goz_query(raw: &str, kind_prefix: Option<&str>) -> String {
    let tokens: Vec<String> = raw
        .trim()
        .split_whitespace()
        .filter_map(|tok| {
            let clean = tok.replace('"', "&quot:");
            if clean.is_empty() {
                return None;
            }
            let has_path_or_wild = clean.contains('*')
                || clean.contains('?')
                || clean.contains('\\')
                || clean.contains('/');
            if has_path_or_wild
                && !clean.contains('<')
                && !clean.contains('>')
                && !clean.contains('|')
            {
                Some(clean)
            } else {
                Some(format!("\"{clean}\""))
            }
        })
        .collect();

    if tokens.is_empty() {
        return String::new();
    }

    let expr = if tokens.len() == 1 {
        tokens[0].clone()
    } else {
        tokens.join(" ")
    };

    match kind_prefix {
        Some(prefix) if tokens.len() == 1 => format!("{prefix}{expr}"),
        Some(prefix) => format!("{prefix}<{expr}>"),
        None => expr,
    }
}

#[cfg(windows)]
struct DeadlinePipe(std::fs::File, Instant);

#[cfg(windows)]
impl DeadlinePipe {
    fn new(pipe: std::fs::File) -> std::io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            System::Pipes::{SetNamedPipeHandleState, PIPE_NOWAIT},
        };
        unsafe {
            SetNamedPipeHandleState(HANDLE(pipe.as_raw_handle()), Some(&PIPE_NOWAIT), None, None)?;
        }
        Ok(Self(pipe, Instant::now() + Duration::from_millis(550)))
    }

    // Rust can report both an idle PIPE_NOWAIT reader and EOF as Ok(0).
    // Probe on stalls only. Reads and partial writes share one deadline.
    fn transfer(
        &mut self,
        mut op: impl FnMut(&mut std::fs::File) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::Pipes::PeekNamedPipe};
        while Instant::now() < self.1 {
            match op(&mut self.0) {
                Ok(0) => {}
                Err(e)
                    if e.raw_os_error() == Some(232)
                        || e.kind() == std::io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            unsafe {
                PeekNamedPipe(HANDLE(self.0.as_raw_handle()), None, 0, None, None, None)?;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(std::io::ErrorKind::TimedOut.into())
    }

    fn send_frame(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let frame = encode_goz_frame(payload);
        let mut rest = frame.as_slice();
        while !rest.is_empty() {
            let sent = self.transfer(|file| file.write(rest))?;
            rest = &rest[sent..];
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Read for DeadlinePipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.transfer(|file| file.read(buf))
    }
}

#[cfg(windows)]
fn bounded_pipe() -> Option<DeadlinePipe> {
    DeadlinePipe::new(open_goz_pipe().ok()?).ok()
}

#[cfg(windows)]
fn open_goz_pipe() -> Result<std::fs::File, std::io::Error> {
    for attempt in 0..4 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(GOZ_PIPE_NAME)
        {
            Ok(f) => return Ok(f),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempt < 3 => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(e),
        }
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(GOZ_PIPE_NAME)
}

#[cfg(windows)]
pub fn is_goz_running() -> bool {
    match open_goz_pipe() {
        Ok(_) => true,
        Err(e) => e.raw_os_error() == Some(ERROR_PIPE_BUSY),
    }
}

#[cfg(not(windows))]
pub fn is_goz_running() -> bool {
    false
}

pub fn find_gozd_exe() -> Option<PathBuf> {
    crate::runtime_bundle::resolve_runtime_helper("gozd.exe")
}

#[cfg(windows)]
pub fn ensure_gozd_running() -> bool {
    if is_goz_running() {
        return true;
    }
    if !crate::elevation::is_elevated() {
        return false;
    }
    static START_LOCK: Mutex<()> = Mutex::new(());
    let Ok(_guard) = START_LOCK.try_lock() else {
        std::thread::sleep(Duration::from_millis(120));
        return is_goz_running();
    };
    if is_goz_running() {
        return true;
    }
    let Some(gozd_exe) = find_gozd_exe() else {
        log::debug!("[GOZ-IPC] gozd.exe not found; skipping daemon auto-start");
        return false;
    };

    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS,
    };

    let flags = (DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW).0;
    match Command::new(&gozd_exe)
        .args(["run", "--console"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(flags)
        .spawn()
    {
        Ok(child) => {
            log::info!(
                "[GOZ-IPC] Started background gozd.exe (pid={}, path={})",
                child.id(),
                gozd_exe.display()
            );
        }
        Err(e) => {
            log::warn!(
                "[GOZ-IPC] Failed to spawn gozd.exe ({}): {e}",
                gozd_exe.display()
            );
            return false;
        }
    }

    let deadline = Instant::now() + Duration::from_millis(1600);
    while Instant::now() < deadline {
        if is_goz_running() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    is_goz_running()
}

#[cfg(not(windows))]
pub fn ensure_gozd_running() -> bool {
    false
}

#[cfg(windows)]
pub fn query_goz_status() -> Option<GozStatusSummary> {
    let mut pipe = bounded_pipe()?;
    let req_bytes = serde_json::to_vec(&serde_json::json!({ "t": "Status" })).ok()?;
    pipe.send_frame(&req_bytes).ok()?;

    let mut reader = BufReader::new(pipe);
    let payload = read_goz_frame(&mut reader).ok()?;
    if *payload.first()? != RESP_TAG_JSON {
        return None;
    }
    let status_resp: GozStatusResponse = serde_json::from_slice(&payload[1..]).ok()?;
    if !status_resp.t.eq_ignore_ascii_case("status") {
        return None;
    }

    let mut total_entries: usize = 0;
    let mut drives: Vec<String> = Vec::new();
    let mut indexing = false;
    for vol in status_resp.volumes {
        total_entries = total_entries.saturating_add(vol.entries as usize);
        let phase = vol.phase.phase.trim().to_ascii_lowercase();
        if phase != "live" && phase != "snapshot" && !phase.starts_with("failed") {
            indexing = true;
        }
        if let Some(m) = vol.mounts.first() {
            let label = m.trim_end_matches('\\').to_string();
            if !label.is_empty() && !drives.contains(&label) {
                drives.push(label);
            }
        }
    }
    Some(GozStatusSummary {
        entry_count: total_entries,
        drives,
        indexing,
    })
}

#[cfg(not(windows))]
pub fn query_goz_status() -> Option<GozStatusSummary> {
    None
}

#[cfg(windows)]
pub fn query_goz_ipc_paged(sanitized_query: &str, offset: u32, limit: u32) -> Option<GozQueryPage> {
    let q = sanitized_query.trim();
    if q.is_empty() {
        return None;
    }
    let want = limit.clamp(1, 250);
    let mut pipe = bounded_pipe()?;
    let req = serde_json::json!({
        "t": "Query",
        "query": q,
        "scope": serde_json::Value::Null,
        "sort": { "key": "DateModified", "dir": "Desc" },
        "offset": offset,
        "limit": want,
        "want_size": false,
        "want_mtime": true,
        "match_case": false,
    });
    let req_bytes = serde_json::to_vec(&req).ok()?;
    if req_bytes.len() > MAX_GOZ_CLIENT_FRAME {
        return None;
    }
    pipe.send_frame(&req_bytes).ok()?;

    let mut reader = BufReader::new(pipe);
    let mut all_hits: Vec<GozHit> = Vec::new();
    let mut total_items: u64 = 0;
    let mut indexing = false;

    loop {
        let payload = match read_goz_frame(&mut reader) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("[GOZ-IPC] {e}");
                return None;
            }
        };
        let Some(&tag) = payload.first() else {
            break;
        };
        if tag == RESP_TAG_JSON {
            if let Ok(err_val) = serde_json::from_slice::<serde_json::Value>(&payload[1..]) {
                log::warn!("[GOZ-IPC] daemon JSON response for query {q:?}: {err_val}");
            }
            return None;
        }
        if tag != RESP_TAG_RESULTS {
            return None;
        }
        let decoded = match decode_goz_results_page(&payload[1..]) {
            Ok(d) => d,
            Err(e) => {
                log::warn!("[GOZ-IPC] decode binary results failed: {e}");
                return None;
            }
        };
        total_items = decoded.total;
        if (decoded.page_flags & FLAG_VOLUMES_INCOMPLETE) != 0 {
            indexing = true;
        }
        all_hits.extend(decoded.hits);
        if (decoded.page_flags & FLAG_MORE) == 0 || all_hits.len() >= want as usize {
            break;
        }
    }

    all_hits.truncate(want as usize);
    Some(GozQueryPage {
        hits: all_hits,
        total_items,
        indexing,
    })
}

#[cfg(not(windows))]
pub fn query_goz_ipc_paged(
    _sanitized_query: &str,
    _offset: u32,
    _limit: u32,
) -> Option<GozQueryPage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[cfg(windows)]
    fn pipe_pair(tag: &str) -> (std::fs::File, DeadlinePipe) {
        use std::os::windows::io::FromRawHandle;
        use windows::{
            core::PCWSTR,
            Win32::{
                Foundation::INVALID_HANDLE_VALUE, Storage::FileSystem::PIPE_ACCESS_DUPLEX,
                System::Pipes::*,
            },
        };
        let path = format!(r"\\.\pipe\atp-test-{}-{}", std::process::id(), tag);
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        assert_ne!(handle, INVALID_HANDLE_VALUE);
        let server = unsafe { std::fs::File::from_raw_handle(handle.0) };
        let client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        (server, DeadlinePipe::new(client).unwrap())
    }

    #[cfg(windows)]
    #[test]
    fn pipe_waits_for_data_but_detects_disconnect() {
        let (mut server, mut client) = pipe_pair("read");
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            server.write_all(b"ok").unwrap();
            server
        });
        let mut buf = [0; 2];
        client.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ok");
        drop(writer.join().unwrap());
        assert_ne!(
            client.read(&mut buf).unwrap_err().kind(),
            std::io::ErrorKind::TimedOut
        );
    }

    #[cfg(windows)]
    #[test]
    fn pipe_resumes_partial_writes_and_bounds_backpressure() {
        let (mut server, mut client) = pipe_pair("write");
        let data = vec![42; 65536];
        let expected = encode_goz_frame(&data);
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            let mut actual = vec![0; expected.len()];
            server.read_exact(&mut actual).unwrap();
            assert_eq!(actual, expected);
            server
        });
        client.send_frame(&data).unwrap();
        let _server = reader.join().unwrap();
        client.1 = Instant::now() + Duration::from_millis(40);
        assert_eq!(
            client.send_frame(&data).unwrap_err().kind(),
            std::io::ErrorKind::TimedOut
        );
    }

    #[test]
    #[ignore = "requires a running local goz daemon"]
    fn bounded_pipe_can_read_a_live_response() {
        assert!(query_goz_status().is_some());
        for _ in 0..10 {
            assert!(query_goz_ipc_paged("notepad.exe", 0, 8).is_some());
        }
    }

    #[test]
    fn goz_frame_and_binary_results_roundtrip_cjk_emoji_folder() {
        let sample_path = r"D:\Projects\Deepseek-Harness\DSH-Data\标准.retired-20261108\🇨🇳《国家标准》(35000+ 141G)";
        let path_bytes = sample_path.as_bytes();
        // Mtime = 2026-11-05 15:47 UTC -> Unix 1793893620 -> FILETIME = (unix + diff) * 10_000_000
        let expected_unix: i64 = 1_793_893_620;
        let sample_ft: i64 = (expected_unix + FILETIME_UNIX_DIFF_SECS) * 10_000_000;

        let mut body = Vec::new();
        body.extend_from_slice(&1u64.to_le_bytes()); // total
        body.extend_from_slice(&42u64.to_le_bytes()); // generation
        body.push(0u8); // page_flags: complete, no more
        body.extend_from_slice(&1u32.to_le_bytes()); // count
        body.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(path_bytes);
        body.push(IFLAG_IS_DIR | IFLAG_HAS_MTIME);
        body.extend_from_slice(&sample_ft.to_le_bytes());

        let mut frame_payload = Vec::with_capacity(1 + body.len());
        frame_payload.push(RESP_TAG_RESULTS);
        frame_payload.extend_from_slice(&body);

        let wire = encode_goz_frame(&frame_payload);
        let mut cursor = Cursor::new(wire);
        let raw_read = read_goz_frame(&mut cursor).expect("must read frame");
        assert_eq!(raw_read[0], RESP_TAG_RESULTS);

        let decoded = decode_goz_results_page(&raw_read[1..]).expect("must decode binary page");
        assert_eq!(decoded.total, 1);
        assert_eq!(decoded.generation, 42);
        assert_eq!(decoded.hits.len(), 1);
        let hit = &decoded.hits[0];
        assert!(hit.is_dir);
        assert_eq!(hit.name, "🇨🇳《国家标准》(35000+ 141G)");
        assert_eq!(hit.path.to_string_lossy(), sample_path);
        assert_eq!(hit.modified_secs, expected_unix);
    }

    #[test]
    fn sanitize_goz_query_quotes_plain_terms_and_preserves_wildcards() {
        assert_eq!(sanitize_goz_query("国家", None), "\"国家\"");
        assert_eq!(
            sanitize_goz_query("国家", Some("folder:")),
            "folder:\"国家\""
        );
        assert_eq!(
            sanitize_goz_query("国家 标准", Some("file:")),
            "file:<\"国家\" \"标准\">"
        );
        assert_eq!(sanitize_goz_query("*.rs", Some("file:")), "file:*.rs");
        assert_eq!(sanitize_goz_query("a<b!", None), "\"a<b!\"");
    }
}
