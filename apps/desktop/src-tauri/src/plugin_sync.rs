use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const EMBEDDED_FILES: &[(&str, &str)] = &[
    (
        "package.json",
        include_str!("../../../../packages/anything-to-prompt/package.json"),
    ),
    (
        "cordis.patch.yml",
        include_str!("../../../../packages/anything-to-prompt/cordis.patch.yml"),
    ),
    (
        "icon.svg",
        include_str!("../../../../packages/anything-to-prompt/icon.svg"),
    ),
    (
        "LICENSE",
        include_str!("../../../../packages/anything-to-prompt/LICENSE"),
    ),
    (
        "lib/index.js",
        include_str!("../../../../packages/anything-to-prompt/lib/index.js"),
    ),
    (
        "lib/client.js",
        include_str!("../../../../packages/anything-to-prompt/lib/client.js"),
    ),
    (
        "locale/zh.json",
        include_str!("../../../../packages/anything-to-prompt/locale/zh.json"),
    ),
    (
        "locale/en.json",
        include_str!("../../../../packages/anything-to-prompt/locale/en.json"),
    ),
    (
        "docs/DETAIL.zh.md",
        include_str!("../../../../packages/anything-to-prompt/docs/DETAIL.zh.md"),
    ),
    (
        "docs/DETAIL.en.md",
        include_str!("../../../../packages/anything-to-prompt/docs/DETAIL.en.md"),
    ),
    (
        "docs/preview.svg",
        include_str!("../../../../packages/anything-to-prompt/docs/preview.svg"),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginSyncResult {
    NoDshProfile,
    UpToDate,
    InstalledOrUpdated,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches('v').split('-').next()?;
    let mut parts = clean.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn should_skip_downgrade(existing_ver: Option<&str>, current_ver: &str) -> bool {
    match (
        existing_ver.and_then(parse_semver_tuple),
        parse_semver_tuple(current_ver),
    ) {
        (Some(existing), Some(current)) => existing > current,
        _ => false,
    }
}

/// Returns `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt` (if available).
pub fn standalone_dsh_bundle_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| {
        d.join("AnythingToPrompt")
            .join("dsh-bundles")
            .join("anything-to-prompt")
    })
}

/// Stages the `@local/anything-to-prompt` DSH companion bundle into the standalone staging
/// directory `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt\`.
/// Strictly never modifies `~/.dsh/profiles/web/` (`package.json`, `cordis.patch.yml`, or junctions).
pub fn ensure_dsh_plugin_synced() -> PluginSyncResult {
    let Some(bundle_dir) = standalone_dsh_bundle_dir() else {
        return PluginSyncResult::NoDshProfile;
    };
    stage_dsh_plugin_bundle_to(&bundle_dir, env!("CARGO_PKG_VERSION"))
}

pub fn stage_dsh_plugin_bundle_to(bundle_dir: &Path, current_ver: &str) -> PluginSyncResult {
    let version_stamp_path = bundle_dir.join(".atp-version");
    let existing_ver = fs::read_to_string(&version_stamp_path).ok();
    if should_skip_downgrade(existing_ver.as_deref(), current_ver)
        && bundle_dir.join("lib").join("client.js").is_file()
    {
        log::info!(
            "Skipping DSH bundle downgrade (staged {} > current {})",
            existing_ver.as_deref().unwrap_or("").trim(),
            current_ver
        );
        return PluginSyncResult::UpToDate;
    }

    let mut changed = false;
    for (rel, content) in EMBEDDED_FILES {
        let dest = bundle_dir.join(rel);
        match crate::harness_sync::write_if_changed(&dest, content) {
            Ok(true) => changed = true,
            Ok(false) => {}
            Err(e) => {
                log::warn!(
                    "[DSH-BUNDLE] Failed writing {}: {e}",
                    dest.display()
                );
            }
        }
    }

    if existing_ver.as_deref().map(str::trim) != Some(current_ver) {
        if let Err(e) = crate::harness_sync::write_if_changed(&version_stamp_path, current_ver) {
            log::warn!(
                "[DSH-BUNDLE] Failed writing version stamp {}: {e}",
                version_stamp_path.display()
            );
        }
    }

    if changed {
        log::info!(
            "Staged standalone @local/anything-to-prompt bundle at {}",
            bundle_dir.display()
        );
        PluginSyncResult::InstalledOrUpdated
    } else {
        PluginSyncResult::UpToDate
    }
}

/// Validates package.json cleanly in tests without mutating user DSH profiles.
#[allow(dead_code)]
fn embedded_package_json_valid() -> bool {
    EMBEDDED_FILES
        .iter()
        .find(|(k, _)| *k == "package.json")
        .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_dsh_plugin_bundle_writes_all_files_idempotently_and_honors_downgrade_guard() {
        let tmp = std::env::temp_dir().join(format!(
            "atp-plugin-bundle-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        assert!(embedded_package_json_valid());
        assert_eq!(
            stage_dsh_plugin_bundle_to(&tmp, "0.15.0"),
            PluginSyncResult::InstalledOrUpdated
        );
        assert!(tmp.join("package.json").is_file());
        assert!(tmp.join("cordis.patch.yml").is_file());
        assert!(tmp.join("lib").join("index.js").is_file());
        assert!(tmp.join("lib").join("client.js").is_file());
        assert!(tmp.join("docs").join("DETAIL.en.md").is_file());
        assert!(tmp.join("docs").join("DETAIL.zh.md").is_file());
        assert!(tmp.join("docs").join("preview.svg").is_file());
        let client_js = fs::read_to_string(tmp.join("lib").join("client.js")).unwrap();
        assert!(client_js.contains("uiWorkspace"));

        // Second pass with same version -> UpToDate
        assert_eq!(
            stage_dsh_plugin_bundle_to(&tmp, "0.15.0"),
            PluginSyncResult::UpToDate
        );

        // Downgrade attempt -> blocked and existing files preserved
        assert_eq!(
            stage_dsh_plugin_bundle_to(&tmp, "0.14.0"),
            PluginSyncResult::UpToDate
        );
        assert_eq!(
            fs::read_to_string(tmp.join(".atp-version")).unwrap().trim(),
            "0.15.0"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn downgrade_guard_blocks_older_binary_from_overwriting_newer_plugin() {
        assert!(should_skip_downgrade(Some("0.15.1"), "0.14.2"));
        assert!(should_skip_downgrade(Some("0.15.1\n"), "0.15.0"));
        assert!(!should_skip_downgrade(Some("0.15.0"), "0.15.1"));
        assert!(!should_skip_downgrade(Some("0.15.1"), "0.15.1"));
        assert!(!should_skip_downgrade(None, "0.15.1"));
    }
}
