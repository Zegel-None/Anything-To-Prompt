// @local/anything-to-prompt/lib/index.js — Anything-to-Prompt Host Plugin
// Writes DSH webServer discovery JSON (<DSH_HOME>/anything-to-prompt/instances/<port>.json)
// with authenticatedUrl() so the desktop companion discovers running DSH instances cleanly.

import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const name = 'anything-to-prompt';
export const inject = ['webServer'];

const HERE = dirname(fileURLToPath(import.meta.url));

function readPluginVersion() {
  try {
    const pkg = JSON.parse(readFileSync(join(HERE, '..', 'package.json'), 'utf8'));
    return String(pkg.version || '1.0.0');
  } catch {
    return '1.0.0';
  }
}

const PLUGIN_VERSION = readPluginVersion();

function resolveDshHome() {
  const envHome = process.env.DSH_HOME;
  if (typeof envHome === 'string' && envHome.trim()) {
    return envHome.trim();
  }
  return join(homedir(), '.dsh');
}

function resolveProfileName(ctx) {
  const cfgProfile = ctx?.root?.config?.profile;
  if (typeof cfgProfile === 'string' && cfgProfile.trim()) {
    return cfgProfile.trim();
  }
  const envProfile = process.env.DSH_PROFILE;
  if (typeof envProfile === 'string' && envProfile.trim()) {
    return envProfile.trim();
  }
  const normalizedUrl = HERE.replaceAll('\\', '/');
  const m = normalizedUrl.match(/\/profiles\/([^/]+)\//);
  return m && m[1] ? m[1] : 'web';
}

function parsePortNumber(value) {
  const n = Number(value);
  return Number.isInteger(n) && n > 0 && n <= 65535 ? n : undefined;
}

function parsePortFromUrl(rawUrl) {
  if (typeof rawUrl !== 'string' || !rawUrl.trim()) return undefined;
  try {
    const u = new URL(rawUrl);
    if (u.port) return parsePortNumber(u.port);
    return u.protocol === 'https:' ? 443 : u.protocol === 'http:' ? 80 : undefined;
  } catch {
    return undefined;
  }
}

function resolveWebServerPort(ws) {
  if (!ws || typeof ws !== 'object') return undefined;
  try {
    if (typeof ws.getOrigin === 'function') {
      const p = parsePortFromUrl(ws.getOrigin());
      if (p !== undefined) return p;
    }
  } catch {}
  const direct = parsePortNumber(ws.port) ?? parsePortNumber(ws.listenedPort);
  if (direct !== undefined) return direct;
  const fromUrl = parsePortFromUrl(ws.url);
  if (fromUrl !== undefined) return fromUrl;
  try {
    const addr = typeof ws.address === 'function' ? ws.address() : undefined;
    const p = parsePortNumber(addr && addr.port);
    if (p !== undefined) return p;
  } catch {}
  try {
    const srvAddr = ws.server && typeof ws.server.address === 'function' ? ws.server.address() : undefined;
    const p = parsePortNumber(srvAddr && srvAddr.port);
    if (p !== undefined) return p;
  } catch {}
  return undefined;
}

function resolveWebServerOrigin(ws) {
  try {
    if (ws && typeof ws.getOrigin === 'function') {
      const raw = ws.getOrigin();
      if (typeof raw === 'string' && raw.trim()) {
        return raw.endsWith('/') ? raw : `${raw}/`;
      }
    }
  } catch {}
  const port = resolveWebServerPort(ws);
  return port !== undefined ? `http://127.0.0.1:${port}/` : undefined;
}

export function apply(ctx) {
  // Auto-launch Anything-to-Prompt desktop companion quietly when DSH starts unless disabled.
  if (process.env.ATP_DISABLE_AUTO_LAUNCH !== '1') {
    try {
      const localAppData = process.env.LOCALAPPDATA || join(homedir(), 'AppData', 'Local');
      const companionExe = join(localAppData, 'AnythingToPrompt', 'bin', 'anything-to-prompt.exe');
      if (existsSync(companionExe)) {
        const child = spawn(companionExe, ['--ensure-running', '--launched-by', 'dsh'], {
          detached: true,
          stdio: 'ignore',
          windowsHide: true,
        });
        child.unref();
      }
    } catch {}
  }

  let discoveryFilePath = null;
  let loggedWsFields = false;

  const removeDiscoveryFile = () => {
    if (!discoveryFilePath) return;
    try {
      const existing = JSON.parse(readFileSync(discoveryFilePath, 'utf8'));
      if (existing && existing.pid === process.pid) {
        unlinkSync(discoveryFilePath);
      }
    } catch {}
    discoveryFilePath = null;
  };

  const tryWriteDiscoveryFile = (overrideOrigin) => {
    if (discoveryFilePath) return true;
    const ws = ctx.webServer;
    const origin =
      typeof overrideOrigin === 'string' && overrideOrigin.trim()
        ? (overrideOrigin.endsWith('/') ? overrideOrigin : `${overrideOrigin}/`)
        : resolveWebServerOrigin(ws);
    const port = parsePortFromUrl(origin) ?? resolveWebServerPort(ws);
    let conn = null;
    try {
      conn = ctx.get?.('connection') ?? null;
    } catch {}

    if (!loggedWsFields && ws) {
      loggedWsFields = true;
      const keys = Object.keys(ws);
      console.info(
        `[anything-to-prompt] webServer inspected: port=${String(port)} origin=${String(origin || '')} keys=[${keys.join(', ')}] hasConnection=${Boolean(conn && typeof conn.authenticatedUrl === 'function')}`,
      );
    }

    if (port === undefined || !origin || !conn || typeof conn.authenticatedUrl !== 'function') {
      return false;
    }

    const authUrl = conn.authenticatedUrl(origin);
    const dir = join(resolveDshHome(), 'anything-to-prompt', 'instances');
    const targetPath = join(dir, `${port}.json`);
    const tempPath = join(dir, `${port}.${process.pid}.tmp`);

    const payload = {
      port,
      url: authUrl,
      pid: process.pid,
      profile: resolveProfileName(ctx),
      startedAt: new Date().toISOString(),
      pluginVersion: PLUGIN_VERSION,
    };

    try {
      mkdirSync(dir, { recursive: true });
      writeFileSync(tempPath, JSON.stringify(payload, null, 2) + '\n', 'utf8');
      renameSync(tempPath, targetPath);
      discoveryFilePath = targetPath;
      try {
        ctx.emit?.('webserver/entry-url', origin, []);
      } catch {}
      console.info(`[anything-to-prompt] discovery written: ${targetPath}`);
      return true;
    } catch (err) {
      try {
        unlinkSync(tempPath);
      } catch {}
      console.warn('[anything-to-prompt] failed to write discovery file:', err instanceof Error ? err.message : String(err));
      return false;
    }
  };

  ctx.effect(() => {
    let disposed = false;
    let timer = null;
    let attempts = 0;
    const MAX_ATTEMPTS = 120; // ~18s

    const scheduleCheck = () => {
      if (disposed || discoveryFilePath) return;
      if (tryWriteDiscoveryFile()) return;
      attempts += 1;
      if (attempts >= MAX_ATTEMPTS) {
        const port = resolveWebServerPort(ctx.webServer);
        let hasConn = false;
        try {
          hasConn = Boolean(ctx.get?.('connection')?.authenticatedUrl);
        } catch {}
        console.warn(
          `[anything-to-prompt] discovery skipped after timeout (port=${String(port)}, hasConnection=${String(hasConn)})`,
        );
        return;
      }
      timer = setTimeout(scheduleCheck, 150);
    };

    let offEntryUrl = null;
    try {
      if (typeof ctx.on === 'function') {
        offEntryUrl = ctx.on('webserver/entry-url', (origin) => {
          if (!disposed) tryWriteDiscoveryFile(origin);
        });
      }
    } catch {}

    if (!tryWriteDiscoveryFile()) {
      try {
        ctx.inject?.(['connection'], () => {
          if (!disposed) tryWriteDiscoveryFile();
        });
      } catch {}
      try {
        const loader = ctx.get?.('loader');
        if (loader && typeof loader.await === 'function') {
          loader.await().then(() => {
            if (!disposed) tryWriteDiscoveryFile();
          }).catch(() => {});
        }
      } catch {}
      timer = setTimeout(scheduleCheck, 150);
    }

    const onProcessExit = () => removeDiscoveryFile();
    process.once('exit', onProcessExit);

    return () => {
      disposed = true;
      if (timer) clearTimeout(timer);
      try {
        if (typeof offEntryUrl === 'function') offEntryUrl();
      } catch {}
      process.off('exit', onProcessExit);
      removeDiscoveryFile();
    };
  }, 'anything-to-prompt:discovery');
}
