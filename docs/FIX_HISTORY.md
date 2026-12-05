# 修复日志

按版本倒序记录每次修复的**症状 → 根因 → 改动位置 → 回滚方法**。回滚时不必再拿两个 commit 对比 diff，直接看对应条目即可。

每条记录的「改动位置」给出文件与符号名（附当次提交时的行号，后续改动会让行号漂移，以符号名为准）。

---

## v0.13.0 — Phase 3（Wave M1–M6）：拾取内核自愈解毒与 1:1 指针、随形几何与精炼胶囊、CUA/画布节点底座、全领域 COM/源码专线及独立双模式引导安装器

### 症状

1. **拾取自愈投毒、指针微偏与多屏热路径抖动（Wave M1）**：旧版 `self_heal` 在瞬时慢响应后将 `Forbidden` 永久写死进 `ui-profiles` 导致 Edge/Explorer 等越用越降级；`cursor.rs` 存在 `-0.35` 外扩偏置导致视觉尖端偏离物理热点；跨不同缩放副屏悬停存在 `dip` 换算撕裂，且热路径上无差别的 `PrintWindow`/MSAA 枚举在重型 CAD/办公窗口上有卡顿隐患。
2. **斜划选字误劫持、机械胶囊前缀与缺乏随形高光（Wave M2）**：独立斜划手势偶发抢跑矩形框选，前后端 `Box/Lasso` 判定可能脑裂；红笔涂鸦缺少页码/路径深层备料；SolidWorks 残留 2D 32×32 方框准星；胶囊默认展示 `表格 #1` 等机械分类前缀，不够直观精炼。
3. **复杂嵌套按钮拆碎、黑盒白板失明且缺少后台操控参数直通（Wave M3）**：深层 React/Electron 按钮图标与文字易拆碎，Figma/XMind/飞书白板无 UIA 子节点时框选报空，且胶囊缺少可直接驱动 `cua-driver` `background` 模式的句柄与客户区相对坐标块。
4. **高权限 ATP 连普通权限 Office/Visio/CAD 受阻与跨领域上下文断层（Wave M4–M5）**：每次冷启动 PowerShell COM 耗时高且高/中完整性级别隔离影响 PPT/Word/Excel/Visio/AutoCAD 实时拾取；扫描版 PDF 缺 OCR 兜底；本地 `localhost`/`file://` 网页组件源码反查、桌面多选隐藏后缀/公共桌面解析、SolidWorks 3D 边流光投影及终端报错末 80 行上下文尚未全链路贯通。
5. **新手部署多客户端 MCP 门槛高且耦合主程序体积风险（Wave M6）**：普通用户手工安装 `cua-driver` 与 Office/WPS/SolidWorks/AutoCAD MCP 并配置 DSH/Antigravity/Codex/Claude Code 极易出错，而将安装器塞入 `apps/desktop` 又会破坏核心悬浮条轻量化边界或误伤用户 `~/.dsh/profiles/web` 既有插件（如 `@local/dsh-donegate`）。

### 根因

1. `pick/self_heal.rs` 缺少纯内存指数退避状态机与 `schema_version = 2` 启动迁移清毒；`cursor.rs` SDF 阈值外扩；`window.rs`/`grounding.rs` 未统一按显示器原点计算 Per-Monitor `dip` 且 `captures.rs` 未收紧 `PrintWindow` 白名单。
2. 手势状态未由后端单真源锁定下发，几何协议原仅表达轴对齐 `ScreenRect`，前端 `capsuleFormat.ts` 未优先渲染领域精炼真名 `displayName`。
3. UIA 祖先提升跳数偏小且缺少 `< 14×14dip` 防麻子过滤、独立画布连通域 + WinRT OCR 节点提取器及 `[CUA-TARGET]` 生成器。
4. `broker.rs` 原采用单管道串行锁且无常驻中权限 STA COM 工作线程；`picked_hitmap` 与 `blue_selection` 多选分支未全量透传 `elements` 调用深层适配器。
5. 仓库此前仅提供命令行 `scripts/install-*.ps1`，缺少独立图形化引导向导、多客户端事务级备份合并器与合规独立 DSH 配置扩展包生成器。

### 改动位置

- **Wave M1（止血解毒、1:1 指针、多屏 DPI 与协议冻结）**：
  - `apps/desktop/src-tauri/src/pick/self_heal.rs`、`profile.rs`、`probe.rs`：改为内存 `SessionBackoffState` 指数退避恢复，禁止内置 `Preferred` 降级 `Forbidden`，落地 `schema_version = 2` `migrate_and_detox_profiles_on_startup`。
  - `apps/desktop/src-tauri/src/cursor.rs`：归零 `-0.35` SDF 外扩并内收描边，实现 `(16, 16)` 针尖 1:1 对齐。
  - `apps/desktop/src-tauri/src/captures.rs`、`pick/{uia_fast,enricher,brush_scan,hitmap,grounding,types,mod}.rs`、`window.rs`、`hooks.rs`、`apps/desktop/src/overlay.js`：收紧 `PrintWindow`/悬停热路径预算，实现 `relocate_overlay_to_point` 跨屏无闪搬迁与 1s Dwell 单真源，并在 `pick/types.rs` 冻结 `CapturedGeometry` / `CuaTargetHint` / `PickGestureKind`。
- **Wave M2（手势极简化、红笔备料、随形渲染与 8 胶囊真名 UI）**：
  - `apps/desktop/src-tauri/src/pick/{blue_selection,red_flow,solidworks_flow,mod}.rs`、`captures.rs`、`apps/desktop/src/overlay.js`：移除独立斜划抢跑，后端单真源下发 `gestureMode`；新增 `red_flow.rs` 静默挂载深层适配器页码/路径；支持 `RotatedRect`/`Polyline`/`EdgeChain3D`/`MultiNode` 随形渲染并移除 SW 2D 方框。
  - `apps/desktop/ui/src/{capsuleFormat.ts,DesktopBarApp.tsx}`、`components/{PickPillStrip,FourSchemes}.tsx`（同步重建 `apps/desktop/src/bar-ui.html`）：直显 `① Sheet1!E3:E8` 等精炼真名并支持横条 8 胶囊排布。
- **Wave M3（功能原子 4 铁律、`cua-driver` 底座与画布视觉节点引擎）**：
  - `apps/desktop/src-tauri/src/pick/{uia_logic,fusion,hitmap,cua_bridge,winrt_ocr,canvas_nodes,mod,blue_selection}.rs`：剥离匿名套娃并提升按钮整颗抱团，支持滚轮切换语义层级栈，输出 `[CUA-TARGET]`（`delivery_mode: "background"`），并为黑盒画布提供连通域节点聚类 + `winrt_ocr` 提取。
- **Wave M4–M5（常驻 STA Broker 与 Office/Visio/PDF/Web/Explorer/SW/AutoCAD/IDE/Terminal 专线）**：
  - `apps/desktop/src-tauri/src/broker.rs`、`pick/adapters/{ppt_com,word_com,excel_com,visio_com,pdf,web_source_locate,browser,explorer,solidworks_com,autocad_com,ide,terminal,office,wave_b,mod}.rs`、`pick/{office_flow,solidworks_flow}.rs`：落地多通道常驻中权 STA COM Worker；打通 PPT 旋转框/细线/表单元格、Word 空白单页 Dwell、Excel 浮动图表、Visio 节点拓扑、PDF WinRT OCR 兜底、`localhost`/`file://` 毫秒级组件反查、桌面多选全路径、SolidWorks 近边优先 `EdgeChain3D` 流光、AutoCAD COM 图元及终端末 80 行报错堆栈；打通 `picked_hitmap` 与 `blue_selection` 全量 `elements` 适配器链路。
- **Wave M6（独立双模式引导安装器 `apps/setup-wizard/` 与模块化脚本）**：
  - `apps/setup-wizard/src-tauri/src/{types,backup,harness_config,manifest,installer,lib,main}.rs`、`tauri.conf.json`、`apps/setup-wizard/nsis/installer-hooks.nsi`：实现独立 `atp-setup-wizard.exe`（极简模式严格 0 次客户端配置写入；全能模式支持 SHA256 校验、离线包降级、`Mutex`+`Condvar` 单步失败 `Retry | Skip | RollbackAbort` 事务回滚、DSH 独立目录 `@local/atp-ecosystem-mcp` 扩展包生成且零触碰 `~/.dsh/profiles/web`、以及 Antigravity/Codex `toml_edit` 保注释/Claude Code 备份幂等合并）。
  - `apps/setup-wizard/ui/src/{types,wizardState,wizardBridge,WizardApp,main}.ts(x)`、`scripts/build-setup-wizard-ui.mjs`、`apps/setup-wizard/src/index.html`、`scripts/setup-modules/*.ps1`：4 步全中文大白话向导前端、离线复用 `node_modules` 单文件打包与 5 个模块化 PowerShell 安装脚本。

### 回滚方法

1. **仅回滚独立安装器（Wave M6）**：由于 Wave M6 与 `apps/desktop/**` 100% 物理隔离，直接移除未跟踪目录 `apps/setup-wizard/`、`scripts/setup-modules/` 与 `scripts/build-setup-wizard-ui.mjs`，还原活文档中的 M6 索引与 `ADR-016`，执行 `npm run gate` 即可无损剥离安装器。
2. **回滚桌面端 Phase 3 增量（Wave M1–M5）**：工作区基线仍锚定在 `97ee159`（Phase 2 改动见下一条记录）；可按需移除 M1–M5 新增子模块（`pick/{types,red_flow,cua_bridge,winrt_ocr,canvas_nodes}.rs` 与 `pick/adapters/{ppt_com,word_com,excel_com,visio_com,pdf,web_source_locate,autocad_com}.rs`），还原对应接线文件后运行 `npm run build && npm run gate` 验证。

---

## v0.12.10+phase2 — EXE 启动残留进程与 WebView2 锁清理、Listary 分页全盘秒搜、退役插件市场与本地视觉模型、停靠 `2px` 淡淡细线把手

### 症状

1. **直接双击新版 EXE 启动残留冲突**：覆盖或直接运行 `anything-to-prompt.exe` 时，旧实例残留的主进程、中权 Broker、孤儿 MCP Sidecar 以及占用 `strip-{tier}` 用户数据目录的孤儿 WebView2（`msedgewebview2.exe`）子进程未被可靠回收，易导致实例锁或 WebView2 目录锁死、界面空白。
2. **Gen-3 缺少全盘秒搜前端入口且后端未真分页**：`search.rs` 后端虽已有惰性索引，但 `Everything IPC` 未返回真实 `totitems`/透传分页 `offset`，`reveal_search_path_medium` 传单参数 `"/select,{path}"` 在含空格路径（如 `D:\Deepseek Bar\a.txt`）下会被 `quote_windows_arg` 连 `/select,` 一起包引号导致资源管理器定位失效；Gen-3 悬浮条无搜索入口与快捷键。
3. **无用插件市场与本地视觉 Sidecar 维护负担**：`adapter-registry/`、`apps/vision-sidecar/`、`pick/adapter_plugins.rs`、`pick/vision/`、`docs/ADAPTER_PLUGIN_SPEC.md` 及 16 条高权 Tauri 命令（`adapter_plugins_*`×11、`vision_*`×5）在 Gen-3 中零消费，扩大维护面与 IPC 攻击面；`pick/scout.rs` 顶部注释仍残留已删 `VisionConfig` 描述，`verify-completion-gate.mjs` 仍残留已删目录前缀。
4. **贴边收起态把手存在感偏强且配置漂移**：`DockMotionShell.tsx` 收起态贴边把手偏粗偏显眼（4px 高不透明度）且与 `motionConfig.ts` 配置脱节，在日常办公桌面常驻时干扰视线。

### 根因

1. `process_guard.rs` 旧版仅做有限进程匹配，未区分存活的外部宿主 MCP 进程与孤儿进程，未追踪即将回收的旧主进程关联的 `msedgewebview2.exe` 数据目录锁，且 UAC 提权重拉路径（`elevation.rs`）未透传父进程保护 PID 导致重拉竞争。
2. `everything_ipc.rs` 与 `search.rs` 原仅支持单页 Top-N 查询，未暴露 `QuickSearchPage { items, total, offset, limit, has_more }` 真分页契约；`reveal_search_path_medium` 将 `/select,` 与路径拼成单一参数。
3. 历史早期规划的插件市场与 Python 本地视觉 Sidecar 已决定退役，但代码、自动生成权限文件、四端命令清单与门禁前缀尚未收口清理。
4. `DockMotionShell.tsx` 曾硬编码收起把手尺寸与不透明度，未通过统一的纯函数配置模型驱动低存在感 `2px` 细线（同时保持足够宽的透明命中区）。

### 改动位置

- **EXE 启动残留清理与孤儿 WebView2 锁回收**：
  - `apps/desktop/src-tauri/src/process_guard.rs`：新增 `classify_candidate_process`、`should_kill_webview_process` 与增强 `cleanup_stale_processes_on_direct_launch(extra_protected_pid)`，先礼貌 `WM_CLOSE` 再分级回收旧主进程、Broker、孤儿 MCP 与绑定旧数据目录的 WebView2 锁进程，并保护当前进程与提权父 PID；补齐纯函数单测。
  - `apps/desktop/src-tauri/src/elevation.rs` & `apps/desktop/src-tauri/src/lib.rs`：新增 `build_elevated_relaunch_args` 透传 `--relaunch-from-pid` 保护并去重内部标志，在直接启动入口接入残留清理。
- **Listary 风格全盘秒搜真分页与快捷键**：
  - `apps/desktop/src-tauri/src/everything_ipc.rs`、`apps/desktop/src-tauri/src/search.rs`、`apps/desktop/src-tauri/src/lib.rs`：解析 `totitems` 并透传真实 `offset` + `max_results`，新增 `QuickSearchPage`/`query_paged`（支持 `kind_filter` 分类分页与稳定排序）；抽出 `build_explorer_reveal_args` 以双参数 `["/select,", path]` 修复含空格路径资源管理器定位并补回归单测。
  - `apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/quickSearchLogic.ts`（+`quickSearchLogic.test.ts`）、`apps/desktop/ui/src/components/QuickSearchPanel.tsx`、`apps/desktop/ui/src/components/FourSchemes.tsx`、`apps/desktop/ui/src/DesktopBarApp.tsx`：落地 Listary 风格秒搜面板，支持 `Ctrl+K` / 搜索按钮唤出、分类 Tab 切换、滚轮与 `PgDn`/`PgUp` 真分页、`Enter` 引用为胶囊、`Ctrl+Enter` 打开文件、`Alt+Enter` 资源管理器定位目录。
- **退役插件市场与本地视觉模型（命令清单收敛至 70 条）**：
  - 删除 `adapter-registry/`、`apps/vision-sidecar/`、`apps/desktop/src-tauri/src/pick/adapter_plugins.rs`、`apps/desktop/src-tauri/src/pick/vision/`、`docs/ADAPTER_PLUGIN_SPEC.md` 及 11 个 `adapter_plugins_*.toml` + 5 个 `vision_*.toml` 权限文件。
  - `apps/desktop/src-tauri/src/lib.rs`、`build.rs`、`capabilities/{local,remote}.json`、`config.rs`（保留历史 `"vision"` 字段兼容反序列化）、`pick/scout.rs`（清理过时 `VisionConfig` 注释）、`scripts/verify-completion-gate.mjs`（清理已删目录前缀），全链路四端命令清单严格对齐为 **70 条**。
- **停靠收起态 `2px` 低存在感淡淡细线把手**：
  - `apps/desktop/ui/src/motionConfig.ts`（+`motionConfig.test.ts`）、`apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/components/DockMotionSimulator.tsx`：新增 `computeCollapsedHandleVisuals`，将四边停靠收起态把手统一收敛为仅 `2px` 极细低透明度淡淡细线（保留宽透明热区与悬停/新消息微亮反馈），并同步重建 `apps/desktop/src/bar-ui.html`。

### 回滚方法

本阶段变更全部停留在未提交工作区（基线 commit `97ee159`）：如需整块回滚至 Stage 1 清理后基线，可恢复备份补丁 `scratch\phase1-backup.patch`；若需局部回滚 Stage 2B 三项特性，可在工作区依次反向应用 `git apply -R` 对应补丁（`ui-handle.patch`、`feat-search.patch`、`exe-guard.patch`），随后还原 `search.rs`/`scout.rs`/`verify-completion-gate.mjs` 与活文档，最后执行 `npm run build && npm run gate` 验证。

---

## v0.12.10+stage3-s3-21 — 清零 8 个已测 Rust 模块 18 条机械 Clippy 告警（`RS-28` / `TD-B04`）

### 症状

8 个已有单测覆盖的 Rust 模块存在 18 条非签名类机械 Clippy 告警（含 `drop_non_drop` 异味、`missing_const_for_thread_local`、`unnecessary_literal_unwrap`、`manual_div_ceil`、`unnecessary_map_or`、`collapsible_if`、`type_complexity`、`needless_range_loop`、`new_without_default`、`unnecessary_sort_by`、`doc_overindented_list_items`），推高全仓静态分析噪声基线。

### 根因

历史迭代遗留的非惯用写法（如 NLL 下仍调用 `drop` 闭包、未用 `const` 初始化 `thread_local!`、手工 `(n+1)/2`、`map_or(false/true, ...)` 及复杂内联类型）。

### 改动位置

- `apps/desktop/src-tauri/src/harness/dsh_api.rs`（-2）、`backdrop_stream.rs`（-2）、`pick/hover_diff.rs`（-2）、`pick/probe.rs`（-2）、`pick/scout.rs`（-3）、`pick/hitmap.rs`（-4）、`pick/uia_fast.rs`（-2）、`pick/adapters/office.rs`（-1）：纯等价机械清理 18 条唯一告警（零新增 `#[allow]`、未改任何公开签名、运行时语义或 Class C 项），将 `cargo clippy --all-targets` 唯一告警由 50 降至 32（较初始基线 54 累计净降 -22，`lib` 告警由 54 降至 29）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-21\0001-chore-desktop-clear-18-mechanical-clippy-warnings-ac.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-20 — 补全祖先链 `class_name` 透传并统一 `picked_hitmap` 胶囊头协议（`TD-B05a/c`）

### 症状

1. 链式选择器 `parse_ancestor_entries_top_down` 生成的祖先段 `class_name` 恒为空字符串，且 `is_anonymous_selector_wrapper` 未识别稳定控件类名，导致无名但具稳定类名的祖先容器（如 `KRibbonBar`、`ToolbarWindow32`）无法作为跨会话锚点。
2. `picked_hitmap` 拾取分支仍输出旧版 `[DSB-PICK #{n} | kind=ui_hitmap]` 胶囊头且缺少 `computer_use_grounding` / `window_title` / `window_class` 字段，与 UIA Tap 胶囊协议不统一。

### 根因

`pick/mod.rs` 遍历祖先时未采集 `get_classname()`，`grounding.rs:607` 硬编码 `class_name: String::new()` 且包装层过滤器仅检查 `name`/`automation_id`；`execute_tap_pick` 中 `picked_hitmap` 分支手拼旧式头部且未调用 `grounding::format_tap_grounding_with_selector`。

### 改动位置

- `apps/desktop/src-tauri/src/pick/grounding.rs`：`parse_ancestor_entries_top_down` 向后兼容解析可选 `class="..."` 并防 `name` 内含 `", class="` 误切，`is_anonymous_selector_wrapper` 经 `select_stable_class_token` 保留稳定类名祖先并过滤 Tailwind 噪声；净增 1 项回归单测。
- `apps/desktop/src-tauri/src/pick/mod.rs`：`extract_uia_element_info` 采集并透传祖先 `get_classname()`，抽取 `format_dsb_pick_header` 与 `build_hitmap_capsule_payload` 统一 `[DSB-PICK #{n} badge={badge} kind=ui_hitmap app="..."]` 及 `window_title`/`window_class`/`computer_use_grounding`；净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-20\0001-fix-desktop-propagate-ancestor-class_name-and-unify-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-19 — 将 `adapter_plugins.rs` 离线精选目录收敛为 `adapter-registry/` 编译期 SSOT（`ECO-08`）

### 症状

离线精选插件回退列表（`curated_starter_registry_entries`）与仓库 `adapter-registry/` 真实 JSON 存在双份维护漂移（`homepage`、`rhino-3d-cad` 名称及多条 `description` 不一致），离线回退与在线市场展示分裂。

### 根因

`adapter_plugins.rs` 曾以 180 行硬编码结构体与 `serde_json::json!` 复制 `adapter-registry/index.json` 及 4 个 `plugins/*/adapter.json`，且缺少校验 Rust 离线目录与仓库 JSON 一致性的自动化单测。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapter_plugins.rs`：以 `include_str!` 编译期直读 `adapter-registry/index.json` 与 4 个 `adapter-registry/plugins/*/adapter.json` 作为单一真相源 SSOT，统一复用 `RawRegistryIndex`（移除 `fetch_registry` 重复结构体），并新增 `curated_starter_registry_matches_repo_adapter_registry_ssot` 回归单测锁定目录清单、元数据与内联 manifest 一致性（净减 64 行，公开签名不变）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-19\0001-refactor-desktop-load-curated-starter-adapter-regist.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-18 — 加固 `captures.rs` 原子落盘/亲和态、`universal.rs` 剪贴板边界/输入标记与 `cursor.rs` 长度/句柄防泄漏（`RS-06d/e` & `RS-14`）

### 症状

1. 并发注册/轮转截图索引时可能出现读写丢失或 `index.json` 半写损坏；对自身窗口 `PrintWindow` 临时放宽防截屏属性缺少锁与 RAII，异常或并发切换时可能遗留错误亲和态（`RS-14`）。
2. 读取非 NUL 结尾 `CF_UNICODETEXT` 剪贴板内存可能越界读；`SendInput` 粘贴注入未带 `DUMMY_EXTRA_INFO`，可能被全局输入钩子误判为物理 `Ctrl` 按键（`RS-06d`）。
3. `create_hcursor_from_bgra` 未校验 BGRA 缓冲区长度存在堆溢出风险；`SetSystemCursor` 失败分支未销毁 `CopyIcon` 句柄导致 `HICON` 泄漏（`RS-06e`）。

### 根因

`CaptureIndex::save` 直接覆盖写且缺少互斥保护，`capture_hwnd_via_print_window` 未按 `window` 状态 RAII 恢复亲和态；`read_clipboard_unicode_text` 未以 `GlobalSize` 限界且 `make_key_input` 固定 `dwExtraInfo: 0`；`cursor.rs` 拷贝前未校验 BGRA 尺寸且忽略了 `SetSystemCursor` 失败时仍由调用方拥有副本句柄的 MSDN 约定。

### 改动位置

- `apps/desktop/src-tauri/src/captures.rs`：新增 `CAPTURE_INDEX_LOCK` + `MoveFileExW` 原子替换与退避重试、新增 `PRINT_WINDOW_AFFINITY_LOCK` + `PrintWindowAffinityGuard` 状态感知恢复，净增 2 项回归单测。
- `apps/desktop/src-tauri/src/universal.rs`：新增 `GlobalSize` + `MAX_CLIPBOARD_UTF16_UNITS` 限界非对齐安全解码 `decode_bounded_utf16_z`，`make_key_input` 注入 `crate::hooks::DUMMY_EXTRA_INFO`，净增 2 项回归单测。
- `apps/desktop/src-tauri/src/cursor.rs`：新增 `EXPECTED_CURSOR_BGRA_BYTES` 入口校验与 `install_copied_cursor`/`set_system_cursor_from_copy` 失败销毁 `DestroyIcon`（覆盖全部 6 处调用点），净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-18\0001-fix-desktop-harden-captures-universal-clipboard-inpu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-17-fix — 加固 `codex_watch`/`antigravity_watch` DWORD 对齐、边界校验、缺失目录懒重试与异步 Dekker flush（`RS-06a/b` & `RS-12`）

### 症状

`codex_watch.rs` 与 `antigravity_watch.rs` 向 `ReadDirectoryChangesW` 传入 1 字节对齐的 `Vec<u8>` 且 `FILE_NOTIFY_INFORMATION` 解析缺少 `NextEntryOffset`/`FileNameLength` 溢出与畸形步进校验（`RS-06a/b`）；`codex_watch.rs` 启动时若 `thread-writer-locks` 尚不存在则永久放弃监听，且在防抖线程内同步调用 `flush_pending_codex_settings()` 阻塞事件合并（`RS-12`）；两处事件通道均无界。

### 根因

目录监听缓冲未按 Win32 文档要求 DWORD 对齐，链表遍历未防御畸形偏移，且 `codex_watch` 缺失懒重试与异步合并派发机制。

### 改动位置

- `apps/desktop/src-tauri/src/codex_watch.rs` & `apps/desktop/src-tauri/src/antigravity_watch.rs`：改用 4 字节对齐 `Vec<u32>` 缓冲与有界 `sync_channel(256)`，加固 `classify_notifications` 畸形偏移/溢出/偶数 UTF-16 截断护栏（顺手消除 3 条 Clippy 告警）；`codex_watch` 新增 `missing_dir_retry_delay`（5s→10s→20s 渐进退避懒重试）与 `SeqCst` Dekker 全序异步合并派发 `schedule_pending_codex_flush`；两文件共净增 2 项回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-17-fix\0001-fix-watch-DWORD-align-directory-watch-buffers-bound-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-17-tests — 为 `codex_watch.rs` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/codex_watch.rs`（282 行）此前为 0 单元测试覆盖，缺少修复 `RS-06a` / `RS-12` 前对 `FILE_NOTIFY_INFORMATION` 链表解析与事件分类的自动化回归护栏。

### 根因

目录监听模块尚未建立离线可复现的 characterization 单元测试。

### 改动位置

- `apps/desktop/src-tauri/src/codex_watch.rs`：末尾新增 `#[cfg(test)] mod tests`，净增 2 项离线单测（锁定 `Settings`/`Catalog`/`WriterLocks` 分类与截断缓冲兜底，零生产代码改动）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-17-tests\0001-test-codex-watch-add-FILE_NOTIFY_INFORMATION-classif.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-16 — 收敛 `acp.rs` 三处重复握手逻辑至 `AcpHandshakeClient`（`RS-20`）

### 症状

`acp.rs` 中 `probe_acp_options`、`probe_acp_options_via_command` 与 `run_acp_turn_in_medium` 存在 3 份重复的 `initialize`/`session/new` 握手样板并已发生行为漂移（`probe_acp_options_via_command` 漏解析 `supports_image`/`supports_list_sessions`，`probe_acp_options` 漏复制 `model_efforts` 且未填充 `model_meta`）（`RS-20`）。

### 根因

ACP JSON-RPC 握手与能力归一化未抽取单一协议辅助客户端，各入口各自维护一套硬编码请求与解析分支。

### 改动位置

- `apps/desktop/src-tauri/src/acp.rs`（`S3-16a` + `S3-16b`）：新增私有 `AcpInitCapabilities`、`parse_acp_initialize_result` 与 `AcpHandshakeClient`（完整尊重调用方超时并在退出时 `child.wait()`），将 3 处握手入口收敛至统一实现，补齐 `supports_image`/`supports_list_sessions`/`model_efforts`/`model_meta` 漂移缺口，并新增 Mock 协议帧握手回归单测 `handshake_client_unifies_initialize_and_session_new_capabilities`。

### 回滚方法

按逆序在工作区执行 `git apply -R` 回滚 `0001-refactor-acp-migrate-probe_acp_options_via_command-t.patch` 与 `0001-refactor-acp-extract-AcpHandshakeClient-and-unify-pr.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-10-fix — 修复 `LiquidGlassSvgDefs.tsx` 空闲 60Hz rAF 空转、指针监听/贴图卡顿与卸载泄漏（`UI-01/05/08b`）并重编 `bar-ui.html`

### 症状

液态玻璃在桌面静止空闲态仍以 60Hz 无限执行 `tickPositions` rAF 与 `getBoundingClientRect()`（`UI-01`）；每个玻璃元素各挂 3 个全局 `window` 指针监听、按压加厚反复同步执行 SDF + `canvas.toDataURL("image/png")`、且预览模式循环内频繁调用 `getComputedStyle` 触发布局抖动（`UI-05`）；`emitVolumetricLight` 定时器/DOM 节点及缓存未在卸载时清理（`UI-08b`）。

### 根因

`LiquidGlassSvgDefs.tsx` 缺少静止停泵状态机、全局单例指针委托、位移贴图 LRU 缓存及体积光/资源卸载登记机制。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：新增 `PositionPumpController`（连续 2 帧静止自动停泵、交互/尺寸/动画按需唤醒）、`DelegatedPointerTracker`（收敛为单套全局 `window` 监听）、`DisplacementMapCache`/`makeDisplacementCacheKey`（32 槽 LRU 缓存消除按压同步编码卡顿）及 `urlBackdropSupported` 缓存与体积光/Canvas 全量卸载清理（`LiquidGlassSvgDefs` 导出签名不变）。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`：原 2 项 Patch 1 单测零修改，净增 3 项回归单测（前端单测 `73/73 PASS`）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-10-fix\0001-perf-ui-stop-idle-liquid-glass-rAF-delegate-pointer-.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-12-fix-b — 为 `pick/adapter_plugins.rs` 新增纯 Rust Zip-Slip/符号链接/尾随隐藏 CD 条目预检（`RS-18` 2/2）

### 症状

`pick/adapter_plugins.rs` 直接将未预检的远程 `.zip` 交给 PowerShell `Expand-Archive` 解压，存在 Zip-Slip 路径穿越、符号链接及 .NET `ZipArchive` 尾随隐藏 CD 条目绕过风险（`RS-18`）。

### 根因

解压前缺少纯 Rust 对 EOCD、中央目录完整性、本地文件头一致性及条目路径的预检校验。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapter_plugins.rs`：新增 `validate_zip_entry_path` 与 `validate_zip_entries_no_slip` 并接入 `install_from_zip_bytes` 解压前入口（校验单盘条目一致、`pos == cd_end && cd_end == eocd_pos` 堵死尾随隐藏 CD 绕过、LFH/CD 一致性、符号链接及 16 MiB/256 条目上限），新增全场景 Zip-Slip 预检回归单测（未改 `Cargo.toml`）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-fix-b\0001-fix-security-add-pure-Rust-Zip-Slip-and-symlink-pref.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-13 — 加固 `backdrop_stream.rs` 线程消息泵、`mag_scaling_trampoline` 格式/偏移边界与 `transmute` 标注（`RS-05`）

### 症状

`backdrop_stream.rs` 中 `MagnifierRoiEngine` 在后台 `atp-backdrop-dxgi` 线程创建顶层 `STATIC` 宿主窗与 `Magnifier` 子窗却缺少 Win32 消息泵，可能阻塞系统同步广播消息；同时 `mag_scaling_trampoline` 未校验 `srcheader.format` 与 `srcheader.offset`（直接从 `srcdata + 0` 按 4 BPP 切片），存在潜在越界读与非 32bpp 格式错读风险（`RS-05`）。

### 根因

实时背景流工作线程未排空 Win32 线程消息队列，且 Magnification 回调未对像素格式 GUID、非零偏移与 `cb_size` 做溢出安全校验。

### 改动位置

- `apps/desktop/src-tauri/src/backdrop_stream.rs`：新增 `is_supported_mag_32bpp_format`、`validate_mag_src_header`、`pump_thread_messages`（单轮上限 64 条非阻塞排空），加固 `mag_scaling_trampoline` 按 `offset` 切片与 4 类 32bpp WIC GUID 校验，`load_sym!` 补齐 `transmute` 显式类型标注（Clippy 告警 `54 → 53`），新增 `mag_src_header_validates_format_offset_and_bounds` 回归单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-13\0001-fix-backdrop-stream-drain-Win32-messages-on-worker-t.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-12-fix-a — 加固 `focus.rs` 命令注入、`transcript.rs` 路径穿越与 `mcp_sidecar.rs` OOM 防护（`RS-18` 1/2）

### 症状

`harness/focus.rs` 将未校验 `session_id` 拼接进 `cmd.exe /K` 存在命令注入面；`harness/transcript.rs` 多处直接用 `session_id` 拼接 `.jsonl`/`.pbtxt`/`brain/<sid>` 存在路径穿越风险；`mcp_sidecar.rs` 对 `Content-Length` 未设上限存在 OOM 风险（`RS-18`）。

### 根因

上述 3 个跨边界输入入口缺少严格的字符集白名单、直起进程参数化与消息体体积上限守卫。

### 改动位置

- `apps/desktop/src-tauri/src/harness/focus.rs`：新增 `is_safe_claude_session_id`（`[A-Za-z0-9_-]{1,128}`）与 `build_claude_cli_command`，彻底移除 `cmd.exe /K` 字符串拼接改为 `Command::new(claude_cli)` 参数化直起；新增 1 项安全单测。
- `apps/desktop/src-tauri/src/harness/transcript.rs`：新增 `sanitize_safe_session_id` 覆盖全部 5 处 `session_id` 路径拼接点，拒绝 `/`、`\`、`..`、`:`、NUL；新增 1 项安全单测。
- `apps/desktop/src-tauri/src/mcp_sidecar.rs`：新增 `MAX_MCP_MESSAGE_BYTES = 16 MiB`、`MAX_MCP_HEADER_LINES = 32` 与泛型 `read_mcp_message_from<R: BufRead>`，拒绝 `0`/负值/超限分配；新增 1 项安全单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-fix-a\0001-fix-security-harden-focus-CLI-launch-transcript-sess.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-10-tests — 为 `LiquidGlassSvgDefs.tsx` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`（866 行）此前为 0% 测试覆盖，缺少在修复 `UI-01/05/08b` 前对 SVG defs 宿主结构与 SSR 安全渲染的自动化回归护栏。

### 根因

液态玻璃 DOM 宿主组件未建立可在 Node `node:test` 下运行的最小 characterization 测试套件。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`（新增）：2 项基于最小 `window`/`document`/`React` stub 与 SSR 安全渲染的 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：标注 `LiquidGlassSvgDefs.tsx (+test)`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-10-tests\0001-test-ui-add-characterization-tests-for-LiquidGlassSv.patch`（或删除 `apps/desktop/ui/src/components/LiquidGlassSvgDefs.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-09-fix-a — 加固 `pick/process.rs` PEB/TCP/版本内存边界与 `win32_controls.rs` WOW64/超时 UAF 防护（`RS-01/02`）

### 症状

`pick/process.rs` 存在奇数 `UNICODE_STRING.Length` 导致的 1 字节 `ReadProcessMemory` 堆溢出、TCPv4/v6 表未对齐强转/空表引用 UB/`dwNumEntries` 未边界校验及版本资源裸指针读取越界风险（`RS-01`）；`pick/win32_controls.rs` `RemoteRectBuf` 缺少 WOW64 32 位进程跳过校验，且 `SendMessageTimeoutW` 超时后立即 `VirtualFreeEx` 存在目标进程远程 UAF 崩溃风险（`RS-02`）。

### 根因

Win32 远程内存读取与系统表解析缺少对齐/长度边界校验与裸指针偏移读取；跨进程 `VirtualAllocEx` RAII 未区分超时所有权。

### 改动位置

- `apps/desktop/src-tauri/src/pick/process.rs`：新增 `safe_unicode_string_u16_len`、`bounded_tcp_row_count`、`read_ver_u16_units`，TCPv4/v6 改为对齐 `Vec<u32>` + `offset_of!` 裸指针偏移切片，`Translation` 改为 `if let [lang, cp]` 安全匹配，新增 `rs01_unicode_odd_length_tcp_bounds_and_version_slice_guards` 单测。
- `apps/desktop/src-tauri/src/pick/win32_controls.rs`：`RemoteRectBuf` 增 `IsWow64Process` 校验与 `timed_out` 超时跳过 `VirtualFreeEx`（仍关闭进程句柄），新增 `rs02_wow64_and_timeout_uaf_safety_guards` 单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-fix-a\0001-fix-pick-harden-PEB-TCP-version-memory-bounds-and-Re.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-08-fix — 修复 `DesktopBarApp.tsx` 拾取序号、Codex 守卫、MO Reflow 风暴与定时器泄漏（`UI-02/03/04/08a/09/11`）并重编 `bar-ui.html`

### 症状

桌面态首次拾取胶囊序号从 `#2` 起跳（`UI-02`）；`codex-state-changed` 缺宿主守卫且在 `__new__` 状态下吞掉 `catalog` 刷新（`UI-03`）；全局 `MutationObserver` 被液态玻璃高频样式变更触发产生 Reflow 风暴（`UI-04`）；5 类 `setTimeout` 未在卸载时清理（`UI-08a`）；`refreshSessionState` 无条件重复上报诊断 IPC（`UI-09`）；非 Tauri `?mode=desktop` 预览态添加工作区/删除对话无界面反馈（`UI-11`）。

### 根因

`DesktopBarApp.tsx` 中 `pickSeqRef` 共享预览初值、Codex watcher 路由缺少纯决策边界、热区 `MutationObserver` 未过滤装饰层节点、多处异步定时器未登记清理、诊断上报缺少去重，且预览态目录读写分离（读 `HARNESS_MATRIX`、写 `liveCatalog`）。

### 改动位置

- `apps/desktop/ui/src/DesktopBarApp.tsx`：抽取 `resolveInitialPickSeq`、`buildInitialCatalog`、`planCodexStateChange`、`shouldScheduleHitSyncFromMutations`、`shouldReportSessionDiagnostic`，补齐 5 类定时器卸载清理与去重，统一预览态读写 `liveCatalog`（`DesktopBarApp` 导出签名不变）。
- `apps/desktop/ui/src/DesktopBarApp.test.ts`：原 4 项 Patch 1 单测零修改，净增 5 项回归单测（前端单测 `68/68 PASS`）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-08-fix\0001-fix-ui-fix-DesktopBarApp-pick-seq-codex-guard-MO-ref.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-09-fix-b — 补全画刷/蓝线拾取 R1 SolidWorks 零 UIA 禁令并迁离旧 STA `UIAutomation::new()`（`RS-03`）

### 症状

`pick/brush_scan.rs` 与 `pick/blue_selection.rs` 存在 SolidWorks R1 零 UIA 禁令缺口（入口漏检或跨窗框选逐点未复检），且残留 3 处无事务超时的旧版 STA `UIAutomation::new()` 调用。

### 根因

画刷与蓝线拾取链路尚未全面接入 `uia_fast::is_uia_forbidden_for_pid` 守卫与带超时的 `uia_fast` / `IUIAutomation6` 通道。

### 改动位置

- `apps/desktop/src-tauri/src/pick/brush_scan.rs`：`sample_deep_uia_around_point` 入口接入 `resolve_brush_uia_pid` + `should_allow_brush_uia(..., is_uia_forbidden_for_pid)`，Halo 采样迁至 `uia_fast::inspect_point_cached_outcome`、邻域扫查改用限时 `IUIAutomation6`，移除无超时 `UIAutomation::new()` 与冗余 `try_promote_to_enclosing_widget`，新增 `rs03_brush_uia_forbids_zero_and_solidworks_pids` 单测。
- `apps/desktop/src-tauri/src/pick/blue_selection.rs`：新增 `BudgetedUia`（`CUIAutomation8 -> IUIAutomation6` 超时 + RAII `ComMtaGuard`）彻底清除 2 处旧 `UIAutomation::new()`，`try_extract_blue_text_range` 与 `sample_blue_foreground_elements` 全面接入三 PID / 逐点 R1 禁令复检并迁至 `uia_fast`，新增 `rs03_per_point_and_text_range_r1_uia_forbidden_guards` 单测。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-fix-b\0001-fix-pick-enforce-R1-SolidWorks-UIA-guard-and-migrate.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-12-tests — 为 `focus`/`transcript`/`mcp_sidecar`/`adapter_plugins` 新增测试先行 Characterization 单测

### 症状

`harness/focus.rs` 与 `harness/transcript.rs` 此前为 0 单元测试覆盖，`mcp_sidecar.rs` 与 `pick/adapter_plugins.rs` 缺少对消息帧写格式与解包目录发现的 characterization 回归护栏。

### 根因

上述 4 个涉及命令构造、路径拼接、IPC 帧读取与压缩包解压的安全敏感模块尚未补齐 `RS-18` 加固前的离线基础回归测试。

### 改动位置

- `apps/desktop/src-tauri/src/harness/focus.rs`（+2 单测）、`apps/desktop/src-tauri/src/harness/transcript.rs`（+2 单测）、`apps/desktop/src-tauri/src/mcp_sidecar.rs`（+1 单测）、`apps/desktop/src-tauri/src/pick/adapter_plugins.rs`（+1 单测）；四文件零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-12-tests\0001-test-security-add-characterization-tests-for-focus-t.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-11 — 将 `solidworks.rs::sw_select_type_meta` 重构为严格升序静态查表（CCN `122 → 1`）

### 症状

`apps/desktop/src-tauri/src/pick/adapters/solidworks.rs` 中的 `sw_select_type_meta` 使用 121 分支巨型 `match`（`lizard` 实测 `CCN=122, NLOC=127`，全仓 Top 8 复杂度热点），维护与扩展成本高。

### 根因

全部 `swSelectType_e` 到 `(SelectByID2 Name, SwTargetFamily)` 的静态映射内联为控制流分支而非数据表。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks.rs`：提取严格升序静态表 `SW_SELECT_TYPE_TABLE`（121 项全量等价），将 `sw_select_type_meta` 收敛为 `binary_search_by_key` 查找（`CCN 122 → 1`、`NLOC 127 → 9`），并新增 `sw_select_type_table_is_strictly_sorted_exhaustive_and_matches_lookup` 单元测试锁定严格升序、8 家族计数及未映射 ID 兜底。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-11\0001-refactor-solidworks-convert-sw_select_type_meta-CCN-.patch`，还原本条记录并执行 `npm run gate` 即可完整还原原 `match` 实现。

---

## v0.12.10+stage3-s3-08-tests — 为 `DesktopBarApp.tsx` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/ui/src/DesktopBarApp.tsx`（2,363 行）此前为 0% 测试覆盖，缺少在修复 `UI-02/03/04/08a/09/11` 前对组件初始渲染、持久化偏好钳位及 Tauri/预览双态基线的自动化回归护栏。

### 根因

桌面主控组件未建立可在 Node `node:test` 下运行的最小 SSR characterization 测试套件。

### 改动位置

- `apps/desktop/ui/src/DesktopBarApp.test.ts`（新增）：4 项基于最小 `window`/`document`/`React` stub 与 `renderToStaticMarkup` 的 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：标注 `DesktopBarApp.tsx (+test)`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-08-tests\0001-test-ui-add-characterization-tests-for-DesktopBarApp.patch`（或删除 `apps/desktop/ui/src/DesktopBarApp.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-05-fix — 修复 `overlay.js` 高 DPI 缩放兜底、定时器/监听清理与跨会话快照隔离（`UI-06`）

### 症状

`apps/desktop/src/overlay.js` 存在 `showCursorStatusPill` 嵌套 160ms 定时器句柄泄漏、`composeScreenshot` 未判空 `octx`、3 秒内新 `pen:show` 会话误叠上一会话 `lastScanSnapshotForCompose`、`bindEvents` 缺 `__TAURI__.event` 时无限轮询且未保留 `unlisten` 清理，以及非正数缩放比缺少兜底保护。

### 根因

Overlay 画布脚本缺少定时器/事件监听生命周期托管、跨会话快照边界隔离与高 DPI 缩放/Canvas 上下文防御校验。

### 改动位置

- `apps/desktop/src/overlay.js`：新增 `resolveScale` 兜底非正数缩放、`canvas`/`ctx`/`octx` 判空保护、`statusPillFadeTimer` 成对清理、`resetSessionState({ preserveScanSnapshot })`（`pen:hide` 保留同会话 3s 叠图、新 `pen:show` 清空跨会话残影）、`MAX_BIND_RETRIES = 75` 与 `registerListener`/`disposeOverlay`（`beforeunload` 统一清理）；`classifyBlueGesture` 手势阈值与 `pick/blue_selection.rs` 保持一致未改动。
- `apps/desktop/ui/src/overlay.test.ts`：同步更新并新增回归断言（前端单测 `59/59 PASS`）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-05-fix\0001-fix-overlay-harden-DPI-scaling-timer-listener-cleanu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-07-fix — 加固安装脚本 `$env:DSH_HOME`、无 BOM UTF-8、退出码与备份重试（`ECO-09`）

### 症状

`install-office-mcp.ps1` 忽略 `$env:DSH_HOME`、多处 `git`/`uv` 未检查 `$LASTEXITCODE` 且用带 BOM 的 `Set-Content -Encoding UTF8` 写 `package.json`；`install-solidworks-mcp.ps1` 硬编码个人路径 `D:\Agent-Studio\...`、向 `cordis.patch.yml` 写入可能带 BOM 的 UTF-8 且缺少写前备份；`install-plugins.ps1` 未检查 `--install-plugins` 退出码、存在拷贝文件锁竞态且不清理 `.old.*` 残留。

### 根因

PowerShell 安装脚本缺少统一无 BOM 写入、原生命令退出码守卫、中性路径参数化与文件拷贝重试/备份机制。

### 改动位置

- `scripts/install-office-mcp.ps1`：新增 `Resolve-DshHome`、`Write-Utf8NoBom`、`Invoke-CheckedCommand`，统一校验原生命令退出码并去除文件原有 UTF-8 BOM。
- `scripts/install-solidworks-mcp.ps1`：移除个人路径与个人仓库硬编码改为参数/环境变量与中性探测，`Upsert-DshSolidWorksPatch` 统一无 BOM UTF-8 写入并在写前生成 `.bak-*-before-solidworks-mcp` 备份，外部注册优先 `pwsh` 并校验退出码。
- `scripts/install-plugins.ps1`：优先定位 `target\release\anything-to-prompt.exe`，新增 `Resolve-CompanionInstallDir`/`Copy-CompanionBinary`（5 次重试 + `.old.*` 清理 + 同路径幂等），校验 `--install-plugins` 退出码并修正 `--ensure-running` 提示。
- `scripts/test-install-scripts.ps1`：原 7 项单测零修改，净增 3 项离线沙盒回归测试（10/10 PASS）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-07-fix\0001-fix-scripts-harden-install-scripts-for-DSH_HOME-UTF-.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-04c — `brandThemes.ts` 查表重构 3/3 收口（`deepseek` + `claude` 迁入 `BRAND_PALETTES`，`UI-16`）并重编 `bar-ui.html`

### 症状

`getBrandTokens` 剩余 `deepseek` 与 `claude` 分支仍内联 220+ 行重复嵌套三元式（`CCN=49`），且 `BRAND_PALETTES` 为 `Partial<Record<...>>` 未覆盖全部四家品牌。

### 根因

余下两家品牌尚未迁入共享调色板配置表，导致 `getBrandTokens` 无法收口为统一查表分派。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：将 `deepseek`/`claude` 迁入 `BRAND_PALETTES` 并收紧类型为完整 `Record<CompanyHarnessId, BrandPaletteDef>`，`getBrandTokens` 收口为 3 分支极简分派（总计 CCN `114 → 3`、`NLOC 630 → 9`、`lizard` 告警 `1 → 0`，40 组 Token 输出与 `BRAND_META` 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04c\0001-refactor-ui-complete-brandThemes-lookup-table-migrat.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚至 `S3-04b` 基线。

---

## v0.12.10+stage3-s3-09-tests — 为 `pick/{process,blue_selection,win32_controls}.rs` 新增测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/pick/process.rs`（475 行）与 `apps/desktop/src-tauri/src/pick/blue_selection.rs`（1,308 行）此前为 0 单元测试覆盖，`pick/win32_controls.rs` 仅含 1 项文案清理单测，缺少修复 `RS-01/02/03` 前的自动化回归护栏。

### 根因

上述底层 Win32 内存探查与蓝线手势模块未建立离线可复现的 characterization 单元测试。

### 改动位置

- `apps/desktop/src-tauri/src/pick/process.rs`：新增 3 项单元测试（源码映射/框架推断、`pid=0`/本进程 PEB CWD、本地 IPv4/IPv6 TCP 监听反查）。
- `apps/desktop/src-tauri/src/pick/blue_selection.rs`：新增 3 项单元测试（蓝线框/套索阈值分类、几何谓词、前景过滤/文本合并与无 UIA 早退路径）。
- `apps/desktop/src-tauri/src/pick/win32_controls.rs`：新增 1 项空 `HWND`/未知类名早退单测；三文件零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-09-tests\0001-test-pick-add-characterization-tests-for-process-blu.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-07-tests — 为 `scripts/install-*.ps1` 新增离线沙盒 Characterization 测试套件

### 症状

`scripts/install-{office-mcp,solidworks-mcp,plugins}.ps1` 此前为 0% 测试覆盖，缺少对 AST 语法、参数契约、`cordis.patch.yml` 幂等 upsert 与缺失路径快速失败行为的自动化回归护栏。

### 根因

PowerShell 安装脚本未建立脱离真实 `~/.dsh` 与用户目录的 `$env:TEMP` 沙盒 characterization 测试脚本。

### 改动位置

- `scripts/test-install-scripts.ps1`（新增）：7 项纯离线 `$env:TEMP` 沙盒单元测试（无外部 Pester 依赖，零生产脚本改动，绝不读写 `~/.dsh`、`%LOCALAPPDATA%\AnythingToPrompt` 或个人盘目录）。
- `docs/CODEBASE_INDEX.md`：目录结构地图登记 `scripts/test-install-scripts.ps1` 与 `apps/desktop/ui/src/overlay.test.ts`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-07-tests\0001-test-scripts-add-offline-characterization-tests-for-.patch`（或删除 `scripts/test-install-scripts.ps1`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-05-tests — 为 `overlay.js` 新增测试先行沙箱 Characterization 单测（`overlay.test.ts`）

### 症状

`apps/desktop/src/overlay.js`（1,245 行）此前为 0% 测试覆盖，缺少对高 DPI 坐标变换、蓝笔手势分类、扫描框去重、会话状态重置与离屏合成截图的自动化回归护栏。

### 根因

Overlay 画布脚本为独立浏览器 IIFE，未建立可在 Node 测试运行器中离线执行的沙箱 characterization 测试。

### 改动位置

- `apps/desktop/ui/src/overlay.test.ts`（新增）：5 项基于 `node:vm` 沙箱与最小 DOM/Canvas stub 的离线 characterization 单测（自动纳入 `run-ui-tests.mjs` 与 `tsconfig.test.json`，零生产代码改动）。
- `docs/CODEBASE_INDEX.md`：目录结构地图登记 `overlay.test.ts` 与 `scripts/test-install-scripts.ps1`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-05-tests\0001-test-overlay-add-characterization-tests-for-overlay..patch`（或删除 `apps/desktop/ui/src/overlay.test.ts`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-04b — `brandThemes.ts` 查表重构 2/3（`antigravity` + `codex` 迁入 `BRAND_PALETTES`，`UI-16`）并重编 `bar-ui.html`

### 症状

`getBrandTokens` 中 `antigravity` 与 `codex` 两段 220+ 行重复嵌套三元式导致圈复杂度仍高达 94，维护成本高。

### 根因

各品牌在 `daylight`/`linear`/`liquid` 与明暗极性下的样式组合逐一硬编码，未抽象共享调色板结构与统一构造器。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：新增 `LightDark<T>`、`BrandPaletteDef`、`BRAND_PALETTES` 的 `antigravity`/`codex` 配置项及 `buildBrandTokens` 共享构造器（CCN `94 → 49`；导出签名与 40 组 Token 输出 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04b\0001-refactor-ui-migrate-antigravity-and-codex-palettes-t.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-06-fix — 统一 `solidworks_com.rs` 1D SafeArray RAII 视图与 UB 防护（`RS-04`）

### 症状

`solidworks_com.rs` 中 `as_bytes`/`as_f64_vec`/`as_bool_vec`/`as_string_vec`/`as_dispatch_vec` 五套 `SAFEARRAY` 解包器直接调用裸 `std::slice::from_raw_parts`，缺失 `SafeArrayGetDim == 1`、`!data.is_null()`、指针对齐、长度溢出校验及 RAII 解锁守卫，COM 返回畸形/多维/空指针数组时存在 Rust slice UB 或 `SafeArrayAccessData` 锁泄漏风险。

### 根因

五处解包逻辑复制粘贴并手动成对调用 `SafeArrayAccessData`/`SafeArrayUnaccessData`，未通过统一校验边界与 RAII 封装集中防守。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`：引入 `SafeArrayGetDim`，新增 `safearray_1d_len` / `checked_slice` / RAII `SafeArrayView`，将 5 个解包方法统一收敛至 `SafeArrayView::lock_1d` + `view.as_slice`（消除全部 9 处裸 `from_raw_parts` 与 5 处手动解锁），并新增 `safearray_1d_len_and_checked_slice_safety_guards` 与 `safearray_rejects_multidimensional_arrays` 两项单测（保留 Patch 1 全部 7 项单测零修改）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-06-fix\0001-fix-solidworks-com-unify-1D-SafeArray-access-with-RA.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚至 Patch 1 测试基线。

---

## v0.12.10+stage3-s3-03-fix+scr-08 — 修复 `apps/vision-sidecar` 档位/点提示/后端校验/原子下载与脚本健壮性（`ECO-02/03/12b`）并落地 `SCR-08`

### 症状

1. `apps/vision-sidecar/` 在 `--tier lite` 仍下载需 PyTorch 的 `icon_detect.pt` 导致推理空转；`/segment/boxes` 静默丢弃 `req.points` 且 ONNX 失败时重复执行两次；`available_backends` 漏检 `mobile_sam_decoder.onnx`/空 `florence2-*` 目录/`ultralytics`；`/health` 未加锁读 `mgr.loaded`；`_get_florence2` 在 `transformers 4.x` 使用 `dtype=` 且吞异常。
2. `download_models.py` 使用非原子下载且拷贝后残留双份嵌套权重目录；`setup_env.ps1` 未检查原生命令 `$LASTEXITCODE`、自拷贝不幂等且手写包列表与 `pyproject.toml` 易漂移；`pyproject.toml` 漏声明 `pydantic` 依赖。

### 根因

Sidecar 脚本、模型下载器、依赖清单与 FastAPI 推理管理层缺少跨档位依赖对齐、原子落盘封装、参数透传、显式依赖声明及错误可观测性护栏。

### 改动位置

- `apps/vision-sidecar/server.py`（Patch 2a）：补齐 `available_backends` 对 `mobile_sam_decoder.onnx` / `cv2` / `florence2` 完整文件 / `ultralytics` 校验；将 `req.points` 透传并在 ONNX/SAM2 过滤框内正样本点参与推理；移除 ONNX 失败重复调用；`/health` 经 `loaded_model_names()` 持锁读状态；`_get_florence2` 优先 `torch_dtype` 且异常记 `logger.warning`。
- `apps/vision-sidecar/download_models.py`（Patch 2b）：`--tier lite` 仅下 MobileSAM ONNX 并消除 `--tier all` 重复下载；新增仅挂 `HTTPSHandler`/重定向/错误处理的 `_build_https_opener()` 与 `_download_https_to_file()`（强校验 `https://`、流式写 `.tmp` 并 `os.replace` 原子落盘，失败自动删 `.tmp`）；新增 `_land_file_atomically()` 清理冗余嵌套子目录。
- `apps/vision-sidecar/setup_env.ps1` & `apps/vision-sidecar/pyproject.toml`（Patch 2a + `SCR-08`）：新增 `Invoke-Checked`/`Copy-IfDifferent`/可选 `-BaseDir`；`pyproject.toml` 显式声明 `pydantic>=2.0.0`（保留 `0.9.1` 版本不动）并由 `setup_env.ps1` 优先经 `uv pip install -r pyproject.toml` 安装防漂移。
- `apps/vision-sidecar/tests/test_server.py` & `test_download_models.py`：同步更新与扩充断言锁定全部新契约（10/10 PASS）。

### 回滚方法

按逆序还原 `apps/vision-sidecar/pyproject.toml` 与 `setup_env.ps1` 的 `SCR-08` 改动，再执行 `git apply -R` 回滚 Patch 2b（`0001-fix-vision-sidecar-align-lite-tier-downloads-and-use.patch`）与 Patch 2a（`0001-fix-vision-sidecar-fix-server-points-backends-lock-l.patch`），还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-04a — `brandThemes.ts` 查表重构 1/3（`terminal` + `neumorphism` 极性表抽取，`UI-16`）并重编 `bar-ui.html`

### 症状

`apps/desktop/ui/src/brandThemes.ts` 中 `getBrandTokens` 圈复杂度高达 `CCN=114`（`NLOC=630`，全仓 Top 19 热点），`terminal` 与 `neumorphism` 分支内联大量重复 `isLight` 三元判断。

### 根因

明暗双极性样式对象与阴影配置直接散落在主函数条件分支中，未沉淀为静态极性配置表与复用构造器。

### 改动位置

- `apps/desktop/ui/src/brandThemes.ts`：引入 `PolarityPair<T>`、`TERMINAL_BASE_TOKENS`、`NEUMORPHISM_PALETTES` 及 `buildTerminalTokens`/`buildNeumorphismTokens` 私有辅助函数，`getBrandTokens` 精简为分派调用（CCN `114 → 94`；导出签名与 40 组 Token 输出 100% 深度等价）。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-04a\0001-refactor-ui-extract-terminal-and-neumorphism-theme-l.patch`，还原本条记录并执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-06-tests — 为 `solidworks_com.rs` 新增 SafeArray/VariantGuard 测试先行 Characterization 单测

### 症状

`apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`（2,724 行、27 处 `unsafe`）此前为 0 单元测试覆盖，缺少对 `VariantGuard` 标量与 5 套 `SAFEARRAY` 解包行为的自动化回归护栏。

### 根因

模块未建立脱离 SolidWorks 外部进程的离线本地 OLE `SAFEARRAY` characterization 测试，直接重构易引入行为漂移。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/solidworks_com.rs`：末尾新增 `#[cfg(test)] mod tests`，含 7 项基于本地 Win32 OLE `SafeArrayCreateVector` 的离线 characterization 单元测试（覆盖 `round_dec`/`is_com_busy_hresult`、`VariantGuard` 标量/空指针、以及 `as_bytes`/`as_f64_vec`/`as_bool_vec`/`as_string_vec`/`as_dispatch_vec`），零生产代码改动。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-06-tests\0001-test-solidworks-com-add-SafeArray-and-VariantGuard-c.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-14-15 — 外向/规范文档对齐实态（`S3-14`）与历史纯文本文档归档（`S3-15`）

### 症状

1. `README.md` / `README_EN.md` 仍停留 `v0.12.9` 与旧 `BitBlt` 描述，Quick Start 首步写根目录 `npm ci`（根无 `package-lock.json` 直接失败），且宣传了当前 Gen-3 前端未接线的全盘瞬时搜索入口；`harnesses/README.md` 仍描述已退役的 `ui.js` 与三级级联菜单；`docs/ADAPTER_PLUGIN_SPEC.md` 宣称的设置面板插件 GUI 在 Gen-3 不存在；`docs/CODEX_INTEGRATION_BOUNDARY.md` 第五节仍称已修复的幽灵工作区“尚未解决”；`docs/ADR.md` `ADR-014` 漏记 `ZeroWdaMagnifier`；`docs/CODEBASE_INDEX.md` 含死符号 `QuickSearchEngine`、标题“8 条”实为 9 条且漏索引多处目录；`AGENTS.md` L10/L21/L35 存在路径与版本/构建命令描述偏差。
2. `docs/ANTI_AMNESIA_HANDOFF.md`（会话备忘）及 8 份已完结纯文本审计/计划/需求/缺陷报告散落 `docs/` 根目录，干扰新开发者与 Agent 检索。

### 根因

版本演进至 `v0.12.10`（跨平台构建底座、UIA6 两阶段拾取、Zero-WDA 实时液态玻璃）与 Gen-3 架构收敛后，外向文档与历史归档未同步整理。

### 改动位置

- `S3-14` 文档实态对齐：`README.md`、`README_EN.md`、`harnesses/README.md`、`docs/CODEX_INTEGRATION_BOUNDARY.md`、`docs/ADAPTER_PLUGIN_SPEC.md`、`docs/FONT_LICENSES.md`、`docs/ADR.md`（修订 `ADR-014` 补记 `ZeroWdaMagnifier`）、`docs/CODEBASE_INDEX.md`（修 `SearchEngine` / 9 条铁律 / 补全目录树）、`AGENTS.md`（仅修正 L10 模板链接、L21 版本清单与 L35 `npm run build` 事实描述，不动缺陷流程与门禁规则）。
- `S3-15` 历史文档 `git mv` 归档：`docs/ANTI_AMNESIA_HANDOFF.md` → `docs/archive/ANTI_AMNESIA_HANDOFF.md`；其余 8 份纯文本完结文档按类归档至 `docs/archive/{audits,plans,requirements,bug-reports}/`（并修正 `REQUIREMENTS_v0.12.9_capsule_and_handle.md` 相对图片链接）。

### 回滚方法

使用 `git mv` 将 `docs/archive/` 下 9 份文件移回 `docs/` 根目录，并还原 `README.md`、`README_EN.md`、`harnesses/README.md`、`AGENTS.md`、`docs/{ADR,CODEBASE_INDEX,CODEX_INTEGRATION_BOUNDARY,ADAPTER_PLUGIN_SPEC,FONT_LICENSES,FIX_HISTORY}.md` 的改动后执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-02 — 修复 Everything 1.5a 窗口类名探测被 1.4 失败提前短路（`RS-07`）

### 症状

用户仅运行 Everything 1.5a（未安装 Everything 1.4）时，`everything_ipc::find_everything_ipc_hwnd` 始终返回 `None`，导致 Everything 1.5a IPC 探测 100% 失效。

### 根因

`find_everything_ipc_hwnd` 遍历 1.4 与 1.5a 窗口类名时对第一次 `FindWindowW` 使用 `.ok()?`，当 1.4 窗口不存在返回 `Err` 时直接提前返回 `None`，从未进入第二轮 1.5a 类名探测。

### 改动位置

- `apps/desktop/src-tauri/src/everything_ipc.rs`：新增内部常量 `EVERYTHING_IPC_WINDOW_CLASSES` 与纯辅助函数 `find_first_valid_hwnd`，重写 `find_everything_ipc_hwnd` 在失败或空句柄时继续回退探测 1.5a；新增 `falls_back_to_everything_15a_when_14_lookup_errors_or_null` 与 `prefers_14_when_present_and_returns_none_when_all_fail` 两项单元测试（公开签名保持不变）。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-02\0001-fix-everything-ipc-continue-probing-1.5a-window-clas.patch`，还原本条记录并执行 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-01 — 清理已核验 Class A/B 死代码（`LiquidGlassSvgDefs.tsx`、`tools/ui_overlap_gate.py`、`pick/mod.rs`）并重编 `bar-ui.html`

### 症状

前端组件 `LiquidGlassSvgDefs.tsx` 存在未使用的解构变量 `backdropEl`（`TS6133`）、`tools/ui_overlap_gate.py` 存在冗余 `import math`、Rust `pick/mod.rs` 残留被 `#[allow(dead_code)]` 抑制告警的废弃私有函数 `sample_uia_grid_in_rect`。

### 根因

历史桌面透明折射重构与 UIA 网格探测方案演进后遗留未清理的局部绑定、导入与死函数。

### 改动位置

- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：移除第 206 行未使用的解构变量 `backdropEl`。
- `tools/ui_overlap_gate.py`：移除第 9 行未使用的 `import math`。
- `apps/desktop/src-tauri/src/pick/mod.rs`：删除原第 2606–2672 行零调用私有死函数 `sample_uia_grid_in_rect`。
- `apps/desktop/src/bar-ui.html`：执行 `npm run build` 重新生成单文件 UI 产物。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-01\0001-chore-debt-remove-verified-dead-code-in-S3-01.patch`，还原本条记录并重新执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage3-s3-03-tests — 为 `apps/vision-sidecar` 新增测试先行 Characterization 测试套件

### 症状

`apps/vision-sidecar/`（`server.py` 与 `download_models.py`）此前为 0% 测试覆盖，缺少对 HTTP 接口契约、多后端探测及权重下载落盘行为的自动化回归护栏。

### 根因

本地视觉 Sidecar 模块未建立离线可运行的 pytest characterization 测试套件，直接修改易引入未知回归。

### 改动位置

- `apps/vision-sidecar/tests/test_server.py`（新增）：mock `ort`/`torch`/`cv2` 锁定未改动 `server.py` 现有行为（`/health`、`/unload`、`available_backends`、`/segment/boxes`、`/detect/ui_icons` 缺依赖行为与 mock YOLO 过滤/排序）。
- `apps/vision-sidecar/tests/test_download_models.py`（新增）：零网络 mock 锁定 `download_omniparser_v2`/`download_mobilesam_onnx`/`download_sam2`/`download_florence2` 落盘与幂等跳过契约及 `--tier lite` 基线行为。
- `docs/CODEBASE_INDEX.md`：在目录结构地图登记 `apps/vision-sidecar/` 与 `apps/vision-sidecar/tests/`。

### 回滚方法

在工作区执行 `git apply -R C:\Users\Zegel\AppData\Local\Temp\atp-slices\S3-03-tests\0001-test-vision-sidecar-add-characterization-tests-for-s.patch`（或删除 `apps/vision-sidecar/tests/test_server.py` 与 `apps/vision-sidecar/tests/test_download_models.py`），并还原 `docs/CODEBASE_INDEX.md` 与本条记录即可完整回滚。

---

## v0.12.10+stage2-s2-4 — 门禁脚本加固（消除 DEP0190、G1 顶条模板强校验、G1/G3 扩域、G5a 双 tsconfig 与 UI 产物新契约/配置 mtime 守卫）

### 症状

1. 在 Windows 下运行 `npm run gate` 时，`scripts/verify-completion-gate.mjs` 使用 `spawnSync(..., { shell: true })` 触发 Node `[DEP0190]` 安全弃用告警。
2. `G1` 仅全文检索 `FIX_HISTORY.md` 四段标题而未校验顶条是否合规，导致顶部新记录若写成英文非标准格式仍侥幸通过；`G1` 死链检查与 `G3` 变更集检查遗漏 `adapter-registry/`、`apps/vision-sidecar/`、`tools/`；`G5a` 未与 `npm run lint` 对齐校验 `tsconfig.test.json`。
3. `scripts/verify-ui-bundle.mjs` 未覆盖 `index.html` / `vite.config.ts` / `package.json` 的 mtime 变更，也未校验方案 A 实时流（`atpbackdrop` / `__ATP_BACKDROP_PING__`）、会话退场（`session-dispose-btn`）契约标记及体积预算告警。

### 根因

1. `verify-completion-gate.mjs::runCmd` 无条件在 Windows 下传 `shell: true`；`G1`/`G3`/`G5a` 规则停留在早期仓库结构。
2. `verify-ui-bundle.mjs` 仅递归扫描 `apps/desktop/ui/src/`（且排除规则只匹配 `.test.ts` 未覆盖 `.test.tsx`），标记清单停留在 v0.12.9；`run-ui-tests.mjs` 对 `--flag value` 空格参数的显式文件判定偏宽。

### 改动位置

- `scripts/verify-completion-gate.mjs`：
  - `runCmd` 改为直接执行 `process.execPath` / `npm_execpath`（缺失时用 `ComSpec /d /s /c npm`）与原生 `git`/`cargo`（全面去除 `shell: true`，消除 `[DEP0190]`）；
  - `G1` 新增提取 `docs/FIX_HISTORY.md` 首个 `## ` 顶条并强制校验全部四个中文字段（`### 症状` / `### 根因` / `### 改动位置` / `### 回滚方法`）；死链扫描前缀扩展至 `adapter-registry/` 与 `tools/`；
  - `G3` `codeChanged` / `structuralChanged` 扩展覆盖 `adapter-registry/`、`apps/vision-sidecar/`、`tools/` 及 `apps/desktop/ui/tsconfig*.json`；
  - `G5a` 扩展为同时校验 `apps/desktop/ui/tsconfig.json` 与 `apps/desktop/ui/tsconfig.test.json`。
- `scripts/verify-ui-bundle.mjs`：
  - `REQUIRED_MARKERS` 增补 `atpbackdrop`、`__ATP_BACKDROP_PING__`、`session-dispose-btn`（共 14 项）；
  - `EXTRA_MTIME_INPUTS` 纳入 `apps/desktop/ui/{index.html,vite.config.ts,package.json}`，并支持排除 `.test.tsx`；
  - 新增 `BUNDLE_SIZE_WARN_BYTES = 2 MiB` 体积预算告警输出。
- `scripts/run-ui-tests.mjs`：修正 `hasExplicitFiles` 判定，仅当非 `-` 参数匹配测试文件后缀或真实路径时才跳过自动发现，避免 `--test-name-pattern <val>` 误跳过发现。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-007`）：同步门禁与防漂移校验规则说明。

### 回滚方法

还原 `scripts/verify-completion-gate.mjs`、`scripts/verify-ui-bundle.mjs`、`scripts/run-ui-tests.mjs` 及对应活文档改动，再执行 `npm run gate` 即可回滚。

---

## v0.12.10+stage2-s2-3 — 核心边界串行加固（对齐/原子配置/托盘复显/配置竞态/全舞台守卫/STA 弹窗与模态引用计数/Overlapped 管道超时/tauriBridge 契约与单测）

### 症状

1. `win32_util::current_user_sid_string` 将 `Vec<u8>`（1 字节对齐）强转为 `*const TOKEN_USER` 存在潜在对齐 UB；`config.rs::AppConfig::save` 直接 `fs::write` 覆盖 `config.json` 无崩溃原子性，且 `show_tray_icon` 字段注释误写默认 `false`。
2. `lib.rs` 存在多项核心边界运行时缺陷：关闭再开启 `show_tray_icon` 后托盘图标永久消失（`RS-08`）；`harness_register_workspace` 与 `reload_config` 从磁盘重读后整块覆写内存 `shared.config` 引发配置竞态覆盖（`RS-09`）；`bar_report` `"layout"`/`"plugin_not_loaded"` 漏掉全舞台守卫可误触 `SetWindowRgn`，且 `is_control_invocation` 漏列 `--dev-pick-lasso` 致误提权（`RS-11`）；原生文件/目录弹窗在 Tokio 复用线程初始化 STA 易遇 `RPC_E_CHANGED_MODE`，`NativeModalGuard` 缺少引用计数且关闭时未调用 `raise_overlay_topmost_if_visible`（`RS-13`）；`harness_dispose_session` 残留 3 处 GUI 不可见的 `eprintln!`（`RS-26`）。
3. `broker.rs::OneshotReadPipe::accept_and_read` 同步阻塞无超时，中权 Broker 崩溃会导致读线程永久挂死；`harness_sync.rs::run_antigravity_sidecar_cli` 线程创建失败会泄漏已接受管道句柄（`RS-10`）。
4. `tauriBridge.ts` 缺少 `Window.__ATP_BACKDROP_PING__` 声明、`__DSB_DOCK_STATE__` 签名与 `lib.rs:840` 单对象负载失配，且 0% 单测覆盖（`DOC-06b` / `UI-23b`）。

### 根因

1. `win32_util.rs` 未按 `usize` 对齐分配 `GetTokenInformation` 缓冲；`config.rs::save` 未使用同目录临时文件 + `MoveFileExW` 原子替换。
2. `lib.rs` 中托盘复开分支未调用 `t.set_visible(true)`；配置变更与重载未以 `shared.config` 互斥锁为单一真源串行化；`bar_report` 两处旧布局调用未复用 `window::is_full_stage_bar_active()`；弹窗未隔离至独立短生命周期 STA 线程，模态降层守卫用单一布尔开关代替引用计数。
3. `broker.rs::create_oneshot_read_pipe` 未启用 `FILE_FLAG_OVERLAPPED` 与 `WaitForSingleObject`/`CancelIoEx` 超时取消；`harness_sync.rs` 用 `let _ = spawn(...)` 吞掉了 `Err` 分支句柄清理。
4. `tauriBridge.ts` `Window` 全局类型未随方案 A 与单对象 dock 推送同步更新，且缺少自动化契约单测。

### 改动位置

- `apps/desktop/src-tauri/src/win32_util.rs`：`aligned_usize_words_for_bytes` + `current_user_sid_string` 改为 `Vec<usize>` 对齐缓冲并校验最小结构体长度；新增 4 项单元测试（对齐/宽字符/空 HWND/当前 SID）。
- `apps/desktop/src-tauri/src/config.rs`：修正 `show_tray_icon` 注释；新增 `save_to_path` / `atomic_replace_file`（同目录临时文件 `sync_all()` + Win32 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`，失败自动删临时文件）；新增 3 项默认值、兼容反序列化与原子替换单测。
- `apps/desktop/src-tauri/src/lib.rs`：
  - `TrayVisibilityAction` / `resolve_tray_visibility_action` + `app_update_settings`（`RS-08`）：复开托盘时调用 `t.set_visible(true)` 并刷新状态；
  - `register_custom_workspace_in_config` + `harness_register_workspace` + `handle_pipe_control_command("reload_config")`（`RS-09`）：统一在 `shared.config` 持锁区间读写，消除并发覆盖；
  - `should_apply_legacy_bar_layout` + `bar_report` + `is_control_cli_invocation`（`RS-11`）：全舞台阻断旧布局 `SetWindowRgn`，将 `--dev-pick-lasso`/`--dev-draft`/`--dev-single-ctrl-close` 纳入控制调用防误提权；
  - `run_on_fresh_sta_thread` + `pick_folder_dialog_blocking` / `pick_files_dialog_blocking` + `NATIVE_MODAL_TOPMOST_DEPTH` / `modal_refcount_acquire` / `modal_refcount_release` / `NativeModalGuard`（`RS-13`）：弹窗改用独立干净 STA 线程，模态守卫改 `AtomicUsize` 引用计数并在归零时调用 `window::raise_overlay_topmost_if_visible()`；
  - `harness_dispose_session`（`RS-26`）：3 处 `eprintln!` 改为 `log::info!` / `log::warn!`；
  - 新增 6 项回归单测覆盖上述全部逻辑与 MTA→STA 线程隔离。
- `apps/desktop/src-tauri/src/broker.rs`：`create_oneshot_read_pipe` 启用 `FILE_FLAG_OVERLAPPED` + 原子序号防重名；新增 `OverlappedPipeReader`（完整 Win32 `OVERLAPPED` `ReadFile` 实现 `std::io::Read`）与 `OneshotReadPipe::accept_and_read_timeout`（默认 30s 超时 + `CancelIoEx` 安全回收）；新增超时与流式读取 2 项回归单测。
- `apps/desktop/src-tauri/src/harness_sync.rs`：新增 `close_pipe_handle_on_spawn_error` 在 `run_antigravity_sidecar_cli` 线程创建失败时断开并关闭管道句柄；新增 1 项回归单测。
- `apps/desktop/ui/src/tauriBridge.ts` & `apps/desktop/ui/src/tauriBridge.test.ts`（新增）& `apps/desktop/src/bar-ui.html`（重编）：新增 `DockStatePushPayload`、`Window.__ATP_BACKDROP_PING__` 与单对象 `Window.__DSB_DOCK_STATE__` 声明；抽取内部 `getTauriInvoke()` 保障无 `window` 环境安全；新增 6 项前端单测锁定 DTO → `HarnessMatrixDef` 映射与 IPC 契约。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-001`、`ADR-010`）：同步更新边界与测试索引。

### 回滚方法

还原 `win32_util.rs`、`config.rs`、`lib.rs`、`broker.rs`、`harness_sync.rs`、`tauriBridge.ts`、`bar-ui.html` 及活文档改动并删除 `apps/desktop/ui/src/tauriBridge.test.ts`，重新执行 `npm run build` 与 `npm run gate` 即可完整回滚。

---

## v0.12.10+stage2-s2-2 — 升级 rusqlite 修复 SQLite CVE、移除 remote.json 废弃 dsh-native 并补齐四端命令守卫

### 症状

1. `apps/desktop/src-tauri/Cargo.lock` 中 `rusqlite@0.32.1` 捆绑 `libsqlite3-sys@0.30.1`（C SQLite < 3.54.0），命中活跃 Windows 编译期安全通告 `RUSTSEC-2026-0459` / `CVE-2026-119375`（恶意 `-wal` 文件页大小不匹配导致页缓存未初始化内存暴露）。
2. `apps/desktop/src-tauri/capabilities/remote.json` 仍向已停用的 Gen-2 窗口 `dsh-native` 授予 79 个后端命令权限，同时缺失 7 个最新命令导致与 `lib.rs` / `build.rs` / `local.json` 四端清单漂移；`lib.rs` 权限守卫单测仅检查 `harness_*` 与单项 `harness_dispose_session`，未能拦截漂移。

### 根因

1. `apps/desktop/src-tauri/Cargo.toml` 锁定 `rusqlite = "0.32"`，停留在未包含 SQLite `3.54.x` 修复的 `libsqlite3-sys@0.30.1`。
2. `capabilities/remote.json` 未随 Gen-3 全舞台演进移除 `dsh-native`，且 `lib.rs::tests::all_tauri_commands_registered_in_build_manifest_and_local_capability` 仅做局部子串检查。

### 改动位置

- `apps/desktop/src-tauri/Cargo.toml` & `apps/desktop/src-tauri/Cargo.lock`（`SCR-02`）：将 `rusqlite` 从 `0.32` 升级至 `0.41`（解析 `rusqlite@0.41.1` + `libsqlite3-sys@0.39.1` 捆绑 SQLite `3.54.1`），0 行业务调用代码改动；`osv-scanner` 复扫确认 `RUSTSEC-2026-0459` / `CVE-2026-119375` 已彻底消除。
- `apps/desktop/src-tauri/capabilities/remote.json`（`SCR-06`）：移除已停用窗口 `dsh-native`（保留 `["bar"]`），并补齐缺失的 7 条命令权限使四端 86 命令保持一致；`remote.urls`（`127.0.0.1:*`/`localhost:*`）与命令白名单收窄因潜在本地开发/DSH 消费者属产品决策，保持不变并登记进 ROADMAP 待决策。
- `apps/desktop/src-tauri/src/lib.rs`（`tests::all_tauri_commands_registered_in_build_manifest_and_local_capability`）：改为基于精确集合解析校验 `generate_handler!`、`build.rs` `AppManifest::commands`、`capabilities/local.json` 与 `capabilities/remote.json` 全部 86 条命令双向 1:1 一致，并断言 `remote.json` 不含 `dsh-native`。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-011`）：同步四端命令守卫单测与 `remote.json` 移除 `dsh-native` 说明。

### 回滚方法

还原 `apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/Cargo.lock`、`apps/desktop/src-tauri/capabilities/remote.json`、`apps/desktop/src-tauri/src/lib.rs` 测试函数及对应活文档改动，再执行 `cargo test --lib --manifest-path apps/desktop/src-tauri/Cargo.toml` 即可回滚。

---

## v0.12.10+stage2-s2-1 — 构建与测试底座跨平台化、依赖版本锁定与测试 TS 类型校验

### 症状

1. 在 Windows 默认 `cmd.exe`（`npm config get script-shell` 为 `null`）下执行 `npm run postinstall`、`npm run dev`、`npm run build` 或 `apps/desktop/ui` 的 `npm run build:single` 直接因 POSIX 语法报错失败。
2. `npm run test` 依赖 `npx --yes tsx` 联网解析并硬编码 5 个测试文件，新增 `*.test.ts` 易漏跑且离线不可控；`@assistant-ui/react` 与 `@assistant-ui/react-markdown` 使用浮动 `"latest"` 版本。
3. `npm run lint`（`tsc --noEmit`）因 `tsconfig.json` 排除 `*.test.ts` 而完全跳过测试文件类型检查。

### 根因

1. 根 `package.json`（`postinstall`/`dev`/`build`）使用了 `[ -x ... ]`、`cp`、`rm -rf`，`apps/desktop/ui/package.json`（`build:single`）使用了 `SINGLE_FILE=1 vite build`，均不兼容 Windows `cmd.exe`。
2. 根 `package.json` 未将 `tsx` 固定为本地 `devDependencies`，且未自动扫描 `apps/desktop/ui/src/**/*.test.{ts,tsx}`；`apps/desktop/ui/package.json` 将 `@assistant-ui/react*` 写为 `"latest"`；测试文件缺少独立的 `tsconfig.test.json` 检查配置。

### 改动位置

- `scripts/build-ui-bundle.mjs`（新增）：提供跨平台 `ensure-deps` / `dev` / `build-single` / `build` 子命令，直接通过 Node `spawnSync` 注入 `SINGLE_FILE=1` 调用本地 Vite、拷贝 `apps/desktop/src/bar-ui.html` 并清理 `apps/desktop/ui/dist/`。
- `scripts/run-ui-tests.mjs`（新增）：自动递归发现 `apps/desktop/ui/src/**/*.test.{ts,tsx}`，直接调用本地 `apps/desktop/ui/node_modules/tsx/dist/cli.mjs --test`（零 `npx` 联网）。
- `package.json`：`postinstall`、`dev`、`build` 切换至 `scripts/build-ui-bundle.mjs`；`test` 切换至 `scripts/run-ui-tests.mjs`；`lint` 同时校验 `apps/desktop/ui/tsconfig.json` 与 `apps/desktop/ui/tsconfig.test.json`。
- `apps/desktop/ui/package.json` & `apps/desktop/ui/package-lock.json`：
  - `SCR-04`：`@assistant-ui/react` 锁定为 `^0.15.38`、`@assistant-ui/react-markdown` 锁定为 `^0.14.26`，锁文件解析版本与完整性完全未变；
  - `SCR-03`：新增本地 `devDependencies` `"tsx": "^4.23.15"`（对齐原 `npx` 实测版本 `4.23.15`，锁文件仅新增 `tsx@4.23.15` 及其嵌套 `esbuild@0.28.2` 平台可选包）；
  - `SCR-01`：`build:single` 改为 `node ../../../scripts/build-ui-bundle.mjs build-single`。
- `apps/desktop/ui/tsconfig.json`、`apps/desktop/ui/tsconfig.test.json`（新增）、`apps/desktop/ui/types/node-test.d.ts`（新增）：为 `*.test.{ts,tsx}` 启用独立 `tsc --noEmit` 类型校验，不污染生产包与 `src/` 目录。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（`ADR-006`）：同步新脚本与构建/测试边界说明。

### 回滚方法

删除新增的 `scripts/build-ui-bundle.mjs`、`scripts/run-ui-tests.mjs`、`apps/desktop/ui/tsconfig.test.json`、`apps/desktop/ui/types/node-test.d.ts`，恢复 `package.json`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json`、`apps/desktop/ui/tsconfig.json` 及文档改动后在 `apps/desktop/ui` 运行 `npm install` 即可回滚。

---

## v0.12.9+bg-dwell-1s-no-ppt-filter (2026-12-05): Remove non-CAD background hard filters; 1s dwell before blue box

- **Symptom**: Full-slide PPT/WPS graphics and loading-window slide areas were silently filtered out as background; 0.5s dwell was too short.
- **Root Cause**: `office.rs` dropped `>=85%/88%` textless shapes; `pick/mod.rs` returned `None` during PPT COM `Loading` and set `ignore_bg = true` outside slide; `overlay.js`/`lib.rs` used 500ms/480ms dwell.
- **Changes**:
  - `apps/desktop/src/overlay.js`: `BG_DWELL_MS=1000`, `BG_RING_SHOW_AFTER_MS=100` (minimal cursor progress ring while dwelling; blue highlight box only appears at 1s).
  - `apps/desktop/src-tauri/src/lib.rs`: `BG_DWELL_UNLOCK_MS=980`.
  - `apps/desktop/src-tauri/src/pick/adapters/office.rs`: added `is_ppt_full_slide_backdrop`, `PptHoverHit.is_background`, `PptElementPickResult.slide_area_ratio`; removed hard background-shape drops in hover, tap COM, and drag filter; classified >=85% textless plates and empty slide area as `Background` (1s dwell).
  - `apps/desktop/src-tauri/src/pick/office_flow.rs`: `try_execute_office_tap_pick` accepts `allow_background` and gates full-slide textless PPT backdrops on 1s dwell.
  - `apps/desktop/src-tauri/src/pick/mod.rs`: restricted `ignore_bg` exclusively to CAD 3D apps (`should_ignore_background_for_app`), removed `OutsideSlideChrome` `ignore_bg=true`, allowed `PptHoverLookup::Loading` and non-CAD `UiaPolicy::Forbidden` 1s background dwell, and updated 1s dwell toast/comments.
  - `apps/desktop/src-tauri/src/pick/adapters/office.rs` & `office_flow.rs`: aligned Step 2 `$slide.Shapes` foreground-over-backdrop priority, removed drag PowerShell `$isBg` select/score filter, added `cached_ppt_slide_at` for exact `slide_rect` blank-slide 1s background pick.
  - `apps/desktop/src-tauri/src/pick/profile.rs`: synced `enforce_hard_invariants` `ignore_background` to `should_ignore_background_for_app` single source of truth.
- **Rollback**: Revert `BG_DWELL_MS`/`BG_DWELL_UNLOCK_MS` to `500`/`480` and restore the above functions in `office.rs`, `office_flow.rs`, and `pick/mod.rs`.

---

## v0.12.9+wps-office-hover-preview — 修复 WPS/Office 拾取悬停仅在顶部 Ribbon 出现蓝框、幻灯片/母版元素与侧栏无悬停框

### 症状

在 WPS 演示（`PP12FrameClass` / `wps.exe`）及 Office 拾取模式下移动鼠标，只有窗口最上方约 `104px` 以内的标签/菜单区域会实时显示蓝色悬停高亮框；下半截 Ribbon 命令按钮、右侧「美化助手」内嵌 CEF 面板与纯 Qt 侧栏、最右侧竖排图标栏、底部状态栏以及幻灯片内部元素（含母版/版式元素）、左侧缩略图栏与底部备注栏在悬停时全部无蓝框。

### 根因

1. **Chrome 与文档画布误判**：`office::detect_office_canvas_at` 原先仅用固定 `104px` 顶部阈值判定画布，误把 WPS 下半截 Ribbon、右侧 CEF/Qt 侧栏、最右竖排图标条与底部状态栏判为 `in_canvas = true`。
2. **PPT 画布悬停直接短路**：`pick/mod.rs` 对 `in_canvas == true` 直接返回 `None`，屏蔽了幻灯片/母版元素悬停与缩略图/备注栏回落。
3. **粗粒度 Qt UIA 容器与子带视觉切分缺失**：WPS Qt5 外壳仅暴露整条粗容器或无 UIA。

### 改动位置

- `apps/desktop/src-tauri/src/pick/adapters/office.rs`：子窗口几何分区与 8 类语义子带（`OfficeChromeZone`、`derive_office_chrome_subband`、`find_office_layout_rects`、`is_point_in_office_document_canvas`、`is_wps_office_exe`、`ppt_com_prog_ids_for_exe`）；高 DPI 物理投影的非阻塞只读 PPT 悬停缓存（`resolve_ppt_hover_slide_rect`、`project_ppt_pt_box_to_screen`、`hit_test_ppt_hover_shapes`、`is_point_outside_cached_ppt_slide`、`lookup_or_refresh_ppt_hover_at`、`invalidate_ppt_hover_cache`）；`pick_ppt_element_com` 增加母版/版式降级拾取与 `>=88%` 空白底板过滤；新增 4 项单测。
- `apps/desktop/src-tauri/src/pick/hitmap.rs`：新增 `classify_subband_cache_decision` 与 `lookup_or_build_static_visual_subband`（窗口缩放即时重建、650ms 缝隙防抖、采样哈希切页感知）及单测。
- `apps/desktop/src-tauri/src/pick/mod.rs`：新增 `should_drill_coarse_uia_element_into_office_subband`、`should_replace_coarse_uia_with_subband_entry`、`inspect_office_subband_visual_at`，在 `inspect_hover_at_with_context` 接入 PPT 悬停缓存与 `Element/Background/None` 全路径子带兜底，保持 Word/Excel 画布无干扰与 SolidWorks 零 UIA 路径不变，并补充单测。
- `apps/desktop/src-tauri/src/pick/office_flow.rs`：PPT 点击通过 `is_point_outside_cached_ppt_slide` 毫秒级跳过画布外侧慢速 COM，点击/拖拽均刷新缓存并透传 `exe_name`。

### 回滚方法

恢复上述 4 个 Rust 文件及本条日志即可完整回滚。

---

## v0.12.9+multimon-resize-ghost-liquid-legibility — 修复跨 DPI 副屏竖版溢出无法底边缩放、跨屏隐藏残影及液态玻璃黑白分界可读性

### 症状

1. 从 100% DPI 主屏（`1920x1080` DIP）切到 125% DPI 副屏（`1536x864` DIP，可用高度 `816` DIP）双击 `Ctrl` 唤出竖版悬浮窗后，面板过高并溢出任务栏/顶边，底部缩放热区被压在任务栏下方无法拖拉缩小。
2. 跨不同 DPI 屏幕来回拖拽、调整尺寸并收起后，屏幕上残留一条左边缘笔直裁切、右侧可见 `↺ 📌 ×` 的悬浮窗垂直残影。
3. 液态玻璃深色模式下窗口跨黑白混合背景（左白网页、右深界面）时，纯白区域穿透后的浅色文字与输入框占位符对比度过低发糊。

### 根因

1. `DesktopBarApp.tsx` 将持久化 `verticalHeight`（如 `860px`）未经工作区钳位直接传给 `DockMotionShell` 与 `SchemeVerticalDock`，且 `FourSchemes.tsx` 仅用 `calc(100vh - 40px)` 未扣除任务栏、上下边距与顶部三段把手安全区；`DockMotionShell.tsx::startResize` 使用未钳位 `heightPx` 作为起点导致缩放起手跳变。
2. `DockMotionShell.tsx` 收起时仅将 `opacity` 置 `0` 且保留 `visibility: visible` 与 `willChange: "transform, opacity"`；同时 `window.rs::sync_stage_geometry_hwnd` 跨同物理分辨率（`1920x1080`）不同 DPI（`96 -> 120`）切屏后未强制 `RedrawWindow(..., RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME)`，叠加 `LiquidGlassSvgDefs.tsx` 隐藏时未清 `<canvas>`，触发 Chromium DirectComposition 局部脏矩形交换（partial-swap）残留旧位置切片。
3. 在 `isolation: isolate` 堆叠上下文中，`.liquid-refract-backdrop`（`z-index: -1`）内的不透明实时 `<canvas>` 盖住了外壳自身的 `background-color`，仅剩 `.liquid-refract-tint`（中段 `0.26` 透明深蓝）隔在 `#FFFFFF` 与白字之间，导致白底侧文字对比度跌至约 `1.6:1`。

### 改动位置

- `apps/desktop/ui/src/dockStateLogic.ts`（+ `dockStateLogic.test.ts`）：新增纯函数 `computeEffectiveVerticalHeight` 按实时视口高度与任务栏/把手安全区无损钳位竖版渲染高度（不破坏持久化偏好），并统一 `computeVerticalHeightResize` 高度上限与 `offsetY` 钳位；新增跨 DPI 副屏钳位与 1:1 缩高单测（前端测试 48/48）。
- `apps/desktop/ui/src/DesktopBarApp.tsx`：追踪实时 `stageViewport`（响应 `resize` / `getMonitorMetrics` / `stage-resynced`），统一传递 `computeEffectiveVerticalHeight` 并触发跨屏舞台重绘标记 `data-stage-flush`。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`：`startResize` 取实测钳位高度防起手跳变；收起动画结束后切换 `visibility: hidden` 与 `willChange: auto` 彻底释放 DirectComposition 合成层。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`：backdrop 释放时立即 `clearRect` 清空共享与各元素 `<canvas>`。
- `apps/desktop/src-tauri/src/window.rs`：`sync_stage_geometry_hwnd` 跨屏移动/缩放后调用 `RedrawWindow(..., RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME)` 强制全舞台子窗口表面失效。
- `apps/desktop/ui/src/index.css` & `apps/desktop/ui/src/components/FourSchemes.tsx`：在 `.liquid-refract-backdrop`（`isolation: isolate`）内增加空间自适应光学压亮/提暗层（深色 `mix-blend-mode: multiply` 将 `#FFFFFF` 平滑压至约 `7:1` WCAG AA+ 可读烟熏玻璃同时保留深色侧通透折射；浅色对称 `mix-blend-mode: screen`），强化深色玻璃 `text-shadow`、行内 `code` 底衬与纯白正文/输入框占位符对比度；重编 `apps/desktop/src/bar-ui.html`。

### 回滚方法

- 还原上述 7 个文件改动，重新在 `apps/desktop/ui` 执行 `SINGLE_FILE=1 vite build` 更新 `apps/desktop/src/bar-ui.html`，再执行 `cargo build --release` 与 `npm run gate` 即可完全回滚。

---

## v0.12.9+liquid-backdrop-zero-wda-magnifier — 修复液态玻璃持续 WDA_EXCLUDEFROMCAPTURE 导致远程桌面/录屏下双击 Ctrl 闪一下即消失

### 症状

在 `hideFromScreenCapture: false`（默认，兼容 GameViewer / ToDesk / Parsec / Sunshine / OBS / 屏幕共享等远程桌面与录屏）环境下，双击 `Ctrl` 唤出悬浮条后仅闪现约 16–32ms 即从画面中完全消失，但进程日志显示悬浮条仍处于 `visible=true` 展开态且占据原坐标区域。

### 根因

`backdrop_stream.rs::start_realtime_backdrop_stream` 在 `STAGE_BACKDROP_ACTIVE` 为真期间无条件持续持有 `acquire_temporary_capture_exclusion(bar_hwnd, 2)`（将 `bar_hwnd` 持续置为 `WDA_EXCLUDEFROMCAPTURE`），直接违背用户显式配置 `hideFromScreenCapture: false` 与 `ADR-002`“允许 OBS/远程桌面可见”契约，导致一切基于 DXGI/WGC 的远程桌面与录屏软件在首帧后将悬浮条完全剔除。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增 `is_user_hide_from_capture()`，实时读取 `BAR_AFFINITY_STATE.user_hide`。
- `apps/desktop/src-tauri/src/backdrop_stream.rs`：新增双隐私模式策略 `BackdropCapturePrivacyMode`（`DirectDxgiExcluded` vs `ZeroWdaMagnifier`）与纯逻辑 `select_capture_privacy_mode`（配单测 `privacy_mode_never_holds_sustained_wda_when_user_allows_capture`）；新增轻量零拷贝 `DxgiDuplicatorEngine::wait_for_roi_dirty` 与动态加载 `Magnification.dll` 的 `MagnifierRoiEngine`（通过 `MagSetWindowFilterList(MW_FILTERMODE_EXCLUDE, [host, bar_hwnd])` 仅对内部放大镜采样排除 `bar_hwnd`，同时保持 `bar_hwnd` 始终处于 `WDA_NONE`）。当 `hideFromScreenCapture == false` 时绝不持续持有 `WDA_EXCLUDEFROMCAPTURE`，由 DXGI 脏矩形休眠唤醒 `MagnifierRoiEngine` 实时流式输出背后桌面并经 FNV-1a 内容哈希消除自重绘回声；暂停/拾取时即刻销毁不可见宿主窗；当 `hideFromScreenCapture == true` 时仍走零开销直采 `DirectDxgiExcluded`。
- `docs/FIX_HISTORY.md`、`docs/ANTI_AMNESIA_HANDOFF.md`：同步活文档与最新 SHA256。

### 回滚方法

回退 `window.rs` 中的 `is_user_hide_from_capture` 与 `backdrop_stream.rs` 中的 `BackdropCapturePrivacyMode` / `wait_for_roi_dirty` / `MagnifierRoiEngine` 即可恢复此前版本。

---

## v0.12.9+liquid-backdrop-plan-a-dxgi-stream — 方案 A：液态玻璃升级为 DXGI 显卡合成器事件驱动 + ROI 局部裁剪 + 共享 Canvas 60FPS 实时穿透

### 症状

将液态玻璃悬浮条固定并盖在播放中的视频、滚轮信息流、无边框游戏或突现提醒弹窗上方时，底层画面变化不会透过液态玻璃实时流动（仅拖动窗口坐标时刷新）。

### 根因

1. 旧版 `StageBackdropRefreshTracker` 依赖前景窗句柄/坐标/标题/鼠标左键猜测何时抓图，视频播放、滚轮滚动、游戏渲染与非焦点弹窗不触发窗口坐标变化。
2. 旧版整屏截图 + JPEG/Base64 + `eval()` 注入 CSS 变量开销偏高，无法在极低占用下支撑 45~60 FPS 连续帧流。

### 改动位置

- `apps/desktop/src-tauri/Cargo.toml`：在现有 `windows = "0.62.2"` 中启用 `Win32_Graphics_Direct3D`、`Win32_Graphics_Direct3D11`、`Win32_Graphics_Dxgi`、`Win32_Graphics_Dxgi_Common`（零新第三方 crate）。
- `apps/desktop/src-tauri/src/backdrop_stream.rs`（新增）：实现纯逻辑内核（`compute_padded_roi_dip`、`dip_roi_to_phys_and_dxgi`、`phys_rect_to_stage_roi_dip`、`clamp_dxgi_roi_to_tex`、`compute_stream_target_dims`、`any_rect_intersects_roi`、`encode_backdrop_frame_packet` / `decode_backdrop_frame_packet`、`downsample_bgra_strided_to_rgba` 含 2×2 盒式降采样与 1:1 快速通道、`BackdropEnginePolicy`、`should_stream_run` `dxgi_frame_has_valid_desktop_image` 首帧未提交全黑纹理防呆 + 10 项单元测试）、`DxgiDuplicatorEngine` 主引擎（`DXGI_IDLE_TIMEOUT_MS = 250`、`force_emit` 0ms 非阻塞探测保 60FPS 拖拽、`div_ceil` 元数据缓冲防截断、`desktop_tex.GetDesc()` 拷贝钳位并回传精确 `clamped_dxgi_roi`）、`GdiRoiFallbackEngine` 局部兜底引擎与 `start_realtime_backdrop_stream` 独立线程（唤醒后 `stream_still_allowed` 二次复检、统一 `emit_backdrop_frame`、0 新编译器告警）。
- `apps/desktop/src-tauri/src/window.rs`：新增 `Mutex<BarAffinityState>`（`BAR_AFFINITY_STATE` + `resolve_effective_bar_capture_exclusion`）串行化 `acquire_temporary_capture_exclusion`、`TemporaryExcludeFromCaptureGuard::drop` 与 `apply_capture_affinity`（`DwmFlush` 在锁外执行），彻底消除双线程交错导致的自捕获重影与防录屏设置覆盖；将 `start_stage_backdrop_refresher` 委派至 `backdrop_stream::start_realtime_backdrop_stream`。
- `apps/desktop/src-tauri/src/lib.rs`：声明 `pub mod backdrop_stream`，注册 `atpbackdrop` 自定义 URI 协议（`http://atpbackdrop.localhost/frame/{seq}`）零拷贝返回 `ATPB` v1 二进制帧；复用已授权命令 `bar_capture_desktop_backdrop(active?: bool)` 控制启停（零改动 `capabilities/` 与 `build.rs`）。
- `apps/desktop/ui/src/liquidGlassEngine.ts` + `liquidGlassEngine.test.ts`：新增 `parseBackdropFramePacket`、`computeCanvasSliceSourceRect`、`BackdropStreamBackpressure` 与 3 项前端单测。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`DesktopBarApp.tsx`、`index.css`、`tauriBridge.ts`：接入全局共享离屏画布、单并发背压拉取器、`data-atp-backdrop-wanted` 防在途 `fetch` 复活门禁、`ResizeObserver` + 尺寸变更重绘与越界透明清边，保留全部 SVG 折射算法与 `--atp-backdrop-url` 降级兜底。
- `apps/desktop/src/bar-ui.html`：通过 `SINGLE_FILE=1 vite build` 重新生成并通过 `verify-ui-bundle.mjs`。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`（演进 `ADR-002` 并新增 `ADR-014`）、`docs/FIX_HISTORY.md`、`docs/PLAN_A_LIQUID_REALTIME_PASS_THROUGH.md`、`docs/ANTI_AMNESIA_HANDOFF.md`：同步活文档。

### 回滚方法

移除 `apps/desktop/src-tauri/src/backdrop_stream.rs`、`lib.rs` 中的 `atpbackdrop` 协议与 `bar_capture_desktop_backdrop` 的 `active` 参数、`Cargo.toml` 新增的 4 个 DXGI/D3D11 feature 及前端 5 文件的 canvas 流逻辑，恢复 `window.rs` 旧版 `start_stage_backdrop_refresher` 并重编 `bar-ui.html` 即可。

---

## v0.12.9+liquid-backdrop-30fps-gdi — 液态玻璃背景升级至 ~30 FPS 实时刷新与低占用 GDI 硬件下采样

### 症状

将液态玻璃悬浮条固定（Pin）后，拖动下方软件窗口穿过悬浮条时，背景刷新率仅 ~2-3 FPS，视觉上一卡一卡，且每帧执行全屏 BitBlt、双次 DwmFlush 与 CPU 缩放。

### 根因

1. `StageBackdropRefreshTracker` 初版采用 70ms 轮询 + 130ms 位置稳定防抖 + 220ms 最小抓拍间隔，拖动过程中被节流至 ~3 FPS。
2. `capture_stage_desktop_backdrop` 每帧重复 `SetWindowDisplayAffinity` + 2x `DwmFlush()`（约 33ms）并抓取全屏原始像素再做 CPU `image::resize` 与高质量 JPEG 编码。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：
  - 引入 `BackdropRefreshAction`（`None` / `CaptureLive` / `CaptureSettle`），将 `StageBackdropRefreshTracker` 升级为自适应 `Idle <-> LiveMotion` 双态实时状态机（拖动期间 `LIVE_FRAME_INTERVAL_MS = 28` 配合 `33ms` 帧步进实现稳定 ~30 FPS，停止后自动切回单次高清晰 `CaptureSettle` 与 48ms 轻量空转）。
  - 新增 `ReusableDibSurface` 与 `FastBackdropCapturer`：复用常驻 32-bit top-down `CreateDIBSection`、`rgb_buf` 与 `jpeg_buf`（热路径零堆分配），拖动帧直接通过 GDI 硬件 `StretchBlt(COLORONCOLOR)` 下采样至 <=480px 宽 + quality 58（单帧约 6-8KB），停止收尾帧用 `HALFTONE` 960px + quality 74。
  - 新增 `compute_roi_pixel_bounds` 与 6-bit 量化 FNV-1a 像素差分：仅对悬浮条 `STAGE_HIT_RECTS` 外扩 24 DIP 的 ROI 区域做像素变化检测，未命中悬浮条背后像素变化时直接跳过 RGB 转换、JPEG 编码与 WebView2 注入。
  - 新增 `acquire_temporary_capture_exclusion`：在 `LiveMotion` 连续拖动期间仅首帧申请一次 `WDA_EXCLUDEFROMCAPTURE` 守卫（后续拖动帧 0 次 `DwmFlush`），停止/隐藏/进入拾取遮罩或拖动悬浮条时立即释放恢复 `WDA_NONE`。
  - 节流 `sample_desktop_background_signature` 的 `GetWindowTextW` 与 Z 序遍历至每 3 帧或前台窗句柄变更时执行，静止空转 CPU 趋近 0%。
  - 新增并更新单测：`stage_backdrop_refresh_tracker_streams_30fps_during_drag_and_settles_to_idle`、`compute_roi_pixel_bounds_maps_bar_union_into_downscaled_surface`。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `apps/desktop/src-tauri/src/window.rs` 中 `ReusableDibSurface`、`FastBackdropCapturer`、`BackdropRefreshAction`、`compute_roi_pixel_bounds` 与 `acquire_temporary_capture_exclusion`，恢复 `StageBackdropRefreshTracker` 初版布尔节流与 `capture_stage_desktop_backdrop` 调用即可。

---

## v0.12.9+liquid-backdrop-live-refresh — 修复液态玻璃静止/固定时切换前台窗口背景不刷新

### 症状

液态玻璃皮肤在拖动悬浮条时折射透明效果实时更新，但当悬浮条静止或固定（Pin）后，将其他软件切到前台、切换标签页或调整后台窗口时，悬浮条背板仍停留在上一个软件的旧截图背景。

### 根因

`DesktopBarApp.tsx` 仅在展开、切换皮肤与开始拖拽时调用 `bar_capture_desktop_backdrop` 刷新 `--atp-backdrop-url`；悬浮条静止/固定期间后端未监听外部前台窗口与 Z 序变化，导致 `--atp-backdrop-url` 长期停留为旧桌面快照。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`：新增纯状态机 `StageBackdropRefreshTracker`（解耦 Win32 FFI 并配单测）、`DesktopBackgroundSignature`、`set_stage_backdrop_active`、`push_stage_backdrop_to_webview` 与独立低占用后台线程 `start_stage_backdrop_refresher`（监听前台窗口切换、悬浮条正后方 Z 序顶层窗口变化、前台窗移动/缩放、窗口标题/标签页切换与外部点击释放；切窗/缩放时安排 90ms 快速刷新 + 340ms 动画收尾补拍；零前端改动直接按 `data-atp-has-backdrop="1"` 安全刷新 CSS 变量；拾取遮罩激活或拖拽中自动暂停）。
- `apps/desktop/src-tauri/src/lib.rs`：`bar_capture_desktop_backdrop` 成功后激活 `set_stage_backdrop_active(true)`，`bar_set_visibility_state(visible=false)` 时立即关闭（隐藏态 0 占用）。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `window.rs` 与 `lib.rs` 改动（零前端/ACL/Crate 变更），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+office-drag-multiselect — 修复 Excel/WPS 表格与 PPT/WPS 演示拖选框选误判背景失效

### 症状

1. Excel / WPS 表格中单个点选单元格正常，但左键蓝线拖选多个单元格时被判定为背景（`蓝线范围内未检测到前景元素（已自动排除背景）`），无法框选多格区域。
2. PowerPoint / WPS 演示中单个点选图形正常，但左键蓝线框选或套索多个幻灯片图形时同样判定为背景、无法一次选多个图形。

### 根因

1. `broker.rs::execute_ps51_local` 一律以 `-EncodedCommand` 传参；`pick_excel_range_com` 拼入 `EXCEL_RECT_SOLVER_PS` 与 SafeArray 批量读取逻辑后，UTF-16LE + Base64 编码长度突破 Windows `CreateProcessW` 32,767 字符命令行上限（`os error 206`），导致 `powershell.exe` 启动直接失败并回退到 `blue_selection.rs` UIA 空白采样。
2. `pick/office_flow.rs::try_execute_office_drag_pick` 中 `OfficeAppKind::PowerPoint` 分支误以为影响右键红线涂鸦而无条件返回 `false`（实际红线涂鸦走独立 `execute_red_screenshot_pick`），导致左键蓝线拖选落入无 PPT 图形节点的 UIA 空白采样；此外 `try_execute_office_drag_pick` 仅以首尾两点构造 `bbox`，未适配自由套索（Lasso）全轨迹包围盒。

### 改动位置

- `apps/desktop/src-tauri/src/broker.rs`：新增 `PS51_ENCODED_CMD_MAX_CHARS`（`20_000`）、`should_use_temp_ps1_file`、`TempPs1Guard` 与 `write_temp_ps1_utf8_bom`；`execute_ps51_local` 对超长脚本透明切换至带 UTF-8 BOM 的 RAII 临时 `.ps1` 文件执行并在退出/超时后自动删除；补充大脚本 UTF-8/中文执行与阈值单元测试。
- `apps/desktop/src-tauri/src/pick/adapters/office.rs`：新增 `PptDragShapeItem`、`PptMultiPickResult`（兼容 PS 5.1 单对象/数组反序列化 `deserialize_ppt_shape_vec`）、纯逻辑 `filter_ppt_shapes_for_drag`（支持 Box/Lasso 几何判定、整页纯背景图形排除、去重与阅读序排序）与 `pick_ppt_elements_in_rect_com`（`RangeFromPoint` 活点校准 + 幻灯片边界窗口贴合兜底 + 原生 `Range().Select()` / `Select(-1)/Select(0)` 多选）；加固 `pick_excel_range_com` 起终点贴边退化时的内插回退；新增单测。
- `apps/desktop/src-tauri/src/pick/office_flow.rs`：`try_execute_office_drag_pick` 改用全轨迹 `full_bbox` 与 `classify_blue_gesture`；补齐 `OfficeAppKind::PowerPoint` 左键蓝线 Box/Lasso 单图形与多图形（`kind=office_ppt_group` + `itemRects` 逐项高亮）提交链路，右键红线涂鸦零改动；Excel 套索（Lasso）自动覆盖全轨迹外接框。
- `docs/CODEBASE_INDEX.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

回退 `broker.rs`、`pick/adapters/office.rs`、`pick/office_flow.rs` 三处改动（零前端/ACL/Crate 变更，所有既有单测与 JSON Schema 100% 向后兼容），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+pick-engine-remediation-v1 — 拾取引擎自审缺陷全量收口（P0 扫描风暴 / 空 RuntimeId / Tap OCR 护栏 / 冷启动自愈 / 双窗口全链路统一）

### 症状

1. `rescue_out_of_flow_popup_light` 对 `CT_PANE | CT_LIST` 执行 `TreeScope_Descendants`，在巨型 Chromium/Electron/WPS 树上易触发跨进程全树枚举风暴；`HOVER_TRANSACTION_TIMEOUT_MS` 漂移至 `250ms` 未与 `ADR-012` R6（`150ms`）对齐。
2. 无 `runtime_id`（`[]`）的 UIA Provider 在 `find_target_light` / `drill_deepest_light` 中因 `[] != [] == false` 被误判为未下钻；轻量下钻误拿空 `pattern_flags` 调用 `is_transparent_wrapper`；每次 Hover 都无条件执行 `EnumChildWindows`。
3. Tap 同步 OCR 无包围盒尺寸上限，点中无名大容器易引发长耗时 OCR 与文本污染；Tap 漏掉了直接 `CT_TEXT` 子节点 `Name` 回读且 `collect_deep_adapter_outputs` 跑在语义补全之前；`ENRICH_CACHE` 无 TTL 且 `x / 4` 在负坐标存在零附近碰撞。
4. 磁盘历史遗留的 `auto_wake_omniparser: true` 在冷启动前 2 次 Hover 仍可能抢先劫持原生应用；`picked_hitmap` Tap 漏接双窗口归属、`scout.rs` 漏接 `allow_self_pick()`、弹窗类名存在两套重复实现；`hitmap` 窄竖条规则可能误杀 `28×64` 合法竖按钮；`office_flow` 拖拽含 `end` 点可能误触发画布选区；`dsb-uia-hover` 残留 STA 兜底。

### 根因

1. `uia_fast.rs::build_popup_condition` 将高频容器角色放入 `TreeScope_Descendants`；多处直接比较 `runtime_id` 切片而未处理空切片退化；`read_light_snapshot` 与 `read_cached_snapshot` 存在 9 字段重复读取。
2. `enricher.rs` 缺少 OCR 尺寸护栏与缓存 TTL；`pick/mod.rs::execute_tap_pick` 中 `resolve_owner_document_window` 滞后于 `picked_hitmap` 返回且语义补全滞后于深度适配器调用。
3. `scout.rs::UIA_HEALTHY_HITS` 为纯内存计数器，未在冷启动前探活也未反向清理磁盘脏 `auto_wake_omniparser`。

### 改动位置

- `apps/desktop/src-tauri/src/pick/uia_fast.rs`：`HOVER_TRANSACTION_TIMEOUT_MS`/`HOVER_CONNECTION_TIMEOUT_MS` 回归 `150ms`；`build_popup_condition` 仅保留 `[CT_MENU, CT_WINDOW, CT_TOOL_TIP]`；`rescue_out_of_flow_popup_light` 改为浅层 `TreeScope_Children` 优先 + 精简 `TreeScope_Descendants` 兜底；抽取 `read_light_snapshot` 为 `read_cached_snapshot` 公共基础；新增 `snapshots_same_element`、`collect_window_tree_pids_cached`（2s TTL 按需调用）、`build_text_condition` 及 Tap 直接 `CT_TEXT` 子节点 1-RPC 回读；`drill_deepest_light` 改用 `is_light_transparent_wrapper`。
- `apps/desktop/src-tauri/src/pick/uia_logic.rs`：新增 `is_same_uia_element`、`is_light_transparent_wrapper` 与单测；`is_desktop_top_window` 统一复用 `uia_fast::CT_*` 常量。
- `apps/desktop/src-tauri/src/pick/enricher.rs`：新增 `is_ocr_eligible_control_rect`（`w<=480, h<=160, area<=60000`）、`resolve_tap_label_non_empty`；`rect_cache_key` 改 `div_euclid(4)` 并为 `ENRICH_CACHE` 增加 12s TTL。
- `apps/desktop/src-tauri/src/pick/mod.rs` & `pick/adapters/solidworks.rs`：抽出共享 `is_popup_window_class` 统一弹窗判定；`resolve_owner_document_window` 支持跨进程可见宿主窗并上提至 `picked_hitmap` 分支之前；Tap 无名 UIA 语义补全上移至 `collect_deep_adapter_outputs` 之前并向 `scout::record_uia_native_hit` 上报。
- `apps/desktop/src-tauri/src/pick/scout.rs` & `pick/profile.rs`：`scout.rs` 尊重 `allow_self_pick()`；新增 `profile::clear_auto_wake_omniparser` 在 UIA 健康达标后自愈磁盘脏标记；冷启动 `scheme_b_auto_wake` 前执行 1 次快速 UIA 探活拦截误唤醒。
- `apps/desktop/src-tauri/src/pick/hitmap.rs`、`pick/office_flow.rs`、`lib.rs`：窄竖条残片规则收敛为 `w <= 36 && h >= 72 && h*10 > w*25`；Office 拖拽探测收敛为 `[start, center]`；`dsb-uia-hover` 线程移除 STA `UIAutomation::new()` 兜底保持纯 MTA。
- `docs/CODEBASE_INDEX.md`、`docs/ADR.md`、`docs/FIX_HISTORY.md`：同步活文档。

### 回滚方法

直接回退上述 Rust 文件改动（零前端/ACL/Crate 变更，所有公开结构体与 JSON Schema 100% 向后兼容），重跑 `cargo test --lib` 与 `cargo build --release` 即可恢复。

---

## v0.12.9+pick-engine-unified-v2 — 拾取引擎通用架构级重构（Hover/Tap 统一 2-Phase 1-RPC 引擎、HitMap 抗污染、同步语义补全与双窗口归属）

### 症状

1. 跨应用普遍出现“鼠标悬停按钮不出蓝框、点击后却准确出蓝框”（ATP 自身、Edge、资源管理器、WPS 均复现）。
2. 浮层/下拉菜单/内嵌 `role="dialog"` 悬停失明或被底层窗口穿透抢占。
3. Edge/资源管理器部分区域落入 `ui_hitmap` 把 `20×83`/`26×83`/`33×83` 窄条误标为 `Button`；`bar.log` 频繁对 `msedge.exe`/`wps.exe` 触发 `[SCOUT-SCHEME-B] learned auto_wake_omniparser`；WPS Excel 蓝框选区跌回 `hitmap` 吐出 18/62 个 `Button`。
4. `ui_hitmap` 胶囊永久卡在 `按钮 · 识别中…`；WPS `KToolButton`/`KMenuButton`/`KPromeTab` 等无名控件退化为裸 `nth:N`。
5. 命中 `Qt5QWindowPopupSaveBits` / `191×502` 瞬态下拉弹窗时，窗口归属错乱且 `win_rel` 出现负数。

### 根因

1. **Hover/Tap 双轨割裂**：`is_effectively_offscreen` 仅豁免 7 个 exe + 4 个 role 且 Hover 拦截/Tap 放行；Hover 150ms 超时下每节点串行拉 29 属性极易超时熔断；Hover 硬拒 `own_pid` 无视 `allow_self_pick()`；`dsb-uia-hover` 线程先调旧版 STA `UIAutomation::new()` 导致 `RPC_E_CHANGED_MODE`。
2. **归属与下钻模型不全**：`matches_target` 仅靠矩形包含未校验 `EnumChildWindows` PID 集合与 HWND 树归属；`is_top_window` 将内嵌 `dialog` 误判桌面顶层窗口；缺少 1-RPC 批量下钻、有界回溯与越界浮层补救。
3. **级联视觉污染**：Hover 失明触发 `SCOUT-SCHEME-B` 无视 UIA 健康度永久开启 `auto_wake_omniparser`，无几何过滤的视觉框污染 `HitMap` 与蓝框选区。
4. **异步补全断链与类名缺失**：`patch_capsule_in_bar` 未推送 Bar WebView；`SelectorSegment` 未利用稳定控件类名。
5. **双窗口角色混淆**：`resolve_root_window_at` 将瞬态弹窗 `GA_ROOT` 直接当成主文档归属窗口。

### 改动位置

- **Phase 1**：`apps/desktop/src-tauri/src/lib.rs`（`dsb-uia-hover` MTA 优先初始化）；`pick/uia_logic.rs`（几何优先 `is_effectively_offscreen`、`element_belongs_to_target`、`is_desktop_top_window`、`should_drill_from_direct_hit`、`rank_drill_candidates`、`pick_best_out_of_flow_popup`）；`pick/uia_fast.rs`（2-Phase `DRILL_LIGHT_PROPERTIES` + 1-RPC `FindAllBuildCache(TreeScope_Children)` + 有界回溯 + 1-RPC 越界浮层补救 + `hydrate_winner` + `warmup_thread_local_session`）；`pick/mod.rs`（Hover 遵守 `allow_self_pick()`）。
- **Phase 2**：`pick/hitmap.rs`（`is_plausible_visual_control_rect` 读写双向拦截窄条与巨型背景）；`pick/scout.rs` + `pick/mod.rs`（`record_uia_native_hit`、`should_learn_scheme_b_auto_wake`）；`pick/office_flow.rs` + `pick/blue_selection.rs`（Office 画布中心/终点兜底与禁止 OmniParser 污染画布选区）。
- **Phase 3**：`pick/enricher.rs` + `pick/mod.rs`（`resolve_tap_label_cascade` + Tap 同步 Windows OCR 补全，根除 `按钮 · 识别中…` 并补全无名 UIA 控件）；`pick/grounding.rs`（`SelectorSegment.class_name` + `select_stable_class_token`）。
- **Phase 4**：`pick/mod.rs`（`is_transient_popup_window` + `resolve_owner_document_window` 实现 `hit_root_hwnd` 与 `owner_root_hwnd` 分离）；`docs/ADR.md`（`ADR-013`）与 `docs/FIX_HISTORY.md`。

### 回滚方法

以 `Anything-To-Prompt-0.12.9` 为基线仅保留 Stage 1–4 补丁即可回退本次改动（本次零改动前端 UI、`bar-ui.html`、`Cargo.toml` 与 `capabilities/`）。

---

## v0.12.9+pick-engine-stage1-4 — 拾取识别引擎 4 阶段升级（原生 UIA6 批量缓存、交互提升、Chromium 唤醒/MSAA/Selector 与 UIA+视觉融合）

### 症状

1. 悬停/点选单次触发 15–25 次跨进程 UIA RPC 且无事务超时恢复，在卡顿或复杂桌面窗口上易延迟波动；无名 Qt/WPS 按钮常丢失名称与默认动作。
2. Electron/浏览器深层匿名包装层截断下钻、`<button><span>` 仅命中内层文本、半出屏/浏览器 `IsOffscreen` 误报、无名手型自绘控件判为背景、UWP `CoreWindow` 停在顶层壳窗口。
3. 未激活无障碍树的 Chromium/Electron 窗口首次拾取仅得整页 `Document`；MSAA 缺少屏外状态过滤与 `default_action`/快捷键保真；`computer_use_grounding` 缺少跨会话 Chained Selector；高 DPI 下 HitMap 重复框堆积且蓝框选区未做 UIA-first 视觉补盲。

### 根因

1. 旧 `pick/` 依赖 `uiautomation` 逐属性发起 RPC 且无 `IUIAutomation6` `TransactionTimeout` / `ConnectionRecoveryBehavior` 与 `RuntimeId` 防循环保护。
2. 下钻仅按物理深度 16 层计数，未区分匿名包装层，缺少交互父级提升、视口裁剪与 0ms 光标/NCHITTEST 信号融合。
3. 缺少 Chromium `WM_GETOBJECT` 节流唤醒、MSAA `get_accState` 过滤、动态 ID 过滤的 Chained Selector，以及基于 IoU 的 UIA+视觉去重补盲融合层。

### 改动位置

- **Stage 1**：新增 `apps/desktop/src-tauri/src/pick/uia_fast.rs`（`FastUiaSession`、`UiaBudget`、`FastUiaOutcome`、`RuntimeIdCycleGuard`、`is_uia_forbidden_for_pid`）；扩展 `pick/mod.rs`（`UiaElementInfo`）、`pick/grounding.rs`（`UiaAffordance`）、`pick/probe.rs`（`probe_uia_with_watchdog`）。
- **Stage 2**：新增 `apps/desktop/src-tauri/src/pick/uia_logic.rs`（`DrillBudget`、`is_transparent_wrapper`、`evaluate_interactive_promotion`、`clip_element_rect`、`is_effectively_offscreen`、`classify_hover_target_with_signals`）；`uia_fast.rs` 补齐 `query_cursor_interactivity` 与 UWP `walk_root_by_pid`。
- **Stage 3**：`uia_fast.rs` 新增 Chromium `WM_GETOBJECT` 80ms 冷却唤醒；`pick/probe.rs` 与 `pick/hitmap.rs` 补齐 MSAA `state_flags` 过滤与 `default_action`/`shortcut`（同步 `brush_scan.rs`、`win32_controls.rs`、`hover_diff.rs`、`scout.rs`）；`pick/grounding.rs` 新增 `build_chained_selector` 与 `is_likely_dynamic_id`。
- **Stage 4**：新增 `apps/desktop/src-tauri/src/pick/fusion.rs`（`rect_iou`、`rect_containment_ratio`、`nms_visual_candidates`、`fuse_uia_and_visual_candidates`、`sort_reading_order_and_assign_som_ids`）；接入 `pick/hitmap.rs` 与 `pick/blue_selection.rs`；同步更新 `docs/ADR.md`（`ADR-012`）、`docs/CODEBASE_INDEX.md` 与 `docs/FIX_HISTORY.md`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/pick/ docs/ADR.md docs/CODEBASE_INDEX.md docs/FIX_HISTORY.md
rm -f apps/desktop/src-tauri/src/pick/uia_fast.rs apps/desktop/src-tauri/src/pick/uia_logic.rs apps/desktop/src-tauri/src/pick/fusion.rs
```

---

## v0.12.9++++++++++ — 修复 Tauri ACL 遗漏导致删除/归档未下发宿主、Antigravity IPv6 2s 延迟及 `[AG-WATCH]` 竞争回写

### 症状

1. 在 ATP 中点击删除/归档对话时条目立即消失，但随即又从 Antigravity 同步回来，宿主侧对话并未真正删除或归档。

### 根因

1. **主因（Tauri v2 ACL 静默拦截）**：`harness_dispose_session` 仅加入 `lib.rs` `tauri::generate_handler![]`，却漏登在 `apps/desktop/src-tauri/build.rs`（`AppManifest::commands`）与 `capabilities/local.json`、`capabilities/remote.json`，导致前端 `invoke("harness_dispose_session")` 被 Tauri ACL 拒绝而从未进入 Rust 执行宿主删除，`setLiveCatalog` 乐观移除后被下一次 `[AG-WATCH]` 刷回。
2. **次因（IPv6 回退延迟 & watcher 竞争）**：`ANTIGRAVITY_LS_ADDRESS` 为 `localhost:<port>`，`ureq` 在 Windows 上先连 `[::1]` 超时约 2.02s 才回退 IPv4；且删除/归档与 SQLite 落盘期间 `[AG-WATCH]` 若触发 `refreshActiveHarness` 会把旧快照重写回 `liveCatalog`。另外 `DesktopBarApp.tsx` 在 `setLiveCatalog` updater 内异步写入 `nextRemainingSid` 给 `setSelection`，并发批处理下可能导致删除选中对话后不切换高亮。

### 改动位置

- **Tauri 命令与权限同步**：`apps/desktop/src-tauri/build.rs`（`AppManifest::commands` 加入 `harness_dispose_session`）、`capabilities/local.json` 与 `capabilities/remote.json`（加入 `allow-harness-dispose-session`）、`lib.rs`（`harness_dispose_session` 增加 `[HARNESS-DISPOSE]` 日志及单测 `all_tauri_commands_registered_in_build_manifest_and_local_capability`）。
- **Antigravity Connect-JSON 加速与空响应兼容**：`apps/desktop/src-tauri/src/harness_sync.rs`（`normalize_antigravity_ls_base` 将 `localhost:` 规范化为 `127.0.0.1:`，兼容 HTTP 200 空体响应并新增单测）。
- **前端删除隔离 TTL 与回滚**：`apps/desktop/ui/src/commandMatrix.ts`（`disposedSessionKey`、`filterDisposedSessionsFromCatalog`）、`DesktopBarApp.tsx`（`disposedSessions` 4.5s TTL、`liveCatalogRef` 同步计算 `nextRemainingSid`、失败恢复原条目、成功后等待 180ms 再 `refreshActiveHarness`）、`harnessSyncPolicy.test.ts`、`apps/desktop/src/bar-ui.html`、`docs/ADR.md`、`docs/CODEBASE_INDEX.md`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/build.rs apps/desktop/src-tauri/capabilities/local.json apps/desktop/src-tauri/capabilities/remote.json apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness_sync.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/DesktopBarApp.tsx apps/desktop/ui/src/harnessSyncPolicy.test.ts apps/desktop/src/bar-ui.html docs/ADR.md docs/CODEBASE_INDEX.md docs/FIX_HISTORY.md
```

---

## v0.12.9+++++++++ — 修复 Antigravity 空对话堆积与隐身问题，落地全 Harness 对话归档/删除及草稿延迟创建

### 症状

1. 在 ATP 中点击 `+ 新建对话` 创建 1 个新对话，切换到 Antigravity 桌面端却看到大量（8 个）`Untitled Conversation`：ATP 列表只显示 1 个而桌面端显示 8 个；且未发消息前就已在宿主建好空会话。
2. 对话列表缺少单行退场操作（按 Harness 能力执行归档或删除；未发送消息的新对话只能直接删除取消）。

### 根因

1. `harness/catalog.rs` 查询 `conversation_summaries` 时按 `last_modified_time DESC LIMIT 120`，零步数空对话时间为 `'0001-01-01'` 全部跌出 `LIMIT 120` 被 ATP 隐藏，导致历史 7 个与新增 1 个空白对话全堆在 AGY 里却不显示于 ATP；且 `DesktopBarApp.tsx` 点击 `+ 新建对话` 确认名称后就预调 `harness_create_session`。
2. 缺少按 Harness 能力的会话退场链路（DSH `workspace/archiveSession`、Antigravity `DeleteConversation`/`UpdateConversation`、Codex `thread/archive`、Claude Code `.jsonl` 删除）及前端行级操作按钮。

### 改动位置

- **AGY 空对话全同步与草稿延迟创建**：`apps/desktop/src-tauri/src/harness/mod.rs`（`ExternalConversation.empty`）、`harness/catalog.rs`（纳入 `step_count` 与 `'0001-01-01%'` 前列排序、`brain` 目录 mtime 回退、`delete_claude_code_session`）、`DesktopBarApp.tsx`（`commitNewSessionWithTitle` 保留本地 `__new__` 草稿，首条消息发送时再建宿主会话）及 `commandMatrix.ts`。
- **全 Harness 归档/删除与 DSH 命名修正**：`harness/dsh_api.rs`（`create_dsh_session` 改在建后调用 `session/rename`，新增 `archive_dsh_session`）、`harness_sync.rs`（`delete_conversation` / `archive_conversation` Connect-JSON 接口）、`harness/executors.rs`（`archive_codex_thread_via_app_server`）、`lib.rs`（`harness_dispose_session`）、`tauriBridge.ts`、`harnessSyncPolicy.ts`（`getSessionDisposePolicy`）、`components/SixColumnPanel.tsx` 与 `FourSchemes.tsx`。
- **测试与活文档**：`harnessSyncPolicy.test.ts`、`docs/HARNESS_SYNC_MATRIX.md`、`docs/ADR.md`（`ADR-011`）、`apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/acp.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness_sync.rs apps/desktop/src-tauri/src/harness/mod.rs apps/desktop/src-tauri/src/harness/catalog.rs apps/desktop/src-tauri/src/harness/dsh_api.rs apps/desktop/src-tauri/src/harness/executors.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/tauriBridge.ts apps/desktop/ui/src/harnessSyncPolicy.ts apps/desktop/ui/src/harnessSyncPolicy.test.ts apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/DesktopBarApp.tsx docs/HARNESS_SYNC_MATRIX.md docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9++++++++ — 修复新增工作区弹窗被悬浮条压底，并实现新建对话即时列表条目与内联自定义命名

### 症状

1. 点击「添加工作区」弹出的 Windows 原生「选择或新建工作区文件夹」（`#32770`）对话框被常驻置顶（`HWND_TOPMOST`）的 ATP 悬浮条压在下方，右下角「选择文件夹 / 取消」按钮被遮挡无法点击。
2. 点击「+ 新建对话」时对话列（第 3 列）不会立即显示新建条目，无法在菜单中直接输入自定义对话名。

### 根因

1. `NativeModalGuard` 仅在 `hook_shared` 中拦截外部点击收起，未在弹出 `IFileOpenDialog::Show(None)` 前降低 `bar`/`overlay` 的 `HWND_TOPMOST` 层级，且 `WM_WINDOWPOSCHANGING` 与热区轮询仍保持全舞台置顶及捕获状态。
2. `DesktopBarApp.tsx` 与 `SixColumnPanel.tsx` 将新对话仅存为隐式状态 `selection.session = "__new__"`，且后台 `harness_create_session` / `harness_send_message` 未接收前端自定义 `title`。

### 改动位置

- **原生弹窗置顶回避**：`apps/desktop/src-tauri/src/window.rs`（`NATIVE_MODAL_SUPPRESS_TOPMOST`、`lower_bar_for_native_modal`、`WM_WINDOWPOSCHANGING` 与热区/置顶函数守卫）及 `apps/desktop/src-tauri/src/lib.rs`（`NativeModalGuard::acquire`/`Drop`）。
- **新对话自定义命名透传**：`apps/desktop/src-tauri/src/lib.rs`（`harness_create_session`、`HarnessSendPayload.session_title`）、`harness/dsh_api.rs`（`create_dsh_session` 支持 `title`）、`broker.rs`、`harness/transcript.rs`、`harness/executors.rs`、`apps/desktop/ui/src/tauriBridge.ts`。
- **即时条目与内联编辑 UI**：`apps/desktop/ui/src/commandMatrix.ts`（`mergePendingSessionsIntoCatalog`、`normalizeNewSessionTitle`、`upsertOptimisticWorkspace`）、`components/SixColumnPanel.tsx`、`components/FourSchemes.tsx`、`DesktopBarApp.tsx` 及 `harnessSyncPolicy.test.ts`；同步更新 `docs/ADR.md`（新增 `ADR-010`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/window.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/broker.rs apps/desktop/src-tauri/src/harness/dsh_api.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/src-tauri/src/harness/executors.rs apps/desktop/ui/src/commandMatrix.ts apps/desktop/ui/src/tauriBridge.ts apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/DesktopBarApp.tsx apps/desktop/ui/src/harnessSyncPolicy.test.ts docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9+++++++ — 收紧三段把手接近唤出感应区并重构为 16px 扁平极简风

### 症状

顶部接近唤出的三段式把手（切换横竖版 / 拖拽停靠 / 一键回中）触发感应范围过宽过高（`[-42px, +28px]`、横向半宽最大 `160px`），容易在输入区上半部或远离顶部边缘时误唤出；且把手本体高度偏厚（`28px` / `h-7` + `36px` 外框），视觉体量过大。

### 根因

`dockStateLogic.ts` 中 `isPointerInTopHandleProximity` 纵向与横向阈值偏宽松，且 `DockMotionShell.tsx` 中 `drag-handle-strip`（`-top-9 h-9`）与 `drag-handle-bar`（`h-7`）使用了常规工具条高度与 `16px` 图标尺寸。

### 改动位置

- `apps/desktop/ui/src/dockStateLogic.ts`（`isPointerInTopHandleProximity`）：将横向半宽收紧至 `min(max(72, winW * 0.14), 88)`，纵向感应带收紧至 `[winRect.top - 22, winRect.top + 8]`，避免误触输入正文与过远区域。
- `apps/desktop/ui/src/dockStateLogic.test.ts`：同步收紧边界断言并验证 `±88px` 外及 `top + 14` / `top - 28` 处保持隐藏。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`：
  - 外层热区 `drag-handle-strip` 压扁为 `-top-[22px] h-[22px] w-[min(148px,70%)] pb-[3px]`，`edge === "top"` 顶部安全留白收紧至 `max(gap, 28)`；
  - 把手本体 `drag-handle-bar` 重构为 `16px`（`h-4`）扁平极简玻璃胶囊，保留三区清晰功能视觉区分：左侧 `PanelRight`/`PanelBottom`（`11px`）切换横竖版、中段独立细条胶囊抓手（悬停/拖拽/贴边预览切换 `12px` 方向图标）、右侧 `LocateFixed`（`11px`，偏离中心高亮）一键回中；同步更新 `docs/ADR.md`（`ADR-008`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/ui/src/dockStateLogic.ts apps/desktop/ui/src/dockStateLogic.test.ts apps/desktop/ui/src/components/DockMotionShell.tsx docs/ADR.md apps/desktop/src/bar-ui.html
```

---

## v0.12.9++++++ — 大幅降低闲置内存占用（惰性索引 + WebView2 共享环境）并统一四大 Harness 六列同步矩阵与列头紧凑徽标

### 症状

1. **进程总内存过高（实测基准合计 ~1.51 GB，单主进程 `anything-to-prompt.exe` ~599 MB WS / ~615 MB Private）**：即使未触发全盘搜索且悬浮条处于轻度使用状态，Rust 主进程仍长期占用近 600 MB，并并发挂着两套 `msedgewebview2.exe` 进程树（`strip-*` 与 `overlay-*` 共 ~884 MB）。
2. **Antigravity 与 Codex 在 ATP 六列设置里的禁用/提示体验不统一，且缺少 4 家 Harness 六列同步权威文档**。

### 根因

1. **`lib.rs` 启动期无条件全盘 NTFS 扫描 + 双 WebView2 `data_directory`**：`setup` 立刻调用 `search_engine_for_setup.spawn_background_indexer()`（构建 186,326 条多字符串 `SearchEntry` 与 MFT `dirs` 索引），且第三代 UI 当前未使用该索引；`overlay`（无 `localStorage` 需求）单独分配 `overlay-{tier}` 目录导致 WebView2 多起一套 Chromium Browser + GPU + Utility 进程树。
2. **`SixColumnPanel.tsx` 同步边界与提示分散、未集中建模**：缺少独立 4×6 矩阵规范与统一策略纯函数。

### 改动位置

- **内存瘦身**
  - `apps/desktop/src-tauri/src/search.rs`：新增 `started: AtomicBool` 与 `ensure_started()`，下调 `MAX_TIER1_ENTRIES=20_000` / `MAX_TOTAL_ENTRIES=100_000` 并 `shrink_to_fit()`，新增单测 `search_engine_starts_lazy_with_zero_entries`。
  - `apps/desktop/src-tauri/src/lib.rs`：移除 `setup` 中的主动全盘索引（改在 `quick_search_query` / `quick_search_refresh` 按需调用 `ensure_started()`）；让 `overlay_win` 复用 `bar_data_dir`（`strip-{tier}`）以消除整套重复 `msedgewebview2.exe` 进程树。
- **4×6 同步权威矩阵与前端统一徽标**
  - 新增 `docs/HARNESS_SYNC_MATRIX.md` 固化 DSH / Antigravity / Codex / Claude Code 六列真实同步规则与一致 UI 约定。
  - 新增 `apps/desktop/ui/src/harnessSyncPolicy.ts` 与 `harnessSyncPolicy.test.ts`（`getColumnSyncPolicy`、`getHarnessFooterSyncHint`），统一 Antigravity 与 Codex 已有会话 `只读` / 新对话 `新对话` / 双向 `双向` 判定。
  - `apps/desktop/ui/src/components/SixColumnPanel.tsx` 与 `harness/transcript.rs`：改用每列标题右侧单行紧凑胶囊徽标（悬停详情 + 禁用态度一致），彻底移除窄列内多行虚线警示框，并对齐 `source_note`。
- **门禁与活文档**：更新 `package.json`、`scripts/verify-completion-gate.mjs`（`G1` 纳入 `HARNESS_SYNC_MATRIX.md`）、`docs/CODEBASE_INDEX.md`、`docs/ADR.md`（新增 `ADR-009`）与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/search.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/ui/src/components/SixColumnPanel.tsx package.json scripts/verify-completion-gate.mjs
```

- 按需删除 `docs/HARNESS_SYNC_MATRIX.md`、`apps/desktop/ui/src/harnessSyncPolicy.ts`、`apps/desktop/ui/src/harnessSyncPolicy.test.ts` 后重跑 `npm run build && npm run gate`。

---

## v0.12.9+++++ — 修复停靠发送后点别处不收起、三段式把手改为接近显现、打通 Antigravity 桌面 → ATP 实时同步

### 症状

1. **停靠边缘后点击桌面/其他窗口不会收起**：在发送过一条消息并将悬浮条停靠在边缘后，点击外部区域不再触发收起。
2. **三段式顶部把手常驻遮挡画面**：即便鼠标未靠近悬浮条顶部中央，三段把手也一直显示。
3. **Antigravity Desktop 切换模型/权限未能实时同步至 ATP**：Antigravity 主窗口切换为 `Orchestrator Gemini 4 Neon High` 等模型时 ATP 仍显示旧轮次模型 `Gemini 4 Hydrogen`，且之前在设置列误加只读横幅影响观感。

### 根因

1. **`StateEvent::Submitted` 穿透落入旧版隐藏状态机（证据：`bar.log` `02:19:12 [ORCH] Hid active host=antigravity`、`lib.rs:dispatch_state_event`）**：全舞台模式分支未拦截 `StateEvent::Submitted`，穿透执行 `BarStateMachine::apply` 与 `orchestrator::hide_active` 把 `bar_visible` 置为 `false`，导致鼠标钩子不再发出 `OutsideClick`。
2. **三段把手容器无接近态显隐控制（证据：`DockMotionShell.tsx:drag-handle-strip`）**：未判定指针是否靠近顶部中央把手热区。
3. **未解析 `antigravity_state.pbtxt` 的 `MODEL_PLACEHOLDER_M*` 枚举且监听未解耦（证据：`antigravity_state.pbtxt`、`GetAvailableModels`）**：Antigravity Desktop 实时把所选模型写入 `~/.gemini/antigravity/antigravity_state.pbtxt`（`last_selected_agent_model: MODEL_PLACEHOLDER_M537`），此前仅读旧 `transcript.jsonl`；而外部进程 `JetboxWriteState` 受官方限制，且面板加只读框既不美观也无必要。

### 改动位置

- **停靠点别处收起修复**：`lib.rs`（显式拦截 `StateEvent::Submitted` 并 `_ => return`，单测 `full_stage_submitted_does_not_fall_through_to_legacy_hide`）；`DesktopBarApp.tsx:handleDockEdgeChange` 主动重报可见状态。
- **三段式把手接近显现**：`dockStateLogic.ts:isPointerInTopHandleProximity`、`dockStateLogic.test.ts`、`DockMotionShell.tsx:drag-handle-strip`（默认透明隐藏，靠近顶部中央感应区/悬停/拖拽/聚焦时 150ms 显现）。
- **Antigravity Desktop → ATP 实时同步与界面还原**：
  - `harness/transcript.rs`：新增 `map_antigravity_model_placeholder`、`parse_antigravity_state_last_model`、`read_antigravity_desktop_selected_model`，桌面对话优先读取 `antigravity_state.pbtxt` 与 `annotations/<sid>.pbtxt`（并更新 `harness/local_options.rs` 与 `harness/mod.rs` 单测）。
  - `antigravity_watch.rs`：分离 `pending_state`（220ms 立即推送 `Settings`/`Annotations`）与 `pending_catalog`（2000ms WAL 冷却），避免被数据库日志刷屏或阻塞模型切换。
  - `dockStateLogic.ts:matchSessionModelAndEffort` + `dockStateLogic.test.ts`：切换到无独立等级的模型（如 `Orchestrator`）时清空旧思考等级。
  - `SixColumnPanel.tsx` / `FourSchemes.tsx` / `DesktopBarApp.tsx`：移除 Antigravity 只读警示框并恢复干净可点布局。
- **活文档**：同步更新 `docs/ADR.md`（修正 `ADR-004`、新增 `ADR-008`）、`docs/CODEBASE_INDEX.md` 与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/antigravity_watch.rs apps/desktop/src-tauri/src/harness/transcript.rs apps/desktop/src-tauri/src/harness/local_options.rs apps/desktop/src-tauri/src/harness/mod.rs apps/desktop/ui/src/dockStateLogic.ts apps/desktop/ui/src/dockStateLogic.test.ts apps/desktop/ui/src/components/DockMotionShell.tsx apps/desktop/ui/src/components/FourSchemes.tsx apps/desktop/ui/src/components/SixColumnPanel.tsx apps/desktop/ui/src/DesktopBarApp.tsx
```

- 回滚上述改动后执行 `npm run build && npm run gate` 重建并验证 `bar-ui.html` 与全部单测。

---

## v0.12.9++++ — 修复液态玻璃拖拽把手自捕获折射畸变、移除远端/沙盒实现 Antigravity 本机双向同步、补齐 ADR 与完工脚本门禁

### 症状

1. **液态玻璃点击拖拽把手 `⋮⋮` 后折射异常且拖动无法复原**：处于 Scheme B 液态玻璃暗色模式时，点击悬浮条上方居中 `⋮⋮` 拖拽把手瞬间导致背景折射畸变；继续拖动悬浮条折射仍停留在异常画面，仅点击 `◎`（回中）后才连同位置与折射一并恢复。
2. **远端/沙盒冗余路径与 Antigravity 设置未双向同步**：ATP 内残留 Docker/WSL/SSH/remote HTTP 沙盒连接模式与配置弹窗，且 Antigravity 的模型/推理/权限档位、新建工作区与对话尚未在本机完成双向同步。
3. **缺少架构决策记录（ADR）与自动完工门禁**：改动代码后全靠人工记忆更新 `CODEBASE_INDEX.md` / `FIX_HISTORY.md` 与核验单测/单文件包，容易遗漏或产生死链。

### 根因

1. **透明舞台截图未临时排除自身句柄（证据：`window.rs:capture_stage_desktop_backdrop`、`config.rs:hide_from_screen_capture`、`DesktopBarApp.tsx:handleDragStateChange`）**：`hide_from_screen_capture` 默认为 `false` 以兼容 OBS/远程桌面，导致 Bar 窗口处于 `WDA_NONE`。点击 `⋮⋮` 立刻触发 `onDragStateChange(true)` → `setBackdropRefreshTick` → `capture_stage_desktop_backdrop()` 执行全屏 `BitBlt(GetDC(None))`，**把处于当前位置的 Bar 自身玻璃画面直接拍进 `--atp-backdrop-url`** 并在拖拽时沿用；点击「回中」仅重置 `anchorOffset = {x:0, y:0}` 移回原居中区域，凑巧避开了刚拍进底图里原本Bar所在位置的伪影。
2. **远端沙盒分支分散且 Antigravity ID/监听未闭合（证据：`harness/env.rs`、`harness/remote.rs`、`HarnessEnvModal.tsx`）**：存在未对齐的模型/推理别名与缺少 `~/.gemini` 零轮询监听及 Sidecar 会话创建通路。
3. **活文档与验收流程缺少自动化脚本约束**：无统一脚本对活文档章节、索引死链、Git 变更集对应更新要求及前后端构建单测执行硬拦截。

### 改动位置

- **液态玻璃自捕获折射修复**
  - `apps/desktop/src-tauri/src/window.rs`：新增 `needs_temporary_capture_exclusion` 与 RAII `TemporaryExcludeFromCaptureGuard`；在 `capture_stage_desktop_backdrop` 调用 `capture_screen_rect_rgba` 前检测若窗口非 `WDA_EXCLUDEFROMCAPTURE`，则临时置为 `WDA_EXCLUDEFROMCAPTURE` 并执行两次 `DwmFlush()`（失败回退 16ms 休眠），截屏完成后立即 `drop` 恢复原 affinity（既不拍进自身，也不破坏 OBS/远程桌面可见性）；新增 Rust 单测 `temporary_capture_exclusion_only_toggles_when_not_already_excluded`。
  - `apps/desktop/ui/src/DesktopBarApp.tsx`：新增 `lastBackdropCaptureAtRef`，在 `captureDesktopBackdrop()` 触发时记时，并在 `handleDragStateChange(true)` 中加 400ms 节流，避免连续轻点把手频繁重截屏。
- **彻底删除远端/沙盒并打通 Antigravity 本机双向同步**
  - 删除 `apps/desktop/src-tauri/src/harness/env.rs`、`remote.rs`、`apps/desktop/ui/src/components/HarnessEnvModal.tsx` 及对应远端环境权限文件；更新 `config.rs`、`broker.rs`、`build.rs`、`capabilities/local.json`、`tauriBridge.ts`、`FourSchemes.tsx`、`SixColumnPanel.tsx`。
  - 新增 `apps/desktop/src-tauri/src/harness/local_options.rs`、`antigravity_watch.rs`，并更新 `acp.rs`、`harness/{mod,catalog,transcript,executors,dsh_api}.rs`、`codex_watch.rs`、`harness_sync.rs`、`lib.rs`、`DesktopBarApp.tsx`，统一规范 ID、`~/.gemini` `ReadDirectoryChangesW` 零轮询监听（含写回回声抑制）与 `--antigravity-sidecar` 会话创建。
- **ADR 文档与每次完工脚本门禁**
  - 新增 `docs/ADR.md`（记录 `ADR-001` ~ `ADR-007` 关键决策）。
  - 新增 `scripts/verify-completion-gate.mjs`，更新 `package.json`（Windows 兼容 `lint` + 新增 `gate` / `gate:docs`）、`AGENTS.md`、`docs/CODEBASE_INDEX.md` 与 `apps/desktop/src/bar-ui.html`。

### 回滚方法

```bash
git checkout -- apps/desktop/src-tauri/src/window.rs apps/desktop/ui/src/DesktopBarApp.tsx
```

- 若仅需回滚本次液态玻璃自捕获守卫，恢复 `window.rs` 中 `capture_stage_desktop_backdrop` 并移除 `lastBackdropCaptureAtRef` 后重跑 `npm run build && npm run gate` 即可。

---

## v0.12.9+++ — 修复透明窗皮肤渲染断层、接线胶囊两级展示、收口 Codex/自拾取边界、清理废弃代码并新增代码索引与产物防漂移校验

### 症状

1. **透明窗皮肤渲染断层**（`docs/BUG_REPORT_v0.12.9_skin_render_gap.md`）：真实透明桌面窗下液态玻璃变成均匀灰块、看不到背景折射；`LiquidGlassSvgDefs.tsx` 把 `url(#atp-lg-N_filter)` 置入 `backdrop-filter` 首位可能导致 WebView2 整链丢弃；终端风浅色近乎纯白底、新拟物派外阴影悬空失去浮雕感。
2. **胶囊分类与悬停详情未接线**（`docs/BUG_REPORT_v0.12.9_handle_and_capsule_not_wired.md`）：`capsuleFormat.ts` 为死代码；`DesktopBarApp.tsx` 丢弃了后端 `pick-captured` 携带的 `category`/`categoryLabel`/`summary`；`PickPillStrip.tsx` 仍截断 `item.title` 且悬停卡片未标 `data-atp-hit="popup"`；`capsuleFormat.test.ts` 未纳入根 `npm run test`。
3. **边界与工程整洁度缺口**：`allow_self_pick` 缺少前端开关；Codex 工作区仍展示必报错的「添加工作区」按钮且对已有 Codex 会话未禁用不可生效的模型/等级/权限项；`apps/desktop/ui/src/` 残留 8 个零引用旧版 v1 原型文件与 `harnesses.ts` 中 300+ 行死 mock；缺少 `bar-ui.html` 与源码一致性校验及代码索引文档。

### 根因

1. WebView2 `backdrop-filter` 仅采样同页 DOM，全屏透明舞台背后为空白，且 `backdrop-filter: url(#...)` 在 Chromium 中支持不稳定。
2. `PickPillStrip.tsx` 与 `DesktopBarApp.tsx` 未接入已写好的 `capsuleFormat.ts` 及后端结构化字段。
3. 历史多轮迭代遗留的原型组件未清理，且缺乏自动化标记/时间戳守卫导致 `bar-ui.html` 多次与源码漂移。

### 改动位置

- **透明窗桌面背景快照 + 安全滤镜链 + 终端/新拟物基底强化**
  - `apps/desktop/src-tauri/src/window.rs`：`DesktopBackdropPayload`、`capture_stage_desktop_backdrop`（基于 `WDA_EXCLUDEFROMCAPTURE` + `captures::capture_screen_rect_rgba` 异步截屏缩放为轻量 JPEG）。
  - `apps/desktop/src-tauri/src/lib.rs`、`build.rs`、`capabilities/local.json`、`capabilities/remote.json`：注册并授权 `bar_capture_desktop_backdrop` 命令。
  - `apps/desktop/ui/src/liquidGlassEngine.ts`、`liquidGlassEngine.test.ts`：`buildBackdropFilterCss` 仅输出标准安全 `backdrop-filter`（移除 `url(#...)`）；新增 `buildRefractionLayerFilterCss` 专供独立背景层 `filter:` 使用。
  - `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`apps/desktop/ui/src/index.css`、`apps/desktop/ui/src/DesktopBarApp.tsx`：在每个玻璃表面 `z-index: -1`（`isolation: isolate` 内）注入 `.liquid-refract-backdrop` / `.liquid-refract-slice`，通过 60fps `rAF` 同步 `-rect.left / -rect.top` 实现拖动时背景实时平移折射；强化 `.terminal-shell-light` / `.neumorph-shell-*` 透明窗基底与内浮雕高光。
- **拾取胶囊两级展示接线**
  - `apps/desktop/ui/src/DesktopBarApp.tsx`：`pick-captured` 保留 `seq`、`category`、`categoryLabel`、`summary`。
  - `apps/desktop/ui/src/components/PickPillStrip.tsx`：接入 `formatCapsulePresentation` 与 `computeHoverCardPosition`，默认仅显示宽敞无省略号的「分类 #N」徽标，悬停弹出带 `data-atp-hit="popup"` 与悬停桥的完整不截断详情卡。
- **Codex UI 边界收口与 `allow_self_pick` 开关**
  - `apps/desktop/ui/src/tauriBridge.ts`、`DesktopBarApp.tsx`、`FourSchemes.tsx`、`SixColumnPanel.tsx`：新增 `allow-self-pick-toggle` 开关持久化到 `app_update_settings`；Codex 下隐藏「添加工作区」改示只读提示，对已有 Codex 会话禁用模型/等级/权限按钮并说明边界。
- **死代码清理、防漂移校验与代码索引**
  - 删除 8 个零引用 v1 文件（`antigravityData.ts`、`AntigravityControls.tsx`、`AntigravityProposals.tsx`、`FloatingBar.tsx`、`VerticalDock.tsx`、`HarnessControls.tsx`、`HarnessIcons.tsx`、`PickAttachments.tsx`）并精简 `harnesses.ts`。
  - 新增 `scripts/verify-ui-bundle.mjs` 与 `docs/CODEBASE_INDEX.md`；更新 `package.json`（纳入 `capsuleFormat.test.ts`、`verify:bundle`、`check`）与 `AGENTS.md`、`apps/desktop/src/bar-ui.html`。

### 回滚方法

- 整批回滚：`git revert <本次提交哈希>`（同时恢复 `apps/desktop/src/bar-ui.html`）。
- 仅关闭桌面背景快照层：移除 `DesktopBarApp.tsx` 中 `captureDesktopBackdrop()` 副作用即可自动回退至 `html[data-atp-desktop="1"]:not([data-atp-has-backdrop="1"])` 兜底样式。

---

## v0.12.9++ — 修复 `bar-ui.html` 未刷新、液态玻璃预览与透明桌面窗光学表现，并新增 2 套皮肤（终端风 / 新拟物派）

### 症状

1. 连续多轮前端修改后，Rust 侧 `include_str!("bar-ui.html")` 打包进 exe 的仍是旧版单文件产物（内含旧 `#atp-liquid-lens` 滤镜，缺失新版 `atp-lg-*` 与 `liquid-vl-wrap`），导致本地 Windows 实测看不到新版液态玻璃。
2. AI Studio 右侧预览默认停留在「停靠动效实测（`dock-motion`）」且悬浮条初始处于底部收起态，展开后底层 IDE 窗卡截断在 `bottom-[66px]` 之上，悬浮条背后仅剩浅色平滑渐变带，肉眼几乎看不出 SVG `feDisplacementMap` 折射。
3. Windows 11 Tauri 全屏透明舞台窗口（`transparent(true)` + `background: transparent`）下，Chromium/WebView2 的 CSS `backdrop-filter: url(#atp-lg-...)` 只能采样同 WebView 内的 DOM 图层，无法穿透读取外部 Windows 桌面窗口像素。
4. 用户新增需求：参考 StyleKit 的 Developer Terminal 与 Neumorphism 两套规范新增皮肤方案 D 与方案 E。

### 根因

1. `compile_applet` 未将 `npm run build` 生成的 `apps/desktop/src/bar-ui.html` 落盘刷新（此前验证 `grep` 结果中 `atp-lg-` 为 0、`atp-liquid-lens` 仍为 1）；必须显式在工作区根目录执行 `npm run build` 并校验产物内的新增标识符。
2. `DockMotionSimulator.tsx` 默认 `useState(false)` 折叠悬浮条，且仿真 IDE 窗口底边距过大未覆盖悬浮条下方。
3. WebView2 透明窗口的 `backdrop-filter` 物理边界限制，在缺少高对比内部光学菲涅耳折光边缘层时，桌面实测会显得过素。

### 改动位置

- `apps/desktop/ui/src/index.css`
  - 为 `.liquid-glass-light` / `.liquid-glass-dark` 增加 `::before` 菲涅耳折光边缘高光与 `html[data-atp-desktop="1"]` 透明舞台光学增强层（同时完整保留 `backdrop-filter: url(#atp-lg-...) blur(6px) ...`）。
  - 新增方案 D（`.terminal-shell-*`、`.terminal-panel-*`、`.terminal-pill-*`、`[data-scheme="terminal"]` 全局纯等宽 `JetBrains Mono`）与方案 E（`.neumorph-shell-*`、`.neumorph-panel-*`、`.neumorph-inset-*`、`.neumorph-pill-*`、`[data-scheme="neumorphism"]` 无边框双阴影凹凸体系）。
- `apps/desktop/ui/src/commandMatrix.ts`、`apps/desktop/ui/src/brandThemes.ts`、`apps/desktop/ui/src/brandThemes.test.ts`
  - 扩展 `SchemeId` 与 `SCHEMES` 至 5 套皮肤（`daylight` / `liquid` / `linear` / `terminal` / `neumorphism`）；在 `getBrandTokens` 新增 `terminal`（`#4AF626` / `#15803D` 荧光绿，零渐变零毛玻璃）与 `neumorphism`（`#E0E5EC` / `#232730` 同色底面 + `#6D5DFC` / `#8B7FFF` Blurple，双阴影无硬边框），并补充 40 组皮肤×品牌×明暗单测。
- `apps/desktop/ui/src/components/FourSchemes.tsx`、`SixColumnPanel.tsx`、`PickPillStrip.tsx`、`HarnessEnvModal.tsx`、`DesktopBarApp.tsx`
  - 全面适配 5 套皮肤的横版条、竖版侧边栏、7 列设置面板（换肤列与估算高度）、拾取胶囊、环境弹窗与桌面持久化白名单（`loadPersistedPrefs` 允许持久化 `terminal` 与 `neumorphism`）。
- `apps/desktop/ui/src/components/DockMotionSimulator.tsx`、`apps/desktop/ui/src/App.tsx`
  - 预览默认展开悬浮条，底层仿真 IDE 延伸至悬浮条背后并放置高对比折射色带条，打开右侧预览即可直观看见液态玻璃折射；同步更新工作台标题与 5 套皮肤视图，并为新拟物派提供同色 `#E0E5EC` / `#232730` 舞台背景。
- `apps/desktop/src/bar-ui.html`、`docs/FONT_LICENSES.md`、`package.json`
  - 显式执行 `npm run build` 重新生成单文件前端产物并校验包含 `atp-lg-`、`liquid-vl-wrap`、`terminal-shell-dark`、`neumorph-shell-light` 且旧 `atp-liquid-lens` 计数为 0。

### 回滚方法

还原上述前端文件、`docs/FONT_LICENSES.md`、`package.json` 及 `apps/desktop/src/bar-ui.html`（删除 `apps/desktop/ui/src/brandThemes.test.ts`），并在根目录执行 `npm run build` 重新覆盖 `apps/desktop/src/bar-ui.html`。

---

## v0.12.9+ — 方案 B 液态玻璃完全按 `xiaofangstudio/liquid-glass-web` 算法与交互重构

### 症状

方案 B 原先使用静态 256×256 线性渐变 SVG 位移图（固定 `scale=11`）叠加 `blur(18px)`，高模糊把折射边缘彻底糊掉，视觉更接近普通毛玻璃而非真实的光学液态玻璃，也缺少按压加厚、椭球体积光、玻璃互照和果冻弹簧物理。

### 根因

- 静态位移贴图与元素真实宽高脱节，且高像素模糊（`18px`）抹平了边缘弯曲折射带；未实现 `xiaofangstudio/liquid-glass-web`（基于 `shuding/liquid-glass` MIT）的内缩圆角矩形 SDF 位移场、`maxScale * 0.5` 归一化、`ResizeObserver` 实时重算以及苹果 WWDC25 风格动效。

### 改动位置

- `apps/desktop/ui/src/liquidGlassEngine.ts` & `apps/desktop/ui/src/liquidGlassEngine.test.ts`（新增）
  - 完整移植纯数学引擎：`smoothStep`、`roundedRectSDF(ix, iy, 0.3, 0.2, 0.62)`、`generateDisplacementMap`（`ref=1.05`、`edge=1.40`、`rad=0.62`、`tint=0.12`、`maxScale *= 0.5` 归一化、大面板自适应分辨率保持 `filterScale` 不变）、`buildBackdropFilterCss`（`blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)`）、`springEase`（`1 - exp(-5t)cos(9t)`）、`computePressStretch`、`computeIlluminationIntensity`、`computeVolumetricLightScale`，并配套 `node:test` 单元测试。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`
  - 升级为响应式 DOM 光学引擎：通过 `MutationObserver` + `ResizeObserver` 自动为每个 `.liquid-glass-*` / `.liquid-panel-*` 合成独立 `filterUnits="userSpaceOnUse"` 的 `<filter>` 与 PNG 位移贴图；接入按压加厚（`strength = 1.3`）、胶囊按压椭球 2.6× 体积光（`emitVolumetricLight`）、玻璃间 `soft-light` 互照（`illuminateNeighbors`）与果冻压扁/定向拉伸/500ms 弹簧回弹；切离方案 B 或开启 `[data-liquid-low-spec="1"]` 时即时解绑并清理滤镜。
- `apps/desktop/ui/src/index.css`、`apps/desktop/ui/src/commandMatrix.ts`、`docs/FONT_LICENSES.md`
  - 切换为清透高对比液态玻璃表层（底部厚度内阴影不压顶边）+ `.liquid-lit-glow` / `.liquid-vl-*` 动效样式 + 低配降级样式；同步更新方案 B 文案与 MIT 授权清单。
- `apps/desktop/src/bar-ui.html`、`package.json`
  - 重新生成单文件前端产物 `bar-ui.html`，并将 `liquidGlassEngine.test.ts` 纳入 `npm test`。

### 回滚方法

还原上述 5 个前端/文档文件及 `apps/desktop/src/bar-ui.html` 到重构前提交，并删除 `apps/desktop/ui/src/liquidGlassEngine.ts` 与 `apps/desktop/ui/src/liquidGlassEngine.test.ts` 即可。

---

## v0.12.9 — 修复 v0.12.8 全部 18 项缺陷与体验需求（停靠/把手/拾取计数与模式/液态玻璃/字体/DSH 与 Codex 同步/二级菜单）

**提交**：标签 `v0.12.9`（对应缺陷与需求报告 [`docs/BUG_REPORT_v0.12.8_sixteen_issues.md`](BUG_REPORT_v0.12.8_sixteen_issues.md)）

### 症状

1. **#1 贴顶停靠把手被切**：贴顶停靠时展开态 `-top-6` 拖动把手超出屏幕顶部被截断，折叠把手紧贴 `y=0` 易与系统贴顶热区冲突。
2. **#2 横版拖至左右不自动切竖版**：横版悬浮条拖至屏幕左/右边无法触发侧边吸附与自动转竖版。
3. **#3 竖版不可上下拉伸**：竖版侧边栏写死高度 `540px`，缺少顶部/底部拉伸把手及高度持久化。
4. **#4 拾取序号跨轮未重置或删减错位**：重复拾取与清空胶囊/发送后，编号未按「仅清空全部或发送后归零、删单项不复用」的单调策略递增。
5. **#5 / #13b 选择模式显隐切换与自拾取**：工具栏拾取按钮无「选择模式下隐藏窗口」开关，长按 Ctrl 拾取时要么挡住背景、要么无法在保持悬浮条可见时直接拾取 ATP 自身 UI。
6. **#6a / #13b 长按 Ctrl 唤出延迟与首次敲击闪烁**：全屏舞台分支 `PenStarted` 仅置位 `pen_active` 未唤出悬浮条；展开态下双击+长按 Ctrl 在第一次抬起即触发 `SingleTapClose` 导致先隐后现闪烁。
7. **#6b 液态玻璃质感不足**：方案 B 仅用纯 CSS 磨砂，缺少 iOS 26 / macOS Tahoe 风格光学边缘折射、Fresnel 镜面扫光与低配降级开关。
8. **#7 顶部拖动把手文字冗余**：把手胶囊显示大段中文提示与「回正中」文字，视觉噪声大。
9. **#8 DSH 工作区列表残留已删项目**：DSH 存活时前端/后端仍合并旧 `custom_workspaces["dsh"]` 且未过滤归档/已删标记。
10. **#9 原生目录选择弹窗触发收起**：点击添加工作区弹出 Win32 文件/目录选择框（`#32770`）时，外部点击或失焦误判导致悬浮条与设置菜单被收起。
11. **#10 Codex 工作区与对话同步缺失**：`.codex-global-state.json` 中已删工作区仍被 CLI SQLite 回退复活；ATP 新建工作区与发送对话未同步写回 `.codex-global-state.json` 且缺少诊断日志。
12. **#11 切换会话模型/思考等级不同步**：DSH 仅读取浅层字段，未兼容 `currentValue/effective/selected/providerId::modelId` 结构及目录匹配。
13. **#12 聚焦输入框或重开条时设置菜单残留**：`panelOpen` 局部存储在 `FourSchemes`，条收起再展开或点击输入框时菜单未自动收起。
14. **#13a 三套皮肤共用字体且含专有系统字体名**：未按三套皮肤区分独立商用开源字体。
15. **#14 竖版二级悬浮菜单易断链**：Level-2 容器 `overflow-hidden` 裁掉了跨缝桥接区，且 `onMouseLeave` 0ms 立刻关闭。
16. **#15 横版拉宽导致位置偏移**：横版拖拉左/右边会同步偏移 `anchorOffset.x`，而非居中对称扩展。
17. **#16 冗余的独立横/竖切换按钮**：横版工具栏、消息抽屉顶栏、竖版顶栏共存在 3 处独立横竖切换按钮，缺少顶部把手双击切换交互。

### 根因

1. **停靠吸附与几何计算（`window.rs`、`DockMotionShell.tsx`、`dockStateLogic.ts`）**：
   - `window.rs:detect_snap_edge_for_cursor_oriented` 与 `dockStateLogic.ts:detectFloatingSnapCandidate` 在左/右检测前加了 `vertical_mode &&` 屏蔽，导致 `apply_dock_edge_inner` 的「横版贴左/右自动转竖版」不变量从未触发（#2）。
   - `DockMotionShell.tsx` 贴顶态仅留 `gap=12px`，而 `-top-6` 把手向上延伸 `24px` 被视口顶边截断（#1）；横版调宽沿用了单边锚定移位逻辑而非居中对称 `startW + 2 * rawDelta`（#15）。
2. **键盘钩子与全舞台拾取生命周期（`hooks.rs`、`lib.rs`、`pick/mod.rs`）**：
   - `lib.rs:dispatch_state_event` 全舞台 `StateEvent::PenStarted` 仅设置 `pen_active=true` 即提前 `return`；`hooks.rs:DoubleCtrlDetector` 展开态首次抬起 `Ctrl` 无延迟即发 `SingleTapClose`（#6a/#13b）。
   - `hooks.rs:should_emit_outside_click` 未感知原生 `#32770` 模态对话框深度（#9）；`pick/mod.rs:resolve_root_window_at` 在 60Hz 穿透切换滞后时未显式放行可见的 `BAR_HWND_RAW`（#13b）。
3. **DSH / Codex 宿主集成（`harness/dsh_api.rs`、`harness/catalog.rs`、`harness/executors.rs`、`lib.rs`）**：
   - `lib.rs` 在 DSH 在线时仍叠加本地 `custom_workspaces`，`dsh_api.rs` 未交叉校验 `workspace/list` 与归档字段，会话状态解析未覆盖嵌套字段（#8/#11）。
   - `catalog.rs` 无法区分「桌面端 `.codex-global-state.json` 存在但列表已删空」与「未安装桌面端」，回退 SQLite 导致已删工作区复活，且未将新增工作区/会话同步写回 `.codex-global-state.json`（#10）。
4. **前端菜单、视觉与交互状态（`SixColumnPanel.tsx`、`FourSchemes.tsx`、`DesktopBarApp.tsx`、`index.css`）**：
   - `SixColumnPanel.tsx` 将 `overflow-hidden` 直接放在 Level-2 定位外框上，裁剪了 `-right-2.5/-left-2.5` 悬浮桥且无关闭防抖（#14）；`FourSchemes.tsx` 局部持有 `panelOpen` 未随 `collapseBar` 或输入聚焦重置（#12）。

### 改动位置

- `apps/desktop/src-tauri/src/config.rs`：`AppConfig` 新增 `vertical_height: i32`（默认 `540`，夹取 `320..=1200`）与 `hide_bar_during_pick: bool`（默认 `false`）。
- `apps/desktop/src-tauri/src/window.rs`：`compute_dock_collapsed_shape_phys` 与 `is_cursor_in_dock_peek_zone`（贴顶 `10dip` 下移避让，#1）；`detect_snap_edge_for_cursor_oriented`（移除 `vertical_mode &&` 屏蔽，保留竖版贴顶/底不转横版，#2）及对应单元测试。
- `apps/desktop/src-tauri/src/hooks.rs`：`CtrlPhase::WaitingSecond.pending_single_close` + `poll_hold` 延迟单次关闭消除双击长按闪烁（#6a/#13b）；`HookSharedConfig::set_bar_hidden_for_pick`、`begin_native_modal`/`end_native_modal`/`is_native_modal_active` 与 `is_foreground_native_file_dialog`（#9/#13b）及单元测试。
- `apps/desktop/src-tauri/src/lib.rs`：`PickCounterState` 严格单调 `last_issued` 与 `capsules_cleared`/`submitted` 归零（#4）；`NativeModalGuard` 保护目录/文件选择弹窗（#9）；全舞台 `PenStarted`/`PenEnded` 完整实现模式 A（隐藏并恢复）与模式 B（保持可见立即唤出，#6a/#13b）；停止合并过时 DSH `custom_workspaces`（#8）；`harness_register_workspace` 同步 Codex（#10）；透传 `hide_bar_during_pick` 与 `vertical_height` 设置项（#3/#5）。
- `apps/desktop/src-tauri/src/pick/mod.rs`、`pick/blue_selection.rs`：`BAR_HWND_RAW` / `set_bar_hwnd` 支持模式 B 拾取 ATP 自身 UI（#13b）；更新 `[DSB-PICK seq=... badge=...]` 标头（#4）。
- `apps/desktop/src-tauri/src/harness/dsh_api.rs`：`is_dsh_item_archived_or_deleted`、`parse_dsh_active_workspaces`、`workspace/list` 交叉校验与 `[DSH-CATALOG-DIAG]` 日志（#8）；扩展 `parse_dsh_session_state_from_projections` 与 `session/state` 兜底及 `[DSH-SESSION-DIAG]` 日志 + 2 个新增单元测试（#11）。
- `apps/desktop/src-tauri/src/harness/catalog.rs`、`harness/executors.rs`：`has_desktop_global_state` 判定与 `electron-saved-workspace-roots` 读取、`register_codex_workspace`、`sync_codex_thread_to_global_state`、`persistExtendedHistory: true` 及 `[CODEX-CATALOG-DIAG]` / `[CODEX-WRITE-DIAG]` / `[CODEX-TURN-DIAG]` 日志（#10）。
- `apps/desktop/ui/src/dockStateLogic.ts`、`dockStateLogic.test.ts`、`motionConfig.ts`、`tauriBridge.ts`：新增并单测 `resolveDockEdgeChange`（#2）、`computeWidthResize`（#15）、`computeVerticalHeightResize`（#3）、`shouldToggleOrientationOnHandleTap`（#16）、`matchSessionModelAndEffort`（#11）；扩展 `getAppSettings`、`updateAppSettings`、`reportCapsulesCount`。
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx`、`apps/desktop/ui/src/index.css`、`docs/FONT_LICENSES.md`：原创 SVG `feDisplacementMap` 凸面透镜滤镜 `#atp-liquid-lens` + Fresnel 高光 + `[data-liquid-low-spec="1"]` 低配降级（#6b）；按需打包 5 套 SIL OFL 1.1 Latin 字体并绑定 `[data-scheme="daylight"|"liquid"|"linear"]` 独立字族（#13a）。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`、`SixColumnPanel.tsx`、`FourSchemes.tsx`、`DesktopBarApp.tsx`、`App.tsx`：贴顶 28px 留白与折叠 10px 下移（#1）；竖版上下拉高把手（#3）；图标化动态拖动把手（#7）；工具栏「选择模式下隐藏窗口」开关（#5/#13b）；液态玻璃低配降级开关（#6b）；原生目录选择期防关闭保护（#9）；`panelOpen` 受控上提与输入聚焦/收起重置（#12）；Level-2 外框去裁剪 + 24px 悬浮桥 + 180ms 缓冲（#14）；移除 3 处独立横竖切换按钮并接入顶部把手双击切换（#16）。
- `apps/desktop/src/bar-ui.html` 与 6 处版本清单同步递增至 `0.12.9`。

### 回滚方法

```
git revert <v0.12.9 提交哈希>
```

回滚时需连同 `apps/desktop/src/bar-ui.html`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json` 与 `docs/FONT_LICENSES.md` 一并回退，并在本地 Windows 重新执行 `cargo build --release` 以保持单文件 UI 与后端设置项（`vertical_height`、`hide_bar_during_pick`）及 `"pick-hide"` 事件协议一致。

---

## v0.12.8 — 修复侧边停靠 hover 弹出后快速上移立即收起（无法抓取拖动把手）与同秒可见性抖动，补全拖拽/命中区/收起原因观测日志

**提交**：标签 `v0.12.8`（对应缺陷报告 [`docs/BUG_REPORT_v0.12.7_side_dock_fast_move_retract.md`](BUG_REPORT_v0.12.7_side_dock_fast_move_retract.md)）

### 症状

1. 悬浮条停靠在左侧或右侧边、经 hover 弹出后，将鼠标较快地朝顶部拖动把手移动时，悬浮条立即收回，来不及抓住拖动把手（表现为用户视角「无法拖动」）；慢速移动时则保持展开。
2. 期间 Windows 顶层舞台窗口全程维持 `IsWindowVisible=True`（v0.12.6 的 107ms 闪烁未复发），但 `bar.log` 在同一秒内密集出现前端上报的 `[VIS] bar_set_visibility_state visible=true/false` 往复抖动（`pinned=false`）。
3. 竖版侧边栏自顶部把手拖动时，因高度占工作区 84%、顶边接近屏幕顶部，轻微上移易误触发顶部吸附带。

### 根因

1. **单帧 `cursor-left` + 不可取消的前端 `leaveFallbackTimerRef`（证据：`window.rs:start_stage_hit_poller`、`DesktopBarApp.tsx:handleLifecycleAction`）**：
   - `start_stage_hit_poller` 在 16ms 轮询中只要单帧判定 `was_inside && !inside` 即立即推送 `"cursor-left"`，且指针回到条内时从未推送 `"cursor-entered"`。
   - 前端收到 `"cursor-left"` 后无条件启动 `leaveFallbackTimerRef`（420ms 后 `setExpanded(false)`），且 `DockMotionShell` 的 `handleWindowEnter` 仅清理局部 `leaveTimerRef`，无法取消 `DesktopBarApp` 的 `leaveFallbackTimerRef`。
2. **hover 展开 `t=0ms` 立即剔除 `"edge"` 命中矩形 + 顶部把手宽度过窄（证据：`dockStateLogic.ts:collectActiveHitRectsFromSpecs`、`DockMotionShell.tsx:865-874`）**：
   - 展开瞬间 `windowRef` 仍处于滑出前屏外位置（`translate3d(±100% ± 28px)`），但 `collectActiveHitRectsFromSpecs` 立即丢弃 `"edge"` 矩形，在滑入完成前制造屏边命中空洞；顶部拖动把手仅占居中 `min(220px, 75%)`，快速上移极易越出窄把手触发单帧移出。
3. **收起瞬间重触发同秒 `true/false` 抖动（证据：`DockMotionShell.tsx:handleEdgeEnter`）**：
   - `expanded` 刚变 `false` 时，折叠 `"edge"` 热区立刻恢复 `pointerEvents: "auto"`，若指针仍在侧边热区附近即在 110ms 后再次触发 `hover-edge`，随后再度因空洞触发 `cursor-left` 收起。
4. **缺少定位用关键观测日志与侧边拖动顶部吸附排除（证据：`window.rs:begin_bar_drag/step_bar_drag/end_bar_drag/set_stage_hit_rects`、`lib.rs:bar_set_visibility_state`）**：
   - 拖拽起止、`bar_set_hit_rects` 并集包围盒、`cursor-left` 坐标与前端 `setExpanded(false)` 触发原因均无结构化日志；侧边停靠未脱钩前未屏蔽顶部吸附。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增常量 `STAGE_UNION_LEAVE_MARGIN_DIP`（`24`）、`STAGE_CURSOR_LEAVE_CONFIRM_MS`（`260`），以及纯函数/状态机 `compute_hit_rects_union_dip`、`is_dip_point_in_rect_with_margin`、`StageLeaveEvent`、`StagePollerLeaveTracker`。
  - `set_stage_hit_rects` / `invalidate_stage_hit_rects`：计算并去重记录 `[HIT] bar_set_hit_rects count=... union=(x,y w×h)` 日志。
  - `sample_stage_hit_rects` / `start_stage_hit_poller`：保持 `rgn=none` 与精确 `WS_EX_TRANSPARENT` 切换不变，仅当指针连续位于并集包围盒 + `24dip` 容差外 `>= 260ms` 才推送 `"cursor-left"`（附 `pt`、`dip`、`hit_rects`、`hit_any`、`union_hit`、`union`、`outside_ms` 日志）；指针重入时推送 `"cursor-entered"` 并记录日志。
  - `begin_bar_drag` / `step_bar_drag` / `end_bar_drag`：记录 `[DRAG]` 日志（含 `started_edge`、`moved_enough`、`snap_preview`、`undocked_in_drag`）；侧边停靠未向内拉脱前（`started_edge.is_side() && !undocked_in_drag`）跳过边缘吸附判定。
  - 新增 Rust 单元测试 `hit_rects_union_and_margin_containment`、`stage_poller_leave_tracker_requires_continuous_outside_and_resets_on_reentry`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：新增可选参数 `reason: Option<String>` 并在 `[VIS]` 日志中打印触发原因。
  - `bar_report`：新增 `"drag-diag"`（`[DRAG-UI]`）与 `"vis-diag"`（`[VIS-UI]`）日志通道。
- `apps/desktop/ui/src/dockStateLogic.ts`、`apps/desktop/ui/src/dockStateLogic.test.ts`
  - 新增纯函数 `computeUnionHitRect`、`isPointInUnionWithMargin`、`bridgeWindowRectToDockedEdge`、`shouldSuppressRehoverAfterRetract`、`detectFloatingSnapCandidate` 与对应 `node:test` 回归测试。
  - `collectActiveHitRectsFromSpecs`：展开态下扩展 `"window"` 边距并桥接至停靠屏边、纳入 `"drag-handle"`，且在滑入期间保留停靠 `"edge"` 过渡桥消除 `t=0ms` 命中空洞；收起态维持仅保留 `"edge"` 确保桌面 100% 穿透。
- `apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/DesktopBarApp.tsx`
  - `DockMotionShell`：顶部拖动把手热区扩展至整条宽并标记 `data-atp-hit="drag-handle"`；移出判定改为「位于并集包围盒 + 24px 容差外且连续 `>= 260ms`」；收起后增加 `450ms` 再悬停冷却（点击与双击 `Ctrl` 不受限）；接入 `detectFloatingSnapCandidate`（竖版顶部把手拖动排除 `winTop` 误吸附）与 `onDragDiag` 诊断上报。
  - `DesktopBarApp`：收敛所有 `setExpanded(false)` 至 `collapseBar(reason)` 并随 `setBarVisibilityState` 上报具体原因；处理 `"cursor-entered"` 与 `onWindowEnter` 立即取消 `leaveFallbackTimerRef`。
- `apps/desktop/src/bar-ui.html`、各包版本号（`0.12.8`）
  - 重新单文件构建 `bar-ui.html`，同步递增 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json`、`apps/desktop/ui/package-lock.json`、`apps/desktop/package.json`、`package.json` 至 `0.12.8`。

### 回滚方法

```
git revert <v0.12.8 提交哈希>
```

注意：回滚时需连同该次提交中的 `apps/desktop/src/bar-ui.html` 一并回退，保持前后端 `bar_set_visibility_state` 参数（`reason`）与 `"cursor-entered"` 事件协议一致。

---

## v0.12.7 — 修复唤出后 100～190ms 瞬时闪烁自隐、全屏抢鼠标、停靠把手点不动与唤出/关闭毫秒级竞争

**提交**：标签 `v0.12.7`（对应缺陷报告 [`docs/BUG_REPORT_v0.12.6_bar_blink.md`](BUG_REPORT_v0.12.6_bar_blink.md)）

### 症状

1. 双击 `Ctrl` 唤出悬浮条时，实测窗口 `IsWindowVisible` 仅维持 **107～187ms** 即变回 `False`（肉眼只见一次闪烁或看似「完全没反应」）。
2. 闪烁瞬间全屏 `1920×1080` 舞台的 `WS_EX_TRANSPARENT` 被关闭，指针在桌面空白处也感觉「被抢了一下鼠标」。
3. 折叠态停靠把手「看得见却点不动」，或刚点即被判为「点击外部」将悬浮条收起。
4. 隐藏后下一次按 `Ctrl` 在 `bar.log` 中仍显示 `summoned=true -> SingleTapClose`，每次双击都变成「先关后开」甚至同一秒内 `DoubleTapOpen` 后立刻被 `SingleCtrlClose` / `OutsideClick` 关掉。

### 根因

1. **`tao` 内部 `WindowFlags::VISIBLE` 反向抹除 `WS_VISIBLE`（证据：`atp-watch.log` `12:14:22.933 vis=True transp=False` → `12:14:23.041 vis=False transp=True`，以及 `lib.rs:4124` + `window.rs:init_full_stage_bar_window` / `set_stage_ignore_cursor`）**：
   - `"bar"` 在 `WebviewWindowBuilder` 中以 `.visible(false)` 创建，`init_full_stage_bar_window` 直接调用原生 Win32 `ShowWindow(hwnd, SW_SHOWNOACTIVATE)` 而从未调用 `bar_win.show()`，导致 Tauri/`tao` 内部 `WindowFlags` 永久停留在 `VISIBLE = false`。
   - 唤出约 100ms 后，`start_stage_hit_poller` 检测到鼠标在桌面空白处，调用 `bar_win.set_ignore_cursor_events(true)`；`tao` 异步执行 `WindowFlags::apply_diff` 重算 `GWL_STYLE` 时按缓存的 `VISIBLE = false` 写回样式，**在置上 `WS_EX_TRANSPARENT=True` 的同一毫秒顺带剥掉了 `WS_VISIBLE`（`IsWindowVisible=False`）**！
   - 窗口被 `tao` 暗中隐藏后：`start_stage_hit_poller` 因 `visible == false` 恒判 `inside = false`（折叠把手彻底点不动），而 `HookSharedConfig` 仍保留 `vis_tier = 2 (summoned=true)`，导致下一次按 `Ctrl` 必走 `SingleTapClose`；同时 `focus_bar_window_foreground` 无条件调用 `set_stage_ignore_cursor(bar_win, false)` 导致鼠标不在条上时也短暂关闭整屏穿透（「抢鼠标」）。
2. **可见性状态双轨失同步与异步 IPC 乱序（证据：`hooks.rs:HookSharedConfig::is_bar_summoned`、`lib.rs:bar_set_visibility_state` / 启动初始化 `lib.rs:4134`）**：
   - `HookSharedConfig` 仅读取缓存原子位而不校验 `IsWindowVisible(bar_hwnd)`，且启动时在 WebView2 尚未挂载前就预设 `vis_tier = 2`；前端 `setBarVisibilityState` 无单调序号，慢速展开 IPC（含显示器几何同步）晚到时会覆盖较新的收起状态。
3. **`OutsideClick` 在命中矩形未就绪或收起过渡期间误判（证据：`hooks.rs:is_pt_inside_bar_or_hosted` / `low_level_mouse_proc`、`DesktopBarApp.tsx:reportHitRectsNow`）**：
   - 启动或 `invalidate_stage_hit_rects()` 后、前端首批 `bar_set_hit_rects` 尚未到达前，`STAGE_HIT_RECTS` 为空，`on_bar` 恒为 `false`，任何点击都被判为 `OutsideClick`；收起时未按 `expanded` 立即剔除 `"window"` / `"popup"` 矩形，滑入 280ms 过渡期采样间隔过疏。
4. **`DoubleTapOpen` 与 `SingleCtrlClose` / `OutsideClickHide` 毫秒级竞争（证据：`bar.log` `04:14:25 DoubleTapOpen` 同秒紧跟 `SingleTapClose`、`hooks.rs:DoubleCtrlDetector::on_key_up`、`lib.rs:dispatch_state_event`）**：
   - `DoubleTapOpen` 触发后无打开保护窗口（post-open guard），微动抖动或第三次敲击在 100～300ms 内立刻进入 `FirstDown -> SingleTapClose` 将刚唤出的悬浮条关掉。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - `compute_stage_ex_style_for_ignore`、`set_stage_ignore_cursor`：直接在顶层舞台 `HWND` 上同步读写 `GWL_EXSTYLE`（`WS_EX_LAYERED | WS_EX_TRANSPARENT`），彻底绕开 `bar_win.set_ignore_cursor_events` 的异步 `tao::WindowFlags` 样式回写，并在全舞台模式下兜底守护 `IsWindowVisible`。
  - `clean_full_stage_style_preserving_visible`、`bar_borderless_subclass_proc`（`WM_STYLECHANGING`）：当全舞台窗口原本可见（`styleOld & WS_VISIBLE != 0`）时强制保留 `WS_VISIBLE`，从子类化层杜绝 `WS_VISIBLE` 被剥离。
  - `init_full_stage_bar_window`：初始化时调一次 `bar_win.show()` 同步 Tauri/WebView2 可见性标志，随即恢复无激活无边框样式并开启 `WS_EX_TRANSPARENT`；`start_stage_hit_poller` 增加全舞台可见性自愈。
  - `focus_bar_window_foreground`：仅当实时光标位于 `STAGE_HIT_RECTS` 内时才关闭 `WS_EX_TRANSPARENT`，键盘前台聚焦与桌面鼠标穿透解耦，彻底消除唤出瞬间「整屏抢鼠标」。
  - 新增 `has_stage_hit_rects` 及单元测试 `stage_ex_style_and_visible_guard_never_clobber_full_stage_visibility`。
- `apps/desktop/src-tauri/src/hooks.rs`
  - `HookSharedConfig`：新增 `mark_bar_opened`、`is_within_open_guard`、`accept_frontend_vis_seq`、`verify_hwnd_actually_visible`、`is_bar_visible_effective`；`is_bar_summoned` 与鼠标钩子统一联合校验 OS `IsWindowVisible(hwnd)`，若真实窗口不可见则自动复位 `vis_tier = 0`。
  - `should_emit_outside_click`、`low_level_mouse_proc`：在打开后 `350ms` 保护期内或全舞台尚未收到首批 `STAGE_HIT_RECTS` 时抑制 `OutsideClick`。
  - `DoubleCtrlDetector`（`post_open_close_guard_ms = 350`、`last_double_open_ms`）与轮询线程 `can_single_tap_close`：抑制 `DoubleTapOpen` 后 `350ms` 内的抖动/误触 `SingleTapClose`，新增单元测试 `double_tap_open_suppresses_immediate_bounce_single_tap_close_but_allows_later_close`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：接入单调序号 `seq: Option<u64>` 丢弃乱序旧包，展开时调用 `mark_bar_opened()`。
  - `dispatch_state_event`：全舞台唤出分支统一调用 `mark_bar_opened()`，并在 `OutsideClickHide` / `SingleCtrlClose` 分支增加 `350ms` 打开保护期拦截；启动时初始 `vis_tier` 设为 `0`，待前端挂载上报后激活。
- `apps/desktop/ui/src/dockStateLogic.ts`、`apps/desktop/ui/src/dockStateLogic.test.ts`、`apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/DesktopBarApp.tsx`
  - 新增纯函数 `collectActiveHitRectsFromSpecs`、`shouldAcceptVisibilitySeq` 与加密采样序列 `HIT_RECT_SYNC_DELAYS_MS`（`[36, 96, 175, 270, 390]`）及对应 `node:test` 单元测试；`expanded === false` 时立即清空 `"window"` / `"popup"` 命中区（仅保留贴边 `"edge"` 把手），并在每次 `expanded` / `pinned` 变化时附带递增 `seq` 同步回报 Rust。
- `apps/desktop/src/bar-ui.html`、各包版本号（`0.12.7`）
  - 重新单文件构建 `bar-ui.html`，同步递增 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json`、`apps/desktop/package.json`、`package.json`（及对应 lock 文件）至 `0.12.7`。

### 回滚方法

```
git revert <v0.12.7 提交哈希>
```

注意：回滚时需连同该次提交中的 `apps/desktop/src/bar-ui.html` 一并回退，保持前后端 `bar_set_visibility_state` 参数与命中区协议一致。

---

## v0.12.6 — 修复全舞台透明悬浮条鼠标穿透失同步、命中区静默失效、贴边把手不可见与唤出误收起

**提交**：标签 `v0.12.6`（`git log -1 v0.12.6` 查具体哈希）

### 症状

1. 双击 `Ctrl` 唤出后（尤其鼠标不在悬浮条区域内时）再隐藏或收起，**透明全屏窗口持续吞掉整个显示器的鼠标点击**，导致桌面任何软件都点不了（v0.12.5 症状 4 的真实主因）。
2. 启动后约 1.5s / 5s、切换分辨率或唤出重同步后：**折叠状态的边缘把手点不到**，且点击悬浮条内按钮（如「展开竖版侧边栏」）反而被底层钩子当作「点击外部」把悬浮条直接收起（v0.12.5 症状 1、2）。
3. v0.12.5 在全舞台透明模式（`FULL_STAGE_BAR_ACTIVE = true`）下错误走入第一代旧版 `ACTIVE_DOCK` + GDI `SetWindowRgn` 停靠裁剪分支，把全屏 DirectComposition WebView2 窗口缩成局部条并套上 GDI Region，破坏全舞台坐标与动效。
4. 停靠到左/右边缘且无未读圆点时，折叠把手可见像素为 `0px`；上下边缘把手仅用单一极性半透明色，在同色系壁纸/白底窗口上看不见；任务栏位于左/右/顶部时，厚度被错误加到底部 `taskbar_height_dip`。
5. 鼠标刚掠过折叠把手触发 90ms 悬停计时器期间按 `Double-Ctrl` 唤出，计时器随后到点执行 `onExpand("hover-bar")`，把 `lockedOpen` 从 `true` 覆盖成 `false`，导致鼠标一移开悬浮条就自动收起（v0.12.5 症状 3）。
6. 在 Tauri 无边框透明 WebView2 下点击「`+ 添加目录…`」调用 `window.prompt` 静默返回 `null`；竖版 `verticalWidth` 持久化恢复上限（`560`）小于可拖拽保存上限（`620`）；`DesktopBarApp.tsx` 多处异步 `listen()` 卸载时可能泄漏监听器。

### 根因

1. **穿透状态双轨失同步（证据：`window.rs:focus_bar_window_foreground` vs `start_stage_hit_poller`）**：
   - `focus_bar_window_foreground` 直接调用 `bar_win.set_ignore_cursor_events(false)` 关闭系统穿透，但 `start_stage_hit_poller` 用线程局部布尔量 `let mut currently_ignoring = true` 记录状态。
   - 当鼠标在悬浮条外按 `Double-Ctrl` 唤出时，系统真实状态已变为 `ignore = false`，而轮询线程算出 `should_ignore = true`，与局部变量 `currently_ignoring (true)` 相等（`should_ignore != currently_ignoring` 为假），**永远不会补调 `set_ignore_cursor_events(true)`**！即便后续悬浮条透明隐藏（`bar-ui` 仅设 CSS `opacity: 0` 而未销毁 HWND），整块屏幕仍被透明置顶窗口死死拦截。此外 `DesktopBarApp.tsx` 在全屏 `stageRef` 的 `onMouseDown` 上无条件调 `focusBarWindow()`，空白处一旦漏进点击又会再次锁死 `ignore = false`。
2. **命中矩形单向清空未通知前端（证据：`window.rs:invalidate_stage_hit_rects` vs `DesktopBarApp.tsx:reportHitRectsNow`）**：
   - `init_full_stage_bar_window` 的 1.5s / 5s 延迟重同步、`WM_DISPLAYCHANGE` 及唤出时的 `refresh_display_geometry` 都会调用 `invalidate_stage_hit_rects()` 将 `STAGE_HIT_RECTS` 清空为 `[]`，但从未向前端发送重推事件。
   - 前端 `reportHitRectsNow` 看到 DOM 布局签名 `sig === lastHitSignatureRef.current` 未变就跳过 `setBarHitRects`。`STAGE_HIT_RECTS` 长期为空后：轮询线程永远判 `inside = false`（折叠把手无法悬停/点击），而 `hooks.rs` 的 `WH_MOUSE_LL` 在点击悬浮条内部按钮（如切换横/竖版）时因 `stage_hit_test_screen_pt == false` 直接触发 `OutsideClickHide` 把悬浮条收起。
3. **三代架构混用导致 GDI Region 污染（证据：`window.rs:sync_stage_geometry_hwnd`、`lib.rs:apply_vertical_mode` / `bar_drag_reset`）**：
   - 当前入口 `lib.rs` 运行的是第三代全舞台模式（`init_full_stage_bar_window`，`FULL_STAGE_BAR_ACTIVE = true`），由 React 在全屏透明画布内渲染四边停靠与折叠把手。v0.12.5 却在 `sync_stage_geometry_hwnd` 中读取第一代遗留状态 `ACTIVE_DOCK` 并调用 `apply_collapsed_dock_rgn`（Win32 `SetWindowRgn`）；`lib.rs` 的 `apply_vertical_mode` 与 `bar_drag_reset` 也直接调用旧版 GDI 裁剪函数 `open_orientation_morph_rgn` / `slide_docked_bar`。
4. **四边任务栏内边距缺失与把手零可见像素（证据：`window.rs:query_stage_monitor_metrics`、`DockMotionShell.tsx`）**：
   - `MonitorMetricsDip` 只有底部 `taskbar_height_dip`，左/右/顶部任务栏厚度全部被当成底部内边距；`DockMotionShell` 左/右折叠态仅渲染透明热区，无可见握把条。
5. **悬停展开定时器覆盖 `lockedOpen`（证据：`DockMotionShell.tsx:hoverTimerRef` + `DesktopBarApp.tsx:handleExpand`）**：
   - `expanded` 变为 `true` 时未清理 `hoverTimerRef`，迟到的 `"hover-bar"` 回调将 `setLockedOpen(reason !== "hover-bar")` 置为 `false`。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `STAGE_IGNORING_CURSOR: AtomicBool`、`STAGE_APP_HANDLE: OnceLock<AppHandle>`、`set_stage_ignore_cursor`、`notify_full_stage_resynced`：统一维护 OS `set_ignore_cursor_events` 真相源，消除 `focus_bar_window_foreground` 与 `start_stage_hit_poller` 的状态失同步；几何重同步清空命中区后立即推送 `"stage-resynced"` 生命周期事件让前端强制重报命中矩形。
  - `MonitorMetricsDip` / `compute_taskbar_insets_dip` / `query_stage_monitor_metrics`：新增 `taskbar_top_dip`、`taskbar_left_dip`、`taskbar_right_dip`（带 `#[serde(default)]` 向后兼容），按任务栏真实贴边方向分别映射四边内边距，并新增单元测试 `taskbar_insets_dip_maps_only_to_matching_edge`。
  - `sync_stage_geometry_hwnd`：在 `is_full_stage_bar_active()` 为真时严格隔离旧版 `ACTIVE_DOCK` 停靠裁剪分支，始终铺满目标显示器并清除任何残留 GDI `SetWindowRgn`，几何或任务栏变化时触发 `notify_full_stage_resynced()`。
  - `start_stage_hit_poller`：用 `was_inside` 跟踪指针进出，仅在 `was_inside && lbtn_down` 拖拽期间保持捕获，且仅在真实跨出命中区时发送 `"cursor-left"`。
- `apps/desktop/src-tauri/src/lib.rs`
  - `apply_vertical_mode`、`bar_drag_reset`、`bar_set_dock_unread`：增加 `window::is_full_stage_bar_active()` 分支保护，全舞台模式下通过 `push_bar_lifecycle("vertical-mode" | "reset-center")` 驱动前端，不再误调旧版 GDI `SetWindowRgn` 辅助函数。
  - `DoubleCtrlOpen | SummonFromLip | DockEdgeClickExpand` 与 `TrayToggle`：唤出聚焦前先执行 `window::refresh_display_geometry(&bar_win)`。
- `apps/desktop/ui/src/dockStateLogic.ts` & `apps/desktop/ui/src/dockStateLogic.test.ts`
  - 抽离纯状态与几何计算模块（四边方向约束、横竖切换目标边、四边任务栏内边距归一化、视口锚点钳制、`resolveNextLockedOpenOnExpand`、`shouldPushHitRects`）并配套 `node:test` 单元测试。
- `apps/desktop/ui/src/DesktopBarApp.tsx`
  - 监听 `"stage-resynced"` / `"vertical-mode"` / `"reset-center"`，在收到 `"stage-resynced"` 时清空 `lastHitSignatureRef` 立即重报命中区；移除全屏 `stageRef` 空白处误调 `focusBarWindow()`，改到 `[data-atp-hit="bar"]` 内部触发；用 `resolveNextLockedOpenOnExpand` 防止 `"hover-bar"` 降级已锁定的唤出态；修正 `verticalWidth` 持久化上限至 `620`；修复异步 `listen()` 在组件已卸载时的泄漏；将 `window.prompt` 替换为内联工作区路径弹窗；在 `DockMotionShell` 的 `onClick` 冒泡边界拦住内部点击，防止误触发全屏舞台外部收起。
- `apps/desktop/ui/src/components/DockMotionShell.tsx`、`apps/desktop/ui/src/tauriBridge.ts`、`apps/desktop/ui/src/motionConfig.ts`
  - `expanded` 为真时立即取消 `hoverTimerRef`；接入四边任务栏避让内边距；为上/下及左/右折叠把手补齐双极性高对比描边（含左/右边缘 `4px × 64px` 磨砂握把条，亮暗壁纸皆可见）。
- `apps/desktop/src/bar-ui.html`、`README.md`、`README_EN.md`、版本号（`0.12.6`）
  - 重新单文件构建 `bar-ui.html`；对齐 `Cargo.toml`、`tauri.conf.json`、`apps/desktop/ui/package.json` 与此前漂移停留在 `0.3.14` 的 `apps/desktop/package.json`；修正双语 README 中 `Ctrl` 状态机的单/双击进入选择模式说明。

### 回滚方法

```
git revert <v0.12.6 提交哈希>
```

注意：回滚后需同步恢复同次提交中的 `apps/desktop/src/bar-ui.html`，否则新 Rust 生命周期事件与旧前端单文件产物会不一致。

---

## v0.12.5 — 停靠把手看不见、悬浮条消失、消失后仍抢占鼠标

**提交**：标签 `v0.12.5`（`git log -1 v0.12.5` 查具体哈希）

### 症状

1. 停靠到屏幕边缘后，折叠状态的把手不显示。
2. 点击切换竖版/横版，悬浮条消失。
3. 双击 Ctrl 唤出后，鼠标移上去再移开，悬浮条消失。
4. 有时消失之后仍然抢占鼠标，导致桌面什么都点不了。

### 根因

**主因（有日志实证）**：任务栏识别在分辨率切换过程中会算错，推出一个荒谬的可用区。

```
01:01:31 [STAGE] re-synced cursor monitor (0,0,2560,1440) taskbar=Left thickness=1920 work=(1920,0,2560,1440)
01:01:32 [STAGE] re-synced cursor monitor (0,0,1920,1080) taskbar=Absent thickness=0  work=(0,0,1920,1080)
```

两行间隔一秒，分辨率从 2560×1440 变成 1920×1080，正撞上远程桌面连接/断开的切换过程。此时"查询到的显示器"和"真实任务栏矩形"描述的是两套不同桌面：任务栏宽 1920，而显示器报 2560。

v0.12.4 的贴边判定用的是**兜底链**（先看底、再看顶、再看左、再看右），在这种不一致下走进了 `l <= ml + 2` 分支，把任务栏判成 **Left、厚度 1920**，推出 `work=(1920,0,2560,1440)` —— 一个 **640×1440 的细条**。停靠的把手被摆进这条缝里，于是看不见、也点不到。

**次因一**：`sync_stage_geometry_hwnd` 无条件把窗口铺满整屏，但**没有重新套用停靠区域的裁剪**。结果是"全屏窗口 + 无区域裁剪"：看不见，却仍然占据整个屏幕接收点击 —— 这就是症状 4。

**次因二**：命中矩形由前端按**当时的视口**推送，是 DIP 坐标。窗口一被移动/改尺寸，这些矩形就失效了，但没有任何地方作废它们，于是鼠标穿透判断在错误的位置把点击吃掉 —— 症状 4 的另一条路径。

**次因三**：`start_stage_hit_poller` 的穿透判定没有检查窗口是否可见。窗口隐藏后若命中矩形残留，仍会被判为"鼠标在悬浮条上",从而不穿透。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `classify_taskbar_rect`（:329）：把贴边判定从兜底链改为**按贴合距离排序 + 厚度合理性校验**。必须紧贴某边（容差 4px）且厚度小于该方向屏幕尺寸的一半，否则判为 `Absent`（"这里没有要扣掉的任务栏"），不再硬套一个方向。
  - `work_bounds_from_taskbar`（:393）：追加最后一道校验 —— 可用区小于屏幕一半就退回整屏，杜绝细条。
  - `sync_stage_geometry_hwnd`（:1429）：拆成两条路径。
    - **停靠态**：不再按鼠标屏铺满整屏，改为跟随**停靠所在屏**（取 `ACTIVE_DOCK.work_bounds` 中心），重算停靠矩形并重新套用折叠把手区域（`apply_collapsed_dock_rgn`）。
    - **浮动态**：保持铺满整屏。
  - 新增 `invalidate_stage_hit_rects`（:167）：几何变化后作废前端命中矩形，失败方向是"穿透"，不会误吃点击。
  - `start_stage_hit_poller`（:1674）：穿透判定加入 `IsWindowVisible`，不可见一律穿透。
- 新增回归测试 3 条：跨桌面任务栏必须判为 `Absent`、粗带不得被当作任务栏、正常底部任务栏仍能识别。

### 回滚方法

```
git revert <v0.12.5 提交哈希>
```

若只想退回任务栏识别的旧行为，把 `classify_taskbar_rect` 的 `find` 谓词去掉厚度校验即可 —— 但那会重新引入细条可用区，不建议。

### 验证状态

- 单元测试覆盖了"产生细条"的那组具体数值，`work_bounds` 不会再输出小于半屏的区域。
- 启动/唤出时窗口几何与裁剪的一致性**尚待实机复测**（无法脚本化点击界面）。复测时看 `bar.log` 的 `[STAGE]` 行：出现 `docked ... rect=` 即为停靠路径，出现 `thickness=` 且大于屏幕一半即为异常，需回报。

---

## v0.12.4 — 重启后悬浮条停在屏幕中间

**提交**：标签 `v0.12.4`（哈希 `04cf0f3`）

### 症状

重启电脑后，悬浮条不再贴任务栏，而是悬在屏幕中部。双屏且分辨率不同（含远程桌面改分辨率）。

### 根因

启动瞬间系统会短暂报告一个临时显示模式，v0.12.3 前的代码把这套几何**一次性缓存**后再不重读：

```
正常   scale=1.25  rect=(0,0)..(2560,1440)
重启后 scale=1.00  rect=(0,0)..(1600,900)   ← 1600x900 = 2560x1440 ÷ 1.6
```

窗口按临时模式建成 1600×900，界面在自己的 900px 画布里贴底，落到真实 1440 高的屏幕上就成了屏幕中部。

更根本的是用 `rcMonitor - rcWork` 反推任务栏高度 —— 这个差值只在查询时那套分辨率下成立。

### 改动位置

- `apps/desktop/src-tauri/src/window.rs`
  - 新增 `query_taskbar_geometry`（:275）：枚举 `Shell_TrayWnd` 与 `Shell_SecondaryTrayWnd`，按与显示器重叠面积归属，直接从矩形读贴边方向与厚度。
  - 新增 `work_bounds_from_taskbar`（:393）：用任务栏**内沿**推导可用区。
  - 新增 `sync_stage_geometry_hwnd`（:1429）/ `refresh_display_geometry`：重查鼠标屏、重读任务栏、重设窗口、刷新停靠缓存。
  - `query_stage_monitor_metrics`、`apply_bar_layout` 的浮动分支、`query_monitor_work_bounds_at`：改用真实任务栏矩形。
  - `bar_borderless_subclass_proc`：新增 `WM_DISPLAYCHANGE` / `WM_DPICHANGED` 处理。
  - `init_full_stage_bar_window`：改为走统一同步路径，并在启动后 1.5s / 5s 各补一次。
- `apps/desktop/src-tauri/src/lib.rs`
  - `bar_set_visibility_state`：可见时先做一次几何重同步（由此实现"按鼠标所在屏唤出"）。
- 新增 `query_monitor_geometry_at`：按指定点取显示器几何（用于停靠态跟随停靠屏）。

### 回滚方法

```
git revert 04cf0f3
```

注意：回滚 v0.12.4 会让"按鼠标所在屏唤出"一并失效。

---

## v0.12.3 — 重启 DSH 后断连、消息发不进会话、新会话掉进"未分组"

**提交**：标签 `v0.12.3`（哈希 `b136052`）

### 症状

1. 重启 DeepSeek Harness 后悬浮条报"登录令牌已失效 (HTTP 401)"。
2. 从悬浮条发送的消息提示已发送，但目标会话收不到。
3. 从悬浮条新建的对话在 DSH 侧边栏显示为"未分组"，且面板高亮的对话与实际发送目标不一致。

### 根因

1. **令牌每进程失效**：`dsh web` 打印的 `?token=` 由进程内 `randomBytes` 生成，重启即变。旧代码只读 `web.stdout.log` / `LAST-WEB-URL.txt`，宿主一重启全部作废。
2. **单次 401 毁掉凭据**：失效处理在第一次 401 就删除磁盘 cookie，而宿主启动期本来就会返回 401 —— 瞬时失败被放大成永久失联。
3. **参数换位**：`executors.rs` 调用 `start_dsh_turn` 时把 `cwd` 与 `session_id` 传反。两者都是 `Option<String>`，编译器无法察觉，`sessionId` 被填成目录路径，DSH 回 `session/not-found`。
4. **会话归属**：`session/create` 传 `cwd` 建的会话拥有该目录但**不加入任何 workspace**，因此显示"未分组"。

### 改动位置

- `apps/desktop/src-tauri/src/harness/dsh_api.rs`
  - cookie 持久化：`DSH_COOKIE_CACHE_FILE`、`persist_dsh_cookie`、`persisted_dsh_cookie`、`forget_in_memory_cookie`（401 只清内存，不删磁盘）。
  - `collect_live_dsh_launch_candidates`：新增"已持 cookie 的 origin"候选（0b 段）。
  - `resolve_cookie`：内存 → 磁盘 → 令牌交换的阶梯；20 天后主动续期。
  - `create_dsh_session`：改为先 `workspace/create` 拿 `workspaceId`，再建会话；新增 `ensure_dsh_workspace`。
  - 新增 `DshTurnTarget`：把 `session_id` 与 `cwd` 收进具名结构体，从类型上禁止换位。
  - `load_catalog` / 轮次失败补日志。
- `apps/desktop/src-tauri/src/dsh.rs`：自启 `dsh web` 时把入口链接重定向进 `web.stdout.log` 并回读。
- `apps/desktop/src-tauri/src/harness/executors.rs`：改用具名 `DshTurnTarget`。
- `apps/desktop/ui/src/commandMatrix.ts`：`resolveSelectionLabels` 在 `__new__` 时返回独立"新对话"，不再回退到 `sessions[0]`。
- `apps/desktop/ui/src/DesktopBarApp.tsx`：新增 `sessionChosenRef` / `adoptNewest`，目录加载后自动采纳最新会话，用户选择后不再覆盖。
- `apps/desktop/src/bar-ui.html`：上述前端改动的重新打包产物。

### 回滚方法

```
git revert b136052
```

单独回滚某一项：
- 只回滚会话归属 → 还原 `create_dsh_session` 为直接传 `cwd`。
- 只回滚凭据策略 → 把 `forget_in_memory_cookie` 恢复为删除磁盘记录（不建议，会复发永久失联）。


---

## 2026-12-02 · 移除全部远端/沙盒环境逻辑 + 实现 Antigravity 本机双向同步

### 症状

1. 设置菜单与后端仍保留大量 Docker / WSL / SSH / Remote HTTP 连接配置弹窗与传输包装（用户明确要求以后仅使用本机默认环境，删除远端与沙盒代码/界面）。
2. Antigravity 与 ATP 设置菜单未实现双向同步：
   - 空白对话（`__new__`）下 `load_session_state` 直接早退返回全空，未回读本机默认模型/思考等级/授权预设。
   - `parse_antigravity_model_and_effort` 返回带后缀的旧模型 ID（如 `gemini-4-neon-high`），与 `agy acp configOptions` 返回的基模型族 ID（`gemini-4-neon`）不一致；模式预设缺少 `turbo` / `accept-edits` 映射。
   - 目录加载未读取 `~/.gemini/config/projects/*.json`（含 `sidecar` 过滤与 `projectsOrder` 排序），导致主程序注册的工作区（含空工作区）不同步；在 ATP 新建工作区未写入 `~/.gemini/config/projects/<uuid>.json`；新建对话未通过官方 `--antigravity-sidecar` 调用 `ConversationService/CreateConversation` 落在对应 `projectId` 中。
   - 缺少对 `~/.gemini` 目录的事件驱动文件监听，且前端 `DesktopBarApp.tsx` 未注册 `window.__DSB_HARNESS_SYNC__`。

### 根因

1. 早期多环境兼容在 `env.rs`、`remote.rs`、`HarnessEnvModal.tsx` 等多处引入了 Docker/WSL/SSH/Remote HTTP 与 `sandbox_enabled` 分支，污染本机路径与 UI。
2. Antigravity 同步缺少：统一基模型 ID 契约、本机工作区/对话双向写入路径（`~/.gemini/config/projects/*.json` + `ConversationService/CreateConversation`），以及 `ReadDirectoryChangesW` 零轮询监听。

### 改动位置

- **删除远端/沙盒文件**：删除 `apps/desktop/src-tauri/src/harness/env.rs`、`apps/desktop/src-tauri/src/harness/remote.rs`、`apps/desktop/ui/src/components/HarnessEnvModal.tsx`，以及 `permissions/autogenerated/harness_{get_profiles,save_profile,detect_environments}.toml`。
- **新增 `apps/desktop/src-tauri/src/harness/local_options.rs`**：仅保留本机目录解析、`.cmd` 本地命令封装、`merge_custom_workspaces`，以及 Codex / Claude / Antigravity 本机配置读写与双向写回（含 `sync_antigravity_prefs` 回声抑制时间戳标记）。
- **清理远端/沙盒符号**：精简 `config.rs`、`broker.rs`、`build.rs`、`capabilities/local.json`、`codex_watch.rs`、`harness/dsh_api.rs`、`harness/executors.rs`、`harness/mod.rs`、`acp.rs`、`lib.rs`、`tauriBridge.ts`、`FourSchemes.tsx`、`SixColumnPanel.tsx`、`DesktopBarApp.tsx`。
- **`apps/desktop/src-tauri/src/acp.rs`、`harness/transcript.rs`、`harness/mod.rs`**：统一 Antigravity 基模型族 ID 与 per-model `efforts` 映射、补齐 `turbo`/`accept-edits`/`plan` 预设及 `plan_execute` 解析、移除 `__new__` 早退并回退读取 `antigravity-cli/settings.json`，同步实时 `list_harness_availability` 标签。
- **`apps/desktop/src-tauri/src/harness/catalog.rs` & `lib.rs`**：读取 `~/.gemini/config/projects/*.json`（自动剔除 `sidecar` 内部项目）并按 `%APPDATA%/Antigravity/app_storage.json` `projectsOrder` 排序；新增 `register_antigravity_workspace` 在添加工作区时原生生成规范项目 JSON。
- **`apps/desktop/src-tauri/src/harness_sync.rs` & `executors.rs` & `lib.rs`**：`--antigravity-sidecar` 支持通过官方 `ConversationService/CreateConversation`（`ANTIGRAVITY_LS_ADDRESS` + `ANTIGRAVITY_CSRF_TOKEN`）按指定 `projectId` / `model` 建空对话或首条消息建对话；前端 `createHarnessSession` 透传 `workspaceId` / `model` / `effort`。
- **新增 `apps/desktop/src-tauri/src/antigravity_watch.rs`**：Win32 `ReadDirectoryChangesW` 零轮询监听 `~/.gemini/{antigravity,antigravity/annotations,config/projects,antigravity-cli}` 变更，220ms 去抖后推送 `antigravity-state-changed` 至 `DesktopBarApp.tsx`，并注册 `window.__DSB_HARNESS_SYNC__`。
- **`apps/desktop/src/bar-ui.html`**：重新构建嵌入的单文件 UI 产物。

### 回滚方法

1. 从上一提交恢复已删除的 6 个远端/沙盒文件及被改动源码：`git checkout HEAD -- apps/desktop/ docs/`；删除新增的 `apps/desktop/src-tauri/src/antigravity_watch.rs` 与 `apps/desktop/src-tauri/src/harness/local_options.rs`。
2. 重新执行 `npm --prefix apps/desktop/ui run build`、`npm run verify:bundle` 与 `cargo build --release` 即可恢复原状态。
