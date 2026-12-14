use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Escapes special characters for Windows Toast XML text nodes.
pub fn escape_toast_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Shows a non-intrusive Windows 10/11 native Toast notification in the bottom-right corner
/// on a detached background thread (never steals foreground focus, never blocks callers).
pub fn show_windows_toast(title: impl Into<String>, body: impl Into<String>) {
    let title = title.into();
    let body = body.into();
    if title.trim().is_empty() && body.trim().is_empty() {
        return;
    }
    std::thread::Builder::new()
        .name("atp-win-toast".into())
        .spawn(move || {
            let t_xml = escape_toast_xml(title.trim());
            let b_xml = escape_toast_xml(body.trim());
            let ps_script = format!(
                r#"$ErrorActionPreference = 'SilentlyContinue'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast duration="short"><visual><binding template="ToastGeneric"><text>{t_xml}</text><text>{b_xml}</text></binding></visual></toast>')
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
$appId = 'io.anythingtoprompt.desktop'
try {{
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)
}} catch {{
  $fallback = '{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\WindowsPowerShell\v1.0\powershell.exe'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($fallback).Show($toast)
}}"#
            );
            let res = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    &ps_script,
                ])
                .creation_flags(CREATE_NO_WINDOW.0)
                .status();
            if let Err(err) = res {
                log::warn!("[NOTIFY] failed to dispatch Windows Toast: {err}");
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_toast_xml_handles_entities_and_newlines() {
        assert_eq!(
            escape_toast_xml("任务 <完成> & \"验收\"\nOK"),
            "任务 &lt;完成&gt; &amp; &quot;验收&quot; OK"
        );
    }
}
