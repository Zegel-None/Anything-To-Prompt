//! Persistent UI Pick Annotation Ledger (`annotations.json`) backing the MCP feedback loop (P1-4).
//!
//! Captures emitted `PickCapsulePayload` entries so connected Agents can inspect open picks via
//! `anything_to_prompt_list_annotations` and transition them (`open -> in_progress -> resolved`)
//! via `anything_to_prompt_resolve_annotation`.

use crate::config::AppConfig;
use crate::pick::redaction::redact_sensitive_text;
use crate::pick::types::PickCapsulePayload;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_RETAINED_ANNOTATIONS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStatus {
    #[default]
    Open,
    InProgress,
    Resolved,
    Dismissed,
}

impl AnnotationStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Some(Self::Open),
            "in_progress" | "in-progress" | "working" => Some(Self::InProgress),
            "resolved" | "done" | "closed" => Some(Self::Resolved),
            "dismissed" | "ignored" => Some(Self::Dismissed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationRecord {
    pub id: String,
    pub seq: usize,
    pub status: AnnotationStatus,
    pub app_name: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub prompt_text: String,
    #[serde(default)]
    pub image_paths: Vec<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
}

static LEDGER_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn ledger_mutex() -> &'static Mutex<()> {
    LEDGER_LOCK.get_or_init(|| Mutex::new(()))
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn default_ledger_path() -> PathBuf {
    AppConfig::local_data_dir().join("annotations.json")
}

fn load_records_unlocked(path: &Path) -> Vec<AnnotationRecord> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<AnnotationRecord>>(raw.trim_start_matches('\u{feff}'))
        .unwrap_or_default()
}

fn save_records_unlocked(path: &Path, records: &[AnnotationRecord]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let json = serde_json::to_string_pretty(records)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, json.as_bytes())?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn extract_seq_from_prompt(prompt: &str, fallback_seq: usize) -> usize {
    for prefix in ["[DSB-PICK #", "[DSB-PICK seq="] {
        if let Some(pos) = prompt.find(prefix) {
            let digits: String = prompt[pos + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(parsed) = digits.parse::<usize>() {
                if parsed > 0 {
                    return parsed;
                }
            }
        }
    }
    fallback_seq.max(1)
}

pub fn record_captured_annotation_at(path: &Path, payload: &PickCapsulePayload) {
    let Ok(_guard) = ledger_mutex().lock() else {
        return;
    };
    let mut records = load_records_unlocked(path);
    let now = now_epoch_ms();
    let rec_id = payload
        .id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ann-{now}-{}", records.len() + 1));
    let seq = extract_seq_from_prompt(&payload.prompt_text, records.len() + 1);
    let new_rec = AnnotationRecord {
        id: rec_id.clone(),
        seq,
        status: AnnotationStatus::Open,
        app_name: payload
            .app_name
            .clone()
            .unwrap_or_else(|| "Desktop".to_string()),
        title: redact_sensitive_text(&payload.title),
        summary: payload.summary.as_deref().map(redact_sensitive_text),
        prompt_text: redact_sensitive_text(&payload.prompt_text),
        image_paths: payload.image_paths.clone(),
        created_at_ms: now,
        updated_at_ms: now,
        resolution_note: None,
        resolved_by: None,
    };

    if let Some(existing) = records.iter_mut().find(|r| r.id == rec_id) {
        *existing = new_rec;
    } else {
        records.push(new_rec);
    }
    if records.len() > MAX_RETAINED_ANNOTATIONS {
        let drop_count = records.len() - MAX_RETAINED_ANNOTATIONS;
        records.drain(0..drop_count);
    }
    let _ = save_records_unlocked(path, &records);
}

pub fn record_captured_annotation(payload: &PickCapsulePayload) {
    record_captured_annotation_at(&default_ledger_path(), payload);
}

pub fn list_annotations_at(
    path: &Path,
    status_filter: Option<AnnotationStatus>,
    limit: usize,
) -> Vec<AnnotationRecord> {
    let Ok(_guard) = ledger_mutex().lock() else {
        return Vec::new();
    };
    let mut records = load_records_unlocked(path);
    if let Some(st) = status_filter {
        records.retain(|r| r.status == st);
    }
    // Newest first for Agent inspection ergonomics
    records.reverse();
    if limit > 0 && records.len() > limit {
        records.truncate(limit);
    }
    records
}

pub fn list_annotations(
    status_filter: Option<AnnotationStatus>,
    limit: usize,
) -> Vec<AnnotationRecord> {
    list_annotations_at(&default_ledger_path(), status_filter, limit)
}

pub fn update_annotation_status_at(
    path: &Path,
    id: &str,
    status: AnnotationStatus,
    note: Option<&str>,
    actor: Option<&str>,
) -> Option<AnnotationRecord> {
    let Ok(_guard) = ledger_mutex().lock() else {
        return None;
    };
    let target_id = id.trim();
    if target_id.is_empty() {
        return None;
    }
    let mut records = load_records_unlocked(path);
    let rec = records.iter_mut().find(|r| r.id == target_id)?;
    rec.status = status;
    rec.updated_at_ms = now_epoch_ms();
    if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
        rec.resolution_note = Some(redact_sensitive_text(n));
    }
    if let Some(a) = actor.map(str::trim).filter(|s| !s.is_empty()) {
        rec.resolved_by = Some(a.to_string());
    }
    let updated = rec.clone();
    let _ = save_records_unlocked(path, &records);
    Some(updated)
}

pub fn update_annotation_status(
    id: &str,
    status: AnnotationStatus,
    note: Option<&str>,
    actor: Option<&str>,
) -> Option<AnnotationRecord> {
    update_annotation_status_at(&default_ledger_path(), id, status, note, actor)
}

pub fn clear_annotations_at(path: &Path, only_resolved: bool) -> usize {
    let Ok(_guard) = ledger_mutex().lock() else {
        return 0;
    };
    let mut records = load_records_unlocked(path);
    let before = records.len();
    if only_resolved {
        records.retain(|r| !matches!(r.status, AnnotationStatus::Resolved | AnnotationStatus::Dismissed));
    } else {
        records.clear();
    }
    let removed = before.saturating_sub(records.len());
    let _ = save_records_unlocked(path, &records);
    removed
}

pub fn clear_annotations(only_resolved: bool) -> usize {
    clear_annotations_at(&default_ledger_path(), only_resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_ledger_records_filters_transitions_and_redacts_secrets() {
        let dir = std::env::temp_dir().join(format!("atp-ann-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("annotations.json");

        let p1 = PickCapsulePayload {
            id: Some("pick-1".into()),
            title: "① 保存按钮".into(),
            summary: Some("① 保存按钮".into()),
            app_name: Some("Chrome".into()),
            prompt_text: "[DSB-PICK #1] password=\"mySecretPass99\"\n[/DSB-PICK]".into(),
            ..Default::default()
        };
        let p2 = PickCapsulePayload {
            id: Some("pick-2".into()),
            title: "② 导出".into(),
            summary: Some("② 导出".into()),
            app_name: Some("Excel".into()),
            prompt_text: "[DSB-PICK #2] 正常区域\n[/DSB-PICK]".into(),
            ..Default::default()
        };

        record_captured_annotation_at(&path, &p1);
        record_captured_annotation_at(&path, &p2);

        let open_all = list_annotations_at(&path, Some(AnnotationStatus::Open), 20);
        assert_eq!(open_all.len(), 2);
        assert_eq!(open_all[0].id, "pick-2");
        assert!(!open_all[1].prompt_text.contains("mySecretPass99"));
        assert!(open_all[1].prompt_text.contains("password=\"[REDACTED]\""));

        let resolved = update_annotation_status_at(
            &path,
            "pick-1",
            AnnotationStatus::Resolved,
            Some("Updated CSS padding in Button.tsx"),
            Some("antigravity"),
        )
        .expect("record must resolve");
        assert_eq!(resolved.status, AnnotationStatus::Resolved);
        assert_eq!(resolved.resolved_by.as_deref(), Some("antigravity"));

        assert_eq!(
            list_annotations_at(&path, Some(AnnotationStatus::Open), 20).len(),
            1
        );
        assert_eq!(
            list_annotations_at(&path, Some(AnnotationStatus::Resolved), 20).len(),
            1
        );

        assert_eq!(clear_annotations_at(&path, true), 1);
        assert_eq!(list_annotations_at(&path, None, 20).len(), 1);
        assert_eq!(clear_annotations_at(&path, false), 1);
        assert!(list_annotations_at(&path, None, 20).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
