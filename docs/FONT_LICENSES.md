# 字体与视觉组件开源授权清单（v0.12.10）

本项目所有打包进入单文件前端产物 `apps/desktop/src/bar-ui.html` 的字体与光学玻璃滤镜均采用**允许免费商用、可再分发且无传播限制**的开源协议，未包含任何微软雅黑、苹方（PingFang）、SF Pro 等专有系统字体文件。

## 1. 五套皮肤独立字体方案（SIL OFL 1.1）

所有字体均通过 `@fontsource/*` npm 包按需引入 **Latin 子集（400 / 500 / 600 字重，WOFF2）**，CJK 回退直接使用宿主操作系统已安装字体（`sans-serif` / `monospace`），避免打包体积膨胀。

| 皮肤 (`data-scheme`) | 定位 | 打包字体（Sans / Mono） | npm 包名与版本 | 开源协议 | 上游出处 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **方案 A · 日光素笺 (`daylight`)** | 现代温和人文感 | **Plus Jakarta Sans** + **JetBrains Mono** | `@fontsource/plus-jakarta-sans@^5.3.0`<br>`@fontsource/jetbrains-mono@^5.3.0` | **SIL Open Font License 1.1 (OFL-1.1)** | Tokotype (`https://github.com/tokotype/PlusJakartaSans`)<br>JetBrains (`https://github.com/JetBrains/JetBrainsMono`) |
| **方案 B · 液态玻璃 (`liquid`)** | 圆润几何呼吸感 | **Outfit** + **JetBrains Mono** | `@fontsource/outfit@^5.3.0`<br>`@fontsource/jetbrains-mono@^5.3.0` | **SIL Open Font License 1.1 (OFL-1.1)** | Rodrigo Fuenzalida / Outfit.io (`https://github.com/Outfitio/Outfit-Fonts`)<br>JetBrains (`https://github.com/JetBrains/JetBrainsMono`) |
| **方案 C · Linear 锐利 (`linear`)** | 锐利工程等宽感 | **IBM Plex Sans** + **IBM Plex Mono** | `@fontsource/ibm-plex-sans@^5.3.0`<br>`@fontsource/ibm-plex-mono@^5.3.0` | **SIL Open Font License 1.1 (OFL-1.1)** | IBM Corp. (`https://github.com/IBM/plex`) |
| **方案 D · 终端风 (`terminal`)** | CLI 极客纯等宽荧光绿 | **JetBrains Mono**（全局纯等宽） | `@fontsource/jetbrains-mono@^5.3.0` | **SIL Open Font License 1.1 (OFL-1.1)** | JetBrains (`https://github.com/JetBrains/JetBrainsMono`)；视觉规范参考 StyleKit Developer Terminal |
| **方案 E · 新拟物派 (`neumorphism`)** | 柔塑同色双阴影立体感 | **Plus Jakarta Sans** + **JetBrains Mono** | `@fontsource/plus-jakarta-sans@^5.3.0`<br>`@fontsource/jetbrains-mono@^5.3.0` | **SIL Open Font License 1.1 (OFL-1.1)** | Tokotype / JetBrains；视觉规范参考 StyleKit Neumorphism |

### SIL OFL 1.1 商用合规说明
- 允许免费用于商业及非商业软件、静态内嵌于单文件 HTML/EXE 安装包中分发。
- 禁止单独以字体产品名义售卖原字体文件，且修改版不得保留原 Reserved Font Name；本项目仅原样打包分发，完全符合 SIL OFL 1.1 条款。
- 上述 5 个字体包的 Latin 400/500/600 WOFF2 原始体积合计约 **262 KB**（Base64 内联至 `bar-ui.html` 增量约 ~350 KB，远低于 `< 1.5 MB` 预算上限）。

## 2. 方案 B 液态玻璃光学滤镜组件

| 组件 | 文件位置 | 授权协议 | 技术说明与上游出处 |
| :--- | :--- | :--- | :--- |
| `liquidGlassEngine` + `LiquidGlassSvgDefs` | `apps/desktop/ui/src/liquidGlassEngine.ts`<br>`apps/desktop/ui/src/components/LiquidGlassSvgDefs.tsx` | **MIT License**（允许免费商用与再分发） | 完全参考 [`xiaofangstudio/liquid-glass-web`](https://github.com/xiaofangstudio/liquid-glass-web)（MIT）及上游 [`shuding/liquid-glass`](https://github.com/shuding/liquid-glass)（MIT, © Shu Ding）逐项移植：基于内缩圆角矩形 SDF (`roundedRectSDF(ix, iy, 0.3, 0.2, 0.6)`) 与 `maxScale * 0.5` 归一化在离屏 Canvas 生成逐元素位移贴图，挂载 `filterUnits="userSpaceOnUse"` 的 `<feDisplacementMap>` 并通过 `ResizeObserver` 随尺寸实时重算，叠加按压加厚、椭球轮廓体积光、玻璃间 `soft-light` 互照及阻尼弹簧果冻物理，并保留 `[data-liquid-low-spec="1"]` 低配降级开关。 |
