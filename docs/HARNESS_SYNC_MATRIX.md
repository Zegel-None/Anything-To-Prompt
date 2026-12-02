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
| **4. 模型** | `双向` · 实时同步可用模型与当前会话选中模型。 | **已有对话**：`只读`（桌面→ATP：监听 `~/.gemini/antigravity/antigravity_state.pbtxt` `MODEL_PLACEHOLDER_M*` ~220ms 同步；服务端限制 `JetboxWriteState` 外部写回）。<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json` 与新建 `--model`）。 | **已有对话**：`只读`（桌面→ATP：监听 `state_5.sqlite` `threads.model` + rollout；Codex 客户端内存持有已打开会话）。<br>**`+ 新建对话`**：`新对话`（写 `~/.codex/config.toml` 默认模型，新开线程立即生效）。 | `双向` · 读取并原子写回 `~/.claude/settings.json`（`model` / `availableModels`）。 |
| **5. 模型等级** | `双向` · 与官方 `configOptions` 实时双向同步。 | **已有对话**：`只读`（随 `MODEL_PLACEHOLDER_M*` 实时→ATP）。<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json` `reasoningEffort`）。 | **已有对话**：`只读`（监听 `threads.reasoning_effort`；已打开会话内存持有）。<br>**`+ 新建对话`**：`新对话`（写 `~/.codex/config.toml` `model_reasoning_effort`）。 | `双向` · 读取并原子写回 `~/.claude/settings.json` `effortLevel`。 |
| **6. 授权等级** | `双向` · 实时同步 DSH 会话权限策略。 | **已有对话**：`只读`（监听 `annotations/<sid>.pbtxt` `permission_preset` 实时→ATP）。<br>**`+ 新建对话`**：`新对话`（写 `antigravity-cli/settings.json` `approvalMode`）。 | **已有对话**：`只读`（监听 `threads.approval_mode` / `sandbox_policy`）。<br>**`+ 新建对话`**：`新对话`（写 `~/.codex/config.toml` `approval_policy` / `sandbox_policy`）。 | `双向` · 读取并原子写回 `~/.claude/settings.json` `permissions.defaultMode`。 |

---

## 2. 一致性前端反馈规范（Antigravity 与 Codex 统一对齐）

为保持 7 列窄列排版整洁且反馈零歧义，四家 Harness 遵循同一套视觉规范，**禁止在窄列内堆叠多行虚线警告框**：

1. **列头单行胶囊徽标**：每个配置列标题右侧固定显示一枚超紧凑胶囊徽标（`双向` / `新对话` / `只读`），鼠标悬停查看完整中文说明（`title`）。
2. **已有桌面对话的统一锁定策略（Antigravity 与 Codex 一致）**：
   - 当 `selection.harness` 为 `antigravity` 或 `codex` 且选中已有对话（`selection.session !== "__new__"`）时，**模型 / 模型等级 / 授权等级** 3 列统一呈现 `只读` 徽标并禁用选项点击，明确告知：当前值由客户端内存持有（仅支持客户端 → ATP 实时同步）；若要在 ATP 侧指定参数，请切到「`+ 新建对话`」或在客户端窗口切换。
   - 一旦切到「`+ 新建对话`」，这 3 列同步切为 `新对话` 徽标并开放点选。
3. **底栏单行状态提示**：横向 7 列底栏与竖版一级栏底栏展示简明单行状态（如 `已有 Antigravity 桌面对话：桌面→ATP 实时单向同步；切到「+ 新建对话」可配置默认`）。
