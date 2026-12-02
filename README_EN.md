# Anything-to-Prompt

<p align="center">
  <a href="./README.md">简体中文</a> | <b>English</b>
</p>

> **Pick anything on your Windows desktop, straight into your AI prompt.**  
> A Windows 11 full-stage transparent floating workbench with unified local-only Harness controls (DeepSeek Harness / Antigravity / Codex / Claude Code), 5 adaptive skins (including live desktop-refracting Liquid Glass), pure-`Ctrl` Blue/Red dual-pen desktop picking, and on-demand instant drive search.

Built with **Tauri v2 + Rust + React 19** (Win32 / UI Automation / NTFS USN MFT / Medium-Integrity Broker). Press `Ctrl` anywhere on Windows to summon the bar, pick UI controls / text / 3D CAD features / dual screenshots / local files into two-tier capsules, and send directly to your active local AI Harness.

---

## Key Features (v0.12.9)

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
- **Live Desktop-Refracting Liquid Glass**: Captures the live desktop behind the panel (`BitBlt` + `DwmFlush`) and renders screen-aligned slices through SVG `feDisplacementMap` at `60fps` (with throttled live updates while dragging).
- **Full-Stage Transparent Window & Minimalist Dock Handle**:
  - Supports free floating and **Top / Bottom / Left / Right edge docking** with real per-edge taskbar geometry avoidance, **Horizontal ↔ Vertical** layout switching, and 4-edge resize.
  - **Compact 3-section pill handle stays hidden at rest**, revealing softly only when the cursor enters the narrow top proximity band or while expanded.
  - **60Hz Hit-Rect Click-Through + `NativeModalGuard`**: Idle areas pass mouse events straight through; opening native `#32770` folder/file dialogs drops topmost state cleanly so system buttons are never covered.

---

### 3. Pure `Ctrl` Loop · Dual-Pen Picking · Two-Tier Capsules
- **Zero-Conflict 8ms Physical `Ctrl` State Machine**:
  - **Double-tap `Ctrl`**: Summon and focus the bar;
  - **Double-tap & hold `Ctrl` (first tap `< 300ms`)**: Enter global Selection Mode (single hold, `Ctrl+C/V/A/Z/X`, and `Ctrl+Click` pass through untouched);
  - **Single-tap `Ctrl` or click outside**: Hide immediately.
- **Self-Pick Guard**: With `allowSelfPick = false` by default, picks ignore ATP's own full-stage window and resolve directly to underlying applications.
- **Left Click / Blue Auto-Box ↔ Freehand Lasso / Diagonal Text Sweep**: Pick UIA controls, URLs, or SolidWorks 3D features; drag diagonally for a blue box or curve mid-drag (`160ms`) into a freehand lasso; drag across text for exact `TextPattern::RangeFromPoint` character selection.
- **Right Drag Red Doodle (Dual Capture)**: Suppresses context menus and saves synchronized annotated + clean PNG screenshots.
- **10-Category Two-Tier Capsules**: Compact **`Category #N`** pills (`红线 #1`, `选字 #2`, `控件 #3`, `三维模型 #4`, etc.) expand on hover into full detail cards with **4-coordinate grounding** (`px` / `dip` / `norm1000` / `win_ratio`).
- **CAD & Office Adapters**: Built-in SolidWorks 3D feature tree & ray-picking ([`scripts/install-solidworks-mcp.ps1`](./scripts/install-solidworks-mcp.ps1)) plus MS Office 2016–2026 / WPS text & cell selection ([`scripts/install-office-mcp.ps1`](./scripts/install-office-mcp.ps1)).

---

### 4. Lower Memory Footprint & On-Demand Full-Drive Search
- **Lazy Search Indexing**: Zero full-disk scan on startup — activates **Everything IPC → Tier-1 high-frequency folders → NTFS USN MFT** only upon the first search query (`nucleo-matcher` + Chinese Pinyin matching).
- **Shared WebView2 Profile**: `bar` and `overlay` share a single `strip-{tier}` WebView2 data directory to curb background memory usage.

---

## Quick Start

### Option A: Prebuilt Binary (Recommended)
Download **`anything-to-prompt.exe`** for the latest version (e.g. `v0.12.9`) from [GitHub Releases](https://github.com/Zegel-None/Anything-To-Prompt/releases):
- Portable single executable — automatically deploys into `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe` and registers companion plugins for installed Harnesses (or run [`scripts/install-plugins.ps1`](./scripts/install-plugins.ps1)).
- Double-tap `Ctrl` after the startup cursor breath pulse to open the bar.

### Option B: Build from Source & Run Completion Gate
Requirements: Windows 11 (WebView2), Node.js ≥ 20, Rust / Cargo (`x86_64-pc-windows-msvc`).

```powershell
npm ci
npm run build
npm run gate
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
- [ADR.md](./docs/ADR.md) — Architectural Decision Records (`ADR-001` – `ADR-011`)
- [FIX_HISTORY.md](./docs/FIX_HISTORY.md) — Release fix logs, modified symbols, and rollback commands
- [CODEX_INTEGRATION_BOUNDARY.md](./docs/CODEX_INTEGRATION_BOUNDARY.md) — Codex integration capabilities & boundaries
- [AGENTS.md](./AGENTS.md) — Engineering workflow, completion gate, and release guidelines

## License

[MIT](./LICENSE)
