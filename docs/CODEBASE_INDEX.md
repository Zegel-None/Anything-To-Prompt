# Anything-to-Prompt 代码索引与架构地图

> **定位**：面向新接手开发者 / AI Agent 的免通读导航索引。改任何功能前，先按本文定位到具体 1–2 个文件和核心符号，再只读对应区间。
> **常驻规则**：缺陷交接与完工门禁见 [`AGENTS.md`](../AGENTS.md)；核心架构决策见 [`docs/ADR.md`](ADR.md)；历史修复与回滚方法见 [`docs/FIX_HISTORY.md`](FIX_HISTORY.md)；下一阶段演进路线与待决策项见 [`docs/ROADMAP_NEXT.md`](ROADMAP_NEXT.md)。

---

## 快捷对话与并发验证（ADR-024、ADR-025）

- `releaseTurn` 只释放对应的发送任务。活动状态由 `updateActivity` 和 `observeActivity` 合并，后台回复淘汰由 SessionTurns 单独处理。
- [设置面板](../apps/desktop/ui/src/components/SixColumnPanel.tsx) 每批展示 50 条，保留深层选中项和编辑项。快捷搜索对各客户端独立容错，按标签缓存拼音并以 256 条为一批查询。关闭或不需要拼音时收缩缓存至 8192 条以内。
- [管道](../apps/desktop/src-tauri/src/goz_ipc.rs) 的 DeadlinePipe::transfer 统一处理短写、暂时无数据、超时和断开。Windows 本地测试使用独立管道名。

- [入口与键盘](../apps/desktop/ui/src/components/QuickSessionPicker.tsx) 由 FourSchemes 横竖布局共用，七列中的星标复用 FavoriteButton。品牌入口仍打开全量配置。
- [状态与持久化](../apps/desktop/ui/src/useQuickSessions.ts) 调用 [列表规则](../apps/desktop/ui/src/quickSessions.ts)。[Rust 存储](../apps/desktop/src-tauri/src/quick_sessions.rs) 的 quick_sessions 读写引用，quick_session_spell 只计算搜索拼音。
- [切换与提交](../apps/desktop/ui/src/DesktopBarApp.tsx) 通过 selectQuick、handleSendMessage 与 [SessionTurns](../apps/desktop/ui/src/sessionTurns.ts) 完成目标校验、任务隔离和确认。客户端目录、会话状态及消息读取在线程池中进行。
- Windows 安装 Edge 后，从项目根运行 `npm ci --prefix apps/desktop/ui`、`npm run build`、`npm run test:quick-sessions`。该[浏览器回归脚本](../scripts/test-quick-sessions.mjs) 使用独立浏览器上下文模拟 Tauri 命令，覆盖横竖版切换、同名目标、快捷发送、回复交错、两阶段取消、别名取消、提前报错、千条目录和小视口布局，不向实际客户端提交。
- 本机已有 gozd 时可运行 `cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --lib bounded_pipe_can_read -- --ignored` 做只读管道验证。

## 搜索、提交和待机验证（ADR-023）

- 检索入口为 `apps/desktop/src-tauri/src/lib.rs` 的 quick_search_query，调用 [查询调度与快照](../apps/desktop/src-tauri/src/search/paging.rs)。前端在 [搜索 Hook](../apps/desktop/ui/src/useInlineQuickSearch.ts) 拒绝迟到的响应。
- [编辑器](../apps/desktop/ui/src/components/InlineCapsuleComposer.tsx) 等待 [发送处理](../apps/desktop/ui/src/DesktopBarApp.tsx) 返回确认。分类器 contextIntent 位于 [输入模型](../apps/desktop/ui/src/inlineComposerModel.ts)。[路由构建](../apps/desktop/src-tauri/src/pick/context_tree.rs) 保留所有叶子，按可用证据提示优先读取顺序。
- [鼠标钩子](../apps/desktop/src-tauri/src/hooks.rs) 唤醒 [舞台](../apps/desktop/src-tauri/src/window.rs)。[玻璃帧](../apps/desktop/src-tauri/src/backdrop_stream.rs) 经自定义协议单次交付。

离线基准在仓库根目录运行，使用 2 万条模拟记录，100 次首屏与缓存翻页，输出微秒级 P50 和 P95。它不访问外部索引，也不包含 WebView 绘制时间。

```powershell
cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --release --lib offline_search_latency -- --ignored --nocapture
```

实机验收时，比较同一机器、同一皮肤和电源计划下的空闲 CPU 与进程树内存。验证贴边唤醒、跨屏拖动、全屏任务栏变化、玻璃静止再恢复、外部会话状态，以及路由写入失败后编辑器和标记位置是否保留。

## 1. 30 秒按任务定位表

| 你要改什么 | 先看哪几个文件 | 核心入口符号 |
| :--- | :--- | :--- |
| 窗口显隐、置顶、全屏舞台点击穿透、多屏/四边与全屏任务栏适配 | `apps/desktop/src-tauri/src/window.rs`<br>`apps/desktop/ui/src/dockStateLogic.ts` | `init_full_stage_bar_window`、`start_stage_hit_poller`、`query_taskbar_geometry`、`resolve_effective_taskbar`、`sync_stage_geometry_hwnd`、`collectActiveHitRectsFromSpecs` |
| 全局 `Ctrl` 双击唤出 / 双击长按选区 / 外部点击收起 | `apps/desktop/src-tauri/src/hooks.rs`<br>`apps/desktop/src-tauri/src/lib.rs` | `DoubleCtrlDetector`、`HookSharedConfig`、`dispatch_state_event` |
| 悬浮条停靠、`2px` 贴边细线把手、拖拽吸附、调宽/调高 | `apps/desktop/ui/src/components/DockMotionShell.tsx`<br>`apps/desktop/ui/src/motionConfig.ts`<br>`apps/desktop/ui/src/dockStateLogic.ts` | `DockMotionShell`、`computeCollapsedHandleVisuals`、`isPointerInTopHandleProximity`、`resolveDockEdgeChange`、`resolveOrientationSwitch`、`computeWidthResize`、`computeVerticalHeightResize` |
| 屏幕拾取、窗口归属（防自抢/双窗口）、胶囊分类与 `atp.ctx/1` 路由树 | `apps/desktop/src-tauri/src/pick/mod.rs`<br>`apps/desktop/src-tauri/src/pick/context_tree.rs`<br>`apps/desktop/ui/src/capsuleFormat.ts`<br>`apps/desktop/ui/src/components/PickPillStrip.tsx` | `resolve_root_window_at`、`resolve_owner_document_window`、`is_popup_window_class`、`is_transient_popup_window`、`is_own_bar_stage`、`build_turn_context_router`、`classify_capsule_category`、`formatCapsulePresentation`、`PickPillStrip` |
| 原生 UIA6 两阶段 1-RPC 接地、交互提升、视觉抗污染、同步语义与 Chained Selector | `apps/desktop/src-tauri/src/pick/uia_fast.rs`<br>`apps/desktop/src-tauri/src/pick/uia_logic.rs`<br>`apps/desktop/src-tauri/src/pick/enricher.rs`<br>`apps/desktop/src-tauri/src/pick/scout.rs`<br>`apps/desktop/src-tauri/src/pick/profile.rs`<br>`apps/desktop/src-tauri/src/pick/fusion.rs`<br>`apps/desktop/src-tauri/src/pick/grounding.rs`<br>`apps/desktop/src-tauri/src/pick/probe.rs`<br>`apps/desktop/src-tauri/src/pick/hitmap.rs`<br>`apps/desktop/src-tauri/src/pick/blue_selection.rs` | `FastUiaSession`、`warmup_thread_local_session`、`inspect_point_cached_outcome`、`is_same_uia_element`、`is_light_transparent_wrapper`、`is_plausible_visual_control_rect`、`record_uia_native_hit`、`clear_auto_wake_omniparser`、`is_ocr_eligible_control_rect`、`resolve_tap_label_non_empty`、`select_stable_class_token`、`build_chained_selector`、`fuse_uia_and_visual_candidates` |
| 5 套皮肤渲染与透明窗液态玻璃背景折射 | `apps/desktop/ui/src/brandThemes.ts`<br>`apps/desktop/ui/src/liquidGlassEngine.ts`<br>`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`<br>`apps/desktop/ui/src/index.css`<br>`apps/desktop/src-tauri/src/window.rs`<br>`apps/desktop/src-tauri/src/backdrop_stream.rs` | `getBrandTokens`、`generateDisplacementMap`、`buildBackdropFilterCss`、`buildRefractionLayerFilterCss`、`LiquidGlassSvgDefs`、`capture_stage_desktop_backdrop`、`start_stage_backdrop_refresher`、`StageBackdropRefreshTracker`、`BackdropRefreshAction`、`start_realtime_backdrop_stream`、`phys_rect_to_stage_roi_dip`、`clamp_dxgi_roi_to_tex`、`encode_backdrop_frame_packet`、`parseBackdropFramePacket`、`computeCanvasSliceSourceRect`、`BackdropStreamBackpressure` |
| 主输入栏（横版 / 竖版）与 7 列 / 2 级控制面板 | `apps/desktop/ui/src/DesktopBarApp.tsx`<br>`apps/desktop/ui/src/harnessSyncPolicy.ts`<br>`apps/desktop/ui/src/components/FourSchemes.tsx`<br>`apps/desktop/ui/src/components/SixColumnPanel.tsx`<br>`docs/HARNESS_SYNC_MATRIX.md` | `DesktopBarApp`、`getColumnSyncPolicy`、`getHarnessFooterSyncHint`、`SchemeHorizontalBar`、`SchemeVerticalDock`、`SixColumnPanel` |
| Codex 工作区/会话同步、文件监听与边界红线 | `docs/CODEX_INTEGRATION_BOUNDARY.md`<br>`apps/desktop/src-tauri/src/codex_watch.rs`<br>`apps/desktop/src-tauri/src/harness/catalog.rs`<br>`apps/desktop/src-tauri/src/harness/executors.rs` | `start_codex_state_watcher`、`load_codex_sqlite_projects`、`sync_codex_thread_to_global_state`、`run_codex_app_server_turn_in_medium` |
| DeepSeek Harness (DSH) 鉴权 Cookie、会话列表与发送 | `apps/desktop/src-tauri/src/harness/dsh_api.rs`<br>`apps/desktop/src-tauri/src/dsh.rs` | `resolve_cookie`、`collect_live_dsh_launch_candidates`、`load_catalog`、`start_dsh_turn`、`DshTurnTarget` |
| Antigravity / Claude Code 本机同步与 ACP 执行 | `apps/desktop/src-tauri/src/antigravity_watch.rs`<br>`apps/desktop/src-tauri/src/harness/local_options.rs`<br>`apps/desktop/src-tauri/src/harness/transcript.rs`<br>`apps/desktop/src-tauri/src/acp.rs`<br>`apps/desktop/src-tauri/src/harness_sync.rs` | `start_antigravity_state_watcher`、`parse_antigravity_state_last_model`、`load_antigravity_options_local`、`register_antigravity_workspace`、`call_conversation_service_create` |
| WebCodex-MCP 网页端适配、项目内镜像桥接与扩展原生直注 | `apps/desktop/src-tauri/src/webcodex.rs`<br>`apps/desktop/ui/src/tauriBridge.ts`<br>`apps/desktop/ui/src/components/SixColumnPanel.tsx` | `list_projects`、`inspect_bridge_status`、`restart_bridge`、`list_extension_ai_tabs`、`mirror_router_to_project`、`deliver_via_extension_bridge`、`getWebCodexBridgeStatus`、`restartWebCodexBridge` |
| 系统托盘菜单、自动检查更新、独立设置窗口与快捷对话 | `apps/desktop/src-tauri/src/tray.rs`<br>`apps/desktop/src-tauri/src/updater.rs`<br>`apps/desktop/src-tauri/src/notify.rs`<br>`apps/desktop/src-tauri/capabilities/settings-local.json`<br>`apps/desktop/ui/src/SettingsWindowApp.tsx` | `setup_tray`、`check_for_updates_blocking`、`download_and_stage_update_exe`、`show_windows_toast`、`mergeDefaultQuickRows` |
| 全盘瞬时秒搜（Listary 分页 / 打字默认直出）与 SolidWorks / Office 专项适配 | `apps/desktop/src-tauri/src/search.rs`<br>`apps/desktop/src-tauri/src/everything_ipc.rs`<br>`apps/desktop/ui/src/quickSearchLogic.ts`<br>`apps/desktop/ui/src/useInlineQuickSearch.ts`<br>`apps/desktop/ui/src/components/QuickSearchPanel.tsx`<br>`apps/desktop/src-tauri/src/pick/adapters/`<br>`apps/desktop/src-tauri/src/pick/office_flow.rs`<br>`apps/desktop/src-tauri/src/broker.rs` | `SearchEngine`、`query_paged`、`compute_usn_poll_interval_secs`、`should_allow_fuzzy_fallback`、`build_explorer_reveal_args`、`QuickSearchPanel`、`useInlineQuickSearch`、`normalizeInlineSearchQuery`、`solidworks.rs`、`pick_excel_range_com`、`pick_ppt_elements_in_rect_com`、`filter_ppt_shapes_for_drag`、`try_execute_office_drag_pick`、`execute_ps51_local` |
| EXE 直接启动残留清理、孤儿 WebView2 锁回收与提权保护 | `apps/desktop/src-tauri/src/process_guard.rs`<br>`apps/desktop/src-tauri/src/elevation.rs` | `cleanup_stale_processes_on_direct_launch`、`classify_candidate_process`、`should_kill_webview_process`、`build_elevated_relaunch_args`、`try_relaunch_elevated`、`spawn_medium` |
| 持久化配置与 Tauri 命令注册 / ACL 权限 | `apps/desktop/src-tauri/src/config.rs`<br>`apps/desktop/src-tauri/src/lib.rs`<br>`apps/desktop/src-tauri/build.rs`<br>`apps/desktop/src-tauri/capabilities/bar-local.json`<br>`apps/desktop/src-tauri/capabilities/overlay-local.json` | `AppConfig`、`AppSettingsPatch`、`generate_handler!`、`AppManifest::commands` |
| 单文件自包含打包、运行期自释放、`--uninstall` 与 DSH 独立 Bundle | `apps/desktop/src-tauri/src/runtime_bundle.rs`<br>`apps/desktop/src-tauri/src/plugin_sync.rs`<br>`apps/desktop/src-tauri/build.rs`<br>`scripts/build-single-exe.mjs`<br>`scripts/runtime-assets.lock.json` | `ensure_runtime_helpers_extracted`、`resolve_runtime_helper`、`uninstall_all`、`ensure_dsh_plugin_synced`、`extract_gz_asset_if_needed`、`ensure_start_menu_shortcut`、`pick_best_initial_harness`、`maybe_auto_enable_codex_bridge` |

---

## 2. 目录结构地图

```text
anything-to-prompt/
├── AGENTS.md                           # 团队/会话工作约定（三阶段流程、FIX_HISTORY、产物规则）
├── package.json                        # 根脚本：postinstall / dev / build / build:release / lint / test / verify:bundle / check / gate / gate:docs
├── scripts/
│   ├── build-ui-bundle.mjs             # 跨平台 UI 依赖安装、开发预览与单文件 bar-ui.html 构建脚本（兼容 cmd.exe）
│   ├── build-single-exe.mjs            # 单文件自包含发行版构建脚本：校验锁表并编译内嵌 gzip 资产（atp-codex-bridge + gozd）进 anything-to-prompt.exe
│   ├── runtime-assets.lock.json        # 外部 runtime 二进制（gozd.exe）SHA-256 与字节大小锁定清单
│   ├── run-ui-tests.mjs                # 自动发现 apps/desktop/ui/src/**/*.test.{ts,tsx} 并以本地 tsx 运行单测
│   ├── verify-ui-bundle.mjs            # 防漂移校验：验证 bar-ui.html 包含全部 14 项关键 UI 标记、零 PII/woff/模拟器泄漏、配置/源码 mtime 与体积预算
│   ├── verify-completion-gate.mjs      # 每次完工硬门禁（零 DEP0190）：校验活文档顶条格式、全仓无死链、UI 产物、双 tsconfig、前后端单测及脚本语法
│   ├── install-*.ps1                   # 伴随插件与 Office/SolidWorks MCP 安装脚本（纯 ASCII、暂存独立 DSH Bundle，不直写 ~/.dsh/profiles/web/）
│   └── test-install-scripts.ps1        # 安装脚本离线沙盒 characterization 测试套件（含 Windows PowerShell 5.1 AST 校验）
├── docs/
│   ├── CODEBASE_INDEX.md               # 本文件：架构地图与快速定位索引
│   ├── ADR.md                          # 关键架构决策记录（ADR-001 ~ ADR-026）
│   ├── HARNESS_SYNC_MATRIX.md          # 四大 Harness 六列设置同步权威矩阵与 UI 提示规范
│   ├── FIX_HISTORY.md                  # 每个发布级修复的症状、根因、改动符号与回滚方法
│   ├── ROADMAP_NEXT.md                 # 下一阶段演进路线图（v0.13.0–v0.14.x 里程碑、覆盖率计划与待业主决策清单）
│   ├── CODEX_INTEGRATION_BOUNDARY.md   # Codex 实测能力矩阵与硬性红线
│   ├── FONT_LICENSES.md                # 5 套皮肤内嵌商业合规字体清单
│   ├── BUG_REPORT_*.md                 # 含截图历史缺陷报告（关联 docs/bug-reports/）
│   └── archive/                        # 已完结纯文本历史文档归档（audits / plans / requirements / bug-reports / ANTI_AMNESIA_HANDOFF.md）
├── packages/anything-to-prompt/        # DSH 0.2.3+ 伴随插件（lib/index.js 发现与伴随拉起 + lib/client.js uiWorkspace 深链 + docs/DETAIL.en.md）
└── apps/desktop/
    ├── src/bar-ui.html                 # 【已提交产物】Single-file UI 包，Rust include_str! 嵌入
    ├── ui/src/                         # React 19 + TypeScript + Tailwind v4 前端源码
    │   ├── main.tsx                    # 入口：?mode=desktop 挂 DesktopBarApp，否则挂预览台 App
    │   ├── DesktopBarApp.tsx (+test)   # 桌面主控：生命周期桥、热区上报、每 Harness 上次对话记忆、IME 输入去抖、Harness 会话编排
    │   ├── dockStateLogic.ts (+test)   # 纯函数停靠/方向/热区/任务栏/调尺寸几何引擎
    │   ├── capsuleFormat.ts (+test)    # 纯函数 10 类拾取胶囊两级文案格式化 + 视口钳位定位
    │   ├── liquidGlassEngine.ts (+test)# 纯函数 inset-SDF 折射图、果冻弹簧、安全滤镜链拼装
    │   ├── brandThemes.ts (+test)      # 5 品牌 × 5 皮肤 × 明暗共 50 组 Token
    │   ├── commandMatrix.ts            # SchemeId / HarnessMatrixDef / 空态实时目录构造
    │   ├── harnessSyncPolicy.ts (+test)# 纯函数 4 家 Harness × 6 列统一同步策略与底栏提示
    │   ├── motionConfig.ts (+test)     # 停靠动效时长/阻尼/尺寸与 2px 收起态细线视觉常量（含 motionConfig.test.ts）
    │   ├── quickSearchLogic.ts (+test) # 纯函数 Listary 分页秒搜逻辑：前缀剪枝/长句收敛/键盘命令/回退胶囊（含 quickSearchLogic.test.ts）
    │   ├── useInlineQuickSearch.ts     # 主输入框默认直出秒搜 Hook（40ms 防抖、IME 保护、无命中自动隐身）
    │   ├── harnesses.ts                # 共享类型（HarnessId / PickCapsuleCategory / PickAttachment / ChatTurn）
    │   ├── inlineComposerModel.ts (+test) # 行内胶囊分段模型、Bidi/控制符净化与 `[DSB-PICK #N]` 语序序列化
    │   ├── tauriBridge.ts (+test)      # 强类型 Tauri invoke + 同步生命周期桥声明（含 __ATP_BACKDROP_PING__）与契约单测
    │   ├── overlay.test.ts             # apps/desktop/src/overlay.js 离线沙箱 characterization 单测
    │   ├── index.css                   # 5 套皮肤样式、透明窗折射背景层与滚动条/Markdown 样式
    │   ├── App.tsx                     # 浏览器多方案预览工作台（配合 DockMotionSimulator）
    │   └── components/
    │       ├── DockMotionShell.tsx     # 全屏舞台停靠壳：2px 低存在感贴边细线把手、三段紧凑药丸、拖拽吸附、四边调尺寸
    │       ├── FourSchemes.tsx         # 横版悬浮条 (SchemeHorizontalBar) & 竖版侧栏 (SchemeVerticalDock，独立主题滚动条)
    │       ├── QuickSearchPanel.tsx    # Listary 风格全盘秒搜真分页面板（inlineMode 默认随主输入浮现/归零自隐、滚轮&PgDn 翻页 / 引用&打开&定位）
    │       ├── SixColumnPanel.tsx      # 7 列横向 / 2 级竖向设置面板（含 Codex 边界与拾取开关）
    │       ├── PickPillStrip.tsx       # 拾取胶囊条与共享胶囊皮肤/悬浮详情卡组件（供历史消息与弹出预览复用）
    │       ├── InlineCapsuleComposer.tsx # 主输入框内嵌胶囊编辑器（contentEditable + createPortal + IME 保护 + `[DSB-PICK #N]` 原位绑定）
    │       ├── LiquidGlassSvgDefs.tsx (+test)  # 动态挂接 SVG feDisplacementMap、IME/输入期帧节流与 60fps 屏幕坐标桌面折射层
    │       ├── HarnessRuntime.tsx      # @assistant-ui/react 外部存储适配器
    │       ├── CompanyLogos.tsx        # 四大 Harness 官方矢量标
    │       └── DockMotionSimulator.tsx # 浏览器预览壳
    └── src-tauri/src/                  # Rust + Tauri v2 + Win32 原生后端
        ├── main.rs / lib.rs            # 启动入口、Tauri 命令注册、AppShared 状态、事件总线分发、STA 模态守卫与托盘控制
        ├── runtime_bundle.rs           # 单文件内嵌助手自释放（runtime/gozd.exe + runtime/atp-codex-bridge.exe）、旧残留清理、--uninstall 全量卸载与首次静默自动配置
        ├── plugin_sync.rs              # 将 @local/anything-to-prompt DSH Bundle 原子暂存至 %LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt\（禁止直写 ~/.dsh/profiles/web/）
        ├── bin/atp_codex_bridge.rs     # Codex app-server 透明 stdio ↔ 认证环回 WebSocket 共享桥接二进制（ADR-018）
        ├── process_guard.rs / elevation.rs # 直接启动残留进程与孤儿 WebView2 锁清理、UAC 提权重拉与中权子进程派发
        ├── config.rs                   # AppConfig 原子持久化（MoveFileExW，含 vertical_height / hide_bar_during_pick / allow_self_pick）
        ├── win32_util.rs               # Win32 基础工具（UTF-16 转换、窗口标题、usize 对齐 SID 查询）
        ├── broker.rs                   # 高权主进程 ↔ 中权子进程命名管道代理与 Overlapped 超时流式管道（OneshotReadPipe）
        ├── window.rs                   # Gen-3 全屏透明舞台、实测任务栏、60Hz 热区穿透轮询、桌面背景截图
        ├── backdrop_stream.rs          # 方案 A：DXGI Desktop Duplication 主引擎 + GDI ROI 兜底 + ATPB v1 36B 实时帧流
        ├── hooks.rs                    # WH_KEYBOARD_LL / WH_MOUSE_LL、8ms 物理 Ctrl 状态机、弹窗守卫
        ├── state.rs                    # 状态机枚举与边界条件
        ├── tray.rs                     # 系统托盘图标与精简右键菜单（更新/设置/维护）
        ├── updater.rs                  # GitHub Releases 启动自动查更与一键下载替换
        ├── notify.rs                   # Windows 原生右下角 Toast 通知
        ├── captures.rs                 # Win32 BitBlt / PrintWindow 截屏与红蓝双图标注落盘
        ├── codex_watch.rs              # Win32 ReadDirectoryChangesW 监听 ~/.codex 变更（零轮询）
        ├── antigravity_watch.rs        # Win32 ReadDirectoryChangesW 监听 ~/.gemini 变更（零轮询 + 回声抑制）
        ├── acp.rs                      # Antigravity ACP 探测与会话执行
        ├── harness_sync.rs             # Hooks / Sidecar 命名管道总线与 ConversationService CreateConversation
        ├── dsh.rs                      # DSH 本地实例扫描、PID 映像校验与进程拉起
        ├── search.rs / goz_ipc.rs / everything_ipc.rs # 错峰 Tier1 预热 + 开源 goz 全盘 IPC 桥接（替换自研 USN）+ Everything 兜底 + 中权定位
        ├── pick/                       # 屏幕拾取引擎（UIA6、红蓝笔迹、SolidWorks、Office、Hover-Diff）
        │   ├── uia_fast.rs             # 原生 IUIAutomation6 批量缓存、超时恢复、UWP 穿透、光标信号、Chromium 唤醒
        │   ├── uia_logic.rs            # 纯逻辑：逻辑深度钻取、交互父级提升、视口裁剪、浏览器 IsOffscreen 豁免
        │   ├── fusion.rs               # 纯逻辑：UIA-first + IoU<0.30 视觉补盲、NMS、标签借用与阅读序编号
        │   ├── adapters/               # Office / SolidWorks / Browser CDP+Fiber (`browser_cdp.rs` + `web_source_locate.rs`) 专精适配器
        │   ├── tree_snapshot.rs        # 精简缩进 UIA 上下文树、冗余节点裁剪、[ref=eN]（含 Auto-SoM 索引）与重复兄弟 [nth=K] 消歧
        │   ├── context_tree.rs         # `atp.ctx/1` 单顶层路由树 (`router.json`) 与按需叶子分皿落盘 (`semantic/cua/env.json`)
        │   ├── frozen_session.rs       # P1-3 瞬态弹窗/菜单冻结帧采集与命中回查
        │   ├── redaction.rs / annotation_store.rs # P1-4 敏感凭据自动脱敏与 MCP 批注状态闭环台账 (`annotations.json`)
        │   ├── hitmap.rs / self_heal.rs / office_flow.rs # 视觉网格聚类（wps-slide-thumbs）、进程自愈豁免与 Office 选区/套索流程
        │   └── overlay_marks.rs        # 选择模式蓝框/红线可见性守护（切页/滚动/遮挡/缩放自动隐藏）
        ├── harness/                    # 多 Harness 纯本机目录/转录/执行/选项同步
        │   ├── mod.rs / catalog.rs     # 目录加载（Antigravity projects/*.json、Codex 只读 state_5.sqlite）
        │   ├── antigravity_bridge.rs   # Antigravity Connect-RPC 流式收发（TcpStream 主动断连/分块读取）、审批镜像、动态目录与基线锚定
        │   ├── dsh_api.rs              # DSH HTTP RPC、v1 Cookie 持久化、agentAvailable 过滤
        │   ├── codex_bridge.rs         # 环回 WS 状态发现、RFC 6455 客户端、HKCU CODEX_CLI_PATH 开关与凭证随机生成
        │   ├── executors.rs            # 各 Harness 本机流式执行（agentapi / acp / codex app-server & 共享 WS 桥接）
        │   ├── local_options.rs        # Antigravity / Codex / Claude 本机路径、选项探测与偏好原子写回
        │   ├── transcript.rs / focus.rs# 历史消息读取、会话状态还原与桌面端窗口聚焦
        └── (orchestrator / harness_registry 已于 v0.15.0 全面退役移除)
```

---

## 3. 四条核心数据流

### 3.1 窗口显隐、停靠与 60Hz 点击穿透流
```mermaid
flowchart LR
    H["hooks.rs<br/>WH_KEYBOARD_LL / 8ms 轮询"] -->|"DoubleCtrlOpen / OutsideClickHide"| D["lib.rs<br/>dispatch_state_event"]
    D -->|"push_bar_lifecycle()"| JS["window.__ATP_LIFECYCLE__<br/>DesktopBarApp.tsx"]
    JS -->|"bar_set_visibility_state(seq)"| D
    JS -->|"Mutation/ResizeObserver + RAF"| R["dockStateLogic.ts<br/>collectActiveHitRectsFromSpecs"]
    R -->|"bar_set_hit_rects"| W["window.rs<br/>STAGE_HIT_RECTS"]
    W -->|"60Hz GetCursorPos"| P["start_stage_hit_poller<br/>直写 GWL_EXSTYLE WS_EX_TRANSPARENT"]
    P -->|"外移 >=260ms"| JS
```

### 3.2 拾取归属（防自抢）与两级胶囊流
```mermaid
flowchart LR
    K["双击 Ctrl 按住不松"] --> PK["pick/mod.rs<br/>resolve_root_window_at"]
    PK -->|"allow_self_pick=false 默认跳过 bar 舞台"| EXT["真实下层窗口 HWND<br/>UIA + 截图 + 4坐标接地"]
    EXT -->|"classify_capsule_category"| EV["push_bar_lifecycle('pick-captured')<br/>含 category / categoryLabel / summary"]
    EV --> APP["DesktopBarApp.tsx<br/>保留 seq + 分类 + 摘要"]
    APP --> FMT["capsuleFormat.ts<br/>formatCapsulePresentation"]
    FMT --> UI["PickPillStrip.tsx<br/>默认: 分类 #N · 悬停: data-atp-hit=popup 详情卡"]
```

### 3.3 多 Harness 实时同步与执行流
```mermaid
flowchart LR
    subgraph Codex
      CW["codex_watch.rs<br/>ReadDirectoryChangesW"] -->|"codex-state-changed"| APP2["DesktopBarApp.tsx"]
      CAT["catalog.rs<br/>只读 state_5.sqlite projects"] --> APP2
      EXE["executors.rs<br/>app-server / 遇锁降级 codex queue"] -->|"__DSB_HARNESS_EVENT__"| APP2
    end
    subgraph DSH
      DA["dsh_api.rs<br/>v1 Cookie 持久化 + agentAvailable 过滤"] --> APP2
    end
    subgraph AGY_CLAUDE["Antigravity / Claude（本机）"]
      AW["antigravity_watch.rs<br/>ReadDirectoryChangesW"] -->|"antigravity-state-changed"| APP2
      HS["harness_sync.rs<br/>__DSB_HARNESS_SYNC__ + ConversationService"] --> APP2
      ACP["acp.rs / local_options.rs"] --> APP2
    end
```

### 3.4 透明桌面窗 5 套皮肤与液态玻璃实时穿透流（方案 A）
```mermaid
flowchart LR
    SHOW["DesktopBarApp<br/>data-atp-backdrop-wanted=1"] -->|"bar_capture_desktop_backdrop(active?:bool)"| CAP["backdrop_stream.rs<br/>DXGI Desktop Duplication + GDI ROI 兜底"]
    CAP -->|"2x2 盒式降采样 + ATPB v1 36B + RGBA"| PROTO["lib.rs atpbackdrop 协议<br/>http://atpbackdrop.localhost/frame/{seq}"]
    PROTO -->|"__ATP_BACKDROP_PING__(seq) 单并发背压"| LG["LiquidGlassSvgDefs.tsx<br/>sharedCanvas -> .liquid-refract-canvas"]
    LG -->|"filter: url(#atp-lg-N_filter) + 回退 --atp-backdrop-url"| SURF["玻璃壳层<br/>标准 backdrop-filter 不为 none"]
```

---

## 4. 前后端 IPC 契约速查

### 常用 Tauri `invoke` 命令（定义在 `lib.rs`，同步登记在 `build.rs` 与 `capabilities/bar-local.json` / `capabilities/overlay-local.json`）
- **窗口与舞台**：`bar_set_hit_rects`、`bar_set_visibility_state`、`bar_focus_window`、`bar_get_monitor_metrics`、`bar_capture_desktop_backdrop(active?: bool)`、`http://atpbackdrop.localhost/frame/{seq}` 自定义协议、`bar_report`、`overlay_compose_done`
- **Harness 读写**：`harness_get_active`、`harness_set_active`、`harness_list_available`、`harness_load_catalog`、`harness_list_options`、`harness_load_messages`、`harness_session_state`、`harness_session_running`、`harness_sync_prefs`、`build_turn_context_router`、`harness_send_message`、`harness_cancel_turn`、`harness_respond_approval`、`harness_register_workspace`、`harness_dispose_session`
- **全盘秒搜**：`quick_search_query`（支持 `offset` / `limit` / `kind` 真分页）、`quick_search_status`、`quick_search_build_capsule`、`quick_search_open_path`（支持 `reveal` 目录定位）、`quick_search_refresh`
- **配置与系统**：`app_get_settings`、`app_update_settings`、`app_settings_action`、`app_pick_folder`

### Rust → Frontend 同步事件（`window.__ATP_LIFECYCLE__`，启动前暂存 `window.__ATP_PENDING_LIFECYCLE__`）
- `double-ctrl` / `outside-click` / `single-ctrl` / `tray-toggle`
- `cursor-left` / `cursor-entered` / `stage-resynced`
- `pick-captured` / `codex-state-changed` / `antigravity-state-changed` / `dock-edge` / `vertical-mode` / `reset-center`

### Rust → Frontend 钩子/转录与流式输出
- `window.__DSB_HARNESS_EVENT__`: `"session"` | `"delta"` | `"replace"` | `"tool"` | `"approval_request"` | `"completed"` | `"error"`
- `window.__DSB_HARNESS_SYNC__`: 外部 Harness Hook / Transcript Tail 实时会话同步负载

---

## 5. 硬性红线与 9 条历史避坑铁律

1. **禁止在全舞台窗调用 `bar_win.set_ignore_cursor_events()` 或 GDI `SetWindowRgn`**：`tao` 会误清 `WS_VISIBLE` 导致 107–187ms 闪烁；必须通过 `window.rs` 直改 `GWL_EXSTYLE`（`set_stage_ignore_cursor`）。
2. **四大 Harness 六列同步边界与前端一致提示（见 [`docs/HARNESS_SYNC_MATRIX.md`](HARNESS_SYNC_MATRIX.md)）**：禁止外写 Codex `state_5.sqlite` 的 `projects` 表；Antigravity 与 Codex 已有桌面对话的模型/等级/授权均采用统一紧凑列头徽标（`双向`/`新对话`/`只读`）+ 禁用不可写项 + 单行底栏引导，绝不在窄列内堆砌多行警告框。
3. **全舞台生命周期严格隔离**：`lib.rs:dispatch_state_event` 在 `is_full_stage_bar_active()` 分支末尾以 `_ => return` 收尾，严禁 `StateEvent::Submitted` 等事件穿透落入旧版 `AppStateMachine::apply` 清零 `bar_visible`。
4. **任何悬停展开/浮层元素必须标注 `data-atp-hit="popup"`**（或 `drag-handle`）；否则 60Hz 热区轮询会判定鼠标离开并触发 `cursor-left` 误收起。
5. **禁止在 `backdrop-filter` 里把 `url(#svg)` 放进滤镜链**：WebView2/Chromium 会整链丢弃导致 `getComputedStyle(el).backdropFilter === "none"`；SVG 折射只能写在独立底层元素的标准 `filter:` 上。
6. **修改任何 UI 源码后必须跑 `npm run build` 更新并提交 `apps/desktop/src/bar-ui.html`**：Rust 用 `include_str!` 嵌入该文件，漏重建或错版本打包会导致交付旧界面（提交前跑 `npm run check` 自动拦截）。
7. **新增 Tauri 命令必须四处同步**：`lib.rs`（`#[tauri::command]` + `generate_handler!`）、`build.rs`（`AppManifest::commands`）、`capabilities/bar-local.json`、`capabilities/overlay-local.json`（由 `lib.rs` 单测强制校验全部 31 项活跃命令与两份最小权限 capability 1:1 精确一致且互不重叠）。
8. **拾取归属默认跳过 ATP 全舞台窗**：`allow_self_pick` 默认 `false`，`pick/mod.rs` 三阶段均检查 `is_own_bar_stage`，禁止无条件返回 `BAR_HWND_RAW`。
9. **每个进入发布的修复必须在 `docs/FIX_HISTORY.md` 追加可回滚记录**，结构/决策变更须同步更新 `docs/CODEBASE_INDEX.md` 与 `docs/ADR.md`，并在完工前跑通 `npm run gate`。

---

## 6. 一键校验与构建命令卡

```bash
# 【完工硬门禁】活文档完整性 + 无死链 + bar-ui.html 一致性 + TS + 前后端单测
npm run gate

# 仅校验文档与产物门禁（跳过耗时单测，不能替代最终 npm run gate）
npm run gate:docs

# 前端类型检查 + 全部前端单测（含胶囊、停靠、液态玻璃、5 套皮肤）+ bar-ui.html 防漂移校验
npm run check

# 重新打包单文件 UI 并同步到 apps/desktop/src/bar-ui.html
npm run build

# Rust 后端全量单元测试
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib

# 编译桌面 Release 产物（完整单文件自包含，内嵌 runtime/gozd.exe 与 runtime/atp-codex-bridge.exe）
npm run build:release

# 仅编译桌面主程序裸二进制（不含内嵌运行时，用于快速本地增量调试）
cargo build --manifest-path apps/desktop/src-tauri/Cargo.toml --release
```
