# Codex 集成边界（实测结论）

- 版本：`0.12.9`（本地构建 `e205b47`）
- 日期：2026-12-01
- 性质：**能力边界说明 + 实测证据**，不是缺陷修补方案
- 适用对象：接手 ATP ↔ Codex 同步工作的开发者

这份文档记录一件事：**Codex 桌面端允许外部程序做到什么、不允许做什么**，以及每条结论是在哪个实验里得出的。

---

## 一、Codex 的数据分五处存放，各有不同的权威性

以 `~/.codex` 为根：

| 数据 | 存放位置 | 谁说了算 |
|---|---|---|
| 工作区（项目） | `state_5.sqlite` → `projects` + `project_roots` | **SQLite 是权威** |
| 工作区镜像 | `.codex-global-state.json` → `local-projects`、`project-order`、`*-workspace-roots` | 镜像，会残留已删项 |
| 对话归属哪个工作区 | `.codex-global-state.json` → `thread-project-assignments`、`projectless-thread-ids` | **JSON 是权威**（实测 Codex 认这里） |
| 对话列表与标题 | `state_5.sqlite` → `threads` + `session_index.jsonl` | SQLite |
| 对话内容 | `sessions/YYYY/MM/DD/rollout-*.jsonl` + `thread_history_1.sqlite` | 文件 |
| 每线程模型/强度/权限 | `state_5.sqlite` → `threads.model` / `reasoning_effort` / `approval_mode` | **Codex 进程内存是权威** |
| 全局默认 | `config.toml`（`model`、`model_reasoning_effort`、`approval_policy`） | 文件，创建新会话时读取 |
| 单写者互斥 | `thread-writer-locks/<threadId>.lock` | 文件锁 |

最容易踩错的一对：**工作区以 SQLite 为准，而对话归属以 JSON 为准。** 实测现状可以证明两者不一致——同一时刻：

```
state_5.sqlite → projects       : 1 个（Codex）
.codex-global-state.json → local-projects : 4 个（DSH-ZegelUI / DeepTutor / Desktop / Codex）
```

Codex 侧边栏只显示 `Codex` 一个，说明它读的是 SQLite。

---

## 二、实测的同步能力矩阵

### 能真正做到

| 能力 | 机制 | 证据 |
|---|---|---|
| Codex → ATP：工作区/对话/内容 | 读 SQLite + rollout | ATP 能显示 Codex 的对话与回复，实际使用中一直成立 |
| Codex → ATP：每线程模型/强度/权限 | 读 `threads` 表，文件监听触发重读 | 在 Codex 改等级后 ATP 自动跟随（业主实测通过） |
| ATP → Codex：对话归属工作区 | 写 JSON `thread-project-assignments` | 业主截图：线程从"最近"移入"项目 / Codex" |
| ATP → Codex：新对话 | 通过 app-server 建线程（Codex 自己写入） | 新线程出现在 `threads` 表中 |
| ATP → Codex：消息送达 | app-server 直写，或 `codex queue` | rollout 与 `thread_history_1.thread_items` 均可检出消息文本 |
| ATP → Codex：全局默认 | 写 `config.toml` | 文件内容确认被改写，仅对之后新建的会话生效 |

### 做不到（已逐一证伪）

| 诉求 | 为什么做不到 | 实验 |
|---|---|---|
| 让 Codex 界面实时反映外部写入的设置 | 每线程设置缓存在 Codex 进程内存，不监听数据库变更 | 改库后切换会话再切回，值不变；Codex 下次写入会覆盖 |
| 与 Codex 共用一个 app-server | **未开桥接**：桌面端独占 stdio；**已启用 `atp-codex-bridge`（ADR-018）**：可共享 | 默认 stdio 子进程外部无法接入；启用 `ADR-018` `CODEX_CLI_PATH` → `atp-codex-bridge.exe` 转为 `--listen ws://127.0.0.1:0 --ws-auth capability-token` 多客户端共享后，实测双客户端并发读写同线程无单写者锁报错 |
| 走 managed daemon 共享 writer | 拒绝在提权环境启动 | `codex app-server daemon start` 返回 `start the Windows daemon from a non-elevated terminal` |
| **直接写 SQLite 建工作区** | 缺少 project ↔ host 关联，Codex 启动即崩 | 见第三节 |

---

## 三、直接写 `projects` 表的实验：会导致 Codex 启动崩溃

这是最需要留档的一条，避免后来者重复尝试。

**操作**：备份数据库后，向 `state_5.sqlite` 插入

```
projects      : id=01a24000-0000-7000-8000-000000000001  name=ATP-DB-TEST  position=99
project_roots : project_id=同上  position=0  path=C:\Users\Zegel\Desktop\ATP-DB-TEST
```

**结果**：

1. 写入成功，`PRAGMA integrity_check` 返回 `ok`
2. 第一次重启 Codex → 主进程 JS 异常：

```
Error: Connection for host ID local not found
    at t2.getConnection(...)
    at efM.createAppHost(...)
    at ipcMainImpl.<anonymous>(...)
```

3. 再次重启可启动，但侧边栏**没有** `ATP-DB-TEST`——Codex 跳过了这个缺少 host 关联的项目
4. 删除测试行后一切恢复正常

**结论**：`projects` 表不是完整的登记处，Codex 还需要 project ↔ host 的关联数据（来源未确认，候选：`app-server-project-id-by-legacy-project-id-by-host`、`thread-project-membership-host-ids`、`project_idempotency_keys`）。

**因此：ATP 不应该直接写 Codex 的 `projects` 表。** 代价是每次启动多一次崩溃，收益为零。

---

## 四、由此得出的产品结论

1. **不要提供"在 ATP 新建 Codex 工作区"这个动作。** 它无法到达 Codex，却让用户以为已经建好。与其提示"建好了但看不见"，不如根本不提供入口，或明确标注"仅 ATP 内部使用，不会出现在 Codex"。

2. **不要宣称"设置已同步到 Codex"。** 已有会话的模型/强度/权限改不动，应在 ATP 中对该会话禁用这些选择项，并说明只能在 Codex 客户端修改。

3. **消息不等于界面。** 消息能可靠送达（`codex queue` 入队不丢），回复也能回到 ATP，但 Codex 界面不会实时刷新。这是它的设计，不是故障，用户需要提前知道。

4. **读方向是完整可用的。** Codex → ATP 的所有条目都能实时同步，这部分值得作为卖点，不需要向用户解释任何限制。

---

## 五、历史缺陷闭环状态

原「幽灵工作区」缺陷（[`archive/bug-reports/BUG_REPORT_v0.12.9_codex_workspace_phantom.md`](archive/bug-reports/BUG_REPORT_v0.12.9_codex_workspace_phantom.md)）：ATP 早期读取工作区时使用 `.codex-global-state.json` 镜像导致 Codex 已删除工作区残留显示。**该缺陷已在 `v0.12.9` 经 `ADR-005` 修复**（`apps/desktop/src-tauri/src/harness/catalog.rs::load_codex_sqlite_projects` 改为纯只读查询 `state_5.sqlite` 的 `projects` 表，并隐藏 Codex 的「+ 添加工作区」入口）。

---

## 六、留给开发者的开放问题

1. project ↔ host 关联到底存在哪里？如果找到，才可能安全地注册外部创建的工作区
2. Codex 是否存在官方用于"外部创建项目"的 app-server 方法？本次只验证了 `thread/*`、`config/*`、`thread/queue/add`
3. **补充（2026-12-07 · `ADR-018` 已验证）**：针对「共用一个 `app-server` / 避开单写者锁 / 实时审批与每线程设置双向同步」已找到无需改 Codex 源码、零焦点零 UIA 的正式协议方案——通过 `CODEX_CLI_PATH` 将 Codex 桌面端拉起的 `app-server` 经 `atp-codex-bridge.exe` 托管为带 Capability Token 的环回 WebSocket 服务；未启用桥接时仍受上表默认 stdio 边界约束。
