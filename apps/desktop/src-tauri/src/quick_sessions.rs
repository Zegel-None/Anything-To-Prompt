//! Bar-only local references. Never persist prompts, transcripts, paths to captures or credentials.
use crate::config::{atomic_replace_file, AppConfig};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Shortcut {
    harness: String,
    workspace: String,
    space: String,
    session: String,
    title: String,
    starred: bool,
    last_used: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unavailable: Option<String>,
}

fn exchange(dir: &Path, update: Option<Vec<Shortcut>>) -> Result<Vec<Shortcut>, String> {
    let path = dir.join("quick-sessions.json");
    let saving = update.is_some();
    let rows = match update {
        Some(rows) => rows,
        None => match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.to_string()),
        },
    };
    let mut keys = std::collections::HashSet::new();
    for row in &rows {
        if !matches!(
            row.harness.as_str(),
            "codex" | "claude" | "deepseek" | "antigravity"
        ) || row.session.trim().is_empty()
            || row.session == "__new__"
            || row.workspace.trim().is_empty()
            || !keys.insert((&row.harness, &row.workspace, &row.session))
        {
            return Err("无效或重复的快捷对话".into());
        }
    }
    if saving {
        let data = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
        if data.len() > 4 * 1024 * 1024 {
            return Err("快捷对话记录超过容量".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = std::fs::write(&tmp, data)
            .map_err(|e| e.to_string())
            .and_then(|_| atomic_replace_file(&tmp, &path).map_err(|e| e.to_string()));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result?;
    }
    Ok(rows)
}

#[tauri::command]
pub async fn quick_sessions(rows: Option<Vec<Shortcut>>) -> Result<Vec<Shortcut>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().map_err(|e| e.to_string())?;
        exchange(&AppConfig::local_data_dir(), rows)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn quick_session_spell(labels: Vec<String>) -> Result<Vec<(String, String)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        labels
            .iter()
            .map(|s| crate::search::build_pinyin_fields(s))
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_shortcuts_round_trip_and_reject_placeholders() {
        let dir = std::env::temp_dir().join(format!(
            "atp-shortcuts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(exchange(&dir, None).unwrap().is_empty());
        let row:Shortcut=serde_json::from_value(serde_json::json!({
            "harness":"codex","workspace":"w","space":"开发","session":"real","title":"ATP","starred":true,"lastUsed":42,"alias":"快捷"
        })).unwrap();
        let mut saved = exchange(&dir, Some(vec![row])).unwrap();
        assert_eq!(saved, exchange(&dir, None).unwrap());
        saved[0].session = "__new__".into();
        assert!(exchange(&dir, Some(saved)).is_err());
        assert_eq!(exchange(&dir, None).unwrap()[0].session, "real");
        exchange(&dir, Some(vec![])).unwrap();
        std::fs::remove_file(dir.join("quick-sessions.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
