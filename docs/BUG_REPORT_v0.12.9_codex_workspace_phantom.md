# BUG 报告：Codex 中已删除的工作区仍在 ATP 显示（v0.12.9）

- 版本：`0.12.9`（本地构建 `e205b47`）
- 平台：Windows 11
- 报告时间：2026-12-01
- 结论来源：直接读取 Codex 磁盘状态 + 代码走查，**未修改业务代码**

---

## 一、现象

在 Codex 客户端里删除了工作区，ATP 的工作区列表里它**依然存在**，没有任何"已删除"标记，也可以继续选中使用。

业主原文：「我明明已经删除了工作区，在 APP 还是看得见。」

## 二、决定性证据

同一时刻，两个来源的内容不一致：

```
state_5.sqlite  → projects 表        : 1 个
                                      01a23194-55df-...  Codex  C:\Users\Zegel\Desktop\项目部署\Codex

.codex-global-state.json → local-projects : 4 个
                                      10c4d217-...        DSH-ZegelUI
                                      atp-a783ced94f06c362 DeepTutor
                                      atp-b5475116a864a0db Desktop
                                      atp-fbd3aed21d7f9ef3 Codex
```

而 Codex 客户端侧边栏只显示 **`Codex`** 一个项目——说明 **Codex 渲染工作区用的是 SQLite 的 `projects` 表**，JSON 里的 `local-projects` 只是镜像，删除后不会同步清理。

## 三、根因

`load_codex_catalog`（`apps/desktop/src-tauri/src/harness/catalog.rs:420`）从 `.codex-global-state.json` 的 `local-projects` 构建工作区列表：

```rust
if let Some(proj_obj) = gs.get("local-projects").and_then(|v| v.as_object()) {
    // 按 project-order 排序后逐个生成 ExternalWorkspaceGroup
```

它从未读取 `state_5.sqlite` 的 `projects` 表。因此 Codex 删除项目时（只删 SQLite 行）ATP 完全感知不到。

同样的错误也解释了为什么 ATP 写 `local-projects` 无法让 Codex 出现新工作区——**ATP 写的地方，Codex 不读**。

## 四、修复方向

### 必须做（低风险，纯读取）

工作区列表改为以 `state_5.sqlite` 的 `projects` + `project_roots` 为准：

```sql
SELECT p.id, p.name, p.metadata, p.position,
       (SELECT path FROM project_roots r WHERE r.project_id = p.id ORDER BY r.position LIMIT 1)
FROM projects p ORDER BY p.position
```

JSON 的 `local-projects` 降级为兜底来源，仅当 `projects` 表不存在或为空时使用。

保留 JSON 用于**对话归属**（`thread-project-assignments`），因为实测 Codex 认这里，这条不能动。

### 不要做

**不要为了让 ATP 创建的工作区出现在 Codex 里而写 `projects` 表。** 已实测：会导致 Codex 启动崩溃 `Error: Connection for host ID local not found`，且恢复后该项目依然不显示。详见 [`CODEX_INTEGRATION_BOUNDARY.md`](CODEX_INTEGRATION_BOUNDARY.md) 第三节。

### 产品层面

`local-projects` 里 `atp-` 前缀的条目是 ATP 自己写进去的（Codex 从未采纳）。修复读取来源后，需要一并决定：

- 这些工作区在 ATP 里是否还应显示？若显示，应明确标注"仅 ATP 内可用，Codex 不识别"
- 或者干脆移除"在 ATP 新建 Codex 工作区"这个入口，避免制造用户无法完成的预期

## 五、验收标准

1. 在 Codex 客户端删除一个工作区后，ATP 刷新列表，该项**不再出现**
2. ATP 中其他 harness（Antigravity / Claude Code / DSH）的工作区列表行为不受影响
3. 读 `projects` 表失败时（表缺失、权限不足、数据库被锁）能回退到 JSON，不崩溃、不空列表
4. 对话归属行为保持不变：线程仍正确显示在对应工作区下
5. ATP 不对 Codex 的数据库执行任何写操作

## 六、关联文档

- 完整边界与实验记录：[`CODEX_INTEGRATION_BOUNDARY.md`](CODEX_INTEGRATION_BOUNDARY.md)
