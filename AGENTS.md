# Anything-To-Prompt 工作约定

本文件是本项目的常驻约定层：只写每次改动都要遵守的事，具体做法写到代码或文档里。

## 修复收尾

- 每修完一个问题，就删除本次产生的全部临时文件：临时脚本、截图、二进制备份、令牌或凭据副本、探针目录、临时分支与 stash。仓库里只保留有意的改动，并在回复中说明清理了什么、保留了什么。
- 未经明确要求不要推送到远端。修复默认只落在本地工作区与本地构建产物，`git push` 需要维护者明确指示。

## 构建产物

- `apps/desktop/src-tauri/target/`、`apps/desktop/ui/node_modules/`、`apps/desktop/ui/dist/` 都是可重新生成的构建中间物，已被 `.gitignore` 忽略，不要提交。
- `apps/desktop/src/bar-ui.html` 是 UI 的**已提交产物**，由 `apps/desktop/ui` 执行 `SINGLE_FILE=1 vite build` 生成后复制而来。改了 UI 源码必须重新生成并一起提交，否则运行的是旧界面。
