#[path = "browser_cdp.rs"]
pub mod browser_cdp;
#[path = "web_source_locate.rs"]
pub mod web_source_locate;

use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::cua_bridge;
use crate::pick::process::{find_listening_pid_for_tcp_port, inspect_process};
use crate::pick::types::{empty_screen_rect, CuaTargetHint};
use crate::pick::UiaElementInfo;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use uiautomation::types::{ControlType, TreeScope, UIProperty};
use uiautomation::UIAutomation;
use url::Url;
use web_source_locate::{WebSourceKind, WebSourceMatch, DEFAULT_LOCATE_BUDGET_MS};

const RED_DOODLE_LOCATE_BUDGET_MS: u64 = 140;

const BROWSER_EXES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "vivaldi.exe",
    "opera.exe",
    "arc.exe",
    "waterfox.exe",
    "zen.exe",
    "chromium.exe",
];

pub fn matches(ctx: &AdapterContext) -> bool {
    BROWSER_EXES.contains(&ctx.proc_meta.exe_name.as_str())
}

pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let raw_url = find_browser_url_via_uia(ctx.hwnd).or_else(|| extract_url_like_from_element(ctx));
    let u = raw_url?;
    let out = run_for_url(ctx, &u, None);
    if out.lines.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Runs the browser adapter pipeline against an explicit `raw_url` (and optional
/// `localhost_cwd_override`), executing `file:///` HTML locating or `<= 180ms` `localhost`
/// component reverse-search and populating `display_name`, `lines`, `paths`, and `cua_hint`.
pub fn run_for_url(
    ctx: &AdapterContext,
    raw_url: &str,
    localhost_cwd_override: Option<&Path>,
) -> AdapterOutput {
    let mut out = AdapterOutput::new("browser");
    let normalized = normalize_browser_url(raw_url);
    out.lines.push(format!("page_url: {normalized}"));

    let query = web_source_locate::build_query_from_context(ctx, &normalized);
    let budget_ms = if ctx.is_red_doodle {
        RED_DOODLE_LOCATE_BUDGET_MS
    } else {
        DEFAULT_LOCATE_BUDGET_MS
    };
    let budget = Duration::from_millis(budget_ms);

    if let Some((host, port)) = extract_loopback_port(&normalized) {
        let mut resolved_cwd = localhost_cwd_override
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf);

        if let Some(ref dir) = resolved_cwd {
            out.badge = Some(format!("{host}:{port}"));
            out.lines
                .push(format!("localhost_cwd: {}", dir.to_string_lossy()));
        } else if let Some(srv_pid) = find_listening_pid_for_tcp_port(port) {
            let srv_meta = inspect_process(srv_pid, &HashMap::new());
            out.badge = Some(format!("{host}:{port} -> {}", srv_meta.exe_name));
            out.lines.push(format!(
                "localhost_server: pid={} exe={}",
                srv_pid, srv_meta.exe_path
            ));
            if !srv_meta.cmdline.is_empty() {
                out.lines
                    .push(format!("localhost_cmdline: {}", srv_meta.cmdline));
            }
            if let Some(ref cwd) = srv_meta.cwd {
                out.lines.push(format!("localhost_cwd: {cwd}"));
            }
            resolved_cwd = web_source_locate::resolve_localhost_project_root(
                port,
                srv_meta.cwd.as_deref(),
                Some(srv_meta.cmdline.as_str()),
                ctx.proc_meta.mapped_source_dir.as_deref(),
            );
            if srv_meta.cwd.is_none() {
                if let Some(ref dir) = resolved_cwd {
                    out.lines
                        .push(format!("localhost_cwd: {}", dir.to_string_lossy()));
                }
            }
        } else {
            out.badge = Some(format!("{host}:{port}"));
            resolved_cwd = web_source_locate::resolve_localhost_project_root(
                port,
                None,
                None,
                ctx.proc_meta.mapped_source_dir.as_deref(),
            );
            if let Some(ref dir) = resolved_cwd {
                out.lines
                    .push(format!("localhost_cwd: {}", dir.to_string_lossy()));
            }
        }

        if let Some(project_root) = resolved_cwd {
            if let Some(located) =
                web_source_locate::locate_localhost_source(&project_root, &query, budget)
            {
                apply_source_match_to_output(&mut out, &located);
            }
            push_unique_path(&mut out.paths, project_root.to_string_lossy().to_string());
        }
    } else if is_file_scheme_url(&normalized) {
        if let Some(local_path) = web_source_locate::decode_file_url_to_path(&normalized) {
            if crate::win32_util::is_safe_local_non_unc_path(&local_path) {
                let p_str = local_path.to_string_lossy().to_string();
                out.lines.push(format!("local_file_url_path: {p_str}"));
                push_unique_path(&mut out.paths, p_str);

                if let Some(located) =
                    web_source_locate::locate_in_local_html(&local_path, &query, budget)
                {
                    out.badge = Some(located.location.clone());
                    apply_source_match_to_output(&mut out, &located);
                } else if local_path.is_file() {
                    if let Some(fname) = local_path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .filter(|s| !s.is_empty())
                    {
                        out.display_name = Some(fname.clone());
                        out.badge = Some(fname);
                    }
                }
            }
        }
    } else if let Ok(parsed) = Url::parse(&normalized) {
        if out.badge.is_none() {
            out.badge = parsed.host_str().map(|h| h.to_string());
        }
    }

    if ctx.hwnd != 0 {
        if let Some((tap_x, tap_y)) = ctx.tap_point {
            let hwnd_win = windows::Win32::Foundation::HWND(ctx.hwnd as *mut std::ffi::c_void);
            let dpi_scale = crate::pick::grounding::dpi_scale_for_point(tap_x, tap_y).max(1.0);
            let client_dip = crate::pick::grounding::screen_to_client_point_hwnd(
                hwnd_win,
                (tap_x, tap_y),
            )
            .map(|(cx, cy)| (f64::from(cx) / dpi_scale, f64::from(cy) / dpi_scale));
            let fallback_label = ctx
                .primary_element
                .as_ref()
                .map(|e| e.name.as_str())
                .unwrap_or("");
            if let Some(cdp) = browser_cdp::inspect_browser_element_via_cdp(
                &ctx.proc_meta.cmdline,
                &normalized,
                &ctx.window_title,
                client_dip,
                fallback_label,
            ) {
                if !cdp.css_selector.is_empty() {
                    out.lines.push(format!(
                        "cdp_css_selector: {}",
                        crate::pick::grounding::sanitize_prompt_inline(&cdp.css_selector)
                    ));
                }
                if !cdp.data_testid.is_empty() {
                    out.lines.push(format!(
                        "cdp_data_testid: {}",
                        crate::pick::grounding::sanitize_prompt_inline(&cdp.data_testid)
                    ));
                }
                if !cdp.react_stack.is_empty() {
                    let fw = cdp.framework.as_deref().unwrap_or("component");
                    out.lines.push(format!(
                        "cdp_{fw}_stack: {}",
                        cdp.react_stack.join(" -> ")
                    ));
                }
                if let Some(ref sf) = cdp.source_file {
                    let sf_path = Path::new(sf);
                    if crate::win32_util::is_safe_local_non_unc_path(sf_path) {
                        let loc = match (cdp.source_line, cdp.source_col) {
                            (Some(line), Some(col)) => format!("{sf}:{line}:{col}"),
                            (Some(line), None) => format!("{sf}:{line}"),
                            _ => sf.clone(),
                        };
                        out.lines.push(format!(
                            "cdp_source_location: {}",
                            crate::pick::grounding::sanitize_prompt_inline(&loc)
                        ));
                        if sf_path.is_file() {
                            let abs = sf.clone();
                            if let Some(pos) = out.paths.iter().position(|p| p.eq_ignore_ascii_case(&abs)) {
                                out.paths.remove(pos);
                            }
                            out.paths.insert(0, abs);
                        }
                    }
                }
                if !cdp.outer_html_snippet.is_empty() {
                    out.lines.push(format!(
                        "cdp_outer_html: {}",
                        crate::pick::grounding::sanitize_prompt_inline(&cdp.outer_html_snippet)
                    ));
                }
            }
        }
    }

    out.cua_hint = build_browser_cua_hint(ctx, out.display_name.as_deref());
    out
}

fn apply_source_match_to_output(out: &mut AdapterOutput, located: &WebSourceMatch) {
    out.display_name = Some(located.file_name.clone());
    out.lines
        .push(format!("source_location: {}", located.location));
    out.lines
        .push(format!("source_file: {}", located.abs_path.to_string_lossy()));
    out.lines.push(format!("source_line: {}", located.line));
    out.lines
        .push(format!("source_match_kind: {}", located.kind.as_str()));
    out.lines.push(format!(
        "source_score: {} (elapsed_ms={} scanned={}{})",
        located.score,
        located.elapsed_ms,
        located.files_scanned,
        if located.timed_out { " timed_out=true" } else { "" }
    ));
    if !located.matched_signals.is_empty() {
        out.lines.push(format!(
            "source_signals: {}",
            located.matched_signals.join(",")
        ));
    }
    if !located.outer_tag_snippet.is_empty() {
        let key = match located.kind {
            WebSourceKind::LocalHtmlFile => "source_outer_tag",
            WebSourceKind::LocalhostComponent => "source_snippet",
        };
        out.lines
            .push(format!("{key}: {}", located.outer_tag_snippet));
    }

    // Put the located source file first so downstream `fs_meta` inspects it directly.
    let abs_str = located.abs_path.to_string_lossy().to_string();
    if let Some(pos) = out.paths.iter().position(|p| p.eq_ignore_ascii_case(&abs_str)) {
        out.paths.remove(pos);
    }
    out.paths.insert(0, abs_str);
}

fn push_unique_path(paths: &mut Vec<String>, candidate: String) {
    if candidate.trim().is_empty() {
        return;
    }
    if !paths.iter().any(|p| p.eq_ignore_ascii_case(&candidate)) {
        paths.push(candidate);
    }
}

fn is_file_scheme_url(url: &str) -> bool {
    url.trim()
        .get(..5)
        .is_some_and(|pfx| pfx.eq_ignore_ascii_case("file:"))
}

fn build_browser_cua_hint(
    ctx: &AdapterContext,
    display_name: Option<&str>,
) -> Option<CuaTargetHint> {
    if let Some(el) = &ctx.primary_element {
        let mut hint = cua_bridge::build_cua_target_hint_from_element(
            ctx.proc_meta.pid,
            ctx.hwnd,
            el,
            ctx.tap_point,
            None,
        );
        if hint.name.is_empty() {
            if let Some(dn) = display_name.filter(|s| !s.trim().is_empty()) {
                hint.name = dn.to_string();
            }
        }
        return Some(hint);
    }

    if let Some(bbox) = ctx.selection_bbox {
        let fallback_name = display_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                ctx.elements
                    .first()
                    .map(|e| e.name.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or(&ctx.window_title);
        return Some(cua_bridge::build_cua_target_hint_for_region(
            ctx.proc_meta.pid,
            ctx.hwnd,
            bbox,
            ctx.tap_point,
            None,
            "Document",
            fallback_name,
        ));
    }

    if ctx.hwnd != 0 || ctx.proc_meta.pid != 0 {
        let rect = ctx
            .elements
            .first()
            .map(|e| e.rect)
            .unwrap_or_else(empty_screen_rect);
        let fallback_name = display_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&ctx.window_title);
        return Some(cua_bridge::build_cua_target_hint_for_region(
            ctx.proc_meta.pid,
            ctx.hwnd,
            rect,
            ctx.tap_point,
            None,
            "Document",
            fallback_name,
        ));
    }

    None
}

fn extract_url_like_from_element(ctx: &AdapterContext) -> Option<String> {
    let inspect_el = |el: &UiaElementInfo| -> Option<String> {
        for cand in [&el.value, &el.name, &el.help_text] {
            let t = cand.trim();
            if looks_like_browser_url(t) {
                return Some(t.to_string());
            }
        }
        None
    };

    if let Some(el) = &ctx.primary_element {
        if let Some(found) = inspect_el(el) {
            return Some(found);
        }
    }
    for el in &ctx.elements {
        if let Some(found) = inspect_el(el) {
            return Some(found);
        }
    }
    None
}

fn looks_like_browser_url(t: &str) -> bool {
    let lower = t.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file:///")
        || lower.starts_with("file://")
        || lower.starts_with("localhost:")
        || lower.starts_with("127.0.0.1:")
        || lower.starts_with("[::1]:")
}

fn find_browser_url_via_uia(hwnd: isize) -> Option<String> {
    if hwnd == 0 {
        return None;
    }
    let automation = UIAutomation::new().ok()?;
    let root = automation
        .element_from_handle(uiautomation::types::Handle::from(hwnd))
        .ok()?;
    let edit_cond = automation
        .create_property_condition(
            UIProperty::ControlType,
            (ControlType::Edit as i32).into(),
            None,
        )
        .ok()?;
    let edits = root.find_all(TreeScope::Descendants, &edit_cond).ok()?;

    for edit in edits.into_iter().take(24) {
        let name = edit.get_name().unwrap_or_default().to_ascii_lowercase();
        let aid = edit
            .get_automation_id()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let looks_like_addr = name.contains("address")
            || name.contains("地址")
            || name.contains("search or enter")
            || aid.contains("address")
            || aid.contains("urlbar")
            || aid.contains("omnibox");

        if let Ok(val_var) = edit.get_property_value(UIProperty::ValueValue) {
            let val = crate::pick::clean_uia_variant_string(&val_var.to_string());
            if !val.is_empty()
                && (looks_like_addr
                    || val.starts_with("http://")
                    || val.starts_with("https://")
                    || val.starts_with("file:///")
                    || val.starts_with("localhost:"))
            {
                return Some(val);
            }
        }
    }
    None
}

pub fn normalize_browser_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return trimmed.to_string();
    }
    if trimmed.starts_with("localhost:")
        || trimmed.starts_with("127.0.0.1:")
        || trimmed.starts_with("[::1]:")
    {
        return format!("http://{trimmed}");
    }
    format!("https://{trimmed}")
}

pub fn extract_loopback_port(url_str: &str) -> Option<(String, u16)> {
    let parsed = Url::parse(url_str).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_local = matches!(
        host.as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]" | "0.0.0.0"
    ) || host.ends_with(".localhost");
    if !is_local {
        return None;
    }
    let port = parsed.port_or_known_default()?;
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::captures::ScreenRect;
    use crate::pick::types::PickGestureKind;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    fn make_browser_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "atp_browser_adapter_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp browser test dir");
        dir
    }

    #[test]
    fn parses_localhost_ports_and_normalizes_omnibox_urls() {
        let u1 = normalize_browser_url("localhost:5173/dashboard");
        assert_eq!(u1, "http://localhost:5173/dashboard");
        assert_eq!(
            extract_loopback_port(&u1),
            Some(("localhost".to_string(), 5173))
        );

        let u2 = normalize_browser_url("http://127.0.0.1:3080/?dsh_bar_clone=1");
        assert_eq!(
            extract_loopback_port(&u2),
            Some(("127.0.0.1".to_string(), 3080))
        );

        let ext = normalize_browser_url("github.com/deepseek-ai");
        assert_eq!(ext, "https://github.com/deepseek-ai");
        assert_eq!(extract_loopback_port(&ext), None);
    }

    #[test]
    fn run_for_url_locates_localhost_deploy_card_and_populates_output_fields_within_180ms() {
        let root = make_browser_test_dir("localhost_react");
        let comp_dir = root.join("src").join("components");
        fs::create_dir_all(&comp_dir).expect("create src/components");
        fs::create_dir_all(root.join("node_modules").join("dup")).expect("create node_modules");
        fs::write(
            root.join("node_modules").join("dup").join("DeployCard.tsx"),
            "export const DeployCard = () => <button id=\"deploy-btn\" className=\"deploy-card-cta\">一键部署</button>;\n",
        )
        .expect("write node_modules decoy");

        let mut lines = vec!["import React from 'react';".to_string()];
        for i in 2..=41 {
            lines.push(format!("// line {i}"));
        }
        lines.push(
            "export const DeployCard = () => <button id=\"deploy-btn\" className=\"deploy-card-cta\" aria-label=\"一键部署按钮\">一键部署</button>;"
                .to_string(),
        ); // line 42
        let target_file = comp_dir.join("DeployCard.tsx");
        fs::write(&target_file, lines.join("\n")).expect("write DeployCard.tsx");

        let mut ctx = AdapterContext::default();
        ctx.proc_meta.pid = 7788;
        ctx.proc_meta.exe_name = "msedge.exe".to_string();
        ctx.window_title = "Deploy Dashboard - Microsoft Edge".to_string();
        ctx.tap_point = Some((480, 320));
        ctx.primary_element = Some(UiaElementInfo {
            name: "一键部署".to_string(),
            control_type: "Button".to_string(),
            automation_id: "deploy-btn".to_string(),
            class_name: "deploy-card-cta".to_string(),
            help_text: "一键部署按钮".to_string(),
            rect: ScreenRect {
                x: 400,
                y: 300,
                w: 160,
                h: 40,
            },
            ..UiaElementInfo::default()
        });

        let t0 = Instant::now();
        let out = run_for_url(&ctx, "localhost:5173/deploy", Some(&root));
        let elapsed_ms = t0.elapsed().as_millis() as u64;

        assert!(
            elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS,
            "browser::run_for_url took {elapsed_ms}ms > {DEFAULT_LOCATE_BUDGET_MS}ms"
        );
        assert_eq!(out.adapter, "browser");
        assert_eq!(out.display_name.as_deref(), Some("DeployCard.tsx"));
        assert!(
            out.lines
                .iter()
                .any(|l| l == "source_location: src/components/DeployCard.tsx:42"),
            "missing source_location in lines: {:?}",
            out.lines
        );
        assert_eq!(
            out.paths.first().map(|s| s.to_ascii_lowercase()),
            Some(target_file.to_string_lossy().to_ascii_lowercase())
        );
        assert!(
            out.paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&root.to_string_lossy())),
            "project root should be retained in out.paths"
        );
        let hint = out.cua_hint.expect("cua_hint must be populated");
        assert_eq!(hint.delivery_mode, "background");
        assert_eq!(hint.pid, 7788);
        assert_eq!(hint.control_type, "Button");
        assert_eq!(hint.automation_id, "deploy-btn");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_for_url_decodes_chinese_file_url_and_populates_html_outer_tag_and_cua_hint() {
        let root = make_browser_test_dir("file_url_cn");
        let html_file = root.join("中文目录").join("需求原型.html");
        fs::create_dir_all(html_file.parent().unwrap()).expect("create cn dir");
        fs::write(
            &html_file,
            "<!DOCTYPE html>\n<html>\n<body>\n  <article id=\"card-cn\" class=\"feature-card\">\n    <h3>智能切墩引擎</h3>\n  </article>\n</body>\n</html>\n",
        )
        .expect("write cn html");

        let file_url = Url::from_file_path(&html_file)
            .expect("from_file_path")
            .to_string();

        let mut ctx = AdapterContext::default();
        ctx.proc_meta.pid = 5566;
        ctx.proc_meta.exe_name = "chrome.exe".to_string();
        ctx.gesture = PickGestureKind::Box;
        ctx.selection_bbox = Some(ScreenRect {
            x: 120,
            y: 180,
            w: 320,
            h: 90,
        });
        ctx.elements = vec![UiaElementInfo {
            name: "智能切墩引擎".to_string(),
            control_type: "Heading".to_string(),
            ancestors: vec!["Group(name=\"\", id=\"card-cn\", class=\"feature-card\")".to_string()],
            ..UiaElementInfo::default()
        }];

        let out = run_for_url(&ctx, &file_url, None);
        assert_eq!(out.display_name.as_deref(), Some("需求原型.html"));
        assert!(out
            .lines
            .iter()
            .any(|l| l.starts_with("local_file_url_path:") && l.contains("需求原型.html")));
        assert!(
            out.lines
                .iter()
                .any(|l| l == "source_location: 需求原型.html:5" || l == "source_location: 需求原型.html:4"),
            "unexpected source_location lines: {:?}",
            out.lines
        );
        assert!(
            out.lines
                .iter()
                .any(|l| l.starts_with("source_outer_tag: <") && l.contains("智能切墩引擎")),
            "expected outer tag snippet in lines: {:?}",
            out.lines
        );
        let hint = out.cua_hint.expect("cua_hint from selection_bbox");
        assert_eq!(hint.delivery_mode, "background");
        assert_eq!(hint.pid, 5566);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_for_url_preserves_external_https_host_badge_without_overriding_display_name() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.pid = 1234;
        ctx.proc_meta.exe_name = "chrome.exe".to_string();
        ctx.primary_element = Some(UiaElementInfo {
            name: "Star".to_string(),
            control_type: "Button".to_string(),
            ..UiaElementInfo::default()
        });

        let out = run_for_url(&ctx, "github.com/deepseek-ai/DeepSeek-V3", None);
        assert_eq!(out.badge.as_deref(), Some("github.com"));
        assert!(
            out.display_name.is_none(),
            "external https pages should not override element display_name"
        );
        assert!(out.cua_hint.is_some());
    }
}
