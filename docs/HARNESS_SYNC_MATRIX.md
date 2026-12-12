# 四大 Harness 六列设置同步矩阵（权威规范）

> **单一真相源**：本表定义 **DeepSeek Harness (DSH)**、**Antigravity**、**Codex**、**Claude Code** 在 ATP 设置面板全部 **6 个配置列**（`Harness`、`工作区`、`对话`、`模型`、`模型等级`、`授权等级`）的真实同步能力与前端一致提示规则。
> **前端规则实现**：[`apps/desktop/ui/src/harnessSyncPolicy.ts`](../apps/desktop/ui/src/harnessSyncPolicy.ts)；**第 7 列「皮肤」**为 ATP 本地外观配置，不依赖 Harness。

---

## 1. 总览矩阵（4 家 Harness × 6 列）

> 角标语义（全面板统一样式）：
> - `双向`（`bidirectional`）：宿主与 ATP 之间任意修改可实时相互生效。
> - `新对话`（`new_only`）：已有宿主对话内部状态由客户端持有；切到 `+ 新建对话` 后在 ATP 的选择会真正用于新对话及全局默认。
> - `只读`（`host_to_atp`）：仅从宿主同步到 ATP；ATP 不越权改写宿主客户端内部内存状态（统一禁用不可生效按钮 + 列头紧凑 `只读` 徽标 + 底栏单行引导）。

| 列名 | DeepSeek Harness (DSH) | Antigravity | Codex | Claude Code |
| :--- | :--- | :--- | :--- | :--- |
| **1. Harness** | `双向` · 探测本地实例与存活端口；点击切换并持久化默认。 | `双向` · 探测 `agy` CLI、桌面端与 `.gemini`；实时监听变更。 | `双向` · 探测 `codex` CLI 与 `~/.codex`；实时监听变更。 | `双向` · 探测 `claude` CLI 与 `~/.claude`；实时读取配置。 |
| **2. 工作区** | `双向` · 读取 DSH 项目列表；「添加工作区」通过 RPC 创建并同步。 | `双向` · 读取 `~/.gemini/config/projects/*.json`；「添加工作区」注册项目并同步顺序。 | `只读` · 只读 `state_5.sqlite` `projects` 表；隐藏「添加工作区」，须在 Codex 客户端新建项目（`ADR-005`）。 | `双向` · 从 `~/.claude/projects` 发现与新增工作区目录。 |
| **3. 对话** | `双向` · `sessions.list` 与 `+ 新建对话` 延迟至首条消息发送时建会话；已建对话行悬停/选中提供 **`归档`**（`workspace/archiveSession`），未发送草稿仅支持 **`删除`**。 | `双向` · 读桌面/CLI 会话摘要库（含零步数空对话与 `0001-01-01` 条目）；`+ 新建对话` 在首条发送时建会话（不预生空对话），已有对话提供 **`归档`**（`UpdateConversation archived:true`），未发送草稿或空白对话（`step_count=0`）仅提供 **`删除`**（`DeleteConversation` / 丢弃草稿）。 | `双向` · 只读 `threads` 会话列表，切换归属写 `.codex-global-state.json`；已有对话提供 **`归档`**（`codex app-server thread/archive`），未发送草稿仅提供 **`删除`**。 | `双向` · 读取 `~/.claude/projects/*.jsonl` 会话列表；行操作提供 **`删除`**（删除本地 `.jsonl` 文件，或丢弃未发送草稿）。 |
| **4. 模型** | `双向` · 实时同步可用模型与当前会话选中模型。 | **Sidecar Connect-RPC 桥接在线**：`双向`（经 `JetboxWriteState` 与逐轮 `requestedModel` 实时写回桌面与当前对话）；<br>**未开桥接**：已有对话 `只读`（监听 `antigravity_state.pbtxt`）；<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json`）。 | **共享 WS 桥接在线（`ADR-018`）**：`双向`（`thread/settings/update` 直改内存线程）；<br>**未开桥接**：已有对话 `只读`（监听 `state_5.sqlite`）、`+ 新建对话` `新对话`（写 `~/.codex/config.toml`）。 | `双向` · 读取并原子写回 `~/.claude/settings.json`（`model` / `availableModels`）。 |
| **5. 模型等级** | `双向` · 与官方 `configOptions` 实时双向同步。 | **Sidecar Connect-RPC 桥接在线**：`双向`（动态映射 `MODEL_PLACEHOLDER_M*` 写回；不支持独立等级的模型如 Orchestrator 自动清空等级避免串联）；<br>**未开桥接**：已有对话 `只读`；<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json` `reasoningEffort`）。 | **共享 WS 桥接在线（`ADR-018`）**：`双向`（`thread/settings/update`）；<br>**未开桥接**：已有对话 `只读`（监听 `threads.reasoning_effort`）、`+ 新建对话` `新对话`（写 `~/.codex/config.toml` `model_reasoning_effort`）。 | `双向` · 读取并原子写回 `~/.claude/settings.json` `effortLevel`。 |
| **6. 授权等级** | `双向` · 实时同步 DSH 会话权限策略。 | **Sidecar Connect-RPC 桥接在线**：`双向`（通过 `UpdateConversationAnnotations` 合并写入 `permissionPreset`）；<br>**未开桥接**：已有对话 `只读`（监听 `annotations/<sid>.pbtxt`）；<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json` `approvalMode`）。 | **共享 WS 桥接在线（`ADR-018`）**：`双向`（`thread/settings/update`）；<br>**未开桥接**：已有对话 `只读`（监听 `threads.approval_mode` / `sandbox_policy`）、`+ 新建对话` `新对话`（写 `~/.codex/config.toml`）。 | `双向` · 读取并原子写回 `~/.claude/settings.json` `permissions.defaultMode`。 |

---

## 2. 一致性前端反馈规范（Antigravity 与 Codex 统一对齐）

为保持 7 列窄列排版整洁且反馈零歧义，四家 Harness 遵循同一套视觉规范，**禁止在窄列内堆叠多行虚线警告框**：

1. **列头单行胶囊徽标**：每个配置列标题右侧固定显示一枚超紧凑胶囊徽标（`双向` / `新对话` / `只读`），鼠标悬停查看完整中文说明（`title`）。
2. **已有桌面对话的动态解锁策略（尊重官方协议与桥接状态）**：
   - 当未连接对应桌面桥接时，**模型 / 模型等级 / 授权等级** 在已有对话上呈现 `只读` 徽标并禁用点击，避免发出无效修改；
   - 当 **Codex 共享 WS 桥接（`ADR-018`）** 在线时，已有会话的 **模型 / 模型等级 / 授权等级** 全部动态解锁为 `双向`（工作区按 `ADR-005` 仍保持 `只读`）；
   - 当 **Antigravity Sidecar Connect-RPC 桥接（`ADR-019`）** 在线（`antigravityBridgeActive == true`）时，已有对话解锁全 6 列 **`双向`**（工作区/对话、`JetboxWriteState` 模型与等级、`UpdateConversationAnnotations` 授权等级，以及流式发送、审批镜像与真中断）；离线/未开桥接时保持 `只读`（桌面 → ATP 实时监听 `antigravity_state.pbtxt` 与 `annotations/<sid>.pbtxt`）；
   - 切到「`+ 新建对话`」时，上述 3 列统一呈现 `新对话` 徽标并开放点选。
3. **底栏单行状态提示**：横向 7 列底栏与竖版一级栏底栏展示简明单行状态（如 `已有 Antigravity 桌面对话：桌面→ATP 实时单向同步；切到「+ 新建对话」可配置默认`）。
