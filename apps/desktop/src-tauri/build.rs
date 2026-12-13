use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn resolve_embedded_pair(stage_dir: Option<&Path>, base_name: &str) -> Option<(PathBuf, String)> {
    let dir = stage_dir?;
    let gz_path = dir.join(format!("{base_name}.gz"));
    let sha_path = dir.join(format!("{base_name}.sha256"));
    if !gz_path.is_file() || !sha_path.is_file() {
        panic!(
            "ATP_EMBED_RUNTIME_DIR is set ({}), but missing {} or {}",
            dir.display(),
            gz_path.display(),
            sha_path.display()
        );
    }
    println!("cargo:rerun-if-changed={}", gz_path.display());
    println!("cargo:rerun-if-changed={}", sha_path.display());
    let sha = fs::read_to_string(&sha_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", sha_path.display()))
        .trim()
        .to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        panic!(
            "invalid SHA-256 digest in {} (expected 64 hex chars, got {:?})",
            sha_path.display(),
            sha
        );
    }
    Some((gz_path, sha))
}

fn emit_embedded_runtime_manifest(out_dir: &Path) {
    println!("cargo:rerun-if-env-changed=ATP_EMBED_RUNTIME_DIR");
    let stage_dir = env::var_os("ATP_EMBED_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|v| {
            let p = PathBuf::from(&v);
            let canon = fs::canonicalize(&p).unwrap_or_else(|e| {
                panic!(
                    "ATP_EMBED_RUNTIME_DIR ({}) could not be resolved: {e}",
                    p.display()
                )
            });
            println!("cargo:rerun-if-changed={}", canon.display());
            canon
        });

    let mut code = String::new();
    for (const_prefix, file_name) in [
        ("EMBEDDED_CODEX_BRIDGE", "atp-codex-bridge.exe"),
        ("EMBEDDED_GOZD", "gozd.exe"),
    ] {
        if let Some((gz_path, sha)) = resolve_embedded_pair(stage_dir.as_deref(), file_name) {
            let gz_str = gz_path.to_string_lossy();
            code.push_str(&format!(
                "pub const {const_prefix}_GZ: &[u8] = include_bytes!({:?});\n",
                gz_str
            ));
            code.push_str(&format!(
                "pub const {const_prefix}_SHA256: &str = {:?};\n",
                sha
            ));
        } else {
            code.push_str(&format!("pub const {const_prefix}_GZ: &[u8] = &[];\n"));
            code.push_str(&format!("pub const {const_prefix}_SHA256: &str = \"\";\n"));
        }
    }

    fs::write(out_dir.join("embedded_runtime.rs"), code)
        .expect("failed to write embedded_runtime.rs");
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    emit_embedded_runtime_manifest(&out_dir);

    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "bar_report",
            "bar_set_hit_rects",
            "bar_focus_window",
            "bar_get_monitor_metrics",
            "bar_capture_desktop_backdrop",
            "bar_set_visibility_state",
            "overlay_compose_done",
            "harness_get_active",
            "harness_set_active",
            "harness_list_available",
            "harness_list_options",
            "harness_load_catalog",
        "quick_sessions",
        "quick_session_spell",
            "harness_load_messages",
            "build_turn_context_router",
            "harness_send_message",
            "harness_cancel_turn",
            "harness_respond_approval",
            "harness_session_state",
            "harness_session_running",
            "harness_sync_prefs",
            "harness_register_workspace",
            "harness_dispose_session",
            "app_get_settings",
            "app_update_settings",
            "app_settings_action",
            "app_pick_folder",
            "quick_search_query",
            "quick_search_status",
            "quick_search_build_capsule",
            "quick_search_open_path",
            "quick_search_refresh",
        ]),
    ))
    .expect("failed to run tauri-build");
}
