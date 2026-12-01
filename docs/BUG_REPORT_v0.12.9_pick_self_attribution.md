# BUG 报告：拾取时窗口归属被 ATP 自身全屏舞台抢走（v0.12.9）

- 版本：`0.12.9`（本地构建 `727ef38`，运行 PID 45008）
- 报告时间：2026-12-01
- 结论来源：胶囊头部元数据 + `bar.log` + 代码走查

---

## 一、现象

同一块屏幕区域连续拾取两次，第二次被判定成 ATP 自己：

| 胶囊 | app | window_class | window_title |
|---|---|---|---|
| #1 | `msedge.exe` | `Chrome_WidgetWin_1` | DSH 页面标题 ✓ |
| #2 | **`anything-to-prompt.exe`** | **`Tauri Window`** | **`Anything-to-Prompt`** ✗ |

![正确的归属](bug-reports/v0.12.9/assets/01-pick-correct-attribution-msedge.png)
![错误的归属](bug-reports/v0.12.9/assets/02-pick-wrong-attribution-atp-self.png)

两张截图的**画面内容相同**（都是 Edge 里的 DSH 页面），但 #2 的归属坐标是 ATP 的全屏舞台：

```
window: hwnd=0x69157A rect_px=(0,0,2560,1440)
computer_use_grounding: win_rel=(957,771)  win_ratio=(0.374,0.535)
```

对比 #1：

```
window: hwnd=0x20B12 rect_px=(-9,-9,2578,1398)
window_title: ATP悬浮窗停靠与消息投递修复 — DeepSeek Harness ... — Microsoft Edge
```

## 二、影响

1. 胶囊标签错误：用户以为是"拾取了某软件的内容"，实际标注成 ATP 自己
2. **接地坐标基准错误**：`win_rel` / `win_ratio` 全部按 ATP 的 `(0,0,2560,1440)` 计算，模型拿到的相对位置与实际窗口无关
3. UI Automation 查询会指向 ATP 自己的界面而不是下层应用
4. 截图内容仍然正确（来自屏幕抓取），所以问题只体现在归属与坐标上，容易漏掉

## 三、根因

`pick/mod.rs:213` 的 `resolve_root_window_at` 第一步就是**无条件的自拾取守卫**：

```rust
// 0. Mode B self-pick guard (#13b): ...
let bar_raw = BAR_HWND_RAW.load(Ordering::Acquire);
if bar_raw != 0 && crate::window::is_full_stage_bar_active() {
    let bar_hwnd = HWND(...);
    if IsWindowVisible(bar_hwnd).as_bool()
        && crate::window::is_point_in_stage_hit_rects(bar_hwnd, POINT { x, y })
    {
        ...
        return (bar_hwnd, pid, title, class_name);   // 直接返回 ATP 自己
    }
}
```

它只判断「指针是否落在任一上报的命中矩形内」，**不判断指针下方真实是什么窗口**，也没有任何开关。

两个放大条件：

1. **`hide_bar_during_pick` 默认 `false`**（`config.rs:431`），即"选择模式下保持悬浮条可见"是默认行为，全屏舞台因此始终覆盖屏幕并可接收命中
2. **步骤 1 的自有窗口跳过只针对 Overlay**：`is_own_overlay_window`（`pick/mod.rs:192`）仅在 `title == "Anything-to-Prompt Overlay"` 或命中 `OVERLAY_HWND_RAW` 时返回 true，**不包含 bar 舞台**。因此即便走到步骤 1，`WindowFromPoint` 拿到的 ATP 舞台也不会被跳过

日志对应：

```
12:17:43 Committed Stroke Pick #1: mode=red_screenshot bbox=(-88,527,518x574)   → msedge
12:17:52 Committed Stroke Pick #2: mode=red_screenshot bbox=(905,751,167x315)   → ATP 自身
12:17:28 [VIS] PenStarted (Mode B: hide_bar_during_pick=false, was_vis=true) -> summoning bar immediately
```

## 四、建议修复

1. **自拾取必须显式开启**：把步骤 0 的守卫挂到配置开关（例如复用/新增 `allow_self_pick`，或要求 `hide_bar_during_pick == true` 时才允许自拾取）。未开启时该分支直接跳过
2. **补齐自有窗口判定**：新增 `is_own_bar_stage(hwnd)`（比对 `BAR_HWND_RAW` 或本进程 PID + 全屏矩形），在步骤 1 与步骤 2 中一并跳过，使 Z-order 回溯能落到真正的下层窗口
3. **命中矩形与真实内容区分**：`is_point_in_stage_hit_rects` 只说明"落在可交互区"，不代表"用户想拾取这一层"。若要支持拾取悬浮条自身 UI，应由显式模式驱动，而不是靠坐标碰巧命中
4. 建议在 `[CAPSULES]` 里补一条归属日志（`resolved=bar|overlay|external hwnd=... source=step0|step1|step2`），便于后续定位

## 五、验收标准

1. 默认设置下，在任意应用（Edge/记事本/资源管理器）上拾取，胶囊 `app` 必须是被拾取的那个进程，不得出现 `anything-to-prompt.exe`
2. 同一区域连续拾取 5 次，归属必须稳定一致，不出现时而正确时而被抢
3. 只有显式开启"拾取悬浮条自身"后，才允许 `app=anything-to-prompt.exe`，且此时 `window` 坐标仍应与实际条体一致
4. `win_rel` / `win_ratio` 必须基于被拾取窗口的真实矩形计算
5. 拾取截图内容与归属窗口保持自洽（不会出现"截图是 A、归属是 B"）

## 六、附带观察（非缺陷，供确认）

第一张图中被红圈标出的是 DSH 侧边栏的**工作区列表**（Desktop / Anything-To-Prompt / DSH-DoneGate V4 / Solidworks / RAG开发 / DIY / DSH maintain / 开源项目调研部署 / Use my computer / sessions / 未分组）。

本次已修复的过滤针对的是**会话**（`agentAvailable=false` 的 2593 条），不涉及工作区列表；工作区来源是 `workspace/list`，返回的都是 DSH 中真实存在的工作区。若其中某些也不应出现在 ATP 里，需要单独说明判定规则。
