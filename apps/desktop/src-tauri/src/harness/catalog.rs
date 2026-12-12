use super::*;

pub(super) fn open_sqlite_readonly(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
    Some(conn)
}

pub(super) fn parse_first_workspace_uri(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
        if let Some(first) = arr.first() {
            return clean_windows_path(first);
        }
    }
    clean_windows_path(trimmed)
}

pub(super) fn is_antigravity_archived_in_gemini_dir(gemini_dir: &Path, conv_id: &str) -> bool {
    let pbtxt = gemini_dir
        .join("antigravity")
        .join("annotations")
        .join(format!("{conv_id}.pbtxt"));
    let Ok(raw) = fs::read_to_string(&pbtxt) else {
        return false;
    };
    raw.contains("archived:true") || raw.contains("archived: true")
}

pub(super) fn decode_file_uri_to_windows_path(uri: &str) -> String {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("file:///") {
        if let Ok(parsed) = url::Url::parse(trimmed) {
            if let Ok(pb) = parsed.to_file_path() {
                return clean_windows_path(&pb.to_string_lossy());
            }
        }
    }
    clean_windows_path(trimmed)
}

pub(super) fn load_antigravity_project_defs(
    gemini_dir: &Path,
) -> (HashMap<String, (String, String)>, std::collections::HashSet<String>) {
    let mut user_projects: HashMap<String, (String, String)> = HashMap::new();
    let mut sidecar_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let dir = gemini_dir.join("config").join("projects");
    let Ok(entries) = fs::read_dir(&dir) else {
        return (user_projects, sidecar_ids);
    };
    for ent in entries.flatten() {
        let p = ent.path();
        if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let id = v
            .get("id")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        if v.get("sidecar").is_some() {
            sidecar_ids.insert(id);
            continue;
        }
        let raw_name = v
            .get("name")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .unwrap_or("");
        let mut path = String::new();
        if let Some(arr) = v.pointer("/projectResources/resources").and_then(|r| r.as_array()) {
            for res in arr {
                let uri = res
                    .get("folderUri")
                    .or_else(|| res.pointer("/gitFolder/folderUri"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                let decoded = decode_file_uri_to_windows_path(uri);
                if !decoded.is_empty() {
                    path = decoded;
                    break;
                }
            }
        }
        let label = if !raw_name.is_empty() {
            raw_name.to_string()
        } else if !path.is_empty() {
            basename_of_path(&path)
        } else {
            format!("项目 {}", &id[..id.len().min(8)])
        };
        user_projects.insert(id, (label, path));
    }
    (user_projects, sidecar_ids)
}

fn load_antigravity_projects_order() -> Vec<String> {
    let Some(cfg_dir) = dirs::config_dir() else {
        return Vec::new();
    };
    let path = cfg_dir.join("Antigravity").join("app_storage.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    let Some(order_str) = v.get("projectsOrder").and_then(|s| s.as_str()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(order_str).unwrap_or_default()
}

fn generate_lowercase_uuid_v4() -> String {
    #[cfg(windows)]
    {
        if let Ok(g) = unsafe { windows::Win32::System::Com::CoCreateGuid() } {
            return format!(
                "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                g.data1,
                g.data2,
                g.data3,
                g.data4[0],
                g.data4[1],
                g.data4[2],
                g.data4[3],
                g.data4[4],
                g.data4[5],
                g.data4[6],
                g.data4[7],
            );
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        (now & 0xffff_ffff) as u32,
        ((now >> 32) & 0xffff) as u16,
        ((now >> 48) & 0x0fff) as u16,
        ((now >> 60) & 0x0fff) as u16,
        (now ^ 0x5a5a_5a5a_5a5a) & 0xffff_ffff_ffff,
    )
}

/// Registers a local folder as an Antigravity Desktop workspace in `~/.gemini/config/projects/<uuid>.json`
/// (reusing an existing project UUID if the normalized path already exists).
pub fn register_antigravity_workspace(path: &str) -> Result<String, String> {
    let cleaned = clean_windows_path(path);
    if cleaned.trim().is_empty() {
        return Err("工作区路径不能为空".to_string());
    }
    let gemini_dir = resolve_antigravity_gemini_dir()
        .ok_or_else(|| "无法定位 Antigravity .gemini 目录".to_string())?;
    let (user_projects, _) = load_antigravity_project_defs(&gemini_dir);
    let target_key = normalize_win_path_key(&cleaned);
    for (id, (_, existing_path)) in &user_projects {
        if !existing_path.is_empty() && normalize_win_path_key(existing_path) == target_key {
            return Ok(id.clone());
        }
    }

    let proj_dir = gemini_dir.join("config").join("projects");
    fs::create_dir_all(&proj_dir).map_err(|e| format!("创建 projects 目录失败: {e}"))?;

    let uuid = generate_lowercase_uuid_v4();
    let folder_uri = if let Ok(u) = url::Url::from_directory_path(&cleaned) {
        u.to_string().trim_end_matches('/').to_string()
    } else {
        format!("file:///{}", cleaned.replace('\\', "/").trim_end_matches('/'))
    };
    let label = basename_of_path(&cleaned);
    let doc = serde_json::json!({
        "id": uuid,
        "name": label,
        "projectResources": {
            "resources": [
                {
                    "folderUri": folder_uri
                }
            ]
        },
        "permissionGrants": {
            "v2Migrated": true
        },
        "settings": {},
        "isWorkspaceOnly": false
    });
    let pretty = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("序列化 Antigravity 项目 JSON 失败: {e}"))?;
    let target_file = proj_dir.join(format!("{uuid}.json"));
    let tmp_file = proj_dir.join(format!("{uuid}.json.atp.tmp"));
    fs::write(&tmp_file, pretty).map_err(|e| format!("写入临时项目文件失败: {e}"))?;
    fs::rename(&tmp_file, &target_file).map_err(|e| format!("保存 Antigravity 项目文件失败: {e}"))?;
    Ok(uuid)
}

pub fn load_antigravity_catalog() -> ExternalHarnessCatalog {
    let exe = resolve_agy_exe();

    let Some(gemini_dir) = resolve_antigravity_gemini_dir() else {
        return merge_custom_workspaces(
            "antigravity",
            ExternalHarnessCatalog {
                harness: "antigravity".to_string(),
                available: exe.is_some() || resolve_antigravity_desktop_exe().is_some(),
                exe_path: exe.map(|p| p.to_string_lossy().to_string()),
                groups: Vec::new(),
                error: Some("无法定位 Antigravity 配置目录".to_string()),
            },
        );
    };

    let projects_order = load_antigravity_projects_order();
    let groups = load_antigravity_catalog_groups_from_dir(&gemini_dir, projects_order);

    let cat = ExternalHarnessCatalog {
        harness: "antigravity".to_string(),
        available: exe.is_some() || resolve_antigravity_desktop_exe().is_some(),
        exe_path: exe.map(|p| p.to_string_lossy().to_string()),
        groups,
        error: None,
    };
    merge_custom_workspaces("antigravity", cat)
}

pub(super) fn load_antigravity_catalog_groups_from_dir(
    gemini_dir: &Path,
    projects_order: Vec<String>,
) -> Vec<ExternalWorkspaceGroup> {
    let (user_projects, sidecar_ids) = load_antigravity_project_defs(gemini_dir);

    // Use Antigravity Desktop's authoritative DB + ~/.gemini/config/projects/*.json
    let db_path = gemini_dir
        .join("antigravity")
        .join("conversation_summaries.db");

    // Seed real registered Desktop projects first (excluding empty default-cli-project)
    let mut by_project: HashMap<String, (String, String, Vec<ExternalConversation>)> =
        HashMap::new();
    for (pid, (label, path)) in &user_projects {
        if pid == "default-cli-project" {
            continue;
        }
        by_project.insert(pid.clone(), (label.clone(), path.clone(), Vec::new()));
    }
    let mut seen_conv_ids: HashMap<String, usize> = HashMap::new();

    if let Some(conn) = open_sqlite_readonly(&db_path) {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT conversation_id, title, preview, updated_at, workspace_uris, source, project_id, parent_conversation_id, step_count \
             FROM ( \
                 SELECT conversation_id, COALESCE(title, '') AS title, COALESCE(preview, '') AS preview, \
                        COALESCE(CAST(strftime('%s', substr(last_modified_time, 1, 19)) AS INTEGER) * 1000, \
                                 CAST(last_modified_time AS INTEGER), 0) AS updated_at, \
                        COALESCE(workspace_uris, '') AS workspace_uris, COALESCE(source, '') AS source, \
                        COALESCE(project_id, '') AS project_id, COALESCE(parent_conversation_id, '') AS parent_conversation_id, \
                        COALESCE(step_count, 0) AS step_count \
                 FROM conversation_summaries \
                 WHERE COALESCE(killed, 0) = 0 \
                   AND TRIM(COALESCE(parent_conversation_id, '')) = '' \
                   AND NOT (UPPER(COALESCE(source, '')) = 'CORTEX_TRAJECTORY_SOURCE_CLI' AND TRIM(COALESCE(title, '')) = '') \
                   AND COALESCE(last_modified_time, '') NOT LIKE '0001-01-01%' \
                 ORDER BY last_modified_time DESC \
                 LIMIT 400 \
             ) \
             UNION ALL \
             SELECT conversation_id, title, preview, updated_at, workspace_uris, source, project_id, parent_conversation_id, step_count \
             FROM ( \
                 SELECT conversation_id, COALESCE(title, '') AS title, COALESCE(preview, '') AS preview, \
                        0 AS updated_at, \
                        COALESCE(workspace_uris, '') AS workspace_uris, COALESCE(source, '') AS source, \
                        COALESCE(project_id, '') AS project_id, COALESCE(parent_conversation_id, '') AS parent_conversation_id, \
                        COALESCE(step_count, 0) AS step_count \
                 FROM conversation_summaries \
                 WHERE COALESCE(killed, 0) = 0 \
                   AND TRIM(COALESCE(parent_conversation_id, '')) = '' \
                   AND NOT (UPPER(COALESCE(source, '')) = 'CORTEX_TRAJECTORY_SOURCE_CLI' AND TRIM(COALESCE(title, '')) = '') \
                   AND COALESCE(last_modified_time, '') LIKE '0001-01-01%' \
                 LIMIT 60 \
             )",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (
                        conv_id,
                        title,
                        preview,
                        updated_at,
                        ws_uris,
                        source,
                        project_id,
                        parent_id,
                        step_count,
                    ) = row;
                    if conv_id.trim().is_empty() || !parent_id.trim().is_empty() {
                        continue;
                    }
                    if seen_conv_ids.contains_key(&conv_id) {
                        continue;
                    }
                    seen_conv_ids.insert(conv_id.clone(), 1);

                    // Match Antigravity Desktop sidebar: exclude archived conversations (stored in annotations/*.pbtxt)
                    if is_antigravity_archived_in_gemini_dir(gemini_dir, &conv_id) {
                        continue;
                    }

                    // Exclude headless CLI one-shot/probe runs (empty title + CLI source) hidden by Antigravity Desktop
                    if source.eq_ignore_ascii_case("CORTEX_TRAJECTORY_SOURCE_CLI")
                        && title.trim().is_empty()
                    {
                        continue;
                    }

                    let normalized_pid = if project_id.trim().is_empty() {
                        "default-cli-project".to_string()
                    } else {
                        project_id.trim().to_string()
                    };

                    // Skip internal plugin sidecar conversations (swarm_board, obsidian-prism, desktop-bridge, etc.)
                    if sidecar_ids.contains(&normalized_pid) {
                        continue;
                    }

                    let mut ws_path = parse_first_workspace_uri(&ws_uris);
                    if ws_path.is_empty() {
                        if let Some((_, p)) = user_projects.get(&normalized_pid) {
                            if !p.is_empty() {
                                ws_path = p.clone();
                            }
                        }
                    }

                    let label = if normalized_pid == "default-cli-project" {
                        "CLI Project".to_string()
                    } else if normalized_pid == "outside-of-project" {
                        "自由对话".to_string()
                    } else if let Some((proj_name, _)) = user_projects.get(&normalized_pid) {
                        proj_name.clone()
                    } else if !ws_path.is_empty() {
                        basename_of_path(&ws_path)
                    } else {
                        format!("项目 {}", &normalized_pid[..normalized_pid.len().min(8)])
                    };

                    let is_empty = step_count <= 0;
                    let display_title = if !title.trim().is_empty() {
                        sanitize_title(&title, "新对话")
                    } else if !preview.trim().is_empty() {
                        sanitize_title(&preview, "新对话")
                    } else if is_empty {
                        "未命名对话".to_string()
                    } else {
                        format!("对话 {}", &conv_id[..conv_id.len().min(8)])
                    };

                    let mut updated_ms = if updated_at > 0 && updated_at < 10_000_000_000 {
                        updated_at * 1000
                    } else if updated_at > 0 {
                        updated_at
                    } else {
                        0
                    };
                    if updated_ms <= 0 {
                        let brain_dir = gemini_dir.join("antigravity").join("brain").join(&conv_id);
                        updated_ms = file_mtime_ms(&brain_dir);
                    }

                    let entry = by_project
                        .entry(normalized_pid.clone())
                        .or_insert_with(|| (label.clone(), ws_path.clone(), Vec::new()));
                    if entry.1.is_empty() && !ws_path.is_empty() {
                        entry.1 = ws_path.clone();
                        if normalized_pid != "default-cli-project"
                            && normalized_pid != "outside-of-project"
                            && !user_projects.contains_key(&normalized_pid)
                        {
                            entry.0 = basename_of_path(&ws_path);
                        }
                    }
                    entry.2.push(ExternalConversation {
                        id: conv_id,
                        title: display_title,
                        updated_at: updated_ms,
                        source,
                        cwd: ws_path,
                        rollout_path: None,
                        empty: is_empty,
                    });
                }
            }
        }
    }

    let order_rank: HashMap<String, usize> = projects_order
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();

    let mut groups: Vec<ExternalWorkspaceGroup> = by_project
        .into_iter()
        .map(|(workspace_id, (label, path, mut convs))| {
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            ExternalWorkspaceGroup {
                workspace_id,
                label,
                path,
                convs,
            }
        })
        .collect();

    // Sort matching Antigravity Desktop sidebar: projectsOrder first, then newest activity, CLI Project last
    groups.sort_by(|a, b| {
        let a_cli = a.workspace_id == "default-cli-project";
        let b_cli = b.workspace_id == "default-cli-project";
        let a_rank = order_rank.get(&a.workspace_id).copied().unwrap_or(usize::MAX);
        let b_rank = order_rank.get(&b.workspace_id).copied().unwrap_or(usize::MAX);
        let a_ts = a.convs.first().map(|c| c.updated_at).unwrap_or(0);
        let b_ts = b.convs.first().map(|c| c.updated_at).unwrap_or(0);
        a_cli
            .cmp(&b_cli)
            .then_with(|| a_rank.cmp(&b_rank))
            .then_with(|| b_ts.cmp(&a_ts))
            .then_with(|| a.label.cmp(&b.label))
    });

    let total_convs: usize = groups.iter().map(|g| g.convs.len()).sum();
    log::info!(
        "[AG-CATALOG-DIAG] db_exists={} projects={} total_convs={}",
        db_path.is_file(),
        groups.len(),
        total_convs
    );

    groups
}

/// Read-only lookup of an Antigravity conversation's authoritative metadata
/// `(workspace_id, workspace_path, workspace_label, title)` from `conversation_summaries.db`.
/// Prevents real-time hook / JSONL tail updates from overwriting the real conversation title
/// (e.g. "DeepSeek Bar UI Bug Fix") with a raw user message snippet.
pub fn lookup_antigravity_conversation_meta(
    conv_id: &str,
) -> Option<(String, String, String, String)> {
    let cid = conv_id.trim();
    if cid.is_empty() {
        return None;
    }
    let gemini_dir = resolve_antigravity_gemini_dir()?;
    let dbs = [
        gemini_dir
            .join("antigravity")
            .join("conversation_summaries.db"),
        gemini_dir
            .join("antigravity-cli")
            .join("conversation_summaries.db"),
    ];

    for db_path in dbs {
        let Some(conn) = open_sqlite_readonly(&db_path) else {
            continue;
        };
        let row: rusqlite::Result<(String, String, String, String)> = conn.query_row(
            "SELECT COALESCE(title, ''), COALESCE(preview, ''), \
             COALESCE(workspace_uris, ''), COALESCE(project_id, '') \
             FROM conversation_summaries WHERE conversation_id = ?1 LIMIT 1",
            [cid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        );
        if let Ok((title, preview, ws_uris, project_id)) = row {
            let ws_path = parse_first_workspace_uri(&ws_uris);
            let normalized_pid = if project_id.trim().is_empty() {
                "default-cli-project".to_string()
            } else {
                project_id.trim().to_string()
            };
            let label = if normalized_pid == "default-cli-project" {
                "CLI Project (桌面端同步)".to_string()
            } else if normalized_pid == "outside-of-project" {
                "自由对话".to_string()
            } else if !ws_path.is_empty() {
                basename_of_path(&ws_path)
            } else {
                format!("项目 {}", &normalized_pid[..normalized_pid.len().min(8)])
            };
            let display_title = if !title.trim().is_empty() {
                sanitize_title(&title, "新对话")
            } else if !preview.trim().is_empty() {
                sanitize_title(&preview, "新对话")
            } else {
                String::new()
            };
            if !display_title.is_empty() || !ws_path.is_empty() {
                return Some((normalized_pid, ws_path, label, display_title));
            }
        }
    }
    None
}

/// Returns the most recently active Antigravity Desktop project_id (excluding CLI & free chats),
/// used to pre-populate the official Plugin Sidecar's default `projectId` if unset.
pub fn latest_antigravity_desktop_project_id() -> Option<String> {
    let db_path = resolve_antigravity_gemini_dir()?
        .join("antigravity")
        .join("conversation_summaries.db");
    let conn = open_sqlite_readonly(&db_path)?;
    conn.query_row(
        "SELECT project_id FROM conversation_summaries \
         WHERE COALESCE(killed, 0) = 0 \
           AND COALESCE(parent_conversation_id, '') = '' \
           AND COALESCE(project_id, '') != '' \
           AND project_id != 'default-cli-project' \
           AND project_id != 'outside-of-project' \
         ORDER BY last_modified_time DESC LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .filter(|s| !s.trim().is_empty())
}

pub(super) fn is_antigravity_cli_conversation(session_id: &str) -> bool {
    let cid = session_id.trim();
    if cid.is_empty() {
        return false;
    }
    let Some(gemini_dir) = resolve_antigravity_gemini_dir() else {
        return false;
    };
    if gemini_dir
        .join("antigravity-cli")
        .join("brain")
        .join(cid)
        .is_dir()
    {
        return true;
    }
    let db_path = gemini_dir
        .join("antigravity")
        .join("conversation_summaries.db");
    if let Some(conn) = open_sqlite_readonly(&db_path) {
        if let Ok((src, pid)) = conn.query_row(
            "SELECT COALESCE(source, ''), COALESCE(project_id, '') \
             FROM conversation_summaries WHERE conversation_id = ?1 LIMIT 1",
            [cid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        ) {
            if src.to_ascii_uppercase().contains("CLI") || pid == "default-cli-project" {
                return true;
            }
        }
    }
    false
}

pub(super) fn load_codex_session_index_names_in_dir(codex_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let idx_path = codex_dir.join("session_index.jsonl");
    let Ok(raw) = fs::read_to_string(&idx_path) else {
        return map;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let id = v.get("id").and_then(|s| s.as_str()).unwrap_or("").trim();
        let name = v
            .get("thread_name")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .trim();
        if !id.is_empty() && !name.is_empty() {
            map.insert(id.to_string(), name.to_string());
        }
    }
    map
}

/// Read-only authoritative title lookup for a Codex thread (`threads.name` -> `session_index.jsonl`).
pub fn lookup_codex_thread_name(thread_id: &str) -> Option<String> {
    let tid = thread_id.trim();
    if tid.is_empty() {
        return None;
    }
    let codex_dir = resolve_codex_home()?;
    let db_path = codex_dir.join("state_5.sqlite");
    if let Some(conn) = open_sqlite_readonly(&db_path) {
        if let Ok(name) = conn.query_row(
            "SELECT COALESCE(name, '') FROM threads WHERE id = ?1 LIMIT 1",
            [tid],
            |r| r.get::<_, String>(0),
        ) {
            if !name.trim().is_empty() {
                return Some(sanitize_title(&name, "Codex 会话"));
            }
        }
    }
    let idx = load_codex_session_index_names_in_dir(&codex_dir);
    idx.get(tid).map(|n| sanitize_title(n, "Codex 会话"))
}

pub(super) fn normalize_win_path_key(p: &str) -> String {
    clean_windows_path(p)
        .trim()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_ascii_lowercase()
}

pub fn load_codex_catalog() -> ExternalHarnessCatalog {
    let exe = resolve_codex_exe();
    let Some(codex_dir) = resolve_codex_home() else {
        return merge_custom_workspaces(
            "codex",
            ExternalHarnessCatalog {
                harness: "codex".to_string(),
                available: exe.is_some(),
                exe_path: exe.map(|p| p.to_string_lossy().to_string()),
                groups: Vec::new(),
                error: Some("无法定位 Codex 配置目录".to_string()),
            },
        );
    };

    let db_path = codex_dir.join("state_5.sqlite");
    let Some(conn) = open_sqlite_readonly(&db_path) else {
        return merge_custom_workspaces(
            "codex",
            ExternalHarnessCatalog {
                harness: "codex".to_string(),
                available: exe.is_some(),
                exe_path: exe.map(|p| p.to_string_lossy().to_string()),
                groups: Vec::new(),
                error: None,
            },
        );
    };

    // 1. Read authoritative Codex Desktop workspaces from `state_5.sqlite` (`projects` + `project_roots`,
    //    strictly READ-ONLY!). Only fall back to `.codex-global-state.json` `local-projects` when the
    //    `projects` table does not exist or fails to query (e.g. older Codex CLI installs).
    //    Always keep reading `thread-project-assignments` & `projectless-thread-ids` from JSON.
    let (sqlite_table_present, sqlite_projects) = load_codex_sqlite_projects(&conn);
    let mut local_projects: Vec<CodexProjectDef> = Vec::new();
    let mut thread_proj_assign: HashMap<String, String> = HashMap::new();
    let mut projectless_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut has_desktop_global_state = sqlite_table_present;
    let mut json_projects_count = 0usize;

    let gs_path = codex_dir.join(".codex-global-state.json");
    if let Ok(raw_gs) = fs::read_to_string(&gs_path) {
        if let Ok(gs) = serde_json::from_str::<serde_json::Value>(&raw_gs) {
            if gs.get("local-projects").is_some()
                || gs.get("electron-saved-workspace-roots").is_some()
                || gs.get("active-workspace-roots").is_some()
            {
                has_desktop_global_state = true;
            }
            let json_projects = parse_codex_json_projects(&gs);
            json_projects_count = json_projects.len();
            if !sqlite_table_present {
                local_projects = json_projects;
            }

            if let Some(assigns) = gs
                .get("thread-project-assignments")
                .and_then(|v| v.as_object())
            {
                for (tid, val) in assigns {
                    if let Some(pid) = val.get("projectId").and_then(|x| x.as_str()) {
                        if !pid.trim().is_empty() {
                            thread_proj_assign.insert(tid.clone(), pid.trim().to_string());
                        }
                    }
                }
            }

            if let Some(pless) = gs.get("projectless-thread-ids").and_then(|v| v.as_array()) {
                for v in pless {
                    if let Some(tid) = v.as_str() {
                        projectless_ids.insert(tid.to_string());
                    }
                }
            }
        }
    }

    let workspace_source = if sqlite_table_present {
        local_projects = sqlite_projects;
        "sqlite"
    } else if has_desktop_global_state {
        "json_fallback"
    } else {
        "cli_fallback"
    };

    let index_names = load_codex_session_index_names_in_dir(&codex_dir);
    let mut all_threads: Vec<(ExternalConversation, String)> = Vec::new(); // (conv, db_project_id)

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, COALESCE(source, ''), COALESCE(cwd, ''), COALESCE(name, ''), \
         COALESCE(title, ''), COALESCE(first_user_message, ''), \
         COALESCE(updated_at_ms, updated_at * 1000, 0), COALESCE(rollout_path, ''), \
         COALESCE(tokens_used, 0), COALESCE(project_id, '') \
         FROM threads \
         WHERE COALESCE(archived, 0) = 0 \
           AND source NOT LIKE '{%' \
           AND source != 'exec' \
         ORDER BY COALESCE(updated_at_ms, updated_at * 1000, 0) DESC LIMIT 120",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, String>(9)?,
            ))
        }) {
            for row in rows.flatten() {
                let (id, source, raw_cwd, name, title, first_msg, updated_ms, rollout, tokens_used, db_pid) =
                    row;
                // Skip empty / unstarted ghost threads (0 tokens & no user content) hidden by Codex Desktop
                if tokens_used == 0 && title.trim().is_empty() && first_msg.trim().is_empty() {
                    continue;
                }
                let cwd = clean_windows_path(&raw_cwd);
                let display_title = if !name.trim().is_empty() {
                    sanitize_title(&name, "Codex 会话")
                } else if let Some(idx_name) = index_names.get(&id) {
                    sanitize_title(idx_name, "Codex 会话")
                } else if !title.trim().is_empty() {
                    sanitize_title(&title, "Codex 会话")
                } else if !first_msg.trim().is_empty() {
                    sanitize_title(&first_msg, "Codex 会话")
                } else {
                    format!("会话 {}", &id[..id.len().min(8)])
                };
                all_threads.push((
                    ExternalConversation {
                        id,
                        title: display_title,
                        updated_at: updated_ms,
                        source,
                        cwd,
                        rollout_path: if rollout.trim().is_empty() {
                            None
                        } else {
                            Some(clean_windows_path(&rollout))
                        },
                        empty: tokens_used == 0,
                    },
                    db_pid,
                ));
            }
        }
    }

    log::info!(
        "[CODEX-CATALOG-DIAG] codex_dir={} workspace_source={} gs_exists={} has_desktop_state={} active_projects={} json_projects={} threads={}",
        codex_dir.display(),
        workspace_source,
        gs_path.is_file(),
        has_desktop_global_state,
        local_projects.len(),
        json_projects_count,
        all_threads.len()
    );

    let mut groups: Vec<ExternalWorkspaceGroup> = Vec::new();
    if has_desktop_global_state {
        // Match Codex Desktop 1:1 (#10): authoritative `.codex-global-state.json` controls which
        // workspaces exist — even when empty (user deleted all workspaces), never resurrect old
        // SQLite `by_cwd` workspaces!
        for proj in &local_projects {
            let mut convs: Vec<ExternalConversation> = Vec::new();
            for (conv, db_pid) in &all_threads {
                if projectless_ids.contains(&conv.id) {
                    continue;
                }
                let assigned = thread_proj_assign
                    .get(&conv.id)
                    .map(|p| p == &proj.id)
                    .unwrap_or(false)
                    || db_pid == &proj.id;
                let cwd_key = normalize_win_path_key(&conv.cwd);
                let path_match = !cwd_key.is_empty()
                    && proj
                        .root_keys
                        .iter()
                        .any(|rk| cwd_key == *rk || cwd_key.starts_with(&format!("{rk}\\")));
                if assigned || path_match {
                    convs.push(conv.clone());
                }
            }
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            let primary_path = proj.root_paths.first().cloned().unwrap_or_default();
            groups.push(ExternalWorkspaceGroup {
                workspace_id: if primary_path.is_empty() {
                    proj.id.clone()
                } else {
                    primary_path.clone()
                },
                label: proj.name.clone(),
                path: primary_path,
                convs,
            });
        }

        if !all_threads.is_empty() {
            let mut recent_convs: Vec<ExternalConversation> =
                all_threads.into_iter().map(|(c, _)| c).collect();
            recent_convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            groups.push(ExternalWorkspaceGroup {
                workspace_id: "__codex_recent__".to_string(),
                label: "最近".to_string(),
                path: String::new(),
                convs: recent_convs,
            });
        }
    } else {
        // Fallback for CLI-only Codex installations without Codex Desktop global state
        let mut by_cwd: BTreeMap<String, Vec<ExternalConversation>> = BTreeMap::new();
        for (conv, _) in all_threads {
            let key = if conv.cwd.is_empty() {
                dirs::home_dir()
                    .unwrap_or_else(|| codex_dir.clone())
                    .to_string_lossy()
                    .to_string()
            } else {
                conv.cwd.clone()
            };
            by_cwd.entry(key).or_default().push(conv);
        }
        groups = by_cwd
            .into_iter()
            .map(|(path, mut convs)| {
                convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
                ExternalWorkspaceGroup {
                    workspace_id: path.clone(),
                    label: basename_of_path(&path),
                    path,
                    convs,
                }
            })
            .collect();
        groups.sort_by(|a, b| {
            let a_ts = a.convs.first().map(|c| c.updated_at).unwrap_or(0);
            let b_ts = b.convs.first().map(|c| c.updated_at).unwrap_or(0);
            b_ts.cmp(&a_ts)
        });
    }

    if groups.is_empty() && !has_desktop_global_state {
        let default_dir = dirs::home_dir()
            .unwrap_or_else(|| codex_dir.clone())
            .to_string_lossy()
            .to_string();
        groups.push(ExternalWorkspaceGroup {
            workspace_id: default_dir.clone(),
            label: basename_of_path(&default_dir),
            path: default_dir,
            convs: Vec::new(),
        });
    }

    let catalog = ExternalHarnessCatalog {
        harness: "codex".to_string(),
        available: exe.is_some(),
        exe_path: exe.map(|p| p.to_string_lossy().to_string()),
        groups,
        error: None,
    };
    if has_desktop_global_state {
        catalog
    } else {
        merge_custom_workspaces("codex", catalog)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CodexProjectDef {
    id: String,
    name: String,
    root_paths: Vec<String>,
    root_keys: Vec<String>,
}

/// Strictly read-only query of Codex Desktop's authoritative `projects` + `project_roots` tables
/// in `state_5.sqlite`. Returns `(table_exists, projects)` so an empty `projects` table (user deleted
/// all workspaces) is distinguished from a legacy database lacking the `projects` table.
fn load_codex_sqlite_projects(conn: &Connection) -> (bool, Vec<CodexProjectDef>) {
    let table_exists: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'projects' LIMIT 1",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !table_exists {
        return (false, Vec::new());
    }

    let mut roots_by_pid: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(mut root_stmt) = conn.prepare(
        "SELECT project_id, COALESCE(path, '') FROM project_roots ORDER BY position",
    ) {
        if let Ok(rows) = root_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) {
            for (pid, raw_path) in rows.flatten() {
                let cleaned = clean_windows_path(&raw_path);
                if !cleaned.is_empty() {
                    roots_by_pid.entry(pid).or_default().push(cleaned);
                }
            }
        }
    }

    let mut projects: Vec<CodexProjectDef> = Vec::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT p.id, COALESCE(p.name, ''), COALESCE(p.metadata, ''), \
         COALESCE((SELECT r.path FROM project_roots r WHERE r.project_id = p.id ORDER BY r.position LIMIT 1), '') \
         FROM projects p ORDER BY p.position",
    ) else {
        return (false, Vec::new());
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    }) else {
        return (false, Vec::new());
    };

    for (id, raw_name, _metadata, first_root) in rows.flatten() {
        let mut root_paths = roots_by_pid.remove(&id).unwrap_or_default();
        if root_paths.is_empty() {
            let cleaned = clean_windows_path(&first_root);
            if !cleaned.is_empty() {
                root_paths.push(cleaned);
            }
        }
        let trimmed_name = raw_name.trim().to_string();
        let label = if !trimmed_name.is_empty() {
            trimmed_name
        } else if let Some(first) = root_paths.first() {
            basename_of_path(first)
        } else {
            continue;
        };
        let root_keys: Vec<String> = root_paths.iter().map(|r| normalize_win_path_key(r)).collect();
        projects.push(CodexProjectDef {
            id,
            name: label,
            root_paths,
            root_keys,
        });
    }

    (true, projects)
}

fn parse_codex_json_projects(gs: &serde_json::Value) -> Vec<CodexProjectDef> {
    let mut out: Vec<CodexProjectDef> = Vec::new();
    let order: Vec<String> = gs
        .get("project-order")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    if let Some(proj_obj) = gs.get("local-projects").and_then(|v| v.as_object()) {
        let mut seen_pids = std::collections::HashSet::new();
        let mut ordered_keys: Vec<String> = Vec::new();
        for pid in order {
            if proj_obj.contains_key(&pid) && seen_pids.insert(pid.clone()) {
                ordered_keys.push(pid);
            }
        }
        for pid in proj_obj.keys() {
            if seen_pids.insert(pid.clone()) {
                ordered_keys.push(pid.clone());
            }
        }
        for pid in ordered_keys {
            if let Some(entry) = proj_obj.get(&pid).and_then(|v| v.as_object()) {
                let name = entry
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let roots: Vec<String> = entry
                    .get("rootPaths")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(clean_windows_path))
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let label = if !name.is_empty() {
                    name
                } else if let Some(first) = roots.first() {
                    basename_of_path(first)
                } else {
                    continue;
                };
                let root_keys: Vec<String> =
                    roots.iter().map(|r| normalize_win_path_key(r)).collect();
                out.push(CodexProjectDef {
                    id: pid,
                    name: label,
                    root_paths: roots,
                    root_keys,
                });
            }
        }
    } else if let Some(saved_roots) = gs
        .get("electron-saved-workspace-roots")
        .or_else(|| gs.get("active-workspace-roots"))
        .and_then(|v| v.as_array())
    {
        for root_val in saved_roots {
            if let Some(raw) = root_val.as_str() {
                let cleaned = clean_windows_path(raw);
                if cleaned.is_empty() {
                    continue;
                }
                let rk = normalize_win_path_key(&cleaned);
                out.push(CodexProjectDef {
                    id: cleaned.clone(),
                    name: basename_of_path(&cleaned),
                    root_paths: vec![cleaned],
                    root_keys: vec![rk],
                });
            }
        }
    }
    out
}

/// Resolves an existing Codex workspace `project_id` strictly read-only from `state_5.sqlite`
/// (falling back to existing `.codex-global-state.json` `local-projects` only if SQLite `projects`
/// table does not exist). Never mutates SQLite and never mints phantom `atp-*` workspaces.
fn find_existing_codex_project_id(codex_dir: &Path, cleaned_cwd: &str) -> Option<String> {
    let target_key = normalize_win_path_key(cleaned_cwd);
    if target_key.is_empty() {
        return None;
    }

    let db_path = codex_dir.join("state_5.sqlite");
    if let Some(conn) = open_sqlite_readonly(&db_path) {
        let (table_exists, sqlite_projects) = load_codex_sqlite_projects(&conn);
        if table_exists {
            return sqlite_projects
                .into_iter()
                .find(|p| {
                    p.root_keys
                        .iter()
                        .any(|rk| target_key == *rk || target_key.starts_with(&format!("{rk}\\")))
                })
                .map(|p| p.id);
        }
    }

    let gs_path = codex_dir.join(".codex-global-state.json");
    let raw_gs = fs::read_to_string(&gs_path).ok()?;
    let gs = serde_json::from_str::<serde_json::Value>(&raw_gs).ok()?;
    parse_codex_json_projects(&gs)
        .into_iter()
        .find(|p| {
            p.root_keys
                .iter()
                .any(|rk| target_key == *rk || target_key.starts_with(&format!("{rk}\\")))
        })
        .map(|p| p.id)
}

/// Codex Desktop manages workspaces exclusively through its own Electron main process and
/// `state_5.sqlite` (`projects`/`project_roots`); external writes either get ignored or crash
/// Codex Desktop on startup (see `docs/CODEX_INTEGRATION_BOUNDARY.md`).
pub fn register_codex_workspace(_workspace_path: &str) -> Result<String, String> {
    Err("Codex 工作区由 Codex 客户端托管，请在 Codex 客户端中添加或管理工作区".to_string())
}

/// Associates a newly created Codex thread with its existing Codex Desktop workspace project in
/// `.codex-global-state.json` (`thread-project-assignments`), using the real `project_id` read
/// strictly read-only from `state_5.sqlite` without creating phantom `atp-*` workspaces.
pub fn sync_codex_thread_to_global_state(thread_id: &str, cwd: &str) {
    let tid = thread_id.trim();
    let cleaned_cwd = clean_windows_path(cwd);
    if tid.is_empty() || cleaned_cwd.is_empty() {
        return;
    }
    let Some(codex_dir) = resolve_codex_home() else {
        return;
    };
    let Some(pid) = find_existing_codex_project_id(&codex_dir, &cleaned_cwd) else {
        log::info!(
            "[CODEX-WRITE-DIAG] skip thread-project-assignments for thread_id={tid}: no existing Codex project matches cwd={cleaned_cwd}"
        );
        return;
    };
    let gs_path = codex_dir.join(".codex-global-state.json");
    let mut gs: serde_json::Value = fs::read_to_string(&gs_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(|v: &serde_json::Value| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));

    if let Some(root_obj) = gs.as_object_mut() {
        let assigns = root_obj
            .entry("thread-project-assignments".to_string())
            .or_insert_with(|| serde_json::json!({}));
        if let Some(map) = assigns.as_object_mut() {
            map.insert(
                tid.to_string(),
                serde_json::json!({ "projectId": pid }),
            );
        }
        if let Some(pless) = root_obj
            .get_mut("projectless-thread-ids")
            .and_then(|v| v.as_array_mut())
        {
            pless.retain(|v| v.as_str() != Some(tid));
        }
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&gs) {
        let tmp_path = codex_dir.join(".codex-global-state.json.atp.tmp");
        if fs::write(&tmp_path, serialized).is_ok() {
            let _ =
                fs::rename(&tmp_path, &gs_path).or_else(|_| fs::copy(&tmp_path, &gs_path).map(|_| ()));
            let _ = fs::remove_file(&tmp_path);
            log::info!(
                "[CODEX-WRITE-DIAG] synced thread_id={tid} -> projectId={pid} cwd={cleaned_cwd} gs_path={}",
                gs_path.display()
            );
        }
    }
}

pub(super) fn extract_claude_content_text(content: &serde_json::Value) -> String {
    if let Some(s) = content.as_str() {
        return s.trim().to_string();
    }
    let Some(arr) = content.as_array() else {
        return String::new();
    };
    let mut parts: Vec<String> = Vec::new();
    for item in arr {
        if item.get("type").and_then(|t| t.as_str()) != Some("text") {
            continue;
        }
        if let Some(txt) = item.get("text").and_then(|t| t.as_str()) {
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
    }
    parts.join("\n")
}

pub(super) fn is_claude_internal_user_text(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || t.starts_with("<local-command-")
        || t.starts_with("<command-name>")
        || t.starts_with("<command-message>")
        || t.starts_with("<system-reminder>")
}

pub(super) fn file_mtime_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn decode_claude_project_dir_fallback(dir_name: &str) -> String {
    // e.g. "D--AI-Ollama-Claude" -> "D:\AI-Ollama-Claude" (fallback only if jsonl lacks cwd)
    let bytes = dir_name.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b'-'
        && bytes[2] == b'-'
    {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        let rest = &dir_name[3..];
        return format!(r"{drive}:\{rest}");
    }
    dir_name.to_string()
}

pub(super) fn inspect_claude_session_file(path: &Path, fallback_cwd: &str) -> Option<ExternalConversation> {
    let stem = path.file_stem()?.to_string_lossy().to_string();
    if stem.is_empty() || stem.starts_with("agent-") {
        return None;
    }

    let file = fs::File::open(path).ok()?;
    let reader = BufReader::new(file);

    let mut session_id = stem.clone();
    let mut cwd = String::new();
    let mut custom_title = String::new();
    let mut summary_title = String::new();
    let mut first_user_text = String::new();

    // Read up to 240 lines to extract metadata quickly without blocking on giant transcripts
    for (idx, line) in reader.lines().map_while(Result::ok).enumerate() {
        if idx >= 240 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true) {
            continue;
        }
        if cwd.is_empty() {
            if let Some(c) = v.get("cwd").and_then(|s| s.as_str()) {
                if !c.trim().is_empty() {
                    cwd = clean_windows_path(c);
                }
            }
        }
        if let Some(sid) = v.get("sessionId").and_then(|s| s.as_str()) {
            if !sid.trim().is_empty() {
                session_id = sid.trim().to_string();
            }
        }
        let kind = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
        match kind {
            "custom-title" => {
                if let Some(t) = v.get("customTitle").and_then(|s| s.as_str()) {
                    if !t.trim().is_empty() {
                        custom_title = t.trim().to_string();
                    }
                }
            }
            "summary" => {
                if summary_title.is_empty() {
                    if let Some(s) = v.get("summary").and_then(|s| s.as_str()) {
                        if !s.trim().is_empty() {
                            summary_title = s.trim().to_string();
                        }
                    }
                }
            }
            "user" if first_user_text.is_empty() => {
                if v.get("isMeta").and_then(|b| b.as_bool()) == Some(true) {
                    continue;
                }
                if let Some(content) = v.get("message").and_then(|m| m.get("content")) {
                    let txt = extract_claude_content_text(content);
                    if !is_claude_internal_user_text(&txt) {
                        first_user_text = txt;
                    }
                }
            }
            _ => {}
        }
    }

    if first_user_text.is_empty() && custom_title.is_empty() && summary_title.is_empty() {
        return None;
    }

    let final_cwd = if cwd.is_empty() {
        fallback_cwd.to_string()
    } else {
        cwd
    };
    let display_title = if !custom_title.is_empty() {
        sanitize_title(&custom_title, "Claude 会话")
    } else if !summary_title.is_empty() {
        sanitize_title(&summary_title, "Claude 会话")
    } else {
        sanitize_title(&first_user_text, "Claude 会话")
    };

    Some(ExternalConversation {
        id: session_id,
        title: display_title,
        updated_at: file_mtime_ms(path),
        source: "claude_code".to_string(),
        cwd: final_cwd,
        rollout_path: Some(path.to_string_lossy().to_string()),
        empty: false,
    })
}

/// Deletes a Claude Code conversation transcript `<session_id>.jsonl` (and optional `<session_id>/` dir)
/// from `~/.claude/projects/*`.
pub fn delete_claude_code_session(session_id: &str) -> Result<(), String> {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" || sid.contains('/') || sid.contains('\\') || sid.contains("..") {
        return Err("无效的 Claude Code 会话 ID".to_string());
    }
    let claude_dir = resolve_claude_home()
        .ok_or_else(|| "无法定位 Claude Code 配置目录".to_string())?;
    let projects_root = claude_dir.join("projects");
    let entries = fs::read_dir(&projects_root)
        .map_err(|e| format!("无法读取 Claude Code projects 目录: {e}"))?;
    let mut removed = false;
    for proj in entries.flatten() {
        let proj_path = proj.path();
        if !proj_path.is_dir() {
            continue;
        }
        let jsonl = proj_path.join(format!("{sid}.jsonl"));
        if jsonl.is_file() {
            fs::remove_file(&jsonl).map_err(|e| format!("删除对话文件失败: {e}"))?;
            removed = true;
        }
        let sub_dir = proj_path.join(sid);
        if sub_dir.is_dir() {
            let _ = fs::remove_dir_all(&sub_dir);
        }
    }
    if removed {
        Ok(())
    } else {
        Err("未找到对应的 Claude Code 对话文件".to_string())
    }
}

pub fn load_claude_code_catalog() -> ExternalHarnessCatalog {
    let exe = resolve_claude_exe();
    let Some(claude_dir) = resolve_claude_home() else {
        return merge_custom_workspaces(
            "claude_code",
            ExternalHarnessCatalog {
                harness: "claude_code".to_string(),
                available: exe.is_some(),
                exe_path: exe.map(|p| p.to_string_lossy().to_string()),
                groups: Vec::new(),
                error: Some("无法定位 Claude Code 配置目录".to_string()),
            },
        );
    };

    let projects_root = claude_dir.join("projects");
    let mut by_cwd: BTreeMap<String, Vec<ExternalConversation>> = BTreeMap::new();

    if let Ok(proj_dirs) = fs::read_dir(&projects_root) {
        let mut session_files: Vec<(i64, PathBuf, String)> = Vec::new();
        for proj in proj_dirs.flatten() {
            let proj_path = proj.path();
            if !proj_path.is_dir() {
                continue;
            }
            let dir_name = proj.file_name().to_string_lossy().to_string();
            let dir_lower = dir_name.to_ascii_lowercase();
            // Skip ephemeral OS temp scratch directories (e.g. AppData\Local\Temp\...)
            if dir_lower.contains("appdata-local-temp-") || dir_lower.contains("windows-temp-") {
                continue;
            }
            let fallback_cwd = decode_claude_project_dir_fallback(&dir_name);
            let Ok(files) = fs::read_dir(&proj_path) else {
                continue;
            };
            for f in files.flatten() {
                let fp = f.path();
                if !fp.is_file() {
                    continue;
                }
                if fp.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                session_files.push((file_mtime_ms(&fp), fp, fallback_cwd.clone()));
            }
        }

        // Only inspect the most recent 160 sessions for snappy popup open
        session_files.sort_by_key(|(ts, _, _)| std::cmp::Reverse(*ts));
        session_files.truncate(160);

        for (_, fp, fallback_cwd) in session_files {
            if let Some(conv) = inspect_claude_session_file(&fp, &fallback_cwd) {
                let key = if conv.cwd.is_empty() {
                    claude_dir.to_string_lossy().to_string()
                } else {
                    conv.cwd.clone()
                };
                by_cwd.entry(key).or_default().push(conv);
            }
        }
    }

    let mut groups: Vec<ExternalWorkspaceGroup> = by_cwd
        .into_iter()
        .map(|(path, mut convs)| {
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            ExternalWorkspaceGroup {
                workspace_id: path.clone(),
                label: basename_of_path(&path),
                path,
                convs,
            }
        })
        .collect();

    groups.sort_by(|a, b| {
        let a_ts = a.convs.first().map(|c| c.updated_at).unwrap_or(0);
        let b_ts = b.convs.first().map(|c| c.updated_at).unwrap_or(0);
        b_ts.cmp(&a_ts)
    });

    merge_custom_workspaces(
        "claude_code",
        ExternalHarnessCatalog {
            harness: "claude_code".to_string(),
            available: exe.is_some(),
            exe_path: exe.map(|p| p.to_string_lossy().to_string()),
            groups,
            error: None,
        },
    )
}

#[cfg(test)]
mod codex_workspace_tests {
    use super::*;

    #[test]
    fn sqlite_projects_table_overrides_stale_json_local_projects() {
        let conn = Connection::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT, metadata TEXT, position INTEGER);
             CREATE TABLE project_roots (project_id TEXT, path TEXT, position INTEGER);
             INSERT INTO projects VALUES ('proj-active', 'ActiveWorkspace', '{}', 0);
             INSERT INTO project_roots VALUES ('proj-active', 'C:\\Work\\ActiveWorkspace', 0);",
        )
        .expect("seed sqlite");

        let (exists, projects) = load_codex_sqlite_projects(&conn);
        assert!(exists);
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, "proj-active");
        assert_eq!(projects[0].name, "ActiveWorkspace");
        assert_eq!(projects[0].root_paths, vec!["C:\\Work\\ActiveWorkspace"]);
    }

    #[test]
    fn missing_sqlite_projects_table_signals_json_fallback_cleanly() {
        let conn = Connection::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY);")
            .expect("seed legacy sqlite");

        let (exists, projects) = load_codex_sqlite_projects(&conn);
        assert!(!exists);
        assert!(projects.is_empty());

        let stale_json = serde_json::json!({
            "project-order": ["p1"],
            "local-projects": {
                "p1": { "name": "LegacyWs", "rootPaths": ["D:\\LegacyWs"] }
            }
        });
        let fallback = parse_codex_json_projects(&stale_json);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].name, "LegacyWs");
    }

    #[test]
    fn decodes_antigravity_file_uri_and_filters_sidecar_projects() {
        assert_eq!(
            decode_file_uri_to_windows_path("file:///d%3A/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar"),
            r"d:\Agent-Studio\Antigravity-Workspace\Deepseek Bar"
        );
        let tmp = std::env::temp_dir().join(format!("atp-ag-proj-test-{}", std::process::id()));
        let proj_dir = tmp.join("config").join("projects");
        let _ = fs::create_dir_all(&proj_dir);
        let _ = fs::write(
            proj_dir.join("p-real.json"),
            r#"{"id":"p-real","name":"Deepseek Bar","projectResources":{"resources":[{"folderUri":"file:///d%3A/Agent-Studio/Deepseek%20Bar"}]}}"#,
        );
        let _ = fs::write(
            proj_dir.join("p-sidecar.json"),
            r#"{"id":"p-sidecar","name":"swarm/swarm_board","sidecar":{"sidecarId":"swarm/swarm_board"}}"#,
        );
        let (users, sidecars) = load_antigravity_project_defs(&tmp);
        assert!(sidecars.contains("p-sidecar"));
        assert!(!users.contains_key("p-sidecar"));
        let real = users.get("p-real").expect("user project must load");
        assert_eq!(real.0, "Deepseek Bar");
        assert_eq!(real.1, r"d:\Agent-Studio\Deepseek Bar");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn antigravity_catalog_not_starved_by_empty_cli_zero_timestamp_or_subagent_rows() {
        let tmp = std::env::temp_dir().join(format!(
            "atp-ag-cat-starve-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let proj_dir = tmp.join("config").join("projects");
        let ag_dir = tmp.join("antigravity");
        let ann_dir = ag_dir.join("annotations");
        fs::create_dir_all(&proj_dir).expect("create projects dir");
        fs::create_dir_all(&ann_dir).expect("create annotations dir");

        fs::write(
            proj_dir.join("p-real.json"),
            r#"{"id":"p-real","name":"Deepseek Bar","projectResources":{"resources":[{"folderUri":"file:///d%3A/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar"}]}}"#,
        )
        .expect("write project json");
        fs::write(ann_dir.join("conv-archived.pbtxt"), "archived: true\n")
            .expect("write archived annotation");

        let db_path = ag_dir.join("conversation_summaries.db");
        let conn = Connection::open(&db_path).expect("create sqlite db");
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                last_modified_time TEXT,
                workspace_uris TEXT,
                source TEXT,
                project_id TEXT,
                parent_conversation_id TEXT,
                step_count INTEGER,
                killed INTEGER
            );",
        )
        .expect("create table");

        for i in 0..270 {
            conn.execute(
                "INSERT INTO conversation_summaries VALUES (?1, '', '', '0001-01-01 00:00:00+00:00', '', 'CORTEX_TRAJECTORY_SOURCE_CLI', 'default-cli-project', '', 0, 0)",
                [format!("cli-probe-{i:03}")],
            )
            .expect("insert cli probe");
        }
        for i in 0..120 {
            conn.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Subagent Worker', '', '2026-12-07 18:00:00+00:00', '', '', 'p-real', 'conv-real-1', 12, 0)",
                [format!("subagent-{i:03}")],
            )
            .expect("insert subagent");
        }
        conn.execute_batch(
            "INSERT INTO conversation_summaries VALUES
             ('conv-archived', 'Old Archived', '', '2026-12-06 02:20:43+00:00', '', '', 'p-real', '', 787, 0),
             ('conv-real-1', 'Debug V0.13.0 Issue', '', '2026-12-07 16:54:30+00:00', '[\"file:///d%3A/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar\"]', '', 'p-real', '', 4563, 0),
             ('conv-draft-1', '', '', '0001-01-01 00:00:00+00:00', '', '', 'p-real', '', 0, 0);",
        )
        .expect("insert target rows");
        drop(conn);

        let groups = load_antigravity_catalog_groups_from_dir(&tmp, vec![]);
        let _ = fs::remove_dir_all(&tmp);

        let p_real = groups
            .iter()
            .find(|g| g.workspace_id == "p-real")
            .expect("p-real workspace group must exist");
        let conv_ids: Vec<&str> = p_real.convs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(conv_ids, vec!["conv-real-1", "conv-draft-1"]);
        assert!(
            !groups
                .iter()
                .any(|g| g.workspace_id == "default-cli-project"),
            "empty CLI probes must not create default-cli-project"
        );
    }
}
