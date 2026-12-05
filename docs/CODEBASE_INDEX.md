# Anything-to-Prompt 代码索引与架构地图

> **定位**：面向新接手开发者 / AI Agent 的免通读导航索引。改任何功能前，先按本文定位到具体 1–2 个文件和核心符号，再只读对应区间。
> **常驻规则**：缺陷交接与完工门禁见 [`AGENTS.md`](../AGENTS.md)；核心架构决策见 [`docs/ADR.md`](ADR.md)；历史修复与回滚方法见 [`docs/FIX_HISTORY.md`](FIX_HISTORY.md)。

---

## 1. 30 秒按任务定位表

| 你要改什么 | 先看哪几个文件 | 核心入口符号 |
| :--- | :--- | :--- |
| 窗口显隐、置顶、全屏舞台点击穿透、多屏/任务栏适配 | `apps/desktop/src-tauri/src/window.rs`<br>`apps/desktop/ui/src/dockStateLogic.ts` | `init_full_stage_bar_window`、`start_stage_hit_poller`、`query_taskbar_geometry`、`sync_stage_geometry_hwnd`、`collectActiveHitRectsFromSpecs` |
| 全局 `Ctrl` 双击唤出 / 双击长按选区 / 外部点击收起 | `apps/desktop/src-tauri/src/hooks.rs`<br>`apps/desktop/src-tauri/src/lib.rs` | `DoubleCtrlDetector`、`HookSharedConfig`、`dispatch_state_event` |
| 悬浮条停靠、三段紧凑把手、拖拽吸附、调宽/调高 | `apps/desktop/ui/src/components/DockMotionShell.tsx`<br>`apps/desktop/ui/src/dockStateLogic.ts` | `DockMotionShell`、`isPointerInTopHandleProximity`、`resolveDockEdgeChange`、`resolveOrientationSwitch`、`computeWidthResize`、`computeVerticalHeightResize` |
| 屏幕拾取、窗口归属（防自抢/双窗口）、胶囊分类 | `apps/desktop/src-tauri/src/pick/mod.rs`<br>`apps/desktop/ui/src/capsuleFormat.ts`<br>`apps/desktop/ui/src/components/PickPillStrip.tsx` | `resolve_root_window_at`、`resolve_owner_document_window`、`is_popup_window_class`、`is_transient_popup_window`、`is_own_bar_stage`、`classify_capsule_category`、`formatCapsulePresentation`、`PickPillStrip` |
| 原生 UIA6 两阶段 1-RPC 接地、交互提升、视觉抗污染、同步语义与 Chained Selector | `apps/desktop/src-tauri/src/pick/uia_fast.rs`<br>`apps/desktop/src-tauri/src/pick/uia_logic.rs`<br>`apps/desktop/src-tauri/src/pick/enricher.rs`<br>`apps/desktop/src-tauri/src/pick/scout.rs`<br>`apps/desktop/src-tauri/src/pick/profile.rs`<br>`apps/desktop/src-tauri/src/pick/fusion.rs`<br>`apps/desktop/src-tauri/src/pick/grounding.rs`<br>`apps/desktop/src-tauri/src/pick/probe.rs`<br>`apps/desktop/src-tauri/src/pick/hitmap.rs`<br>`apps/desktop/src-tauri/src/pick/blue_selection.rs` | `FastUiaSession`、`warmup_thread_local_session`、`inspect_point_cached_outcome`、`is_same_uia_element`、`is_light_transparent_wrapper`、`is_plausible_visual_control_rect`、`record_uia_native_hit`、`clear_auto_wake_omniparser`、`is_ocr_eligible_control_rect`、`resolve_tap_label_non_empty`、`select_stable_class_token`、`build_chained_selector`、`fuse_uia_and_visual_candidates` |
| 5 套皮肤渲染与透明窗液态玻璃背景折射 | `apps/desktop/ui/src/brandThemes.ts`<br>`apps/desktop/ui/src/liquidGlassEngine.ts`<br>`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`<br>`apps/desktop/ui/src/index.css`<br>`apps/desktop/src-tauri/src/window.rs`<br>`apps/desktop/src-tauri/src/backdrop_stream.rs` | `getBrandTokens`、`generateDisplacementMap`、`buildBackdropFilterCss`、`buildRefractionLayerFilterCss`、`LiquidGlassSvgDefs`、`capture_stage_desktop_backdrop`、`start_stage_backdrop_refresher`、`StageBackdropRefreshTracker`、`BackdropRefreshAction`、`start_realtime_backdrop_stream`、`phys_rect_to_stage_roi_dip`、`clamp_dxgi_roi_to_tex`、`encode_backdrop_frame_packet`、`parseBackdropFramePacket`、`computeCanvasSliceSourceRect`、`BackdropStreamBackpressure` |
| 主输入栏（横版 / 竖版）与 7 列 / 2 级控制面板 | `apps/desktop/ui/src/DesktopBarApp.tsx`<br>`apps/desktop/ui/src/harnessSyncPolicy.ts`<br>`apps/desktop/ui/src/components/FourSchemes.tsx`<br>`apps/desktop/ui/src/components/SixColumnPanel.tsx`<br>`docs/HARNESS_SYNC_MATRIX.md` | `DesktopBarApp`、`getColumnSyncPolicy`、`getHarnessFooterSyncHint`、`SchemeHorizontalBar`、`SchemeVerticalDock`、`SixColumnPanel` |
| Codex 工作区/会话同步、文件监听与边界红线 | `docs/CODEX_INTEGRATION_BOUNDARY.md`<br>`apps/desktop/src-tauri/src/codex_watch.rs`<br>`apps/desktop/src-tauri/src/harness/catalog.rs`<br>`apps/desktop/src-tauri/src/harness/executors.rs` | `start_codex_state_watcher`、`load_codex_sqlite_projects`、`sync_codex_thread_to_global_state`、`run_codex_app_server_turn_in_medium` |
| DeepSeek Harness (DSH) 鉴权 Cookie、会话列表与发送 | `apps/desktop/src-tauri/src/harness/dsh_api.rs`<br>`apps/desktop/src-tauri/src/dsh.rs` | `resolve_cookie`、`collect_live_dsh_launch_candidates`、`load_catalog`、`start_dsh_turn`、`DshTurnTarget` |
| Antigravity / Claude Code 本机同步与 ACP 执行 | `apps/desktop/src-tauri/src/antigravity_watch.rs`<br>`apps/desktop/src-tauri/src/harness/local_options.rs`<br>`apps/desktop/src-tauri/src/harness/transcript.rs`<br>`apps/desktop/src-tauri/src/acp.rs`<br>`apps/desktop/src-tauri/src/harness_sync.rs` | `start_antigravity_state_watcher`、`parse_antigravity_state_last_model`、`load_antigravity_options_local`、`register_antigravity_workspace`、`call_conversation_service_create` |
| 全盘瞬时搜索与 SolidWorks / Office 专项适配 | `apps/desktop/src-tauri/src/search.rs`<br>`apps/desktop/src-tauri/src/pick/adapters/`<br>`apps/desktop/src-tauri/src/pick/office_flow.rs`<br>`apps/desktop/src-tauri/src/broker.rs` | `QuickSearchEngine`、`solidworks.rs`、`pick_excel_range_com`、`pick_ppt_elements_in_rect_com`、`filter_ppt_shapes_for_drag`、`try_execute_office_drag_pick`、`execute_ps51_local` |
| 持久化配置与 Tauri 命令注册 / ACL 权限 | `apps/desktop/src-tauri/src/config.rs`<br>`apps/desktop/src-tauri/src/lib.rs`<br>`apps/desktop/src-tauri/build.rs`<br>`apps/desktop/src-tauri/capabilities/` | `AppConfig`、`AppSettingsPatch`、`generate_handler!`、`AppManifest::commands` |

---

## 2. 目录结构地图

```text
anything-to-prompt/
├── AGENTS.md                           # 团队/会话工作约定（三阶段流程、FIX_HISTORY、产物规则）
├── package.json                        # 根脚本：build / lint / test / verify:bundle / check
├── scripts/
│   ├── verify-ui-bundle.mjs            # 防漂移校验：验证 bar-ui.html 包含全部关键 UI 标记且新于源码
│   └── verify-completion-gate.mjs      # 每次完工硬门禁：校验活文档、无死链、UI 产物与前后端单测
├── docs/
│   ├── CODEBASE_INDEX.md               # 本文件：架构地图与快速定位索引
│   ├── ADR.md                          # 关键架构决策记录（ADR-001 ~ ADR-014）
│   ├── HARNESS_SYNC_MATRIX.md          # 四大 Harness 六列设置同步权威矩阵与 UI 提示规范
│   ├── FIX_HISTORY.md                  # 每个发布级修复的症状、根因、改动符号与回滚方法
│   ├── CODEX_INTEGRATION_BOUNDARY.md   # Codex 实测能力矩阵与硬性红线
│   ├── FONT_LICENSES.md                # 5 套皮肤内嵌商业合规字体清单
│   ├── ADAPTER_PLUGIN_SPEC.md          # 第三方桌面软件适配器插件规范
│   ├── REQUIREMENTS_*.md               # 已立项体验需求
│   └── BUG_REPORT_*.md                 # 历史取证与缺陷报告归档
├── harnesses/                          # 4 个内置 Harness 声明清单（编译期由 build.rs 打包）
├── packages/anything-to-prompt/        # DSH 轻量深链伴侣插件（client.js）
└── apps/desktop/
    ├── src/bar-ui.html                 # 【已提交产物】Single-file UI 包，Rust include_str! 嵌入
    ├── ui/src/                         # React 19 + TypeScript + Tailwind v4 前端源码
    │   ├── main.tsx                    # 入口：?mode=desktop 挂 DesktopBarApp，否则挂预览台 App
    │   ├── DesktopBarApp.tsx           # 桌面主控：生命周期桥、热区上报、背景截图、Harness 会话编排
    │   ├── dockStateLogic.ts (+test)   # 纯函数停靠/方向/热区/任务栏/调尺寸几何引擎
    │   ├── capsuleFormat.ts (+test)    # 纯函数 10 类拾取胶囊两级文案格式化 + 视口钳位定位
    │   ├── liquidGlassEngine.ts (+test)# 纯函数 inset-SDF 折射图、果冻弹簧、安全滤镜链拼装
    │   ├── brandThemes.ts (+test)      # 4 品牌 × 5 皮肤 × 明暗共 40 组 Token
    │   ├── commandMatrix.ts            # SchemeId / HarnessMatrixDef / 空态实时目录构造
    │   ├── harnessSyncPolicy.ts (+test)# 纯函数 4 家 Harness × 6 列统一同步策略与底栏提示
    │   ├── motionConfig.ts             # 停靠动效时长/阻尼/尺寸常量
    │   ├── harnesses.ts                # 共享类型（HarnessId / PickCapsuleCategory / PickAttachment / ChatTurn）
    │   ├── tauriBridge.ts              # 强类型 Tauri invoke + 同步生命周期桥声明
    │   ├── index.css                   # 5 套皮肤样式、透明窗折射背景层与滚动条/Markdown 样式
    │   ├── App.tsx                     # 浏览器多方案预览工作台（配合 DockMotionSimulator）
    │   └── components/
    │       ├── DockMotionShell.tsx     # 全屏舞台停靠壳：三段紧凑药丸把手、拖拽吸附、四边调尺寸
    │       ├── FourSchemes.tsx         # 横版悬浮条 (SchemeHorizontalBar) & 竖版侧栏 (SchemeVerticalDock)
    │       ├── SixColumnPanel.tsx      # 7 列横向 / 2 级竖向设置面板（含 Codex 边界与拾取开关）
    │       ├── PickPillStrip.tsx       # 拾取胶囊条（默认分类 #N，悬停展开不截断详情弹窗+热区桥）
    │       ├── LiquidGlassSvgDefs.tsx  # 动态挂接 SVG feDisplacementMap 与 60fps 屏幕坐标桌面折射层
    │       ├── HarnessRuntime.tsx      # @assistant-ui/react 外部存储适配器
    │       ├── CompanyLogos.tsx        # 四大 Harness 官方矢量标
    │       └── DockMotionSimulator.tsx # 浏览器预览壳
    └── src-tauri/src/                  # Rust + Tauri v2 + Win32 原生后端
        ├── main.rs / lib.rs            # 启动入口、Tauri 命令注册、AppShared 状态、事件总线分发
        ├── config.rs                   # AppConfig 持久化（含 vertical_height / hide_bar_during_pick / allow_self_pick）
        ├── window.rs                   # Gen-3 全屏透明舞台、实测任务栏、60Hz 热区穿透轮询、桌面背景截图
        ├── backdrop_stream.rs          # 方案 A：DXGI Desktop Duplication 主引擎 + GDI ROI 兜底 + ATPB v1 36B 实时帧流
        ├── hooks.rs                    # WH_KEYBOARD_LL / WH_MOUSE_LL、8ms 物理 Ctrl 状态机、弹窗守卫
        ├── state.rs                    # 状态机枚举与边界条件
        ├── tray.rs                     # 系统托盘图标与菜单
        ├── captures.rs                 # Win32 BitBlt / PrintWindow 截屏与红蓝双图标注落盘
        ├── codex_watch.rs              # Win32 ReadDirectoryChangesW 监听 ~/.codex 变更（零轮询）
        ├── antigravity_watch.rs        # Win32 ReadDirectoryChangesW 监听 ~/.gemini 变更（零轮询 + 回声抑制）
        ├── acp.rs                      # Antigravity ACP 探测与会话执行
        ├── harness_sync.rs             # Hooks / Sidecar 命名管道总线与 ConversationService CreateConversation
        ├── dsh.rs                      # DSH 本地实例扫描、PID 映像校验与进程拉起
        ├── search.rs / everything_ipc.rs # 惰性按需索引（Everything IPC + NTFS USN，空闲 0 扫描）
        ├── pick/                       # 屏幕拾取引擎（UIA、红蓝笔迹、SolidWorks、Office、视觉兜底）
        │   ├── uia_fast.rs             # 原生 IUIAutomation6 批量缓存、超时恢复、UWP 穿透、光标信号、Chromium 唤醒
        │   ├── uia_logic.rs            # 纯逻辑：逻辑深度钻取、交互父级提升、视口裁剪、浏览器 IsOffscreen 豁免
        │   └── fusion.rs               # 纯逻辑：UIA-first + IoU<0.30 视觉补盲、NMS、标签借用与阅读序编号
        ├── harness/                    # 多 Harness 纯本机目录/转录/执行/选项同步
        │   ├── mod.rs / catalog.rs     # 目录加载（Antigravity projects/*.json、Codex 只读 state_5.sqlite）
        │   ├── dsh_api.rs              # DSH HTTP RPC、v1 Cookie 持久化、agentAvailable 过滤
        │   ├── executors.rs            # 各 Harness 本机流式执行（agentapi / acp / codex app-server）
        │   ├── local_options.rs        # Antigravity / Codex / Claude 本机路径、选项探测与偏好原子写回
        │   ├── transcript.rs / focus.rs# 历史消息读取、会话状态还原与桌面端窗口聚焦
        └── orchestrator/               # 旧版宿主窗口编排器（全舞台激活时由 is_full_stage_bar_active 隔离）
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

### 常用 Tauri `invoke` 命令（定义在 `lib.rs`，同步登记在 `build.rs` 与 `capabilities/*.json`）
- **窗口与舞台**：`bar_set_hit_rects`、`bar_set_visibility_state`、`bar_focus_window`、`bar_get_monitor_metrics`、`bar_capture_desktop_backdrop(active?: bool)`、`http://atpbackdrop.localhost/frame/{seq}` 自定义协议、`bar_report`
- **Harness 读写**：`harness_list_available`、`harness_load_catalog`、`harness_list_options`、`harness_load_messages`、`harness_session_state`、`harness_sync_prefs`、`harness_send_message`、`harness_cancel_turn`、`harness_register_workspace`、`harness_create_session`、`harness_dispose_session`
- **配置与系统**：`app_get_settings`、`app_update_settings`、`app_pick_folder`

### Rust → Frontend 同步事件（`window.__ATP_LIFECYCLE__`，启动前暂存 `window.__ATP_PENDING_LIFECYCLE__`）
- `double-ctrl` / `outside-click` / `single-ctrl` / `tray-toggle`
- `cursor-left` / `cursor-entered` / `stage-resynced`
- `pick-captured` / `codex-state-changed` / `antigravity-state-changed` / `dock-edge` / `vertical-mode` / `reset-center`

### Rust → Frontend 钩子/转录与流式输出
- `window.__DSB_HARNESS_EVENT__`: `"session"` | `"delta"` | `"replace"` | `"tool"` | `"approval_request"` | `"completed"` | `"error"`
- `window.__DSB_HARNESS_SYNC__`: 外部 Harness Hook / Transcript Tail 实时会话同步负载

---

## 5. 硬性红线与 8 条历史避坑铁律

1. **禁止在全舞台窗调用 `bar_win.set_ignore_cursor_events()` 或 GDI `SetWindowRgn`**：`tao` 会误清 `WS_VISIBLE` 导致 107–187ms 闪烁；必须通过 `window.rs` 直改 `GWL_EXSTYLE`（`set_stage_ignore_cursor`）。
2. **四大 Harness 六列同步边界与前端一致提示（见 [`docs/HARNESS_SYNC_MATRIX.md`](HARNESS_SYNC_MATRIX.md)）**：禁止外写 Codex `state_5.sqlite` 的 `projects` 表；Antigravity 与 Codex 已有桌面对话的模型/等级/授权均采用统一紧凑列头徽标（`双向`/`新对话`/`只读`）+ 禁用不可写项 + 单行底栏引导，绝不在窄列内堆砌多行警告框。
3. **全舞台生命周期严格隔离**：`lib.rs:dispatch_state_event` 在 `is_full_stage_bar_active()` 分支末尾以 `_ => return` 收尾，严禁 `StateEvent::Submitted` 等事件穿透落入旧版 `AppStateMachine::apply` 清零 `bar_visible`。
4. **任何悬停展开/浮层元素必须标注 `data-atp-hit="popup"`**（或 `drag-handle`）；否则 60Hz 热区轮询会判定鼠标离开并触发 `cursor-left` 误收起。
5. **禁止在 `backdrop-filter` 里把 `url(#svg)` 放进滤镜链**：WebView2/Chromium 会整链丢弃导致 `getComputedStyle(el).backdropFilter === "none"`；SVG 折射只能写在独立底层元素的标准 `filter:` 上。
6. **修改任何 UI 源码后必须跑 `npm run build` 更新并提交 `apps/desktop/src/bar-ui.html`**：Rust 用 `include_str!` 嵌入该文件，漏重建或错版本打包会导致交付旧界面（提交前跑 `npm run check` 自动拦截）。
7. **新增 Tauri 命令必须四处同步**：`lib.rs`（`#[tauri::command]` + `generate_handler!`）、`build.rs`（`AppManifest::commands`）、`capabilities/local.json`、`capabilities/remote.json`。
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

# 编译桌面 Release 产物（输出至 apps/desktop/src-tauri/target/release/anything-to-prompt.exe）
cargo build --manifest-path apps/desktop/src-tauri/Cargo.toml --release
```
