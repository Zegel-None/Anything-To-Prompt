# Anything-to-Prompt 下一阶段演进路线图

- **文档定位**：正式演进路线图文档（由清债蜂群 `planner` 规划、`integrator` 审校落盘至 `docs/ROADMAP_NEXT.md`）
- **基线快照**：`main` @ `97ee159`（`v0.12.10`），承接本轮清债蜂群 Stage 2（`S2-1 ~ S2-4`）、Stage 3（`S3-01 ~ S3-21`）以及 Phase 2（`ADR-015`：EXE 残留与孤儿 WebView2 锁清理、Listary 分页全盘秒搜、退役插件市场与本地视觉模型、停靠 `2px` 淡淡细线把手）之后的延期项、覆盖率缺口与开放产品/架构决策
- **综合输入源**：
  - 侦察与分诊产物：`scratch/recon-{rust,ui,eco,baseline}.md`、`scratch/debt-backlog.md`（重点 §2 共享变更请求、§5 延期项与覆盖率缺口）
  - 仓库核心文档：`README.md`、`README_EN.md`、`docs/ADR.md`（`ADR-001 ~ ADR-015`）、`docs/CODEX_INTEGRATION_BOUNDARY.md`（第六节）、`harnesses/README.md`、`docs/archive/` 已归档计划/审计文档，以及现存 3 份带图历史 `docs/BUG_REPORT*.md` 与 `docs/bug-reports/`

---

## 0. 当前基线与阶段边界总览

### 0.1 已落地与本轮清债已承接范围（不重复立项）
- **历史缺陷报告清零现状**：`docs/` 根目录现存 7 份 `BUG_REPORT_*.md`（`v0.12.6`–`v0.12.9`）所涉缺陷均已在 `v0.12.7`–`v0.12.10` 功能闭环；其中 4 份纯文本报告随本轮 `S3-15` 归档，剩余 **3 份附带 12 张取证截图（`docs/bug-reports/` 共 2.78 MB，占 `docs/` 体积 91%）** 的历史报告纳入本路线图 `v0.13.0` 统一处置。
- **需求与方案现状**：
  - `REMEDIATION_PLAN_PICK_ENGINE.md`（Batch A/B/C）已全部执行完毕；其上游 `AUDIT_PICK_ENGINE_PHASE1_4.md` 遗留 3 项（`TD-B05`）中，祖先 `class_name` 与 `picked_hitmap` 胶囊头由 `S3-20` 收口，**剩余 11 处活跃旧 STA `UIAutomation::new()`（`TD-B05b`）** 纳入本路线图 `v0.13.x`。
  - `REQUIREMENTS_v0.12.9_capsule_and_handle.md` 需求 A/B 已落地（需求 B 由 `ADR-008` 演进替代），遗留的死导出与侧边把手配置漂移（`DOC-04`）纳入本路线图及业主决策。
  - `PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md` Phase 0–4 已合并入 `v0.12.10`（且已演进出 `ZeroWdaMagnifier`），唯 **Phase 5 业主实机全场景回归验收** 仍处于 `[ ] 待启动`，列为 `v0.13.0` 首要门禁。
- **本轮 Stage 2 / Stage 3 与 Phase 2 已覆盖**：Windows 跨平台构建（`SCR-01`）、`rusqlite` 安全升级（`SCR-02`）、`@assistant-ui/react*` 锁版本（`SCR-04`）、本地 `tsx` + `tsconfig.test.json`（`SCR-03`）、高危安全/内存修复（`RS-01~05/07~14/18/20`）、前端核心热点 Bug（`UI-01~06/16`）、门禁脚本加固（`S2-4`）、主要外向文档重写（`S3-14/15`），以及 **Phase 2（`ADR-015`）**：彻底删除插件市场与本地视觉模型（命令清单 86 → **70**）、落地 Listary 风格全盘秒搜真分页与快捷键、落地 EXE 启动残留与孤儿 WebView2 锁清理、落地停靠收起态 `2px` 淡淡细线把手。

### 0.2 里程碑演进路线图与优先级准则

```mermaid
flowchart LR
  B["v0.12.10 + 清债蜂群<br/>(Stage 2 & Stage 3 合入)"] --> M1["v0.13.0<br/>实机验收 · 覆盖率基建<br/>产包瘦身 · 共享收尾"]
  M1 --> D{"业主决策门禁<br/>(D-01 ~ D-07)"}
  M1 --> M2["v0.13.x<br/>UIA6全量清零 · 去重卫生<br/>可见性收敛 · Clippy零告警"]
  D --> M3["v0.14.0<br/>前后端上帝文件拆解<br/>化石退役/孤岛UI落地 · SSOT"]
  M2 --> M3
  M3 --> M4["v0.14.x / 持续研究<br/>Codex开放研究 · 覆盖率≥70%<br/>CI 棘轮自动化"]
```

**优先级排序统一理由**：
1. **P0（发布前硬门禁 / 安全与真机验证）**：未经实机验证的底层/图形改动（`PLAN_A` Phase 5 与 Stage 2/3 + Phase 2 运行时修复回归）阻断发版，置顶于 `v0.13.0`（`SCR-02` SQLite CVE 已落地闭环）。
2. **P1（测试护栏先于重构）**：前端行覆盖仍在爬坡期，Rust 仍有若干高体量 0 `#[test]` 模块且无 `llvm-cov` 行覆盖数据；按工程纪律严禁对 0% 覆盖热点直接做大拆解，因此测试基建必须排在 `v0.13.0`，解锁 `v0.14.0` 架构拆解。
3. **P1/P2（无决策阻塞的确定性专项治理）**：剩余 11 处旧 STA `UIAutomation::new()` 迁移、高收益去重、机械可见性收窄与 Clippy 清零不依赖产品方向拍板，排入 `v0.13.x` 持续降债。
4. **P2（强依赖业主决策的架构减重与功能取舍）**：Gen-1/2 化石与剩余 43 个非活跃 Tauri 命令（总命令已由 86 降至 **70**）、`harness_registry` SSOT、`capabilities/remote.json` 权限收缩、DSH Twin 路由与上帝文件拆解均涉及产品边界或大面重构，待业主决策闭环 + 覆盖率达标后于 `v0.14.0` 稳步落地。
5. **P3（外部依赖驱动研究项）**：Codex 官方未公开机制研究受上游客户端演进约束，列为 `v0.14.x` 持续跟踪项，不阻塞主线发版。

---

## 1. Milestone `v0.13.0` — 实机验收闭环、测试护栏建立与产包瘦身

> **版本定位**：清债蜂群与 Phase 2 合入后的首个稳定发布版。补齐实机验证缺口、落地剩余低风险共享变更（`SCR-05/07` 与历史 PNG 归档；`SCR-02` 已落地、`SCR-08` 随本地视觉退役移除）、建立前后端组件/覆盖率测试基建，为后续架构重构铺设安全网。

### 1.1 `M1-1`：方案 A Phase 5 与 Stage 2/3 运行时修复全场景实机回归验收（P0）
- **目标**：关闭 `PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md` 唯一未勾选项（Phase 5），同步完成 Stage 2 `S2-3` 与 Stage 3 `S3-08/09/10` 全部运行时行为修复的真机验证，并修订 `ADR-014` 与代码事实的偏差（`DOC-R6`）。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/backdrop_stream.rs`、`window.rs`、`lib.rs`、`broker.rs`、`harness_sync.rs`
  - `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`DesktopBarApp.tsx`、`apps/desktop/src/overlay.js`
  - `docs/ADR.md`（修订 `ADR-014`：补记 `ZeroWdaMagnifier` 默认可见路径与 `lib.rs:4289` 帧拷贝实态）、`docs/FIX_HISTORY.md`
- **验收标准**：
  1. **方案 A Phase 5 七场景通过**：网页/本地视频、滚屏信息流、无边框窗口化游戏、突现弹窗、拖窗均实现 45–60 FPS 实时折射；`hideFromScreenCapture=false` 时 OBS/远程桌面可见悬浮条且无自捕获鬼影；液态玻璃静止空闲时前端 rAF 停泵（`UI-01`）且主进程 CPU 趋近 0%；按钮/Excel/WPS/PPT/SolidWorks 拾取零回归。
  2. **Stage 2/3 运行时修复真机核验清单全通过**：托盘开关二次显示（`RS-08`）、并发注册工作区+改设置无丢失（`RS-09`）、原生 `#32770` 文件弹窗并发不压底且关闭后遮罩置顶恢复（`RS-13`）、中权 Broker 异常退出无管道挂死（`RS-10`）、SolidWorks 画刷/框选零挂死（`RS-03`）、桌面首次拾取胶囊从 `#1` 起跳（`UI-02`）、Codex 后台文件变化不串刷其他 Harness（`UI-03`）。
  3. `docs/ADR.md` 中 `ADR-014` 已如实反映 `ZeroWdaMagnifier` 与 `atpbackdrop://` 当前实现，并核验 `npm run gate` 全绿。
- **风险与依赖**：依赖 Stage 2/3 全部合并并产出 Release EXE；依赖业主在双屏/高 DPI/OBS/SolidWorks 真实环境中手动执行验收（按项目规矩不自动拉起 EXE）。
- **优先级排序理由**：P0 首位。无实机闭环前无法确认 `v0.12.10` 方案 A 与清债修复在真机图形/Hook/COM 环境下的稳定性，直接决定能否发布 `v0.13.0`。

### 1.2 `M1-2`：单文件产包瘦身与共享变更收尾（`SCR-07`、`SCR-05`、历史 PNG 二次归档）（P1）
- **状态更新**：`SCR-02`（`rusqlite` 安全升级）已在前序阶段落地闭环；`SCR-08`（`apps/vision-sidecar` 依赖对齐）随本地视觉模型彻底删除而移除。
- **目标**：集中处理剩余低风险共享/禁区变更，将 `bar-ui.html` 体积压降 ~30%+，补齐依赖清单卫生，清理 `docs/` 根层剩余 3 份带图历史缺陷报告。
- **涉及模块**：
  - `apps/desktop/ui/vite.config.ts`、`apps/desktop/ui/src/main.tsx`、`apps/desktop/src/bar-ui.html`、`docs/FONT_LICENSES.md`（`SCR-07` / `UI-19` / `DOC-02`）
  - `apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json`、新增根 `knip.json`（`SCR-05` / `UI-DC-03` / `TD-B12a`）
  - `docs/BUG_REPORT_v0.12.8_sixteen_issues.md`、`docs/BUG_REPORT_v0.12.9_pick_self_attribution.md`、`docs/BUG_REPORT_v0.12.9_skin_render_gap.md`、`docs/bug-reports/**`（12 张 PNG，2.78 MB）
- **验收标准**：
  1. `bar-ui.html` 剥离 13 个 IE11 遗留 `.woff`（立减 ~339 KB）且 `SINGLE_FILE=1` 产包不再包含 `App.tsx` / `DockMotionSimulator.tsx` / `PICK_POOL_12` 演示代码（产物中 `git grep` 不再命中 `dock_motion.rs` / `BOM明细表`），总体积显著低于 `1.35 MB`；浏览器 `vite dev` 预览台不受影响；`scripts/verify-ui-bundle.mjs` 与 `npm run gate` 全绿。
  2. 移除未用依赖 `clsx`/`tailwind-merge` 后全量构建与单测通过；新增 `knip.json` 使 `knip` 误报率降至 `< 5%`（解除根配置熔断）。
  3. 3 份含图历史 Bug 报告及 12 张 PNG 按业主决策（`D-07`）完成归档至 `docs/archive/bug-reports/` 或迁出瘦身，且 `G1` 零死链校验通过。
- **风险与依赖**：`SCR-07` 需防止排除预览入口时破坏 `verify-ui-bundle.mjs` 标记或 WebView2 字体回退。
- **优先级排序理由**：P1。`UI-19` 直接降低 WebView2 每次启动解析与常驻内存开销；其余共享变更改动清晰、收益确定，最适合在发版窗口由单线 Integrator 收口。

### 1.3 `M1-3`：前后端覆盖率缺口补齐计划（Phase A — 解锁重构与修复 `UI-07`/`UI-10`）（P1）
- **目标**：打破「全仓 Top 热点 0% 覆盖不敢动」的僵局，建立前端组件级测试能力和 Rust 真实行覆盖度量，顺带修复被 0% 覆盖阻塞的 2 项交互缺陷（`UI-07`、`UI-10`）。
- **进展说明**：Phase 2 已为新增纯逻辑补齐 `quickSearchLogic.test.ts` 与 `motionConfig.test.ts`，并在后端补齐 `process_guard.rs`、`elevation.rs` 与 `search.rs` 分页/空格定位单测；已删除的 `pick/vision/` 不再计入补测清单。
- **涉及模块**：
  - **前端测试基建与核心 0% 模块**：引入 `happy-dom`（或 `jsdom`）+ 轻量 React 渲染测试辅助，为 `DockMotionShell.tsx`（#1 热点）、`FourSchemes.tsx`（#4/#12）、`SixColumnPanel.tsx`（#20）、`QuickSearchPanel.tsx`、`PickPillStrip.tsx`、`DesktopBarApp.tsx`（补全 `handleLifecycleAction` 状态转移）建立 characterization 测试；同步修复 `UI-07`（非底边任务栏坐标与 `FourSchemes.tsx` 硬编码 `calc(100vh - 56px)`）与 `UI-10`（空态预览台测试文案泄漏）。
  - **Rust 真实覆盖率与剩余高危 0 `#[test]` 模块**：配置 `cargo-llvm-cov` 采集脚本（本地/CI 可选执行），为剩余高体量 0 测试模块补齐 characterization 测试：`harness/executors.rs`、`pick/office_flow.rs`、`pick/solidworks_flow.rs`、`tray.rs`；同时消除 `harness/mod.rs:1440` 对本机真实用户目录的隐式依赖。
  - **DSH 插件最小测试锁**：为 `packages/anything-to-prompt/lib/{index,client}.js` 补 `node:test` characterization 测试（锁定实例发现 JSON 原子写入/清理、`--ensure-running` 拉起、`#atp_session=` 深链），为后续 `ECO-07` 清理提供安全网。
- **验收标准**：
  1. 前端 `c8` 总行覆盖率提升至 **≥ 45%**；`DockMotionShell.tsx`、`FourSchemes.tsx`、`SixColumnPanel.tsx`、`QuickSearchPanel.tsx`、`PickPillStrip.tsx`、`DesktopBarApp.tsx`、`tauriBridge.ts` 均脱离 0% 覆盖。
  2. `UI-07`（顶/左/右任务栏拖拽边界与磁吸预览、超高任务栏竖版高度）与 `UI-10`（生产态空抽屉文案）附回归单测修复通过。
  3. Rust 0 `#[test]` 且 >200 行的活跃生产模块数降至 **≤ 2 个**（仅允许已标待退役的 `orchestrator/win_tracker.rs` 等 Class C 遗留除外），并产出首份 `cargo llvm-cov --lib --summary-only` 覆盖率基线报告。
  4. `packages/anything-to-prompt` 拥有可独立执行的 `node:test` 套件并全绿。
- **风险与依赖**：React 19 + `node:test`/`tsx` 与 `happy-dom` 集成需注意 ESM/JSX 转换与 `ResizeObserver`/`MutationObserver` polyfill；Rust `executors.rs`/`office_flow.rs` 需优先抽纯函数或用 Mock 管道/坐标夹具，严禁引入真机环境依赖导致 flaky。
- **优先级排序理由**：P1。没有 characterization 测试护航，`v0.14.0` 的上帝组件/上帝文件拆解和 `UI-07`/`ECO-07` 清理均违反零回归纪律。

### 1.4 `M1-4`：空闲零空转与后台资源优化（`RS-16` 专项 + `atpbackdrop://` 零拷贝评估）（**已按业主拍板暂缓，延后至 `v0.14.x+` 后续里程碑**）
- **业主拍板状态（2026-12-05，详见 `ADR-015` / `D-06`）**：**「省资源 `RS-16` 先不着急，后面再说」**。本项从 `v0.13.0` 阻塞清单移出，保留技术方案备查，待后续里程碑有明确续航/低功耗诉求时再重启实施。
- **目标（延后储备）**：压降常驻 CPU 唤醒次数与内存拷贝开销。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/window.rs`（`start_stage_hit_poller` 60Hz 常驻轮询）
  - `apps/desktop/src-tauri/src/lib.rs`（`start_dsh_health_monitor` 静默自启 `dsh.cmd web --no-open` 与 `atpbackdrop://` 帧堆拷贝）
  - `apps/desktop/src-tauri/src/dsh.rs`（全舞台下无效触发遗留 `orchestrator::push_snapshot_to_strip` 全桌 `EnumWindows`）
- **验收标准（重启时适用）**：
  1. 全舞台激活时 `dsh.rs` 跳过 `push_snapshot_to_strip`（零全桌 `EnumWindows` 浪费）。
  2. 经业主再次批准后，实施隐藏态 hit poller 休眠/降频（唤醒延迟 `< 16ms`）与 DSH 按需拉起策略，并配状态机单测 + 真机手测。
  3. 评估 Tauri v2 `Response` 复用 `Arc<Vec<u8>>` / `bytes` 避免 `atpbackdrop://` 整帧拷贝。
- **风险与依赖**：`start_stage_hit_poller` 休眠状态机若漏唤醒信号会导致点击穿透卡死，重启前必须配状态机单测与真机验证。
- **优先级排序理由**：P3（暂缓）。业主明确暂不投入该项优化，优先保障核心交互稳定性与功能体验。

---

## 2. Milestone `v0.13.x` — 拾取引擎全量 UIA6 统一、跨模块去重与代码卫生

> **版本定位**：1–2 个平滑维护小版本，专攻不依赖大架构决策、但长期拉高维护成本与缺陷复发率的系统性技术债。

### 2.1 `M2-1`：剩余 11 处活跃旧 STA `UIAutomation::new()` 清零迁移（`TD-B05b`）（P1）
- **目标**：彻底清除生产活跃路径中无事务超时的旧版 STA `uiautomation::UIAutomation::new()`，全链路收口到带预算/超时与 R1 SolidWorks 守卫的 `uia_fast` 通道（对齐 `ADR-012` / `ADR-013`）。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/pick/mod.rs:1972`（另有 `:939` 位于未调用 `inspect_hover_at` 随 `M2-3` 清理）
  - `apps/desktop/src-tauri/src/pick/probe.rs:438`
  - `apps/desktop/src-tauri/src/pick/adapters/{browser.rs:93, office.rs:626, terminal.rs:105, wave_b.rs:101,151,524}`
  - `apps/desktop/src-tauri/src/harness/focus.rs:290`、`apps/desktop/src-tauri/src/orchestrator/native_inject.rs:293`（若 `orchestrator/` 决策退役，则后者随 `M3-3` 直接移除）
- **验收标准**：
  1. 活跃生产代码中旧 STA `uiautomation::UIAutomation::new()` 数量降至 **0 处**（或仅在 `probe.rs` CLI 离线诊断分支显式白名单注释保留，且受 `is_uia_forbidden_for_pid` 守卫）。
  2. 上述全部入口均施加 `is_uia_forbidden_for_pid` 守卫与有界事务超时（杜绝跨进程无超时挂死）。
  3. 浏览器/Office/WPS/终端/Wave-B 适配器单测与实机抽检全通过，SolidWorks 零 UIA 禁令无回归。
- **风险与依赖**：部分适配器（如 `browser.rs` 地址栏、`office.rs` 文档树、`wave_b.rs` 特定控件）依赖特定 Pattern（`ValuePattern`/`TextPattern`），需在 `uia_fast.rs` 补齐相应轻量查询接口后再逐适配器替换，切忌一把梭。依赖 `S3-09` 已完成的 `brush_scan`/`blue_selection` 迁移范式。
- **优先级排序理由**：P1。旧 STA `UIAutomation::new()` 无超时、易污染 COM 套间且存在 SolidWorks 挂死隐患，是 `AUDIT_PICK_ENGINE_PHASE1_4.md` 最大的未完结尾巴。

### 2.2 `M2-2`：Rust 跨文件代码克隆收敛与运行时卫生加固（`RS-21 ~ RS-25`、`RS-15b`、`RS-27`）（P2）
- **目标**：消除 `jscpd` 热点克隆与多处重复 Win32 样板，防止行为漂移（类似 `acp.rs` 与 `codex_watch.rs` 已发生的分叉），并补齐日志/临时文件磁盘卫生。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/harness/executors.rs:826-857, 995-1063, 1076, 1165-1231, 1483`（`RS-21`：抽 `CodexAppServerSession` 消除 67L 克隆，并将硬编码 `"version": "0.12.2"` 改为 `env!("CARGO_PKG_VERSION")`）
  - 新增 `apps/desktop/src-tauri/src/win32_dir_watch.rs` + `codex_watch.rs` + `antigravity_watch.rs` + `lib.rs` 模块注册（`RS-22`）
  - `apps/desktop/src-tauri/src/win32_util.rs` + `broker.rs` + `harness_sync.rs` + 6 个重复调用 `OpenProcess`/`to_wide`/`now_ms` 的文件（`RS-23`、`RS-25`）
  - `apps/desktop/src-tauri/src/broker.rs` / `lib.rs` / `harness/transcript.rs`（`RS-24`：合并 19 字段 `TurnRequestSpec`）
  - `apps/desktop/src-tauri/src/lib.rs:2702-2739, 3376-3387, 3464-3472`、`plugin_sync.rs:186`、`harness_sync.rs:1402-1416`（`RS-15b`：关键 JSON 原子写、`bar.log` 大小轮转、`paste-*.png` 与 `%TEMP%\atp-prompts` 启动 TTL 清理；`RS-27`：异步 worker 线程 `.expect()` 降级为错误日志）
- **验收标准**：
  1. `jscpd` 在 `src-tauri/src/` 的热点克隆组数下降 **≥ 60%**；全仓不再存在硬编码旧客户端版本号 `"0.12.2"`。
  2. `bar.log` 单文件超过阈值（如 5 MB）自动轮转保留最近 3 份；超过 TTL（如 7 天）的临时 `paste-*.png` 与 `atp-prompts/prompt-*.md` 启动期自动清理且配单元测试。
  3. 全部改动保持零行为回归，`npm run gate` 与 `cargo clippy --all-targets` 全绿。
- **风险与依赖**：`RS-21` 依赖 `M1-3` 先为 `executors.rs` 补 characterization 测试；`RS-22/23/24` 涉及 `lib.rs` 公共类型/模块声明，宜拆分为 3–4 个独立小 PR 顺序合入，单 PR ≤ 400 行。
- **优先级排序理由**：P2。高收益降维护成本且无需产品拍板，同时可借 `RS-24`（`TurnRequestSpec`）大幅削减 `clippy::too_many_arguments` 告警（为 `M2-4` 铺路）。

### 2.3 `M2-3`：Class B/C 死代码阶梯收敛与 Rust 可见性收窄（`DC-01/02b/03/05`、`UI-DC-04..12`、`ECO-06/10b/11`）（P2）
- **目标**：严格按 `02-deadcode-protocol.md` 完成已核验 Class C 候选的安全退场，解决 `Cargo.toml:10` `crate-type = ["rlib"]` 掩盖 Rust 死代码告警的结构性盲区。
- **涉及模块**：
  - **Rust 可见性与精准清理**：
    - `apps/desktop/src-tauri/src/harness/dsh_api.rs:31, 705, 2169`（`DC-01`：确认后移除 `ActiveDshTurn.origin` 与冗余包装 `parse_dsh_catalog_from_session_list`，单测直连 `_with_workspaces`）；
    - `apps/desktop/src-tauri/src/captures.rs:684`（`DC-02b`：先收窄为 `pub(crate)` 确认无调试入口后移除）；
    - `apps/desktop/src-tauri/src/window.rs:2242-2451` + `docs/CODEBASE_INDEX.md:17`（`DC-03` / `TD-B10`：在 `ADR-014` 确认稳定后退役 5 个 Plan-A 遗留 `pub` 符号及旧单测）；
    - `DC-05` 12 处 0 生产调用 `pub fn`（`window.rs`×6、`dsh.rs`×2、`dsh_api.rs:52`、`acp.rs:1084`、`pick/mod.rs:938`、`hooks.rs:441`）：收窄非跨 crate 符号可见性为 `pub(crate)`，配合局部 `#[warn(unreachable_pub)]` 由 `rustc` 确诊后再删（删 `pick/mod.rs:938` 同步消除 1 处旧 `UIAutomation::new()`）。
  - **前端清理（`UI-DC-04..12`）**：在 `DesktopBarApp.tsx:926-929` 复用 `dockStateLogic.ts:451` `shouldAcceptVisibilitySeq`（消除重复实现）；移除未用类型 `HarnessId`（`harnesses.ts:1`）、已废弃双击把手辅助 `shouldToggleOrientationOnHandleTap`（`dockStateLogic.ts:661`）、死监听 `atp:active-harness`（`DesktopBarApp.tsx:1215`，确认 Rust 无需跨窗广播后）、死 Prop `onSwitchOrientation`/`onPolarityChange`（`FourSchemes.tsx`）、精简 `PickPillStrip.tsx` vs `capsuleFormat.ts` 双份坐标计算（`UI-DC-12`）；`hideSideHandlesWhenIdle`/`handleIdleOpacity` 按决策 `D-04` 落地。
  - **生态杂物清理（经 `D-05` 确认）**：移除或转发废弃脚本 `scripts/install-plugin.ps1`（`ECO-06`），归档或移除 `tools/ui_overlap_gate.py`（`ECO-10b`），移除 AI Studio 残留 `metadata.json` 与 `public/assets/aistudio/image_e5234fd9.png`（`ECO-11`）。
- **验收标准**：
  1. 每批清理均先跑 `gitnexus context` + `impact --include-tests` + `git grep` 复核并拆为独立纯清理提交，单提交通过 `npm run gate`。
  2. Rust 非跨 crate 公共符号可见性收窄后，新增死代码能被 `rustc dead_code` 自动捕获，不再被 `rlib` 静默掩盖。
  3. 同步更新 `docs/CODEBASE_INDEX.md` 确保 `G1` 零死链、无死符号。
- **风险与依赖**：`DC-01/03/05` 涉及调整仅测试废弃符号的单测，必须经 `verifier` 审核确认未削弱有效生产覆盖；`UI-DC-04/05/08/11` 与 `ECO-06/10b/11` 分别依赖 `D-01`/`D-04`/`D-05` 拍板。
- **优先级排序理由**：P2。清除噪音代码与伪公开 API，能直接减小 `v0.14.0` 上帝文件拆解的体量与心智负担。

### 2.4 `M2-4`：Rust Clippy 告警清零门禁与中长期供应链治理（`RS-28`、`TD-B02`）（P2）
- **目标**：将基线剩余的签名类 Clippy 告警（`too_many_arguments`、`large_enum_variant`、`type_complexity` 等）压至 **0 告警**，并将 Clippy 接入 `npm run gate` 形成永久防回退棘轮；建立非活跃 OSV 通告的周期性治理机制。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/{acp.rs, harness/executors.rs, broker.rs, pick/adapters/solidworks.rs, ...}`（配合 `M2-2` `TurnRequestSpec` 与 `Box<...>` 消除 `large_enum_variant`）
  - `scripts/verify-completion-gate.mjs`（在 `G5` 新增可选或必选 `cargo clippy --all-targets -- -D warnings` 门禁）
  - `apps/desktop/src-tauri/Cargo.toml`、`Cargo.lock`（治理 `chrono@0.4.45` `RUSTSEC-2026-0543`、`proc-macro-error@1.0.4` `RUSTSEC-2024-0370`；对 5 项 Linux-only 传递依赖 `glib`/`zbus_names`/`zvariant` 建立 `osv-scanner` 平台忽略配置并随 Tauri 2 小版本升级跟踪消除）
- **验收标准**：
  1. `cargo clippy --all-targets --manifest-path apps/desktop/src-tauri/Cargo.toml -- -D warnings` 退出码 `0`（唯一告警从基线 54 降至 **0**）。
  2. `scripts/verify-completion-gate.mjs` 纳入 Clippy 0-warning 检查且 `npm run gate` 全绿。
  3. `osv-scanner` 在 Windows 目标下活跃漏洞为 **0**，unmaintained 依赖有明确升级或替换结果。
- **风险与依赖**：依赖 `M2-2` 合并 `TurnRequestSpec`（天然消解 `acp.rs`/`executors.rs` 13 参数告警）与 `M2-3` 清理 `dead_code`；`proc-macro-error` 可能为三方宏 crate 传递依赖，需确认上游是否已迁 `proc-macro-error2`。
- **优先级排序理由**：P2。先治本（去重+结构收敛）再上硬门禁，避免为了凑零告警而滥用 `#[allow(clippy::...)]`。

---

## 3. Milestone `v0.14.0` — 核心架构减重（上帝文件拆解）与产品边界定型

> **版本定位**：重大内部架构升级版。在 `M1-3` 测试护栏到位且业主完成 `D-01 ~ D-07` 全部决策后，系统性拆解全仓复杂度 Top 热点、落实产品孤岛与 Gen-1/2 化石的最终形态，建立可持续迭代的模块化边界。

### 3.1 `M3-1`：前端四大上帝组件拆解与 `overlay.js` 解耦（`UI-12 ~ UI-15`、`UI-17`、`UI-18`）（P1）
- **目标**：消灭全仓排名 #1、#4、#11、#12、#16、#20 的前端超高复杂度热点，消除 render 期布局读取与 5 层嵌套三元式，同步建立 `overlay.js` 与 Rust 的手势契约校验。
- **涉及模块**：
  - `apps/desktop/ui/src/components/DockMotionShell.tsx`（1,535L，#1 热点 CCN=160）→ 拆为 `hooks/useDockDrag.ts`、`hooks/useDockResize.ts`、`components/CollapsedEdgeHandle.tsx`、`components/TopThreeSectionHandle.tsx` + 薄壳组件
  - `apps/desktop/ui/src/components/FourSchemes.tsx`（1,481L，#4/#12）→ 提取 `useControlledPanel`、共享 `SixColumnPanel` props、5 皮肤样式查找表、`HorizontalMessageDrawer`、`ComposerActionBar`
  - `apps/desktop/ui/src/DesktopBarApp.tsx`（2,363L，#11，31 `useState` + 27 `useRef`）→ 拆出 `useSystemColorScheme`、`useBarHitRectSync`、`useBackdropLifecycle`、`useHarnessCatalog`、`useLifecycleBridge`（并抽纯函数 reducer 承接 `handleLifecycleAction`）
  - `apps/desktop/ui/src/components/SixColumnPanel.tsx`（1,445L，#20）→ 拆出 `SessionColumn`、`SkinSettingsColumn`、`VerticalFlyoutRail`，将 `:1118-1152` 的 `railRef.current.getBoundingClientRect()` 移出 render 放入事件/effect
  - `apps/desktop/src/overlay.js`（1,245L，#16）→ 拆解 `redraw`（CCN=75）为子绘制函数；为 `classifyBlueGesture` 与 Rust `pick/blue_selection.rs:6` 建立跨语言 JSON 黄金测试夹具，杜绝人工同步漂移
  - `apps/desktop/ui/src/App.tsx`（1,208L）→ 复用共享 `useSystemColorScheme` 与 `formatLatestAssistantPreview`
- **验收标准**：
  1. `debt-scan`（`lizard`）复测：上述全部组件单函数 CCN 降至 `≤ 25`、单文件行数降至 `≤ 600L`，前端热点全部退出全仓 Top 10。
  2. `SixColumnPanel` 渲染阶段零 `getBoundingClientRect()` 同步读取；`overlay.js` 与 `blue_selection.rs` 共用同一份手势测试向量全绿。
  3. 全部拆分纯重构零行为回归，前端单测 + `verify-ui-bundle.mjs` + `npm run gate` 全绿，实机回归四边停靠/拖拽/调尺寸/7 列飞出/拾取流畅无闪烁。
- **风险与依赖**：**强依赖 `M1-3` 前端组件 characterization 测试先就位**；按单组件独立切片顺序合入，每片完成后更新 `CODEBASE_INDEX.md` 并重建 `bar-ui.html`。
- **优先级排序理由**：P1。`DockMotionShell` 与 `DesktopBarApp` 几乎是每次体验需求的必经热点（churn 2,349 / 3,507），重构后大幅降低交互回归率。

### 3.2 `M3-2`：Rust 五大上帝文件与高复杂度热点模块化拆解（P1）
- **目标**：将 4,885 行的 `lib.rs` 及 `hooks.rs`、`pick/mod.rs`、`solidworks.rs`、`hitmap.rs`、`office_flow.rs`、`harness/*` 拆分为职责单一、易于单测的子模块。
- **涉及模块**：
  - `apps/desktop/src-tauri/src/lib.rs`（4,885L，#2/#3/#6/#17/#18 热点）→ 拆出 `cli.rs`、`router/hook_router.rs`、`router/state_dispatch.rs`、`commands/{bar,harness,settings,pick,search,plugins}.rs`（`lib.rs` 收敛为应用装配与 `generate_handler!` 入口 `< 600L`）
  - `apps/desktop/src-tauri/src/hooks.rs`（2,329L，#5/#24）→ 拆出纯函数手势状态转换器（零 Win32 依赖）+ RawInput 窗口管理 + `WH_MOUSE_LL` 回调封装
  - `apps/desktop/src-tauri/src/pick/mod.rs`（3,858L，#7/#9/#14）→ 按 `hover.rs` / `tap.rs` / `capsule.rs` 拆解；`pick/adapters/solidworks.rs` 剩余 3 热点（`detect_hovered_button_rect_in_rgba` / `ocr_crop_from_raw_capture` / `inspect_win32_ui_control_at`）与 `pick/hitmap.rs::segment_horizontal_ribbon_entries`、`pick/office_flow.rs::try_execute_office_drag_pick` 拆阶段纯函数
  - `apps/desktop/src-tauri/src/harness/{executors,catalog,transcript}.rs` + `harness_sync.rs`（#21/#26/#27/#29）→ 拆离协议握手、事件流泵与本地目录解析纯逻辑
- **验收标准**：
  1. `lib.rs` 降至 `< 800L`，`start_hook_event_router` / `dispatch_state_event` / `start_input_hooks` / `inspect_hover_at_with_context` / `execute_tap_pick` 单函数 CCN 均降至 `≤ 30`。
  2. 70 个（或决策精简后的）`#[tauri::command]` 签名、`build.rs`、`capabilities/` 四端一致守卫测试全绿。
  3. 全量 `cargo test --lib` 与 `npm run gate` 全绿，且同步更新 `docs/CODEBASE_INDEX.md`（符号与路径零死链）。
- **风险与依赖**：**强依赖 `M1-3`（补齐 `executors`/`office_flow`/`transcript` 覆盖）与 `M3-3` 决策方向（先清理退役代码再拆 `lib.rs` 可省 ~30% 无用搬运）**；拆分期间严格保持纯结构搬迁与行为改动分离。
- **优先级排序理由**：P1。`lib.rs` 独占全仓 Top 30 中 5 个热点且几乎所有后端切片的上游影响面均汇入 `lib.rs`，拆解后可彻底解除未来并行开发瓶颈。

### 3.3 `M3-3`：Gen-1/2 架构化石处置与剩余 43 个非活跃 Tauri 命令/远程 ACL 收口（`DC-06`、`ECO-04`、`TD-B09`、`RS-19`、`UI-DC-02`）（P1，依赖决策 `D-01` & `D-03`）
- **Phase 2 已完成部分（`ADR-015`）**：
  - 已彻底删除 **深度追踪插件市场**（11 条 `adapter_plugins_*` 命令、`adapter-registry/`、`pick/adapter_plugins.rs`、`docs/ADAPTER_PLUGIN_SPEC.md`）与 **本地视觉模型 Sidecar**（5 条 `vision_*` 命令、`apps/vision-sidecar/`、`pick/vision/`），四端 Tauri 命令总数已由 86 降至 **70**；
  - 已在 Gen-3 完整落地 **Listary 风格全盘瞬时秒搜**（全部 5 条 `quick_search_*` 命令已由 `QuickSearchPanel.tsx` / `DesktopBarApp.tsx` 消费并支持真分页与快捷键）。
- **剩余目标**：清除剩余 Gen-1/2 架构化石与 43 条非活跃高权 Tauri 命令，收紧 `capabilities/remote.json` 安全攻击面。
- **涉及模块**：
  - Gen-1/2 遗留模块：`apps/desktop/src-tauri/src/state.rs`（919L）、`window.rs` ~1,500L `SetWindowRgn`/`slide_docked_bar` 路径、`orchestrator/`（2,643L，46 `unsafe`）、`apps/desktop/src/control-strip.{html,js}`（676L）、`apps/desktop/src/index.html`（若 `orchestrator` 退役），及托盘 `window.__DSB_BRIDGE__.openSettings()` 联动
  - 权限与注册清单：`apps/desktop/src-tauri/src/lib.rs`、`build.rs`、`capabilities/{local,remote}.json`、`permissions/autogenerated/*.toml`
- **验收标准**：
  - 对确认退役的 Gen-1/2 化石先在 `v0.13.x` 打 deprecation tombstone 日志确认零实机调用，随后在 `v0.14.0` 整块移除对应代码、静态文件与四端命令清单，并收紧 `capabilities/remote.json` 至最小 origin/命令集合（或彻底移除 `remote.json`）。
  - 最终达到：**已注册 Tauri 命令与活跃调用者（React UI / `overlay.js` / 已登记外部消费者）100% 一一对应，零孤儿命令**。
- **风险与依赖**：**阻塞于业主决策 `D-01`（Gen-1/2 化石退役）与 `D-03`**；移除 `orchestrator/` 须同步确认 `apps/desktop/src/index.html` 与 `bar_reconnect` 无在用 DSH 原生窗依赖；移除任何命令必须同步四端清单并更新 `lib.rs` 守卫测试。
- **优先级排序理由**：P1（决策就绪后）。继续消除约 4,000+ 行不可达/低活性化石代码的维护税，并收窄 WebView2 本地提权 IPC 攻击面。

### 3.4 `M3-4`：`harness_registry` SSOT 定型与 DSH 伴随生态现代化（`DC-04`、`ECO-05`、`ECO-07`、`SCR-09`、`ECO-09` 进阶）（P2，依赖决策 `D-02` & `D-05`）
- **目标**：终结 `harnesses/*/harness.json`「编译期生成却生产零消费」的尴尬状态，清理 DSH 伴随插件废弃 HTTP Twin 端点，并使 MCP 安装流与 DSH 插件规范对齐。
- **涉及模块**：
  - `harnesses/*/harness.json`、`harnesses/README.md`、`apps/desktop/src-tauri/build.rs:5-125`、`apps/desktop/src-tauri/src/harness_registry.rs`、`harness/mod.rs`、`apps/desktop/ui/src/{commandMatrix.ts,brandThemes.ts}`
  - `packages/anything-to-prompt/{package.json,lib/index.js,lib/client.js,locale/*.json,docs/preview.svg}`（`ECO-07` / `SCR-09` / `D5`）
  - `scripts/install-office-mcp.ps1`、`scripts/install-solidworks-mcp.ps1`（评估迁为标准 DSH MCP bundle 安装，避免手改 `~/.dsh/profiles/web/{package.json,cordis.patch.yml}`）
- **验收标准**：
  1. **Harness SSOT（依 `D-02`）**：若选保留作为 SSOT，则 `build.rs` 改用 `serde_json`（替代易碎手写字符串切片），`harness_list_available` 与前端面板元数据均从统一清单驱动；若选退役，则整体归档/删除 `harnesses/`、`harness_registry.rs` 与 `build.rs` 生成逻辑。
  2. **DSH 插件清理（依 `D-05`）**：在 `M1-3` `node:test` 保护下，移除废弃 Twin 路由 `/anything-to-prompt/{events,state,sync}` 与硬编码 `agentName: '小张'`，将 `dsh.client.inject` 精简为 `[]`，对齐 `package.json` 版本/描述及 `locale/en.json` 文档链接（消除对不存在的中文详情页指向）。
  3. 明确 MCP 安装脚本与 DSH 标准 bundle 的兼容路线，确保不破坏本地 `@local/dsh-donegate` 等已有配置。
- **风险与依赖**：强依赖决策 `D-02`、`D-05` 及 `M1-3` DSH 插件测试护栏；修改 `packages/anything-to-prompt` 需触发 `plugin_sync.rs` 版本递增并在真实 DSH 实例验证 `instances/<port>.json` 发现与 `#atp_session=` 深链。
- **优先级排序理由**：P2。消除架构假象与对外暴露的死 HTTP 路由，提升插件生态可信度与文档真实性。

---

## 4. Milestone `v0.14.x` / 持续演进 — 外部边界研究与质量棘轮自动化

### 4.1 `M4-1`：Codex 官方集成边界开放问题持续跟踪（`CODEX_INTEGRATION_BOUNDARY.md §6`）（P3）
- **目标**：在不违反 `ADR-005`（严禁直写 Codex `state_5.sqlite`）红线的前提下，持续跟进 Codex 桌面端/CLI 新版本演进，探索解除当前 3 项只读限制的官方合法路径。
- **涉及模块**：
  - `docs/CODEX_INTEGRATION_BOUNDARY.md`（第六节）、`apps/desktop/src-tauri/src/harness/{catalog.rs,executors.rs}`、`apps/desktop/src-tauri/src/codex_watch.rs`、`apps/desktop/ui/src/harnessSyncPolicy.ts`
- **研究清单（对应第六节 3 项开放题）**：
  1. 定位 `project ↔ host` 关联的真实存储位置与结构（验证候选键：`app-server-project-id-by-legacy-project-id-by-host`、`thread-project-membership-host-ids`、`project_idempotency_keys`），确认是否具备零崩溃安全注册条件；
  2. 探测新版本 `codex app-server` 是否开放官方「外部创建项目 / 切换线程设置」RPC 方法（此前仅确认 `thread/*`、`config/*`、`thread/queue/add`）；
  3. 探测 Codex 桌面端无需重启即可热刷新项目列表与每线程模型/等级设置的官方信号或 IPC 机制。
- **验收标准**：每跟进一次 Codex 主版本更新，在隔离测试环境中复测 3 项假设并更新 `docs/CODEX_INTEGRATION_BOUNDARY.md` 实测证据；若某项获官方稳定接口支持，则另起 ADR 修订 `HARNESS_SYNC_MATRIX.md` 与 `harnessSyncPolicy.ts` 放开只读限制。
- **风险与依赖**：完全依赖上游 Codex 客户端私有实现演变，**严禁在未经实测崩溃验证前写入 `state_5.sqlite`**。
- **优先级排序理由**：P3。属外部黑盒探索题，作为独立研究轨持续跟进，不阻塞任何版本交付。

### 4.2 `M4-2`：全量覆盖率跃升与 CI 自动化质量棘轮（Ratchet）（P2）
- **目标**：把本轮清债建立的测试、Lint、覆盖率、体积预算固化为自动化棘轮，防止技术债在后续功能迭代中重新反弹。
- **涉及模块**：
  - `scripts/verify-completion-gate.mjs`、`scripts/verify-ui-bundle.mjs`、`apps/desktop/ui/package.json`、未来可选 `.github/workflows/`
- **验收标准**：
  1. 前端 `c8` 总行覆盖率：`v0.13.0` ≥ **45%** → `v0.14.0` ≥ **70%**（所有核心业务组件与状态逻辑均 ≥ 60%）。
  2. Rust `cargo-llvm-cov`：核心纯逻辑模块（`pick/uia_logic`、`fusion`、`grounding`、`harness` 解析层、`backdrop_stream` 纯逻辑）行覆盖率 ≥ **80%**；活跃生产模块 0 `#[test]` 数量归零。
  3. `npm run gate` 固化防回退棘轮：`tsc` 0 error（含测试文件）+ `cargo clippy --all-targets` 0 warning + `bar-ui.html` 体积预算上限检查 + `G1/G3` 全目录覆盖。
  4. 稳定性加固：将并行编译高负载下偶发 5s 墙钟超时的 `broker::tests::ps51_large_script_executes_via_raii_temp_file_with_utf8_cjk`（已登记于 `baseline-fail.txt`）改为放宽超时或不依赖墙钟时间，消除 CI 偶发 flaky。
- **风险与依赖**：依赖 `M1-3`、`M2-4`、`M3-1/2` 逐步推进；注意保持单次 `npm run gate` 执行时间可控（可将重型 `llvm-cov` 设为独立 `npm run coverage` 命令而非阻塞日常门禁）。
- **优先级排序理由**：P2。将一次性清债成果转化为长期工程免疫力。

---

## 5. 专项附录：前后端测试覆盖率缺口补齐总计划

> 当前基线（`recon-baseline.md §3`）：前端 `c8` 总行覆盖 **20.54%**（6 个纯逻辑模块 `87.3%–100%`，14 个 TS/TSX 文件 `0%`）；JS/Python 配套模块 6 个 `0%`；Rust 本机未装 `cargo-llvm-cov`（记未采集），代理统计 **19 / 71 个 `.rs` 文件 0 `#[test]`**。

| 层次 | 0% 覆盖模块清单（当前行数） | 承接阶段 | 测试策略与补齐内容 | 目标里程碑 |
|---|---|---|---|---|
| **Stage 3 / Phase 2 已补测** | Rust: `pick/process.rs`、`pick/blue_selection.rs`、`pick/adapters/solidworks_com.rs`、`harness/focus.rs`、`harness/transcript.rs`、`codex_watch.rs`、`process_guard.rs`、`elevation.rs`、`search.rs`<br>UI/Eco: `DesktopBarApp.tsx`(局部纯逻辑)、`LiquidGlassSvgDefs.tsx`(状态机)、`overlay.js`(纯逻辑)、`quickSearchLogic.ts`、`motionConfig.ts`、`scripts/install-*.ps1` | 已合入工作区 | 边界解析、R1 禁令、SafeArray 空指针、注入过滤、进程/WebView2 清理、全盘分页秒搜、2px 细线视觉与 PS 干跑回归锁 | 已生效 |
| **前端核心交互组件** | `DockMotionShell.tsx`、`FourSchemes.tsx`、`SixColumnPanel.tsx`、`QuickSearchPanel.tsx`、`PickPillStrip.tsx`、`DesktopBarApp.tsx`(补全 `handleLifecycleAction`)、`tauriBridge.ts`(已有契约单测)、`HarnessRuntime.tsx` | `M1-3`（Phase A）→ `M3-1` 同步扩充 | 引入 `happy-dom` + 轻量 React 渲染测试，锁定四边停靠/磁吸/调尺寸/非底边任务栏/7 列飞出/秒搜交互/Portal 悬停/生命周期状态转移 | **`v0.13.0`**（前端 ≥45%）→ **`v0.14.0`**（≥70%） |
| **前端低优先/预览/纯类型** | `App.tsx`、`DockMotionSimulator.tsx`、`CompanyLogos.tsx`、`main.tsx`、`harnesses.ts`(纯类型) | `M3-1` / `M4-2` | `main.tsx` 模式分流单测；`App.tsx` 抽出可测共享 Hook；纯展示/预览台按冒烟渲染覆盖，不做无意义快照 | `v0.14.0` / `v0.14.x` |
| **Rust 活跃高危/热点 0 测试模块** | `harness/executors.rs`、`pick/office_flow.rs`、`pick/solidworks_flow.rs`、`tray.rs`；以及已补测的 `config.rs`、`win32_util.rs`、`elevation.rs`（已删 `pick/vision/` 移除清单） | `M1-3`（Phase A）+ `cargo-llvm-cov` 基线采集 | 抽纯状态机与协议解析函数 + Mock 管道/HTTP 夹具；同步修复 `harness/mod.rs:1440` 对真实用户目录的隐式依赖 | **`v0.13.0`**（活跃 >200L 0 测试归零） |
| **Rust 小体量/遗留模块** | `pick/adapters/mod.rs`、`pick/adapters/explorer.rs`、`main.rs`；遗留 `orchestrator/win_tracker.rs` | `M2-1` / `M3-3` | 前三者随适配器迁移顺手补单测；`orchestrator/win_tracker.rs` 视 `D-01` 决策退役或补测 | `v0.13.x` / `v0.14.0` |
| **配套 JS / 历史脚本** | `packages/anything-to-prompt/lib/{index,client}.js`；遗留 `control-strip.js`、`tools/ui_overlap_gate.py` | `M1-3` / `M3-3` | DSH 伴随插件在 `M1-3` 补 `node:test` characterization 测试；`control-strip.js` 与 `ui_overlap_gate.py` 视 `D-01`/`D-05` 退役归档 | **`v0.13.0`**（DSH 插件） |

---

## 6. 待业主决策清单（Owner Decision Register）

> 以下 7 项涉及产品方向、安全边界或不可逆退役，**严禁开发/清债代理擅自替业主拍板**。每项标明现状证据、备选方案（含推荐项）与受阻塞里程碑。

| 决策 ID | 议题与核心证据 | 可选方案（含推荐项） | 影响范围 | 阻塞里程碑 |
|---|---|---|---|---|
| **D-01** | **Gen-1/2 架构化石与剩余 43 个非活跃 Tauri 命令（产品能力项已拍板落定，仅剩化石待处置）**<br>现状：Phase 2（`ADR-015`）已彻底删除插件市场（11 命令）与本地视觉模型（5 命令），并完整落地 Listary 分页全盘秒搜（5 命令全部活跃），四端总命令由 86 降至 **70**（活跃调用 26 React + 1 `overlay.js` = 27 条）。剩余 43 条非活跃命令为：① **Gen-1/2 化石**（`state.rs`、`window.rs` `SetWindowRgn`、`orchestrator/` + `control-strip.{html,js}` + 遗留命令）；② **仅封装未调用的 `harness_create_session`**。 | **方案 A（推荐）**：对 Gen-1/2 化石（`state.rs` / `SetWindowRgn` 路径 / `orchestrator/` / `control-strip.*` / `harness_create_session`）**明确退役**（先打 tombstone 日志观察，于 `v0.14.0` 整块删除并收窄四端清单）。<br>**方案 B**：暂保持后端化石原样不动（不推荐：长期维持 4,000+ 行化石与扩大 IPC 攻击面）。 | `lib.rs`、`state.rs`、`window.rs`、`orchestrator/`、`build.rs`、`capabilities/`、`apps/desktop/src/` | `M2-3`、`M3-2`、`M3-3` |
| **D-02** | **`harness_registry` 与 `harnesses/*/harness.json` 的 SSOT 归属**<br>现状：`build.rs:53-125` 手写字符串切片解析 4 份 `harness.json` 生成 `BUILTIN_HARNESS_MANIFESTS`，但 `harness_registry.rs` 生产代码 **0 调用**（仅 2 个自测），21 个 JSON 字段中 14 个是旧 DOM 复刻遗留；当前运行态真源实际分散在 Rust `harness/mod.rs` 与前端 `commandMatrix.ts`/`brandThemes.ts`。 | **方案 A（推荐，若短期不开放第三方社区 Harness 插件）**：**整体退役** `harnesses/`、`harness_registry.rs` 及 `build.rs` 手写 JSON 解析，承认 Rust `harness/mod.rs` + 前端 `commandMatrix.ts`/`brandThemes.ts` 为当前四家内置 Harness 的单一事实源。<br>**方案 B（若计划长期开放社区 `harnesses/<id>/` 热扩展）**：重构为真正 SSOT——用 `serde_json` 替代 `build.rs` 手写解析、精简 schema 去除旧 DOM 字段、由 Rust `harness_list_available` 与前端面板共同消费。 | `harnesses/`、`apps/desktop/src-tauri/build.rs`、`src/harness_registry.rs`、`harness/mod.rs`、`apps/desktop/ui/src/commandMatrix.ts` | `M3-4` |
| **D-03** | **`capabilities/remote.json` 的 origin 与命令白名单策略（`RS-19` / `SCR-06`）**<br>现状：`remote.json` 向任意 `http://127.0.0.1:*` / `http://localhost:*` 开放 79 个高危命令（含设置修改、路径打开、远端插件安装、消息发送），而 Gen-3 桌面主窗与遮罩均加载本地 `WebviewUrl::App("bar-ui.html" / "overlay.html")`（受 `local.json` 覆盖）。Stage 2 仅安全移除 `dsh-native` 窗口并对齐守卫单测，origin 与命令白名单收缩留待本决策。 | **方案 A（推荐）**：先核实 `vite dev`（如 `http://localhost:5173`）与 DSH Web 集成是否需要远程访问 Tauri IPC；**生产发布版彻底移除 `remote.json`（或仅在 `dev` 构建启用）**，若确有特定本地服务依赖，收窄至明确端口/origin + 最小只读/必需命令子集。<br>**方案 B**：维持 `127.0.0.1:*`/`localhost:*` 宽泛 origin，但仅白名单暴露极少数必需命令（剥离 `app_update_settings`、`quick_search_open_path`、`adapter_plugins_install_url` 等高危命令）。 | `apps/desktop/src-tauri/capabilities/remote.json`、`lib.rs` 守卫单测、本地开发调试流 | `M3-3`（可提前至 `v0.13.x`） |
| **D-04** | **✅ 已拍板落地（`ADR-015`）—— 侧边/四边停靠空闲把手显示策略（`2px` 淡淡细线）**<br>现状：Phase 2 已在 `motionConfig.ts`（`computeCollapsedHandleVisuals` + `motionConfig.test.ts`）、`DockMotionShell.tsx` 与 `DockMotionSimulator.tsx` 统一落地：四边收起态常显仅 `2px` 极细低透明度淡淡细线（宽透明命中区 + 悬停/新消息微亮提示），配置与实机渲染 100% 对齐，不再存在 `DOC-04` 漂移。 | **已执行结论**：采纳「`2px` 低存在感淡淡细线常显」方案并补齐单测锁，解除对 `M2-3`/`M3-1` 的阻塞。 | `motionConfig.ts`、`motionConfig.test.ts`、`DockMotionShell.tsx`、`DockMotionSimulator.tsx` | 已关闭 |
| **D-05** | **DSH 伴随插件 Twin 路由（`/events`、`/state`、`/sync`）与周边孤立脚本清理（`ECO-06/07/10b/11`、`SCR-09`）**<br>现状：`packages/anything-to-prompt/lib/index.js:90-186,322-470` 仍暴露 3 个全仓 0 调用的 HTTP 路由（且含硬编码个人名 `agentName: '小张'` 与路由卸载未清 `sseClients` 泄漏），`package.json:32-39` 注入 6 个 `client.js` 未消费服务；另仓库存在全仓 0 引用的 `scripts/install-plugin.ps1`、`tools/ui_overlap_gate.py`、`metadata.json`、`public/assets/aistudio/`。 | **方案 A（推荐）**：<br>1) DSH 插件在 `M1-3` 补齐 `node:test` 后，对 Twin 三路由加 1 个小版本 deprecation 日志观察（或业主确认无任何外部脚本调用则直接于 `v0.14.0` 移除），精简 `dsh.client.inject` 为 `[]` 并修正 `locale/en.json` 与 `preview.svg`；<br>2) 确认无外部 CI/个人脚本引用后，删除 `scripts/install-plugin.ps1`（保留统一入口 `install-plugins.ps1`）、删除 AI Studio 遗留 `metadata.json`/`public/assets/aistudio/`，将 `tools/ui_overlap_gate.py` 归档至 `tools/archive/` 或删除。<br>**方案 B**：若有外部私有工具仍在调用 `/anything-to-prompt/{events,state,sync}`，则保留路由但修复 `sseClients` 泄漏、移除硬编码 `agentName: '小张'` 并补齐契约文档与单测。 | `packages/anything-to-prompt/`、`scripts/install-plugin.ps1`、`tools/ui_overlap_gate.py`、`metadata.json`、`public/assets/aistudio/` | `M2-3`、`M3-4` |
| **D-06** | **`PLAN_A` Phase 5 实机验收安排（待排期）与 `RS-16` 后台省资源优化（✅ 业主已拍板暂缓）**<br>现状：① `PLAN_A` Phase 5 与 Stage 2/3 + Phase 2 运行时修复仍需业主在真实桌面（双屏/OBS/视频/游戏/SolidWorks/Office）手动验收；② 关于 `RS-16`（隐藏态 hit poller 休眠与 DSH 按需拉起），**业主于 2026-12-05 明确拍板：「省资源 `RS-16` 先不着急，后面再说」**，已延后至后续里程碑（`M1-4` 标为暂缓，`ADR-015` 已备案）。 | **决策项 1（待排期）**：确认 `v0.13.0` 发版前的实机回归验收窗口与必测场景清单（特别是 OBS Zero-WDA、无边框游戏、Listary 秒搜与 EXE 残留清理）。<br>**决策项 2（已拍板暂缓）**：暂不实施 `RS-16`，保持现有唤醒与常驻策略稳定，后续按需重启。 | `window.rs`、`lib.rs`、`dsh.rs`、`backdrop_stream.rs`、`docs/ADR.md` | `M1-1`（`M1-4` 已延后） |
| **D-07** | **历史取证 PNG（2.78 MB）与伴随插件版本策略**<br>现状：① `docs/bug-reports/` 12 张历史 PNG 占 `docs/` 91% 体积；② `packages/anything-to-prompt/package.json` 为 `1.0.0`，与主仓 `0.12.10` 不一致且 `AGENTS.md` 未明确其版本归属（注：原 `apps/vision-sidecar` 已随本地视觉退役删除，`rusqlite` `SCR-02` 已落地完成）。 | **决策项 1（历史 PNG）**：选 **A（推荐）** 随 3 份报告一并移入 `docs/archive/bug-reports/` 保持仓库自包含，或选 **B** 迁出至 GitHub Release/Issue 附件以瘦身仓库。<br>**决策项 2（子模块版本号）**：选 **A（推荐）** 在 `AGENTS.md` 明确 `packages/anything-to-prompt` 采用独立 SemVer（仅按自身协议变更递增），或选 **B** 每次发版与主仓版本号强制对齐。 | `docs/archive/`、`AGENTS.md`、`packages/anything-to-prompt/package.json` | `M1-2` |
