/**
 * Frozen Wave M6 shared IPC protocol types mirroring `apps/setup-wizard/src-tauri/src/types.rs`.
 * All struct fields and enum variants strictly use camelCase serialization.
 */

export type InstallMode = "minimal" | "full";

export type ComponentId =
  | "atpCore"
  | "dshDesktop"
  | "cuaDriver"
  | "officeMcp"
  | "wpsSkills"
  | "zegelSw"
  | "autoCadMcp";

export type HarnessId = "dsh" | "antigravity" | "codex" | "claudeCode";

export type StepStatus = "pending" | "running" | "success" | "failed" | "skipped";

export type StepFailureAction = "retry" | "skip" | "rollbackAbort";

export interface McpServerSpec {
  id: string;
  serverName: string;
  command: string;
  args: string[];
  cwd: string | null;
  env: Record<string, string>;
  repoLabel: string;
  timeoutMs: number;
}

export interface HostEnvironmentReport {
  hasNode: boolean;
  hasNpm: boolean;
  hasPython: boolean;
  hasPywin32: boolean;
  hasUv: boolean;
  hasGit: boolean;
  hasMsOffice: boolean;
  hasWps: boolean;
  hasSolidworks: boolean;
  hasAutocad: boolean;
  detectedHarnesses: HarnessId[];
  recommendedComponents: ComponentId[];
  notes: string[];
}

export interface ComponentDescriptor {
  id: ComponentId;
  title: string;
  description: string;
  defaultForMinimal: boolean;
  defaultForFull: boolean;
  requiresNetwork: boolean;
  sha256: string | null;
  versionOrTag: string;
}

export interface InstallPlanRequest {
  mode: InstallMode;
  selectedComponents: ComponentId[];
  selectedHarnesses: HarnessId[];
  installDir: string | null;
  offlineBundleDir: string | null;
  createShortcut: boolean;
  openDshLoginOnFinish: boolean;
  launchAtpOnFinish: boolean;
}

export interface InstallProgressEvent {
  stepId: string;
  title: string;
  status: StepStatus;
  percent: number;
  message: string;
  detail: string | null;
  recoverable: boolean;
}

export interface HarnessRegOutcome {
  harness: HarnessId;
  applied: boolean;
  backupPath: string | null;
  targetPath: string;
  bundlePath: string | null;
  message: string;
  warnings: string[];
}

export interface InstallSummary {
  ok: boolean;
  mode: InstallMode;
  installedAtpExe: string | null;
  dshBundlePath: string | null;
  dshLoginUrl: string;
  stepResults: InstallProgressEvent[];
  harnessOutcomes: HarnessRegOutcome[];
  rolledBack: boolean;
  warnings: string[];
}

export interface HarnessMetaInfo {
  id: HarnessId;
  title: string;
  badge: string;
  plainDesc: string;
  safetyNote: string;
}

export const ALL_HARNESSES: HarnessMetaInfo[] = [
  {
    id: "dsh",
    title: "DeepSeek Harness (DSH)",
    badge: "小白首选工作台",
    plainDesc: "生成独立插件扩展包（Bundle），登录 DeepSeek 账号即可直接指挥办公与工程软件",
    safetyNote: "独立目录生成扩展包，绝不直接改写个人工作台主配置",
  },
  {
    id: "antigravity",
    title: "Google Antigravity",
    badge: "AI 编程工作台",
    plainDesc: "为 Antigravity 自动接入已勾选的桌面与专业软件操控服务",
    safetyNote: "写入前自动生成时间戳备份，保留全部原有 MCP 服务",
  },
  {
    id: "codex",
    title: "OpenAI Codex",
    badge: "终端 / 桌面代理",
    plainDesc: "同步写入 config.toml，让 Codex 也能读取并操控选中的本地软件",
    safetyNote: "无损保留 TOML 文件内原有注释与自定义配置项",
  },
  {
    id: "claudeCode",
    title: "Claude Code",
    badge: "命令行与 IDE 助手",
    plainDesc: "自动合并 .claude.json 工具清单，保持现有权限与钩子不变",
    safetyNote: "自动备份原文件，失败可一键完整回滚",
  },
];

export const DEFAULT_COMPONENT_CATALOG: ComponentDescriptor[] = [
  {
    id: "atpCore",
    title: "Anything-to-Prompt 桌面悬浮条（核心必装）",
    description: "屏幕边缘轻量取词与框选胶水条，双击或按住 Ctrl 即可把任意窗口内容变成 AI 提问胶囊。",
    defaultForMinimal: true,
    defaultForFull: true,
    requiresNetwork: false,
    sha256: null,
    versionOrTag: "v0.14.0",
  },
  {
    id: "dshDesktop",
    title: "DeepSeek Harness 桌面工作台",
    description: "对新手最友好的本地 AI 对话与插件工作台，安装后打开网页登录即可开聊。",
    defaultForMinimal: false,
    defaultForFull: true,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "latest",
  },
  {
    id: "cuaDriver",
    title: "cua-driver 桌面视觉与后台操控底座",
    description: "让 AI 看懂 Windows 窗口与软件界面，默认在后台安静操作，不抢你的鼠标键盘。",
    defaultForMinimal: false,
    defaultForFull: true,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "v0.3.0",
  },
  {
    id: "officeMcp",
    title: "Microsoft Office 实时直连插件（Excel / Word / PPT）",
    description: "直接读写正在打开的表格公式、Word 文档排版与 PPT 幻灯片，不用反复导入导出。",
    defaultForMinimal: false,
    defaultForFull: false,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "v0.2.0",
  },
  {
    id: "wpsSkills",
    title: "金山 WPS Office 智能操控插件",
    description: "适配本机 WPS 文字、表格与演示文档，一句话帮你整理数据或排版。",
    defaultForMinimal: false,
    defaultForFull: false,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "v0.2.0",
  },
  {
    id: "zegelSw",
    title: "SOLIDWORKS 三维建模实时操控插件",
    description: "选中三维零件面、边线或特征树参数后，直接让 AI 查询尺寸、修改圆角或建模。",
    defaultForMinimal: false,
    defaultForFull: false,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "v0.4.0",
  },
  {
    id: "autoCadMcp",
    title: "AutoCAD 二维工程图纸操控插件",
    description: "直连当前打开的 DWG 图纸图层与图元，辅助核对标注、批量绘制与改图。",
    defaultForMinimal: false,
    defaultForFull: false,
    requiresNetwork: true,
    sha256: null,
    versionOrTag: "v0.2.0",
  },
];

export const DEFAULT_MOCK_HOST_REPORT: HostEnvironmentReport = {
  hasNode: true,
  hasNpm: true,
  hasPython: true,
  hasPywin32: true,
  hasUv: true,
  hasGit: true,
  hasMsOffice: true,
  hasWps: false,
  hasSolidworks: true,
  hasAutocad: false,
  detectedHarnesses: ["dsh", "antigravity", "claudeCode"],
  recommendedComponents: [
    "atpCore",
    "dshDesktop",
    "cuaDriver",
    "officeMcp",
    "zegelSw",
  ],
  notes: [
    "已检测到 Microsoft Office 与 SOLIDWORKS，已自动为你勾选对应直连插件。",
    "本机 Node.js、Python 与 uv 运行底座齐全，可直接快速配齐全部推荐组件。",
  ],
};

export const DEFAULT_DSH_LOGIN_URL = "http://127.0.0.1:3080";
