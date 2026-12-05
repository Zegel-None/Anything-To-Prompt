# 拾取引擎 Phase 1–4 深度自审报告（漂移 / BUG / 重复实现 / 字段统一 / 隐藏风险）

> **审计日期**：2026-12-03
> **审计基线**：`Anything-To-Prompt-main`（当前构建产物 `anything-to-prompt.exe`，SHA256 `1C985671E89DE72554B608ECF225F9C23CB75DE86212268068628E5DA28BF516`，`cargo test --lib`: 225 passed / 0 failed / 3 ignored）
> **对照标准**：`universal_pick_architecture_plan.md`、`implementation_plan.md`（R1–R10 宪法）、`docs/ADR.md`（ADR-012 / ADR-013）、`docs/CODEBASE_INDEX.md`、`AGENTS.md` 完工门禁。

---

## 一、真实 BUG 与严重性能隐患（P0 / P1）

### [P0-1] `TreeScope_Descendants` + `CT_PANE | CT_LIST` 存在巨型 DOM 扫描风暴风险
- **位置**：`apps/desktop/src-tauri/src/pick/uia_fast.rs:679-692`（`build_popup_condition`）、`uia_fast.rs:1315`（`rescue_out_of_flow_popup_light`）
- **现状代码**：`build_popup_condition` 将 `[CT_WINDOW, CT_MENU, CT_PANE, CT_LIST, CT_TOOL_TIP]` 拼成 OR 条件，并以 `FindAllBuildCache(TreeScope_Descendants, popup_cond, &self.drill_light_cache_req)` 在整窗根元素下查询。
- **根因危害**：虽然 Rust 侧写了 `len.min(MAX_POPUP_DESCENDANT_SCAN)`（128），但该截断发生在跨进程 UIA RPC 返回**之后**。对 Edge / Chrome / VS Code / Electron / WPS 等深层树窗口，目标进程 UIA Provider 会把整棵树里数千个 `Pane` 和 `List` 全量遍历并序列化，极易在单次 Hover 中打爆超时预算并造成目标应用短暂卡顿。
- **影响面**：所有 Chromium / Electron / 复杂 WinUI3 / Qt 窗口在命中容器触发 out-of-flow 兜底时。

### [P0-2] 空 `runtime_id` 比较导致下钻成功被误判为“未下钻”或“卡在根节点”
- **位置**：`apps/desktop/src-tauri/src/pick/uia_fast.rs:1214, 1233, 1271, 1528`
- **现状代码**：
  - `drilled_snap.runtime_id != orig_rid`（`:1214`, `:1233`）
  - `drilled_snap.runtime_id == root_rid`（`:1271`）
  - `res_snap.runtime_id != chosen_snap.runtime_id`（`:1528`）
- **根因危害**：部分第三方/自定义 UIA Provider 返回空 `runtime_id`（`Vec::new()`，`RuntimeIdCycleGuard::visit` 第 580 行已对此专门做了空值兼容）。当父子节点均返回 `[]` 时，`[] != []` 恒为 `false`、`[] == []` 恒为 `true`，导致：
  1. `bypass_shell` 下钻成功后结果被误弃；
  2. `drill_deepest_light` 误判子节点无意义而回退到粗容器；
  3. `stuck_at_root` 误判并白跑全桌面 `walk_root_by_pid_light`。

### [P0-3] Tap 同步 Windows OCR 缺少包围盒尺寸上限，存在大块区域卡顿与文本污染
- **位置**：`apps/desktop/src-tauri/src/pick/mod.rs:1900-1914`、`pick/enricher.rs:248-257`
- **现状代码**：只要 `!is_bg && el_info.name.trim().is_empty()`，便对 `el_info.rect` 同步调用 `enricher::enrich_box_semantics(..., raw_cap.as_ref(), true)`，其内部直接对整块 `rect` 调用 `solidworks::ocr_crop_from_raw_capture`。
- **根因危害**：一旦用户点中一个无名的大尺寸 `Group` / `Custom` / `Pane`（如 `1200×700` 画布、卡片容器或网页空白容器），Tap 会同步对超大截图执行 WinRT OCR，既导致明显延迟，又会把整段不相关正文拼成控件 `name`。

### [P1-1] `drill_deepest_light` 用省略了交互属性的轻量快照调用 `is_transparent_wrapper`
- **位置**：`apps/desktop/src-tauri/src/pick/uia_fast.rs:1502-1508`
- **现状代码**：`DRILL_LIGHT_PROPERTIES` 为降开销刻意省略了 `pattern_flags` 和 `legacy_default_action`（轻量快照中恒为 `false` / `""`），但 `drill_deepest_light` 仍将其传给 `uia_logic::is_transparent_wrapper`。
- **根因危害**：无名但具备 `Invoke`/`Toggle` 能力的按钮容器（如 WPS `KToolButton`）被误判为“透明包装层”（不消耗逻辑深度），可能被继续穿进内部无名 `Image`；若外层控件未暴露标准 Pattern，后续 `evaluate_interactive_promotion` 也无法将其拉回。

### [P1-2] `collect_deep_adapter_outputs` 执行早于 Tap 语义补全
- **位置**：`apps/desktop/src-tauri/src/pick/mod.rs:1886-1925`
- **现状代码**：第 1886 行先传 `primary_element: Some(el_info.clone())` 给深度适配器，第 1900 行才通过 Tooltip/OCR 回填 `el_info.name` 和 `el_info.help_text`。
- **根因危害**：深度适配器（Office / Browser / Terminal 等）看到的 `primary_element.name` 为空字符串，丢失已可立即补全的语义。

---

## 二、相对计划与防失忆文档的漂移

1. **漏更 `docs/CODEBASE_INDEX.md` 且未执行 `npm run gate`**（偏离 Plan Phase 4 与 `AGENTS.md` 硬性完工门禁）：`docs/CODEBASE_INDEX.md:36` 仍标注 `ADR-001 ~ ADR-012`，也未登记 Phase 1–4 新增的核心入口符号。
2. **`HOVER_TRANSACTION_TIMEOUT_MS` 变更为 `250ms` 未与 R6 / `ADR-012` / 源码注释对齐**：`uia_fast.rs:69` 为 `250`，但 `:142` 文档注释仍写 `strict 150ms transaction cap`，且 `ADR-013` 未登记覆盖 `ADR-012` R6（150ms）的依据。
3. **Phase 3 漏实现“直接 UIA 子节点 `Text` 回读”层级**：计划要求 `已有 Name → 直接子节点 Text → 被动 Tooltip → 局部同步 OCR`，但 `pick/mod.rs:1916` 仅读取 `el_info.text_snippet`（依赖 `IUIAutomationTextPattern`，`Button`/`Group`/`TreeItem` 几乎不实现），未读取直接 `CT_TEXT` 子节点 `Name`。
4. **遗留死函数与废弃形参**：`uia_logic.rs:362` 的 `is_chromium_or_electron_exe` 已无生产调用；`is_effectively_offscreen` 的 `_control_type` 与 `_exe_lower` 已闲置（若为 R3 向后兼容保留，应在注释中明确标注）。

---

## 三、重复造轮子与既有代码重复实现

1. **弹窗窗口判定两套并行**：`pick/mod.rs:399` 新增 `is_transient_popup_window`，而 `pick/adapters/solidworks.rs:538` 已有 `is_popup_menu_hwnd` 且被 `pick/mod.rs:910` 和 `scout.rs:467, 660` 作为通用弹窗识别使用。两者判定条件分叉（`has_owner` / `qt5qwindowtool` / `net ui tool window` vs `WS_POPUP && !WS_CAPTION` / `bcgppopup`），容易造成 Hover/Scout 与 Tap 对同一浮窗判定不一致。
2. **快照属性读取重复**：`uia_fast.rs:1079` 的 `read_light_snapshot` 与 `:970` 的 `read_cached_snapshot` 复制粘贴了 9 个 `Cached*` 属性读取逻辑。
3. **ControlType 魔法常量重复声明**：`uia_logic.rs:436-439` 在函数内重新声明 `CT_WINDOW_ID = 50032` 等局部常量，而非直接复用 `uia_fast::CT_*`。

---

## 四、字段、策略与链路不统一

1. **双窗口归属未覆盖 `picked_hitmap` Tap 及其他选区链路**：`pick/mod.rs:1695-1780`（`picked_hitmap`）在 `resolve_owner_document_window` 之前直接 `return`，导致 HitMap 命中的下拉菜单项仍输出浮窗/空标题 `window:`；且胶囊头格式（`[DSB-PICK #{n} | kind=ui_hitmap]`）与 UIA Tap（`[DSB-PICK seq={n} badge=...]` + `computer_use_grounding`）不统一。
2. **`allow_self_pick` 放行链路不一致**：`pick/mod.rs:1001` 已尊重 `allow_self_pick()`，但 `scout.rs:447` 仍硬拦截 `target_pid == own_pid`。
3. **`resolve_tap_label_cascade` 传参不一致且依赖中文哨兵**：`pick/mod.rs:1726` 将 `enriched.label` 传为第 1 参数，`pick/mod.rs:1915-1921` 传空 `fallback_role: ""` 后用 `resolved != "图标按钮"` 反推是否解析成功。
4. **`SelectorSegment.class_name` 仅覆盖叶节点，祖先段永远为空**：`grounding.rs:607` 的 `parse_ancestor_entries_top_down` 因上游 `el_info.ancestors` 扁平格式不含 `class_name`，导致祖先容器仍无法利用稳定类名锚点。
5. **残留 14 处旧 STA `UIAutomation::new()`**：分布于 `lib.rs:3524, 3571`、`pick/mod.rs:860, 1664, 2327`、`blue_selection.rs:379, 555`、`brush_scan.rs:473`、`probe.rs:438`、`adapters/{browser,office,terminal,wave_b}.rs` 等位置（需至少消除 `dsb-uia-hover` 线程的 STA 兜底泄漏并登记剩余低频路径）。

---

## 五、业主未提及但常见的隐藏问题

1. **[高危] 磁盘上历史遗留的 `auto_wake_omniparser: true` 在冷启动前 2 次 Hover 仍会劫持原生应用**：`scout.rs:1094` 的 `UIA_HEALTHY_HITS` 为纯内存计数，重启归零。若用户磁盘 `%LOCALAPPDATA%\AnythingToPrompt\profiles\` 已存有旧版污染的 `msedge` / `wps` Profile，重启后前 1–2 次 Hover 会抢先唤醒 OmniParser；且 `record_uia_native_hit` 未在 Tap 调用，确认健康后也未自动清理磁盘脏标记。
2. **[高频开销] `collect_window_tree_pids` 每次 Hover 都执行 `EnumChildWindows`**：`uia_fast.rs:1150` 在每个 Hover 周期都全量枚举目标窗口子 HWND，在复杂 MFC/Qt/WPS 窗口上属于高频不必要开销（仅在 `snap.process_id != target_pid` 时按需查询或加短 TTL 缓存即可）。
3. **[误杀风险] `is_plausible_visual_control_rect` 的 `w <= 36 && h > w * 2` 可能误杀合法窄竖按钮**：如 `28×70` 竖排工具条/折叠把手，而 `37×400` 却可漏过；应改用高宽比 + 最小高度的连续几何护栏。
4. **[跨进程浮窗盲区] `resolve_owner_document_window` 强制 `opid == hit_pid`**：对 WebView2 / UWP `ApplicationFrameHost` / 独立渲染子进程浮窗，浮窗 PID 与宿主不同会导致归属失败。
5. **[Office 拖拽边界误触发] `office_flow.rs` 检查 `[start, center, end]` 三点**：若用户从 Ribbon/工具栏起拖并结束在表格边缘，仅凭 `end` 落在画布内就可能误入 Office 表格选区；应要求起点或中心点在画布内（`[start, center]`）。
6. **[缓存失效与负坐标碰撞] `enricher::ENRICH_CACHE` 无 TTL 且用 `x / 4` 向零截断**：窗口滚动或切换 Tab 后可能返回旧标签；且多屏负坐标下 `x ∈ [-3, 3]` 均映射到 `0`，应改用 `div_euclid(4)` 并增加短 TTL（如 10–15s）或窗口标题参与 Key。