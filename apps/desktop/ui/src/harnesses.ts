export type HarnessId = "dsh" | "codex" | "claude" | "antigravity";

export type PickCapsuleCategory =
  | "text"
  | "button"
  | "background"
  | "table"
  | "image"
  | "icon"
  | "window"
  | "log"
  | "code"
  | "region";

export interface PickAttachment {
  id: string;
  title: string;
  appName: string;
  kind: "button" | "region" | "table";
  resolution: string;
  accentColor: string;
  category?: PickCapsuleCategory | string;
  categoryLabel?: string;
  seq?: number;
  summary?: string;
  imagePaths?: string[];
  promptText?: string;
}

export interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  text: string;
  attachments?: PickAttachment[];
}

export interface ModelOption {
  id: string;
  label: string;
  note: string;
}

export interface HarnessConfig {
  id: HarnessId;
  name: string;
  shortName: string;
  placeholder: string;
  accent: string;
  shellBg: string;
  shellBorder: string;
  headerBg: string;
  composerBg: string;
  composerBorder: string;
  composerFocusBorder: string;
  composerRadius: string;
  userBubbleBg: string;
  userBubbleText: string;
  sendBtnClass: string;
  useSerifProse: boolean;
  models: ModelOption[];
  defaultModel: string;
  initialMessages: ChatTurn[];
  initialPicks: PickAttachment[];
  replyTemplate: (userText: string, state: HarnessControlState) => string;
}

export interface HarnessControlState {
  model: string;
  // DSH
  deepThink: boolean;
  workspace: string;
  // Codex
  codexEffort: number; // 0..5
  codexPermission: "suggest" | "workspace" | "full";
  // Claude
  claudeThinking: boolean;
  // Antigravity
  agMode: "planning" | "fast";
}

export const CODEX_EFFORTS = [
  { id: 0, label: "无", short: "无", desc: "直接响应，不展开推理" },
  { id: 1, label: "极低", short: "极低", desc: "轻量补全与简单修改" },
  { id: 2, label: "低", short: "低", desc: "快速定位常规问题" },
  { id: 3, label: "中", short: "中", desc: "平衡速度与代码推理" },
  { id: 4, label: "高", short: "高", desc: "跨文件复杂修改推荐" },
  { id: 5, label: "超高", short: "超高", desc: "深层架构与疑难排障" },
] as const;

export const CODEX_PERMISSIONS = [
  { id: "suggest", label: "仅建议", desc: "只读分析，变更前询问" },
  { id: "workspace", label: "工作区写入", desc: "允许读写当前项目文件" },
  { id: "full", label: "完全访问", desc: "自动执行命令与外部工具" },
] as const;

export const DSH_WORKSPACES = [
  "Deepseek Bar",
  "DSH-ZegelUI",
  "SolidWorks 自动化",
] as const;

export const PICK_PRESETS: PickAttachment[] = [
  {
    id: "pick-sw-btn",
    title: "重建模型按钮",
    appName: "SolidWorks",
    kind: "button",
    resolution: "128×36",
    accentColor: "#3B82F6",
  },
  {
    id: "pick-err-panel",
    title: "接口 502 堆栈区",
    appName: "Edge DevTools",
    kind: "region",
    resolution: "640×210",
    accentColor: "#F59E0B",
  },
  {
    id: "pick-bom-table",
    title: "BOM 明细表区域",
    appName: "Excel",
    kind: "table",
    resolution: "820×340",
    accentColor: "#10B981",
  },
];

export const DEFAULT_CONTROL_STATES: Record<HarnessId, HarnessControlState> = {
  dsh: {
    model: "deepseek-r1",
    deepThink: true,
    workspace: "Deepseek Bar",
    codexEffort: 3,
    codexPermission: "workspace",
    claudeThinking: false,
    agMode: "planning",
  },
  codex: {
    model: "gpt-5.4",
    deepThink: false,
    workspace: "Deepseek Bar",
    codexEffort: 4,
    codexPermission: "full",
    claudeThinking: false,
    agMode: "planning",
  },
  claude: {
    model: "sonnet-4.6",
    deepThink: false,
    workspace: "Deepseek Bar",
    codexEffort: 3,
    codexPermission: "workspace",
    claudeThinking: true,
    agMode: "planning",
  },
  antigravity: {
    model: "gemini-3-pro",
    deepThink: false,
    workspace: "Deepseek Bar",
    codexEffort: 3,
    codexPermission: "workspace",
    claudeThinking: false,
    agMode: "planning",
  },
};

export const HARNESSES: Record<HarnessId, HarnessConfig> = {
  dsh: {
    id: "dsh",
    name: "DeepSeek Harness",
    shortName: "DSH",
    placeholder: "向 DeepSeek Harness 提问，按住 Ctrl 拾取屏幕元素",
    accent: "#4D6BFE",
    shellBg: "#171A21",
    shellBorder: "rgba(255, 255, 255, 0.09)",
    headerBg: "#14171D",
    composerBg: "#1E222B",
    composerBorder: "rgba(255, 255, 255, 0.10)",
    composerFocusBorder: "rgba(77, 107, 254, 0.55)",
    composerRadius: "rounded-2xl",
    userBubbleBg: "#262C3A",
    userBubbleText: "#F2F4F8",
    sendBtnClass:
      "bg-[#4D6BFE] text-white hover:bg-[#3F5DF2] rounded-lg",
    useSerifProse: false,
    models: [
      { id: "deepseek-r1", label: "DeepSeek R1", note: "深度推理与工程排障" },
      { id: "deepseek-v3.2", label: "DeepSeek V3.2", note: "高速日常编码" },
      { id: "claude-sonnet", label: "Claude Sonnet", note: "外部中继模型" },
    ],
    defaultModel: "deepseek-r1",
    initialPicks: [PICK_PRESETS[0]],
    initialMessages: [
      {
        id: "dsh-1",
        role: "user",
        text: "帮我检查 SolidWorks 工具栏里这个按钮触发后为什么没有刷新特征树。",
        attachments: [PICK_PRESETS[0]],
      },
      {
        id: "dsh-2",
        role: "assistant",
        text: "已收到标注截图与控件坐标（无冗余调试文本注入）。建议先核对 `ModelDoc2.ForceRebuild3(false)` 返回值，再确认当前装配体是否处于轻化状态：\n\n```csharp\nbool ok = swModel.ForceRebuild3(false);\n```",
      },
    ],
    replyTemplate: (text, st) =>
      `已按 **${st.workspace}** 工作区与 ${st.deepThink ? "深度思考" : "标准"} 模式接收指令：\n\n> ${text}\n\n截图与结构化上下文将通过干净附件通道同步给本地 DSH 会话。`,
  },

  codex: {
    id: "codex",
    name: "Codex",
    shortName: "Codex",
    placeholder: "向 Codex 描述任务，或按住 Ctrl 框选界面",
    accent: "#FFFFFF",
    shellBg: "#161616",
    shellBorder: "rgba(255, 255, 255, 0.10)",
    headerBg: "#121212",
    composerBg: "#212121",
    composerBorder: "rgba(255, 255, 255, 0.10)",
    composerFocusBorder: "rgba(255, 255, 255, 0.24)",
    composerRadius: "rounded-[24px]",
    userBubbleBg: "#2B2B2B",
    userBubbleText: "#F0F0F0",
    sendBtnClass:
      "bg-white text-[#0D0D0D] hover:bg-[#E5E5E5] rounded-full",
    useSerifProse: false,
    models: [
      { id: "gpt-5.4", label: "GPT-5.4", note: "旗舰编程与多模态推理" },
      { id: "gpt-5.3-codex", label: "GPT-5.3 Codex", note: "代码仓库深度修改" },
      { id: "o3-pro", label: "o3-pro", note: "长链路疑难定位" },
    ],
    defaultModel: "gpt-5.4",
    initialPicks: [PICK_PRESETS[1]],
    initialMessages: [
      {
        id: "cdx-1",
        role: "user",
        text: "看一下这个 502 报错堆栈，定位一下网关超时的直接原因。",
        attachments: [PICK_PRESETS[1]],
      },
      {
        id: "cdx-2",
        role: "assistant",
        text: "堆栈指向本地反代在读取流式响应首包时触发了 `60s` 上游超时。需要我直接修改 `proxy_read_timeout` 并跑一遍集成回归吗？",
      },
    ],
    replyTemplate: (text, st) => {
      const effort = CODEX_EFFORTS[st.codexEffort]?.label ?? "高";
      const perm =
        CODEX_PERMISSIONS.find((p) => p.id === st.codexPermission)?.label ??
        "完全访问";
      return `已用 **${st.model}**（推理强度：**${effort}**，权限：**${perm}**）投递任务：\n\n${text}\n\n附件截图已按原生文件句柄准备就绪，输入框内零调试文本污染。`;
    },
  },

  claude: {
    id: "claude",
    name: "Claude",
    shortName: "Claude",
    placeholder: "今天想一起推进哪项工作？",
    accent: "#C96442",
    shellBg: "#2B2A27",
    shellBorder: "rgba(255, 248, 235, 0.10)",
    headerBg: "#242320",
    composerBg: "#1F1E1B",
    composerBorder: "#3D3A35",
    composerFocusBorder: "#686258",
    composerRadius: "rounded-2xl",
    userBubbleBg: "#393937",
    userBubbleText: "#F2EFE8",
    sendBtnClass:
      "bg-[#C96442] text-white hover:bg-[#B85939] rounded-lg",
    useSerifProse: true,
    models: [
      { id: "opus-4.6", label: "Opus 4.6", note: "复杂架构与长文档推演" },
      { id: "sonnet-4.6", label: "Sonnet 4.6", note: "日常编码与审阅首选" },
      { id: "haiku-4.5", label: "Haiku 4.5", note: "极速轻量问答" },
    ],
    defaultModel: "sonnet-4.6",
    initialPicks: [PICK_PRESETS[2]],
    initialMessages: [
      {
        id: "cld-1",
        role: "user",
        text: "把这张 BOM 明细表里的重复料号合并，并输出一版可直接粘贴的清单。",
        attachments: [PICK_PRESETS[2]],
      },
      {
        id: "cld-2",
        role: "assistant",
        text: "已识别表格中的 14 行料号记录，其中 `M6-304-HEX` 与 `BRG-6004-2RS` 各出现两次。汇总后共 12 项净物料，数量已自动叠加。",
      },
    ],
    replyTemplate: (text, st) =>
      `已由 **${st.model}**${st.claudeThinking ? "（开启深度思考）" : ""}接手处理：\n\n「${text}」\n\n我先核对已附带的屏幕截图上下文，再给出可直接落地的改动步骤。`,
  },

  antigravity: {
    id: "antigravity",
    name: "Antigravity",
    shortName: "Antigravity",
    placeholder: "输入指令，或按住 Ctrl 拾取任意窗口上下文",
    accent: "#5B8DEF",
    shellBg: "#17191E",
    shellBorder: "rgba(255, 255, 255, 0.09)",
    headerBg: "#13151A",
    composerBg: "#1E2128",
    composerBorder: "rgba(255, 255, 255, 0.10)",
    composerFocusBorder: "rgba(91, 141, 239, 0.55)",
    composerRadius: "rounded-2xl",
    userBubbleBg: "#252933",
    userBubbleText: "#EEF1F7",
    sendBtnClass:
      "bg-[#ECEEF2] text-[#111317] hover:bg-white rounded-full",
    useSerifProse: false,
    models: [
      { id: "gemini-3-pro", label: "Gemini 3 Pro", note: "多模态理解与工程实现" },
      { id: "claude-opus", label: "Claude Opus", note: "高复杂度代码规划" },
      { id: "gemini-flash", label: "Gemini Flash", note: "快速迭代与验证" },
    ],
    defaultModel: "gemini-3-pro",
    initialPicks: [PICK_PRESETS[0], PICK_PRESETS[1]],
    initialMessages: [
      {
        id: "ag-1",
        role: "user",
        text: "对照这两处截图，把悬浮条切换动画和附件卡片对齐到同一套交互节奏。",
        attachments: [PICK_PRESETS[0], PICK_PRESETS[1]],
      },
      {
        id: "ag-2",
        role: "assistant",
        text: "已完成两处元素的视觉对比。我会在 `FloatingBar.tsx` 和 `VerticalDock.tsx` 复用同一套 `@assistant-ui/react` 运行时，保证横竖切换时草稿与附件不丢失。",
      },
    ],
    replyTemplate: (text, st) =>
      `已在 **${st.agMode === "planning" ? "Planning" : "Fast"}** 模式下使用 **${st.model}** 接收：\n\n${text}\n\n如需展开完整对话或检查产物，可直接切换至右侧竖版面板。`,
  },
};

export const HARNESS_ORDER: HarnessId[] = [
  "dsh",
  "codex",
  "claude",
  "antigravity",
];
