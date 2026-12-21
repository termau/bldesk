# BLDesk — Native Rust / Rune Rewrite Report

> **Date:** 2026-12-21
> **Branch:** `feat/rune-rewrite` (local worktree `/home/adam/code/bldesk-rune`, unpushed; Electron app in `src/` and CI/release workflows untouched)
> **Pinned Rune Revision:** `https://github.com/anomalyco/rune.git` @ `ab3daaa2951b510073152b28dfcab6f9b5f34ff1` (`dev`)
> **Rust Toolchain:** `1.99.1` (`clippy`, `rustfmt`)

---

## 1. Executive Summary

BLDesk has been rewritten side-by-side as a native desktop Rust application built on [Rune](https://github.com/anomalyco/rune) inside `rust/`:

- **`rust/crates/bldesk-core/`** — Headless domain logic, pure-Rust OpenAPI 3.0.4 typed API client, request deduplication & backoff, unforgeable `ConfirmGate` / `HistoryStore`, `ssh`-only PTY manager, command palette, YAML templates, bundled help pages, and static build guards.
- **`rust/crates/bldesk-app/`** — Native Rune desktop UI implementing all desktop areas in [FEATURES.md](../FEATURES.md) with distinct side-by-side identity (`au.com.binarylane.bldesk-rune`, config dir `bldesk-rune`, deep-link scheme `bldesk-rune://`).
- **`rust/spikes/`** — Retained Phase 1 feasibility spikes (`spike-terminal`, `spike-widgets`, `spike-desktop`) and their engineering notes.

See [RUNE_PIN.md](RUNE_PIN.md) for the Rune API/feature reference and [PARITY.md](PARITY.md) for the full 17-row `FEATURES.md` parity matrix.

---

## 2. Dependency Minimization & Supply-Chain Posture

A core goal of the rewrite was eliminating heavy JS/Node/Vite/Electron/Java/C++ build chains and keeping the Rust dependency graph minimal:

- **Zero JS, Node, Vite, Electron, Java, `tokio`, `cmake`, or `openssl` dependencies** in the Rust build or runtime.
- **Reused directly from Rune's lockfile:** `alacritty_terminal 0.26.0` (`default-features = false`), `portable-pty 0.9.0`, `parking_lot 0.12`, `base64 0.22`, `thiserror 1`.
- **Minimal pure-Rust additions in `bldesk-core`:**
  - `serde` (`derive`), `serde_json` (also used by `build.rs` for zero-external-tool OpenAPI codegen)
  - `serde-yaml-rust2 0.5` (safe pure-Rust YAML 1.2 for server templates)
  - `ureq 3.6` (`rustls-no-provider`, `rustls-webpki-roots`, `gzip`, `json`) + `rustls 0.23` (`ring`, `std`, `tls12`) — compiles with system `gcc` alone, no `cmake` needed.
- **`#![forbid(unsafe_code)]`** enforced across all workspace crates (`0` `unsafe` blocks).

---

## 3. Phase 1 Spike Findings & Workarounds for Rune Gaps

### Spike 1 — Embedded SSH Terminal ([spikes/spike-terminal/NOTES.md](spikes/spike-terminal/NOTES.md))
- **Discovery:** Rune ships a native `terminal-grid` primitive (`rune::grid` / `GridRow`, enabled by default) with device-pixel-snapped fills, styled underlines, `grid_caret`, `ime_cursor`, and scroll-invariant GPU row caching (`DrawnRow`).
- **Implementation:** Paired `rune::grid` + `alacritty_terminal 0.26.0` (chosen over `vt100` for real line reflow on resize, direct scrollback indexing, and Simple/Semantic/Lines selection) + `portable-pty 0.9.0`.
- **Performance:** 61-frame scripted 60 fps run in unoptimized dev build: `p50 2.13 ms`, `p95 10.51 ms`, `p99 16.22 ms`, `0/60` dropped frames, 22 layout nodes.
- **Live loopback OpenSSH check:** Verified real `/usr/bin/ssh` over `portable-pty` against an ephemeral unprivileged loopback `/usr/sbin/sshd` with strict host-key verification (`ECHO_OK`, `stty size` `24 80` → `SIGWINCH` → `32 105`, `Ctrl+D` exit `0`, broadcast remote-command exit `42`).
- **Workarounds applied in `bldesk-app`:**
  - `RefCell` `Rc<GridRow>` row cache in `views/terminal/term_model.rs` so unchanged rows reuse GPU instances across frames.
  - Seamless vector box-drawing overlay (`views/terminal/box_draw.rs`) eliminating ~1 px font-glyph vertical seams.

### Spike 2 — Complex UI Widgets ([spikes/spike-widgets/NOTES.md](spikes/spike-widgets/NOTES.md))
- **Firewall Rule Editor:** `rune_kit::SortableList` + `SortableItem::with_handle` pointer drag-handle reorder, keyboard Up/Down, insert before catch-all drop, inline validation, LCS diff preview, explicit `Save changes`.
- **Fleet Matrix Table:** `rune_kit::Table` with `scroll_wide(true)` + `frozen_columns(2)` (`Server`, `Audit`), widened `Audit` column (`336pt` / min `272pt`), horizontal/vertical scrolling, audit pills, `Only flagged` filter, and per-target ruleset copy diff wizard.
- **Network Map + Pure-Rust Export:** `ZoomPan` + `Canvas` + Bezier edges + exposure badges + selection inspector + pure-Rust SVG and PNG export (`rune::svg_rgba_with_options` + `encode_png_rgba8`).
  - **Workaround:** Because `rune-svg` never scans OS fonts, `bldesk-app` bundles `DejaVuSans.ttf`, `DejaVuSans-Bold.ttf`, and `DejaVuSansMono.ttf` (with license notice) under `crates/bldesk-app/assets/fonts/` via `include_bytes!`.
- **Usage Charts:**
  - **Rune gap:** `rune_kit::LineChart` supports only a single Y-axis per chart and cannot natively mix `%`, `GB`, `MB/s`, and `KB/s` in one overlay like Electron's *Activity Overview*.
  - **Workaround:** Built a custom zero-dependency `Activity Overview (Multi-Axis)` chart on `rune::Canvas`/`Shape` with normalized `0–100%` plotting, dual left/right scale labels, and simultaneous multi-unit readout, paired with individual per-unit `LineChart` cards and Avg/Max/Current tables.
- **Bundled Help Pages:** All **34** real `docs/help/*.md` files embedded via `include_str!`, YAML front matter stripped, rendered via `rune_kit::Markdown` + `syntax`, stop-word-weighted local search capped at 5 initial hits, cross-link navigation (`help:slug#heading`), and Ask BinaryLane client (`https://uai.adamhomenet.com`, visible query text only).

### Spike 3 — Linux Desktop Integration ([spikes/spike-desktop/NOTES.md](spikes/spike-desktop/NOTES.md))
Verified live on Ubuntu 26.04.1 / KDE Plasma 6.6.7 Wayland:
- **System Tray (`dbus` feature):** Rune *does* ship full native Linux tray menus via `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu` v3 (actions, checks, nested `Servers` submenu, separators, shortcuts, live icon/tooltip updates). Real Linux caveats: `Tray::rect()` is always `None` (no tray-anchored popover), GNOME requires AppIndicator, and global app menu bar requires `com.canonical.AppMenu.Registrar`.
- **In-window context menus:** `Tx::popup_menu` is unsupported on Linux (`popup_menu_supported() == false`), so BLDesk renders an in-window overlay menu (matching Electron's React row context menu).
- **Notifications (`rune-notify`):** Live D-Bus delivery, per-category mute switches, clean removal.
- **Deep Links:** `AppHandle::register_url_scheme` works on Linux (writes `.desktop` + `mimeapps.list` under XDG dirs; corrects Rune's `ELECTRON.md`).
- **Single Instance:** Live 2-process test over `$XDG_RUNTIME_DIR/rune-instance-*.sock` confirmed secondary launches exit `0` and forward `bldesk-rune://` URLs to primary.
- **OS Keyring (`Credentials::system`):** Off-UI-thread Secret Service (KWallet6) round-trip + delete verified clean via `gdbus SearchItems`; refuses silent plaintext fallback unless the user explicitly opts in (unencrypted profiles are clearly labelled).
- **Bounded `80–150%` Zoom:** Isolated in `crates/bldesk-app/src/zoom.rs` wrapping `#[doc(hidden)] Cx::zoom(f32)` (single choke point to update if Rune changes the API).

---

## 4. `AGENTS.md` Rules Enforced in Code & Build Guards

1. **Unforgeable Confirmation & History (`bldesk-core/src/confirm.rs`):**
   - `ConfirmedMutationToken`, `ReviewedCreateServer`, and `ReviewedPalettePlan` have private constructors mintable only through `ConfirmGate`.
   - `Severity::Irreversible` requires exact typed target-name confirmation and records a `HistoryStore` entry (returning `ChangeId`).
   - `BinaryLaneClient::send_raw` is `pub(crate)`, so `bldesk-app` cannot bypass typed confirmed endpoints. Only read-only `DiagnosticAction` (`Ping`, `IsRunning`, `Uptime`) and `refresh_nameserver_cache` omit a token.
2. **Strict Typed Request Bodies (`bldesk-core/build.rs` + `src/api/schema.rs`):**
   - Pure-Rust OpenAPI codegen emits all 42 `ServerActionBody` variants and 71 request structs with `#[serde(deny_unknown_fields)]`, plus `UnpublishedActionBody::EnableRescueMode` (with the required `UNPUBLISHED_ACTIONS` confirmation note).
   - 5 `compile_fail` doc-tests prove misspelled fields or unpublished actions in `ServerActionBody` / `FwRuleRequest` fail to compile.
   - Response structs accept unmodified `scripts/gui-test/mock.mjs` across all 24/24 endpoints without weakening request strictness.
3. **PTY & Broadcast Safety (`bldesk-core/src/pty.rs`, `src/ssh.rs`):**
   - Sole PTY owner spawns only `find_on_path("ssh")` with validated `ssh_argv` (never a local shell, 32-session cap, 64 KiB write cap).
   - Broadcast executes via SSH's post-auth remote-command argument (never interactive keystrokes) and logs command text + per-host exit codes against the originating profile (never remote output).
4. **Pricing from Source (`bldesk-core/src/pricing/`):**
   - Zero hardcoded real prices, unit rates, licence fees, or tax rates in production code. Plan/add-on prices are labelled "before tax"; missing pricing returns `None` (`—`), never `$0`; tax comes strictly from `Account.tax_code`.
5. **Static Build Guards (`bldesk-core/tests/guards.rs`):**
   - Runs inside `cargo test --workspace` and fails on: PTY outside `pty.rs`, raw mutating HTTP outside `src/api/`, any internal markers, any `unsafe` block, or invalid front matter / broken internal `help:` links across the 34 bundled help pages.

---

## 5. Verification & QA Loop Summary

During Phase 5 independent verification (`@spike-verifier`), running live against `scripts/gui-test/mock.mjs` and inspecting headless `--snap` PNGs + `--tree` JSONs across `1024×680` and `1280×840` at `80%`, `125%`, and `150%` caught and fixed **11 defects**:
1. Headless `--api-base --token` polling (`AppSpec::poll`) and bounded synchronous initial fleet load so live fake-API data renders on frame 1.
2. `FleetData::demo_fixture()` transfer units (TB vs GB) and fresh UTC sample timestamps so Heatmap cells and multi-point Usage curves render live.
3. Create Server modal nested-scroll collapse inside the shared `Modal` shell.
4. Light mode `s.dark || cx.system_dark()` override across 7 view files.
5. Initial Firewall Server view showing `0 rules` before entering edit mode.
6. Text/layout overflows on DNS web-managed notice, Network Map LB pill (`1 backend`), Cancel Server description, Detail Overview KPIs at 125%/150% zoom, Templates firewall rows, and `#9008` ultra-long hostname truncation across list, sidebar, and header.

### Final Verification Gates (All Green on Commit `2601440`)
- `cargo fmt --all -- --check` — **PASS**
- `cargo clippy --workspace --all-targets -- -D warnings` — **PASS (0 warnings)**
- `cargo test --workspace` + `--doc` — **189 / 189 PASS (0 failed)**
  - `bldesk-core`: 120 lib + 5 `guards.rs` + 5 `compile_fail` doctests
  - `bldesk-app`: 27 unit & `App::headless_runtime` tests
  - `spike-desktop`: 15 tests · `spike-widgets`: 11 tests · `spike-terminal`: 6 tests
- Live fake-API E2E against unmodified `scripts/gui-test/mock.mjs`: **28/28 live servers rendered on frame 1**, `0` tree warnings.
- Headless `--tree` audit across all 18 re-snapped scenes (`1024×680` & `1280×840` at `80%/125%/150%`): **`TOTAL_TREE_WARNINGS = 0`**, zero duplicate keys, zero clipping/overlap.

---

## 6. Out-of-Scope & Remaining Platform Notes

- **Out of scope until requested (not built, capabilities documented in `spikes/spike-desktop/NOTES.md` and `PARITY.md`):**
  - Auto-update (`rune-update`: supports GitHub Releases / Electron YAML feeds, Ed25519 manifest signing, binary deltas, in-place AppImage/unpacked/macOS/Windows; Linux `.deb` is download-link-only without a polkit helper).
  - Packaging & signing (`rune bundle`: pure-Rust `.deb`, `.AppImage`, `.dmg`, `win-setup`/`.msix`; no `.rpm`, AppArmor, or polkit `.policy` packaging yet).
  - Electron vault migration and Android/Capacitor mobile layout.
- **Cross-OS verification pending:** Verified live on Linux x86_64 (Ubuntu 26.04 / KDE Plasma 6 Wayland). Windows (ConPTY build 18362+ guard, DPAPI keyring, tray) and macOS (Keychain, `OptionAsAlt`, menu bar tray) paths need live testing on native Windows/macOS machines.

---

## 7. Running Locally Against the Fake API

```bash
# Terminal 1 — start unmodified fake API on loopback (never use real API/tokens for testing)
cd /home/adam/code/bldesk-rune
HTTP=1 PORT=18080 MOCK_TOKEN=fake-token node scripts/gui-test/mock.mjs

# Terminal 2 — launch native Rust/Rune BLDesk
source "$HOME/.cargo/env"
cd /home/adam/code/bldesk-rune/rust
cargo run -p bldesk-app -- --api-base http://127.0.0.1:18080 --token fake-token
```

### Local Commit History (`feat/rune-rewrite`, Unpushed)
```text
2601440 feat(bldesk-app): complete Phase 4 Rune desktop rewrite, Phase 5 fixes, fmt, and PARITY.md
dce7bd9 chore(bldesk-app): scaffold Phase 4 shared state, theme, zoom, async_io, and bundled fonts
f301452 feat(bldesk-core): implement Phase 2 domain logic and Phase 3 OpenAPI client
632da9e chore(bldesk-core): scaffold module layout and minimal deps for Phase 2/3
c2608e0 feat(rust): complete Phase 1 Rune rewrite spikes (terminal, widgets, desktop)
4b9fc0d fix(bldesk-app): resolve clippy needless_borrow and update RUNE_PIN Linux notes
eb7eb42 chore(rust): scaffold BLDesk Rune rewrite Phase 1 workspace
```
