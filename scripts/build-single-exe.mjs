#!/usr/bin/env node
/**
 * Single-EXE self-contained release builder for Anything-to-Prompt.
 *
 * Steps:
 *   1. Rebuild embedded single-file frontend (`apps/desktop/src/bar-ui.html`)
 *   2. Compile `atp-codex-bridge.exe` in release mode (`ATP_EMBED_RUNTIME_DIR=""`)
 *   3. Locate & verify `gozd.exe` against `scripts/runtime-assets.lock.json`
 *   4. Clean stage dir and gzip + SHA256 both runtime helpers into `apps/desktop/src-tauri/target/embed-stage`
 *   5. Build `anything-to-prompt.exe` in release mode with `ATP_EMBED_RUNTIME_DIR`
 */
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const desktopSrcTauri = path.join(rootDir, "apps", "desktop", "src-tauri");
const releaseDir = path.join(desktopSrcTauri, "target", "release");
const stageDir = path.join(desktopSrcTauri, "target", "embed-stage");
const lockfilePath = path.join(rootDir, "scripts", "runtime-assets.lock.json");

function parseArgValue(flag) {
  const prefix = `${flag}=`;
  for (let i = 2; i < process.argv.length; i += 1) {
    const arg = process.argv[i];
    if (arg === flag && i + 1 < process.argv.length) {
      return process.argv[i + 1];
    }
    if (arg.startsWith(prefix)) {
      return arg.slice(prefix.length);
    }
  }
  return null;
}

function runChecked(cmd, args, cwd, extraEnv = {}) {
  let exec = cmd;
  let execArgs = args;
  if (cmd === "node") {
    exec = process.execPath;
  } else if (process.platform === "win32" && cmd === "npm") {
    const npmExec = process.env.npm_execpath;
    if (npmExec && /\.(c|m)?js$/i.test(npmExec) && fs.existsSync(npmExec)) {
      exec = process.execPath;
      execArgs = [npmExec, ...args];
    } else {
      exec = process.env.ComSpec || "cmd.exe";
      execArgs = ["/d", "/s", "/c", "npm", ...args];
    }
  }
  const res = spawnSync(exec, execArgs, {
    cwd,
    env: { ...process.env, ...extraEnv },
    stdio: "inherit",
  });
  if (res.error) {
    throw new Error(`Failed to launch ${cmd}: ${res.error.message}`);
  }
  if ((res.status ?? 1) !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}`);
  }
}

function locateGozdExe() {
  const cliGozd = parseArgValue("--gozd");
  const envGozd = process.env.ATP_GOZD_EXE;
  const localAppData = process.env.LOCALAPPDATA || "";
  const programFiles = process.env.ProgramFiles || "";
  const candidates = [
    cliGozd,
    envGozd,
    localAppData
      ? path.join(localAppData, "AnythingToPrompt", "bin", "runtime", "gozd.exe")
      : null,
    localAppData
      ? path.join(localAppData, "AnythingToPrompt", "bin", "gozd.exe")
      : null,
    programFiles ? path.join(programFiles, "goz", "gozd.exe") : null,
  ].filter(Boolean);

  for (const cand of candidates) {
    if (fs.existsSync(cand) && fs.statSync(cand).isFile()) {
      return path.resolve(cand);
    }
  }
  throw new Error(
    `gozd.exe not found in any expected path (${candidates.join("; ")}). Pass --gozd <path> or set ATP_GOZD_EXE.`,
  );
}

function verifyLockedAsset(assetName, filePath, actualSha256, actualSize) {
  if (process.argv.includes("--allow-unverified-gozd")) {
    console.warn(`[build:release] WARN: bypassing lockfile check for ${assetName} (--allow-unverified-gozd)`);
    return;
  }
  if (!fs.existsSync(lockfilePath)) {
    throw new Error(`Missing runtime asset lockfile: ${lockfilePath}`);
  }
  const lock = JSON.parse(fs.readFileSync(lockfilePath, "utf8"));
  const expected = lock?.assets?.[assetName];
  if (!expected || typeof expected.sha256 !== "string" || typeof expected.size !== "number") {
    throw new Error(`Lockfile entry missing for ${assetName} in ${lockfilePath}`);
  }
  if (actualSize !== expected.size || actualSha256.toLowerCase() !== expected.sha256.toLowerCase()) {
    throw new Error(
      `${assetName} verification failed for ${filePath}:\n` +
        `  expected: size=${expected.size} sha256=${expected.sha256}\n` +
        `  actual:   size=${actualSize} sha256=${actualSha256}\n` +
        "Pass --allow-unverified-gozd only if intentionally upgrading gozd.exe and update scripts/runtime-assets.lock.json.",
    );
  }
}

function stageGzAsset(srcPath, baseName, { verifyLock = false } = {}) {
  const raw = fs.readFileSync(srcPath);
  const actualSize = fs.statSync(srcPath).size;
  const sha256 = crypto.createHash("sha256").update(raw).digest("hex");
  if (verifyLock) {
    verifyLockedAsset(baseName, srcPath, sha256, actualSize);
  }
  const gz = zlib.gzipSync(raw, { level: 9 });
  fs.writeFileSync(path.join(stageDir, `${baseName}.gz`), gz);
  fs.writeFileSync(path.join(stageDir, `${baseName}.sha256`), sha256, "utf8");
  return { rawLen: raw.length, gzLen: gz.length, sha256 };
}

function main() {
  console.log("[build:release] 1/5 Building embedded UI bundle...");
  runChecked("npm", ["run", "build"], rootDir);

  console.log("[build:release] 2/5 Building atp-codex-bridge.exe...");
  runChecked(
    "cargo",
    ["build", "--release", "--bin", "atp-codex-bridge"],
    desktopSrcTauri,
    { ATP_EMBED_RUNTIME_DIR: "" },
  );
  const bridgeSrc = path.join(releaseDir, "atp-codex-bridge.exe");
  if (!fs.existsSync(bridgeSrc)) {
    throw new Error(`Expected built binary missing: ${bridgeSrc}`);
  }

  console.log("[build:release] 3/5 Locating & verifying gozd.exe...");
  const gozdSrc = locateGozdExe();
  console.log(`[build:release] Using gozd.exe: ${gozdSrc}`);

  console.log("[build:release] 4/5 Staging gzipped runtime helpers...");
  fs.rmSync(stageDir, { recursive: true, force: true });
  fs.mkdirSync(stageDir, { recursive: true });
  const bridgeMeta = stageGzAsset(bridgeSrc, "atp-codex-bridge.exe");
  const gozdMeta = stageGzAsset(gozdSrc, "gozd.exe", { verifyLock: true });
  console.log(
    `[build:release]   atp-codex-bridge.exe: ${bridgeMeta.rawLen} -> ${bridgeMeta.gzLen} bytes (gz)`,
  );
  console.log(
    `[build:release]   gozd.exe:             ${gozdMeta.rawLen} -> ${gozdMeta.gzLen} bytes (gz, sha256=${gozdMeta.sha256})`,
  );

  console.log("[build:release] 5/5 Building self-contained anything-to-prompt.exe...");
  runChecked(
    "cargo",
    ["build", "--release", "--bin", "anything-to-prompt"],
    desktopSrcTauri,
    { ATP_EMBED_RUNTIME_DIR: stageDir },
  );

  const finalExe = path.join(releaseDir, "anything-to-prompt.exe");
  const finalBuf = fs.readFileSync(finalExe);
  const finalSha256 = crypto.createHash("sha256").update(finalBuf).digest("hex").toUpperCase();
  console.log("[build:release] DONE:");
  console.log(`  path:   ${finalExe}`);
  console.log(`  size:   ${finalBuf.length} bytes`);
  console.log(`  sha256: ${finalSha256}`);
}

main();
