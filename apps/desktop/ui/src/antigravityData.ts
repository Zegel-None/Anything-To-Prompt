import type { ChatTurn, PickAttachment } from "./harnesses";

export type ProposalId = "daylight" | "acrylic" | "island";
export type ThemePolarity = "light" | "dark";
export type AgMode = "planning" | "fast";

export interface AgState {
  model: string;
  mode: AgMode;
}

export interface ProposalMeta {
  id: ProposalId;
  code: string;
  name: string;
  tagline: string;
  traits: string[];
}

export const AG_MODELS = [
  { id: "gemini-3-pro", label: "Gemini 3 Pro", note: "复杂任务规划与多模态代码" },
  { id: "claude-opus", label: "Claude Opus", note: "深度架构审阅与重构" },
  { id: "gemini-flash", label: "Gemini Flash", note: "低延迟日常快速执行" },
] as const;

export const AG_PICK_POOL: PickAttachment[] = [
  { id: "p-1", title: "重建按钮", appName: "SolidWorks", kind: "button", resolution: "128×34", accentColor: "#2563EB" },
  { id: "p-2", title: "502堆栈", appName: "Edge DevTools", kind: "region", resolution: "610×196", accentColor: "#D97706" },
  { id: "p-3", title: "BOM明细表", appName: "Excel", kind: "table", resolution: "780×310", accentColor: "#059669" },
  { id: "p-4", title: "特征树草图", appName: "SolidWorks", kind: "button", resolution: "184×28", accentColor: "#2563EB" },
  { id: "p-5", title: "导出STEP", appName: "SolidWorks", kind: "button", resolution: "96×30", accentColor: "#2563EB" },
  { id: "p-6", title: "请求头面板", appName: "Edge DevTools", kind: "region", resolution: "520×160", accentColor: "#D97706" },
  { id: "p-7", title: "单价汇总列", appName: "Excel", kind: "table", resolution: "240×420", accentColor: "#059669" },
  { id: "p-8", title: "置顶开关", appName: "ATP 悬浮条", kind: "button", resolution: "32×32", accentColor: "#7C3AED" },
  { id: "p-9", title: "终端报错行", appName: "PowerShell", kind: "region", resolution: "690×88", accentColor: "#DC2626" },
  { id: "p-10", title: "装配体配合", appName: "SolidWorks", kind: "button", resolution: "152×26", accentColor: "#2563EB" },
  { id: "p-11", title: "审批状态列", appName: "飞书文档", kind: "table", resolution: "410×260", accentColor: "#059669" },
  { id: "p-12", title: "模型下拉框", appName: "Codex", kind: "button", resolution: "164×34", accentColor: "#7C3AED" },
];

export const AG_INITIAL_PICKS: PickAttachment[] = AG_PICK_POOL.slice(0, 3);

export const AG_INITIAL_MESSAGES: ChatTurn[] = [
  {
    id: "ag-init-1",
    role: "user",
    text: "帮我检查这几个控件关联的刷新链路，定位为什么点击后状态不同步。",
    attachments: AG_PICK_POOL.slice(0, 3),
  },
  {
    id: "ag-init-2",
    role: "assistant",
    text: "已读取 3 个拾取目标的标注截图与位置上下文。根因是失焦回调把 `summoned` 提前置为 `false`，仅需在非置顶时触发即可：\n\n```rust\nif !state.pinned {\n  state.summoned = false;\n}\n```",
  },
];

export const PROPOSALS: ProposalMeta[] = [
  {
    id: "daylight",
    code: "方案 A",
    name: "云端瓷釉",
    tagline: "柔和内嵌胶囊 + Material 表面层次，干净克制不抢眼",
    traits: ["柔和胶囊层级", "浅色瓷白 / 暗色雾石", "Google 蓝焦点"],
  },
  {
    id: "acrylic",
    code: "方案 B",
    name: "液态玻璃",
    tagline: "Win11 亚克力实时毛玻璃 + Spotlight 单体浮舱，无厚重顶栏",
    traits: ["实时磨砂通透", "Spotlight 一体化输入", "亮玻璃 / 暗玻璃"],
  },
  {
    id: "island",
    code: "方案 E",
    name: "双层悬浮舱",
    tagline: "纯粹主输入胶囊与下方独立控制浮岛分离，竖版底部悬空孤岛输入",
    traits: ["双层分离结构", "主输入区零干扰", "浅色 / 暗色浮岛"],
  },
];

export const AG_REPLY_FACTORY = (text: string, state: AgState, pickCount: number): string => {
  const modelName =
    AG_MODELS.find((m) => m.id === state.model)?.label ?? state.model;
  const modeLabel = state.mode === "planning" ? "Planning" : "Fast";
  const attachNote =
    pickCount > 0 ? `已随消息附带 ${pickCount} 项屏幕拾取截图。` : "纯文本指令已投递。";
  return `已通过 **${modelName}**（${modeLabel}）接收：\n\n${text}\n\n${attachNote}`;
};
