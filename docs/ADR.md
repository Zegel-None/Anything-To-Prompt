# Architecture Decision Records (ADR)

> **约定**：只记真正改变系统边界、进程/窗口模型或持久化协议的关键决策，保持简短可查。索引见 [`docs/CODEBASE_INDEX.md`](CODEBASE_INDEX.md)，回滚清单见 [`docs/FIX_HISTORY.md`](FIX_HISTORY.md)。

---

## ADR-001 · Gen-3 全屏透明舞台窗口 + 60Hz 热区直改 `GWL_EXSTYLE`

- **日期**：2026-11-29
- **状态**：已采纳（现行）
- **背景**：弹窗、菜单、拖拽与四边停靠切换频繁触发 `SetWindowPos` / GDI `SetWindowRgn` 或 `bar_win.set_ignore_cursor_events()`，导致 `tao` 内部 `WindowFlags` 异步剥离 `WS_VISIBLE`，出现 107–187ms 闪烁与点击穿透卡死。
- **决策**：保持单一全屏透明 DirectComposition 舞台窗（`window.rs`），由 React 在全屏舞台内渲染四边停靠、手柄与浮层并上报精确命中矩形（`bar_set_hit_rects`），后端 60Hz 轮询仅直接修改 Win32 `GWL_EXSTYLE` 的 `WS_EX_TRANSPARENT`，并通过 `WM_STYLECHANGING` 子类保护 `WS_VISIBLE`。
- **后果与红线**：禁止在全舞台窗口上再调用 `bar_win.set_ignore_cursor_events()` 或 GDI `SetWindowRgn`；所有独立悬停浮层必须标注 `data-atp-hit="popup"`。

---

## ADR-002 · 透明 WebView2 液态玻璃采用屏幕对齐快照 + 临时 `WDA_EXCLUDEFROMCAPTURE` + 标准 `filter:`

- **日期**：2026-12-02
- **状态**：已采纳（现行）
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

## ADR-006 · `apps/desktop/src/bar-ui.html` 作为已提交单文件产物纳入防漂移校验

- **日期**：2026-11-30
- **状态**：已采纳（现行）
- **背景**：Rust 二进制通过 `include_str!("bar-ui.html")` 内嵌界面，历史上多次修改前端源码后遗漏重建 `bar-ui.html`，导致编译交付旧 UI。
- **决策**：将 `bar-ui.html` 作为仓库受控单文件构建产物，修改 `apps/desktop/ui/src/` 后必须运行 `npm run build` 更新并用 `scripts/verify-ui-bundle.mjs` 校验标记与时间戳。
- **后果与红线**：UI 源码与 `bar-ui.html` 必须同步更新，未同步不得宣称构建或修复完成。

---

## ADR-007 · 每次完工强制执行统一脚本门禁（代码索引 + 修复日志 + ADR + UI 产物 + 单测）

- **日期**：2026-12-02
- **状态**：已采纳（现行）
- **背景**：依赖人工记忆容易遗漏更新 `CODEBASE_INDEX.md`、`FIX_HISTORY.md`、`ADR.md` 或跑全测试/产物检查，久而久之文档与代码脱节、出现死链。
- **决策**：建立 `scripts/verify-completion-gate.mjs`（`npm run gate`），将以下五道检查固化为客观门禁：
  1. `G1` 活文档结构完整且 `CODEBASE_INDEX.md` 中引用的仓内路径全部真实存在（零死链）；
  2. `G2` `verify-ui-bundle.mjs` 通过，且改动非测试 UI 源码时 `bar-ui.html` 同步更新；
  3. `G3` 依据 Git 变更集强制要求：`FIX_HISTORY.md`（代码改动必更）、`CODEBASE_INDEX.md` 与 `ADR.md`（结构/入口/协议改动必更）；
  4. `G4` 工作区无 `dist/`、`.old.*`、`.bak`、`.tmp` 残留；
  5. `G5` `tsc --noEmit`、前端 `npm run test` 与后端 `cargo test --lib` 全部通过。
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
  1. `window.rs` 引入 `NATIVE_MODAL_SUPPRESS_TOPMOST` 与 `lower_bar_for_native_modal`：`NativeModalGuard::acquire` 时立刻将 `bar` 与可见 `overlay` 降至 `HWND_NOTOPMOST` 并启用 `WS_EX_TRANSPARENT`，在 `WM_WINDOWPOSCHANGING`、`raise_bar_topmost_noactivate`、`activate_and_focus_bar`、`focus_bar_window_foreground` 与 60Hz 热区轮询中阻断回升置顶/抢焦点；对话框关闭 `Drop` 后恢复 `HWND_TOPMOST` 与前景焦点。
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
- **后果与红线**：禁止在未发送消息前预调用宿主创建空白对话；`__new__` 草稿行只能执行删除且不得向宿主发 RPC。所有新增 `#[tauri::command]` 必须在 `lib.rs`、`build.rs`（`AppManifest::commands`）、`capabilities/local.json` 与 `capabilities/remote.json` 四处同步登记；Antigravity Connect-JSON 必须规范化 `localhost:` → `127.0.0.1:` 以避免 Windows IPv6 2s 超时退回；删除/归档期间前端以 `disposedSessions`（4.5s TTL）屏蔽 `[AG-WATCH]` 回写竞争并支持失败回滚。
