# 本次 Antigravity 攻关：本地落盘文件与代码改动逐项清单

> **工程根目录**：`D:\Agent-Studio\Antigravity-Workspace\Deepseek Bar\anything-to-prompt`
> **编码规范核验**：本轮新增与修改的所有文件均为 **UTF-8 无 BOM**（`BOM=False`），无 `.old.*` 残留文件。

## 1. 运行态与外部环境零触碰确认

在本地评审 Agent 介入前，以下运行态位置**均保持原状、未被修改**：

- **运行态主程序 / Sidecar 二进制未覆盖**：`C:\Users\Zegel\AppData\Local\AnythingToPrompt\bin\anything-to-prompt.exe`（大小 `29,609,984` 字节，`mtime = 2026-12-08T13:39:46.762680`，仍为本轮开发前的旧版二进制）。
- **Antigravity 官方安装目录未触碰**：`C:\Users\Zegel\AppData\Local\Programs\Antigravity\*` 仅做过只读探测。
- **用户配置与会话数据库未改写**：`C:\Users\Zegel\.gemini\antigravity\*`（`antigravity_state.pbtxt`、`annotations/*.pbtxt`、`conversation_summaries.db`）未做任何写入（所有协议写回探针均在 `%TEMP%` 独立临时目录启动并在结束后立即清理）。
- **Git 历史未提交**：未执行过 `git add` 或 `git commit`。
- **前端 UI 文件零改动**：`apps/desktop/ui/src/*` 本轮未做任何修改。

## 2. 本轮实际落盘与修改的文件总览（共 4 个新增文件 + 6 个修改的 Rust 文件）

> **重要提示（供本地评审 Agent 区分基线）**：当前仓库工作树此前已有 `ADR-018`（Codex 桥接）与前序 Agent `ADR-019` 基线留下的未提交改动（如 `codex_bridge.rs`、`bin/atp_codex_bridge.rs`、`SixColumnPanel.tsx`、`DesktopBarApp.tsx`、`harnessSyncPolicy.ts`、`setup-wizard/*`、`docs/ANTIGRAVITY_BIDIRECTIONAL_SYNC_HANDOFF.md` 等）。**下表列出的 10 个文件才是本轮会话触碰过的全部本地文件**。

| 类别 | 相对仓库路径 | 动作 | 大小 / 行数 | SHA-256 前 16 位 | 说明 |
| --- | --- | --- | --- | --- | --- |
| 新增源码 | `apps/desktop/src-tauri/src/harness/antigravity_bridge.rs` | **新建** | `64,130 B` / `1,651 行` | `9f919ba42f8a5e22` | Connect-RPC 单次/流式帧协议、动态模型目录、多模态图片上传、真中断与审批双向响应核心模块 |
| 修改源码 | `apps/desktop/src-tauri/src/harness/mod.rs` | **修改** | `69,174 B` / `1,783 行` | `3121153150eb0c7c` | 导出 `antigravity_bridge`，升级 `ACTIVE_SIDECAR_CANCELS` 绑定 `cid` 并触发 `cancel_conversation` |
| 修改源码 | `apps/desktop/src-tauri/src/harness/transcript.rs` | **修改** | `66,268 B` / `1,650 行` | `b52f13c0b53cf527` | `map_antigravity_model_placeholder` 优先查询动态模型占位符缓存 |
| 修改源码 | `apps/desktop/src-tauri/src/harness/local_options.rs` | **修改** | `52,655 B` / `1,308 行` | `3ab086cd4957f5f2` | 接入 Sidecar 实时模型目录探测与 `sync_conversation_settings` 协议同步 |
| 修改源码 | `apps/desktop/src-tauri/src/harness_sync.rs` | **修改** | `110,530 B` / `2,925 行` | `73e2acbf6b58b180` | 扩展 Sidecar 请求/响应结构、NDJSON 流式管道与 5 个新 Sidecar action |
| 修改源码 | `apps/desktop/src-tauri/src/harness/executors.rs` | **修改** | `145,120 B` / `3,701 行` | `6e3ca752a68f0167` | 升级桌面对话为 `stream_turn` 实时流接收、图片分流、审批等待器与旧版 Sidecar 回退 |
| 修改源码 | `apps/desktop/src-tauri/src/lib.rs` | **微调** | `229,459 B` / `5,733 行` | `6b537e89bdceb07b` | 仅 L1769、L1826 两处 `AntigravitySidecarRequest` 结构体字面量补 `..Default::default()` |
| 新增文档 | `docs/ANTIGRAVITY_DEEP_SYNC_REPORT.md` | **新建** | `21,357 B` / `167 行` | `b678d5548d00571f` | 第一阶段只读架构调研与协议可行性分析报告 |
| 新增文档 | `docs/ANTIGRAVITY_PROTOCOL_IMPLEMENTATION_REVIEW.md` | **新建** | `20,160 B` / `142 行` | — | 本次技术攻关架构设计、协议证据与盲审重点说明书 |
| 新增文档 | `docs/ANTIGRAVITY_LOCAL_FILES_MANIFEST.md` | **新建** | 本文件 | — | 本次本地落盘文件与逐函数改动审计清单 |

*(注：另因执行 `cargo test --lib` 编译验证，Cargo 标准构建缓存目录 `apps/desktop/src-tauri/target/debug/` 下生成了增量编译产物，未生成 `target/release` 或安装包产物。)*

## 3. 新增核心源码文件逐段索引：`apps/desktop/src-tauri/src/harness/antigravity_bridge.rs`

| 行号范围 | 符号名称 | 职责说明 |
| --- | --- | --- |
| `L10-L11` | `LS_SERVICE` / `CONV_SERVICE` | `exa.language_server_pb.LanguageServerService` 与 `product.v1.ConversationService` 常量 |
| `L15-L27` | `pub struct AntigravityInteractionMeta` | 记录待审批步骤的 `cascade_id`、`trajectory_id`、`step_index`、`interaction_kind`、命令文本与文件权限 URI/Scope |
| `L30-L46` | `pub struct AntigravitySidecarStreamFrame` | Sidecar -> Broker 命名管道传输的 NDJSON 流帧结构（`started` / `tool` / `replace` / `waiting_interaction` / `interaction_resolved` / `completed` / `error`） |
| `L48-L76` | `normalize_ls_base_url` / `ls_credentials_from_env` | 读取 Sidecar 注入环境变量并将 `localhost` 强制转为 `127.0.0.1` 消除 Windows IPv6 停顿 |
| `L78-L115` | `encode_connect_envelope` / `read_next_connect_frame` | Connect Streaming 5 字节大端帧头（`[flags:u8][len:u32_be]`，含 16MB 安全上限与 Trailer 标志位）编解码器 |
| `L117-L152` | `call_ls_unary_json` | 基于 `ureq 2.12` 的 Unary Connect-RPC JSON 调用封装（含 2s 连接超时与 CSRF Header） |
| `L154-L212` | `DynamicAntigravityCatalog` / `build_static_placeholder_maps` | 进程内 `OnceLock<RwLock<...>>` 双向模型缓存及 22 项已验证 `MODEL_PLACEHOLDER_M*` 静态保底种子 |
| `L214-L278` | `parse_display_label_to_canonical` / `clean_family_display_label` | 从显示名称（如 `"Gemini 5 Future (Extra High)"`、`"Gemini Pro Orchestrator (Neon)"`）动态推导规范模型族 ID 与思考等级 |
| `L280-L535` | `sidecar_fetch_model_catalog_data` / `ingest_antigravity_model_catalog_data` | 拉取并聚合 `GetAvailableModels` + `GetCascadeModelConfigData`，输出 `HarnessComposerOptions`（保证 `orchestrator` 系列 `efforts: []`）并刷新双向映射表 |
| `L537-L624` | `fetch_live_antigravity_options_via_sidecar` / `resolve_placeholder_dynamic` / `resolve_model_effort_to_placeholder` | 90 秒缓存的跨管道目录读取、防重入未知占位符动态解析，以及 `(model, effort) -> MODEL_PLACEHOLDER_M*` 反向求解 |
| `L626-L698` | `map_mode_to_permission_preset_enum` / `sidecar_sync_conversation_settings` | 调用 `JetboxWriteState` 同步全局选中模型占位符，并对已有桌面对话调用 `UpdateConversationAnnotations` 合并权限预设 |
| `L700-L725` | `sidecar_cancel_conversation` | 调用 `CancelCascadeInvocation` + `ForceStopCascadeTree` 真中断活跃对话推理 |
| `L727-L810` | `sidecar_respond_interaction` | 按 `interaction_kind` 分发 `AcknowledgeCascadeCodeEdit` 或 `HandleCascadeUserInteraction` |
| `L812-L906` | `detect_image_mime` / `is_image_attachment` / `build_antigravity_sidecar_prompt` / `upload_media_attachments_in_sidecar` | 分离图片与普通文件胶囊（无 24K 截断），读取图片（<=20MB）经 Base64 调用 `SaveMediaAsArtifact` 生成原生 `media` 数组 |
| `L908-L1111` | `extract_planner_response_text` / `summarize_antigravity_tool_step` / `extract_waiting_interaction_from_step` | 从 `CortexStep` 提取回复正文、运行中工具摘要及五类 `CORTEX_STEP_STATUS_WAITING` 审批请求 |
| `L1113-L1540` | `pub fn sidecar_stream_turn` | Sidecar 流式回合主状态机：建会话 -> 传图片 -> 预订阅 `StreamAgentStateUpdates` -> 发 `SendUserCascadeMessage` -> 推实时文本/审批/完成帧（含 `GetConversation` 与 `transcript.jsonl` 兜底） |
| `L1542-L1651` | `mod tests` | 3 组核心单测：5 字节多帧+Trailer 编解码、动态模型目录聚合与新占位符 `M999` 双向映射、终端命令与文件授权 `WAITING` 步骤提取 |

## 4. 本轮修改的 6 个已有 Rust 文件逐处改动明细

### 4.1 `apps/desktop/src-tauri/src/harness/mod.rs`
- **`L1` & `L10`**：新增 `pub mod antigravity_bridge;` 与 `pub use antigravity_bridge::*;`，将桥接能力接入 `harness` 命名空间。
- **`L283-L295`**：定义 `type SidecarCancelEntry = (Arc<AtomicBool>, Arc<Mutex<Option<String>>>);`，将 `ACTIVE_SIDECAR_CANCELS` 从单纯存储 `Arc<AtomicBool>` 升级为同时持有可动态绑定的目标 `conversation_id`。
- **`L364-L413`**：
  - `register_sidecar_cancel(turn_id, initial_cid)` 支持传入初始会话 ID；
  - 新增 `pub(crate) fn bind_sidecar_cancel_conversation(turn_id, conversation_id)`，供新建桌面对话在收到首帧 `"started"` 时即时回填真实会话 UUID；
  - `kill_turn_pid_in_medium(turn_id)` 在置位 `AtomicBool` 后，若槽位中存在 `conversation_id`，立即通过 `call_antigravity_sidecar_fast` 发送 `{"action": "cancel_conversation", "conversationId": cid}` 真中断后端推理。

### 4.2 `apps/desktop/src-tauri/src/harness/transcript.rs`
- **`L603-L608`（`map_antigravity_model_placeholder`）**：在进入原有静态 `match` 表前，对所有 `MODEL_PLACEHOLDER_*` 前缀优先查询 `super::antigravity_bridge::resolve_placeholder_dynamic(&upper)`，实现新上线模型占位符的自动解析，静态表保留为离线兜底。

### 4.3 `apps/desktop/src-tauri/src/harness/local_options.rs`
- **`L923-L947`（`sync_antigravity_prefs`）**：在写完 `antigravity-cli/settings.json` 后，若 `AppConfig::load_or_create().antigravity_bridge_enabled == true`，额外通过 `call_antigravity_sidecar_fast` 发送 `"sync_conversation_settings"` 同步模型、思考等级与权限预设。
- **`L966-L970`（`load_antigravity_options_local`）**：在 `antigravity_bridge_enabled == true` 时优先调用 `fetch_live_antigravity_options_via_sidecar()`（90s 内存缓存命中 0ms），若 Sidecar 离线则无感回退至既有 `agy acp` 探测与内置静态模型表。

### 4.4 `apps/desktop/src-tauri/src/harness_sync.rs`
- **`L41-L82`**：
  - `AntigravitySidecarRequest` 派生 `Default` 并新增向后兼容的 `#[serde(default)]` 可选字段：`effort`、`permission_mode`、`plan_mode`、`attachments`、`interaction_meta`、`allow`；
  - `AntigravitySidecarResponse` 新增可选字段 `data: Option<serde_json::Value>`。
- **`L1094-L1101`**：`query_antigravity_conversation_running` 的请求构造改用 `..Default::default()`。
- **`L1799-L1826`（`pub(crate) fn call_conversation_service_create`）**：提升为 `pub(crate)` 供 `antigravity_bridge.rs` 复用，并内置悬空 `projectId` 自愈重试（带具体 `project_id` 创建失败时自动剥离 `project_id` 重试一次）。
- **`L2010-L2091`（`execute_agentapi_request`）**：新增 4 个单次 RPC action 分支：
  - `"get_model_catalog"` -> `sidecar_fetch_model_catalog_data`
  - `"sync_conversation_settings"` -> `sidecar_sync_conversation_settings`
  - `"cancel_conversation"` -> `sidecar_cancel_conversation`
  - `"respond_interaction"` -> `sidecar_respond_interaction`
- **`L2374-L2405`（`run_antigravity_sidecar_cli` 管道工作线程）**：当 `req.action == "stream_turn"` 时，调用 `sidecar_stream_turn` 逐帧将 `AntigravitySidecarStreamFrame` 序列化为 NDJSON 行写入双工管道并实时 `flush`；其余 action 保持原有单行响应逻辑不变。
- **`L2457-L2547`**：
  - 新增 `pub fn call_antigravity_sidecar_fast`（无 `sleep` 重试的单次快速管道调用）；
  - 新增 `pub fn stream_antigravity_sidecar`（双工 NDJSON 逐帧读取客户端；若首帧检测到内存中旧版 Sidecar 返回 `"不支持的 sidecar action"`，返回 `LEGACY_SIDECAR:...` 错误码触发平滑降级）。

### 4.5 `apps/desktop/src-tauri/src/harness/executors.rs`
- **`L110-L297`（`fn process_antigravity_stream_frame`）**：新增流式帧消费函数，将 Sidecar 推来的 `started` / `tool` / `replace` / `waiting_interaction` / `interaction_resolved` / `completed` / `error` 帧映射为 ATP 标准 `HarnessStreamEvent`，并在 `waiting_interaction` 时注册 `register_approval_waiter` 与独立等待线程 `atp-ag-apr-waiter` 转发用户审批决策。
- **`L299-L515`（`try_run_antigravity_via_desktop_sidecar`）**：
  - 扩展签名接收 `effort`、`execution_mode`、`plan_mode`、`attachments`、`raw_prompt` 与 `legacy_full_prompt`；
  - 优先走 `stream_antigravity_sidecar`（图片走原生 `SaveMediaAsArtifact` 上传，桌面离线时静默后台拉起并轮询流式建连）；
  - 仅在检测到 `LEGACY_SIDECAR:` 时自动回退至原有 `send_message` / `new_conversation` + `transcript.jsonl` 轮询逻辑。
- **`L897-L915`（`run_antigravity_turn_in_medium`）**：增加 `AppConfig::load_or_create().antigravity_bridge_enabled` 开关判定，并将原始 `prompt` 与 `attachments` 传入 `try_run_antigravity_via_desktop_sidecar`。
- **`L2877`（`run_codex_ws_bridge_turn`）**：配合新签名将 `register_sidecar_cancel(turn_id)` 更新为 `register_sidecar_cancel(turn_id, None)`。

### 4.6 `apps/desktop/src-tauri/src/lib.rs`
- **`L1769-L1777` & `L1827-L1831`**：仅在 `harness_create_session` 与 `harness_dispose_session` 两处既有 `AntigravitySidecarRequest` 构造字面量末尾补充 `..Default::default()`，无任何逻辑更改。

## 5. 已执行的验证与供本地 Agent 评审使用的命令参考

### 5.1 已完成的编译与单测结果
- `harness::antigravity_bridge::tests`：**3 passed, 0 failed**（`0.00s`）
- `harness::*` 全模块单测：**43 passed, 0 failed**（`0.61s`）
- `harness_sync::*` 全模块单测：**12 passed, 0 failed**（`0.12s`）

### 5.2 本地评审 Agent 推荐审查命令
```powershell
# 1. 定向查看本轮修改的 6 个已有 Rust 文件的精确 Git Diff（排除工作区其他既有未提交文件干扰）
Set-Location "D:\Agent-Studio\Antigravity-Workspace\Deepseek Bar\anything-to-prompt"
git diff -- apps/desktop/src-tauri/src/harness/mod.rs `
            apps/desktop/src-tauri/src/harness/transcript.rs `
            apps/desktop/src-tauri/src/harness/local_options.rs `
            apps/desktop/src-tauri/src/harness_sync.rs `
            apps/desktop/src-tauri/src/harness/executors.rs `
            apps/desktop/src-tauri/src/lib.rs

# 2. 完整审阅新增的核心协议桥接模块
Get-Content -Encoding UTF8 apps/desktop/src-tauri/src/harness/antigravity_bridge.rs

# 3. 复跑 Antigravity 与 Harness 全量单元测试
Set-Location "D:\Agent-Studio\Antigravity-Workspace\Deepseek Bar\anything-to-prompt\apps\desktop\src-tauri"
cargo test --lib harness::
cargo test --lib harness_sync::
```
