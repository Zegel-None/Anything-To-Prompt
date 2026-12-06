//! Component catalog, release manifest resolution, SHA256 verification, and host environment detection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::types::{
    ComponentDescriptor, ComponentId, HarnessId, HostEnvironmentReport, InstallMode, McpServerSpec,
};

/// Canonical topological installation order for all 7 Wave M6 ecosystem components.
pub const ALL_COMPONENTS: [ComponentId; 7] = [
    ComponentId::AtpCore,
    ComponentId::DshDesktop,
    ComponentId::CuaDriver,
    ComponentId::OfficeMcp,
    ComponentId::WpsSkills,
    ComponentId::ZegelSw,
    ComponentId::AutoCadMcp,
];

/// Current Setup Wizard / ATP Core release tag.
pub const ATP_RELEASE_VERSION: &str = "v0.14.0";

/// Returns the stable kebab-case slug used for step IDs and offline bundle subdirectories.
pub fn component_slug(id: ComponentId) -> &'static str {
    match id {
        ComponentId::AtpCore => "atp-core",
        ComponentId::DshDesktop => "dsh-desktop",
        ComponentId::CuaDriver => "cua-driver",
        ComponentId::OfficeMcp => "office-mcp",
        ComponentId::WpsSkills => "wps-skills",
        ComponentId::ZegelSw => "zegel-sw",
        ComponentId::AutoCadMcp => "autocad-mcp",
    }
}

/// Returns the topological prerequisite components for a given `ComponentId`.
pub fn component_dependencies(id: ComponentId) -> &'static [ComponentId] {
    match id {
        ComponentId::AtpCore => &[],
        ComponentId::DshDesktop
        | ComponentId::CuaDriver
        | ComponentId::OfficeMcp
        | ComponentId::WpsSkills
        | ComponentId::ZegelSw
        | ComponentId::AutoCadMcp => &[ComponentId::AtpCore],
    }
}

/// Returns whether a component registers one or more MCP servers into AI Harnesses.
pub fn component_provides_mcp(id: ComponentId) -> bool {
    matches!(
        id,
        ComponentId::CuaDriver
            | ComponentId::OfficeMcp
            | ComponentId::WpsSkills
            | ComponentId::ZegelSw
            | ComponentId::AutoCadMcp
    )
}

/// Returns the descriptor for a single `ComponentId`.
pub fn component_descriptor(id: ComponentId) -> ComponentDescriptor {
    match id {
        ComponentId::AtpCore => ComponentDescriptor {
            id: ComponentId::AtpCore,
            title: "Anything-to-Prompt 核心悬浮条".to_string(),
            description: "轻量桌面伴随悬浮条与屏幕元素拾取引擎（双击 Ctrl 唤出，长按 Ctrl 框选）"
                .to_string(),
            default_for_minimal: true,
            default_for_full: true,
            requires_network: false,
            sha256: None,
            version_or_tag: ATP_RELEASE_VERSION.to_string(),
        },
        ComponentId::DshDesktop => ComponentDescriptor {
            id: ComponentId::DshDesktop,
            title: "DeepSeek Harness 桌面工作台".to_string(),
            description: "多模型本地 Agent 协作工作台与标准插件宿主环境".to_string(),
            default_for_minimal: false,
            default_for_full: true,
            requires_network: true,
            sha256: None,
            version_or_tag: "latest".to_string(),
        },
        ComponentId::CuaDriver => ComponentDescriptor {
            id: ComponentId::CuaDriver,
            title: "cua-driver 桌面原生操控底座".to_string(),
            description: "Windows 后台无感窗口观测与 UIA 自动化 MCP 服务".to_string(),
            default_for_minimal: false,
            default_for_full: true,
            requires_network: true,
            sha256: None,
            version_or_tag: "v0.2.0".to_string(),
        },
        ComponentId::OfficeMcp => ComponentDescriptor {
            id: ComponentId::OfficeMcp,
            title: "Microsoft Office 实时协同套件".to_string(),
            description: "Excel / Word / PowerPoint 已打开文档原地实时编辑 MCP 黄金三件套（MIT）"
                .to_string(),
            default_for_minimal: false,
            default_for_full: false,
            requires_network: true,
            sha256: None,
            version_or_tag: "mit-live-trio-v1".to_string(),
        },
        ComponentId::WpsSkills => ComponentDescriptor {
            id: ComponentId::WpsSkills,
            title: "WPS Office 实时协同与技能包".to_string(),
            description: "WPS 文字/表格/演示 243 项实时操控 MCP 服务与配套技能（lc2panda/wps-skills）"
                .to_string(),
            default_for_minimal: false,
            default_for_full: false,
            requires_network: true,
            sha256: None,
            version_or_tag: "main".to_string(),
        },
        ComponentId::ZegelSw => ComponentDescriptor {
            id: ComponentId::ZegelSw,
            title: "SolidWorks 参数化建模 MCP (Zegel-SW v2)".to_string(),
            description: "联动 [SW-TARGET v2] 蓝色胶囊的 SolidWorks 实时 COM 建模服务".to_string(),
            default_for_minimal: false,
            default_for_full: false,
            requires_network: true,
            sha256: None,
            version_or_tag: "v2.0".to_string(),
        },
        ComponentId::AutoCadMcp => ComponentDescriptor {
            id: ComponentId::AutoCadMcp,
            title: "AutoCAD 图纸操控 MCP".to_string(),
            description: "AutoCAD 已打开图纸图元读取与实时命令操控 COM MCP 服务".to_string(),
            default_for_minimal: false,
            default_for_full: false,
            requires_network: true,
            sha256: None,
            version_or_tag: "v0.1.0".to_string(),
        },
    }
}

/// Returns the complete catalog of all 7 components in canonical topological order.
pub fn builtin_component_catalog() -> Vec<ComponentDescriptor> {
    ALL_COMPONENTS
        .into_iter()
        .map(component_descriptor)
        .collect()
}

/// Resolves the deterministic topological component installation order for a given mode.
///
/// - In `InstallMode::Minimal`, strictly returns `vec![ComponentId::AtpCore]` regardless of extra selections.
/// - In `InstallMode::Full`, expands dependencies (`AtpCore` always included first) and orders by `ALL_COMPONENTS`.
pub fn resolve_install_order(mode: InstallMode, selected: &[ComponentId]) -> Vec<ComponentId> {
    if mode == InstallMode::Minimal {
        return vec![ComponentId::AtpCore];
    }

    let mut needed = BTreeSet::new();
    needed.insert(ComponentId::AtpCore);
    for &id in selected {
        for &dep in component_dependencies(id) {
            needed.insert(dep);
        }
        needed.insert(id);
    }

    ALL_COMPONENTS
        .into_iter()
        .filter(|id| needed.contains(id))
        .collect()
}

/// Resolves the `McpServerSpec` entries corresponding to a single component under `mcp_deps_dir`.
pub fn mcp_specs_for_component(id: ComponentId, mcp_deps_dir: &Path) -> Vec<McpServerSpec> {
    match id {
        ComponentId::AtpCore | ComponentId::DshDesktop => Vec::new(),
        ComponentId::CuaDriver => {
            let cua_dir = mcp_deps_dir.join("cua-driver");
            let venv_exe = cua_dir.join(".venv").join("Scripts").join("cua-driver-mcp.exe");
            let standalone_exe = cua_dir.join("cua-driver-mcp.exe");
            let (command, args) = if standalone_exe.is_file() {
                (standalone_exe.to_string_lossy().into_owned(), Vec::new())
            } else if venv_exe.is_file() {
                (venv_exe.to_string_lossy().into_owned(), Vec::new())
            } else {
                ("uvx".to_string(), vec!["cua-driver-mcp".to_string()])
            };
            vec![McpServerSpec {
                id: "mcp-cua-driver".to_string(),
                server_name: "cua-driver".to_string(),
                command,
                args,
                cwd: Some(cua_dir.to_string_lossy().into_owned()),
                env: BTreeMap::new(),
                repo_label: "cua-driver (Windows UIA MCP)".to_string(),
                timeout_ms: 60_000,
            }]
        }
        ComponentId::OfficeMcp => {
            let excel_dir = mcp_deps_dir.join("excel-mcp-server");
            let excel_bin = excel_dir
                .join("node_modules")
                .join(".bin")
                .join("excel-mcp-server.cmd");

            let word_dir = mcp_deps_dir.join("word-mcp-live");
            let word_exe = word_dir
                .join(".venv")
                .join("Scripts")
                .join("word-mcp-live.exe");
            let word_py = word_dir.join(".venv").join("Scripts").join("python.exe");
            let (word_cmd, word_args) = if word_exe.is_file() {
                (word_exe.to_string_lossy().into_owned(), Vec::new())
            } else {
                (
                    word_py.to_string_lossy().into_owned(),
                    vec!["-m".to_string(), "office_word_mcp_server".to_string()],
                )
            };

            let ppt_dir = mcp_deps_dir.join("ppt-mcp");
            let ppt_py = ppt_dir.join(".venv").join("Scripts").join("python.exe");

            vec![
                McpServerSpec {
                    id: "mcp-excel-live".to_string(),
                    server_name: "excel-live".to_string(),
                    command: "cmd.exe".to_string(),
                    args: vec!["/c".to_string(), excel_bin.to_string_lossy().into_owned()],
                    cwd: Some(excel_dir.to_string_lossy().into_owned()),
                    env: BTreeMap::new(),
                    repo_label: "negokaz/excel-mcp-server (MIT)".to_string(),
                    timeout_ms: 120_000,
                },
                McpServerSpec {
                    id: "mcp-word-live".to_string(),
                    server_name: "word-live".to_string(),
                    command: word_cmd,
                    args: word_args,
                    cwd: Some(word_dir.to_string_lossy().into_owned()),
                    env: BTreeMap::new(),
                    repo_label: "ykarapazar/word-mcp-live (MIT)".to_string(),
                    timeout_ms: 120_000,
                },
                McpServerSpec {
                    id: "mcp-ppt-live".to_string(),
                    server_name: "ppt-live".to_string(),
                    command: ppt_py.to_string_lossy().into_owned(),
                    args: vec!["-m".to_string(), "src.server".to_string()],
                    cwd: Some(ppt_dir.to_string_lossy().into_owned()),
                    env: BTreeMap::new(),
                    repo_label: "ykuwai/ppt-mcp (MIT)".to_string(),
                    timeout_ms: 120_000,
                },
            ]
        }
        ComponentId::WpsSkills => {
            let wps_mcp_dir = mcp_deps_dir.join("wps-skills").join("wps-office-mcp");
            let entry_js = wps_mcp_dir.join("dist").join("index.js");
            vec![McpServerSpec {
                id: "mcp-wps-office".to_string(),
                server_name: "wps-office".to_string(),
                command: "node".to_string(),
                args: vec![entry_js.to_string_lossy().into_owned()],
                cwd: Some(wps_mcp_dir.to_string_lossy().into_owned()),
                env: BTreeMap::new(),
                repo_label: "lc2panda/wps-skills (MIT)".to_string(),
                timeout_ms: 120_000,
            }]
        }
        ComponentId::ZegelSw => {
            let sw_dir = mcp_deps_dir.join("zegel-sw-v2");
            let venv_py = sw_dir.join(".venv").join("Scripts").join("python.exe");
            let server_py = sw_dir.join("mcp-server").join("server.py");
            let command = if venv_py.is_file() {
                venv_py.to_string_lossy().into_owned()
            } else {
                "python".to_string()
            };
            vec![McpServerSpec {
                id: "mcp-solidworks".to_string(),
                server_name: "solidworks".to_string(),
                command,
                args: vec![server_py.to_string_lossy().into_owned()],
                cwd: Some(sw_dir.to_string_lossy().into_owned()),
                env: BTreeMap::new(),
                repo_label: "Zegel-SW v2 (MIT)".to_string(),
                timeout_ms: 180_000,
            }]
        }
        ComponentId::AutoCadMcp => {
            let cad_dir = mcp_deps_dir.join("autocad-mcp");
            let venv_py = cad_dir.join(".venv").join("Scripts").join("python.exe");
            let server_py = cad_dir.join("server.py");
            let command = if venv_py.is_file() {
                venv_py.to_string_lossy().into_owned()
            } else {
                "python".to_string()
            };
            vec![McpServerSpec {
                id: "mcp-autocad".to_string(),
                server_name: "autocad".to_string(),
                command,
                args: vec![server_py.to_string_lossy().into_owned()],
                cwd: Some(cad_dir.to_string_lossy().into_owned()),
                env: BTreeMap::new(),
                repo_label: "autocad-mcp (COM Live)".to_string(),
                timeout_ms: 120_000,
            }]
        }
    }
}

/// Resolves deduplicated `McpServerSpec`s in canonical order for a list of installed components.
pub fn mcp_specs_for_components(
    components: &[ComponentId],
    mcp_deps_dir: &Path,
) -> Vec<McpServerSpec> {
    let selected: BTreeSet<ComponentId> = components.iter().copied().collect();
    let mut specs = Vec::new();
    for id in ALL_COMPONENTS {
        if selected.contains(&id) {
            specs.extend(mcp_specs_for_component(id, mcp_deps_dir));
        }
    }
    specs
}

/// Encodes raw bytes as lowercase hexadecimal.
fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Normalizes an expected SHA256 hex digest (accepts optional `sha256:` prefix and whitespace).
pub fn normalize_sha256_hex(expected_hex: &str) -> Result<String> {
    let trimmed = expected_hex.trim();
    let raw = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .trim();

    if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("无效的期望 SHA256 哈希格式（需为 64 位十六进制字符）: {expected_hex}");
    }
    Ok(raw.to_ascii_lowercase())
}

/// Computes the lowercase hex SHA256 digest of an in-memory byte slice.
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    encode_hex_lower(&digest)
}

/// Streams a file from disk and computes its lowercase hex SHA256 digest.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("无法读取待校验文件: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buf)
            .with_context(|| format!("读取文件流失败: {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    Ok(encode_hex_lower(&digest))
}

/// Computes a file's SHA256 digest and immediately blocks with an error if it mismatches `expected_hex`.
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String> {
    let expected = normalize_sha256_hex(expected_hex)?;
    let actual = compute_file_sha256(path)?;
    if actual != expected {
        return Err(anyhow!(
            "SHA256 完整性校验失败 ({}): 期望 {}, 实际 {} — 安装包可能损坏或遭篡改，已立即阻断安装",
            path.display(),
            expected,
            actual
        ));
    }
    Ok(actual)
}

/// Reads an optional `<file>.sha256` sidecar file (supports `<hash>  filename` sha256sum format).
pub fn read_sidecar_sha256(artifact_path: &Path) -> Result<Option<String>> {
    let mut sidecar_os = artifact_path.as_os_str().to_os_string();
    sidecar_os.push(".sha256");
    let sidecar_path = PathBuf::from(sidecar_os);
    if !sidecar_path.is_file() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(&sidecar_path)
        .with_context(|| format!("读取校验文件失败: {}", sidecar_path.display()))?;
    let first_token = content
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow!("空的 SHA256 校验文件: {}", sidecar_path.display()))?;
    let normalized = normalize_sha256_hex(first_token)?;
    Ok(Some(normalized))
}

/// Injectable read-only host environment probe trait for deterministic headless testing.
pub trait EnvProbe {
    fn command_exists(&self, cmd: &str) -> bool;
    fn python_has_pywin32(&self) -> bool;
    fn has_ms_office(&self) -> bool;
    fn has_wps(&self) -> bool;
    fn has_solidworks(&self) -> bool;
    fn has_autocad(&self) -> bool;
    fn detect_harnesses(&self) -> Vec<HarnessId>;
}

/// Default read-only Windows host environment probe.
#[derive(Debug, Clone, Default)]
pub struct SystemEnvProbe {
    pub home_dir_override: Option<PathBuf>,
}

impl SystemEnvProbe {
    pub fn new() -> Self {
        Self::default()
    }

    fn effective_home_dir(&self) -> Option<PathBuf> {
        self.home_dir_override.clone().or_else(dirs::home_dir)
    }
}

fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn find_command_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };

    let has_ext = Path::new(name).extension().is_some();
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if has_ext && dir.join(name).is_file() {
            return true;
        }
        for ext in &exts {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}{ext}"))
            };
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}

fn reg_key_exists(key: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let mut cmd = Command::new("reg");
    cmd.args(["query", key]);
    configure_hidden_command(&mut cmd);
    cmd.output().is_ok_and(|o| o.status.success())
}

impl EnvProbe for SystemEnvProbe {
    fn command_exists(&self, cmd: &str) -> bool {
        find_command_in_path(cmd)
    }

    fn python_has_pywin32(&self) -> bool {
        if !self.command_exists("python") {
            return false;
        }
        let mut cmd = Command::new("python");
        cmd.args(["-c", "import win32com.client"]);
        configure_hidden_command(&mut cmd);
        cmd.output().is_ok_and(|o| o.status.success())
    }

    fn has_ms_office(&self) -> bool {
        for exe in ["WINWORD.EXE", "excel.exe", "powerpnt.exe"] {
            let hklm = format!(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
            let hkcu = format!(r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
            if reg_key_exists(&hklm) || reg_key_exists(&hkcu) {
                return true;
            }
        }
        false
    }

    fn has_wps(&self) -> bool {
        if let Some(local) = dirs::data_local_dir() {
            if local.join("Kingsoft").join("WPS Office").is_dir() {
                return true;
            }
        }
        for prog_id in [
            r"HKCR\KWPS.Application",
            r"HKCR\KET.Application",
            r"HKCR\KWPP.Application",
        ] {
            if reg_key_exists(prog_id) {
                return true;
            }
        }
        false
    }

    fn has_solidworks(&self) -> bool {
        if let Ok(repo) = std::env::var("SOLIDWORKS_MCP_REPO") {
            if !repo.trim().is_empty() && Path::new(repo.trim()).exists() {
                return true;
            }
        }
        if Path::new(r"C:\Program Files\SOLIDWORKS Corp").is_dir() {
            return true;
        }
        reg_key_exists(r"HKLM\SOFTWARE\SolidWorks") || reg_key_exists(r"HKCR\SldWorks.Application")
    }

    fn has_autocad(&self) -> bool {
        if Path::new(r"C:\Program Files\Autodesk").is_dir()
            && std::fs::read_dir(r"C:\Program Files\Autodesk")
                .ok()
                .is_some_and(|entries| {
                    entries.flatten().any(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .starts_with("autocad")
                    })
                })
        {
            return true;
        }
        reg_key_exists(r"HKLM\SOFTWARE\Autodesk\AutoCAD")
            || reg_key_exists(r"HKCR\AutoCAD.Application")
    }

    fn detect_harnesses(&self) -> Vec<HarnessId> {
        let mut found = Vec::new();
        let home = self.effective_home_dir();

        let dsh_home_exists = std::env::var_os("DSH_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".dsh")))
            .is_some_and(|p| p.is_dir());
        if dsh_home_exists || self.command_exists("dsh") {
            found.push(HarnessId::Dsh);
        }

        let agy_dir_exists = home
            .as_ref()
            .is_some_and(|h| h.join(".gemini").join("antigravity").is_dir());
        if agy_dir_exists || self.command_exists("agy") {
            found.push(HarnessId::Antigravity);
        }

        let codex_dir_exists = home.as_ref().is_some_and(|h| h.join(".codex").is_dir());
        if codex_dir_exists || self.command_exists("codex") {
            found.push(HarnessId::Codex);
        }

        let claude_exists = home
            .as_ref()
            .is_some_and(|h| h.join(".claude").is_dir() || h.join(".claude.json").is_file());
        if claude_exists || self.command_exists("claude") {
            found.push(HarnessId::ClaudeCode);
        }

        found
    }
}

/// Evaluates the host environment using `probe` and computes smart component recommendations and Chinese diagnostic notes.
pub fn detect_host_environment(probe: &dyn EnvProbe) -> HostEnvironmentReport {
    let has_node = probe.command_exists("node");
    let has_npm = probe.command_exists("npm");
    let has_python = probe.command_exists("python");
    let has_pywin32 = has_python && probe.python_has_pywin32();
    let has_uv = probe.command_exists("uv");
    let has_git = probe.command_exists("git");
    let has_ms_office = probe.has_ms_office();
    let has_wps = probe.has_wps();
    let has_solidworks = probe.has_solidworks();
    let has_autocad = probe.has_autocad();

    let mut detected_harnesses = Vec::new();
    for h in probe.detect_harnesses() {
        if !detected_harnesses.contains(&h) {
            detected_harnesses.push(h);
        }
    }

    let mut recommended = vec![
        ComponentId::AtpCore,
        ComponentId::DshDesktop,
        ComponentId::CuaDriver,
    ];
    let mut notes = Vec::new();

    if !has_uv {
        notes.push(
            "未检测到 uv：cua-driver 与 Python 虚拟环境类 MCP 在线安装建议配备 uv（或使用离线扩展包）"
                .to_string(),
        );
    }

    if has_ms_office {
        recommended.push(ComponentId::OfficeMcp);
        notes.push("已检测到 Microsoft Office，自动推荐启用 Office 实时协同套件".to_string());
        if !has_npm {
            notes.push("提示：未检测到 npm，Excel 实时 MCP 在线安装需 Node.js/npm 或离线包".to_string());
        }
        if !has_uv {
            notes.push("提示：未检测到 uv，Word/PPT 实时 MCP 在线安装需 uv 或离线包".to_string());
        }
    }

    if has_wps {
        recommended.push(ComponentId::WpsSkills);
        notes.push("已检测到 WPS Office，自动推荐启用 WPS 实时协同与技能包".to_string());
        if !has_git || !has_node || !has_npm {
            notes.push(
                "提示：WPS 技能包在线构建依赖 git 与 Node.js/npm，缺失时请使用离线扩展包".to_string(),
            );
        }
    }

    if has_solidworks {
        recommended.push(ComponentId::ZegelSw);
        notes.push("已检测到 SolidWorks，自动推荐启用 Zegel-SW v2 参数化建模插件".to_string());
        if !has_python || !has_pywin32 {
            notes.push(
                "提示：SolidWorks MCP 运行依赖 Python 与 pywin32（可通过 pip install pywin32 补齐）"
                    .to_string(),
            );
        }
    }

    if has_autocad {
        recommended.push(ComponentId::AutoCadMcp);
        notes.push("已检测到 AutoCAD，自动推荐启用 AutoCAD 图纸操控 MCP".to_string());
        if !has_python || !has_pywin32 {
            notes.push(
                "提示：AutoCAD COM MCP 运行依赖 Python 与 pywin32（可通过 pip install pywin32 补齐）"
                    .to_string(),
            );
        }
    }

    if detected_harnesses.is_empty() {
        notes.push(
            "未检测到已安装的本地 AI 客户端，开箱全能模式将为您准备 DeepSeek Harness 工作台"
                .to_string(),
        );
    }

    HostEnvironmentReport {
        has_node,
        has_npm,
        has_python,
        has_pywin32,
        has_uv,
        has_git,
        has_ms_office,
        has_wps,
        has_solidworks,
        has_autocad,
        detected_harnesses,
        recommended_components: recommended,
        notes,
    }
}

/// Convenience entry point using `SystemEnvProbe`.
pub fn detect_host_environment_default() -> HostEnvironmentReport {
    detect_host_environment(&SystemEnvProbe::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    struct TempSandbox {
        root: PathBuf,
    }

    impl TempSandbox {
        fn new(label: &str) -> Self {
            let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "atp-wizard-manifest-{}-{}-{}",
                label,
                std::process::id(),
                seq
            ));
            std::fs::create_dir_all(&dir).expect("create temp sandbox");
            Self { root: dir }
        }
    }

    impl Drop for TempSandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Default, Clone)]
    struct MockEnvProbe {
        commands: BTreeSet<String>,
        pywin32: bool,
        ms_office: bool,
        wps: bool,
        solidworks: bool,
        autocad: bool,
        harnesses: Vec<HarnessId>,
    }

    impl EnvProbe for MockEnvProbe {
        fn command_exists(&self, cmd: &str) -> bool {
            self.commands.contains(cmd)
        }

        fn python_has_pywin32(&self) -> bool {
            self.pywin32
        }

        fn has_ms_office(&self) -> bool {
            self.ms_office
        }

        fn has_wps(&self) -> bool {
            self.wps
        }

        fn has_solidworks(&self) -> bool {
            self.solidworks
        }

        fn has_autocad(&self) -> bool {
            self.autocad
        }

        fn detect_harnesses(&self) -> Vec<HarnessId> {
            self.harnesses.clone()
        }
    }

    #[test]
    fn catalog_covers_all_seven_components_and_mcp_server_names() {
        let catalog = builtin_component_catalog();
        assert_eq!(catalog.len(), 7);
        assert!(catalog[0].default_for_minimal);
        assert!(catalog[0].default_for_full);
        assert_eq!(catalog[0].id, ComponentId::AtpCore);
        for item in &catalog[1..] {
            assert!(!item.default_for_minimal);
        }

        let sandbox = TempSandbox::new("catalog");
        let specs = mcp_specs_for_components(&ALL_COMPONENTS, &sandbox.root);
        let server_names: Vec<&str> = specs.iter().map(|s| s.server_name.as_str()).collect();
        assert_eq!(
            server_names,
            vec![
                "cua-driver",
                "excel-live",
                "word-live",
                "ppt-live",
                "wps-office",
                "solidworks",
                "autocad",
            ]
        );
    }

    #[test]
    fn resolve_install_order_enforces_minimal_isolation_and_full_topology() {
        let minimal = resolve_install_order(
            InstallMode::Minimal,
            &[
                ComponentId::ZegelSw,
                ComponentId::CuaDriver,
                ComponentId::AtpCore,
            ],
        );
        assert_eq!(minimal, vec![ComponentId::AtpCore]);

        let full = resolve_install_order(
            InstallMode::Full,
            &[ComponentId::AutoCadMcp, ComponentId::OfficeMcp],
        );
        assert_eq!(
            full,
            vec![
                ComponentId::AtpCore,
                ComponentId::OfficeMcp,
                ComponentId::AutoCadMcp,
            ]
        );
    }

    #[test]
    fn sha256_verification_passes_valid_and_blocks_tampered_file() {
        let sandbox = TempSandbox::new("sha256");
        let pkg_path = sandbox.root.join("atp-payload.bin");
        let payload = b"anything-to-prompt-release-payload-v0.12.10";
        std::fs::write(&pkg_path, payload).expect("write payload");

        let expected = compute_bytes_sha256(payload);
        assert_eq!(expected.len(), 64);

        let verified = verify_file_sha256(&pkg_path, &format!("SHA256:{expected}"))
            .expect("valid sha256 must pass");
        assert_eq!(verified, expected);

        // Tamper single byte and ensure immediate block
        let mut tampered = payload.to_vec();
        tampered[0] ^= 0xff;
        std::fs::write(&pkg_path, &tampered).expect("write tampered payload");

        let err = verify_file_sha256(&pkg_path, &expected)
            .expect_err("tampered payload must be rejected");
        let msg = err.to_string();
        assert!(msg.contains("SHA256 完整性校验失败"), "unexpected msg: {msg}");
        assert!(msg.contains("已立即阻断安装"), "unexpected msg: {msg}");

        // Malformed hash string also rejected immediately
        assert!(verify_file_sha256(&pkg_path, "not-a-valid-hex").is_err());
    }

    #[test]
    fn host_env_detection_recommends_domain_plugins_and_flags_missing_uv_and_pywin32() {
        let mut probe = MockEnvProbe {
            commands: ["node", "npm", "python", "git"]
                .into_iter()
                .map(String::from)
                .collect(),
            pywin32: false,
            ms_office: true,
            wps: true,
            solidworks: true,
            autocad: false,
            harnesses: vec![
                HarnessId::Dsh,
                HarnessId::Antigravity,
                HarnessId::Dsh, // duplicate should be deduplicated
            ],
        };

        let report = detect_host_environment(&probe);
        assert!(report.has_node);
        assert!(report.has_npm);
        assert!(report.has_python);
        assert!(!report.has_pywin32);
        assert!(!report.has_uv);
        assert_eq!(
            report.detected_harnesses,
            vec![HarnessId::Dsh, HarnessId::Antigravity]
        );
        assert_eq!(
            report.recommended_components,
            vec![
                ComponentId::AtpCore,
                ComponentId::DshDesktop,
                ComponentId::CuaDriver,
                ComponentId::OfficeMcp,
                ComponentId::WpsSkills,
                ComponentId::ZegelSw,
            ]
        );
        assert!(
            report.notes.iter().any(|n| n.contains("未检测到 uv")),
            "expected missing uv warning in notes: {:?}",
            report.notes
        );
        assert!(
            report.notes.iter().any(|n| n.contains("pywin32")),
            "expected missing pywin32 warning in notes: {:?}",
            report.notes
        );

        // Now enable uv + pywin32 + AutoCAD, disable Office/WPS/SW
        probe.commands.insert("uv".to_string());
        probe.pywin32 = true;
        probe.ms_office = false;
        probe.wps = false;
        probe.solidworks = false;
        probe.autocad = true;
        probe.harnesses.clear();

        let report2 = detect_host_environment(&probe);
        assert!(report2.has_uv);
        assert!(report2.has_pywin32);
        assert_eq!(
            report2.recommended_components,
            vec![
                ComponentId::AtpCore,
                ComponentId::DshDesktop,
                ComponentId::CuaDriver,
                ComponentId::AutoCadMcp,
            ]
        );
        assert!(report2
            .notes
            .iter()
            .any(|n| n.contains("未检测到已安装的本地 AI 客户端")));
    }
}
