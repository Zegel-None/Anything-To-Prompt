#!/usr/bin/env node
/**
 * Guards against committing a stale or mismatched `apps/desktop/src/bar-ui.html`.
 *
 * Checks:
 *  1. `apps/desktop/src/bar-ui.html` exists and is non-empty.
 *  2. Every critical UI feature marker present in `apps/desktop/ui/src/` also exists
 *     in the compiled `apps/desktop/src/bar-ui.html` bundle.
 *  3. Unless `--skip-mtime` is passed, warns/fails if any UI source file is newer than `bar-ui.html`.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const uiDir = path.join(rootDir, "apps", "desktop", "ui");
const uiSrcDir = path.join(uiDir, "src");
const bundlePath = path.join(rootDir, "apps", "desktop", "src", "bar-ui.html");
const skipMtime = process.argv.includes("--skip-mtime");

const BUNDLE_SIZE_WARN_BYTES = 2 * 1024 * 1024;
const EXTRA_MTIME_INPUTS = [
  path.join(uiDir, "index.html"),
  path.join(uiDir, "vite.config.ts"),
  path.join(uiDir, "package.json"),
];

const REQUIRED_MARKERS = [
  // Three-section compact pill handle (REQUIREMENTS Req B + 085613b)
  "handle-toggle-orientation",
  "handle-drag-zone",
  "handle-reset-center",
  // Two-tier pick capsule presentation + interactive hover card (REQUIREMENTS Req A)
  "data-capsule-badge",
  "data-capsule-detail",
  "pick-capsule-hover-detail",
  // Transparent desktop window Liquid Glass backdrop refraction layer (BUG_REPORT skin_render_gap)
  "data-atp-desktop-backdrop",
  "liquid-refract-backdrop",
  // Plan-A real-time backdrop binary stream contract (ADR-014)
  "atpbackdrop",
  "__ATP_BACKDROP_PING__",
  // Session archive/delete UI contract (ADR-011)
  "session-dispose-btn",
  // Self-pick guard toggle & Codex read-only UI boundaries
  "allow-self-pick-toggle",
  "codex-workspace-readonly-hint",
  "codex-session-readonly-notice",
];

function collectFiles(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectFiles(full));
    } else if (/\.(ts|tsx|css)$/.test(entry.name) && !/\.test\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

if (!fs.existsSync(bundlePath)) {
  console.error(`[verify-ui-bundle] FAIL: missing ${path.relative(rootDir, bundlePath)}`);
  process.exit(1);
}

const bundleStat = fs.statSync(bundlePath);
const bundleText = fs.readFileSync(bundlePath, "utf8");
if (bundleText.length < 50_000) {
  console.error(`[verify-ui-bundle] FAIL: bundle suspiciously small (${bundleText.length} bytes)`);
  process.exit(1);
}

const srcFiles = collectFiles(uiSrcDir);
const combinedSrc = srcFiles.map((f) => fs.readFileSync(f, "utf8")).join("\n");

const failures = [];

for (const marker of REQUIRED_MARKERS) {
  const inSrc = combinedSrc.includes(marker);
  const inBundle = bundleText.includes(marker);
  if (!inSrc) {
    failures.push(`marker "${marker}" missing from apps/desktop/ui/src/`);
  }
  if (!inBundle) {
    failures.push(`marker "${marker}" missing from apps/desktop/src/bar-ui.html (bundle is stale — run \`npm run build\`)`);
  }
}

if (!skipMtime) {
  const mtimeInputs = [
    ...srcFiles,
    ...EXTRA_MTIME_INPUTS.filter((fp) => fs.existsSync(fp)),
  ];
  let newestSrc = null;
  for (const f of mtimeInputs) {
    const st = fs.statSync(f);
    if (!newestSrc || st.mtimeMs > newestSrc.mtimeMs) {
      newestSrc = { file: f, mtimeMs: st.mtimeMs };
    }
  }
  // Allow 1.5s filesystem timestamp granularity tolerance
  if (newestSrc && newestSrc.mtimeMs > bundleStat.mtimeMs + 1500) {
    failures.push(
      `source/config file ${path.relative(rootDir, newestSrc.file)} is newer than apps/desktop/src/bar-ui.html — run \`npm run build\``,
    );
  }
}

if (failures.length > 0) {
  console.error("[verify-ui-bundle] FAIL:");
  for (const f of failures) {
    console.error(`  - ${f}`);
  }
  process.exit(1);
}

if (bundleStat.size > BUNDLE_SIZE_WARN_BYTES) {
  console.warn(
    `[verify-ui-bundle] WARN: bundle size ${bundleStat.size} bytes exceeds budget (${BUNDLE_SIZE_WARN_BYTES} bytes)`,
  );
}

console.log(
  `[verify-ui-bundle] PASS (${REQUIRED_MARKERS.length} markers verified, bundle=${bundleStat.size} bytes, budget=${BUNDLE_SIZE_WARN_BYTES} bytes)`,
);
