# Antigravity 协议级深度同步：技术攻关与实现评审说明书

> **文档定位**：供本地评审 Agent 对本轮 Antigravity Desktop（`v2.38.0` / `language_server.exe hub-2.38.0`）协议级深度同步实现进行架构盲审、代码走查与实机热更新前把关。
> **当前工程状态**：
> - Rust 源码与单元测试已在工作区落盘并通过编译及模块单测（`harness::` **43/43** 通过、`harness_sync::` **12/12** 通过，其中新增 `antigravity_bridge::tests` **3/3** 通过）。
> - **未执行 `git commit`**。
> - **未触碰或覆盖运行态 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`**（时间戳保持 `2026-12-08T13:39:46` 原状，正在运行的悬浮条与 Antigravity 桌面端完全未受影响）。
> - **未提前修改前端 `apps/desktop/ui/src/harnessSyncPolicy.ts` 的「只读」徽章**（严格遵循「先非 mock 实机验证，后诚实解锁 UI 徽章」原则）。

## 1. 攻关背景与所解决的四大核心缺口

在第一阶段只读调研（见 `docs/ANTIGRAVITY_DEEP_SYNC_REPORT.md`）以及前序 `ADR-019` 基础合入（见 `docs/ANTIGRAVITY_BIDIRECTIONAL_SYNC_HANDOFF.md`）之后，Antigravity 通道仍存在与 Codex（`ADR-018` WebSocket 共享桥接）差距明显的 **4 个深水区能力缺口**：

1. **已有桌面对话的模型 / 思考等级 / 授权预设反向写回缺位**：此前仅能单向解析 `~/.gemini/antigravity/antigravity_state.pbtxt` 与 `annotations/<sid>.pbtxt`（`AGY -> ATP`），ATP 侧缺少通过协议反向驱动 `language_server` 状态与每轮指定模型的通路。
2. **后台发送停留在文件轮询、无原生图片多模态、无真中断**：
   - 旧路径通过 `agentapi send-message` CLI 子进程投递后，每 `250ms` 轮询磁盘 `transcript.jsonl`；
   - 图片胶囊被退化拼接为 `[附加图片: path]` 纯文本，Antigravity 视觉模型无法收到原生多模态 `media` 载荷；
   - 超过 `24,000` 字符的长 Prompt 受命令行长度上限限制被截断落临时文件；
   - 点击悬浮条「停止」仅将本地 Rust `AtomicBool` 置 `true` 退出轮询循环，Antigravity 后台仍在继续消耗 Token 推理。
3. **审批 / 授权确认弹窗无法双向镜像**：当 Antigravity 执行终端命令（`RUN_COMMAND`）、访问工作区外文件（`filePermissionRequest`）、请求确认代码修改（`CODE_ACTION`）、调用 MCP 或浏览器动作而进入 `CORTEX_STEP_STATUS_WAITING` 时，悬浮条毫无感知，用户被迫切回桌面主窗口处理。
4. **模型目录与 `MODEL_PLACEHOLDER_M*` 依赖纯手工静态表**：每当 Antigravity 热更新模型（例如新增 `MODEL_PLACEHOLDER_M*` 编号或新模型族），静态硬编码表即失配。

## 2. 五条工程铁律合规性核查表（供本地 Agent 逐条审计）

| 铁律编号 | 约束要求 | 本次实现核查点 |
| --- | --- | --- |
| 红线 1 | **纯后台零打扰**：零抢焦点、零弹窗闪烁、零改剪贴板 | 新增模块零 Win32 焦点/输入/剪贴板 API 调用；桌面端离线唤醒仍复用既有 `launch_desktop_app_silently` |
| 红线 2 | **协议优先**：严禁 UIA 模拟点击与 `--remote-debugging-port` CDP 注入 | 100% 走官方 Sidecar 环境变量授权的 Connect-RPC（HTTP Loopback + CSRF Header），未引入任何 CDP / UIA hack |
| 红线 3 | **零篡改宿主文件**：严禁改写安装签名文件或外部直写 SQLite / `.pbtxt` | 未触碰 Antigravity 安装目录；状态同步一律经由 `JetboxWriteState` 与 `UpdateConversationAnnotations` 官方 RPC |
| 红线 4 | **实证优先、诚实 UI**：未在非 mock 桌面端实证前绝不虚标「双向」 | `harnessSyncPolicy.ts` 暂保持现有 `只读` 徽章未改，留待热更新 Sidecar 实测 Electron 主窗口联动后再按实情解锁 |
| 红线 5 | **优雅降级与开关可控**：兼容跨机器环境与 `ADR-019` 开关 | 全面受 `AppConfig.antigravity_bridge_enabled` 控制；且对内存中未重启的旧版 Sidecar 自动识别 `LEGACY_SIDECAR` 无损回退 |

## 3. 协议层逆向与沙箱实证发现（Ground-Truth Wire Facts）

### 3.1 已证伪并排除的技术路线

1. **`agy.exe acp --app-data-dir=antigravity`**：隔离沙箱实测证明，`agy acp` 会启动独立内存态后端进程，其 `session/set_model` / `session/set_mode` 不会同步给正在运行的 Antigravity Desktop `language_server.exe`，对已打开的桌面对话无效。
2. **`LanguageServerService/StreamCascadeReactiveUpdates`**：在 `hub-2.38.0` 中调用返回 `reactive state is deprecated`，已被官方废弃；现行实时流端点为 **`LanguageServerService/StreamAgentStateUpdates`**。
3. **`localhost` DNS 解析延迟陷阱**：Sidecar 注入的 `ANTIGRAVITY_LS_ADDRESS` 形如 `localhost:<port>`，在 Windows 双栈下偶发 `::1` TCP SYN 重试导致 `~2s` 延迟；代码中已统一通过 `normalize_ls_base_url` 归一化为 `http://127.0.0.1:<port>`。

### 3.2 已验证打通的 Connect-RPC 端点矩阵（`principal="sidecar", enforcement_enabled=true`）

所有请求均携带 `Connect-Protocol-Version: 1` 与 `x-antigravity-csrf-token: <ANTIGRAVITY_CSRF_TOKEN>`：

- **动态模型目录**：
  - `POST /exa.language_server_pb.LanguageServerService/GetAvailableModels`（Unary JSON `{}`）：返回 `response.models.<concrete_slug>.{displayName, supportsImages, supportsThinking}`。
  - `POST /exa.language_server_pb.LanguageServerService/GetCascadeModelConfigData`（Unary JSON `{}`）：返回 `clientModelConfigs[].{label, modelOrAlias.model ("MODEL_PLACEHOLDER_M*"), disabled, provider}`。
- **全局模型状态与会话注解写回**：
  - `POST /exa.language_server_pb.LanguageServerService/JetboxWriteState`：`{"appState": {"lastSelectedAgentModel": "MODEL_PLACEHOLDER_M*"}}`。
  - `POST /exa.language_server_pb.LanguageServerService/UpdateConversationAnnotations`：`{"cascadeId": cid, "annotations": {"permissionPreset": "PERMISSION_PRESET_*", "planExecute": bool}, "mergeAnnotations": true}`。
- **原生图片多模态上传与无截断级联发消息**：
  - `POST /exa.language_server_pb.LanguageServerService/SaveMediaAsArtifact`：`{"mimeType": "image/png", "inlineData": "<base64>"}` -> 返回 `{"uri": "file:///..."}`。
  - `POST /exa.language_server_pb.LanguageServerService/SendUserCascadeMessage`（与 `agentapi send-message --as-user` TCP 抓包字节级对齐）：
    - `cascadeId`: 目标会话 UUID；
    - `items`: `[{"text": "<完整无24K截断的Prompt>"}]`；
    - `media`: `[{"mimeType": "...", "inlineData": "<base64>", "uri": "file:///..."}]`；
    - `cascadeConfig.plannerConfig`: `{"conversational": {}, "requestedModel": {"model": "MODEL_PLACEHOLDER_M*"}}`。
- **实时 Connect 5 字节帧流式订阅**：
  - `POST /exa.language_server_pb.LanguageServerService/StreamAgentStateUpdates`（`Content-Type: application/connect+json`）：请求与响应均采用 Connect Streaming Envelope `[flags: u8][len: u32_be][json_bytes]`（`flags == 0x00` 为 JSON 数据帧，`flags & 0x02 != 0` 为 EndStream Trailer 帧）。
  - 推送结构包含 `update.{conversationId, trajectoryId, status, fullyIdle, mainTrajectoryUpdate.stepsUpdate.{indices, steps}}`；经扫描 `language_server.exe` 内嵌 Go `protobuf` descriptor 确认，回复文本位于 `step.plannerResponse.modifiedResponse`（兼容回退 `response` / `text` / `content`），待确认命令位于 `step.runCommand.proposedCommandLine`，文件授权位于 `step.filePermissionRequest.{absolutePathUri, scope}`。
- **真中断与审批交互响应**：
  - 中断：`CancelCascadeInvocation({"cascadeId": cid})` + `ForceStopCascadeTree({"cascadeId": cid})`。
  - 审批：`HandleCascadeUserInteraction({"cascadeId": cid, "interaction": {"trajectoryId", "stepIndex", "runCommand" | "filePermission" | "mcp" | "browserAction"}})`；代码修改确认为 `AcknowledgeCascadeCodeEdit({"cascadeId": cid, "accept": bool})`。

## 4. 四大核心能力的架构与状态机设计详解

### 4.1 架构拓扑：为什么必须在 Sidecar 进程内发起 Connect-RPC

Antigravity 的 `ANTIGRAVITY_LS_ADDRESS`（随机动态端口）与 `ANTIGRAVITY_CSRF_TOKEN`（按 Sidecar 实例签发、进程退出即吊销的作用域令牌）**仅存在于由 `language_server.exe` 拉起的 `anything-to-prompt.exe --antigravity-sidecar` 子进程环境变量中**，主悬浮条进程与 Medium Broker 进程本身并不直接持有该动态令牌。

因此，本轮架构保持了单命名管道边界 `\\.\pipe\atp-antigravity-sidecar-v1`：
- **ATP 主进程 / Broker（客户端）** <-> **双工命名管道（单次 JSON RPC 或多帧 NDJSON 流）** <-> **`--antigravity-sidecar`（服务端，直接与 `127.0.0.1:<LS_PORT>` 建立 Connect-RPC Unary / Streaming 连接）**。
- 命名管道服务端在 `harness_sync.rs` 中原本就是每接受一个连接派生独立工作线程（`atp-ag-sidecar-req`）并立刻重建下一个监听实例（最多 8 并发实例），因此一条长生命周期的 `"stream_turn"` 流式连接**不会阻塞**并发到来的 `"cancel_conversation"`、`"respond_interaction"` 或 `"ping"` 请求。

### 4.2 突破一：纯后台多模态流式收发状态机（`sidecar_stream_turn`）

位于 `antigravity_bridge.rs` 的 `sidecar_stream_turn` 按严格时序执行以下 6 步，彻底消除了快模型漏帧与历史轮次串台问题：

1. **会话解析与悬空 `projectId` 自愈**：若 `conversation_id` 为空或 `__new__`，调用 `harness_sync::call_conversation_service_create` 先建空会话拿 `cid`（本次顺带将悬空 `projectId` 失败自动回退无 `projectId` 重试收拢进了 `call_conversation_service_create` 内部，新老路径统一受益），随即向管道推送首帧 `{"kind": "started", "conversationId": cid}`。
2. **多模态附件分流（`build_antigravity_sidecar_prompt` + `upload_media_attachments_in_sidecar`）**：
   - 将 `TurnAttachment` 按图片（`kind == "image"` 或 `.png/.jpg/.jpeg/.webp/.gif/.bmp` 扩展名，上限 20MB）与普通文件/文件夹拆开；
   - 图片不再拼成 `[附加图片: ...]` 文本，而是读取字节 Base64 编码后逐个调用 `SaveMediaAsArtifact` 拿到 `file:///...` URI，组装进 `SendUserCascadeMessage.media`；
   - 非图片文件/目录引用仍拼入文本 `items[0].text`，且因为直接走 HTTP JSON Body 而不再经过 CLI 命令行参数，**彻底解除了 24,000 字符截断限制**。
3. **先订阅流、后发消息（Zero-Race Pre-Subscription）**：
   - 在调用 `SendUserCascadeMessage` **之前**，独立后台线程 `atp-ag-connect-stream` 先建立 `StreamAgentStateUpdates` 长连接（`ureq::AgentBuilder::new().timeout_connect(3s).build()`，不设全局读超时以免长思考断流）；
   - 等待最多 `800ms` 确认 HTTP 200 订阅握手成功，并用 `35ms` 窗口排空订阅建立瞬间可能推送的历史快照帧，记录 `min_turn_step_idx`（历史最大 step index + 1），同时记录磁盘 `transcript.jsonl` 的 `baseline_reply_count` 作为双保险基线。
4. **按轮模型占位符解析与设置预同步**：将 `(req.model, req.effort)` 解析为精确 `MODEL_PLACEHOLDER_M*`，若本轮显式指定了模型/思考等级/权限，先顺带调用 `sidecar_sync_conversation_settings`。
5. **触发 `SendUserCascadeMessage`**：携带 `cascadeId`、`items`、`media` 及 `cascadeConfig.plannerConfig.requestedModel`。
6. **消费 5 字节 Connect 帧并驱动状态演进**：
   - 一旦观察到新 `USER_INPUT` 步骤，将 `min_turn_step_idx` 精确锚定到该 `step_idx` 并清理更早缓存；
   - 对 `PLANNER_RESPONSE` 提取文本存入有序 `BTreeMap<u32, String>`，每次最新步骤文本变化即推送 `{"kind": "replace", "text": ...}`；
   - 对处于 `RUNNING` 的工具步骤推送简洁中文摘要 `{"kind": "tool", "toolName": ...}`；
   - 当 `saw_activity == true`、当前无挂起 `WAITING` 审批步骤、且收到 `fullyIdle == true` 或 `CASCADE_RUN_STATUS_IDLE / CANCELED`（或超时轮询 `GetConversation` 确认 `running == Some(false)`）时结束循环；
   - 若流中未提取到回复文本（防御未来字段变动），退回检查 `transcript.jsonl` 新增快照，最后发出 `{"kind": "completed", ...}`。

### 4.3 突破二：真正的中途取消（True Mid-Turn Cancel）

1. `harness/mod.rs` 将 `ACTIVE_SIDECAR_CANCELS` 升级为 `HashMap<String, (Arc<AtomicBool>, Arc<Mutex<Option<String>>>)>`。
2. 已有会话在启动回合时直接写入初始 `cid`；新建会话（`__new__`）在 `executors.rs` 收到 Sidecar 首帧 `"started"` 的瞬间调用 `bind_sidecar_cancel_conversation(turn_id, cid)` 绑定真实 `cid`。
3. 用户在悬浮条点击「停止」触发 `kill_turn_pid_in_medium(turn_id)` 时：除置位本地 `AtomicBool` 与释放挂起审批外，立即通过非阻塞 `call_antigravity_sidecar_fast` 发送 `{"action": "cancel_conversation", "conversationId": cid}`。
4. Sidecar 执行 `CancelCascadeInvocation` + `ForceStopCascadeTree`，实测 `<50ms` 内终止 Antigravity 后端活跃推理树。

### 4.4 突破三：审批 / 授权确认卡片双向镜像（无竞态对称消解）

1. **AGY -> ATP 弹出**：当流帧中任意 `step_idx >= min_turn_step_idx` 的步骤状态为 `CORTEX_STEP_STATUS_WAITING` 时，`extract_waiting_interaction_from_step` 识别五类场景（`file_permission`、`run_command`、`code_edit`、`mcp`、`browser_action`），生成与 Codex 同构的 `HarnessApprovalRequest`（`approval_id = "ag-apr-{cid}-{step_idx}"`）和 `AntigravityInteractionMeta`，向管道发出 `waiting_interaction`。
2. **ATP -> AGY 审批写回**：`executors.rs` 的 `process_antigravity_stream_frame` 收到 `waiting_interaction` 后，调用 `register_approval_waiter(turn_id, &apr_id)` 向前端发出 `approval_request`（`DesktopBarApp.tsx` 原生弹出浮动审批卡，无需改一行前端代码），并派生轻量等待线程 `atp-ag-apr-waiter` 阻塞监听 `rx.recv_timeout(180s)`（**不阻塞主 NDJSON 流读取循环**）。用户在悬浮条点击允许/拒绝后，`atp-ag-apr-waiter` 立即调用 Sidecar `"respond_interaction"` -> `HandleCascadeUserInteraction` 或 `AcknowledgeCascadeCodeEdit`。
3. **AGY 桌面先点 -> ATP 自动收起（防双发设计）**：若用户在 Antigravity 桌面主窗口先点了同意或拒绝，`StreamAgentStateUpdates` 立即推来该 `step_idx` 状态脱离 `WAITING` 的更新 -> Sidecar 发出 `interaction_resolved` -> `executors.rs` 调用 `unregister_approval_waiter(&apr_id)`（销毁 `Sender`，令 `atp-ag-apr-waiter` 的 `rx.recv_timeout` 立即返回 `Err` 静默退出，**绝不二次补发 RPC**）并向前端推送 `approval_resolved` 自动收起悬浮条审批卡。

### 4.5 突破四：动态模型目录与 `MODEL_PLACEHOLDER_M*` 双向映射

1. `DynamicAntigravityCatalog`（进程内 `OnceLock<RwLock<...>>`）启动时先用已验证的 22 条静态映射做保底种子。
2. `load_antigravity_options_local` 在 `antigravity_bridge_enabled == true` 时优先调用 `fetch_live_antigravity_options_via_sidecar()`（90 秒内存缓存，命中时 `0ms`，不仅比拉起 `agy acp` 子进程快数百倍，而且拿到的是桌面端实时模型表）。
3. `ingest_antigravity_model_catalog_data` 将 `GetCascadeModelConfigData.clientModelConfigs` 的 `label` 与 `GetAvailableModels.response.models` 的 `displayName` 归一化对齐；即便遇到 `GetAvailableModels` 未列出的全新未来占位符（单测已覆盖 `MODEL_PLACEHOLDER_M999` -> `"Gemini 5 Future (Extra High)"`），也能通过 `parse_display_label_to_canonical` 自动拆出族名 `gemini-5-future` 与思考等级 `xhigh`，同时保证 `gemini-pro-orchestrator*` 严格输出 `efforts: []` 与 `default_effort: None`。
4. `transcript::map_antigravity_model_placeholder` 遇到未知 `MODEL_PLACEHOLDER_*` 时，通过 `AtomicBool` 防重入保护触发一次 `fetch_live_antigravity_options_via_sidecar()` 动态刷新。

## 5. 供本地评审 Agent 重点审查的关注点（Review Checklist）

请本地评审 Agent 重点核查以下 5 个工程细节：

1. **`resolve_placeholder_dynamic` 在单测 / 离线环境下的非阻塞性**（`antigravity_bridge.rs:557-578`）：
   - 当传入未知占位符（如单测中的假占位符）时，`REFRESHING` 原子锁仅尝试一次 `call_antigravity_sidecar_fast`（单次 `OpenOptions::open` 无 `sleep` 重试，Sidecar 不在线时 `<1ms` 返回 `SIDE_OFFLINE`）。请确认是否需要进一步加时间戳冷却（例如 15 秒内不重复尝试连接管道），以防高频读取未知占位符时反复打开管道。
2. **`StreamAgentStateUpdates` 多步骤 `PLANNER_RESPONSE` 拼接策略**（`antigravity_bridge.rs:1387-1404`）：
   - 当前按 `planner_texts: BTreeMap<u32, String>` 取最大 `step_idx` 的 `PLANNER_RESPONSE` 作为本轮最新回复文本（与既有 `inspect_antigravity_reply_snapshot` 取最后一个 `PLANNER_RESPONSE` 的口径完全一致：工具调用前的过渡说明会被工具执行完后的最终总结替换）。请核查是否符合 UI 气泡展示预期。
3. **`sidecar_sync_conversation_settings` 的实机持久性与 Electron UI 刷新边界**（`antigravity_bridge.rs:637-698`）：
   - 隔离沙箱（`--use_mocked_data`）下 `JetboxWriteState` 已验证能在内存 `JetboxSubscribeToState` 生效，但沙箱启用了 `jetbox-mock` 不落盘 `.pbtxt`，且 `UpdateConversationAnnotations` 在 mock 模式下为空桩。**必须在真实非 mock Antigravity Desktop 上实测**这两项调用是否立即刷新 `.pbtxt` 及 Electron 主窗口顶部模型/权限下拉框。
4. **长连接线程退出清理**（`antigravity_bridge.rs:1197-1255`）：
   - 当 `sidecar_stream_turn` 正常结束或客户端断开管道时，`stream_stop` 置 `true` 且 `frame_rx` 被销毁；下次服务端推送帧或连接关闭时 `atp-ag-connect-stream` 线程自动退出。可核查极端空闲场景（服务端长时间零帧推送）下残余读线程是否需要额外 socket shutdown 或是否由对话周期自然回收。
5. **工作区既有未提交改动的隔离**：
   - 当前仓库 Git 工作树中同时包含前序 `ADR-018`（Codex 桥接）与 `ADR-019` 基线的未提交改动，评审时请对照《本地落盘文件清单》（`docs/ANTIGRAVITY_LOCAL_FILES_MANIFEST.md`）精确聚焦本轮新增/修改的模块。

## 6. 评审通过后的实机热验证与收口步骤建议

若本地 Agent 评审通过（或微调后），建议按以下安全顺序完成最后 10% 的实机闭环：

1. **编译 Release 二进制**：在 `apps/desktop/src-tauri` 执行 `cargo build --release --bin anything-to-prompt`。
2. **零打扰热更新 Sidecar（无需在终端直接拉起主悬浮条，严防蓝光标与 Job Object 误杀）**：
   - 将 `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe` 原地重命名为 `anything-to-prompt.exe.old.swap`（Windows 允许对运行中进程的可执行文件改名，主悬浮条继续平稳运行无需退出）；
   - 将新编译的 `target\release\anything-to-prompt.exe` 复制到位；
   - **仅终止** `--antigravity-sidecar` 子进程（不要在命令行 `Start-Process` 主悬浮条！）；Antigravity 的 `language_server.exe`（`restart_policy: "always"`）会在 `~1s` 内自动用新二进制拉起 Sidecar 并注入新 CSRF Token。
3. **在真实非 mock Antigravity Desktop 上执行一次性临时会话探针**（测完调用 `delete_conversation` 清理临时会话并恢复原 `MODEL_PLACEHOLDER_M537`）：
   - 验证 `get_model_catalog`、`sync_conversation_settings`（观察 `antigravity_state.pbtxt` / `annotations/<cid>.pbtxt` 与桌面 UI 下拉框是否同步变化）、`stream_turn`（文本流式帧 + 1x1 PNG 图片 `SaveMediaAsArtifact` 上传）及 `cancel_conversation`。
4. **按实测结果诚实更新 `harnessSyncPolicy.ts` 与四份活文档**（`ADR.md`、`HARNESS_SYNC_MATRIX.md`、`CODEBASE_INDEX.md`、`FIX_HISTORY.md`），清理任何 `.old.*` 备份后跑通 `npm run gate`（7/7 全绿）。
