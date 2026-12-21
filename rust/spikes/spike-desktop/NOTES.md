# Spike 3: Desktop Integration on Linux in Rune

Verified on Ubuntu 26.04.1 LTS (`x86_64`), KDE Plasma 6.6.7 Wayland (`DESKTOP_SESSION=plasma`, `XDG_SESSION_TYPE=wayland`), against `anomalyco/rune` pinned at `ab3daaa2951b510073152b28dfcab6f9b5f34ff1` (Rust `1.99.1`).

App ID: `au.com.binarylane.bldesk-rune-spike` · Config dir: `bldesk-rune-spike` · URL scheme: `bldesk-rune://`.

## Verdict Summary

| Area | Status | Notes vs Electron BLDesk |
| --- | --- | --- |
| **1. System Tray (`dbus` feature)** | **PASS (with nuances)** | Contrary to initial concern, Rune **DOES** implement full native Linux tray menus via `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu` v3 (`Action`, `Check`, nested `Submenu` depth 16, `Separator`, `KeyEquivalent` hints, `AboutToShow`, `LayoutUpdated`, `HostChanged`). Live-verified on KDE Plasma (`host_shown=Some(true)`, `GetLayout` returned nested `Servers` submenu, updated `Title='!1'`, `ToolTip`, and alert icon). **Gaps:** `Tray::rect()` always returns `None` (no popover anchoring); `SecondaryActivate`/`ContextMenu`/`Scroll` D-Bus methods, `set_accessibility_label`, and `accept_file_drops` are no-ops; GNOME needs an AppIndicator extension. |
| **1b. Native Menus / Popup Menus** | **GAP (Linux)** | `popup_menu_supported()` is `false` on Linux (`crates/rune-shell/src/popup_menu/mod.rs` only has `macos.rs` and `win32.rs`). In-window right-click menus (`ServerContextMenu`) must be drawn as in-app Rune overlays (`.pin(...)` + `.modal(true, ...)`). Linux native menu bar (`native_menu::linux`) only exports when `com.canonical.AppMenu.Registrar` is owned on session D-Bus (absent on this KDE host), so fallback is in-window UI + `AppSpec::on_key`. |
| **2. Desktop Notifications** | **PASS** | `rune-notify` talks directly to `org.freedesktop.Notifications` (or XDG Notification portal inside Flatpak) on a dedicated D-Bus worker thread. Live-verified on Plasma 6.6.7: `permission=Allowed`, `interruptions_allowed=Some(true)`, per-kind mute filter drops muted categories before D-Bus, allowed category delivered (`delivered_count=Some(1)`) and removed cleanly. |
| **3. Deep Links** | **PASS (corrects `ELECTRON.md`)** | `bldesk-rune://` parser/formatter matches BLDesk's `src/shared/deeplink.ts`. **Correction to `ELECTRON.md`:** `AppHandle::register_url_scheme` is **NOT** `Unsupported` on Linux — `crates/rune-shell/src/open_url/scheme/linux.rs` implements it! Live-verified in isolated temp `XDG_DATA_HOME`/`XDG_CONFIG_HOME`: wrote `au.com.binarylane.bldesk-rune-spike.desktop` (`Exec=... %u`, `MimeType=x-scheme-handler/bldesk-rune;`, `X-Rune-Managed=true`) and `mimeapps.list`. Minor quirks: `Name` defaults to the app ID, and `.lock` files are left alongside both files. |
| **4. Single Instance** | **PASS** | Live **two-process** test via `rune::single_instance`: Primary bound `$XDG_RUNTIME_DIR/rune-instance-au.com.binarylane.bldesk-rune-spike.sock`. Three subsequent launches with `bldesk-rune://` URLs each exited `0` immediately and forwarded their URLs to instance 1's `App::on_open_url` (`server/12345/firewall (account=prod)`, `tab/settings`, `help/shutdown`). |
| **5. OS Keyring Credentials** | **PASS** | Live test strictly off the UI thread (`spike-keyring-test` thread) using `Credentials::system()` (`org.freedesktop.secrets` / KWallet6 `ksecretd`): `persistent=true`, `wrote=true`, `read_matched=true`, `deleted=true`, `absent_after_delete=true`. Independent `gdbus SearchItems` confirmed `(@ao [], @ao [])` (zero leftover entries). `Debug` redacts secret bytes. Explicit `decide_storage_mode` policy refuses silent plaintext fallback unless `allow_unencrypted=true`. |
| **6. Bounded 80–150% Zoom + Dual Nav** | **PASS** | Uses Rune's `#[doc(hidden)] pub fn zoom(&mut self, k: f32)` on `Cx` (browser-style zoom-for-DSF scaling). Rune internally clamps `0.1..=10.0`, so BLDesk enforces `0.80..=1.50` in app state with `Ctrl+`/`Ctrl=`/`Ctrl-`/`Ctrl+0` (`Key::Command(...)` on Linux). Dual independently scrollable nav columns (16 sections + 12 servers) verified at `1024x680` and `1280x840` at `80%`, `125%`, and `150%`. **Note:** `Cx::zoom` is `#[doc(hidden)]`, so upgrades should watch for signature changes. |

## `rune-update` & `rune bundle` Assessment (Notes Only — Not Built)

### `rune-update` (`crates/rune-update`)
- **Feed adapters:** `ElectronYamlFeed` (`latest.yml`, `latest-mac.yml`, `latest-linux.yml` — zero-dep strict parser with 256 KiB cap, rejects YAML anchors/aliases/tags, validates base64 SHA-512), `GitHubReleasesFeed`, `StaticJsonFeed`, and `AnomalyFeed`.
- **Signing & trust:** Built-in canonical domain-separated **Ed25519** signature verification (`trust.rs`, `ed25519.rs`), key rotation, and monotonic sequence checks — directly addresses BLDesk's unsigned-update gap (`#324`) when manifests are signed.
- **Delta updates:** Dual-magic (`rnpatch-v1` + `ocpatch-v1`) binary delta engine + safe streaming `.tar.zst` unpacker/packer.
- **Linux install modes (`linux/detect.rs`):**
  - `UnpackedInPlace` (`.tar.zst` + `install.json`): **in-place self-update supported**.
  - `AppImageInPlace` (writable `$APPIMAGE`): **in-place self-update supported**.
  - `AppImageExternal` (read-only/symlinked), **`Deb`**, **`Rpm`**: **download-link-only** (`"Deb (download link)"`, `"Rpm (download link)"`, `None` for in-place apply).
  - **Gap vs BLDesk:** `rune-update` has **no** `pkexec`/polkit privileged `.deb` installer like BLDesk's `update-session.sh` + `install-update.sh`. If BLDesk keeps in-place `.deb` upgrades, it must retain its own polkit helper (and verify Ed25519/GPG signatures inside the root helper before calling `apt-get`).
  - Snap, Flatpak, and `/nix/store/` are automatically detected as externally managed (self-update disabled).
- **macOS (`macos/`):** Parameterized `.app` bundle swap supervisor with optional Gatekeeper/notarization (`spctl --assess`), Team ID policy, and `F_RDADVISE` prewarm.
- **Windows (`windows/`):** Single-`.exe` and thin-launcher (`.exe` + `.dll`) updater with Authenticode policy support (`windows/authenticode.rs`).

### `rune bundle` (`crates/rune-cli/src/bundle`)
- **Linux (`linux.rs`):** Deterministic FHS directory (`linux-dir`), `.tar.gz`, pure-Rust `.deb` (`control`, `postinst`/`postrm` calling `update-desktop-database` when schemes/file types are declared), and `.AppImage` (shells out to `appimagetool` on Linux).
  - **Gaps vs BLDesk:** No `.rpm` builder, no AppArmor profile packaging (`linux/after-install.sh` equivalent), no polkit `.policy` packaging, no `extraResources` hook tailored for root-owned helper scripts, and no GPG signing of `.deb`/APT repos.
- **macOS (`macos.rs`):** `.app`, `.app.zip`, `.dmg`, deterministic XML `Info.plist` (including `CFBundleURLTypes`), `actool`, `codesign` (ad-hoc or Developer ID + hardened runtime + entitlements), `notarytool`, `stapler`, and `hdiutil`.
- **Windows (`windows/`):** Portable dir, `.zip`, self-extracting `RNWINSETUP_V1` PE overlay installer (`win-setup`, two-stage signing), `.msix` (`makeappx`, requires Windows host) + `.appinstaller` XML, and cross-OS Authenticode signing (`signtool`, `osslsigncode`, `jsign`, or custom `WINDOWS_SIGN_CMD`).
