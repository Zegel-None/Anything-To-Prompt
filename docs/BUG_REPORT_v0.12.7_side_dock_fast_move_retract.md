# BUG 报告：侧边停靠展开后，鼠标快速上移导致悬浮条瞬间收回（v0.12.7）

- 版本：`0.12.7`（commit `ff2ee35`，Windows 本地构建）
- 平台：Windows 11，单屏 1920×1080 @125%，任务栏底部 48px
- 报告时间：2026-12-01
- 结论来源：只读观测（窗口轮询 + `bar.log`）与代码走查，**未修改任何代码**

---

## 一、现象

悬浮条停靠在**左侧或右侧**边。鼠标移上去让它弹出（hover peek 展开）后，把鼠标**较快地**朝屏幕顶部移动，悬浮条立刻收回（缩回停靠把手）；**缓慢**移动鼠标时悬浮条能保持展开。

结果：来不及抓住拖动把手，"无法拖动"。

与 v0.12.6 的 107ms 闪烁不是同一个缺陷——窗口本身不再被隐藏（见第二节），这次是**应用逻辑层主动收起**。

## 二、观测数据

窗口级轮询（80ms）显示，v0.12.7 的窗口**保持 `vis=True`**，不再是 107ms 闪烁：

```
17:27:28.161  vis=True transp=True  rect=0,0 1920x1080
17:27:29.957  vis=True transp=False rect=0,0 1920x1080
17:27:31.369  vis=True transp=True  rect=0,0 1920x1080
17:27:35.591  vis=True transp=True  rect=0,0 1920x1080
17:27:35.684  vis=True transp=False rect=0,0 1920x1080
```

但同一时段的 `bar.log` 显示**应用层可见性以秒级甚至亚秒级反复翻转**，且全部来自前端上报：

```
09:27:41 [VIS] bar_set_visibility_state visible=true  pinned=false seq=Some(56)
09:27:41 [VIS] bar_set_visibility_state visible=false pinned=false seq=Some(57)
09:27:42 [VIS] bar_set_visibility_state visible=true  pinned=false seq=Some(58)
09:27:48 [VIS] bar_set_visibility_state visible=false pinned=false seq=Some(61)
09:27:48 [VIS] bar_set_visibility_state visible=true  pinned=false seq=Some(62)
09:27:48 [VIS] bar_set_visibility_state visible=false pinned=false seq=Some(63)
09:28:43 [VIS] bar_set_visibility_state visible=true  pinned=false seq=Some(70)
09:28:44 [VIS] bar_set_visibility_state visible=false pinned=false seq=Some(71)
...
09:29:04 [VIS] bar_set_visibility_state visible=true  pinned=true  seq=Some(83)
09:29:05 OutsideClick received -> hiding Bar
09:29:05 [VIS] OutsideClick while pinned=true -> keeping Bar open & re-asserting HWND_TOPMOST
```

结论：**收起是前端 `setExpanded(false)` 驱动的，不是窗口层故障**，`pinned` 全程为 `false`。

## 三、走查到的三条相关机制

### 机制 1（首要怀疑）：命中矩形不覆盖整个可见条体

- 全屏舞台模式下"鼠标是否在条上"完全依赖前端上报的 `bar_set_hit_rects`，Rust 侧只在 `is_point_in_stage_hit_rects()` 里比对这批矩形 — `hooks.rs:853` 起 `is_pt_inside_bar_or_hosted`（内部走 `window.rs:251` 的 `is_point_in_stage_hit_rects`）
- 轮询器对"从内到外"的**单次**采样跳变即推送 `cursor-left`，随后前端按 `leaveRetractDelayMs` 收起 — `DesktopBarApp.tsx` 的 `case "cursor-left"`
- 上一版（v0.12.6）带诊断日志时，实测 **`hit_rects=1`**：展开态只上报了 1 个命中矩形。若该矩形只覆盖输入框/面板而**不含条体的其余部分**，则在条体内部移动也会被判为"移出"

这能解释速度差异：慢速移动时指针长时间停留在被覆盖的那一块内，`cursor-left` 始终不触发；快速移动时一个采样周期内就离开了覆盖区，立即触发收起。

### 机制 2：hover peek 展开不锁开，收起条件在展开瞬间就已具备

- `cursor-left` 的守卫要求 `lockedOpenRef.current` 为真才拒绝收起；常驻 `lockedOpen` 只在以下时机置真：双击 Ctrl 唤出、点击条内、`onPointerDownCapture={() => onLockOpen?.()}`（`DockMotionShell.tsx:856`）
- 靠 hover 弹出的展开**不经过上述任何一条件**，因此从展开那一刻起就是"可被移出收起"的状态
- 用户想抓拖动把手，必须先完成 pointerdown 才能锁开——但收起可能在到达把手前就发生

### 机制 3（次要）：拖动吸附与 `moved_enough` 阈值

- `step_bar_drag` 用 `dx.abs() >= 14 || dy.abs() >= 14` 置 `moved_enough`，随后 `detect_snap_edge_for_cursor` 以 **28px** 吸附带判定边缘 — `window.rs:1017-1019`、`window.rs:763-793`
- 侧边停靠展开时条体高度为工作区 84%（`SIDE_DOCK_HEIGHT_RATIO = 0.84`），顶端约在 `y≈82`；快速上移会直接进入顶部 28px 吸附带，`snap_preview` 变 `Top`
- 吸附只在 pointerup 时生效（`DockMotionShell.tsx:430-456`），因此它更可能造成"拖到顶部就变成顶部停靠"，而非本次的"缩回"

## 四、无法从现有数据区分的原因

**拖动链路全程没有任何日志**：`begin_bar_drag` / `step_bar_drag` / `end_bar_drag` 均无日志输出，`snap_preview`、`moved_enough`、命中矩形内容也都不可见。因此无法判定本次收起究竟来自：

- (a) `cursor-left` 收起（机制 1 / 2）
- (b) 拖动被判定为吸附并重停靠（机制 3）

## 五、复现步骤

1. 启动 v0.12.7，把悬浮条停靠到**左侧或右侧**边，等待其折叠为把手
2. 鼠标移到把手上使其展开
3. 用**较快**速度把鼠标朝屏幕顶部移动
4. 观察：悬浮条立即收回；重复同样的动作但用**很慢**的速度，悬浮条能保持
5. 查 `%LOCALAPPDATA%\AnythingToPrompt\logs\bar.log`：收起时刻附近应有密集的 `[VIS] bar_set_visibility_state visible=false`

## 六、需要开发者补充的观测（否则无法定位）

1. `begin_bar_drag` / `step_bar_drag` / `end_bar_drag` 各打一行日志：`started_edge`、`moved_enough`、`snap_preview`、`undocked_in_drag`
2. `bar_set_hit_rects` 记录**矩形数量与并集包围盒**（DIP），便于判断覆盖范围是否等于可见条体
3. `cursor-left` 推送时记录当时的指针坐标、命中矩形数量、是否命中任一矩形
4. 前端 `setExpanded(false)` 的每一处调用点标注触发原因（leave timer / outside-click / 其它）

## 七、建议修复方向

1. **让命中矩形覆盖整个可见条体**（含面板背景与内边距），而不只是可交互控件；拖动把手区域必须始终包含在内
2. **hover peek 展开后进入"粘滞"状态**：一旦指针进入条体内部，即视为交互中（等价于 `interactingRef = true`），收起必须要求指针连续离开 N 次采样（建议 ≥250ms）且落在条体外包围盒之外
3. **收起判定改用"并集包围盒 + 外部余量"**，不要依赖逐矩形命中：快速移动时逐矩形命中必然出现采样空洞
4. 拖动把手区域在选择上应**排除**吸附判定，避免把"沿条体上移"误判成"拖到顶部停靠"

## 八、验收标准

1. 侧边停靠 hover 展开后，指针在条体内部任意移动（含快速移动）**不得**触发收起
2. 指针离开条体后 `≥250ms` 才允许收起
3. 抓住拖动把手后，任何速度的拖动都能保持展开直到松手
4. 松手时若未进入吸附带，条保持原停靠位置，不改变停靠边
5. 双击 Ctrl 唤出的条与 hover 展开的条，收起行为一致（不会出现一个能保持、一个立即收起的差异）
6. 收起后 `[VIS]` 不应出现同一秒内 `true/false` 反复翻转

