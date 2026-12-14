use crate::config::AppConfig;
use crate::elevation::is_elevated;
use crate::state::StateEvent;
use crate::AppShared;
use anyhow::Result;
use std::os::windows::process::CommandExt;
use std::process::Command;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const TASK_NAME: &str = "AnythingToPrompt";
const RUN_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

pub struct TrayHandles {
    pub update_item: MenuItem<tauri::Wry>,
    pub webcodex_auto_submit_item: CheckMenuItem<tauri::Wry>,
    pub autostart_item: CheckMenuItem<tauri::Wry>,
    pub admin_item: CheckMenuItem<tauri::Wry>,
}

pub fn apply_autostart_setting(enable: bool) -> Result<()> {
    let canonical = AppConfig::runtime_exe_path();
    let exe = if canonical.is_file() {
        canonical
    } else {
        std::env::current_exe()?
    };
    apply_autostart_setting_for_exe(enable, &exe)
}

pub fn apply_autostart_setting_for_exe(enable: bool, exe: &std::path::Path) -> Result<()> {
    let exe_str = exe.to_string_lossy().to_string();

    if enable {
        if is_elevated() {
            let tr = format!("\"{exe_str}\"");
            let status = Command::new("schtasks.exe")
                .args([
                    "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONLOGON", "/RL", "HIGHEST",
                    "/F",
                ])
                .creation_flags(CREATE_NO_WINDOW.0)
                .status();
            if let Ok(st) = status {
                if st.success() {
                    let _ = Command::new("reg.exe")
                        .args(["delete", RUN_REG_KEY, "/v", TASK_NAME, "/f"])
                        .creation_flags(CREATE_NO_WINDOW.0)
                        .status();
                    return Ok(());
                }
            }
        }

        let quoted = format!("\"{exe_str}\"");
        let reg_status = Command::new("reg.exe")
            .args([
                "add",
                RUN_REG_KEY,
                "/v",
                TASK_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &quoted,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW.0)
            .status()?;
        if !reg_status.success() {
            anyhow::bail!(
                "reg.exe add {} failed with status {:?}",
                RUN_REG_KEY,
                reg_status.code()
            );
        }
    } else {
        let st_del = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .status();
        if matches!(st_del, Ok(ref s) if !s.success()) {
            if matches!(
                Command::new("schtasks.exe")
                    .args(["/Query", "/TN", TASK_NAME])
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .status(),
                Ok(s) if s.success()
            ) {
                anyhow::bail!("failed to remove scheduled task {}", TASK_NAME);
            }
        }
        let reg_del = Command::new("reg.exe")
            .args(["delete", RUN_REG_KEY, "/v", TASK_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .status();
        if matches!(reg_del, Ok(ref s) if !s.success()) {
            if matches!(
                Command::new("reg.exe")
                    .args(["query", RUN_REG_KEY, "/v", TASK_NAME])
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .status(),
                Ok(s) if s.success()
            ) {
                anyhow::bail!("failed to remove HKCU Run autostart entry {}", TASK_NAME);
            }
        }
    }
    Ok(())
}

fn format_update_menu_label() -> String {
    let st = crate::updater::get_cached_status();
    if st.checking {
        return "正在检查更新…".to_string();
    }
    if st.has_update {
        if let Some(latest) = st.latest_version.as_deref() {
            return format!("发现新版本 {latest}（点击更新）");
        }
    }
    format!("检查更新（当前 v{}）", st.current_version)
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<TrayHandles> {
    let cfg = app
        .state::<AppShared>()
        .config
        .lock()
        .map(|c| c.clone())
        .unwrap_or_default();

    let toggle_item = MenuItem::with_id(
        app,
        "toggle",
        "显示 / 隐藏悬浮条",
        true,
        None::<&str>,
    )?;
    let settings_item = MenuItem::with_id(app, "open_settings", "设置…", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let webcodex_auto_submit_item = CheckMenuItem::with_id(
        app,
        "webcodex_auto_submit",
        "WebCodex 注入后自动发送",
        true,
        cfg.webcodex_auto_submit,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let update_item = MenuItem::with_id(
        app,
        "check_update",
        format_update_menu_label(),
        true,
        None::<&str>,
    )?;

    // Submenu: 维护与工具（低频实用工具折叠收纳）
    let reset_pos_item = MenuItem::with_id(
        app,
        "reset_bar_pos",
        "恢复悬浮条默认位置（居中）",
        true,
        None::<&str>,
    )?;
    let restart_webcodex_item = MenuItem::with_id(
        app,
        "restart_webcodex",
        "重启 WebCodex 桥接（7750/3006）",
        true,
        None::<&str>,
    )?;
    let reconnect_item = MenuItem::with_id(app, "reconnect", "重新连接 DSH", true, None::<&str>)?;
    let m_sep1 = PredefinedMenuItem::separator(app)?;
    let autostart_item = CheckMenuItem::with_id(
        app,
        "autostart",
        "开机自动启动",
        true,
        cfg.autostart,
        None::<&str>,
    )?;
    let admin_item = CheckMenuItem::with_id(
        app,
        "prefer_admin",
        "优先以管理员权限启动",
        true,
        cfg.prefer_admin,
        None::<&str>,
    )?;
    let m_sep2 = PredefinedMenuItem::separator(app)?;
    let open_cap_item = MenuItem::with_id(app, "open_captures", "打开截图目录", true, None::<&str>)?;
    let open_logs_item = MenuItem::with_id(app, "open_logs", "打开日志目录", true, None::<&str>)?;
    let open_cfg_item = MenuItem::with_id(app, "open_config", "打开配置文件", true, None::<&str>)?;

    let tools_submenu = Submenu::with_items(
        app,
        "维护与工具",
        true,
        &[
            &reset_pos_item,
            &restart_webcodex_item,
            &reconnect_item,
            &m_sep1,
            &autostart_item,
            &admin_item,
            &m_sep2,
            &open_cap_item,
            &open_logs_item,
            &open_cfg_item,
        ],
    )?;

    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Anything-to-Prompt", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_item,
            &settings_item,
            &sep1,
            &webcodex_auto_submit_item,
            &sep2,
            &update_item,
            &tools_submenu,
            &sep3,
            &quit_item,
        ],
    )?;

    let webcodex_auto_submit_clone = webcodex_auto_submit_item.clone();
    let autostart_clone = autostart_item.clone();
    let admin_clone = admin_item.clone();

    let mut builder = TrayIconBuilder::with_id("dsb-tray")
        .menu(&menu)
        .tooltip(format!("Anything-to-Prompt v{}", env!("CARGO_PKG_VERSION")))
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "toggle" => {
                crate::dispatch_state_event(app_handle, StateEvent::TrayToggle);
            }
            "open_settings" => {
                crate::open_or_focus_settings_window(app_handle, None);
            }
            "webcodex_auto_submit" => {
                let checked = webcodex_auto_submit_clone.is_checked().unwrap_or(false);
                if let Ok(mut c) = app_handle.state::<AppShared>().config.lock() {
                    c.webcodex_auto_submit = checked;
                    let _ = c.save();
                }
                refresh_tray_status(app_handle);
                let _ = app_handle.emit("app:settings-changed", ());
            }
            "check_update" => {
                crate::trigger_update_check(app_handle.clone(), true);
            }
            "reset_bar_pos" => {
                if let Some(bar_win) = app_handle.get_webview_window("bar") {
                    crate::window::push_bar_lifecycle(
                        &bar_win,
                        "reset-anchor",
                        serde_json::Value::Null,
                    );
                }
            }
            "restart_webcodex" => {
                let app_clone = app_handle.clone();
                std::thread::spawn(move || {
                    let ops = app_clone
                        .try_state::<AppShared>()
                        .and_then(|s| s.config.lock().ok().and_then(|c| c.webcodex_ops_script.clone()));
                    match crate::webcodex::restart_bridge(ops.as_deref()) {
                        Ok(st) => {
                            let msg = if st.active {
                                format!("WebCodex 桥接已就绪（7750/3006 在线，{} 个项目）", st.project_count)
                            } else {
                                "WebCodex 桥接重启完成，但服务尚未全部就绪，请检查日志".to_string()
                            };
                            crate::notify::show_windows_toast("WebCodex 桥接", msg);
                        }
                        Err(err) => {
                            crate::notify::show_windows_toast(
                                "WebCodex 桥接重启失败",
                                err,
                            );
                        }
                    }
                });
            }
            "reconnect" => {
                crate::trigger_dsh_reconnect(app_handle.clone());
            }
            "autostart" => {
                let checked = autostart_clone.is_checked().unwrap_or(false);
                if let Ok(mut c) = app_handle.state::<AppShared>().config.lock() {
                    c.autostart = checked;
                    let _ = c.save();
                }
                if let Err(e) = apply_autostart_setting(checked) {
                    log::warn!("apply_autostart_setting failed: {e}");
                }
                let _ = app_handle.emit("app:settings-changed", ());
            }
            "prefer_admin" => {
                let checked = admin_clone.is_checked().unwrap_or(true);
                if let Ok(mut c) = app_handle.state::<AppShared>().config.lock() {
                    c.prefer_admin = checked;
                    let _ = c.save();
                }
                let _ = app_handle.emit("app:settings-changed", ());
            }
            "open_config" => {
                let p = AppConfig::config_path();
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = Command::new("explorer.exe").arg(&p).spawn();
            }
            "open_logs" => {
                let dir = AppConfig::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = Command::new("explorer.exe").arg(&dir).spawn();
            }
            "open_captures" => {
                let dir = AppConfig::captures_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = Command::new("explorer.exe").arg(&dir).spawn();
            }
            "quit" => {
                crate::perform_explicit_user_quit(app_handle);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if crate::was_recently_hidden_by_outside_click(app, 350) {
                    return;
                }
                crate::dispatch_state_event(app, StateEvent::TrayToggle);
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _tray = builder.build(app)?;
    Ok(TrayHandles {
        update_item,
        webcodex_auto_submit_item,
        autostart_item,
        admin_item,
    })
}

pub fn refresh_tray_status(app: &AppHandle) {
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };
    let cfg = shared
        .config
        .lock()
        .map(|c| c.clone())
        .unwrap_or_default();
    let update_label = format_update_menu_label();
    let st = crate::updater::get_cached_status();
    let tooltip = if st.has_update {
        format!(
            "Anything-to-Prompt v{} · 发现新版本 {}",
            st.current_version,
            st.latest_version.as_deref().unwrap_or("")
        )
    } else {
        format!("Anything-to-Prompt v{}", st.current_version)
    };
    if let Some(tray) = app.tray_by_id("dsb-tray") {
        let _ = tray.set_tooltip(Some(tooltip));
    }
    if let Ok(guard) = shared.tray_handles.lock() {
        if let Some(handles) = guard.as_ref() {
            let _ = handles.update_item.set_text(update_label);
            let _ = handles
                .webcodex_auto_submit_item
                .set_checked(cfg.webcodex_auto_submit);
            let _ = handles.autostart_item.set_checked(cfg.autostart);
            let _ = handles.admin_item.set_checked(cfg.prefer_admin);
        }
    };
}
