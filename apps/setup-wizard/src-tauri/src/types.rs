//! Frozen Wave M6 shared IPC protocol types between the Setup Wizard Rust core and UI.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallMode {
    Minimal,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComponentId {
    AtpCore,
    DshDesktop,
    CuaDriver,
    OfficeMcp,
    WpsSkills,
    ZegelSw,
    AutoCadMcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HarnessId {
    Dsh,
    Antigravity,
    Codex,
    ClaudeCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerSpec {
    pub id: String,
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub repo_label: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEnvironmentReport {
    pub has_node: bool,
    pub has_npm: bool,
    pub has_python: bool,
    pub has_pywin32: bool,
    pub has_uv: bool,
    pub has_git: bool,
    pub has_ms_office: bool,
    pub has_wps: bool,
    pub has_solidworks: bool,
    pub has_autocad: bool,
    pub detected_harnesses: Vec<HarnessId>,
    pub recommended_components: Vec<ComponentId>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentDescriptor {
    pub id: ComponentId,
    pub title: String,
    pub description: String,
    pub default_for_minimal: bool,
    pub default_for_full: bool,
    pub requires_network: bool,
    pub sha256: Option<String>,
    pub version_or_tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlanRequest {
    pub mode: InstallMode,
    pub selected_components: Vec<ComponentId>,
    pub selected_harnesses: Vec<HarnessId>,
    pub install_dir: Option<String>,
    pub offline_bundle_dir: Option<String>,
    pub create_shortcut: bool,
    pub open_dsh_login_on_finish: bool,
    pub launch_atp_on_finish: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Running,
    Success,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepFailureAction {
    Retry,
    Skip,
    RollbackAbort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgressEvent {
    pub step_id: String,
    pub title: String,
    pub status: StepStatus,
    pub percent: u8,
    pub message: String,
    pub detail: Option<String>,
    pub recoverable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRegOutcome {
    pub harness: HarnessId,
    pub applied: bool,
    pub backup_path: Option<String>,
    pub target_path: String,
    pub bundle_path: Option<String>,
    pub message: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSummary {
    pub ok: bool,
    pub mode: InstallMode,
    pub installed_atp_exe: Option<String>,
    pub dsh_bundle_path: Option<String>,
    pub dsh_login_url: String,
    pub step_results: Vec<InstallProgressEvent>,
    pub harness_outcomes: Vec<HarnessRegOutcome>,
    pub rolled_back: bool,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn assert_enum_camel_roundtrip<T>(value: T, expected_str: &str)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(&value).expect("serialize enum");
        assert_eq!(json, format!("\"{expected_str}\""));
        let decoded: T = serde_json::from_str(&json).expect("deserialize enum");
        assert_eq!(decoded, value);
    }

    fn assert_no_snake_case_object_keys(value: &Value, ignore_map_children_of: &[&str]) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    assert!(
                        !key.contains('_'),
                        "unexpected snake_case JSON object key: {key}"
                    );
                    if !ignore_map_children_of.contains(&key.as_str()) {
                        assert_no_snake_case_object_keys(child, ignore_map_children_of);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_no_snake_case_object_keys(item, ignore_map_children_of);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn enums_roundtrip_as_camel_case() {
        assert_enum_camel_roundtrip(InstallMode::Minimal, "minimal");
        assert_enum_camel_roundtrip(InstallMode::Full, "full");

        assert_enum_camel_roundtrip(ComponentId::AtpCore, "atpCore");
        assert_enum_camel_roundtrip(ComponentId::DshDesktop, "dshDesktop");
        assert_enum_camel_roundtrip(ComponentId::CuaDriver, "cuaDriver");
        assert_enum_camel_roundtrip(ComponentId::OfficeMcp, "officeMcp");
        assert_enum_camel_roundtrip(ComponentId::WpsSkills, "wpsSkills");
        assert_enum_camel_roundtrip(ComponentId::ZegelSw, "zegelSw");
        assert_enum_camel_roundtrip(ComponentId::AutoCadMcp, "autoCadMcp");

        assert_enum_camel_roundtrip(HarnessId::Dsh, "dsh");
        assert_enum_camel_roundtrip(HarnessId::Antigravity, "antigravity");
        assert_enum_camel_roundtrip(HarnessId::Codex, "codex");
        assert_enum_camel_roundtrip(HarnessId::ClaudeCode, "claudeCode");

        assert_enum_camel_roundtrip(StepStatus::Pending, "pending");
        assert_enum_camel_roundtrip(StepStatus::Running, "running");
        assert_enum_camel_roundtrip(StepStatus::Success, "success");
        assert_enum_camel_roundtrip(StepStatus::Failed, "failed");
        assert_enum_camel_roundtrip(StepStatus::Skipped, "skipped");

        assert_enum_camel_roundtrip(StepFailureAction::Retry, "retry");
        assert_enum_camel_roundtrip(StepFailureAction::Skip, "skip");
        assert_enum_camel_roundtrip(StepFailureAction::RollbackAbort, "rollbackAbort");
    }

    #[test]
    fn mcp_and_catalog_structs_roundtrip_as_camel_case() {
        let mut env = BTreeMap::new();
        env.insert("SW_TIMEOUT_SEC".to_string(), "30".to_string());

        let spec = McpServerSpec {
            id: "cua-driver".to_string(),
            server_name: "cua-driver".to_string(),
            command: "uvx".to_string(),
            args: vec!["cua-driver-mcp".to_string()],
            cwd: Some("C:\\ATP\\tools".to_string()),
            env,
            repo_label: "Zegel/cua-driver".to_string(),
            timeout_ms: 15_000,
        };
        let spec_val = serde_json::to_value(&spec).expect("to_value McpServerSpec");
        assert_eq!(spec_val["serverName"], "cua-driver");
        assert_eq!(spec_val["repoLabel"], "Zegel/cua-driver");
        assert_eq!(spec_val["timeoutMs"], 15_000);
        assert_no_snake_case_object_keys(&spec_val, &["env"]);
        let spec_back: McpServerSpec =
            serde_json::from_value(spec_val).expect("from_value McpServerSpec");
        assert_eq!(spec_back, spec);

        let report = HostEnvironmentReport {
            has_node: true,
            has_npm: true,
            has_python: true,
            has_pywin32: false,
            has_uv: true,
            has_git: true,
            has_ms_office: true,
            has_wps: false,
            has_solidworks: true,
            has_autocad: false,
            detected_harnesses: vec![HarnessId::Dsh, HarnessId::Antigravity, HarnessId::ClaudeCode],
            recommended_components: vec![
                ComponentId::AtpCore,
                ComponentId::DshDesktop,
                ComponentId::CuaDriver,
                ComponentId::ZegelSw,
            ],
            notes: vec!["Detected SolidWorks installation".to_string()],
        };
        let report_val = serde_json::to_value(&report).expect("to_value HostEnvironmentReport");
        assert_eq!(report_val["hasPywin32"], false);
        assert_eq!(report_val["hasMsOffice"], true);
        assert_eq!(report_val["detectedHarnesses"][2], "claudeCode");
        assert_eq!(report_val["recommendedComponents"][0], "atpCore");
        assert_no_snake_case_object_keys(&report_val, &[]);
        let report_back: HostEnvironmentReport =
            serde_json::from_value(report_val).expect("from_value HostEnvironmentReport");
        assert_eq!(report_back, report);

        let desc = ComponentDescriptor {
            id: ComponentId::OfficeMcp,
            title: "Office MCP".to_string(),
            description: "Microsoft Office automation MCP server".to_string(),
            default_for_minimal: false,
            default_for_full: true,
            requires_network: true,
            sha256: Some("abc123".to_string()),
            version_or_tag: "v0.1.0".to_string(),
        };
        let desc_val = serde_json::to_value(&desc).expect("to_value ComponentDescriptor");
        assert_eq!(desc_val["id"], "officeMcp");
        assert_eq!(desc_val["defaultForMinimal"], false);
        assert_eq!(desc_val["defaultForFull"], true);
        assert_eq!(desc_val["requiresNetwork"], true);
        assert_eq!(desc_val["versionOrTag"], "v0.1.0");
        assert_no_snake_case_object_keys(&desc_val, &[]);
        let desc_back: ComponentDescriptor =
            serde_json::from_value(desc_val).expect("from_value ComponentDescriptor");
        assert_eq!(desc_back, desc);
    }

    #[test]
    fn install_plan_progress_and_summary_roundtrip_as_camel_case() {
        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![ComponentId::AtpCore, ComponentId::AutoCadMcp],
            selected_harnesses: vec![HarnessId::Dsh, HarnessId::Codex],
            install_dir: Some("C:\\Program Files\\ATP".to_string()),
            offline_bundle_dir: None,
            create_shortcut: true,
            open_dsh_login_on_finish: true,
            launch_atp_on_finish: false,
        };
        let plan_val = serde_json::to_value(&plan).expect("to_value InstallPlanRequest");
        assert_eq!(plan_val["mode"], "full");
        assert_eq!(plan_val["selectedComponents"][1], "autoCadMcp");
        assert_eq!(plan_val["selectedHarnesses"][1], "codex");
        assert_eq!(plan_val["installDir"], "C:\\Program Files\\ATP");
        assert!(plan_val["offlineBundleDir"].is_null());
        assert_eq!(plan_val["createShortcut"], true);
        assert_eq!(plan_val["openDshLoginOnFinish"], true);
        assert_eq!(plan_val["launchAtpOnFinish"], false);
        assert_no_snake_case_object_keys(&plan_val, &[]);
        let plan_back: InstallPlanRequest =
            serde_json::from_value(plan_val).expect("from_value InstallPlanRequest");
        assert_eq!(plan_back, plan);

        let progress = InstallProgressEvent {
            step_id: "install-atp-core".to_string(),
            title: "Install ATP Core".to_string(),
            status: StepStatus::Success,
            percent: 100,
            message: "Completed".to_string(),
            detail: Some("Copied binary".to_string()),
            recoverable: true,
        };
        let outcome = HarnessRegOutcome {
            harness: HarnessId::Antigravity,
            applied: true,
            backup_path: Some("C:\\Users\\demo\\.gemini\\mcp_config.json.bak".to_string()),
            target_path: "C:\\Users\\demo\\.gemini\\mcp_config.json".to_string(),
            bundle_path: None,
            message: "Updated mcpServers".to_string(),
            warnings: vec![],
        };
        let summary = InstallSummary {
            ok: true,
            mode: InstallMode::Full,
            installed_atp_exe: Some("C:\\Program Files\\ATP\\anything-to-prompt.exe".to_string()),
            dsh_bundle_path: Some("C:\\ATP\\bundles\\atp-dsh-bundle.zip".to_string()),
            dsh_login_url: "https://chat.deepseek.com".to_string(),
            step_results: vec![progress],
            harness_outcomes: vec![outcome],
            rolled_back: false,
            warnings: vec!["pywin32 optional check skipped".to_string()],
        };

        let summary_val = serde_json::to_value(&summary).expect("to_value InstallSummary");
        assert_eq!(summary_val["installedAtpExe"], "C:\\Program Files\\ATP\\anything-to-prompt.exe");
        assert_eq!(summary_val["dshBundlePath"], "C:\\ATP\\bundles\\atp-dsh-bundle.zip");
        assert_eq!(summary_val["dshLoginUrl"], "https://chat.deepseek.com");
        assert_eq!(summary_val["stepResults"][0]["stepId"], "install-atp-core");
        assert_eq!(summary_val["harnessOutcomes"][0]["targetPath"], "C:\\Users\\demo\\.gemini\\mcp_config.json");
        assert_eq!(summary_val["rolledBack"], false);
        assert_no_snake_case_object_keys(&summary_val, &[]);

        let summary_back: InstallSummary =
            serde_json::from_value(summary_val).expect("from_value InstallSummary");
        assert_eq!(summary_back, summary);
    }
}
