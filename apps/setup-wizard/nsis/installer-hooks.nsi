; Anything-to-Prompt Setup Wizard — NSIS Outer Installer Hooks
; UTF-8 (no BOM) · Compatible with Tauri v2 `bundle.windows.nsis.installerHooks`
;
; Role & Safety Boundary:
; 1. The NSIS outer shell extracts `atp-setup-wizard.exe` and optional modular scripts into `$INSTDIR`
;    under `CurrentUser` scope (`%LOCALAPPDATA%`), requiring zero elevation by default.
; 2. Welcome & Finish page copy guides users to launch `ATP Setup Wizard`, choose between:
;    - Minimal Mode (installs `anything-to-prompt.exe` only, zero AI client config writes)
;    - Full Mode (guided ecosystem setup + backup-first MCP config merge + isolated DSH bundle)
;    and on Step 4 optionally open the DeepSeek Harness workbench (`http://127.0.0.1:3080`)
;    and launch the ATP companion floating bar (Double-tap Ctrl to summon / Hold Ctrl to pick).
; 3. Strictly NEVER touches `$PROFILE\.dsh\profiles\web\package.json` or `cordis.patch.yml`.

!ifndef MUI_WELCOMEPAGE_TITLE
  !define MUI_WELCOMEPAGE_TITLE "欢迎使用 Anything-to-Prompt 安装引导外壳"
!endif

!ifndef MUI_WELCOMEPAGE_TEXT
  !define MUI_WELCOMEPAGE_TEXT "本程序将为您部署轻量级「Anything-to-Prompt 安装向导」(ATP Setup Wizard)。$\r$\n$\r$\n外层解压完成后将自动进入 4 步图形化引导界面：$\r$\n  • 极简模式：仅安装核心悬浮条，零改动任何 AI 客户端配置；$\r$\n  • 开箱全能模式：智能检测 Office / WPS / SOLIDWORKS / AutoCAD，自动备份并配齐生态 MCP 插件与独立 DSH 扩展包。"
!endif

!ifndef MUI_FINISHPAGE_SHOWREADME_TEXT
  !define MUI_FINISHPAGE_SHOWREADME_TEXT "完成后在向导第 4 步可一键打开 DeepSeek Harness 登录页并启动 ATP 悬浮条"
!endif

!macro NSIS_HOOK_PREINSTALL
  DetailPrint "正在准备 Anything-to-Prompt 安装引导工作目录..."
  IfFileExists "$LOCALAPPDATA\AnythingToPrompt\bin\anything-to-prompt.exe.old.*" 0 +2
    Delete "$LOCALAPPDATA\AnythingToPrompt\bin\anything-to-prompt.exe.old.*"
  IfFileExists "$LOCALAPPDATA\AnythingToPrompt\bin\atp-codex-bridge.exe.old.*" 0 +2
    Delete "$LOCALAPPDATA\AnythingToPrompt\bin\atp-codex-bridge.exe.old.*"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "ATP Setup Wizard 部署完成。"
  DetailPrint "下一步：启动向导选择「极简模式」或「开箱全能模式」，并在完成页一键打开 DSH 工作台 (http://127.0.0.1:3080) 与 ATP 悬浮条（双击 Ctrl 唤出）。"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "正在准备卸载 ATP Setup Wizard 引导器（保留您的个人 AI 客户端配置与独立 DSH 扩展包）..."
  ReadRegStr $0 HKCU "Environment" "CODEX_CLI_PATH"
  StrCmp $0 "$LOCALAPPDATA\AnythingToPrompt\bin\atp-codex-bridge.exe" 0 +3
    DeleteRegValue HKCU "Environment" "CODEX_CLI_PATH"
    SendMessage 0xffff 0x001A 0 "STR:Environment" /TIMEOUT=2000
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  IfFileExists "$LOCALAPPDATA\AnythingToPrompt\bin\anything-to-prompt.exe.old.*" 0 +2
    Delete "$LOCALAPPDATA\AnythingToPrompt\bin\anything-to-prompt.exe.old.*"
  IfFileExists "$LOCALAPPDATA\AnythingToPrompt\bin\atp-codex-bridge.exe.old.*" 0 +2
    Delete "$LOCALAPPDATA\AnythingToPrompt\bin\atp-codex-bridge.exe.old.*"
  IfFileExists "$PROFILE\.gemini\config\plugins\anything-to-prompt-sync\plugin.json" 0 +2
    RMDir /r "$PROFILE\.gemini\config\plugins\anything-to-prompt-sync"
  DetailPrint "ATP Setup Wizard 外壳已移除。如需同时清理核心二进制，可执行向导内置一键卸载。"
!macroend
