# BUG 报告：悬浮条唤出后 100～190ms 被自身关闭（v0.12.6）

- 版本：`0.12.6`（commit `35789a1`，Windows 本地构建）
- 平台：Windows 11，单屏 1920×1080 @125%，任务栏底部 48px
- 报告时间：2026-12-01
- 结论来源：只读观测（Windows 窗口轮询 + `bar.log`），**未修改任何代码**

---

## 一、现象

双击 Ctrl 唤出悬浮条时，用户看到的是「完全没反应」。实际行为是：**悬浮条确实显示了，但在 100～190 毫秒内被程序自己关闭**，肉眼只捕捉到一次闪烁。

伴随现象：

1. 闪烁的那一瞬窗口 `WS_EX_TRANSPARENT` 被关闭，整屏 1920×1080 的透明舞台接管鼠标，感觉「抢了一下鼠标」
2. 停靠把手「看得见却点不动」——任何点击都被判为「点击外部」，条立即隐藏
3. 每次双击在日志里都表现为 `SingleTapClose（关闭）` + `DoubleTapOpen（打开）` 的组合

## 二、决定性观测数据

用只读轮询（80ms 采样）记录全屏舞台窗口的 `IsWindowVisible` / 矩形 / 区域 / 穿透位，同时采集 `bar.log`：

| 时刻 | 窗口实测 | 同一秒日志 |
|---|---|---|
| 12:14:22.750 | `vis=False transp=False` | — |
| 12:14:22.933 | **`vis=True transp=False`** | `DoubleTapOpen` |
| 12:14:23.041 | `vis=False transp=True` | **`OutsideClick received -> hiding Bar`** |
| 12:14:25.949 | **`vis=True transp=False`** | `DoubleTapOpen` |
| 12:14:26.136 | `vis=False transp=True` | **`SingleCtrlClose received -> hiding Bar`** |
| 12:14:31.433 | **`vis=True transp=False`** | `DoubleTapOpen` |
| 12:14:31.540 | `vis=False transp=True` | **`SingleCtrlClose received -> hiding Bar`** |

可见时长：**108ms / 187ms / 107ms**。

原始数据（10 行）：

```
12:14:01.560  vis=False rect=0,0 1920x1080 rgn=none transp=True
12:14:22.750  vis=False rect=0,0 1920x1080 rgn=none transp=False
12:14:22.842  vis=False rect=0,0 1920x1080 rgn=none transp=True
12:14:22.933  vis=True  rect=0,0 1920x1080 rgn=none transp=False
12:14:23.041  vis=False rect=0,0 1920x1080 rgn=none transp=True
12:14:25.949  vis=True  rect=0,0 1920x1080 rgn=none transp=False
12:14:26.136  vis=False rect=0,0 1920x1080 rgn=none transp=True
12:14:31.433  vis=True  rect=0,0 1920x1080 rgn=none transp=False
12:14:31.540  vis=False rect=0,0 1920x1080 rgn=none transp=True
12:15:51      [watch ended]
```

> 注意：`rgn=none` 在第三代全屏舞台架构中是**正确状态**，输入由 `WS_EX_TRANSPARENT` + 前端上报的命中矩形共同决定。本报告不建议恢复 GDI 裁剪。

## 三、日志证据

一次连续操作（UTC，04:14 = 本地 12:14）：

```
04:14:22 [CTRL] up summoned=false → None (next=WaitingSecond)
04:14:22 [CTRL] up summoned=false → Some(DoubleTapOpen) (next=Idle)     ← 打开
04:14:23 OutsideClick received -> hiding Bar                            ← 1 秒后关闭

04:14:25 [CTRL] up summoned=true  → Some(SingleTapClose) (next=WaitingSecond)
04:14:25 SingleCtrlClose received -> hiding Bar                         ← 关闭
04:14:25 [CTRL] down summoned=false phase=SecondDown
04:14:25 [CTRL] up summoned=false → Some(DoubleTapOpen)                 ← 又打开
04:14:25 [CTRL] down summoned=true phase=FirstDown                      ← 立刻又被判为关闭
04:14:25 [CTRL] up summoned=true  → Some(SingleTapClose)
04:14:25 SingleCtrlClose received -> hiding Bar
```

关键异常：**`summoned=true` 与真实窗口状态不符**。窗口在同一秒内已被隐藏，但钩子仍认为条处于「已唤出」状态，于是把用户的下一次按键判成关闭。

## 四、根因分析（三个独立缺陷）

### 缺陷 1：可见性状态双轨，钩子侧不复位

- 钩子用 `HookSharedConfig::bar_visible: AtomicBool` 判定「条是否开着」，只由 `set_visibility_tier()` 写入
  — `hooks.rs:627`、`hooks.rs:667-670`
- 而前端 React 自身也会收起条（`cursor-left` 重试计时、`setExpanded(false)`），这条路径**不保证回调 `bar_set_visibility_state(false)`**
- 结果：窗口已隐藏，`bar_visible` 仍为 `true`。下一次按键走 `SingleTapClose` 而不是打开
  — 判定点 `hooks.rs:1706 / 1737`，关闭路径 `lib.rs:3280`

**修复方向**：可见性以窗口真实状态为唯一来源。前端每一次自身收起都必须回报，或在 Rust 侧用 `IsWindowVisible(hwnd)` 作为权威值（钩子判定处直接读窗口，而非读缓存位）。

### 缺陷 2：`OutsideClick` 判定依赖尚未建立的命中矩形

- 全屏舞台模式下「鼠标是否在条上」= `is_point_in_stage_hit_rects()`，数据来自前端 `bar_set_hit_rects`
  — `hooks.rs:782` 起 `is_pt_inside_bar_or_hosted`
- `OutsideClick` 的发送条件为 `bar_vis && !on_bar` — `hooks.rs:966`、`hooks.rs:1025`、`hooks.rs:1058`
- 条刚显示的瞬间，前端尚未上报命中矩形 → `STAGE_HIT_RECTS` 为空 → `on_bar` 恒 `false` → **任何点击都被判成外部点击**

**修复方向**：给「条刚显示」加一个短保护窗口（例如 300ms 内不因 `OutsideClick` 收起），或让 `on_bar` 在此阶段退化为「指针是否在条的可视包围盒内」。

### 缺陷 3：唤出与关闭在毫秒级互相竞争

- 打开路径 `DoubleTapOpen` 与关闭路径 `SingleCtrlClose` / `OutsideClickHide` 处理不同步
  — `lib.rs:2775-2810`（OutsideClickHide 分支）、`lib.rs:2845`（SingleCtrlClose 分支）
- 关闭事件到达时不做「刚打开则忽略」的抑制，导致实测 107～187ms 的存活期

**修复方向**：在状态机或派发层记录 `last_open_at`，对 `SingleCtrlClose` / `OutsideClickHide` 在打开后 N 毫秒内直接丢弃；同时保证 `DoubleTapOpen` 之后 `summoned` 的正确性。

## 五、复现步骤

1. 启动 ATP v0.12.6，确认任务栏在底部 1920×1080
2. 连续双击 Ctrl 三到四次，每次间隔 1～2 秒
3. 观察：悬浮条不可见（或仅一次闪烁）
4. 用附录脚本轮询窗口状态，可见 `vis=True` 持续仅约 100～190ms
5. 查 `%LOCALAPPDATA%\AnythingToPrompt\logs\bar.log`：每次 `DoubleTapOpen` 后 1～3 秒内必有 `OutsideClick received -> hiding Bar` 或 `SingleCtrlClose received -> hiding Bar`

## 六、验收标准

修复后应同时满足：

1. 双击 Ctrl 唤出后，窗口 `IsWindowVisible=True` **持续到用户主动关闭**（不再出现 100～200ms 的瞬时可见）
2. 唤出后不点击任何位置，5 秒内条保持可见
3. 唤出后点击条内控件，条不隐藏且点击生效
4. 点击条外区域（桌面/其它窗口），条正常收起
5. 条隐藏后，`bar.log` 中下一次按键应判定为 `DoubleTapOpen` 而非 `SingleTapClose`
6. 条隐藏时 `WS_EX_TRANSPARENT=True`，桌面点击不受影响

## 七、附录：只读观测脚本

无需修改代码，用于稳定复现「显示时长」这一关键指标：

```powershell
Add-Type @'
using System;using System.Text;using System.Runtime.InteropServices;
public class Watch {
 [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
 public delegate bool EnumProc(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
 [DllImport("user32.dll")] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern long GetWindowLongPtr(IntPtr h, int i);
 [DllImport("user32.dll")] public static extern int GetWindowRgn(IntPtr h, IntPtr rgn);
 [DllImport("gdi32.dll")] public static extern IntPtr CreateRectRgn(int a,int b,int c,int d);
 [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr o);
 public struct RECT{public int Left,Top,Right,Bottom;}
 public static string Snap(){ string res="none";
  EnumWindows((h,l)=>{ var c=new StringBuilder(128); GetClassName(h,c,128);
   if(!c.ToString().Contains("Tauri")) return true;
   var rc=new RECT(); if(!GetWindowRect(h,out rc)) return true;
   if((rc.Right-rc.Left) < 1500) return true;          // 只看全屏舞台窗口
   long ex=GetWindowLongPtr(h,-20);
   IntPtr rg=CreateRectRgn(0,0,0,0); int k=GetWindowRgn(h,rg); DeleteObject(rg);
   res="vis="+IsWindowVisible(h)+" rect="+rc.Left+","+rc.Top+" "+(rc.Right-rc.Left)+"x"+(rc.Bottom-rc.Top)
      +" rgn="+(k==0?"none":"set")+" transp="+((ex&0x20)!=0);
   return false;}, IntPtr.Zero);
  return res; } }
'@
$prev=''; $end=(Get-Date).AddSeconds(110)
while((Get-Date) -lt $end){
  $s=[Watch]::Snap()
  if($s -ne $prev){ (Get-Date).ToString('HH:mm:ss.fff')+"  "+$s | Tee-Object -Append "$env:TEMP\atp-watch.log"; $prev=$s }
  Start-Sleep -Milliseconds 80
}
```

运行期间双击 Ctrl 数次，随后查看 `%TEMP%\atp-watch.log`。
