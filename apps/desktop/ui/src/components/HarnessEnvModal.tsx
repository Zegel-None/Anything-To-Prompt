import { useEffect, useState, type FC } from "react";
import { createPortal } from "react-dom";
import {
  Container,
  FolderOpen,
  Globe,
  HardDrive,
  RefreshCw,
  Server,
  Sparkles,
  Terminal,
  X,
} from "lucide-react";
import {
  HARNESS_MATRIX,
  type CompanyHarnessId,
  type SchemeId,
  type ThemePolarity,
} from "../commandMatrix";
import { getBrandTokens } from "../brandThemes";
import {
  toBackendHarness,
  type DetectedRuntimeEnvironmentsDto,
  type HarnessConnectionProfileDto,
  type HarnessTransportMode,
} from "../tauriBridge";
import { CompanyLogo } from "./CompanyLogos";

interface HarnessEnvModalProps {
  harness: CompanyHarnessId;
  scheme: SchemeId;
  polarity: ThemePolarity;
  profile?: HarnessConnectionProfileDto;
  detectedEnv?: DetectedRuntimeEnvironmentsDto | null;
  onDetectEnv?: () => void;
  onPickFolder?: () => Promise<string | null>;
  onSave: (
    harness: CompanyHarnessId,
    profile: HarnessConnectionProfileDto,
  ) => Promise<void> | void;
  onClose: () => void;
}

const MODES_BY_HARNESS: Record<
  CompanyHarnessId,
  { id: HarnessTransportMode; label: string; icon: FC<{ className?: string }> }[]
> = {
  deepseek: [
    { id: "auto", label: "自动探测", icon: Sparkles },
    { id: "local", label: "自定义目录", icon: HardDrive },
    { id: "remote_http", label: "HTTP 远程", icon: Globe },
  ],
  antigravity: [
    { id: "auto", label: "自动探测", icon: Sparkles },
    { id: "local", label: "本机目录", icon: HardDrive },
    { id: "docker", label: "Docker", icon: Container },
    { id: "wsl", label: "WSL", icon: Terminal },
    { id: "ssh", label: "SSH 远程", icon: Server },
    { id: "remote_http", label: "HTTP 远程", icon: Globe },
  ],
  codex: [
    { id: "auto", label: "自动探测", icon: Sparkles },
    { id: "local", label: "本机目录", icon: HardDrive },
    { id: "docker", label: "Docker", icon: Container },
    { id: "wsl", label: "WSL", icon: Terminal },
    { id: "ssh", label: "SSH 远程", icon: Server },
  ],
  claude: [
    { id: "auto", label: "自动探测", icon: Sparkles },
    { id: "local", label: "本机目录", icon: HardDrive },
    { id: "docker", label: "Docker", icon: Container },
    { id: "wsl", label: "WSL", icon: Terminal },
    { id: "ssh", label: "SSH 远程", icon: Server },
  ],
};

export const HarnessEnvModal: FC<HarnessEnvModalProps> = ({
  harness,
  scheme,
  polarity,
  profile,
  detectedEnv,
  onDetectEnv,
  onPickFolder,
  onSave,
  onClose,
}) => {
  const isLight = polarity === "light";
  const tokens = getBrandTokens(harness, scheme, polarity);
  const meta = HARNESS_MATRIX[harness];
  const backendKey = toBackendHarness(harness);

  const [mode, setMode] = useState<HarnessTransportMode>(
    (profile?.mode as HarnessTransportMode) || "auto",
  );
  const [configDir, setConfigDir] = useState(profile?.configDir ?? "");
  const [binaryPath, setBinaryPath] = useState(profile?.binaryPath ?? "");
  const [dockerContainer, setDockerContainer] = useState(
    profile?.dockerContainer ?? "",
  );
  const [containerWorkdir, setContainerWorkdir] = useState(
    profile?.containerWorkdir ?? "",
  );
  const [hostMountPrefix, setHostMountPrefix] = useState(
    profile?.hostMountPrefix ?? "",
  );
  const [wslDistro, setWslDistro] = useState(profile?.wslDistro ?? "");
  const [sshHost, setSshHost] = useState(profile?.sshHost ?? "");
  const [sshPort, setSshPort] = useState(
    profile?.sshPort ? String(profile.sshPort) : "",
  );
  const [sshKeyPath, setSshKeyPath] = useState(profile?.sshKeyPath ?? "");
  const [endpointUrl, setEndpointUrl] = useState(profile?.endpointUrl ?? "");
  const [authToken, setAuthToken] = useState(profile?.authToken ?? "");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setMode((profile?.mode as HarnessTransportMode) || "auto");
    setConfigDir(profile?.configDir ?? "");
    setBinaryPath(profile?.binaryPath ?? "");
    setDockerContainer(profile?.dockerContainer ?? "");
    setContainerWorkdir(profile?.containerWorkdir ?? "");
    setHostMountPrefix(profile?.hostMountPrefix ?? "");
    setWslDistro(profile?.wslDistro ?? "");
    setSshHost(profile?.sshHost ?? "");
    setSshPort(profile?.sshPort ? String(profile.sshPort) : "");
    setSshKeyPath(profile?.sshKeyPath ?? "");
    setEndpointUrl(profile?.endpointUrl ?? "");
    setAuthToken(profile?.authToken ?? "");
  }, [harness, profile]);

  const inputCls = isLight
    ? "w-full rounded-lg border border-black/[0.12] bg-white px-2.5 py-1.5 text-[11.5px] text-[#0F172A] placeholder:text-[#94A3B8] focus:border-blue-500 focus:outline-none"
    : "w-full rounded-lg border border-white/[0.14] bg-white/[0.06] px-2.5 py-1.5 text-[11.5px] text-[#F1F5F9] placeholder:text-[#64748B] focus:border-blue-400 focus:outline-none";

  const labelCls = isLight
    ? "mb-0.5 block text-[10.5px] font-medium text-[#475569]"
    : "mb-0.5 block text-[10.5px] font-medium text-[#94A3B8]";

  const subCls = isLight ? "text-[#64748B]" : "text-[#8E97A8]";
  const dividerCls = isLight ? "border-black/[0.08]" : "border-white/[0.10]";
  const resolvedDir = detectedEnv?.resolvedDirs?.[backendKey];

  const handleSave = async () => {
    setSaving(true);
    try {
      const portNum = parseInt(sshPort.trim(), 10);
      await onSave(harness, {
        mode,
        configDir: configDir.trim() || null,
        binaryPath: binaryPath.trim() || null,
        dockerContainer: dockerContainer.trim() || null,
        containerWorkdir: containerWorkdir.trim() || null,
        hostMountPrefix: hostMountPrefix.trim() || null,
        wslDistro: wslDistro.trim() || null,
        sshHost: sshHost.trim() || null,
        sshPort: Number.isFinite(portNum) && portNum > 0 ? portNum : null,
        sshKeyPath: sshKeyPath.trim() || null,
        endpointUrl: endpointUrl.trim() || null,
        authToken: authToken.trim() || null,
      });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    setSaving(true);
    try {
      await onSave(harness, { mode: "auto" });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const modes = MODES_BY_HARNESS[harness];

  const modalShellCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-panel-light rounded-[20px] border border-black/[0.10] bg-white/95 text-[#0F172A] shadow-[0_24px_64px_-12px_rgba(15,23,42,0.28)]"
        : "liquid-panel-dark rounded-[20px] border border-white/[0.14] bg-[#161923]/95 text-[#F1F5F9] shadow-[0_28px_72px_-10px_rgba(0,0,0,0.85)]"
      : scheme === "terminal"
        ? isLight
          ? "terminal-panel-light rounded-[4px]"
          : "terminal-panel-dark rounded-[4px]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-panel-light rounded-[22px]"
            : "neumorph-panel-dark rounded-[22px]"
          : scheme === "linear"
            ? isLight
              ? "rounded-xl border border-[#CDD3DE] bg-[#FAFBFD] text-[#0F172A] shadow-[0_24px_56px_-12px_rgba(15,23,42,0.24)]"
              : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-[0_28px_68px_rgba(0,0,0,0.90)]"
            : isLight
              ? "rounded-[20px] border border-[#DDE4F0] bg-white text-[#0F172A] shadow-[0_24px_60px_-14px_rgba(15,23,42,0.24)]"
              : "rounded-[20px] border border-white/[0.12] bg-[#1A1D24] text-[#F1F5F9] shadow-[0_28px_72px_-12px_rgba(0,0,0,0.85)]";

  const titleCls = isLight ? "text-[#0F172A]" : "text-[#F8FAFC]";

  const content = (
    <div
      data-atp-modal="env"
      className="pointer-events-none fixed inset-0 z-[220] flex items-center justify-center p-4"
    >
      <div
        data-atp-hit="popup"
        data-atp-modal="env"
        role="dialog"
        aria-label={`${meta.name} 连接与环境适配`}
        style={scheme === "liquid" ? undefined : tokens.shellStyle}
        className={`animate-panel pointer-events-auto flex max-h-[84vh] w-[460px] max-w-[calc(100vw-24px)] flex-col overflow-hidden ${modalShellCls}`}
        onClick={(e) => e.stopPropagation()}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div
          className="h-[2.5px] w-full shrink-0"
          style={tokens.topStripStyle}
        />
        <div
          className={`flex flex-1 flex-col gap-2.5 overflow-y-auto p-3.5 ${
            isLight ? "atp-scroll-light" : "atp-scroll-dark"
          }`}
        >
      {/* Header */}
      <div className={`flex items-center justify-between gap-2 border-b pb-2.5 ${dividerCls}`}>
        <div className="flex min-w-0 items-center gap-2">
          <CompanyLogo id={harness} className="size-4 shrink-0" />
          <div className="flex min-w-0 flex-col">
            <span className={`truncate text-xs font-semibold ${titleCls}`}>
              {meta.name} · 连接与环境适配
            </span>
            <span className={`text-[10px] leading-snug ${subCls}`}>
              支持本机自定义目录、Docker 隔离容器、WSL、海外 SSH VPS 与远程 HTTP
            </span>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {onDetectEnv && (
            <button
              type="button"
              onClick={onDetectEnv}
              title="重新扫描 Docker 容器 / WSL / ~/.ssh/config"
              className={`flex h-6 items-center gap-1 rounded-md border px-2 text-[10.5px] whitespace-nowrap transition-colors ${
                isLight
                  ? "border-black/[0.12] bg-black/[0.02] text-[#334155] hover:bg-black/[0.06]"
                  : "border-white/[0.14] bg-white/[0.04] text-[#CBD5E1] hover:bg-white/[0.10]"
              }`}
            >
              <RefreshCw className="size-2.5 shrink-0" />
              <span>探测环境</span>
            </button>
          )}
          <button
            type="button"
            aria-label="关闭环境配置"
            onClick={onClose}
            className={`flex size-6 items-center justify-center rounded-md transition-colors ${
              isLight
                ? "text-[#475569] hover:bg-black/[0.06]"
                : "text-[#CBD5E1] hover:bg-white/[0.10]"
            }`}
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>

      {/* Mode Tabs */}
      <div className="flex flex-wrap gap-1">
        {modes.map((m) => {
          const Icon = m.icon;
          const active = mode === m.id;
          return (
            <button
              key={m.id}
              type="button"
              onClick={() => setMode(m.id)}
              style={active ? tokens.panelActiveChipStyle : undefined}
              className={`flex h-7 items-center gap-1 rounded-lg border px-2.5 text-[11px] transition-colors ${
                active
                  ? "font-medium"
                  : isLight
                    ? "border-black/[0.09] text-[#475569] hover:bg-black/[0.05]"
                    : "border-white/[0.10] text-[#94A3B8] hover:bg-white/[0.08]"
              }`}
            >
              <Icon className="size-3 shrink-0" />
              <span>{m.label}</span>
            </button>
          );
        })}
      </div>

      {/* Mode-specific fields */}
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        {mode === "auto" && (
          <div
            className={`col-span-full rounded-xl border p-2.5 text-[11px] leading-relaxed ${
              isLight
                ? "border-black/[0.08] bg-black/[0.025] text-[#334155]"
                : "border-white/[0.09] bg-white/[0.04] text-[#CBD5E1]"
            }`}
          >
            <div className="font-medium">自动探测当前配置路径：</div>
            <div className={`mt-0.5 break-all font-mono text-[10.5px] ${subCls}`}>
              {resolvedDir || "将在保存/刷新后自动定位默认路径及环境变量"}
            </div>
            <div className={`mt-1.5 text-[10px] ${subCls}`}>
              自动优先读取官方环境变量（`DSH_HOME`、`CODEX_HOME`、`CLAUDE_CONFIG_DIR`、`ANTIGRAVITY_HOME`）。如果你的软件装在非默认路径、Docker 容器或远程 VPS 上，切换上方对应模式即可。
            </div>
          </div>
        )}

        {mode === "local" && (
          <>
            <div className="col-span-full">
              <label className={labelCls}>自定义配置目录（留空则按官方环境变量/默认路径）</label>
              <div className="flex gap-1.5">
                <input
                  value={configDir}
                  onChange={(e) => setConfigDir(e.target.value)}
                  placeholder={
                    harness === "deepseek"
                      ? "例如 D:\\MyData\\.dsh"
                      : harness === "codex"
                        ? "例如 D:\\MyData\\.codex"
                        : harness === "claude"
                          ? "例如 D:\\MyData\\.claude"
                          : "例如 D:\\MyData\\.gemini"
                  }
                  className={inputCls}
                />
                {onPickFolder && (
                  <button
                    type="button"
                    onClick={async () => {
                      const picked = await onPickFolder();
                      if (picked) setConfigDir(picked);
                    }}
                    className={`flex shrink-0 items-center gap-1 rounded-lg border px-2.5 text-[11px] ${
                      isLight
                        ? "border-black/[0.12] bg-white text-[#334155] hover:bg-black/[0.04]"
                        : "border-white/[0.14] bg-white/[0.06] text-[#E2E8F0] hover:bg-white/[0.10]"
                    }`}
                  >
                    <FolderOpen className="size-3" />
                    <span>选择</span>
                  </button>
                )}
              </div>
            </div>
            {harness !== "deepseek" && (
              <div className="col-span-full">
                <label className={labelCls}>自定义可执行文件路径（可选）</label>
                <input
                  value={binaryPath}
                  onChange={(e) => setBinaryPath(e.target.value)}
                  placeholder="例如 C:\\Tools\\claude.exe 或 D:\\bin\\agy.exe"
                  className={inputCls}
                />
              </div>
            )}
          </>
        )}

        {mode === "docker" && (
          <>
            <div className="col-span-full">
              <label className={labelCls}>
                Docker 容器名或 ID
                {detectedEnv?.dockerContainers?.length ? "（已自动发现运行中容器）" : ""}
              </label>
              <div className="flex flex-col gap-1.5">
                {detectedEnv && detectedEnv.dockerContainers.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {detectedEnv.dockerContainers.map((c) => (
                      <button
                        key={c.id}
                        type="button"
                        onClick={() => setDockerContainer(c.name)}
                        style={
                          dockerContainer === c.name
                            ? tokens.panelActiveChipStyle
                            : undefined
                        }
                        className={`rounded-md border px-2 py-0.5 text-[10.5px] transition-colors ${
                          dockerContainer === c.name
                            ? "font-medium"
                            : isLight
                              ? "border-black/[0.10] text-[#334155] hover:bg-black/[0.05]"
                              : "border-white/[0.12] text-[#CBD5E1] hover:bg-white/[0.08]"
                        }`}
                      >
                        {c.name}
                        <span className={`ml-1 text-[9.5px] ${subCls}`}>
                          ({c.image.split(":")[0]})
                        </span>
                      </button>
                    ))}
                  </div>
                )}
                <input
                  value={dockerContainer}
                  onChange={(e) => setDockerContainer(e.target.value)}
                  placeholder="例如 agy-isolated-us 或容器 ID"
                  className={inputCls}
                />
              </div>
            </div>
            <div>
              <label className={labelCls}>容器内工作目录（可选）</label>
              <input
                value={containerWorkdir}
                onChange={(e) => setContainerWorkdir(e.target.value)}
                placeholder="例如 /workspace"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>宿主机挂载目录映射（可选）</label>
              <input
                value={hostMountPrefix}
                onChange={(e) => setHostMountPrefix(e.target.value)}
                placeholder="例如 D:\\Agent-Studio"
                className={inputCls}
              />
            </div>
            <div className="col-span-full">
              <label className={labelCls}>容器内命令名 / 宿主机挂载的配置目录（均可选）</label>
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  value={binaryPath}
                  onChange={(e) => setBinaryPath(e.target.value)}
                  placeholder="容器内命令（默认自动）"
                  className={inputCls}
                />
                <input
                  value={configDir}
                  onChange={(e) => setConfigDir(e.target.value)}
                  placeholder="宿主机挂载的配置目录（如 D:\\Docker\\.gemini）"
                  className={inputCls}
                />
              </div>
            </div>
          </>
        )}

        {mode === "wsl" && (
          <>
            <div className="col-span-full">
              <label className={labelCls}>WSL 发行版（留空使用默认发行版）</label>
              {detectedEnv && detectedEnv.wslDistros.length > 0 && (
                <div className="mb-1.5 flex flex-wrap gap-1">
                  {detectedEnv.wslDistros.map((d) => (
                    <button
                      key={d}
                      type="button"
                      onClick={() => setWslDistro(d)}
                      style={
                        wslDistro === d ? tokens.panelActiveChipStyle : undefined
                      }
                      className={`rounded-md border px-2 py-0.5 text-[10.5px] ${
                        wslDistro === d
                          ? "font-medium"
                          : isLight
                            ? "border-black/[0.10] text-[#334155] hover:bg-black/[0.05]"
                            : "border-white/[0.12] text-[#CBD5E1] hover:bg-white/[0.08]"
                      }`}
                    >
                      {d}
                    </button>
                  ))}
                </div>
              )}
              <input
                value={wslDistro}
                onChange={(e) => setWslDistro(e.target.value)}
                placeholder="例如 Ubuntu-24.04"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>WSL 内默认工作目录（可选）</label>
              <input
                value={containerWorkdir}
                onChange={(e) => setContainerWorkdir(e.target.value)}
                placeholder="例如 /home/user/projects"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>WSL 内命令路径（可选）</label>
              <input
                value={binaryPath}
                onChange={(e) => setBinaryPath(e.target.value)}
                placeholder="默认自动查找 PATH"
                className={inputCls}
              />
            </div>
          </>
        )}

        {mode === "ssh" && (
          <>
            <div className="col-span-full">
              <label className={labelCls}>
                SSH 主机（支持直接点选 ~/.ssh/config 别名或填 user@ip）
              </label>
              {detectedEnv && detectedEnv.sshHosts.length > 0 && (
                <div className="mb-1.5 flex flex-wrap gap-1">
                  {detectedEnv.sshHosts.map((h) => (
                    <button
                      key={h}
                      type="button"
                      onClick={() => setSshHost(h)}
                      style={
                        sshHost === h ? tokens.panelActiveChipStyle : undefined
                      }
                      className={`rounded-md border px-2 py-0.5 text-[10.5px] ${
                        sshHost === h
                          ? "font-medium"
                          : isLight
                            ? "border-black/[0.10] text-[#334155] hover:bg-black/[0.05]"
                            : "border-white/[0.12] text-[#CBD5E1] hover:bg-white/[0.08]"
                      }`}
                    >
                      {h}
                    </button>
                  ))}
                </div>
              )}
              <input
                value={sshHost}
                onChange={(e) => setSshHost(e.target.value)}
                placeholder="例如 us-vps 或 ubuntu@203.0.113.10（需配置免密密钥）"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>SSH 端口（可选，默认 22）</label>
              <input
                value={sshPort}
                onChange={(e) => setSshPort(e.target.value)}
                placeholder="22"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>私钥路径 -i（可选，留空自动读 ssh config）</label>
              <input
                value={sshKeyPath}
                onChange={(e) => setSshKeyPath(e.target.value)}
                placeholder="例如 C:\\Users\\Me\\.ssh\\id_ed25519"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>远程默认工作目录（可选）</label>
              <input
                value={containerWorkdir}
                onChange={(e) => setContainerWorkdir(e.target.value)}
                placeholder="例如 /root/workspace"
                className={inputCls}
              />
            </div>
            <div>
              <label className={labelCls}>远程配置目录（可选）</label>
              <input
                value={configDir}
                onChange={(e) => setConfigDir(e.target.value)}
                placeholder="例如 /root/.claude 或 /root/.codex"
                className={inputCls}
              />
            </div>
          </>
        )}

        {mode === "remote_http" && (
          <>
            <div className="col-span-full">
              <label className={labelCls}>
                {harness === "deepseek"
                  ? "DSH Web 服务地址（支持含 ?token= 的完整链接）"
                  : "Antigravity HTTP 服务地址（Connect ConversationService）"}
              </label>
              <input
                value={endpointUrl}
                onChange={(e) => setEndpointUrl(e.target.value)}
                placeholder={
                  harness === "deepseek"
                    ? "例如 http://127.0.0.1:3080/?token=xxx 或 http://10.0.0.5:3080"
                    : "例如 http://127.0.0.1:42424"
                }
                className={inputCls}
              />
            </div>
            <div className="col-span-full">
              <label className={labelCls}>
                {harness === "deepseek"
                  ? "Launch Token（若 URL 中已含 ?token= 可留空）"
                  : "CSRF Token（x-antigravity-csrf-token，可选）"}
              </label>
              <input
                type="password"
                value={authToken}
                onChange={(e) => setAuthToken(e.target.value)}
                placeholder="留空则从地址参数或本地文件自动提取"
                className={inputCls}
              />
            </div>
          </>
        )}
      </div>

      {/* Footer Actions */}
      <div className={`flex shrink-0 items-center justify-between gap-2 border-t pt-2.5 ${dividerCls}`}>
        <button
          type="button"
          disabled={saving}
          onClick={handleReset}
          className={`rounded-lg px-2.5 py-1 text-[11px] whitespace-nowrap transition-colors ${
            isLight
              ? "text-[#475569] hover:bg-black/[0.06]"
              : "text-[#CBD5E1] hover:bg-white/[0.10]"
          }`}
        >
          恢复自动探测
        </button>
        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            disabled={saving}
            onClick={onClose}
            className={`rounded-lg border px-2.5 py-1 text-[11px] whitespace-nowrap ${
              isLight
                ? "border-black/[0.12] text-[#334155] hover:bg-black/[0.05]"
                : "border-white/[0.14] text-[#E2E8F0] hover:bg-white/[0.10]"
            }`}
          >
            取消
          </button>
          <button
            type="button"
            disabled={saving}
            onClick={handleSave}
            style={{ backgroundColor: tokens.accentColor }}
            className="rounded-lg px-3 py-1 text-[11px] font-medium whitespace-nowrap text-white shadow-sm transition-opacity hover:opacity-90 disabled:opacity-50"
          >
            {saving ? "保存中…" : "保存并重连"}
          </button>
        </div>
      </div>
        </div>
      </div>
    </div>
  );

  if (typeof document === "undefined") return content;
  return createPortal(content, document.body);
};
