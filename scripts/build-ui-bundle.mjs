#!/usr/bin/env node
/**
 * Cross-platform UI dependency/dev/single-file bundle runner for Anything-to-Prompt.
 * Replaces POSIX shell syntax (`[ -x ]`, `SINGLE_FILE=1`, `cp`, `rm -rf`) so
 * `npm run build` / `dev` / `postinstall` work natively under Windows `cmd.exe`,
 * PowerShell, and POSIX shells.
 */
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const uiDir = path.join(rootDir, "apps", "desktop", "ui");
const distDir = path.join(uiDir, "dist");
const distHtml = path.join(distDir, "index.html");
const targetHtml = path.join(rootDir, "apps", "desktop", "src", "bar-ui.html");

const viteBin = path.join(uiDir, "node_modules", "vite", "bin", "vite.js");
const tscBin = path.join(uiDir, "node_modules", "typescript", "bin", "tsc");
const tsxBin = path.join(uiDir, "node_modules", "tsx", "dist", "cli.mjs");

function runNode(scriptPath, args, options = {}) {
  const res = spawnSync(process.execPath, [scriptPath, ...args], {
    stdio: "inherit",
    ...options,
  });
  if (res.error) {
    console.error(`[build-ui-bundle] failed to launch ${scriptPath}: ${res.error.message}`);
    process.exit(1);
  }
  if ((res.status ?? 1) !== 0) {
    process.exit(res.status ?? 1);
  }
}

function runNpmInstallInUi() {
  const args = ["install", "--no-audit", "--no-fund"];
  const npmExec = process.env.npm_execpath;
  if (npmExec && /\.(c|m)?js$/i.test(npmExec) && fs.existsSync(npmExec)) {
    runNode(npmExec, args, { cwd: uiDir });
    return;
  }
  const res =
    process.platform === "win32"
      ? spawnSync(process.env.ComSpec || "cmd.exe", ["/d", "/s", "/c", "npm", ...args], {
          cwd: uiDir,
          stdio: "inherit",
        })
      : spawnSync("npm", args, { cwd: uiDir, stdio: "inherit" });
  if (res.error) {
    console.error(`[build-ui-bundle] failed to run npm install: ${res.error.message}`);
    process.exit(1);
  }
  if ((res.status ?? 1) !== 0) {
    process.exit(res.status ?? 1);
  }
}

function ensureDeps() {
  if (!fs.existsSync(viteBin) || !fs.existsSync(tscBin) || !fs.existsSync(tsxBin)) {
    console.log("[build-ui-bundle] Installing apps/desktop/ui dependencies...");
    runNpmInstallInUi();
  }
}

function runViteSingle(extraArgs = []) {
  ensureDeps();
  runNode(viteBin, ["build", ...extraArgs], {
    cwd: uiDir,
    env: { ...process.env, SINGLE_FILE: "1" },
  });
}

const [rawCmd, ...extraArgs] = process.argv.slice(2);
const cmd = rawCmd || "build";

switch (cmd) {
  case "ensure-deps":
    ensureDeps();
    break;
  case "dev":
    ensureDeps();
    runNode(viteBin, ["--host", "127.0.0.1", "--port", "3000", ...extraArgs], {
      cwd: uiDir,
    });
    break;
  case "build-single":
    runViteSingle(extraArgs);
    break;
  case "build": {
    runViteSingle(extraArgs);
    if (!fs.existsSync(distHtml)) {
      console.error(`[build-ui-bundle] FAIL: expected bundle output missing at ${distHtml}`);
      process.exit(1);
    }
    fs.mkdirSync(path.dirname(targetHtml), { recursive: true });
    const tmpTarget = `${targetHtml}.tmp.${process.pid}`;
    fs.copyFileSync(distHtml, tmpTarget);
    fs.renameSync(tmpTarget, targetHtml);
    fs.rmSync(distDir, { recursive: true, force: true });
    console.log(`[build-ui-bundle] Updated ${path.relative(rootDir, targetHtml)}`);
    break;
  }
  default:
    console.error(`[build-ui-bundle] unknown command: ${cmd}`);
    process.exit(1);
}
