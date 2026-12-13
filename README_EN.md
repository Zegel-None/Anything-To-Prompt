# Anything-to-Prompt

<p align="center">
  <a href="./README.md">简体中文</a> | <b>English</b>
</p>

> **Pick anything on your Windows desktop, straight into your AI prompt.**  
> A Windows 11 full-stage transparent floating workbench with unified local-only Harness controls (DeepSeek Harness / Antigravity / Codex / Claude Code), 5 adaptive skins (including live desktop-refracting Liquid Glass), pure-`Ctrl` Blue/Red dual-pen UIA6 desktop picking, and a low-memory resident architecture.

Built with **Tauri v2 + Rust + React 19** (Win32 / UI Automation / NTFS USN MFT / Medium-Integrity Broker). Press `Ctrl` anywhere on Windows to summon the bar, pick UI controls / text / 3D CAD features / dual screenshots / local files into two-tier capsules, and send directly to your active local AI Harness.

---

## Quick sessions (development branch)

Click the conversation title beside the composer or at the top of the vertical bar. Select a row to switch while keeping your draft and picks. The row's arrow explicitly sends the draft to that destination. Click the brand logo for the full settings panel.

Star conversations across clients, drag the grip to reorder, and use the pencil to give a favorite a local alias. Search by title, alias, workspace, client or Pinyin. With the composer focused, use `Alt + Down` to browse, `Alt + 1…9` to select favorites, or `Alt + 0` to return to the previous conversation. An accepted turn can continue in the background. Resolve pending approvals before switching.

## Key Features (v0.15.0)

### 1. Unified Local-Only Multi-Harness Workbench & 6-Column Sync Matrix
All legacy remote/sandbox connection paths have been removed so every Harness talks cleanly to your **local machine only**. The switcher panel (**7 horizontal columns / 2-level vertical dock**) unifies **Harness, Workspace, Session, Model, Effort, Permission**, plus **Theme**:

| Harness | Local Sync & Live Watch Architecture | 6-Column Capabilities (see [Sync Matrix](./docs/HARNESS_SYNC_MATRIX.md)) |
| :--- | :--- | :--- |
| **DeepSeek Harness (`dsh`)** | `@local/anything-to-prompt` companion + local HTTP RPC / Cookie auth | **All 6 columns `Bidirectional`**: inline session naming with lazy host creation on first send; row-level **Archive** |
| **Antigravity (`agy.exe`)** | Zero-poll `ReadDirectoryChangesW` on `~/.gemini` + Named-Pipe Sidecar + Connect-JSON (`127.0.0.1`) | **Harness / Workspace / Session `Bidirectional`** (incl. zero-step conversations, lazy creation on first send, row **Delete** for empty rows & **Archive** for existing); **Model / Effort / Permission** are `Read-Only` (~220ms Desktop → ATP) on existing sessions and writable under `+ New Session` |
| **Codex (`codex.exe`)** | Zero-poll `ReadDirectoryChangesW` on `~/.codex` + read-only `state_5.sqlite` + `codex app-server` (auto-fallback to `codex queue` on writer lock) | **Harness / Session `Bidirectional`** (row-level **Archive**), **Workspace `Read-Only`**; **Model / Effort / Permission** are `Read-Only` on open desktop threads and write `~/.codex/config.toml` under `+ New Session` |
| **Claude Code (`claude.exe`)** | Native Hooks + read-only `~/.claude/projects/*.jsonl` + atomic `settings.json` sync + `claude -p --resume` streaming | **All 6 columns `Bidirectional`**: direct sync for model/effort/permission; row-level **Delete** of local `.jsonl` or unsent draft |

> Note: Frontend `disposedSessions` isolation (4.5s TTL) prevents watcher race conditions while deletions/archives settle on disk, with automatic rollback if a host call fails.

---

### 2. Five Adaptive Skins, Live Liquid Glass Refraction & Non-Intrusive Docking
- **5 Skins (Light & Dark polarities)**: `Daylight`, `Liquid Glass`, `Linear`, `Terminal`, and `Neumorphism`.
- **Live Desktop-Refracting Liquid Glass (Plan A)**: Uses `DXGI Desktop Duplication` + `ZeroWdaMagnifier` (keeps the bar visible to OBS/remote desktop without self-capture ghosting when `hideFromScreenCapture=false`) / `GDI ROI` fallback, streaming local ROI frames over `atpbackdrop://` into a shared Canvas + SVG `feDisplacementMap` at 45–60 FPS with near-zero idle CPU (falling back to snapshots in preview/cold-start).
- **Full-Stage Transparent Window, `2px` Low-Presence Edge Line & Minimalist Handle**:
  - Supports free floating and **Top / Bottom / Left / Right edge docking** with real per-edge taskbar geometry avoidance, **Horizontal ↔ Vertical** layout switching, and 4-edge resize.
  - **Edge-docked collapsed state renders as an ultra-subtle `2px` hairline** (preserving a generous transparent hit area with gentle hover / unread glow), keeping desktop presence near-invisible; the expanded 3-section pill handle stays hidden at rest and reveals softly only when the cursor enters the narrow top proximity band.
  - **60Hz Hit-Rect Click-Through + `NativeModalGuard`**: Idle areas pass mouse events straight through; opening native `#32770` folder/file dialogs drops topmost state cleanly so system buttons are never covered.

---

### 3. Pure `Ctrl` Loop · Dual-Pen Picking · Two-Tier Capsules
- **Zero-Conflict 8ms Physical `Ctrl` State Machine**:
  - **Double-tap `Ctrl`**: Summon and focus the bar;
  - **Double-tap & hold `Ctrl` (first tap `< 300ms`)**: Enter global Selection Mode (single hold, `Ctrl+C/V/A/Z/X`, and `Ctrl+Click` pass through untouched);
  - **Single-tap `Ctrl` or click outside**: Hide immediately.
- **Self-Pick Guard**: With `allowSelfPick = false` by default, picks ignore ATP's own full-stage window and resolve directly to underlying applications.
- **Left Click / Blue Auto-Box ↔ Freehand Lasso / Diagonal Text Sweep**: Powered by a native **UIA6 2-Phase 1-RPC grounding kernel** (`150ms` hover / `1200ms` tap timeouts, anti-pollution HitMap, 1s background dwell) to pick UIA controls, URLs, WPS/Office selections, or SolidWorks 3D features; drag diagonally for a blue box or curve mid-drag (`160ms`) into a freehand lasso; drag across text for exact `TextPattern::RangeFromPoint` character selection.
- **Right Drag Red Doodle (Dual Capture)**: Suppresses context menus and saves synchronized annotated + clean PNG screenshots.
- **10-Category Two-Tier Capsules**: Compact **`Category #N`** pills (`红线 #1`, `选字 #2`, `控件 #3`, `三维模型 #4`, etc.) expand on hover into full detail cards with **4-coordinate grounding** (`px` / `dip` / `norm1000` / `win_ratio`).
- **CAD & Office Adapters**: Built-in SolidWorks 3D feature tree & ray-picking ([`scripts/install-solidworks-mcp.ps1`](./scripts/install-solidworks-mcp.ps1)) plus MS Office 2016–2026 / WPS hover, text & cell selection ([`scripts/install-office-mcp.ps1`](./scripts/install-office-mcp.ps1)).

---

### 4. Listary-Style Paginated Full-Disk Quick Search & Low-Memory Resident Architecture
- **Listary-Style Full-Disk Quick Search**: Press **`Ctrl+K`** or click the bar's search button to open the instant search panel backed by an on-demand **Everything IPC → Tier-1 high-frequency folders → NTFS USN MFT** engine (zero startup disk scan, `nucleo-matcher` + Chinese Pinyin matching) with **true backend pagination**.
  - **Paging & Filtering**: Switch category tabs (All / Apps / Folders / Files) and page through large result sets smoothly via **mouse wheel** or **`PgDn` / `PgUp`**;
  - **Shortcuts**: Press **`Enter`** to cite as a prompt capsule, **`Ctrl+Enter`** to open at medium integrity, or **`Alt+Enter`** to reveal in Windows Explorer (full space-containing path support).
- **Direct-Launch Self-Cleanup & Shared WebView2 Profile**: Launching `anything-to-prompt.exe` directly cleanly terminates stale instances, brokers, orphan MCP sidecars, and orphan WebView2 data-dir locks; `bar` and `overlay` share a single `strip-{tier}` WebView2 profile to minimize idle memory.

---

## Quick Start

### Option A: Prebuilt Binary (Recommended)
Download **`anything-to-prompt.exe`** for the latest release from [GitHub Releases](https://github.com/Zegel-None/Anything-To-Prompt/releases):
- Self-contained single executable — automatically deploys into `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`, extracts runtime helpers under `runtime\`, and stages a standalone DSH bundle under `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt\` alongside Antigravity / Codex / Claude Code companion setup (or run [`scripts/install-plugins.ps1`](./scripts/install-plugins.ps1); pass `--uninstall` to clean up ATP-owned registrations).
- Double-tap `Ctrl` after the startup cursor breath pulse to open the bar.

### Option B: Build from Source & Run Completion Gate
Requirements: Windows 11 (WebView2), Node.js ≥ 20, Rust / Cargo (`x86_64-pc-windows-msvc`).

```powershell
# 1. Install UI dependencies (no root package-lock.json; cross-platform script installs apps/desktop/ui deps)
npm run postinstall
# 2. Build single-file UI bundle (apps/desktop/src/bar-ui.html; works on cmd.exe & PowerShell)
npm run build
# 3. Run mandatory completion gate (living docs + dead links + dual tsconfig + FE/BE unit tests)
npm run gate
# 4. Build Windows Release binary
cargo build --manifest-path .\apps\desktop\src-tauri\Cargo.toml --release
```

Output binary: `apps/desktop/src-tauri/target/release/anything-to-prompt.exe`.

---

## Configuration (`%APPDATA%\AnythingToPrompt\config.json`)

| Key (`camelCase`) | Default | Description |
| :--- | :--- | :--- |
| `activeHarness` | `"dsh"` | Active local Harness (`dsh` / `antigravity` / `codex` / `claude_code`) |
| `dockEdge` | `"none"` | Docked edge (`none` / `top` / `bottom` / `left` / `right`) |
| `verticalMode` | `false` | Switch between horizontal bar and vertical dock panel |
| `barWidth` / `sideWidth` / `verticalHeight` | `760` / `420` / `540` | Independent horizontal & vertical panel sizes in DIP |
| `doubleTapMs` / `ctrlHoldMs` | `400` / `220` | Double-tap window and hold-to-pick threshold (ms) |
| `allowSelfPick` / `hideBarDuringPick` | `false` / `false` | Allow picking ATP itself / hide bar during pick |
| `hideFromScreenCapture` | `false` | Enable `WDA_EXCLUDEFROMCAPTURE` privacy flag |
| `preferAdmin` | `true` | Request elevation for NTFS MFT & elevated windows (external CLIs run de-elevated via Broker) |
| `showTrayIcon` / `autostart` | `true` / `false` | System tray icon visibility / launch at Windows startup |
| `outputTarget` | `"dsh"` | Delivery mode (`dsh` / `dsh_and_clipboard` / `clipboard_only`) |
| `searchRoots` | `[]` | Extra priority root folders for instant search |

---

## Architecture & Living Docs

- [CODEBASE_INDEX.md](./docs/CODEBASE_INDEX.md) — 30-second task lookup, directory map, data flows, and IPC contract
- [HARNESS_SYNC_MATRIX.md](./docs/HARNESS_SYNC_MATRIX.md) — Authoritative 4-Harness × 6-column sync matrix & UI consistency rules
- [ADR.md](./docs/ADR.md) — Architectural Decision Records (`ADR-001` – `ADR-022`)
- [FIX_HISTORY.md](./docs/FIX_HISTORY.md) — Release fix logs, modified symbols, and rollback commands
- [ROADMAP_NEXT.md](./docs/ROADMAP_NEXT.md) — Next-stage roadmap, coverage plan, and owner decision register
- [CODEX_INTEGRATION_BOUNDARY.md](./docs/CODEX_INTEGRATION_BOUNDARY.md) — Codex integration capabilities & boundaries
- [AGENTS.md](./AGENTS.md) — Engineering workflow, completion gate, and release guidelines

## License

[MIT](./LICENSE)
