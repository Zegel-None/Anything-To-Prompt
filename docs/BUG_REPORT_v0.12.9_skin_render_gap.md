# BUG 报告：三套皮肤在 HTML 预览与真实桌面窗中的渲染差异过大（v0.12.9）

- 版本：`0.12.9++`（本地构建 `1b805e4`，运行 PID 8632）
- 平台：Windows 11，2560×1440 @125%
- 报告时间：2026-12-02
- 结论来源：界面截图对比 + 代码走查，**未修改业务代码**

---

## 一、现象

同一个 `bar-ui.html`，在浏览器（AI Studio 预览）里与在真实桌面窗里渲染出的效果**差距极大**，三套皮肤都是如此。

| 皮肤 | 预览 | 实际 |
|---|---|---|
| 液态玻璃 | 有背景透视、边缘折射、高光 | 一块均匀的浅灰半透明填充，**看不到任何背景内容** |
| 终端风 | 深色底 + 绿色等宽质感 | 近乎纯白底，只剩边框和等宽字体 |
| 新拟物派 | 深色、有明显明暗浮雕 | 浅灰渐变，浮雕感消失大半 |

### 液态玻璃（差异最大）

![预览](bug-reports/v0.12.9-liquid-glass/assets/01-preview-liquid-glass.png)
![实际](bug-reports/v0.12.9-liquid-glass/assets/02-actual-liquid-glass.png)

### 终端风

![预览](bug-reports/v0.12.9-liquid-glass/assets/03-preview-terminal.png)
![实际](bug-reports/v0.12.9-liquid-glass/assets/04-actual-terminal.png)

### 新拟物派

![预览](bug-reports/v0.12.9-liquid-glass/assets/05-preview-neumorphism.png)
![实际](bug-reports/v0.12.9-liquid-glass/assets/06-actual-neumorphism.png)

## 二、根因

### 主因：`backdrop-filter` 在透明窗口里"没有东西可模糊"

全部玻璃质感由 CSS `backdrop-filter` 实现：

- `apps/desktop/ui/src/index.css:158` 起多处 `backdrop-filter: blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)`
- `apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx:250` 动态写入 `backdrop-filter: url(#atp-lg-N_filter) blur(6px) ...`
- `apps/desktop/ui/src/index.css:138` 的注释也写明该效果由 `LiquidGlassSvgDefs.tsx` 注入

`backdrop-filter` 的语义是"模糊**本页面内、该元素背后已经绘制的内容**"。它**不会采样窗口背后的桌面**（WebView2/Chromium 均如此，透明窗口也一样）。

- **预览环境**：AI Studio 页面里给玻璃下方铺了彩色代码窗口/渐变，于是模糊有内容 → 呈现真实玻璃
- **实际环境**：悬浮条窗口是**全屏透明舞台**，页面背景全透明，元素背后什么都没有 → 模糊一片空气，结果只剩下元素自身的 `rgba()` 填充与内阴影 → 均匀浅灰

这解释了三套皮肤的共同退化：它们都依赖"背景内容透过玻璃被折射"，而实际环境里这个前提不存在。

### 次因：`backdrop-filter: url(#svg-filter)` 的支持不确定

`LiquidGlassSvgDefs.tsx` 把 SVG 滤镜引用拼进 `backdrop-filter` 的**第一个函数位**：

```ts
el.style.backdropFilter = filterCss;   // 形如 url(#atp-lg-1_filter) blur(6px) ...
```

Chromium 对 `backdrop-filter` 里的 `url()` 支持历来不稳定（部分版本直接丢弃整个滤镜链）。若该值被判定无效，**连 `blur(6px)` 也会一起失效**，退化会从"模糊了空白"进一步变成"完全没模糊"，与截图中"干净得像纯色块"的表现一致。

判定方法：在真实窗里用 `getComputedStyle(el).backdropFilter` 读回实际生效值，若返回 `none` 即为该原因。

### 已排除

- **低配降级开关未默认开启**：`data-liquid-low-spec` 来自用户偏好（`DesktopBarApp.tsx:228` 读持久化 `liquidGlassLowSpec`，默认 `false`），不是自动检测，因此不是主因。但若用户曾手动打开过该开关，会叠加同样的平铺效果，排查时应先确认其值。
- **后端未做窗口级毛玻璃**：`git grep SetWindowCompositionAttribute / ACCENT_ENABLE / SYSTEMBACKDROP` 无命中；`DwmSetWindowAttribute` 只用于 `DWMWA_NCRENDERING_POLICY`。也就是说窗口本身没有系统级模糊，玻璃完全依赖 CSS。

## 三、修复方向（三选一，按推荐度排序）

### A. 在页面内合成"背景层"（推荐，改动最可控）

既然窗口背后不可采样，就把"背后"搬进页面：

1. 悬浮条显示时抓一张**桌面截图**（项目已有截图能力，`pick` 模块在用）
2. 作为页面最底层绘制（`position: fixed` + 全屏），并做一次强模糊
3. 玻璃元素的 `backdrop-filter` 模糊这层截图 → 视觉与预览一致，且完全自足

代价：需要一张截图的生命周期管理（显示时抓、隐藏时释放）；窗口移动时不需重抓（截图是屏幕坐标下的静态图像，玻璃随窗口移动时"透过"的画面应随之平移，需要按窗口偏移裁切）。

### B. 用 Windows 系统级背景材质

对悬浮条窗口启用 DWM 系统背景（`DWMWA_SYSTEMBACKDROP_TYPE` = Transient/Acrylic）。真实采样桌面，无需截图。

风险：当前舞台是**全屏透明 + 无区域裁剪**的 DirectComposition 结构，系统背板可能整块铺满屏幕而不是只作用于条体；且与现有 `WS_EX_LAYERED` + 逐像素透明的组合兼容性未知，需实测。

### C. 修正滤镜链的写法（必须做，与 A/B 不冲突）

把 `backdrop-filter` 拆成两段：SVG 折射改用 `filter: url(#...)` 或叠加一个独立层，`backdrop-filter` 只保留 `blur()/contrast()/saturate()` 这类被广泛支持的标准函数，避免 `url()` 导致整条链失效。

## 四、验收标准

1. 液态玻璃皮肤在真实桌面窗中，能看见背后内容的模糊与沿边缘的折射位移（与预览截图对比，主要结构一致）
2. 终端风、新拟物派在真实环境中各自呈现其设计基底色与浮雕关系，不再是"白底 + 边框"
3. `getComputedStyle(玻璃元素).backdropFilter` 在真实窗中不为 `none`
4. 拖动悬浮条时，玻璃内的背景内容随之平移（不能是固定贴图）
5. 在纯白与深色壁纸下各截一张图，均不应退化为均匀色块
6. 帧率不低于 45fps（可用现有低配开关作为兜底降级）

## 五、复现步骤

1. 启动 v0.12.9++，把皮肤切到「液态玻璃」
2. 与 `apps/desktop/src/bar-ui.html` 在浏览器（加 `?mode=desktop`）中的同一皮肤对比
3. 观察：浏览器中玻璃下方有代码窗口与渐变被模糊；真实窗中玻璃为均匀浅灰
4. 换「终端风」「新拟物派」重复，差异同样明显

## 六、备注

预览与真实的差异不是"预览造假"，而是**预览环境自动提供了玻璃所需的背景内容**，而真实环境是透明窗口。这意味着任何依赖 `backdrop-filter` 的设计，在桌面悬浮窗场景都必须显式提供背景层（方案 A）或改用系统材质（方案 B），否则一律会退化成纯色块。
