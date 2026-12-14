# 修复日志

按版本倒序记录每次修复的**症状 → 根因 → 改动位置 → 回滚方法**。回滚时不必再拿两个 commit 对比 diff，直接看对应条目即可。

每条记录的「改动位置」给出文件与符号名（附当次提交时的行号，后续改动会让行号漂移，以符号名为准）。

---

## v0.17.1 · WebCodex-MCP 网页端一等 Harness 适配

### 症状

在 Edge/Chrome 网页版 Gemini / Google AI Studio 中通过 WebCodex-MCP 协作时，Anything-to-Prompt 尚未提供原生通道，且 WebCodex-MCP 的 `webcodex-media-facade` 严格禁止读取注册项目根目录之外的路径（`atp.ctx/1` 路由树、拾取截图和外部附件位于 `%LOCALAPPDATA%` 或其他目录时无法被网页端直接读取）。

### 根因

- 现有 4 套一等 Harness（Antigravity / Codex / DSH / Claude Code）均面向本地桌面或 CLI 客户端，未发现 `%APPDATA%\webcodex\environment\project-registry\*.toml` 注册项目，也未适配 `~pN` 项目内相对路径约束。
- WebCodex-MCP 依赖本机 `127.0.0.1:7750` 与 `localhost:3006` 桥接端口，端口偶发断连时缺少在面板内直接查看状态与一键重启的入口。

### 改动位置与验证

- 新增 [webcodex.rs](../apps/desktop/src-tauri/src/webcodex.rs)：实现项目注册表发现（`list_projects` 按文件名排序映射 `~p1`/`~p2`）、7750/3006/17755 状态探测与 `mcp-ops.ps1 -Action restart -NoPause` 重启（`inspect_bridge_status`/`restart_bridge`）、实时 AI 标签页同步（`list_extension_ai_tabs`）、项目内 `.atp-bridge/<turn_id>/` 自动镜像与 `.gitignore` 防污染/轮转清理（`mirror_router_to_project`），以及复用 MCP SuperAssistant G 原生聊天输入通道（`adapter.insertText` / `attachMediaFiles` / `submitForm`）的无焦直注投递（`deliver_via_extension_bridge`）。
- 接入 `lib.rs`、`config.rs`、`quick_sessions.rs` 并将 `app_settings_action` 升级为异步阻塞派发以复用已有 capability，不新增 Tauri 命令。
- 前端更新 `commandMatrix.ts`、`brandThemes.ts`、`CompanyLogos.tsx`、`motionConfig.ts`、`harnessSyncPolicy.ts`、`tauriBridge.ts`、`DesktopBarApp.tsx`、`FourSchemes.tsx`、`SixColumnPanel.tsx` 与单测（`brandThemes.test.ts`、`tauriBridge.test.ts`），在 7 列面板提供实时端口状态与“一键重启修复”按钮。详见 ADR-026。
- 修复透明选区覆盖层（`window.rs` 的 `init_overlay_window`/`position_and_show_overlay`、`lib.rs` 的 `resolve_overlay_capture_exclusion` 与 `captures.rs` 的临时排除守卫、`overlay.js`）：同步 `overlay_win.show()` 激活 WebView2 与 DWM 分层属性，并让覆盖层跟随 `hideFromScreenCapture` 设置（默认 `WDA_NONE`，仅在内部 `BitBlt` 瞬间临时避让），彻底修复 UU 远程（GameViewer）/录屏下蓝框与红线不可见问题。
- 新增右下角托盘精简右键菜单（`tray.rs`，含 `WebCodex 注入后自动发送` 开关）、每次启动自动查更与一键下载替换（`updater.rs`）、Windows 原生 Toast 通知（`notify.rs`）、独立图形化设置窗口（`SettingsWindowApp.tsx` + `capabilities/settings-local.json`），以及快捷对话打开即并行拉取全 Harness 原生最近对话并按各家实际活跃时间排序（收藏置顶，`mergeDefaultQuickRows` + `normalizeRecencyMs`）。
- 修复悬浮条切换横/竖版时未发送文字丢失问题（`inlineComposerModel.ts` 的 `planRestoredDraftTokens` + `InlineCapsuleComposer.tsx` 的 `DRAFT_SEGMENTS_BY_RUNTIME` 与 `buildRestoredDraftNodes`）：按 `HarnessRuntime` 实例缓存分段草稿并在重挂首帧还原，完整保留未发文字、换行与胶囊交错顺序。
- 修复选择模式下按住 `Ctrl` 滚轮缩放与中键点击变 `Ctrl+左键` 新标签打开的问题（`hooks.rs` 的 `inject_ctrl_stripped_mouse`、`suppress_ctrl_now`、`should_intercept_wheel_in_pick_mode`、`SyntheticCtrlUpTracker`）：统一在滚轮、中键按下/抬起、右键短按前后全程复检并压制被键盘连发反弹的 `Ctrl`（按下与抬起均二次压制，抑制窗延长至 180–220ms），同时屏蔽选择模式下的残留原生中键事件并识别远程桌面真实 `Ctrl` 抬起防止粘键。
- 新增选择模式蓝框/红线动态可见性守护（[overlay_marks.rs](../apps/desktop/src-tauri/src/pick/overlay_marks.rs) + `overlay.js` 的 `pen:picked_visibility`）：选择模式下中键切页/滚轮翻页/窗口最小化缩放/其他窗口遮挡时，自动按窗口标题、矩形、5 点遮挡及 16×16 像素指纹隐藏不可见的旧蓝框与红线（不删除已拾取胶囊，切回原页可自动恢复）。

### 回滚方法

回退本次提交并重新运行 `npm run build`、`npm run gate` 与 `npm run build:release`；已镜像到目标项目下的 `.atp-bridge/` 目录已自带 `.gitignore`（`*`），可直接删除，不影响任何原项目文件。

## v0.17.0 · 快捷对话可靠性、目录性能与小屏交互

### 症状

搜索管道断开后仍等待，别名编辑取消失效，后台对话可能持续标记未读。大量历史对话增加首屏渲染和重复查询开销。

### 根因

- Windows 本地字节管道实验中，空闲和对端关闭都曾返回 Ok(0)。旧的读取路径会等到超时，写缓冲满时直接失败。
- 在 540db7f 的横竖版模拟测试里，Esc 转移焦点触发失焦保存。提交确认前收到错误会丢失用户气泡。回复缓存淘汰后，本地未读覆盖外部运行状态。
- 快捷选择已校验目录，品牌切换效果又加载一次。旧版设置面板对当前工作区全部创建行，拼音查询重复转换相同标签。小窗口可用空间不足时菜单可能被裁剪。

### 改动位置与验证

- `goz_ipc.rs` 的 DeadlinePipe、send_frame 和本地管道测试覆盖短写、背压、延迟数据及断连。`search/paging.rs` 的 local_first 锁恢复与引擎一致。
- `DesktopBarApp.tsx` 的 releaseTurn、selectQuick、handleSendMessage 统一提交收尾，复用已校验目录。`quickSessions.ts`、`useQuickSessions.ts` 统一活动状态。第九个后台结果淘汰最初结果后仍可清除未读。
- `QuickSessionPicker.tsx` 把 Esc 与确认区分开，复用键盘监听，统一运行指示，限制弹窗边界，按需增量计算拼音。`SixColumnPanel.tsx` 分批加载。运行 `npm run test:quick-sessions` 验证一次跨端目录请求、千条数据首批 50 行、重复搜索无新增拼音请求、失败保留草稿及小视口。
- `quick_sessions.rs` 的 read_store、exchange 保留旧数组及显式 v1 格式，测试覆盖写入前出现新版本、未知字段和损坏文件。

### 回滚方法

回退本次提交并重新构建单文件 UI 和 EXE。保留用户原始 quick-sessions.json。若已使用显式版本对象，旧构建无法读取，应保留文件并使用兼容构建。无需修改客户端历史。

## v0.17.0 · 快捷对话与异步交互修复

### 症状

跨客户端寻找常用对话要逐列选择。快速切换容易恢复错误的旧会话。慢盘搜首屏与下一页可能使用不同排序。发送期间取消可能留下虚假用户气泡，失焦后不便重试。静止桌面从遮罩恢复时可能缺帧。

### 根因

旧的跨客户端选择逻辑优先恢复上一次选择。单个流式回调没有为后台任务保留归属。阻塞查询超时后仍可能完成，前端不知道首屏来自本地索引。提交等待时编辑器切换可编辑性。取帧后存储已空，暂停未重置发帧状态。

### 改动位置

- `QuickSessionPicker`、`useQuickSessions`、`quickSessions` 和 `quick_sessions.rs` 增加跨客户端收藏、最近、别名、排序、拼音和本地原子持久化。仅 bar 拥有两个新增命令的权限。
- `DesktopBarApp.selectQuick` 校验完整目标和客户端状态。`sessionTurns.ts` 根据任务 ID 隔离后台回复和审批。提交确认与异步取消同时校验任务、会话及分配的新 ID。编辑器在等待时拦截输入并保留焦点。
- `search/paging.rs` 对超时首屏固定后续来源。`goz_ipc.rs` 限制管道读取时间。`hooks.rs`、`window.rs` 合并提前到达的唤醒并跳过自发事件。`backdrop_stream.rs` 暂停失效并在恢复后刷新，前端按实际帧号确认。
- 多意图不强制排序，多路由说明保持一致。根据实时同步开关选择会话兜底校验间隔。详见 ADR-024 和代码索引。

### 回滚方法

回退本次快捷对话提交（含前端产物、Tauri 权限及锁文件），执行 `npm ci --prefix apps/desktop/ui`、`npm run build` 和 `npm run gate`。旧版本忽略独立的 quick-sessions.json，保留该文件即可在重新升级时恢复。无需改动四家客户端的对话数据库。

---

## v0.17.0 · 混合搜索分页、草稿确认、上下文路由与常驻开销

### 症状

- 搜索结果混排后翻页会遗漏本地或全盘候选。单个英文字母无命中后继续输入，可能仍看不到全盘结果。
- 路由文件写入失败时可能改发原始文本和图片。提交失败后编辑器与胶囊已清空。
- 静止时舞台仍每 16 ms 查询鼠标，收起时反复读取已有会话。动态玻璃每次取帧会复制完整像素数据。

### 根因

各索引独立跳过页面偏移，首页却会重排截断。单字符与多字符使用不同索引，空结果前缀没有区分。提交前清空编辑器，原生打包异常与预览共用降级分支。轮询不区分活动状态，帧响应从共享向量深复制，Canvas 再复制一次。

### 改动位置

- `search.rs` 与 `search/paging.rs` 的 `Snapshot`、`dispatch` 分别管理批次与异步调度。每个来源维护游标，结果按路径去重，已展示的批次不重排。缓存失效条件与超时规则见 ADR-023。前端仅在预览中保留前缀剪枝。
- `DesktopBarApp.handleSendMessage`、`FourSchemes` 和 `InlineCapsuleComposer.handleSubmit` 在确认后清除已提交的草稿。原生路由失败保留编辑内容。`context_tree.rs` 仅为已有节点发出读取建议，记录可核查的定位证据。
- `hooks.rs` 和 `window.rs` 的 `wake_stage_poller` 在鼠标或热区变化时唤醒舞台。Codex 与 Antigravity 闲置校验放宽到 8 秒。`backdrop_stream::take_latest_packet` 与 `LiquidGlassSvgDefs` 直接交付帧和像素视图。
- 回归覆盖混合批次、翻页、IPC 失败、本地回退、草稿增量、帧所有权与路由可用性。运行方法见 [代码索引](CODEBASE_INDEX.md)。

### 回滚方法

按本条标题定位分支提交，用 `git revert` 回退整组改动（含 Cargo 依赖、前后端协议和生成的 HTML），执行 `npm run build` 与 `npm run gate`。已有路由仍为 atp.ctx/1，无需迁移用户配置或对话。回退会恢复原始发送降级路径，路由异常时应暂停发送。

---

## v0.16.0+fullscreen-game-taskbar-occlusion-and-4edge — 全屏游戏/自动隐藏任务栏自适应贴边（方案 B 隐线）与上/下/左/右四边任务栏全闭环

### 症状

1. 在全屏/无边框全屏游戏场景下停靠到底部时，Windows 任务栏虽被游戏窗口遮挡，悬浮条仍保留 `48dip` 任务栏底部留白悬在半空；开启任务栏自动隐藏时也存在同样留白；
2. 用户将系统任务栏设为顶部、左侧或右侧时，悬浮条的拖拽偏移上限、QQ 式脱靠起跳坐标、边缘磁吸、`widthResize`、审批弹窗与边缘热区桥接未扣齐对应边任务栏，导致顶/左/右任务栏被轻微压入、吸边偏移或被热区误挡图标。

### 根因

1. `window.rs` 的 `query_taskbar_geometry` 只探测 `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` 是否可见，未沿桌面 Z-order 判断全屏窗口是否盖在任务栏之前，也未调用 `SHAppBarMessage(ABM_GETSTATE)` 检查 `ABS_AUTOHIDE`，且窗口子类未监听 `WM_SETTINGCHANGE` / 后台热区轮询未检测任务栏遮挡态跃迁；
2. `DockMotionShell.tsx`、`dockStateLogic.ts`、`DesktopBarApp.tsx` 的拖拽边界、脱靠、磁吸、热区桥接与审批浮层仍假定工作区只在底部扣 `taskbarHeightPx` 或仅使用全屏坐标。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增 `ZOrderWindowKind`、`is_taskbar_occluded_in_zorder`、`resolve_effective_taskbar`、`is_taskbar_auto_hide_enabled`、`query_monitor_fullscreen_occlusion`、`query_effective_taskbar_state`，在 `MonitorMetricsDip` 新增 `fullscreen_occluded`（同步更新 `lib.rs::bar_get_monitor_metrics` 回退值）；子类监听 `WM_SETTINGCHANGE`（`SPI_SETWORKAREA` / `wparam == 0`），并在 `start_stage_hit_poller` 每 ~256ms 仅在四边占位或 `fullscreen_occluded` 发生变化时推送 `stage-resynced`；补充 Z-order 遮挡与四边/自动隐藏归零单测；
- `apps/desktop/ui/src/tauriBridge.ts`：`MonitorMetricsDip` 新增 `fullscreenOccluded?: boolean`；
- `apps/desktop/ui/src/dockStateLogic.ts` & `dockStateLogic.test.ts`：`bridgeWindowRectToDockedEdge`（经 `collectActiveHitRectsFromSpecs`）只桥接到对应边可见任务栏内沿，不覆盖任务栏图标；`detectFloatingSnapCandidate` 支持 `workLeft/workTop/workRight/workBottom` 四边工作区磁吸并补充对应单测；
- `apps/desktop/ui/src/components/DockMotionShell.tsx` & `DesktopBarApp.tsx` & `motionConfig.ts`：全量四边任务栏扣除拖拽/脱靠/磁吸/调宽/响应式宽度上限与顶部细线留隙；按方案 B 在 `fullscreenOccluded && !expanded` 时完全隐藏 2px 贴边细线并立即清空边栏热区（全屏中仍可双击 Ctrl 贴紧真正屏边唤出，按 `Win` 键或退出游戏后自动恢复）；审批弹窗避让右下双边任务栏；同步 `apps/desktop/src/bar-ui.html`。

### 回滚方法

- 在未提交前对上述文件执行 `git checkout -- ...` 还原并重跑 `npm run build` 与 `npm run gate`。

---

## v0.16.0+audit-remediation-security-protocol-cleanup — 六维代码审计闭环：安全加固、单文件锁表、`--uninstall`、DSH 0.2.3 协议对齐与大规模减法治理

### 症状

1. Tauri capability（`local.json`/`remote.json`）授权过宽、部分命令参数/管道/Shell 调用存在注入或路径边界隐患，且单测与 UI 构建产物中混入本机个人路径信息或模拟器入口；
2. 单文件分发构建缺少外部助手 SHA-256 锁表与 `--uninstall` 完整卸载入口，首次启动助手解压与插件同步在 `.setup()` 中同步阻塞；
3. `@local/anything-to-prompt` DSH 插件残留废弃 Twin 路由并直接改写 `~/.dsh/profiles/web/`，`.ps1` 脚本包含非 ASCII 字符并在 PowerShell 5.1 存在兼容隐患；
4. 仓库残留已退役 `orchestrator/`、`harnesses/`、`harness_registry.rs`、`control-strip.*`、`tools/ui_overlap_gate.py` 与 41 个不再使用的 Tauri 命令及死拾取分支。

### 根因

- 历史演进阶段从旧版窗口编排架构、多文件安装向导与 DSH 旧版 WebUI 协议逐步切换至全舞台单文件架构时，未同步完成 Capability 收紧、协议切换、脚本清理与死代码删除，也未将构建一致性与脚本 AST 检查纳入 `verify-completion-gate.mjs`。

### 改动位置

- **安全与权限边界**：移除 `capabilities/{local,remote}.json`，改为最小权限 `capabilities/bar-local.json`（30 命令）与 `overlay-local.json`（1 命令）并在 `lib.rs::all_tauri_commands_registered_in_build_manifest_and_local_capability` 强校验 1:1 相等；加固 `tauri.conf.json` CSP、`atpbackdrop` Origin 校验、`win32_util.rs` / `broker.rs` / `harness_sync.rs` 管道 SDDL 与原子写、`captures.rs` / `search.rs` / `pick/` 边界检查与脱敏、UI 构建与前端 `DesktopBarApp.tsx` / `SixColumnPanel.tsx` / `overlay.js` 竞态与缩放修复；
- **单文件与 `--uninstall` 闭环**：`runtime_bundle.rs`（`AtomicU64` 临时文件、`is_lock_or_sharing_error`、`resolve_runtime_helper`、`uninstall_all`）、`goz_ipc.rs`、`codex_bridge.rs`、`tray.rs`、`lib.rs`（新增 `--uninstall`、`plugin_sync` 开关门控、后台 `atp-first-run-setup` 线程）；新增 `scripts/runtime-assets.lock.json` 并加固 `scripts/build-single-exe.mjs` 与 `build.rs`；
- **DSH 0.2.3+ 与脚本加固**：重写 `packages/anything-to-prompt/{lib/index.js,lib/client.js,package.json,locale/*.json,docs/preview.svg}` 并新增 `docs/DETAIL.en.md`；更新 `plugin_sync.rs` 仅向 `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt\` 暂存独立 Bundle；删除 `scripts/install-plugin.ps1`，将 `scripts/install-{office,solidworks}-mcp.ps1` 重写为纯 ASCII 独立 Bundle 暂存并扩展 `scripts/test-install-scripts.ps1` 与 `scripts/build-ui-bundle.mjs`；
- **大规模减法与门禁升级**：删除 `orchestrator/`、`harnesses/`、`harness_registry.rs`、`tools/`、`public/`、`metadata.json`、`control-strip.{html,js}`、`apps/desktop/src/index.html`、41 个退役 Tauri 命令及 stale permission `.toml`、旧 `office.rs` COM 悬停、`rebrush.rs` 旧 `RebrushTracker`、`brush_scan.rs` Dose-2 自动点击爬虫、`.terminal-cursor-blink` 与 `clsx`/`tailwind-merge`；清洗 Rust 测试夹具个人路径并升级 `scripts/verify-ui-bundle.mjs`、`scripts/verify-completion-gate.mjs`（含 `G5c` / `G5d`）、`docs/CODEBASE_INDEX.md`、`docs/ADR.md`（新增 `ADR-022`）及 `README*.md`。

### 回滚方法

- 在未执行 `git commit` 前，可通过 `git checkout -- <path>` 与 `git clean` 按模块回退改动文件（或恢复已删文件）；对应 `ADR-022` 记录了本次能力边界与分发约定。

---

## v0.16.0+single-exe-zero-wizard-delivery — 退役图形化安装向导，升级为单文件自包含开箱即用 EXE

### 症状

1. `%LOCALAPPDATA%\AnythingToPrompt\bin\` 同时散落 `anything-to-prompt.exe`、`atp-codex-bridge.exe`、`atp-setup-wizard.exe`、`gozd.exe` 与无用 CLI `goz.exe` 共 5 个文件，且多步图形化安装向导增加小白用户心智负担。

### 根因

- 独立目录 `apps/setup-wizard/` 与桌面主程序分离分发；`goz.exe` 未在任何路径被调用却被一同滞留；主程序未内嵌运行时助手、也未在首次启动时静默完成快捷方式、开机自启、默认 Harness 与 Codex 桥接自动配置。

### 改动位置

- 移除 `apps/setup-wizard/`、`scripts/build-setup-wizard-ui.mjs`、`scripts/setup-modules/`；新增 `scripts/build-single-exe.mjs`（`package.json` `build:release`）；
- `apps/desktop/src-tauri/Cargo.toml` & `build.rs`：引入 `flate2` / `sha2`，新增 `emit_embedded_runtime_manifest` 按 `ATP_EMBED_RUNTIME_DIR` 编译期可选内嵌 `atp-codex-bridge.exe.gz` 与 `gozd.exe.gz`；
- 新增 `apps/desktop/src-tauri/src/runtime_bundle.rs` 并在 `lib.rs`、`config.rs`、`tray.rs`、`goz_ipc.rs`、`harness/codex_bridge.rs` 接入：`ensure_runtime_helpers_extracted`、`cleanup_legacy_bin_clutter`、`ensure_start_menu_shortcut`、`pick_best_initial_harness`、`maybe_auto_enable_codex_bridge`、`initial_setup_completed` / `codex_bridge_user_disabled`；
- 同步更新 `AGENTS.md`、`docs/CODEBASE_INDEX.md`、`docs/ADR.md`（新增 `ADR-021`，归档取代 `ADR-016`）。

### 回滚方法

- 从 git 历史还原 `apps/setup-wizard/`、`scripts/build-setup-wizard-ui.mjs`、`scripts/setup-modules/`，移除 `runtime_bundle.rs` 与 `build-single-exe.mjs` 并还原 `Cargo.toml` / `build.rs` / `config.rs` / `tray.rs` / `goz_ipc.rs` / `codex_bridge.rs` / `lib.rs` 对应段落与文档条目，重跑 `npm run gate`。

---

## v0.16.0+hollow-shell-backtrack-and-winrect-fix — 修复混合宿主窗口空壳 `Pane` 截胡导致多个按钮合在一起识别及 `win_rect_px` 负高度

### 症状

1. 在 Windows 11 任务栏（`Shell_TrayWnd`）等 Win32 遗留壳与 XAML Island 混合宿主窗口中拾取托盘区或任务栏按钮时，识别结果把多个图标合在一起锁定为整块 `TrayNotifyWnd`（`395×60`）或 `MSTaskSwWClass`（`165×60`）空壳 `Pane`，而无法命中各自独立的单个按钮；
2. `context_tree.rs` 输出的非零原点窗口 `cua.json` 中 `win_rect_px` 高度被错误减去 `y`（如 `[0, 1380, 2560, -1320]`）。

### 根因

1. `uia_logic::is_meaningful_drill_hit` 对携带 `name` 但零可见子节点的空壳 `Pane` 直接返回 `true`，在 `drill_deepest_light` 中截胡返回，阻断了向同级 XAML Island 兄弟树回溯；`is_dead_end_render_shell` 对 `Windows.UI.Input.InputSite.WindowClass` 无条件排到末尾且根层回溯仅限 3 路，`find_target_light` 回退 `root_hwnd` 时也未跳过刚失败的直击 `runtime_id`；
2. 无交互空壳 `Pane` 因面积 `< 55%` 被直接放行为 `HoverTargetKind::Element`，绕过了已启用的非阻塞 `MsaaHitMap` 细化；
3. `context_tree.rs::parse_cua_context` 将 `grounding.rs` 输出的 `rect_px=(x,y,w,h)` 误当作 `(l,t,r,b)` 做了 `r-l` / `b-t` 减法。

### 改动位置

- `apps/desktop/src-tauri/src/pick/uia_logic.rs`：新增 `MAX_ROOT_BACKTRACK_BRANCHES`、`is_xaml_island_host_class`、`is_hollow_container_control_type`（严格排除 `Group`/`Custom` 保护 Qt 按钮与卡片留白）、`has_any_visible_semantic_child`、`is_meaningful_drill_hit_with_hollow`、`rank_drill_candidates_for_depth` 及 2 条回归单测；
- `apps/desktop/src-tauri/src/pick/uia_fast.rs`：在 `LightDrillHit` / `FastUiaHoverResult` 透传 `is_hollow_container`，`drill_deepest_light` 区分实容器（弹窗留白不穿透）与空壳容器，根层允许 6 路回溯及跳过已失败的直击 `runtime_id` 并保留紧致兜底；
- `apps/desktop/src-tauri/src/pick/mod.rs`：新增 `should_refine_hollow_pane_via_msaa`、`should_replace_hollow_pane_with_msaa_entry`、`try_refine_hollow_pane_msaa` 在 Hover/Tap 命中无交互空壳 `Pane` 时尝试非阻塞 MSAA 细化，并补充单元测试；
- `apps/desktop/src-tauri/src/pick/context_tree.rs`：修复 `parse_cua_context` 对 `window: rect_px=(x,y,w,h)` 的直接赋值与单测断言。

### 回滚方法

- 还原 `uia_logic.rs`、`uia_fast.rs`、`pick/mod.rs`、`context_tree.rs` 中的上述改动段落并重跑 `npm run gate`。

---

## v0.15.0+calm-edge-breath-cadence — 舒缓贴边呼吸灯节奏与光带形态，提升从容感

### 症状

1. 收起态贴边把手在对话思考中呈现光学呼吸灯时，扫光节奏过快且首尾紧贴，视觉感受偏急促、缺少从容感。

### 根因

- `apps/desktop/ui/src/index.css` 中 `atpEdgeBreathSweepH` / `atpEdgeBreathSweepV` 使用 `0.85s linear infinite` 匀速紧贴循环，且光波遮罩（`39%..61%`）与白色高光核心（`43%..57%`、`rgba(255,255,255,0.96)`）偏窄偏锐。

### 改动位置

- `apps/desktop/ui/src/index.css`（`atpEdgeBreathSweepH`、`atpEdgeBreathSweepV`、`.atp-edge-breath-sweep-h/v`、`.atp-edge-breath-glint-h/v`）：周期放缓为 `2.6s` 并改用 `cubic-bezier(0.37, 0, 0.63, 1)` 缓入缓出曲线，在关键帧 `84%..100%` 保留约 `0.42s` 柔和静息气口，同时将扫光遮罩放宽至 `35%..65%`、高光核心柔化为 `40%..60%`（峰值 `rgba(255,255,255,0.84)`）；
- `apps/desktop/src/bar-ui.html`：同步重建前端单文件产物。

### 回滚方法

- 将 `apps/desktop/ui/src/index.css` 中上述关键帧与 `.atp-edge-breath-sweep-*` / `.atp-edge-breath-glint-*` 还原为 `0.85s linear infinite` 与原遮罩梯度，并重跑 `npm run build` 更新 `apps/desktop/src/bar-ui.html`。

---

## v0.14.0+atp-context-router-tree — 拾取上下文重构为 `atp.ctx/1` 单顶层路由树 + 选项 A + 四大 Harness 隐身/极简投递

### 症状

1. 拾取元素后发往 Agent 的消息携带大量 `[DSB-PICK]` / `[CUA-TARGET]` 英文诊断文本并将用户指令压在末尾，且残留旧代号 `DSB`；
2. 各类要素（UI 按钮、SolidWorks 3D 面/边/特征、音视频文件、Office 文档、选区涂鸦）缺少统一的 Agent-first 按需披露结构，且默认附带两张完整截图加重上下文负担。

### 根因

- 6 套后端拾取流程直接拼装面向人的冗余多行文本块，前端 `DesktopBarApp.tsx` 与 `inlineComposerModel.ts` 在提交时直接把整段 `promptText` 拼在用户输入前面并附带 `imagePaths`，未走各家 Harness 的原生上下文通道。

### 改动位置

- `apps/desktop/src-tauri/src/pick/context_tree.rs`、`pick/mod.rs`、`lib.rs`、`captures.rs`、`orchestrator/native_inject.rs`：新增 `atp.ctx/1` 机器原生路由树与 `build_turn_context_router` 命令，落盘紧凑单行 `turn-<id>/router.json` 及按需叶子文件（`semantic.json`、`cua.json`、`env.json`），视觉路径收进 `nodes.visual`（选项 A），`CaptureIndex` 回收整目录，并支持从 `router.json` 解析视觉路径；
- `apps/desktop/src-tauri/src/harness/transcript.rs`、`executors.rs`：新增 `context_router` 附件分流；Codex 通过 `turn/start.additionalContext` 隐身注入、Claude Code 通过 `--append-system-prompt` + `--add-dir` 隐身注入，Antigravity / DSH / ACP / Universal / `codex queue` 在用户指令后仅附 1 枚超短 `[📎 atp-context](file:///.../router.json)` 链接；
- `apps/desktop/ui/src/inlineComposerModel.ts`、`inlineComposerModel.test.ts`、`tauriBridge.ts`、`DesktopBarApp.tsx`、`apps/desktop/src/bar-ui.html`：行内胶囊标号统一为干净 `①`、`②`，提交时构建单顶层 `router.json` 并按选项 A 仅传 `context_router` 指针（保留非 Tauri 预览降级）。

### 回滚方法

- 移除 `pick/context_tree.rs` 与 `lib.rs::build_turn_context_router` 注册，还原 `transcript.rs`、`executors.rs`、`captures.rs`、`native_inject.rs`、`inlineComposerModel.ts`、`tauriBridge.ts`、`DesktopBarApp.tsx` 的对应段落并重跑 `npm run build`（切勿对整个工作区执行 `git reset`）。

---

## v0.14.0+self-pick-tight-real-backdrop — 拾取自身全舞台透明窗体改用真实桌面背景紧致裁切 & 精简 7 列面板底栏状态文案

### 症状

1. 开启「拾取自身窗体」并拾取 ATP 自身浮动条或 7 列配置面板时，生成的干净图与标注图均为整块显示器尺寸（如 `2560×1440`）的大片纯黑背景，仅底部中央一小块为实际可见的 ATP 窗口；
2. 7 列级联配置面板底栏右侧展示的冗长同步状态文案（如 `已连接 Antigravity Sidecar 实时模型目录（Connect-RPC 流式路径）`）信息冗余、挤压底栏视觉空间。

### 根因

- ATP 主窗口采用全屏透明 Stage 架构（`GetWindowRect` 覆盖整块显示器），`captures.rs::capture_target_window_bitblt` 在命中自身进程 HWND 时优先调用 `capture_hwnd_via_print_window`，对整个全屏 Stage 执行 `PrintWindow(PW_RENDERFULLCONTENT)` 并将全部透明像素的 `alpha` 强写为 `255`（RGB 为 `0,0,0`），且未按可见面板范围裁切；
- `SixColumnPanel.tsx` 在底栏 `收起` 按钮旁与竖版底栏拼接渲染了 `liveStatusLine`（`syncStatusText` / `getHarnessFooterSyncHint` / `sourceNote`）。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增纯几何计算 `compute_stage_capture_rect_phys` 与实时入口 `stage_visible_capture_rect_phys`（按 `STAGE_HIT_RECTS` DIP 并集 + DPI 缩放留白 + 点击点兜底并钳制在目标显示器内）；
- `apps/desktop/src-tauri/src/pick/mod.rs`：将 `is_own_bar_stage` 开放为 `pub(crate)` 并补充空句柄守卫；
- `apps/desktop/src-tauri/src/captures.rs`：新增 `capture_own_bar_stage_bitblt`（在 `capture_target_window_bitblt` 中优先捕获 ATP 全舞台窗，按可见面板并集做 `BitBlt` 保留真实桌面与液态玻璃背景；若启用 `hideFromScreenCapture` 则经 `PrintWindowAffinityGuard` 临时放行 `WDA_NONE` 并 `DwmFlush` 两帧后再截屏并自动恢复，异常时无缝回退 `capture_hwnd_via_print_window`）；
- `apps/desktop/ui/src/components/SixColumnPanel.tsx` & `apps/desktop/src/bar-ui.html`：移除横版 7 列与竖版面板底栏中的 `liveStatusLine` 冗余状态提示，仅保留左侧面包屑与右侧「收起」按钮，并同步重建单文件 UI 产物。

### 回滚方法

- 还原 `window.rs`、`pick/mod.rs`、`captures.rs`、`SixColumnPanel.tsx` 中上述改动段落并重跑 `npm run build`（切勿对整个工作区执行 `git reset`）。

---

## v0.14.0+ag239-permissions-model-sync-and-portal-pick — 对齐 Antigravity 2.39 授权预设、修顺活跃会话模型同步与 Electron 浮层弹窗拾取

### 症状

1. Antigravity 2.39.0 对话授权等级实际只有 3 档（`极速 (Turbo)` / `自动 (Auto)` / `请求审查`），但 ATP 仍展示旧版 5 档（包含 `Plan` / `Accept Edits` / `Default`），且回写缺少 `AGENT_` 枚举前缀；
2. 在 Antigravity 桌面端切换当前对话的模型后（未发下一条回复前），ATP 仍停留在 `transcript.jsonl` 上一轮历史模型；从 ATP 发消息时桌面端底部选择框也未同步刷新；
3. 在 Antigravity 2.39.0 点开 `"This Conversation"` 权限弹窗后，ATP 拾取器会穿透浮层落到身后的 `对话记录` 背景或底部输入框。

### 根因

- `local_options.rs`、`transcript.rs` 与 `antigravity_bridge.rs` 沿用旧版 5 档列表，把 `REQUEST_REVIEW` 错映为 `"plan"`，且回写 `UpdateConversationAnnotations` 使用了不含 `AGENT_` 前缀的错误枚举名（服务端真实类型是 `.exa.codeium_common_pb.AgentPermissionPreset`）；
- `transcript.rs::load_harness_session_state` 仅在 `out.model.is_none()` 时才读取 `antigravity_state.pbtxt`，未按活跃会话（最高 `last_user_view_time`）的 mtime 优先采用桌面端最新选择；`sidecar_stream_turn` 发送时未顺手同步 `JetboxWriteState`；
- `pick/uia_fast.rs` 在 `ElementFromPointBuildCache` 穿透非 `Menu` 浮层落到 `CT_GROUP`（如 `对话记录`）或输入控件后直接返回，且不检查 `RootWebArea` / `#root` 末尾挂载的 BaseUI/Radix Portal 与 `0x0` 锚点容器。

### 改动位置

- `apps/desktop/src-tauri/src/harness/local_options.rs`、`transcript.rs`、`antigravity_bridge.rs`、`mod.rs`、`executors.rs`、`apps/desktop/ui/src/commandMatrix.ts`：统一 Antigravity 授权等级为 3 档（`turbo` / `auto` / `request-review`），修正 `AGENT_PERMISSION_PRESET_*` 读写映射；
- `apps/desktop/src-tauri/src/harness/transcript.rs`、`antigravity_bridge.rs`：新增 `parse_antigravity_last_user_view_seconds` 与 `should_prefer_antigravity_desktop_state_model`（仅活跃会话且 `antigravity_state.pbtxt` 更新于 `transcript.jsonl` 时覆盖，保留切换历史对话按各自记录跳转），并在 `sidecar_stream_turn` 发送前尽力同步 `JetboxWriteState`；
- `apps/desktop/src-tauri/src/pick/uia_logic.rs`、`uia_fast.rs`：新增 `is_floating_portal_hint`、`pick_best_floating_portal_candidate` 与 `probe_chromium_tail_portal_light`（O(尾节点) 轻量补救 Chromium/Electron 浮层 Portal 与 `0x0` 锚点容器）。

### 回滚方法

- 还原上述文件中的对应修改段落（切勿对整个脏工作区执行 `git reset`）。

---

## v0.14.0+harness-running-status-indicator — Harness 状态灯区分「运行中 / 已安装未启动 / 未检测到」并在展开面板时实时刷新

### 症状

1. 级联配置面板左侧 `Harness` 列中，即使用户并未启动 `Claude Code` 或桌面端未打开 `Codex`，圆点仍一律显示为实心绿灯，与已启动运行中的 `Antigravity` / `DeepSeek Harness` 无从区分。

### 根因

- [SixColumnPanel.tsx](file:///d:/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar/anything-to-prompt/apps/desktop/ui/src/components/SixColumnPanel.tsx) 仅读取了 `availability?.[hid]?.available`（硬盘装有可执行文件即亮绿灯），忽略了后端下发的 `running` 字段；
- [DesktopBarApp.tsx](file:///d:/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar/anything-to-prompt/apps/desktop/ui/src/DesktopBarApp.tsx) 在展开设置面板时不会重新探测 `loadHarnessAvailability()`；
- [mod.rs](file:///d:/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar/anything-to-prompt/apps/desktop/src-tauri/src/harness/mod.rs) 中 `claude_running` 未兜底无 GUI 窗口的 CLI `claude.exe` 进程，[lib.rs](file:///d:/Agent-Studio/Antigravity-Workspace/Deepseek%20Bar/anything-to-prompt/apps/desktop/src-tauri/src/lib.rs) 中 `dsh_connected` 也未即时验证缓存端口仍在监听。

### 改动位置

- `apps/desktop/ui/src/harnessSyncPolicy.ts` / `harnessSyncPolicy.test.ts`：新增 `resolveHarnessStatusIndicator` 与单测，明确区分 `running`（绿灯 · 运行中）、`standby`（空心灰环 · 未启动但已安装可调用）、`offline`（暗灰点 · 未安装或服务离线）与 `preview`；
- `apps/desktop/ui/src/components/SixColumnPanel.tsx`：接入 `resolveHarnessStatusIndicator`，为 3 种状态渲染不同视觉圆点，并在悬停任意 Harness 行时始终弹出含当前运行状态的悬浮气泡（扩展 `showRowTipIfTruncated` 的 `alwaysShow` 参数）；
- `apps/desktop/ui/src/DesktopBarApp.tsx`：新增监听 `[panelOpen, tauriMode]` 的 `useEffect`，展开设置面板时即时调用 `loadHarnessAvailability()` 刷新各端运行态；
- `apps/desktop/src-tauri/src/harness/mod.rs`（`list_harness_availability`）：`claude_running` 补充 `is_process_name_running("claude.exe")`；
- `apps/desktop/src-tauri/src/lib.rs`（`harness_list_available`）：`dsh_connected` 改为调用 `is_port_listening(port, 120)` 实时校验。

### 回滚方法

- 还原上述 6 个文件中的对应提交段落或执行局部文件还原（切勿对整个脏工作区执行 `git reset`）。

---

## v0.14.0+goz-open-source-search-engine — 删除自研 Tier 2 USN 扫描器，接入开源 MIT 全盘搜索引擎 `goz` (`mustafaahci/goz` v0.7.2)

### 症状

1. 搜索中文目录（例如 `D:\Agent-Studio\Deepseek-Harness\DSH-Data\标准.retired-20261108\🇨🇳《国家标准》(35000+ 141G)`）完全搜不到。

### 根因

- 原自研 `ntfs_usn.rs` + `search.rs` 全盘索引被硬上限 `MAX_TOTAL_ENTRIES = 100_000` / `per_drive_cap = 40_000` 截断（C:/D: 盘实际合计千万级 MFT 条目，前 4 万条根本扫不到目标目录），且自研 MFT 增量维护易漏父目录/未完整索引全盘。

### 改动位置

- 新增 `apps/desktop/src-tauri/src/goz_ipc.rs`：实现 `mustafaahci/goz` v0.7.2（MIT 协议）命名管道二进制分页协议（`\\.\pipe\goz-v1`）客户端、`gozd.exe` 后台静默托管及安全查询转义；
- 删除 `apps/desktop/src-tauri/src/ntfs_usn.rs`，在 `apps/desktop/src-tauri/src/lib.rs` 中移除 `ntfs_usn` 并注册 `goz_ipc`；
- 改造 `apps/desktop/src-tauri/src/search.rs`：移除全部自研 Tier 2 全盘扫描与 USN 轮询代码，保留毫秒级 Tier 1（开始菜单应用+拼音首字母），所有全盘文件/文件夹检索切至 `goz_ipc`（Everything 作为兜底）；
- `apps/desktop/ui/src/quickSearchLogic.ts`、`apps/desktop/ui/src/quickSearchLogic.test.ts`：状态徽标展示 `goz 全盘 · X万项`；
- `docs/CODEBASE_INDEX.md`：更新检索模块索引。

### 回滚方法

- `git checkout -- apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/search.rs apps/desktop/src-tauri/src/ntfs_usn.rs` 并移除 `goz_ipc.rs`（注意仓库内另有其他未提交改动，切勿盲目整库 reset）。

---

## v0.14.0+option-row-truncated-hover-bubble — 为级联配置面板超长截断项复用悬浮全名气泡

### 症状

1. 在 7 列窄列（如 模型、工作区、对话、授权等级 等）或竖排二级菜单中，超长选项名称（例如 `Gemini 4 Hydrogen`、`Orchestrator (Neon)`）被 `.truncate` 截断后无法看清全名。

### 根因

- `SixColumnPanel.tsx` 内列表按钮仅做 `.truncate` 省略，未对溢出文本接入悬浮气泡展示完整名称与说明。

### 改动位置

- `apps/desktop/ui/src/components/SixColumnPanel.tsx`：复用 `capsuleFormat.ts::computeHoverCardPosition` 与 `PickPillStrip.tsx::getPickCapsuleSkinClasses`（`hoverCardCls`），新增 `showRowTipIfTruncated` / `hideRowTip` 与 Portal 悬浮气泡（仅当检测到 `.truncate` 实际溢出时显示）。

### 回滚方法

- 移除 `SixColumnPanel.tsx` 中 `hoveredRowTip`、`showRowTipIfTruncated`、`hideRowTip` 与对应 `createPortal` 渲染片段即可。

---

## v0.14.0+antigravity-session-model-dedup-and-vertical-flyout-clamp — 修复 Antigravity 切换对话不跟随更新模型/等级、Hydrogen 重复项及竖版二级菜单溢出屏幕底部问题

### 症状

1. 在 ATP 切换 Antigravity 已有对话时，模型与模型等级停留在全局 `last_selected_agent_model`，未随选中对话自身的真实最新轨迹自动切换；
2. 实时模型列表中出现两个同名「Gemini 4 Hydrogen」选项；
3. 竖排模式下展开较高的二级菜单（如模型列表）时，菜单底部超出屏幕下边缘。

### 根因

- `transcript.rs::load_session_state` 在 `HarnessKind::Antigravity` 下先读取全局 `antigravity_state.pbtxt` 的 `last_selected_agent_model`，导致已有对话 `transcript.jsonl` 中的真实模型字段被跳过，且 `parse_antigravity_model_and_effort` 未剥离 `-tiered` 后缀；`out.read_only_in_desktop` 与 `out.source_note` 也仍按未解锁口径输出；
- `antigravity_bridge.rs::ingest_antigravity_model_catalog_data` 中 `display_to_slug` 覆盖逻辑会把同名 `gemini-4-hydrogen-tiered-high` 混入，且优先走了 `display_to_slug` 而非静态权威占位符表 `p2c`；
- `SixColumnPanel.tsx` 竖版二级菜单使用硬编码 `estHeightMap.model = 176`（实际可达 `340px`）且下限限制 `Math.max(0, ...)` 不允许相对 `railRef` 上移负偏移，导致底部溢出视口。

### 改动位置

- `apps/desktop/src-tauri/src/harness/transcript.rs`：`parse_antigravity_model_and_effort`、`load_session_state` 与回归单测；
- `apps/desktop/src-tauri/src/harness/antigravity_bridge.rs`：`ingest_antigravity_model_catalog_data` 与防重单测；
- `apps/desktop/ui/src/dockStateLogic.ts`、`apps/desktop/ui/src/dockStateLogic.test.ts`：`computeVerticalFlyoutLayout` 与视口钳制单测；
- `apps/desktop/ui/src/components/SixColumnPanel.tsx`：接入 `flyoutRef` 实测高度、`useLayoutEffect` 与 `computeVerticalFlyoutLayout`。

### 回滚方法

- 分别回退 `transcript.rs`、`antigravity_bridge.rs`、`dockStateLogic.ts`、`dockStateLogic.test.ts` 与 `SixColumnPanel.tsx` 的上述函数改动（切勿在工作区有其他未提交变更时整库 reset）。

---

## v0.14.0+antigravity-bidirectional-unlock — 解锁 Antigravity Sidecar 在线态全部 6 列双向同步

### 症状

1. 在 Antigravity Connect-RPC 桥接已实现并经实测确认新建对话模型/思考等级可切换生效后，前端 `harnessSyncPolicy.ts` 与 `SixColumnPanel.tsx` 仍将已有对话下的「模型 / 模型等级 / 授权等级」三列固定锁定为 `只读` 并禁用点击，无法在悬浮条直接修改。
2. 后端 `sync_antigravity_prefs` 仅检验 `jetboxApplied == true`，若仅同步 `permission_mode`（通过 `UpdateConversationAnnotations` 写入，即 `annotationsApplied == true`），会漏走 Sidecar 成功回执文案。

### 根因

- 前序为避免在真实桌面端实测完成前虚标双向徽章，按红线暂时将 `antigravityBridgeActive` 下已有对话的参数三列保留为 `host_to_atp / disabled: true`；
- `sync_antigravity_prefs` 未同时兼容 `annotationsApplied`。

### 改动位置

- `apps/desktop/ui/src/harnessSyncPolicy.ts`：`getColumnSyncPolicy`、`getHarnessFooterSyncHint`；
- `apps/desktop/ui/src/components/SixColumnPanel.tsx`：Antigravity 实时桥接状态提示文案；
- `apps/desktop/ui/src/harnessSyncPolicy.test.ts`：更新并补全 `antigravityBridgeActive: true/false` 双向解锁与离线只读回归测试；
- `apps/desktop/src-tauri/src/harness/local_options.rs`：`sync_antigravity_prefs` 同时判定 `jetbox_ok || ann_ok`；
- `docs/HARNESS_SYNC_MATRIX.md`：同步更新 Antigravity 模型/模型等级/授权等级同步矩阵。

### 回滚方法

- 将 `apps/desktop/ui/src/harnessSyncPolicy.ts` 中 `options?.antigravityBridgeActive` 的已有对话参数三列恢复返回 `host_to_atp / disabled: true`，并还原 `SixColumnPanel.tsx`、`harnessSyncPolicy.test.ts`、`local_options.rs` 与 `docs/HARNESS_SYNC_MATRIX.md` 对应文案即可（禁止盲目整库 `git reset`）。

---

## v0.14.0+antigravity-bridge-review-hardening — 修复 Antigravity Connect-RPC 桥接线程泄漏、历史步数错锚、审批误否决与协议回退缺陷

### 症状

1. `StreamAgentStateUpdates` 长连接线程无读超时与套接字关闭句柄，提前退出或中断时线程长期滞留泄漏，且客户端 `read_line` 在模型长静默期无法及时响应取消标记；
2. 已有长历史对话中仅做 `35ms` 排空可能错失晚到首帧快照，导致旧 `USER_INPUT`/`IDLE` 被误判为本轮结束并回吐旧回复；缺失 `indices` 时退化为数组下标 `pos`；
3. 用户点击停止触发 `cancel_turn_approvals_in_medium` 时发送 `"decline"`，导致 `atp-ag-apr-waiter` 误向桌面端发送否定审批；`_ => runCommand` 默认兜底会掩盖未知交互类型；
4. 内部协议返回 HTTP `401/403/404/415/501` 或握手失败时直接中断报错，未能优雅回退至传统 Sidecar / `agentapi` 路径；
5. 动态占位符刷新缺少 20s 失败冷却、进程内防自连接保护及跨模型族 `desk_effort` 串联拦截；`local_options.rs` 与 `source_note` 在未验证真实桌面写回前提前宣称同步生效。

### 根因

- `antigravity_bridge.rs` 首版流式客户端使用无读超时 `ureq` 响应体、未实现 `Connect-Accept-Encoding: identity` 与 `flags & 0x01` 校验，未结合数据库 `step_count` 与完整初始快照确立本轮游标下界，且每轮发送前额外调用全局写回；
- `harness/mod.rs` 在清理等待器时向通道塞入 `"decline"` 字符串；`executors.rs` 与 `harness_sync.rs` 仅识别 `LEGACY_SIDECAR:` 而未处理 `PROTOCOL_UNSUPPORTED:` 与 `heartbeat` 帧。

### 改动位置

- `apps/desktop/src-tauri/src/harness/antigravity_bridge.rs`：`open_connect_stream_reader`、`StreamShutdownGuard`、`ChunkedBodyReader`、`sidecar_stream_turn`、`fetch_live_antigravity_options_via_sidecar`、`resolve_placeholder_dynamic`、`resolve_model_effort_to_placeholder_with_desktop`、`sidecar_respond_interaction`、`extract_waiting_interaction_from_step`、`ingest_antigravity_model_catalog_data` 及 4 条回归单测；
- `apps/desktop/src-tauri/src/harness/mod.rs`：`resolve_approval_in_medium`、`cancel_turn_approvals_in_medium`；
- `apps/desktop/src-tauri/src/harness/local_options.rs`：`sync_antigravity_prefs`；
- `apps/desktop/src-tauri/src/harness_sync.rs`：`stream_antigravity_sidecar`；
- `apps/desktop/src-tauri/src/harness/executors.rs`：`process_antigravity_stream_frame`、`try_run_antigravity_via_desktop_sidecar`；
- `docs/CODEBASE_INDEX.md`：补全 `antigravity_bridge.rs` 索引项。

### 回滚方法

- `git checkout -- apps/desktop/src-tauri/src/harness/antigravity_bridge.rs apps/desktop/src-tauri/src/harness/mod.rs apps/desktop/src-tauri/src/harness/local_options.rs apps/desktop/src-tauri/src/harness_sync.rs apps/desktop/src-tauri/src/harness/executors.rs`（注意仓库内可能同时存在前序未提交工作区改动，切勿在未确认 `git diff` 前整库 reset）。

---

## v0.14.0+liquid-glass-drawer-position-fix — 修复液态玻璃皮肤下横版消息记录抽屉与未读预览条错位向下弹出的问题

### 症状

1. 在「B·液态玻璃」皮肤下，悬浮条即使位于屏幕底部或自由悬浮态（`panelDirection === "up"`），展开「消息记录抽屉」或触发「新回复预览条」时仍错位向下弹出到输入框下方，且抽屉顶部同时显示向下箭头 `∨ 收起`。

### 根因

1. [`index.css`](apps/desktop/ui/src/index.css) 中未分层的 `.liquid-panel-light` / `.liquid-panel-dark` 声明了 `position: relative;`，层叠优先级高于 Tailwind `@layer utilities` 的 `absolute`。
2. [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx) 将 `absolute bottom-full` 与 `liquid-panel-*` 直接写在横版消息记录抽屉及新消息预览条的同一个 `<div>` 上，导致在液态玻璃皮肤下退化为 `position: relative` 并按 `flex-col` 文档流排在输入框下方。

### 改动位置

- [`apps/desktop/ui/src/components/FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)：为横版消息记录抽屉（`drawerOpen`）与新回复预览条拆出独立外层 `absolute bottom-full` / `top-full` 定位容器，与 7 列设置面板及秒搜弹窗结构保持一致。
- [`apps/desktop/ui/src/index.css`](apps/desktop/ui/src/index.css)：补充 `.liquid-panel-*` 须搭配外层 `absolute` 容器的约束注释。

### 回滚方法

回退 [`apps/desktop/ui/src/components/FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx) 与 [`apps/desktop/ui/src/index.css`](apps/desktop/ui/src/index.css) 的上述改动并重跑 `cmd /c npm run build && cmd /c npm run gate` 即可。

---

## v0.14.0+inline-search-reopen-after-clear-fix — 修复秒搜打开文件并清空输入框后再次输入不再弹出搜索框的缺陷

### 症状

1. 在主输入框搜索文件（如 `ANTIGRAVITY_BIDIRECTIONAL_SYNC_HANDOFF.md`）并点击「打开」后，清空输入框再重新输入新关键词，内联秒搜弹窗不再出现。

### 根因

1. **Chromium `contentEditable` 尾随哨兵 `<br>` 污染换行符（主因）**：[`InlineCapsuleComposer.tsx::readSegmentsFromContainer`](apps/desktop/ui/src/components/InlineCapsuleComposer.tsx) 对 `<br>` 判断了 `el.nextSibling !== null || !isBlockStart`；清空 `contentEditable` 后 Chromium 会留下尾随哨兵 `<br>`，再次输入文本后 DOM 变为 `[Text("xxx"), <br>]`，此时 `<br>` 的 `isBlockStart` 为 `false`，被误解析成尾随 `"\n"`（`"xxx\n"`）；而 [`quickSearchLogic.ts::normalizeInlineSearchQuery`](apps/desktop/ui/src/quickSearchLogic.ts) 在 `.trim()` 前拦截 `rawText.includes("\n")`，导致所有后续输入一律返回 `null` 彻底静默。
2. **点击「打开」未复用内联清理通道**：[`useInlineQuickSearch.ts`](apps/desktop/ui/src/useInlineQuickSearch.ts) 已实现自动清空输入框与重置状态的 `handleOpenHit`，但未导出传给 [`QuickSearchPanel.tsx`](apps/desktop/ui/src/components/QuickSearchPanel.tsx)，导致鼠标点击「打开」走了 `onClose()`（`dismiss()`）留下残留搜索词与 `dismissedQuery`。
3. **失焦后 IME 组合态残留恢复门控不可达**：[`useInlineQuickSearch.ts::onComposerKeyDown`](apps/desktop/ui/src/useInlineQuickSearch.ts) 原先先 `if (!visible) return;` 再做 `isComposingRef` 自愈，若打开外部文件抢走焦点导致 `compositionend` 丢失，`visible === false` 时后续按键无法解除 `isComposingRef`。

### 改动位置

- [`apps/desktop/ui/src/components/InlineCapsuleComposer.tsx`](apps/desktop/ui/src/components/InlineCapsuleComposer.tsx)：`readSegmentsFromContainer` 仅对 `el.nextSibling !== null` 的 `<br>` 输出 `"\n"`；`handleEditorInput` 在清空文本且无胶囊时立即清理空哨兵节点；`onBlur` 复位 `isComposingRef`。
- [`apps/desktop/ui/src/quickSearchLogic.ts`](apps/desktop/ui/src/quickSearchLogic.ts) & [`quickSearchLogic.test.ts`](apps/desktop/ui/src/quickSearchLogic.test.ts)：`normalizeInlineSearchQuery` 先 `.trim()` 再检查多行换行并补充回归单测。
- [`apps/desktop/ui/src/useInlineQuickSearch.ts`](apps/desktop/ui/src/useInlineQuickSearch.ts)、[`QuickSearchPanel.tsx`](apps/desktop/ui/src/components/QuickSearchPanel.tsx) & [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)：导出并接入 `onExternalOpen={inlineSearch.handleOpenHit}`（点击「打开」后自动清空输入框并重置状态）、同步维护 `dismissedQueryRef` 并纳入查询依赖、将 `isComposingRef` 恢复逻辑前移至 `if (!visible) return;` 之前。

### 回滚方法

回退上述 6 个前端文件及本条修复日志，重跑 `cmd /c npm run build && cmd /c npm run gate` 即可。

---

## v0.14.0+ntfs-usn-phantom-drive-root-fix — 修复秒搜 NTFS USN 增量索引将新建文件误报在盘符根目录（如 `D:\xxx.md`）的缺陷

### 症状

1. 在深层子目录（如 `D:\Agent-Studio\Antigravity-Workspace\Deepseek Bar\anything-to-prompt\docs\ANTIGRAVITY_BIDIRECTIONAL_SYNC_HANDOFF.md`）新建文件后，通过 ATP 秒搜搜索该文件并引用/复制路径，返回的路径错变成了盘符根目录 `D:\ANTIGRAVITY_BIDIRECTIONAL_SYNC_HANDOFF.md`（实际 `D:\` 根目录下并不存在该文件）。

### 根因

1. [`ntfs_usn.rs::scan_ntfs_volume`](apps/desktop/src-tauri/src/ntfs_usn.rs) 在目录枚举循环达到单盘上限 `max_items`（`40_000`）时提前 `break`，导致其余尚未遍历到的正常目录未写入 `dir_cache`；随后的 `dirs.retain(|k, _| matches!(dir_cache.get(k), Some(Some(_))))` 将这些未访问但完全合法的目录（如 `docs`）从 `state.dirs` 中误删。
2. [`ntfs_usn.rs::resolve_dir_path`](apps/desktop/src-tauri/src/ntfs_usn.rs) 在 `dirs.get(&cur)` 未命中时，未校验 `cur` 是否为 NTFS 卷根目录（MFT 记录号 `5`，即 `(frn & 0x0000_FFFF_FFFF_FFFF) == 5`），而是盲目将所有缺失/已裁剪的父目录 FRN 一律当成盘符根目录 `D:`，从而在 USN 增量监听捕获 `USN_REASON_FILE_CREATE` 时伪造出 `D:\<filename>` 幽灵路径。

### 改动位置

- [`apps/desktop/src-tauri/src/ntfs_usn.rs`](apps/desktop/src-tauri/src/ntfs_usn.rs)：
  - 新增 `is_ntfs_volume_root(frn)` 严格判定 NTFS MFT 记录号 `5`，`resolve_dir_path` 对非根目录的缺失/已裁剪 FRN 统一返回 `None` 而不再拼成 `{drive}:\\`；
  - 拆分 `build_ntfs_items_and_prune_dirs`，在执行 `dirs.retain` 裁剪系统/缓存目录前先对 `dirs` 全量目录完成内存级路径分类缓存，彻底避免达到 `max_items` 时丢失有效父目录；
  - `poll_ntfs_volume_changes` 仅在父目录有效且非跳过目录时才将新建子目录加入 `state.dirs`；
  - 补充回归单测 `missing_or_pruned_parent_frn_returns_none_instead_of_drive_root` 与 `scan_pruning_retains_unemitted_clean_dirs_when_max_items_reached`。

### 回滚方法

回退 [`apps/desktop/src-tauri/src/ntfs_usn.rs`](apps/desktop/src-tauri/src/ntfs_usn.rs) 中的 `is_ntfs_volume_root`、`build_ntfs_items_and_prune_dirs` 与 `poll_ntfs_volume_changes` 修改即可。

---

## v0.14.0+antigravity-honest-readonly-and-empty-efforts-fix — 修复 Antigravity 已有对话模型/等级误标「双向」与无等级模型残留旧等级的缺陷

### 症状

1. 在 ATP 面板为已有 Antigravity 桌面对话切换「模型」或「模型等级」（如从 `Orchestrator (Neon) / High` 改为 `Gemini 4 Neon / Low`）后，Antigravity 客户端并未跟着切换，按两下 `Ctrl` 重新打开 ATP 时「模型」会跳回真实的 `Orchestrator (Neon)`，之前 UI 上的「双向」徽标极具误导性。
2. 当 Antigravity 桌面端实际使用不带独立等级档位的模型（如 `Orchestrator (Neon)`，`efforts: []`）时，ATP 仍会保留先前选中的 `Low` 等级无法随真实状态清除。

### 根因

1. Antigravity 官方授权通道（`agentapi send-message --as-user`、`product.v1.ConversationService`、`agy acp`）未提供修改已打开桌面对话前端下拉框选型的公开接口；`sync_antigravity_prefs` 仅写入 `~/.gemini/antigravity-cli/settings.json`，桌面端并不监听该文件。此前 UI 将已有桌面对话的「模型」「模型等级」标记为 `双向` 与实际能力不符。
2. [`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts) 在合并 `options.modelMeta` 时误用了 `if (meta?.efforts && meta.efforts.length > 0)`，当后端显式下发 `efforts: []`（如 `Orchestrator` 系列）时错误回落到全局 `allEfforts`（`low/medium/high/xhigh`），导致 [`matchSessionModelAndEffort`](apps/desktop/ui/src/dockStateLogic.ts) 无法清空残留的 `fallbackEffort`。

### 改动位置

- **空等级数组严格识别与诚实同步策略**：[`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)（改为 `Array.isArray(meta?.efforts)` 并在空数组时置 `defaultEffort = ""`）、[`tauriBridge.test.ts`](apps/desktop/ui/src/tauriBridge.test.ts)、[`harnessSyncPolicy.ts`](apps/desktop/ui/src/harnessSyncPolicy.ts)（已有 Antigravity 桌面对话「模型 / 模型等级 / 授权等级」统一标为诚实 `只读` 并禁用点击，仅「工作区 / 对话」及 `+ 新建对话` 为可写）、[`harnessSyncPolicy.test.ts`](apps/desktop/ui/src/harnessSyncPolicy.test.ts)、[`SixColumnPanel.tsx`](apps/desktop/ui/src/components/SixColumnPanel.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)。
- **后端状态、提示文案与 Send 透传对齐**：[`local_options.rs`](apps/desktop/src-tauri/src/harness/local_options.rs)（`gemini-pro-orchestrator*` 默认等级置 `None`，文案改为「工作区/对话双向（已有对话参数桌面只读）」）、[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)（`read_only_in_desktop` 对已有桌面对话诚实置 `true`）、[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)（已有桌面对话 `send_message` 传 `model: None` 沿用桌面当前活动模型）。
- **活文档同步**：[`ADR.md`](docs/ADR.md)（`ADR-019`）、[`HARNESS_SYNC_MATRIX.md`](docs/HARNESS_SYNC_MATRIX.md)。

### 回滚方法

回退上述前端 `tauriBridge.ts` / `harnessSyncPolicy.ts` / `DesktopBarApp.tsx`、后端 `local_options.rs` / `transcript.rs` / `executors.rs` 与文档条目并重跑 `cmd /c npm run build && cmd /c npm run gate` 即可。

---

## v0.14.0+antigravity-catalog-sql-starvation — 修复 Antigravity 工作区有列表但所有对话计数为 0 的 SQL 饥饿缺陷

### 症状

1. 在 ATP 6 列设置面板选择 `Antigravity` 后，各个工作区（如 `DoneGate`、`Deepseek Bar`、`Maintain` 等）均可列出，但所有工作区的对话计数均显示 `0`（提示「当前工作区暂无历史对话」）。
2. 因没有加载出任何历史会话，`selection.session` 退回 `__new__`，连带导致「模型」「模型等级」「授权等级」三列全部显示「新对话」标签，无法同步选中或展示已连接 Sidecar 的 `双向`/`只读` 状态。

### 根因

1. [`catalog.rs::load_antigravity_catalog`](apps/desktop/src-tauri/src/harness/catalog.rs) 原 SQL 仅在 Rust 侧丢弃 `parent_conversation_id` 非空子代理行及 `CORTEX_TRAJECTORY_SOURCE_CLI` 无标题探针行，但 SQL 层在未过滤前就用 `ORDER BY CASE WHEN last_modified_time LIKE '0001-01-01%' THEN 1 ELSE 0 END DESC, last_modified_time DESC LIMIT 240`。
2. 本机 `conversation_summaries.db` 累积了 `270` 条 `0001-01-01` 零时间戳无效 CLI 探针行，`LIMIT 240` 返回的前 240 行全被 Rust 层过滤丢弃，导致 `2026-*` 真实桌面对话被彻底饿死（`0` 条命中）。

### 改动位置

- [`apps/desktop/src-tauri/src/harness/catalog.rs`](apps/desktop/src-tauri/src/harness/catalog.rs)：
  - `open_sqlite_readonly` 增加 `500ms` `busy_timeout`；
  - 拆分 `load_antigravity_catalog_groups_from_dir`，将 `parent_conversation_id = ''` 与空 `CLI` 探针过滤下推至 SQL，并拆分为非 `0001-01-01`（`LIMIT 400`）与 `0001-01-01` 草稿（`LIMIT 60`）两段 `UNION ALL` 查询彻底消除饥饿；
  - 补充 `[AG-CATALOG-DIAG]` 诊断日志与 `antigravity_catalog_not_starved_by_empty_cli_zero_timestamp_or_subagent_rows` 单测。

### 回滚方法

回退 [`apps/desktop/src-tauri/src/harness/catalog.rs`](apps/desktop/src-tauri/src/harness/catalog.rs) 的 SQL `UNION ALL` 拆分及 `busy_timeout` 修改即可。

---

## v0.14.0+antigravity-sidecar-sync — Antigravity Sidecar `--as-user --model` 直传、悬空项目自愈、独立开关与卸载清理

### 症状

1. 从 ATP 往已有 Antigravity 桌面对话发送消息时，Sidecar 调用 `agentapi send-message` 未携带 `--as-user` 与 `--model`，消息在宿主侧显示为跨代理通知且无法沿用面板所选模型/推理等级；即便 Sidecar 已在线，已有桌面对话的模型与等级列仍全部锁为「只读」。
2. 若 `~/.gemini/config/config.json` 中记录的 `sidecars["anything-to-prompt-sync/desktop-bridge"].projectId` 对应项目已删除或为空，Antigravity `sidecar_manager` 会跳过启动导致桥接悬空断连；卸载 ATP 时亦未清理插件目录与 `config.json` sidecar 条目。
3. 新建或删除 `~/.gemini/config/projects/*.json` 工作区受 `CATALOG_COOLDOWN=8000ms` 拖累，最长需等待 8 秒才刷新目录；用户也无法在面板中独立启停 Antigravity 桥接。

### 根因

`harness_sync.rs::execute_agentapi_request` 拼接参数遗漏 `--as-user`/`--model`，且 `enable_antigravity_sidecar_in_config` 仅检查 `projectId` 字符串非空未校验对应 `.json` 是否存在；`antigravity_watch.rs` 将低频工作区事件与高频库文件混入同一个 `8000ms` 冷却槽；前端未区分 `antigravityBridgeActive` 状态且卸载流程缺少 `config.json` 安全裁剪。

### 改动位置

- **Sidecar 参数与生命周期自愈**：[`harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs)（`build_agentapi_send_message_args`、优先读取 `ANTIGRAVITY_AGENTAPI_EXE` / 本地 `language_server.exe`、`rename_conversation` / `list_running_conversations`、`enable_antigravity_sidecar_in_config_with_fallback` 校验项目文件、独立 `set_antigravity_sidecar_enabled` 与 `apply_external_sync_plugins_with_ag`、`ping_antigravity_sidecar_quick`）、[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)（`send_message` 透传模型）。
- **`ADR-017` 监听演进、状态与显式开关**：[`antigravity_watch.rs`](apps/desktop/src-tauri/src/antigravity_watch.rs)（拆分 `AgChange::Projects` 即时防抖并收敛库冷却至 `1500ms`）、[`config.rs`](apps/desktop/src-tauri/src/config.rs)（`antigravity_bridge_enabled`）、[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)、[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)（`antigravity_bridge_status/enable/disable`）、[`harnessSyncPolicy.ts`](apps/desktop/ui/src/harnessSyncPolicy.ts)（`antigravityBridgeActive` 仅解锁模型/等级并保留授权只读）、[`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)、[`SixColumnPanel.tsx`](apps/desktop/ui/src/components/SixColumnPanel.tsx)、[`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)。
- **安装器卸载闭环与活文档**：[`installer.rs`](apps/setup-wizard/src-tauri/src/installer.rs)（`remove_atp_antigravity_sidecar_from_config_json` 与 `cleanup_atp_sync_plugins_on_uninstall`）、[`installer-hooks.nsi`](apps/setup-wizard/nsis/installer-hooks.nsi)、[`ADR.md`](docs/ADR.md)（`ADR-019`）、[`HARNESS_SYNC_MATRIX.md`](docs/HARNESS_SYNC_MATRIX.md)。

### 回滚方法

在 ATP 设置面板关闭「Antigravity 实时桥接」（或运行 `anything-to-prompt.exe --uninstall-plugins`）即可安全停用并移除伴生插件配置；代码层面回退上述文件条目即可。

---

## v0.14.0+codex-ws-bridge — Codex 本地共享 WebSocket 协议桥接与双向审批/实时设置同步

### 症状

1. Codex 桌面端活跃打开某个线程时，ATP 启动独立 `codex app-server` 会触发 `thread-writer-locks/<threadId>.lock` 单写者冲突，只能降级为 `codex queue` 入队，无法在 ATP 悬浮条实时接收增量输出、`localImage` 附件流与审批弹窗。
2. 全屏游戏或全屏应用遮挡 Codex 窗口时，任何 UIA 代点或焦点切换方案均存在 Chromium 渲染挂起与抢焦点打扰风险；同时 Codex 将每线程模型/推理强度/权限缓存于进程内存，独立客户端修改无法实时同步回已打开会话。

### 根因

Codex 桌面端默认以独占 `stdio` 子进程模式拉起 `codex.exe app-server`，导致外部进程无法接入同一活跃 `app-server` 内存会话；但 `app-server` 本身支持 `--listen ws://127.0.0.1:<port> --ws-auth capability-token` 多客户端模式，且桌面端会优先读取 `CODEX_CLI_PATH`。

### 改动位置

- **独立桥接二进制**：[`atp_codex_bridge.rs`](apps/desktop/src-tauri/src/bin/atp_codex_bridge.rs)（`--atp-enable-bridge` / `--force` 自定义 `CODEX_CLI_PATH` 冲突保护 / `--atp-disable-bridge` / `--atp-bridge-status`、非 `app-server` 与 `--startup-*` / `--print-startup-config` `CREATE_NO_WINDOW` 透传、父进程路径与用户态 AppModel 注册表零权限寻址、`app-server` stdio↔WS 全双工转发及 WS 失败自动回退透传、MSIX 沙箱环境参数补全与 Win32 Job 绑定）、[`Cargo.toml`](apps/desktop/src-tauri/Cargo.toml)。
- **环回 WS 发现、安装卸载闭环与客户端**：[`codex_bridge.rs`](apps/desktop/src-tauri/src/harness/codex_bridge.rs)（`find_codex_exe_from_parent_process`、`find_codex_exe_from_appmodel_registry`、`inspect_user_codex_cli_path_conflict`、`resolve_installed_bridge_exe`、`discover_active_codex_bridge`、`connect_active_codex_bridge`、`LoopbackWsClient`）、[`harness/mod.rs`](apps/desktop/src-tauri/src/harness/mod.rs)、[`installer.rs`](apps/setup-wizard/src-tauri/src/installer.rs) 与 [`installer-hooks.nsi`](apps/setup-wizard/nsis/installer-hooks.nsi)（伴随部署 `atp-codex-bridge.exe`、卸载安全清理自属 `CODEX_CLI_PATH` 与占用重命名）。
- **协议直连与审批/设置同步**：[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)（`run_codex_turn_over_bridge_ws`、`sync_codex_prefs_over_bridge_ws`、`archive_codex_thread_over_bridge_ws`、`ws_resume_or_check_loaded` 优先只读查 `thread/loaded/list`、`event_matches_thread`、`build_codex_approval_request` 与 `serverRequest/resolved` 消隐）、[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs) 与 [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)（动态 `read_only_in_desktop` 与 `app_settings_action` 桥接开关动作）。
- **前端审批浮层、桥接开关与单测**：[`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)、[`harnessSyncPolicy.ts`](apps/desktop/ui/src/harnessSyncPolicy.ts)、[`SixColumnPanel.tsx`](apps/desktop/ui/src/components/SixColumnPanel.tsx) / [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)（接入 `codexBridgeActive` 解锁与「Codex 实时桥接」显式开关）、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)、[`tauriBridge.test.ts`](apps/desktop/ui/src/tauriBridge.test.ts) 与 [`harnessSyncPolicy.test.ts`](apps/desktop/ui/src/harnessSyncPolicy.test.ts)。
- **启动自愈残留蓝色光标**：[`cursor.rs`](apps/desktop/src-tauri/src/cursor.rs) 新增无条件复位 `force_restore_system_cursors()`，[`lib.rs`](apps/desktop/src-tauri/src/lib.rs) 在主进程启动时无条件执行一次系统光标复位，自愈上一实例在呼吸脉冲/拾取期间被强杀留下的孤儿光标。
- **活文档**：[`ADR.md`](docs/ADR.md)（`ADR-018`）、[`CODEBASE_INDEX.md`](docs/CODEBASE_INDEX.md)、[`CODEX_INTEGRATION_BOUNDARY.md`](docs/CODEX_INTEGRATION_BOUNDARY.md)。

### 回滚方法

执行 `atp-codex-bridge.exe --atp-disable-bridge`（或清除 `HKCU\Environment\CODEX_CLI_PATH`）即可瞬间退回原生 `stdio` + `codex queue` 行为；代码层面回退上述文件与文档条目即可。

---

## v0.13.0+overlay-zorder-and-ag-sync — 修复下拉弹窗遮挡蓝/红标线与 Antigravity 长对话回复后发送按钮同步延迟

### 症状

1. 在 BambuStudio 等桌面应用中开启 `wxWindowNR`（`"panel"`）等下拉/菜单弹窗并画蓝线或红线时，活体弹窗窗口会盖住 `overlay` 上的实时蓝框与红笔涂鸦；`PenStart` 命中小尺寸 `wxWindowNR` 弹窗时未自动冻帧。
2. Antigravity 对话超过 40 条消息后，从 Anything-to-Prompt 发送指令等待 Antigravity 回复完毕时，发送按钮长时间停留在「停止/运行中」状态，需等满 180 秒超时后才恢复可发送；展开悬浮窗时外部 `running` 状态回落亦存在滞后。

### 根因

1. `window.rs::ensure_overlay_above_topmost_popups` 仅向前扫描 `24` 个 `GW_HWNDPREV` 窗口且仅传 `HWND_TOPMOST` 未追加 `HWND_TOP`，同时 `HookEvent::PenDrag` 未调用置顶巡检，穿透到弹窗的 `WM_MOUSEMOVE` 可使弹窗重排到 `overlay` 之上；`frozen_session::should_auto_freeze_window` 未覆盖 `wxWindowNR` 等带通用标题（`"panel"`）的小型弹窗。
2. `harness/transcript.rs::parse_antigravity_transcript_lines` 将结果截断到最后 `40` 条，而 `harness/executors.rs::try_run_antigravity_via_desktop_sidecar` 用截断后的 `assistant` 数量对比 `baseline_assistant_count`，长对话下增量永远不成立，导致一直卡到 `180s` 超时；`harness_sync.rs` 在 `transcript.jsonl` 停止追加字节后未复查 `RUN_STATE_IDLE`，且前端展开态未轮询外部 `externalRunning`。

### 改动位置

- **弹窗 Z-order 与冻帧**：[`window.rs`](apps/desktop/src-tauri/src/window.rs)（`ensure_overlay_above_topmost_popups` 扩至 `256`、`HWND_TOPMOST` + `HWND_TOP` 双重保序）、[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)（`PenStart` 100ms 复检、`PenDrag` 40ms 节流提升、`PenTap`/`PenStroke` 落点提升、`PenWheelScroll` 清旧冻帧）、[`overlay.js`](apps/desktop/src/overlay.js)（`dataUrl: null` 清 `frozenBackdrop`）、[`frozen_session.rs`](apps/desktop/src-tauri/src/pick/frozen_session.rs)（`should_auto_freeze_window_with_style` 覆盖 `wxWindowNR` / `Qt` 紧凑弹窗与单测）。
- **Antigravity 回复完成与状态同步**：[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)（无 40 条截断的 `inspect_antigravity_reply_snapshot` 与 70+ 行单测）、[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)（基于发送前文件字节偏移增量与 `query_antigravity_conversation_running` `status == "DONE"` 秒级收敛）、[`harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs)（`atp-sync-tail` 跟踪 `ag_last_running` 直到 `Some(false)`）、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)（展开且 `externalRunning` 时 1s 轮询与 `completed` 同步清零）。

### 回滚方法

回退 [`window.rs`](apps/desktop/src-tauri/src/window.rs)、[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)、[`overlay.js`](apps/desktop/src/overlay.js)、[`frozen_session.rs`](apps/desktop/src-tauri/src/pick/frozen_session.rs)、[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)、[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)、[`harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs) 与 [`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx) 的上述改动即可。

---

## v0.13.0+phase3-p1-suite — 第三阶段 P1 四大能力合入（冻结弹窗拾取 / Auto-SoM / Browser CDP+Fiber / MCP 批注闭环+脱敏）

### 症状

1. 鼠标悬浮下拉菜单、右键菜单与瞬态 Tooltip 在进入拾取或点击瞬间自动收起，无法精准点选或框选截图（**P1-3**）。
2. 蓝笔拉框选出元素组时，截图仅绘制边框但缺少对应 `[1]..[N]` 角标，且裁剪包装节点后 `[ref=eK]` 编号容易与元素索引脱节（**P1-2**）。
3. 本地调试 Chrome / Edge 前端页面时，仅靠 UIA 缺少精确 CSS Selector 与 React/Vue/Svelte 组件源码 `file:line:col`（**P1-1**）。
4. 拾取文本与日志缺乏统一 API Key / Token / JWT / 私钥自动脱敏，且 MCP 侧边栏缺乏批注状态拉取与 `open -> resolved` 闭环工具（**P1-4**）。

### 根因

1. `PenStart` 直接显示覆盖遮罩且未提前锁定瞬态弹窗帧；`overlay.js` 缺少 `pen:frozen_frame` 底图渲染。
2. `captures.rs` / `overlay.js` 仅绘制主标号而未给多元素子项标注微缩 SoM 角标，`tree_snapshot.rs` 未保留原始 1-based 索引。
3. `pick/adapters/browser.rs` 仅做了进程文件静态反查，尚无轻量环回 CDP 探针直读运行时 DOM 与 `__reactFiber$`。
4. 缺少独立的 `redaction.rs` 敏感凭据扫描与 `annotation_store.rs` + `mcp_sidecar.rs` 批注台账工具。

### 改动位置

- **P1-3 冻结态弹窗拾取**：[`frozen_session.rs`](apps/desktop/src-tauri/src/pick/frozen_session.rs)、[`config.rs`](apps/desktop/src-tauri/src/config.rs)（`auto_freeze_popups`）、[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)（`PenStart` 抢先抓帧推 `pen:frozen_frame`、`PenEnd` 清理）、[`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs)（`hit_test_frozen_control` 兜底）与 [`overlay.js`](apps/desktop/src/overlay.js)（渲染与清理 `frozenBackdrop`，同步更新 [`overlay.test.ts`](apps/desktop/ui/src/overlay.test.ts)）。
- **P1-2 一键选区 Auto-SoM**：[`tree_snapshot.rs`](apps/desktop/src-tauri/src/pick/tree_snapshot.rs)（`build_compact_tree_with_som_indices`）、[`captures.rs`](apps/desktop/src-tauri/src/captures.rs)（`draw_micro_som_badge_in_rust`）、[`blue_selection.rs`](apps/desktop/src-tauri/src/pick/blue_selection.rs)（`som_index_legend`）与 [`overlay.js`](apps/desktop/src/overlay.js)（`drawMicroSomBadge`）。
- **P1-1 Browser CDP + React/Vue/Svelte Fiber 溯源**：[`browser_cdp.rs`](apps/desktop/src-tauri/src/pick/adapters/browser_cdp.rs) 与 [`browser.rs`](apps/desktop/src-tauri/src/pick/adapters/browser.rs)（环回 `127.0.0.1` RFC 6455 客户端、`extract_cdp_port_from_cmdline`、`build_cdp_probe_js`、本地 Mock Server 单测）。
- **P1-4 敏感信息脱敏与 MCP 批注台账**：[`redaction.rs`](apps/desktop/src-tauri/src/pick/redaction.rs)、[`grounding.rs`](apps/desktop/src-tauri/src/pick/grounding.rs)、[`blue_selection.rs`](apps/desktop/src-tauri/src/pick/blue_selection.rs)、[`annotation_store.rs`](apps/desktop/src-tauri/src/pick/annotation_store.rs)、[`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs) 与 [`mcp_sidecar.rs`](apps/desktop/src-tauri/src/mcp_sidecar.rs)（新增 `anything_to_prompt_list_annotations` / `anything_to_prompt_resolve_annotation` / `anything_to_prompt_clear_annotations`）。

### 回滚方法

移除 `redaction.rs`、`annotation_store.rs`、`frozen_session.rs`、`browser_cdp.rs`，回退 `config.rs`、`grounding.rs`、`captures.rs`、`blue_selection.rs`、`pick/mod.rs`、`browser.rs`、`mcp_sidecar.rs`、`lib.rs`、`overlay.js` 与 `overlay.test.ts` 的 P1 接线即可。

---

## v0.13.0+inline-composer-and-grounding-p0 — 输入框内嵌拾取胶囊（#N 序列语义绑定）与 Grounding P0-2/P0-3/P0-4 升级

### 症状

1. 拾取胶囊原本独立成行悬在输入框上方，用户无法直接“在胶囊后面接着打字”形成自然语序引用（如 `① 把这个改大 ② 改成圆角`），且蓝色框选/套索提示词仍混用 `[DSB-PICK seq=...]` 头部与缺少双向控制符净化。
2. 复杂 UIA 树缺乏节点总数硬上限与 COM 卡死按进程熔断保护；多标注 SoM 徽标固定放右上角易互相遮挡、亮色底白字对比度不足；元素组上下文缺乏精简缩进树与 `[ref=eN]`/`[nth=K]` 消歧。

### 根因

1. `FourSchemes.tsx` 将 `PickPillStrip` 与 `ComposerPrimitive.Input` 上下分栏渲染，提交时仅将胶囊整块拼在文本之前；`blue_selection.rs` 与 `grounding.rs` 未统一 `[DSB-PICK #N]` 与 Bidi/伪造标签净化。
2. `uia_logic.rs` / `uia_fast.rs` 缺少按进程超时熔断状态机与 HWND 前置门禁；`captures.rs` / `overlay.js` 采用固定右上角公式未做 6 角避让与 BT.601 文字反色；`blue_selection.rs` 直接平铺元素信息而缺少紧凑层级树。

### 改动位置

1. **输入框内嵌胶囊（Phase 1）**：
   - [`apps/desktop/ui/src/inlineComposerModel.ts`](apps/desktop/ui/src/inlineComposerModel.ts)、[`apps/desktop/ui/src/components/InlineCapsuleComposer.tsx`](apps/desktop/ui/src/components/InlineCapsuleComposer.tsx) 与 [`apps/desktop/ui/src/components/PickPillStrip.tsx`](apps/desktop/ui/src/components/PickPillStrip.tsx)：Uncontrolled `contentEditable` + `createPortal` 药丸渲染、IME 保护、`picks.length > 2` 展示 `清空` 按钮、`[DSB-PICK #N]` 原位序列化；清理空 `<br>` 哨兵确保首行顶格、`shouldInsertChipAtCaret` + `focusComposerSoon` 保证 `1 -> 2 -> 3` 自左向右自上而下顺序、`max-w-[136px]` / `12` 视觉宽度单元紧凑胶囊。
   - [`apps/desktop/ui/src/components/FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx) 与 [`apps/desktop/ui/src/DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)：横/竖双版接入 `onSendInline` 与 `#`/`seq=` 序列号兼容；[`blue_selection.rs`](apps/desktop/src-tauri/src/pick/blue_selection.rs)、[`grounding.rs`](apps/desktop/src-tauri/src/pick/grounding.rs) 与 [`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs) 统一 `[DSB-PICK #...]` 与 `sanitize_prompt_inline`。
2. **Grounding P0-2 / P0-3 / P0-4**：
   - [`uia_logic.rs`](apps/desktop/src-tauri/src/pick/uia_logic.rs) 与 [`uia_fast.rs`](apps/desktop/src-tauri/src/pick/uia_fast.rs)：`WalkStopReason` / `UiaWalkBudget`、纯 Win32 `is_uia_forbidden_for_hwnd` 与按进程 30s 熔断的 `UiaDeadlineWatchdog`。
   - [`captures.rs`](apps/desktop/src-tauri/src/captures.rs) 与 [`overlay.js`](apps/desktop/src/overlay.js)：6 角防遮挡 `choose_optimal_badge_pos` / `chooseOptimalBadgePos` 与 BT.601 亮度反色 `contrast_text_rgba_for_bg` / `contrastTextColorForHex`。
   - [`tree_snapshot.rs`](apps/desktop/src-tauri/src/pick/tree_snapshot.rs)、[`blue_selection.rs`](apps/desktop/src-tauri/src/pick/blue_selection.rs) 与 [`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs)：精简缩进 UIA 上下文树（`ui_tree_snapshot:` / `ui_context_tree:`）、冗余裁剪、`[ref=eN]` 与 `[nth=K]` 消歧。

### 回滚方法

1. 前端内嵌胶囊回退 `PickPillStrip`：恢复 [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx) 与 [`PickPillStrip.tsx`](apps/desktop/ui/src/components/PickPillStrip.tsx)，移除 `inlineComposerModel.ts` / `InlineCapsuleComposer.tsx`。
2. 后端 Grounding P0：回退 `blue_selection.rs`、`grounding.rs`、`uia_logic.rs`、`uia_fast.rs`、`captures.rs`、`overlay.js` 与 `pick/mod.rs` 的新增调用，并删除 `apps/desktop/src-tauri/src/pick/tree_snapshot.rs`。

---

## v0.13.0+dsh-workspace-catalog-fix — 修复 DeepSeek Harness 多工作区与历史对话仅剩单个工作区的问题

### 症状

在 DeepSeek Harness 客户端拥有 10 个以上工作区与大量非归档对话，但在 Anything-to-Prompt 的 6 列设置面板切换至 DeepSeek 时，「工作区」仅剩 `Use my computer` 1 个工作区（日志显示 `[DSH-CATALOG-DIAG] raw_items=2629 skipped_subagent=2447 skipped_archived=0 skipped_unavailable=181 active_ws_list=0 final_groups=1`），同时部分会话状态查询出现 `modelSelection` 解析为空。

### 根因

1. [`dsh_api.rs::parse_dsh_catalog_from_session_list_with_workspaces`](apps/desktop/src-tauri/src/harness/dsh_api.rs) 误将 DSH `session/list` 返回的 `agentAvailable == false` 当成“已归档/已删工作区”，实际上在 DSH 后端（`@deepseek-ai/dsh-api-session-controller`）中 `agentAvailable` 仅代表当前内存里是否已挂载活跃 Agent 实例，磁盘上持久化保存的历史对话默认均为 `agentAvailable: false`（发送时由 `resolveAgent` 自动唤醒），导致 182 条顶层会话中的 181 条被全部丢弃。
2. [`dsh_api.rs::load_dsh_catalog`](apps/desktop/src-tauri/src/harness/dsh_api.rs) 调用了 DSH 当前并不存在的 `workspace/list` RPC（始终返回 0 条），未能读取 DSH 真正用于持久化工作区顺序、自定义标题、成员列表、全局归档集与置顶列表的权威注册表 `<dsh_home>/storages/workspace.json`。
3. [`dsh_api.rs::parse_dsh_session_state_from_projections`](apps/desktop/src-tauri/src/harness/dsh_api.rs) 未兼容 DSH `session/projections` 返回的 `modelSelection: { next, lastUsed }` 键名结构。

### 改动位置

- [`apps/desktop/src-tauri/src/harness/dsh_api.rs`](apps/desktop/src-tauri/src/harness/dsh_api.rs)：
  - 新增 `DshWorkspaceRegistry`、`parse_dsh_workspace_registry_json` 与 `load_dsh_workspace_registry_from_disk`，读取 `<dsh_home>/storages/workspace.json` 的 `global.workspaceIds`、`tables.workspaces`、`global.archivedSessionIds`、`global.pinnedSessionIds`；
  - 新增 `parse_dsh_catalog_from_session_list_with_registry`，**停止过滤 `agentAvailable == false`**，1:1 复刻 DSH `groupByWorkspace` 归组规则（保留空白已注册工作区、先占用成员再按 `archivedSessionIds` / `blank` / `subagent`/`side` 过滤防泄漏、置顶置前、`未分组` 尾组收纳）；
  - 更新 `parse_dsh_session_state_from_projections`，优先读取 `modelSelection.next` 并回退 `modelSelection.lastUsed`；
  - 新增 `keeps_persisted_dsh_sessions_with_agent_available_false_and_groups_by_workspace_registry` 与 `parses_dsh_model_selection_next_and_last_used_shapes` 单元测试。

### 回滚方法

回退 [`apps/desktop/src-tauri/src/harness/dsh_api.rs`](apps/desktop/src-tauri/src/harness/dsh_api.rs) 中上述函数与测试即可。

---

## v0.13.0+liquid-glass-soft-click-flash — 收敛液态玻璃按钮点击白色闪光为玻璃内裁切微光反馈

### 症状

在「液态玻璃」皮肤下点击任意按钮或胶囊（`.liquid-glass-pill-light` / `.liquid-glass-pill-dark`）时，屏幕会出现持续 1.4 秒、面积超出按钮数倍的刺眼白色爆闪，甚至溢流到悬浮条之外的透明桌面区域。

### 根因

1. [`LiquidGlassSvgDefs.tsx::emitVolumetricLight`](apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx) 将 `900×900`（rays `1100×1100`）且 `2.6×` 放大的 `.liquid-vl-wrap`（`position: fixed; mix-blend-mode: screen`）直接挂载到 `document.body`，并在 [`index.css`](apps/desktop/ui/src/index.css) 中首帧直接跳变至 `opacity: 0.95`、`0.72` 透明度白色核心及 `0.34` 放射光束，持续 `1.4s`。
2. `PILL_PRESS_SHADOW_LIGHT` / `PILL_PRESS_SHADOW_DARK` 在按压瞬间叠加大范围 `18px`/`46px` 白色外发光，同时 `illuminateNeighbors` 以 `720px` 半径、`0.92` 强度点亮邻近 `.liquid-lit-glow`（峰值白光 `0.9`）。

### 改动位置

- [`apps/desktop/ui/src/index.css`](apps/desktop/ui/src/index.css)（`.liquid-lit-glow`、`.liquid-vl-wrap`、`.liquid-vl-core`、`.liquid-vl-rays`、`liquidVlLife` / `liquidVlCoreExpand` / `liquidVlRaysSpin`）：将点击高光转为挂载在玻璃元素内部裁切边界内的 `position: absolute` 微光涟漪（暗色玻璃 `--vl-peak: 0.22`，亮色 `--vl-peak: 0.28`），首帧从 `0` 平滑起峰并在 `0.42s` 自然消退，大幅柔和射线透明度与邻近互照亮度。
- [`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`](apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx)（`PILL_PRESS_SHADOW_*`、`emitVolumetricLight`、`onWindowPointerMove`、`onPointerDown`）：移除过大的白色外泛光阴影，按点击相对坐标在玻璃元素自身内挂载并按 `480ms` 自动清理，收敛邻近玻璃互照半径至 `280px`/`240px`、强度至 `0.30`~`0.34`；保持 [`liquidGlassEngine.ts`](apps/desktop/ui/src/liquidGlassEngine.ts) 纯计算契约与单测不变。

### 回滚方法

回退 [`apps/desktop/ui/src/index.css`](apps/desktop/ui/src/index.css) 与 [`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`](apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx) 中上述点击高光样式及 `emitVolumetricLight` / `illuminateNeighbors` 参数改动即可。

---

## v0.13.0+edge-handle-breathing-and-wps-shell-fix — 新增收起态贴边把手四家品牌光学呼吸灯，并修复 WPS Office 首页主区域无法点选的问题

### 症状

1. 悬浮条贴边收起后仅呈现静态灰线；当后台绑定对话仍在思考、工具调用或流式生成时（无论从 ATP 发送还是在各宿主客户端内发起），无法一眼判断当前绑定会话是否正在运行。
2. 在 WPS Office 首页（标题 `WPS Office`、类名 `OpusApp`）发起拾取时，`y < 148 * dpi_scale` 的顶部栏按钮可正常选中，但红圈覆盖的主列表区与左侧导航完全无法选中元素（退回整窗截图）。

### 根因

1. [`DockMotionShell.tsx`](apps/desktop/ui/src/components/DockMotionShell.tsx) 仅处理 `idle` / `hovered` / `unreadCount` 三态；[`HarnessSessionState`](apps/desktop/src-tauri/src/harness/mod.rs) 未输出实时 `running` 状态，且外部实时同步尾读线程 [`harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs) 对 `Codex` / `Claude Code` / `Antigravity` 硬编码 `running: false`。
2. [`office.rs::is_point_in_office_document_canvas`](apps/desktop/src-tauri/src/pick/adapters/office.rs) 在没有任何文档画布子窗口（`mdiClass`/`_WwG`/`EXCEL7`/`paneClassDC`）时仍按 `y >= wt + 148 * dpi_scale` 盲猜画布区域，且 [`office.rs::detect_office_app`](apps/desktop/src-tauri/src/pick/adapters/office.rs) 对未识别标题的 `wps.exe` 一律兜底猜为 `OfficeAppKind::Word`，从而把 WPS 首页（乃至无画布视图/PDF 标签）锁死并拦截 UIA 拾取。

### 改动位置

- **全链路绑定会话运行状态探测（兼容 4 家客户端自主发起的思考/生成）**：
  - [`apps/desktop/src-tauri/src/harness/mod.rs`](apps/desktop/src-tauri/src/harness/mod.rs)：`HarnessSessionState` 新增 `running: bool` 字段。
  - [`apps/desktop/src-tauri/src/harness/dsh_api.rs`](apps/desktop/src-tauri/src/harness/dsh_api.rs)：新增 `is_dsh_session_running`（结合本地活跃 turn 与 DSH `session/state` / `session/list`）并同步填充 `load_dsh_session_state`。
  - [`apps/desktop/src-tauri/src/harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs)：Antigravity Sidecar 新增无等待超短超时动作 `get_conversation_run_state`（调用 `ConversationService/GetConversation.state.runState`），并在 `atp-sync-tail` 实时推送真实的 `running` 状态。
  - [`apps/desktop/src-tauri/src/harness/transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)：新增 `infer_codex_rollout_running`、`infer_claude_jsonl_running`、`infer_antigravity_transcript_running` 与 `is_session_running`，同步回填 `load_session_state`。
  - [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)、[`build.rs`](apps/desktop/src-tauri/build.rs)、[`capabilities/local.json`](apps/desktop/src-tauri/capabilities/local.json)、[`capabilities/remote.json`](apps/desktop/src-tauri/capabilities/remote.json)、[`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)：新增并授权 `harness_session_running` 命令。
- **4 停靠边 × 4 家配色的光学呼吸脉冲**：
  - [`apps/desktop/ui/src/motionConfig.ts`](apps/desktop/ui/src/motionConfig.ts)、[`index.css`](apps/desktop/ui/src/index.css)、[`DockMotionShell.tsx`](apps/desktop/ui/src/components/DockMotionShell.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)：新增 `getEdgeBreathPalette`（DeepSeek 鲸鱼蓝、Antigravity 随位流光虹彩 `蓝色→红`、Codex 淡紫、Claude 陶土橙）、水平（`top`/`bottom`）与正交 90° 竖版光瀑（`left`/`right`）双层遮罩呼吸动效（极左/极右与极上/极下端头全灭，中点辉光最亮），收起态按 1.8s 轻量核查当前绑定会话；补充 [`motionConfig.test.ts`](apps/desktop/ui/src/motionConfig.test.ts) 单测。
- **Office / WPS 画布检测去启发式重构（彻底移除坐标盲猜与关键词补丁）**：
  - [`apps/desktop/src-tauri/src/pick/adapters/office.rs`](apps/desktop/src-tauri/src/pick/adapters/office.rs) 与 [`red_flow.rs`](apps/desktop/src-tauri/src/pick/red_flow.rs)：彻底移除 `148 * dpi_scale` 盲猜画布回落及 WPS `Word` 默认兜底；新增 `classify_hit_hwnd_chain`（Win32 `GetParent` Z 序祖先链校验）与 `find_office_layout_rects_detailed`，仅凭真实正向文档证据与可见画布 HWND 判定画布与 chrome 分区，并更新完整单测。

### 回滚方法

- 还原上述呼吸灯与 `office.rs` / `red_flow.rs` 改动文件并重跑 `cmd /c npm run build && cmd /c npm run gate`。

---

## v0.13.0+inline-search-tab-kind-fix — 修复内联秒搜按 `Tab` 切到空分类后弹窗塌陷且 `kind` 粘滞导致无法再搜出的问题

### 症状

1. 用户在主输入框键入 `"一"` 命中大量文件后，连按几下 `Tab` 尝试切换筛选分类（如 `全部 -> 应用`）；弹窗在切到无结果分类的瞬间直接消失，随后即使清空输入框再重新输入 `"一"`，也再也无法搜出任何结果列表。

### 根因

1. [`shouldShowInlineQuickSearch`](apps/desktop/ui/src/quickSearchLogic.ts) 原先只要 `itemCount === 0` 就无条件隐藏弹窗：当用户按 `Tab` 将 `kind` 从 `"all"` 切到某子分类（如 `"app"` 无匹配）时，弹窗立刻收起，导致后续 `Tab` 落回主工具栏焦点切换。
2. [`useInlineQuickSearch`](apps/desktop/ui/src/useInlineQuickSearch.ts) 未在清空输入框（`normalizedQuery === null`）、更换搜索词、前序分类结果为空、按 `Esc` 收起或引用/打开关闭搜索时将 `kind` 与 `isComposingRef` 复位回 `"all"`，导致隐藏状态下 `kind` 永久卡死在 `"app"`，再次键入 `"一"` 时仍沿用 `"app"` 查询而持续返回空列表；切回 `"all"` 的 40ms 防抖窗口也缺少 `isTabSwitching` 保护。

### 改动位置

- [`apps/desktop/ui/src/quickSearchLogic.ts`](apps/desktop/ui/src/quickSearchLogic.ts)：扩展 `shouldShowInlineQuickSearch` 支持 `activeKind` / `kindPinnedQuery` / `isTabSwitching`，允许显式按 `Tab` 停留在非 `"all"` 分类及切回防抖期间保持弹窗可见以便继续按 `Tab` 循环；新增纯函数 `shouldResetInlineKindOnQueryChange`。
- [`apps/desktop/ui/src/useInlineQuickSearch.ts`](apps/desktop/ui/src/useInlineQuickSearch.ts)：补充 `kindPinnedQuery`、`kindSwitching` 与 `kindRef`，在清空/更换/空前缀编辑/收起/引用/打开/suppressed 全路径将 `kind` 与 `isComposingRef` 复位为 `"all"`，并在 `handleSelectKind` 保持 `selectedIndex = -1` 避免抢占回车发消息。
- [`apps/desktop/ui/src/components/QuickSearchPanel.tsx`](apps/desktop/ui/src/components/QuickSearchPanel.tsx)：为 `inlineMode && items.length === 0` 补充「正在切换分类…」与 `当前「{分类}」分类无匹配 · 按 Tab 切换其他分类或回「全部」` 紧凑提示，并在底部补充 `Tab切分类` 提示。
- [`apps/desktop/ui/src/quickSearchLogic.test.ts`](apps/desktop/ui/src/quickSearchLogic.test.ts)：补充 `shouldShowInlineQuickSearch`、`shouldResetInlineKindOnQueryChange` 与 `QuickSearchPanel` 空子分类渲染单测。

### 回滚方法

- 还原上述四个前端文件及本条 `FIX_HISTORY.md` 记录，重跑 `cmd /c npm run build && cmd /c npm run gate`。

---

## v0.13.0+inline-auto-quick-search — 移除秒搜开关按钮、实现主输入框默认常驻全盘秒搜与后台索引/查询链路优化

### 症状

1. 横/竖版悬浮条右侧栏保留独立放大镜开关按钮（`quick-search-toggle` / `打开全盘秒搜`）与二次弹窗输入框，必须先手动点击或按 `Ctrl+K` 才能触发全盘秒搜。
2. 索引器严格懒加载且含 `350ms` 人工休眠，首字输入响应慢；`apply_ntfs_incremental_updates` 在每次增删改时克隆全量 10 万条 `path_lower` 做去重，`merge_tier2_ntfs_volumes` 重复调 `dirs::home_dir()` 系统调用，`query_paged` 每次击键全表克隆 `frecency` 且全量 `sort_by`；另外中文长句连续输入时偶发 `nucleo` 跨字子序列误匹配导致列表迟迟不收敛消失。

### 根因

1. [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx) 将全盘秒搜设计为按钮切换式双输入框弹窗，未直连主栏 [`ComposerPrimitive.Input`](apps/desktop/ui/src/components/FourSchemes.tsx) 的实时输入流。
2. [`search.rs`](apps/desktop/src-tauri/src/search.rs) 缺少基于活跃度的动态 USN 轮询退避、全量查询 `Top-K` 局部排序、前缀无命中剪枝及长句禁用子序列 `Fuzzy` 收敛门控。

### 改动位置

- [`apps/desktop/src-tauri/src/search.rs`](apps/desktop/src-tauri/src/search.rs) 与 [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)：
  - `lib.rs` 启动后调用 `spawn_background_indexer_deferred(600ms)` 错峰静默预热 Tier 1（~60–170ms）与 Tier 2，且主动查询触发时零延迟启动；
  - 新增 `compute_usn_poll_interval_secs`（活跃期 2s、空闲 >= 30s 自动降频至 10s）、`apply_ntfs_incremental_updates` 改为仅追踪增量键的零全表克隆去重；
  - `compact_parent_display` 单次缓存 `home_dir`，`merge_tier2_ntfs_volumes` 并行构建多盘 `SearchEntry`，`frecency` 改用 `RwLock` 零克隆读取，`score_entries_against_query_paged` 改为 `select_nth_unstable_by` Top-K 局部排序，并新增 `is_natural_sentence_query` / `should_allow_fuzzy_fallback` 限制中文长句子序列散落误命中，补充对应单测。
- [`apps/desktop/ui/src/quickSearchLogic.ts`](apps/desktop/ui/src/quickSearchLogic.ts)（含 [`quickSearchLogic.test.ts`](apps/desktop/ui/src/quickSearchLogic.test.ts)）：新增 `normalizeInlineSearchQuery`、`isPrunedByDeadPrefix`（单调无命中前缀 0ms 前端短路）、`shouldShowInlineQuickSearch` 与 `resolveInlineQuickSearchKeyCommand`（未按 `↓` 选行时 `Enter` 保持原发送对话语义）。
- [`apps/desktop/ui/src/useInlineQuickSearch.ts`](apps/desktop/ui/src/useInlineQuickSearch.ts)、[`QuickSearchPanel.tsx`](apps/desktop/ui/src/components/QuickSearchPanel.tsx)、[`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)（含 [`DesktopBarApp.test.ts`](apps/desktop/ui/src/DesktopBarApp.test.ts)）：移除横/竖版 `quick-search-toggle` 按钮，主输入框打字默认实时秒搜（40ms 防抖 + IME 组合期防抢跑），命中即现、继续打字至无匹配结果时自动收起无空框保留，`Ctrl+K` 聚焦主输入框，`QuickSearchPanel` 新增紧凑 `inlineMode`。
- [`docs/CODEBASE_INDEX.md`](docs/CODEBASE_INDEX.md)：补充 `useInlineQuickSearch.ts` 并同步主索引描述。

### 回滚方法

- 还原上述改动文件（并移除 `apps/desktop/ui/src/useInlineQuickSearch.ts`），恢复 `FourSchemes.tsx` 的 `quick-search-toggle` 按钮并重跑 `cmd /c npm run build && cmd /c npm run gate` 即可恢复原按钮触发模式。

---

## v0.13.0+overlay-capture-exclusion-fix — 修复默认不隐藏截屏时 `overlay` 蓝框/角标反污染 `BitBlt` 视觉切分导致工具栏先粗粘连后变准的问题

### 症状

1. 用户在 SolidWorks CommandManager 同一次测试会话中，前 3 次点击（`Pick #1..#3`）拾取到 `341×83`、`190×83`、`98×83` 等横跨多个按钮的大块区域，标签出现 `SolidWorks 按钮` 或串联多个相邻按钮的乱码 OCR（如 `扫搐切除圆角线性阵@放样切除列边界切除`）；几秒后在同一工具栏再次点击（`Pick #4..#6`）却突然恢复为精准的 `89×18 边界切除`、`121×28 放样凸台/体` 与 `36×83 曲线 SplitButton`。
2. 对应的 `-clean.png` 抓图中依然可见蓝框边框、蓝色渐变填充、暗色悬浮提示条以及 `①/②/③` 角标。

### 根因

1. **主因 — `overlay` 窗口的 `WDA_EXCLUDEFROMCAPTURE` 被错误绑定到了 `config.hide_from_screen_capture`**：
   - `config.hide_from_screen_capture` 默认为 `false`（让 OBS / 远程桌面能看到主悬浮条 **Bar**），但 [`lib.rs`](apps/desktop/src-tauri/src/lib.rs) 初始化时用同一个 `exclude_capture = false` 传入 `init_overlay_window`，且 `apply_capture_affinity_to_windows` 在设置变更/重载时也会把 `"overlay"` 一并切成 `WDA_NONE`。
   - 这导致整个拾取引擎依赖的不变量（`overlay` 始终带 `WDA_EXCLUDEFROMCAPTURE`，`BitBlt` 原生无遮挡）失效：`PenStart gen=1` 跨越 4 秒 `HITMAP_TTL` 重建 `StaticVisualHitMap` 时，悬浮条自身的蓝色高亮边框和提示气泡直接进入 `BitBlt` 截屏，把工具栏按钮之间 5px 的空白间隙连成一体，引发 `segment_horizontal_ribbon_entries` 大块粘连、`detect_sw_toolbar_hovered_button_rect` 失准以及 OCR 串词；而 `PenEnd` 隐藏叠加层后，`PenStart gen=3` 在空白视口重启并恰逢 4 秒缓存过期重切干净画面，因此后 3 次全部精准。
2. **次因 — 状态栏长句按逗号分句缺失**：[`solidworks.rs::derive_sw_label_from_description`](apps/desktop/src-tauri/src/pick/adapters/solidworks.rs) 未在首句超过 18 字时按全/半角逗号截断首分句（如 `"插入各种类型的自定义孔，例如..."`），导致兜底退回 `"SolidWorks 按钮"`。

### 改动位置

- [`apps/desktop/src-tauri/src/lib.rs`](apps/desktop/src-tauri/src/lib.rs)：新增 `resolve_bar_capture_exclusion` 与 `resolve_overlay_capture_exclusion` 将 Bar 与 Overlay 的截屏排除策略解耦，`overlay` 除非显式传入 `--dev-allow-capture` 否则始终启用 `WDA_EXCLUDEFROMCAPTURE`；`apply_capture_affinity_to_windows` 仅更新 `"bar"`，禁止触碰 `"overlay"`。新增单测 `overlay_capture_exclusion_stays_enabled_when_bar_hide_is_false`。
- [`apps/desktop/src-tauri/src/window.rs`](apps/desktop/src-tauri/src/window.rs)：`init_overlay_window` 记录 `[OVERLAY] WDA_EXCLUDEFROMCAPTURE enabled/failed` 启动日志便于核验。
- [`apps/desktop/src-tauri/src/config.rs`](apps/desktop/src-tauri/src/config.rs)：更新 `hide_from_screen_capture` 注释明确仅控制悬浮条 **Bar**。
- [`apps/desktop/src-tauri/src/pick/adapters/solidworks.rs`](apps/desktop/src-tauri/src/pick/adapters/solidworks.rs)：`derive_sw_label_from_description` 在首句 > 18 字时按逗号回退提取主语分句并补充单测断言。

### 回滚方法

- 还原 `lib.rs`、`window.rs`、`config.rs`、`solidworks.rs` 及本条 `FIX_HISTORY.md` 记录并重跑 `cmd /c npm run gate` 即可恢复原共享亲和度逻辑。

---

## v0.13.0+capsule-compact-renumber — 删除胶囊后严格按输入框现存位置从左到右 `1, 2, 3…` 顺次重排并同步屏幕角标

### 症状

- 用户连续拾取 `①..⑤` 共 5 枚胶囊后删除前 4 枚，输入框仅剩原 `⑤` 时，胶囊仍显示旧编号 `⑤`，随后再拾取新元素得到 `②`，导致输入框出现 `⑤, ②` 的乱序编号。

### 根因

- 后端 `PickCounterState` 仅按剩余胶囊数决定「下一枚新拾取」的编号，但删除已有胶囊时前端 `DesktopBarApp.tsx` 未对保留在输入框内的剩余胶囊同步执行位置重排（`1, 2, 3…`），`overlay.js` 剔除高亮后也未重排屏幕剩余角标。

### 改动位置

- [`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx) 与 [`DesktopBarApp.test.ts`](apps/desktop/ui/src/DesktopBarApp.test.ts)：新增纯函数 `renumberPickAttachments`，在 `handleRemovePick`、`pick-captured`、`pick-updated`、`handleQuickSearchCite`、`handleSendMessage` 全路径严格按输入框内现存胶囊下标顺次重排 `seq`、`title`/`summary`/`appName` 圆圈序号及 `[DSB-PICK #N ...]` 头部标记并补充单测。
- [`overlay.js`](apps/desktop/src/overlay.js) 与 [`overlay.test.ts`](apps/desktop/ui/src/overlay.test.ts)：新增 `renumberSyncedPickedItems`，在 `pen:sync_picked` 删除被删高亮的同时将屏幕剩余高亮角标与输入框排序严格重排为 `1, 2, 3…` 并更新单测。

### 回滚方法

- 回滚 `DesktopBarApp.tsx` 的 `renumberPickAttachments` 与 `overlay.js` 的 `renumberSyncedPickedItems` 即可恢复保留旧编号行为。

---

## v0.13.0+sw-ui-ocr-zorder-fix — 修复 SolidWorks 按钮长期卡在「识别中…」、提升工具栏/菜单切分与 OCR 精度、修复下拉菜单遮挡蓝框

### 症状

1. **SolidWorks 工具栏/下拉菜单拾取后胶囊与提示词长期卡在 `按钮 · 识别中…`**：如 `Pick #1`、`#2`、`#4`、`#5` 在发送时仍显示 `识别中…`。
2. **CommandManager 竖列小图标与 `#32768` 菜单命中精度/OCR 准确度欠佳**：如草图栏竖排 3 枚小图标被合并成 `26×83` 长条、`线性草图阵列` 等三行堆叠按钮底部越界、以及 `#32768` 菜单左侧图标与蓝色选中边框干扰 `WinRT OCR`。
3. **中键点下拉箭头 ▼ 打开 `#32768` 下拉/多级子菜单后，绿色/蓝色高亮框被新弹窗 Z 序遮挡**。

### 根因

1. **`solidworks_flow.rs` 先占位后异步 + Full-Stage `patch_capsule_in_bar` 空转**：`try_execute_solidworks_tap_pick` 先以 `allow_ocr=false` 注入 `"按钮 · 识别中…"` 占位胶囊再后台 OCR 调用 `patch_capsule_in_bar`；但 `patch_capsule_in_bar` 在 `is_full_stage_bar_active()` 下从不向 `bar` 推送 `pick-updated`，前端 `DesktopBarApp.tsx` 也无更新处理。
2. **窄图标列阈值 & `#32768` 菜单图标间距偏移**：
   - `hitmap.rs::segment_horizontal_ribbon_entries` 中 `is_bridged_stacked` 要求 `(c1 - c0) >= 48`，导致宽度 `< 48` 的 3 行纯图标竖列合并成高条；三行堆叠按钮垂直 `pad=2` 也容易压到下一行上沿，且未用原生悬停高亮框（`detect_sw_toolbar_hovered_button_rect`）精修粗糙视觉框。
   - `solidworks.rs::ocr_crop_from_raw_capture` 在 `#32768` 高 DPI 菜单项上按固定 `(h-2).clamp(18, 26)` 裁切左图标且用角落 `(0,0)`（蓝框边框色）作白边填充，导致图标笔画和边框染色混入 OCR；`enricher.rs::is_tooltip_window_class` 漏了 `cmfctooltip`。
3. **弹窗创建重排 `HWND_TOPMOST` Z 序且 `#32768` 无 `GW_OWNER`**：新弹出 `#32768` 菜单排在既有 `overlay` 窗口之上，同屏移动时 `relocate_overlay_to_point` 早退不再重新置顶；且 `#32768` 无 `GW_OWNER`，未将同进程弹窗判为 `OverlayWindowOwner::Neutral`。

### 改动位置

- **消除占位 `识别中…` 与补全 `pick-updated` 链路**：
  - [`solidworks_flow.rs`](apps/desktop/src-tauri/src/pick/solidworks_flow.rs)：Win32 UI 拾取改为先抓取位图并同步完成 `enrich_box_semantics(..., raw_ref, true)` + `ocr_crop_from_raw_capture` + `derive_sw_label_from_description`，再一次性提交真实名称。
  - [`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs) 与 [`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)：修复 `patch_capsule_in_bar` 在 Full-Stage 下推送 `pick-updated`，前端新增 `applyPickPatchToList` 与 `pick-updated` 处理及单测。
  - [`enricher.rs`](apps/desktop/src-tauri/src/pick/enricher.rs)：`is_tooltip_window_class` 增加 `cmfctooltip`。
- **切分精度、原生悬停贴合与 OCR 精修**：
  - [`hitmap.rs`](apps/desktop/src-tauri/src/pick/hitmap.rs)：允许窄 3 行竖排图标列按行拆分为独立图标块，并对 3 行堆叠行收紧行边界防串行。
  - [`solidworks.rs`](apps/desktop/src-tauri/src/pick/adapters/solidworks.rs)：新增 `derive_sw_label_from_description`、`should_prefer_native_sw_hover_rect` 与 `find_horizontal_icon_text_split_x`，为 `#32768` 冷命中即刻读取 `read_win32_popup_menu_entries`，并用内部背景中位数填充替代 `(0,0)`。
- **弹窗 Z 序压盖与父窗作用域保持**：
  - [`window.rs`](apps/desktop/src-tauri/src/window.rs) 与 [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)：新增 `ensure_overlay_above_topmost_popups`（仅当上方存在外部可见顶层窗时无焦点重新置顶 `overlay`），并在 `PenHover`/`PenMouseDown`/`PenWheelScroll` 及 `dsb-uia-hover` 调用；[`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs) 对同 PID 无 Owner 弹窗保持 `Neutral` 并在 `emit_overlay_picked` 归属回主窗。

### 回滚方法

- 回滚上述文件本次改动即可恢复原有异步 OCR 占位与 `overlay` 静态 Z 序逻辑。

---

## v0.13.0+overlay-sync-fix — 删除胶囊同步清除屏幕高亮 & 跨应用切换自动隔离前序软件高亮

### 症状

1. **Bar 内点 `×` 删除或清空胶囊后，屏幕上对应的高亮/徽章依然残留**：如在 SolidWorks 中连续拾取多个要素并删除部分胶囊后，涂鸦/高亮层（`overlay`）仍保留全部旧序号与几何高亮直至松开 `Ctrl`（`PenEnd`）。
2. **从一个软件切到另一个软件继续拾取时，前一个软件的元素高亮仍悬浮在前台**：例如在 SolidWorks 拾取元素后再切换到其他软件点击或悬停时，SolidWorks 的旧高亮持续留在顶部透明层上干扰视线。

### 根因

1. **Bar 胶囊与 Overlay 高亮缺乏共享唯一 ID 及删除回传通道**：各拾取流发送 `pen:picked` 至 `overlay` 时只带 `n`/`geometry`/`rect`（未携带与 `PickCapsulePayload.id` 对齐的共享唯一 `id`），且前端删除/清空胶囊调用 `reportCapsulesCount` 后，后端 `bar_report` 仅更新 `PickCounterState`，从未向 `overlay` 下发 `pen:sync_picked` 清理对应高亮。
2. **`overlay` 绘图循环缺少窗口归属作用域（`ownerHwnd`）隔离**：`state.pickedItems` 无所属窗口元数据且无条件全部绘制；且需要在悬停/中键点击 ATP 自身悬浮条（如拾取模式中点击 Bar 胶囊 `×`）及同进程下拉菜单时不误隐藏当前外部应用的高亮。

### 改动位置

- **共享拾取 ID 与跨窗高亮归属作用域**：
  - [`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs)：新增 `next_pick_capsule_id`、`resolve_root_owner_hwnd`、`is_overlay_neutral_shell_class`、`OverlayWindowOwner` / `classify_overlay_window_owner`、`is_point_on_own_bar`、`resolve_active_external_owner_at`、`enrich_picked_event_payload`、`emit_overlay_picked` 及单测；更新 Dose 2 / Visio / AutoCAD / HitMap / UIA 单点拾取流传递共享 `capsule_id` 与 `root_hwnd`/`target_pid`。
  - [`solidworks_flow.rs`](apps/desktop/src-tauri/src/pick/solidworks_flow.rs)、[`blue_selection.rs`](apps/desktop/src-tauri/src/pick/blue_selection.rs)、[`office_flow.rs`](apps/desktop/src-tauri/src/pick/office_flow.rs)、[`red_flow.rs`](apps/desktop/src-tauri/src/pick/red_flow.rs)：统一通过 `emit_overlay_picked` 派发 `pen:picked` 并同步传入相同 `capsule_id` 至 `inject_capsule_into_bar_with_meta`。
- **前后端删除同步与钩子路由活跃窗口追踪**：
  - [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)：扩展 `BarReportPayload`（`activePickIds`、`removedPickId`、`clearAllPicks`），新增 `build_pen_sync_picked_payload` / `emit_overlay_sync_picked` 并在 `submitted`、`capsules_cleared`、`capsules`（`!after_insert`）派发 `pen:sync_picked`；在 `dsb-hook-router` 的 `PenStart`、`PenHover`（40ms 节流）、`PenMouseDown` 追踪外部 `ownerHwnd` 并派发 `pen:active_window`。
  - [`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)、[`tauriBridge.test.ts`](apps/desktop/ui/src/tauriBridge.test.ts)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)：`handleRemovePick` 与 `handleClearPicks` 上报 `removedPickId` / `activePickIds` / `clearAll`；补充 camelCase 单测。
- **Overlay 同步剔除与按窗显隐过滤**：
  - [`overlay.js`](apps/desktop/src/overlay.js) 与 [`overlay.test.ts`](apps/desktop/ui/src/overlay.test.ts)：新增 `normalizeOwnerHwnd`、`isPickedItemVisibleForOwner`、`syncPickedItems` 与 `pen:sync_picked` / `pen:active_window` 监听、`removedPickIds` 乱序防复活及单测。

### 回滚方法

- 回滚上述文件的 `pen:sync_picked`、`pen:active_window`、`emit_overlay_picked` 与 `ownerHwnd` 过滤改动即可恢复会话期全量绘制 `state.pickedItems`。

---

## v0.13.0+electron-uia-fix — 修复 Antigravity/Electron 多 Document 拾取退化、阻断健康 IDE 盲切视觉框并修复胶囊计数契约

### 症状

1. **Antigravity 内句子/按钮拾取明显变差（偶发提示「在背景停留 1 秒后可点选」或直接错位落入整条宽视觉框）**：实测 `bar.log` 在 `(464,1319)`、`(662,365)` 等点位出现 `Tap pick on background ignored before 1s dwell ... (Chrome_WidgetWin_1)`，而另两次点击落入 `category=button` 的整条 `Debug V0.13.0 Issue` 巨宽误切视觉框，未能命中真实 `Text` 句子与 `Button`（如 `Orchestrator` 模型选择器）。
2. **连续拾取两枚胶囊时均显示 `①`（`in_flight=1 composer_count=0`）**：`reportCapsulesCount` 上报后后端 `composer_count` 始终停留在 `0`。

### 根因

1. **Electron/Antigravity 双 `Document` UIA 树陷阱 + 盲切视觉兜底**：
   - Antigravity 存在空启动页 `[0] Document (data:text/html, aid="RootWebArea", name="")` 与真正承载工作区 DOM 的 `[1] Document (aid="RootWebArea", name="... - Antigravity")`。
   - `uia_fast.rs::find_target_light` 在直接 `ElementFromPoint` 命中未钻透的 `[0] Document` 后提前 `return Some(drilled)`，跳过了自顶向下从 `root_hwnd` 重钻；且 `uia_logic.rs::is_semantic_leaf_or_control` 将通用 `aid="RootWebArea"` 误计为有效语义标识，`drill_deepest_light` 也将未下钻的空 `Document` 当作有效叶子，过早终止对 `[1] Document` 的回溯。
   - 一旦 UIA 被判为 `Background`，`tap`/`hover` 会跌入未排除健康 `ide`/`browser` Chromium 渲染窗口的 `inspect_non_uia_hitmap_at -> StaticVisualHitMap`，将消息列表和底部栏切成整条错位按钮。
2. **前后端序列化键名不一致**：`tauriBridge.ts` 中 `reportCapsulesCount`/`reportBarDiagnostic` 传了 `snake_case` 字段（`capsule_count`、`after_insert` 等），而 Rust `BarReportPayload` 配了 `#[serde(rename_all = "camelCase", default)]`，导致字段反序列化全部取默认值 `0/false`。

### 改动位置

- **Electron 多 `Document` 排序与回溯**：
  - [`uia_logic.rs`](apps/desktop/src-tauri/src/pick/uia_logic.rs)：新增 `is_generic_document_automation_id`（屏蔽 `RootWebArea`）与 `is_meaningful_drill_hit`（未下钻的 `Window`/`Document` 绝不提前截断回溯），更新 `is_semantic_leaf_or_control` 及单测；
  - [`uia_fast.rs`](apps/desktop/src-tauri/src/pick/uia_fast.rs)：`find_target_light` 对卡在壳层（同节点或未下钻 `Window`/`Document`/`Pane`）的 direct hit 保存 `direct_window_fallback` 后继续落入 `root_hwnd` 树钻取，`drill_deepest_light` 改调 `is_meaningful_drill_hit`，`HOVER_WALL_BUDGET_MS` 微调至 `200ms`。
- **阻断健康 UIA-first IDE/浏览器盲切视觉框与诊断补充**：
  - [`pick/mod.rs`](apps/desktop/src-tauri/src/pick/mod.rs)：在 `should_block_non_uia_hitmap_on_child` 中阻断健康 UIA 优先（`preferred_layers[0] == Uia`）且 `semantic_adapter ∈ {"ide", "browser"}` 下的 `is_chromium_render_class` 非弹窗子窗触发 `StaticVisualHitMap`/`MsaaHitMap`，补充单测与 `[uia=...]` 背景日志。
- **前后端 `BarReportPayload` 契约对齐**：
  - [`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts) 与 [`tauriBridge.test.ts`](apps/desktop/ui/src/tauriBridge.test.ts)：`reportBarDiagnostic` / `reportCapsulesCount` 统一发送 camelCase 字段并补单测；
  - [`lib.rs`](apps/desktop/src-tauri/src/lib.rs)：为 `BarReportPayload` 各多词字段增加 `#[serde(alias = "...")]` 双格式兼容及单测。

### 回滚方法

- 回滚上述五个源文件改动即可恢复原有 UIA 钻取提前返回逻辑与 `StaticVisualHitMap` 兜底行为。

---

## v0.13.0+ux-swdim-fix — 按输入框剩余元素计数胶囊序号、修复 SolidWorks 草图尺寸拾取、记忆每 Harness 上次对话并消除打字/输入法卡顿

### 症状

1. **删除部分胶囊后下一枚拾取序号未按输入框剩余数量续排**：如删除第 3 枚胶囊后，下一次拾取仍顺延旧单调上限，而不是紧跟当前输入框中剩余胶囊数量。
2. **SolidWorks 草图编辑态无法点选驱动尺寸（如 `Σ 12.75`）**：草图线与草图点可稳定选中，但标注尺寸落空。
3. **重启应用或切换 Harness 后不记忆上次对话**：每次重启或切换 Harness 会重置到工作区首条会话或新建草稿。
4. **Bar 内连续打字与拼音输入法候选框弹出卡顿**：快速输入或呼出 IME 候选窗时明显顿挫；`bar.log` 显示打字期间高频触发 `bar_set_hit_rects` 与 Liquid Glass 重栅格化。

### 根因

1. `PickCounterState::allocate_next` 使用 `self.last_issued.max(self.composer_count) + 1`，且 `sync_from_composer(..., false)` 在 `live_count > 0` 时保留旧 `last_issued`；前端 `handleRemovePick` 仅在清空到 0 时重置 `pickSeqRef`，且 `pick-captured` 未同步上报 `reportCapsulesCount(next.length, true)`。
2. `ISketch` 在 SolidWorks COM `IDispatch` 上不暴露 `GetFeature` 属性，导致 `try_pick_sketch_direct_entities` 优先级 2 直接跳过尺寸遍历；同时 `IAnnotation::GetPosition` 返回文本框锚点（常为左上角），原有对称矩形与单一坐标系投影容差偏窄。
3. `PersistedPrefs` 仅持久化了当前 `harness`，启动与切换路径多处直接调用 `makeDefaultSelection` 且 `refreshActiveHarness` 缺省回落 `sessions[0]`。
4. `FourSchemes.tsx` 外壳使用 `transition-all` 配合输入区 `h-7`，打字/聚焦期间引发多帧几何过渡，连带 `ResizeObserver` / `MutationObserver` 反复重算位移贴图与 `bar_set_hit_rects`；输入与 IME 组合期间未暂停 DXGI 背景帧拉取与后台目录全量刷新。

### 改动位置

- **Rust 胶囊计数器**：[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)（`PickCounterState::allocate_next`、`PickCounterState::sync_from_composer`、单测 `pick_counter_follows_live_composer_capsule_count_and_handles_rapid_picks`）。
- **SolidWorks 草图尺寸拾取**：[`solidworks_com.rs`](apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs)（`resolve_sketch_feature_for_dimensions`、`is_cursor_hitting_dim_anchor`、`try_pick_sketch_direct_entities` 优先级 2 `FeatureByName` + `FirstFeature`/`GetFirstSubFeature` 回退、双空间投影及单测）。
- **UI 胶囊序号、每 Harness 对话记忆与输入去抖**：
  - [`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)（`PersistedHarnessSelectionMap`、`upsertHarnessSelectionMemory`、`buildRestoredSelection`、`resolveCatalogRefreshSelection`、IME/打字静默期内延后 `antigravity` catalog 刷新、`pick-captured`/`handleRemovePick`/`handleQuickSearchCite` 按输入框计数同步、`shouldScheduleHitSyncFromMutations` 忽略 `TEXTAREA`/`INPUT` 属性抖动）；
  - [`FourSchemes.tsx`](apps/desktop/ui/src/components/FourSchemes.tsx)（将外壳 `transition-all` 收敛为 `transition-[box-shadow,border-color,opacity]`，移除输入区冲突 `h-7`）；
  - [`LiquidGlassSvgDefs.tsx`](apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx)（`ResizeObserver` 90ms 防抖与 `< 2px` 抖动跳过、`MutationObserver` 过滤非玻璃节点、`compositionstart`/`compositionend`/`input` 期间暂缓 DXGI 背景帧与 canvas 重绘并在空闲后补帧）；
  - [`HarnessRuntime.tsx`](apps/desktop/ui/src/components/HarnessRuntime.tsx)（使用 ref + `useMemo` 稳定 `useExternalStoreRuntime` 配置）；
  - [`antigravity_watch.rs`](apps/desktop/src-tauri/src/antigravity_watch.rs)（将 `CATALOG_COOLDOWN` 由 2s 提升至 8s）；
  - [`DesktopBarApp.test.ts`](apps/desktop/ui/src/DesktopBarApp.test.ts)（新增每 Harness 记忆恢复与输入区 `MutationObserver` 过滤单测）。

### 回滚方法

- 回滚本节对应符号改动即可；若需恢复旧单调递增编号，将 `PickCounterState::allocate_next` 改回 `self.last_issued.max(self.composer_count) + 1`。

---

## v0.13.0+ppt-fix — 修复 WPS/PPT 缩略图切页与单卡识别、WPS 表格框选与去表名胶囊、输入区滚动条、胶囊序号同步及 SolidWorks 草图拾取

### 症状

1. **WPS 演示（及 PPT）在左侧缩略图切页后未点击画布时图形拾取错位或退化**：`ActivePane.ViewType` 停留在缩略图窗格（非 `ppViewSlide`）导致 `PointsToScreenPixelsX/Y` 返回左偏缩水的 `slide_rect`（实测 `(1, 245, 1057×595)`），进一步被 `PptCacheStore` 锁死，使画布右/下半点击被 `is_point_outside_cached_ppt_slide` 拦截并退化为整块 `KxWppView` `tap`，左侧点击则按错位坐标误命中另一侧图形。
2. **WPS 演示左侧缩略图栏整栏被判成背景（`Group · KxWppView`）**：悬停/点击左侧缩略图页卡时 `segment_icon_card_grid_entries` 未检出 `272×155` 缩略图卡片，导致无法按单页缩略图精确锁定（如 `第6页缩略图`）。
3. **`self_heal` 对 `wps.exe`/`wpp.exe` 等 Office 进程误触发 `GiantBoxMonolith`**：落入 UIA 的 `KxWppView` 面积占比 `> 45%`，连续 3 帧将进程会话内层序降级为 `[MsaaHitMap, StaticVisualHitMap, Uia]`（`WatchdogOnly`），连带导致右侧 CEF 边栏丢失语义标签。
4. **`StaticVisualHitMap` 误扫 WPS `mdiClass` 画布产出乱码 OCR**：被降级且读到缩水 `slide_rect` 后，`inspect_non_uia_hitmap_at` 直接扫描 `mdiClass` 并由 `derive_office_chrome_subband` 把幻灯片主体误判为 `BottomNotesBar`，将文本识别为乱码按钮（`class="mdiClass"`）。
5. **WPS 表格 `Address` 2 参数重载报错与蓝笔框选/套索返回空、`Sheet!` 胶囊过长**：
   - `excel_com.rs` 多处直接调用 `$rng.Address($false, $false)`，在 WPS `KET.Application` 晚绑定 COM 下抛出 `"找不到“Address”的重载，参数计数为:“2”。"`；多格 `$sh.Range($c1, $c2)` 框选时 `Get-ExcelAddress` 返回空且 `Lasso` 有 `+2/-2` 内缩，导致退化为 `CanvasNodes`（`画布·1个节点`）。
   - 胶囊标题带长工作表名前缀（如 `全量工作 原子化总表!E5`），多文件同格拾取缺少 `(1)`/`(2)` 区分。
6. **主输入区多行溢出时弹出 Windows 白色原生滚动条 / 横栏单行裁切**：`<ComposerPrimitive.Input>` 缺少 `.atp-scroll-dark`/`.atp-scroll-light` 与 `overflow-y-auto`，横向栏含 `whitespace-nowrap`。
7. **清空/发送胶囊后前端胶囊序号继续累加（出现从 `12` 开始）**：后端 Rust 已在 `submitted`/`capsules_cleared` 将 `pick_counter` 归零（截图红框及 `[DSB-PICK #1]` 为 ①），但前端 `pickSeqRef` 未归零导致 UI 胶囊角标顺延为 `⑫`。
8. **SolidWorks 草图编辑态完全无法点选草图图元**：官方 `IModelDocExtension::SelectByRay` 仅支持 Face/Edge/Vertex，不支持草图线段、草图点、驱动尺寸及封闭草图轮廓，导致 `[草图编辑态]` 下 `SelectByRay` 全部落空并被静默跳过。

### 根因

1. `ppt_com.rs` 未先临时激活 `ViewType == 1` 主幻灯片窗格测准缩放与投影坐标，Rust 侧 `resolve_slide_rect_single_pass` 缺脏框拒收与回退；`derive_symmetric_office_subband` 未区分 `LeftThumbnailStrip` 与 `BottomNotesBar` 对 `estimated` 框的容忍度。
2. `hitmap.rs::segment_icon_card_grid_entries` 使用全行中位数背景估测（被 79% 宽白色缩略图卡污染）且宽高上限过小（`<= 240×160`、`diff >= 20`），无法检出 WPS `wps-slide-thumbs` 缩略图卡。
3. `self_heal.rs::record_hover_box_core` 未豁免 `office`。
4. `pick/mod.rs::inspect_non_uia_hitmap_at` 未按 `semantic_adapter == "office"` 拦截 `mdiClass` 等直接文档画布类；`office.rs` 未拒绝左缩水异常 `slide_rc`。
5. `excel_com.rs` 缺少多签名 + `Row/Column` 算式 `Get-ExcelAddress` 兜底与 `$sh.Range` 字符串/`Cells.Item` 回退；`office_flow.rs` 套索角落带 `+2/-2` 内缩且边线格点缺少 `±3px` 触碰微探测；Excel 显示名格式化拼接了 `sheet!` 且前端未对跨文件同坐标去重。
6. `FourSchemes.tsx` 两处 `<ComposerPrimitive.Input>` 未挂 `.atp-scroll-*` 类，且 `index.css` 中缺少 `::-webkit-scrollbar-track/corner/button` 隐藏规则。
7. `DesktopBarApp.tsx` 的 `handleClearPicks`、`handleSendMessage` 与最后一枚胶囊的 `handleRemovePick` 未重置 `pickSeqRef.current = 0`，且 `buildPickAttachmentFromCapturedPayload` 未优先同步后端 `[DSB-PICK #N]` 序号。
8. `solidworks_com.rs` 在 `ViewportRayOnly`/`Auto` 路径缺少活动草图（`SketchManager.ActiveSketch`）的只读 COM 坐标投影命中判定。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/ppt_com.rs`：
  - `build_ppt_snapshot_com_script`：在 Normal 视图下检测 `ActivePane.ViewType != 1` 时先读缩略图选区，再在 `try ... finally` 中临时 `$slidePane.Activate()` 测准 `Zoom`/`PointsToScreenPixelsX/Y` 后恢复原 `ActivePane`（零 `.Select()`、零 `exit`），上报 `winViewType`/`measuredPaneType`/`splitHorizontal`/`splitVertical`。
  - `PptSlideSnapshot`、`PptCacheStore`、`trim_canvas_to_slide_pane`、`resolve_slide_rect_with_pane_guard`、`parse_and_project_snapshot_json_with_prev`、`is_point_outside_cached_ppt_slide`、`ppt_com::run`：新增 `slide_rect_estimated` 与 `last_trusted_slide_rect` 及脏框回退、`office::find_office_layout_rects` 注入。
- `apps/desktop/src-tauri/src/pick/hitmap.rs` & `apps/desktop/src-tauri/src/pick/mod.rs`：
  - `segment_slide_thumbnail_strip_entries` / `resolve_slide_thumbnail_label` / `segment_container_auto_in_rgba`：对 `wps-slide-thumbs` 按最左窄槽背景均值 + 垂直投影 + 紧密列占用 + 2px 外框高亮色度检测逐卡分割，并在 `inspect_office_subband_visual_at` 结合缓存 `ppt_com` `(slide_index, slide_count)` 映射为 `第N页缩略图`。
  - `derive_symmetric_office_subband`：允许 `estimated` 快照推导 `LeftThumbnailStrip` 但屏蔽 `BottomNotesBar`。
  - 新增 `should_block_non_uia_hitmap_on_child` 拦截 `mdiClass` 等直接画布，更新 `extract_office_display_from_adapters`、`generate_refined_display_name`、`enrich_capsule_meta_with_display_name` 统一输出无工作表名裸坐标（如 `E3:E8`）。
- `apps/desktop/src-tauri/src/pick/self_heal.rs`、`office.rs`、`profile.rs`：`record_hover_box_core` 豁免 `Some("office")`；`derive_office_chrome_subband` 拒绝左缩水 `slide_rc` 与异常大 `BottomNotesBar`；补齐 WPS 进程 `ignore_canvas_classes`。
- `apps/desktop/src-tauri/src/pick/adapters/excel_com.rs` & `apps/desktop/src-tauri/src/pick/office_flow.rs`：
  - `ConvertTo-ExcelColName` + 四级 `Get-ExcelAddress`（`Address($false,$false)` → `Address()` → 属性 `Address` → `Row/Column/Rows.Count/Columns.Count` 算式）；`EXCEL_RANGE_BODY_PS` 边线 `±3px` 触碰微探测 + 贴边内进（`0.06/0.14/0.28`）+ `$sh.Range` 字符串/`Cells.Item` 三重兜底；`resolve_excel_drag_endpoints` 取消 `Lasso` `+2/-2` 内缩并对 `Box` 坐标规范化；`format_excel_cell_display_name` 与 `office_flow.rs` 胶囊标题去工作表名（同时在 `target_locator`/`excel_sheet:` 保留完整表名供实操写回）。
- `apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`：
  - 新增 `invert_rigid_math_transform`、`sample_sketch_arc_points`、`point_in_screen_polygon`、`is_point_inside_sketch_chains`、`try_pick_sketch_direct_entities`、`try_build_sketch_region_item` 及 `SwTargetFamily::SketchEntity` 中文精炼命名；在草图编辑态按 **草图点（10dip）→ 草图尺寸（42×18dip）→ 草图线段/圆/圆弧（10dip，含 3D 线段投影高光）→ 底层 3D 模型射线 → 闭合草图轮廓内部** 顺序只读拾取，零 UIA、零选区副作用。
- `apps/desktop/ui/src/DesktopBarApp.tsx` & `apps/desktop/ui/src/DesktopBarApp.test.ts`：
  - 新增 `deduplicateExcelCapsuleDisplayName`（跨文件同单元格坐标 `(1)/(2)` 去重，同文件复用）；新增 `resolveCapturedPickSeq` 优先对齐 `[DSB-PICK #N]` / 圈号序号，并在清空/发送/删空最后一枚胶囊时重置 `pickSeqRef.current = 0`。
- `apps/desktop/ui/src/components/FourSchemes.tsx`、`apps/desktop/ui/src/index.css`、`apps/desktop/src/bar-ui.html`：为横竖栏 `<ComposerPrimitive.Input>` 添加 `overflow-y-auto`、`.atp-scroll-dark`/`.atp-scroll-light` 与 `whitespace-pre-wrap break-words`，隐藏 WebView2 原生滚动条上下箭头与白底轨道并重编 UI Bundle。
- **新增/更新单测**：`ppt_com::tests`（+2）、`self_heal::tests`（+1）、`pick::tests`（+1 + 断言更新）、`hitmap::tests`（+1）、`office::tests`（+1）、`excel_com::tests`（+1 + 断言更新）、`office_flow::tests`（断言更新）、`solidworks_com::tests`（+1）、`DesktopBarApp.test.ts`（+2）。

### 回滚方法

在工作区执行 `git checkout -- apps/desktop/src-tauri/src/pick/ apps/desktop/ui/src/DesktopBarApp.tsx apps/desktop/ui/src/DesktopBarApp.test.ts apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/index.css apps/desktop/src/bar-ui.html`，还原 `docs/FIX_HISTORY.md` 本条记录，并运行 `cmd /c npm run gate` 验证。

---

## v0.13.0 — Phase 3（Wave M1–M6）：拾取内核自愈解毒与 1:1 指针、随形几何与精炼胶囊、CUA/画布节点底座、全领域 COM/源码专线及独立双模式引导安装器

### 症状

1. **拾取自愈投毒、指针微偏与多屏热路径抖动（Wave M1）**：旧版 `self_heal` 在瞬时慢响应后将 `Forbidden` 永久写死进 `ui-profiles` 导致 Edge/Explorer 等越用越降级；`cursor.rs` 存在 `-0.35` 外扩偏置导致视觉尖端偏离物理热点；跨不同缩放副屏悬停存在 `dip` 换算撕裂，且热路径上无差别的 `PrintWindow`/MSAA 枚举在重型 CAD/办公窗口上有卡顿隐患。
2. **斜划选字误劫持、机械胶囊前缀与缺乏随形高光（Wave M2）**：独立斜划手势偶发抢跑矩形框选，前后端 `Box/Lasso` 判定可能脑裂；红笔涂鸦缺少页码/路径深层备料；SolidWorks 残留 2D 32×32 方框准星；胶囊默认展示 `表格 #1` 等机械分类前缀，不够直观精炼。
3. **复杂嵌套按钮拆碎、黑盒白板失明且缺少后台操控参数直通（Wave M3）**：深层 React/Electron 按钮图标与文字易拆碎，Figma/XMind/飞书白板无 UIA 子节点时框选报空，且胶囊缺少可直接驱动 `cua-driver` `background` 模式的句柄与客户区相对坐标块。
4. **高权限 ATP 连普通权限 Office/Visio/CAD 受阻与跨领域上下文断层（Wave M4–M5）**：每次冷启动 PowerShell COM 耗时高且高/中完整性级别隔离影响 PPT/Word/Excel/Visio/AutoCAD 实时拾取；扫描版 PDF 缺 OCR 兜底；本地 `localhost`/`file://` 网页组件源码反查、桌面多选隐藏后缀/公共桌面解析、SolidWorks 3D 边流光投影及终端报错末 80 行上下文尚未全链路贯通。
5. **新手部署多客户端 MCP 门槛高且耦合主程序体积风险（Wave M6）**：普通用户手工安装 `cua-driver` 与 Office/WPS/SolidWorks/AutoCAD MCP 并配置 DSH/Antigravity/Codex/Claude Code 极易出错，而将安装器塞入 `apps/desktop` 又会破坏核心悬浮条轻量化边界或误伤用户 `~/.dsh/profiles/web` 既有插件（如 `@local/dsh-donegate`）。

### 根因

1. `pick/self_heal.rs` 缺少纯内存指数退避状态机与 `schema_version = 2` 启动迁移清毒；`cursor.rs` SDF 阈值外扩；`window.rs`/`grounding.rs` 未统一按显示器原点计算 Per-Monitor `dip` 且 `captures.rs` 未收紧 `PrintWindow` 白名单。
2. 手势状态未由后端单真源锁定下发，几何协议原仅表达轴对齐 `ScreenRect`，前端 `capsuleFormat.ts` 未优先渲染领域精炼真名 `displayName`。
3. UIA 祖先提升跳数偏小且缺少 `< 14×14dip` 防麻子过滤、独立画布连通域 + WinRT OCR 节点提取器及 `[CUA-TARGET]` 生成器。
4. `broker.rs` 原采用单管道串行锁且无常驻中权限 STA COM 工作线程；`picked_hitmap` 与 `blue_selection` 多选分支未全量透传 `elements` 调用深层适配器。
5. 仓库此前仅提供命令行 `scripts/install-*.ps1`，缺少独立图形化引导向导、多客户端事务级备份合并器与合规独立 DSH 配置扩展包生成器。

### 改动位置

- **Wave M1（止血解毒、1:1 指针、多屏 DPI 与协议冻结）**：
  - `apps/desktop/src-tauri/src/pick/self_heal.rs`、`profile.rs`、`probe.rs`：改为内存 `SessionBackoffState` 指数退避恢复，禁止内置 `Preferred` 降级 `Forbidden`，落地 `schema_version = 2` `migrate_and_detox_profiles_on_startup`。
  - `apps/desktop/src-tauri/src/cursor.rs`：归零 `-0.35` SDF 外扩并内收描边，实现 `(16, 16)` 针尖 1:1 对齐。
  - `apps/desktop/src-tauri/src/captures.rs`、`pick/{uia_fast,enricher,brush_scan,hitmap,grounding,types,mod}.rs`、`window.rs`、`hooks.rs`、`apps/desktop/src/overlay.js`：收紧 `PrintWindow`/悬停热路径预算，实现 `relocate_overlay_to_point` 跨屏无闪搬迁与 1s Dwell 单真源，并在 `pick/types.rs` 冻结 `CapturedGeometry` / `CuaTargetHint` / `PickGestureKind`。
- **Wave M2（手势极简化、红笔备料、随形渲染与 8 胶囊真名 UI）**：
  - `apps/desktop/src-tauri/src/pick/{blue_selection,red_flow,solidworks_flow,mod}.rs`、`captures.rs`、`apps/desktop/src/overlay.js`：移除独立斜划抢跑，后端单真源下发 `gestureMode`；新增 `red_flow.rs` 静默挂载深层适配器页码/路径；支持 `RotatedRect`/`Polyline`/`EdgeChain3D`/`MultiNode` 随形渲染并移除 SW 2D 方框。
  - `apps/desktop/ui/src/{capsuleFormat.ts,DesktopBarApp.tsx}`、`components/{PickPillStrip,FourSchemes}.tsx`（同步重建 `apps/desktop/src/bar-ui.html`）：直显 `① Sheet1!E3:E8` 等精炼真名并支持横条 8 胶囊排布。
- **Wave M3（功能原子 4 铁律、`cua-driver` 底座与画布视觉节点引擎）**：
  - `apps/desktop/src-tauri/src/pick/{uia_logic,fusion,hitmap,cua_bridge,winrt_ocr,canvas_nodes,mod,blue_selection}.rs`：剥离匿名套娃并提升按钮整颗抱团，支持滚轮切换语义层级栈，输出 `[CUA-TARGET]`（`delivery_mode: "background"`），并为黑盒画布提供连通域节点聚类 + `winrt_ocr` 提取。
- **Wave M4–M5（常驻 STA Broker 与 Office/Visio/PDF/Web/Explorer/SW/AutoCAD/IDE/Terminal 专线）**：
  - `apps/desktop/src-tauri/src/broker.rs`、`pick/adapters/{ppt_com,word_com,excel_com,visio_com,pdf,web_source_locate,browser,explorer,solidworks_com,autocad_com,ide,terminal,office,wave_b,mod}.rs`、`pick/{office_flow,solidworks_flow}.rs`：落地多通道常驻中权 STA COM Worker；打通 PPT 旋转框/细线/表单元格、Word 空白单页 Dwell、Excel 浮动图表、Visio 节点拓扑、PDF WinRT OCR 兜底、`localhost`/`file://` 毫秒级组件反查、桌面多选全路径、SolidWorks 近边优先 `EdgeChain3D` 流光、AutoCAD COM 图元及终端末 80 行报错堆栈；打通 `picked_hitmap` 与 `blue_selection` 全量 `elements` 适配器链路。
- **Wave M6（独立双模式引导安装器 `apps/setup-wizard/` 与模块化脚本）**：
  - `apps/setup-wizard/src-tauri/src/{types,backup,harness_config,manifest,installer,lib,main}.rs`、`tauri.conf.json`、`apps/setup-wizard/nsis/installer-hooks.nsi`：实现独立 `atp-setup-wizard.exe`（极简模式严格 0 次客户端配置写入；全能模式支持 SHA256 校验、离线包降级、`Mutex`+`Condvar` 单步失败 `Retry | Skip | RollbackAbort` 事务回滚、DSH 独立目录 `@local/atp-ecosystem-mcp` 扩展包生成且零触碰 `~/.dsh/profiles/web`、以及 Antigravity/Codex `toml_edit` 保注释/Claude Code 备份幂等合并）。
  - `apps/setup-wizard/ui/src/{types,wizardState,wizardBridge,WizardApp,main}.ts(x)`、`scripts/build-setup-wizard-ui.mjs`、`apps/setup-wizard/src/index.html`、`scripts/setup-modules/*.ps1`：4 步全中文大白话向导前端、离线复用 `node_modules` 单文件打包与 5 个模块化 PowerShell 安装脚本。

### 回滚方法

1. **仅回滚独立安装器（Wave M6）**：由于 Wave M6 与 `apps/desktop/**` 100% 物理隔离，直接移除未跟踪目录 `apps/setup-wizard/`、`scripts/setup-modules/` 与 `scripts/build-setup-wizard-ui.mjs`，还原活文档中的 M6 索引与 `ADR-016`，执行 `npm run gate` 即可无损剥离安装器。
2. **回滚桌面端 Phase 3 增量（Wave M1–M5）**：工作区基线仍锚定在 `97ee159`（Phase 2 改动见下一条记录）；可按需移除 M1–M5 新增子模块（`pick/{types,red_flow,cua_bridge,winrt_ocr,canvas_nodes}.rs` 与 `pick/adapters/{ppt_com,word_com,excel_com,visio_com,pdf,web_source_locate,autocad_com}.rs`），还原对应接线文件后运行 `npm run build && npm run gate` 验证。

---

## v0.12.10+phase2 — EXE 启动残留进程与 WebView2 锁清理、Listary 分页全盘秒搜、退役插件市场与本地视觉模型、停靠 `2px` 淡淡细线把手

### 症状

1. **直接双击新版 EXE 启动残留冲突**：覆盖或直接运行 `anything-to-prompt.exe` 时，旧实例残留的主进程、中权 Broker、孤儿 MCP Sidecar 以及占用 `strip-{tier}` 用户数据目录的孤儿 WebView2（`msedgewebview2.exe`）子进程未被可靠回收，易导致实例锁或 WebView2 目录锁死、界面空白。
2. **Gen-3 缺少全盘秒搜前端入口且后端未真分页**：`search.rs` 后端虽已有惰性索引，但 `Everything IPC` 未返回真实 `totitems`/透传分页 `offset`，`reveal_search_path_medium` 传单参数 `"/select,{path}"` 在含空格路径（如 `D:\Deepseek Bar\a.txt`）下会被 `quote_windows_arg` 连 `/select,` 一起包引号导致资源管理器定位失效；Gen-3 悬浮条无搜索入口与快捷键。
3. **无用插件市场与本地视觉 Sidecar 维护负担**：`adapter-registry/`、`apps/vision-sidecar/`、`pick/adapter_plugins.rs`、`pick/vision/`、`docs/ADAPTER_PLUGIN_SPEC.md` 及 16 条高权 Tauri 命令（`adapter_plugins_*`×11、`vision_*`×5）在 Gen-3 中零消费，扩大维护面与 IPC 攻击面；`pick/scout.rs` 顶部注释仍残留已删 `VisionConfig` 描述，`verify-completion-gate.mjs` 仍残留已删目录前缀。
4. **贴边收起态把手存在感偏强且配置漂移**：`DockMotionShell.tsx` 收起态贴边把手偏粗偏显眼（4px 高不透明度）且与 `motionConfig.ts` 配置脱节，在日常办公桌面常驻时干扰视线。

### 根因

1. `process_guard.rs` 旧版仅做有限进程匹配，未区分存活的外部宿主 MCP 进程与孤儿进程，未追踪即将回收的旧主进程关联的 `msedgewebview2.exe` 数据目录锁，且 UAC 提权重拉路径（`elevation.rs`）未透传父进程保护 PID 导致重拉竞争。
2. `everything_ipc.rs` 与 `search.rs` 原仅支持单页 Top-N 查询，未暴露 `QuickSearchPage { items, total, offset, limit, has_more }` 真分页契约；`reveal_search_path_medium` 将 `/select,` 与路径拼成单一参数。
3. 历史早期规划的插件市场与 Python 本地视觉 Sidecar 已决定退役，但代码、自动生成权限文件、四端命令清单与门禁前缀尚未收口清理。
4. `DockMotionShell.tsx` 曾硬编码收起把手尺寸与不透明度，未通过统一的纯函数配置模型驱动低存在感 `2px` 细线（同时保持足够宽的透明命中区）。

### 改动位置

- **EXE 启动残留清理与孤儿 WebView2 锁回收**：
  - `apps/desktop/src-tauri/src/process_guard.rs`：新增 `classify_candidate_process`、`should_kill_webview_process` 与增强 `cleanup_stale_processes_on_direct_launch(extra_protected_pid)`，先礼貌 `WM_CLOSE` 再分级回收旧主进程、Broker、孤儿 MCP 与绑定旧数据目录的 WebView2 锁进程，并保护当前进程与提权父 PID；补齐纯函数单测。
  - `apps/desktop/src-tauri/src/elevation.rs` & `apps/desktop/src-tauri/src/lib.rs`：新增 `build_elevated_relaunch_args` 透传 `--relaunch-from-pid` 保护并去重内部标志，在直接启动入口接入残留清理。
- **Listary 风格全盘秒搜真分页与快捷键**：
  - `apps/desktop/src-tauri/src/everything_ipc.rs`、`apps/desktop/src-tauri/src/search.rs`、`apps/desktop/src-tauri/src/lib.rs`：解析 `totitems` 并透传真实 `offset` + `max_results`，新增 `QuickSearchPage`/`query_paged`（支持 `kind_filter` 分类分页与稳定排序）；抽出 `build_explorer_reveal_args` 以双参数 `["/select,", path]` 修复含空格路径资源管理器定位并补回归单测。
  - `apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/quickSearchLogic.ts`（+`quickSearchLogic.test.ts`）、`apps/desktop/ui/src/components/QuickSearchPanel.tsx`、`apps/desktop/ui/src/components/FourSchemes.tsx`、`apps/desktop/ui/src/DesktopBarApp.tsx`：落地 Listary 风格秒搜面板，支持 `Ctrl+K` / 搜索按钮唤出、分类 Tab 切换、滚轮与 `PgDn`/`PgUp` 真分页、`Enter` 引用为胶囊、`Ctrl+Enter` 打开文件、`Alt+Enter` 资源管理器定位目录。
- **退役插件市场与本地视觉模型（命令清单收敛至 70 条）**：
  - 删除 `adapter-registry/`、`apps/vision-sidecar/`、`apps/desktop/src-tauri/src/pick/adapter_plugins.rs`、`apps/desktop/src-tauri/src/pick/vision/`、`docs/ADAPTER_PLUGIN_SPEC.md` 及 11 个 `adapter_plugins_*.toml` + 5 个 `vision_*.toml` 权限文件。
  - `apps/desktop/src-tauri/src/lib.rs`、`build.rs`、`capabilities/{local,remote}.json`、`config.rs`（保留历史 `"vision"` 字段兼容反序列化）、`pick/scout.rs`（清理过时 `VisionConfig` 注释）、`scripts/verify-completion-gate.mjs`（清理已删目录前缀），全链路四端命令清单严格对齐为 **70 条**。
- **停靠收起态 `2px` 低存在感淡淡细线把手**：
  - `apps/desktop/ui/src/motionConfig.ts`（+`motionConfig.test.ts`）、`apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/components/DockMotionSimulator.tsx`：新增 `computeCollapsedHandleVisuals`，将四边停靠收起态把手统一收敛为仅 `2px` 极细低透明度淡淡细线（保留宽透明热区与悬停/新消息微亮反馈），并同步重建 `apps/desktop/src/bar-ui.html`。

### 回滚方法

本阶段变更全部停留在未提交工作区（基线 commit `97ee159`）：如需整块回滚至 Stage 1 清理后基线，可恢复备份补丁 `scratch\phase1-backup.patch`；若需局部回滚 Stage 2B 三项特性，可在工作区依次反向应用 `git apply -R` 对应补丁（`ui-handle.patch`、`feat-search.patch`、`exe-guard.patch`），随后还原 `search.rs`/`scout.rs`/`verify-completion-gate.mjs` 与活文档，最后执行 `npm run build && npm run gate` 验证。

---

## v0.12.10+stage3-s3-21 — 清零 8 个已测 Rust 模块 18 条机械 Clippy 告警（`RS-28` / `TD-B04`）

### 症状

8 个已有单测覆盖的 Rust 模块存在 18 条非签名类机械 Clippy 告警（含 `drop_non_drop` 异味、`missing_const_for_thread_local`、`unnecessary_literal_unwrap`、`manual_div_ceil`、`unnecessary_map_or`、`collapsible_if`、`type_complexity`、`needless_range_loop`、`new_without_default`、`unnecessary_sort_by`、`doc_overindented_list_items`），推高全仓静态分析噪声基线。

### 根因

历史迭代遗留的非惯用写法（如 NLL 下仍调用 `drop` 闭包、未用 `const` 初始化 `thread_local!`、手工 `(n+1)/2`、`map_or(false/true, ...)` 及复杂内联类型）。

### 改动位置

- `apps/desktop/src-tauri/src/harness/dsh_api.rs`（-2）、`backdrop_stream.rs`（-2）、`pick/hover_diff.rs`（-2）、`pick/probe.rs`（-2）、`pick/scout.rs`（-3）、`pick/hitmap.rs`（-4）、`pick/uia_fast.rs`（-2）、`pick/adapters/office.rs`（-1）：纯等价机械清理 18 条唯一告警（零新增 `#[allow]`、未改任何公开签名、运行时语义或 Class C 项），将 `cargo clippy --all-targets` 唯一告警由 50 降至 32（较初始基线 54 累计净降 -22，`lib` 告警由 54 降至 29）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-21\0001-chore-desktop-clear-18-mechanical-clippy-warnings-ac.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-20 — 补全祖先链 `class_name` 透传并统一 `picked_hitmap` 胶囊头协议（`TD-B05a/c`）

### 症状

1. 链式选择器 `parse_ancestor_entries_top_down` 生成的祖先段 `class_name` 恒为空字符串，且 `is_anonymous_selector_wrapper` 未识别稳定控件类名，导致无名但具稳定类名的祖先容器（如 `KRibbonBar`、`ToolbarWindow32`）无法作为跨会话锚点。
2. `picked_hitmap` 拾取分支仍输出旧版 `[DSB-PICK #{n} | kind=ui_hitmap]` 胶囊头且缺少 `computer_use_grounding` / `window_title` / `window_class` 字段，与 UIA Tap 胶囊协议不统一。

### 根因

`pick/mod.rs` 遍历祖先时未采集 `get_classname()`，`grounding.rs:607` 硬编码 `class_name: String::new()` 且包装层过滤器仅检查 `name`/`automation_id`；`execute_tap_pick` 中 `picked_hitmap` 分支手拼旧式头部且未调用 `grounding::format_tap_grounding_with_selector`。

### 改动位置

- `apps/desktop/src-tauri/src/pick/grounding.rs`：`parse_ancestor_entries_top_down` 向后兼容解析可选 `class="..."` 并防 `name` 内含 `", class="` 误切，`is_anonymous_selector_wrapper` 经 `select_stable_class_token` 保留稳定类名祖先并过滤 Tailwind 噪声；净增 1 项回归单测。
- `apps/desktop/src-tauri/src/pick/mod.rs`：`extract_uia_element_info` 采集并透传祖先 `get_classname()`，抽取 `format_dsb_pick_header` 与 `build_hitmap_capsule_payload` 统一 `[DSB-PICK #{n} badge={badge} kind=ui_hitmap app="..."]` 及 `window_title`/`window_class`/`computer_use_grounding`；净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-20\0001-fix-desktop-propagate-ancestor-class_name-and-unify-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-19 — 将 `adapter_plugins.rs` 离线精选目录收敛为 `adapter-registry/` 编译期 SSOT（`ECO-08`）

### 症状

离线精选插件回退列表（`curated_starter_registry_entries`）与仓库 `adapter-registry/` 真实 JSON 存在双份维护漂移（`homepage`、`rhino-3d-cad` 名称及多条 `description` 不一致），离线回退与在线市场展示分裂。

### 根因

`adapter_plugins.rs` 曾以 180 行硬编码结构体与 `serde_json::json!` 复制 `adapter-registry/index.json` 及 4 个 `plugins/*/adapter.json`，且缺少校验 Rust 离线目录与仓库 JSON 一致性的自动化单测。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapter_plugins.rs`：以 `include_str!` 编译期直读 `adapter-registry/index.json` 与 4 个 `adapter-registry/plugins/*/adapter.json` 作为单一真相源 SSOT，统一复用 `RawRegistryIndex`（移除 `fetch_registry` 重复结构体），并新增 `curated_starter_registry_matches_repo_adapter_registry_ssot` 回归单测锁定目录清单、元数据与内联 manifest 一致性（净减 64 行，公开签名不变）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-19\0001-refactor-desktop-load-curated-starter-adapter-regist.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-18 — 加固 `captures.rs` 原子落盘/亲和态、`universal.rs` 剪贴板边界/输入标记与 `cursor.rs` 长度/句柄防泄漏（`RS-06d/e` & `RS-14`）

### 症状

1. 并发注册/轮转截图索引时可能出现读写丢失或 `index.json` 半写损坏；对自身窗口 `PrintWindow` 临时放宽防截屏属性缺少锁与 RAII，异常或并发切换时可能遗留错误亲和态（`RS-14`）。
2. 读取非 NUL 结尾 `CF_UNICODETEXT` 剪贴板内存可能越界读；`SendInput` 粘贴注入未带 `DUMMY_EXTRA_INFO`，可能被全局输入钩子误判为物理 `Ctrl` 按键（`RS-06d`）。
3. `create_hcursor_from_bgra` 未校验 BGRA 缓冲区长度存在堆溢出风险；`SetSystemCursor` 失败分支未销毁 `CopyIcon` 句柄导致 `HICON` 泄漏（`RS-06e`）。

### 根因

`CaptureIndex::save` 直接覆盖写且缺少互斥保护，`capture_hwnd_via_print_window` 未按 `window` 状态 RAII 恢复亲和态；`read_clipboard_unicode_text` 未以 `GlobalSize` 限界且 `make_key_input` 固定 `dwExtraInfo: 0`；`cursor.rs` 拷贝前未校验 BGRA 尺寸且忽略了 `SetSystemCursor` 失败时仍由调用方拥有副本句柄的 MSDN 约定。

### 改动位置

- `apps/desktop/src-tauri/src/captures.rs`：新增 `CAPTURE_INDEX_LOCK` + `MoveFileExW` 原子替换与退避重试、新增 `PRINT_WINDOW_AFFINITY_LOCK` + `PrintWindowAffinityGuard` 状态感知恢复，净增 2 项回归单测。
- `apps/desktop/src-tauri/src/universal.rs`：新增 `GlobalSize` + `MAX_CLIPBOARD_UTF16_UNITS` 限界非对齐安全解码 `decode_bounded_utf16_z`，`make_key_input` 注入 `crate::hooks::DUMMY_EXTRA_INFO`，净增 2 项回归单测。
- `apps/desktop/src-tauri/src/cursor.rs`：新增 `EXPECTED_CURSOR_BGRA_BYTES` 入口校验与 `install_copied_cursor`/`set_system_cursor_from_copy` 失败销毁 `DestroyIcon`（覆盖全部 6 处调用点），净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-18\0001-fix-desktop-harden-captures-universal-clipboard-inpu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-17-fix — 加固 `codex_watch`/`antigravity_watch` DWORD 对齐、边界校验、缺失目录懒重试与异步 Dekker flush（`RS-06a/b` & `RS-12`）

### 症状

`codex_watch.rs` 与 `antigravity_watch.rs` 向 `ReadDirectoryChangesW` 传入 1 字节对齐的 `Vec<u8>` 且 `FILE_NOTIFY_INFORMATION` 解析缺少 `NextEntryOffset`/`FileNameLength` 溢出与畸形步进校验（`RS-06a/b`）；`codex_watch.rs` 启动时若 `thread-writer-locks` 尚不存在则永久放弃监听，且在防抖线程内同步调用 `flush_pending_codex_settings()` 阻塞事件合并（`RS-12`）；两处事件通道均无界。

### 根因

目录监听缓冲未按 Win32 文档要求 DWORD 对齐，链表遍历未防御畸形偏移，且 `codex_watch` 缺失懒重试与异步合并派发机制。

### 改动位置

- `apps/desktop/src-tauri/src/codex_watch.rs` & `apps/desktop/src-tauri/src/antigravity_watch.rs`：改用 4 字节对齐 `Vec<u32>` 缓冲与有界 `sync_channel(256)`，加固 `classify_notifications` 畸形偏移/溢出/偶数 UTF-16 截断护栏（顺手消除 3 条 Clippy 告警）；`codex_watch` 新增 `missing_dir_retry_delay`（5s→10s→20s 渐进退避懒重试）与 `SeqCst` Dekker 全序异步合并派发 `schedule_pending_codex_flush`；两文件共净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-17-fix\0001-fix-watch-DWORD-align-directory-watch-buffers-bound-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-17-tests — 为 `codex_watch.rs` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/codex_watch.rs`（282 行）此前为 0 单元测试覆盖，缺少修复 `RS-06a` / `RS-12` 前对 `FILE_NOTIFY_INFORMATION` 链表解析与事件分类的自动化回归护栏。

### 根因

目录监听模块尚未建立离线可复现的 characterization 单元测试。

### 改动位置

- `apps/desktop/src-tauri/src/codex_watch.rs`：末尾新增 `#[cfg(test)] mod tests`，净增 2 项离线单测（锁定 `Settings`/`Catalog`/`WriterLocks` 分类与截断缓冲兜底，零生产代码改动）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-17-tests\0001-test-codex-watch-add-FILE_NOTIFY_INFORMATION-classif.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-16 — 收敛 `acp.rs` 三处重复握手逻辑至 `AcpHandshakeClient`（`RS-20`）

### 症状

`acp.rs` 中 `probe_acp_options`、`probe_acp_options_via_command` 与 `run_acp_turn_in_medium` 存在 3 份重复的 `initialize`/`session/new` 握手样板并已发生行为漂移（`probe_acp_options_via_command` 漏解析 `supports_image`/`supports_list_sessions`，`probe_acp_options` 漏复制 `model_efforts` 且未填充 `model_meta`）（`RS-20`）。

### 根因

ACP JSON-RPC 握手与能力归一化未抽取单一协议辅助客户端，各入口各自维护一套硬编码请求与解析分支。

### 改动位置

- `apps/desktop/src-tauri/src/acp.rs`（`S3-16a` + `S3-16b`）：新增私有 `AcpInitCapabilities`、`parse_acp_initialize_result` 与 `AcpHandshakeClient`（完整尊重调用方超时并在退出时 `child.wait()`），将 3 处握手入口收敛至统一实现，补齐 `supports_image`/`supports_list_sessions`/`model_efforts`/`model_meta` 漂移缺口，并新增 Mock 协议帧握手回归单测 `handshake_client_unifies_initialize_and_session_new_capabilities`。

### 回滚方法

按逆序在工作区执行 `git apply -R` 回滚 `0001-refactor-acp-migrate-probe_acp_options_via_command-t.patch` 与 `0001-refactor-acp-extract-AcpHandshakeClient-and-unify-pr.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-10-fix — 修复 `LiquidGlassSvgDefs.tsx` 空闲 60Hz rAF 空转、指针监听/贴图卡顿与卸载泄漏（`UI-01/05/08b`）并重编 `bar-ui.html`

### 症状

液态玻璃在桌面静止空闲态仍以 60Hz 无限执行 `tickPositions` rAF 与 `getBoundingClientRect()`（`UI-01`）；每个玻璃元素各挂 3 个全局 `window` 指针监听、按压加厚反复同步执行 SDF + `canvas.toDataURL("image/png")`、且预览模式循环内频繁调用 `getComputedStyle` 触发布局抖动（`UI-05`）；`emitVolumetricLight` 定时器/DOM 节点及缓存未在卸载时清理（`UI-08b`）。

### 根因

`LiquidGlassSvgDefs.tsx` 缺少静止停泵状态机、全局单例指针委托、位移贴图 LRU 缓存及体积光/资源卸载登记机制。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：新增 `PositionPumpController`（连续 2 帧静止自动停泵、交互/尺寸/动画按需唤醒）、`DelegatedPointerTracker`（收敛为单套全局 `window` 监听）、`DisplacementMapCache`/`makeDisplacementCacheKey`（32 槽 LRU 缓存消除按压同步编码卡顿）及 `urlBackdropSupported` 缓存与体积光/Canvas 全量卸载清理（`LiquidGlassSvgDefs` 导出签名不变）。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`：原 2 项 Patch 1 单测零修改，净增 3 项回归单测（前端单测 `73/73 PASS`）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-10-fix\0001-perf-ui-stop-idle-liquid-glass-rAF-delegate-pointer-.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-12-fix-b — 为 `pick/adapter_plugins.rs` 新增纯 Rust Zip-Slip/符号链接/尾随隐藏 CD 条目预检（`RS-18` 2/2）

### 症状

`pick/adapter_plugins.rs` 直接将未预检的远程 `.zip` 交给 PowerShell `Expand-Archive` 解压，存在 Zip-Slip 路径穿越、符号链接及 .NET `ZipArchive` 尾随隐藏 CD 条目绕过风险（`RS-18`）。

### 根因

解压前缺少纯 Rust 对 EOCD、中央目录完整性、本地文件头一致性及条目路径的预检校验。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapter_plugins.rs`：新增 `validate_zip_entry_path` 与 `validate_zip_entries_no_slip` 并接入 `install_from_zip_bytes` 解压前入口（校验单盘条目一致、`pos == cd_end && cd_end == eocd_pos` 堵死尾随隐藏 CD 绕过、LFH/CD 一致性、符号链接及 16 MiB/256 条目上限），新增全场景 Zip-Slip 预检回归单测（未改 `Cargo.toml`）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-fix-b\0001-fix-security-add-pure-Rust-Zip-Slip-and-symlink-pref.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-13 — 加固 `backdrop_stream.rs` 线程消息泵、`mag_scaling_trampoline` 格式/偏移边界与 `transmute` 标注（`RS-05`）

### 症状

`backdrop_stream.rs` 中 `MagnifierRoiEngine` 在后台 `atp-backdrop-dxgi` 线程创建顶层 `STATIC` 宿主窗与 `Magnifier` 子窗却缺少 Win32 消息泵，可能阻塞系统同步广播消息；同时 `mag_scaling_trampoline` 未校验 `srcheader.format` 与 `srcheader.offset`（直接从 `srcdata + 0` 按 4 BPP 切片），存在潜在越界读与非 32bpp 格式错读风险（`RS-05`）。

### 根因

实时背景流工作线程未排空 Win32 线程消息队列，且 Magnification 回调未对像素格式 GUID、非零偏移与 `cb_size` 做溢出安全校验。

### 改动位置

- `apps/desktop/src-tauri/src/backdrop_stream.rs`：新增 `is_supported_mag_32bpp_format`、`validate_mag_src_header`、`pump_thread_messages`（单轮上限 64 条非阻塞排空），加固 `mag_scaling_trampoline` 按 `offset` 切片与 4 类 32bpp WIC GUID 校验，`load_sym!` 补齐 `transmute` 显式类型标注（Clippy 告警 `54 → 53`），新增 `mag_src_header_validates_format_offset_and_bounds` 回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-13\0001-fix-backdrop-stream-drain-Win32-messages-on-worker-t.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-12-fix-a — 加固 `focus.rs` 命令注入、`transcript.rs` 路径穿越与 `mcp_sidecar.rs` OOM 防护（`RS-18` 1/2）

### 症状

`harness/focus.rs` 将未校验 `session_id` 拼接进 `cmd.exe /K` 存在命令注入面；`harness/transcript.rs` 多处直接用 `session_id` 拼接 `.jsonl`/`.pbtxt`/`brain/<sid>` 存在路径穿越风险；`mcp_sidecar.rs` 对 `Content-Length` 未设上限存在 OOM 风险（`RS-18`）。

### 根因

上述 3 个跨边界输入入口缺少严格的字符集白名单、直起进程参数化与消息体体积上限守卫。

### 改动位置

- `apps/desktop/src-tauri/src/harness/focus.rs`：新增 `is_safe_claude_session_id`（`[A-Za-z0-9_-]{1,128}`）与 `build_claude_cli_command`，彻底移除 `cmd.exe /K` 字符串拼接改为 `Command::new(claude_cli)` 参数化直起；新增 1 项安全单测。
- `apps/desktop/src-tauri/src/harness/transcript.rs`：新增 `sanitize_safe_session_id` 覆盖全部 5 处 `session_id` 路径拼接点，拒绝 `/`、`\`、`..`、`:`、NUL；新增 1 项安全单测。
- `apps/desktop/src-tauri/src/mcp_sidecar.rs`：新增 `MAX_MCP_MESSAGE_BYTES = 16 MiB`、`MAX_MCP_HEADER_LINES = 32` 与泛型 `read_mcp_message_from<R: BufRead>`，拒绝 `0`/负值/超限分配；新增 1 项安全单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-fix-a\0001-fix-security-harden-focus-CLI-launch-transcript-sess.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-10-tests — 为 `LiquidGlassSvgDefs.tsx` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`（866 行）此前为 0% 测试覆盖，缺少在修复 `UI-01/05/08b` 前对 SVG defs 宿主结构与 SSR 安全渲染的自动化回归护栏。

### 根因

液态玻璃 DOM 宿主组件未建立可在 Node `node:test` 下运行的最小 characterization 测试套件。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`（新增）：2 项基于最小 `window`/`document`/`React` stub 与 SSR 安全渲染的 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：标注 `LiquidGlassSvgDefs.tsx (+test)`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-10-tests\0001-test-ui-add-characterization-tests-for-LiquidGlassSv.patch`（或删除 `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-09-fix-a — 加固 `pick/process.rs` PEB/TCP/版本内存边界与 `win32_controls.rs` WOW64/超时 UAF 防护（`RS-01/02`）

### 症状

`pick/process.rs` 存在奇数 `UNICODE_STRING.Length` 导致的 1 字节 `ReadProcessMemory` 堆溢出、TCPv4/v6 表未对齐强转/空表引用 UB/`dwNumEntries` 未边界校验及版本资源裸指针读取越界风险（`RS-01`）；`pick/win32_controls.rs` `RemoteRectBuf` 缺少 WOW64 32 位进程跳过校验，且 `SendMessageTimeoutW` 超时后立即 `VirtualFreeEx` 存在目标进程远程 UAF 崩溃风险（`RS-02`）。

### 根因

Win32 远程内存读取与系统表解析缺少对齐/长度边界校验与裸指针偏移读取；跨进程 `VirtualAllocEx` RAII 未区分超时所有权。

### 改动位置

- `apps/desktop/src-tauri/src/pick/process.rs`：新增 `safe_unicode_string_u16_len`、`bounded_tcp_row_count`、`read_ver_u16_units`，TCPv4/v6 改为对齐 `Vec<u32>` + `offset_of!` 裸指针偏移切片，`Translation` 改为 `if let [lang, cp]` 安全匹配，新增 `rs01_unicode_odd_length_tcp_bounds_and_version_slice_guards` 单测。
- `apps/desktop/src-tauri/src/pick/win32_controls.rs`：`RemoteRectBuf` 增 `IsWow64Process` 校验与 `timed_out` 超时跳过 `VirtualFreeEx`（仍关闭进程句柄），新增 `rs02_wow64_and_timeout_uaf_safety_guards` 单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-fix-a\0001-fix-pick-harden-PEB-TCP-version-memory-bounds-and-Re.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-08-fix — 修复 `DesktopBarApp.tsx` 拾取序号、Codex 守卫、MO Reflow 风暴与定时器泄漏（`UI-02/03/04/08a/09/11`）并重编 `bar-ui.html`

### 症状

桌面态首次拾取胶囊序号从 `#2` 起跳（`UI-02`）；`codex-state-changed` 缺宿主守卫且在 `__new__` 状态下吞掉 `catalog` 刷新（`UI-03`）；全局 `MutationObserver` 被液态玻璃高频样式变更触发产生 Reflow 风暴（`UI-04`）；5 类 `setTimeout` 未在卸载时清理（`UI-08a`）；`refreshSessionState` 无条件重复上报诊断 IPC（`UI-09`）；非 Tauri `?mode=desktop` 预览态添加工作区/删除对话无界面反馈（`UI-11`）。

### 根因

`DesktopBarApp.tsx` 中 `pickSeqRef` 共享预览初值、Codex watcher 路由缺少纯决策边界、热区 `MutationObserver` 未过滤装饰层节点、多处异步定时器未登记清理、诊断上报缺少去重，且预览态目录读写分离（读 `HARNESS_MATRIX`、写 `liveCatalog`）。

### 改动位置

- `apps/desktop/ui/src/DesktopBarApp.tsx`：抽取 `resolveInitialPickSeq`、`buildInitialCatalog`、`planCodexStateChange`、`shouldScheduleHitSyncFromMutations`、`shouldReportSessionDiagnostic`，补齐 5 类定时器卸载清理与去重，统一预览态读写 `liveCatalog`（`DesktopBarApp` 导出签名不变）。
- `apps/desktop/ui/src/DesktopBarApp.test.ts`：原 4 项 Patch 1 单测零修改，净增 5 项回归单测（前端单测 `68/68 PASS`）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-08-fix\0001-fix-ui-fix-DesktopBarApp-pick-seq-codex-guard-MO-ref.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-09-fix-b — 补全画刷/蓝线拾取 R1 SolidWorks 零 UIA 禁令并迁离旧 STA `UIAutomation::new()`（`RS-03`）

### 症状

`pick/brush_scan.rs` 与 `pick/blue_selection.rs` 存在 SolidWorks R1 零 UIA 禁令缺口（入口漏检或跨窗框选逐点未复检），且残留 3 处无事务超时的旧版 STA `UIAutomation::new()` 调用。

### 根因

画刷与蓝线拾取链路尚未全面接入 `uia_fast::is_uia_forbidden_for_pid` 守卫与带超时的 `uia_fast` / `IUIAutomation6` 通道。

### 改动位置

- `apps/desktop/src-tauri/src/pick/brush_scan.rs`：`sample_deep_uia_around_point` 入口接入 `resolve_brush_uia_pid` + `should_allow_brush_uia(..., is_uia_forbidden_for_pid)`，Halo 采样迁至 `uia_fast::inspect_point_cached_outcome`、邻域扫查改用限时 `IUIAutomation6`，移除无超时 `UIAutomation::new()` 与冗余 `try_promote_to_enclosing_widget`，新增 `rs03_brush_uia_forbids_zero_and_solidworks_pids` 单测。
- `apps/desktop/src-tauri/src/pick/blue_selection.rs`：新增 `BudgetedUia`（`CUIAutomation8 -> IUIAutomation6` 超时 + RAII `ComMtaGuard`）彻底清除 2 处旧 `UIAutomation::new()`，`try_extract_blue_text_range` 与 `sample_blue_foreground_elements` 全面接入三 PID / 逐点 R1 禁令复检并迁至 `uia_fast`，新增 `rs03_per_point_and_text_range_r1_uia_forbidden_guards` 单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-fix-b\0001-fix-pick-enforce-R1-SolidWorks-UIA-guard-and-migrate.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-12-tests — 为 `focus`/`transcript`/`mcp_sidecar`/`adapter_plugins` 新增测试先行 Characterization 单测

### 症状

`harness/focus.rs` 与 `harness/transcript.rs` 此前为 0 单元测试覆盖，`mcp_sidecar.rs` 与 `pick/adapter_plugins.rs` 缺少对消息帧写格式与解包目录发现的 characterization 回归护栏。

### 根因

上述 4 个涉及命令构造、路径拼接、IPC 帧读取与压缩包解压的安全敏感模块尚未补齐 `RS-18` 加固前的离线基础回归测试。

### 改动位置

- `apps/desktop/src-tauri/src/harness/focus.rs`（+2 单测）、`apps/desktop/src-tauri/src/harness/transcript.rs`（+2 单测）、`apps/desktop/src-tauri/src/mcp_sidecar.rs`（+1 单测）、`apps/desktop/src-tauri/src/pick/adapter_plugins.rs`（+1 单测）；四文件零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-tests\0001-test-security-add-characterization-tests-for-focus-t.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-11 — 将 `solidworks.rs::sw_select_type_meta` 重构为严格升序静态查表（CCN `122 → 1`）

### 症状

`apps/desktop/src-tauri/src/pick/adapters/solidworks.rs` 中的 `sw_select_type_meta` 使用 121 分支巨型 `match`（`lizard` 实测 `CCN=122, NLOC=127`，全仓 Top 8 复杂度热点），维护与扩展成本高。

### 根因

全部 `swSelectType_e` 到 `(SelectByID2 Name, SwTargetFamily)` 的静态映射内联为控制流分支而非数据表。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks.rs`：提取严格升序静态表 `SW_SELECT_TYPE_TABLE`（121 项全量等价），将 `sw_select_type_meta` 收敛为 `binary_search_by_key` 查找（`CCN 122 → 1`、`NLOC 127 → 9`），并新增 `sw_select_type_table_is_strictly_sorted_exhaustive_and_matches_lookup` 单元测试锁定严格升序、8 家族计数及未映射 ID 兜底。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-11\0001-refactor-solidworks-convert-sw_select_type_meta-CCN-.patch`，还原本条记录并执行 `npm run gate` 即可完整还原原 `match` 实现。

---

## v0.12.10+stage3-s3-08-tests — 为 `DesktopBarApp.tsx` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/ui/src/DesktopBarApp.tsx`（2,363 行）此前为 0% 测试覆盖，缺少在修复 `UI-02/03/04/08a/09/11` 前对组件初始渲染、持久化偏好钳位及 Tauri/预览双态基线的自动化回归护栏。

### 根因

桌面主控组件未建立可在 Node `node:test` 下运行的最小 SSR characterization 测试套件。

### 改动位置

- `apps/desktop/ui/src/DesktopBarApp.test.ts`（新增）：4 项基于最小 `window`/`document`/`React` stub 与 `renderToStaticMarkup` 的 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：标注 `DesktopBarApp.tsx (+test)`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-08-tests\0001-test-ui-add-characterization-tests-for-DesktopBarApp.patch`（或删除 `apps/desktop/ui/src/DesktopBarApp.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-05-fix — 修复 `overlay.js` 高 DPI 缩放兜底、定时器/监听清理与跨会话快照隔离（`UI-06`）

### 症状

`apps/desktop/src/overlay.js` 存在 `showCursorStatusPill` 嵌套 160ms 定时器句柄泄漏、`composeScreenshot` 未判空 `octx`、3 秒内新 `pen:show` 会话误叠上一会话 `lastScanSnapshotForCompose`、`bindEvents` 缺 `__TAURI__.event` 时无限轮询且未保留 `unlisten` 清理，以及非正数缩放比缺少兜底保护。

### 根因

Overlay 画布脚本缺少定时器/事件监听生命周期托管、跨会话快照边界隔离与高 DPI 缩放/Canvas 上下文防御校验。

### 改动位置

- `apps/desktop/src/overlay.js`：新增 `resolveScale` 兜底非正数缩放、`canvas`/`ctx`/`octx` 判空保护、`statusPillFadeTimer` 成对清理、`resetSessionState({ preserveScanSnapshot })`（`pen:hide` 保留同会话 3s 叠图、新 `pen:show` 清空跨会话残影）、`MAX_BIND_RETRIES = 75` 与 `registerListener`/`disposeOverlay`（`beforeunload` 统一清理）；`classifyBlueGesture` 手势阈值与 `pick/blue_selection.rs` 保持一致未改动。
- `apps/desktop/ui/src/overlay.test.ts`：同步更新并新增回归断言（前端单测 `59/59 PASS`）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-05-fix\0001-fix-overlay-harden-DPI-scaling-timer-listener-cleanu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-07-fix — 加固安装脚本 `$env:DSH_HOME`、无 BOM UTF-8、退出码与备份重试（`ECO-09`）

### 症状

`install-office-mcp.ps1` 忽略 `$env:DSH_HOME`、多处 `git`/`uv` 未检查 `$LASTEXITCODE` 且用带 BOM 的 `Set-Content -Encoding UTF8` 写 `package.json`；`install-solidworks-mcp.ps1` 硬编码个人路径 `D:\Agent-Studio\...`、向 `cordis.patch.yml` 写入可能带 BOM 的 UTF-8 且缺少写前备份；`install-plugins.ps1` 未检查 `--install-plugins` 退出码、存在拷贝文件锁竞态且不清理 `.old.*` 残留。

### 根因

PowerShell 安装脚本缺少统一无 BOM 写入、原生命令退出码守卫、中性路径参数化与文件拷贝重试/备份机制。

### 改动位置

- `scripts/install-office-mcp.ps1`：新增 `Resolve-DshHome`、`Write-Utf8NoBom`、`Invoke-CheckedCommand`，统一校验原生命令退出码并去除文件原有 UTF-8 BOM。
- `scripts/install-solidworks-mcp.ps1`：移除个人路径与个人仓库硬编码改为参数/环境变量与中性探测，`Upsert-DshSolidWorksPatch` 统一无 BOM UTF-8 写入并在写前生成 `.bak-*-before-solidworks-mcp` 备份，外部注册优先 `pwsh` 并校验退出码。
- `scripts/install-plugins.ps1`：优先定位 `target\release\anything-to-prompt.exe`，新增 `Resolve-CompanionInstallDir`/`Copy-CompanionBinary`（5 次重试 + `.old.*` 清理 + 同路径幂等），校验 `--install-plugins` 退出码并修正 `--ensure-running` 提示。
- `scripts/test-install-scripts.ps1`：原 7 项单测零修改，净增 3 项离线沙盒回归测试（10/10 PASS）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-07-fix\0001-fix-scripts-harden-install-scripts-for-DSH_HOME-UTF-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-04c — `brandThemes.ts` 查表重构 3/3 收口（`deepseek` + `claude` 迁入 `BRAND_PALETTES`，`UI-16`）并重编 `bar-ui.html`

### 症状

`getBrandTokens` 剩余 `deepseek` 与 `claude` 分支仍内联 220+ 行重复嵌套三元式（`CCN=49`），且 `BRAND_PALETTES` 为 `Partial<Record<...>>` 未覆盖全部四家品牌。

### 根因

余下两家品牌尚未迁入共享调色板配置表，导致 `getBrandTokens` 无法收口为统一查表分派。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：将 `deepseek`/`claude` 迁入 `BRAND_PALETTES` 并收紧类型为完整 `Record<CompanyHarnessId, BrandPaletteDef>`，`getBrandTokens` 收口为 3 分支极简分派（总计 CCN `114 → 3`、`NLOC 630 → 9`、`lizard` 告警 `1 → 0`，40 组 Token 输出与 `BRAND_META` 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04c\0001-refactor-ui-complete-brandThemes-lookup-table-migrat.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 `S3-04b` 基线。

---

## v0.12.10+stage3-s3-09-tests — 为 `pick/{process,blue_selection,win32_controls}.rs` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/pick/process.rs`（475 行）与 `apps/desktop/src-tauri/src/pick/blue_selection.rs`（1,308 行）此前为 0 单元测试覆盖，`pick/win32_controls.rs` 仅含 1 项文案清理单测，缺少修复 `RS-01/02/03` 前的自动化回归护栏。

### 根因

上述底层 Win32 内存探查与蓝线手势模块未建立离线可复现的 characterization 单元测试。

### 改动位置

- `apps/desktop/src-tauri/src/pick/process.rs`：新增 3 项单元测试（源码映射/框架推断、`pid=0`/本进程 PEB CWD、本地 IPv4/IPv6 TCP 监听反查）。
- `apps/desktop/src-tauri/src/pick/blue_selection.rs`：新增 3 项单元测试（蓝线框/套索阈值分类、几何谓词、前景过滤/文本合并与无 UIA 早退路径）。
- `apps/desktop/src-tauri/src/pick/win32_controls.rs`：新增 1 项空 `HWND`/未知类名早退单测；三文件零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-tests\0001-test-pick-add-characterization-tests-for-process-blu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-07-tests — 为 `scripts/install-*.ps1` 新增离线沙盒 Characterization 测试套件

### 症状

`scripts/install-{office-mcp,solidworks-mcp,plugins}.ps1` 此前为 0% 测试覆盖，缺少对 AST 语法、参数契约、`cordis.patch.yml` 幂等 upsert 与缺失路径快速失败行为的自动化回归护栏。

### 根因

PowerShell 安装脚本未建立脱离真实 `~/.dsh` 与用户目录的 `$env:TEMP` 沙盒 characterization 测试脚本。

### 改动位置

- `scripts/test-install-scripts.ps1`（新增）：7 项纯离线 `$env:TEMP` 沙盒单元测试（无外部 Pester 依赖，零生产脚本改动，绝不读写 `~/.dsh`、`%LOCALAPPDATA%\AnythingToPrompt` 或个人盘目录）。
- `docs/CODEBASE_INDEX.md`：目录结构地图登记 `scripts/test-install-scripts.ps1` 与 `apps/desktop/ui/src/overlay.test.ts`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-07-tests\0001-test-scripts-add-offline-characterization-tests-for-.patch`（或删除 `scripts/test-install-scripts.ps1`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-05-tests — 为 `overlay.js` 新增测试先行沙箱 Characterization 单测（`overlay.test.ts`）

### 症状

`apps/desktop/src/overlay.js`（1,245 行）此前为 0% 测试覆盖，缺少对高 DPI 坐标变换、蓝笔手势分类、扫描框去重、会话状态重置与离屏合成截图的自动化回归护栏。

### 根因

Overlay 画布脚本为独立浏览器 IIFE，未建立可在 Node 测试运行器中离线执行的沙箱 characterization 测试。

### 改动位置

- `apps/desktop/ui/src/overlay.test.ts`（新增）：5 项基于 `node:vm` 沙箱与最小 DOM/Canvas stub 的离线 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：目录结构地图登记 `overlay.test.ts` 与 `scripts/test-install-scripts.ps1`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-05-tests\0001-test-overlay-add-characterization-tests-for-overlay..patch`（或删除 `apps/desktop/ui/src/overlay.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-04b — `brandThemes.ts` 查表重构 2/3（`antigravity` + `codex` 迁入 `BRAND_PALETTES`，`UI-16`）并重编 `bar-ui.html`

### 症状

`getBrandTokens` 中 `antigravity` 与 `codex` 两段 220+ 行重复嵌套三元式导致圈复杂度仍高达 94，维护成本高。

### 根因

各品牌在 `daylight`/`linear`/`liquid` 与明暗极性下的样式组合逐一硬编码，未抽象共享调色板结构与统一构造器。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：新增 `LightDark<T>`、`BrandPaletteDef`、`BRAND_PALETTES` 的 `antigravity`/`codex` 配置项及 `buildBrandTokens` 共享构造器（CCN `94 → 49`；导出签名与 40 组 Token 输出 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04b\0001-refactor-ui-migrate-antigravity-and-codex-palettes-t.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-06-fix — 统一 `solidworks_com.rs` 1D SafeArray RAII 视图与 UB 防护（`RS-04`）

### 症状

`solidworks_com.rs` 中 `as_bytes`/`as_f64_vec`/`as_bool_vec`/`as_string_vec`/`as_dispatch_vec` 五套 `SAFEARRAY` 解包器直接调用裸 `std::slice::from_raw_parts`，缺失 `SafeArrayGetDim == 1`、`!data.is_null()`、指针对齐、长度溢出校验及 RAII 解锁守卫，COM 返回畸形/多维/空指针数组时存在 Rust slice UB 或 `SafeArrayAccessData` 锁泄漏风险。

### 根因

五处解包逻辑复制粘贴并手动成对调用 `SafeArrayAccessData`/`SafeArrayUnaccessData`，未通过统一校验边界与 RAII 封装集中防守。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`：引入 `SafeArrayGetDim`，新增 `safearray_1d_len` / `checked_slice` / RAII `SafeArrayView`，将 5 个解包方法统一收敛至 `SafeArrayView::lock_1d` + `view.as_slice`（消除全部 9 处裸 `from_raw_parts` 与 5 处手动解锁），并新增 `safearray_1d_len_and_checked_slice_safety_guards` 与 `safearray_rejects_multidimensional_arrays` 两项单测（保留 Patch 1 全部 7 项单测零修改）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-06-fix\0001-fix-solidworks-com-unify-1D-SafeArray-access-with-RA.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-03-fix+scr-08 — 修复 `apps/vision-sidecar` 档位/点提示/后端校验/原子下载与脚本健壮性（`ECO-02/03/12b`）并落地 `SCR-08`

### 症状

1. `apps/vision-sidecar/` 在 `--tier lite` 仍下载需 PyTorch 的 `icon_detect.pt` 导致推理空转；`/segment/boxes` 静默丢弃 `req.points` 且 ONNX 失败时重复执行两次；`available_backends` 漏检 `mobile_sam_decoder.onnx`/空 `florence2-*` 目录/`ultralytics`；`/health` 未加锁读 `mgr.loaded`；`_get_florence2` 在 `transformers 4.x` 使用 `dtype=` 且吞异常。
2. `download_models.py` 使用非原子下载且拷贝后残留双份嵌套权重目录；`setup_env.ps1` 未检查原生命令 `$LASTEXITCODE`、自拷贝不幂等且手写包列表与 `pyproject.toml` 易漂移；`pyproject.toml` 漏声明 `pydantic` 依赖。

### 根因

Sidecar 脚本、模型下载器、依赖清单与 FastAPI 推理管理层缺少跨档位依赖对齐、原子落盘封装、参数透传、显式依赖声明及错误可观测性护栏。

### 改动位置

- `apps/vision-sidecar/server.py`（Patch 2a）：补齐 `available_backends` 对 `mobile_sam_decoder.onnx` / `cv2` / `florence2` 完整文件 / `ultralytics` 校验；将 `req.points` 透传并在 ONNX/SAM2 过滤框内正样本点参与推理；移除 ONNX 失败重复调用；`/health` 经 `loaded_model_names()` 持锁读状态；`_get_florence2` 优先 `torch_dtype` 且异常记 `logger.warning`。
- `apps/vision-sidecar/download_models.py`（Patch 2b）：`--tier lite` 仅下 MobileSAM ONNX 并消除 `--tier all` 重复下载；新增仅挂 `HTTPSHandler`/重定向/错误处理的 `_build_https_opener()` 与 `_download_https_to_file()`（强校验 `https://`、流式写 `.tmp` 并 `os.replace` 原子落盘，失败自动删 `.tmp`）；新增 `_land_file_atomically()` 清理冗余嵌套子目录。
- `apps/vision-sidecar/setup_env.ps1` & `apps/vision-sidecar/pyproject.toml`（Patch 2a + `SCR-08`）：新增 `Invoke-Checked`/`Copy-IfDifferent`/可选 `-BaseDir`；`pyproject.toml` 显式声明 `pydantic>=2.0.0`（保留 `0.9.1` 版本不动）并由 `setup_env.ps1` 优先经 `uv pip install -r pyproject.toml` 安装防漂移。
- `apps/vision-sidecar/tests/test_server.py` & `test_download_models.py`：同步更新与扩充断言锁定全部新契约（10/10 PASS）。

### 回滚方法

按逆序还原 `apps/vision-sidecar/pyproject.toml` 与 `setup_env.ps1` 的 `SCR-08` 改动，再执行 `git apply -R` 回滚 Patch 2b（`0001-fix-vision-sidecar-align-lite-tier-downloads-and-use.patch`）与 Patch 2a（`0001-fix-vision-sidecar-fix-server-points-backends-lock-l.patch`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-04a — `brandThemes.ts` 查表重构 1/3（`terminal` + `neumorphism` 极性表抽取，`UI-16`）并重编 `bar-ui.html`

### 症状

`apps/desktop/ui/src/brandThemes.ts` 中 `getBrandTokens` 圈复杂度高达 `CCN=114`（`NLOC=630`，全仓 Top 19 热点），`terminal` 与 `neumorphism` 分支内联大量重复 `isLight` 三元判断。

### 根因

明暗双极性样式对象与阴影配置直接散落在主函数条件分支中，未沉淀为静态极性配置表与复用构造器。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：引入 `PolarityPair<T>`、`TERMINAL_BASE_TOKENS`、`NEUMORPHISM_PALETTES` 及 `buildTerminalTokens`/`buildNeumorphismTokens` 私有辅助函数，`getBrandTokens` 精简为分派调用（CCN `114 → 94`；导出签名与 40 组 Token 输出 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04a\0001-refactor-ui-extract-terminal-and-neumorphism-theme-l.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-06-tests — 为 `solidworks_com.rs` 新增 SafeArray/VariantGuard 测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`（2,724 行、27 处 `unsafe`）此前为 0 单元测试覆盖，缺少对 `VariantGuard` 标量与 5 套 `SAFEARRAY` 解包行为的自动化回归护栏。

### 根因

模块未建立脱离 SolidWorks 外部进程的离线本地 OLE `SAFEARRAY` characterization 测试，直接重构易引入行为漂移。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`：末尾新增 `#[cfg(test)] mod tests`，含 7 项基于本地 Win32 OLE `SafeArrayCreateVector` 的离线 characterization 单元测试（覆盖 `round_dec`/`is_com_busy_hresult`、`VariantGuard` 标量/空指针、以及 `as_bytes`/`as_f64_vec`/`as_bool_vec`/`as_string_vec`/`as_dispatch_vec`），零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-06-tests\0001-test-solidworks-com-add-SafeArray-and-VariantGuard-c.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-14-15 — 外向/规范文档对齐实态（`S3-14`）与历史纯文本文档归档（`S3-15`）

### 症状

1. `README.md` / `README_EN.md` 仍停留 `v0.12.9` 与旧 `BitBlt` 描述，Quick Start 首步写根目录 `npm ci`（根无 `package-lock.json` 直接失败），且宣传了当前 Gen-3 前端未接线的全盘瞬时搜索入口；`harnesses/README.md` 仍描述已退役的 `ui.js` 与三级级联菜单；`docs/ADAPTER_PLUGIN_SPEC.md` 宣称的设置面板插件 GUI 在 Gen-3 不存在；`docs/CODEX_INTEGRATION_BOUNDARY.md` 第五节仍称已修复的幽灵工作区“尚未解决”；`docs/ADR.md` `ADR-014` 漏记 `ZeroWdaMagnifier`；`docs/CODEBASE_INDEX.md` 含死符号 `QuickSearchEngine`、标题“8 条”实为 9 条且漏索引多处目录；`AGENTS.md` L10/L21/L35 存在路径与版本/构建命令描述偏差。
2. `docs/ANTI_AMNESIA_HANDOFF.md`（会话备忘）及 8 份已完结纯文本审计/计划/需求/缺陷报告散落 `docs/` 根目录，干扰新开发者与 Agent 检索。

### 根因

版本演进至 `v0.12.10`（跨平台构建底座、UIA6 两阶段拾取、Zero-WDA 实时液态玻璃）与 Gen-3 架构收敛后，外向文档与历史归档未同步整理。

### 改动位置

- `S3-14` 文档实态对齐：`README.md`、`README_EN.md`、`harnesses/README.md`、`docs/CODEX_INTEGRATION_BOUNDARY.md`、`docs/ADAPTER_PLUGIN_SPEC.md`、`docs/FONT_LICENSES.md`、`docs/ADR.md`（修订 `ADR-014` 补记 `ZeroWdaMagnifier`）、`docs/CODEBASE_INDEX.md`（修 `SearchEngine` / 9 条铁律 / 补全目录树）、`AGENTS.md`（仅修正 L10 模板链接、L21 版本清单与 L35 `npm run build` 事实描述，不动缺陷流程与门禁规则）。
- `S3-15` 历史文档 `git mv` 归档：`docs/ANTI_AMNESIA_HANDOFF.md` → `docs/archive/ANTI_AMNESIA_HANDOFF.md`；其余 8 份纯文本完结文档按类归档至 `docs/archive/{audits,plans,requirements,bug-reports}/`（并修正 `REQUIREMENTS_v0.12.9_capsule_and_handle.md` 相对图片链接）。

### 回滚方法

使用 `git mv` 将 `docs/archive/` 下 9 份文件移回 `docs/` 根目录，并还原 `README.md`、`README_EN.md`、`harnesses/README.md`、`AGENTS.md`、`docs/{ADR,CODEBASE_INDEX,CODEX_INTEGRATION_BOUNDARY,ADAPTER_PLUGIN_SPEC,FONT_LICENSES,FIX_HISTORY}.md` 的改动后执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-02 — 修复 Everything 1.5a 窗口类名探测被 1.4 失败提前短路（`RS-07`）

### 症状

用户仅运行 Everything 1.5a（未安装 Everything 1.4）时，`everything_ipc::find_everything_ipc_hwnd` 始终返回 `None`，导致 Everything 1.5a IPC 探测 100% 失效。

### 根因

`find_everything_ipc_hwnd` 遍历 1.4 与 1.5a 窗口类名时对第一次 `FindWindowW` 使用 `.ok()?`，当 1.4 窗口不存在返回 `Err` 时直接提前返回 `None`，从未进入第二轮 1.5a 类名探测。

### 改动位置

- `apps/desktop/src-tauri/src/everything_ipc.rs`：新增内部常量 `EVERYTHING_IPC_WINDOW_CLASSES` 与纯辅助函数 `find_first_valid_hwnd`，重写 `find_everything_ipc_hwnd` 在失败或空句柄时继续回退探测 1.5a；新增 `falls_back_to_everything_15a_when_14_lookup_errors_or_null` 与 `prefers_14_when_present_and_returns_none_when_all_fail` 两项单元测试（公开签名保持不变）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-02\0001-fix-everything-ipc-continue-probing-1.5a-window-clas.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-01 — 清理已核验 Class A/B 死代码（`LiquidGlassSvgDefs.tsx`、`tools/ui_overlap_gate.py`、`pick/mod.rs`）并重编 `bar-ui.html`

### 症状

前端组件 `LiquidGlassSvgDefs.tsx` 存在未使用的解构变量 `backdropEl`（`TS6133`）、`tools/ui_overlap_gate.py` 存在冗余 `import math`、Rust `pick/mod.rs` 残留被 `#[allow(dead_code)]` 抑制告警的废弃私有函数 `sample_uia_grid_in_rect`。

### 根因

历史桌面透明折射重构与 UIA 网格探测方案演进后遗留未清理的局部绑定、导入与死函数。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：移除第 206 行未使用的解构变量 `backdropEl`。
- `tools/ui_overlap_gate.py`：移除第 9 行未使用的 `import math`。
- `apps/desktop/src-tauri/src/pick/mod.rs`：删除原第 2606–2672 行零调用私有死函数 `sample_uia_grid_in_rect`。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-01\0001-chore-debt-remove-verified-dead-code-in-S3-01.patch`，还原本条记录并重新执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-03-tests — 为 `apps/vision-sidecar` 新增测试先行 Characterization 测试套件

### 症状

`apps/vision-sidecar/`（`server.py` 与 `download_models.py`）此前为 0% 测试覆盖，缺少对 HTTP 接口契约、多后端探测及权重下载落盘行为的自动化回归护栏。

### 根因

本地视觉 Sidecar 模块未建立离线可运行的 pytest characterization 测试套件，直接修改易引入未知回归。

### 改动位置

- `apps/vision-sidecar/tests/test_server.py`（新增）：mock `ort`/`torch`/`cv2` 锁定未改动 `server.py` 现有行为（`/health`、`/unload`、`available_backends`、`/segment/boxes`、`/detect/ui_icons` 缺依赖行为与 mock YOLO 过滤/排序）。
- `apps/vision-sidecar/tests/test_download_models.py`（新增）：零网络 mock 锁定 `download_omniparser_v2`/`download_mobilesam_onnx`/`download_sam2`/`download_florence2` 落盘与幂等跳过契约及 `--tier lite` 基线行为。
- `docs/CODEBASE_INDEX.md`：在目录结构地图登记 `apps/vision-sidecar/` 与 `apps/vision-sidecar/tests/`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-03-tests\0001-test-vision-sidecar-add-characterization-tests-for-s.patch`（或删除 `apps/vision-sidecar/tests/test_server.py` 与 `apps/vision-sidecar/tests/test_download_models.py`），并还原 `docs/CODEBASE_INDEX.md` 与本条记录即可完整回滚。

---

## v0.12.10+stage2-s2-4 — 门禁脚本加固（消除 DEP0190、G1 顶条模板强校验、G1/G3 扩域、G5a 双 tsconfig 与 UI 产物新契约/配置 mtime 守卫）

### 症状

1. 在 Windows 下运行 `npm run gate` 时，`scripts/verify-completion-gate.mjs` 使用 `spawnSync(..., { shell: true })` 触发 Node `[DEP0190]` 安全弃用告警。
2. `G1` 仅全文检索 `FIX_HISTORY.md` 四段标题而未校验顶条是否合规，导致顶部新记录若写成英文非标准格式仍侥幸通过；`G1` 死链检查与 `G3` 变更集检查遗漏 `adapter-registry/`、`apps/vision-sidecar/`、`tools/`；`G5a` 未与 `npm run lint` 对齐校验 `tsconfig.test.json`。
3. `scripts/verify-ui-bundle.mjs` 未覆盖 `index.html` / `vite.config.ts` / `package.json` 的 mtime 变更，也未校验方案 A 实时流（`atpbackdrop` / `__ATP_BACKDROP_PING__`）、会话退场（`session-dispose-btn`）契约标记及体积预算告警。

### 根因

1. `verify-completion-gate.mjs::runCmd` 无条件在 Windows 下传 `shell: true`；`G1`/`G3`/`G5a` 规则停留在早期仓库结构。
2. `verify-ui-bundle.mjs` 仅递归扫描 `apps/desktop/ui/src/`（且排除规则只匹配 `.test.ts` 未覆盖 `.test.tsx`），标记清单停留在 v0.12.9；`run-ui-tests.mjs` 对 `--flag value` 空格参数的显式文件判定偏宽。

### 改动位置

- `scripts/verify-completion-gate.mjs`：
  - `runCmd` 改为直接执行 `process.execPath` / `npm_execpath`（缺失时用 `ComSpec /d /s /c npm`）与原生 `git`/`cargo`（全面去除 `shell: true`，消除 `[DEP0190]`）；
  - `G1` 新增提取 `docs/FIX_HISTORY.md` 首个 `## ` 顶条并强制校验全部四个中文字段（`### 症状` / `### 根因` / `### 改动位置` / `### 回滚方法`）；死链扫描前缀扩展至 `adapter-registry/` 与 `tools/`；
  - `G3` `codeChanged` / `structuralChanged` 扩展覆盖 `adapter-registry/`、`apps/vision-sidecar/`、`tools/` 及 `apps/desktop/ui/tsconfig*.json`；
  - `G5a` 扩展为同时校验 `apps/desktop/ui/tsconfig.json` 与 `apps/desktop/ui/tsconfig.test.json`。
- `scripts/verify-ui-bundle.mjs`：
  - `REQUIRED_MARKERS` 增补 `atpbackdrop`、`__ATP_BACKDROP_PING__`、`session-dispose-btn`（共 14 项）；
  - `EXTRA_MTIME_INPUTS` 纳入 `apps/desktop/ui/{index.html,vite.config.ts,package.json}`，并支持排除 `.test.tsx`；
  - 新增 `BUNDLE_SIZE_WARN_BYTES = 2 MiB` 体积预算告警输出。
- `scripts/run-ui-tests.mjs`：修正 `hasExplicitFiles` 判定，仅当非 `-` 参数匹配测试文件后缀或真实路径时才跳过自动发现，避免 `--test-name-pattern <val>` 误跳过发现。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-007`）：同步门禁与防漂移校验规则说明。

### 回滚方法

还原 `scripts/verify-completion-gate.mjs`、`scripts/verify-ui-bundle.mjs`、`scripts/run-ui-tests.mjs` 及对应活文档改动，再执行 `npm run gate` 即可回滚。

---

## v0.12.10+stage2-s2-3 — 核心边界串行加固（对齐/原子配置/托盘复显/配置竞态/全舞台守卫/STA 弹窗与模态引用计数/Overlapped 管道超时/tauriBridge 契约与单测）

### 症状

1. `win32_util::current_user_sid_string` 将 `Vec<u8>`（1 字节对齐）强转为 `*const TOKEN_USER` 存在潜在对齐 UB；`config.rs::AppConfig::save` 直接 `fs::write` 覆盖 `config.json` 无崩溃原子性，且 `show_tray_icon` 字段注释误写默认 `false`。
2. `lib.rs` 存在多项核心边界运行时缺陷：关闭再开启 `show_tray_icon` 后托盘图标永久消失（`RS-08`）；`harness_register_workspace` 与 `reload_config` 从磁盘重读后整块覆写内存 `shared.config` 引发配置竞态覆盖（`RS-09`）；`bar_report` `"layout"`/`"plugin_not_loaded"` 漏掉全舞台守卫可误触 `SetWindowRgn`，且 `is_control_invocation` 漏列 `--dev-pick-lasso` 致误提权（`RS-11`）；原生文件/目录弹窗在 Tokio 复用线程初始化 STA 易遇 `RPC_E_CHANGED_MODE`，`NativeModalGuard` 缺少引用计数且关闭时未调用 `raise_overlay_topmost_if_visible`（`RS-13`）；`harness_dispose_session` 残留 3 处 GUI 不可见的 `eprintln!`（`RS-26`）。
3. `broker.rs::OneshotReadPipe::accept_and_read` 同步阻塞无超时，中权 Broker 崩溃会导致读线程永久挂死；`harness_sync.rs::run_antigravity_sidecar_cli` 线程创建失败会泄漏已接受管道句柄（`RS-10`）。
4. `tauriBridge.ts` 缺少 `Window.__ATP_BACKDROP_PING__` 声明、`__DSB_DOCK_STATE__` 签名与 `lib.rs:840` 单对象负载失配，且 0% 单测覆盖（`DOC-06b` / `UI-23b`）。

### 根因

1. `win32_util.rs` 未按 `usize` 对齐分配 `GetTokenInformation` 缓冲；`config.rs::save` 未使用同目录临时文件 + `MoveFileExW` 原子替换。
2. `lib.rs` 中托盘复开分支未调用 `t.set_visible(true)`；配置变更与重载未以 `shared.config` 互斥锁为单一真源串行化；`bar_report` 两处旧布局调用未复用 `window::is_full_stage_bar_active()`；弹窗未隔离至独立短生命周期 STA 线程，模态降层守卫用单一布尔开关代替引用计数。
3. `broker.rs::create_oneshot_read_pipe` 未启用 `FILE_FLAG_OVERLAPPED` 与 `WaitForSingleObject`/`CancelIoEx` 超时取消；`harness_sync.rs` 用 `let _ = spawn(...)` 吞掉了 `Err` 分支句柄清理。
4. `tauriBridge.ts` `Window` 全局类型未随方案 A 与单对象 dock 推送同步更新，且缺少自动化契约单测。

### 改动位置

- `apps/desktop/src-tauri/src/win32_util.rs`：`aligned_usize_words_for_bytes` + `current_user_sid_string` 改为 `Vec<usize>` 对齐缓冲并校验最小结构体长度；新增 4 项单元测试（对齐/宽字符/空 HWND/当前 SID）。
- `apps/desktop/src-tauri/src/config.rs`：修正 `show_tray_icon` 注释；新增 `save_to_path` / `atomic_replace_file`（同目录临时文件 `sync_all()` + Win32 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`，失败自动删临时文件）；新增 3 项默认值、兼容反序列化与原子替换单测。
- `apps/desktop/src-tauri/src/lib.rs`：
  - `TrayVisibilityAction` / `resolve_tray_visibility_action` + `app_update_settings`（`RS-08`）：复开托盘时调用 `t.set_visible(true)` 并刷新状态；
  - `register_custom_workspace_in_config` + `harness_register_workspace` + `handle_pipe_control_command("reload_config")`（`RS-09`）：统一在 `shared.config` 持锁区间读写，消除并发覆盖；
  - `should_apply_legacy_bar_layout` + `bar_report` + `is_control_cli_invocation`（`RS-11`）：全舞台阻断旧布局 `SetWindowRgn`，将 `--dev-pick-lasso`/`--dev-draft`/`--dev-single-ctrl-close` 纳入控制调用防误提权；
  - `run_on_fresh_sta_thread` + `pick_folder_dialog_blocking` / `pick_files_dialog_blocking` + `NATIVE_MODAL_TOPMOST_DEPTH` / `modal_refcount_acquire` / `modal_refcount_release` / `NativeModalGuard`（`RS-13`）：弹窗改用独立干净 STA 线程，模态守卫改 `AtomicUsize` 引用计数并在归零时调用 `window::raise_overlay_topmost_if_visible()`；
  - `harness_dispose_session`（`RS-26`）：3 处 `eprintln!` 改为 `log::info!` / `log::warn!`；
  - 新增 6 项回归单测覆盖上述全部逻辑与 MTA→STA 线程隔离。
- `apps/desktop/src-tauri/src/broker.rs`：`create_oneshot_read_pipe` 启用 `FILE_FLAG_OVERLAPPED` + 原子序号防重名；新增 `OverlappedPipeReader`（完整 Win32 `OVERLAPPED` `ReadFile` 实现 `std::io::Read`）与 `OneshotReadPipe::accept_and_read_timeout`（默认 30s 超时 + `CancelIoEx` 安全回收）；新增超时与流式读取 2 项回归单测。
- `apps/desktop/src-tauri/src/harness_sync.rs`：新增 `close_pipe_handle_on_spawn_error` 在 `run_antigravity_sidecar_cli` 线程创建失败时断开并关闭管道句柄；新增 1 项回归单测。
- `apps/desktop/ui/src/tauriBridge.ts` & `apps/desktop/ui/src/tauriBridge.test.ts`（新增）& `apps/desktop/src/bar-ui.html`（重编）：新增 `DockStatePushPayload`、`Window.__ATP_BACKDROP_PING__` 与单对象 `Window.__DSB_DOCK_STATE__` 声明；抽取内部 `getTauriInvoke()` 保障无 `window` 环境安全；新增 6 项前端单测锁定 DTO → `HarnessMatrixDef` 映射与 IPC 契约。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-001`、`ADR-010`）：同步更新边界与测试索引。

### 回滚方法

还原 `win32_util.rs`、`config.rs`、`lib.rs`、`broker.rs`、`harness_sync.rs`、`tauriBridge.ts`、`bar-ui.html` 及活文档改动并删除 `apps/desktop/ui/src/tauriBridge.test.ts`，重新执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage2-s2-2 — 升级 rusqlite 修复 SQLite CVE、移除 remote.json 废弃 dsh-native 并补齐四端命令守卫

### 症状

1. `apps/desktop/src-tauri/Cargo.lock` 中 `rusqlite@0.32.1` 捆绑 `libsqlite3-sys@0.30.1`（C SQLite < 3.54.0），命中活跃 Windows 编译期安全通告 `RUSTSEC-2026-0459` / `CVE-2026-119375`（恶意 `-wal` 文件页大小不匹配导致页缓存未初始化内存暴露）。
2. `apps/desktop/src-tauri/capabilities/remote.json` 仍向已停用的 Gen-2 窗口 `dsh-native` 授予 79 个后端命令权限，同时缺失 7 个最新命令导致与 `lib.rs` / `build.rs` / `local.json` 四端清单漂移；`lib.rs` 权限守卫单测仅检查 `harness_*` 与单项 `harness_dispose_session`，未能拦截漂移。

### 根因

1. `apps/desktop/src-tauri/Cargo.toml` 锁定 `rusqlite = "0.32"`，停留在未包含 SQLite `3.54.x` 修复的 `libsqlite3-sys@0.30.1`。
2. `capabilities/remote.json` 未随 Gen-3 全舞台演进移除 `dsh-native`，且 `lib.rs::tests::all_tauri_commands_registered_in_build_manifest_and_local_capability` 仅做局部子串检查。

### 改动位置

- `apps/desktop/src-tauri/Cargo.toml` & `apps/desktop/src-tauri/Cargo.lock`（`SCR-02`）：将 `rusqlite` 从 `0.32` 升级至 `0.41`（解析 `rusqlite@0.41.1` + `libsqlite3-sys@0.39.1` 捆绑 SQLite `3.54.1`），0 行业务调用代码改动；`osv-scanner` 复扫确认 `RUSTSEC-2026-0459` / `CVE-2026-119375` 已彻底消除。
- `apps/desktop/src-tauri/capabilities/remote.json`（`SCR-06`）：移除已停用窗口 `dsh-native`（保留 `["bar"]`），并补齐缺失的 7 条命令权限使四端 86 命令保持一致；`remote.urls`（`127.0.0.1:*`/`localhost:*`）与命令白名单收窄因潜在本地开发/DSH 消费者属产品决策，保持不变并登记进 ROADMAP 待决策。
- `apps/desktop/src-tauri/src/lib.rs`（`tests::all_tauri_commands_registered_in_build_manifest_and_local_capability`）：改为基于精确集合解析校验 `generate_handler!`、`build.rs` `AppManifest::commands`、`capabilities/local.json` 与 `capabilities/remote.json` 全部 86 条命令双向 1:1 一致，并断言 `remote.json` 不含 `dsh-native`。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-011`）：同步四端命令守卫单测与 `remote.json` 移除 `dsh-native` 说明。

### 回滚方法

还原 `apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/Cargo.lock`、`apps/desktop/src-tauri/capabilities/remote.json`、`apps/desktop/src-tauri/src/lib.rs` 测试函数及对应活文档改动，再执行 `cargo test --lib --manifest-path apps/desktop/src-tauri/Cargo.toml` 即可回滚。

---

## v0.12.10+stage2-s2-1 — 构建与测试底座跨平台化、依赖版本锁定与测试 TS 类型校验

### 症状

1. 在 Windows 默认 `cmd.exe`（`npm config get script-shell` 为 `null`）下执行 `npm run postinstall`、`npm run dev`、`npm run build` 或 `apps/desktop/ui` 的 `npm run build:single` 直接因 POSIX 语法报错失败。
2. `npm run test` 依赖 `npx --yes tsx` 联网解析并硬编码 5 个测试文件，新增 `*.test.ts` 易漏跑且离线不可控；`@assistant-ui/react` 与 `@assistant-ui/react-markdown` 使用浮动 `"latest"` 版本。
3. `npm run lint`（`tsc --noEmit`）因 `tsconfig.json` 排除 `*.test.ts` 而完全跳过测试文件类型检查。

### 根因

1. 根 `package.json`（`postinstall`/`dev`/`build`）使用了 `[ -x ... ]`、`cp`、`rm -rf`，`apps/desktop/ui/package.json`（`build:single`）使用了 `SINGLE_FILE=1 vite build`，均不兼容 Windows `cmd.exe`。
2. 根 `package.json` 未将 `tsx` 固定为本地 `devDependencies`，且未自动扫描 `apps/desktop/ui/src/**/*.test.{ts,tsx}`；`apps/desktop/ui/package.json` 将 `@assistant-ui/react*` 写为 `"latest"`；测试文件缺少独立的 `tsconfig.test.json` 检查配置。

### 改动位置

- `scripts/build-ui-bundle.mjs`（新增）：提供跨平台 `ensure-deps` / `dev` / `build-single` / `build` 子命令，直接通过 Node `spawnSync` 注入 `SINGLE_FILE=1` 调用本地 Vite、拷贝 `apps/desktop/src/bar-ui.html` 并清理 `apps/desktop/ui/dist/`。
- `scripts/run-ui-tests.mjs`（新增）：自动递归发现 `apps/desktop/ui/src/**/*.test.{ts,tsx}`，直接调用本地 `apps/desktop/ui/node_modules/tsx/dist/cli.mjs --test`（零 `npx` 联网）。
- `package.json`：`postinstall`、`dev`、`build` 切换至 `scripts/build-ui-bundle.mjs`；`test` 切换至 `scripts/run-ui-tests.mjs`；`lint` 同时校验 `apps/desktop/ui/tsconfig.json` 与 `apps/desktop/ui/tsconfig.test.json`。
- `apps/desktop/ui/package.json` & `apps/desktop/ui/package-lock.json`：
  - `SCR-04`：`@assistant-ui/react` 锁定为 `^0.15.38`、`@assistant-ui/react-markdown` 锁定为 `^0.14.26`，锁文件解析版本与完整性完全未变；
  - `SCR-03`：新增本地 `devDependencies` `"tsx": "^4.23.15"`（对齐原 `npx` 实测版本 `4.23.15`，锁文件仅新增 `tsx@4.23.15` 及其嵌套 `esbuild@0.28.2` 平台可选包）；
  - `SCR-01`：`build:single` 改为 `node ../../../scripts/build-ui-bundle.mjs build-single`。
- `apps/desktop/ui/tsconfig.json`、`apps/desktop/ui/tsconfig.test.json`（新增）、`apps/desktop/ui/types/node-test.d.ts`（新增）：为 `*.test.{ts,tsx}` 启用独立 `tsc --noEmit` 类型校验，不污染生产包与 `src/` 目录。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-006`）：同步新脚本与构建/测试边界说明。

### 回滚方法

删除新增的 `scripts/build-ui-bundle.mjs`、`scripts/run-ui-tests.mjs`、`apps/desktop/ui/tsconfig.test.json`、`apps/desktop/ui/types/node-test.d.ts`，恢复 `package.json`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json`、`apps/desktop/ui/tsconfig.json` 及文档改动后在 `apps/desktop/ui` 运行 `npm install` 即可回滚。

---

## v0.12.9+bg-dwell-1s-no-ppt-filter (2026-12-05): Remove non-CAD background hard filters; 1s dwell before blue box

- **Symptom**: Full-slide PPT/WPS graphics and loading-window slide areas were silently filtered out as background; 0.5s dwell was too short.
- **Root Cause**: `office.rs` dropped `>=85%/88%` textless shapes; `pick/mod.rs` returned `None` during PPT COM `Loading` and set `ignore_bg = true` outside slide; `overlay.js`/`lib.rs` used 500ms/480ms dwell.
- **Changes**:
  - `apps/desktop/src/overlay.js`: `BG_DWELL_MS=1000`, `BG_RING_SHOW_AFTER_MS=100` (minimal cursor progress ring while dwelling; blue highlight box only appears at 1s).
  - `apps/desktop/src-tauri/src/lib.rs`: `BG_DWELL_UNLOCK_MS=980`.
  - `apps/desktop/src-tauri/src/pick/adapters/office.rs`: added `is_ppt_full_slide_backdrop`, `PptHoverHit.is_background`, `PptElementPickResult.slide_area_ratio`; removed hard background-shape drops in hover, tap COM, and drag filter; classified >=85% textless plates and empty slide area as `Background` (1s dwell).
  - `apps/desktop/src-tauri/src/pick/office_flow.rs`: `try_execute_office_tap_pick` accepts `allow_background` and gates full-slide textless PPT backdrops on 1s dwell.
  - `apps/desktop/src-tauri/src/pick/mod.rs`: restricted `ignore_bg` exclusively to CAD 3D apps (`should_ignore_background_for_app`), removed `OutsideSlideChrome` `ignore_bg=true`, allowed `PptHoverLookup::Loading` and non-CAD `UiaPolicy::Forbidden` 1s background dwell, and updated 1s dwell toast/comments.
  - `apps/desktop/src-tauri/src/pick/adapters/office.rs` & `office_flow.rs`: aligned Step 2 `$slide.Shapes` foreground-over-backdrop priority, removed drag PowerShell `$isBg` select/score filter, added `cached_ppt_slide_at` for exact `slide_rect` blank-slide 1s background pick.
  - `apps/desktop/src-tauri/src/pick/profile.rs`: synced `enforce_hard_invariants` `ignore_background` to `should_ignore_background_for_app` single source of truth.
- **Rollback**: Revert `BG_DWELL_MS`/`BG_DWELL_UNLOCK_MS` to `500`/`480` and restore the above functions in `office.rs`, `office_flow.rs`, and `pick/mod.rs`.

---

## v0.12.9+wps-office-hover-preview — 修复 WPS/Office 拾取悬停仅在顶部 Ribbon 出现蓝框、幻灯片/母版元素与侧栏无悬停框

### 症状

在 WPS 演示（`PP12FrameClass` / `wps.exe`）及 Office 拾取模式下移动鼠标，只有窗口最上方约 `104px` 以内的标签/菜单区域会实时显示蓝色悬停高亮框；下半截 Ribbon 命令按钮、右侧「美化助手」内嵌 CEF 面板与纯 Qt 侧栏、最右侧竖排图标栏、底部状态栏以及幻灯片内部元素（含母版/版式元素）、左侧缩略图栏与底部备注栏在悬停时全部无蓝框。

### 根因

1. **Chrome 与文档画布误判**：`office::detect_office_canvas_at` 原先仅用固定 `104px` 顶部阈值判定画布，误把 WPS 下半截 Ribbon、右侧 CEF/Qt 侧栏、最右竖排图标条与底部状态栏判为 `in_canvas = true`。
2. **PPT 画布悬停直接短路**：`pick/mod.rs` 对 `in_canvas == true` 直接返回 `None`，屏蔽了幻灯片/母版元素悬停与缩略图/备注栏回落。
3. **粗粒度 Qt UIA 容器与子带视觉切分缺失**：WPS Qt5 外壳仅暴露整条粗容器或无 UIA。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/office.rs`：子窗口几何分区与 8 类语义子带（`OfficeChromeZone`、`derive_office_chrome_subband`、`find_office_layout_rects`、`is_point_in_office_document_canvas`、`is_wps_office_exe`、`ppt_com_prog_ids_for_exe`）；高 DPI 物理投影的非阻塞只读 PPT 悬停缓存（`resolve_ppt_hover_slide_rect`、`project_ppt_pt_box_to_screen`、`hit_test_ppt_hover_shapes`、`is_point_outside_cached_ppt_slide`、`lookup_or_refresh_ppt_hover_at`、`invalidate_ppt_hover_cache`）；`pick_ppt_element_com` 增加母版/版式降级拾取与 `>=88%` 空白底板过滤；新增 4 项单测。
- `apps/desktop/src-tauri/src/pick/hitmap.rs`：新增 `classify_subband_cache_decision` 与 `lookup_or_build_static_visual_subband`（窗口缩放即时重建、650ms 缝隙防抖、采样哈希切页感知）及单测。
- `apps/desktop/src-tauri/src/pick/mod.rs`：新增 `should_drill_coarse_uia_element_into_office_subband`、`should_replace_coarse_uia_with_subband_entry`、`inspect_office_subband_visual_at`，在 `inspect_hover_at_with_context` 接入 PPT 悬停缓存与 `Element/Background/None` 全路径子带兜底，保持 Word/Excel 画布无干扰与 SolidWorks 零 UIA 路径不变，并补充单测。
- `apps/desktop/src-tauri/src/pick/office_flow.rs`：PPT 点击通过 `is_point_outside_cached_ppt_slide` 毫秒级跳过画布外侧慢速 COM，点击/拖拽均刷新缓存并透传 `exe_name`。

### 回滚方法

恢复上述 4 个 Rust 文件及本条日志即可完整回滚。

---

## v0.12.9+multimon-resize-ghost-liquid-legibility — 修复跨 DPI 副屏竖版溢出无法底边缩放、跨屏隐藏残影及液态玻璃黑白分界可读性

### 症状

1. 从 100% DPI 主屏（`1920x1080` DIP）切到 125% DPI 副屏（`1536x864` DIP，可用高度 `816` DIP）双击 `Ctrl` 唤出竖版悬浮窗后，面板过高并溢出任务栏/顶边，底部缩放热区被压在任务栏下方无法拖拉缩小。
2. 跨不同 DPI 屏幕来回拖拽、调整尺寸并收起后，屏幕上残留一条左边缘笔直裁切、右侧可见 `↺ 📌 ×` 的悬浮窗垂直残影。
3. 液态玻璃深色模式下窗口跨黑白混合背景（左白网页、右深界面）时，纯白区域穿透后的浅色文字与输入框占位符对比度过低发糊。

### 根因

1. `DesktopBarApp.tsx` 将持久化 `verticalHeight`（如 `860px`）未经工作区钳位直接传给 `DockMotionShell` 与 `SchemeVerticalDock`，且 `FourSchemes.tsx` 仅用 `calc(100vh - 40px)` 未扣除任务栏、上下边距与顶部三段把手安全区；`DockMotionShell.tsx::startResize` 使用未钳位 `heightPx` 作为起点导致缩放起手跳变。
2. `DockMotionShell.tsx` 收起时仅将 `opacity` 置 `0` 且保留 `visibility: visible` 与 `willChange: "transform, opacity"`；同时 `window.rs::sync_stage_geometry_hwnd` 跨同物理分辨率（`1920x1080`）不同 DPI（`96 -> 120`）切屏后未强制 `RedrawWindow(..., RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME)`，叠加 `LiquidGlassSvgDefs.tsx` 隐藏时未清 `<canvas>`，触发 Chromium DirectComposition 局部脏矩形交换（partial-swap）残留旧位置切片。
3. 在 `isolation: isolate` 堆叠上下文中，`.liquid-refract-backdrop`（`z-index: -1`）内的不透明实时 `<canvas>` 盖住了外壳自身的 `background-color`，仅剩 `.liquid-refract-tint`（中段 `0.26` 透明深蓝）隔在 `#FFFFFF` 与白字之间，导致白底侧文字对比度跌至约 `1.6:1`。

### 改动位置

- `apps/desktop/ui/src/dockStateLogic.ts`（+ `dockStateLogic.test.ts`）：新增纯函数 `computeEffectiveVerticalHeight` 按实时视口高度与任务栏/把手安全区无损钳位竖版渲染高度（不破坏持久化偏好），并统一 `computeVerticalHeightResize` 高度上限与 `offsetY` 钳位；新增跨 DPI 副屏钳位与 1:1 缩高单测（前端测试 48/48）。
- `apps/desktop/ui/src/DesktopBarApp.tsx`：追踪实时 `stageViewport`（响应 `resize` / `getMonitorMetrics` / `stage-resynced`），统一传递 `computeEffectiveVerticalHeight` 并触发跨屏舞台重绘标记 `data-stage-flush`。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`：`startResize` 取实测钳位高度防起手跳变；收起动画结束后切换 `visibility: hidden` 与 `willChange: auto` 彻底释放 DirectComposition 合成层。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：backdrop 释放时立即 `clearRect` 清空共享与各元素 `<canvas>`。
- `apps/desktop/src-tauri/src/window.rs`：`sync_stage_geometry_hwnd` 跨屏移动/缩放后调用 `RedrawWindow(..., RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME)` 强制全舞台子窗口表面失效。
- `apps/desktop/ui/src/index.css` & `apps/desktop/ui/src/components/FourSchemes.tsx`：在 `.liquid-refract-backdrop`（`isolation: isolate`）内增加空间自适应光学压亮/提暗层（深色 `mix-blend-mode: multiply` 将 `#FFFFFF` 平滑压至约 `7:1` WCAG AA+ 可读烟熏玻璃同时保留深色侧通透折射；浅色对称 `mix-blend-mode: screen`），强化深色玻璃 `text-shadow`、行内 `code` 底衬与纯白正文/输入框占位符对比度；重编 `apps/desktop/src/bar-ui.html`。

### 回滚方法

- 还原上述 7 个文件改动，重新在 `apps/desktop/ui` 执行 `SINGLE_FILE=1 vite build` 更新 `apps/desktop/src/bar-ui.html`，再执行 `cargo build --release` 与 `npm run gate` 即可完全回滚。

---

## v0.12.9+liquid-backdrop-zero-wda-magnifier — 修复液态玻璃持续 WDA_EXCLUDEFROMCAPTURE 导致远程桌面/录屏下双击 Ctrl 闪一下即消失

### 症状

在 `hideFromScreenCapture: false`（默认，兼容 GameViewer / ToDesk / Parsec / Sunshine / OBS / 屏幕共享等远程桌面与录屏）环境下，双击 `Ctrl` 唤出悬浮条后仅闪现约 16–32ms 即从画面中完全消失，但进程日志显示悬浮条仍处于 `visible=true` 展开态且占据原坐标区域。

### 根因

`backdrop_stream.rs::start_realtime_backdrop_stream` 在 `STAGE_BACKDROP_ACTIVE` 为真期间无条件持续持有 `acquire_temporary_capture_exclusion(bar_hwnd, 2)`（将 `bar_hwnd` 持续置为 `WDA_EXCLUDEFROMCAPTURE`），直接违背用户显式配置 `hideFromScreenCapture: false` 与 `ADR-002`“允许 OBS/远程桌面可见”契约，导致一切基于 DXGI/WGC 的远程桌面与录屏软件在首帧后将悬浮条完全剔除。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增 `is_user_hide_from_capture()`，实时读取 `BAR_AFFINITY_STATE.user_hide`。
- `apps/desktop/src-tauri/src/backdrop_stream.rs`：新增双隐私模式策略 `BackdropCapturePrivacyMode`（`DirectDxgiExcluded` vs `ZeroWdaMagnifier`）与纯逻辑 `select_capture_privacy_mode`（配单测 `privacy_mode_never_holds_sustained_wda_when_user_allows_capture`）；新增轻量零拷贝 `DxgiDuplicatorEngine::wait_for_roi_dirty` 与动态加载 `Magnification.dll` 的 `MagnifierRoiEngine`（通过 `MagSetWindowFilterList(MW_FILTERMODE_EXCLUDE, [host, bar_hwnd])` 仅对内部放大镜采样排除 `bar_hwnd`，同时保持 `bar_hwnd` 始终处于 `WDA_NONE`）。当 `hideFromScreenCapture == false` 时绝不持续持有 `WDA_EXCLUDEFROMCAPTURE`，由 DXGI 脏矩形休眠唤醒 `MagnifierRoiEngine` 实时流式输出背后桌面并经 FNV-1a 内容哈希消除自重绘回声；暂停/拾取时即刻销毁不可见宿主窗；当 `hideFromScreenCapture == true` 时仍走零开销直采 `DirectDxgiExcluded`。
- `docs/FIX_HISTORY.md`、`docs/ANTI_AMNESIA_HANDOFF.md`：同步活文档与最新 SHA256。

### 回滚方法

回退 `window.rs` 中的 `is_user_hide_from_capture` 与 `backdrop_stream.rs` 中的 `BackdropCapturePrivacyMode` / `wait_for_roi_dirty` / `MagnifierRoiEngine` 即可恢复此前版本。

---

## v0.12.9+liquid-backdrop-plan-a-dxgi-stream — 方案 A：液态玻璃升级为 DXGI 显卡合成器事件驱动 + ROI 局部裁剪 + 共享 Canvas 60FPS 实时穿透

### 症状

将液态玻璃悬浮条固定并盖在播放中的视频、滚轮信息流、无边框游戏或突现提醒弹窗上方时，底层画面变化不会透过液态玻璃实时流动（仅拖动窗口坐标时刷新）。

### 根因

1. 旧版 `StageBackdropRefreshTracker` 依赖前景窗句柄/坐标/标题/鼠标左键猜测何时抓图，视频播放、滚轮滚动、游戏渲染与非焦点弹窗不触发窗口坐标变化。
2. 旧版整屏截图 + JPEG/Base64 + `eval()` 注入 CSS 变量开销偏高，无法在极低占用下支撑 45~60 FPS 连续帧流。

### 改动位置

- `apps/desktop/src-tauri/Cargo.toml`：在现有 `windows = "0.62.2"` 中启用 `Win32_Graphics_Direct3D`、`Win32_Graphics_Direct3D11`、`Win32_Graphics_Dxgi`、`Win32_Graphics_Dxgi_Common`（零新第三方 crate）。
- `apps/desktop/src-tauri/src/backdrop_stream.rs`（新增）：实现纯逻辑内核（`compute_padded_roi_dip`、`dip_roi_to_phys_and_dxgi`、`phys_rect_to_stage_roi_dip`、`clamp_dxgi_roi_to_tex`、`compute_stream_target_dims`、`any_rect_intersects_roi`、`encode_backdrop_frame_packet` / `decode_backdrop_frame_packet`、`downsample_bgra_strided_to_rgba` 含 2×2 盒式降采样与 1:1 快速通道、`BackdropEnginePolicy`、`should_stream_run` `dxgi_frame_has_valid_desktop_image` 首帧未提交全黑纹理防呆 + 10 项单元测试）、`DxgiDuplicatorEngine` 主引擎（`DXGI_IDLE_TIMEOUT_MS = 250`、`force_emit` 0ms 非阻塞探测保 60FPS 拖拽、`div_ceil` 元数据缓冲防截断、`desktop_tex.GetDesc()` 拷贝钳位并回传精确 `clamped_dxgi_roi`）、`GdiRoiFallbackEngine` 局部兜底引擎与 `start_realtime_backdrop_stream` 独立线程（唤醒后 `stream_still_allowed` 二次复检、统一 `emit_backdrop_frame`、0 新编译器告警）。
- `apps/desktop/src-tauri/src/window.rs`：新增 `Mutex<BarAffinityState>`（`BAR_AFFINITY_STATE` + `resolve_effective_bar_capture_exclusion`）串行化 `acquire_temporary_capture_exclusion`、`TemporaryExcludeFromCaptureGuard::drop` 与 `apply_capture_affinity`（`DwmFlush` 在锁外执行），彻底消除双线程交错导致的自捕获重影与防录屏设置覆盖；将 `start_stage_backdrop_refresher` 委派至 `backdrop_stream::start_realtime_backdrop_stream`。
- `apps/desktop/src-tauri/src/lib.rs`：声明 `pub mod backdrop_stream`，注册 `atpbackdrop` 自定义 URI 协议（`http://atpbackdrop.localhost/frame/{seq}`）零拷贝返回 `ATPB` v1 二进制帧；复用已授权命令 `bar_capture_desktop_backdrop(active?: bool)` 控制启停（零改动 `capabilities/` 与 `build.rs`）。
- `apps/desktop/ui/src/liquidGlassEngine.ts` + `liquidGlassEngine.test.ts`：新增 `parseBackdropFramePacket`、`computeCanvasSliceSourceRect`、`BackdropStreamBackpressure` 与 3 项前端单测。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`DesktopBarApp.tsx`、`index.css`、`tauriBridge.ts`：接入全局共享离屏画布、单并发背压拉取器、`data-atp-backdrop-wanted` 防在途 `fetch` 复活门禁、`ResizeObserver` + 尺寸变更重绘与越界透明清边，保留全部 SVG 折射算法与 `--atp-backdrop-url` 降级兜底。
- `apps/desktop/src/bar-ui.html`：通过 `SINGLE_FILE=1 vite build` 重新生成并通过 `verify-ui-bundle.mjs`。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（演进 `ADR-002` 并新增 `ADR-014`）、`docs/FIX_HISTORY.md`、`docs/PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md`、`docs/ANTI_AMNESIA_HANDOFF.md`：同步活文档。

### 回滚方法

移除 `apps/desktop/src-tauri/src/backdrop_stream.rs`、`lib.rs` 中的 `atpbackdrop` 协议与 `bar_capture_desktop_backdrop` 的 `active` 参数、`Cargo.toml` 新增的 4 个 DXGI/D3D11 feature 及前端 5 文件的 canvas 流逻辑，恢复 `window.rs` 旧版 `start_stage_backdrop_refresher` 并重编 `bar-ui.html` 即可。

---

## v0.12.9+liquid-backdrop-30fps-gdi — 液态玻璃背景升级至 ~30 FPS 实时刷新与低占用 GDI 硬件下采样

### 症状

将液态玻璃悬浮条固定（Pin）后，拖动下方软件窗口穿过悬浮条时，背景刷新率仅 ~2-3 FPS，视觉上一卡一卡，且每帧执行全屏 BitBlt、双次 DwmFlush 与 CPU 缩放。

### 根因

1. `StageBackdropRefreshTracker` 初版采用 70ms 轮询 + 130ms 位置稳定防抖 + 220ms 最小抓拍间隔，拖动过程中被节流至 ~3 FPS。
2. `capture_stage_desktop_backdrop` 每帧重复 `SetWindowDisplayAffinity` + 2x `DwmFlush()`（约 33ms）并抓取全屏原始像素再做 CPU `image::resize` 与高质量 JPEG 编码。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：
  - 引入 `BackdropRefreshAction`（`None` / `CaptureLive` / `CaptureSettle`），将 `StageBackdropRefreshTracker` 升级为自适应 `Idle <-> LiveMotion` 双态实时状态机（拖动期间 `LIVE_FRAME_INTERVAL_MS = 28` 配合 `33ms` 帧步进实现稳定 ~30 FPS，停止后自动切回单次高清晰 `CaptureSettle` 与 48ms 轻量空转）。
  - 新增 `ReusableDibSurface` 与 `FastBackdropCapturer`：复用常驻 32-bit top-down `CreateDIBSection`、`rgb_buf` 与 `jpeg_buf`（热路径零堆分配），拖动帧直接通过 GDI 硬件 `StretchBlt(COLORONCOLOR)` 下采样至 <=480px 宽 + quality 58（单帧约 6-8KB），停止收尾帧用 `HALFTONE` 960px + quality 74。
  - 新增 `compute_roi_pixel_bounds` 与 6-bit 量化 FNV-1a 像素差分：仅对悬浮条 `STAGE_HIT_RECTS` 外扩 24 DIP 的 ROI 区域做像素变化检测，未命中悬浮条背后像素变化时直接跳过 RGB 转换、JPEG 编码与 WebView2 注入。
  - 新增 `acquire_temporary_capture_exclusion`：在 `LiveMotion` 连续拖动期间仅首帧申请一次 `WDA_EXCLUDEFROMCAPTURE` 守卫（后续拖动帧 0 次 `DwmFlush`），停止/隐藏/进入拾取遮罩或拖动悬浮条时立即释放恢复 `WDA_NONE`。
  - 节流 `sample_desktop_background_signature` 的 `GetWindowTextW` 与 Z 序遍历至每 3 帧或前台窗句柄变更时执行，静止空转 CPU 趋近 0%。
  - 新增并更新单测：`stage_backdrop_refresh_tracker_streams_30fps_during_drag_and_settles_to_idle`、`compute_roi_pixel_bounds_maps_bar_union_into_downscaled_surface`。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `apps/desktop/src-tauri/src/window.rs` 中 `ReusableDibSurface`、`FastBackdropCapturer`、`BackdropRefreshAction`、`compute_roi_pixel_bounds` 与 `acquire_temporary_capture_exclusion`，恢复 `StageBackdropRefreshTracker` 初版布尔节流与 `capture_stage_desktop_backdrop` 调用即可。

---

## v0.12.9+liquid-backdrop-live-refresh — 修复液态玻璃静止/固定时切换前台窗口背景不刷新

### 症状

液态玻璃皮肤在拖动悬浮条时折射透明效果实时更新，但当悬浮条静止或固定（Pin）后，将其他软件切到前台、切换标签页或调整后台窗口时，悬浮条背板仍停留在上一个软件的旧截图背景。

### 根因

`DesktopBarApp.tsx` 仅在展开、切换皮肤与开始拖拽时调用 `bar_capture_desktop_backdrop` 刷新 `--atp-backdrop-url`；悬浮条静止/固定期间后端未监听外部前台窗口与 Z 序变化，导致 `--atp-backdrop-url` 长期停留为旧桌面快照。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增纯状态机 `StageBackdropRefreshTracker`（解耦 Win32 FFI 并配单测）、`DesktopBackgroundSignature`、`set_stage_backdrop_active`、`push_stage_backdrop_to_webview` 与独立低占用后台线程 `start_stage_backdrop_refresher`（监听前台窗口切换、悬浮条正后方 Z 序顶层窗口变化、前台窗移动/缩放、窗口标题/标签页切换与外部点击释放；切窗/缩放时安排 90ms 快速刷新 + 340ms 动画收尾补拍；零前端改动直接按 `data-atp-has-backdrop="1"` 安全刷新 CSS 变量；拾取遮罩激活或拖拽中自动暂停）。
- `apps/desktop/src-tauri/src/lib.rs`：`bar_capture_desktop_backdrop` 成功后激活 `set_stage_backdrop_active(true)`，`bar_set_visibility_state(visible=false)` 时立即关闭（隐藏态 0 占用）。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `window.rs` 与 `lib.rs` 改动（零前端/ACL/Crate 变更），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+office-drag-multiselect — 修复 Excel/WPS 表格与 PPT/WPS 演示拖选框选误判背景失效

### 症状

1. Excel / WPS 表格中单个点选单元格正常，但左键蓝线拖选多个单元格时被判定为背景（`蓝线范围内未检测到前景元素（已自动排除背景）`），无法框选多格区域。
2. PowerPoint / WPS 演示中单个点选图形正常，但左键蓝线框选或套索多个幻灯片图形时同样判定为背景、无法一次选多个图形。

### 根因

1. `broker.rs::execute_ps51_local` 一律以 `-EncodedCommand` 传参；`pick_excel_range_com` 拼入 `EXCEL_RECT_SOLVER_PS` 与 SafeArray 批量读取逻辑后，UTF-16LE + Base64 编码长度突破 Windows `CreateProcessW` 32,767 字符命令行上限（`os error 206`），导致 `powershell.exe` 启动直接失败并回退到 `blue_selection.rs` UIA 空白采样。
2. `pick/office_flow.rs::try_execute_office_drag_pick` 中 `OfficeAppKind::PowerPoint` 分支误以为影响右键红线涂鸦而无条件返回 `false`（实际红线涂鸦走独立 `execute_red_screenshot_pick`），导致左键蓝线拖选落入无 PPT 图形节点的 UIA 空白采样；此外 `try_execute_office_drag_pick` 仅以首尾两点构造 `bbox`，未适配自由套索（Lasso）全轨迹包围盒。

### 改动位置

- `apps/desktop/src-tauri/src/broker.rs`：新增 `PS51_ENCODED_CMD_MAX_CHARS`（`20_000`）、`should_use_temp_ps1_file`、`TempPs1Guard` 与 `write_temp_ps1_utf8_bom`；`execute_ps51_local` 对超长脚本透明切换至带 UTF-8 BOM 的 RAII 临时 `.ps1` 文件执行并在退出/超时后自动删除；补充大脚本 UTF-8/中文执行与阈值单元测试。
- `apps/desktop/src-tauri/src/pick/adapters/office.rs`：新增 `PptDragShapeItem`、`PptMultiPickResult`（兼容 PS 5.1 单对象/数组反序列化 `deserialize_ppt_shape_vec`）、纯逻辑 `filter_ppt_shapes_for_drag`（支持 Box/Lasso 几何判定、整页纯背景图形排除、去重与阅读序排序）与 `pick_ppt_elements_in_rect_com`（`RangeFromPoint` 活点校准 + 幻灯片边界窗口贴合兜底 + 原生 `Range().Select()` / `Select(-1)/Select(0)` 多选）；加固 `pick_excel_range_com` 起终点贴边退化时的内插回退；新增单测。
- `apps/desktop/src-tauri/src/pick/office_flow.rs`：`try_execute_office_drag_pick` 改用全轨迹 `full_bbox` 与 `classify_blue_gesture`；补齐 `OfficeAppKind::PowerPoint` 左键蓝线 Box/Lasso 单图形与多图形（`kind=office_ppt_group` + `itemRects` 逐项高亮）提交链路，右键红线涂鸦零改动；Excel 套索（Lasso）自动覆盖全轨迹外接框。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `broker.rs`、`pick/adapters/office.rs`、`pick/office_flow.rs` 三处改动（零前端/ACL/Crate 变更，所有既有单测与 JSON Schema 100% 向后兼容），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+pick-engine-remediation-v1 — 拾取引擎自审缺陷全量收口（P0 扫描风暴 / 空 RuntimeId / Tap OCR 护栏 / 冷启动自愈 / 双窗口全链路统一）

### 症状

1. `rescue_out_of_flow_popup_light` 对 `CT_PANE | CT_LIST` 执行 `TreeScope_Descendants`，在巨型 Chromium/Electron/WPS 树上易触发跨进程全树枚举风暴；`HOVER_TRANSACTION_TIMEOUT_MS` 漂移至 `250ms` 未与 `ADR-012` R6（`150ms`）对齐。
2. 无 `runtime_id`（`[]`）的 UIA Provider 在 `find_target_light` / `drill_deepest_light` 中因 `[] != [] == false` 被误判为未下钻；轻量下钻误拿空 `pattern_flags` 调用 `is_transparent_wrapper`；每次 Hover 都无条件执行 `EnumChildWindows`。
3. Tap 同步 OCR 无包围盒尺寸上限，点中无名大容器易引发长耗时 OCR 与文本污染；Tap 漏掉了直接 `CT_TEXT` 子节点 `Name` 回读且 `collect_deep_adapter_outputs` 跑在语义补全之前；`ENRICH_CACHE` 无 TTL 且 `x / 4` 在负坐标存在零附近碰撞。
4. 磁盘历史遗留的 `auto_wake_omniparser: true` 在冷启动前 2 次 Hover 仍可能抢先劫持原生应用；`picked_hitmap` Tap 漏接双窗口归属、`scout.rs` 漏接 `allow_self_pick()`、弹窗类名存在两套重复实现；`hitmap` 窄竖条规则可能误杀 `28×64` 合法竖按钮；`office_flow` 拖拽含 `end` 点可能误触发画布选区；`dsb-uia-hover` 残留 STA 兜底。

### 根因

1. `uia_fast.rs::build_popup_condition` 将高频容器角色放入 `TreeScope_Descendants`；多处直接比较 `runtime_id` 切片而未处理空切片退化；`read_light_snapshot` 与 `read_cached_snapshot` 存在 9 字段重复读取。
2. `enricher.rs` 缺少 OCR 尺寸护栏与缓存 TTL；`pick/mod.rs::execute_tap_pick` 中 `resolve_owner_document_window` 滞后于 `picked_hitmap` 返回且语义补全滞后于深度适配器调用。
3. `scout.rs::UIA_HEALTHY_HITS` 为纯内存计数器，未在冷启动前探活也未反向清理磁盘脏 `auto_wake_omniparser`。

### 改动位置

- `apps/desktop/src-tauri/src/pick/uia_fast.rs`：`HOVER_TRANSACTION_TIMEOUT_MS`/`HOVER_CONNECTION_TIMEOUT_MS` 回归 `150ms`；`build_popup_condition` 仅保留 `[CT_MENU, CT_WINDOW, CT_TOOL_TIP]`；`rescue_out_of_flow_popup_light` 改为浅层 `TreeScope_Children` 优先 + 精简 `TreeScope_Descendants` 兜底；抽取 `read_light_snapshot` 为 `read_cached_snapshot` 公共基础；新增 `snapshots_same_element`、`collect_window_tree_pids_cached`（2s TTL 按需调用）、`build_text_condition` 及 Tap 直接 `CT_TEXT` 子节点 1-RPC 回读；`drill_deepest_light` 改用 `is_light_transparent_wrapper`。
- `apps/desktop/src-tauri/src/pick/uia_logic.rs`：新增 `is_same_uia_element`、`is_light_transparent_wrapper` 与单测；`is_desktop_top_window` 统一复用 `uia_fast::CT_*` 常量。
- `apps/desktop/src-tauri/src/pick/enricher.rs`：新增 `is_ocr_eligible_control_rect`（`w<=480, h<=160, area<=60000`）、`resolve_tap_label_non_empty`；`rect_cache_key` 改 `div_euclid(4)` 并为 `ENRICH_CACHE` 增加 12s TTL。
- `apps/desktop/src-tauri/src/pick/mod.rs` & `pick/adapters/solidworks.rs`：抽出共享 `is_popup_window_class` 统一弹窗判定；`resolve_owner_document_window` 支持跨进程可见宿主窗并上提至 `picked_hitmap` 分支之前；Tap 无名 UIA 语义补全上移至 `collect_deep_adapter_outputs` 之前并向 `scout::record_uia_native_hit` 上报。
- `apps/desktop/src-tauri/src/pick/scout.rs` & `pick/profile.rs`：`scout.rs` 尊重 `allow_self_pick()`；新增 `profile::clear_auto_wake_omniparser` 在 UIA 健康达标后自愈磁盘脏标记；冷启动 `scheme_b_auto_wake` 前执行 1 次快速 UIA 探活拦截误唤醒。
- `apps/desktop/src-tauri/src/pick/hitmap.rs`、`pick/office_flow.rs`、`lib.rs`：窄竖条残片规则收敛为 `w <= 36 && h >= 72 && h*10 > w*25`；Office 拖拽探测收敛为 `[start, center]`；`dsb-uia-hover` 线程移除 STA `UIAutomation::new()` 兜底保持纯 MTA。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

直接回退上述 Rust 文件改动（零前端/ACL/Crate 变更，所有公开结构体与 JSON Schema 100% 向后兼容），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+pick-engine-unified-v2 — 拾取引擎通用架构级重构（Hover/Tap 统一 2-Phase 1-RPC 引擎、HitMap 抗污染、同步语义补全与双窗口归属）

### 症状

1. 跨应用普遍出现“鼠标悬停按钮不出蓝框、点击后却准确出蓝框”（ATP 自身、Edge、资源管理器、WPS 均复现）。
2. 浮层/下拉菜单/内嵌 `role="dialog"` 悬停失明或被底层窗口穿透抢占。
3. Edge/资源管理器部分区域落入 `ui_hitmap` 把 `20×83`/`26×83`/`33×83` 窄条误标为 `Button`；`bar.log` 频繁对 `msedge.exe`/`wps.exe` 触发 `[SCOUT-SCHEME-B] learned auto_wake_omniparser`；WPS Excel 蓝框选区跌回 `hitmap` 吐出 18/62 个 `Button`。
4. `ui_hitmap` 胶囊永久卡在 `按钮 · 识别中…`；WPS `KToolButton`/`KMenuButton`/`KPromeTab` 等无名控件退化为裸 `nth:N`。
5. 命中 `Qt5QWindowPopupSaveBits` / `191×502` 瞬态下拉弹窗时，窗口归属错乱且 `win_rel` 出现负数。

### 根因

1. **Hover/Tap 双轨割裂**：`is_effectively_offscreen` 仅豁免 7 个 exe + 4 个 role 且 Hover 拦截/Tap 放行；Hover 150ms 超时下每节点串行拉 29 属性极易超时熔断；Hover 硬拒 `own_pid` 无视 `allow_self_pick()`；`dsb-uia-hover` 线程先调旧版 STA `UIAutomation::new()` 导致 `RPC_E_CHANGED_MODE`。
2. **归属与下钻模型不全**：`matches_target` 仅靠矩形包含未校验 `EnumChildWindows` PID 集合与 HWND 树归属；`is_top_window` 将内嵌 `dialog` 误判桌面顶层窗口；缺少 1-RPC 批量下钻、有界回溯与越界浮层补救。
3. **级联视觉污染**：Hover 失明触发 `SCOUT-SCHEME-B` 无视 UIA 健康度永久开启 `auto_wake_omniparser`，无几何过滤的视觉框污染 `HitMap` 与蓝框选区。
4. **异步补全断链与类名缺失**：`patch_capsule_in_bar` 未推送 Bar WebView；`SelectorSegment` 未利用稳定控件类名。
5. **双窗口角色混淆**：`resolve_root_window_at` 将瞬态弹窗 `GA_ROOT` 直接当成主文档归属窗口。

### 改动位置

- **Phase 1**：`apps/desktop/src-tauri/src/lib.rs`（`dsb-uia-hover` MTA 优先初始化）；`pick/uia_logic.rs`（几何优先 `is_effectively_offscreen`、`element_belongs_to_target`、`is_desktop_top_window`、`should_drill_from_direct_hit`、`rank_drill_candidates`、`pick_best_out_of_flow_popup`）；`pick/uia_fast.rs`（2-Phase `DRILL_LIGHT_PROPERTIES` + 1-RPC `FindAllBuildCache(TreeScope_Children)` + 有界回溯 + 1-RPC 越界浮层补救 + `hydrate_winner` + `warmup_thread_local_session`）；`pick/mod.rs`（Hover 遵守 `allow_self_pick()`）。
- **Phase 2**：`pick/hitmap.rs`（`is_plausible_visual_control_rect` 读写双向拦截窄条与巨型背景）；`pick/scout.rs` + `pick/mod.rs`（`record_uia_native_hit`、`should_learn_scheme_b_auto_wake`）；`pick/office_flow.rs` + `pick/blue_selection.rs`（Office 画布中心/终点兜底与禁止 OmniParser 污染画布选区）。
- **Phase 3**：`pick/enricher.rs` + `pick/mod.rs`（`resolve_tap_label_cascade` + Tap 同步 Windows OCR 补全，根除 `按钮 · 识别中…` 并补全无名 UIA 控件）；`pick/grounding.rs`（`SelectorSegment.class_name` + `select_stable_class_token`）。
- **Phase 4**：`pick/mod.rs`（`is_transient_popup_window` + `resolve_owner_document_window` 实现 `hit_root_hwnd` 与 `owner_root_hwnd` 分离）；`docs/ADR.md`（`ADR-013`）与 `docs/FIX_HISTORY.md`。

### 回滚方法

以 `Anything-To-Prompt-0.12.9` 为基线仅保留 Stage 1–4 补丁即可回退本次改动（本次零改动前端 UI、`bar-ui.html`、`Cargo.toml` 与 `capabilities/`）。

---

## v0.12.9+pick-engine-stage1-4 — 拾取识别引擎 4 阶段升级（原生 UIA6 批量缓存、交互提升、Chromium 唤醒/MSAA/Selector 与 UIA+视觉融合）

### 症状

1. 悬停/点选单次触发 15–25 次跨进程 UIA RPC 且无事务超时恢复，在卡顿或复杂桌面窗口上易延迟波动；无名 Qt/WPS 按钮常丢失名称与默认动作。
2. Electron/浏览器深层匿名包装层截断下钻、`<button><span>` 仅命中内层文本、半出屏/浏览器 `IsOffscreen` 误报、无名手型自绘控件判为背景、UWP `CoreWindow` 停在顶层壳窗口。
3. 未激活无障碍树的 Chromium/Electron 窗口首次拾取仅得整页 `Document`；MSAA 缺少屏外状态过滤与 `default_action`/快捷键保真；`computer_use_grounding` 缺少跨会话 Chained Selector；高 DPI 下 HitMap 重复框堆积且蓝框选区未做 UIA-first 视觉补盲。

### 根因

1. 旧 `pick/` 依赖 `uiautomation` 逐属性发起 RPC 且无 `IUIAutomation6` `TransactionTimeout` / `ConnectionRecoveryBehavior` 与 `RuntimeId` 防循环保护。
2. 下钻仅按物理深度 16 层计数，未区分匿名包装层，缺少交互父级提升、视口裁剪与 0ms 光标/NCHITTEST 信号融合。
3. 缺少 Chromium `WM_GETOBJECT` 节流唤醒、MSAA `get_accState` 过滤、动态 ID 过滤的 Chained Selector，以及基于 IoU 的 UIA+视觉去重补盲融合层。

### 改动位置

- **Stage 1**：新增 `apps/desktop/src-tauri/src/pick/uia_fast.rs`（`FastUiaSession`、`UiaBudget`、`FastUiaOutcome`、`RuntimeIdCycleGuard`、`is_uia_forbidden_for_pid`）；扩展 `pick/mod.rs`（`UiaElementInfo`）、`pick/grounding.rs`（`UiaAffordance`）、`pick/probe.rs`（`probe_uia_with_watchdog`）。
- **Stage 2**：新增 `apps/desktop/src-tauri/src/pick/uia_logic.rs`（`DrillBudget`、`is_transparent_wrapper`、`evaluate_interactive_promotion`、`clip_element_rect`、`is_effectively_offscreen`、`classify_hover_target_with_signals`）；`uia_fast.rs` 补齐 `query_cursor_interactivity` 与 UWP `walk_root_by_pid`。
- **Stage 3**：`uia_fast.rs` 新增 Chromium `WM_GETOBJECT` 80ms 冷却唤醒；`pick/probe.rs` 与 `pick/hitmap.rs` 补齐 MSAA `state_flags` 过滤与 `default_action`/`shortcut`（同步 `brush_scan.rs`、`win32_controls.rs`、`hover_diff.rs`、`scout.rs`）；`pick/grounding.rs` 新增 `build_chained_selector` 与 `is_likely_dynamic_id`。
- **Stage 4**：新增 `apps/desktop/src-tauri/src/pick/fusion.rs`（`rect_iou`、`rect_containment_ratio`、`nms_visual_candidates`、`fuse_uia_and_visual_candidates`、`sort_reading_order_and_assign_som_ids`）；接入 `pick/hitmap.rs` 与 `pick/blue_selection.rs`；同步更新 `docs/ADR.md`（`ADR-012`）、`docs/CODEBASE_INDEX.md` 与 `docs/FIX_HISTORY.md`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/pick/ docs/ADR.md docs/CODEBASE_INDEX.md docs/FIX_HISTORY.md
rm -f apps/desktop/src-tauri/src/pick/uia_fast.rs apps/desktop/src-tauri/src/pick/uia_logic.rs apps/desktop/src-tauri/src/pick/fusion.rs
```

---

## v0.12.9++++++++++ — 修复 Tauri ACL 遗漏导致删除/归档未下发宿主、Antigravity IPv6 2s 延迟及 `[AG-WATCH]` 竞争回写

### 症状

1. 在 ATP 中点击删除/归档对话时条目立即消失，但随即又从 Antigravity 同步回来，宿主侧对话并未真正删除或归档。

### 根因

1. **主因（Tauri v2 ACL 静默拦截）**：`harness_dispose_session` 仅加入 `lib.rs` `tauri::generate_handler![]`，却漏登在 `apps/desktop/src-tauri/build.rs`（`AppManifest::commands`）与 `capabilities/local.json`、`capabilities/remote.json`，导致前端 `invoke("harness_dispose_session")` 被 Tauri ACL 拒绝而从未进入 Rust 执行宿主删除，`setLiveCatalog` 乐观移除后被下一次 `[AG-WATCH]` 刷回。
2. **次因（IPv6 回退延迟 & watcher 竞争）**：`ANTIGRAVITY_LS_ADDRESS` 为 `localhost:<port>`，`ureq` 在 Windows 上先连 `[::1]` 超时约 2.02s 才回退 IPv4；且删除/归档与 SQLite 落盘期间 `[AG-WATCH]` 若触发 `refreshActiveHarness` 会把旧快照重写回 `liveCatalog`。另外 `DesktopBarApp.tsx` 在 `setLiveCatalog` updater 内异步写入 `nextRemainingSid` 给 `setSelection`，并发批处理下可能导致删除选中对话后不切换高亮。

### 改动位置

- **Tauri 命令与权限同步**：`apps/desktop/src-tauri/build.rs`（`AppManifest::commands` 加入 `harness_dispose_session`）、`capabilities/local.json` 与 `capabilities/remote.json`（加入 `allow-harness-dispose-session`）、`lib.rs`（`harness_dispose_session` 增加 `[HARNESS-DISPOSE]` 日志及单测 `all_tauri_commands_registered_in_build_manifest_and_local_capability`）。
- **Antigravity Connect-JSON 加速与空响应兼容**：`apps/desktop/src-tauri/src/harness_sync.rs`（`normalize_antigravity_ls_base` 将 `localhost:` 规范化为 `127.0.0.1:`，兼容 HTTP 200 空体响应并新增单测）。
- **前端删除隔离 TTL 与回滚**：`apps/desktop/ui/src/commandMatrix.ts`（`disposedSessionKey`、`filterDisposedSessionsFromCatalog`）、`DesktopBarApp.tsx`（`disposedSessions` 4.5s TTL、`liveCatalogRef` 同步计算 `nextRemainingSid`、失败恢复原条目、成功后等待 180ms 再 `refreshActiveHarness`）、`harnessSyncPolicy.test.ts`、`apps/desktop/src/bar-ui.html`、`docs/ADR.md`、`docs/CODEBASE_INDEX.md`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/build.rs apps/desktop/src-tauri/capabilities/local.json apps/desktop/src-tauri/capabilities/remote.json apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness_sync.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/DesktopBarApp.tsx apps/desktop/ui/src/harnessSyncPolicy.test.ts apps/desktop/src/bar-ui.html docs/ADR.md docs/CODEBASE_INDEX.md docs/FIX_HISTORY.md
```

---

## v0.12.9+++++++++ — 修复 Antigravity 空对话堆积与隐身问题，落地全 Harness 对话归档/删除及草稿延迟创建

### 症状

1. 在 ATP 中点击 `+ 新建对话` 创建 1 个新对话，切换到 Antigravity 桌面端却看到大量（8 个）`Untitled Conversation`：ATP 列表只显示 1 个而桌面端显示 8 个；且未发消息前就已在宿主建好空会话。
2. 对话列表缺少单行退场操作（按 Harness 能力执行归档或删除；未发送消息的新对话只能直接删除取消）。

### 根因

1. `harness/catalog.rs` 查询 `conversation_summaries` 时按 `last_modified_time DESC LIMIT 120`，零步数空对话时间为 `'0001-01-01'` 全部跌出 `LIMIT 120` 被 ATP 隐藏，导致历史 7 个与新增 1 个空白对话全堆在 AGY 里却不显示于 ATP；且 `DesktopBarApp.tsx` 点击 `+ 新建对话` 确认名称后就预调 `harness_create_session`。
2. 缺少按 Harness 能力的会话退场链路（DSH `workspace/archiveSession`、Antigravity `DeleteConversation`/`UpdateConversation`、Codex `thread/archive`、Claude Code `.jsonl` 删除）及前端行级操作按钮。

### 改动位置

- **AGY 空对话全同步与草稿延迟创建**：`apps/desktop/src-tauri/src/harness/mod.rs`（`ExternalConversation.empty`）、`harness/catalog.rs`（纳入 `step_count` 与 `'0001-01-01%'` 前列排序、`brain` 目录 mtime 回退、`delete_claude_code_session`）、`DesktopBarApp.tsx`（`commitNewSessionWithTitle` 保留本地 `__new__` 草稿，首条消息发送时再建宿主会话）及 `commandMatrix.ts`。
- **全 Harness 归档/删除与 DSH 命名修正**：`harness/dsh_api.rs`（`create_dsh_session` 改在建后调用 `session/rename`，新增 `archive_dsh_session`）、`harness_sync.rs`（`delete_conversation` / `archive_conversation` Connect-JSON 接口）、`harness/executors.rs`（`archive_codex_thread_via_app_server`）、`lib.rs`（`harness_dispose_session`）、`tauriBridge.ts`、`harnessSyncPolicy.ts`（`getSessionDisposePolicy`）、`components/SixColumnPanel.tsx` 与 `FourSchemes.tsx`。
- **测试与活文档**：`harnessSyncPolicy.test.ts`、`docs/HARNESS_SYNC_MATRIX.md`、`docs/ADR.md`（`ADR-011`）、`apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/acp.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness_sync.rs apps/desktop/src-tauri/src/harness/mod.rs apps/desktop/src-tauri/src/harness/catalog.rs apps/desktop/src-tauri/src/harness/dsh_api.rs apps/desktop/src-tauri/src/harness/executors.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/tauriBridge.ts apps/desktop/ui/src/harnessSyncPolicy.ts apps/desktop/ui/src/harnessSyncPolicy.test.ts apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/DesktopBarApp.tsx docs/HARNESS_SYNC_MATRIX.md docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9++++++++ — 修复新增工作区弹窗被悬浮条压底，并实现新建对话即时列表条目与内联自定义命名

### 症状

1. 点击「添加工作区」弹出的 Windows 原生「选择或新建工作区文件夹」（`#32770`）对话框被常驻置顶（`HWND_TOPMOST`）的 ATP 悬浮条压在下方，右下角「选择文件夹 / 取消」按钮被遮挡无法点击。
2. 点击「+ 新建对话」时对话列（第 3 列）不会立即显示新建条目，无法在菜单中直接输入自定义对话名。

### 根因

1. `NativeModalGuard` 仅在 `hook_shared` 中拦截外部点击收起，未在弹出 `IFileOpenDialog::Show(None)` 前降低 `bar`/`overlay` 的 `HWND_TOPMOST` 层级，且 `WM_WINDOWPOSCHANGING` 与热区轮询仍保持全舞台置顶及捕获状态。
2. `DesktopBarApp.tsx` 与 `SixColumnPanel.tsx` 将新对话仅存为隐式状态 `selection.session = "__new__"`，且后台 `harness_create_session` / `harness_send_message` 未接收前端自定义 `title`。

### 改动位置

- **原生弹窗置顶回避**：`apps/desktop/src-tauri/src/window.rs`（`NATIVE_MODAL_SUPPRESS_TOPMOST`、`lower_bar_for_native_modal`、`WM_WINDOWPOSCHANGING` 与热区/置顶函数守卫）及 `apps/desktop/src-tauri/src/lib.rs`（`NativeModalGuard::acquire`/`Drop`）。
- **新对话自定义命名透传**：`apps/desktop/src-tauri/src/lib.rs`（`harness_create_session`、`HarnessSendPayload.session_title`）、`harness/dsh_api.rs`（`create_dsh_session` 支持 `title`）、`broker.rs`、`harness/transcript.rs`、`harness/executors.rs`、`apps/desktop/ui/src/tauriBridge.ts`。
- **即时条目与内联编辑 UI**：`apps/desktop/ui/src/commandMatrix.ts`（`mergePendingSessionsIntoCatalog`、`normalizeNewSessionTitle`、`upsertOptimisticWorkspace`）、`components/SixColumnPanel.tsx`、`components/FourSchemes.tsx`、`DesktopBarApp.tsx` 及 `harnessSyncPolicy.test.ts`；同步更新 `docs/ADR.md`（新增 `ADR-010`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/window.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/broker.rs apps/desktop/src-tauri/src/harness/dsh_api.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/src-tauri/src/harness/executors.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/tauriBridge.ts apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/DesktopBarApp.tsx apps/desktop/ui/src/harnessSyncPolicy.test.ts docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9+++++++ — 收紧三段把手接近唤出感应区并重构为 16px 扁平极简风

### 症状

顶部接近唤出的三段式把手（切换横竖版 / 拖拽停靠 / 一键回中）触发感应范围过宽过高（`[-42px, +28px]`、横向半宽最大 `160px`），容易在输入区上半部或远离顶部边缘时误唤出；且把手本体高度偏厚（`28px` / `h-7` + `36px` 外框），视觉体量过大。

### 根因

`dockStateLogic.ts` 中 `isPointerInTopHandleProximity` 纵向与横向阈值偏宽松，且 `DockMotionShell.tsx` 中 `drag-handle-strip`（`-top-9 h-9`）与 `drag-handle-bar`（`h-7`）使用了常规工具条高度与 `16px` 图标尺寸。

### 改动位置

- `apps/desktop/ui/src/dockStateLogic.ts`（`isPointerInTopHandleProximity`）：将横向半宽收紧至 `min(max(72, winW * 0.14), 88)`，纵向感应带收紧至 `[winRect.top - 22, winRect.top + 8]`，避免误触输入正文与过远区域。
- `apps/desktop/ui/src/dockStateLogic.test.ts`：同步收紧边界断言并验证 `±88px` 外及 `top + 14` / `top - 28` 处保持隐藏。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`：
  - 外层热区 `drag-handle-strip` 压扁为 `-top-[22px] h-[22px] w-[min(148px,70%)] pb-[3px]`，`edge === "top"` 顶部安全留白收紧至 `max(gap, 28)`；
  - 把手本体 `drag-handle-bar` 重构为 `16px`（`h-4`）扁平极简玻璃胶囊，保留三区清晰功能视觉区分：左侧 `PanelRight`/`PanelBottom`（`11px`）切换横竖版、中段独立细条胶囊抓手（悬停/拖拽/贴边预览切换 `12px` 方向图标）、右侧 `LocateFixed`（`11px`，偏离中心高亮）一键回中；同步更新 `docs/ADR.md`（`ADR-008`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/ui/src/dockStateLogic.ts apps/desktop/ui/src/dockStateLogic.test.ts apps/desktop/ui/src/components/DockMotionShell.tsx docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9++++++ — 大幅降低闲置内存占用（惰性索引 + WebView2 共享环境）并统一四大 Harness 六列同步矩阵与列头紧凑徽标

### 症状

1. **进程总内存过高（实测基准合计 ~1.51 GB，单主进程 `anything-to-prompt.exe` ~599 MB WS / ~615 MB Private）**：即使未触发全盘搜索且悬浮条处于轻度使用状态，Rust 主进程仍长期占用近 600 MB，并并发挂着两套 `msedgewebview2.exe` 进程树（`strip-*` 与 `overlay-*` 共 ~884 MB）。
2. **Antigravity 与 Codex 在 ATP 六列设置里的禁用/提示体验不统一，且缺少 4 家 Harness 六列同步权威文档**。

### 根因

1. **`lib.rs` 启动期无条件全盘 NTFS 扫描 + 双 WebView2 `data_directory`**：`setup` 立刻调用 `search_engine_for_setup.spawn_background_indexer()`（构建 186,326 条多字符串 `SearchEntry` 与 MFT `dirs` 索引），且第三代 UI 当前未使用该索引；`overlay`（无 `localStorage` 需求）单独分配 `overlay-{tier}` 目录导致 WebView2 多起一套 Chromium Browser + GPU + Utility 进程树。
2. **`SixColumnPanel.tsx` 同步边界与提示分散、未集中建模**：缺少独立 4×6 矩阵规范与统一策略纯函数。

### 改动位置

- **内存瘦身**
  - `apps/desktop/src-tauri/src/search.rs`：新增 `started: AtomicBool` 与 `ensure_started()`，下调 `MAX_TIER1_ENTRIES=20_000` / `MAX_TOTAL_ENTRIES=100_000` 并 `shrink_to_fit()`，新增单测 `search_engine_starts_lazy_with_zero_entries`。
  - `apps/desktop/src-tauri/src/lib.rs`：移除 `setup` 中的主动全盘索引（改在 `quick_search_query` / `quick_search_refresh` 按需调用 `ensure_started()`）；让 `overlay_win` 复用 `bar_data_dir`（`strip-{tier}`）以消除整套重复 `msedgewebview2.exe` 进程树。
- **4×6 同步权威矩阵与前端统一徽标**
  - 新增 `docs/HARNESS_SYNC_MATRIX.md` 固化 DSH / Antigravity / Codex / Claude Code 六列真实同步规则与一致 UI 约定。
  - 新增 `apps/desktop/ui/src/harnessSyncPolicy.ts` 与 `harnessSyncPolicy.test.ts`（`getColumnSyncPolicy`、`getHarnessFooterSyncHint`），统一 Antigravity 与 Codex 已有会话 `只读` / 新对话 `新对话` / 双向 `双向` 判定。
  - `apps/desktop/ui/src/components/SixColumnPanel.tsx` 与 `harness/transcript.rs`：改用每列标题右侧单行紧凑胶囊徽标（悬停详情 + 禁用态度一致），彻底移除窄列内多行虚线警示框，并对齐 `source_note`。
- **门禁与活文档**：更新 `package.json`、`scripts/verify-completion-gate.mjs`（`G1` 纳入 `HARNESS_SYNC_MATRIX.md`）、`docs/CODEBASE_INDEX.md`、`docs/ADR.md`（新增 `ADR-009`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/search.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/ui/src/components/SixColumnPanel.tsx package.json scripts/verify-completion-gate.mjs
```

- 按需删除 `docs/HARNESS_SYNC_MATRIX.md`、`apps/desktop/ui/src/harnessSyncPolicy.ts`、`apps/desktop/ui/src/harnessSyncPolicy.test.ts` 后重跑 `npm run build && npm run gate`。

---

## v0.12.9+++++ — 修复停靠发送后点别处不收起、三段式把手改为接近显现、打通 Antigravity 桌面 → ATP 实时同步

### 症状

1. **停靠边缘后点击桌面/其他窗口不会收起**：在发送过一条消息并将悬浮条停靠在边缘后，点击外部区域不再触发收起。
2. **三段式顶部把手常驻遮挡画面**：即便鼠标未靠近悬浮条顶部中央，三段把手也一直显示。
3. **Antigravity Desktop 切换模型/权限未能实时同步至 ATP**：Antigravity 主窗口切换为 `Orchestrator Gemini 4 Neon High` 等模型时 ATP 仍显示旧轮次模型 `Gemini 4 Hydrogen`，且之前在设置列误加只读横幅影响观感。

### 根因

1. **`StateEvent::Submitted` 穿透落入旧版隐藏状态机（证据：`bar.log` `02:19:12 [ORCH] Hid active host=antigravity`、`lib.rs:dispatch_state_event`）**：全舞台模式分支未拦截 `StateEvent::Submitted`，穿透执行 `BarStateMachine::apply` 与 `orchestrator::hide_active` 把 `bar_visible` 置为 `false`，导致鼠标钩子不再发出 `OutsideClick`。
2. **三段把手容器无接近态显隐控制（证据：`DockMotionShell.tsx:drag-handle-strip`）**：未判定指针是否靠近顶部中央把手热区。
3. **未解析 `antigravity_state.pbtxt` 的 `MODEL_PLACEHOLDER_M*` 枚举且监听未解耦（证据：`antigravity_state.pbtxt`、`GetAvailableModels`）**：Antigravity Desktop 实时把所选模型写入 `~/.gemini/antigravity/antigravity_state.pbtxt`（`last_selected_agent_model: MODEL_PLACEHOLDER_M537`），此前仅读旧 `transcript.jsonl`；而外部进程 `JetboxWriteState` 受官方限制，且面板加只读框既不美观也无必要。

### 改动位置

- **停靠点别处收起修复**：`lib.rs`（显式拦截 `StateEvent::Submitted` 并 `_ => return`，单测 `full_stage_submitted_does_not_fall_through_to_legacy_hide`）；`DesktopBarApp.tsx:handleDockEdgeChange` 主动重报可见状态。
- **三段式把手接近显现**：`dockStateLogic.ts:isPointerInTopHandleProximity`、`dockStateLogic.test.ts`、`DockMotionShell.tsx:drag-handle-strip`（默认透明隐藏，靠近顶部中央感应区/悬停/拖拽/聚焦时 150ms 显现）。
- **Antigravity Desktop → ATP 实时同步与界面还原**：
  - `harness/transcript.rs`：新增 `map_antigravity_model_placeholder`、`parse_antigravity_state_last_model`、`read_antigravity_desktop_selected_model`，桌面对话优先读取 `antigravity_state.pbtxt` 与 `annotations/<sid>.pbtxt`（并更新 `harness/local_options.rs` 与 `harness/mod.rs` 单测）。
  - `antigravity_watch.rs`：分离 `pending_state`（220ms 立即推送 `Settings`/`Annotations`）与 `pending_catalog`（2000ms WAL 冷却），避免被数据库日志刷屏或阻塞模型切换。
  - `dockStateLogic.ts:matchSessionModelAndEffort` + `dockStateLogic.test.ts`：切换到无独立等级的模型（如 `Orchestrator`）时清空旧思考等级。
  - `SixColumnPanel.tsx` / `FourSchemes.tsx` / `DesktopBarApp.tsx`：移除 Antigravity 只读警示框并恢复干净可点布局。
- **活文档**：同步更新 `docs/ADR.md`（修正 `ADR-004`、新增 `ADR-008`）、`docs/CODEBASE_INDEX.md` 与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/antigravity_watch.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/src-tauri/src/harness/local_options.rs apps/desktop/src-tauri/src/harness/mod.rs apps/desktop/ui/src/dockStateLogic.ts apps/desktop/ui/src/dockStateLogic.test.ts apps/desktop/ui/src/components/DockMotionShell.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/DesktopBarApp.tsx
```

- 回滚上述改动后执行 `npm run build && npm run gate` 重建并验证 `bar-ui.html` 与全部单测。

---

## v0.12.9++++ — 修复液态玻璃拖拽把手自捕获折射畸变、移除远端/沙盒实现 Antigravity 本机双向同步、补齐 ADR 与完工脚本门禁

### 症状

1. **液态玻璃点击拖拽把手 `⋮⋮` 后折射异常且拖动无法复原**：处于 Scheme B 液态玻璃暗色模式时，点击悬浮条上方居中 `⋮⋮` 拖拽把手瞬间导致背景折射畸变；继续拖动悬浮条折射仍停留在异常画面，仅点击 `◎`（回中）后才连同位置与折射一并恢复。
2. **远端/沙盒冗余路径与 Antigravity 设置未双向同步**：ATP 内残留 Docker/WSL/SSH/remote HTTP 沙盒连接模式与配置弹窗，且 Antigravity 的模型/推理/权限档位、新建工作区与对话尚未在本机完成双向同步。
3. **缺少架构决策记录（ADR）与自动完工门禁**：改动代码后全靠人工记忆更新 `CODEBASE_INDEX.md` / `FIX_HISTORY.md` 与核验单测/单文件包，容易遗漏或产生死链。

### 根因

1. **透明舞台截图未临时排除自身句柄（证据：`window.rs:capture_stage_desktop_backdrop`、`config.rs:hide_from_screen_capture`、`DesktopBarApp.tsx:handleDragStateChange`）**：`hide_from_screen_capture` 默认为 `false` 以兼容 OBS/远程桌面，导致 Bar 窗口处于 `WDA_NONE`。点击 `⋮⋮` 立刻触发 `onDragStateChange(true)` → `setBackdropRefreshTick` → `capture_stage_desktop_backdrop()` 执行全屏 `BitBlt(GetDC(None))`，**把处于当前位置的 Bar 自身玻璃画面直接拍进 `--atp-backdrop-url`** 并在拖拽时沿用；点击「回中」仅重置 `anchorOffset = {x:0, y:0}` 移回原居中区域，凑巧避开了刚拍进底图里原本Bar所在位置的伪影。
2. **远端沙盒分支分散且 Antigravity ID/监听未闭合（证据：`harness/env.rs`、`harness/remote.rs`、`HarnessEnvModal.tsx`）**：存在未对齐的模型/推理别名与缺少 `~/.gemini` 零轮询监听及 Sidecar 会话创建通路。
3. **活文档与验收流程缺少自动化脚本约束**：无统一脚本对活文档章节、索引死链、Git 变更集对应更新要求及前后端构建单测执行硬拦截。

### 改动位置

- **液态玻璃自捕获折射修复**
  - `apps/desktop/src-tauri/src/window.rs`：新增 `needs_temporary_capture_exclusion` 与 RAII `TemporaryExcludeFromCaptureGuard`；在 `capture_stage_desktop_backdrop` 调用 `capture_screen_rect_rgba` 前检测若窗口非 `WDA_EXCLUDEFROMCAPTURE`，则临时置为 `WDA_EXCLUDEFROMCAPTURE` 并执行两次 `DwmFlush()`（失败回退 16ms 休眠），截屏完成后立即 `drop` 恢复原 affinity（既不拍进自身，也不破坏 OBS/远程桌面可见性）；新增 Rust 单测 `temporary_capture_exclusion_only_toggles_when_not_already_excluded`。
  - `apps/desktop/ui/src/DesktopBarApp.tsx`：新增 `lastBackdropCaptureAtRef`，在 `captureDesktopBackdrop()` 触发时记时，并在 `handleDragStateChange(true)` 中加 400ms 节流，避免连续轻点把手频繁重截屏。
- **彻底删除远端/沙盒并打通 Antigravity 本机双向同步**
  - 删除 `apps/desktop/src-tauri/src/harness/env.rs`、`remote.rs`、`apps/desktop/ui/src/components/HarnessEnvModal.tsx` 及对应远端环境权限文件；更新 `config.rs`、`broker.rs`、`build.rs`、`capabilities/local.json`、`tauriBridge.ts`、`FourSchemes.tsx`、`SixColumnPanel.tsx`。
  - 新增 `apps/desktop/src-tauri/src/harness/local_options.rs`、`antigravity_watch.rs`，并更新 `acp.rs`、`harness/{mod,catalog,transcript,executors,dsh_api}.rs`、`codex_watch.rs`、`harness_sync.rs`、`lib.rs`、`DesktopBarApp.tsx`，统一规范 ID、`~/.gemini` `ReadDirectoryChangesW` 零轮询监听（含写回回声抑制）与 `--antigravity-sidecar` 会话创建。
- **ADR 文档与每次完工脚本门禁**
  - 新增 `docs/ADR.md`（记录 `ADR-001` ~ `ADR-007` 关键决策）。
  - 新增 `scripts/verify-completion-gate.mjs`，更新 `package.json`（Windows 兼容 `lint` + 新增 `gate` / `gate:docs`）、`AGENTS.md`、`docs/CODEBASE_INDEX.md` 与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/window.rs apps/desktop/ui/src/DesktopBarApp.tsx
```

- 若仅需回滚本次液态玻璃自捕获守卫，恢复 `window.rs` 中 `capture_stage_desktop_backdrop` 并移除 `lastBackdropCaptureAtRef` 后重跑 `npm run build && npm run gate` 即可。

---

## v0.12.9+++ — 修复透明窗皮肤渲染断层、接线胶囊两级展示、收口 Codex/自拾取边界、清理废弃代码并新增代码索引与产物防漂移校验

### 症状

1. **透明窗皮肤渲染断层**（`docs/BUG_REPORT_v0.12.9_skin_render_gap.md`）：真实透明桌面窗下液态玻璃变成均匀灰块、看不到背景折射；`LiquidGlassSvgDefs.tsx` 把 `url(#atp-lg-N_filter)` 置入 `backdrop-filter` 首位可能导致 WebView2 整链丢弃；终端风浅色近乎纯白底、新拟物派外阴影悬空失去浮雕感。
2. **胶囊分类与悬停详情未接线**（`docs/BUG_REPORT_v0.12.9_handle_and_capsule_not_wired.md`）：`capsuleFormat.ts` 为死代码；`DesktopBarApp.tsx` 丢弃了后端 `pick-captured` 携带的 `category`/`categoryLabel`/`summary`；`PickPillStrip.tsx` 仍截断 `item.title` 且悬停卡片未标 `data-atp-hit="popup"`；`capsuleFormat.test.ts` 未纳入根 `npm run test`。
3. **边界与工程整洁度缺口**：`allow_self_pick` 缺少前端开关；Codex 工作区仍展示必报错的「添加工作区」按钮且对已有 Codex 会话未禁用不可生效的模型/等级/权限项；`apps/desktop/ui/src/` 残留 8 个零引用旧版 v1 原型文件与 `harnesses.ts` 中 300+ 行死 mock；缺少 `bar-ui.html` 与源码一致性校验及代码索引文档。

### 根因

1. WebView2 `backdrop-filter` 仅采样同页 DOM，全屏透明舞台背后为空白，且 `backdrop-filter: url(#...)` 在 Chromium 中支持不稳定。
2. `PickPillStrip.tsx` 与 `DesktopBarApp.tsx` 未接入已写好的 `capsuleFormat.ts` 及后端结构化字段。
3. 历史多轮迭代遗留的原型组件未清理，且缺乏自动化标记/时间戳守卫导致 `bar-ui.html` 多次与源码漂移。

### 改动位置

- **透明窗桌面背景快照 + 安全滤镜链 + 终端/新拟物基底强化**
  - `apps/desktop/src-tauri/src/window.rs`：`DesktopBackdropPayload`、`capture_stage_desktop_backdrop`（基于 `WDA_EXCLUDEFROMCAPTURE` + `captures::capture_screen_rect_rgba` 异步截屏缩放为轻量 JPEG）。
  - `apps/desktop/src-tauri/src/lib.rs`、`build.rs`、`capabilities/local.json`、`capabilities/remote.json`：注册并授权 `bar_capture_desktop_backdrop` 命令。
  - `apps/desktop/ui/src/liquidGlassEngine.ts`、`liquidGlassEngine.test.ts`：`buildBackdropFilterCss` 仅输出标准安全 `backdrop-filter`（移除 `url(#...)`）；新增 `buildRefractionLayerFilterCss` 专供独立背景层 `filter:` 使用。
  - `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`apps/desktop/ui/src/index.css`、`apps/desktop/ui/src/DesktopBarApp.tsx`：在每个玻璃表面 `z-index: -1`（`isolation: isolate` 内）注入 `.liquid-refract-backdrop` / `.liquid-refract-slice`，通过 60fps `rAF` 同步 `-rect.left / -rect.top` 实现拖动时背景实时平移折射；强化 `.terminal-shell-light` / `.neumorph-shell-*` 透明窗基底与内浮雕高光。
- **拾取胶囊两级展示接线**
  - `apps/desktop/ui/src/DesktopBarApp.tsx`：`pick-captured` 保留 `seq`、`category`、`categoryLabel`、`summary`。
  - `apps/desktop/ui/src/components/PickPillStrip.tsx`：接入 `formatCapsulePresentation` 与 `computeHoverCardPosition`，默认仅显示宽敞无省略号的「分类 #N」徽标，悬停弹出带 `data-atp-hit="popup"` 与悬停桥的完整不截断详情卡。
- **Codex UI 边界收口与 `allow_self_pick` 开关**
  - `apps/desktop/ui/src/tauriBridge.ts`、`DesktopBarApp.tsx`、`FourSchemes.tsx`、`SixColumnPanel.tsx`：新增 `allow-self-pick-toggle` 开关持久化到 `app_update_settings`；Codex 下隐藏「添加工作区」改示只读提示，对已有 Codex 会话禁用模型/等级/权限按钮并说明边界。
- **死代码清理、防漂移校验与代码索引**
  - 删除 8 个零引用 v1 文件（`antigravityData.ts`、`AntigravityControls.tsx`、`AntigravityProposals.tsx`、`FloatingBar.tsx`、`VerticalDock.tsx`、`HarnessControls.tsx`、`HarnessIcons.tsx`、`PickAttachments.tsx`）并精简 `harnesses.ts`。
  - 新增 `scripts/verify-ui-bundle.mjs` 与 `docs/CODEBASE_INDEX.md`；更新 `package.json`（纳入 `capsuleFormat.test.ts`、`verify:bundle`、`check`）与 `AGENTS.md`、`apps/desktop/src/bar-ui.html`。

### 回滚方法

- 整批回滚：`git revert <本次提交哈希>`（同时恢复 `apps/desktop/src/bar-ui.html`）。
- 仅关闭桌面背景快照层：移除 `DesktopBarApp.tsx` 中 `captureDesktopBackdrop()` 副作用即可自动回退至 `html[data-atp-desktop="1"]:not([data-atp-has-backdrop="1"])` 兜底样式。

---

## v0.12.9++ — 修复 `bar-ui.html` 未刷新、液态玻璃预览与透明桌面窗光学表现，并新增 2 套皮肤（终端风 / 新拟物派）

### 症状

1. 连续多轮前端修改后，Rust 侧 `include_str!("bar-ui.html")` 打包进 exe 的仍是旧版单文件产物（内含旧 `#atp-liquid-lens` 滤镜，缺失新版 `atp-lg-*` 与 `liquid-vl-wrap`），导致本地 Windows 实测看不到新版液态玻璃。
2. AI Studio 右侧预览默认停留在「停靠动效实测（`dock-motion`）」且悬浮条初始处于底部收起态，展开后底层 IDE 窗卡截断在 `bottom-[66px]` 之上，悬浮条背后仅剩浅色平滑渐变带，肉眼几乎看不出 SVG `feDisplacementMap` 折射。
3. Windows 11 Tauri 全屏透明舞台窗口（`transparent(true)` + `background: transparent`）下，Chromium/WebView2 的 CSS `backdrop-filter: url(#atp-lg-...)` 只能采样同 WebView 内的 DOM 图层，无法穿透读取外部 Windows 桌面窗口像素。
4. 用户新增需求：参考 StyleKit 的 Developer Terminal 与 Neumorphism 两套规范新增皮肤方案 D 与方案 E。

### 根因

1. `compile_applet` 未将 `npm run build` 生成的 `apps/desktop/src/bar-ui.html` 落盘刷新（此前验证 `grep` 结果中 `atp-lg-` 为 0、`atp-liquid-lens` 仍为 1）；必须显式在工作区根目录执行 `npm run build` 并校验产物内的新增标识符。
2. `DockMotionSimulator.tsx` 默认 `useState(false)` 折叠悬浮条，且仿真 IDE 窗口底边距过大未覆盖悬浮条下方。
3. WebView2 透明窗口的 `backdrop-filter` 物理边界限制，在缺少高对比内部光学菲涅耳折光边缘层时，桌面实测会显得过素。

### 改动位置

- `apps/desktop/ui/src/index.css`
  - 为 `.liquid-glass-light` / `.liquid-glass-dark` 增加 `::before` 菲涅耳折光边缘高光与 `html[data-atp-desktop="1"]` 透明舞台光学增强层（同时完整保留 `backdrop-filter: url(#atp-lg-...) blur(6px) ...`）。
  - 新增方案 D（`.terminal-shell-*`、`.terminal-panel-*`、`.terminal-pill-*`、`[data-scheme="terminal"]` 全局纯等宽 `JetBrains Mono`）与方案 E（`.neumorph-shell-*`、`.neumorph-panel-*`、`.neumorph-inset-*`、`.neumorph-pill-*`、`[data-scheme="neumorphism"]` 无边框双阴影凹凸体系）。
- `apps/desktop/ui/src/commandMatrix.ts`、`apps/desktop/ui/src/brandThemes.ts`、`apps/desktop/ui/src/brandThemes.test.ts`
  - 扩展 `SchemeId` 与 `SCHEMES` 至 5 套皮肤（`daylight` / `liquid` / `linear` / `terminal` / `neumorphism`）；在 `getBrandTokens` 新增 `terminal`（`#4AF626` / `#15803D` 荧光绿，零渐变零毛玻璃）与 `neumorphism`（`#E0E5EC` / `#232730` 同色底面 + `#6D5DFC` / `#8B7FFF` Blurple，双阴影无硬边框），并补充 40 组皮肤×品牌×明暗单测。
- `apps/desktop/ui/src/components/FourSchemes.tsx`、`SixColumnPanel.tsx`、`PickPillStrip.tsx`、`HarnessEnvModal.tsx`、`DesktopBarApp.tsx`
  - 全面适配 5 套皮肤的横版条、竖版侧边栏、7 列设置面板（换肤列与估算高度）、拾取胶囊、环境弹窗与桌面持久化白名单（`loadPersistedPrefs` 允许持久化 `terminal` 与 `neumorphism`）。
- `apps/desktop/ui/src/components/DockMotionSimulator.tsx`、`apps/desktop/ui/src/App.tsx`
  - 预览默认展开悬浮条，底层仿真 IDE 延伸至悬浮条背后并放置高对比折射色带条，打开右侧预览即可直观看见液态玻璃折射；同步更新工作台标题与 5 套皮肤视图，并为新拟物派提供同色 `#E0E5EC` / `#232730` 舞台背景。
- `apps/desktop/src/bar-ui.html`、`docs/FONT_LICENSES.md`、`package.json`
  - 显式执行 `npm run build` 重新生成单文件前端产物并校验包含 `atp-lg-`、`liquid-vl-wrap`、`terminal-shell-dark`、`neumorph-shell-light` 且旧 `atp-liquid-lens` 计数为 0。

### 回滚方法

还原上述前端文件、`docs/FONT_LICENSES.md`、`package.json` 及 `apps/desktop/src/bar-ui.html`（删除 `apps/desktop/ui/src/brandThemes.test.ts`），并在根目录执行 `npm run build` 重新覆盖 `apps/desktop/src/bar-ui.html`。

---

## v0.12.9+ — 方案 B 液态玻璃完全按 `xiaofangstudio/liquid-glass-web` 算法与交互重构

### 症状

方案 B 原先使用静态 256×256 线性渐变 SVG 位移图（固定 `scale=11`）叠加 `blur(18px)`，高模糊把折射边缘彻底糊掉，视觉更接近普通毛玻璃而非真实的光学液态玻璃，也缺少按压加厚、椭球体积光、玻璃互照和果冻弹簧物理。

### 根因

- 静态位移贴图与元素真实宽高脱节，且高像素模糊（`18px`）抹平了边缘弯曲折射带；未实现 `xiaofangstudio/liquid-glass-web`（基于 `shuding/liquid-glass` MIT）的内缩圆角矩形 SDF 位移场、`maxScale * 0.5` 归一化、`ResizeObserver` 实时重算以及苹果 WWDC25 风格动效。

### 改动位置

- `apps/desktop/ui/src/liquidGlassEngine.ts` & `apps/desktop/ui/src/liquidGlassEngine.test.ts`（新增）
  - 完整移植纯数学引擎：`smoothStep`、`roundedRectSDF(ix, iy, 0.3, 0.2, 0.62)`、`generateDisplacementMap`（`ref=1.05`、`edge=1.40`、`rad=0.62`、`tint=0.12`、`maxScale *= 0.5` 归一化、大面板自适应分辨率保持 `filterScale` 不变）、`buildBackdropFilterCss`（`blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)`）、`springEase`（`1 - exp(-5t)cos(9t)`）、`computePressStretch`、`computeIlluminationIntensity`、`computeVolumetricLightScale`，并配套 `node:test` 单元测试。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`
  - 升级为响应式 DOM 光学引擎：通过 `MutationObserver` + `ResizeObserver` 自动为每个 `.liquid-glass-*` / `.liquid-panel-*` 合成独立 `filterUnits="userSpaceOnUse"` 的 `<filter>` 与 PNG 位移贴图；接入按压加厚（`strength = 1.3`）、胶囊按压椭球 2.6× 体积光（`emitVolumetricLight`）、玻璃间 `soft-light` 互照（`illuminateNeighbors`）与果冻压扁/定向拉伸/500ms 弹簧回弹；切离方案 B 或开启 `[data-liquid-low-spec="1"]` 时即时解绑并清理滤镜。
- `apps/desktop/ui/src/index.css`、`apps/desktop/ui/src/commandMatrix.ts`、`docs/FONT_LICENSES.md`
  - 切换为清透高对比液态玻璃表层（底部厚度内阴影不压顶边）+ `.liquid-lit-glow` / `.liquid-vl-*` 动效样式 + 低配降级样式；同步更新方案 B 文案与 MIT 授权清单。
- `apps/desktop/src/bar-ui.html`、`package.json`
  - 重新生成单文件前端产物 `bar-ui.html`，并将 `liquidGlassEngine.test.ts` 纳入 `npm test`。

### 回滚方法

还原上述 5 个前端/文档文件及 `apps/desktop/src/bar-ui.html` 到重构前提交，并删除 `apps/desktop/ui/src/liquidGlassEngine.ts` 与 `apps/desktop/ui/src/liquidGlassEngine.test.ts` 即可。

---

## v0.12.9 — 修复 v0.12.8 全部 18 项缺陷与体验需求（停靠/把手/拾取计数与模式/液态玻璃/字体/DSH 与 Codex 同步/二级菜单）

**提交**：标签 `v0.12.9`（对应缺陷与需求报告 [`docs/BUG_REPORT_v0.12.8_sixteen_issues.md`](BUG_REPORT_v0.12.8_sixteen_issues.md)）

### 症状

1. **#1 贴顶停靠把手被切**：贴顶停靠时展开态 `-top-6` 拖动把手超出屏幕顶部被截断，折叠把手紧贴 `y=0` 易与系统贴顶热区冲突。
2. **#2 横版拖至左右不自动切竖版**：横版悬浮条拖至屏幕左/右边无法触发侧边吸附与自动转竖版。
3. **#3 竖版不可上下拉伸**：竖版侧边栏写死高度 `540px`，缺少顶部/底部拉伸把手及高度持久化。
4. **#4 拾取序号跨轮未重置或删减错位**：重复拾取与清空胶囊/发送后，编号未按「仅清空全部或发送后归零、删单项不复用」的单调策略递增。
5. **#5 / #13b 选择模式显隐切换与自拾取**：工具栏拾取按钮无「选择模式下隐藏窗口」开关，长按 Ctrl 拾取时要么挡住背景、要么无法在保持悬浮条可见时直接拾取 ATP 自身 UI。
6. **#6a / #13b 长按 Ctrl 唤出延迟与首次敲击闪烁**：全屏舞台分支 `PenStarted` 仅置位 `pen_active` 未唤出悬浮条；展开态下双击+长按 Ctrl 在第一次抬起即触发 `SingleTapClose` 导致先隐后现闪烁。
7. **#6b 液态玻璃质感不足**：方案 B 仅用纯 CSS 磨砂，缺少 iOS 26 / macOS Tahoe 风格光学边缘折射、Fresnel 镜面扫光与低配降级开关。
8. **#7 顶部拖动把手文字冗余**：把手胶囊显示大段中文提示与「回正中」文字，视觉噪声大。
9. **#8 DSH 工作区列表残留已删项目**：DSH 存活时前端/后端仍合并旧 `custom_workspaces["dsh"]` 且未过滤归档/已删标记。
10. **#9 原生目录选择弹窗触发收起**：点击添加工作区弹出 Win32 文件/目录选择框（`#32770`）时，外部点击或失焦误判导致悬浮条与设置菜单被收起。
11. **#10 Codex 工作区与对话同步缺失**：`.codex-global-state.json` 中已删工作区仍被 CLI SQLite 回退复活；ATP 新建工作区与发送对话未同步写回 `.codex-global-state.json` 且缺少诊断日志。
12. **#11 切换会话模型/思考等级不同步**：DSH 仅读取浅层字段，未兼容 `currentValue/effective/selected/providerId::modelId` 结构及目录匹配。
13. **#12 聚焦输入框或重开条时设置菜单残留**：`panelOpen` 局部存储在 `FourSchemes`，条收起再展开或点击输入框时菜单未自动收起。
14. **#13a 三套皮肤共用字体且含专有系统字体名**：未按三套皮肤区分独立商用开源字体。
15. **#14 竖版二级悬浮菜单易断链**：Level-2 容器 `overflow-hidden` 裁掉了跨缝桥接区，且 `onMouseLeave` 0ms 立刻关闭。
16. **#15 横版拉宽导致位置偏移**：横版拖拉左/右边会同步偏移 `anchorOffset.x`，而非居中对称扩展。
17. **#16 冗余的独立横/竖切换按钮**：横版工具栏、消息抽屉顶栏、竖版顶栏共存在 3 处独立横竖切换按钮，缺少顶部把手双击切换交互。

### 根因

1. **停靠吸附与几何计算（`window.rs`、`DockMotionShell.tsx`、`dockStateLogic.ts`）**：
   - `window.rs:detect_snap_edge_for_cursor_oriented` 与 `dockStateLogic.ts:detectFloatingSnapCandidate` 在左/右检测前加了 `vertical_mode &&` 屏蔽，导致 `apply_dock_edge_inner` 的「横版贴左/右自动转竖版」不变量从未触发（#2）。
   - `DockMotionShell.tsx` 贴顶态仅留 `gap=12px`，而 `-top-6` 把手向上延伸 `24px` 被视口顶边截断（#1）；横版调宽沿用了单边锚定移位逻辑而非居中对称 `startW + 2 * rawDelta`（#15）。
2. **键盘钩子与全舞台拾取生命周期（`hooks.rs`、`lib.rs`、`pick/mod.rs`）**：
   - `lib.rs:dispatch_state_event` 全舞台 `StateEvent::PenStarted` 仅设置 `pen_active=true` 即提前 `return`；`hooks.rs:DoubleCtrlDetector` 展开态首次抬起 `Ctrl` 无延迟即发 `SingleTapClose`（#6a/#13b）。
   - `hooks.rs:should_emit_outside_click` 未感知原生 `#32770` 模态对话框深度（#9）；`pick/mod.rs:resolve_root_window_at` 在 60Hz 穿透切换滞后时未显式放行可见的 `BAR_HWND_RAW`（#13b）。
3. **DSH / Codex 宿主集成（`harness/dsh_api.rs`、`harness/catalog.rs`、`harness/executors.rs`、`lib.rs`）**：
   - `lib.rs` 在 DSH 在线时仍叠加本地 `custom_workspaces`，`dsh_api.rs` 未交叉校验 `workspace/list` 与归档字段，会话状态解析未覆盖嵌套字段（#8/#11）。
   - `catalog.rs` 无法区分「桌面端 `.codex-global-state.json` 存在但列表已删空」与「未安装桌面端」，回退 SQLite 导致已删工作区复活，且未将新增工作区/会话同步写回 `.codex-global-state.json`（#10）。
4. **前端菜单、视觉与交互状态（`SixColumnPanel.tsx`、`FourSchemes.tsx`、`DesktopBarApp.tsx`、`index.css`）**：
   - `SixColumnPanel.tsx` 将 `overflow-hidden` 直接放在 Level-2 定位外框上，裁剪了 `-right-2.5/-left-2.5` 悬浮桥且无关闭防抖（#14）；`FourSchemes.tsx` 局部持有 `panelOpen` 未随 `collapseBar` 或输入聚焦重置（#12）。

### 改动位置

- `apps/desktop/src-tauri/src/config.rs`：`AppConfig` 新增 `vertical_height: i32`（默认 `540`，夹取 `320..=1200`）与 `hide_bar_during_pick: bool`（默认 `false`）。
- `apps/desktop/src-tauri/src/window.rs`：`compute_dock_collapsed_shape_phys` 与 `is_cursor_in_dock_peek_zone`（贴顶 `10dip` 下移避让，#1）；`detect_snap_edge_for_cursor_oriented`（移除 `vertical_mode &&` 屏蔽，保留竖版贴顶/底不转横版，#2）及对应单元测试。
- `apps/desktop/src-tauri/src/hooks.rs`：`CtrlPhase::WaitingSecond.pending_single_close` + `poll_hold` 延迟单次关闭消除双击长按闪烁（#6a/#13b）；`HookSharedConfig::set_bar_hidden_for_pick`、`begin_native_modal`/`end_native_modal`/`is_native_modal_active` 与 `is_foreground_native_file_dialog`（#9/#13b）及单元测试。
- `apps/desktop/src-tauri/src/lib.rs`：`PickCounterState` 严格单调 `last_issued` 与 `capsules_cleared`/`submitted` 归零（#4）；`NativeModalGuard` 保护目录/文件选择弹窗（#9）；全舞台 `PenStarted`/`PenEnded` 完整实现模式 A（隐藏并恢复）与模式 B（保持可见立即唤出，#6a/#13b）；停止合并过时 DSH `custom_workspaces`（#8）；`harness_register_workspace` 同步 Codex（#10）；透传 `hide_bar_during_pick` 与 `vertical_height` 设置项（#3/#5）。
- `apps/desktop/src-tauri/src/pick/mod.rs`、`pick/blue_selection.rs`：`BAR_HWND_RAW` / `set_bar_hwnd` 支持模式 B 拾取 ATP 自身 UI（#13b）；更新 `[DSB-PICK seq=... badge=...]` 标头（#4）。
- `apps/desktop/src-tauri/src/harness/dsh_api.rs`：`is_dsh_item_archived_or_deleted`、`parse_dsh_active_workspaces`、`workspace/list` 交叉校验与 `[DSH-CATALOG-DIAG]` 日志（#8）；扩展 `parse_dsh_session_state_from_projections` 与 `session/state` 兜底及 `[DSH-SESSION-DIAG]` 日志 + 2 个新增单元测试（#11）。
- `apps/desktop/src-tauri/src/harness/catalog.rs`、`harness/executors.rs`：`has_desktop_global_state` 判定与 `electron-saved-workspace-roots` 读取、`register_codex_workspace`、`sync_codex_thread_to_global_state`、`persistExtendedHistory: true` 及 `[CODEX-CATALOG-DIAG]` / `[CODEX-WRITE-DIAG]` / `[CODEX-TURN-DIAG]` 日志（#10）。
- `apps/desktop/ui/src/dockStateLogic.ts`、`dockStateLogic.test.ts`、`motionConfig.ts`、`tauriBridge.ts`：新增并单测 `resolveDockEdgeChange`（#2）、`computeWidthResize`（#15）、`computeVerticalHeightResize`（#3）、`shouldToggleOrientationOnHandleTap`（#16）、`matchSessionModelAndEffort`（#11）；扩展 `getAppSettings`、`updateAppSettings`、`reportCapsulesCount`。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`apps/desktop/ui/src/index.css`、`docs/FONT_LICENSES.md`：原创 SVG `feDisplacementMap` 凸面透镜滤镜 `#atp-liquid-lens` + Fresnel 高光 + `[data-liquid-low-spec="1"]` 低配降级（#6b）；按需打包 5 套 SIL OFL 1.1 Latin 字体并绑定 `[data-scheme="daylight"|"liquid"|"linear"]` 独立字族（#13a）。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`、`SixColumnPanel.tsx`、`FourSchemes.tsx`、`DesktopBarApp.tsx`、`App.tsx`：贴顶 28px 留白与折叠 10px 下移（#1）；竖版上下拉高把手（#3）；图标化动态拖动把手（#7）；工具栏「选择模式下隐藏窗口」开关（#5/#13b）；液态玻璃低配降级开关（#6b）；原生目录选择期防关闭保护（#9）；`panelOpen` 受控上提与输入聚焦/收起重置（#12）；Level-2 外框去裁剪 + 24px 悬浮桥 + 180ms 缓冲（#14）；移除 3 处独立横竖切换按钮并接入顶部把手双击切换（#16）。
- `apps/desktop/src/bar-ui.html` 与 6 处版本清单同步递增至 `0.12.9`。

### 回滚方法

```
git revert <v0.12.9 提交哈希>
```

回滚时需连同 `apps/desktop/src/bar-ui.html`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json` 与 `docs/FONT_LICENSES.md` 一并回退，并在本地 Windows 重新执行 `cargo build --release` 以保持单文件 UI 与后端设置项（`vertical_height`、`hide_bar_during_pick`）及 `"pick-hide"` 事件协议一致。

---

## v0.12.8 — 修复侧边停靠 hover 弹出后快速上移立即收起（无法抓取拖动把手）与同秒可见性抖动，补全拖拽/命中区/收起原因观测日志

**提交**：标签 `v0.12.8`（对应缺陷报告 [`docs/BUG_REPORT_v0.12.7_side_dock_fast_move_retract.md`](BUG_REPORT_v0.12.7_side_dock_fast_move_retract.md)）

### 症状

1. 悬浮条停靠在左侧或右侧边、经 hover 弹出后，将鼠标较快地朝顶部拖动把手移动时，悬浮条立即收回，来不及抓住拖动把手（表现为用户视角「无法拖动」）；慢速移动时则保持展开。
2. 期间 Windows 顶层舞台窗口全程维持 `IsWindowVisible=True`（v0.12.6 的 107ms 闪烁未复发），但 `bar.log` 在同一秒内密集出现前端上报的 `[VIS] bar_set_visibility_state visible=true/false` 往复抖动（`pinned=false`）。
3. 竖版侧边栏自顶部把手拖动时，因高度占工作区 84%、顶边接近屏幕顶部，轻微上移易误触发顶部吸附带。

### 根因

1. **单帧 `cursor-left` + 不可取消的前端 `leaveFallbackTimerRef`（证据：`window.rs:start_stage_hit_poller`、`DesktopBarApp.tsx:handleLifecycleAction`）**：
   - `start_stage_hit_poller` 在 16ms 轮询中只要单帧判定 `was_inside && !inside` 即立即推送 `"cursor-left"`，且指针回到条内时从未推送 `"cursor-entered"`。
   - 前端收到 `"cursor-left"` 后无条件启动 `leaveFallbackTimerRef`（420ms 后 `setExpanded(false)`），且 `DockMotionShell` 的 `handleWindowEnter` 仅清理局部 `leaveTimerRef`，无法取消 `DesktopBarApp` 的 `leaveFallbackTimerRef`。
2. **hover 展开 `t=0ms` 立即剔除 `"edge"` 命中矩形 + 顶部把手宽度过窄（证据：`dockStateLogic.ts:collectActiveHitRectsFromSpecs`、`DockMotionShell.tsx:865-874`）**：
   - 展开瞬间 `windowRef` 仍处于滑出前屏外位置（`translate3d(±100% ± 28px)`），但 `collectActiveHitRectsFromSpecs` 立即丢弃 `"edge"` 矩形，在滑入完成前制造屏边命中空洞；顶部拖动把手仅占居中 `min(220px, 75%)`，快速上移极易越出窄把手触发单帧移出。
3. **收起瞬间重触发同秒 `true/false` 抖动（证据：`DockMotionShell.tsx:handleEdgeEnter`）**：
   - `expanded` 刚变 `false` 时，折叠 `"edge"` 热区立刻恢复 `pointerEvents: "auto"`，若指针仍在侧边热区附近即在 110ms 后再次触发 `hover-edge`，随后再度因空洞触发 `cursor-left` 收起。
4. **缺少定位用关键观测日志与侧边拖动顶部吸附排除（证据：`window.rs:begin_bar_drag/step_bar_drag/end_bar_drag/set_stage_hit_rects`、`lib.rs:bar_set_visibility_state`）**：
   - 拖拽起止、`bar_set_hit_rects` 并集包围盒、`cursor-left` 坐标与前端 `setExpanded(false)` 触发原因均无结构化日志；侧边停靠未脱钩前未屏蔽顶部吸附。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增常量 `STAGE_UNION_LEAVE_MARGIN_DIP`（`24`）、`STAGE_CURSOR_LEAVE_CONFIRM_MS`（`260`），以及纯函数/状态机 `compute_hit_rects_union_dip`、`is_dip_point_in_rect_with_margin`、`StageLeaveEvent`、`StagePollerLeaveTracker`。
  - `set_stage_hit_rects` / `invalidate_stage_hit_rects`：计算并去重记录 `[HIT] bar_set_hit_rects count=... union=(x,y w×h)` 日志。
  - `sample_stage_hit_rects` / `start_stage_hit_poller`：保持 `rgn=none` 与精确 `WS_EX_TRANSPARENT` 切换不变，仅当指针连续位于并集包围盒 + `24dip` 容差外 `>= 260ms` 才推送 `"cursor-left"`（附 `pt`、`dip`、`hit_rects`、`hit_any`、`union_hit`、`union`、`outside_ms` 日志）；指针重入时推送 `"cursor-entered"` 并记录日志。
  - `begin_bar_drag` / `step_bar_drag` / `end_bar_drag`：记录 `[DRAG]` 日志（含 `started_edge`、`moved_enough`、`snap_preview`、`undocked_in_drag`）；侧边停靠未向内拉脱前（`started_edge.is_side() && !undocked_in_drag`）跳过边缘吸附判定。
  - 新增 Rust 单元测试 `hit_rects_union_and_margin_containment`、`stage_poller_leave_tracker_requires_continuous_outside_and_resets_on_reentry`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：新增可选参数 `reason: Option<String>` 并在 `[VIS]` 日志中打印触发原因。
  - `bar_report`：新增 `"drag-diag"`（`[DRAG-UI]`）与 `"vis-diag"`（`[VIS-UI]`）日志通道。
- `apps/desktop/ui/src/dockStateLogic.ts`、`apps/desktop/ui/src/dockStateLogic.test.ts`
  - 新增纯函数 `computeUnionHitRect`、`isPointInUnionWithMargin`、`bridgeWindowRectToDockedEdge`、`shouldSuppressRehoverAfterRetract`、`detectFloatingSnapCandidate` 与对应 `node:test` 回归测试。
  - `collectActiveHitRectsFromSpecs`：展开态下扩展 `"window"` 边距并桥接至停靠屏边、纳入 `"drag-handle"`，且在滑入期间保留停靠 `"edge"` 过渡桥消除 `t=0ms` 命中空洞；收起态维持仅保留 `"edge"` 确保桌面 100% 穿透。
- `apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/DesktopBarApp.tsx`
  - `DockMotionShell`：顶部拖动把手热区扩展至整条宽并标记 `data-atp-hit="drag-handle"`；移出判定改为「位于并集包围盒 + 24px 容差外且连续 `>= 260ms`」；收起后增加 `450ms` 再悬停冷却（点击与双击 `Ctrl` 不受限）；接入 `detectFloatingSnapCandidate`（竖版顶部把手拖动排除 `winTop` 误吸附）与 `onDragDiag` 诊断上报。
  - `DesktopBarApp`：收敛所有 `setExpanded(false)` 至 `collapseBar(reason)` 并随 `setBarVisibilityState` 上报具体原因；处理 `"cursor-entered"` 与 `onWindowEnter` 立即取消 `leaveFallbackTimerRef`。
- `apps/desktop/src/bar-ui.html`、各包版本号（`0.12.8`）
  - 重新单文件构建 `bar-ui.html`，同步递增 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json`、`apps/desktop/package.json`、`package.json` 至 `0.12.8`。

### 回滚方法

```
git revert <v0.12.8 提交哈希>
```

注意：回滚时需连同该次提交中的 `apps/desktop/src/bar-ui.html` 一并回退，保持前后端 `bar_set_visibility_state` 参数（`reason`）与 `"cursor-entered"` 事件协议一致。

---

## v0.12.7 — 修复唤出后 100～190ms 瞬时闪烁自隐、全屏抢鼠标、停靠把手点不动与唤出/关闭毫秒级竞争

**提交**：标签 `v0.12.7`（对应缺陷报告 [`docs/BUG_REPORT_v0.12.6_bar_blink.md`](BUG_REPORT_v0.12.6_bar_blink.md)）

### 症状

1. 双击 `Ctrl` 唤出悬浮条时，实测窗口 `IsWindowVisible` 仅维持 **107～187ms** 即变回 `False`（肉眼只见一次闪烁或看似「完全没反应」）。
2. 闪烁瞬间全屏 `1920×1080` 舞台的 `WS_EX_TRANSPARENT` 被关闭，指针在桌面空白处也感觉「被抢了一下鼠标」。
3. 折叠态停靠把手「看得见却点不动」，或刚点即被判为「点击外部」将悬浮条收起。
4. 隐藏后下一次按 `Ctrl` 在 `bar.log` 中仍显示 `summoned=true -> SingleTapClose`，每次双击都变成「先关后开」甚至同一秒内 `DoubleTapOpen` 后立刻被 `SingleCtrlClose` / `OutsideClick` 关掉。

### 根因

1. **`tao` 内部 `WindowFlags::VISIBLE` 反向抹除 `WS_VISIBLE`（证据：`atp-watch.log` `12:14:22.933 vis=True transp=False` → `12:14:23.041 vis=False transp=True`，以及 `lib.rs:4124` + `window.rs:init_full_stage_bar_window` / `set_stage_ignore_cursor`）**：
   - `"bar"` 在 `WebviewWindowBuilder` 中以 `.visible(false)` 创建，`init_full_stage_bar_window` 直接调用原生 Win32 `ShowWindow(hwnd, SW_SHOWNOACTIVATE)` 而从未调用 `bar_win.show()`，导致 Tauri/`tao` 内部 `WindowFlags` 永久停留在 `VISIBLE = false`。
   - 唤出约 100ms 后，`start_stage_hit_poller` 检测到鼠标在桌面空白处，调用 `bar_win.set_ignore_cursor_events(true)`；`tao` 异步执行 `WindowFlags::apply_diff` 重算 `GWL_STYLE` 时按缓存的 `VISIBLE = false` 写回样式，**在置上 `WS_EX_TRANSPARENT=True` 的同一毫秒顺带剥掉了 `WS_VISIBLE`（`IsWindowVisible=False`）**！
   - 窗口被 `tao` 暗中隐藏后：`start_stage_hit_poller` 因 `visible == false` 恒判 `inside = false`（折叠把手彻底点不动），而 `HookSharedConfig` 仍保留 `vis_tier = 2 (summoned=true)`，导致下一次按 `Ctrl` 必走 `SingleTapClose`；同时 `focus_bar_window_foreground` 无条件调用 `set_stage_ignore_cursor(bar_win, false)` 导致鼠标不在条上时也短暂关闭整屏穿透（「抢鼠标」）。
2. **可见性状态双轨失同步与异步 IPC 乱序（证据：`hooks.rs:HookSharedConfig::is_bar_summoned`、`lib.rs:bar_set_visibility_state` / 启动初始化 `lib.rs:4134`）**：
   - `HookSharedConfig` 仅读取缓存原子位而不校验 `IsWindowVisible(bar_hwnd)`，且启动时在 WebView2 尚未挂载前就预设 `vis_tier = 2`；前端 `setBarVisibilityState` 无单调序号，慢速展开 IPC（含显示器几何同步）晚到时会覆盖较新的收起状态。
3. **`OutsideClick` 在命中矩形未就绪或收起过渡期间误判（证据：`hooks.rs:is_pt_inside_bar_or_hosted` / `low_level_mouse_proc`、`DesktopBarApp.tsx:reportHitRectsNow`）**：
   - 启动或 `invalidate_stage_hit_rects()` 后、前端首批 `bar_set_hit_rects` 尚未到达前，`STAGE_HIT_RECTS` 为空，`on_bar` 恒为 `false`，任何点击都被判为 `OutsideClick`；收起时未按 `expanded` 立即剔除 `"window"` / `"popup"` 矩形，滑入 280ms 过渡期采样间隔过疏。
4. **`DoubleTapOpen` 与 `SingleCtrlClose` / `OutsideClickHide` 毫秒级竞争（证据：`bar.log` `04:14:25 DoubleTapOpen` 同秒紧跟 `SingleTapClose`、`hooks.rs:DoubleCtrlDetector::on_key_up`、`lib.rs:dispatch_state_event`）**：
   - `DoubleTapOpen` 触发后无打开保护窗口（post-open guard），微动抖动或第三次敲击在 100～300ms 内立刻进入 `FirstDown -> SingleTapClose` 将刚唤出的悬浮条关掉。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - `compute_stage_ex_style_for_ignore`、`set_stage_ignore_cursor`：直接在顶层舞台 `HWND` 上同步读写 `GWL_EXSTYLE`（`WS_EX_LAYERED | WS_EX_TRANSPARENT`），彻底绕开 `bar_win.set_ignore_cursor_events` 的异步 `tao::WindowFlags` 样式回写，并在全舞台模式下兜底守护 `IsWindowVisible`。
  - `clean_full_stage_style_preserving_visible`、`bar_borderless_subclass_proc`（`WM_STYLECHANGING`）：当全舞台窗口原本可见（`styleOld & WS_VISIBLE != 0`）时强制保留 `WS_VISIBLE`，从子类化层杜绝 `WS_VISIBLE` 被剥离。
  - `init_full_stage_bar_window`：初始化时调一次 `bar_win.show()` 同步 Tauri/WebView2 可见性标志，随即恢复无激活无边框样式并开启 `WS_EX_TRANSPARENT`；`start_stage_hit_poller` 增加全舞台可见性自愈。
  - `focus_bar_window_foreground`：仅当实时光标位于 `STAGE_HIT_RECTS` 内时才关闭 `WS_EX_TRANSPARENT`，键盘前台聚焦与桌面鼠标穿透解耦，彻底消除唤出瞬间「整屏抢鼠标」。
  - 新增 `has_stage_hit_rects` 及单元测试 `stage_ex_style_and_visible_guard_never_clobber_full_stage_visibility`。
- `apps/desktop/src-tauri/src/hooks.rs`
  - `HookSharedConfig`：新增 `mark_bar_opened`、`is_within_open_guard`、`accept_frontend_vis_seq`、`verify_hwnd_actually_visible`、`is_bar_visible_effective`；`is_bar_summoned` 与鼠标钩子统一联合校验 OS `IsWindowVisible(hwnd)`，若真实窗口不可见则自动复位 `vis_tier = 0`。
  - `should_emit_outside_click`、`low_level_mouse_proc`：在打开后 `350ms` 保护期内或全舞台尚未收到首批 `STAGE_HIT_RECTS` 时抑制 `OutsideClick`。
  - `DoubleCtrlDetector`（`post_open_close_guard_ms = 350`、`last_double_open_ms`）与轮询线程 `can_single_tap_close`：抑制 `DoubleTapOpen` 后 `350ms` 内的抖动/误触 `SingleTapClose`，新增单元测试 `double_tap_open_suppresses_immediate_bounce_single_tap_close_but_allows_later_close`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：接入单调序号 `seq: Option<u64>` 丢弃乱序旧包，展开时调用 `mark_bar_opened()`。
  - `dispatch_state_event`：全舞台唤出分支统一调用 `mark_bar_opened()`，并在 `OutsideClickHide` / `SingleCtrlClose` 分支增加 `350ms` 打开保护期拦截；启动时初始 `vis_tier` 设为 `0`，待前端挂载上报后激活。
- `apps/desktop/ui/src/dockStateLogic.ts`、`apps/desktop/ui/src/dockStateLogic.test.ts`、`apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/DesktopBarApp.tsx`
  - 新增纯函数 `collectActiveHitRectsFromSpecs`、`shouldAcceptVisibilitySeq` 与加密采样序列 `HIT_RECT_SYNC_DELAYS_MS`（`[36, 96, 175, 270, 390]`）及对应 `node:test` 单元测试；`expanded === false` 时立即清空 `"window"` / `"popup"` 命中区（仅保留贴边 `"edge"` 把手），并在每次 `expanded` / `pinned` 变化时附带递增 `seq` 同步回报 Rust。
- `apps/desktop/src/bar-ui.html`、各包版本号（`0.12.7`）
  - 重新单文件构建 `bar-ui.html`，同步递增 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json`、`apps/desktop/package.json`、`package.json`（及对应 lock 文件）至 `0.12.7`。

### 回滚方法

```
git revert <v0.12.7 提交哈希>
```

注意：回滚时需连同该次提交中的 `apps/desktop/src/bar-ui.html` 一并回退，保持前后端 `bar_set_visibility_state` 参数与命中区协议一致。

---

## v0.12.6 — 修复全舞台透明悬浮条鼠标穿透失同步、命中区静默失效、贴边把手不可见与唤出误收起

**提交**：标签 `v0.12.6`（`git log -1 v0.12.6` 查具体哈希）

### 症状

1. 双击 `Ctrl` 唤出后（尤其鼠标不在悬浮条区域内时）再隐藏或收起，**透明全屏窗口持续吞掉整个显示器的鼠标点击**，导致桌面任何软件都点不了（v0.12.5 症状 4 的真实主因）。
2. 启动后约 1.5s / 5s、切换分辨率或唤出重同步后：**折叠状态的边缘把手点不到**，且点击悬浮条内按钮（如「展开竖版侧边栏」）反而被底层钩子当作「点击外部」把悬浮条直接收起（v0.12.5 症状 1、2）。
3. v0.12.5 在全舞台透明模式（`FULL_STAGE_BAR_ACTIVE = true`）下错误走入第一代旧版 `ACTIVE_DOCK` + GDI `SetWindowRgn` 停靠裁剪分支，把全屏 DirectComposition WebView2 窗口缩成局部条并套上 GDI Region，破坏全舞台坐标与动效。
4. 停靠到左/右边缘且无未读圆点时，折叠把手可见像素为 `0px`；上下边缘把手仅用单一极性半透明色，在同色系壁纸/白底窗口上看不见；任务栏位于左/右/顶部时，厚度被错误加到底部 `taskbar_height_dip`。
5. 鼠标刚掠过折叠把手触发 90ms 悬停计时器期间按 `Double-Ctrl` 唤出，计时器随后到点执行 `onExpand("hover-bar")`，把 `lockedOpen` 从 `true` 覆盖成 `false`，导致鼠标一移开悬浮条就自动收起（v0.12.5 症状 3）。
6. 在 Tauri 无边框透明 WebView2 下点击「`+ 添加目录…`」调用 `window.prompt` 静默返回 `null`；竖版 `verticalWidth` 持久化恢复上限（`560`）小于可拖拽保存上限（`620`）；`DesktopBarApp.tsx` 多处异步 `listen()` 卸载时可能泄漏监听器。

### 根因

1. **穿透状态双轨失同步（证据：`window.rs:focus_bar_window_foreground` vs `start_stage_hit_poller`）**：
   - `focus_bar_window_foreground` 直接调用 `bar_win.set_ignore_cursor_events(false)` 关闭系统穿透，但 `start_stage_hit_poller` 用线程局部布尔量 `let mut currently_ignoring = true` 记录状态。
   - 当鼠标在悬浮条外按 `Double-Ctrl` 唤出时，系统真实状态已变为 `ignore = false`，而轮询线程算出 `should_ignore = true`，与局部变量 `currently_ignoring (true)` 相等（`should_ignore != currently_ignoring` 为假），**永远不会补调 `set_ignore_cursor_events(true)`**！即便后续悬浮条透明隐藏（`bar-ui` 仅设 CSS `opacity: 0` 而未销毁 HWND），整块屏幕仍被透明置顶窗口死死拦截。此外 `DesktopBarApp.tsx` 在全屏 `stageRef` 的 `onMouseDown` 上无条件调 `focusBarWindow()`，空白处一旦漏进点击又会再次锁死 `ignore = false`。
2. **命中矩形单向清空未通知前端（证据：`window.rs:invalidate_stage_hit_rects` vs `DesktopBarApp.tsx:reportHitRectsNow`）**：
   - `init_full_stage_bar_window` 的 1.5s / 5s 延迟重同步、`WM_DISPLAYCHANGE` 及唤出时的 `refresh_display_geometry` 都会调用 `invalidate_stage_hit_rects()` 将 `STAGE_HIT_RECTS` 清空为 `[]`，但从未向前端发送重推事件。
   - 前端 `reportHitRectsNow` 看到 DOM 布局签名 `sig === lastHitSignatureRef.current` 未变就跳过 `setBarHitRects`。`STAGE_HIT_RECTS` 长期为空后：轮询线程永远判 `inside = false`（折叠把手无法悬停/点击），而 `hooks.rs` 的 `WH_MOUSE_LL` 在点击悬浮条内部按钮（如切换横/竖版）时因 `stage_hit_test_screen_pt == false` 直接触发 `OutsideClickHide` 把悬浮条收起。
3. **三代架构混用导致 GDI Region 污染（证据：`window.rs:sync_stage_geometry_hwnd`、`lib.rs:apply_vertical_mode` / `bar_drag_reset`）**：
   - 当前入口 `lib.rs` 运行的是第三代全舞台模式（`init_full_stage_bar_window`，`FULL_STAGE_BAR_ACTIVE = true`），由 React 在全屏透明画布内渲染四边停靠与折叠把手。v0.12.5 却在 `sync_stage_geometry_hwnd` 中读取第一代遗留状态 `ACTIVE_DOCK` 并调用 `apply_collapsed_dock_rgn`（Win32 `SetWindowRgn`）；`lib.rs` 的 `apply_vertical_mode` 与 `bar_drag_reset` 也直接调用旧版 GDI 裁剪函数 `open_orientation_morph_rgn` / `slide_docked_bar`。
4. **四边任务栏内边距缺失与把手零可见像素（证据：`window.rs:query_stage_monitor_metrics`、`DockMotionShell.tsx`）**：
   - `MonitorMetricsDip` 只有底部 `taskbar_height_dip`，左/右/顶部任务栏厚度全部被当成底部内边距；`DockMotionShell` 左/右折叠态仅渲染透明热区，无可见握把条。
5. **悬停展开定时器覆盖 `lockedOpen`（证据：`DockMotionShell.tsx:hoverTimerRef` + `DesktopBarApp.tsx:handleExpand`）**：
   - `expanded` 变为 `true` 时未清理 `hoverTimerRef`，迟到的 `"hover-bar"` 回调将 `setLockedOpen(reason !== "hover-bar")` 置为 `false`。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `STAGE_IGNORING_CURSOR: AtomicBool`、`STAGE_APP_HANDLE: OnceLock<AppHandle>`、`set_stage_ignore_cursor`、`notify_full_stage_resynced`：统一维护 OS `set_ignore_cursor_events` 真相源，消除 `focus_bar_window_foreground` 与 `start_stage_hit_poller` 的状态失同步；几何重同步清空命中区后立即推送 `"stage-resynced"` 生命周期事件让前端强制重报命中矩形。
  - `MonitorMetricsDip` / `compute_taskbar_insets_dip` / `query_stage_monitor_metrics`：新增 `taskbar_top_dip`、`taskbar_left_dip`、`taskbar_right_dip`（带 `#[serde(default)]` 向后兼容），按任务栏真实贴边方向分别映射四边内边距，并新增单元测试 `taskbar_insets_dip_maps_only_to_matching_edge`。
  - `sync_stage_geometry_hwnd`：在 `is_full_stage_bar_active()` 为真时严格隔离旧版 `ACTIVE_DOCK` 停靠裁剪分支，始终铺满目标显示器并清除任何残留 GDI `SetWindowRgn`，几何或任务栏变化时触发 `notify_full_stage_resynced()`。
  - `start_stage_hit_poller`：用 `was_inside` 跟踪指针进出，仅在 `was_inside && lbtn_down` 拖拽期间保持捕获，且仅在真实跨出命中区时发送 `"cursor-left"`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `apply_vertical_mode`、`bar_drag_reset`、`bar_set_dock_unread`：增加 `window::is_full_stage_bar_active()` 分支保护，全舞台模式下通过 `push_bar_lifecycle("vertical-mode" | "reset-center")` 驱动前端，不再误调旧版 GDI `SetWindowRgn` 辅助函数。
  - `DoubleCtrlOpen | SummonFromLip | DockEdgeClickExpand` 与 `TrayToggle`：唤出聚焦前先执行 `window::refresh_display_geometry(&bar_win)`。
- `apps/desktop/ui/src/dockStateLogic.ts` & `apps/desktop/ui/src/dockStateLogic.test.ts`
  - 抽离纯状态与几何计算模块（四边方向约束、横竖切换目标边、四边任务栏内边距归一化、视口锚点钳制、`resolveNextLockedOpenOnExpand`、`shouldPushHitRects`）并配套 `node:test` 单元测试。
- `apps/desktop/ui/src/DesktopBarApp.tsx`
  - 监听 `"stage-resynced"` / `"vertical-mode"` / `"reset-center"`，在收到 `"stage-resynced"` 时清空 `lastHitSignatureRef` 立即重报命中区；移除全屏 `stageRef` 空白处误调 `focusBarWindow()`，改到 `[data-atp-hit="bar"]` 内部触发；用 `resolveNextLockedOpenOnExpand` 防止 `"hover-bar"` 降级已锁定的唤出态；修正 `verticalWidth` 持久化上限至 `620`；修复异步 `listen()` 在组件已卸载时的泄漏；将 `window.prompt` 替换为内联工作区路径弹窗；在 `DockMotionShell` 的 `onClick` 冒泡边界拦住内部点击，防止误触发全屏舞台外部收起。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/motionConfig.ts`
  - `expanded` 为真时立即取消 `hoverTimerRef`；接入四边任务栏避让内边距；为上/下及左/右折叠把手补齐双极性高对比描边（含左/右边缘 `4px × 64px` 磨砂握把条，亮暗壁纸皆可见）。
- `apps/desktop/src/bar-ui.html`、`README.md`、`README_EN.md`、版本号（`0.12.6`）
  - 重新单文件构建 `bar-ui.html`；对齐 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json` 与此前漂移停留在 `0.3.14` 的 `apps/desktop/package.json`；修正双语 README 中 `Ctrl` 状态机的单/双击进入选择模式说明。

### 回滚方法

```
git revert <v0.12.6 提交哈希>
```

注意：回滚后需同步恢复同次提交中的 `apps/desktop/src/bar-ui.html`，否则新 Rust 生命周期事件与旧前端单文件产物会不一致。

---

## v0.12.5 — 停靠把手看不见、悬浮条消失、消失后仍抢占鼠标

**提交**：标签 `v0.12.5`（`git log -1 v0.12.5` 查具体哈希）

### 症状

1. 停靠到屏幕边缘后，折叠状态的把手不显示。
2. 点击切换竖版/横版，悬浮条消失。
3. 双击 Ctrl 唤出后，鼠标移上去再移开，悬浮条消失。
4. 有时消失之后仍然抢占鼠标，导致桌面什么都点不了。

### 根因

**主因（有日志实证）**：任务栏识别在分辨率切换过程中会算错，推出一个荒谬的可用区。

```
01:01:31 [STAGE] re-synced cursor monitor (0,0,2560,1440) taskbar=Left thickness=1920 work=(1920,0,2560,1440)
01:01:32 [STAGE] re-synced cursor monitor (0,0,1920,1080) taskbar=Absent thickness=0  work=(0,0,1920,1080)
```

两行间隔一秒，分辨率从 2560×1440 变成 1920×1080，正撞上远程桌面连接/断开的切换过程。此时"查询到的显示器"和"真实任务栏矩形"描述的是两套不同桌面：任务栏宽 1920，而显示器报 2560。

v0.12.4 的贴边判定用的是**兜底链**（先看底、再看顶、再看左、再看右），在这种不一致下走进了 `l <= ml + 2` 分支，把任务栏判成 **Left、厚度 1920**，推出 `work=(1920,0,2560,1440)` —— 一个 **640×1440 的细条**。停靠的把手被摆进这条缝里，于是看不见、也点不到。

**次因一**：`sync_stage_geometry_hwnd` 无条件把窗口铺满整屏，但**没有重新套用停靠区域的裁剪**。结果是"全屏窗口 + 无区域裁剪"：看不见，却仍然占据整个屏幕接收点击 —— 这就是症状 4。

**次因二**：命中矩形由前端按**当时的视口**推送，是 DIP 坐标。窗口一被移动/改尺寸，这些矩形就失效了，但没有任何地方作废它们，于是鼠标穿透判断在错误的位置把点击吃掉 —— 症状 4 的另一条路径。

**次因三**：`start_stage_hit_poller` 的穿透判定没有检查窗口是否可见。窗口隐藏后若命中矩形残留，仍会被判为"鼠标在悬浮条上",从而不穿透。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `classify_taskbar_rect`（:329）：把贴边判定从兜底链改为**按贴合距离排序 + 厚度合理性校验**。必须紧贴某边（容差 4px）且厚度小于该方向屏幕尺寸的一半，否则判为 `Absent`（"这里没有要扣掉的任务栏"），不再硬套一个方向。
  - `work_bounds_from_taskbar`（:393）：追加最后一道校验 —— 可用区小于屏幕一半就退回整屏，杜绝细条。
  - `sync_stage_geometry_hwnd`（:1429）：拆成两条路径。
    - **停靠态**：不再按鼠标屏铺满整屏，改为跟随**停靠所在屏**（取 `ACTIVE_DOCK.work_bounds` 中心），重算停靠矩形并重新套用折叠把手区域（`apply_collapsed_dock_rgn`）。
    - **浮动态**：保持铺满整屏。
  - 新增 `invalidate_stage_hit_rects`（:167）：几何变化后作废前端命中矩形，失败方向是"穿透"，不会误吃点击。
  - `start_stage_hit_poller`（:1674）：穿透判定加入 `IsWindowVisible`，不可见一律穿透。
- 新增回归测试 3 条：跨桌面任务栏必须判为 `Absent`、粗带不得被当作任务栏、正常底部任务栏仍能识别。

### 回滚方法

```
git revert <v0.12.5 提交哈希>
```

若只想退回任务栏识别的旧行为，把 `classify_taskbar_rect` 的 `find` 谓词去掉厚度校验即可 —— 但那会重新引入细条可用区，不建议。

### 验证状态

- 单元测试覆盖了"产生细条"的那组具体数值，`work_bounds` 不会再输出小于半屏的区域。
- 启动/唤出时窗口几何与裁剪的一致性**尚待实机复测**（无法脚本化点击界面）。复测时看 `bar.log` 的 `[STAGE]` 行：出现 `docked ... rect=` 即为停靠路径，出现 `thickness=` 且大于屏幕一半即为异常，需回报。

---

## v0.12.4 — 重启后悬浮条停在屏幕中间

**提交**：标签 `v0.12.4`（哈希 `04cf0f3`）

### 症状

重启电脑后，悬浮条不再贴任务栏，而是悬在屏幕中部。双屏且分辨率不同（含远程桌面改分辨率）。

### 根因

启动瞬间系统会短暂报告一个临时显示模式，v0.12.3 前的代码把这套几何**一次性缓存**后再不重读：

```
正常   scale=1.25  rect=(0,0)..(2560,1440)
重启后 scale=1.00  rect=(0,0)..(1600,900)   ← 1600x900 = 2560x1440 ÷ 1.6
```

窗口按临时模式建成 1600×900，界面在自己的 900px 画布里贴底，落到真实 1440 高的屏幕上就成了屏幕中部。

更根本的是用 `rcMonitor - rcWork` 反推任务栏高度 —— 这个差值只在查询时那套分辨率下成立。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `query_taskbar_geometry`（:275）：枚举 `Shell_TrayWnd` 与 `Shell_SecondaryTrayWnd`，按与显示器重叠面积归属，直接从矩形读贴边方向与厚度。
  - 新增 `work_bounds_from_taskbar`（:393）：用任务栏**内沿**推导可用区。
  - 新增 `sync_stage_geometry_hwnd`（:1429）/ `refresh_display_geometry`：重查鼠标屏、重读任务栏、重设窗口、刷新停靠缓存。
  - `query_stage_monitor_metrics`、`apply_bar_layout` 的浮动分支、`query_monitor_work_bounds_at`：改用真实任务栏矩形。
  - `bar_borderless_subclass_proc`：新增 `WM_DISPLAYCHANGE` / `WM_DPICHANGED` 处理。
  - `init_full_stage_bar_window`：改为走统一同步路径，并在启动后 1.5s / 5s 各补一次。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：可见时先做一次几何重同步（由此实现"按鼠标所在屏唤出"）。
- 新增 `query_monitor_geometry_at`：按指定点取显示器几何（用于停靠态跟随停靠屏）。

### 回滚方法

```
git revert 04cf0f3
```

注意：回滚 v0.12.4 会让"按鼠标所在屏唤出"一并失效。

---

## v0.12.3 — 重启 DSH 后断连、消息发不进会话、新会话掉进"未分组"

**提交**：标签 `v0.12.3`（哈希 `b136052`）

### 症状

1. 重启 DeepSeek Harness 后悬浮条报"登录令牌已失效 (HTTP 401)"。
2. 从悬浮条发送的消息提示已发送，但目标会话收不到。
3. 从悬浮条新建的对话在 DSH 侧边栏显示为"未分组"，且面板高亮的对话与实际发送目标不一致。

### 根因

1. **令牌每进程失效**：`dsh web` 打印的 `?token=` 由进程内 `randomBytes` 生成，重启即变。旧代码只读 `web.stdout.log` / `LAST-WEB-URL.txt`，宿主一重启全部作废。
2. **单次 401 毁掉凭据**：失效处理在第一次 401 就删除磁盘 cookie，而宿主启动期本来就会返回 401 —— 瞬时失败被放大成永久失联。
3. **参数换位**：`executors.rs` 调用 `start_dsh_turn` 时把 `cwd` 与 `session_id` 传反。两者都是 `Option<String>`，编译器无法察觉，`sessionId` 被填成目录路径，DSH 回 `session/not-found`。
4. **会话归属**：`session/create` 传 `cwd` 建的会话拥有该目录但**不加入任何 workspace**，因此显示"未分组"。

### 改动位置

- `apps/desktop/src-tauri/src/harness/dsh_api.rs`
  - cookie 持久化：`DSH_COOKIE_CACHE_FILE`、`persist_dsh_cookie`、`persisted_dsh_cookie`、`forget_in_memory_cookie`（401 只清内存，不删磁盘）。
  - `collect_live_dsh_launch_candidates`：新增"已持 cookie 的 origin"候选（0b 段）。
  - `resolve_cookie`：内存 → 磁盘 → 令牌交换的阶梯；20 天后主动续期。
  - `create_dsh_session`：改为先 `workspace/create` 拿 `workspaceId`，再建会话；新增 `ensure_dsh_workspace`。
  - 新增 `DshTurnTarget`：把 `session_id` 与 `cwd` 收进具名结构体，从类型上禁止换位。
  - `load_catalog` / 轮次失败补日志。
- `apps/desktop/src-tauri/src/dsh.rs`：自启 `dsh web` 时把入口链接重定向进 `web.stdout.log` 并回读。
- `apps/desktop/src-tauri/src/harness/executors.rs`：改用具名 `DshTurnTarget`。
- `apps/desktop/ui/src/commandMatrix.ts`：`resolveSelectionLabels` 在 `__new__` 时返回独立"新对话"，不再回退到 `sessions[0]`。
- `apps/desktop/ui/src/DesktopBarApp.tsx`：新增 `sessionChosenRef` / `adoptNewest`，目录加载后自动采纳最新会话，用户选择后不再覆盖。
- `apps/desktop/src/bar-ui.html`：上述前端改动的重新打包产物。

### 回滚方法

```
git revert b136052
```

单独回滚某一项：
- 只回滚会话归属 → 还原 `create_dsh_session` 为直接传 `cwd`。
- 只回滚凭据策略 → 把 `forget_in_memory_cookie` 恢复为删除磁盘记录（不建议，会复发永久失联）。


---

## 2026-12-02 · 移除全部远端/沙盒环境逻辑 + 实现 Antigravity 本机双向同步

### 症状

1. 设置菜单与后端仍保留大量 Docker / WSL / SSH / Remote HTTP 连接配置弹窗与传输包装（用户明确要求以后仅使用本机默认环境，删除远端与沙盒代码/界面）。
2. Antigravity 与 ATP 设置菜单未实现双向同步：
   - 空白对话（`__new__`）下 `load_session_state` 直接早退返回全空，未回读本机默认模型/思考等级/授权预设。
   - `parse_antigravity_model_and_effort` 返回带后缀的旧模型 ID（如 `gemini-4-neon-high`），与 `agy acp configOptions` 返回的基模型族 ID（`gemini-4-neon`）不一致；模式预设缺少 `turbo` / `accept-edits` 映射。
   - 目录加载未读取 `~/.gemini/config/projects/*.json`（含 `sidecar` 过滤与 `projectsOrder` 排序），导致主程序注册的工作区（含空工作区）不同步；在 ATP 新建工作区未写入 `~/.gemini/config/projects/<uuid>.json`；新建对话未通过官方 `--antigravity-sidecar` 调用 `ConversationService/CreateConversation` 落在对应 `projectId` 中。
   - 缺少对 `~/.gemini` 目录的事件驱动文件监听，且前端 `DesktopBarApp.tsx` 未注册 `window.__DSB_HARNESS_SYNC__`。

### 根因

1. 早期多环境兼容在 `env.rs`、`remote.rs`、`HarnessEnvModal.tsx` 等多处引入了 Docker/WSL/SSH/Remote HTTP 与 `sandbox_enabled` 分支，污染本机路径与 UI。
2. Antigravity 同步缺少：统一基模型 ID 契约、本机工作区/对话双向写入路径（`~/.gemini/config/projects/*.json` + `ConversationService/CreateConversation`），以及 `ReadDirectoryChangesW` 零轮询监听。

### 改动位置

- **删除远端/沙盒文件**：删除 `apps/desktop/src-tauri/src/harness/env.rs`、`apps/desktop/src-tauri/src/harness/remote.rs`、`apps/desktop/ui/src/components/HarnessEnvModal.tsx`，以及 `permissions/autogenerated/harness_{get_profiles,save_profile,detect_environments}.toml`。
- **新增 `apps/desktop/src-tauri/src/harness/local_options.rs`**：仅保留本机目录解析、`.cmd` 本地命令封装、`merge_custom_workspaces`，以及 Codex / Claude / Antigravity 本机配置读写与双向写回（含 `sync_antigravity_prefs` 回声抑制时间戳标记）。
- **清理远端/沙盒符号**：精简 `config.rs`、`broker.rs`、`build.rs`、`capabilities/local.json`、`codex_watch.rs`、`harness/dsh_api.rs`、`harness/executors.rs`、`harness/mod.rs`、`acp.rs`、`lib.rs`、`tauriBridge.ts`、`FourSchemes.tsx`、`SixColumnPanel.tsx`、`DesktopBarApp.tsx`。
- **`apps/desktop/src-tauri/src/acp.rs`、`harness/transcript.rs`、`harness/mod.rs`**：统一 Antigravity 基模型族 ID 与 per-model `efforts` 映射、补齐 `turbo`/`accept-edits`/`plan` 预设及 `plan_execute` 解析、移除 `__new__` 早退并回退读取 `antigravity-cli/settings.json`，同步实时 `list_harness_availability` 标签。
- **`apps/desktop/src-tauri/src/harness/catalog.rs` & `lib.rs`**：读取 `~/.gemini/config/projects/*.json`（自动剔除 `sidecar` 内部项目）并按 `%APPDATA%/Antigravity/app_storage.json` `projectsOrder` 排序；新增 `register_antigravity_workspace` 在添加工作区时原生生成规范项目 JSON。
- **`apps/desktop/src-tauri/src/harness_sync.rs` & `executors.rs` & `lib.rs`**：`--antigravity-sidecar` 支持通过官方 `ConversationService/CreateConversation`（`ANTIGRAVITY_LS_ADDRESS` + `ANTIGRAVITY_CSRF_TOKEN`）按指定 `projectId` / `model` 建空对话或首条消息建对话；前端 `createHarnessSession` 透传 `workspaceId` / `model` / `effort`。
- **新增 `apps/desktop/src-tauri/src/antigravity_watch.rs`**：Win32 `ReadDirectoryChangesW` 零轮询监听 `~/.gemini/{antigravity,antigravity/annotations,config/projects,antigravity-cli}` 变更，220ms 去抖后推送 `antigravity-state-changed` 至 `DesktopBarApp.tsx`，并注册 `window.__DSB_HARNESS_SYNC__`。
- **`apps/desktop/src/bar-ui.html`**：重新构建嵌入的单文件 UI 产物。

### 回滚方法

1. 从上一提交恢复已删除的 6 个远端/沙盒文件及被改动源码：`git checkout HEAD -- apps/desktop/ docs/`；删除新增的 `apps/desktop/src-tauri/src/antigravity_watch.rs` 与 `apps/desktop/src-tauri/src/harness/local_options.rs`。
2. 重新执行 `npm --prefix apps/desktop/ui run build`、`npm run verify:bundle` 与 `cargo build --release` 即可恢复原状态。
