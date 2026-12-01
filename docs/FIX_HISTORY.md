# 修复日志

按版本倒序记录每次修复的**症状 → 根因 → 改动位置 → 回滚方法**。回滚时不必再拿两个 commit 对比 diff，直接看对应条目即可。

每条记录的「改动位置」给出文件与符号名（附当次提交时的行号，后续改动会让行号漂移，以符号名为准）。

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

