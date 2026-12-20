# Rune Pin & API Reference

Recorded: 2026-12-21  
Worktree: `/home/adam/code/bldesk-rune` (branch `feat/rune-rewrite`, branched from `011aa80`)

## Pinned Revision & Toolchain

- **Repository:** `https://github.com/anomalyco/rune.git`
- **Branch / Rev:** `dev` @ `ab3daaa2951b510073152b28dfcab6f9b5f34ff1`
- **Local read-only reference:** `/home/adam/code/rune` (do not modify)
- **Rust toolchain:** `1.99.1` (`clippy`, `rustfmt`), Edition `2024`, Cargo resolver `3`
- **Rustup / Cargo location:** `/home/adam/.cargo/bin` (`source "$HOME/.cargo/env"`)
- **Rune URL consistency rule:** Cargo treats distinct `(git URL, rev)` pairs as separate sources. Every Rune crate dependency in this workspace MUST use `git = "https://github.com/anomalyco/rune.git", rev = "ab3daaa2951b510073152b28dfcab6f9b5f34ff1"` (prefer inheriting from `[workspace.dependencies]`). Do NOT mix `.../rune` and `.../rune.git`.

## Distinct App Identity (coexists with Electron `bldesk`)

| Constant | Value |
| --- | --- |
| `APP_ID` | `au.com.binarylane.bldesk-rune` |
| `APP_NAME` | `BLDesk (Rune)` |
| `CONFIG_DIR` | `bldesk-rune` |
| `URL_SCHEME` | `bldesk-rune` |

(Spikes may use narrower IDs such as `au.com.binarylane.bldesk-rune-spike` where needed.)

## Linux Build & Runtime Dependencies

Host audited: Ubuntu 26.04.1 LTS (`x86_64`, kernel `7.0.0-48-generic`).

Rune requires **no link-time C dev headers** (`pkg-config`, `libdbus-1-dev`, `libxkbcommon-dev`, `libfontconfig-dev` are NOT installed and NOT needed) because:
- D-Bus uses first-party pure-Rust `rune-dbus`.
- X11 uses first-party `rune-x11`.
- Wayland & xkbcommon load `libwayland-client.so.0` and `libxkbcommon.so.0` at runtime via `dlopen`.

Verified installed runtime shared libraries:
- `libxkbcommon.so.0`, `libxkbcommon-x11.so.0`
- `libwayland-client.so.0`
- `libdbus-1.so.3`
- `libfontconfig.so.1`, `libfreetype.so.6`
- `libsecret-1.so.0`
- `libvulkan.so.1` (`libvulkan_lvp.so`, `libvulkan_radeon.so`, `libvulkan_intel.so`, etc.)
- `libX11.so.6`, `libX11-xcb.so.1`, `libxcb*.so.*`, `libXrandr.so.2`, `libXi.so.6`, `libXcursor.so.1`
- Compiler/linker: `gcc 15.2.0`, `ld 2.46`. Missing tools (not required for Rune): `pkg-config`, `clang`, `cmake`.

## Rune Crates & Key Feature Flags

| Crate | Purpose | Notable Features |
| --- | --- | --- |
| `rune` | Core UI, layout, GPU/CPU renderer, text, desktop shell, headless tooling | **Default ON:** `a11y-tree`, `accessibility`, `cpu-boot`, `css-grid`, `dbus` (Linux tray/Secret Service/portal), `desktop-shell`, `devtools`, `embedded-fonts`, `full-runtime`, `headless`, `json`, `layer-effects`, `partial-damage`, `png`, `retained-paint`, `spellcheck`, `svg`, `svg-raster`, `terminal-grid` (`grid()` / `paint_grid`), `text-edit`, `text-full`, `text-selection`, `uber-shaders`, `virtual-list`, `x11`. **Opt-in:** `tooling` (headless CLI flags in release builds; always on in debug via `devtools`), `native-file-dialog`, `keys-overlay`, `frame-profile`, `test-support`. |
| `rune-kit` | Themable component facade over `rune-kit-core` (`Kit`, `Kit::neutral`, `Kit::from_palette`) | **Default ON:** `syntax`, `studio` (`ansi-log`, `chart`, `code-editor`, `extra-widgets`, `media-viewer`, `menu`, `node-graph`, `number-pad`, `shell-layout`, `sortable`, `swipe-row`, `table`, `timeline`, `wheel-picker`, `zoom-pan`). **Opt-in:** `markdown`, `mermaid`, `math`, `serde`, `frame-profile`. |
| `rune-notify` | OS notifications (`register`, `adopt`, `post`, `on_click`, `click_from_url`) | Linux uses XDG Notification portal (Flatpak) or `org.freedesktop.Notifications`. |
| `rune-update` | Self-updater (`UpdateEngine`, `UpdaterService`, Ed25519 manifests) | `packaging` feature for manifest signing helpers (Phase 1 notes only; do not build yet). |

Note: `rune-kit` is declared in `[workspace.dependencies]` with `default-features = false` so spikes opt into exactly the widget features they need (e.g. `features = ["table", "chart", "markdown", "sortable", "node-graph", "zoom-pan", "shell-layout", "menu"]`).

## Key API Patterns (from `ELECTRON.md`, `REACT.md`, `examples/*`)

- **Core model:** single owned state `S`, pure view `fn view(s: &S, cx: &mut Cx<S>) -> El`. Event handlers take `(&mut S)` or `(&mut S, &mut Tx)`.
- **Retained identity:** always assign `.key(..)` on siblings; enable `.strict_keys(true)` in apps/tests to panic on duplicate keys.
- **Layout traps (Taffy flex/grid):**
  - Default `flex-shrink: 0` (use `.shrink()`, `.grow(..)`, or `.truncate()` to allow shrinking).
  - Grown `.scroll(..)` inside flex columns collapses to `0 pt` unless an ancestor has bounded height (`.h_full()` / `.h(..)`) and intermediate columns set `.min_h(0.0)`.
  - Text does not wrap unless `.wrap()` is set.
  - Borders consume `0 pt` layout space unless `.border_layout()` is set.
  - `center_y()` / `items_center()` are cross-axis (`align-items`), so in `col()` they center **horizontally**.
- **Terminal cell grid:** `rune` has a built-in `terminal-grid` feature (`grid()` / `paint_grid`, `Grid` / `GridRow`) enabled by default!
- **Background work:** start post-launch work in `App::on_ready` (after frame 1); run I/O off the UI thread with `rune::task::spawn` or `rune::Latest<T>`; update UI via `AppHandle::update` / `update_if`; return `true` from `AppSpec::poll` only when visible state changed.
- **High-frequency updates:** `Live<T>` / `LiveText` (`live_opacity`, `live_translate`, `live_scale`) update without rebuilding `view`.
- **Desktop integration caveats on Linux (from `ELECTRON.md`):**
  - **Native menu bar (`MenuItem` / `App::menu_item`):** returns `MenuError::Unsupported` on Linux — pair with `AppSpec::on_key`.
  - **Native popup/context menus (`Tx::popup_menu`):** `popup_menu_supported()` is `false` on Linux (callback gets `None`) — render an in-window menu.
  - **System tray (`Tray::new`):** uses `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu` v3 via `dbus` feature (supports nested submenus, check items, separators; install in `App::on_ready`). GNOME needs an extension. `Tray::rect()` is always `None` on Linux.
  - **Deep links & single instance:** `rune::url_schemes([..])`, `rune::single_instance(app_id)`, `App::on_open_url`. Verified in `spike-desktop`: contrary to `ELECTRON.md`, `AppHandle::register_url_scheme` **is** implemented on Linux (`crates/rune-shell/src/open_url/scheme/linux.rs`), writing `<app-id>.desktop` and `mimeapps.list`.
  - **Credentials:** `rune::credentials` (`Credentials::system`) uses Secret Service over D-Bus on Linux — always call off the UI thread.
  - **File dialogs:** `native-file-dialog` feature enables XDG portal picker (`Tx::open_file`, `Tx::save_file`).
  - **WebView (`El::native_view`):** no Linux backend yet (#412).
  - **Crash reporter:** `App::recover_panics` catches Rust unwind panics only (no minidump/signal handler built in).

## Headless Testing & Agent Tooling

Debug builds include headless CLI flags by default (release builds require `features = ["tooling"]`). No display server is required.

```sh
# Binary flags (e.g. target/debug/<bin> or cargo run -p <pkg> -- ...)
cargo run -p bldesk-app -- --list-scenes
cargo run -p bldesk-app -- --snap out.png [--scene dark] [--at 0.4] [--settle] [--size 1024x680] [--scale 1]
cargo run -p bldesk-app -- --tree tree.json [--settle]
cargo run -p bldesk-app -- --script script.json --frames 24 --every 3 --strip strip.png
cargo run -p bldesk-app -- --window KEY --list-windows
```

Headless unit/integration tests in `cargo test`:
- `Runtime::new(state, view, (w, h), Env::new(dark, scale))`
- `App::headless_runtime((w, h), Env::new(dark, scale))` (skips `on_ready`)
- `App::headless_runtime_with_on_ready((w, h), Env::new(dark, scale))` (runs `on_ready` once after frame 1)
- Assert via `rt.frame(dt)`, `rt.click("key")`, `rt.find("key")`, `rt.key(KeyEvent::from(..))`, `rt.accessibility_json()`, `rt.duplicate_keys().is_empty()`.
- Script note: focus editors with `"tap"` or `"focus_key"` before `"type"`; use `"cmd": true` (not `"ctrl": true`) for cross-platform primary shortcuts (`Ctrl+S` on Linux).
