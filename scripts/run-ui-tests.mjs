#!/usr/bin/env node
/**
 * Auto-discovers and runs all frontend unit tests under `apps/desktop/ui/src/**`
 * using the pinned local `tsx` devDependency (zero `npx` network lookups).
 */
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const uiSrcDir = path.join(rootDir, "apps", "desktop", "ui", "src");
const tsxCli = path.join(rootDir, "apps", "desktop", "ui", "node_modules", "tsx", "dist", "cli.mjs");

function discoverTests(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...discoverTests(full));
    } else if (/\.test\.(ts|tsx)$/.test(entry.name)) {
      out.push(path.relative(rootDir, full).replace(/\\/g, "/"));
    }
  }
  return out;
}

if (!fs.existsSync(tsxCli)) {
  console.error(
    `[run-ui-tests] FAIL: local tsx binary not found at ${path.relative(rootDir, tsxCli)}. Run \`npm run postinstall\` first.`,
  );
  process.exit(1);
}

const extraArgs = process.argv.slice(2);
const hasExplicitFiles = extraArgs.some(
  (arg) =>
    !arg.startsWith("-") &&
    (/\.test\.(ts|tsx|mjs|js)$/.test(arg) || fs.existsSync(path.resolve(rootDir, arg))),
);
const testFiles = hasExplicitFiles ? [] : discoverTests(uiSrcDir).sort();

if (!hasExplicitFiles && testFiles.length === 0) {
  console.error("[run-ui-tests] FAIL: no `*.test.ts` / `*.test.tsx` files found under apps/desktop/ui/src/");
  process.exit(1);
}

const res = spawnSync(process.execPath, [tsxCli, "--test", ...extraArgs, ...testFiles], {
  cwd: rootDir,
  stdio: "inherit",
});

if (res.error) {
  console.error(`[run-ui-tests] failed to execute tsx: ${res.error.message}`);
  process.exit(1);
}

process.exit(res.status ?? 1);
