pub mod browser;
pub mod explorer;
pub mod ide;
pub mod office;
pub mod solidworks;
pub mod solidworks_com;
pub mod terminal;
pub mod wave_b;
pub mod ppt_com;
pub mod word_com;
pub mod excel_com;
pub mod visio_com;
pub mod pdf;
pub mod autocad_com;
pub use browser::web_source_locate;

/// Invalidates all Office / Visio / AutoCAD COM hover caches cleanly from a single entry point.
pub fn invalidate_ppt_hover_cache() {
    ppt_com::invalidate_ppt_cache_all();
    word_com::invalidate_word_hover_cache();
    visio_com::invalidate_visio_hover_cache();
    autocad_com::invalidate_autocad_hover_cache();
}

use crate::broker::BrokerClient;
use crate::captures::ScreenRect;
use crate::pick::process::ProcessMetadata;
use crate::pick::types::{CapturedGeometry, CuaTargetHint, PickGestureKind};
use crate::pick::UiaElementInfo;
use serde::{Deserialize, Serialize};
use std::sync::{mpsc, Arc};
use std::time::Duration;

#[derive(Clone)]
pub struct AdapterContext {
    pub hwnd: isize,
    pub window_title: String,
    pub window_class: String,
    pub proc_meta: ProcessMetadata,
    pub primary_element: Option<UiaElementInfo>,
    pub elements: Vec<UiaElementInfo>,
    pub selection_bbox: Option<ScreenRect>,
    pub gesture: PickGestureKind,
    pub is_red_doodle: bool,
    pub tap_point: Option<(i32, i32)>,
    pub broker: Arc<BrokerClient>,
}

impl Default for AdapterContext {
    fn default() -> Self {
        Self {
            hwnd: 0,
            window_title: String::new(),
            window_class: String::new(),
            proc_meta: ProcessMetadata::default(),
            primary_element: None,
            elements: Vec::new(),
            selection_bbox: None,
            gesture: PickGestureKind::Tap,
            is_red_doodle: false,
            tap_point: None,
            broker: Arc::new(BrokerClient::new()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdapterOutput {
    pub adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<CapturedGeometry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cua_hint: Option<CuaTargetHint>,
    #[serde(default)]
    pub lines: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
}

impl AdapterOutput {
    pub fn new(adapter: impl Into<String>) -> Self {
        Self {
            adapter: adapter.into(),
            ..Self::default()
        }
    }
}

/// Returns `true` when the target context is strictly UIA-forbidden (e.g. `SLDWORKS.exe`,
/// `blender.exe`, or any app whose effective `AppUiProfile` sets `UiaPolicy::Forbidden`).
/// Deep adapters MUST NEVER touch Windows UIAutomation when this returns `true`.
pub(crate) fn is_uia_forbidden_context(ctx: &AdapterContext) -> bool {
    let exe = ctx.proc_meta.exe_name.trim();
    if solidworks::is_solidworks_exe(exe) {
        return true;
    }
    if !exe.is_empty()
        && crate::pick::profile::get_effective_profile(exe).uia_policy
            == crate::pick::profile::UiaPolicy::Forbidden
    {
        return true;
    }
    ctx.proc_meta.pid != 0 && crate::pick::uia_fast::is_uia_forbidden_for_pid(ctx.proc_meta.pid)
}

#[cfg(target_os = "windows")]
pub(crate) struct ComMtaGuard(bool);

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    pub(crate) fn init() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// Budgeted UIAutomation wrapper whose drop order releases `automation` BEFORE `_com` calls `CoUninitialize`.
#[cfg(target_os = "windows")]
pub(crate) struct BudgetedUia {
    pub automation: uiautomation::UIAutomation,
    _com: ComMtaGuard,
}

#[cfg(target_os = "windows")]
impl BudgetedUia {
    pub(crate) fn new(timeout_ms: u32) -> Option<Self> {
        use windows::core::Interface;
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled,
            IUIAutomation, IUIAutomation6,
        };

        let com = ComMtaGuard::init();
        let automation: IUIAutomation = unsafe {
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .ok()?
        };
        if let Ok(auto6) = automation.cast::<IUIAutomation6>() {
            unsafe {
                let _ =
                    auto6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
                let _ = auto6.SetConnectionTimeout(timeout_ms);
                let _ = auto6.SetTransactionTimeout(timeout_ms);
            }
        }
        Some(Self {
            automation: uiautomation::UIAutomation::from(automation),
            _com: com,
        })
    }
}

/// Runs all built-in Wave A / Wave B adapters within `timeout_ms` budget (default 1500ms).
pub fn collect_deep_adapter_outputs(ctx: AdapterContext, timeout_ms: u64) -> Vec<AdapterOutput> {
    let (tx, rx) = mpsc::channel::<Vec<AdapterOutput>>();

    if std::thread::Builder::new()
        .name("dsb-adapters".to_string())
        .spawn(move || {
            let mut list = Vec::new();
            let uia_forbidden = is_uia_forbidden_context(&ctx);

            if !uia_forbidden {
                if explorer::matches(&ctx) {
                    if let Some(o) = explorer::run(&ctx) {
                        list.push(o);
                    }
                }
                if browser::matches(&ctx) {
                    if let Some(o) = browser::run(&ctx) {
                        list.push(o);
                    }
                }
                if ide::matches(&ctx) {
                    if let Some(o) = ide::run(&ctx) {
                        list.push(o);
                    }
                }
                if terminal::matches(&ctx) {
                    if let Some(o) = terminal::run(&ctx) {
                        list.push(o);
                    }
                }
                if office::matches(&ctx) {
                    if let Some(o) = office::run(&ctx) {
                        list.push(o);
                    }
                }
                if visio_com::matches(&ctx) {
                    if let Some(o) = visio_com::try_visio_adapter(&ctx) {
                        list.push(o);
                    }
                }
                if pdf::matches(&ctx) {
                    if let Some(o) = pdf::try_pdf_adapter(&ctx) {
                        list.push(o);
                    }
                }
            }

            // Strictly non-UIA deep adapters (safe even for `UiaPolicy::Forbidden` apps such as
            // SolidWorks and Blender, plus AutoCAD via persistent COM / cmdline / title parsing).
            if solidworks::matches(&ctx) {
                if let Some(o) = solidworks::run(&ctx) {
                    list.push(o);
                }
            }
            if autocad_com::matches(&ctx) {
                if let Some(o) = autocad_com::try_autocad_adapter(&ctx) {
                    list.push(o);
                }
            }

            let wb = wave_b::run_all_wave_b(&ctx);
            list.extend(wb);

            let _ = tx.send(list);
        })
        .is_err()
    {
        return Vec::new();
    }

    match rx.recv_timeout(Duration::from_millis(timeout_ms.max(300))) {
        Ok(outputs) => outputs,
        Err(_) => {
            log::warn!("Deep app adapter enrichment timed out after {timeout_ms}ms");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_context_default_and_output_checkpoint_a_fields_work() {
        let ctx = AdapterContext::default();
        assert_eq!(ctx.hwnd, 0);
        assert!(ctx.elements.is_empty());
        assert!(ctx.selection_bbox.is_none());
        assert_eq!(ctx.gesture, PickGestureKind::Tap);
        assert!(!ctx.is_red_doodle);

        let mut out = AdapterOutput::new("ppt");
        assert!(out.display_name.is_none());
        assert!(out.geometry.is_none());
        assert!(out.cua_hint.is_none());

        let base_json = serde_json::to_value(&out).unwrap();
        assert!(base_json.get("display_name").is_none());
        assert!(base_json.get("geometry").is_none());
        assert!(base_json.get("cua_hint").is_none());

        out.display_name = Some("PPT·第4页".to_string());
        out.geometry = Some(CapturedGeometry::RotatedRect {
            cx: 400.0,
            cy: 300.0,
            w: 200.0,
            h: 100.0,
            angle_deg: 12.5,
        });
        out.cua_hint = Some(CuaTargetHint {
            pid: 9001,
            hwnd: 65536,
            ..CuaTargetHint::default()
        });
        let rich_json = serde_json::to_value(&out).unwrap();
        assert_eq!(rich_json["display_name"], "PPT·第4页");
        assert_eq!(rich_json["geometry"]["shape"], "rotated_rect");
        assert_eq!(rich_json["cua_hint"]["delivery_mode"], "background");
    }

    #[test]
    fn collect_deep_adapter_outputs_runs_pdf_exactly_once_and_registers_visio() {
        let mut pdf_ctx = AdapterContext::default();
        pdf_ctx.proc_meta.exe_name = "sumatrapdf.exe".to_string();
        pdf_ctx.proc_meta.cmdline =
            r#""C:\Apps\SumatraPDF.exe" "D:\Papers\论文.pdf" -page 3"#.to_string();
        pdf_ctx.window_title = "论文.pdf - SumatraPDF".to_string();

        let outputs = collect_deep_adapter_outputs(pdf_ctx, 1500);
        let pdf_outputs: Vec<&AdapterOutput> =
            outputs.iter().filter(|o| o.adapter == "pdf").collect();
        assert_eq!(
            pdf_outputs.len(),
            1,
            "collect_deep_adapter_outputs must invoke pdf adapter exactly once (no wave_b duplicate)"
        );
        assert_eq!(pdf_outputs[0].display_name.as_deref(), Some("论文.pdf·第3页"));

        let mut visio_ctx = AdapterContext::default();
        visio_ctx.proc_meta.exe_name = "visio.exe".to_string();
        visio_ctx.window_class = "VISIOA".to_string();
        visio_ctx.window_title = "架构图.vsdx - Visio".to_string();
        assert!(visio_com::matches(&visio_ctx));
    }

    #[test]
    fn collect_deep_adapter_outputs_runs_autocad_once_and_enforces_zero_uia_for_blender_and_sw() {
        // 1. AutoCAD: `autocad_com` executes strictly once (zero legacy `wave_b` "cad" duplicate).
        let mut acad_ctx = AdapterContext::default();
        acad_ctx.proc_meta.exe_name = "acad.exe".to_string();
        acad_ctx.proc_meta.cmdline =
            r#""C:\Program Files\Autodesk\AutoCAD 2024\acad.exe" "D:\CAD\厂房平面图.dwg""#
                .to_string();
        acad_ctx.window_title = "Autodesk AutoCAD 2024 - [D:\\CAD\\厂房平面图.dwg]".to_string();
        assert!(!is_uia_forbidden_context(&acad_ctx));

        let acad_outputs = collect_deep_adapter_outputs(acad_ctx, 3500);
        let cad_outputs: Vec<&AdapterOutput> = acad_outputs
            .iter()
            .filter(|o| o.adapter == "autocad" || o.adapter == "cad")
            .collect();
        assert_eq!(
            cad_outputs.len(),
            1,
            "collect_deep_adapter_outputs must run AutoCAD adapter exactly once (no wave_b duplicate)"
        );
        assert_eq!(cad_outputs[0].adapter, "autocad");
        assert_eq!(
            cad_outputs[0].display_name.as_deref(),
            Some("AutoCAD·厂房平面图.dwg")
        );
        assert!(cad_outputs[0]
            .lines
            .iter()
            .any(|l| l.contains(r"D:\CAD\厂房平面图.dwg")));

        // 2. Blender: strictly zero-UIA even if an element mentions "Terminal"; still extracts `.blend`.
        let mut blender_ctx = AdapterContext::default();
        blender_ctx.proc_meta.exe_name = "blender.exe".to_string();
        blender_ctx.proc_meta.cmdline =
            r#""C:\Program Files\Blender Foundation\Blender 4.2\blender.exe" "D:\Scenes\mecha.blend""#
                .to_string();
        blender_ctx.window_class = "GHOST_WindowClass".to_string();
        blender_ctx.window_title = "Blender [D:\\Scenes\\mecha.blend]".to_string();
        blender_ctx.primary_element = Some(UiaElementInfo {
            name: "Toggle System Terminal".to_string(),
            control_type: "Button".to_string(),
            ..Default::default()
        });
        assert!(
            is_uia_forbidden_context(&blender_ctx),
            "blender.exe must always be classified UIA-forbidden"
        );
        let blender_outputs = collect_deep_adapter_outputs(blender_ctx, 1500);
        assert!(
            blender_outputs.iter().all(|o| o.adapter != "terminal"),
            "UIA-capable adapters like terminal must NEVER run for blender.exe"
        );
        let engine_out = blender_outputs
            .iter()
            .find(|o| o.adapter == "engine")
            .expect("blender.exe must still receive non-UIA wave_b engine output");
        assert!(engine_out
            .lines
            .iter()
            .any(|l| l == r"blender_file: D:\Scenes\mecha.blend"));
        assert_eq!(engine_out.badge.as_deref(), Some("mecha.blend"));

        // 3. SolidWorks: strictly UIA-forbidden.
        let mut sw_ctx = AdapterContext::default();
        sw_ctx.proc_meta.exe_name = "SLDWORKS.exe".to_string();
        assert!(is_uia_forbidden_context(&sw_ctx));

        // 4. Photoshop: extracts `.psd` design context via wave_b devtools adapter.
        let mut ps_ctx = AdapterContext::default();
        ps_ctx.proc_meta.exe_name = "photoshop.exe".to_string();
        ps_ctx.proc_meta.cmdline =
            r#""C:\Program Files\Adobe\Photoshop\Photoshop.exe" "D:\Design\banner.psd""#
                .to_string();
        ps_ctx.window_title = "banner.psd @ 100% (RGB/8) - Adobe Photoshop".to_string();
        let ps_outputs = collect_deep_adapter_outputs(ps_ctx, 1500);
        let ps_out = ps_outputs
            .iter()
            .find(|o| o.adapter == "devtools")
            .expect("photoshop.exe must emit wave_b devtools output");
        assert!(ps_out
            .lines
            .iter()
            .any(|l| l == r"photoshop_file: D:\Design\banner.psd"));
        assert_eq!(ps_out.badge.as_deref(), Some("banner.psd"));
    }
}
