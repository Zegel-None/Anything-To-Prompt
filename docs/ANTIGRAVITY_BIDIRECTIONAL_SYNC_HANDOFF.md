# Antigravity 双向同步接力交接文档

- **更新时间**：2026-12-08
- **目标仓库**：`d:\Agent-Studio\Antigravity-Workspace\Deepseek Bar\anything-to-prompt`（分支 `main`，当前所有改动保留在工作区，**未执行 `git commit`**）
- **实测宿主环境**：Windows 11 · Antigravity Desktop `v2.38.0` · 内置 `language_server.exe`（`hub-2.38.0`）· `agy.exe` CLI · Anything-to-Prompt `v0.14.0`

---

## 一、交接目标与现状一句话总结

**当前并不是「回到原点」**，而是已经打通了「官方 Sidecar 托管管道、悬空项目自愈、独立开关、卸载清理、目录/状态防饥饿与实时单向同步、诚实 UI 与无感部署」，把可稳定依赖的基础设施全部铺平。

真正尚未攻克、需要下一位 Agent 继续探索突破的核心难点是：
> 在**不违规绕过安全边界、不使用脆弱 UIA/CDP/剪贴板注入**的前提下，如何像 Codex（`ADR-018` 共享 WebSocket `app-server`）或 DSH 一样，对**已打开的 Antigravity 桌面对话**实现 **「模型 / 模型等级 / 授权等级」双向实时切换**，以及 **纯后台流式输出、真取消打断、多模态图片直传、悬浮审批卡镜像**。

---

## 二、已落地并验收的成果清单（勿重复造轮子）

### 2.1 Antigravity 侧已验证落地项（`ADR-019`）
1. **官方 Sidecar 通信与 `--as-user` 发送强化**（[`harness_sync.rs`](apps/desktop/src-tauri/src/harness_sync.rs)、[`executors.rs`](apps/desktop/src-tauri/src/harness/executors.rs)）：
   - `build_agentapi_send_message_args` 补齐 `send-message --as-user` 参数；寻址优先读取官方注入环境变量 `ANTIGRAVITY_AGENTAPI_EXE` 与 `%LOCALAPPDATA%\Programs\Antigravity\resources\bin\language_server.exe`。
   - 补齐 `rename_conversation` 与 `list_running_conversations`（基于受支持的 `/product.v1.ConversationService/*`）。
   - `enable_antigravity_sidecar_in_config_with_fallback` 在写入 `~/.gemini/config/config.json` 前校验 `projectId` 对应的 `~/.gemini/config/projects/<id>.json` 是否真实存在；若悬空或为空则自动回绑最新有效工作区，杜绝 Antigravity `sidecar_manager` 跳过拉起 Sidecar。
2. **独立启停开关与状态探活（`ADR-016` 合规）**（[`config.rs`](apps/desktop/src-tauri/src/config.rs)、[`lib.rs`](apps/desktop/src-tauri/src/lib.rs)、[`SixColumnPanel.tsx`](apps/desktop/ui/src/components/SixColumnPanel.tsx)、[`DesktopBarApp.tsx`](apps/desktop/ui/src/DesktopBarApp.tsx)）：
   - 新增 `antigravity_bridge_enabled` 与 `app_settings_action` 动作（`antigravity_bridge_status` / `antigravity_bridge_enable` / `antigravity_bridge_disable`），以及 `set_antigravity_sidecar_enabled` / `ping_antigravity_sidecar_quick`。
   - 面板内置「Antigravity 实时桥接」显式开关；`resync_plugins` 不再覆盖用户手动关闭状态。
3. **监听速度与冷却演化（`ADR-017`）**（[`antigravity_watch.rs`](apps/desktop/src-tauri/src/antigravity_watch.rs)）：
   - 拆分 `AgChange::Projects` 走 `220ms` 即时防抖，`CATALOG_COOLDOWN` 由 `8000ms` 收敛为 `1500ms`（依托前端 `imeComposingRef` / `panelOpen` / `inputBusy` 保护）。
4. **两大隐蔽 Bug 彻底根治**：
   - **所有工作区显示 `0` 对话的 SQL 饥饿 Bug**（[`catalog.rs`](apps/desktop/src-tauri/src/harness/catalog.rs) `load_antigravity_catalog_groups_from_dir`）：原 SQL 在过滤之前先 `ORDER BY CASE WHEN last_modified_time LIKE '0001-01-01%' THEN 1 ELSE 0 END DESC ... LIMIT 240`，被库中 `270` 条零时间戳无效 CLI 探针饿死；现已拆分为非 `0001-01-01`（`LIMIT 400`）与 `0001-01-01`（`LIMIT 60`）两段 `UNION ALL` 下推过滤，增加 `500ms` `busy_timeout`、`[AG-CATALOG-DIAG]` 日志与回归单测 `antigravity_catalog_not_starved_by_empty_cli_zero_timestamp_or_subagent_rows`。本机实测恢复 `projects=7 total_convs=10`。
   - **无等级模型残留旧 `Low` 等级 Bug**（[`tauriBridge.ts`](apps/desktop/ui/src/tauriBridge.ts)、[`local_options.rs`](apps/desktop/src-tauri/src/harness/local_options.rs)）：`tauriBridge.ts` 改用 `Array.isArray(meta?.efforts)` 严格识别空 `efforts: []`，对 `gemini-pro-orchestrator*` 等不设独立等级的模型清空 `defaultEffort`，不再回退全局 `allEfforts` 导致残留旧选中项。
5. **诚实同步徽标收敛**（[`harnessSyncPolicy.ts`](apps/desktop/ui/src/harnessSyncPolicy.ts)、[`transcript.rs`](apps/desktop/src-tauri/src/harness/transcript.rs)、[`HARNESS_SYNC_MATRIX.md`](HARNESS_SYNC_MATRIX.md)）：
   - 当前已有桌面对话的「工作区 / 对话」为 **`双向`**，而「模型 / 模型等级 / 授权等级」已如实收敛为 **`只读`**（`AGY→ATP` 单向实时镜像）并禁用无效点击，避免「点了显示双向但实际不生效、重开跳回原样」的误导；`+ 新建对话` 保持 `新对话` 可写。
6. **跨机卸载清理闭环**（[`installer.rs`](../apps/setup-wizard/src-tauri/src/installer.rs)、[`installer-hooks.nsi`](../apps/setup-wizard/nsis/installer-hooks.nsi)）：
   - 新增 `remove_atp_antigravity_sidecar_from_config_json`（UTF-8 无 BOM 原子清理 `sidecars["anything-to-prompt-sync/desktop-bridge"]`）并清理插件目录，防止卸载后 Antigravity 每 60 秒重启失败刷屏日志。

### 2.2 同工作区附带落地项（请勿误改或删除）
- **Codex 本地共享 WS 协议桥接（`ADR-018`）**：[`atp_codex_bridge.rs`](../apps/desktop/src-tauri/src/bin/atp_codex_bridge.rs)、[`codex_bridge.rs`](../apps/desktop/src-tauri/src/harness/codex_bridge.rs)、[`executors.rs`](../apps/desktop/src-tauri/src/harness/executors.rs)（含 `--startup-*` / `--print-startup-config` `CREATE_NO_WINDOW` 透传、双向审批浮层与 `model`/`effort`/`permission` 实时写回）。
- **主进程启动系统光标自愈**：[`cursor.rs`](../apps/desktop/src-tauri/src/cursor.rs) `force_restore_system_cursors()` + [`lib.rs`](../apps/desktop/src-tauri/src/lib.rs) 启动无条件调用。

### 2.3 当前基线实测状态
- 前端：`npm run build` 正常产出 [`bar-ui.html`](../apps/desktop/src/bar-ui.html)，`npm run test` `132 passed; 0 failed`。
- Rust 后端：`cargo test --lib` `549 passed; 0 failed; 6 ignored`。
- 质量门禁：`npm run gate` **ALL PASSED (7/7 checks)**。

---

## 三、尚未攻克的 4 大核心差距（对标 Codex `ADR-018` / DSH）

| 序号 | 差距项 | 当前实际表现 | 实证阻塞原因 |
| :--- | :--- | :--- | :--- |
| **1** | **已有桌面对话「模型 / 模型等级 / 授权等级」实时双向同步** | `AGY→ATP` 单向 `只读`；在 ATP 点选不会修改 Antigravity 桌面客户端下拉框；重开 ATP 后模型会被 `antigravity_state.pbtxt` 覆盖回桌面真实值 | 1）`sync_antigravity_prefs()` 只写 `~/.gemini/antigravity-cli/settings.json`，桌面端**完全不监听**该文件；<br>2）`antigravity_state.pbtxt`（`last_selected_agent_model: MODEL_PLACEHOLDER_M*`）与 `annotations/<sid>.pbtxt`（`permission_preset`）由桌面端单向落盘，ATP 只读监听；<br>3）已查阅 `language_server.exe agentapi --help`：公开命令仅 `get-conversation-metadata`、`new-conversation [--model=...]`、`send-message [--as-user [--model=...]]`，`product.v1.ConversationService/UpdateConversation` 仅支持 `title` / `archived`，无公开接口在未发消息时直接改写桌面活跃对话下拉框；<br>4）前序调研报告 [`ANTIGRAVITY_DEEP_SYNC_REPORT.md`](ANTIGRAVITY_DEEP_SYNC_REPORT.md) 曾探明未公开内部 Connect-RPC（`exa.language_server_pb.LanguageServerService/*`），本轮严格收敛在官方文档化接口边界内，故未调用那些内部接口。 |
| **2** | **纯后台流式输出、真取消打断与多模态图片直传** | 发送后仍靠 `250ms` 轮询 `transcript.jsonl`；图片退化为文本路径注入；取消仅置 `ACTIVE_SIDECAR_CANCELS` 本地布尔标记（无法真正中止 Antigravity 后台推理） | `agentapi send-message` 本身为一次性命令且无原生附件/取消子命令，未接入公开流式事件源与真实取消 RPC。 |
| **3** | **审批 / 权限确认 / 多选提问悬浮卡双向镜像** | Antigravity 触发命令/文件授权等待时，ATP 不会弹出类似 Codex 的双向悬浮审批卡 | Codex 已复用 `HarnessApprovalRequest` + `harness_respond_approval` + [`DesktopBarApp.tsx`](../apps/desktop/ui/src/DesktopBarApp.tsx) 浮层，但 Antigravity 侧未对接 `WAITING` 步骤监听与确认应答。 |
| **4** | **动态模型清单与 `MODEL_PLACEHOLDER_M*` 映射维护** | 部分依赖 [`transcript.rs`](../apps/desktop/src-tauri/src/harness/transcript.rs) 中的静态占位符映射表 | Antigravity 升级新模型代号时需要同步维护静态映射，尚未接入运行时公开清单动态刷新。 |

---

## 四、本机实测拓扑与协议事实速查

1. **进程与版本**：
   - `Antigravity.exe`（`v2.38.0`）托管启动 `language_server.exe`（`%LOCALAPPDATA%\Programs\Antigravity\resources\bin\language_server.exe`，`hub-2.38.0`）。
   - 新版不再在 `language_server.exe` 命令行暴露明文 `--csrf_token`；插件 Sidecar 由 `language_server.exe` 原生托管启动 `anything-to-prompt.exe --antigravity-sidecar`。
2. **Sidecar 声明与注入环境变量**：
   - 声明路径：`~/.gemini/config/plugins/anything-to-prompt-sync/sidecars/desktop-bridge/sidecar.json`
   - 启用配置：`~/.gemini/config/config.json` 的 `sidecars["anything-to-prompt-sync/desktop-bridge"]`（**必须**配置 `enabled: true` 且 `projectId` 指向 `~/.gemini/config/projects/<uuid>.json` 中的有效非 sidecar 项目，否则 Antigravity 不会拉起 Sidecar）。
   - 官方注入环境变量：`ANTIGRAVITY_LS_ADDRESS`、`ANTIGRAVITY_CSRF_TOKEN`（Sidecar 进程退出即失效）、`ANTIGRAVITY_AGENTAPI_EXE`、`ANTIGRAVITY_APP_DATA_DIR`、`ANTIGRAVITY_LS_VERSION`。
   - ATP 本地双工命名管道：`\\.\pipe\atp-antigravity-sidecar-v1`。
3. **Desktop 与 CLI 双库隔离事实**：
   - 桌面端：`~/.gemini/antigravity/`（`conversation_summaries.db`、`antigravity_state.pbtxt`、`annotations/<cid>.pbtxt`、`brain/<cid>`）。
   - CLI（`agy acp`）：`~/.gemini/antigravity-cli/`（`settings.json`、`conversation_summaries.db`、`brain/<cid>`）。
   - 实测 `language_server.exe agentapi --help` 子命令：
     - `get-conversation-metadata <conversation_id>`
     - `new-conversation [--model=<flash_lite|flash|pro|model_id>] [--title=<title>] [--profile=<profile>] <prompt>`
     - `send-message [--title=<title>] [--as-user [--model=<flash_lite|flash|pro|model_id>]] <recipient_id> <content>`

---

## 五、建议下一个 Agent 优先探索的 4 条备选路数

1. **路数 1：深度排查官方公开扩展面与新能力**
   - 系统枚举 `agy --help`、`agy acp --help`、`language_server.exe --help` 全部子命令与参数（确认 `agy acp` 是否支持传 `--app_data_dir antigravity` 或 `--resume <cid>` 直接接管桌面端对话并支持 ACP `configOptions` 实时切换模型/等级/模式）。
   - 排查 `~/.gemini` 下 Antigravity 插件 / Hook / Skill / Sidecar manifest 规范（如 `plugin.json`、`sidecar.json` 权限字段 `resolvedPermissions` / `accessGrants`），确认官方插件体系是否有声明式权限可请求更高能力。
   - 若用户本机已安装官方 SDK 或相关内置 Skill（可参考 `~/.gemini/config/plugins/google-antigravity-sdk`），核查是否有公开支持的会话控制 CLI/HTTP 接口。
2. **路数 2：实测 `agentapi send-message --as-user --model=<id>` 的真实逐轮控制力**
   - 目前 [`executors.rs`](../apps/desktop/src-tauri/src/harness/executors.rs) 为保持 UI 一致对已有桌面对话传了 `model: None`。下一位 Agent 可直接实测：`--model` 接受 `flash`/`pro`/`gemini-4-neon-low`/`MODEL_PLACEHOLDER_M534` 中的哪几种，是否能在同一桌面对话中**逐轮实际切换执行模型与推理等级**，以及切换后桌面客户端 UI 是否会跟着变化或仅后台按新模型回复。
   - 若实测可行但桌面 UI 不立即变更，可考虑与用户确认是否将列状态设计为明确的「随发送生效（按本次选型执行）」而非「伪装成已同步桌面下拉框的双向」，同时注意处理 `Ctrl×2` 重开面板时 `refreshSessionState` 用 `antigravity_state.pbtxt` 覆盖本地覆盖选型的问题。
3. **路数 3：复核 [`ANTIGRAVITY_DEEP_SYNC_REPORT.md`](ANTIGRAVITY_DEEP_SYNC_REPORT.md) 并与用户对齐方案边界**
   - [`ANTIGRAVITY_DEEP_SYNC_REPORT.md`](ANTIGRAVITY_DEEP_SYNC_REPORT.md) 已详细记录了先前调研代理抓包测出的 Connect-RPC 方法与载荷（`JetboxWriteState`、`SendUserCascadeMessage`、`SaveMediaAsArtifact`、`StreamAgentStateUpdates`、`CancelCascadeInvocation`、`HandleCascadeUserInteraction` 等）。
   - 若官方文档化路径确无替代方案，应如实向用户汇报两条路线的权衡（公开 API 边界 vs 内部协议随版本升级的维护成本），请用户明确拍板后再决定是否启用。**严禁**私自采用 UIA 模拟点击、篡改桌面快捷方式开启 CDP `--remote-debugging-port` 或污染系统剪贴板的黑客手段。
4. **路数 4：将 `agy acp` 能力做深（针对「新建对话 / CLI 会话」）**
   - 核查「`+ 新建对话`」与 CLI 会话通过 `agy acp` 建会时的流式增量、取消、`session/set_config_option` 实时切模型/等级/模式，以及是否能将对话历史自然统一回展示列表。

---

## 六、核心代码入口地图

| 模块 / 文件 | 职责与关键符号 |
| :--- | :--- |
| [`apps/desktop/src-tauri/src/harness_sync.rs`](../apps/desktop/src-tauri/src/harness_sync.rs) | Sidecar 主循环、命名管道 `\\.\pipe\atp-antigravity-sidecar-v1`、`build_agentapi_send_message_args`、`ConversationService`（`rename_conversation` / `list_running_conversations`）、`enable_antigravity_sidecar_in_config_with_fallback`、`set_antigravity_sidecar_enabled` |
| [`apps/desktop/src-tauri/src/harness/catalog.rs`](../apps/desktop/src-tauri/src/harness/catalog.rs) | `load_antigravity_catalog`、`load_antigravity_catalog_groups_from_dir`（SQLite 只读 + `UNION ALL` 防饥饿 + `[AG-CATALOG-DIAG]`） |
| [`apps/desktop/src-tauri/src/harness/local_options.rs`](../apps/desktop/src-tauri/src/harness/local_options.rs) | `load_antigravity_options_local`（`agy acp` 探测 + 内置清单兜底）、`sync_antigravity_prefs` |
| [`apps/desktop/src-tauri/src/harness/transcript.rs`](../apps/desktop/src-tauri/src/harness/transcript.rs) | `load_session_state`、`parse_antigravity_state_last_model`、`map_antigravity_model_placeholder`、`parse_antigravity_permission_preset` |
| [`apps/desktop/src-tauri/src/harness/executors.rs`](../apps/desktop/src-tauri/src/harness/executors.rs) | `try_run_antigravity_via_desktop_sidecar`、`ACTIVE_SIDECAR_CANCELS`、Codex WS 审批/同步对照参考实现 |
| [`apps/desktop/src-tauri/src/antigravity_watch.rs`](../apps/desktop/src-tauri/src/antigravity_watch.rs) | `projects/*.json`（220ms）、`conversation_summaries.db`（1500ms）、`antigravity_state.pbtxt`、`annotations/*.pbtxt` 监听 |
| [`apps/desktop/ui/src/harnessSyncPolicy.ts`](../apps/desktop/ui/src/harnessSyncPolicy.ts) | 4 家 Harness × 6 列同步徽标与禁用规则单一真相源 |
| [`apps/desktop/ui/src/tauriBridge.ts`](../apps/desktop/ui/src/tauriBridge.ts) | `loadHarnessLiveMatrix`（含 `Array.isArray(meta?.efforts)` 严格处理）、`getAntigravityBridgeStatus` / `setAntigravityBridgeEnabled` |
| [`apps/desktop/ui/src/DesktopBarApp.tsx`](../apps/desktop/ui/src/DesktopBarApp.tsx) | 面板状态编排、`refreshSessionState`、`[DSH-SESSION-UI]` 诊断上报、悬浮审批浮层 |
| [`apps/setup-wizard/src-tauri/src/installer.rs`](../apps/setup-wizard/src-tauri/src/installer.rs) | 安装/卸载 `anything-to-prompt-sync`、`remove_atp_antigravity_sidecar_from_config_json` |
| [`docs/ADR.md`](ADR.md) / [`docs/HARNESS_SYNC_MATRIX.md`](HARNESS_SYNC_MATRIX.md) / [`docs/FIX_HISTORY.md`](FIX_HISTORY.md) | 架构决策（`ADR-016` ~ `ADR-019`）、同步矩阵与修复回滚日志（**受 `npm run gate` 强校验**） |

---

## 七、必看避坑清单与工程红线

1. **热部署 `anything-to-prompt.exe` 的 Windows 作业对象与蓝光标陷阱（极其重要）**：
   - 在 AI 工具的 `run_command` 终端里直接 `Start-Process anything-to-prompt.exe`，进程会继承终端的 **Job Object**，命令行退出后系统立即强杀启动到一半的 ATP，触发启动呼吸动画残留在全局，导致用户鼠标光标**永久卡在蓝色荧光选择态**！
   - **唯一安全热部署流程**：
     1) **绝不杀** `anything-to-prompt.exe --antigravity-sidecar`、Antigravity Desktop、Codex Desktop 或 `atp-codex-bridge.exe`；仅按 `Win32_Process` `CommandLine` 停掉非 `--antigravity-sidecar` 的主栏进程；
     2) 调用 Win32 `SystemParametersInfoW(0x0057, 0, IntPtr.Zero, 0)`（`SPI_SETCURSORS`）复位系统光标；
     3) 若 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe` 被存活 Sidecar 占用锁定，先在原位重命名为 `anything-to-prompt.exe.old.<时间戳>` 再复制新版 Release 二进制；
     4) **必须通过 `Start-Process explorer.exe -ArgumentList $dst` 脱离 Job Object 拉起主栏**。
2. **切勿破坏的两个关键保护逻辑**：
   - [`catalog.rs`](../apps/desktop/src-tauri/src/harness/catalog.rs) 的 `UNION ALL` + `LIMIT` 下推顺序（防止再次被零时间戳 CLI 探针饿死）；
   - [`tauriBridge.ts`](../apps/desktop/ui/src/tauriBridge.ts) 的 `Array.isArray(meta?.efforts)`（防止无等级模型残留旧等级）。
3. **测试与门禁规范**：
   - 所有源代码、JSON、文档必须使用 **UTF-8（无 BOM）**；
   - **禁止自动执行 `git commit`**；
   - 改动源码后必须完整通过 `npm run build`、`npm run test`、`cargo test --lib`、`npm run gate`（7/7 全绿，记得同步更新 [`FIX_HISTORY.md`](FIX_HISTORY.md) / [`HARNESS_SYNC_MATRIX.md`](HARNESS_SYNC_MATRIX.md) / [`ADR.md`](ADR.md) / [`CODEBASE_INDEX.md`](CODEBASE_INDEX.md) 否则 G1/G3 会拦截）；
   - 已知并发测试注意：`pick::self_heal::tests::detector_giant_box_exempts_office_semantic_adapter` 在 555 个测试高并发跑全量时偶发与共享全局状态 `"wps.exe"` 竞态失败一次，单独重跑及再次全量跑均可通过（`0.00s`），不要误判为自己改动引入。
4. **运行态日志查看**：
   - ATP 主栏运行日志：`%LOCALAPPDATA%\AnythingToPrompt\logs\bar.log`（可重点查看 `[AG-CATALOG-DIAG]`、`[AG-WATCH]`、`[WEBVIEW-DIAG]`）；
   - Sidecar 独立日志也位于同目录下。
