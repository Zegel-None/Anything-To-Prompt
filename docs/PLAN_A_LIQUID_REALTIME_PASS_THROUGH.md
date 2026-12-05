# 方案 A：液态玻璃全场景实时穿透架构设计、技术规划与统一契约

> **文档角色**：方案 A 的唯一事实来源（Single Source of Truth）与上下文压缩强制重读文档。
> **状态**：Phase 0 -> Phase 4 已全部开发、全门禁通过并双路径部署，待业主 Phase 5 实机验收。
> **核心目标**：彻底废除猜测窗口/鼠标事件的启发式触发器，实现视频、滚屏信息流、窗口化/无边框游戏、突现弹窗、拖窗等**一切底层像素变化**以 **45~60 FPS 实时穿透并保留液态玻璃光学折射**，静止时 **~0% CPU**、活跃时 **< 2%~3% CPU**，且对元素拾取与各类专业软件 **零冲突**。

---

## 1. 整体架构设计（End-to-End Architecture）

### 1.1 旧方案无法实时穿透视频/滚屏/游戏/弹窗的根因

1. **WebView2 物理边界**：透明 WebView2 窗口中，CSS `backdrop-filter` 与 SVG `feDisplacementMap` 只能采样网页自身 DOM，无法直接读取 Windows DWM 桌面像素。
2. **启发式触发缺陷**：旧版 `StageBackdropRefreshTracker` 仅监听前景窗句柄、窗口坐标、标题、Z 序与鼠标左键；视频播放、滚轮滚动、游戏渲染、非焦点通知弹窗均不改变窗口坐标，导致后台误判桌面静止。
3. **整屏传输瓶颈**：旧版按整屏截图再做 CPU 缩放 + JPEG 编码 + Base64 + `eval()` 注入 CSS 变量，无法低占用支撑 45~60 FPS 实时流。

### 1.2 方案 A 四层端到端实时流水线

1. **采集层（新增 `apps/desktop/src-tauri/src/backdrop_stream.rs`）**：
   - **主引擎 `DxgiDuplicatorEngine`（`IDXGIOutputDuplication`）**：
     - 精确绑定 `bar_hwnd` 所在显示器的 `IDXGIOutput1`（按 `HMONITOR` 匹配，多屏自动重绑）。
     - `AcquireNextFrame(timeout)` 由 DWM 显卡合成器事件驱动：桌面静止时线程内核挂起（CPU 约 0%）；任意像素变化立即唤醒。
     - 先用 `GetFrameDirtyRects` / `GetFrameMoveRects` 与悬浮条 ROI 求交：无交集直接 `ReleaseFrame()` 跳过（0 拷贝，耗时 < 0.05ms）；有交集才调用 `CopySubresourceRegion` **只拷贝悬浮条背后 ROI 局部子区域**（面积约全屏 1/40）。
     - CPU 盒式降采样（总像素上限 `120_000`）+ 6-bit 量化 FNV-1a 内容哈希去重，输出单槽最新帧（永不排队积压）。
   - **兜底引擎 `GdiRoiFallbackEngine`**：
     - 当双显卡异常、RDP 远程桌面或驱动返回 `DXGI_ERROR_UNSUPPORTED` / `E_ACCESSDENIED` 时自动无缝降级：复用常驻 `CreateDIBSection`，仅对 ROI 局部执行 `StretchBlt`（< 0.35ms）+ 同构哈希去重，同样彻底摆脱窗口事件猜测。
2. **传输层（零 Base64 / 零 JPEG 编解码 · 双平面分离）**：
   - **数据平面**：在 `lib.rs` 注册 Tauri v2 原生自定义协议 `atpbackdrop`（`http://atpbackdrop.localhost/frame/{seq}`），从进程内 `Arc<BackdropFrameStore>` 零拷贝返回 `[36 字节 ATPB v1 头 + 原始 RGBA8888]`。
   - **控制平面**：产出新帧时仅推送约 24 字节帧号通知 `window.__ATP_BACKDROP_PING__(seq)`，前端单并发 `inFlight` 背压锁始终只拉取最新帧，彻底杜绝丢帧雪崩与内存膨胀。
3. **前端渲染层（`LiquidGlassSvgDefs.tsx` + `liquidGlassEngine.ts` + `index.css`）**：
   - 全局仅维护 1 个离屏共享画布 `sharedBackdropCanvas` 承接最新 ROI 帧。
   - 每个液态玻璃元素内部 `.liquid-refract-bg` 内嵌 `<canvas class=liquid-refract-canvas>`，100% 沿用现有 SVG `feDisplacementMap` 凸透镜折射、边缘高光与果冻交互形变。
   - 在 `requestAnimationFrame` 内按统一坐标公式将共享画布裁剪 `drawImage` 至各可见玻璃元素，零 CSS `background-image` URL 抖动；未激活流或浏览器预览时自动回退 `--atp-backdrop-url`。
4. **生命周期与拾取互斥层**：
   - 悬浮条隐藏、非 `liquid` 皮肤、拾取遮罩可见（`OVERLAY_HWND_RAW`）、原生文件弹窗打开期间，立即暂停采集并释放 `WDA_EXCLUDEFROMCAPTURE`。

### 1.3 两个客观物理前提

- **防自捕获重影**：液态玻璃实时穿透激活期间，悬浮条持续持有 `WDA_EXCLUDEFROMCAPTURE`（肉眼显示器 100% 正常可见、0 次/帧 `DwmFlush`、零闪烁；OBS 录屏/系统截屏默认不录悬浮条，隐藏或退出实时态即刻恢复）。
- **系统级硬边界**：硬件 DRM 版权加密视频与独占全屏老游戏受 Windows 内核限制无法读取/覆盖；网页视频、本地播放器、窗口化/无边框游戏全部实时支持。

---

## 2. 开发阶段技术规划（Phased Technical Roadmap）

| 阶段 | 核心目标 | 涉及范围 | 阶段验收标准 | 状态 |
| :--- | :--- | :--- | :--- | :--- |
| **Phase 0** | 补齐前端构建依赖 & 固化契约基线 | `apps/desktop/ui/node_modules/`（本地安装，不入库）<br>本设计文档 + `docs/ANTI_AMNESIA_HANDOFF.md` | `tsc --noEmit`、`npm run test`、`SINGLE_FILE=1 vite build` 与 `npm run gate` 6/6 全绿 | [x] 已完成 |
| **Phase 1** | 纯逻辑内核与跨层契约单元测试 | Rust: `src/backdrop_stream.rs`（纯逻辑）<br>TS: `ui/src/liquidGlassEngine.ts` + 单测 | ROI 坐标映射、脏矩形求交、`ATPB` v1 36B 编解码、故障转移退避、暂停互斥判定全部单测通过 | [x] 已完成 |
| **Phase 2** | Rust 双引擎采集（DXGI 主 + GDI ROI 兜底）与 WDA 守卫 | `Cargo.toml`（仅增开 `windows` 4 个 DXGI/D3D11 feature）<br>`src/backdrop_stream.rs`、`src/window.rs` | `cargo test --lib` 全绿、0 新 warning；多屏匹配、`ACCESS_LOST` 自动重连、异常降级 GDI、拾取即刻暂停 | [x] 已完成 |
| **Phase 3** | `atpbackdrop://` 协议 + 前端共享 `<canvas>` 联调 | `src/lib.rs`、`LiquidGlassSvgDefs.tsx`、`DesktopBarApp.tsx`、`index.css`、`tauriBridge.ts`（如需） | 45~60 FPS 实时渲染、单并发背压、拖动顺滑、异常自动回退 `--atp-backdrop-url` | [x] 已完成 |
| **Phase 4** | 单文件 `bar-ui.html` 重编、全门禁与活文档闭环 | `apps/desktop/src/bar-ui.html`、`CODEBASE_INDEX.md`、`ADR.md`（`ADR-014`）、`FIX_HISTORY.md`、`ANTI_AMNESIA_HANDOFF.md` | `npm run gate` `G1`/`G2`/`G4`/`G5a`/`G5b`/`G5c` **6/6 PASS**；Release 编译双路径部署校验 `ALL_MATCH=True` | [x] 已完成 |
| **Phase 5** | 业主实机全场景回归验收 | 交业主手动启动实测（不自动拉起） | 视频/滚屏/游戏/弹窗/拖窗全实时；静止约 0% CPU；按钮拾取/Excel/PPT/SolidWorks 零回归 | [ ] 待启动 |

---

## 3. 必须统一的六大工程规范契约（Unified Contracts）

### 契约 1：目录边界与方案 A 受控前端解锁契约（Scope Lock）

1. **唯一写入仓库**：`Anything-To-Prompt-main`（以及双路径交付至 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`）。
2. **严禁触碰**：一切兄弟目录、`apps/desktop/src-tauri/capabilities/`、全部元素拾取模块（`src/pick/*`、`src/broker.rs`）。
3. **方案 A 前端授权白名单**（仅允许修改以下液态玻璃背景相关文件，严禁改按钮布局或无关 UI 交互）：
   - `apps/desktop/ui/src/liquidGlassEngine.ts`（含对应 Vitest 单测）
   - `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`
   - `apps/desktop/ui/src/DesktopBarApp.tsx`（仅 backdrop 生命周期钩子）
   - `apps/desktop/ui/src/index.css`（仅 `.liquid-refract-*` 样式）
   - `apps/desktop/ui/src/tauriBridge.ts`（复用已授权 `bar_capture_desktop_backdrop(active?: bool)`，绝不新增需改 `capabilities/` 的命令）
   - 重新生成的单文件产物：`apps/desktop/src/bar-ui.html`
4. **R1–R10 宪法延续**：SolidWorks 零 UIA；零新增第三方 Rust Crate（仅启用现有 `windows` 0.62.2 的 `Win32_Graphics_Dxgi`、`Win32_Graphics_Dxgi_Common`、`Win32_Graphics_Direct3D`、`Win32_Graphics_Direct3D11` 四个标准系统 feature）；旧 IPC 100% 向后兼容；纯逻辑与 FFI 严格解耦。

### 契约 2：ROI 坐标系、多屏负坐标偏移与像素预算契约

1. **输入**：`STAGE_HIT_RECTS` 在舞台内的 DIP 联合外接框 `union_dip`。
2. **外扩缓冲带**：`ROI_BLEED_DIP = 48`（确保拖拽或菜单展开首帧的 16ms 内边缘不露白），夹紧到 `[0..stage_w_dip, 0..stage_h_dip]`。
3. **多屏物理坐标映射**：
   - 舞台屏幕坐标 `(stage_left_phys, stage_top_phys)` 来自 `GetWindowRect(bar_hwnd)`；
   - 所在显示器原点 `(mon_left_phys, mon_top_phys)` 与尺寸 `(mon_w_phys, mon_h_phys)` 来自 `GetMonitorInfoW(MonitorFromWindow(bar_hwnd))`；
   - **DXGI 输出局部坐标**：`dxgi_x = (stage_left_phys + round(roi_x_dip * scale)) - mon_left_phys`，`dxgi_y = (stage_top_phys + round(roi_y_dip * scale)) - mon_top_phys`，夹紧至显示器边界（天然支持负坐标副屏）。
   - **GDI 兜底坐标**：使用虚拟桌面绝对坐标 `(stage_left_phys + round(roi_x_dip * scale), stage_top_phys + round(roi_y_dip * scale))`。
4. **像素预算上限**：`MAX_STREAM_PIXELS = 120_000`（典型单条 0.5x 下采样约 `380x56 ≈ 85 KB`；面板展开时按 `sqrt(MAX_STREAM_PIXELS / raw_area)` 等比缩放，单帧 RGBA 永远 `<= 480 KB`）。

### 契约 3：`ATPB` v1 二进制帧传输协议契约（36 字节定长小端头 + RGBA8888）

- **自定义协议 URI**：`http://atpbackdrop.localhost/frame/{seq}`（Tauri v2 协议名 `atpbackdrop`，`Content-Type: application/octet-stream`，`Cache-Control: no-store`，`Access-Control-Allow-Origin: *`）。
- **固定 36 字节小端头（4 字节对齐）**：

| 字节偏移 | 类型 | 字段 | 语义 |
| :--- | :--- | :--- | :--- |
| `0..4` | `[u8; 4]` | `magic` | 固定 ASCII `ATPB` (`0x41 0x54 0x50 0x42`) |
| `4..6` | `u16` | `version` | 固定 `1` |
| `6..8` | `u16` | `flags` | `bit0=1` DXGI 主引擎，`bit0=0` GDI ROI 兜底；其余置 `0` |
| `8..16` | `u64` | `seq` | 单调递增帧序号（`>= 1`） |
| `16..20` | `i32` | `roi_x_dip` | 本帧 ROI 左上角相对舞台左上角 DIP X |
| `20..24` | `i32` | `roi_y_dip` | 本帧 ROI 左上角相对舞台左上角 DIP Y |
| `24..28` | `i32` | `roi_w_dip` | 本帧 ROI DIP 宽度（`> 0`） |
| `28..32` | `i32` | `roi_h_dip` | 本帧 ROI DIP 高度（`> 0`） |
| `32..34` | `u16` | `pixel_w` | 像素宽（`> 0`） |
| `34..36` | `u16` | `pixel_h` | 像素高（`> 0`） |
| `36..end` | `[u8]` | `rgba` | 紧密排列的 `pixel_w * pixel_h * 4` 字节 RGBA8888（后端已转 RGBA 且 Alpha=255，前端零拷贝 `Uint8ClampedArray(buf, 36)`） |

### 契约 4：前端 `<canvas>` 裁剪映射与背压契约

1. **裁剪公式（`computeCanvasSliceSourceRect` 纯函数 + 单测）**：
   - `sx = ((elem.left - roiX) / roiW) * pixelW`，`sy = ((elem.top - roiY) / roiH) * pixelH`
   - `sw = (elem.width / roiW) * pixelW`，`sh = (elem.height / roiH) * pixelH`
   - 越界自动求交裁剪，严禁抛 `IndexSizeError`。
2. **单并发背压规则**：
   - `window.__ATP_BACKDROP_PING__(seq)` 仅做帧号登记：若 `inFlight === true` 则更新 `pendingSeq = max(pendingSeq, seq)` 直接返回；当前帧绘制完毕后仅拉取最新 `pendingSeq`，自动跳过中间过时帧。
3. **向后兼容兜底**：
   - 未收到首帧或浏览器预览环境时维持原 `--atp-backdrop-url` CSS 路径；收到首帧后通过 `data-atp-backdrop-stream=1` 切换至 `<canvas>` 实时层，绝不出现白块/黑块。

### 契约 5：拾取互斥、功耗天花板与异常自愈契约

1. **硬暂停条件**（满足任一即刻暂停采集 + 释放 `WDA_EXCLUDEFROMCAPTURE` + 释放 DXGI 帧锁）：
   - `!STAGE_BACKDROP_ACTIVE`（隐藏或非 `liquid` 皮肤）；`!IsWindowVisible(bar_hwnd)`；`OVERLAY_HWND_RAW` 拾取遮罩可见；`is_native_modal_suppress_topmost()` 为真。
2. **功耗与帧率上限**：活跃帧率上限 `60 FPS`（最小帧间隔 `16ms`）；静止时 DXGI `AcquireNextFrame(250)` 阻塞睡眠（CPU 约 0%）；GDI 兜底每 `33ms` 仅采 ROI + 哈希去重。
3. **自愈与降级**：`DXGI_ERROR_ACCESS_LOST` 按 `100ms -> 250ms -> 500ms` 退避重建（连续失败 5 次暂切 GDI，120s 或换屏再探测 DXGI）；`DXGI_ERROR_UNSUPPORTED` / `E_ACCESSDENIED` 立即切 GDI 并单次告警，禁刷日志。

### 契约 6：测试、门禁与交付契约

1. **门禁全绿**：Phase 4 交付前必须通过 `npm run gate` 全部 6 项（`G1`, `G2`, `G4`, `G5a`, `G5b`, `G5c`）。
2. **双路径交付**：Release 编译后同步部署至仓库根目录与 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`，清理 `.old.*`，核验三方 `SHA256` 一致，打开目录选中新版 EXE，绝不自动拉起，绝不 `git push`。
3. **活文档同步**：Phase 4 同步更新 `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（追加 `ADR-014`）、`docs/FIX_HISTORY.md`、`docs/ANTI_AMNESIA_HANDOFF.md`。

---

## 4. 上下文压缩（Compaction）强制重读清单

发生上下文压缩或新会话接续时，**在执行任何代码编辑前，必须按以下优先级强制重读**：

1. **Tier 1（压缩后第一条调用必读，恢复全局边界与当前进度）**：
   - `docs/ANTI_AMNESIA_HANDOFF.md` —— 红线边界、当前磁盘 SHA256、方案 A 当前所处 Phase 与工具防坑备忘。
   - `docs/PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md`（本文档） —— 架构流水线、六大统一契约、`ATPB` v1 36 字节头规范与 Phase 0–5 进度表。
2. **Tier 2（修改代码前按模块必读）**：
   - `docs/CODEBASE_INDEX.md` —— 模块入口、IPC 契约与全舞台避坑红线。
   - `docs/ADR.md` —— 重点复核 `ADR-001`、`ADR-002`、`ADR-006`、`ADR-007` 与 `ADR-014`。
3. **Tier 3（排查历史回归或需要回滚时按需读）**：
   - `docs/FIX_HISTORY.md` —— 最近修复记录与精确符号回滚方法。
