# Anything-to-Prompt

<p align="center">
  <b>简体中文</b> | <a href="./README_EN.md">English</a>
</p>

> **桌面万物直通 AI Prompt —— 面向 Windows 11 的全屏透明舞台悬浮工作台、四大纯本地 Harness 统一控制面板、5 套皮肤（含真实桌面实时折射液态玻璃）、纯 `Ctrl` 蓝红双笔 UIA6 拾取与低内存常驻架构。**  
> **Pick anything on your Windows desktop, straight into your AI prompt.**

**Anything-to-Prompt** 基于 **Tauri v2 + Rust + React 19** 构建（Win32 / UI Automation / NTFS USN MFT / 中完整性 Broker）。它以无闪烁全屏透明舞台常驻 Windows 桌面，闲时 60Hz 热区点击穿透零打扰，按一下键盘 `Ctrl` 节奏即可完成 **唤出 → 点选 / 蓝线框圈选 / 红线涂鸦双图 / 瞬时搜文件 → 两级胶囊入框 → 发送到 DeepSeek Harness / Antigravity / Codex / Claude Code** 的完整工作流。

---

## 快捷对话（v0.17.0）

点击横版输入框左侧或竖版顶部的对话名，打开跨客户端的收藏和最近使用。点击对话行切换并保留文字和拾取胶囊。**只有点击行尾发送箭头，才会将当前草稿发到选中的对话**。点击品牌图标仍可打开完整设置。

- 在对话列表中点星标收藏。拖动收藏左侧手柄调整顺序，点铅笔设置本机别名。别名留空即可恢复原名。
- 输入标题、别名、工作区、客户端或拼音搜索。最近使用按本机 ATP 成功提交的时间排序，浏览和同步不会改动顺序。
- 输入区按 `Alt + ↓` 打开列表，方向键选择，`Enter` 切换，`Esc` 退出。`Alt + 1…9` 选择对应收藏，`Alt + 0` 返回上一个已有对话。
- 已提交的任务可以通过快捷选择器切到后台。待审批时请先处理审批。后台回复及状态只留在内存，收藏和最近引用保存在本机。目录里暂时找不到对话时，ATP 会保留原目标和草稿。

## 核心特性（v0.15.0）

### 1. 四大纯本地 Harness 统一控制台与 6 列一致同步矩阵
已在架构层彻底移除远端与沙盒连接代码，所有 Harness 均**仅直连本机环境**。点击左下角配置入口即可展开 **7 列横向 / 2 级竖向**面板，统一管理 **Harness、工作区、对话、模型、模型等级、授权等级** 与第 7 列**皮肤**：

| Harness | 本机同步与实时监听机制 | 6 列能力边界（详见 [同步矩阵规范](./docs/HARNESS_SYNC_MATRIX.md)） |
| :--- | :--- | :--- |
| **DeepSeek Harness (`dsh`)** | `@local/anything-to-prompt` 伴随插件 + 本机 HTTP RPC / Cookie 鉴权 | **全 6 列 `双向`**：`+ 新建对话` 支持内联命名、延迟至首条发送创建；已建对话支持行级**归档** |
| **Antigravity (`agy.exe`)** | `ReadDirectoryChangesW` 零轮询监听 `~/.gemini` + 命名管道 Sidecar + Connect-JSON（`127.0.0.1` 直连） | **Harness / 工作区 / 对话 `双向`**（含零步数空对话同步、首条发送落盘、空对话**删除**与已有对话**归档**）；已有桌面对话的**模型 / 等级 / 授权**为 `只读`（桌面 → ATP ~220ms 实时同步），切至 `+ 新建对话` 为 `新对话` |
| **Codex (`codex.exe`)** | `ReadDirectoryChangesW` 零轮询监听 `~/.codex` + 只读 `state_5.sqlite` + `codex app-server`（遇写锁自动降级 `codex queue`） | **Harness / 对话 `双向`**（支持行级**归档**）、**工作区 `只读`**；已有对话的**模型 / 等级 / 授权**为 `只读`（客户端 → ATP 同步），切至 `+ 新建对话` 写入 `config.toml` |
| **Claude Code (`claude.exe`)** | 原生 Hook 推送 + 只读 `~/.claude/projects/*.jsonl` + `settings.json` 原子读写 + `claude -p --resume` 流式执行 | **全 6 列 `双向`**：模型/推理档位/权限策略直接互通，行级支持直接**删除**本地 `.jsonl` 或取消未发送草稿 |

> 注：前端通过 `disposedSessions`（4.5 秒隔离 TTL）防止归档/删除尚未落盘时被文件监听回写复现；失败时自动回滚条目。

---

### 2. 5 套视觉皮肤、液态玻璃真实桌面折射与紧凑停靠舞台
- **5 套高辨识度皮肤**（各配独立浅色 / 深色极性）：`Daylight`、`Liquid Glass`、`Linear`、`Terminal`、`Neumorphism`。
- **真实桌面实时折射液态玻璃（方案 A）**：`Liquid Glass` 展开时通过 `DXGI Desktop Duplication` + `ZeroWdaMagnifier`（默认 `hideFromScreenCapture=false` 时对 OBS / 远程桌面可见且无自捕获鬼影）/ `GDI ROI` 兜底实时采集面板背后局部区域，经 `atpbackdrop://` 二进制流与共享 Canvas + SVG `feDisplacementMap` 以 45–60 FPS 实时渲染背景透视，静止时休眠近零 CPU 占用（未收到首帧或浏览器预览自动回退快照）。
- **全屏透明舞台、`2px` 低存在感贴边细线 & 紧凑三段式把手**：
  - 支持自由悬浮或**上 / 下 / 左 / 右四边 QQ 式停靠**，实测各边真实任务栏几何避让（防多屏与高 DPI 偏移）；支持**横版悬浮条 / 竖版侧栏**切换及四边拖拽调尺寸。
  - **四边停靠收起态收敛为仅 `2px` 极细淡淡细线把手**（同时保留宽透明热区与悬停/新消息微亮反馈），常驻办公桌面几乎零视觉干扰；展开态的三段式药丸把手平时完全隐藏，仅当鼠标靠近条边顶部附近窄带（或展开交互期间）柔和渐显，鼠标移出或点击外部即自动收起。
  - 点击「添加工作区」等原生 `#32770` 对话框时，`NativeModalGuard` 自动将悬浮条暂降非置顶并启用穿透，彻底告别弹窗被压底。

---

### 3. 纯 `Ctrl` 单键闭环 · 蓝红双笔拾取 · 两级胶囊
- **8ms OS 物理 `Ctrl` 键态机（零快捷键冲突）**：
  - **双击 `Ctrl`**：立即唤出并聚焦悬浮条；
  - **双击 `Ctrl` 不松手（首拍 `< 300ms`）**：进入全局拾取模式（单独长按 `Ctrl`、`Ctrl+C/V/A/Z/X`、`Ctrl+Click` 原样放行）；
  - **单击 `Ctrl` 或点击条外区域**：立即收起。
- **窗口归属防自抢**：默认 `allowSelfPick = false`，拾取全过程自动跳过 ATP 自身全屏透明舞台，直达底层目标窗口；可开启 `hideBarDuringPick` 拾取时隐身。
- **左键点选 / 蓝线框圈选 / 斜划选字**：采用原生 **UIA6 两阶段 1-RPC 接地内核**（`150ms` 悬停 / `1200ms` 点选事务超时 + 抗污染 HitMap + 1 秒背景驻留）单点拾取 UIA 控件、路径、URL、WPS/Office 选区或 SolidWorks 3D 特征；对角拖拽呈蓝色矩形框选，途中拐弯/画圆 160ms 无缝切换为自由套索圈选；斜划段落通过 `TextPattern::RangeFromPoint` 直接提取选字区间。
- **右键红线涂鸦双图**：屏蔽系统右键菜单，同步保存「红线标注图 + 无遮挡原图」供多模态视觉模型对照读字。
- **10 类两级胶囊**：默认紧凑显示 **`分类 #N`**（如 `红线 #1`、`选字 #2`、`控件 #3`、`三维模型 #4`），悬停展开完整定位摘要、截图预览与路径卡，且附带 **4 坐标系锚定**（`px` / `dip` / `norm1000` / `win_ratio`）。
- **行业生态适配**：内置 SolidWorks 3D 特征树与射线拾取（配套 [`scripts/install-solidworks-mcp.ps1`](./scripts/install-solidworks-mcp.ps1)）及 MS Office 2016–2026 / WPS 悬停与单元格/划字专项增强（[`scripts/install-office-mcp.ps1`](./scripts/install-office-mcp.ps1)）。

---

### 4. Listary 风格全盘瞬时秒搜（真分页）与低内存常驻架构
- **Listary 风格全盘秒搜**：悬浮条内置全盘秒搜面板，支持 **`Ctrl+K`** 或点击顶部搜索按钮一键唤出；底层采用 **Everything IPC → 高频目录 Tier 1 → NTFS USN MFT** 惰性索引（启动零全盘扫描，支持 `nucleo-matcher` 与中文全拼/首字母匹配）并支持后端**真分页**。
  - **翻页与过滤**：支持分类 Tab（全部 / 应用 / 文件夹 / 文件）切换，以及**鼠标滚轮**与 **`PgDn` / `PgUp`** 真分页浏览海量结果；
  - **快捷操作**：**`Enter`** 将选中项直接引用为胶囊插入 Prompt，**`Ctrl+Enter`** 中权打开文件/应用，**`Alt+Enter`** 在资源管理器中精准定位所在目录（完整兼容含空格路径）。
- **EXE 启动自洁与 WebView2 目录合并**：直接双击新版 EXE 时自动清理残留旧实例、Broker、孤儿 MCP 与孤儿 WebView2 目录锁；主悬浮条与拾取遮罩共享单一 `strip-{tier}` WebView2 数据目录，压降空载内存与子进程树开销。

---

## 快速开始

### 方式一：下载 GitHub Releases 预编译版（推荐）
前往 [GitHub Releases](https://github.com/Zegel-None/Anything-To-Prompt/releases) 下载最新版本的 **`anything-to-prompt.exe`**：
1. 单文件自包含便携版，运行后自动镜像部署到 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`，提取内置运行时助手至 `runtime\`，并在 `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt\` 暂存 DSH 独立插件 Bundle（同时按设置同步 Antigravity / Codex / Claude Code；也可单独运行 [`scripts/install-plugins.ps1`](./scripts/install-plugins.ps1) 或执行 `anything-to-prompt.exe --uninstall` 一键卸载清理）。
2. 就绪后鼠标光晕会温和呼吸闪烁一次；**双击 `Ctrl`** 即可唤出悬浮条。

### 方式二：从源码构建与运行完工门禁
**环境要求**：Windows 11（含 Edge WebView2 运行时）、Node.js ≥ 20、Rust 工具链（`x86_64-pc-windows-msvc`）。

```powershell
# 1. 安装前端依赖（仓库根目录无 package-lock.json，由跨平台脚本自动安装 apps/desktop/ui 依赖）
npm run postinstall

# 2. 编译单文件前端产物 (apps/desktop/src/bar-ui.html，兼容 Windows cmd.exe 与 PowerShell)
npm run build

# 3. 运行每次完工强制门禁 (活文档校验 + 无死链 + 双 tsconfig + 前后端全部单测)
npm run gate

# 4. 编译 Windows Release 可执行文件
cargo build --manifest-path .\apps\desktop\src-tauri\Cargo.toml --release
```

发布产物位于 `apps/desktop/src-tauri/target/release/anything-to-prompt.exe`。

---

## 核心配置说明

配置文件位于 `%APPDATA%\AnythingToPrompt\config.json`（绝大多数参数可直接在悬浮条配置面板调整）：

| 字段 (`camelCase`) | 默认值 | 说明 |
| :--- | :--- | :--- |
| `activeHarness` | `"dsh"` | 当前激活的本机 Harness：`dsh` / `antigravity` / `codex` / `claude_code` |
| `dockEdge` | `"none"` | 停靠边缘：`none` / `top` / `bottom` / `left` / `right` |
| `verticalMode` | `false` | 是否启用竖版侧栏形态 |
| `barWidth` / `sideWidth` / `verticalHeight` | `760` / `420` / `540` | 横版宽度及竖版独立宽高（DIP） |
| `doubleTapMs` / `ctrlHoldMs` | `400` / `220` | 双击 `Ctrl` 判定时间窗与长按进入拾取阈值（ms） |
| `allowSelfPick` / `hideBarDuringPick` | `false` / `false` | 是否允许拾取悬浮条自身 / 拾取期间自动隐身悬浮条 |
| `hideFromScreenCapture` | `false` | 隐私防截屏开关（默认关闭以兼容远程桌面与录屏工具） |
| `preferAdmin` | `true` | 优先提权运行以支持 NTFS MFT 枚举与高权限窗口拾取（外部 CLI 经 Broker 降权运行） |
| `showTrayIcon` / `autostart` | `true` / `false` | 是否显示系统托盘图标 / 开机自启 |
| `outputTarget` | `"dsh"` | 胶囊投递目标：`dsh` / `dsh_and_clipboard` / `clipboard_only` |
| `searchRoots` | `[]` | 全盘瞬时搜索额外高优目录列表 |

---

## 文档与工程地图

- [CODEBASE_INDEX.md](./docs/CODEBASE_INDEX.md) — 30 秒按任务定位索引、目录地图、核心数据流与 IPC 契约
- [HARNESS_SYNC_MATRIX.md](./docs/HARNESS_SYNC_MATRIX.md) — 四大 Harness × 6 列同步策略权威矩阵与一致前端规范
- [ADR.md](./docs/ADR.md) — 核心架构决策记录（`ADR-001` ~ `ADR-022`）
- [FIX_HISTORY.md](./docs/FIX_HISTORY.md) — 版本级缺陷根因、修复符号与一键回滚命令
- [ROADMAP_NEXT.md](./docs/ROADMAP_NEXT.md) — 下一阶段演进路线图、覆盖率计划与待业主决策清单
- [CODEX_INTEGRATION_BOUNDARY.md](./docs/CODEX_INTEGRATION_BOUNDARY.md) — Codex 集成实测能力边界说明
- [AGENTS.md](./AGENTS.md) — 工程交付、活文档与 Git 协作规范

## License

[MIT](./LICENSE)
