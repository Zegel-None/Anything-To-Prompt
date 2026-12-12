use crate::pick::adapters::{AdapterContext, AdapterOutput};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use url::Url;

/// Maximum character length for refined `display_name` (aligned with `pick::generate_refined_display_name`).
const MAX_DISPLAY_NAME_CHARS: usize = 26;
/// Maximum file bytes inspected during optional editor-excerpt disambiguation.
const MAX_SNIPPET_VERIFY_BYTES: usize = 16 * 1024;
/// Maximum candidate count for optional editor-excerpt file verification.
const MAX_SNIPPET_VERIFY_CANDIDATES: usize = 6;

/// Directories strictly ignored during stdlib-only shallow workspace indexing.
pub const IGNORED_INDEX_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "dist",
    ".next",
    ".nuxt",
    ".turbo",
    ".svelte-kit",
    ".cache",
    "__pycache__",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".parcel-cache",
    "coverage",
    ".gradle",
    "obj",
];

const VSCODE_FAMILY: &[(&str, &str)] = &[
    ("code.exe", "Code"),
    ("code - insiders.exe", "Code - Insiders"),
    ("cursor.exe", "Cursor"),
    ("antigravity.exe", "Antigravity"),
    ("windsurf.exe", "Windsurf"),
    ("vscodium.exe", "VSCodium"),
];

const JETBRAINS_EXES: &[&str] = &[
    "idea64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "goland64.exe",
    "clion64.exe",
    "rustrover64.exe",
    "rider64.exe",
    "phpstorm64.exe",
    "studio64.exe",
];

/// Budget limits for stdlib-only shallow workspace file indexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceSearchBudget {
    pub max_depth: usize,
    pub max_entries_visited: usize,
    pub max_matches: usize,
    pub time_budget_ms: u64,
}

impl Default for WorkspaceSearchBudget {
    fn default() -> Self {
        Self {
            max_depth: 8,
            max_entries_visited: 12_000,
            max_matches: 32,
            time_budget_ms: 120,
        }
    }
}

/// Contextual clues used to disambiguate duplicate filenames (e.g. multiple `mod.rs`) inside a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisambiguationHints {
    /// Tab labels, breadcrumbs, UIA names/help_texts/ancestors.
    pub tab_contexts: Vec<String>,
    /// Explicit directory or path segment tokens (e.g. `pick`, `adapters`, `components`).
    pub path_segments: Vec<String>,
    /// Active editor text snippet for content-assisted tie-breaking.
    pub editor_excerpt: Option<String>,
    /// Full or partial preferred path strings extracted from tabs/tooltips/cmdline.
    pub preferred_paths: Vec<String>,
}

/// Resolved file match inside `workspace_root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileMatch {
    /// Absolute path on disk.
    pub abs_path: PathBuf,
    /// Normalized forward-slash relative path from `workspace_root` (e.g. `apps/desktop/src-tauri/src/pick/mod.rs`).
    pub relative_path: String,
    /// Clean filename for refined capsule `display_name` (e.g. `mod.rs`, `DeployCard.tsx`).
    pub file_name: String,
    /// Disambiguation ranking score (higher is stronger).
    pub score: i32,
    /// Number of candidate matches evaluated before disambiguation.
    pub candidate_count: usize,
    /// True when resolved via shallow workspace index rather than direct `ws_root.join(hint)`.
    pub resolved_via_index: bool,
}

pub fn matches(ctx: &AdapterContext) -> bool {
    let exe = ctx.proc_meta.exe_name.trim().to_ascii_lowercase();
    VSCODE_FAMILY.iter().any(|(e, _)| *e == exe)
        || JETBRAINS_EXES.contains(&exe.as_str())
        || matches!(exe.as_str(), "devenv.exe" | "notepad++.exe" | "notepad.exe")
}

pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let mut out = AdapterOutput::new("ide");
    let exe = ctx.proc_meta.exe_name.trim().to_ascii_lowercase();
    let search_budget = if ctx.is_red_doodle {
        WorkspaceSearchBudget {
            time_budget_ms: 70,
            max_entries_visited: 6_000,
            ..WorkspaceSearchBudget::default()
        }
    } else {
        WorkspaceSearchBudget::default()
    };

    if let Some((_, app_dir_name)) = VSCODE_FAMILY.iter().find(|(e, _)| *e == exe) {
        let (file_hint, project_hint) = parse_vscode_window_title(&ctx.window_title);
        if let Some(f) = &file_hint {
            out.lines.push(format!("active_editor_tab: {f}"));
        }
        if let Some(proj) = &project_hint {
            out.lines.push(format!("workspace_name: {proj}"));
        }

        let ws_path = project_hint
            .as_deref()
            .and_then(|proj| resolve_vscode_workspace_folder(app_dir_name, proj))
            .or_else(|| resolve_fallback_workspace_root(ctx, project_hint.as_deref()));

        let mut resolved_file_name: Option<String> = None;
        if let Some(ws_path) = ws_path {
            out.lines
                .push(format!("workspace_root: {}", ws_path.display()));
            push_unique_path(&mut out.paths, &ws_path.to_string_lossy());

            if let Some(raw_hint) = file_hint.as_deref() {
                let hints = collect_disambiguation_hints(ctx, Some(raw_hint));
                if let Some(matched) =
                    resolve_file_in_workspace(&ws_path, raw_hint, &hints, search_budget)
                {
                    emit_resolved_workspace_match(&mut out, &matched);
                    resolved_file_name = Some(matched.file_name);
                }
            }
        }

        let clean_name = resolved_file_name
            .or_else(|| file_hint.as_deref().and_then(extract_display_filename))
            .or(project_hint);
        if let Some(ref label) = clean_name {
            out.display_name = Some(truncate_chars(label, MAX_DISPLAY_NAME_CHARS));
        }
        out.badge = clean_name;
    } else if JETBRAINS_EXES.contains(&exe.as_str()) {
        // JetBrains title format: "project – file.rs" or "project [D:\path\to\project] - ..."
        let (proj, file_or_tail, bracket_path) = parse_jetbrains_title(&ctx.window_title);
        if let Some(p) = &proj {
            out.lines.push(format!("jetbrains_project: {p}"));
        }
        if let Some(f) = &file_or_tail {
            out.lines.push(format!("active_file_hint: {f}"));
        }

        let ws_path = bracket_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| crate::win32_util::is_safe_local_non_unc_path(p) && p.is_dir())
            .or_else(|| resolve_fallback_workspace_root(ctx, proj.as_deref()));

        if let Some(bp) = bracket_path
            .as_deref()
            .filter(|s| crate::win32_util::is_safe_local_non_unc_path(Path::new(s)))
        {
            out.lines.push(format!("project_path: {bp}"));
            push_unique_path(&mut out.paths, bp);
        } else if let Some(ref ws) = ws_path {
            out.lines.push(format!("workspace_root: {}", ws.display()));
            push_unique_path(&mut out.paths, &ws.to_string_lossy());
        }

        let mut resolved_file_name: Option<String> = None;
        if let (Some(ws), Some(raw_hint)) = (ws_path.as_ref(), file_or_tail.as_deref()) {
            let hints = collect_disambiguation_hints(ctx, Some(raw_hint));
            if let Some(matched) = resolve_file_in_workspace(ws, raw_hint, &hints, search_budget) {
                emit_resolved_workspace_match(&mut out, &matched);
                resolved_file_name = Some(matched.file_name);
            }
        }

        let clean_name = resolved_file_name
            .or_else(|| file_or_tail.as_deref().and_then(extract_display_filename))
            .or(proj);
        if let Some(ref label) = clean_name {
            out.display_name = Some(truncate_chars(label, MAX_DISPLAY_NAME_CHARS));
        }
        out.badge = clean_name;
    } else if exe == "notepad++.exe" {
        // Notepad++ title: "*C:\path\to\file.txt - Notepad++" or "C:\path\to\file.txt - Notepad++"
        if let Some(p) = parse_notepad_plusplus_title(&ctx.window_title)
            .filter(|p| crate::win32_util::is_safe_local_non_unc_path(Path::new(p)))
        {
            out.lines.push(format!("document_path: {p}"));
            if Path::new(&p).exists() {
                push_unique_path(&mut out.paths, &p);
            }
            let fname = Path::new(&p)
                .file_name()
                .map(|s| s.to_string_lossy().to_string());
            if let Some(ref label) = fname {
                out.display_name = Some(truncate_chars(label, MAX_DISPLAY_NAME_CHARS));
            }
            out.badge = fname;
        }
    } else if exe == "notepad.exe" {
        if let Some(p) = extract_path_from_cmdline(&ctx.proc_meta.cmdline, "notepad.exe") {
            if Path::new(&p).exists() {
                out.lines.push(format!("document_path: {p}"));
                push_unique_path(&mut out.paths, &p);
            }
        }
        let clean = ctx
            .window_title
            .trim_start_matches('*')
            .split(" - ")
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !clean.is_empty() {
            out.lines.push(format!("notepad_tab: {clean}"));
            out.display_name = Some(truncate_chars(&clean, MAX_DISPLAY_NAME_CHARS));
            out.badge = Some(clean);
        }
    } else if exe == "devenv.exe" {
        let clean = ctx
            .window_title
            .split(" - Microsoft Visual Studio")
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !clean.is_empty() {
            out.lines.push(format!("visual_studio_solution: {clean}"));
            out.display_name = Some(truncate_chars(&clean, MAX_DISPLAY_NAME_CHARS));
            out.badge = Some(clean);
        }
    }

    if let Some(excerpt) = collect_editor_excerpt(ctx) {
        out.lines.push(format!(
            "editor_text_excerpt:\n{}",
            truncate_lines(&excerpt, 40)
        ));
    }

    if out.lines.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Returns `true` if a directory name must be skipped during shallow workspace indexing.
pub fn is_ignored_index_dir(dir_name: &str) -> bool {
    let lower = dir_name.trim().to_ascii_lowercase();
    IGNORED_INDEX_DIRS.contains(&lower.as_str())
}

/// Cleans IDE tab/window title decorations (dirty dot `●`, `(Working Tree)`, diff arrow `↔`,
/// trailing parenthesized disambiguators like `mod.rs (src/pick)`).
pub fn clean_editor_file_hint(raw: &str) -> Option<String> {
    let mut s = raw
        .trim()
        .trim_start_matches(['●', '•', '*', '~', ' '])
        .trim();
    if s.is_empty() {
        return None;
    }
    if let Some((left, _)) = s.split_once('↔') {
        s = left.trim();
    }
    // Strip trailing status annotations or parenthesized path hints (e.g. `mod.rs (src/pick)`).
    loop {
        let trimmed = s.trim();
        let next = if let Some(idx) = trimmed.rfind(" (") {
            if trimmed.ends_with(')') {
                trimmed[..idx].trim()
            } else {
                break;
            }
        } else if let Some(idx) = trimmed.rfind(" [") {
            if trimmed.ends_with(']') {
                trimmed[..idx].trim()
            } else {
                break;
            }
        } else {
            break;
        };
        if next.is_empty() {
            break;
        }
        s = next;
    }

    let cleaned = s.trim_matches('"').trim_matches('\'').trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

/// Collects tab/breadcrumb/path-segment/editor-snippet clues from `AdapterContext` for disambiguation.
pub fn collect_disambiguation_hints(
    ctx: &AdapterContext,
    raw_file_hint: Option<&str>,
) -> DisambiguationHints {
    let mut hints = DisambiguationHints::default();

    // 1. Extract parenthesized path clues from raw file hint (e.g. `mod.rs (src/pick)`).
    if let Some(raw) = raw_file_hint {
        if let (Some(l), Some(r)) = (raw.find('('), raw.rfind(')')) {
            if r > l + 1 {
                let inside = raw[l + 1..r].trim();
                if !is_editor_status_annotation(inside) {
                    hints.tab_contexts.push(inside.to_string());
                    if inside.contains('/') || inside.contains('\\') {
                        hints.preferred_paths.push(inside.to_string());
                    }
                    push_path_segments_from_str(&mut hints.path_segments, inside);
                }
            }
        }
        if raw.contains('/') || raw.contains('\\') {
            if let Some(cleaned) = clean_editor_file_hint(raw) {
                hints.preferred_paths.push(cleaned);
            }
        }
    }

    // 2. Middle segments from VS Code titles like `● mod.rs - pick - anything-to-prompt - Code`.
    let title_parts: Vec<&str> = ctx
        .window_title
        .split(" - ")
        .map(|s| s.trim().trim_start_matches(['●', '•', '*']).trim())
        .filter(|s| !s.is_empty())
        .collect();
    if title_parts.len() >= 4 {
        for mid in &title_parts[1..title_parts.len() - 2] {
            hints.tab_contexts.push((*mid).to_string());
            push_path_segments_from_str(&mut hints.path_segments, mid);
            if mid.contains('/') || mid.contains('\\') {
                hints.preferred_paths.push((*mid).to_string());
            }
        }
    }

    // 3. UIA tab/breadcrumb/element metadata from `primary_element` and `elements`.
    let mut inspect_el = |el: &crate::pick::UiaElementInfo| {
        for field in [
            el.name.as_str(),
            el.help_text.as_str(),
            el.value.as_str(),
            el.automation_id.as_str(),
            el.chained_selector.as_str(),
        ] {
            let trimmed = field.trim();
            if trimmed.is_empty() {
                continue;
            }
            hints.tab_contexts.push(trimmed.to_string());
            extract_embedded_paths_into(trimmed, &mut hints.preferred_paths);
        }
        for anc in &el.ancestors {
            let trimmed = anc.trim();
            if trimmed.is_empty() {
                continue;
            }
            hints.tab_contexts.push(trimmed.to_string());
            extract_embedded_paths_into(trimmed, &mut hints.preferred_paths);
        }
    };

    if let Some(el) = &ctx.primary_element {
        inspect_el(el);
    }
    for el in &ctx.elements {
        inspect_el(el);
    }

    // 4. Command-line path clues.
    if !ctx.proc_meta.cmdline.trim().is_empty() {
        extract_embedded_paths_into(&ctx.proc_meta.cmdline, &mut hints.preferred_paths);
    }

    // 5. Editor code excerpt for content confirmation / module clue.
    hints.editor_excerpt = collect_editor_excerpt(ctx);

    hints
}

/// Resolves a file hint inside `workspace_root`:
/// 1. Attempts direct `workspace_root.join(file_hint)` first (O(1) fast path when exact relative path
///    or unambiguous root file);
/// 2. Falls back to stdlib-only budgeted BFS shallow index (strictly ignoring `node_modules`/`.git`/
///    `target`/`dist`/`.next`) and disambiguates duplicate filenames using tab context, path segments,
///    edit-path weights, and optional editor excerpt verification.
pub fn resolve_file_in_workspace(
    workspace_root: &Path,
    file_hint: &str,
    hints: &DisambiguationHints,
    budget: WorkspaceSearchBudget,
) -> Option<WorkspaceFileMatch> {
    if !workspace_root.is_dir() {
        return None;
    }
    let cleaned = clean_editor_file_hint(file_hint)?;
    if contains_parent_traversal(&cleaned) {
        return None;
    }

    let is_pure_filename = !cleaned.contains('/') && !cleaned.contains('\\');
    let mut direct_candidate = workspace_root.to_path_buf();
    for seg in cleaned.split(['/', '\\']).filter(|s| !s.is_empty()) {
        direct_candidate.push(seg);
    }

    // Direct join fast path:
    // - Always immediate when `file_hint` already includes a relative path (`src/pick/mod.rs`).
    // - Immediate for a root-level pure filename when no disambiguation hints suggest a subdirectory.
    if direct_candidate.is_file() && (!is_pure_filename || !hints_suggest_subdirectory(hints)) {
        let rel = normalize_relative_path(workspace_root, &direct_candidate)?;
        let fname = direct_candidate
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| cleaned.clone());
        return Some(WorkspaceFileMatch {
            abs_path: direct_candidate,
            relative_path: rel,
            file_name: fname,
            score: 2000,
            candidate_count: 1,
            resolved_via_index: false,
        });
    }

    let mut candidates = index_workspace_candidates(workspace_root, &cleaned, budget);
    if direct_candidate.is_file()
        && !candidates
            .iter()
            .any(|c| paths_equivalent_ci(c, &direct_candidate))
    {
        candidates.push(direct_candidate);
    }

    if candidates.is_empty() {
        return None;
    }

    let candidate_count = candidates.len();
    let snippet_probe = if candidate_count > 1 && candidate_count <= MAX_SNIPPET_VERIFY_CANDIDATES {
        hints
            .editor_excerpt
            .as_deref()
            .and_then(pick_distinctive_excerpt_line)
    } else {
        None
    };

    let mut scored: Vec<(i32, usize, String, PathBuf)> = candidates
        .into_iter()
        .filter_map(|abs_path| {
            let rel = normalize_relative_path(workspace_root, &abs_path)?;
            let depth = rel.split('/').count().saturating_sub(1);
            let mut score = score_workspace_candidate(&rel, &cleaned, hints);
            if let Some(needle) = snippet_probe {
                if file_prefix_contains(&abs_path, needle, MAX_SNIPPET_VERIFY_BYTES) {
                    score += 400;
                }
            }
            Some((score, depth, rel, abs_path))
        })
        .collect();

    if scored.is_empty() {
        return None;
    }

    // Deterministic ranking: highest score -> shallowest depth -> lexicographically smallest relative path.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));

    let (best_score, _, best_rel, best_abs) = scored.into_iter().next()?;
    let file_name = best_abs
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| cleaned.clone());
    let resolved_via_index = !paths_equivalent_ci(&best_abs, &workspace_root.join(&cleaned));

    Some(WorkspaceFileMatch {
        abs_path: best_abs,
        relative_path: best_rel,
        file_name,
        score: best_score,
        candidate_count,
        resolved_via_index,
    })
}

/// Stdlib-only budgeted BFS shallow index scanning `workspace_root` for files matching `target_hint`
/// (either pure filename like `mod.rs` or partial relative suffix like `pick/mod.rs`).
pub fn index_workspace_candidates(
    workspace_root: &Path,
    target_hint: &str,
    budget: WorkspaceSearchBudget,
) -> Vec<PathBuf> {
    if !workspace_root.is_dir() || budget.max_matches == 0 || budget.max_entries_visited == 0 {
        return Vec::new();
    }
    let normalized_hint = target_hint
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_ascii_lowercase();
    if normalized_hint.is_empty() {
        return Vec::new();
    }

    let is_pure_filename = !normalized_hint.contains('/');
    let suffix_with_slash = format!("/{normalized_hint}");

    let started = Instant::now();
    let time_limit = Duration::from_millis(budget.time_budget_ms.max(1));
    let mut visited_entries = 0usize;
    let mut matches: Vec<PathBuf> = Vec::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((workspace_root.to_path_buf(), 0));

    while let Some((dir, depth)) = queue.pop_front() {
        if matches.len() >= budget.max_matches
            || visited_entries >= budget.max_entries_visited
            || started.elapsed() >= time_limit
        {
            break;
        }

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };

        for entry_res in read_dir {
            visited_entries += 1;
            if visited_entries > budget.max_entries_visited {
                break;
            }
            if visited_entries.is_multiple_of(64) && started.elapsed() >= time_limit {
                break;
            }

            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }

            let os_name = entry.file_name();
            let name_lossy = os_name.to_string_lossy();

            if ft.is_dir() {
                if depth < budget.max_depth && !is_ignored_index_dir(&name_lossy) {
                    queue.push_back((entry.path(), depth + 1));
                }
                continue;
            }

            if !ft.is_file() {
                continue;
            }

            let matched = if is_pure_filename {
                name_lossy.eq_ignore_ascii_case(&normalized_hint)
            } else if let Some(rel) = normalize_relative_path(workspace_root, &entry.path()) {
                let rel_lower = rel.to_ascii_lowercase();
                rel_lower == normalized_hint || rel_lower.ends_with(&suffix_with_slash)
            } else {
                false
            };

            if matched {
                matches.push(entry.path());
                if matches.len() >= budget.max_matches {
                    break;
                }
            }
        }
    }

    matches
}

fn score_workspace_candidate(
    rel_path: &str,
    cleaned_hint: &str,
    hints: &DisambiguationHints,
) -> i32 {
    let rel_lower = rel_path.to_ascii_lowercase();
    let all_segs: Vec<&str> = rel_lower.split('/').filter(|s| !s.is_empty()).collect();
    if all_segs.is_empty() {
        return 0;
    }
    let dir_segs: &[&str] = &all_segs[..all_segs.len() - 1];
    let immediate_parent = dir_segs.last().copied();
    let grandparent = if dir_segs.len() >= 2 {
        Some(dir_segs[dir_segs.len() - 2])
    } else {
        None
    };

    let mut score: i32 = 0;

    // 1. Partial path hint suffix match (e.g. `pick/mod.rs` matching `.../src/pick/mod.rs`).
    let norm_hint = cleaned_hint
        .replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase();
    if norm_hint.contains('/')
        && (rel_lower == norm_hint || rel_lower.ends_with(&format!("/{norm_hint}")))
    {
        score += 1000;
    }

    // 2. Preferred / full-or-partial path matches from tab tooltips, breadcrumbs, cmdline.
    let mut best_pref_bonus = 0i32;
    for raw_pref in &hints.preferred_paths {
        let pref = raw_pref
            .trim()
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if pref.is_empty() {
            continue;
        }
        if pref == rel_lower || pref.ends_with(&format!("/{rel_lower}")) {
            best_pref_bonus = best_pref_bonus.max(800);
            continue;
        }
        if rel_lower.ends_with(&format!("/{pref}")) {
            let seg_cnt = pref.split('/').filter(|s| !s.is_empty()).count() as i32;
            best_pref_bonus = best_pref_bonus.max(300 + seg_cnt * 80);
            continue;
        }
        let pref_segs: Vec<&str> = pref.split('/').filter(|s| !s.is_empty()).collect();
        if !pref_segs.is_empty() {
            let file_suffix_match = trailing_segment_match_count(&all_segs, &pref_segs);
            if file_suffix_match >= 2 {
                best_pref_bonus = best_pref_bonus.max(260 + (file_suffix_match as i32) * 80);
            }
            let dir_suffix_match = trailing_segment_match_count(dir_segs, &pref_segs);
            if dir_suffix_match >= 1 {
                best_pref_bonus = best_pref_bonus.max(220 + (dir_suffix_match as i32) * 70);
            }
        }
    }
    score += best_pref_bonus;

    // 3. Tab context & path segment tokens (immediate parent > grandparent > earlier ancestors).
    let mut hint_tokens: HashSet<String> = HashSet::new();
    let mut ordered_tab_tokens: Vec<String> = Vec::new();
    let mut normalized_tab_blob = String::new();

    for seg in &hints.path_segments {
        for tok in tokenize_context_segments(seg) {
            hint_tokens.insert(tok.clone());
            ordered_tab_tokens.push(tok);
        }
    }
    for ctx_str in &hints.tab_contexts {
        let norm = ctx_str.replace('\\', "/").to_ascii_lowercase();
        if !normalized_tab_blob.is_empty() {
            normalized_tab_blob.push('\n');
        }
        normalized_tab_blob.push_str(&norm);
        for tok in tokenize_context_segments(ctx_str) {
            hint_tokens.insert(tok.clone());
            ordered_tab_tokens.push(tok);
        }
    }

    if let Some(parent) = immediate_parent {
        if hint_tokens.contains(parent) {
            score += 180;
        }
    }
    if let Some(gp) = grandparent {
        if hint_tokens.contains(gp) {
            score += 90;
        }
    }
    if dir_segs.len() > 2 {
        let mut earlier_hits = 0i32;
        for &anc in &dir_segs[..dir_segs.len() - 2] {
            if hint_tokens.contains(anc) {
                earlier_hits += 1;
                if earlier_hits >= 3 {
                    break;
                }
            }
        }
        score += earlier_hits * 45;
    }

    // Bonus for consecutive ordered directory pair (e.g. `src/pick` or breadcrumb `src > pick`).
    if let (Some(gp), Some(parent)) = (grandparent, immediate_parent) {
        let pair_slash = format!("{gp}/{parent}");
        let has_slash_pair = normalized_tab_blob.contains(&pair_slash);
        let has_ordered_tokens = ordered_tab_tokens
            .windows(2)
            .any(|w| w[0] == gp && w[1] == parent);
        if has_slash_pair || has_ordered_tokens {
            score += 140;
        }
    }

    // 4. Edit-path structural weights (favor active source trees over test/fixture/mock/example trees).
    let has_primary_src = dir_segs.iter().any(|s| {
        matches!(
            *s,
            "src" | "app" | "lib" | "components" | "pages" | "ui" | "core"
        )
    });
    if has_primary_src {
        score += 24;
    }
    let has_workspace_pkg = dir_segs
        .iter()
        .any(|s| matches!(*s, "apps" | "packages" | "crates" | "src-tauri"));
    if has_workspace_pkg {
        score += 12;
    }

    let mut secondary_hits = 0i32;
    for &seg in dir_segs {
        if matches!(
            seg,
            "test"
                | "tests"
                | "__tests__"
                | "spec"
                | "specs"
                | "fixture"
                | "fixtures"
                | "mock"
                | "mocks"
                | "example"
                | "examples"
                | "demo"
                | "docs"
                | "doc"
                | "benches"
                | "bench"
                | "backup"
                | "archive"
                | "tmp"
                | "temp"
                | "generated"
                | "gen"
        ) {
            secondary_hits += 1;
            if secondary_hits >= 2 {
                break;
            }
        }
    }
    score -= secondary_hits * 45;

    // 5. Light editor excerpt module/path clue (`crate::pick::`, `/pick/`).
    if let (Some(parent), Some(excerpt)) = (immediate_parent, hints.editor_excerpt.as_deref()) {
        if parent.len() >= 2 {
            let ex_lower = excerpt.to_ascii_lowercase();
            if ex_lower.contains(&format!("crate::{parent}"))
                || ex_lower.contains(&format!("::{parent}::"))
                || ex_lower.contains(&format!("/{parent}/"))
            {
                score += 60;
            }
        }
    }

    // Gentle shallow-depth preference as final tie-breaker (overridden easily by any tab/path match).
    score -= (dir_segs.len().min(12) as i32) * 3;

    score
}

fn emit_resolved_workspace_match(out: &mut AdapterOutput, matched: &WorkspaceFileMatch) {
    out.lines
        .push(format!("active_file_path: {}", matched.abs_path.display()));
    out.lines
        .push(format!("active_relative_path: {}", matched.relative_path));
    if matched.candidate_count > 1 {
        out.lines.push(format!(
            "disambiguated_candidates: {}",
            matched.candidate_count
        ));
    }
    push_unique_path(&mut out.paths, &matched.abs_path.to_string_lossy());
}

fn resolve_fallback_workspace_root(
    ctx: &AdapterContext,
    project_hint: Option<&str>,
) -> Option<PathBuf> {
    if let Some(ref mapped) = ctx.proc_meta.mapped_source_dir {
        let p = PathBuf::from(mapped.trim());
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Some(ref cwd) = ctx.proc_meta.cwd {
        let p = PathBuf::from(cwd.trim());
        if p.is_dir() && !is_generic_non_workspace_dir(&p, &ctx.proc_meta.install_dir) {
            if let Some(proj) = project_hint {
                let proj_lower = proj.trim().to_ascii_lowercase();
                let name_match = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase() == proj_lower)
                    .unwrap_or(false);
                if name_match {
                    return Some(p);
                }
            } else {
                return Some(p);
            }
        }
    }
    None
}

fn is_generic_non_workspace_dir(path: &Path, install_dir: &str) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains(r"\windows\system32") || lower.ends_with(r":\") || lower.ends_with(':') {
        return true;
    }
    if !install_dir.trim().is_empty() && lower == install_dir.trim().to_ascii_lowercase() {
        return true;
    }
    false
}

fn collect_editor_excerpt(ctx: &AdapterContext) -> Option<String> {
    if let Some(el) = &ctx.primary_element {
        if !el.text_snippet.trim().is_empty() {
            return Some(el.text_snippet.clone());
        }
    }
    let parts: Vec<&str> = ctx
        .elements
        .iter()
        .map(|e| e.text_snippet.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn extract_display_filename(raw: &str) -> Option<String> {
    let cleaned = clean_editor_file_hint(raw)?;
    let base = cleaned.rsplit(['/', '\\']).next().unwrap_or(&cleaned).trim();
    if base.is_empty() {
        None
    } else {
        Some(base.to_string())
    }
}

fn normalize_relative_path(workspace_root: &Path, abs_path: &Path) -> Option<String> {
    let rel = abs_path.strip_prefix(workspace_root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(os) => Some(os.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn contains_parent_traversal(path_str: &str) -> bool {
    Path::new(path_str)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
}

fn hints_suggest_subdirectory(hints: &DisambiguationHints) -> bool {
    !hints.path_segments.is_empty()
        || !hints.preferred_paths.is_empty()
        || hints
            .tab_contexts
            .iter()
            .any(|s| s.contains('/') || s.contains('\\') || s.contains('>') || s.contains('›'))
}

fn paths_equivalent_ci(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('\\', "/")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('\\', "/"))
}

fn trailing_segment_match_count(candidate_segs: &[&str], query_segs: &[&str]) -> usize {
    let mut matched = 0usize;
    for (c, q) in candidate_segs.iter().rev().zip(query_segs.iter().rev()) {
        if c == q {
            matched += 1;
        } else {
            break;
        }
    }
    matched
}

fn tokenize_context_segments(raw: &str) -> Vec<String> {
    raw.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\'
                    | '>'
                    | '›'
                    | '·'
                    | '—'
                    | '–'
                    | '|'
                    | ','
                    | ';'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | ':'
                    | '"'
                    | '\''
                    | '`'
            )
    })
    .map(|s| s.trim().to_ascii_lowercase())
    .filter(|s| !s.is_empty())
    .collect()
}

fn push_path_segments_from_str(out: &mut Vec<String>, raw: &str) {
    for tok in tokenize_context_segments(raw) {
        if !out.iter().any(|existing| existing == &tok) {
            out.push(tok);
        }
    }
}

fn extract_embedded_paths_into(raw: &str, out: &mut Vec<String>) {
    for chunk in raw.split(|c: char| {
        matches!(c, ',' | ';' | '|' | '"' | '\'' | '(' | ')' | '[' | ']' | '\n' | '\r')
    }) {
        let trimmed = chunk.trim();
        if trimmed.len() >= 3 && (trimmed.contains('/') || trimmed.contains('\\')) {
            // Skip URLs unless file://
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                continue;
            }
            if !out.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed)) {
                out.push(trimmed.to_string());
            }
        }
    }
}

fn is_editor_status_annotation(inside: &str) -> bool {
    matches!(
        inside.trim().to_ascii_lowercase().as_str(),
        "working tree"
            | "index"
            | "read-only"
            | "readonly"
            | "preview"
            | "workspace"
            | "工作区"
            | "只读"
            | "diff"
    )
}

fn pick_distinctive_excerpt_line(excerpt: &str) -> Option<&str> {
    excerpt
        .lines()
        .map(str::trim)
        .filter(|l| l.len() >= 16 && l.len() <= 160)
        .max_by_key(|l| {
            let mut weight = l.len();
            if l.starts_with("pub ")
                || l.starts_with("fn ")
                || l.starts_with("struct ")
                || l.starts_with("export ")
                || l.starts_with("function ")
                || l.starts_with("class ")
                || l.starts_with("mod ")
            {
                weight += 40;
            }
            weight
        })
}

fn file_prefix_contains(path: &Path, needle: &str, max_bytes: usize) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut buf = Vec::new();
    if file.take(max_bytes as u64).read_to_end(&mut buf).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&buf);
    text.contains(needle)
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

pub fn parse_vscode_window_title(title: &str) -> (Option<String>, Option<String>) {
    // Typical title: "● client.js - Deepseek Bar - Antigravity" or "lib.rs - DeepSeek-Bar - Visual Studio Code"
    let parts: Vec<&str> = title
        .split(" - ")
        .map(|s| s.trim().trim_start_matches('●').trim())
        .filter(|s| !s.is_empty())
        .collect();

    if parts.len() >= 3 {
        let file = parts[0].to_string();
        let proj = parts[parts.len() - 2]
            .trim_end_matches("(Workspace)")
            .trim_end_matches("(工作区)")
            .trim()
            .to_string();
        (Some(file), Some(proj))
    } else if parts.len() == 2 {
        (None, Some(parts[0].to_string()))
    } else {
        (None, None)
    }
}

fn resolve_vscode_workspace_folder(app_dir_name: &str, project_name: &str) -> Option<PathBuf> {
    let appdata = dirs::config_dir()?;
    let storage_json = appdata
        .join(app_dir_name)
        .join("User")
        .join("globalStorage")
        .join("storage.json");
    let raw = fs::read_to_string(storage_json).ok()?;
    resolve_workspace_from_storage_json(&raw, project_name)
}

pub fn resolve_workspace_from_storage_json(raw_json: &str, project_name: &str) -> Option<PathBuf> {
    let val: serde_json::Value = serde_json::from_str(raw_json).ok()?;
    let target_lower = project_name.trim().to_ascii_lowercase();
    let mut uri_strings = Vec::new();

    if let Some(assoc) = val
        .get("profileAssociations")
        .and_then(|p| p.get("workspaces"))
        .and_then(|w| w.as_object())
    {
        for k in assoc.keys() {
            uri_strings.push(k.clone());
        }
    }
    if let Some(bw) = val
        .get("backupWorkspaces")
        .and_then(|b| b.get("folders"))
        .and_then(|f| f.as_array())
    {
        for item in bw {
            if let Some(u) = item.get("folderUri").and_then(|u| u.as_str()) {
                uri_strings.push(u.to_string());
            }
        }
    }

    for uri in uri_strings {
        if let Ok(parsed) = Url::parse(&uri) {
            if parsed.scheme() == "file" {
                if let Ok(path) = parsed.to_file_path() {
                    let name_match = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase() == target_lower)
                        .unwrap_or(false);
                    let stem_match = path
                        .file_stem()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase() == target_lower)
                        .unwrap_or(false);
                    if name_match || stem_match {
                        if path.is_file() {
                            return path.parent().map(|p| p.to_path_buf());
                        }
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

pub fn parse_jetbrains_title(title: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut bracket_path = None;
    if let (Some(l), Some(r)) = (title.find('['), title.find(']')) {
        if r > l + 2 {
            let inside = title[l + 1..r].trim();
            if inside.contains('\\') || inside.contains('/') {
                bracket_path = Some(inside.to_string());
            }
        }
    }
    let sep = if title.contains(" – ") {
        " – "
    } else {
        " - "
    };
    let parts: Vec<&str> = title.split(sep).map(|s| s.trim()).collect();
    if parts.len() >= 2 {
        let proj = parts[0]
            .split('[')
            .next()
            .unwrap_or(parts[0])
            .trim()
            .to_string();
        let file = parts[1].to_string();
        (Some(proj), Some(file), bracket_path)
    } else {
        (None, None, bracket_path)
    }
}

pub fn parse_notepad_plusplus_title(title: &str) -> Option<String> {
    let stripped = title.trim().trim_start_matches('*').trim();
    let before = stripped.split(" - Notepad++").next()?.trim();
    if before.len() >= 3 && (before.contains(":\\") || before.starts_with("\\\\")) {
        Some(before.to_string())
    } else {
        None
    }
}

pub fn extract_path_from_cmdline(cmdline: &str, exe_hint: &str) -> Option<String> {
    let trimmed = cmdline.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let idx = lower.find(&exe_hint.to_ascii_lowercase())?;
    let after = trimmed[idx + exe_hint.len()..]
        .trim_start_matches('"')
        .trim();
    let cleaned = after.trim_matches('"').trim();
    if cleaned.len() >= 3 && (cleaned.contains(":\\") || cleaned.starts_with("\\\\")) {
        Some(cleaned.to_string())
    } else {
        None
    }
}

fn truncate_lines(s: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() <= max_lines {
        s.to_string()
    } else {
        lines[lines.len() - max_lines..].join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::UiaElementInfo;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempWorkspace {
        root: PathBuf,
    }

    impl TempWorkspace {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(1);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "atp_ide_test_{tag}_{}_{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create temp workspace");
            Self { root }
        }

        fn write_file(&self, rel_path: &str, content: &str) -> PathBuf {
            let mut full = self.root.clone();
            for seg in rel_path.split(['/', '\\']).filter(|s| !s.is_empty()) {
                full.push(seg);
            }
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create parent dirs");
            }
            fs::write(&full, content).expect("write test file");
            full
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn parses_vscode_and_antigravity_titles_and_storage() {
        let (f, p) = parse_vscode_window_title("● client.js - Deepseek Bar - Antigravity");
        assert_eq!(f.as_deref(), Some("client.js"));
        assert_eq!(p.as_deref(), Some("Deepseek Bar"));

        let sample_storage = r#"{
            "profileAssociations": {
                "workspaces": {
                    "file:///d%3A/Projects/Antigravity-Workspace/Deepseek%20Bar": "__default__profile__"
                }
            }
        }"#;
        let resolved = resolve_workspace_from_storage_json(sample_storage, "Deepseek Bar").unwrap();
        assert_eq!(
            resolved,
            PathBuf::from(r"d:\Projects\Antigravity-Workspace\Deepseek Bar")
        );
    }

    #[test]
    fn parses_notepad_plusplus_and_jetbrains_titles() {
        assert_eq!(
            parse_notepad_plusplus_title(r"*D:\notes\todo.md - Notepad++").as_deref(),
            Some(r"D:\notes\todo.md")
        );
        let (proj, file, path) =
            parse_jetbrains_title(r"deepseek-bar [D:\work\deepseek-bar] – src\lib.rs");
        assert_eq!(proj.as_deref(), Some("deepseek-bar"));
        assert_eq!(file.as_deref(), Some(r"src\lib.rs"));
        assert_eq!(path.as_deref(), Some(r"D:\work\deepseek-bar"));
    }

    #[test]
    fn shallow_index_resolves_nested_subdirectory_relative_path() {
        let ws = TempWorkspace::new("nested");
        let expected = ws.write_file(
            "apps/desktop/ui/src/components/DeployCard.tsx",
            "export function DeployCard() { return null; }",
        );

        let matched = resolve_file_in_workspace(
            &ws.root,
            "DeployCard.tsx",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        )
        .expect("should resolve DeployCard.tsx");

        assert_eq!(matched.abs_path, expected);
        assert_eq!(
            matched.relative_path,
            "apps/desktop/ui/src/components/DeployCard.tsx"
        );
        assert_eq!(matched.file_name, "DeployCard.tsx");
        assert!(matched.resolved_via_index);
        assert_eq!(matched.candidate_count, 1);
    }

    #[test]
    fn shallow_index_strictly_skips_ignored_directories() {
        let ws = TempWorkspace::new("ignored");
        ws.write_file("node_modules/pkg/DeployCard.tsx", "// ignored node_modules");
        ws.write_file(".git/objects/DeployCard.tsx", "// ignored .git");
        ws.write_file("target/debug/DeployCard.tsx", "// ignored target");
        ws.write_file("dist/bundle/DeployCard.tsx", "// ignored dist");
        ws.write_file(".next/server/DeployCard.tsx", "// ignored .next");

        // When ONLY ignored directories contain the file, index returns nothing.
        let none_found = resolve_file_in_workspace(
            &ws.root,
            "DeployCard.tsx",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        );
        assert!(none_found.is_none());

        // Adding a real source file finds ONLY the real source file (candidate_count == 1).
        let real = ws.write_file("src/components/DeployCard.tsx", "export const X = 1;");
        let matched = resolve_file_in_workspace(
            &ws.root,
            "DeployCard.tsx",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        )
        .expect("should find real source file");

        assert_eq!(matched.abs_path, real);
        assert_eq!(matched.relative_path, "src/components/DeployCard.tsx");
        assert_eq!(matched.candidate_count, 1);
    }

    #[test]
    fn disambiguates_duplicate_mod_rs_using_tab_context_path_segments_and_edit_weights() {
        let ws = TempWorkspace::new("disambiguate");
        let pick_mod = ws.write_file(
            "apps/desktop/src-tauri/src/pick/mod.rs",
            "pub mod adapters;\npub mod blue_selection;\n",
        );
        let adapters_mod = ws.write_file(
            "apps/desktop/src-tauri/src/pick/adapters/mod.rs",
            "pub mod ide;\npub mod terminal;\n",
        );
        let _fixture_mod = ws.write_file("tests/fixtures/mod.rs", "// test fixture mod\n");
        ws.write_file("target/debug/build/mod.rs", "// ignored target mod\n");

        // 1. Tab context mentions immediate parent `pick` -> selects `.../src/pick/mod.rs`.
        let pick_hints = DisambiguationHints {
            tab_contexts: vec!["mod.rs · pick".to_string()],
            path_segments: vec!["pick".to_string()],
            ..Default::default()
        };
        let pick_res = resolve_file_in_workspace(
            &ws.root,
            "mod.rs",
            &pick_hints,
            WorkspaceSearchBudget::default(),
        )
        .expect("resolve pick/mod.rs");
        assert_eq!(pick_res.abs_path, pick_mod);
        assert_eq!(
            pick_res.relative_path,
            "apps/desktop/src-tauri/src/pick/mod.rs"
        );
        assert_eq!(pick_res.file_name, "mod.rs");
        assert_eq!(pick_res.candidate_count, 3);

        // 2. Tab context mentions `adapters` -> selects `.../src/pick/adapters/mod.rs`.
        let adapters_hints = DisambiguationHints {
            tab_contexts: vec!["mod.rs — src\\pick\\adapters".to_string()],
            ..Default::default()
        };
        let adapters_res = resolve_file_in_workspace(
            &ws.root,
            "mod.rs",
            &adapters_hints,
            WorkspaceSearchBudget::default(),
        )
        .expect("resolve adapters/mod.rs");
        assert_eq!(adapters_res.abs_path, adapters_mod);
        assert_eq!(
            adapters_res.relative_path,
            "apps/desktop/src-tauri/src/pick/adapters/mod.rs"
        );

        // 3. No tab context at all -> edit-path weight prefers `src/` over `tests/fixtures/`
        //    and shallower `src/pick/mod.rs` over deeper `src/pick/adapters/mod.rs`.
        let default_res = resolve_file_in_workspace(
            &ws.root,
            "mod.rs",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        )
        .expect("resolve default mod.rs");
        assert_eq!(
            default_res.relative_path,
            "apps/desktop/src-tauri/src/pick/mod.rs"
        );

        // 4. Editor excerpt confirmation picks `adapters/mod.rs` even without tab/path clues.
        let excerpt_hints = DisambiguationHints {
            editor_excerpt: Some("pub mod ide;\npub mod terminal;\n".to_string()),
            ..Default::default()
        };
        let excerpt_res = resolve_file_in_workspace(
            &ws.root,
            "mod.rs",
            &excerpt_hints,
            WorkspaceSearchBudget::default(),
        )
        .expect("resolve mod.rs by excerpt");
        assert_eq!(
            excerpt_res.relative_path,
            "apps/desktop/src-tauri/src/pick/adapters/mod.rs"
        );
    }

    #[test]
    fn ide_run_resolves_workspace_relative_path_and_sets_refined_display_name() {
        let ws = TempWorkspace::new("ide_run");
        let target_mod = ws.write_file(
            "apps/desktop/src-tauri/src/pick/mod.rs",
            "pub mod blue_selection;\n",
        );
        ws.write_file(
            "apps/desktop/src-tauri/src/pick/adapters/mod.rs",
            "pub mod terminal;\n",
        );

        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "code.exe".to_string();
        ctx.proc_meta.mapped_source_dir = Some(ws.root.to_string_lossy().to_string());
        ctx.window_title = "● mod.rs - atp-unit-test-ws - Visual Studio Code".to_string();
        ctx.primary_element = Some(UiaElementInfo {
            control_type: "Edit".to_string(),
            name: "mod.rs, apps\\desktop\\src-tauri\\src\\pick".to_string(),
            text_snippet: "pub mod blue_selection;".to_string(),
            ..Default::default()
        });

        let out = run(&ctx).expect("ide adapter output");
        assert_eq!(out.display_name.as_deref(), Some("mod.rs"));
        assert_eq!(out.badge.as_deref(), Some("mod.rs"));
        assert!(out
            .lines
            .iter()
            .any(|l| l == "active_relative_path: apps/desktop/src-tauri/src/pick/mod.rs"));
        assert!(out
            .lines
            .iter()
            .any(|l| l == &format!("active_file_path: {}", target_mod.display())));
        assert!(out
            .paths
            .iter()
            .any(|p| paths_equivalent_ci(Path::new(p), &target_mod)));
    }

    #[test]
    fn direct_join_fast_path_traversal_guard_and_budget_limits_work() {
        let ws = TempWorkspace::new("budget_direct");
        let root_rel = ws.write_file("src/lib.rs", "pub fn init() {}\n");
        ws.write_file("a/b/c/d/e/DeepFile.tsx", "export const Deep = 1;\n");

        // Direct relative join resolves without scanning.
        let direct = resolve_file_in_workspace(
            &ws.root,
            "src/lib.rs",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        )
        .expect("direct relative join");
        assert_eq!(direct.abs_path, root_rel);
        assert_eq!(direct.relative_path, "src/lib.rs");
        assert!(!direct.resolved_via_index);

        // Parent traversal hints are strictly rejected.
        assert!(resolve_file_in_workspace(
            &ws.root,
            "../secret.rs",
            &DisambiguationHints::default(),
            WorkspaceSearchBudget::default(),
        )
        .is_none());

        // Shallow depth budget stops before depth 5.
        let shallow_budget = WorkspaceSearchBudget {
            max_depth: 2,
            ..WorkspaceSearchBudget::default()
        };
        assert!(resolve_file_in_workspace(
            &ws.root,
            "DeepFile.tsx",
            &DisambiguationHints::default(),
            shallow_budget,
        )
        .is_none());

        // JetBrains bracket path triggers shallow index and sets refined display_name.
        let mut jb_ctx = AdapterContext::default();
        jb_ctx.proc_meta.exe_name = "webstorm64.exe".to_string();
        jb_ctx.window_title = format!(
            "demo [{}] – DeepFile.tsx",
            ws.root.to_string_lossy()
        );
        let jb_out = run(&jb_ctx).expect("jetbrains output");
        assert_eq!(jb_out.display_name.as_deref(), Some("DeepFile.tsx"));
        assert!(jb_out
            .lines
            .iter()
            .any(|l| l == "active_relative_path: a/b/c/d/e/DeepFile.tsx"));
    }
}
