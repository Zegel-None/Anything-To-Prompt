import { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  Download,
  ExternalLink,
  FolderOpen,
  RefreshCw,
  RotateCcw,
  Settings,
  Shield,
  Sliders,
  Sparkles,
  Wrench,
} from "lucide-react";
import {
  applyAppUpdate,
  checkForUpdates,
  getAntigravityBridgeStatus,
  getAppSettings,
  getCodexBridgeStatus,
  getUpdateStatus,
  getWebCodexBridgeStatus,
  openUpdateReleasePage,
  restartWebCodexBridge,
  runAppSettingsAction,
  setAntigravityBridgeEnabled,
  setCodexBridgeEnabled,
  updateAppSettings,
  type AntigravityBridgeStatusDto,
  type AppSettingsSnapshotDto,
  type CodexBridgeStatusDto,
  type UpdateCheckStatusDto,
  type WebCodexBridgeStatusDto,
} from "./tauriBridge";

type SettingsTab = "general" | "pick" | "bridges";

interface ToggleRowProps {
  title: string;
  desc: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  badge?: string;
}

function ToggleRow({ title, desc, checked, onChange, badge }: ToggleRowProps) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.08] bg-white/[0.03] px-4 py-3">
      <div className="min-w-0">
        <div className="flex items-center gap-2 text-[13px] font-medium text-white">
          <span>{title}</span>
          {badge && (
            <span className="rounded-md bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-300">
              {badge}
            </span>
          )}
        </div>
        <p className="mt-0.5 text-[11.5px] leading-relaxed text-[#95A0B2]">{desc}</p>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        onClick={() => onChange(!checked)}
        className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
          checked ? "bg-sky-500" : "bg-white/15"
        }`}
      >
        <span
          className={`inline-block size-4.5 rounded-full bg-white shadow-sm transition-transform ${
            checked ? "translate-x-5.5" : "translate-x-1"
          }`}
        />
      </button>
    </div>
  );
}

function parseInitialTab(): SettingsTab {
  if (typeof window === "undefined") return "general";
  const t = new URLSearchParams(window.location.search).get("tab");
  if (t === "pick" || t === "bridges") return t;
  return "general";
}

export default function SettingsWindowApp() {
  const [tab, setTab] = useState<SettingsTab>(parseInitialTab);
  const [snap, setSnap] = useState<AppSettingsSnapshotDto | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckStatusDto | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [applyingUpdate, setApplyingUpdate] = useState(false);
  const [toast, setToast] = useState<string>("");

  const [agBridge, setAgBridge] = useState<AntigravityBridgeStatusDto | null>(null);
  const [codexBridge, setCodexBridge] = useState<CodexBridgeStatusDto | null>(null);
  const [webcodexBridge, setWebcodexBridge] = useState<WebCodexBridgeStatusDto | null>(null);
  const [busyBridge, setBusyBridge] = useState<string>("");

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    window.setTimeout(() => setToast((cur) => (cur === msg ? "" : cur)), 2800);
  }, []);

  const refreshAll = useCallback(async () => {
    const [s, u, ag, cx, wc] = await Promise.all([
      getAppSettings(),
      getUpdateStatus(),
      getAntigravityBridgeStatus(),
      getCodexBridgeStatus(),
      getWebCodexBridgeStatus(),
    ]);
    if (s) setSnap(s);
    if (u) setUpdateInfo(u);
    if (ag) setAgBridge(ag);
    if (cx) setCodexBridge(cx);
    if (wc) setWebcodexBridge(wc);
  }, []);

  useEffect(() => {
    void refreshAll();
    const ev = (
      window as unknown as {
        __TAURI__?: {
          event?: {
            listen?: (
              name: string,
              cb: (e: { payload: unknown }) => void,
            ) => Promise<() => void>;
          };
        };
      }
    ).__TAURI__?.event;
    if (!ev?.listen) return;
    const unsubs: Array<() => void> = [];
    let alive = true;
    void ev
      .listen("app:settings-changed", () => {
        void getAppSettings().then((s) => s && setSnap(s));
      })
      .then((fn) => (alive ? unsubs.push(fn) : fn()));
    void ev
      .listen("app:update-status", (e) => {
        if (e.payload && typeof e.payload === "object") {
          setUpdateInfo(e.payload as UpdateCheckStatusDto);
        }
      })
      .then((fn) => (alive ? unsubs.push(fn) : fn()));
    void ev
      .listen("settings:select-tab", (e) => {
        const next = String(e.payload || "");
        if (
          next === "general" ||
          next === "pick" ||
          next === "bridges"
        ) {
          setTab(next);
        }
      })
      .then((fn) => (alive ? unsubs.push(fn) : fn()));
    return () => {
      alive = false;
      unsubs.forEach((u) => u());
    };
  }, [refreshAll]);

  const patchCfg = useCallback(
    async (patch: Parameters<typeof updateAppSettings>[0], savedTip?: string) => {
      const next = await updateAppSettings(patch);
      if (next) {
        setSnap(next);
        if (savedTip) showToast(savedTip);
      }
    },
    [showToast],
  );

  const handleCheckUpdate = useCallback(async () => {
    setCheckingUpdate(true);
    try {
      const st = await checkForUpdates();
      if (st) {
        setUpdateInfo(st);
        if (st.error) showToast(st.error);
        else if (st.hasUpdate) showToast(`发现新版本 ${st.latestVersion}`);
        else showToast(`当前 v${st.currentVersion} 已是最新版本`);
      }
    } finally {
      setCheckingUpdate(false);
    }
  }, [showToast]);

  const handleApplyUpdate = useCallback(async () => {
    setApplyingUpdate(true);
    try {
      const res = await applyAppUpdate();
      if (!res.ok) {
        showToast(res.error || "更新失败，请前往 GitHub Release 手动下载");
      } else if (res.result === "applying_update") {
        showToast("更新包下载完成，正在自动替换并重启…");
      } else {
        showToast("已打开 GitHub 发布页，请下载最新版 EXE");
      }
    } finally {
      setApplyingUpdate(false);
    }
  }, [showToast]);

  const cfg = snap?.config ?? {};

  const navItems: { id: SettingsTab; label: string; icon: React.ReactNode }[] = [
    { id: "general", label: "常规与更新", icon: <Settings className="size-4" /> },
    { id: "pick", label: "拾取与显示", icon: <Sliders className="size-4" /> },
    { id: "bridges", label: "工具与桥接", icon: <Wrench className="size-4" /> },
  ];

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-[#0E1117] text-[#E6ECF5] select-none">
      {/* Left Navigation */}
      <aside className="flex w-52 shrink-0 flex-col border-r border-white/[0.08] bg-[#121620] p-3.5">
        <div className="mb-4 flex items-center gap-2.5 px-2 pt-1">
          <div className="grid size-8 place-items-center rounded-xl bg-gradient-to-br from-sky-500 to-blue-600 text-white shadow-md shadow-sky-500/20">
            <Sparkles className="size-4" />
          </div>
          <div className="min-w-0">
            <div className="truncate text-[13px] font-semibold text-white">
              Anything-to-Prompt
            </div>
            <div className="text-[11px] text-[#7F8B9F]">
              v{snap?.version || updateInfo?.currentVersion || "0.17.1"}
              {snap?.isElevated ? " · 管理员" : ""}
            </div>
          </div>
        </div>

        <nav className="flex flex-1 flex-col gap-1">
          {navItems.map((item) => {
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`flex items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[12.5px] font-medium transition-colors ${
                  active
                    ? "bg-sky-500/18 text-sky-200 ring-1 ring-sky-400/30"
                    : "text-[#9AA5B8] hover:bg-white/[0.05] hover:text-white"
                }`}
              >
                {item.icon}
                <span>{item.label}</span>
                {item.id === "general" && updateInfo?.hasUpdate && (
                  <span className="ml-auto size-2 rounded-full bg-emerald-400" />
                )}
              </button>
            );
          })}
        </nav>

        <div className="mt-3 space-y-1.5 border-t border-white/[0.07] pt-3">
          <button
            type="button"
            onClick={() => void runAppSettingsAction("open_captures")}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-[11.5px] text-[#8F9BB0] hover:bg-white/[0.05] hover:text-white"
          >
            <FolderOpen className="size-3.5" />
            <span>打开截图目录</span>
          </button>
          <button
            type="button"
            onClick={() => void runAppSettingsAction("open_logs")}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-[11.5px] text-[#8F9BB0] hover:bg-white/[0.05] hover:text-white"
          >
            <FolderOpen className="size-3.5" />
            <span>打开日志目录</span>
          </button>
        </div>
      </aside>

      {/* Main Content */}
      <main className="atp-scroll-dark relative flex-1 overflow-y-auto px-6 py-5">
        {toast && (
          <div className="fixed top-4 right-5 z-50 flex items-center gap-2 rounded-xl border border-sky-400/35 bg-[#111827]/95 px-3.5 py-2 text-[12px] font-medium text-sky-200 shadow-lg backdrop-blur">
            <CheckCircle2 className="size-4 text-sky-400" />
            <span>{toast}</span>
          </div>
        )}

        {tab === "general" && (
          <div className="space-y-4">
            <div>
              <h1 className="text-[16px] font-semibold text-white">常规与自动更新</h1>
              <p className="mt-0.5 text-[12px] text-[#8E99AD]">
                管理右下角托盘图标、开机自启，以及每次启动自动检查 GitHub 新版本。
              </p>
            </div>

            {/* Version & Update Card */}
            <div className="rounded-2xl border border-white/[0.09] bg-gradient-to-br from-white/[0.05] to-white/[0.02] p-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <div className="flex items-center gap-2 text-[13.5px] font-semibold text-white">
                    <span>版本更新</span>
                    <span className="rounded-md bg-white/[0.08] px-2 py-0.5 font-mono text-[11px] text-[#CBD5E1]">
                      当前 v{snap?.version || updateInfo?.currentVersion || "0.17.1"}
                    </span>
                    {updateInfo?.hasUpdate && updateInfo.latestVersion && (
                      <span className="rounded-md bg-emerald-500/20 px-2 py-0.5 font-mono text-[11px] font-semibold text-emerald-300">
                        新版本 {updateInfo.latestVersion}
                      </span>
                    )}
                  </div>
                  <p className="mt-1 text-[11.5px] text-[#94A0B5]">
                    {updateInfo?.error
                      ? updateInfo.error
                      : updateInfo?.hasUpdate
                        ? `检测到官方发布 ${updateInfo.latestVersion}，支持一键下载并自动替换重启。`
                        : updateInfo?.latestVersion
                          ? `已是最新正式版（最新为 ${updateInfo.latestVersion}）。`
                          : "每次启动时会在后台自动核对 GitHub 最新正式版。"}
                  </p>
                </div>

                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    disabled={checkingUpdate}
                    onClick={() => void handleCheckUpdate()}
                    className="flex items-center gap-1.5 rounded-xl border border-white/[0.12] bg-white/[0.06] px-3 py-1.5 text-[12px] font-medium text-white hover:bg-white/[0.12] disabled:opacity-50"
                  >
                    <RefreshCw className={`size-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
                    <span>{checkingUpdate ? "检查中…" : "立即检查更新"}</span>
                  </button>

                  {updateInfo?.hasUpdate && (
                    <button
                      type="button"
                      disabled={applyingUpdate}
                      onClick={() => void handleApplyUpdate()}
                      className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-3 py-1.5 text-[12px] font-semibold text-[#062016] hover:bg-emerald-400 disabled:opacity-50"
                    >
                      <Download className="size-3.5" />
                      <span>{applyingUpdate ? "正在下载…" : "立即更新"}</span>
                    </button>
                  )}

                  <button
                    type="button"
                    onClick={() => void openUpdateReleasePage()}
                    title="在浏览器打开发布页"
                    className="grid size-8 place-items-center rounded-xl border border-white/[0.10] text-[#9AA5B8] hover:bg-white/[0.08] hover:text-white"
                  >
                    <ExternalLink className="size-3.5" />
                  </button>
                </div>
              </div>

              {updateInfo?.hasUpdate && updateInfo.releaseNotes && (
                <pre className="mt-3 max-h-32 overflow-y-auto rounded-xl border border-white/[0.06] bg-black/25 p-3 font-sans text-[11.5px] leading-relaxed whitespace-pre-wrap text-[#C7D2E2]">
                  {updateInfo.releaseNotes}
                </pre>
              )}
            </div>

            <ToggleRow
              title="每次启动自动检查更新"
              desc="程序启动 4 秒后在后台静默检查 GitHub Releases，有新版本时在右下角提示并高亮托盘菜单。"
              checked={cfg.autoCheckUpdates ?? true}
              onChange={(v) => void patchCfg({ autoCheckUpdates: v }, "已更新自动检查设置")}
            />
            <ToggleRow
              title="显示右下角任务栏托盘图标"
              desc="点击图标可快速显示/隐藏悬浮条，右键打开设置、检查更新、维护工具或退出。"
              checked={cfg.showTrayIcon ?? true}
              onChange={(v) => void patchCfg({ showTrayIcon: v }, "已更新托盘图标设置")}
            />
            <ToggleRow
              title="开机自动启动"
              desc="登录 Windows 后自动拉起 Anything-to-Prompt，随时双击 Ctrl 即可拾取。"
              checked={Boolean(cfg.autostart)}
              onChange={(v) => void patchCfg({ autostart: v }, v ? "已开启开机自启" : "已关闭开机自启")}
            />
            <ToggleRow
              title="优先以管理员权限启动"
              desc="开启后可在管理员权限运行的设计软件（如 SolidWorks、IDE）中正常拾取与监控。"
              checked={cfg.preferAdmin ?? true}
              onChange={(v) => void patchCfg({ preferAdmin: v }, "已保存权限偏好（下次启动生效）")}
            />
          </div>
        )}

        {tab === "pick" && (
          <div className="space-y-4">
            <div className="flex items-start justify-between gap-3">
              <div>
                <h1 className="text-[16px] font-semibold text-white">拾取交互与显示</h1>
                <p className="mt-0.5 text-[12px] text-[#8E99AD]">
                  调整框选过程表现、远程桌面/录屏可见性与悬浮条位置。
                </p>
              </div>
              <button
                type="button"
                onClick={() =>
                  void runAppSettingsAction("reset_bar_pos").then(() =>
                    showToast("已将悬浮条恢复默认居中位置"),
                  )
                }
                className="flex shrink-0 items-center gap-1.5 rounded-xl border border-white/[0.10] bg-white/[0.05] px-3 py-1.5 text-[12px] text-[#D7E0EE] hover:bg-white/[0.10]"
              >
                <RotateCcw className="size-3.5" />
                <span>恢复悬浮条居中</span>
              </button>
            </div>

            <ToggleRow
              title="框选时暂时隐藏悬浮条"
              desc="开启后，按住双击 Ctrl 框选期间先收起悬浮条防止遮挡底部内容，松手后自动恢复。"
              checked={Boolean(cfg.hideBarDuringPick)}
              onChange={(v) => void patchCfg({ hideBarDuringPick: v }, "已更新框选隐藏设置")}
            />
            <ToggleRow
              title="允许拾取悬浮条自身界面"
              desc="默认关闭（鼠标直接穿透悬浮条拾取下方软件）；仅在需要调试或截悬浮条自身时开启。"
              checked={Boolean(cfg.allowSelfPick)}
              onChange={(v) => void patchCfg({ allowSelfPick: v }, "已更新自身拾取设置")}
            />
            <ToggleRow
              title="自动冻结右键菜单与下拉弹窗画面"
              desc="进入框选模式瞬间自动定格一闪而过的右键菜单/下拉列表，方便从容圈选。"
              checked={cfg.autoFreezePopups ?? true}
              onChange={(v) => void patchCfg({ autoFreezePopups: v }, "已更新弹窗定格设置")}
            />
            <ToggleRow
              title="防录屏隐藏（在截屏/远程桌面中隐身）"
              badge="UU 远程建议关"
              desc="开启后悬浮条、蓝框与红线会对 OBS、共享屏幕与 UU 远程等采集软件完全不可见；远程操控电脑时请务必保持关闭。"
              checked={Boolean(cfg.hideFromScreenCapture)}
              onChange={(v) => void patchCfg({ hideFromScreenCapture: v }, "已更新防录屏可见性")}
            />
            <ToggleRow
              title="启动就绪呼吸光效"
              desc="启动完成时在光标周围播放约 1.5 秒的轻柔蓝色呼吸提示。"
              checked={cfg.startupBreathPulse ?? true}
              onChange={(v) => void patchCfg({ startupBreathPulse: v }, "已更新启动光效设置")}
            />
          </div>
        )}

        {tab === "bridges" && (
          <div className="space-y-4">
            <div>
              <h1 className="text-[16px] font-semibold text-white">AI 工具与桥接状态</h1>
              <p className="mt-0.5 text-[12px] text-[#8E99AD]">
                管理 WebCodex 网页桥接、Antigravity 与 Codex 配套同步组件。
              </p>
            </div>

            {/* WebCodex Bridge */}
            <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.08] bg-white/[0.03] px-4 py-3.5">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[13px] font-semibold text-white">
                  <span>WebCodex-MCP 网页桥接</span>
                  <span
                    className={`rounded-md px-1.5 py-0.5 text-[10.5px] font-medium ${
                      webcodexBridge?.active
                        ? "bg-emerald-500/20 text-emerald-300"
                        : "bg-amber-500/20 text-amber-300"
                    }`}
                  >
                    {webcodexBridge?.active ? "7750 / 3006 在线" : "未完全就绪"}
                  </span>
                </div>
                <p className="mt-0.5 text-[11.5px] text-[#95A0B2]">
                  {webcodexBridge
                    ? `已注册 ${webcodexBridge.projectCount} 个项目 · 扩展通道 ${
                        webcodexBridge.extensionConnected
                          ? `已连接（${webcodexBridge.tabCount ?? 0} 个 AI 标签页）`
                          : "未连接"
                      }`
                    : "正在检测 WebCodex 状态…"}
                </p>
              </div>
              <button
                type="button"
                disabled={busyBridge === "webcodex"}
                onClick={async () => {
                  setBusyBridge("webcodex");
                  try {
                    const res = await restartWebCodexBridge();
                    if (res.status) setWebcodexBridge(res.status);
                    showToast(res.ok ? "WebCodex 桥接已重启" : res.error || "重启失败");
                  } finally {
                    setBusyBridge("");
                  }
                }}
                className="flex shrink-0 items-center gap-1.5 rounded-xl border border-white/[0.12] bg-white/[0.06] px-3 py-1.5 text-[12px] font-medium text-white hover:bg-white/[0.12] disabled:opacity-50"
              >
                <RefreshCw
                  className={`size-3.5 ${busyBridge === "webcodex" ? "animate-spin" : ""}`}
                />
                <span>重启桥接</span>
              </button>
            </div>

            <ToggleRow
              title="WebCodex-MCP 注入后自动发送"
              desc="关闭时仅通过 MCP 扩展把消息注入网页聊天输入框，由你确认后再发；开启后注入完成立即自动发送。"
              checked={Boolean(cfg.webcodexAutoSubmit)}
              onChange={(v) =>
                void patchCfg(
                  { webcodexAutoSubmit: v },
                  v ? "已开启：WebCodex 注入后自动发送" : "已关闭：WebCodex 仅注入输入框",
                )
              }
            />

            <ToggleRow
              title="自动同步外部 AI 插件与实时对话列表"
              desc="自动维护 Antigravity、Claude Code、Codex 的轻量同步插件，并实时拉取最近对话。"
              checked={cfg.syncExternalPlugins ?? true}
              onChange={(v) => void patchCfg({ syncExternalPlugins: v }, "已更新外部同步开关")}
            />

            <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.08] bg-white/[0.03] px-4 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[13px] font-medium text-white">
                  <Shield className="size-3.5 text-sky-400" />
                  <span>Antigravity Desktop Sidecar</span>
                  <span className="text-[11px] text-[#8E99AD]">
                    {agBridge?.active ? "在线" : agBridge?.configured ? "已配置" : "未启用"}
                  </span>
                </div>
                <p className="mt-0.5 text-[11.5px] text-[#95A0B2]">
                  用于向 Antigravity 当前会话免焦点投递消息与读取回复完成信号。
                </p>
              </div>
              <button
                type="button"
                disabled={busyBridge === "ag"}
                onClick={async () => {
                  setBusyBridge("ag");
                  try {
                    const next = !agBridge?.configured;
                    const res = await setAntigravityBridgeEnabled(next);
                    if (res.status) setAgBridge(res.status);
                    showToast(res.ok ? (next ? "已启用 Antigravity 同步" : "已关闭") : res.error || "操作失败");
                  } finally {
                    setBusyBridge("");
                  }
                }}
                className="rounded-xl border border-white/[0.12] bg-white/[0.06] px-3 py-1.5 text-[12px] font-medium text-white hover:bg-white/[0.12] disabled:opacity-50"
              >
                {agBridge?.configured ? "关闭" : "启用"}
              </button>
            </div>

            <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.08] bg-white/[0.03] px-4 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[13px] font-medium text-white">
                  <Shield className="size-3.5 text-emerald-400" />
                  <span>Codex CLI Bridge</span>
                  <span className="text-[11px] text-[#8E99AD]">
                    {codexBridge?.active ? "在线" : codexBridge?.configured ? "已配置" : "未启用"}
                  </span>
                </div>
                <p className="mt-0.5 text-[11.5px] text-[#95A0B2]">
                  {codexBridge?.conflictPath
                    ? `检测到自定义 CODEX_CLI_PATH 冲突：${codexBridge.conflictPath}`
                    : "桥接本地 Codex 对话状态与免焦点消息投递。"}
                </p>
              </div>
              <button
                type="button"
                disabled={busyBridge === "codex"}
                onClick={async () => {
                  setBusyBridge("codex");
                  try {
                    const next = !codexBridge?.configured;
                    const res = await setCodexBridgeEnabled(next);
                    if (res.status) setCodexBridge(res.status);
                    showToast(res.ok ? (next ? "已启用 Codex Bridge" : "已关闭") : res.error || "操作失败");
                  } finally {
                    setBusyBridge("");
                  }
                }}
                className="rounded-xl border border-white/[0.12] bg-white/[0.06] px-3 py-1.5 text-[12px] font-medium text-white hover:bg-white/[0.12] disabled:opacity-50"
              >
                {codexBridge?.configured ? "关闭" : "启用"}
              </button>
            </div>
          </div>
        )}
      </main>
    </div>
  );
}
