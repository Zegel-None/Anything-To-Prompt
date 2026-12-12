# Antigravity 深度协议级后台同步：实测诊断与技术方案（对标 ADR-018）

- **状态**：第一阶段实证调研完成（零源码改动，待拍板后进入实施）
- **实测基线环境**：Windows 11 · Antigravity Desktop `v2.38.0` · 内置 `language_server.exe` `v1.11.0`（`hub-2.38.0`）· `agy.exe` CLI · Anything-to-Prompt `v0.14.0`
- **对标标准**：`ADR-018`（Codex 桌面端本地共享协议桥接：纯后台零焦点、零 UIA 模拟点击、零剪贴板污染、协议层流式直连、双向审批卡镜像、诚实同步徽标、跨机安装/卸载全清理闭环）

---

## 一、本机 Antigravity 真实运行拓扑与协议正门实证

通过本机进程只读枚举、命名管道无损探测与 `%TEMP%` 独立隔离沙箱（`language_server.exe --standalone --use_mocked_data --subclient_type=hub`）实测，摸清了 Antigravity `2.38.0` 的真实架构边界：

1. **桌面端进程与鉴权演进（旧命令行抓取路线已失效）**：
   - `Antigravity.exe`（Electron 主进程）拉起子进程：`language_server.exe --standalone --override_ide_name antigravity --subclient_type hub --override_ide_version 2.38.0 --https_server_port 0 --app_data_dir antigravity --enable_sidecars --host_bridge_url=http://127.0.0.1:<port> --read_host_bridge_token_from_stdin`。
   - 与旧版不同，`2.38.0` **不再在 `language_server.exe` 命令行明文暴露 `--csrf_token`**。第三方社区插件（如 `obsidian-prism`）被迫靠篡改快捷方式开启 `--remote-debugging-port` 走 CDP 注入渲染层，直接违背铁律红线 #2/#3，坚决不采用。
2. **官方受支持的唯一零侵入协议正门：Plugin Sidecar 作用域令牌通道**：
   - 当插件在 `~/.gemini/config/plugins/anything-to-prompt-sync/sidecars/desktop-bridge/sidecar.json` 声明伴生进程，且在 `~/.gemini/config/config.json` 的 `sidecars["anything-to-prompt-sync/desktop-bridge"]` 中启用并绑定有效 `projectId` 时，`language_server.exe` 会原生托管启动 `anything-to-prompt.exe --antigravity-sidecar` 并自动注入环境变量：
     - `ANTIGRAVITY_LS_ADDRESS`：`localhost:<http_port>`（本地 Connect-RPC HTTP+JSON 监听地址）
     - `ANTIGRAVITY_CSRF_TOKEN`：绑定该 Sidecar 进程生命周期的作用域令牌（服务端 `csrf_interceptor.go:568` 标记 `principal="sidecar" enforcement_enabled=true`；**实测一旦 Sidecar 进程退出，令牌在毫秒级立即吊销返回 `HTTP 401`**）
     - `ANTIGRAVITY_AGENTAPI_EXE`：`...\Antigravity
esources\bin\language_server.exe`（免依赖外部 `PATH`）
     - `ANTIGRAVITY_APP_DATA_DIR` / `ANTIGRAVITY_LS_VERSION`（`hub-2.38.0`）
   - **本机实机管道无损验证**：向当前存活的 `\.\pipe\atp-antigravity-sidecar-v1` 发送只读 `ping` 与 `get_conversation_run_state("962b3855-3360-4ab8-877c-b1ce03d493c9")`，实测毫秒级返回 `{"ok":true,"conversationId":"962b3855-...","running":false}`。
3. **Desktop 与 `agy` CLI 的存储隔离事实**：
   - 桌面端使用 `--app_data_dir antigravity`（`~/.gemini/antigravity/`），而 `agy.exe acp` 默认使用 `--app_data_dir antigravity-cli`（`~/.gemini/antigravity-cli/`）。两者拥有独立的 `conversation_summaries.db` 与 `brain/<cid>`，因此已有桌面对话必须走 Sidecar Connect-RPC 通道，仅 CLI 会话或桌面未安装场景走 `agy acp`。

---

## 二、五大核心天花板逐项实测结果与可行性定论

| 核心天花板 | 实测可行性定论 | 关键实测证据（Connect-RPC / Wire 抓包） |
| :--- | :--- | :--- |
| **1. 已有对话「模型 / 推理强度 / 授权等级」双向同步** | **模型 + 推理强度：已证实双向可行**<br>**授权等级：受宿主内存隔离限制（保持诚实只读/新建可写）** | ① `GetCascadeModelConfigData` + `GetAvailableModels`（`HTTP 200`）动态返回全部模型与 `MODEL_PLACEHOLDER_M*` 映射；<br>② `JetboxWriteState({"appState":{"lastSelectedAgentModel":"MODEL_PLACEHOLDER_M534"}})` 返回 `HTTP 200` 并实时更新 `JetboxSubscribeToState` 流；<br>③ `SendUserCascadeMessage` 通过 `cascadeConfig.plannerConfig.requestedModel.model` 在已有对话按所选模型+推理档位权威执行；<br>④ `UpdateConversation` 仅暴露 `title`/`archived`；`UpdateConversationAnnotations` 在 Sidecar 令牌下不改写 `annotations/<cid>.pbtxt`，且 Electron 渲染层独立持有面板权限。 |
| **2. 纯后台流式发送、真取消打断与多模态截图/文件直传** | **100% 协议层彻底打通** | ① `SaveMediaAsArtifact`（`HTTP 200`）+ `SendUserCascadeMessage`（`items` + `media` + `requestedModel`，`HTTP 200`）原生注入 `CORTEX_STEP_TYPE_USER_INPUT` 与 `.user_uploaded/media` 图片，彻底解决旧版漏传 `--as-user` 变 `<SYSTEM_MESSAGE>`、丢图及 32K 命令行截断问题；<br>② `StreamAgentStateUpdates`（`application/connect+json` 5 字节包络帧，`HTTP 200`）实时流式推送增量步骤，淘汰 `250ms` `transcript.jsonl` 轮询（注：`StreamCascadeReactiveUpdates` 实测已废弃）；<br>③ `CancelCascadeInvocation({"cascadeId": cid})`（`HTTP 200`）实测 `<50ms` 将运行态打回 `CASCADE_RUN_STATUS_IDLE` + `fullyIdle: true`，根治旧版“只停轮询不停后台推理”的假取消。 |
| **3. 审批 / 确认 / 多选提问弹窗双向镜像与静默代点** | **协议面已打通（`HTTP 200`）**<br>*实施首步需真机抓 1 帧非 Mock `WAITING` 载荷做字段对齐* | ① `StreamAgentStateUpdates` 实时推送 `CORTEX_STEP_STATUS_WAITING` 步骤（含 `trajectoryId`、`stepIndex`）；<br>② `HandleCascadeUserInteraction`（`HTTP 200`）经 `protojson` 类型校验确认完整支持 `runCommand.confirm`、`filePermission.allow`、`mcp.confirm`、`browserAction.confirm`、`openBrowserUrl`，代码变更确认对应 `AcknowledgeCascadeCodeEdit`；<br>③ 桌面端先点击后流状态离开 `WAITING`，ATP 自动派发 `approval_resolved` 消隐卡片。 |
| **4. 对话 / 工作区生命周期与多端一致性** | **100% 可打通（定位到 3 处现存瓶颈）** | ① 定位到 **Sidecar `projectId` 悬空断连陷阱**：若 `config.json` 中绑定的 `projectId` 为空或项目被删，`sidecar_manager.go` 完全不启动 Sidecar；<br>② `UpdateConversation` 原生支持重命名（`annotations.title`）与归档（`annotations.archived`）；<br>③ `JetboxSubscribeToSummaries` + `ProjectUpdatesStream` + 空闲期 `250ms` 去抖可消除现存 `CATALOG_COOLDOWN = 8000ms` 的 8 秒列表延迟。 |
| **5. 跨机打包、显式开关（ADR-016）与安装/卸载清理闭环** | **100% 可闭环（发现 1 处严重卸载残留缺陷）** | ① 复用单文件 `anything-to-prompt.exe --antigravity-sidecar`，免独立 shim EXE、免写注册表；<br>② **发现现存缺陷**：`apps/setup-wizard/nsis/installer-hooks.nsi` 卸载时未清理 `~/.gemini/config/plugins/anything-to-prompt-sync` 与 `config.json` 中的 `sidecars` 条目，因 `restart_policy: "always"` 会导致卸载后 Antigravity 每 60 秒无限重启报错刷爆 `language_server.log`。 |

---

## 三、逐项深度实测细节与协议报文证据

### 3.1 天花板 1：模型 / 推理强度 / 授权等级同步解剖

1. **动态模型与占位符发现（消除硬编码漂移）**
   - 实测在 Sidecar 令牌下调用：
     - `POST /exa.language_server_pb.LanguageServerService/GetAvailableModels` → `HTTP 200`，返回 `response.models`（如 `claude-opus-5-5-high`、`gemini-4-neon-xhigh`，含 `displayName`、`supportsImages`、`supportsThinking`、`maxTokens`、`quotaInfo`）。
     - `POST /exa.language_server_pb.LanguageServerService/GetCascadeModelConfigData` → `HTTP 200`，返回 `clientModelConfigs[]`（含 `label`、`modelOrAlias.model: "MODEL_PLACEHOLDER_M*"`、`provider`、`supportedMimeTypes`）。
   - **收益**：`transcript.rs::map_antigravity_model_placeholder` 可优先查运行时动态缓存表，静态枚举仅作离线兜底，Antigravity 升级新模型代号时 ATP 零改码自适应。

2. **已有对话的模型与推理档位反向写回**
   - **全局选中模型响应式同步**：
     - 订阅：`POST /exa.language_server_pb.LanguageServerService/JetboxSubscribeToState`（`Content-Type: application/connect+json`），首帧即返回 `{"appState": {"lastSelectedAgentModel": "MODEL_PLACEHOLDER_M*", ...}, "userConfig": ...}`。
     - 写回：`POST /exa.language_server_pb.LanguageServerService/JetboxWriteState`，请求体 `{"appState": {"lastSelectedAgentModel": "MODEL_PLACEHOLDER_M534"}}`，实测返回 `HTTP 200` 且 `JetboxSubscribeToState` 立即广播新模型值。
   - **会话单轮权威模型绑定（TCP 原始帧抓包实证）**：
     - 在隔离沙箱对官方 `language_server.exe agentapi send-message --as-user --model=... <cid> "WireTcpHello"` 进行本地 TCP 抓包，捕获到 61 字节 Protobuf 载荷：
       `0a 24 <36B cascadeId> 12 0e 0a 0c "WireTcpHello" 2a 05 0a 03 08 fa 0b`
       其中字段 5（`0x2a` = `cascadeConfig`）→ 字段 1（`plannerConfig`）→ 字段 1（varint `0xfa 0x0b` = `1530` = `MODEL_PLACEHOLDER_M530`）。
     - 经 Connect-RPC JSON 实测验证，等价请求体为：
       ```json
       {
         "cascadeId": "<conversationId>",
         "items": [{ "text": "..." }],
         "cascadeConfig": {
           "plannerConfig": {
             "conversational": {},
             "requestedModel": { "model": "MODEL_PLACEHOLDER_M534" }
           }
         }
       }
       ```

3. **授权等级（`permission_preset`）的真实边界**
   - 经 `protojson` 字段反射校验：
     - `/product.v1.ConversationService/UpdateConversation` 的 `annotations` 仅接受 `title`（string）与 `archived`（bool）。
     - `/exa.language_server_pb.LanguageServerService/UpdateConversationAnnotations` 接受 `cascadeId`、`annotations.{title, archived, permissionPreset, planExecute, lastUserViewTime, starred}`、`mergeAnnotations`，虽返回 `HTTP 200`，但在 Sidecar 令牌下不落盘覆写 `annotations/<cid>.pbtxt`，且宿主 Electron 窗口的权限切换器由前端状态持有。
   - **设计决策（对齐 ADR-018 诚实反馈原则）**：
     - 当检测到 Antigravity Sidecar 在线（`antigravityBridgeActive === true`）时，已有桌面对话的 **「模型」「模型等级」两列解锁为 `双向`**；
     - **「授权等级」列在已有桌面对话上保持 `只读`**（通过 `antigravity_watch.rs` 220ms 实时监听 `annotations/<cid>.pbtxt` 桌面 → ATP 同步；切到 `+ 新建对话` 时为 `新对话` 可写），不走破坏红线的 CDP 注入，也不伪造“已修改宿主权限”的假回执。

---

### 3.2 天花板 2：纯后台流式发送、真取消与多模态直传

现有 `executors.rs::try_run_antigravity_via_desktop_sidecar` 存在 4 处架构级短板，本次协议升级可一次性全部根除：

1. **短板 A（消息身份错位）**：`harness_sync.rs:1888` 调用 `agentapi send-message --title=... -- <cid> <prompt>` 未加 `--as-user`，导致消息在 Antigravity 内变成 `<SYSTEM_MESSAGE>` 跨代理通知，且无法指定模型。
   - **升级**：主通道直接由 Sidecar 发起 Connect-RPC `SendUserCascadeMessage`（降级通道补齐 `agentapi send-message --as-user --model=<resolved>`），无命令行长度限制，彻底告别 `bound_cli_prompt_arg` 24,000 字符临时文件折中。
2. **短板 B（截图胶囊变纯文本路径）**：`executors.rs:508` 将图片拼成 `[附加图片: C:\...]`，模型无法直接看图。
   - **升级**：对 `TurnAttachment(kind == "image")`，Sidecar 读取图片字节后先调用 `POST /exa.language_server_pb.LanguageServerService/SaveMediaAsArtifact`（`{"mimeType": "image/png", "inlineData": "<base64>"}`），拿到返回的 `uri`，再填入 `SendUserCascadeMessage.media[]`（`mimeType` + `inlineData` + `uri`）；对文件/目录胶囊继续保留结构化路径上下文。实测 `StreamAgentStateUpdates` 确认模型收到原生 `.user_uploaded/media` 图像对象。
3. **短板 C（250ms 磁盘轮询 `transcript.jsonl`）**：延迟高、无工具步骤细粒度进度、文件截断易抖动。
   - **升级**：Sidecar 命名管道新增流式动作 `stream_turn`（保持单条双工管道连接逐行回推 NDJSON 事件），内部直连 `POST /exa.language_server_pb.LanguageServerService/StreamAgentStateUpdates`（`Content-Type: application/connect+json`，解析 `[1B flags][4B big-endian length][JSON]` 帧），实时解出：
     - `CORTEX_STEP_TYPE_PLANNER_RESPONSE` → 实时文本增量 / `replace` 与 `thinking` 状态；
     - 工具调用步骤 → 实时推送 `HarnessStreamEvent { kind: "tool", tool_name }`；
     - `status == "CASCADE_RUN_STATUS_IDLE" && fullyIdle == true` → 立即毫秒级触发 `completed`（无需像旧版那样靠 `changed.elapsed() >= 1200ms` 盲猜结束）。
4. **短板 D（假取消）**：现代码 `kill_turn_pid_in_medium` 仅把 `ACTIVE_SIDECAR_CANCELS` 原子布尔量置 `true`，后台推理丝毫未停。
   - **升级**：`ACTIVE_SIDECAR_CANCELS` 升级为记录 `(Arc<AtomicBool>, Option<String /* conversation_id */>)`；点击取消时同步调用 Sidecar `cancel_conversation` → `POST /exa.language_server_pb.LanguageServerService/CancelCascadeInvocation`（`{"cascadeId": cid}`，若含活跃子代理树则追加 `ForceStopCascadeTree`），实测 `<50ms` 干净中止后台生成并保留已有对话上下文。

---

### 3.3 天花板 3：悬浮审批卡双向镜像与静默代点

完全复用我们在 `ADR-018` 为 Codex 打磨成熟的 `HarnessApprovalRequest` + `harness_respond_approval` + `DesktopBarApp.tsx` 悬浮审批层：

1. **协议监听**：在 `StreamAgentStateUpdates`（以及后台活跃会话监控流）中检测任意步骤进入 `status == "CORTEX_STEP_STATUS_WAITING"`。
2. **审批卡片投递**：构造 `approval_id = format!("ag-apr-{cid}-{step_index}")`，注册 `register_approval_waiter`，向前端推送 `HarnessStreamEvent { kind: "approval_request", text: Some(json) }`（展示待执行终端命令、待访问文件路径、MCP 工具名或浏览器 URL）。
3. **ATP 静默放行/拒绝**：用户点击「允许 / 拒绝」→ Sidecar 调用 `POST /exa.language_server_pb.LanguageServerService/HandleCascadeUserInteraction`（已通过 `protojson` 实测确认字段）：
   - 终端命令审批：`interaction: { trajectoryId, stepIndex, runCommand: { confirm: allow, proposedCommandLine, submittedCommandLine } }`
   - 文件权限审批：`interaction: { trajectoryId, stepIndex, filePermission: { allow, scope, absolutePathUri } }`
   - MCP 工具审批：`interaction: { trajectoryId, stepIndex, mcp: { confirm: allow } }`
   - 浏览器操作审批：`interaction: { trajectoryId, stepIndex, browserAction: { confirm: allow } }`
   - 代码改动确认：调用 `AcknowledgeCascadeCodeEdit`。
4. **桌面抢先操作自动消隐**：流式监听到该 `stepIndex` 状态变为 `RUNNING` / `DONE` / `CANCELED` 时，立即注销 waiter 并发送 `HarnessStreamEvent { kind: "approval_resolved", text: Some(approval_id) }`，ATP 悬浮审批卡自动消失。
5. **二阶段首步真机核验点**：由于 `--use_mocked_data` 沙箱不会自发触发真实高危命令拦截，进入实施阶段的第一步先在一个非 Turbo 测试会话中触发一次真实命令审批，只读抓取 `StreamAgentStateUpdates` 吐出的 `WAITING` 步骤原始 JSON，确保字段 100% 精确对齐后再落代码。

---

### 3.4 天花板 4：对话 / 工作区生命周期与一致性修复

1. **根治 Sidecar `projectId` 悬空断连陷阱（高优先级稳定性修复）**：
   - 在 `harness_sync.rs::enable_antigravity_sidecar_in_config` 中：读取 `~/.gemini/config/projects/*.json` 校验当前 `config.json` 中配置的 `projectId` 是否仍然存在且非 sidecar 内部项目；若不存在或为空，自动回绑最新有效工作区 UUID，若本机尚无任何 Antigravity 工作区则调用 `register_antigravity_workspace` 注册默认工作区后写入 `projectId`。
2. **消除 8 秒会话列表同步延迟**：
   - `antigravity_watch.rs` 将 `CATALOG_COOLDOWN` 从固定 `8000ms` 降至空闲态 `400ms`（前端 `DesktopBarApp.tsx` 已有 IME 输入突发静默窗口保护，输入期间延迟合并刷新，非输入期间桌面新建/重命名/归档会话 `<500ms` 同步到 ATP）。
   - Sidecar 补充 `rename_conversation` 动作（调用 `ConversationService/UpdateConversation` 更新 `annotations.title`）。
3. **多会话 `running` 状态精准同步**：
   - Sidecar 新增 `list_running_conversations`（基于 `GetAllCascadeTrajectories` 过滤 `status == CASCADE_RUN_STATUS_RUNNING || notFullyIdle == true`），修复旧版 `find_newest_antigravity_transcript` 只盯单个最新 JSONL 文件导致并发会话运行态漏报/回落慢的问题。

---

### 3.5 天花板 5：跨机打包、显式开关与安装/卸载全清理闭环

1. **零硬编码跨机兼容**：
   - 桌面主程序寻址按「运行中进程路径 → `%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe` → App Paths / Uninstall 注册表」动态解析；
   - Sidecar 内部优先读取官方注入的 `ANTIGRAVITY_LS_ADDRESS`、`ANTIGRAVITY_CSRF_TOKEN`、`ANTIGRAVITY_AGENTAPI_EXE`；`.gemini` 目录统一走 `resolve_antigravity_gemini_dir()`（兼容 `$ANTIGRAVITY_HOME` / `$GEMINI_HOME`）。
2. **遵守 `ADR-016` 双模式红线与面板显式开关**：
   - 极简安装模式（`InstallMode::Minimal`）绝不触碰 `~/.gemini`；
   - 在 `lib.rs::app_settings_action` 与前端设置面板新增对称的 `antigravity_bridge_status` / `antigravity_bridge_enable` / `antigravity_bridge_disable` 操作（与 `codex_bridge_*` 完全一致），用户可随时一键启停并查看 Sidecar 实时在线状态（PID / LS 版本 / 连接状态）；
   - 故障无感降级：当 Sidecar 未启用或 Antigravity 桌面端未运行时，自动无感退回 `agy acp`（CLI 会话）与本地只读监听，零报错弹窗、绝不阻塞 Antigravity 启动。
3. **补齐安装向导与 NSIS 卸载清理闭环（修复日志刷屏隐患）**：
   - 在 `apps/setup-wizard/src-tauri/src/installer.rs` 卸载流程与 `apps/setup-wizard/nsis/installer-hooks.nsi`（`NSIS_HOOK_POSTUNINSTALL`）中补齐：
     1) 删除 `$PROFILE\.gemini\config\plugins\anything-to-prompt-sync`（及 Claude/Codex 对应 `anything-to-prompt-sync` 伴生目录）；
     2) 安全清理 `$PROFILE\.gemini\config\config.json` 中的 `sidecars["anything-to-prompt-sync/desktop-bridge"]` 条目（UTF-8 无 BOM 原子写回，绝不破坏用户其他插件与 `sidecars` 配置），彻底杜绝卸载后 `sidecar_manager.go` 每 60 秒重启失败刷日志。

---

## 四、待批准实施的精确文件改动清单

> 以下改动将在你拍板确认后执行，并严格通过 `npm run build`、`cargo test`、`npm run gate`（7/7 全绿）：

1. **`apps/desktop/src-tauri/src/harness_sync.rs`**：
   - 升级 `--antigravity-sidecar` 支持 Connect-RPC `LanguageServerService` 一元调用与 `application/connect+json` 5 字节帧流式读取（`StreamAgentStateUpdates`、`JetboxSubscribeToState`、`JetboxWriteState`、`SaveMediaAsArtifact`、`SendUserCascadeMessage`、`CancelCascadeInvocation`、`ForceStopCascadeTree`、`HandleCascadeUserInteraction`、`AcknowledgeCascadeCodeEdit`、`GetCascadeModelConfigData`、`GetAvailableModels`、`GetAllCascadeTrajectories`）；
   - 为 `agentapi send-message` 降级分支补齐 `--as-user` 与 `--model`；
   - 修复 `enable_antigravity_sidecar_in_config` 的 `projectId` 有效性校验与自动回绑。
2. **`apps/desktop/src-tauri/src/harness/executors.rs` & `mod.rs`**：
   - 重构 `try_run_antigravity_via_desktop_sidecar`：接入 `stream_turn` 实时协议流、原生图片 `media` 直传、真实 `CancelCascadeInvocation` 取消打断，以及 `CORTEX_STEP_STATUS_WAITING` ↔ `HarnessApprovalRequest` / `approval_resolved` 双向审批闭环。
3. **`apps/desktop/src-tauri/src/harness/local_options.rs` & `transcript.rs`**：
   - 接入 Sidecar 动态模型列表与 `MODEL_PLACEHOLDER_M*` 实时映射缓存；
   - `sync_antigravity_prefs` 在 Sidecar 在线时同步调用 `JetboxWriteState` 更新 `lastSelectedAgentModel`。
4. **`apps/desktop/src-tauri/src/antigravity_watch.rs`**：
   - 优化 `CATALOG_COOLDOWN` 空闲态去抖窗口，消除会话新建/归档/重命名 8 秒迟滞。
5. **`apps/desktop/src-tauri/src/lib.rs`、`apps/desktop/ui/src/harnessSyncPolicy.ts`、`apps/desktop/ui/src/DesktopBarApp.tsx`**：
   - 新增 `antigravity_bridge_status / enable / disable` 状态探测与开关；
   - `getColumnSyncPolicy` / `getHarnessFooterSyncHint` 增加 `antigravityBridgeActive`：Sidecar 在线时解锁已有对话「模型」「模型等级」为 `双向`，保持「授权等级」诚实 `只读`。
6. **`apps/setup-wizard/src-tauri/src/installer.rs` & `apps/setup-wizard/nsis/installer-hooks.nsi`**：
   - 补齐卸载时对 `anything-to-prompt-sync` 插件目录与 `~/.gemini/config/config.json` `sidecars` 条目的无损清理。
7. **活文档同步**：
   - `docs/ADR.md`（新增 `ADR-019`）、`docs/HARNESS_SYNC_MATRIX.md`、`docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`。
