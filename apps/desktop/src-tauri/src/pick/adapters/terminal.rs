use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::process::{list_child_processes, query_wmi_cmdline, read_process_cwd};
use crate::pick::UiaElementInfo;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};
use uiautomation::patterns::UITextPattern;
use uiautomation::types::{ControlType, Point, TextPatternRangeEndpoint, TextUnit, TreeScope, UIProperty};
use uiautomation::UIAutomation;

/// Maximum number of trailing terminal buffer lines attached for context.
pub const TERMINAL_TAIL_LINE_LIMIT: usize = 80;
/// Maximum number of selected-excerpt lines attached alongside the 80-line tail.
const TERMINAL_SELECTED_LINE_LIMIT: usize = 40;
/// Maximum character length for refined `display_name` (aligned with `pick::generate_refined_display_name`).
const MAX_DISPLAY_NAME_CHARS: usize = 26;
/// Maximum descendant depth when walking `WindowsTerminal -> OpenConsole -> pwsh -> command`.
const MAX_CHILD_TREE_DEPTH: u8 = 3;
/// Maximum total descendant processes inspected in one run.
const MAX_CHILD_DISCOVERY: usize = 16;
/// Maximum non-wrapper child rows emitted into `AdapterOutput.lines`.
const MAX_EMITTED_CHILDREN: usize = 8;

const TERMINAL_EXES: &[&str] = &[
    "windowsterminal.exe",
    "wt.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "mintty.exe",
    "conhost.exe",
    "openconsole.exe",
    "bash.exe",
    "git-bash.exe",
    "wsl.exe",
    "conemu64.exe",
    "conemu.exe",
    "tabby.exe",
    "hyper.exe",
];

const CONSOLE_WRAPPER_EXES: &[&str] = &["openconsole.exe", "conhost.exe", "csrss.exe"];

const SHELL_HOST_EXES: &[&str] = &[
    "windowsterminal.exe",
    "wt.exe",
    "openconsole.exe",
    "conhost.exe",
    "pwsh.exe",
    "powershell.exe",
    "cmd.exe",
    "bash.exe",
    "sh.exe",
    "zsh.exe",
    "fish.exe",
    "nu.exe",
    "wsl.exe",
    "wslhost.exe",
    "mintty.exe",
    "git-bash.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "conemu64.exe",
    "conemu.exe",
    "tabby.exe",
    "hyper.exe",
];

/// Snapshot of a child process inside a terminal session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalChildInfo {
    pub pid: u32,
    pub exe_name: String,
    pub cwd: Option<String>,
    pub cmdline: String,
    pub depth: u8,
}

pub fn matches(ctx: &AdapterContext) -> bool {
    let exe_lower = ctx.proc_meta.exe_name.trim().to_ascii_lowercase();
    if TERMINAL_EXES.contains(&exe_lower.as_str()) {
        return true;
    }
    // Also match integrated terminal inside IDEs when picked element(s) or ancestors mention terminal/xterm.
    if let Some(el) = &ctx.primary_element {
        if element_looks_like_terminal(el) {
            return true;
        }
    }
    if ctx.elements.iter().any(element_looks_like_terminal) {
        return true;
    }
    false
}

fn element_looks_like_terminal(el: &UiaElementInfo) -> bool {
    let joined = format!(
        "{} {} {} {}",
        el.name,
        el.automation_id,
        el.class_name,
        el.ancestors.join(" ")
    )
    .to_ascii_lowercase();
    joined.contains("terminal") || joined.contains("xterm")
}

pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let children = inspect_terminal_children(ctx.proc_meta.pid, ctx.is_red_doodle);

    let (uia_tail, uia_selection) = if ctx.hwnd != 0
        && !crate::pick::uia_fast::is_uia_forbidden_for_pid(ctx.proc_meta.pid)
    {
        let probe_point = ctx
            .selection_bbox
            .map(|r| (r.x + r.w / 2, r.y + r.h / 2))
            .or(ctx.tap_point);
        extract_terminal_context_via_uia(ctx.hwnd, probe_point, TERMINAL_TAIL_LINE_LIMIT)
    } else {
        (None, None)
    };

    build_terminal_output(
        ctx,
        &children,
        uia_tail.as_deref(),
        uia_selection.as_deref(),
    )
}

/// Pure, deterministic terminal adapter output builder.
///
/// Always attaches real child/shell `cwd`, `cmdline`, and up to the last 80 lines of buffer context
/// whenever `selection_bbox`, `elements`, selected text, child processes, or UIA buffer text exist,
/// and produces a refined `display_name` (`Terminal·报错堆栈`, `Terminal·<cmd>`, or `Terminal`).
pub fn build_terminal_output(
    ctx: &AdapterContext,
    children: &[TerminalChildInfo],
    uia_tail_text: Option<&str>,
    uia_selected_text: Option<&str>,
) -> Option<AdapterOutput> {
    let mut out = AdapterOutput::new("terminal");

    let non_wrapper_children: Vec<&TerminalChildInfo> = children
        .iter()
        .filter(|c| !is_console_wrapper(&c.exe_name))
        .collect();

    // 1. Resolve best active child/shell `cwd` and `cmdline` (deepest non-wrapper child preferred).
    let active_cwd = select_best_cwd(&non_wrapper_children, ctx);
    let active_cmdline = select_best_cmdline(&non_wrapper_children, ctx);

    if let Some(ref cwd) = active_cwd {
        out.lines.push(format!("terminal_cwd: {cwd}"));
        push_unique_path(&mut out.paths, cwd);
    }
    if let Some(ref cmd) = active_cmdline {
        out.lines.push(format!("terminal_cmdline: {cmd}"));
    }

    for child in non_wrapper_children.iter().take(MAX_EMITTED_CHILDREN) {
        if let Some(ref cwd_path) = child.cwd {
            let trimmed = cwd_path.trim();
            if !trimmed.is_empty() {
                if out.badge.is_none() {
                    out.badge = Some(format!("{} @ {trimmed}", child.exe_name));
                }
                push_unique_path(&mut out.paths, trimmed);
            }
        }
        let cwd_disp = child
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("-");
        let cmd_disp = child.cmdline.trim();
        out.lines.push(format!(
            "terminal_child: pid={} exe={} cwd={} cmd={}",
            child.pid,
            child.exe_name,
            cwd_disp,
            if cmd_disp.is_empty() { "-" } else { cmd_disp }
        ));
    }

    if let Some(ref own_cwd) = ctx.proc_meta.cwd {
        let trimmed = own_cwd.trim();
        if !trimmed.is_empty() {
            if out.badge.is_none() && !ctx.proc_meta.exe_name.trim().is_empty() {
                out.badge = Some(format!("{} @ {trimmed}", ctx.proc_meta.exe_name));
            }
            if out.paths.is_empty() {
                push_unique_path(&mut out.paths, trimmed);
            }
        }
    }

    // 2. Collect boxed/element/UIA selected text and enforce strictly <= 80-line buffer tail.
    let selected_text = collect_selected_text(ctx, uia_selected_text);
    let has_selection_context =
        ctx.selection_bbox.is_some() || !ctx.elements.is_empty() || !selected_text.is_empty();

    let uia_tail_trimmed = uia_tail_text
        .map(|raw| take_last_n_lines(raw, TERMINAL_TAIL_LINE_LIMIT))
        .filter(|s| !s.trim().is_empty());
    let selected_tail_trimmed = if selected_text.is_empty() {
        None
    } else {
        let t = take_last_n_lines(&selected_text, TERMINAL_TAIL_LINE_LIMIT);
        if t.trim().is_empty() {
            None
        } else {
            Some(t)
        }
    };

    let tail_80 = uia_tail_trimmed.or(selected_tail_trimmed.clone());

    // 3. Classify error stacktrace vs active command name -> refined `display_name`.
    let has_error = (!selected_text.is_empty() && contains_error_stacktrace(&selected_text))
        || tail_80
            .as_deref()
            .map(contains_error_stacktrace)
            .unwrap_or(false);

    let command_name = extract_terminal_command_name(
        &non_wrapper_children,
        &ctx.proc_meta.cmdline,
        tail_80.as_deref(),
        if selected_text.is_empty() {
            None
        } else {
            Some(selected_text.as_str())
        },
        &ctx.window_title,
    );

    if has_error {
        out.lines.push("terminal_error_detected: true".to_string());
    }
    if let Some(ref cmd) = command_name {
        out.lines.push(format!("terminal_command: {cmd}"));
    }

    // When both a specific boxed/selected excerpt and a broader UIA 80-line buffer exist,
    // preserve the selected excerpt separately if it isn't already identical to the tail.
    if has_selection_context && !selected_text.is_empty() {
        let excerpt = take_last_n_lines(&selected_text, TERMINAL_SELECTED_LINE_LIMIT);
        let duplicates_tail = tail_80
            .as_deref()
            .map(|t| t.trim() == excerpt.trim())
            .unwrap_or(false);
        if !excerpt.trim().is_empty() && !duplicates_tail {
            out.lines
                .push(format!("terminal_selected_excerpt:\n{excerpt}"));
        }
    }

    if let Some(ref tail) = tail_80 {
        if !tail.trim().is_empty() {
            out.lines.push(format!("terminal_last_80_lines:\n{tail}"));
        }
    }

    let display_name = format_terminal_display_name(command_name.as_deref(), has_error);
    out.display_name = Some(display_name.clone());
    if out.badge.is_none() {
        out.badge = Some(display_name);
    }

    if out.lines.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Keeps at most the last `max_lines` non-trailing-blank lines of a terminal screen buffer.
pub fn take_last_n_lines(raw: &str, max_lines: usize) -> String {
    if max_lines == 0 {
        return String::new();
    }
    let trimmed_rows: Vec<&str> = raw.lines().map(|l| l.trim_end()).collect();
    // Drop trailing blank padding lines common in terminal screen buffers.
    let last_content_idx = trimmed_rows
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map(|i| i + 1)
        .unwrap_or(0);
    let slice = &trimmed_rows[..last_content_idx];
    let start = slice.len().saturating_sub(max_lines);
    slice[start..].join("\n")
}

/// Detects whether terminal output/selection contains an error diagnostic or stack trace.
///
/// Filters out benign zero-count summaries (such as `0 failed` or `0 errors`) so successful
/// test/build runs like `cargo test` (`12 passed; 0 failed`) are not misclassified as errors.
pub fn contains_error_stacktrace(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }

    let mut has_python_frame = false;
    let mut has_stack_at_frame = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        // Strong stack-trace & Chinese error markers (unaffected by zero-count summaries).
        if lower.contains("traceback")
            || lower.contains("panicked")
            || lower.contains("panic!")
            || lower.contains("stack backtrace")
            || lower.contains("backtrace:")
            || lower.contains("exception")
            || lower.contains("segmentation fault")
            || lower.contains("segfault")
            || lower.contains("assertion failed")
            || lower.contains("npm err!")
            || lower.contains("unhandledpromiserejection")
            || lower.contains("fatal:")
            || lower.contains("fatal error")
            || trimmed.contains("报错")
            || trimmed.contains("堆栈")
            || trimmed.contains("异常")
        {
            return true;
        }

        if has_ascii_word(&lower, "panic") {
            return true;
        }

        if lower.starts_with("file \"") && lower.contains(", line ") {
            has_python_frame = true;
        }
        if raw_line.starts_with("    at ") || raw_line.starts_with("\tat ") {
            has_stack_at_frame = true;
        }

        // Neutralize benign zero-error / zero-failure summary counters before testing error/failed.
        let sanitized = neutralize_zero_error_summaries(&lower);
        if sanitized.contains("error") || has_ascii_word(&sanitized, "failed") {
            return true;
        }
    }

    has_python_frame || has_stack_at_frame
}

/// Formats the refined terminal capsule `display_name` (<= 26 chars).
pub fn format_terminal_display_name(
    command_name: Option<&str>,
    is_error_stacktrace: bool,
) -> String {
    if is_error_stacktrace {
        return "Terminal·报错堆栈".to_string();
    }
    if let Some(cmd) = command_name.map(str::trim).filter(|s| !s.is_empty()) {
        let prefix = "Terminal·";
        let max_cmd_chars = MAX_DISPLAY_NAME_CHARS.saturating_sub(prefix.chars().count());
        let clipped = truncate_chars(cmd, max_cmd_chars);
        if !clipped.is_empty() {
            return format!("{prefix}{clipped}");
        }
    }
    "Terminal".to_string()
}

/// Extracts a concise command label (e.g. `cargo test`, `npm run dev`, `pytest`) from
/// child process command lines, terminal prompt history, or window title.
pub fn extract_terminal_command_name(
    children: &[&TerminalChildInfo],
    parent_cmdline: &str,
    tail_text: Option<&str>,
    selected_text: Option<&str>,
    window_title: &str,
) -> Option<String> {
    // 1. Deepest non-shell foreground child process (e.g. `cargo.exe test`, `python.exe app.py`).
    if let Some(child) = children
        .iter()
        .filter(|c| !is_shell_host(&c.exe_name))
        .max_by_key(|c| c.depth)
    {
        if let Some(cmd) = parse_command_label_from_cmdline(&child.cmdline, Some(&child.exe_name)) {
            return Some(cmd);
        }
    }

    // 2. Shell child invoked with inline command flag (`/c`, `-c`, `-Command`).
    for child in children.iter().rev() {
        if let Some(cmd) = parse_shell_inline_command(&child.cmdline) {
            return Some(cmd);
        }
    }

    // 3. Parent process cmdline if non-shell or carrying inline shell command.
    if !parent_cmdline.trim().is_empty() {
        if let Some(cmd) = parse_shell_inline_command(parent_cmdline) {
            return Some(cmd);
        }
        let tokens = split_cmdline_tokens(parent_cmdline);
        if let Some(first) = tokens.first() {
            let exe = extract_exe_basename(first);
            if !is_shell_host(&exe) {
                if let Some(cmd) = parse_command_label_from_cmdline(parent_cmdline, None) {
                    return Some(cmd);
                }
            }
        }
    }

    // 4. Last prompt-invoked command visible in selected text or terminal buffer tail.
    if let Some(sel) = selected_text {
        if let Some(cmd) = extract_last_prompt_command(sel) {
            return Some(cmd);
        }
    }
    if let Some(tail) = tail_text {
        if let Some(cmd) = extract_last_prompt_command(tail) {
            return Some(cmd);
        }
    }

    // 5. Meaningful command-like window title (ignoring generic terminal titles & bare paths).
    extract_command_from_window_title(window_title)
}

fn inspect_terminal_children(root_pid: u32, is_red_doodle: bool) -> Vec<TerminalChildInfo> {
    if root_pid == 0 {
        return Vec::new();
    }

    let mut discovered: Vec<(u32, String, u8)> = Vec::new();
    let mut visited: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<(u32, u8)> = VecDeque::new();
    visited.insert(root_pid);
    queue.push_back((root_pid, 0));

    while let Some((pid, depth)) = queue.pop_front() {
        if depth >= MAX_CHILD_TREE_DEPTH || discovered.len() >= MAX_CHILD_DISCOVERY {
            break;
        }
        for (child_pid, child_name) in list_child_processes(pid) {
            if visited.insert(child_pid) {
                let next_depth = depth + 1;
                discovered.push((child_pid, child_name, next_depth));
                if discovered.len() >= MAX_CHILD_DISCOVERY {
                    break;
                }
                queue.push_back((child_pid, next_depth));
            }
        }
    }

    // Read fast PEB `cwd` for every non-wrapper child; budget slower WMI `cmdline` queries
    // prioritizing deepest foreground processes first.
    let wmi_budget = Duration::from_millis(if is_red_doodle { 180 } else { 320 });
    let wmi_max_queries = if is_red_doodle { 2 } else { 4 };
    let started = Instant::now();

    let mut non_wrapper_indices: Vec<usize> = discovered
        .iter()
        .enumerate()
        .filter(|(_, (_, name, _))| !is_console_wrapper(name))
        .map(|(i, _)| i)
        .collect();
    // Deepest children first so running tools (`cargo`/`python`/`node`) get WMI cmdline first.
    non_wrapper_indices.sort_by(|&a, &b| discovered[b].2.cmp(&discovered[a].2));

    let mut cmdlines: Vec<String> = vec![String::new(); discovered.len()];
    for idx in non_wrapper_indices.into_iter().take(wmi_max_queries) {
        if started.elapsed() >= wmi_budget {
            break;
        }
        let pid = discovered[idx].0;
        if let Some(cmd) = query_wmi_cmdline(pid) {
            cmdlines[idx] = cmd;
        }
    }

    discovered
        .into_iter()
        .enumerate()
        .map(|(i, (pid, exe_name, depth))| {
            let cwd = if is_console_wrapper(&exe_name) {
                None
            } else {
                read_process_cwd(pid)
            };
            TerminalChildInfo {
                pid,
                exe_name,
                cwd,
                cmdline: std::mem::take(&mut cmdlines[i]),
                depth,
            }
        })
        .collect()
}

fn select_best_cwd(children: &[&TerminalChildInfo], ctx: &AdapterContext) -> Option<String> {
    // Prefer deepest child with a valid CWD (running command > shell > terminal host).
    if let Some(best) = children
        .iter()
        .filter_map(|c| {
            c.cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| (c.depth, s))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, s)| s.to_string())
    {
        return Some(best);
    }

    if let Some(own) = ctx
        .proc_meta
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(own.to_string());
    }

    if ctx.proc_meta.pid != 0 {
        return read_process_cwd(ctx.proc_meta.pid);
    }
    None
}

fn select_best_cmdline(children: &[&TerminalChildInfo], ctx: &AdapterContext) -> Option<String> {
    // Prefer deepest non-shell child cmdline, then deepest shell child cmdline, then parent cmdline.
    if let Some(best_tool) = children
        .iter()
        .filter(|c| !is_shell_host(&c.exe_name) && !c.cmdline.trim().is_empty())
        .max_by_key(|c| c.depth)
    {
        return Some(best_tool.cmdline.trim().to_string());
    }
    if let Some(best_shell) = children
        .iter()
        .filter(|c| !c.cmdline.trim().is_empty())
        .max_by_key(|c| c.depth)
    {
        return Some(best_shell.cmdline.trim().to_string());
    }
    let parent = ctx.proc_meta.cmdline.trim();
    if !parent.is_empty() {
        return Some(parent.to_string());
    }
    None
}

fn collect_selected_text(ctx: &AdapterContext, uia_selected_text: Option<&str>) -> String {
    let mut chunks: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_chunk = |raw: &str| {
        let normalized = raw.replace("\r\n", "\n");
        let trimmed = normalized.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            chunks.push(trimmed.to_string());
        }
    };

    if let Some(sel) = uia_selected_text {
        push_chunk(sel);
    }
    if let Some(el) = &ctx.primary_element {
        if let Some(txt) = extract_element_terminal_text(el) {
            push_chunk(txt);
        }
    }
    for el in &ctx.elements {
        if let Some(txt) = extract_element_terminal_text(el) {
            push_chunk(txt);
        }
    }

    chunks.join("\n")
}

fn extract_element_terminal_text(el: &UiaElementInfo) -> Option<&str> {
    let snippet = el.text_snippet.trim();
    if !snippet.is_empty() {
        return Some(snippet);
    }
    let val = el.value.trim();
    if !val.is_empty() {
        return Some(val);
    }
    let name = el.name.trim();
    if !name.is_empty()
        && matches!(el.control_type.as_str(), "Text" | "ListItem" | "Edit")
        && !is_generic_terminal_control_name(name)
    {
        return Some(name);
    }
    None
}

fn is_generic_terminal_control_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "text area"
            | "terminal"
            | "windows terminal"
            | "windows powershell"
            | "command prompt"
            | "console"
            | "output"
    )
}

fn extract_terminal_context_via_uia(
    hwnd: isize,
    probe_point: Option<(i32, i32)>,
    max_lines: usize,
) -> (Option<String>, Option<String>) {
    if hwnd == 0 {
        return (None, None);
    }
    let Ok(automation) = UIAutomation::new() else {
        return (None, None);
    };

    // 1. Prefer the exact pane under selection_bbox / tap_point (handles split panes & IDE terminals).
    if let Some((px, py)) = probe_point {
        if let Ok(mut cur) = automation.element_from_point(Point::new(px, py)) {
            if let Ok(walker) = automation.get_control_view_walker() {
                for _ in 0..5 {
                    if let Ok(pat) = cur.get_pattern::<UITextPattern>() {
                        let (tail, sel) = read_tail_and_selection_from_pattern(&pat, max_lines);
                        if tail.is_some() || sel.is_some() {
                            return (tail, sel);
                        }
                    }
                    match walker.get_parent(&cur) {
                        Ok(parent) => cur = parent,
                        Err(_) => break,
                    }
                }
            } else if let Ok(pat) = cur.get_pattern::<UITextPattern>() {
                let (tail, sel) = read_tail_and_selection_from_pattern(&pat, max_lines);
                if tail.is_some() || sel.is_some() {
                    return (tail, sel);
                }
            }
        }
    }

    let Ok(root) = automation.element_from_handle(uiautomation::types::Handle::from(hwnd)) else {
        return (None, None);
    };

    if let Ok(pat) = root.get_pattern::<UITextPattern>() {
        let (tail, sel) = read_tail_and_selection_from_pattern(&pat, max_lines);
        if tail.is_some() || sel.is_some() {
            return (tail, sel);
        }
    }

    let Ok(doc_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        (ControlType::Document as i32).into(),
        None,
    ) else {
        return (None, None);
    };
    let Ok(docs) = root.find_all(TreeScope::Descendants, &doc_cond) else {
        return (None, None);
    };
    for doc in docs.into_iter().take(6) {
        if let Ok(pat) = doc.get_pattern::<UITextPattern>() {
            let (tail, sel) = read_tail_and_selection_from_pattern(&pat, max_lines);
            if tail.is_some() || sel.is_some() {
                return (tail, sel);
            }
        }
    }
    (None, None)
}

fn read_tail_and_selection_from_pattern(
    pat: &UITextPattern,
    max_lines: usize,
) -> (Option<String>, Option<String>) {
    let selection = pat.get_selection().ok().and_then(|ranges| {
        let parts: Vec<String> = ranges
            .into_iter()
            .take(4)
            .filter_map(|r| r.get_text(8_192).ok())
            .map(|s| s.replace("\r\n", "\n"))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    });

    // Prefer walking backward from Document End so huge scrollback buffers still yield the TRUE tail.
    if let Ok(doc_range) = pat.get_document_range() {
        if let Ok(tail_range) = pat.get_document_range() {
            if tail_range
                .move_endpoint_by_range(
                    TextPatternRangeEndpoint::Start,
                    &doc_range,
                    TextPatternRangeEndpoint::End,
                )
                .is_ok()
            {
                let back_lines = -((max_lines as i32).saturating_add(48));
                let _ = tail_range.move_endpoint_by_unit(
                    TextPatternRangeEndpoint::Start,
                    TextUnit::Line,
                    back_lines,
                );
                if let Ok(txt) = tail_range.get_text(65_536) {
                    let tail = take_last_n_lines(&txt, max_lines);
                    if !tail.trim().is_empty() {
                        return (Some(tail), selection);
                    }
                }
            }
        }

        if let Ok(txt) = doc_range.get_text(65_536) {
            let tail = take_last_n_lines(&txt, max_lines);
            if !tail.trim().is_empty() {
                return (Some(tail), selection);
            }
        }
    }

    (None, selection)
}

fn is_console_wrapper(exe_name: &str) -> bool {
    let lower = exe_name.trim().to_ascii_lowercase();
    CONSOLE_WRAPPER_EXES.contains(&lower.as_str())
}

fn is_shell_host(exe_name: &str) -> bool {
    let lower = exe_name.trim().to_ascii_lowercase();
    SHELL_HOST_EXES.contains(&lower.as_str())
}

fn push_unique_path(paths: &mut Vec<String>, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return;
    }
    if !paths.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
        paths.push(trimmed.to_string());
    }
}

fn neutralize_zero_error_summaries(lower: &str) -> String {
    let mut s = lower.to_string();
    for pattern in [
        "0 failed",
        "0 errors",
        "0 error",
        "no errors",
        "no error",
        "without errors",
        "without error",
        "errors: 0",
        "error: 0",
        "failed: 0",
    ] {
        if s.contains(pattern) {
            s = s.replace(pattern, " ");
        }
    }
    s
}

fn has_ascii_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wlen = word.len();
    if wlen == 0 || bytes.len() < wlen {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_idx = abs + wlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + wlen;
    }
    false
}

fn split_cmdline_tokens(cmdline: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';

    for ch in cmdline.chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn extract_exe_basename(raw_token: &str) -> String {
    let cleaned = raw_token.trim().trim_matches('"').trim_matches('\'');
    let last = cleaned.rsplit(['\\', '/']).next().unwrap_or(cleaned);
    last.to_ascii_lowercase()
}

fn strip_exe_suffix(token: &str) -> String {
    let cleaned = token.trim().trim_matches('"').trim_matches('\'');
    let base = cleaned.rsplit(['\\', '/']).next().unwrap_or(cleaned);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1", ".com"] {
        if lower.ends_with(ext) && base.len() > ext.len() {
            return base[..base.len() - ext.len()].to_string();
        }
    }
    base.to_string()
}

fn parse_shell_inline_command(cmdline: &str) -> Option<String> {
    let tokens = split_cmdline_tokens(cmdline);
    if tokens.len() < 3 {
        return None;
    }
    let first_exe = extract_exe_basename(&tokens[0]);
    if !is_shell_host(&first_exe) {
        return None;
    }
    for (idx, tok) in tokens.iter().enumerate().skip(1) {
        let lower = tok.to_ascii_lowercase();
        if matches!(lower.as_str(), "/c" | "/k" | "-c" | "-command" | "-cmd") {
            let rest = tokens[idx + 1..].join(" ");
            return parse_command_label_from_cmdline(&rest, None);
        }
    }
    None
}

fn parse_command_label_from_cmdline(cmdline: &str, exe_fallback: Option<&str>) -> Option<String> {
    let tokens = split_cmdline_tokens(cmdline);
    let first_raw = tokens.first().map(String::as_str).or(exe_fallback)?;
    let prog = strip_exe_suffix(first_raw);

    if prog.is_empty() || is_shell_host(&format!("{}.exe", prog.to_ascii_lowercase())) {
        return None;
    }

    let prog_lower = prog.to_ascii_lowercase();
    let mut parts: Vec<String> = vec![prog];

    if tokens.len() >= 2 {
        let second = tokens[1].trim();
        let second_lower = second.to_ascii_lowercase();

        // `python -m pytest ...`
        if matches!(prog_lower.as_str(), "python" | "python3" | "py")
            && second_lower == "-m"
            && tokens.len() >= 3
        {
            let module = tokens[2].trim();
            if !module.is_empty() && !module.starts_with('-') {
                parts.push("-m".to_string());
                parts.push(module.to_string());
            }
        } else if !second.is_empty() && !second.starts_with('-') {
            // Strip directory prefix if argument is a script file path (e.g. `node scripts/dev.js`).
            let arg = if second.contains('\\') || second.contains('/') {
                Path::new(second)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| second.to_string())
            } else {
                second.to_string()
            };
            parts.push(arg);

            // `npm run dev` / `pnpm run build` / `yarn run test`
            if matches!(prog_lower.as_str(), "npm" | "pnpm" | "yarn" | "bun")
                && matches!(second_lower.as_str(), "run" | "exec")
                && tokens.len() >= 3
            {
                let third = tokens[2].trim();
                if !third.is_empty() && !third.starts_with('-') {
                    parts.push(third.to_string());
                }
            }
        }
    }

    let joined = parts.join(" ").trim().to_string();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn extract_last_prompt_command(text: &str) -> Option<String> {
    for raw_line in text.lines().rev() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(cmd_str) = strip_shell_prompt_prefix(line) {
            if let Some(parsed) = parse_command_label_from_cmdline(cmd_str, None) {
                return Some(parsed);
            }
        }
    }
    None
}

fn strip_shell_prompt_prefix(line: &str) -> Option<&str> {
    // Strip optional virtualenv prefix like `(venv) ` or `(.venv) `.
    let work = if let Some(rest) = line.strip_prefix('(') {
        if let Some((_, after_paren)) = rest.split_once(") ") {
            after_paren.trim_start()
        } else {
            line
        }
    } else {
        line
    };

    // PowerShell prompt: `PS D:\work\repo> cargo test`
    if work.starts_with("PS ") {
        if let Some((_, after)) = work.split_once('>') {
            let cmd = after.trim();
            if !cmd.is_empty() {
                return Some(cmd);
            }
        }
        return None;
    }

    // Windows CMD prompt: `C:\Users\dev> cargo test` or `D:\repo> npm run dev`
    let bytes = work.as_bytes();
    if bytes.len() >= 4
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        if let Some((_, after)) = work.split_once('>') {
            let cmd = after.trim();
            if !cmd.is_empty() {
                return Some(cmd);
            }
        }
        return None;
    }

    // Direct POSIX / Starship prompt markers: `$ cmd`, `❯ cmd`, `➜ dir cmd`
    if let Some(after) = work.strip_prefix("$ ").or_else(|| work.strip_prefix("❯ ")) {
        let cmd = after.trim();
        if !cmd.is_empty() {
            return Some(cmd);
        }
    }

    // `user@host:~/path$ cmd`
    if let Some(dollar_idx) = work.find("$ ") {
        let prefix = &work[..dollar_idx];
        if prefix.contains('@') && !prefix.contains("->") && !prefix.contains("=>") {
            let cmd = work[dollar_idx + 2..].trim();
            if !cmd.is_empty() {
                return Some(cmd);
            }
        }
    }

    None
}

fn extract_command_from_window_title(window_title: &str) -> Option<String> {
    let mut title = window_title.trim();
    if title.is_empty() {
        return None;
    }
    for prefix in ["Administrator: ", "管理员: ", "管理员："] {
        if let Some(rest) = title.strip_prefix(prefix) {
            title = rest.trim();
        }
    }
    if let Some((head, _)) = title.split_once(" - Windows Terminal") {
        title = head.trim();
    }
    if title.is_empty() {
        return None;
    }
    let lower = title.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "windows powershell"
            | "powershell"
            | "powershell 7"
            | "pwsh"
            | "command prompt"
            | "cmd"
            | "terminal"
            | "windows terminal"
            | "git bash"
            | "mingw64"
            | "bash"
            | "ubuntu"
            | "wsl"
    ) {
        return None;
    }
    // Skip bare directory paths as terminal titles (e.g. `D:\work\repo` or `~/projects`).
    let bytes = title.as_bytes();
    if (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || title.starts_with("~/")
        || title.starts_with('/')
    {
        return None;
    }
    parse_command_label_from_cmdline(title, None)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        s.chars().take(max_chars).collect()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::captures::ScreenRect;
    use crate::pick::types::PickGestureKind;

    #[test]
    fn trims_trailing_blank_buffer_rows_and_keeps_last_n() {
        let buf = "line1\nline2\nline3\n   \n\n";
        assert_eq!(take_last_n_lines(buf, 2), "line2\nline3");
    }

    #[test]
    fn truncates_over_80_lines_buffer_to_strictly_last_80_lines() {
        let mut lines: Vec<String> = (1..=125).map(|i| format!("log line #{i:03}")).collect();
        lines.push("   ".to_string());
        lines.push(String::new());
        let raw = lines.join("\n");

        let tail = take_last_n_lines(&raw, TERMINAL_TAIL_LINE_LIMIT);
        let result_lines: Vec<&str> = tail.lines().collect();
        assert_eq!(result_lines.len(), 80);
        assert_eq!(result_lines[0], "log line #046");
        assert_eq!(result_lines[79], "log line #125");

        // Verify `build_terminal_output` also enforces <= 80 lines for `terminal_last_80_lines`.
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "windowsterminal.exe".to_string();
        ctx.selection_bbox = Some(ScreenRect {
            x: 100,
            y: 200,
            w: 600,
            h: 240,
        });
        ctx.gesture = PickGestureKind::Box;

        let out = build_terminal_output(&ctx, &[], Some(&raw), None).expect("terminal output");
        let tail_line = out
            .lines
            .iter()
            .find(|l| l.starts_with("terminal_last_80_lines:\n"))
            .expect("terminal_last_80_lines entry");
        let body = tail_line
            .strip_prefix("terminal_last_80_lines:\n")
            .unwrap();
        let body_lines: Vec<&str> = body.lines().collect();
        assert_eq!(body_lines.len(), 80);
        assert_eq!(body_lines[0], "log line #046");
        assert_eq!(body_lines[79], "log line #125");
    }

    #[test]
    fn attaches_child_cwd_cmdline_and_80_line_context_on_box_selection() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "windowsterminal.exe".to_string();
        ctx.proc_meta.cwd = Some(r"C:\Users\dev".to_string());
        ctx.selection_bbox = Some(ScreenRect {
            x: 120,
            y: 180,
            w: 720,
            h: 260,
        });
        ctx.gesture = PickGestureKind::Box;
        ctx.elements.push(UiaElementInfo {
            control_type: "Text".to_string(),
            text_snippet: "PS D:\\work\\repo> cargo test\nrunning 4 tests\ntest result: ok. 4 passed; 0 failed; 0 ignored"
                .to_string(),
            ..Default::default()
        });

        let children = vec![
            TerminalChildInfo {
                pid: 1001,
                exe_name: "OpenConsole.exe".to_string(),
                cwd: None,
                cmdline: String::new(),
                depth: 1,
            },
            TerminalChildInfo {
                pid: 1002,
                exe_name: "pwsh.exe".to_string(),
                cwd: Some(r"D:\work\repo".to_string()),
                cmdline: r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#.to_string(),
                depth: 2,
            },
            TerminalChildInfo {
                pid: 1003,
                exe_name: "cargo.exe".to_string(),
                cwd: Some(r"D:\work\repo\apps\desktop".to_string()),
                cmdline: r#""C:\Users\dev\.cargo\bin\cargo.exe" test --manifest-path Cargo.toml"#
                    .to_string(),
                depth: 3,
            },
        ];

        let out = build_terminal_output(&ctx, &children, None, None).expect("terminal output");
        assert!(out
            .lines
            .iter()
            .any(|l| l == r"terminal_cwd: D:\work\repo\apps\desktop"));
        assert!(out
            .lines
            .iter()
            .any(|l| l.contains("terminal_cmdline:") && l.contains("cargo.exe") && l.contains("test")));
        assert!(out
            .lines
            .iter()
            .any(|l| l.contains("terminal_child: pid=1003 exe=cargo.exe")));
        assert!(!out
            .lines
            .iter()
            .any(|l| l.contains("OpenConsole.exe")));
        assert!(out
            .lines
            .iter()
            .any(|l| l.starts_with("terminal_last_80_lines:\n")));
        assert!(out
            .paths
            .iter()
            .any(|p| p == r"D:\work\repo\apps\desktop"));
        assert_eq!(out.display_name.as_deref(), Some("Terminal·cargo test"));
    }

    #[test]
    fn detects_error_stacktrace_and_sets_refined_display_name() {
        assert!(contains_error_stacktrace(
            "error[E0382]: borrow of moved value: `ctx`"
        ));
        assert!(contains_error_stacktrace(
            "thread 'main' panicked at src/main.rs:42:9:\ncalled `Option::unwrap()` on a `None` value"
        ));
        assert!(contains_error_stacktrace(
            "Traceback (most recent call last):\n  File \"app.py\", line 14, in <module>\nZeroDivisionError: division by zero"
        ));
        assert!(contains_error_stacktrace(
            "System.NullReferenceException: Object reference not set to an instance of an object."
        ));
        // Clean test summary with `0 failed` / `0 errors` must NOT trigger error stacktrace.
        assert!(!contains_error_stacktrace(
            "running 12 tests\ntest result: ok. 12 passed; 0 failed; 0 ignored; 0 errors"
        ));

        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "pwsh.exe".to_string();
        ctx.proc_meta.cwd = Some(r"D:\work\demo".to_string());
        ctx.proc_meta.cmdline = "pwsh.exe".to_string();
        ctx.selection_bbox = Some(ScreenRect {
            x: 40,
            y: 80,
            w: 500,
            h: 180,
        });
        ctx.gesture = PickGestureKind::Box;
        ctx.primary_element = Some(UiaElementInfo {
            control_type: "Document".to_string(),
            text_snippet:
                "Traceback (most recent call last):\n  File \"server.py\", line 88, in handle\nValueError: invalid port"
                    .to_string(),
            ..Default::default()
        });

        let children = vec![TerminalChildInfo {
            pid: 2048,
            exe_name: "python.exe".to_string(),
            cwd: Some(r"D:\work\demo".to_string()),
            cmdline: "python.exe server.py".to_string(),
            depth: 1,
        }];

        let out = build_terminal_output(&ctx, &children, None, None).expect("terminal output");
        assert_eq!(out.display_name.as_deref(), Some("Terminal·报错堆栈"));
        assert!(out
            .lines
            .iter()
            .any(|l| l == "terminal_error_detected: true"));
        assert!(out.lines.iter().any(|l| l == r"terminal_cwd: D:\work\demo"));
        assert!(out
            .lines
            .iter()
            .any(|l| l == "terminal_cmdline: python.exe server.py"));
    }

    #[test]
    fn falls_back_to_prompt_command_or_terminal_display_name() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "wt.exe".to_string();
        ctx.proc_meta.cwd = Some(r"D:\work\web".to_string());
        ctx.window_title = "Windows PowerShell".to_string();

        let tail = "PS D:\\work\\web> npm run dev\nVITE v6.0.0 ready in 210 ms\nLocal: http://localhost:5173/";
        let out = build_terminal_output(&ctx, &[], Some(tail), None).expect("terminal output");
        assert_eq!(out.display_name.as_deref(), Some("Terminal·npm run dev"));

        let idle_tail = "PS D:\\work\\web> ";
        let idle_out =
            build_terminal_output(&ctx, &[], Some(idle_tail), None).expect("idle terminal output");
        assert_eq!(idle_out.display_name.as_deref(), Some("Terminal"));
    }

    #[test]
    fn matches_integrated_terminal_via_elements_list() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "code.exe".to_string();
        ctx.elements.push(UiaElementInfo {
            control_type: "Document".to_string(),
            class_name: "xterm-helper-textarea".to_string(),
            ..Default::default()
        });
        assert!(matches(&ctx));
    }

    #[test]
    fn run_end_to_end_with_box_selection_and_display_name_length_cap() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "windowsterminal.exe".to_string();
        ctx.proc_meta.cwd = Some(r"D:\work\atp".to_string());
        ctx.proc_meta.cmdline = r#"cmd.exe /c cargo clippy --all-targets"#.to_string();
        ctx.selection_bbox = Some(ScreenRect {
            x: 10,
            y: 20,
            w: 400,
            h: 180,
        });
        ctx.gesture = PickGestureKind::Box;
        ctx.elements.push(UiaElementInfo {
            control_type: "Text".to_string(),
            text_snippet:
                "thread 'tests::parse' panicked at src/parser.rs:77:13:\nindex out of bounds"
                    .to_string(),
            ..Default::default()
        });

        let out = run(&ctx).expect("run output");
        assert_eq!(out.display_name.as_deref(), Some("Terminal·报错堆栈"));
        assert!(out.lines.iter().any(|l| l == r"terminal_cwd: D:\work\atp"));
        assert!(out
            .lines
            .iter()
            .any(|l| l == r"terminal_cmdline: cmd.exe /c cargo clippy --all-targets"));
        assert!(out
            .lines
            .iter()
            .any(|l| l.starts_with("terminal_last_80_lines:\n")));

        let long_dn = format_terminal_display_name(
            Some("super-long-command-name-that-exceeds-limit"),
            false,
        );
        assert!(long_dn.starts_with("Terminal·"));
        assert!(long_dn.chars().count() <= MAX_DISPLAY_NAME_CHARS);
    }
}
