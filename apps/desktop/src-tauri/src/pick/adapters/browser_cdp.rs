//! Loopback-only Chrome DevTools Protocol (CDP) element & framework Fiber locator (P1-1).
//!
//! Zero external WebSocket crates and zero browser extensions:
//! - Discovers `--remote-debugging-port=<N>` from browser command line (strictly loopback `127.0.0.1` / `localhost`).
//! - Queries `/json/list` within 60ms, performs minimal RFC 6455 loopback handshake, and evaluates
//!   a bounded read-only probe script (`document.elementFromPoint`, Shadow DOM descent, concise
//!   CSS selector, React `__reactFiber$` owner stack + `_debugSource`, Vue `__file`, Svelte `__svelte_meta`).
//! - Never connects to non-loopback hosts and enforces a 120ms total socket timeout.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const CDP_DISCOVERY_TIMEOUT_MS: u64 = 60;
const CDP_EVAL_TIMEOUT_MS: u64 = 120;
const MAX_WS_FRAME_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CdpElementProbe {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub data_testid: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub aria_label: String,
    #[serde(default)]
    pub css_selector: String,
    #[serde(default)]
    pub outer_html_snippet: String,
    #[serde(default)]
    pub react_stack: Vec<String>,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub source_line: Option<usize>,
    #[serde(default)]
    pub source_col: Option<usize>,
    #[serde(default)]
    pub framework: Option<String>,
}

/// Parses `--remote-debugging-port=<N>` or `--remote-debugging-port <N>` (rejecting `0`).
pub fn extract_cdp_port_from_cmdline(cmdline: &str) -> Option<u16> {
    let tokens: Vec<&str> = cmdline.split_whitespace().collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let clean = tok.trim_matches(|c| c == '"' || c == '\'');
        if let Some(rest) = clean.strip_prefix("--remote-debugging-port=") {
            if let Ok(port) = rest.trim().parse::<u16>() {
                if port > 0 {
                    return Some(port);
                }
            }
        } else if clean == "--remote-debugging-port" {
            if let Some(next) = tokens.get(idx + 1) {
                let nclean = next.trim_matches(|c| c == '"' || c == '\'');
                if let Ok(port) = nclean.parse::<u16>() {
                    if port > 0 {
                        return Some(port);
                    }
                }
            }
        }
    }
    None
}

fn is_loopback_ws_url(ws_url: &str) -> bool {
    let lower = ws_url.trim().to_ascii_lowercase();
    lower.starts_with("ws://127.0.0.1:") || lower.starts_with("ws://localhost:")
}

/// Picks the best matching loopback page `webSocketDebuggerUrl` from CDP `/json/list` targets.
pub fn select_matching_cdp_target(
    targets: &[serde_json::Value],
    page_url: &str,
    window_title: &str,
) -> Option<String> {
    let norm_url = page_url.trim().trim_end_matches('/').to_ascii_lowercase();
    let norm_title = window_title.trim().to_ascii_lowercase();
    let mut best: Option<(i32, String)> = None;

    for target in targets {
        if target.get("type").and_then(|v| v.as_str()) != Some("page") {
            continue;
        }
        let Some(ws_url) = target
            .get("webSocketDebuggerUrl")
            .and_then(|v| v.as_str())
            .filter(|u| is_loopback_ws_url(u))
        else {
            continue;
        };
        let t_url = target
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let t_title = target
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();

        let mut score = 1;
        if !norm_url.is_empty() && !t_url.is_empty() {
            if t_url == norm_url {
                score += 100;
            } else if t_url.contains(&norm_url) || norm_url.contains(&t_url) {
                score += 60;
            }
        }
        if !norm_title.is_empty() && !t_title.is_empty() {
            if t_title == norm_title || norm_title.contains(&t_title) {
                score += 40;
            }
        }
        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
            best = Some((score, ws_url.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

/// Generates a minimal, read-only browser DOM + React Fiber + Vue/Svelte probe expression.
pub fn build_cdp_probe_js(vx: f64, vy: f64, fallback_text: &str) -> String {
    let fallback_json = serde_json::to_string(fallback_text.trim()).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const deepPoint = (x, y) => {{
    let el = document.elementFromPoint(x, y);
    let hops = 0;
    while (el && el.shadowRoot && hops < 6) {{
      const inner = el.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === el) break;
      el = inner;
      hops++;
    }}
    return el;
  }};
  let target = deepPoint({vx:.2}, {vy:.2});
  const fb = {fallback_json};
  if ((!target || target === document.body || target === document.documentElement) && fb) {{
    const cands = document.querySelectorAll('button,a,input,select,textarea,[role="button"],[data-testid]');
    for (const c of cands) {{
      const txt = (c.innerText || c.getAttribute('aria-label') || '').trim();
      if (txt && txt.includes(fb)) {{ target = c; break; }}
    }}
  }}
  if (!target) return null;
  const cssSel = (node) => {{
    if (node.id && /^[A-Za-z_][\w-]*$/.test(node.id)) return '#' + node.id;
    const tid = node.getAttribute && node.getAttribute('data-testid');
    if (tid) return `[data-testid="${{tid.replace(/"/g, '\\"')}}"]`;
    const parts = [];
    let cur = node;
    for (let d = 0; cur && cur.nodeType === 1 && d < 4; d++) {{
      let part = cur.tagName.toLowerCase();
      if (cur.id && /^[A-Za-z_][\w-]*$/.test(cur.id)) {{
        parts.unshift('#' + cur.id);
        break;
      }}
      const ctid = cur.getAttribute && cur.getAttribute('data-testid');
      if (ctid) {{
        parts.unshift(`${{part}}[data-testid="${{ctid.replace(/"/g, '\\"')}}"]`);
        break;
      }}
      let sibIdx = 1;
      let s = cur.previousElementSibling;
      while (s) {{
        if (s.tagName === cur.tagName) sibIdx++;
        s = s.previousElementSibling;
      }}
      if (sibIdx > 1) part += `:nth-of-type(${{sibIdx}})`;
      parts.unshift(part);
      cur = cur.parentElement;
    }}
    return parts.join(' > ');
  }};
  let reactStack = [];
  let sourceFile = null, sourceLine = null, sourceCol = null, framework = null;
  try {{
    const fKey = Object.keys(target).find((k) => k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$'));
    if (fKey) {{
      framework = 'react';
      let f = target[fKey];
      for (let i = 0; f && i < 24; i++) {{
        if (f._debugSource && !sourceFile) {{
          sourceFile = f._debugSource.fileName || null;
          sourceLine = f._debugSource.lineNumber || null;
          sourceCol = f._debugSource.columnNumber || null;
        }}
        const t = f.type;
        const name = typeof t === 'function' ? (t.displayName || t.name) : (t && typeof t === 'object' ? (t.displayName || (t.render && (t.render.displayName || t.render.name))) : null);
        if (name && reactStack.length < 8 && reactStack[reactStack.length - 1] !== name) {{
          reactStack.push(String(name));
        }}
        f = f._debugOwner || f.return;
      }}
    }} else if (target.__vueParentComponent && target.__vueParentComponent.type) {{
      framework = 'vue';
      const vt = target.__vueParentComponent.type;
      sourceFile = vt.__file || null;
      if (vt.name || vt.__name) reactStack.push(String(vt.name || vt.__name));
    }} else if (target.__svelte_meta && target.__svelte_meta.loc) {{
      framework = 'svelte';
      sourceFile = target.__svelte_meta.loc.file || null;
      sourceLine = target.__svelte_meta.loc.line != null ? Number(target.__svelte_meta.loc.line) + 1 : null;
      sourceCol = target.__svelte_meta.loc.column != null ? Number(target.__svelte_meta.loc.column) + 1 : null;
    }}
  }} catch (_e) {{}}
  const html = (target.outerHTML || '').replace(/\s+/g, ' ').trim().slice(0, 220);
  return JSON.stringify({{
    tagName: (target.tagName || '').toLowerCase(),
    id: target.id || '',
    dataTestid: (target.getAttribute && target.getAttribute('data-testid')) || '',
    role: (target.getAttribute && target.getAttribute('role')) || '',
    ariaLabel: (target.getAttribute && target.getAttribute('aria-label')) || '',
    cssSelector: cssSel(target),
    outerHtmlSnippet: html,
    reactStack,
    sourceFile,
    sourceLine,
    sourceCol,
    framework
  }});
}})()"#
    )
}

pub fn encode_ws_client_text_frame(payload: &[u8]) -> Vec<u8> {
    let mask_key: [u8; 4] = [0x37, 0x91, 0xA4, 0x5B];
    let len = payload.len();
    let mut frame = Vec::with_capacity(len + 14);
    frame.push(0x81); // FIN + text frame
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask_key);
    for (idx, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask_key[idx & 3]);
    }
    frame
}

pub fn decode_ws_server_frame(reader: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 2];
    reader.read_exact(&mut hdr).ok()?;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = u64::from(hdr[1] & 0x7F);
    if len == 126 {
        let mut ext = [0u8; 2];
        reader.read_exact(&mut ext).ok()?;
        len = u64::from(u16::from_be_bytes(ext));
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).ok()?;
        len = u64::from_be_bytes(ext);
    }
    if len as usize > MAX_WS_FRAME_BYTES {
        return None;
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        reader.read_exact(&mut m).ok()?;
        Some(m)
    } else {
        None
    };
    let mut body = vec![0u8; len as usize];
    reader.read_exact(&mut body).ok()?;
    if let Some(m) = mask {
        for (idx, b) in body.iter_mut().enumerate() {
            *b ^= m[idx & 3];
        }
    }
    Some((opcode, body))
}

fn parse_loopback_ws_parts(ws_url: &str) -> Option<(String, String)> {
    if !is_loopback_ws_url(ws_url) {
        return None;
    }
    let without_scheme = ws_url.trim().strip_prefix("ws://")?;
    let (host_port, path_tail) = match without_scheme.split_once('/') {
        Some((hp, p)) => (hp.to_string(), format!("/{p}")),
        None => (without_scheme.to_string(), "/".to_string()),
    };
    Some((host_port, path_tail))
}

/// Evaluates `expression` (expected to return a JSON string) via loopback CDP WebSocket.
pub fn cdp_evaluate_json(
    ws_url: &str,
    expression: &str,
    timeout: Duration,
) -> Option<serde_json::Value> {
    let (host_port, path_tail) = parse_loopback_ws_parts(ws_url)?;
    let addr = host_port.parse().ok().or_else(|| {
        use std::net::ToSocketAddrs;
        host_port.to_socket_addrs().ok()?.next()
    })?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let ws_key = base64::engine::general_purpose::STANDARD.encode(b"atp-cdp-key-16bt");
    let req = format!(
        "GET {path_tail} HTTP/1.1\r\nHost: {host_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).ok()?;
    if !status_line.contains("101") {
        return None;
    }
    let mut hdr_count = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).ok()?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        hdr_count += 1;
        if hdr_count > 32 {
            return None;
        }
    }

    let rpc = serde_json::json!({
        "id": 1,
        "method": "Runtime.evaluate",
        "params": {
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": false
        }
    });
    let frame = encode_ws_client_text_frame(rpc.to_string().as_bytes());
    reader.get_mut().write_all(&frame).ok()?;

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let (opcode, body) = decode_ws_server_frame(&mut reader)?;
        if opcode == 0x8 {
            return None;
        }
        if opcode == 0x9 {
            // Ping -> ignore or Pong not required for quick 1-shot eval
            continue;
        }
        if opcode == 0x1 {
            let msg: serde_json::Value = serde_json::from_slice(&body).ok()?;
            if msg.get("id").and_then(|v| v.as_u64()) != Some(1) {
                continue;
            }
            let raw_val = msg
                .get("result")
                .and_then(|r| r.get("result"))
                .and_then(|r| r.get("value"))?;
            if let Some(json_str) = raw_val.as_str() {
                return serde_json::from_str(json_str).ok();
            }
            if raw_val.is_object() {
                return Some(raw_val.clone());
            }
            return None;
        }
    }
    None
}

/// Probes an open Chrome/Edge loopback debugging port for live DOM & framework source metadata.
pub fn inspect_browser_element_via_cdp(
    cmdline: &str,
    page_url: &str,
    window_title: &str,
    client_pt_dip: Option<(f64, f64)>,
    fallback_text: &str,
) -> Option<CdpElementProbe> {
    let port = extract_cdp_port_from_cmdline(cmdline)?;
    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let resp = ureq::get(&list_url)
        .timeout(Duration::from_millis(CDP_DISCOVERY_TIMEOUT_MS))
        .call()
        .ok()?;
    let targets: serde_json::Value = resp.into_json().ok()?;
    let arr = targets.as_array()?;
    let ws_url = select_matching_cdp_target(arr, page_url, window_title)?;
    let (vx, vy) = client_pt_dip.unwrap_or((10.0, 10.0));
    let js = build_cdp_probe_js(vx, vy, fallback_text);
    let val = cdp_evaluate_json(&ws_url, &js, Duration::from_millis(CDP_EVAL_TIMEOUT_MS))?;
    serde_json::from_value::<CdpElementProbe>(val).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn extracts_cdp_port_and_validates_loopback_target_selection() {
        assert_eq!(
            extract_cdp_port_from_cmdline(
                r#""chrome.exe" --remote-debugging-port=9222 --user-data-dir=C:\tmp"#
            ),
            Some(9222)
        );
        assert_eq!(
            extract_cdp_port_from_cmdline("msedge.exe --remote-debugging-port 9333"),
            Some(9333)
        );
        assert_eq!(
            extract_cdp_port_from_cmdline("Antigravity.exe --remote-debugging-port=0"),
            None
        );

        let targets = vec![
            serde_json::json!({
                "type": "page",
                "url": "https://evil.example/",
                "title": "Remote",
                "webSocketDebuggerUrl": "ws://evil.example:9222/devtools/page/1"
            }),
            serde_json::json!({
                "type": "page",
                "url": "http://localhost:5173/settings",
                "title": "Settings Page",
                "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/AAA"
            }),
        ];
        assert_eq!(
            select_matching_cdp_target(&targets, "http://localhost:5173/settings/", "Settings"),
            Some("ws://127.0.0.1:9222/devtools/page/AAA".to_string())
        );
    }

    #[test]
    fn loopback_cdp_mock_server_evaluates_react_fiber_and_css_selector() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();

        let server_thread = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept client");
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf);
            let handshake = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dummy\r\n\r\n";
            sock.write_all(handshake.as_bytes()).unwrap();

            let (op, req_body) = decode_ws_server_frame(&mut sock).expect("read client frame");
            assert_eq!(op, 0x1);
            let req_json: serde_json::Value = serde_json::from_slice(&req_body).unwrap();
            assert_eq!(req_json["method"], "Runtime.evaluate");

            let inner = serde_json::json!({
                "tagName": "button",
                "id": "submit-btn",
                "dataTestid": "save-order",
                "role": "button",
                "ariaLabel": "保存订单",
                "cssSelector": "#submit-btn",
                "outerHtmlSnippet": "<button id=\"submit-btn\">保存</button>",
                "reactStack": ["SaveButton", "OrderFooter", "CheckoutPage"],
                "sourceFile": "D:/repo/src/OrderFooter.tsx",
                "sourceLine": 42,
                "sourceCol": 11,
                "framework": "react"
            });
            let resp = serde_json::json!({
                "id": 1,
                "result": {
                    "result": {
                        "type": "string",
                        "value": inner.to_string()
                    }
                }
            });
            let payload = resp.to_string();
            let mut srv_frame = Vec::with_capacity(payload.len() + 4);
            srv_frame.push(0x81);
            srv_frame.push(126);
            srv_frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            srv_frame.extend_from_slice(payload.as_bytes());
            sock.write_all(&srv_frame).unwrap();
        });

        let ws_url = format!("ws://127.0.0.1:{port}/devtools/page/mock1");
        let js = build_cdp_probe_js(120.0, 240.0, "保存");
        let val = cdp_evaluate_json(&ws_url, &js, Duration::from_secs(2))
            .expect("cdp_evaluate_json must decode mock probe");
        let probe: CdpElementProbe = serde_json::from_value(val).unwrap();
        assert_eq!(probe.css_selector, "#submit-btn");
        assert_eq!(probe.data_testid, "save-order");
        assert_eq!(probe.framework.as_deref(), Some("react"));
        assert_eq!(probe.react_stack, vec!["SaveButton", "OrderFooter", "CheckoutPage"]);
        assert_eq!(probe.source_file.as_deref(), Some("D:/repo/src/OrderFooter.tsx"));
        assert_eq!(probe.source_line, Some(42));
        assert_eq!(probe.source_col, Some(11));

        server_thread.join().unwrap();
    }
}
