# 上下文压缩防失忆交接手册（Anti-Amnesia Handoff）

> **用途**：当长对话触发上下文压缩（Compaction）或切换新会话继续执行时，第一优先阅读本文件，即可 100% 恢复项目硬边界、当前磁盘状态、已完成成果、待办状态与工具规范。
> **最后更新**：2026-12-03（方案 A 液态玻璃 DXGI 实时穿透 + Pass-1/Pass-2 两轮深度审计收口完成，6/6 门禁全绿并双路径部署）

---

## 1. 绝对红线与目录边界（违背即事故）

1. **唯一允许写入的仓库目录**（MCP SuperAssistant `project="~p1"`，根路径 `D:\Agent-Studio`）：
   - `D:\Agent-Studio\Web-MCP-Gemini-GoogleAIbuild\Google AI Build\Anything-To-Prompt-main`
   - 交付目标目录：`%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`
2. **严禁触碰的目录与文件（绝不写入/删除）**：
   - 一切兄弟目录：`Anything-To-Prompt-0.12.9`、上级目录原版 `Google AI Build\anything-to-prompt.exe`、`DSH-Workspace\*`、`Antigravity-Workspace\*`
   - 本仓权限与拾取隔离区：`apps/desktop/src-tauri/capabilities/`、`apps/desktop/src-tauri/src/pick/*`、`apps/desktop/src-tauri/src/broker.rs`
3. **方案 A 受控前端白名单**：
   - 经业主批准方案 A 后，前端仅允许修改液态玻璃背景相关的 5 个文件：`ui/src/liquidGlassEngine.ts`（含单测）、`ui/src/components/LiquidGlassSvgDefs.tsx`、`ui/src/DesktopBarApp.tsx`（仅 backdrop 钩子）、`ui/src/index.css`（仅 `.liquid-refract-*`）、`ui/src/tauriBridge.ts`（复用已授权命令，绝不新增需改 `capabilities/` 的命令）及重编单文件产物 `apps/desktop/src/bar-ui.html`；其他前端布局/交互严禁改动。
4. **操作禁区**：
   - 严禁自动拉起编译好的 `anything-to-prompt.exe`（仅替换、核验三方 SHA256 并打开目录选中新版 EXE，交业主手动启动）。
   - 严禁执行 `git push` / 上传 GitHub / 发 Release。
   - 严禁针对单一软件打硬编码白名单补丁；一切修复必须走通用架构机制。
5. **R1–R10 架构宪法**：
   - **R1 SolidWorks 零 UIA 铁律**：`SLDWORKS.exe` 与任何 `UiaPolicy::Forbidden` 应用绝对禁止接触 Windows UIA。
   - **R2 零新第三方 Rust Crate**：仅启用现有 `windows = "0.62.2"` 的 4 个标准 DXGI/D3D11 系统 feature。
   - **R3 100% 向后兼容**：不破坏既有结构体字段、序列化 JSON Schema、公开函数签名与旧 IPC。
   - **R4 纯逻辑与 Win32 FFI 解耦**：所有可测判定抽纯函数并配单元测试。
   - **R5 COM 线程纯净**：`dsb-uia-hover` 纯 MTA。
   - **R6 延迟预算**：Hover `150ms`、Tap `1200ms`。

---

## 2. 当前磁盘与构建快照

- **已双路径部署二进制**：
  - 仓库根目录：`D:\Agent-Studio\Web-MCP-Gemini-GoogleAIbuild\Google AI Build\Anything-To-Prompt-main\anything-to-prompt.exe`
  - 本机运行目录：`%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`
- **当前 SHA256**：`CF06F764620228DBD680675014CDDDDCF32663B882EA91B1E4C289AF7E169105`（`TARGET_SHA256 == REPO_SHA256 == BIN_SHA256`，已停旧进程、清理 `.old.*`，未自动拉起）
- **当前单测与门禁基线**：
  - `npm run gate` → **ALL PASSED (6/6 checks)**（`G1` 活文档与零死链、`G2` `bar-ui.html` 一致性、`G4` 工作区干净、`G5a` TypeScript `tsc --noEmit`、`G5b` 前端 `48 passed`、`G5c` Rust `246 passed, 0 failed, 3 ignored`）
  - **编译告警**：本次改动文件（`backdrop_stream.rs`、`window.rs`、`lib.rs`）**0 新 warning**（仅 `src/harness/dsh_api.rs` 留有既有历史 `dead_code` warning）
- **关联权威文档**：
  - 方案 A 唯一事实来源：`docs/PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md`
  - 活文档：`docs/CODEBASE_INDEX.md`、`docs/ADR.md`（至 `ADR-014`）、`docs/FIX_HISTORY.md`

---

## 3. 已完成里程碑

- **Pick 引擎 Phase 1–4 + Remediation v1（Batch A–C）**：纯 MTA 暖机、2-Phase 9 属性 1-RPC 轻量下钻、HitMap 几何护栏、`SelectorSegment.class_name`、Tap 同步 OCR、双窗口归属解耦。
- **Office 拖选多选修复（`v0.12.9+office-drag-multiselect`）**：`broker.rs::execute_ps51_local` 临时 `.ps1` 文件防 32KB 命令行溢出；PPT/WPS Box/Lasso 多选与 Excel 套索全轨迹外接框选区。
- **方案 A · 液态玻璃全场景实时穿透（`v0.12.9+liquid-backdrop-plan-a-dxgi-stream` + Pass-1/Pass-2 两轮深度审计加固）**：
  - `backdrop_stream.rs`：DXGI Desktop Duplication 主引擎（`HMONITOR` 精准绑定、`DXGI_IDLE_TIMEOUT_MS = 250`、`div_ceil` 元数据缓冲防截断、`dxgi_frame_has_valid_desktop_image` 首帧防黑守卫、`desktop_tex.GetDesc()` 拷贝钳位并回传 `clamped_dxgi_roi` 精确反算 DIP 头坐标、`stream_still_allowed` 采集后置二次复核与暂停清空 `last_valid_union`、`force_emit` 非阻塞 `timeout_ms=0` 消除拖拽 32ms 双重休眠、2×2 盒式降采样 + 1:1 快速通道、统一 `emit_backdrop_frame`）+ `GdiRoiFallbackEngine` 局部兜底（Zero-WDA `MagnifierRoiEngine` + `DirectDxgiExcluded` 双隐私模式：当 `hideFromScreenCapture=false` 时保持 `bar_hwnd` 为 `WDA_NONE` 由 DXGI 脏矩形唤醒 `MagSetWindowFilterList` 零自捕获实时流，彻底修复远程桌面/OBS 闪现消失；11 项 Rust 单测，0 新 warning）。
  - `window.rs`：单互斥锁 `BAR_AFFINITY_STATE: Mutex<BarAffinityState>`（`{ user_hide, temp_count }`）串行化 `SetWindowDisplayAffinity`（锁外执行 `DwmFlush()`），彻底消除用户防录屏设置与实时穿透守卫之间的双线程交错竞争。
  - `lib.rs`：注册 `atpbackdrop` 自定义 URI 协议（`http://atpbackdrop.localhost/frame/{seq}`）零拷贝传输 36B `ATPB` v1 + RGBA8888；复用已授权 `bar_capture_desktop_backdrop(active?: bool)` 联动启停（零改动 `capabilities/` 与 `build.rs`）。
  - 前端（白名单 5 文件 + 重编 `bar-ui.html`）：全局共享离屏 `<canvas>` + `BackdropStreamBackpressure` 单并发背压 + `data-atp-backdrop-wanted` 防在途 `fetch` 复活 + `ResizeObserver` / 尺寸变化重绘 + 越界透明清边 + 保留 `--atp-backdrop-url` 兜底。

---

## 4. 下一步待办与压缩重读顺序

### 上下文压缩强制重读顺序

1. **Tier 1（必读）**：`docs/ANTI_AMNESIA_HANDOFF.md` + `docs/PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md`
2. **Tier 2（改代码前按模块必读）**：`docs/CODEBASE_INDEX.md` + `docs/ADR.md`（`ADR-001/002/006/007/014`）
3. **Tier 3（查回归/回滚时读）**：`docs/FIX_HISTORY.md`

### 当前待办

- 方案 A（Phase 0–4）与 Pass-1/Pass-2 两轮深度审计加固已全部落地并通过 `npm run gate` 6/6，已双路径部署至仓库根目录与 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`，等待业主手动启动进行 **Phase 5 实机验收**（视频/滚屏/无边框游戏/弹窗/拖窗/切皮肤/防录屏设置联动/静止功耗/拾取零回归）。

---

## 5. 工具与执行防坑备忘

- **MCP SuperAssistant JSONL 协议**：每条 JSONL 必须严格单行；参数键名是 `"key"`；`read_files` 数组键名是 `"items"`；路径需加前缀 `Web-MCP-Gemini-GoogleAIbuild/Google AI Build/Anything-To-Prompt-main/`。
- **Windows PowerShell 与前端构建规范**：
  - 本机 `npm@11.20.0` + `node@v26.13.1` 存在 `node-tar` `ENOTEMPTY` 缺陷，前端依赖安装统一在 `apps/desktop/ui` 使用 `npx --yes pnpm@10 install --shamefully-hoist --no-lockfile --prefer-offline --registry=https://registry.npmmirror.com`。
  - PowerShell 重编单文件 UI 使用 `$env:SINGLE_FILE = '1'; & .\node_modules\.bin\vite.cmd build` 并拷贝 `dist/index.html` 至 `apps/desktop/src/bar-ui.html` 后删除 `dist/`。
  - 整篇文档写入优先使用 PowerShell `[System.IO.File]::WriteAllText` 配合单引号 here-string，杜绝转义控制字符污染。
