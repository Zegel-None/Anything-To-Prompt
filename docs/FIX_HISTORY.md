# 修复日志

按版本倒序记录每次修复的**症状 → 根因 → 改动位置 → 回滚方法**。回滚时不必再拿两个 commit 对比 diff，直接看对应条目即可。

每条记录的「改动位置」给出文件与符号名（附当次提交时的行号，后续改动会让行号漂移，以符号名为准）。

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

