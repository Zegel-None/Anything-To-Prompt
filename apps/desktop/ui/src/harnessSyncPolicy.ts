import type { CompanyHarnessId } from "./commandMatrix";

export type ConfigSectionKey =
  | "harness"
  | "workspace"
  | "session"
  | "model"
  | "effort"
  | "permission";

export type ColumnSyncMode = "bidirectional" | "new_only" | "host_to_atp";

export interface ColumnSyncPolicy {
  mode: ColumnSyncMode;
  badge: string;
  disabled: boolean;
  hideAddWorkspace?: boolean;
  tooltip: string;
}

const SESSION_SCOPED_SECTIONS = new Set<ConfigSectionKey>([
  "model",
  "effort",
  "permission",
]);

/**
 * Single source of truth for per-harness × per-column synchronization capability
 * and consistent UI feedback (mirrors `docs/HARNESS_SYNC_MATRIX.md`).
 *
 * Notice that Antigravity and Codex follow the exact same rule on `model` / `effort` /
 * `permission` because both Desktop apps hold open-conversation parameters in client
 * memory (`host_to_atp` read-only on existing conversations; `new_only` on `__new__`).
 */
export function getColumnSyncPolicy(
  harness: CompanyHarnessId,
  section: ConfigSectionKey,
  sessionId: string,
  options?: { codexBridgeActive?: boolean; antigravityBridgeActive?: boolean },
): ColumnSyncPolicy {
  const hasExistingSession =
    Boolean(sessionId?.trim()) && sessionId.trim() !== "__new__";

  if (harness === "deepseek") {
    return {
      mode: "bidirectional",
      badge: "双向",
      disabled: false,
      tooltip: "与本机 DeepSeek Harness 实例双向实时同步",
    };
  }

  if (harness === "claude") {
    return {
      mode: "bidirectional",
      badge: "双向",
      disabled: false,
      tooltip:
        section === "workspace" || section === "session" || section === "harness"
          ? "与 ~/.claude 工作区及会话列表双向同步"
          : "实时读写 ~/.claude/settings.json 并同步到 Claude Code",
    };
  }

  // Codex vs Antigravity share the same model/effort/permission boundary on open conversations;
  // only workspace mutability differs (Codex SQLite projects is strictly read-only, ADR-005).
  if (harness === "codex") {
    if (section === "workspace") {
      return {
        mode: "host_to_atp",
        badge: "只读",
        disabled: false,
        hideAddWorkspace: true,
        tooltip:
          "Codex 工作区由客户端 state_5.sqlite 权威管理（只读同步），请在 Codex 中新建项目",
      };
    }
    if (SESSION_SCOPED_SECTIONS.has(section)) {
      if (hasExistingSession) {
        if (options?.codexBridgeActive) {
          return {
            mode: "bidirectional",
            badge: "双向",
            disabled: false,
            tooltip:
              "已连接 Codex 共享 WebSocket 桥接，修改将实时同步到当前会话",
          };
        }
        return {
          mode: "host_to_atp",
          badge: "只读",
          disabled: true,
          tooltip:
            "已有 Codex 会话设置由客户端内存持有（Codex→ATP 实时单向同步）；请在 Codex 修改，或切到「+ 新建对话」配置默认",
        };
      }
      return {
        mode: "new_only",
        badge: "新对话",
        disabled: false,
        tooltip: "修改将写入 Codex config.toml，对新建对话生效",
      };
    }
    return {
      mode: "bidirectional",
      badge: "双向",
      disabled: false,
      tooltip: "与 Codex 会话目录实时同步，归属写回 .codex-global-state.json",
    };
  }

  if (harness === "webcodex") {
    if (section === "workspace") {
      return {
        mode: "host_to_atp",
        badge: "注册表",
        disabled: false,
        hideAddWorkspace: true,
        tooltip: "自动读取 WebCodex-MCP 本机项目注册表（~p1 / ~p2…），发消息时自动镜像上下文到项目内 .atp-bridge/",
      };
    }
    return {
      mode: "bidirectional",
      badge: "网页桥接",
      disabled: false,
      tooltip: "通过 WebCodex-MCP 镜像相对路径并投递到 Edge 网页端 AI（AI Studio / Gemini / ChatGPT）",
    };
  }

  // harness === "antigravity"
  if (SESSION_SCOPED_SECTIONS.has(section)) {
    if (hasExistingSession) {
      if (options?.antigravityBridgeActive) {
        return {
          mode: "bidirectional",
          badge: "双向",
          disabled: false,
          tooltip:
            "已连接 Antigravity Sidecar 实时桥接，修改将同步至当前对话与桌面端（JetboxWriteState / UpdateConversationAnnotations）",
        };
      }
      return {
        mode: "host_to_atp",
        badge: "只读",
        disabled: true,
        tooltip:
          "已有 Antigravity 桌面对话设置由客户端内存持有（AGY→ATP 实时单向同步）；请在 Antigravity 修改，或切到「+ 新建对话」配置默认",
      };
    }
    return {
      mode: "new_only",
      badge: "新对话",
      disabled: false,
      tooltip: "修改将写入 Antigravity CLI 默认配置并在新建对话生效",
    };
  }

  return {
    mode: "bidirectional",
    badge: "双向",
    disabled: false,
    tooltip: "与 ~/.gemini 工作区与对话列表双向同步",
  };
}

/**
 * Concise 1-line footer guidance synced with `getColumnSyncPolicy` and `docs/HARNESS_SYNC_MATRIX.md`.
 */
export function getHarnessFooterSyncHint(
  harness: CompanyHarnessId,
  sessionId: string,
  options?: { codexBridgeActive?: boolean; antigravityBridgeActive?: boolean },
): string {
  const hasExistingSession =
    Boolean(sessionId?.trim()) && sessionId.trim() !== "__new__";

  switch (harness) {
    case "deepseek":
      return "DSH 全部 6 列双向实时同步";
    case "claude":
      return "Claude Code 配置（settings.json）实时双向同步";
    case "codex":
      return hasExistingSession
        ? options?.codexBridgeActive
          ? "已连接 Codex 共享桥接：当前对话模型/等级/授权实时双向同步"
          : "已有 Codex 对话：桌面→ATP 单向同步（模型/等级/授权只读）；切「+ 新建对话」可写默认"
        : "Codex 新对话参数写回 config.toml；工作区由 Codex 客户端管理";
    case "antigravity":
      return hasExistingSession
        ? options?.antigravityBridgeActive
          ? "已连接 Antigravity Sidecar：全部 6 列实时双向同步（流式收发与审批镜像）"
          : "已有 Antigravity 对话：桌面→ATP 实时单向同步（模型/等级/授权只读）；切「+ 新建对话」可写默认"
        : "Antigravity 新对话与工作区支持配置写入（CLI / ConversationService）";
    case "webcodex":
      return "WebCodex 网页桥接：自动镜像上下文至项目 .atp-bridge/，投递到 Edge 网页 AI 供 read_files / read_media 直读";
  }
}

export type SessionDisposeAction = "archive" | "delete";

export interface SessionDisposePolicy {
  action: SessionDisposeAction;
  label: string;
  tooltip: string;
}

/**
 * Per-harness session disposal rule:
 * - Unsent local draft (`__new__`): always `delete` (discards draft without creating on host).
 * - Antigravity empty (`empty === true`) or Claude Code: `delete` (removes conversation / `.jsonl`).
 * - Existing sent conversations in DSH (`workspace/archiveSession`), Antigravity (`UpdateConversation` archived),
 *   and Codex (`thread/archive`): `archive`.
 */
export function getSessionDisposePolicy(
  harness: CompanyHarnessId,
  session: { id: string; empty?: boolean },
): SessionDisposePolicy {
  if (session.id === "__new__") {
    return {
      action: "delete",
      label: "删除",
      tooltip: "删除未发送的新对话（不会在主程序创建）",
    };
  }
  if (harness === "claude") {
    return {
      action: "delete",
      label: "删除",
      tooltip: "删除 Claude Code 本地对话文件",
    };
  }
  if (harness === "antigravity" && session.empty) {
    return {
      action: "delete",
      label: "删除",
      tooltip: "删除 Antigravity 空白对话",
    };
  }
  if (harness === "deepseek") {
    return {
      action: "archive",
      label: "归档",
      tooltip: "归档 DeepSeek Harness 对话",
    };
  }
  if (harness === "codex") {
    return {
      action: "archive",
      label: "归档",
      tooltip: "归档 Codex 对话",
    };
  }
  if (harness === "webcodex") {
    return {
      action: "delete",
      label: "忽略",
      tooltip: "网页窗口由浏览器管理，无需在此删除",
    };
  }
  return {
    action: "archive",
    label: "归档",
    tooltip: "归档 Antigravity 对话",
  };
}

export type HarnessStatusState = "running" | "standby" | "offline" | "preview";

export interface HarnessStatusIndicator {
  state: HarnessStatusState;
  label: string;
}

/**
 * Resolves the intuitive 3-state status light for a Harness row:
 * - `running`: active window/service process detected (`running === true`) -> solid green glow
 * - `standby`: installed/CLI-ready on disk (`available === true`, `running === false`) -> hollow neutral ring
 * - `offline`: not installed or local daemon offline -> dim solid gray dot
 * - `preview`: non-Tauri static preview -> soft green dot
 */
export function resolveHarnessStatusIndicator(
  harness: CompanyHarnessId,
  availDto?: { available: boolean; running: boolean },
  catalogConnected?: boolean,
): HarnessStatusIndicator {
  if (availDto !== undefined) {
    if (availDto.running) {
      return {
        state: "running",
        label: harness === "deepseek" ? "运行中 · 本地服务在线" : "运行中",
      };
    }
    if (availDto.available) {
      return {
        state: "standby",
        label: "未启动 · 已安装（可按需调用）",
      };
    }
    return {
      state: "offline",
      label: harness === "deepseek" ? "未启动 · 本地服务未运行" : "未安装或未检测到",
    };
  }
  if (catalogConnected === false) {
    return {
      state: "offline",
      label: harness === "deepseek" ? "未启动 · 本地服务未运行" : "未连接或未检测到",
    };
  }
  if (catalogConnected === true) {
    return {
      state: "standby",
      label: "已安装 · 状态检测中",
    };
  }
  return {
    state: "preview",
    label: "预览模式",
  };
}
