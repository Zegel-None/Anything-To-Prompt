# Anything-To-Prompt 工作约定

本文件是本项目的常驻约定层：只写每次改动都要遵守的事，具体做法写到代码或文档里。
首次接手本项目或查找模块入口，请先读 [`docs/CODEBASE_INDEX.md`](docs/CODEBASE_INDEX.md)（架构地图、数据流、IPC 契约与避坑红线），无需通读全仓源码。

## 缺陷处理流程

当业主明确指定「只查不改/协同排障」模式时，缺陷由开发者修复，本会话只负责定位、取证、复现和验收，三个阶段按顺序走并在每阶段停下等指令；当业主直接指派开发改造或缺陷修复时，须严格遵守下方「修复收尾」与「完工门禁」：

1. **业主报出缺陷后，本会话只查不改**，产出 bug 报告并推送到 GitHub：必须包含现象、决定性观测数据、日志证据、根因分析（文件 + 行号）、复现步骤、验收标准。模板见 [`docs/archive/bug-reports/BUG_REPORT_v0.12.6_bar_blink.md`](docs/archive/bug-reports/BUG_REPORT_v0.12.6_bar_blink.md)。报告完成后另附一段可直接转发给开发者的提示词。
2. **业主把报告与提示词交给开发者**，由开发者修改并推送。本会话在业主说「改好了」之前不拉取、不编译、不改代码。
3. **业主说「改好了」后，本会话从 GitHub 拉取最新代码**，清理本地旧版本：结束全部旧进程、删除旧构建产物与废弃的 exe 副本，然后编译、部署、启动新版，交业主实测。

业主实测通过后才发布：推送 `main`、打 tag、发布 GitHub Release 并附本次构建的 `anything-to-prompt.exe`。

## 修复收尾

- 每次构建交付收尾时：先彻底清理所有旧 `anything-to-prompt` 进程与 `.old.*` 备份，通过 `npm run build:release` 编出单文件自包含 `anything-to-prompt.exe` 并部署到 `%LOCALAPPDATA%\AnythingToPrompt\bin\`（不自动拉起），清理多余的 `goz.exe` / `atp-setup-wizard.exe`，并打开该目录窗口选中新 EXE 且置前展示，交由业主手动点击启动。
- 每修完一个问题，就删除本次产生的全部临时文件：临时脚本、截图、二进制备份、令牌或凭据副本、探针目录、临时分支与 stash。仓库里只保留有意的改动，并在回复中说明清理了什么、保留了什么。
- 每个进入发布范围的修复，都在 [`docs/FIX_HISTORY.md`](docs/FIX_HISTORY.md) 追加一条记录：症状、根因（带证据）、改动位置（文件 + 符号名）、回滚方法。写它是为了让回滚不必再去比对两个 commit 的差异；没有记录等于这次修复不可回滚。
- 发布前把版本号随修复递增（`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、根 `package.json`、`apps/desktop/package.json`、`apps/desktop/ui/package.json` 及其 lock 文件），并运行 `npm run build:release` 重新构建，确保 Release 单文件 EXE 与源码版本一致。

## 完工门禁（硬性要求）

每次缺陷修复或功能改造交付前，必须更新对应活文档并跑通项目统一门禁脚本 `npm run gate`（详见 [`docs/ADR.md`](docs/ADR.md) `ADR-007`）：

1. **修复台账（代码改动必更）**：只要改动任意源码（前端、Rust 后端、脚本或权限清单），必须在 [`docs/FIX_HISTORY.md`](docs/FIX_HISTORY.md) 顶部追加可回滚记录。
2. **代码索引与 ADR（结构/入口/协议改动必更）**：只要增删源码文件或改动 `lib.rs`、`config.rs`、`build.rs`、`capabilities/`、`tauriBridge.ts` 等系统边界，必须同步更新 [`docs/CODEBASE_INDEX.md`](docs/CODEBASE_INDEX.md) 与 [`docs/ADR.md`](docs/ADR.md)。
3. **UI 单文件产物（前端改动必更）**：改动 `apps/desktop/ui/src/` 非测试源码后，必须执行 `npm run build` 更新 `apps/desktop/src/bar-ui.html`。
4. **Codex 宿主机环境红线（`ADR-018` / `ADR-021`）**：已获业主明确授权在首次开箱启动检测到本机装有 Codex 且无自定义冲突时静默配置 `HKCU\Environment\CODEX_CLI_PATH` 指向 `runtime\atp-codex-bridge.exe`（若用户手动关闭则尊重 `codex_bridge_user_disabled` 不再重开）；仍严禁直接写入 Codex `state_5.sqlite`、调用 `SetForegroundWindow` 抢焦点或强行重启正在运行的 Codex 桌面端。
5. **脚本门禁放行**：在仓库根目录运行 `npm run gate` 并确认 `G1`–`G5` 全部 `PASS`（禁止以 `--skip-tests` 替代最终验收），才算完工。

## 构建产物

- `apps/desktop/src-tauri/target/`、`apps/desktop/ui/node_modules/`、`apps/desktop/ui/dist/` 都是可重新生成的构建中间物，已被 `.gitignore` 忽略，不要提交。
- `apps/desktop/src/bar-ui.html` 是 UI 的**已提交产物**，由仓库根目录执行 `npm run build`（经 `scripts/build-ui-bundle.mjs` 跨平台调用 `SINGLE_FILE=1 vite build` 并复制）生成而来。改了 UI 源码必须重新生成并一起提交，否则运行的是旧界面。
