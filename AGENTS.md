# Anything-To-Prompt 工作约定

本文件是本项目的常驻约定层：只写每次改动都要遵守的事，具体做法写到代码或文档里。

## 修复收尾

- 每修完一个问题，就删除本次产生的全部临时文件：临时脚本、截图、二进制备份、令牌或凭据副本、探针目录、临时分支与 stash。仓库里只保留有意的改动，并在回复中说明清理了什么、保留了什么。
- 每修完一个问题，就在 [`docs/FIX_HISTORY.md`](docs/FIX_HISTORY.md) 追加一条记录：症状、根因（带证据）、改动位置（文件 + 符号名）、回滚方法。写它是为了让回滚不必再去比对两个 commit 的差异；没有记录等于这次修复不可回滚。
- 一个 bug 验证修复成功后，直接推送 `main`、打 tag 并发布 GitHub Release，附带本次构建的 `anything-to-prompt.exe`；不要停下来询问是否发布。发布前仍需以真实证据确认修复生效。
- 发布前把版本号随修复递增（`Cargo.toml`、`tauri.conf.json`、`ui/package.json` 及其 lock 文件），并重新构建，确保 Release 附件与源码版本一致。

## 构建产物

- `apps/desktop/src-tauri/target/`、`apps/desktop/ui/node_modules/`、`apps/desktop/ui/dist/` 都是可重新生成的构建中间物，已被 `.gitignore` 忽略，不要提交。
- `apps/desktop/src/bar-ui.html` 是 UI 的**已提交产物**，由 `apps/desktop/ui` 执行 `SINGLE_FILE=1 vite build` 生成后复制而来。改了 UI 源码必须重新生成并一起提交，否则运行的是旧界面。
