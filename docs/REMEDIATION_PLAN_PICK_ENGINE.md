# 拾取引擎自审缺陷修复详细计划（Remediation Plan v1）

> **目标**：将 `docs/AUDIT_PICK_ENGINE_PHASE1_4.md` 中识别的 P0/P1 真 BUG、计划漂移、重复实现、字段/链路不统一与隐藏风险一次性收口，保持**纯 Rust 零前端改动**、**100% 遵守 R1–R10 宪法**、**通过 `cargo test` 与 `npm run gate` 全绿放行**。
> **唯一允许修改目录**：`D:\Agent-Studio\Web-MCP-Gemini-GoogleAIbuild\Google AI Build\Anything-To-Prompt-main`
> **绝对不动**：`apps/desktop/ui/src/`、`apps/desktop/src/bar-ui.html`、`apps/desktop/src-tauri/capabilities/`、`Anything-To-Prompt-0.12.9`、`Google AI Build\anything-to-prompt.exe`、`DSH-Workspace\*`、`Antigravity-Workspace\*`。

---

## Batch A — P0 根因止血（UIA 性能风暴 + 空 RuntimeId + Tap OCR 尺寸护栏）

### A1. 消除 `TreeScope_Descendants` 全 DOM `Pane`/`List` 扫描风暴
- **文件**：`apps/desktop/src-tauri/src/pick/uia_fast.rs`
- **改动点**：
  1. `build_popup_condition` 仅包含真正稀少的弹层类型：`[CT_MENU, CT_WINDOW, CT_TOOL_TIP]`，彻底移除 `CT_PANE` 与 `CT_LIST`。
  2. 对 `CT_PANE` / `CT_LIST` 类现代前端 Portal，改为在 `rescue_out_of_flow_popup_light` 中优先查 `FindAllBuildCache(TreeScope_Children, ...)`（最多 2 层），仅在未命中时用精简版 `popup_condition`（`Menu|Window|ToolTip`）执行 `TreeScope_Descendants`。
  3. 同步评估 `HOVER_TRANSACTION_TIMEOUT_MS`：消除 `Pane`/`List` 扫描风暴后，将 `HOVER_TRANSACTION_TIMEOUT_MS` 与 `HOVER_CONNECTION_TIMEOUT_MS` 还原为 `150ms`（严格对齐 `ADR-012` R6 与第 142 行注释），或在 `ADR-013` 显式写明实测延迟依据并同步更新第 142 行注释（默认优先还原 `150ms` 并保持无超时回归）。

### A2. 修复空 `runtime_id` 比较 BUG & 抽取公共 `read_core_cached_fields`
- **文件**：`apps/desktop/src-tauri/src/pick/uia_fast.rs`、`apps/desktop/src-tauri/src/pick/uia_logic.rs`
- **改动点**：
  1. 在 `uia_logic.rs` 新增纯函数 `is_same_uia_element(a_rid, a_ct, a_rect, a_hwnd, a_name, a_aid, b_...) -> bool`：
     - 当 `!a_rid.is_empty() && !b_rid.is_empty()` 时，直接比较 `a_rid == b_rid`；
     - 任一为空时，比较 `(ct, rect, hwnd, name, aid)`，彻底杜绝 `[] == []` 假相等。
  2. 替换 `uia_fast.rs:1214, 1233, 1271, 1528` 全部 4 处裸 `runtime_id` 比较。
  3. 抽公共 helper `read_core_cached_fields(el)`，由 `read_cached_snapshot` 与 `read_light_snapshot` 复用，消除 9 字段重复代码。
  4. `uia_logic.rs` 中 `is_desktop_top_window` 与 `should_drill_from_direct_hit` 统一复用 `crate::pick::uia_fast::CT_*` 常量，移除局部魔法数字。
  5. 新增纯逻辑单测覆盖空 `runtime_id` 场景（父 `Window` → 子 `Button` 均无 `runtime_id` 时正确判为不同元素）。

### A3. 修复 `drill_deepest_light` 误用 `is_transparent_wrapper` & 优化 `collect_window_tree_pids`
- **文件**：`apps/desktop/src-tauri/src/pick/uia_fast.rs`、`apps/desktop/src-tauri/src/pick/uia_logic.rs`
- **改动点**：
  1. 在 `uia_logic.rs` 新增轻量阶段透明容器判定 `is_light_transparent_wrapper(control_type, name, automation_id, class_name, rect)`：
     - 仅无名无 `automation_id` 的 `Pane`/`Custom`/`Group` 才可能为透明层；
     - 若类名明显是按钮/标签语义控件（含 `button`/`tab`/`toolbtn`）且尺寸为紧凑控件（`<= 180×90`），不再视为透明包装层，避免误穿透到内部无名 `Image`。
  2. `find_target_light` 中改为**按需**调用 `collect_window_tree_pids`：先用快路径 `snap.process_id == target_pid || hwnd_belongs_to_root(root_hwnd, snap.native_window_handle)` 判断；仅当跨进程（如 WebView2/UWP 子进程）未匹配时才枚举 `collect_window_tree_pids`（并做 2 秒 TTL 进程内缓存）。

### A4. Tap 同步 OCR 尺寸上限 + `ENRICH_CACHE` 负坐标与 TTL 修正
- **文件**：`apps/desktop/src-tauri/src/pick/enricher.rs`
- **改动点**：
  1. 新增纯函数 `is_ocr_eligible_control_rect(rect: ScreenRect) -> bool`：限定 `w in 10..=480`、`h in 10..=160`、`w * h <= 60_000`，大块容器直接跳过同步 OCR。
  2. `rect_cache_key` 改用 `div_euclid(4)` 消除负坐标在 `[-3, 3]` 的碰撞；缓存条目附加 `Instant` 时间戳（TTL = `12s`），过期自动失效，避免页面滚动或切 Tab 吐出陈旧标签。
  3. 新增 `resolve_tap_label_non_empty`（保留原 `resolve_tap_label_cascade` 签名兼容 R3），彻底消除 `"图标按钮"` 中文哨兵耦合。
  4. 新增对应单测（大块面板拒 OCR、紧凑按钮允许 OCR、负坐标不碰撞）。

---

## Batch B — Phase 3/4 补齐与链路统一（直接子 Text 回读 + 弹窗底座合并 + 双窗口全链路统一）

### B1. 补齐 Phase 3 直接 UIA 子节点 `Text` 回读 + 调整 Tap 语义补全顺序
- **文件**：`apps/desktop/src-tauri/src/pick/uia_fast.rs`、`apps/desktop/src-tauri/src/pick/mod.rs`
- **改动点**：
  1. 在 `uia_fast.rs` 的 Tap 路径（`include_ancestors_and_text == true`）中，若最终节点 `!is_password && snap.name.trim().is_empty() && text_snippet.is_empty()`，使用 1 次 `FindAllBuildCache(TreeScope_Children, CT_TEXT)` 读取前 4 个直接 `Text` 子节点的 `CachedName` 拼接写入 `text_snippet`（0ms 级纯 UIA，先于 Tooltip 与 OCR）。
  2. 在 `pick/mod.rs::execute_tap_pick` 中，将“无名 UIA 控件语义补全”上移到 `collect_deep_adapter_outputs` **之前**，确保深度适配器拿到补全后的 `el_info.name` 和 `el_info.help_text`。

### B2. 统一弹窗判定底座 + 双窗口归属覆盖 `picked_hitmap` 与跨进程浮窗
- **文件**：`apps/desktop/src-tauri/src/pick/mod.rs`、`apps/desktop/src-tauri/src/pick/adapters/solidworks.rs`、`apps/desktop/src-tauri/src/pick/scout.rs`
- **改动点**：
  1. 将 `is_transient_popup_window` 与 `solidworks::is_popup_menu_hwnd` 的公共类名/样式规则统一到共享纯函数（`solidworks::is_popup_menu_hwnd` 委托或共享关键字集，避免两套标准打架）。
  2. `resolve_owner_document_window` 放宽 `opid == hit_pid` 限制：允许通过 `GW_OWNER` / `GA_ROOTOWNER` 找到同进程树或可见非最小化的宿主主窗口（兼容 WebView2 / UWP / 辅助进程浮窗），并保护不回退到桌面壳（`Progman`/`WorkerW`）或 ATP 自身遮罩窗。
  3. 将 `resolve_owner_document_window` 上提到 `execute_tap_pick` 的 `picked_hitmap` 分支之前，使 HitMap Tap 与 UIA Tap 共享统一的 `attr_hwnd / attr_title / attr_class / attr_rect` 窗口归属。

### B3. 统一 `allow_self_pick` + 修复 Scheme B 冷启动劫持与磁盘自愈 + 修正 HitMap 与 Office 边界
- **文件**：`apps/desktop/src-tauri/src/pick/scout.rs`、`apps/desktop/src-tauri/src/pick/profile.rs`、`apps/desktop/src-tauri/src/pick/hitmap.rs`、`apps/desktop/src-tauri/src/pick/office_flow.rs`、`apps/desktop/src-tauri/src/pick/mod.rs`、`apps/desktop/src-tauri/src/lib.rs`
- **改动点**：
  1. `scout.rs:447` 将 `own_pid != 0 && target_pid == own_pid` 改为 `own_pid != 0 && target_pid == own_pid && !crate::pick::allow_self_pick()`。
  2. **解决 Scheme B 冷启动脏 Profile 劫持**：
     - 一旦 `record_uia_native_hit`（Hover + Tap 均上报）累计达标，自动调用 `profile::clear_auto_wake_omniparser(&exe)` 清理磁盘遗留的脏 `auto_wake_omniparser: true`；
     - 在 `scout.rs:482` 触发 `scheme_b_auto_wake` 前，若 `prof.uia_policy == UiaPolicy::Preferred`，先用 1 次轻量非阻塞 `uia_fast::inspect_point_cached_outcome(..., UiaBudget::Hover)` 检查当前点是否已有健康 UIA 控件；若有，立即记入 `record_uia_native_hit` 并跳过 OmniParser 唤醒，彻底堵死重启后前 2 次 Hover 被脏 Profile 劫持的窗口！
  3. `hitmap.rs::is_plausible_visual_control_rect`：放宽窄竖向合法控件误杀，将竖条残片规则收敛为 `w <= 36 && h >= 72 && h * 10 > w * 25`（保留 `28×64` 等合法竖向控件，同时稳滤 `20×83`/`26×83`/`33×83` 等表格竖线残片；同步校准单测）。
  4. `office_flow.rs::try_execute_office_drag_pick`：画布探测点从 `[start, center, end]` 改为 `[start, center]`，避免从工具栏起拖落到表格边缘时误触发 Office 画布拖拽。
  5. `lib.rs:3571`：`dsb-uia-hover` 线程不再在 `uia_fast` 不可用时懒创建 STA `UIAutomation::new()`（确保 MTA 线程纯净无 STA 污染），保留 `uia_fast` 自动重试会话重建。
  6. 为 `is_chromium_or_electron_exe` 明确注释 R3 兼容保留，保持 0 新增编译告警。

---

## Batch C — 活文档同步、全量门禁与 Release 部署

1. 更新 `docs/CODEBASE_INDEX.md`：补齐 `ADR-001 ~ ADR-013` 与 Phase 1–4 / 本轮新增核心入口符号。
2. 更新 `docs/ADR.md`（在 `ADR-013` 补充本轮自审收口决策，包括 `TreeScope_Descendants` 约束、冷启动脏 Profile 自愈、`150ms` 超时基线对齐）。
3. 在 `docs/FIX_HISTORY.md` 顶部追加本次自审收口的可回滚条目（症状 / 根因 / 改动文件与符号 / 回滚方法）。
4. 验证门禁：
   - `cargo test --lib`（全绿，目标 `>= 235 passed, 0 failed`，修改文件 0 warnings）
   - 在仓库根目录运行 `npm run gate` 验证 `G1–G5` 全量 `PASS`
   - 确认 `apps/desktop/ui/src/`、`apps/desktop/src/bar-ui.html`、`apps/desktop/src-tauri/capabilities/` 零修改。
5. Release 编译与交付：
   - `cargo build --release`
   - 清理旧进程，复制到 `Anything-To-Prompt-main\anything-to-prompt.exe`，核验 `TARGET_SHA256 == DEPLOY_SHA256`（不自动启动 EXE，不 git push）。