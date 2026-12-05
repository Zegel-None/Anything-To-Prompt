# 修复日志

按版本倒序记录每次修复的**症状 → 根因 → 改动位置 → 回滚方法**。回滚时不必再拿两个 commit 对比 diff，直接看对应条目即可。

每条记录的「改动位置」给出文件与符号名（附当次提交时的行号，后续改动会让行号漂移，以符号名为准）。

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
