//! Non-destructive AI harness MCP/plugin configuration writers for Anything-to-Prompt Setup Wizard.
//!
//! Supported targets:
//! - **DeepSeek Harness (DSH)**: Generates a standalone, compliant configuration-only bundle
//!   (`@local/atp-ecosystem-mcp`) in an isolated directory (`%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\atp-ecosystem-mcp\`
//!   by default), optionally syncs companion skills into `<dsh_home>/skills/<name>` with backup,
//!   and NEVER touches `<dsh_home>/profiles/web/package.json` or `<dsh_home>/profiles/web/cordis.patch.yml`.
//! - **Antigravity**: Idempotently merges `mcpServers` in `<home>/.gemini/antigravity/mcp_config.json`.
//! - **Codex**: Idempotently merges `[mcp_servers.<server_name>]` in `<home>/.codex/config.toml`
//!   using `toml_edit::DocumentMut` to preserve 100% of existing comments and formatting.
//! - **Claude Code**: Safely validates `<home>/.claude/settings.json` (preserving permissions & hooks)
//!   and idempotently merges `mcpServers` in `<home>/.claude.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value as JsonValue};
use toml_edit::{Array as TomlArray, DocumentMut, InlineTable, Item as TomlItem, Table as TomlTable, Value as TomlValue};

use crate::backup::{has_utf8_bom, read_utf8_lossless, strip_utf8_bom, ConfigTransaction};
use crate::types::{HarnessId, HarnessRegOutcome, McpServerSpec};

/// Package name of the standalone DSH MCP configuration bundle.
pub const DSH_BUNDLE_PKG_NAME: &str = "@local/atp-ecosystem-mcp";

/// Directory basename of the standalone DSH MCP configuration bundle.
pub const DSH_BUNDLE_DIR_NAME: &str = "atp-ecosystem-mcp";

/// Canonical ecosystem MCP `serverName` identifiers supported by the Setup Wizard.
pub const SUPPORTED_ECOSYSTEM_MCP_SERVERS: &[&str] = &[
    "cua-driver",
    "excel-live",
    "word-live",
    "ppt-live",
    "wps-office",
    "solidworks",
    "autocad",
];

const ORIGINAL_BUNDLE_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="36" height="36" viewBox="0 0 36 36">
  <defs>
    <linearGradient id="atpHubGrad" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#0ea5e9"/>
      <stop offset="100%" stop-color="#2563eb"/>
    </linearGradient>
  </defs>
  <rect x="3" y="3" width="30" height="30" rx="8" fill="#0f172a"/>
  <circle cx="18" cy="18" r="5" fill="url(#atpHubGrad)"/>
  <circle cx="9.5" cy="10.5" r="2.5" fill="#38bdf8"/>
  <circle cx="26.5" cy="10.5" r="2.5" fill="#34d399"/>
  <circle cx="9.5" cy="25.5" r="2.5" fill="#fbbf24"/>
  <circle cx="26.5" cy="25.5" r="2.5" fill="#a78bfa"/>
  <path d="M11.6 12.2 14.4 14.8M24.4 12.2 21.6 14.8M11.6 23.8 14.4 21.2M24.4 23.8 21.6 21.2" stroke="#94a3b8" stroke-width="1.6" stroke-linecap="round"/>
</svg>
"##;

const ORIGINAL_BUNDLE_PREVIEW_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="300" viewBox="0 0 640 300">
  <rect width="640" height="300" rx="20" fill="#f8fafc"/>
  <rect x="36" y="68" width="176" height="164" rx="16" fill="#0f172a"/>
  <circle cx="124" cy="126" r="22" fill="#0ea5e9"/>
  <rect x="64" y="168" width="120" height="12" rx="6" fill="#e2e8f0"/>
  <rect x="80" y="190" width="88" height="10" rx="5" fill="#64748b"/>
  <path d="M228 134h148m-12-10 12 10-12 10" fill="none" stroke="#0284c7" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M376 168H228m12-10-12 10 12 10" fill="none" stroke="#64748b" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>
  <rect x="396" y="48" width="208" height="204" rx="16" fill="#ffffff" stroke="#cbd5e1" stroke-width="2"/>
  <rect x="418" y="72" width="164" height="32" rx="8" fill="#e0f2fe"/>
  <rect x="418" y="116" width="164" height="32" rx="8" fill="#dcfce7"/>
  <rect x="418" y="160" width="164" height="32" rx="8" fill="#fef3c7"/>
  <rect x="418" y="204" width="164" height="32" rx="8" fill="#ede9fe"/>
  <circle cx="436" cy="88" r="5" fill="#0284c7"/>
  <circle cx="436" cy="132" r="5" fill="#16a34a"/>
  <circle cx="436" cy="176" r="5" fill="#d97706"/>
  <circle cx="436" cy="220" r="5" fill="#7c3aed"/>
  <path d="M454 88h104M454 132h104M454 176h104M454 220h104" stroke="#475569" stroke-width="3" stroke-linecap="round"/>
</svg>
"##;

/// Injectable filesystem roots for all four AI harnesses.
///
/// Production code resolves OS user directories via [`HarnessTargetRoots::resolve_default`];
/// unit tests construct isolated sandboxes via [`HarnessTargetRoots::new`] so real user
/// configurations (`~/.dsh`, `~/.gemini`, `~/.codex`, `~/.claude`, `%LOCALAPPDATA%`) are never touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessTargetRoots {
    pub home_dir: PathBuf,
    pub dsh_home_dir: PathBuf,
    pub local_app_data_dir: PathBuf,
    pub dsh_bundle_dir_override: Option<PathBuf>,
}

impl HarnessTargetRoots {
    pub fn new(home_dir: PathBuf, dsh_home_dir: PathBuf, local_app_data_dir: PathBuf) -> Self {
        Self {
            home_dir,
            dsh_home_dir,
            local_app_data_dir,
            dsh_bundle_dir_override: None,
        }
    }

    pub fn with_dsh_bundle_dir_override(mut self, override_dir: PathBuf) -> Self {
        self.dsh_bundle_dir_override = Some(override_dir);
        self
    }

    /// Resolves standard OS directories for production execution.
    pub fn resolve_default() -> Result<Self> {
        let home_dir = dirs::home_dir().context("Unable to resolve user home directory")?;
        let dsh_home_dir = std::env::var_os("DSH_HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| home_dir.join(".dsh"));
        let local_app_data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| home_dir.join("AppData").join("Local"));

        Ok(Self {
            home_dir,
            dsh_home_dir,
            local_app_data_dir,
            dsh_bundle_dir_override: None,
        })
    }

    /// Standalone output directory for `@local/atp-ecosystem-mcp`
    /// (defaults to `<local_app_data>/AnythingToPrompt/dsh-bundles/atp-ecosystem-mcp`).
    pub fn dsh_bundle_dir(&self) -> PathBuf {
        self.dsh_bundle_dir_override.clone().unwrap_or_else(|| {
            self.local_app_data_dir
                .join("AnythingToPrompt")
                .join("dsh-bundles")
                .join(DSH_BUNDLE_DIR_NAME)
        })
    }

    /// Skills directory inside `$DSH_HOME` (`<dsh_home>/skills`).
    pub fn dsh_skills_dir(&self) -> PathBuf {
        self.dsh_home_dir.join("skills")
    }

    /// Antigravity MCP configuration file (`<home>/.gemini/antigravity/mcp_config.json`).
    pub fn antigravity_mcp_config_path(&self) -> PathBuf {
        self.home_dir
            .join(".gemini")
            .join("antigravity")
            .join("mcp_config.json")
    }

    /// Codex CLI configuration file (`<home>/.codex/config.toml`).
    pub fn codex_config_path(&self) -> PathBuf {
        self.home_dir.join(".codex").join("config.toml")
    }

    /// Claude Code user MCP configuration file (`<home>/.claude.json`).
    pub fn claude_mcp_config_path(&self) -> PathBuf {
        self.home_dir.join(".claude.json")
    }

    /// Claude Code settings file (`<home>/.claude/settings.json`).
    pub fn claude_settings_path(&self) -> PathBuf {
        self.home_dir.join(".claude").join("settings.json")
    }
}

/// Optional companion skill directory to sync into `<dsh_home>/skills/<name>` after backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshSkillSyncSpec {
    pub name: String,
    pub source_dir: PathBuf,
}

/// Options controlling optional DSH skill syncing and read-only CLI validation.
#[derive(Debug, Clone, Default)]
pub struct HarnessRegistrationOptions {
    pub dsh_skills: Vec<DshSkillSyncSpec>,
    pub run_dsh_cli_validation: bool,
}

/// Output of a read-only `dsh --profile web --patch <patch> --dump-config` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshCliDumpOutcome {
    pub exit_ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Result of static + optional read-only CLI validation for the generated DSH bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshReadOnlyValidation {
    pub static_valid: bool,
    pub cli_available: bool,
    pub cli_verified: bool,
    pub message: String,
}

/// Abstraction over invoking the read-only `dsh --dump-config` CLI so unit tests never spawn
/// processes against the host's real `~/.dsh`.
pub trait DshCliRunner {
    fn is_available(&self) -> bool;
    fn dump_config_with_patch(
        &self,
        patch_path: &Path,
        dsh_home_dir: Option<&Path>,
    ) -> Result<DshCliDumpOutcome>;
}

/// Production read-only DSH CLI runner (`dsh --profile web --patch <patch> --dump-config`).
/// Never runs `pnpm`, `dsh plugin`, or any command that writes to a profile directory.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDshCliRunner;

impl SystemDshCliRunner {
    fn resolve_dsh_program() -> Option<&'static str> {
        #[cfg(windows)]
        const CANDIDATES: &[&str] = &["dsh.cmd", "dsh"];
        #[cfg(not(windows))]
        const CANDIDATES: &[&str] = &["dsh"];

        for candidate in CANDIDATES {
            let mut cmd = Command::new(candidate);
            cmd.arg("--version");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            if let Ok(output) = cmd.output() {
                if output.status.success() {
                    return Some(*candidate);
                }
            }
        }
        None
    }
}

impl DshCliRunner for SystemDshCliRunner {
    fn is_available(&self) -> bool {
        Self::resolve_dsh_program().is_some()
    }

    fn dump_config_with_patch(
        &self,
        patch_path: &Path,
        dsh_home_dir: Option<&Path>,
    ) -> Result<DshCliDumpOutcome> {
        let program = Self::resolve_dsh_program()
            .context("dsh CLI is not installed or not found on PATH")?;
        let args = build_dsh_readonly_dump_args(patch_path);

        let mut cmd = Command::new(program);
        cmd.args(&args);
        if let Some(dsh_home) = dsh_home_dir {
            cmd.env("DSH_HOME", dsh_home);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output().with_context(|| {
            format!(
                "Failed to execute read-only DSH config validation: {program} {}",
                args.join(" ")
            )
        })?;

        Ok(DshCliDumpOutcome {
            exit_ok: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Builds the strictly read-only CLI argument list for validating a bundle `cordis.patch.yml`.
pub fn build_dsh_readonly_dump_args(patch_path: &Path) -> Vec<String> {
    vec![
        "--profile".to_string(),
        "web".to_string(),
        "--patch".to_string(),
        clean_display_path(patch_path),
        "--dump-config".to_string(),
    ]
}

/// Discovers companion DSH skill subdirectories inside a parent `skills/` directory
/// (for example `<wps-skills>/skills/{wps-office,wps-word,wps-excel,wps-ppt}`).
pub fn discover_dsh_skill_specs_from_dir(skills_parent_dir: &Path) -> Vec<DshSkillSyncSpec> {
    let Ok(entries) = fs::read_dir(skills_parent_dir) else {
        return Vec::new();
    };
    let mut specs = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().trim().to_string();
        if name.is_empty() || name.starts_with('.') || validate_safe_skill_name(&name).is_err() {
            continue;
        }
        specs.push(DshSkillSyncSpec {
            name,
            source_dir: entry.path(),
        });
    }
    specs.sort_by(|a, b| a.name.cmp(&b.name));
    specs
}

/// Stateful registration session allowing callers (such as `m6-bundle` implementing
/// `installer::HarnessRegistrar`) to stage all selected harnesses, roll back on demand via
/// `rollback()`, or finalize via `commit()`.
#[derive(Debug)]
pub struct StatefulHarnessSession {
    roots: HarnessTargetRoots,
    base_options: HarnessRegistrationOptions,
    pending_tx: Option<ConfigTransaction>,
}

impl StatefulHarnessSession {
    pub fn new(roots: HarnessTargetRoots, base_options: HarnessRegistrationOptions) -> Self {
        Self {
            roots,
            base_options,
            pending_tx: None,
        }
    }

    pub fn stage_harnesses(
        &mut self,
        selected_harnesses: &[HarnessId],
        servers: &[McpServerSpec],
        extra_skills_parent_dir: Option<&Path>,
    ) -> Result<Vec<HarnessRegOutcome>> {
        let normalized_servers = dedupe_and_validate_servers(servers)?;
        let mut opts = self.base_options.clone();
        if let Some(parent_dir) = extra_skills_parent_dir {
            for discovered in discover_dsh_skill_specs_from_dir(parent_dir) {
                if !opts.dsh_skills.iter().any(|s| s.name == discovered.name) {
                    opts.dsh_skills.push(discovered);
                }
            }
        }

        let mut ordered_harnesses = Vec::new();
        for &h in selected_harnesses {
            if !ordered_harnesses.contains(&h) {
                ordered_harnesses.push(h);
            }
        }

        let mut tx = self.pending_tx.take().unwrap_or_default();
        let mut outcomes = Vec::with_capacity(ordered_harnesses.len());

        let res = (|| -> Result<()> {
            for harness in ordered_harnesses {
                let outcome = match harness {
                    HarnessId::Dsh => register_dsh_bundle(
                        &self.roots,
                        &normalized_servers,
                        &opts,
                        &mut tx,
                    )?,
                    HarnessId::Antigravity => {
                        register_antigravity_mcp(&self.roots, &normalized_servers, &mut tx)?
                    }
                    HarnessId::Codex => {
                        register_codex_mcp(&self.roots, &normalized_servers, &mut tx)?
                    }
                    HarnessId::ClaudeCode => {
                        register_claude_code_mcp(&self.roots, &normalized_servers, &mut tx)?
                    }
                };
                outcomes.push(outcome);
            }
            Ok(())
        })();

        if let Err(err) = res {
            let _ = tx.rollback();
            return Err(err);
        }

        self.pending_tx = Some(tx);
        Ok(outcomes)
    }

    pub fn rollback(&mut self) -> Result<()> {
        if let Some(mut tx) = self.pending_tx.take() {
            tx.rollback()?;
        }
        Ok(())
    }

    pub fn commit(&mut self) {
        if let Some(tx) = self.pending_tx.take() {
            tx.commit();
        }
    }
}

/// Filters a list of [`McpServerSpec`] down to the canonical ecosystem MCP servers
/// (`cua-driver`, `excel-live`, `word-live`, `ppt-live`, `wps-office`, `solidworks`, `autocad`).
pub fn filter_ecosystem_mcp_servers(servers: &[McpServerSpec]) -> Vec<McpServerSpec> {
    dedupe_and_validate_servers(servers)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| SUPPORTED_ECOSYSTEM_MCP_SERVERS.contains(&s.server_name.as_str()))
        .collect()
}

/// Registers MCP configurations across all `selected_harnesses` using default OS user roots.
pub fn register_selected_harnesses_default_roots(
    selected_harnesses: &[HarnessId],
    servers: &[McpServerSpec],
    options: &HarnessRegistrationOptions,
) -> Result<Vec<HarnessRegOutcome>> {
    let roots = HarnessTargetRoots::resolve_default()?;
    register_selected_harnesses(&roots, selected_harnesses, servers, options)
}

/// Registers MCP configurations across all `selected_harnesses` inside a single atomic
/// [`ConfigTransaction`].
///
/// If any target fails (e.g., corrupted JSON/TOML, invalid skill path, or write failure),
/// every previously staged file/directory in the batch is rolled back automatically.
pub fn register_selected_harnesses(
    roots: &HarnessTargetRoots,
    selected_harnesses: &[HarnessId],
    servers: &[McpServerSpec],
    options: &HarnessRegistrationOptions,
) -> Result<Vec<HarnessRegOutcome>> {
    register_selected_harnesses_with_cli(
        roots,
        selected_harnesses,
        servers,
        options,
        &SystemDshCliRunner,
    )
}

/// Transactional multi-harness registration with an injectable [`DshCliRunner`].
pub fn register_selected_harnesses_with_cli(
    roots: &HarnessTargetRoots,
    selected_harnesses: &[HarnessId],
    servers: &[McpServerSpec],
    options: &HarnessRegistrationOptions,
    dsh_runner: &dyn DshCliRunner,
) -> Result<Vec<HarnessRegOutcome>> {
    let normalized_servers = dedupe_and_validate_servers(servers)?;

    let mut ordered_harnesses = Vec::new();
    for &h in selected_harnesses {
        if !ordered_harnesses.contains(&h) {
            ordered_harnesses.push(h);
        }
    }

    let mut tx = ConfigTransaction::new();
    let mut outcomes = Vec::with_capacity(ordered_harnesses.len());

    let run_res = (|| -> Result<()> {
        for harness in ordered_harnesses {
            let outcome = match harness {
                HarnessId::Dsh => register_dsh_bundle_with_cli(
                    roots,
                    &normalized_servers,
                    options,
                    dsh_runner,
                    &mut tx,
                )?,
                HarnessId::Antigravity => {
                    register_antigravity_mcp(roots, &normalized_servers, &mut tx)?
                }
                HarnessId::Codex => register_codex_mcp(roots, &normalized_servers, &mut tx)?,
                HarnessId::ClaudeCode => {
                    register_claude_code_mcp(roots, &normalized_servers, &mut tx)?
                }
            };
            outcomes.push(outcome);
        }
        Ok(())
    })();

    if let Err(err) = run_res {
        let _ = tx.rollback();
        return Err(err);
    }

    tx.commit();
    Ok(outcomes)
}

/// Generates or updates the standalone DSH configuration-only bundle (`@local/atp-ecosystem-mcp`)
/// and optional `<dsh_home>/skills/<name>` directories within `tx`.
///
/// Strictly refuses to write anywhere inside `<dsh_home>/profiles` or `<dsh_home>` for the bundle.
pub fn register_dsh_bundle(
    roots: &HarnessTargetRoots,
    servers: &[McpServerSpec],
    options: &HarnessRegistrationOptions,
    tx: &mut ConfigTransaction,
) -> Result<HarnessRegOutcome> {
    register_dsh_bundle_with_cli(roots, servers, options, &SystemDshCliRunner, tx)
}

/// Generates or updates the standalone DSH bundle with an injectable [`DshCliRunner`].
pub fn register_dsh_bundle_with_cli(
    roots: &HarnessTargetRoots,
    servers: &[McpServerSpec],
    options: &HarnessRegistrationOptions,
    dsh_runner: &dyn DshCliRunner,
    tx: &mut ConfigTransaction,
) -> Result<HarnessRegOutcome> {
    let normalized_servers = dedupe_and_validate_servers(servers)?;
    let bundle_dir = roots.dsh_bundle_dir();
    ensure_safe_dsh_bundle_dir(&bundle_dir, &roots.dsh_home_dir)?;

    let pkg_json_content = build_dsh_bundle_package_json()?;
    let cordis_patch_content = build_dsh_cordis_patch_yml(&normalized_servers)?;
    let locale_zh_content = build_dsh_locale_zh_json()?;
    let locale_en_content = build_dsh_locale_en_json()?;
    let detail_md_content = build_dsh_detail_md(&bundle_dir, &normalized_servers);

    let patch_path = bundle_dir.join("cordis.patch.yml");
    let pkg_path = bundle_dir.join("package.json");
    let locale_zh_cn_path = bundle_dir.join("locale").join("zh-CN.json");
    let locale_zh_path = bundle_dir.join("locale").join("zh.json");
    let locale_en_path = bundle_dir.join("locale").join("en.json");
    let icon_path = bundle_dir.join("icon.svg");
    let detail_path = bundle_dir.join("docs").join("DETAIL.md");
    let preview_path = bundle_dir.join("docs").join("preview.svg");

    let pkg_out = tx.write_json_validated(&pkg_path, &pkg_json_content)?;
    let patch_out = tx.write_utf8_if_changed(&patch_path, &cordis_patch_content)?;
    tx.write_json_validated(&locale_zh_cn_path, &locale_zh_content)?;
    tx.write_json_validated(&locale_zh_path, &locale_zh_content)?;
    tx.write_json_validated(&locale_en_path, &locale_en_content)?;
    tx.write_utf8_if_changed(&icon_path, ORIGINAL_BUNDLE_ICON_SVG)?;
    tx.write_utf8_if_changed(&detail_path, &detail_md_content)?;
    tx.write_utf8_if_changed(&preview_path, ORIGINAL_BUNDLE_PREVIEW_SVG)?;

    let mut warnings = Vec::new();
    let mut first_backup = patch_out
        .backup_path
        .or(pkg_out.backup_path)
        .map(|p| clean_display_path(&p));

    // Sync optional companion skills strictly under `<dsh_home>/skills/<name>` after backup.
    if !options.dsh_skills.is_empty() {
        let skills_root = roots.dsh_skills_dir();
        for skill in &options.dsh_skills {
            let safe_name = validate_safe_skill_name(&skill.name)?;
            if !skill.source_dir.is_dir() {
                warnings.push(format!(
                    "Skipped missing DSH skill source directory for '{safe_name}': {}",
                    skill.source_dir.display()
                ));
                continue;
            }
            let dst_skill_dir = skills_root.join(safe_name);
            let skill_out = tx.sync_dir_with_backup(&skill.source_dir, &dst_skill_dir)?;
            if first_backup.is_none() {
                first_backup = skill_out.backup_path.map(|p| clean_display_path(&p));
            }
        }
    }

    let abs_bundle_dir = resolve_clean_absolute_path(&bundle_dir)?;
    let validation = validate_dsh_bundle_with_runner(
        &abs_bundle_dir,
        Some(&roots.dsh_home_dir),
        options.run_dsh_cli_validation,
        dsh_runner,
    )?;
    if options.run_dsh_cli_validation && !validation.cli_available {
        warnings.push(validation.message);
    }

    let abs_bundle_str = clean_display_path(&abs_bundle_dir);
    let abs_patch_str = clean_display_path(&abs_bundle_dir.join("cordis.patch.yml"));

    let message = format!(
        "Generated DSH MCP bundle {} ({} server(s)) at {}. Install via DSH GUI 'Plugins -> Add plugin' or plugin_manager(action=\"install_bundle\", target=\"{}\").",
        DSH_BUNDLE_PKG_NAME,
        normalized_servers.len(),
        abs_bundle_str,
        abs_bundle_str
    );

    Ok(HarnessRegOutcome {
        harness: HarnessId::Dsh,
        applied: true,
        backup_path: first_backup,
        target_path: abs_patch_str,
        bundle_path: Some(abs_bundle_str),
        message,
        warnings,
    })
}

/// Validates the static structure of a generated DSH bundle and optionally invokes read-only
/// `dsh --profile web --patch <bundle>/cordis.patch.yml --dump-config`.
pub fn validate_dsh_bundle_readonly(
    bundle_dir: &Path,
    dsh_home_dir: Option<&Path>,
    run_cli_dump_config: bool,
) -> Result<DshReadOnlyValidation> {
    validate_dsh_bundle_with_runner(
        bundle_dir,
        dsh_home_dir,
        run_cli_dump_config,
        &SystemDshCliRunner,
    )
}

/// Validates a generated DSH bundle using an injectable [`DshCliRunner`].
pub fn validate_dsh_bundle_with_runner(
    bundle_dir: &Path,
    dsh_home_dir: Option<&Path>,
    run_cli_dump_config: bool,
    runner: &dyn DshCliRunner,
) -> Result<DshReadOnlyValidation> {
    let required_rel_files = [
        "package.json",
        "cordis.patch.yml",
        "locale/zh-CN.json",
        "locale/en.json",
        "icon.svg",
        "docs/DETAIL.md",
        "docs/preview.svg",
    ];

    for rel in required_rel_files {
        let full = bundle_dir.join(rel);
        if !full.is_file() {
            bail!(
                "DSH bundle static check failed: missing required file {}",
                full.display()
            );
        }
        let raw = fs::read(&full)?;
        if has_utf8_bom(&raw) {
            bail!(
                "DSH bundle static check failed: UTF-8 BOM detected in {}",
                full.display()
            );
        }
        std::str::from_utf8(&raw).with_context(|| {
            format!(
                "DSH bundle static check failed: invalid UTF-8 in {}",
                full.display()
            )
        })?;
    }

    let pkg_raw = fs::read_to_string(bundle_dir.join("package.json"))?;
    let pkg_val: JsonValue = serde_json::from_str(&pkg_raw)
        .context("Invalid JSON in DSH bundle package.json")?;
    if pkg_val.get("name").and_then(JsonValue::as_str) != Some(DSH_BUNDLE_PKG_NAME) {
        bail!("DSH bundle package.json has unexpected name");
    }
    if pkg_val
        .pointer("/dsh/bundle/patch")
        .and_then(JsonValue::as_str)
        != Some("./cordis.patch.yml")
    {
        bail!("DSH bundle package.json missing dsh.bundle.patch = './cordis.patch.yml'");
    }

    for loc in ["locale/zh-CN.json", "locale/en.json"] {
        let loc_raw = fs::read_to_string(bundle_dir.join(loc))?;
        let loc_val: JsonValue = serde_json::from_str(&loc_raw)
            .with_context(|| format!("Invalid JSON in DSH bundle {loc}"))?;
        if loc_val.pointer("/meta/title").and_then(JsonValue::as_str).is_none() {
            bail!("DSH bundle {loc} missing meta.title");
        }
    }

    if !run_cli_dump_config {
        return Ok(DshReadOnlyValidation {
            static_valid: true,
            cli_available: false,
            cli_verified: false,
            message: "Static DSH bundle verification passed (CLI check skipped)".to_string(),
        });
    }

    if !runner.is_available() {
        return Ok(DshReadOnlyValidation {
            static_valid: true,
            cli_available: false,
            cli_verified: false,
            message: "dsh CLI not found on PATH; skipped optional --dump-config verification"
                .to_string(),
        });
    }

    let patch_path = bundle_dir.join("cordis.patch.yml");
    let dump = runner.dump_config_with_patch(&patch_path, dsh_home_dir)?;
    if !dump.exit_ok {
        bail!(
            "Read-only 'dsh --profile web --patch {} --dump-config' failed: {}",
            patch_path.display(),
            dump.stderr.trim()
        );
    }

    Ok(DshReadOnlyValidation {
        static_valid: true,
        cli_available: true,
        cli_verified: true,
        message: "Verified via read-only dsh --dump-config".to_string(),
    })
}

/// Idempotently merges `servers` into Antigravity's `<home>/.gemini/antigravity/mcp_config.json`,
/// preserving existing MCP servers and unknown top-level keys.
pub fn register_antigravity_mcp(
    roots: &HarnessTargetRoots,
    servers: &[McpServerSpec],
    tx: &mut ConfigTransaction,
) -> Result<HarnessRegOutcome> {
    let normalized = dedupe_and_validate_servers(servers)?;
    let target = roots.antigravity_mcp_config_path();

    let merged = merge_mcp_servers_json_file(&target, &normalized, "Antigravity mcp_config.json")
        .inspect_err(|_| {
            let _ = tx.rollback();
        })?;

    let write_out = tx.write_json_validated(&target, &merged)?;
    let target_str = clean_display_path(&target);
    let message = if write_out.changed {
        format!(
            "Merged {} MCP server(s) into Antigravity config {}",
            normalized.len(),
            target_str
        )
    } else {
        format!("Antigravity MCP config already up to date ({target_str})")
    };

    Ok(HarnessRegOutcome {
        harness: HarnessId::Antigravity,
        applied: true,
        backup_path: write_out.backup_path.map(|p| clean_display_path(&p)),
        target_path: target_str,
        bundle_path: None,
        message,
        warnings: Vec::new(),
    })
}

/// Idempotently merges `[mcp_servers.<server_name>]` into `<home>/.codex/config.toml` using
/// `toml_edit::DocumentMut` so 100% of existing comments, blank lines, and unrelated tables are preserved.
pub fn register_codex_mcp(
    roots: &HarnessTargetRoots,
    servers: &[McpServerSpec],
    tx: &mut ConfigTransaction,
) -> Result<HarnessRegOutcome> {
    let normalized = dedupe_and_validate_servers(servers)?;
    let target = roots.codex_config_path();

    let merged = merge_codex_config_toml_file(&target, &normalized).inspect_err(|_| {
        let _ = tx.rollback();
    })?;

    let write_out = tx.write_toml_validated(&target, &merged)?;
    let target_str = clean_display_path(&target);
    let message = if write_out.changed {
        format!(
            "Merged {} MCP server(s) into Codex config {}",
            normalized.len(),
            target_str
        )
    } else {
        format!("Codex MCP config already up to date ({target_str})")
    };

    Ok(HarnessRegOutcome {
        harness: HarnessId::Codex,
        applied: true,
        backup_path: write_out.backup_path.map(|p| clean_display_path(&p)),
        target_path: target_str,
        bundle_path: None,
        message,
        warnings: Vec::new(),
    })
}

/// Safely validates `<home>/.claude/settings.json` (preserving permissions & hooks) and
/// idempotently merges `mcpServers` into `<home>/.claude.json`.
pub fn register_claude_code_mcp(
    roots: &HarnessTargetRoots,
    servers: &[McpServerSpec],
    tx: &mut ConfigTransaction,
) -> Result<HarnessRegOutcome> {
    let normalized = dedupe_and_validate_servers(servers)?;
    let settings_path = roots.claude_settings_path();
    let claude_json_path = roots.claude_mcp_config_path();

    // 1. Safely read & validate `<home>/.claude/settings.json` if present (preserving permissions & hooks).
    if settings_path.exists() {
        let validate_res = validate_and_normalize_claude_settings(&settings_path, tx);
        if let Err(err) = validate_res {
            let _ = tx.rollback();
            return Err(err);
        }
    }

    // 2. Idempotently merge `mcpServers` in `<home>/.claude.json`.
    let merged = merge_mcp_servers_json_file(
        &claude_json_path,
        &normalized,
        "Claude Code .claude.json",
    )
    .inspect_err(|_| {
        let _ = tx.rollback();
    })?;

    let write_out = tx.write_json_validated(&claude_json_path, &merged)?;
    let target_str = clean_display_path(&claude_json_path);
    let message = if write_out.changed {
        format!(
            "Merged {} MCP server(s) into Claude Code config {}",
            normalized.len(),
            target_str
        )
    } else {
        format!("Claude Code MCP config already up to date ({target_str})")
    };

    Ok(HarnessRegOutcome {
        harness: HarnessId::ClaudeCode,
        applied: true,
        backup_path: write_out.backup_path.map(|p| clean_display_path(&p)),
        target_path: target_str,
        bundle_path: None,
        message,
        warnings: Vec::new(),
    })
}

// ============================================================================
// Internal Helpers: Validation, Merging, and DSH Bundle Rendering
// ============================================================================

fn is_valid_mcp_server_name(name: &str) -> bool {
    let len = name.len();
    (1..=32).contains(&len)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn dedupe_and_validate_servers(servers: &[McpServerSpec]) -> Result<Vec<McpServerSpec>> {
    let mut order: Vec<String> = Vec::new();
    let mut by_name: BTreeMap<String, McpServerSpec> = BTreeMap::new();

    for spec in servers {
        let name = spec.server_name.trim();
        if !is_valid_mcp_server_name(name) {
            bail!(
                "Invalid MCP serverName '{}' (must match [A-Za-z0-9_-]{{1,32}})",
                spec.server_name
            );
        }
        if spec.command.trim().is_empty() {
            bail!("MCP server '{name}' has an empty command");
        }

        let mut cleaned = spec.clone();
        cleaned.server_name = name.to_string();
        cleaned.command = spec.command.trim().to_string();
        cleaned.cwd = spec
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if !by_name.contains_key(name) {
            order.push(name.to_string());
        }
        by_name.insert(name.to_string(), cleaned);
    }

    Ok(order
        .into_iter()
        .filter_map(|name| by_name.remove(&name))
        .collect())
}

fn ensure_safe_dsh_bundle_dir(bundle_dir: &Path, dsh_home_dir: &Path) -> Result<()> {
    let norm_bundle = normalize_lexical_lower(bundle_dir);
    let norm_dsh_home = normalize_lexical_lower(dsh_home_dir);

    if !norm_dsh_home.is_empty()
        && (norm_bundle == norm_dsh_home
            || norm_bundle.starts_with(&format!("{norm_dsh_home}/")))
    {
        bail!(
            "Security Red-Line violation blocked: DSH bundle directory ({}) must NEVER be placed inside DSH_HOME ({}) or profiles/",
            bundle_dir.display(),
            dsh_home_dir.display()
        );
    }
    Ok(())
}

fn validate_safe_skill_name(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains("..")
    {
        bail!("Unsafe DSH skill directory name: '{raw}'");
    }
    if trimmed.eq_ignore_ascii_case("profiles") {
        bail!("Refusing to target 'profiles' as a DSH skill name");
    }
    Ok(trimmed)
}

fn normalize_lexical_lower(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                let s = p.as_os_str().to_string_lossy().replace('\\', "");
                let clean = s.strip_prefix("?").unwrap_or(&s).to_ascii_lowercase();
                parts.push(clean);
            }
            Component::RootDir => {}
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(seg) => {
                parts.push(seg.to_string_lossy().to_ascii_lowercase());
            }
        }
    }
    parts.join("/")
}

fn resolve_clean_absolute_path(path: &Path) -> Result<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("Failed to determine current directory")?
            .join(path)
    };
    if let Ok(canon) = fs::canonicalize(&abs) {
        let s = canon.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(stripped));
        }
        return Ok(canon);
    }
    Ok(abs)
}

fn clean_display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn merge_mcp_servers_json_file(
    path: &Path,
    servers: &[McpServerSpec],
    label: &str,
) -> Result<String> {
    let mut root_map: Map<String, JsonValue> = if path.exists() {
        if path.is_dir() {
            bail!("{label} path is a directory, expected JSON file: {}", path.display());
        }
        let raw = read_utf8_lossless(path)?;
        if raw.trim().is_empty() {
            Map::new()
        } else {
            let parsed: JsonValue = serde_json::from_str(&raw)
                .with_context(|| format!("Corrupted JSON in {label} ({})", path.display()))?;
            match parsed {
                JsonValue::Object(map) => map,
                _ => bail!(
                    "Corrupted {label} ({}): root JSON value must be an object",
                    path.display()
                ),
            }
        }
    } else {
        Map::new()
    };

    let mcp_entry = root_map
        .entry("mcpServers".to_string())
        .or_insert_with(|| JsonValue::Object(Map::new()));
    let Some(mcp_servers_obj) = mcp_entry.as_object_mut() else {
        bail!(
            "Corrupted {label} ({}): 'mcpServers' field is not a JSON object",
            path.display()
        );
    };

    for spec in servers {
        let mut server_obj = mcp_servers_obj
            .get(&spec.server_name)
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_default();

        server_obj.insert(
            "command".to_string(),
            JsonValue::String(spec.command.clone()),
        );
        server_obj.insert(
            "args".to_string(),
            JsonValue::Array(
                spec.args
                    .iter()
                    .cloned()
                    .map(JsonValue::String)
                    .collect(),
            ),
        );

        if let Some(cwd) = &spec.cwd {
            server_obj.insert("cwd".to_string(), JsonValue::String(cwd.clone()));
        } else {
            server_obj.remove("cwd");
        }

        if !spec.env.is_empty() {
            let env_map: Map<String, JsonValue> = spec
                .env
                .iter()
                .map(|(k, v)| (k.clone(), JsonValue::String(v.clone())))
                .collect();
            server_obj.insert("env".to_string(), JsonValue::Object(env_map));
        } else {
            server_obj.remove("env");
        }

        mcp_servers_obj.insert(spec.server_name.clone(), JsonValue::Object(server_obj));
    }

    let rendered = serde_json::to_string_pretty(&JsonValue::Object(root_map))
        .with_context(|| format!("Failed to serialize {label}"))?;
    Ok(format!("{rendered}\n"))
}

fn validate_and_normalize_claude_settings(
    settings_path: &Path,
    tx: &mut ConfigTransaction,
) -> Result<()> {
    if settings_path.is_dir() {
        bail!(
            "Claude Code settings.json path is a directory: {}",
            settings_path.display()
        );
    }
    let raw_bytes = fs::read(settings_path).with_context(|| {
        format!(
            "Failed to read Claude Code settings.json ({})",
            settings_path.display()
        )
    })?;
    let raw_str = std::str::from_utf8(&raw_bytes).with_context(|| {
        format!(
            "Claude Code settings.json is not valid UTF-8 ({})",
            settings_path.display()
        )
    })?;
    let had_bom = has_utf8_bom(&raw_bytes);
    let clean = strip_utf8_bom(raw_str);

    if clean.trim().is_empty() {
        tx.write_json_validated(settings_path, "{}\n")?;
        return Ok(());
    }

    let parsed: JsonValue = serde_json::from_str(clean).with_context(|| {
        format!(
            "Corrupted JSON in Claude Code settings.json ({})",
            settings_path.display()
        )
    })?;
    let Some(obj) = parsed.as_object() else {
        bail!(
            "Corrupted Claude Code settings.json ({}): root value must be a JSON object",
            settings_path.display()
        );
    };

    if let Some(perms) = obj.get("permissions") {
        if !perms.is_null() && !perms.is_object() {
            bail!(
                "Corrupted Claude Code settings.json ({}): 'permissions' must be an object",
                settings_path.display()
            );
        }
    }
    if let Some(hooks) = obj.get("hooks") {
        if !hooks.is_null() && !hooks.is_object() {
            bail!(
                "Corrupted Claude Code settings.json ({}): 'hooks' must be an object",
                settings_path.display()
            );
        }
    }

    // Preserve exact bytes/formatting of existing valid settings.json (only stripping BOM if present).
    if had_bom {
        tx.write_json_validated(settings_path, clean)?;
    }
    Ok(())
}

fn merge_codex_config_toml_file(path: &Path, servers: &[McpServerSpec]) -> Result<String> {
    let raw = if path.exists() {
        if path.is_dir() {
            bail!(
                "Codex config.toml path is a directory: {}",
                path.display()
            );
        }
        read_utf8_lossless(path)?
    } else {
        String::new()
    };

    let mut doc = raw.parse::<DocumentMut>().with_context(|| {
        format!(
            "Corrupted TOML in Codex config.toml ({})",
            path.display()
        )
    })?;

    if servers.is_empty() {
        let mut out = doc.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        return Ok(out);
    }

    if let Some(existing_mcp) = doc.get("mcp_servers") {
        if !existing_mcp.is_table() {
            bail!(
                "Corrupted Codex config.toml ({}): 'mcp_servers' must be a TOML table",
                path.display()
            );
        }
    } else {
        let mut implicit_mcp = TomlTable::new();
        implicit_mcp.set_implicit(true);
        doc.insert("mcp_servers", TomlItem::Table(implicit_mcp));
    }

    let mcp_servers_table = doc["mcp_servers"]
        .as_table_mut()
        .context("Codex 'mcp_servers' must be a mutable TOML table")?;

    for spec in servers {
        upsert_codex_server_entry(mcp_servers_table, spec)?;
    }

    let mut rendered = doc.to_string();
    if !rendered.is_empty() && !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok(rendered)
}

fn upsert_codex_server_entry(mcp_servers: &mut TomlTable, spec: &McpServerSpec) -> Result<()> {
    if let Some(existing) = mcp_servers.get(&spec.server_name) {
        if !existing.is_table() {
            bail!(
                "Codex config.toml entry 'mcp_servers.{}' exists as a non-table value",
                spec.server_name
            );
        }
    } else {
        mcp_servers.insert(&spec.server_name, TomlItem::Table(TomlTable::new()));
    }

    let srv_table = mcp_servers[&spec.server_name]
        .as_table_mut()
        .context("Expected mutable server table")?;

    // Only mutate keys whose values differ so existing comments & inline formatting stay 100% intact.
    if srv_table.get("command").and_then(TomlItem::as_str) != Some(spec.command.as_str()) {
        srv_table["command"] = toml_edit::value(spec.command.as_str());
    }

    let existing_args_match = srv_table
        .get("args")
        .and_then(TomlItem::as_array)
        .map(|arr| {
            arr.len() == spec.args.len()
                && arr
                    .iter()
                    .zip(spec.args.iter())
                    .all(|(v, expected)| v.as_str() == Some(expected.as_str()))
        })
        .unwrap_or(false);
    if !existing_args_match {
        let mut arr = TomlArray::new();
        for arg in &spec.args {
            arr.push(arg.as_str());
        }
        srv_table["args"] = TomlItem::Value(TomlValue::Array(arr));
    }

    match &spec.cwd {
        Some(cwd) => {
            if srv_table.get("cwd").and_then(TomlItem::as_str) != Some(cwd.as_str()) {
                srv_table["cwd"] = toml_edit::value(cwd.as_str());
            }
        }
        None => {
            srv_table.remove("cwd");
        }
    }

    if spec.env.is_empty() {
        srv_table.remove("env");
    } else if !toml_env_matches(srv_table.get("env"), &spec.env) {
        if let Some(env_subtable) = srv_table.get_mut("env").and_then(TomlItem::as_table_mut) {
            env_subtable.clear();
            for (k, v) in &spec.env {
                env_subtable[k.as_str()] = toml_edit::value(v.as_str());
            }
        } else {
            let mut inline = InlineTable::new();
            for (k, v) in &spec.env {
                inline.insert(k.as_str(), TomlValue::from(v.as_str()));
            }
            srv_table["env"] = TomlItem::Value(TomlValue::InlineTable(inline));
        }
    }

    Ok(())
}

fn toml_env_matches(item: Option<&TomlItem>, expected: &BTreeMap<String, String>) -> bool {
    let Some(item) = item else {
        return false;
    };
    if let Some(tbl) = item.as_table() {
        if tbl.len() != expected.len() {
            return false;
        }
        return expected
            .iter()
            .all(|(k, v)| tbl.get(k).and_then(TomlItem::as_str) == Some(v.as_str()));
    }
    if let Some(inline) = item.as_inline_table() {
        if inline.len() != expected.len() {
            return false;
        }
        return expected
            .iter()
            .all(|(k, v)| inline.get(k).and_then(TomlValue::as_str) == Some(v.as_str()));
    }
    false
}

fn build_dsh_bundle_package_json() -> Result<String> {
    let pkg = json!({
        "name": DSH_BUNDLE_PKG_NAME,
        "version": env!("CARGO_PKG_VERSION"),
        "private": true,
        "license": "MIT",
        "type": "module",
        "description": "Anything-to-Prompt desktop live-control MCP ecosystem bundle for DeepSeek Harness.",
        "icon": "./icon.svg",
        "exports": {
            "./locale/*.json": "./locale/*.json",
            "./icon": "./icon.svg",
            "./cordis.patch.yml": "./cordis.patch.yml",
            "./package.json": "./package.json"
        },
        "files": [
            "cordis.patch.yml",
            "locale/*.json",
            "docs",
            "icon.svg"
        ],
        "dsh": {
            "bundle": {
                "patch": "./cordis.patch.yml"
            }
        }
    });
    Ok(format!("{}\n", serde_json::to_string_pretty(&pkg)?))
}

fn build_dsh_locale_zh_json() -> Result<String> {
    let zh = json!({
        "meta": {
            "title": "Anything-to-Prompt 桌面生态 MCP 工具集",
            "description": "接入 CUA 桌面控制、Office/WPS 实时文档编辑、SolidWorks 与 AutoCAD 专业软件操控工具。",
            "detail": "docs/DETAIL.md"
        }
    });
    Ok(format!("{}\n", serde_json::to_string_pretty(&zh)?))
}

fn build_dsh_locale_en_json() -> Result<String> {
    let en = json!({
        "meta": {
            "title": "Anything-to-Prompt Ecosystem MCP Suite",
            "description": "Connects local desktop live-control MCP servers (CUA Driver, Office/WPS, SolidWorks, AutoCAD) to DeepSeek Harness.",
            "detail": "docs/DETAIL.md"
        }
    });
    Ok(format!("{}\n", serde_json::to_string_pretty(&en)?))
}

fn build_dsh_detail_md(bundle_dir: &Path, servers: &[McpServerSpec]) -> String {
    let mut out = String::new();
    out.push_str("# Anything-to-Prompt 桌面生态 MCP 工具集 (`@local/atp-ecosystem-mcp`)\n\n");
    out.push_str("![Anything-to-Prompt Ecosystem MCP Architecture](preview.svg)\n\n");
    out.push_str("本配置型 Bundle 由 **Anything-to-Prompt 安装引导向导** 生成，使用 `@deepseek-ai/dsh-mcp-client` (`stdio`) 挂载本地桌面与专业软件实时操控服务，不直接修改宿主 profile 文件。\n\n");
    out.push_str("## 已包含的 MCP 服务\n\n");
    if servers.is_empty() {
        out.push_str("- 当前暂未勾选外部 MCP 服务（重新运行安装向导可随时增补）。\n");
    } else {
        for srv in servers {
            out.push_str(&format!(
                "- **`{}`** (`{}`): `{}`\n",
                srv.server_name, srv.repo_label, srv.command
            ));
        }
    }
    out.push_str("\n## 安装方式\n\n");
    out.push_str(&format!(
        "1. **DSH 图形界面**：打开 `Plugins -> Add plugin`，选择目录 `{}`。\n",
        clean_display_path(bundle_dir)
    ));
    out.push_str(&format!(
        "2. **Agent 工具调用**：`plugin_manager(action=\"install_bundle\", target=\"{}\")`。\n",
        clean_display_path(bundle_dir)
    ));
    out
}

fn build_dsh_cordis_patch_yml(servers: &[McpServerSpec]) -> Result<String> {
    if servers.is_empty() {
        return Ok("# Generated by Anything-to-Prompt Setup Wizard (@local/atp-ecosystem-mcp)\n[]\n".to_string());
    }

    let mut yml = String::new();
    yml.push_str("# Generated by Anything-to-Prompt Setup Wizard (@local/atp-ecosystem-mcp)\n");
    yml.push_str("- insert:\n");

    for spec in servers {
        let raw_id = spec.id.trim();
        let row_id = if raw_id.starts_with("mcp-") && is_valid_mcp_server_name(raw_id) {
            raw_id.to_string()
        } else {
            format!("mcp-{}", spec.server_name)
        };

        if !spec.repo_label.trim().is_empty() {
            let safe_comment = spec.repo_label.replace(['\r', '\n'], " ");
            yml.push_str(&format!("    # {safe_comment}\n"));
        }
        yml.push_str(&format!("    - id: {}\n", yaml_scalar(&row_id)?));
        yml.push_str("      name: '@deepseek-ai/dsh-mcp-client'\n");
        yml.push_str("      config:\n");
        yml.push_str(&format!(
            "        serverName: {}\n",
            yaml_scalar(&spec.server_name)?
        ));
        yml.push_str("        transport: stdio\n");
        yml.push_str(&format!(
            "        command: {}\n",
            yaml_scalar(&spec.command)?
        ));

        if spec.args.is_empty() {
            yml.push_str("        args: []\n");
        } else {
            yml.push_str("        args:\n");
            for arg in &spec.args {
                yml.push_str(&format!("          - {}\n", yaml_scalar(arg)?));
            }
        }

        if let Some(cwd) = &spec.cwd {
            yml.push_str(&format!("        cwd: {}\n", yaml_scalar(cwd)?));
        }

        if !spec.env.is_empty() {
            yml.push_str("        env:\n");
            for (k, v) in &spec.env {
                yml.push_str(&format!(
                    "          {}: {}\n",
                    yaml_scalar(k)?,
                    yaml_scalar(v)?
                ));
            }
        }

        if spec.timeout_ms > 0 {
            yml.push_str(&format!("        toolCallTimeoutMs: {}\n", spec.timeout_ms));
        }
        yml.push_str("        failOnStartupError: false\n");
    }

    Ok(yml)
}

fn yaml_scalar(value: &str) -> Result<String> {
    let has_control = value
        .chars()
        .any(|c| c == '\n' || c == '\r' || c == '\t' || c.is_control());
    if has_control {
        serde_json::to_string(value).context("Failed to encode YAML double-quoted scalar")
    } else {
        Ok(format!("'{}'", value.replace('\'', "''")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::atomic_write_utf8_no_bom;
    use sha2::{Digest, Sha256};
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct IsolatedSandbox {
        root: PathBuf,
        roots: HarnessTargetRoots,
    }

    impl IsolatedSandbox {
        fn new(name: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(1);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir()
                .join("atp-setup-wizard-harness-tests")
                .join(format!("{name}-{}-{nanos}-{seq}", std::process::id()));
            let home_dir = root.join("mock_home");
            let dsh_home_dir = home_dir.join(".dsh");
            let local_app_data_dir = root.join("mock_localappdata");
            fs::create_dir_all(&home_dir).expect("create mock home");
            fs::create_dir_all(&local_app_data_dir).expect("create mock localappdata");

            let roots = HarnessTargetRoots::new(home_dir, dsh_home_dir, local_app_data_dir);
            Self { root, roots }
        }
    }

    impl Drop for IsolatedSandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct RecordedDshCliCall {
        args: Vec<String>,
    }

    struct MockDshCliRunner {
        available: bool,
        exit_ok: bool,
        recorded_calls: RefCell<Vec<RecordedDshCliCall>>,
    }

    impl MockDshCliRunner {
        fn new(available: bool, exit_ok: bool) -> Self {
            Self {
                available,
                exit_ok,
                recorded_calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl DshCliRunner for MockDshCliRunner {
        fn is_available(&self) -> bool {
            self.available
        }

        fn dump_config_with_patch(
            &self,
            patch_path: &Path,
            _dsh_home_dir: Option<&Path>,
        ) -> Result<DshCliDumpOutcome> {
            self.recorded_calls.borrow_mut().push(RecordedDshCliCall {
                args: build_dsh_readonly_dump_args(patch_path),
            });
            Ok(DshCliDumpOutcome {
                exit_ok: self.exit_ok,
                stdout: "- id: mcp-cua-driver\n".to_string(),
                stderr: if self.exit_ok {
                    String::new()
                } else {
                    "simulated dump-config schema error".to_string()
                },
            })
        }
    }

    fn sample_all_seven_ecosystem_specs() -> Vec<McpServerSpec> {
        let mut sw_env = BTreeMap::new();
        sw_env.insert("SW_COM_TIMEOUT".to_string(), "45".to_string());

        vec![
            McpServerSpec {
                id: "mcp-cua-driver".to_string(),
                server_name: "cua-driver".to_string(),
                command: "uvx".to_string(),
                args: vec!["cua-driver-mcp".to_string()],
                cwd: None,
                env: BTreeMap::new(),
                repo_label: "Zegel/cua-driver".to_string(),
                timeout_ms: 60_000,
            },
            McpServerSpec {
                id: "mcp-excel-live".to_string(),
                server_name: "excel-live".to_string(),
                command: "cmd.exe".to_string(),
                args: vec!["/c".to_string(), "C:\\ATP\\excel-mcp-server.cmd".to_string()],
                cwd: Some("C:\\ATP\\excel".to_string()),
                env: BTreeMap::new(),
                repo_label: "negokaz/excel-mcp-server".to_string(),
                timeout_ms: 120_000,
            },
            McpServerSpec {
                id: "mcp-word-live".to_string(),
                server_name: "word-live".to_string(),
                command: "C:\\ATP\\word\\.venv\\Scripts\\word-mcp-live.exe".to_string(),
                args: vec![],
                cwd: Some("C:\\ATP\\word".to_string()),
                env: BTreeMap::new(),
                repo_label: "ykarapazar/word-mcp-live".to_string(),
                timeout_ms: 120_000,
            },
            McpServerSpec {
                id: "mcp-ppt-live".to_string(),
                server_name: "ppt-live".to_string(),
                command: "C:\\ATP\\ppt\\.venv\\Scripts\\python.exe".to_string(),
                args: vec!["-m".to_string(), "src.server".to_string()],
                cwd: Some("C:\\ATP\\ppt".to_string()),
                env: BTreeMap::new(),
                repo_label: "ykuwai/ppt-mcp".to_string(),
                timeout_ms: 120_000,
            },
            McpServerSpec {
                id: "mcp-wps-office".to_string(),
                server_name: "wps-office".to_string(),
                command: "node".to_string(),
                args: vec!["C:\\ATP\\wps-skills\\wps-office-mcp\\dist\\index.js".to_string()],
                cwd: Some("C:\\ATP\\wps-skills\\wps-office-mcp".to_string()),
                env: BTreeMap::new(),
                repo_label: "lc2panda/wps-skills".to_string(),
                timeout_ms: 120_000,
            },
            McpServerSpec {
                id: "mcp-solidworks".to_string(),
                server_name: "solidworks".to_string(),
                command: "C:\\ATP\\zegel-sw-v2\\.venv\\Scripts\\python.exe".to_string(),
                args: vec!["C:\\ATP\\zegel-sw-v2\\mcp-server\\server.py".to_string()],
                cwd: Some("C:\\ATP\\zegel-sw-v2".to_string()),
                env: sw_env,
                repo_label: "Zegel-SW v2".to_string(),
                timeout_ms: 180_000,
            },
            McpServerSpec {
                id: "mcp-autocad".to_string(),
                server_name: "autocad".to_string(),
                command: "C:\\ATP\\autocad\\.venv\\Scripts\\python.exe".to_string(),
                args: vec!["-m".to_string(), "autocad_mcp".to_string()],
                cwd: Some("C:\\ATP\\autocad".to_string()),
                env: BTreeMap::new(),
                repo_label: "autocad-mcp".to_string(),
                timeout_ms: 120_000,
            },
        ]
    }

    fn assert_all_files_utf8_no_bom_recursively(dir: &Path) {
        for entry in fs::read_dir(dir).expect("read_dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let ft = entry.file_type().expect("file_type");
            if ft.is_dir() {
                assert_all_files_utf8_no_bom_recursively(&path);
            } else if ft.is_file() {
                let bytes = fs::read(&path).expect("read file bytes");
                assert!(
                    !has_utf8_bom(&bytes),
                    "Forbidden UTF-8 BOM found in generated file: {}",
                    path.display()
                );
                assert!(
                    std::str::from_utf8(&bytes).is_ok(),
                    "Generated file is not valid UTF-8: {}",
                    path.display()
                );
            }
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        format!("{:x}", hasher.finalize())
    }

    #[test]
    fn missing_and_empty_configs_create_all_four_harnesses_cleanly_without_bom() {
        let sb = IsolatedSandbox::new("missing-and-empty");
        let specs = sample_all_seven_ecosystem_specs();
        let all_harnesses = [
            HarnessId::Dsh,
            HarnessId::Antigravity,
            HarnessId::Codex,
            HarnessId::ClaudeCode,
        ];

        // Subcase 1: Completely non-existent files
        let outcomes = register_selected_harnesses_with_cli(
            &sb.roots,
            &all_harnesses,
            &specs,
            &HarnessRegistrationOptions::default(),
            &MockDshCliRunner::new(false, true),
        )
        .expect("register all 4 harnesses from scratch");
        assert_eq!(outcomes.len(), 4);
        assert!(outcomes.iter().all(|o| o.applied && o.backup_path.is_none()));

        let bundle_dir = sb.roots.dsh_bundle_dir();
        assert_eq!(
            outcomes[0].bundle_path.as_deref(),
            Some(clean_display_path(&resolve_clean_absolute_path(&bundle_dir).unwrap()).as_str())
        );

        let patch_txt = fs::read_to_string(bundle_dir.join("cordis.patch.yml")).unwrap();
        assert!(patch_txt.contains("name: '@deepseek-ai/dsh-mcp-client'"));
        assert!(patch_txt.contains("transport: stdio"));
        for srv_name in SUPPORTED_ECOSYSTEM_MCP_SERVERS {
            assert!(
                patch_txt.contains(&format!("serverName: '{srv_name}'")),
                "cordis.patch.yml missing {srv_name}"
            );
        }

        // Subcase 2: Empty 0-byte config files also initialize cleanly
        let sb_empty = IsolatedSandbox::new("zero-byte-files");
        for path in [
            sb_empty.roots.antigravity_mcp_config_path(),
            sb_empty.roots.codex_config_path(),
            sb_empty.roots.claude_mcp_config_path(),
            sb_empty.roots.claude_settings_path(),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"").unwrap();
        }
        register_selected_harnesses_with_cli(
            &sb_empty.roots,
            &all_harnesses,
            &specs[..2],
            &HarnessRegistrationOptions::default(),
            &MockDshCliRunner::new(false, true),
        )
        .expect("register over empty 0-byte files");

        assert_all_files_utf8_no_bom_recursively(&sb.root);
        assert_all_files_utf8_no_bom_recursively(&sb_empty.root);
    }

    #[test]
    fn preserves_existing_mcps_unknown_keys_claude_hooks_and_100_percent_toml_comments() {
        let sb = IsolatedSandbox::new("preserve-existing-and-comments");

        // 1. Pre-populate Antigravity with existing MCPs + unknown top-level keys
        let agy_initial = r#"{
  "mcpServers": {
    "serena-lsp": {
      "command": "uvx",
      "args": ["serena"]
    },
    "gitnexus": {
      "command": "npx",
      "args": ["-y", "gitnexus"]
    }
  },
  "sidecars": {
    "anything-to-prompt-sync/desktop-bridge": true
  },
  "experimentalFlag": 42
}
"#;
        atomic_write_utf8_no_bom(&sb.roots.antigravity_mcp_config_path(), agy_initial).unwrap();

        // 2. Pre-populate Codex config.toml with rich comments (header, section, inline, footer)
        let codex_initial = r#"# === Top-level user Codex configuration ===
model = "gpt-5-codex" # inline comment on model
approval_policy = "on-request"

# Custom profile comment that must stay verbatim
[profiles.work]
sandbox = "workspace-write" # keep this inline comment too!

# Existing user MCP server — DO NOT REMOVE OR STRIP COMMENTS
[mcp_servers.weknora]
command = "npx" # existing mcp command comment
args = ["-y", "@weknora/mcp-server"]
"#;
        atomic_write_utf8_no_bom(&sb.roots.codex_config_path(), codex_initial).unwrap();

        // 3. Pre-populate Claude Code .claude.json + .claude/settings.json (with permissions & hooks)
        let claude_json_initial = r#"{
  "numStartups": 19,
  "projects": {
    "D:/demo": {
      "allowedTools": ["Read"]
    }
  },
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"]
    }
  }
}
"#;
        let claude_settings_initial = r#"{
  "permissions": {
    "allow": ["Bash(git status)", "Read"],
    "deny": ["Bash(rm -rf *)"]
  },
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "\"C:/ATP/anything-to-prompt.exe\" --hook-event claude_code",
            "timeout": 5
          }
        ]
      }
    ],
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "echo done"
          }
        ]
      }
    ]
  }
}
"#;
        atomic_write_utf8_no_bom(&sb.roots.claude_mcp_config_path(), claude_json_initial).unwrap();
        atomic_write_utf8_no_bom(&sb.roots.claude_settings_path(), claude_settings_initial)
            .unwrap();

        let specs = sample_all_seven_ecosystem_specs();
        let outcomes = register_selected_harnesses_with_cli(
            &sb.roots,
            &[
                HarnessId::Dsh,
                HarnessId::Antigravity,
                HarnessId::Codex,
                HarnessId::ClaudeCode,
            ],
            &specs,
            &HarnessRegistrationOptions::default(),
            &MockDshCliRunner::new(false, true),
        )
        .expect("merge into existing configs");

        // Backups created for modified existing files
        assert!(outcomes[1].backup_path.is_some());
        assert!(outcomes[2].backup_path.is_some());
        assert!(outcomes[3].backup_path.is_some());

        // Verify Antigravity preserved existing MCPs + unknown keys
        let agy_after: JsonValue =
            serde_json::from_str(&fs::read_to_string(sb.roots.antigravity_mcp_config_path()).unwrap())
                .unwrap();
        assert_eq!(agy_after["mcpServers"]["serena-lsp"]["command"], "uvx");
        assert_eq!(agy_after["mcpServers"]["gitnexus"]["command"], "npx");
        assert_eq!(
            agy_after["sidecars"]["anything-to-prompt-sync/desktop-bridge"],
            true
        );
        assert_eq!(agy_after["experimentalFlag"], 42);
        for name in SUPPORTED_ECOSYSTEM_MCP_SERVERS {
            assert!(
                agy_after["mcpServers"].get(*name).is_some(),
                "Antigravity missing {name}"
            );
        }

        // Verify Codex preserved 100% of original comments + existing table + added 7 servers
        let codex_after = fs::read_to_string(sb.roots.codex_config_path()).unwrap();
        for expected_comment in [
            "# === Top-level user Codex configuration ===",
            "# inline comment on model",
            "# Custom profile comment that must stay verbatim",
            "# keep this inline comment too!",
            "# Existing user MCP server — DO NOT REMOVE OR STRIP COMMENTS",
            "# existing mcp command comment",
        ] {
            assert!(
                codex_after.contains(expected_comment),
                "Lost TOML comment: {expected_comment}"
            );
        }
        let codex_doc: DocumentMut = codex_after.parse().expect("valid merged TOML");
        assert_eq!(
            codex_doc["mcp_servers"]["weknora"]["command"].as_str(),
            Some("npx")
        );
        assert_eq!(
            codex_doc["profiles"]["work"]["sandbox"].as_str(),
            Some("workspace-write")
        );
        for name in SUPPORTED_ECOSYSTEM_MCP_SERVERS {
            assert!(
                codex_doc["mcp_servers"].get(name).is_some(),
                "Codex missing [mcp_servers.{name}]"
            );
        }

        // Verify Claude Code preserved github MCP, projects, numStartups, AND settings.json permissions & hooks
        let claude_after: JsonValue =
            serde_json::from_str(&fs::read_to_string(sb.roots.claude_mcp_config_path()).unwrap())
                .unwrap();
        assert_eq!(claude_after["numStartups"], 19);
        assert_eq!(claude_after["projects"]["D:/demo"]["allowedTools"][0], "Read");
        assert_eq!(claude_after["mcpServers"]["github"]["command"], "npx");
        for name in SUPPORTED_ECOSYSTEM_MCP_SERVERS {
            assert!(claude_after["mcpServers"].get(*name).is_some());
        }
        assert_eq!(
            fs::read_to_string(sb.roots.claude_settings_path()).unwrap(),
            claude_settings_initial,
            "Claude settings.json permissions & hooks must remain 100% intact"
        );

        assert_all_files_utf8_no_bom_recursively(&sb.root);
    }

    #[test]
    fn second_run_is_strictly_idempotent_with_zero_duplicates() {
        let sb = IsolatedSandbox::new("strict-idempotency");
        let codex_seed = "# Keep header comment\nmodel = \"gpt-5-codex\"\n";
        atomic_write_utf8_no_bom(&sb.roots.codex_config_path(), codex_seed).unwrap();

        let skill_src = sb.root.join("skill_staging").join("wps-office");
        fs::create_dir_all(&skill_src).unwrap();
        atomic_write_utf8_no_bom(&skill_src.join("SKILL.md"), "---\nname: wps-office\n---\n# WPS\n")
            .unwrap();

        let opts = HarnessRegistrationOptions {
            dsh_skills: vec![DshSkillSyncSpec {
                name: "wps-office".to_string(),
                source_dir: skill_src,
            }],
            run_dsh_cli_validation: false,
        };
        let all_harnesses = [
            HarnessId::Dsh,
            HarnessId::Antigravity,
            HarnessId::Codex,
            HarnessId::ClaudeCode,
        ];
        let specs = sample_all_seven_ecosystem_specs();

        // Run #1
        register_selected_harnesses_with_cli(
            &sb.roots,
            &all_harnesses,
            &specs,
            &opts,
            &MockDshCliRunner::new(false, true),
        )
        .expect("first run");

        let patch_path = sb.roots.dsh_bundle_dir().join("cordis.patch.yml");
        let snap1_patch = fs::read(&patch_path).unwrap();
        let snap1_agy = fs::read(sb.roots.antigravity_mcp_config_path()).unwrap();
        let snap1_codex = fs::read(sb.roots.codex_config_path()).unwrap();
        let snap1_claude = fs::read(sb.roots.claude_mcp_config_path()).unwrap();
        let snap1_skill = fs::read(sb.roots.dsh_skills_dir().join("wps-office").join("SKILL.md"))
            .unwrap();

        // Run #2 (even feeding duplicated server entries in the input list)
        let mut duplicated_input = specs.clone();
        duplicated_input.extend(specs);
        let outcomes_run2 = register_selected_harnesses_with_cli(
            &sb.roots,
            &all_harnesses,
            &duplicated_input,
            &opts,
            &MockDshCliRunner::new(false, true),
        )
        .expect("second idempotent run");

        // Second run must produce zero modifications and zero new backup files
        for outcome in &outcomes_run2 {
            assert!(outcome.applied);
            assert!(
                outcome.backup_path.is_none(),
                "Idempotent second run should not rewrite or create redundant backup for {:?}",
                outcome.harness
            );
        }

        assert_eq!(fs::read(&patch_path).unwrap(), snap1_patch);
        assert_eq!(
            fs::read(sb.roots.antigravity_mcp_config_path()).unwrap(),
            snap1_agy
        );
        assert_eq!(fs::read(sb.roots.codex_config_path()).unwrap(), snap1_codex);
        assert_eq!(
            fs::read(sb.roots.claude_mcp_config_path()).unwrap(),
            snap1_claude
        );
        assert_eq!(
            fs::read(sb.roots.dsh_skills_dir().join("wps-office").join("SKILL.md")).unwrap(),
            snap1_skill
        );

        let patch_str = String::from_utf8(snap1_patch).unwrap();
        assert_eq!(
            patch_str.matches("serverName: 'cua-driver'").count(),
            1,
            "No duplicate server entries allowed in cordis.patch.yml"
        );
        let codex_str = String::from_utf8(snap1_codex).unwrap();
        assert_eq!(
            codex_str.matches("[mcp_servers.cua-driver]").count(),
            1,
            "No duplicate table headers allowed in config.toml"
        );
    }

    #[test]
    fn corrupted_json_and_toml_abort_and_rollback_batch_transaction() {
        let specs = sample_all_seven_ecosystem_specs();

        // Case A: Corrupted Codex TOML rolls back earlier DSH bundle + Antigravity edits in same batch
        {
            let sb = IsolatedSandbox::new("corrupt-toml-rollback");
            let agy_orig = "{\n  \"mcpServers\": {\n    \"keep\": {\n      \"command\": \"node\",\n      \"args\": []\n    }\n  }\n}\n";
            let broken_toml = "# comment\n[mcp_servers\nbroken === unclosed";
            atomic_write_utf8_no_bom(&sb.roots.antigravity_mcp_config_path(), agy_orig).unwrap();
            atomic_write_utf8_no_bom(&sb.roots.codex_config_path(), broken_toml).unwrap();

            let res = register_selected_harnesses_with_cli(
                &sb.roots,
                &[HarnessId::Dsh, HarnessId::Antigravity, HarnessId::Codex],
                &specs[..2],
                &HarnessRegistrationOptions::default(),
                &MockDshCliRunner::new(false, true),
            );
            assert!(res.is_err(), "Corrupted TOML must fail registration");

            // Antigravity restored to exact original; DSH bundle removed; broken TOML not overwritten
            assert_eq!(
                fs::read_to_string(sb.roots.antigravity_mcp_config_path()).unwrap(),
                agy_orig
            );
            assert!(!sb.roots.dsh_bundle_dir().exists());
            assert_eq!(
                fs::read_to_string(sb.roots.codex_config_path()).unwrap(),
                broken_toml
            );
        }

        // Case B: Corrupted Antigravity JSON rolls back earlier DSH bundle
        {
            let sb = IsolatedSandbox::new("corrupt-agy-json-rollback");
            let broken_json = "{\n  \"mcpServers\": [ invalid json";
            atomic_write_utf8_no_bom(&sb.roots.antigravity_mcp_config_path(), broken_json)
                .unwrap();

            let res = register_selected_harnesses_with_cli(
                &sb.roots,
                &[HarnessId::Dsh, HarnessId::Antigravity],
                &specs[..1],
                &HarnessRegistrationOptions::default(),
                &MockDshCliRunner::new(false, true),
            );
            assert!(res.is_err(), "Corrupted Antigravity JSON must fail");
            assert!(!sb.roots.dsh_bundle_dir().exists());
            assert_eq!(
                fs::read_to_string(sb.roots.antigravity_mcp_config_path()).unwrap(),
                broken_json
            );
        }

        // Case C: Corrupted Claude settings.json rolls back earlier harnesses and keeps .claude.json untouched
        {
            let sb = IsolatedSandbox::new("corrupt-claude-settings-rollback");
            let claude_orig = "{\n  \"numStartups\": 5\n}\n";
            let broken_settings = "{\n  \"permissions\": \"not-an-object\"\n}\n";
            let codex_orig = "model = \"gpt-5-codex\"\n";
            atomic_write_utf8_no_bom(&sb.roots.codex_config_path(), codex_orig).unwrap();
            atomic_write_utf8_no_bom(&sb.roots.claude_mcp_config_path(), claude_orig).unwrap();
            atomic_write_utf8_no_bom(&sb.roots.claude_settings_path(), broken_settings).unwrap();

            let res = register_selected_harnesses_with_cli(
                &sb.roots,
                &[HarnessId::Codex, HarnessId::ClaudeCode],
                &specs[..1],
                &HarnessRegistrationOptions::default(),
                &MockDshCliRunner::new(false, true),
            );
            assert!(res.is_err(), "Invalid Claude settings.json must fail");
            assert_eq!(
                fs::read_to_string(sb.roots.codex_config_path()).unwrap(),
                codex_orig
            );
            assert_eq!(
                fs::read_to_string(sb.roots.claude_mcp_config_path()).unwrap(),
                claude_orig
            );
            assert_eq!(
                fs::read_to_string(sb.roots.claude_settings_path()).unwrap(),
                broken_settings
            );
        }
    }

    #[test]
    fn dsh_profile_web_package_json_with_donegate_and_cordis_patch_have_zero_byte_changes() {
        let sb = IsolatedSandbox::new("dsh-donegate-redline");

        // Simulate realistic `.dsh/profiles/web/package.json` containing `"@local/dsh-donegate": "0.4.0"`
        // and `link:` local plugins, plus `.dsh/profiles/web/cordis.patch.yml`.
        let web_profile_dir = sb.roots.dsh_home_dir.join("profiles").join("web");
        fs::create_dir_all(&web_profile_dir).unwrap();

        let profile_pkg_path = web_profile_dir.join("package.json");
        let profile_patch_path = web_profile_dir.join("cordis.patch.yml");

        let simulated_profile_pkg = r#"{
  "name": "dsh-profile-web",
  "private": true,
  "dependencies": {
    "@deepseek-ai/dsh-web": "0.2.2-rc.5",
    "@local/dsh-donegate": "0.4.0",
    "@local/dsh-hindsight-status": "link:D:\\Agent-Studio\\DSH-Workspace\\DSH maintain\\plugins\\dsh-hindsight-status"
  },
  "dsh": {
    "profile": {
      "bundles": [
        "@deepseek-ai/dsh-web",
        "@local/dsh-donegate",
        "@local/dsh-hindsight-status"
      ]
    }
  }
}
"#;
        let simulated_profile_patch = r#"# User's existing DSH web profile patch — MUST NEVER BE TOUCHED
- insert:
    - id: mcp-weknora
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: weknora
        transport: streamable-http
        url: http://127.0.0.1:8080/mcp
"#;
        atomic_write_utf8_no_bom(&profile_pkg_path, simulated_profile_pkg).unwrap();
        atomic_write_utf8_no_bom(&profile_patch_path, simulated_profile_patch).unwrap();

        let pkg_bytes_before = fs::read(&profile_pkg_path).unwrap();
        let patch_bytes_before = fs::read(&profile_patch_path).unwrap();
        let pkg_sha_before = sha256_hex(&pkg_bytes_before);
        let patch_sha_before = sha256_hex(&patch_bytes_before);

        // Prepare companion skill to sync into `<dsh_home>/skills/wps-office`
        let skill_src = sb.root.join("staging_skills").join("wps-office");
        fs::create_dir_all(&skill_src).unwrap();
        atomic_write_utf8_no_bom(&skill_src.join("SKILL.md"), "# WPS Office Skill\n").unwrap();

        let mock_cli = MockDshCliRunner::new(true, true);
        let opts = HarnessRegistrationOptions {
            dsh_skills: vec![DshSkillSyncSpec {
                name: "wps-office".to_string(),
                source_dir: skill_src,
            }],
            run_dsh_cli_validation: true,
        };

        let outcomes = register_selected_harnesses_with_cli(
            &sb.roots,
            &[
                HarnessId::Dsh,
                HarnessId::Antigravity,
                HarnessId::Codex,
                HarnessId::ClaudeCode,
            ],
            &sample_all_seven_ecosystem_specs(),
            &opts,
            &mock_cli,
        )
        .expect("full 4-harness registration");

        assert_eq!(outcomes.len(), 4);

        // EXPLICIT RED-LINE ASSERTION: byte-for-byte & SHA-256 zero modification of `.dsh/profiles/web/*`
        let pkg_bytes_after = fs::read(&profile_pkg_path).unwrap();
        let patch_bytes_after = fs::read(&profile_patch_path).unwrap();
        assert_eq!(
            pkg_bytes_after, pkg_bytes_before,
            ".dsh/profiles/web/package.json (with @local/dsh-donegate) MUST have 0 byte modifications"
        );
        assert_eq!(
            patch_bytes_after, patch_bytes_before,
            ".dsh/profiles/web/cordis.patch.yml MUST have 0 byte modifications"
        );
        assert_eq!(sha256_hex(&pkg_bytes_after), pkg_sha_before);
        assert_eq!(sha256_hex(&patch_bytes_after), patch_sha_before);

        // Verify no extra files or directories were created inside `.dsh/profiles/web`
        let mut web_entries: Vec<_> = fs::read_dir(&web_profile_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        web_entries.sort();
        assert_eq!(
            web_entries,
            vec!["cordis.patch.yml".to_string(), "package.json".to_string()]
        );

        // Verify mock CLI was called ONLY with read-only `--dump-config` arguments
        let calls = mock_cli.recorded_calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].args[0], "--profile");
        assert_eq!(calls[0].args[1], "web");
        assert_eq!(calls[0].args[2], "--patch");
        assert_eq!(calls[0].args[4], "--dump-config");

        // Verify hard security guard actively blocks placing bundle inside `.dsh/profiles/web`
        let unsafe_roots = sb
            .roots
            .clone()
            .with_dsh_bundle_dir_override(web_profile_dir.join("illegal-bundle"));
        let blocked = register_selected_harnesses_with_cli(
            &unsafe_roots,
            &[HarnessId::Dsh],
            &sample_all_seven_ecosystem_specs()[..1],
            &HarnessRegistrationOptions::default(),
            &MockDshCliRunner::new(false, true),
        );
        assert!(
            blocked.is_err(),
            "Must actively block writing bundle inside DSH_HOME/profiles"
        );

        assert_all_files_utf8_no_bom_recursively(&sb.root);
    }

    #[test]
    fn stateful_session_discovers_wps_skills_and_supports_deferred_rollback_and_commit() {
        let sb = IsolatedSandbox::new("stateful-session");
        let skills_parent = sb.root.join("wps-repo").join("skills");
        for sk in ["wps-office", "wps-word", "wps-excel", "wps-ppt"] {
            let dir = skills_parent.join(sk);
            fs::create_dir_all(&dir).unwrap();
            atomic_write_utf8_no_bom(&dir.join("SKILL.md"), &format!("# {sk}\n")).unwrap();
        }

        let specs = sample_all_seven_ecosystem_specs();

        // 1. Stage and explicitly roll back -> zero artifacts remain
        {
            let mut session =
                StatefulHarnessSession::new(sb.roots.clone(), HarnessRegistrationOptions::default());
            let staged = session
                .stage_harnesses(
                    &[HarnessId::Dsh, HarnessId::Antigravity],
                    &specs[..1],
                    Some(&skills_parent),
                )
                .expect("stage session");
            assert_eq!(staged.len(), 2);
            assert!(sb.roots.dsh_bundle_dir().join("package.json").is_file());
            assert!(sb.roots.dsh_skills_dir().join("wps-office").is_dir());

            session.rollback().expect("deferred rollback");
            assert!(!sb.roots.dsh_bundle_dir().exists());
            assert!(!sb.roots.dsh_skills_dir().join("wps-office").exists());
            assert!(!sb.roots.antigravity_mcp_config_path().exists());
        }

        // 2. Stage and commit -> bundle + 4 WPS skills + Antigravity config persist cleanly
        {
            let mut session =
                StatefulHarnessSession::new(sb.roots.clone(), HarnessRegistrationOptions::default());
            session
                .stage_harnesses(
                    &[HarnessId::Dsh, HarnessId::Antigravity],
                    &specs[..1],
                    Some(&skills_parent),
                )
                .expect("stage session 2");
            session.commit();
        }
        assert!(sb.roots.dsh_bundle_dir().join("cordis.patch.yml").is_file());
        for sk in ["wps-office", "wps-word", "wps-excel", "wps-ppt"] {
            assert!(sb.roots.dsh_skills_dir().join(sk).join("SKILL.md").is_file());
        }
        assert_all_files_utf8_no_bom_recursively(&sb.root);
    }
}
