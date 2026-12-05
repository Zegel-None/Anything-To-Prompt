# Harness 模块与内置清单说明 / Built-in Harness Manifests

> **现状说明（v0.12.10）**：旧版基于 `ui.js`（`renderComposer(ctx)`）与三级级联菜单、经 `packages/anything-to-prompt/lib/client.js` 注入 DOM 的架构**已退役**。现行 Gen-3 前端为 `apps/desktop/ui/src/` 下的 React 19 **7 列横向 / 2 级竖向**控制面板，`packages/anything-to-prompt/lib/client.js` 已精简为仅处理 `#atp_session=<sid>` 深链的 34 行脚本。

---

## 1. 当前代码中的实际职责

- **`harnesses/<id>/harness.json`**：存放 4 家内置 Harness（`dsh`、`antigravity`、`codex`、`claude_code`）及模板 `_template` 的声明清单。
- **编译期代码生成**：`apps/desktop/src-tauri/build.rs`（`discover_harnesses` / `generate_harness_artifacts`）仅扫描 `harnesses/<id>/harness.json`（跳过 `_` 开头目录，**不扫描也不支持任何 `ui.js`**），生成 `BUILTIN_HARNESS_MANIFESTS` 供 `apps/desktop/src-tauri/src/harness_registry.rs` 加载。
- **运行态真源**：目前 `harness_registry.rs` 仅在单元测试中被消费，生产运行态 0 调用；4 家内置 Harness 的实际运行期行为与展示元数据分别由以下模块驱动：
  - **Rust 后端**：`apps/desktop/src-tauri/src/harness/`（`mod.rs`、`catalog.rs`、`dsh_api.rs`、`executors.rs`、`local_options.rs`、`transcript.rs`、`focus.rs`）
  - **React 前端**：`apps/desktop/ui/src/commandMatrix.ts`、`brandThemes.ts`、`harnessSyncPolicy.ts` 与 `components/SixColumnPanel.tsx`

> 关于 `harnesses/` + `harness_registry.rs` 未来是重构为单一事实源（SSOT）还是整体退役，见 [`docs/ROADMAP_NEXT.md`](../docs/ROADMAP_NEXT.md)（决策 `D-02`）。

---

## 2. 如需扩展或调整内置 Harness

1. 后端同步、目录读取、选项探测与执行逻辑需在 `apps/desktop/src-tauri/src/harness/` 中接入，并同步更新 `docs/HARNESS_SYNC_MATRIX.md`。
2. 前端矩阵定义、皮肤主题与 6 列同步策略需在 `apps/desktop/ui/src/{commandMatrix.ts,brandThemes.ts,harnessSyncPolicy.ts}` 中同步注册，执行 `npm run build` 更新 `apps/desktop/src/bar-ui.html`。
3. 交付前在仓库根目录运行 `npm run gate` 确认全部门禁通过。

---

## English Summary

The legacy `ui.js` (`renderComposer(ctx)`) / 3-level cascading menu / `client.js` DOM-injection architecture is **deprecated**. Anything-to-Prompt Gen-3 renders its **7-column horizontal / 2-level vertical** control panel in React (`apps/desktop/ui/src/`), while `packages/anything-to-prompt/lib/client.js` only handles `#atp_session=<sid>` deep links.

- `apps/desktop/src-tauri/build.rs` scans `harnesses/<id>/harness.json` only (no `ui.js` is read or supported) to generate `BUILTIN_HARNESS_MANIFESTS` for `src/harness_registry.rs` (currently unit-tested only, 0 production callers).
- Live runtime behavior and metadata for the 4 built-in Harnesses (`dsh`, `antigravity`, `codex`, `claude_code`) live in `apps/desktop/src-tauri/src/harness/` and `apps/desktop/ui/src/{commandMatrix.ts,brandThemes.ts,harnessSyncPolicy.ts}`.
- Consolidation vs. retirement of `harnesses/` is tracked under Decision `D-02` in [`docs/ROADMAP_NEXT.md`](../docs/ROADMAP_NEXT.md).
