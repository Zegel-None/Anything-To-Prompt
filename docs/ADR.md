# Architecture Decision Records (ADR)

> **约定**：只记真正改变系统边界、进程/窗口模型或持久化协议的关键决策，保持简短可查。索引见 [`docs/CODEBASE_INDEX.md`](CODEBASE_INDEX.md)，回滚清单见 [`docs/FIX_HISTORY.md`](FIX_HISTORY.md)。

---

## ADR-001 · Gen-3 全屏透明舞台窗口 + 60Hz 热区直改 `GWL_EXSTYLE`

- **日期**：2026-11-29
- **状态**：已采纳（现行）
- **背景**：弹窗、菜单、拖拽与四边停靠切换频繁触发 `SetWindowPos` / GDI `SetWindowRgn` 或 `bar_win.set_ignore_cursor_events()`，导致 `tao` 内部 `WindowFlags` 异步剥离 `WS_VISIBLE`，出现 107–187ms 闪烁与点击穿透卡死。
- **决策**：保持单一全屏透明 DirectComposition 舞台窗（`window.rs`），由 React 在全屏舞台内渲染四边停靠、手柄与浮层并上报精确命中矩形（`bar_set_hit_rects`），后端 60Hz 轮询仅直接修改 Win32 `GWL_EXSTYLE` 的 `WS_EX_TRANSPARENT`，并通过 `WM_STYLECHANGING` 子类保护 `WS_VISIBLE`。
- **后果与红线**：禁止在全舞台窗口上再调用 `bar_win.set_ignore_cursor_events()` 或 GDI `SetWindowRgn`（`lib.rs::bar_report` 的 `"layout"`/`"plugin_not_loaded"` 分支亦通过 `should_apply_legacy_bar_layout` 强制拦截）；所有独立悬停浮层必须标注 `data-atp-hit="popup"`。

---

## ADR-002 · 透明 WebView2 液态玻璃采用屏幕对齐快照 + 临时 `WDA_EXCLUDEFROMCAPTURE` + 标准 `filter:`

- **日期**：2026-12-02
- **状态**：已演进（桌面实时背景主路径已由 ADR-014 替代，保留为首帧与浏览器预览兜底）
- **背景**：Windows 11 透明 WebView2 的 CSS `backdrop-filter` 无法读取底层桌面窗像素，且 Chromium 会丢弃包含 `url(#svg)` 的 `backdrop-filter` 整链；同时默认为兼容录屏/远程桌面设 `hide_from_screen_capture = false`，导致拖拽触发 `capture_stage_desktop_backdrop` 时把 ATP 自身拍进底图并冻结折射错位。
- **决策**：桌面端液态玻璃在每个 `.liquid-glass-*` / `.liquid-panel-*` 内挂载 `z-index: -1` 的 `.liquid-refract-backdrop` 切片（`filter: url(#atp-lg-N_filter)`，外层保持纯标准 `backdrop-filter`）并以 60fps 同步 `-rect.left / -rect.top`；截屏前若 `WDA_NONE` 则由 RAII 守卫临时置 `WDA_EXCLUDEFROMCAPTURE` 并 `DwmFlush` 两帧，截完立即恢复原值，前端对拖拽刷新做 400ms 节流。
- **后果与红线**：禁止将 `url(#svg)` 写进 `backdrop-filter`；允许 OBS/远程桌面可见的同时绝不允许桌面背景捕获拍到 ATP 自身。

---

## ADR-003 · 纯本机多 Harness 连接架构（彻底移除远端与沙盒）

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：早期同时支持 Docker / WSL / SSH / remote HTTP 及沙盒开关，引入大量连接配置模态框、进程代理与认证状态分叉，与日常本机桌面悬浮条定位冲突。
- **决策**：彻底删除 `env.rs`、`remote.rs`、`HarnessEnvModal.tsx` 与 `HarnessConnectionProfile` 等全部远端/沙盒配置与代码，统一为零配置本机默认连接（Codex、DSH、Antigravity、Claude Code）。
- **后果与红线**：不再新增或恢复远端隧道/容器沙盒开关；所有 Harness 适配与目录探测均以本机文件系统、命名管道与本地 loopback 服务为准。

---

## ADR-004 · Antigravity ↔ ATP 本机同步与零轮询监听

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：实测表明 Antigravity Desktop（`~/.gemini/antigravity/antigravity_state.pbtxt` 的 `last_selected_agent_model: MODEL_PLACEHOLDER_M*` + `annotations/<sid>.pbtxt`）与 CLI（`antigravity-cli/settings.json`）各自记录运行态；仅读 `transcript.jsonl` 在新对话轮次前无法反映桌面切换，而 `JetboxWriteState` 又受官方限制不允许外部进程擅自改写桌面状态；此外 `conversation_summaries.db-wal` 活跃写入会触发高频目录变更。
- **决策**：
  - **AGY Desktop → ATP 实时同步**：`transcript.rs` 通过 `parse_antigravity_state_last_model` / `map_antigravity_model_placeholder` 解析 `antigravity_state.pbtxt` 的 `MODEL_PLACEHOLDER_M*` 实时同步当前模型与思考等级（如 `MODEL_PLACEHOLDER_M537` → `gemini-pro-orchestrator-neon`），配合 `annotations/<sid>.pbtxt` 实时同步权限预设与 `plan_execute`；`antigravity_watch.rs` 将 `Settings`/`Annotations`（220ms 立即推送）与 `Catalog`（2000ms WAL 冷却）解耦。
  - **ATP → AGY 同步**：修改持久化写入 `antigravity-cli/settings.json`，并在新建对话（`agentapi new-conversation --model` / `acp`）及新建工作区（`~/.gemini/config/projects/*.json` + `ConversationService/CreateConversation`）立即生效；UI 保持干净可点击，不堆叠只读警告框。
- **后果与红线**：禁止轮询；`Catalog` 冷却绝不能阻塞 `Settings` / `Annotations` 的 ~220ms 实时同步；当 `modelObj.efforts.length === 0`（如 Orchestrator 系列）且无独立等级时 `matchSessionModelAndEffort` 必须清空遗留等级。

---

## ADR-005 · Codex 工作区 SQLite 只读，对话归属仅写 `.codex-global-state.json`

- **日期**：2026-11-30
- **状态**：已采纳（现行）
- **背景**：直接向 Codex `state_5.sqlite` 的 `projects` 表插入缺少 host 关联的记录会导致 Codex 桌面端启动报 JS 异常崩溃。
- **决策**：`catalog.rs` 仅以只读方式读取 Codex 工作区与会话，ATP 对对话工作区归属仅写入 `.codex-global-state.json` 的 `thread-project-assignments`，并在 UI 层隐藏/禁用意图外写 Codex 工作区与不可生效参数的操作。
- **后果与红线**：任何代码禁止对 Codex `state_5.sqlite` 执行写操作。

---

## ADR-006 · `apps/desktop/src/bar-ui.html` 作为已提交单文件产物纳入防漂移校验与跨平台构建底座

- **日期**：2026-11-30（2026-12-05 增补跨平台构建与测试底座）
- **状态**：已采纳（现行）
- **背景**：桌面端通过 `apps/desktop/src-tauri/tauri.conf.json` 的 `frontendDist: "../src"` 打包并由 `lib.rs` 以 `WebviewUrl::App("bar-ui.html")` 加载单文件界面；历史上多次修改前端源码后遗漏重建 `bar-ui.html`，且旧版根 `package.json` / `apps/desktop/ui/package.json` 含 POSIX 语法导致 Windows 默认 `cmd.exe` 下无法直接构建，`npm run test` 依赖 `npx --yes tsx` 联网且测试文件未做 `tsc` 校验。
- **决策**：将 `bar-ui.html` 作为仓库受控单文件构建产物，统一通过跨平台 Node 脚本 `scripts/build-ui-bundle.mjs` 完成 `postinstall` / `dev` / `build:single` / `build`（含产物复制与 `dist/` 清理），通过 `scripts/run-ui-tests.mjs` 调用锁定的本地 `tsx` 自动发现全部 `*.test.{ts,tsx}`，`npm run lint` 同步校验 `tsconfig.json` 与 `tsconfig.test.json`，并用 `scripts/verify-ui-bundle.mjs` 校验标记与时间戳。
- **后果与红线**：UI 源码与 `bar-ui.html` 必须同步更新，未同步不得宣称构建或修复完成；所有根/子包构建与测试脚本必须保持 Windows `cmd.exe` 零配置可执行，禁止重新引入 POSIX shell 语法或浮动 `"latest"` / `npx --yes` 依赖。

---

## ADR-007 · 每次完工强制执行统一脚本门禁（代码索引 + 修复日志 + ADR + UI 产物 + 单测）

- **日期**：2026-12-02（2026-12-05 加固扩域与零 `DEP0190`）
- **状态**：已采纳（现行）
- **背景**：依赖人工记忆容易遗漏更新 `CODEBASE_INDEX.md`、`FIX_HISTORY.md`、`ADR.md` 或跑全测试/产物检查，久而久之文档与代码脱节、出现死链。
- **决策**：建立 `scripts/verify-completion-gate.mjs`（`npm run gate`，无 `shell: true` 零 `[DEP0190]` 告警），将以下五道检查固化为客观门禁：
  1. `G1` 活文档结构完整（含强制校验 `FIX_HISTORY.md` 顶条严格具备中文四段标题）且 `CODEBASE_INDEX.md` 中引用的仓内路径（覆盖 `apps/`、`scripts/`、`docs/`、`harnesses/`、`packages/`、`adapter-registry/`、`tools/`）全部真实存在（零死链）；
  2. `G2` `verify-ui-bundle.mjs` 通过（校验含方案 A 实时流与会话退场共 14 项标记、源码与 `index.html`/`vite.config.ts`/`package.json` mtime 及 2 MiB 体积预算告警），且改动非测试 UI 源码时 `bar-ui.html` 同步更新；
  3. `G3` 依据 Git 变更集（含 `adapter-registry/`、`apps/vision-sidecar/`、`tools/`）强制要求：`FIX_HISTORY.md`（代码改动必更）、`CODEBASE_INDEX.md` 与 `ADR.md`（结构/入口/协议改动必更）；
  4. `G4` 工作区无 `dist/`、`.old.*`、`.bak`、`.tmp` 残留；
  5. `G5` `tsconfig.json` + `tsconfig.test.json` 类型检查、前端 `npm run test` 与后端 `cargo test --lib` 全部通过。
- **后果与红线**：所有功能开发与缺陷修复交付前必须本地实跑 `npm run gate` 并全部 PASS，禁止以 `--skip-tests` 冒充完整验收。

---

## ADR-008 · 全舞台生命周期事件严格隔离与三段把手接近唤出

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：`dispatch_state_event` 在全舞台模式下对 `StateEvent::Submitted` 等未显式拦截事件落入 `_ => {}`，穿透进第一代 `AppStateMachine::apply` 将 `vis_tier` 清零并调用 `orchestrator::hide_active`，导致发送消息后 `bar_visible` 变假，停靠边缘时点击外部彻底无法收起；同时顶部三段把手常驻显示遮挡视线。
- **决策**：全舞台模式分支结尾改用 `_ => return` 彻底隔离第一代状态机，并显式处理 `StateEvent::Submitted`（仅清 `pick_counter` 与轮转截图）；停靠切边同步重报 `bar_set_visibility_state`；顶部三段式把手改为平时隐藏，仅在指针进入顶部中央紧凑感应带（`isPointerInTopHandleProximity`：`[-22px, +8px]` 纵向、居中 `halfW ∈ [72..88]px` 横向）、`22px` 紧凑把手热区、拖拽中或键盘聚焦时淡入显现（150ms 离场防抖），把手本身压薄为 `16px`（`h-4`）扁平极简三段条（左切换横竖版、中极简胶囊拖拽区、右回中准星）。
- **后果与红线**：全舞台窗口激活后禁止任何事件穿透到 `AppStateMachine::apply`；`data-atp-hit="drag-handle"` 外层居中热区需保持挂载以承接接近唤出。

---

## ADR-009 · 惰性按需 SearchEngine 与 WebView2 单环境共享（控制内存驻留）

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：启动即运行 `SearchEngine::spawn_background_indexer()`（缓存 18.6 万条全盘路径 + 8 份字符串字段与 NTFS MFT 目录树）导致主进程 `anything-to-prompt.exe` 常驻约 600 MB 内存；同时 `bar` 与并无持久状态需求的 `overlay` 各自创建独立 WebView2 `data_directory`（`strip-*` 与 `overlay-*`），拉起两套完整 Chromium Browser/GPU/Utility 子进程树，合计约 1.5 GB 工作集。
- **决策**：
  1. `search.rs` 新增 `started: AtomicBool` 与 `ensure_started()`，移除 `lib.rs` 启动期主动全盘索引，仅在首次调用 `quick_search_query` / `quick_search_refresh` 时按需触发，同时收紧 `MAX_TIER1_ENTRIES=20_000`、`MAX_TOTAL_ENTRIES=100_000` 并释放多余 `Vec` 容量；
  2. `bar_win` 与 `overlay_win` 共享同一 `strip-{tier}` WebView2 `data_directory`，合并 Browser/GPU 基础设施进程树并保留用户现有前端设置缓存。
- **后果与红线**：`overlay.html` 保持无持久化状态以安全共享目录；启动阶段禁止再无条件运行全盘文件树扫描。

---

## ADR-010 · 原生文件/目录弹窗防压底与新建对话即时内联命名

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：全舞台 `bar` 窗口以 `HWND_TOPMOST` 盖在桌面最顶层，调用 `IFileOpenDialog::Show(None)` 打开 `#32770`（「选择或新建工作区文件夹」等原生对话框）时，非置顶的系统对话框底部确认/取消按钮会被悬浮条配置面板挡住无法点击；同时点击 `+ 新建对话` 仅切选内部 `"__new__"` 槽位而不在第 3 列立即显示条目，也无法在菜单内直接自定义对话名称。
- **决策**：
  1. `window.rs` 引入 `NATIVE_MODAL_SUPPRESS_TOPMOST` 与 `lower_bar_for_native_modal`：`lib.rs` 中 `NativeModalGuard` 通过 `AtomicUsize` 引用计数（`NATIVE_MODAL_TOPMOST_DEPTH`）串行保护并发原生弹窗，在 `acquire` 时立刻将 `bar` 与可见 `overlay` 降至 `HWND_NOTOPMOST` 并启用 `WS_EX_TRANSPARENT`，在 `WM_WINDOWPOSCHANGING`、`raise_bar_topmost_noactivate`、`activate_and_focus_bar`、`focus_bar_window_foreground` 与 60Hz 热区轮询中阻断回升置顶/抢焦点；最后一个模态窗 `Drop` 归零后同步恢复 `window::raise_overlay_topmost_if_visible()` 与 `bar` 置顶前景焦点。文件/目录原生对话框均通过 `run_on_fresh_sta_thread` 在独立干净 STA 线程执行，避免复用 Tokio MTA 线程触发 `RPC_E_CHANGED_MODE`。
  2. 点击 `+ 新建对话` 时通过 `pendingSessions` / `mergePendingSessionsIntoCatalog` 立即在第 3 列顶部插入并高亮新条目，自动聚焦内联输入框（`new-session-name-input`）支持自定义对话名，留空自动回退 `"新对话"`，并在确认或首条发送时将 `title` 透传至 DSH（`session/create`）与 Antigravity（`create_conversation` / `new_conversation`）；`+ 添加工作区` 注册成功后同步做第 2 列乐观插入以免刷新前闪烁丢失。
- **后果与红线**：禁止在 `NATIVE_MODAL_SUPPRESS_TOPMOST=true` 期间把 `bar`/`overlay` 重设为 `HWND_TOPMOST`；内联命名提交需保持同步防重入（`Enter` 卸载输入框时不因后续 `onBlur` 二次创建会话）。

---

## ADR-011 · 对话延迟建档与按 Harness 能力的归档/删除生命周期

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：1）`catalog.rs` 对 Antigravity `conversation_summaries` 采用 `ORDER BY last_modified_time DESC LIMIT 120`，零步数空对话的 `last_modified_time` 为 `'0001-01-01 00:00:00+00:00'`，在活跃总库超 120 行时被全部截断隐藏；2）点击 `+ 新建对话` 后即刻调用 `CreateConversation` 会在尚未发送任何消息前于宿主留下 `Untitled Conversation`；3）各 Harness 对既有对话支持不同的退场动作（DSH `workspace/archiveSession`、Codex `thread/archive`、Antigravity 归档或 `DeleteConversation`、Claude Code 本地 `.jsonl` 删除）。
- **决策**：
  1. `load_antigravity_catalog` 将 `'0001-01-01%'` 零步数行纳入前列排序并提升上限至 240，回退取 `brain/<conv_id>` 目录 mtime 且映射 `empty: step_count <= 0`，使 ATP 与桌面端侧栏 1:1 对齐；
  2. 点击 `+ 新建对话` 仅在 ATP 本地生成可命名草稿 `__new__`（未发消息不请求宿主创建），发送首条消息时携带 `sessionTitle` 一次性落盘建会话；
  3. 第 3 列每行由 `getSessionDisposePolicy` + `harness_dispose_session` 提供一致的退场按钮：未发送草稿与 Antigravity 零步数空白对话仅展示**删除**（直接丢弃或调用 `DeleteConversation`）；既有对话按 Harness 分别对接 DSH `workspace/archiveSession`（归档）、Antigravity `UpdateConversation` 归档、Codex `thread/archive`（归档）及 Claude Code 本地 `.jsonl` 删除。
- **后果与红线**：禁止在未发送消息前预调用宿主创建空白对话；`__new__` 草稿行只能执行删除且不得向宿主发 RPC。所有新增 `#[tauri::command]` 必须在 `lib.rs`、`build.rs`（`AppManifest::commands`）、`capabilities/local.json` 与 `capabilities/remote.json` 四处同步登记（由 `lib.rs` 单元测试全量双向强校验，`remote.json` 已移除废弃 `dsh-native` 窗口，localhost origin 与命令白名单收窄待后续产品决策）；Antigravity Connect-JSON 必须规范化 `localhost:` → `127.0.0.1:` 以避免 Windows IPv6 2s 超时退回；删除/归档期间前端以 `disposedSessions`（4.5s TTL）屏蔽 `[AG-WATCH]` 回写竞争并支持失败回滚。

---

## ADR-012 · 原生 UIA6 批量缓存、交互父级提升与 UIA+视觉 IoU 融合拾取引擎

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：旧版 `pick/` 引擎每次悬停/点选触发 15–25 次独立 UIA RPC 且缺少事务超时自恢复，在 Electron/浏览器深层匿名包装层、`<button><span>` 叶节点、未唤醒的 Chromium 渲染器、UWP `CoreWindow`、无名自定义手型指针控件以及高 DPI 多模态融合场景下存在延迟波动、漏识与重复框问题。
- **决策**：在不新增外部 Rust crate、严格保持 R1 SolidWorks 零 UIA 禁令与既有数据结构/函数签名 100% 向后兼容的前提下，分 4 阶段升级纯 Rust 拾取后端：
  1. `pick/uia_fast.rs`：原生 `CUIAutomation8 -> IUIAutomation6` 单次 `CacheRequest` 批量预取标准属性 + `LegacyIAccessible*` + 9 项 Pattern 标志，开启 `ConnectionRecoveryBehaviorOptions_Enabled` 与双档事务超时（Hover `150ms` / Tap `1200ms`），配套 `RuntimeIdCycleGuard`、`FastUiaOutcome`（仅 `SessionUnavailable` 回退旧路径）、UWP `walk_root_by_pid`、0ms `GetCursorInfo`/`WM_NCHITTEST` 与 Chromium 80ms `WM_GETOBJECT` 冷却唤醒。
  2. `pick/uia_logic.rs`（零 Win32 纯逻辑）：实现匿名包装层穿透的 `DrillBudget(48/16/120)`、`evaluate_interactive_promotion` 交互父级提升（继承叶节点名）、窗口/显示器视口裁剪 + 浏览器 `IsOffscreen` 误报豁免与 `classify_hover_target_with_signals`。
  3. `pick/probe.rs` + `pick/hitmap.rs` + `pick/grounding.rs`：补齐 MSAA `state_flags` 屏外/不可见过滤、`default_action`/`shortcut` 与下拉按钮角色保真；新增 Playwright 风格 Chained Selector（`build_chained_selector` + `is_likely_dynamic_id`）写入 `computer_use_grounding:`。
  4. `pick/fusion.rs`（零 Win32 纯逻辑）+ `hitmap.rs` + `blue_selection.rs`：落地 UIA-first + `IoU < 0.30` 视觉补盲、同源 `IoU >= 0.65` NMS、原生无名元素 `IoU >= 0.50` 仅借用语义标签不偏移几何框，以及 `12px` 行容差阅读序 `som_id` 编号。
- **后果与红线**：所有新 UIA 入口函数第一行必须执行 `is_uia_forbidden_for_pid` 守卫以严守 SolidWorks 零 UIA 禁令；`EmptyOrFiltered` 结果严禁回退旧版无超时 `uiautomation` 路径；所有新增结构体字段保持 `#[serde(default)]` 确保历史 profile 与单测零破坏。

---

## ADR-013 · Hover/Tap 统一 2-Phase 1-RPC 接地内核、HitMap 抗污染与双窗口归属分离

- **日期**：2026-12-03
- **状态**：已采纳（现行）
- **背景**：实机 41 胶囊跨应用验收暴露 5 类系统性架构缺陷：Hover 与 Tap 存在可见性/超时/自拾取/COM 套间四重割裂导致“悬停无框、点击有框”；目标归属与容器下钻缺失导致弹窗/浮层失明；`SCOUT-SCHEME-B` 误对 UIA 健康应用永久开启 `auto_wake_omniparser` 并灌入无几何过滤的窄条污染 `HitMap` 与 Excel 选区；异步 OCR 补丁未同步 Bar WebView 导致 `按钮 · 识别中…` 永久卡死；瞬态弹窗 `GA_ROOT` 污染主文档窗口归属与 `win_rel`。
- **决策**：
  1. **2-Phase 统一接地内核**：`dsb-uia-hover` 启动即初始化 MTA；Phase 1 使用 9 属性轻量 `DRILL_LIGHT_PROPERTIES` + 每层 1 次 `FindAllBuildCache(TreeScope_Children)` + 有界回溯 + 1-RPC 越界浮层补救 + `EnumChildWindows` PID/HWND 归属校验；Phase 2 仅对单个胜出节点水合完整属性；`is_effectively_offscreen` 改为通用几何优先公理，Hover 与 Tap 共享同一可见性与 `allow_self_pick()` 门禁。
  2. **抗污染护栏**：`hitmap.rs` 在读写两端用 `is_plausible_visual_control_rect` 拦截窄条/分割线与巨型背景；`scout.rs` 记录原生 UIA 健康度并阻止对 UIA 健康应用永久学习 `auto_wake_omniparser`；Office 画布蓝框选区屏蔽外部视觉 `Button` 并支持起/中/终点画布判定。
  3. **同步语义闭环与稳定类名锚点**：Tap 发出胶囊前同步执行 `text_snippet → 被动 Tooltip → 局部 Windows OCR` 级联，根除 `识别中…` 占位符；`SelectorSegment` 增加经 `select_stable_class_token` 过滤的稳定控件类名（排除 Tailwind/哈希噪声）。
  4. **双窗口归属分离**：区分 `hit_root_hwnd`（`GA_ROOT` 用于控件拾取）与 `owner_root_hwnd`（`GW_OWNER`/`GA_ROOTOWNER` 用于主窗口标题、`adapter[office]` 与非负 `win_rel`）。
  5. **自审收口加固（Remediation v1）**：`build_popup_condition` 仅允许 rare `CT_MENU | CT_WINDOW | CT_TOOL_TIP` 走 `TreeScope_Descendants`（`Pane`/`List` Portal 走浅层 `TreeScope_Children`），从而安全回归 `HOVER_TRANSACTION_TIMEOUT_MS = 150ms`（严格对齐 `ADR-012` R6）；新增 `is_same_uia_element` 杜绝空 `runtime_id` 假相等；`is_ocr_eligible_control_rect` 限制 Tap 同步 OCR 包围盒上限（`<=480x160`, 面积 `<=60000`）；Tap 路径补齐 1-RPC 直接 `CT_TEXT` 子节点回读并上提语义补全至深度适配器之前；`scout.rs` 在冷启动 `scheme_b_auto_wake` 前执行 1 次快速 UIA 探活并自动调用 `profile::clear_auto_wake_omniparser` 自愈磁盘脏标记；`is_popup_window_class` 统一 Hover/Scout/Tap 弹窗判定且 `resolve_owner_document_window` 同步覆盖 `picked_hitmap` 与跨进程浮窗。
- **后果与红线**：禁止在 `dsb-uia-hover` 线程初始化 STA `uiautomation::UIAutomation::new()`；禁止对 `CT_PANE | CT_LIST` 执行 `TreeScope_Descendants` 全树枚举；禁止退回按 exe/role 白名单判断 `IsOffscreen`；严守 R1 SolidWorks 零 UIA 禁令与零前端漂移约束。

---

## ADR-014 · 液态玻璃全场景实时穿透采用 DXGI Desktop Duplication + ROI 局部裁剪 + `atpbackdrop://` 二进制流与共享 Canvas 渲染

- **日期**：2026-12-03
- **状态**：已采纳（现行 · 方案 A）
- **背景**：透明 WebView2 的 CSS `backdrop-filter` 与 SVG `feDisplacementMap` 无法直接采样 Windows DWM 桌面；此前基于前景窗句柄/坐标/鼠标左键猜测触发的整屏 JPEG 刷新无法响应视频播放、滚轮信息流、窗口化/无边框游戏及非焦点弹窗变化，且整屏 Base64 `eval` 难以低占用支撑 45~60 FPS。
- **决策**：
  1. 新增 `apps/desktop/src-tauri/src/backdrop_stream.rs`，主引擎使用 Windows 原生 `IDXGIOutputDuplication`（仅在现有 `windows` 0.62.2 crate 增开 4 个 DXGI/D3D11 标准 feature，零新第三方 crate），按 `HMONITOR` 精准绑定当前显示器，基于 DWM `AcquireNextFrame` 事件驱动与 `GetFrameDirtyRects`/`GetFrameMoveRects` ROI 求交，仅通过 `CopySubresourceRegion` 拷贝悬浮条 `STAGE_HIT_RECTS` 外扩 48 DIP 的局部区域（`MAX_STREAM_PIXELS = 120_000`）；遇到双显卡异常、RDP 或连续 `DXGI_ERROR_ACCESS_LOST` 自动降级至 `GdiRoiFallbackEngine` 局部 `StretchBlt`。
  2. 在 `lib.rs` 注册自定义协议 `atpbackdrop`（WebView2 访问 `http://atpbackdrop.localhost/frame/{seq}`），零拷贝返回固定 36 字节小端 `ATPB` v1 头 + 原始 `RGBA8888`，控制面仅推送 ~24 字节帧号 `window.__ATP_BACKDROP_PING__(seq)`；复用已授权命令 `bar_capture_desktop_backdrop(active?: bool)` 联动皮肤/显隐启停，零改动 `capabilities/`。
  3. 前端 `LiquidGlassSvgDefs.tsx` 与 `liquidGlassEngine.ts` 维护单一离屏共享 `<canvas>` 与 `BackdropStreamBackpressure` 单并发背压锁，将裁剪后的实时画布绘制到各玻璃元素 `.liquid-refract-canvas`（完全保留原有 SVG 凸透镜折射算法），浏览器预览或未收到首帧时自动回退 `--atp-backdrop-url`。
  4. **双隐私采集路径与拾取联动**：当 `hideFromScreenCapture == false`（默认）时，`backdrop_stream.rs` 使用 `BackdropCapturePrivacyMode::ZeroWdaMagnifier`（`MagnifierRoiEngine`），在不置 `WDA_EXCLUDEFROMCAPTURE` 的前提下剔除 ATP 自身窗口，确保 OBS / 录屏 / 远程桌面全程可见悬浮条且无自捕获鬼影；当 `hideFromScreenCapture == true` 时启用 `WDA_EXCLUDEFROMCAPTURE` + DXGI Desktop Duplication。拾取遮罩可见、隐藏、切走液态皮肤或原生弹窗打开时，立即暂停采集并释放守卫，保证拾取引擎与 SolidWorks/Office 零冲突。
- **后果**：视频、滚屏、无边框游戏、突现弹窗、拖窗均可 45~60 FPS 实时穿透折射；桌面静止时采集线程休眠 CPU 趋近 0%；默认配置（`hideFromScreenCapture=false`）下通过 `ZeroWdaMagnifier` 兼顾 OBS/远程桌面可见性与无自反射鬼影，仅用户主动开启防截屏隐私开关时才对系统截屏/录屏隐藏。

---

## ADR-015 · 退役插件市场与本地视觉模型、落地 Listary 分页秒搜与低存在感贴边细线

- **日期**：2026-12-05
- **状态**：已采纳（现行）
- **背景**：1）早期规划的第三方深度追踪插件市场（`adapter-registry/`、`pick/adapter_plugins.rs`、`docs/ADAPTER_PLUGIN_SPEC.md` 及 11 条 `adapter_plugins_*` 命令）与 Python 本地视觉 Sidecar（`apps/vision-sidecar/`、`pick/vision/` 及 5 条 `vision_*` 命令）在 Gen-3 中零消费，既增加重型依赖/安全攻击面，又带来持续文档与权限维护税；2）全盘瞬时搜索后端此前已有惰性索引能力，但缺少真实分页与 Gen-3 前端交互入口；3）贴边停靠收起态把手原硬编码为 4px 粗条，常驻桌面时视觉存在感偏强；4）直接双击新版 EXE 启动时可能因残留旧进程或孤儿 WebView2 目录锁导致异常。
- **决策**：
  1. **彻底退役插件市场与本地视觉模型**：删除 `adapter-registry/`、`apps/vision-sidecar/`、`pick/adapter_plugins.rs`、`pick/vision/`、`docs/ADAPTER_PLUGIN_SPEC.md` 与对应 16 条 Tauri 命令及自动生成权限文件，四端命令总数由 86 条收口至 **70 条**；`config.rs` 保持对历史配置中旧 `"vision"` 字段的静默兼容反序列化；`pick/scout.rs` 保留无模型依赖的 Branch 2A 多级菜单展开能力。
  2. **落地 Listary 风格全盘秒搜真分页**：`everything_ipc.rs` 与 `search.rs` 升级为 `QuickSearchPage`/`query_paged` 真分页契约（透传 `offset`/`limit`/`kind_filter` 并返回 `total`/`has_more`），修复 `reveal_search_path_medium` 含空格路径双参数定位；前端新增 `QuickSearchPanel.tsx` 与纯逻辑引擎 `quickSearchLogic.ts`，支持 `Ctrl+K` / 搜索按钮唤出、滚轮与 `PgDn`/`PgUp` 真分页、`Enter` 引用为胶囊、`Ctrl+Enter` 打开、`Alt+Enter` 资源管理器定位目录。
  3. **停靠收起态收敛为 `2px` 淡淡细线把手**：通过 `motionConfig.ts` 纯函数 `computeCollapsedHandleVisuals` 驱动 `DockMotionShell.tsx` 四边收起态呈现 `2px` 极细低透明度细线（同时保留宽透明交互热区与悬停/新消息微亮提示）。
  4. **EXE 直接启动残留清理**：在 `process_guard.rs` / `elevation.rs` / `lib.rs` 落地进程分类与孤儿 `msedgewebview2.exe` 锁回收，并经 `--relaunch-from-pid` 保护提权重拉链路，不误杀外部活跃宿主进程。
- **后果**：活跃维护代码与高权 Tauri 命令面显著收缩（86 → 70），全盘秒搜从后端孤岛升级为 Gen-3 完整生产功能，贴边常驻视觉干扰大幅降低，EXE 覆盖启动稳定性显著提升；同时记录业主拍板决定：**`RS-16` 后台省资源优化（隐藏态 hit poller 休眠与 DSH 按需拉起）暂缓实施**，延后至后续里程碑评估，不在本阶段改动后台唤醒与常驻轮询策略。

---

## ADR-016 · 独立双模式引导安装器（`apps/setup-wizard/`）与轻量本体零膨胀及 DSH Bundle 边界

- **日期**：2026-12-06
- **状态**：已被 `ADR-021` 取代（历史归档；源码与脚本已从主仓移除）
- **背景**：普通新手用户在首次落地 Anything-to-Prompt 全栈工作流时，不仅需要核心悬浮条，往往还希望一键配齐 DeepSeek Harness、后台窗口操控底座 `cua-driver` 以及本机已安装的 Office / WPS / SOLIDWORKS / AutoCAD 实时 MCP 服务；与此同时，进阶极简用户要求核心悬浮条保持毫秒级启动、零额外包体积膨胀且绝不擅自触碰个人 AI 客户端配置；此外，直接手改 `~/.dsh/profiles/web/package.json` 或在 profile 内跑 `pnpm add` 会覆盖破坏用户本地私有插件（如 `@local/dsh-donegate`）。
- **决策**：
  1. **物理隔离独立引导器（主程序零膨胀）**：在独立目录 `apps/setup-wizard/` 构建轻量 Tauri v2 + Rust 引导安装器 `atp-setup-wizard.exe`（配 `apps/setup-wizard/nsis/installer-hooks.nsi` NSIS 外壳与 `scripts/setup-modules/*.ps1` 模块化脚本），前端通过 `scripts/build-setup-wizard-ui.mjs` 离线联接复用 `apps/desktop/ui/node_modules` 打包为单文件 `apps/setup-wizard/src/index.html`，`apps/desktop/**` 保持 0 依赖新增、0 代码耦合。
  2. **严格双模式隔离契约**：「极简模式（`InstallMode::Minimal`）」在状态机与执行层双重加锁，仅安装 `anything-to-prompt.exe`、清理旧版异常 `ui-profiles` 缓存并可选建桌面快捷方式，严格 **0 次**调用 `HarnessRegistrar`、零第三方 MCP 安装；「开箱全能模式（`InstallMode::Full`）」通过 `SystemEnvProbe` 只读预检本机软件环境智能点亮推荐组件，支持 SHA256 强校验（不匹配立即阻断）、离线扩展包优先/降级，以及基于 `Mutex` + `Condvar` 的单步失败暂停恢复（`Retry | Skip | RollbackAbort`）。
  3. **事务级备份合并与 DSH 独立 Bundle 硬红线**：Antigravity（`mcp_config.json`）、Codex（`config.toml`，经 `toml_edit::DocumentMut` 100% 保留既有注释与格式）与 Claude Code（`.claude.json` + 只读校验 `settings.json`）统一纳入 `ConfigTransaction`（修改前生成时间戳 `.bak-<timestamp>`、全 UTF-8 无 BOM 原子写、语法校验失败或用户中止时跨文件完整回滚）；针对 DeepSeek Harness，严禁写入 `$DSH_HOME/profiles/web/`，改为在独立目录 `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\atp-ecosystem-mcp\` 生成符合规范的纯配置扩展包 `@local/atp-ecosystem-mcp`（仅可选调只读 `dsh --profile web --patch ... --dump-config` 校验），并在第 4 步完成页引导用户通过 DSH `Plugins -> Add plugin` 或 `plugin_manager(action="install_bundle")` 安全挂载，同时提供一键打开 `http://127.0.0.1:3080` 登录页与伴随拉起 ATP 悬浮条入口。
- **后果与红线**：新手获得 4 步大白话一键配齐体验，极简用户获得严格零副作用承诺，核心桌面悬浮条二进制体积与权限面零膨胀；严禁在任何安装器代码或脚本中手改 `~/.dsh/profiles/web/package.json`、`~/.dsh/profiles/web/cordis.patch.yml` 或在 profile 内执行 `pnpm add`；修改 `apps/setup-wizard/ui/src/**` 后须运行 `node scripts/build-setup-wizard-ui.mjs build` 同步更新 `apps/setup-wizard/src/index.html`。

---

## ADR-017 · 胶囊按框内余量计数、每 Harness 对话持久化与 IME 输入静默节流

- **日期**：2026-12-06
- **状态**：已采纳（现行）
- **背景**：1）删除部分胶囊后旧 `PickCounterState` 仍按单调峰值续编且前端未在 `pick-captured` 同步回报后端计数，导致序号与输入框内残留元素数量脱节；2）重启或切换 Harness 会通过 `makeDefaultSelection` 丢失上次工作区与会话；3）`FourSchemes.tsx` 外壳 `transition-all` 与 `ComposerPrimitive.Input` 固定 `h-7` 触发高频布局重算，并在输入与拼音 IME 组合期间与 DXGI 背景流、`ResizeObserver`/`MutationObserver` 及后台 `antigravity-state-changed(catalog)` 抢占主线程；4）SolidWorks 草图 `ISketch` 在 COM 上不暴露 `GetFeature` 且 WPS 演示/表格在缩略图窗格、`.Address` 重载与 `mdiClass` 画布上需专属边界守卫。
- **决策**：
  1. `PickCounterState::allocate_next` 严格按输入框现存胶囊数 `composer_count + in_flight + 1` 分配，前端在插入/移除/清零/发送时同步更新 `pickSeqRef` 与 `reportCapsulesCount`。
  2. `PersistedPrefs` 增加 `harnessSelections` 映射持久化各 Harness 的 `{ workspace, session }`，启动与切栏通过 `buildRestoredSelection` / `resolveCatalogRefreshSelection` 无损还原。
  3. 移除输入外壳 `transition-all` 与冲突 `h-7`，在 `LiquidGlassSvgDefs.tsx` 与 `DesktopBarApp.tsx` 建立 `compositionstart`/`compositionend`/输入突发静默窗口暂缓 DXGI 帧抓取与后台目录刷新，并将 `antigravity_watch.rs` 的 `CATALOG_COOLDOWN` 调至 `8000ms`（保持 `Settings`/`Annotations` `220ms` 实时推送）。
  4. SolidWorks 草图尺寸枚举改经 `doc.FeatureByName(sketch_name)` 与有界特征树兜底并匹配 `IAnnotation::GetPosition` 文本框锚区；WPS/Office 统一执行 `ppViewSlide` 安全投影、`office` `self_heal` 豁免、`mdiClass` OCR 拦截与多形态 `Address`/`Range` 回退。
  5. 针对 Antigravity 等多 `Document` Electron 应用：`uia_fast.rs::find_target_light` 若直接命中未下钻 `Window`/`Document`/`Pane` 壳层，须继续落入 `root_hwnd` 树钻取并屏蔽 `RootWebArea` 空壳截断回溯；健康 UIA 优先的 `ide`/`browser` Chromium 渲染区禁止退入 `StaticVisualHitMap` 盲切；`BarReportPayload` 前后端统一使用 camelCase 并保留 `serde(alias)` 兼容。
- **后果与红线**：禁止恢复不按输入框实际余量计数的高水位胶囊分配，禁止在全屏舞台外壳或输入框上恢复 `transition-all` / 固定 `h-7`，且继续严守 `sldworks.exe`/`blender.exe` 零 UIA 与零 `.Select()` 红线。

---

## ADR-018 · Codex 桌面端本地共享 WebSocket 协议桥接（零焦点、无单写者锁与审批/设置同步）

- **日期**：2026-12-07
- **状态**：已采纳（现行）
- **背景**：Codex 桌面端（`OpenAI.Codex`）以私有子进程方式拉起 `codex.exe app-server --analytics-default-enabled`（stdio），并对活跃会话持有 `thread-writer-locks/<threadId>.lock` 互斥锁且将模型/推理强度/权限等设置缓存在进程内存中，导致外部直接写 SQLite 无效、额外起一个 `codex app-server` 遇单写者锁降级 `codex queue`（无实时增量流与审批交互），而借道后台 UIA 点击 Codex 窗口在全屏游戏/全屏应用遮挡及最小化状态下会触发 Chromium 遮挡挂起或抢占用户焦点。与此同时，Codex 桌面端支持读取 `CODEX_CLI_PATH` 环境变量覆盖其内部拉起的 CLI 可执行文件路径，而 `codex app-server` 原生支持 `--listen ws://127.0.0.1:<port> --ws-auth capability-token --ws-token-file <path>` 多客户端共享 WebSocket 模式。
- **决策**：
  1. **轻量透明桥接二进制 `atp-codex-bridge.exe`**（`apps/desktop/src-tauri/src/bin/atp_codex_bridge.rs`）：可选通过用户级 `HKCU\Environment\CODEX_CLI_PATH`（`--atp-enable-bridge` / `--atp-disable-bridge`，带自定义路径冲突保护 `--force`）或在 ATP 面板显式开关接管 Codex 桌面端拉起的 `app-server` 子进程。非 `app-server` 调用与启动策略辅助命令（`--startup-oauth` / `--print-startup-config` / `--startup-sign-out`）经 `CREATE_NO_WINDOW` 透明透传真实 `codex.exe`；真实路径查找按「父进程句柄目录 → 用户态 AppModel 注册表 → `WindowsApps` 目录扫描 → npm / PATH」顺序执行以免疫普通 Win11 `WindowsApps` 权限限制与跨盘安装；启动 `app-server` 时将 `--mcp-launch-cwd`、`-c features.windows_sandbox_service=true` 与 `CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY` 重新补全注入，并以 `--listen ws://127.0.0.1:0 --ws-auth capability-token --ws-token-file <path>` 托管真进程（绑定 Win32 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`），若 WS 启动/握手失败则自动无感回退 `run_passthrough`。
  2. **纯本地环回握手与状态发现**（`apps/desktop/src-tauri/src/harness/codex_bridge.rs`）：采用 `BCryptGenRandom` 生成 64 位十六进制 Capability Token，原子写出 `codex-bridge.json` 与 `codex-bridge.token`，并内置严格限定的本地 RFC 6455 `ws://127.0.0.1` 客户端；`resolve_codex_exe()` 优先查 AppModel 注册表再到 `WindowsApps` 且子进程环境重置 `CODEX_CLI_PATH` 以杜绝递归。
  3. **协议层全功能直连、安装卸载闭环与降级保留**（`apps/desktop/src-tauri/src/harness/executors.rs`、`apps/desktop/ui/src/DesktopBarApp.tsx`、`apps/setup-wizard/src-tauri/src/installer.rs`、`apps/setup-wizard/nsis/installer-hooks.nsi`）：检测到存活桥接且 PID 存活时，ATP 通过共享 WebSocket 直连同一 `codex app-server` 内存实例，严格按 `threadId` 隔离通知事件，复用 `HarnessApprovalRequest` 与 `harness_respond_approval` 在 ATP 悬浮层渲染双向审批卡，仅在桥接激活时解锁 Codex 已有会话模型/等级/授权为双向，同时保留工作区只读红线与 `stdio` + `codex queue` 降级通道；引导安装器伴随部署 `atp-codex-bridge.exe`（默认不改写注册表），并在向导卸载与 NSIS 卸载钩子中安全清理指向 ATP 桥接器的 `HKCU\Environment\CODEX_CLI_PATH`。
- **后果与红线**：禁止在运行时触碰用户实时 `native_inject.rs`、禁止直接写 `state_5.sqlite` 伪造项目或会话设置、禁止任何 `SetForegroundWindow` 抢焦点行为或剪贴板改写；未获用户明确确认前，不擅自写入 `HKCU\Environment\CODEX_CLI_PATH` 或重启正在运行的 Codex 桌面端。

---

## ADR-019 · Antigravity 官方 Sidecar 协议深化、用户归因模型直传、`ADR-017` 冷却演化与卸载清理

- **日期**：2026-12-08
- **状态**：已采纳（现行）
- **背景**：1）此前 `harness_sync.rs` 调官方 `agentapi send-message` 未传 `--as-user` 与 `--model`，导致对已有桌面对话发送的消息归因错位且不能沿用用户在 ATP 面板选择的模型/推理等级；2）`config.json` 中 `sidecars["anything-to-prompt-sync/desktop-bridge"].projectId` 若指向已删除项目会令 `sidecar_manager` 拒绝拉起 Sidecar；3）`ADR-017` 时代将 `antigravity_watch.rs` 全部目录变更统一压在 `8000ms` `CATALOG_COOLDOWN`，在已有前端 `imeComposingRef`/`inputBusy` 合并窗口后可对低频目录放行、对目录库收敛；4）卸载 ATP 时需要同步清理 `anything-to-prompt-sync` 插件目录与 `config.json` `sidecars` 条目以防卸载后 Sidecar 周期报错刷日志。
- **决策**：
  1. **官方公开 CLI / Connect-RPC 正门**（`apps/desktop/src-tauri/src/harness_sync.rs`、`apps/desktop/src-tauri/src/harness/executors.rs`）：优先复用官方环境变量 `ANTIGRAVITY_AGENTAPI_EXE` 或本机 `language_server.exe agentapi`；对已有桌面对话调用 `agentapi send-message --as-user`（沿用桌面当前活动模型，仅新建对话传 `--model`）；补充 `rename_conversation`（`ConversationService/UpdateConversation`）与 `list_running_conversations`（`ConversationService/ListConversations`）；严禁通过未公开内部 RPC 越权改写桌面模型或权限状态，亦不使用 UIA/CDP 注入。
  2. **悬空 `projectId` 自愈与独立开关**（`apps/desktop/src-tauri/src/config.rs`、`harness_sync.rs`、`lib.rs`、`SixColumnPanel.tsx`）：写 `config.json` 前校验 `projectId` 在 `~/.gemini/config/projects/<id>.json` 中真实存在，失效时自动回绑最新有效工作区；增加独立配置项 `antigravity_bridge_enabled` 与面板「Antigravity 实时桥接」显式开关，启动同步及 `resync_plugins` 不再覆盖用户显式关闭。
  3. **`ADR-017` 精准演化与诚实同步边界**（`antigravity_watch.rs`、`transcript.rs`、`harnessSyncPolicy.ts`）：将 `~/.gemini/config/projects/*.json` 拆为独立 `AgChange::Projects` 走 `220ms` 即时防抖，并将 `conversation_summaries.db` `CATALOG_COOLDOWN` 由 `8000ms` 优化至 `1500ms`（前端继续保留 `imeComposingRef` / `panelOpen` / `inputBusy` 聚合防卡顿）；官方 Sidecar 解锁「工作区 / 对话」双向同步（免焦发送、重命名/归档与工作区创建），而已有桌面对话的 **「模型」「模型等级」「授权等级」保持诚实 `只读`**（`AGY→ATP` 单向实时同步，不伪造改写宿主客户端下拉框状态，切至 `+ 新建对话` 仍为 `新对话` 可写）。
  4. **跨机卸载清理闭环**（`apps/setup-wizard/src-tauri/src/installer.rs`、`apps/setup-wizard/nsis/installer-hooks.nsi`）：Rust `uninstall_atp` 通过 `remove_atp_antigravity_sidecar_from_config_json` 以 UTF-8 无 BOM 原子移除 `sidecars["anything-to-prompt-sync/desktop-bridge"]`（保留其他插件与旁路 sidecar）并清理三端 `anything-to-prompt-sync` 目录，NSIS `POSTUNINSTALL` 兜底移除 Antigravity 插件目录，严禁在 NSIS 脚本中文本硬改 JSON。
- **后果与红线**：禁止恢复不传 `--as-user` 的 `send-message` 调用、禁止在已有桌面对话「授权等级」上伪造双向可写、禁止在 NSIS 脚本中直接修改用户 `config.json`。

---

## ADR-020 · Agent-First 单顶层路由树（`atp.ctx/1`）、选项 A 视觉按需化与四大 Harness 隐藏/极简指针投递

- **日期**：2026-12-12
- **状态**：已采纳（现行）
- **背景**：1）此前拾取胶囊将全部坐标、UIA 祖先链、`version_info`、`cmdline`、`[CUA-TARGET]` 与重复双图提示硬塞进 `[DSB-PICK #N]` 文本块前置在用户指令前，既污染聊天气泡又导致多选或 SolidWorks/Office 场景下 Token 急剧膨胀；2）不同类型元素（UI 按钮、SolidWorks 3D 面/边/特征、音视频文件、Office 单元格、红线/蓝框选区）结构分散；3）Codex（`turn/start.additionalContext`）与 Claude Code（`--append-system-prompt`）原生支持对用户气泡完全隐身的后台上下文通道。
- **决策**：
  1. **统一 `atp.ctx/1` 机器原生路由树**（`apps/desktop/src-tauri/src/pick/context_tree.rs`、`lib.rs::build_turn_context_router`）：提交时按轮次落盘 `%LOCALAPPDATA%\AnythingToPrompt\captures\turn-<id>\router.json`（单行紧凑 UTF-8 JSON，全局声明一次 `policy`，省略空值，所有坐标数组化并剔除空壳祖先），按需拆分 `<id>/semantic.json`（含解析后真嵌套 `sw_target_v2` / 领域上下文）、`<id>/cua.json`（直接对齐 `cua-driver` 入参）与 `<id>/env.json`（冷诊断），并在 `router.json` 通过 `use` 标签与字节数引导 Agent 懒读取。
  2. **选项 A（视觉节点收进树内）**：截图路径（`annotated` / `clean`）统一收敛到 `router.json` 的 `nodes.visual`，提交时不再自动向对话附加两张 PNG 大图；同时扩展 `captures.rs` 目录回收与 `native_inject.rs` 从 `router.json` 回查截图路径。
  3. **四大 Harness 原生隐身/极简指针投递**（`apps/desktop/src-tauri/src/harness/executors.rs`、`transcript.rs`、`apps/desktop/ui/src/DesktopBarApp.tsx`、`inlineComposerModel.ts`）：行内标记简化为 `①`、`②`；`context_router` 附件在 Codex 走 `additionalContext["atp.context.router"]`、在 Claude Code 走 `--append-system-prompt` + `--add-dir`（用户消息零路径暴露），在 Antigravity / DSH / ACP / Universal / `codex queue` 兜底走置于用户指令末尾的 1 枚超短 `[📎 atp-context](file:///.../router.json)` 链接。
- **后果与红线**：禁止恢复在用户消息正文中堆叠 `[DSB-PICK]` 全量文本墙或默认强塞两张 PNG 附件；`turn-*` 目录必须注册进 `CaptureIndex` 并由 `remove_dir_all` 回收。

---

## ADR-021 · 单文件自包含零向导交付（`runtime_bundle`）与首次静默自动决策

- **日期**：2026-12-12
- **状态**：已采纳（现行）
- **背景**：1）多文件 `bin\` 目录（同时散落 `anything-to-prompt.exe`、`atp-codex-bridge.exe`、`atp-setup-wizard.exe`、`gozd.exe`、冗余 `goz.exe`）与多步图形化安装向导对 AI 新手构成明显使用门槛；2）若把 `atp-codex-bridge.exe` 或 `gozd.exe` 物理并死为同一进程二进制，正在运行的 Codex 桌面端会长期锁死文件导致主程序无法热更新。
- **决策**：
  1. **退役 `apps/setup-wizard/` 与单文件发行构建**（`scripts/build-single-exe.mjs`、`apps/desktop/src-tauri/build.rs`、`Cargo.toml`）：全仓彻底移除 `apps/setup-wizard/`、`scripts/build-setup-wizard-ui.mjs` 与 `scripts/setup-modules/`；通过 `npm run build:release` 将 gzip 压缩后的 `atp-codex-bridge.exe` 与 `gozd.exe`（连同 SHA-256）在编译期通过 `ATP_EMBED_RUNTIME_DIR` 内嵌进唯一分发的 `anything-to-prompt.exe`（未设该环境变量时退化为空载荷以保持 `cargo test` 零外部依赖）。
  2. **运行期静默子目录释放与清理**（`apps/desktop/src-tauri/src/runtime_bundle.rs`、`goz_ipc.rs`、`codex_bridge.rs`）：启动时先镜像主程序至 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`，再按 SHA-256 幂等解压助手到 `%LOCALAPPDATA%\AnythingToPrompt\bin\runtime\`（遇 Codex 占用锁则记录 `SkippedLocked` 跳过不崩溃），并清扫 `bin\goz.exe`、`bin\atp-setup-wizard.exe`、`bin\*.old.*` 与根目录旧副本。
  3. **零弹窗首次自动决策**（`config.rs`、`tray.rs`、`lib.rs`）：首次启动（`!initial_setup_completed`）静默创建开始菜单快捷方式、基于稳定镜像路径开启开机自启、按优先级 `antigravity > codex > claude_code > dsh` 选定运行中或已安装的默认 Harness 并持久化 `initial_setup_completed = true`（尊重用户后续手动取消）；检测到本机装有 Codex 且无自定义冲突且用户未手动关闭（`!codex_bridge_user_disabled`）时静默配置 `HKCU\Environment\CODEX_CLI_PATH` 指向 `runtime\atp-codex-bridge.exe`。
- **后果与红线**：禁止重新引入交互式多步安装向导或把冗余 `goz.exe` 放回 `bin\`；严格禁止为写入/更新 `atp-codex-bridge.exe` 或使 `CODEX_CLI_PATH` 生效而强杀或重启正在运行的 Codex 桌面端。

---

## ADR-022 · 最小权限能力隔离、单文件锁表、`--uninstall` 与 DSH 0.2.3 独立 Bundle 分发及大规模减法治理

- **日期**：2026-12-12
- **状态**：已采纳（现行）
- **背景**：全仓六维代码审计暴露出多处结构性与安全隐患：1）`capabilities/local.json` 与 `remote.json` 暴露过宽权限、UI 曾无条件打包模拟器和字面路径；2）`runtime_bundle` 缺少外部二进制 SHA-256/尺寸锁表、`SkippedLocked` 掩盖非锁 I/O 错误、`--uninstall` 入口缺失且首次同步在 `.setup()` 主链阻塞执行；3）`packages/anything-to-prompt` 仍残留已退役 Twin 路由、旧式 hash 跳转与直接改写 `~/.dsh/profiles/web/` 的行为，而 `.ps1` 安装脚本包含非 ASCII 字符串与对外部 profile 的直写；4）已退役的 `orchestrator/`、`harnesses/`、`harness_registry.rs`、`control-strip.*`、`tools/ui_overlap_gate.py` 与 41 个废弃 Tauri 命令长期滞留增大攻击面。
- **决策**：
  1. **最小权限 capability 与 IPC 收敛**（`capabilities/bar-local.json`、`overlay-local.json`、`tauri.conf.json`、`lib.rs`、`build.rs`）：拆分并收紧 `bar`（30 命令）与 `overlay`（1 命令）最小权限清单，单测强断言 `bar ∪ overlay == generate_handler!`（31 命令 1:1 一致）；收敛 `atpbackdrop://` CORS Origin 与 CSP 策略；彻底消除命令注入风险、UNC 路径穿越、剪贴板/上下文敏感到处泄漏与管道 SDDL 过宽问题。
  2. **单文件锁表与全链路卸载闭环**（`scripts/runtime-assets.lock.json`、`build-single-exe.mjs`、`build.rs`、`runtime_bundle.rs`、`tray.rs`、`lib.rs`）：锁定 `gozd.exe` SHA-256 与字节大小，`build.rs` 对失效的 `ATP_EMBED_RUNTIME_DIR` 快速失败；新增 `--uninstall` CLI 幂等清理 ATP 自有注册表项、开始菜单快捷方式、外部 Harness 插件与独立暂存 Bundle；首次配置与助手释放后置到后台线程不阻塞 hooks/托盘/DSH 监视器启动。
  3. **DSH 0.2.3+ 协议对齐与独立 Bundle 暂存**（`packages/anything-to-prompt/*`、`plugin_sync.rs`、`scripts/install-{office,solidworks}-mcp.ps1`）：宿主机仅保留 `webServer` 发现文件生命周期与 `webserver/entry-url` 联动，前端使用 `uiWorkspace.openSession()` + `layout.selectPanel(null)` + `history.replaceState`；所有插件与安装脚本严格只向 `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\*` 原子暂存独立 Bundle，绝不直接修改 `~/.dsh/profiles/web/`；`.ps1` 全文保持纯 ASCII English 并通过 Windows PowerShell 5.1 AST 校验。
  4. **大规模减法与门禁加固**：彻底移除 `orchestrator/`、`harnesses/`、`harness_registry.rs`、`control-strip.*`、`tools/`、`public/`、`metadata.json`、41 个退役 Tauri 命令、死 COM/Dose-2/Rebrush 遗留逻辑与测试 PII 路径，并升级 `verify-ui-bundle.mjs` 与 `verify-completion-gate.mjs`（含 `G5c --locked --lib --bins` 与 `G5d` JS/PS 5.1 语法门禁）。
- **后果与红线**：禁止任何构建/安装脚本或运行时代码直接修改 `~/.dsh/profiles/web/` 下的用户运行态文件；禁止在未更新 `scripts/runtime-assets.lock.json`（除非显式 `--allow-unverified-gozd`）的情况下变更内嵌 `gozd.exe`；禁止重新引入已退役的 `orchestrator` 或无对应 capability 授权的 Tauri 命令。






## ADR-023 · 单输入框的检索快照、提交确认和帧所有权

- **状态**：已实施（v0.17.0），2026-12-13。
- **背景**：本地与外部索引的排序、重叠范围不同。同步 IPC 拖延输入，错误降级改变发送内容。舞台已有鼠标钩子与目录监听，可减少空闲唤醒。
- **决策**：每次查询按来源拉取 64 个候选，首批附加最多 32 个文件夹。批内按分数、名称长度和路径排序，跨批按路径去重。总数在来源耗尽前为估计值。首屏在索引稳定时复用 2 秒，后续页面沿用同一快照，空闲 60 秒后由索引线程清理。索引更新或使用计数变化使缓存失效。单个信号量限制混合查询并行度，已过期排队请求放弃查询，等待超过 350 ms 时独立查本地索引。已开始的管道读取仍由工作线程完成。
- **决策**：路由构建转移至阻塞线程池。前端只传固定意图类别。可选 read_first 指向已生成的节点，grounding 表示定位器与边界证据，不是概率。发送确认指本地 Harness 接受请求，模型后续执行失败不会自动重发。打包失败或切换目标时停止提交。
- **决策**：舞台在热区外静止 350 ms 后按鼠标及几何事件唤醒，保留 125 ms 兜底。鼠标活动、拖动与离开确认期间保持 16 ms 检查。单个玻璃消费者取走最新帧，重复请求无可用数据时返回 204。
- **后果**：快照按批次稳定展示，不保证未加载候选的全局排序。外部服务超时时只显示本地结果。多窗口同时消费玻璃帧或多输入框并行检索时需要按窗口隔离状态。扩展字段不改变路由版本。

## ADR-024 · 快捷对话使用明确目标和独立任务归属

- **状态**：已实施（v0.17.0），2026-12-13。
- **背景**：用户通常反复使用少量跨客户端对话。切换品牌时恢复上次会话的规则无法直接表达明确的目标。旧的首屏超时回退也无法保证后续页沿用同一排序。
- **决策**：使用客户端、工作区、会话 ID 三元组。快捷切换前验证目标目录和会话状态，一次提交选择。切换中不沿用上个客户端的授权。只在显式发送且草稿未变化时调用发送路径。原生新会话在收到真实 ID 且提交已确认后记入最近。来自客户端的状态推送不改变排序。
- **决策**：收藏保留用户顺序，最近最多保留 24 个未收藏目标，默认显示 6 个。别名和引用存放在本机 quick-sessions.json，串行原子替换。搜索输入后再获取四家可见目录。后台任务按 turnId 隔离，未确认提交或当前待审批时限制切换。只在内存保留进行中的后台任务和最多 8 个已完成的后台结果。
- **决策**：搜索在每个引擎实例内限流。首屏排队最多 45 ms，混合计算等待 350 ms。超时后标记本地分页并安排首屏刷新，非首页保持原来源。goz 管道非阻塞读写共用 550 ms 预算。停滞时通过 PeekNamedPipe 区分暂时无数据和断连。已经开始的调用仍可完成。静止舞台在采样前复位唤醒标记，玻璃流恢复时失效缓存。
- **后果**：目录缺失、工作区移动或状态无法核对时不会按标题猜测。需要在全量目录重新选择。后台状态与未读提示依赖有效事件，重启后以客户端历史为准。搜索保留 Everything 和 goz 的统一相关度排序，不保证两种索引返回同一组候选。

## ADR-025 · 快捷对话提交、活动状态和存储兼容

- **状态**：已实施（v0.17.0），2026-12-13。
- **背景**：原生终态事件可能比提交响应更早到达。内存回复只保留八个已完成任务，无法同时承担未读状态管理。
- **决策**：收到终态后停止处理后续流事件。若尚未确认提交，等待同一 turnId 的响应决定是否清除草稿。拒绝、取消、目标变化仅释放对应任务。已确认的回执可用于合并迟到的历史消息。
- **决策**：按客户端、工作区和对话 ID 维护统一活动状态。本地后台任务运行期间优先处理本地事件，结束后允许外部更新。进入对话即清除未读，与回复缓存是否淘汰无关。
- **兼容**：quick-sessions.json 默认仍写原数组，支持显式对象 `{"version":1,"rows":[]}` 并保留原格式。写入前再检查磁盘格式。未知版本、未知字段和损坏文件均拒绝覆盖，避免回滚时静默丢失字段。旧构建仅识别数组，当前构建不会将原数组自动迁移为对象。
- **后果**：每次保存增加一次本地格式检查。遇到无法识别的文件时，用户需使用兼容版本打开。系统保留原文件。

## ADR-026 · WebCodex-MCP 网页端一等 Harness 与项目内 `.atp-bridge/` 镜像桥接

- **状态**：已实施（v0.17.1），2026-12-14。
- **背景**：用户在 Edge 网页版 AI Studio / Gemini 中挂载了 `WebCodex-MCP`（`127.0.0.1:7750/mcp` + `localhost:3006/sse`），其媒体门面（`webcodex-media-facade`）强制校验所有读取路径必须位于已注册项目根目录之内（`_resolve_contained_path`）。Anything-to-Prompt 生成的 `atp.ctx/1` 路由 JSON、拾取截图和跨目录文件位于 `%LOCALAPPDATA%` 或外部目录，不能被网页端直接读取。
- **决策**：
  1. 将 `webcodex` 接入为第 5 个一等 Harness，自动扫描 `%APPDATA%\webcodex\environment\project-registry\*.toml`（按注册表文件名排序依次分配 `~p1`, `~p2`, ...），并通过 `webcodex-media-facade` 回环桥（`127.0.0.1:17755`）与 `MCP SuperAssistant G` 扩展实时同步当前打开的 Gemini / AI Studio / ChatGPT / Claude 等具体 AI 标签页（`tab:<id>`）。
  2. 发送带上下文或附件的消息时，在选中项目的 `<project_root>/.atp-bridge/<turn_id>/` 下自动创建镜像目录并写入 `.atp-bridge/.gitignore`（内容 `*`），项目内原文件直接改写为相对 POSIX 路径（零拷贝），项目外文件（≤ 20 MiB）、截图与路由/叶子 JSON 镜像到该目录，并将所有路径改写为 `~pN/.atp-bridge/<turn_id>/...`；每次发送自动保留最近 `webcodex_mirror_keep_turns`（默认 12）轮并回收旧目录。
  3. 投递彻底复用 `MCP SuperAssistant G` 扩展自带的站点适配器（`adapter.insertText` + `adapter.attachMediaFiles` 原生附图 + 可选 `adapter.submitForm`），经 `127.0.0.1:17755/atp/inject` → SSE → `chrome.tabs.sendMessage` → `/atp/ack` 完成零抢焦点、零模拟键鼠、支持后台标签页的确定性注入；仅在扩展通道离线时退回剪贴板并如实提示。
  4. 复用 `app_settings_action` 提供 `webcodex_bridge_status` 与 `webcodex_bridge_restart`（后台静默调用 `mcp-ops.ps1 -Action restart -NoPause`），保持 Tauri capability 最小权限集零扩张。
- **后果**：网页端模型可直接用 `~pN/.atp-bridge/...` 读取屏幕拾取截图与结构化上下文而不突破 WebCodex 安全边界；超过 20 MiB 的项目外单文件只保留提示不拷贝；镜像目录被 `.gitignore` 屏蔽，不会污染用户 Git 状态。
