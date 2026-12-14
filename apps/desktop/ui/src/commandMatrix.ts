import type { ChatTurn, PickAttachment } from "./harnesses";

export type SchemeId =
  | "daylight"
  | "liquid"
  | "linear"
  | "terminal"
  | "neumorphism";
export type ThemePolarity = "light" | "dark";
export type ThemePreference = "light" | "dark" | "system";
export type DockSide = "left" | "right";
export type CompanyHarnessId =
  | "antigravity"
  | "codex"
  | "deepseek"
  | "claude"
  | "webcodex";

export interface EffortOption {
  id: string;
  label: string;
  note: string;
}

export interface ModelDef {
  id: string;
  label: string;
  note: string;
  efforts: EffortOption[];
  defaultEffort: string;
  providerId?: string;
  providerName?: string;
  badge?: string;
}

export interface PermissionDef {
  id: string;
  label: string;
  note: string;
  elevated?: boolean;
}

export interface WorkspaceDef {
  id: string;
  label: string;
  sessions: { id: string; label: string; time: string; updatedAt?: number; empty?: boolean }[];
}

export interface HarnessMatrixDef {
  id: CompanyHarnessId;
  name: string;
  company: string;
  accentLight: string;
  accentDark: string;
  placeholder: string;
  workspaces: WorkspaceDef[];
  models: ModelDef[];
  permissions: PermissionDef[];
  defaultPermission: string;
  connected?: boolean;
  statusError?: string;
  sourceNote?: string;
  modeBadge?: string;
}

export interface CommandSelection {
  harness: CompanyHarnessId;
  workspace: string;
  session: string;
  model: string;
  effort: string;
  permission: string;
}

export interface SchemeMeta {
  id: SchemeId;
  code: string;
  name: string;
  tagline: string;
}

export const SCHEMES: SchemeMeta[] = [
  {
    id: "daylight",
    code: "方案 A",
    name: "云端瓷釉",
    tagline: "温润实瓷 / 暗雾石表面层级，随品牌色自适应微调，柔和稳定耐看",
  },
  {
    id: "liquid",
    code: "方案 B",
    name: "液态玻璃",
    tagline: "内缩 SDF 光学位移折射 + 底部厚度内阴影 + 体积光与果冻回弹",
  },
  {
    id: "linear",
    code: "方案 C",
    name: "精密仪表",
    tagline: "Linear 工业工程风，2px 品牌顶线 + 1px 锐利网格与键帽流",
  },
  {
    id: "terminal",
    code: "方案 D",
    name: "终端风",
    tagline: "Developer Terminal：全等宽字体 + 荧光绿 #4AF626 / 青 / 洋红 1px 锐利终端",
  },
  {
    id: "neumorphism",
    code: "方案 E",
    name: "新拟物派",
    tagline: "Neumorphism：同色表面无边框 + 柔和双阴影浮雕凸起与内凹按压手感",
  },
];

export const HARNESS_MATRIX: Record<CompanyHarnessId, HarnessMatrixDef> = {
  antigravity: {
    id: "antigravity",
    name: "Antigravity",
    company: "Google",
    accentLight: "#3186FF",
    accentDark: "#669DF6",
    placeholder: "向 Antigravity 输入指令…",
    workspaces: [
      {
        id: "ag-ws-1",
        label: "anything-to-prompt",
        sessions: [
          { id: "ag-s-1", label: "悬浮窗 7 列面板与动效", time: "刚刚" },
          { id: "ag-s-2", label: "修复 Ctrl 拾取固定态", time: "18m" },
          { id: "ag-s-2b", label: "横版新消息抽屉联调", time: "45m" },
          { id: "ag-s-2c", label: "左右边全隐藏热区测试", time: "2h" },
          { id: "ag-s-2d", label: "多显示器 DPI 坐标对齐", time: "昨天" },
          { id: "ag-s-2e", label: "自由调宽持久化存储", time: "2d" },
          { id: "ag-s-new", label: "+ 新建对话", time: "" },
        ],
      },
      {
        id: "ag-ws-2",
        label: "CAD 工程插件",
        sessions: [
          { id: "ag-s-3", label: "BOM 自动汇总导出", time: "2h" },
          { id: "ag-s-4", label: "装配体轻化重建校验", time: "昨天" },
          { id: "ag-s-new2", label: "+ 新建对话", time: "" },
        ],
      },
      {
        id: "ag-ws-3",
        label: "Docs 知识库",
        sessions: [
          { id: "ag-s-5", label: "国标文档切块检索", time: "3d" },
          { id: "ag-s-new3", label: "+ 新建对话", time: "" },
        ],
      },
    ],
    models: [
      {
        id: "gemini-3-pro",
        label: "Gemini 3 Pro",
        note: "旗舰多模态工程模型",
        efforts: [
          { id: "fast", label: "Fast", note: "直接快速执行" },
          { id: "planning", label: "Planning", note: "先规划后动手" },
          { id: "deep", label: "Deep Think", note: "深层推理与复核" },
        ],
        defaultEffort: "planning",
      },
      {
        id: "gemini-3-flash",
        label: "Gemini 3 Flash",
        note: "超低延迟高频操作",
        efforts: [
          { id: "low", label: "Low", note: "极速轻量响应" },
          { id: "medium", label: "Medium", note: "日常均衡推理" },
          { id: "high", label: "High", note: "增强校验输出" },
        ],
        defaultEffort: "medium",
      },
      {
        id: "claude-opus-ag",
        label: "Claude Opus",
        note: "Antigravity 托管高配模型",
        efforts: [
          { id: "standard", label: "Standard", note: "标准模式" },
          { id: "high", label: "High", note: "高深度推理" },
          { id: "extra-high", label: "Extra High", note: "极限思考预算" },
        ],
        defaultEffort: "high",
      },
    ],
    permissions: [
      { id: "turbo", label: "极速 (Turbo)", note: "无限制运行所有命令", elevated: true },
      { id: "auto", label: "自动 (Auto)", note: "自动决定是否运行命令" },
      { id: "request-review", label: "请求审查", note: "在沙盒中运行命令，执行敏感操作前先询问" },
    ],
    defaultPermission: "turbo",
  },

  codex: {
    id: "codex",
    name: "Codex",
    company: "OpenAI",
    accentLight: "#8B74F0",
    accentDark: "#C4B5FD",
    placeholder: "向 Codex 输入指令…",
    workspaces: [
      {
        id: "cdx-ws-1",
        label: "demo-workspace",
        sessions: [
          { id: "cdx-s-1", label: "了解工作区", time: "刚刚" },
          { id: "cdx-s-2", label: "性能基准评测", time: "40m" },
          { id: "cdx-s-new", label: "+ 新建对话", time: "" },
        ],
      },
      {
        id: "cdx-ws-2",
        label: "desktop-shell",
        sessions: [
          { id: "cdx-s-3", label: "排查热键唤醒悬浮条", time: "3h" },
          { id: "cdx-s-4", label: "制定 UI 重构计划", time: "昨天" },
          { id: "cdx-s-new2", label: "+ 新建对话", time: "" },
        ],
      },
    ],
    models: [
      {
        id: "gpt-5.3-codex",
        label: "GPT-5.3 Codex",
        note: "OpenAI 旗舰多档推理",
        efforts: [
          { id: "none", label: "None", note: "无额外思考" },
          { id: "minimal", label: "Minimal", note: "极低延迟" },
          { id: "low", label: "Low", note: "轻量推理" },
          { id: "medium", label: "Medium", note: "均衡模式" },
          { id: "high", label: "High", note: "深度工程修改" },
          { id: "xhigh", label: "Extra High", note: "极限全链路推演" },
        ],
        defaultEffort: "high",
      },
      {
        id: "gpt-5.2-codex",
        label: "GPT-5.2 Codex",
        note: "专精代码重构与单测",
        efforts: [
          { id: "low", label: "Low", note: "快速补全" },
          { id: "medium", label: "Medium", note: "标准改动" },
          { id: "high", label: "High", note: "跨文件复杂修改" },
        ],
        defaultEffort: "high",
      },
    ],
    permissions: [
      { id: "suggest", label: "Suggest", note: "仅给建议不写文件" },
      { id: "workspace-write", label: "Workspace", note: "工作区内自动读写" },
      { id: "full-access", label: "Full Access", note: "完全访问含命令与网络", elevated: true },
    ],
    defaultPermission: "full-access",
  },

  deepseek: {
    id: "deepseek",
    name: "DeepSeek",
    company: "DeepSeek",
    accentLight: "#4D6BFE",
    accentDark: "#738CFF",
    placeholder: "向 DeepSeek 输入指令…",
    workspaces: [
      {
        id: "ds-ws-1",
        label: "anything-to-prompt",
        sessions: [
          { id: "ds-s-1", label: "原生文件句柄注入验证", time: "5m" },
          { id: "ds-s-2", label: "热键状态机排查", time: "1h" },
          { id: "ds-s-new", label: "+ 新建对话", time: "" },
        ],
      },
      {
        id: "ds-ws-2",
        label: "DSH 插件工坊",
        sessions: [
          { id: "ds-s-3", label: "Cordis 侧栏服务注册", time: "昨天" },
          { id: "ds-s-new2", label: "+ 新建对话", time: "" },
        ],
      },
    ],
    models: [
      {
        id: "deepseek-flash",
        label: "DeepSeek Flash",
        note: "极速轻量三档思考",
        efforts: [
          { id: "low", label: "Low", note: "极速直出" },
          { id: "medium", label: "Medium", note: "常规推理" },
          { id: "high", label: "High", note: "高强度校验" },
        ],
        defaultEffort: "medium",
      },
      {
        id: "deepseek-r1",
        label: "DeepSeek R1",
        note: "长思维链深度求解",
        efforts: [
          { id: "standard", label: "Standard", note: "标准 R1 思考" },
          { id: "deep", label: "DeepThink", note: "完整长链展开" },
        ],
        defaultEffort: "deep",
      },
      {
        id: "deepseek-v3.2",
        label: "DeepSeek V3.2",
        note: "通用主力模型",
        efforts: [
          { id: "low", label: "Low", note: "轻快响应" },
          { id: "medium", label: "Medium", note: "平衡模式" },
          { id: "high", label: "High", note: "严谨输出" },
        ],
        defaultEffort: "medium",
      },
    ],
    permissions: [
      { id: "readonly", label: "只读模式", note: "仅分析与检索" },
      { id: "workspace", label: "工作区权限", note: "允许修改项目代码" },
      { id: "full-perm", label: "完全权限", note: "放行全部命令与桌面工具", elevated: true },
    ],
    defaultPermission: "full-perm",
  },

  claude: {
    id: "claude",
    name: "Claude Code",
    company: "Anthropic",
    accentLight: "#D97757",
    accentDark: "#E88B6C",
    placeholder: "向 Claude Code 输入指令…",
    workspaces: [
      {
        id: "cl-ws-1",
        label: "设计系统规范",
        sessions: [
          { id: "cl-s-1", label: "Liquid Glass 光学参数", time: "12m" },
          { id: "cl-s-2", label: "中文排版字阶审阅", time: "4h" },
          { id: "cl-s-new", label: "+ 新建对话", time: "" },
        ],
      },
      {
        id: "cl-ws-2",
        label: "产品文档",
        sessions: [
          { id: "cl-s-3", label: "ATP 交互架构稿", time: "昨天" },
          { id: "cl-s-new2", label: "+ 新建对话", time: "" },
        ],
      },
    ],
    models: [
      {
        id: "claude-opus-4.6",
        label: "Opus 4.6",
        note: "复杂架构与审阅旗舰",
        efforts: [
          { id: "standard", label: "Standard", note: "常规直出" },
          { id: "extended", label: "Extended", note: "扩展深度思考" },
          { id: "max", label: "Max", note: "最高预算推演" },
        ],
        defaultEffort: "extended",
      },
      {
        id: "claude-sonnet-4.6",
        label: "Sonnet 4.6",
        note: "日常编码速度与质量平衡",
        efforts: [
          { id: "standard", label: "Standard", note: "快速稳定" },
          { id: "extended", label: "Extended", note: "开启思考链" },
        ],
        defaultEffort: "standard",
      },
    ],
    permissions: [
      { id: "ask", label: "Ask", note: "每次修改前确认" },
      { id: "accept-edits", label: "Accept Edits", note: "自动接受文件改动" },
      { id: "bypass", label: "Bypass All", note: "跳过审批直接执行", elevated: true },
    ],
    defaultPermission: "accept-edits",
  },
  webcodex: {
    id: "webcodex",
    name: "WebCodex",
    company: "Web MCP",
    accentLight: "#0284C7",
    accentDark: "#38BDF8",
    placeholder: "向 Edge 网页端 AI（WebCodex-MCP）发送拾取上下文…",
    workspaces: [
      {
        id: "~p1",
        label: "~p1 · Demo Workspace",
        sessions: [
          { id: "webcodex-auto", label: "自动（上一个聚焦网页窗口）", time: "实时" },
        ],
      },
    ],
    models: [
      {
        id: "webcodex-mcp",
        label: "WebCodex MCP（高清看图）",
        note: "自动镜像上下文到项目 .atp-bridge/，支持网页 AI 直接 read_files / read_media",
        efforts: [],
        defaultEffort: "",
      },
    ],
    permissions: [
      { id: "paste_only", label: "仅注入输入框", note: "通过 MCP 扩展免焦点注入网页聊天框，不自动发送（推荐）" },
      { id: "paste_and_enter", label: "注入并自动发送", note: "通过 MCP 扩展注入网页聊天框后自动点击发送" },
      { id: "clipboard_only", label: "仅复制", note: "不切窗口，直接将带相对路径的 Prompt 写入剪贴板" },
    ],
    defaultPermission: "paste_only",
  },
};

export const HARNESS_LIST: CompanyHarnessId[] = [
  "antigravity",
  "codex",
  "deepseek",
  "claude",
  "webcodex",
];

export function makeEmptyLiveHarnessDef(id: CompanyHarnessId): HarnessMatrixDef {
  const base = HARNESS_MATRIX[id];
  return {
    ...base,
    workspaces: [],
    models: [],
    permissions: [],
    defaultPermission: "",
    connected: false,
    sourceNote: "正在读取真实配置…",
  };
}

export function makeDefaultSelection(
  harness: CompanyHarnessId,
  catalogOverride?: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>,
): CommandSelection {
  const def = catalogOverride?.[harness] ?? HARNESS_MATRIX[harness];
  const ws = def.workspaces[0];
  const session = ws?.sessions[0];
  const model = def.models[0];
  const perm =
    def.permissions.find((p) => p.id === def.defaultPermission) ??
    def.permissions[0];
  return {
    harness,
    workspace: ws?.id ?? "",
    session: session?.id ?? "__new__",
    model: model?.id ?? "",
    effort: model?.defaultEffort ?? model?.efforts[0]?.id ?? "",
    permission: perm?.id ?? def.defaultPermission ?? "",
  };
}

export interface PendingSessionEntry {
  id: string;
  label: string;
  time: string;
  customTitle: string;
}

export function pendingSessionKey(
  harness: CompanyHarnessId,
  workspaceId: string,
): string {
  return `${harness}::${workspaceId.trim()}`;
}

export function normalizeNewSessionTitle(raw: string): {
  customTitle: string;
  displayLabel: string;
} {
  const customTitle = raw.trim();
  return {
    customTitle,
    displayLabel: customTitle || "新对话",
  };
}

function isGenericHostSessionTitle(label: string): boolean {
  const trimmed = label.trim();
  if (!trimmed || trimmed === "新对话" || trimmed === "未命名对话") return true;
  if (/^(new conversation|new session)$/i.test(trimmed)) return true;
  return /^对话\s+\S+$/i.test(trimmed);
}

/**
 * Overlays optimistic / user-named new sessions into Column 3 immediately on `+ 新建对话`
 * and keeps them visible (preserving custom title over generic host placeholders) across catalog reloads.
 */
export function mergePendingSessionsIntoCatalog(
  base: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>,
  pendingMap: Record<string, PendingSessionEntry>,
): Partial<Record<CompanyHarnessId, HarnessMatrixDef>> {
  const keys = Object.keys(pendingMap);
  if (keys.length === 0) return base;

  const next: Partial<Record<CompanyHarnessId, HarnessMatrixDef>> = { ...base };
  for (const hid of Object.keys(next) as CompanyHarnessId[]) {
    const def = next[hid];
    if (!def) continue;

    let changed = false;
    const nextWorkspaces = def.workspaces.map((ws) => {
      const pending = pendingMap[pendingSessionKey(hid, ws.id)];
      if (!pending) return ws;
      changed = true;

      const existingIdx = ws.sessions.findIndex((s) => s.id === pending.id);
      if (existingIdx >= 0) {
        if (!pending.customTitle) return ws;
        const cur = ws.sessions[existingIdx];
        if (!isGenericHostSessionTitle(cur.label)) return ws;
        const copy = [...ws.sessions];
        copy[existingIdx] = { ...cur, label: pending.customTitle };
        return { ...ws, sessions: copy };
      }

      return {
        ...ws,
        sessions: [
          {
            id: pending.id,
            label: pending.label || pending.customTitle || "新对话",
            time: pending.time || "刚刚",
            empty: pending.id === "__new__",
          },
          ...ws.sessions,
        ],
      };
    });

    if (changed) {
      next[hid] = { ...def, workspaces: nextWorkspaces };
    }
  }
  return next;
}

export function upsertOptimisticWorkspace(
  def: HarnessMatrixDef,
  chosenPath: string,
): HarnessMatrixDef {
  const label = chosenPath.split(/[\\/]/).filter(Boolean).pop() || chosenPath;
  const norm = chosenPath.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
  const exists = def.workspaces.some((w) => {
    const wn = w.id.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
    return wn === norm || w.id === chosenPath;
  });
  if (exists) return def;
  return {
    ...def,
    workspaces: [{ id: chosenPath, label, sessions: [] }, ...def.workspaces],
  };
}

export function disposedSessionKey(harness: CompanyHarnessId, sessionId: string): string {
  return `${harness}:${sessionId}`;
}

export function filterDisposedSessionsFromCatalog(
  catalog: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>,
  disposed: Record<string, number>,
  now = Date.now(),
): Partial<Record<CompanyHarnessId, HarnessMatrixDef>> {
  const hasActive = Object.values(disposed).some((until) => until > now);
  if (!hasActive) return catalog;

  let anyChanged = false;
  const next: Partial<Record<CompanyHarnessId, HarnessMatrixDef>> = { ...catalog };
  for (const [hidKey, def] of Object.entries(catalog) as Array<
    [CompanyHarnessId, HarnessMatrixDef | undefined]
  >) {
    if (!def) continue;
    let defChanged = false;
    const nextWorkspaces = def.workspaces.map((ws) => {
      const filtered = ws.sessions.filter(
        (s) => !((disposed[disposedSessionKey(hidKey, s.id)] ?? 0) > now),
      );
      if (filtered.length === ws.sessions.length) return ws;
      defChanged = true;
      return { ...ws, sessions: filtered };
    });
    if (defChanged) {
      anyChanged = true;
      next[hidKey] = { ...def, workspaces: nextWorkspaces };
    }
  }
  return anyChanged ? next : catalog;
}

export function resolveSelectionLabels(
  sel: CommandSelection,
  catalogOverride?: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>,
) {
  const h = catalogOverride?.[sel.harness] ?? HARNESS_MATRIX[sel.harness];
  const ws: WorkspaceDef = h.workspaces.find((w) => w.id === sel.workspace) ??
    h.workspaces[0] ?? {
      id: "",
      label: h.connected === false ? "未连接" : "暂无工作区",
      sessions: [],
    };
  // A "new conversation" slot must never resolve to an existing session. Falling back to
  // `sessions[0]` made the sidebar highlight the most recent conversation while the send path still
  // carried `__new__`, so a message went to a brand-new session that looked already selected.
  const sess =
    sel.session && sel.session !== "__new__"
      ? ws.sessions.find((s) => s.id === sel.session) ?? {
          id: sel.session,
          label: "未命名对话",
          time: "",
        }
      : {
          id: "__new__",
          label: "新对话",
          time: "",
        };
  const model: ModelDef = h.models.find((m) => m.id === sel.model) ??
    h.models[0] ?? {
      id: "",
      label: h.connected === false ? "未连接" : "暂无模型",
      note: h.sourceNote ?? "",
      efforts: [],
      defaultEffort: "",
    };
  const effort: EffortOption =
    model.efforts.find((e) => e.id === sel.effort) ??
    model.efforts.find((e) => e.id === model.defaultEffort) ??
    model.efforts[0] ?? {
      id: sel.effort || "",
      label: sel.effort ? sel.effort : "默认",
      note: "",
    };
  const perm: PermissionDef =
    h.permissions.find((p) => p.id === sel.permission) ??
    h.permissions.find((p) => p.id === h.defaultPermission) ??
    h.permissions[0] ?? {
      id: sel.permission || "",
      label: sel.permission ? sel.permission : "默认",
      note: "",
    };
  return { h, ws, sess, model, effort, perm };
}

export const PICK_POOL_12: PickAttachment[] = [
  { id: "p-1", title: "重建按钮", appName: "SolidWorks", kind: "button", resolution: "128×34", accentColor: "#2563EB" },
  { id: "p-2", title: "502堆栈", appName: "Edge DevTools", kind: "region", resolution: "610×196", accentColor: "#D97706" },
  { id: "p-3", title: "BOM明细表", appName: "Excel", kind: "table", resolution: "780×310", accentColor: "#059669" },
  { id: "p-4", title: "特征树草图", appName: "SolidWorks", kind: "button", resolution: "184×28", accentColor: "#2563EB" },
  { id: "p-5", title: "导出STEP", appName: "SolidWorks", kind: "button", resolution: "96×30", accentColor: "#2563EB" },
  { id: "p-6", title: "请求头面板", appName: "Edge DevTools", kind: "region", resolution: "520×160", accentColor: "#D97706" },
  { id: "p-7", title: "单价汇总列", appName: "Excel", kind: "table", resolution: "240×420", accentColor: "#059669" },
  { id: "p-8", title: "固定开关", appName: "ATP 悬浮条", kind: "button", resolution: "32×32", accentColor: "#7C3AED" },
  { id: "p-9", title: "终端报错行", appName: "PowerShell", kind: "region", resolution: "690×88", accentColor: "#DC2626" },
  { id: "p-10", title: "装配体配合", appName: "SolidWorks", kind: "button", resolution: "152×26", accentColor: "#2563EB" },
  { id: "p-11", title: "审批状态列", appName: "飞书文档", kind: "table", resolution: "410×260", accentColor: "#059669" },
  { id: "p-12", title: "模型下拉框", appName: "Codex", kind: "button", resolution: "164×34", accentColor: "#7C3AED" },
];

export const INITIAL_MESSAGES: ChatTurn[] = [
  {
    id: "m-1",
    role: "user",
    text: "帮我核对这几个拾取控件的状态同步逻辑，定位为什么失焦后会退出固定。",
    attachments: PICK_POOL_12.slice(0, 3),
  },
  {
    id: "m-2",
    role: "assistant",
    text: "已接收 3 个拾取目标的截图与坐标上下文。根因在失焦回调无条件重置了 `summoned`，补上固定保护即可：\n\n```rust\nif !state.pinned {\n  state.summoned = false;\n}\n```",
  },
];
