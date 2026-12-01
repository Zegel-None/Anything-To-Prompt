# BUG 报告：三段式把手未出现 + 胶囊分类/详情未接线（v0.12.9++）

- 版本：`0.12.9++`（开发者提交 `1b805e4`，本地构建部署后 PID 47572）
- 报告时间：2026-12-02
- 结论来源：产物与源码对照 + 代码走查，**业务代码未改动**

---

## 一、三段式把手在真实界面里不存在

### 现象

业主反馈：把手的「左=切换横竖 / 中=拖动 / 右=回中」三段结构没有出现，看到的仍是旧的单段把手。

### 证据：源码里有，提交的产物里没有

源码 `apps/desktop/ui/src/components/DockMotionShell.tsx:1212` 起确实实现了三段结构：

```
左段：<button data-testid="handle-toggle-orientation" ...>   （切换横竖）
中段：<div data-drag-handle="true" data-testid="handle-drag-zone" ...>  （唯一绑定拖动）
右段：<div data-testid="handle-reset-center" ...>            （回中）
```

但**开发者提交的 `apps/desktop/src/bar-ui.html` 里这三个测试标识一个都不存在**：

| 标记 | 当前源码 | 提交的产物 | 我重新打包后 |
|---|---|---|---|
| `handle-toggle-orientation` | 有 | **无** | 有 |
| `handle-drag-zone` | 有 | **无** | 有 |
| `handle-reset-center` | 有 | **无** | 有 |

产物体积也能佐证两者不是同一份代码：提交的产物 2,172,321 字符，同一份源码重新打包出来是 1,819,722 字符。

### 结论

**提交的 `bar-ui.html` 不是从当前源码构建的**——它来自更早的版本。所以开发者虽然在源码里实现了三段把手，交付的二进制里仍是旧把手。

这不是"忘了提交产物"，而是"提交了过期产物"，比前者更难发现：文件确实变了、体积也变大了，但内容不对应源码。

### 已处理

用 `SINGLE_FILE=1 vite build` 重新打包并部署。运行时 `bar_set_hit_rects` 的并集从 `740×152` 变为 `740×176`，与把手由单行胶囊改为 `h-10` 三段条的预期一致，说明新结构已进入运行态。

### 建议

在仓库加一条构建产物一致性检查（CI 或 pre-push）：重新构建 `bar-ui.html` 后与工作区副本比对，不一致就失败。产物与源码不同步这个问题已经连续出现 6 次，靠人工发现不可靠。

---

## 二、胶囊「默认只显示分类、悬停显示详情」未接线

### 现象

业主反馈：胶囊默认仍然显示整段文字，没有变成「只显示分类（文字/按钮/表格…），悬停才展开具体内容」。

### 证据：模块写了，但全项目没有调用方

新增了 `apps/desktop/ui/src/capsuleFormat.ts`，导出 `formatCapsulePresentation`，并配了 `capsuleFormat.test.ts`。但全仓库搜索 `capsuleFormat` 只有两处命中：

```
apps/desktop/ui/src/capsuleFormat.ts:183:  export function formatCapsulePresentation(
apps/desktop/ui/src/capsuleFormat.test.ts:6:   formatCapsulePresentation,
```

**没有任何 UI 组件 import 它。** 实际渲染胶囊的 `PickPillStrip.tsx`（第 25 行起）也没有使用该模块。

也就是说：分类/详情的格式化逻辑已经写好并通过单元测试，但**从未接入渲染链路**，属于死代码。

### 建议

1. 在胶囊渲染处（`PickPillStrip.tsx` 及 `DockMotionShell.tsx` 的胶囊列表）改用 `formatCapsulePresentation` 的输出：默认渲染 `badge`（分类），悬停渲染 `summary`（详情）
2. 悬停展开时的尺寸变化会改变命中矩形，必须同步推 `bar_set_hit_rects`，否则鼠标移到展开内容上会被判为移出（此前已出现过同类问题）
3. 补一条端到端断言：默认态胶囊内不出现详情文本，悬停后出现

### 验收标准

1. 连续拾取文字、按钮、背景、表格各一个，默认态四个胶囊都只显示分类徽标与序号
2. 悬停任一胶囊，显示完整详情且不被截断
3. 悬停展开后鼠标在展开区域内移动，胶囊不收起
4. 胶囊默认态宽度可容纳「分类徽标 + 序号」，不出现省略号

---

## 三、两条问题的共同教训

两次都是「源码改了、产物没跟上」的不同变体：

- 三段把手：产物是从旧源码构建的（内容过期）
- 胶囊：模块写好了但没被引用（连线缺失）

这两类都无法靠"看提交里有没有改 bar-ui.html"发现，只能靠**产物与源码的一致性检查**和**端到端断言**。建议把这两项加入发布前检查清单。
