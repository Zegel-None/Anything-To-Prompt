#!/usr/bin/env node
/**
 * Anything-to-Prompt Mandatory Completion Gate (`npm run gate`)
 *
 * Verifies every release/fix precondition before claiming a task finished:
 *   G1: Living docs integrity (CODEBASE_INDEX.md, FIX_HISTORY.md, ADR.md) + zero dead repo links
 *   G2: UI single-file bundle consistency (`scripts/verify-ui-bundle.mjs` + bar-ui.html updated with UI/config/build changes)
 *   G3: Mandatory living-doc updates matching the active git changeset (or `--base <ref>` / `--base=<ref>`)
 *   G4: Clean workspace (no stale `apps/desktop/ui/dist`, `.old.`, `.bak`, `.tmp`, or `__pycache__`)
 *   G5: Full TypeScript check, frontend unit tests, Rust `cargo test --locked --lib --bins`, and script syntax checks (JS/MJS + PS 5.1 AST)
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const argv = process.argv.slice(2);
const skipTests = argv.includes("--skip-tests");
const requireAdr = argv.includes("--require-adr");

function parseBaseRef(args) {
  for (let i = 0; i < args.length; i += 1) {
    const a = args[i];
    if (a === "--base" && i + 1 < args.length) {
      return args[i + 1];
    }
    if (a.startsWith("--base=")) {
      return a.slice("--base=".length);
    }
  }
  return null;
}

const baseRef = parseBaseRef(argv);
const isWin = process.platform === "win32";
const results = [];

function record(id, name, ok, details = []) {
  results.push({ id, name, ok, details });
  const tag = ok ? "PASS" : "FAIL";
  console.log(`[gate][${id}] ${tag}: ${name}`);
  for (const d of details) {
    console.log(`  - ${d}`);
  }
}

function runCmd(cmd, args, cwd = rootDir, timeoutMs = 120_000) {
  let exec = cmd;
  let execArgs = args;
  if (cmd === "node") {
    exec = process.execPath;
  } else if (cmd === "git") {
    execArgs = ["-c", "core.quotepath=false", ...args];
  } else if (isWin && cmd === "npm") {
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
    encoding: "utf8",
    timeout: timeoutMs,
    stdio: ["ignore", "pipe", "pipe"],
  });
  return {
    ok: !res.error && res.status === 0,
    status: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.error ? `${res.error.message}\n${res.stderr ?? ""}` : (res.stderr ?? ""),
  };
}

function normalizeRel(p) {
  return p.replace(/\\/g, "/").replace(/^"+|"+$/g, "").trim();
}

function collectChanges() {
  const entries = [];
  if (baseRef) {
    const diff = runCmd("git", ["diff", "--name-status", `${baseRef}..HEAD`]);
    if (!diff.ok) {
      return { error: `git diff ${baseRef}..HEAD failed: ${diff.stderr || diff.stdout}`, entries };
    }
    for (const rawLine of diff.stdout.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line) continue;
      const parts = line.split(/\t+/);
      const status = parts[0] ?? "M";
      const filePath = normalizeRel(parts[parts.length - 1] ?? "");
      if (filePath) entries.push({ status, path: filePath });
    }
    return { error: null, entries };
  }

  const st = runCmd("git", ["status", "--porcelain=v1", "-uall"]);
  if (!st.ok) {
    return { error: `git status failed: ${st.stderr || st.stdout}`, entries };
  }
  for (const rawLine of st.stdout.split(/\r?\n/)) {
    if (!rawLine.trim()) continue;
    const status = rawLine.slice(0, 2).trim() || "M";
    let rest = rawLine.slice(3).trim();
    const arrow = rest.indexOf(" -> ");
    if (arrow !== -1) {
      rest = rest.slice(arrow + 4);
    }
    const filePath = normalizeRel(rest);
    if (filePath) entries.push({ status, path: filePath });
  }
  return { error: null, entries };
}

/* ==================== G1: Living Docs & Dead-Link Guard ==================== */
{
  const errs = [];
  const indexPath = path.join(rootDir, "docs", "CODEBASE_INDEX.md");
  const historyPath = path.join(rootDir, "docs", "FIX_HISTORY.md");
  const adrPath = path.join(rootDir, "docs", "ADR.md");
  const matrixPath = path.join(rootDir, "docs", "HARNESS_SYNC_MATRIX.md");

  for (const [label, fp] of [
    ["docs/CODEBASE_INDEX.md", indexPath],
    ["docs/FIX_HISTORY.md", historyPath],
    ["docs/ADR.md", adrPath],
    ["docs/HARNESS_SYNC_MATRIX.md", matrixPath],
  ]) {
    if (!fs.existsSync(fp) || fs.readFileSync(fp, "utf8").trim().length < 80) {
      errs.push(`missing or empty ${label}`);
    }
  }

  if (fs.existsSync(matrixPath)) {
    const matrixText = fs.readFileSync(matrixPath, "utf8");
    for (const hName of ["DSH", "Antigravity", "Codex", "Claude Code"]) {
      if (!matrixText.includes(hName)) {
        errs.push(`docs/HARNESS_SYNC_MATRIX.md missing harness section "${hName}"`);
      }
    }
  }

  if (fs.existsSync(historyPath)) {
    const historyText = fs.readFileSync(historyPath, "utf8");
    const requiredHeadings = ["### 症状", "### 根因", "### 改动位置", "### 回滚方法"];
    for (const heading of requiredHeadings) {
      if (!historyText.includes(heading)) {
        errs.push(`docs/FIX_HISTORY.md missing section marker "${heading}"`);
      }
    }
    const entryMatches = [...historyText.matchAll(/^##\s+.+$/gm)];
    if (entryMatches.length === 0) {
      errs.push("docs/FIX_HISTORY.md has no `## <version>` entry headings");
    } else {
      const topStart = entryMatches[0].index ?? 0;
      const topEnd = entryMatches.length > 1 ? (entryMatches[1].index ?? historyText.length) : historyText.length;
      const topEntry = historyText.slice(topStart, topEnd);
      for (const heading of requiredHeadings) {
        if (!topEntry.includes(heading)) {
          errs.push(`docs/FIX_HISTORY.md top entry missing required Chinese section "${heading}"`);
        }
      }
    }
  }

  if (fs.existsSync(adrPath)) {
    const adrText = fs.readFileSync(adrPath, "utf8");
    const adrMatches = [...adrText.matchAll(/^## ADR-(\d{3})\s+·\s+.+$/gm)];
    if (adrMatches.length === 0) {
      errs.push("docs/ADR.md has no `## ADR-NNN · <title>` sections");
    } else {
      adrMatches.forEach((m, i) => {
        const num = Number.parseInt(m[1], 10);
        if (num !== i + 1) {
          errs.push(`docs/ADR.md numbering gap at ADR-${m[1]} (expected ${String(i + 1).padStart(3, "0")})`);
        }
      });
      const sections = adrText.split(/^## ADR-\d{3}\s+·/m).slice(1);
      sections.forEach((sec, i) => {
        const tag = `ADR-${String(i + 1).padStart(3, "0")}`;
        for (const field of ["状态", "背景", "决策", "后果"]) {
          if (!sec.includes(field)) {
            errs.push(`docs/ADR.md ${tag} missing "${field}" bullet`);
          }
        }
      });
    }
  }

  if (fs.existsSync(indexPath)) {
    const indexText = fs.readFileSync(indexPath, "utf8");
    const backtickSpans = [...indexText.matchAll(/`([^`\r\n]+)`/g)].map((m) => m[1].trim());
    const prefixes = [
      "apps/",
      "scripts/",
      "docs/",
      "packages/",
    ];
    const checked = new Set();
    for (const span of backtickSpans) {
      if (!prefixes.some((p) => span.startsWith(p))) continue;
      if (/[*{<>]|\s|:|\.\.\./.test(span)) continue;
      const cleaned = span.replace(/\/$/, "");
      if (checked.has(cleaned)) continue;
      checked.add(cleaned);
      if (!fs.existsSync(path.join(rootDir, cleaned))) {
        errs.push(`dead repo path in docs/CODEBASE_INDEX.md: \`${span}\``);
      }
    }
  }

  record("G1", "Living docs integrity (CODEBASE_INDEX / FIX_HISTORY / ADR) & zero dead links", errs.length === 0, errs);
}

/* ==================== G2 & G3: Changeset-Based Enforcement ==================== */
const { error: gitErr, entries: changes } = collectChanges();
const changedPaths = new Set(changes.map((c) => c.path));

{
  const errs = [];
  const bundleRes = runCmd("node", ["scripts/verify-ui-bundle.mjs"]);
  if (!bundleRes.ok) {
    errs.push((bundleRes.stderr || bundleRes.stdout).trim() || "verify-ui-bundle.mjs failed");
  }

  const UI_BUNDLE_TRIGGERS = new Set([
    "apps/desktop/ui/index.html",
    "apps/desktop/ui/vite.config.ts",
    "apps/desktop/ui/package.json",
    "scripts/build-ui-bundle.mjs",
  ]);

  const nonTestUiChanges = changes.filter(
    (c) =>
      (c.path.startsWith("apps/desktop/ui/src/") && !/\.test\.(ts|tsx)$/.test(c.path)) ||
      UI_BUNDLE_TRIGGERS.has(c.path),
  );
  if (nonTestUiChanges.length > 0 && !changedPaths.has("apps/desktop/src/bar-ui.html")) {
    errs.push(
      `UI/config/build input changed (${nonTestUiChanges[0].path}) without updating apps/desktop/src/bar-ui.html — run \`npm run build\``,
    );
  }
  record("G2", "UI single-file bundle (`bar-ui.html`) verification", errs.length === 0, errs);
}

{
  const errs = [];
  if (gitErr) {
    errs.push(gitErr);
  } else if (changes.length === 0) {
    record("G3", "Living docs match git changeset (clean tree: 0 changes)", true);
  } else {
    const codeChanged = changes.some(
      (c) =>
        (c.path.startsWith("apps/desktop/ui/src/") && !/\.test\.(ts|tsx)$/.test(c.path)) ||
        c.path.startsWith("apps/desktop/src-tauri/src/") ||
        c.path === "apps/desktop/src-tauri/Cargo.toml" ||
        c.path === "apps/desktop/src-tauri/build.rs" ||
        c.path.startsWith("apps/desktop/src-tauri/capabilities/") ||
        c.path.startsWith("scripts/") ||
        c.path.startsWith("packages/"),
    );

    const structuralChanged = changes.some((c) => {
      const isAddDelRename = /^(A|D|R|\?\?)/.test(c.status);
      if (
        isAddDelRename &&
        (c.path.startsWith("apps/desktop/ui/src/") ||
          c.path.startsWith("apps/desktop/src-tauri/src/") ||
          c.path.startsWith("scripts/") ||
          c.path.startsWith("packages/") ||
          c.path.startsWith("docs/"))
      ) {
        return true;
      }
      return (
        c.path === "apps/desktop/src-tauri/src/lib.rs" ||
        c.path === "apps/desktop/src-tauri/src/config.rs" ||
        c.path === "apps/desktop/src-tauri/build.rs" ||
        c.path.startsWith("apps/desktop/src-tauri/capabilities/") ||
        c.path === "apps/desktop/ui/src/tauriBridge.ts" ||
        c.path === "apps/desktop/ui/tsconfig.json" ||
        c.path === "apps/desktop/ui/tsconfig.test.json" ||
        c.path === "package.json"
      );
    });

    if (codeChanged && !changedPaths.has("docs/FIX_HISTORY.md")) {
      errs.push("Code changes detected, but `docs/FIX_HISTORY.md` was not updated with a rollback entry.");
    }
    if (structuralChanged && !changedPaths.has("docs/CODEBASE_INDEX.md")) {
      errs.push("Structural/boundary/script changes detected, but `docs/CODEBASE_INDEX.md` was not updated.");
    }
    if ((structuralChanged || requireAdr) && !changedPaths.has("docs/ADR.md")) {
      errs.push("Structural/architectural changes (or `--require-adr`) detected, but `docs/ADR.md` was not updated.");
    }
    record(
      "G3",
      `Living docs match changeset (${changes.length} changed files)`,
      errs.length === 0,
      errs,
    );
  }
}

/* ==================== G4: Clean Workspace ==================== */
{
  const errs = [];
  const distDir = path.join(rootDir, "apps", "desktop", "ui", "dist");
  if (fs.existsSync(distDir)) {
    errs.push("Temporary `apps/desktop/ui/dist/` directory still exists (run `npm run build` or remove it).");
  }
  const leftovers = changes.filter((c) => /(\.old\.|\.bak|\.tmp|__pycache__)/i.test(c.path));
  for (const item of leftovers) {
    errs.push(`Temporary/backup file in git tree: ${item.path}`);
  }
  record("G4", "Workspace free of dist / backup / temporary / __pycache__ artifacts", errs.length === 0, errs);
}

/* ==================== G5: Verification Suites ==================== */
if (skipTests) {
  console.warn("[gate][G5] SKIPPED via `--skip-tests` — NOT valid for final task completion!");
} else {
  const tscMainRes = runCmd("node", [
    "apps/desktop/ui/node_modules/typescript/bin/tsc",
    "-p",
    "apps/desktop/ui/tsconfig.json",
    "--noEmit",
  ]);
  const tscTestRes = runCmd("node", [
    "apps/desktop/ui/node_modules/typescript/bin/tsc",
    "-p",
    "apps/desktop/ui/tsconfig.test.json",
    "--noEmit",
  ]);
  const tscErrors = [];
  if (!tscMainRes.ok) {
    tscErrors.push(`tsconfig.json: ${(tscMainRes.stderr || tscMainRes.stdout).trim().slice(0, 600)}`);
  }
  if (!tscTestRes.ok) {
    tscErrors.push(`tsconfig.test.json: ${(tscTestRes.stderr || tscTestRes.stdout).trim().slice(0, 600)}`);
  }
  record(
    "G5a",
    "TypeScript type check (`tsconfig.json` + `tsconfig.test.json`)",
    tscMainRes.ok && tscTestRes.ok,
    tscErrors,
  );

  const uiTestRes = runCmd("npm", ["run", "test"]);
  record(
    "G5b",
    "Frontend unit tests (`npm run test`)",
    uiTestRes.ok,
    uiTestRes.ok ? [] : [(uiTestRes.stderr || uiTestRes.stdout).trim().slice(0, 800)],
  );

  const cargoRes = runCmd(
    "cargo",
    [
      "test",
      "--locked",
      "--manifest-path",
      "apps/desktop/src-tauri/Cargo.toml",
      "--lib",
      "--bins",
      "--",
      "--test-threads=1",
    ],
    rootDir,
    180_000,
  );
  const summaryLines = (cargoRes.stdout + "\n" + cargoRes.stderr)
    .split(/\r?\n/)
    .filter((l) => l.includes("test result:"));
  const cargoFailDetails = [];
  if (!cargoRes.ok) {
    const failBlock = cargoRes.stdout.includes("failures:")
      ? cargoRes.stdout.slice(cargoRes.stdout.indexOf("failures:")).trim()
      : cargoRes.stdout.trim();
    const combined = [failBlock, cargoRes.stderr.trim()].filter(Boolean).join("\n");
    cargoFailDetails.push(combined.slice(-1000));
  }
  record(
    "G5c",
    `Rust backend unit tests (${summaryLines.length > 0 ? summaryLines.map((s) => s.trim()).join(" | ") : "cargo test --locked --lib --bins"})`,
    cargoRes.ok,
    cargoFailDetails,
  );

  // G5d: JS/MJS syntax check + Windows PowerShell 5.1 AST parse check for scripts/*.ps1
  const syntaxErrors = [];
  const scriptsDir = path.join(rootDir, "scripts");
  const jsFiles = [
    "packages/anything-to-prompt/lib/index.js",
    "packages/anything-to-prompt/lib/client.js",
    ...fs
      .readdirSync(scriptsDir)
      .filter((n) => n.endsWith(".mjs"))
      .sort()
      .map((n) => `scripts/${n}`),
  ];
  for (const rel of jsFiles) {
    const full = path.join(rootDir, rel);
    if (!fs.existsSync(full)) {
      syntaxErrors.push(`missing JS/MJS script: ${rel}`);
      continue;
    }
    const chk = runCmd("node", ["--check", rel]);
    if (!chk.ok) {
      syntaxErrors.push(`node --check ${rel}: ${(chk.stderr || chk.stdout).trim().slice(0, 400)}`);
    }
  }

  if (isWin) {
    const tmpPsCheck = path.join(os.tmpdir(), `atp-gate-ps51-${process.pid}.ps1`);
    const psAstCode = [
      "param([string]$Dir)",
      "$files = Get-ChildItem -Path $Dir -Filter '*.ps1' -File",
      "foreach ($f in $files) {",
      "  $tokens = $null; $errors = $null",
      "  $null = [System.Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$tokens, [ref]$errors)",
      "  if ($errors -and $errors.Count -gt 0) {",
      "    Write-Error ($f.Name + ': ' + $errors[0].Message)",
      "    exit 1",
      "  }",
      "}",
      "exit 0",
    ].join("\n");
    try {
      fs.writeFileSync(tmpPsCheck, psAstCode, "utf8");
      const psRes = runCmd("powershell.exe", [
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        tmpPsCheck,
        "-Dir",
        scriptsDir,
      ]);
      if (!psRes.ok) {
        syntaxErrors.push(`PowerShell 5.1 AST check: ${(psRes.stderr || psRes.stdout).trim().slice(0, 500)}`);
      }
    } finally {
      fs.rmSync(tmpPsCheck, { force: true });
    }
  }

  record(
    "G5d",
    "Plugin/script syntax check (node --check on lib/*.js & scripts/*.mjs + PS 5.1 AST on scripts/*.ps1)",
    syntaxErrors.length === 0,
    syntaxErrors,
  );
}

const failed = results.filter((r) => !r.ok);
console.log("");
if (failed.length > 0) {
  console.error(`[completion-gate] FAILED (${failed.length}/${results.length} checks failed).`);
  process.exit(1);
}
console.log(
  `[completion-gate] ALL PASSED (${results.length}/${results.length} checks${skipTests ? ", tests skipped" : ""}).`,
);
