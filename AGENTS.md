# Anything-To-Prompt 工作约定

本文件是本项目的常驻约定层：只写每次改动都要遵守的事，具体做法写到代码或文档里。

## 缺陷处理流程

本项目的缺陷由开发者修复，本会话只负责定位、取证、复现和验收。三个阶段按顺序走，每一阶段做完就停下等业主的指令：

1. **业主报出缺陷后，本会话只查不改**，产出 bug 报告并推送到 GitHub：必须包含现象、决定性观测数据、日志证据、根因分析（文件 + 行号）、复现步骤、验收标准。模板见 [`docs/BUG_REPORT_v0.12.6_bar_blink.md`](docs/BUG_REPORT_v0.12.6_bar_blink.md)。报告完成后另附一段可直接转发给开发者的提示词。
2. **业主把报告与提示词交给开发者**，由开发者修改并推送。本会话在业主说「改好了」之前不拉取、不编译、不改代码。
3. **业主说「改好了」后，本会话从 GitHub 拉取最新代码**，清理本地旧版本：结束全部旧进程、删除旧构建产物与废弃的 exe 副本，然后编译、部署、启动新版，交业主实测。

业主实测通过后才发布：推送 `main`、打 tag、发布 GitHub Release 并附本次构建的 `anything-to-prompt.exe`。

## 修复收尾

- 每修完一个问题，就删除本次产生的全部临时文件：临时脚本、截图、二进制备份、令牌或凭据副本、探针目录、临时分支与 stash。仓库里只保留有意的改动，并在回复中说明清理了什么、保留了什么。
- 每个进入发布范围的修复，都在 [`docs/FIX_HISTORY.md`](docs/FIX_HISTORY.md) 追加一条记录：症状、根因（带证据）、改动位置（文件 + 符号名）、回滚方法。写它是为了让回滚不必再去比对两个 commit 的差异；没有记录等于这次修复不可回滚。
- 发布前把版本号随修复递增（`Cargo.toml`、`tauri.conf.json`、`ui/package.json` 及其 lock 文件），并重新构建，确保 Release 附件与源码版本一致。

## 构建产物

- `apps/desktop/src-tauri/target/`、`apps/desktop/ui/node_modules/`、`apps/desktop/ui/dist/` 都是可重新生成的构建中间物，已被 `.gitignore` 忽略，不要提交。
- `apps/desktop/src/bar-ui.html` 是 UI 的**已提交产物**，由 `apps/desktop/ui` 执行 `SINGLE_FILE=1 vite build` 生成后复制而来。改了 UI 源码必须重新生成并一起提交，否则运行的是旧界面。
