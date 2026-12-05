#!/usr/bin/env node
/**
 * Offline-first UI junction linker and single-file bundle builder for the ATP Setup Wizard.
 * Reuses `apps/desktop/ui/node_modules` via a directory junction (no network requests),
 * bundles `apps/setup-wizard/ui` into `apps/setup-wizard/src/index.html`, and removes `ui/dist`.
 */
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const desktopNodeModules = path.join(rootDir, "apps", "desktop", "ui", "node_modules");
const wizardUiDir = path.join(rootDir, "apps", "setup-wizard", "ui");
const wizardNodeModules = path.join(wizardUiDir, "node_modules");
const distDir = path.join(wizardUiDir, "dist");
const distHtml = path.join(distDir, "index.html");
const targetHtml = path.join(rootDir, "apps", "setup-wizard", "src", "index.html");

const viteBin = path.join(wizardNodeModules, "vite", "bin", "vite.js");
const tscBin = path.join(wizardNodeModules, "typescript", "bin", "tsc");
const tsxBin = path.join(wizardNodeModules, "tsx", "dist", "cli.mjs");

function safeLstat(targetPath) {
  try {
    return fs.lstatSync(targetPath);
  } catch {
    return null;
  }
}

function ensureDepsJunction() {
  if (!fs.existsSync(desktopNodeModules)) {
    console.error(
      `[build-setup-wizard-ui] FAIL: shared dependencies not found at ${path.relative(rootDir, desktopNodeModules)}.`,
    );
    process.exit(1);
  }

  fs.mkdirSync(wizardUiDir, { recursive: true });

  const stat = safeLstat(wizardNodeModules);
  if (stat) {
    if (stat.isSymbolicLink()) {
      let validTarget = false;
      try {
        validTarget =
          fs.realpathSync(wizardNodeModules).toLowerCase() ===
          fs.realpathSync(desktopNodeModules).toLowerCase();
      } catch {
        validTarget = false;
      }
      if (!validTarget) {
        fs.rmSync(wizardNodeModules, { recursive: true, force: true });
      }
    }
  }

  if (!safeLstat(wizardNodeModules)) {
    const linkType = process.platform === "win32" ? "junction" : "dir";
    fs.symlinkSync(desktopNodeModules, wizardNodeModules, linkType);
    console.log(
      `[build-setup-wizard-ui] Linked ${path.relative(rootDir, wizardNodeModules)} -> ${path.relative(rootDir, desktopNodeModules)}`,
    );
  }

  if (!fs.existsSync(viteBin) || !fs.existsSync(tscBin) || !fs.existsSync(tsxBin)) {
    console.error(
      "[build-setup-wizard-ui] FAIL: required toolchain (vite / typescript / tsx) missing in shared node_modules.",
    );
    process.exit(1);
  }
}

function runNode(scriptPath, args, options = {}) {
  const res = spawnSync(process.execPath, [scriptPath, ...args], {
    stdio: "inherit",
    ...options,
  });
  if (res.error) {
    console.error(`[build-setup-wizard-ui] failed to launch ${scriptPath}: ${res.error.message}`);
    process.exit(1);
  }
  if ((res.status ?? 1) !== 0) {
    process.exit(res.status ?? 1);
  }
}

function runViteSingle(extraArgs = []) {
  ensureDepsJunction();
  runNode(viteBin, ["build", ...extraArgs], {
    cwd: wizardUiDir,
    env: { ...process.env, SINGLE_FILE: "1" },
  });
}

const [rawCmd, ...extraArgs] = process.argv.slice(2);
const cmd = rawCmd || "build";

switch (cmd) {
  case "ensure-deps":
    ensureDepsJunction();
    break;
  case "dev":
    ensureDepsJunction();
    runNode(viteBin, ["--host", "0.0.0.0", "--port", "3010", ...extraArgs], {
      cwd: wizardUiDir,
    });
    break;
  case "build-single":
    runViteSingle(extraArgs);
    break;
  case "build":
    try {
      runViteSingle(extraArgs);
      if (!fs.existsSync(distHtml)) {
        console.error(`[build-setup-wizard-ui] FAIL: expected bundle output missing at ${distHtml}`);
        process.exit(1);
      }
      const rawHtml = fs.readFileSync(distHtml, "utf8").replace(/^\uFEFF/, "");
      fs.mkdirSync(path.dirname(targetHtml), { recursive: true });
      fs.writeFileSync(targetHtml, rawHtml, { encoding: "utf8" });
    } finally {
      fs.rmSync(distDir, { recursive: true, force: true });
    }
    console.log(`[build-setup-wizard-ui] Updated ${path.relative(rootDir, targetHtml)}`);
    break;
  default:
    console.error(
      `[build-setup-wizard-ui] Unknown command "${cmd}". Expected: ensure-deps | dev | build-single | build`,
    );
    process.exit(1);
}
