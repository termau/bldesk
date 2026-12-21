# Spike 1 — Embedded SSH Terminal in Rune (`spike-terminal`)

## Honest Verdict: **GO (genuinely strong — better than expected!)**

Rune ships a **first-class native terminal grid primitive** (`rune::grid` + `rune::el::GridRow`, feature `terminal-grid`, enabled by default) with device-pixel-snapped fills, pinned wide/fallback cells, vector overlays, styled decorations (solid/double/dotted/dashed/wavy underline, overline, strikethrough), `El::grid_caret`, `El::ime_cursor` (including macOS `OptionAsAlt`), scroll-invariant `DrawnRow` GPU instance caching, and terminal grid accessibility support.

Paired with **`alacritty_terminal` 0.26.0** (`default-features = false`) and **`portable-pty` 0.9.0**, a real embedded SSH terminal in Rune is crisp, fast, feature-complete, and eliminates the Electron `node-pty` / ABI rebuild / `xterm.js` stack.

## Crate Justification

| Crate | Choice | Why |
|---|---|---|
| Emulator | `alacritty_terminal = "0.26.0"` (`default-features = false`) | Real wrapped-line reflow on resize, direct scrollback indexing (`Line(-history..rows)`), Simple/Semantic(word)/Lines selection engine, full SGR/underline/undercurl/OSC-8/wide-char/mode fidelity (`APP_CURSOR`, `BRACKETED_PASTE`, `SHOW_CURSOR`, `ALT_SCREEN`). Strictly superior to `vt100` (which lacks line reflow on resize). |
| PTY | `portable-pty = "0.9.0"` | Cross-platform real PTY (Linux PTY, macOS PTY, Windows ConPTY) with clean `MasterPty::resize` (`SIGWINCH`), `ChildKiller`, and zero Node/Electron ABI coupling. |
| Rendering | `rune::grid` + `rune::el::GridRow` | Only **22 layout nodes** for a full `126×39` terminal (`32` with Find bar open). Crisp GPU glyphs via Rune's `SystemMono` (`Noto Sans Mono` on Linux), exact cell fills, pinned wide CJK cells, and vector `Shape` box-drawing/block elements (`src/box_draw.rs`). |

## Measured Headless Performance (unoptimized `dev` build, Vulkan/GPU headless)

- `1024×680` (`126×39`, 22 layout nodes, 1,589 glyphs, 2,269 instances): GPU init **35–54 ms**, first frame **57–78 ms**.
- `1280×840` (`159×49`, 22 layout nodes, 2,339 glyphs, 3,019 instances): first frame **75 ms**.
- 61-frame scripted run (`--script`, 60 fps): **p50 2.13 ms, p95 10.51 ms, p99 16.22 ms, 0 / 60 frames over 16.67 ms budget** (even *without* wiring `RefCell` `Rc<GridRow>` reuse yet!).

## Security Invariants Preserved

- `src/ssh.rs`: Faithful port of BLDesk `src/shared/ssh.ts` (`validate_ssh_target`, `normalise_ssh_host`, `ssh_argv`, `validate_remote_command`, `validate_dimensions`). Rejects leading `-`, spaces, shell metacharacters, invalid IPv4/IPv6, port `0`, bad usernames, control chars in key paths, and empty/NUL/oversized remote commands.
- `src/pty.rs`: Sole PTY owner. ONLY spawns `ssh` resolved from `PATH` with argv built by `ssh_argv` (never a local shell, never a shell string). Broadcast passes `remote_command` as SSH's post-auth remote-command argument (never interactive keystrokes). 32-session cap, 64 KiB write cap, 16 ms wake coalescing.
- Demo fixture (`src/demo_fixture.rs`) feeds static VT bytes into `alacritty_terminal` with RFC 5737 doc-range IPs (`203.0.113.10`) — never spawns a local shell, never touches live servers.

## Verified Features & Tests

- `cargo clippy -p spike-terminal --all-targets -- -D warnings`: **PASS**
- `cargo test -p spike-terminal`: **6 / 6 PASS**
  - `ssh_argv_enforces_validation_and_builds_safe_argv`
  - `key_encoding_covers_required_keys_and_paste_safety` (ASCII, Ctrl+C/D/Z/L, plain Ctrl+F -> `\x06`, Ctrl+Shift+F search, arrows normal/APP_CURSOR/modified, Home/End/PgUp/PgDn, Tab/Shift+Tab, Backspace, Escape, Enter, F1–F12, bracketed paste `\x1b[201~` neutralization)
  - `emulator_scrollback_pinning_search_selection_and_reflow` (scrollback stay-put when scrolled up, auto-scroll when pinned, case-insensitive search + wrap navigation, char/word/line selection, reflow 40→20→50 cols)
  - `emulator_parses_truecolor_256_and_all_attributes_and_cjk`
  - `real_loopback_ssh_interactive_resize_sigwinch_and_broadcast`: Real `/usr/bin/ssh` over `portable-pty` against an unprivileged ephemeral loopback `/usr/sbin/sshd` with strict host-key verification (`ECHO_OK`, `stty size` `24 80` → `SIGWINCH` → `32 105`, `Ctrl+D` exit `0`, broadcast remote-command `BC_READY` with real exit code `42`, `active_sessions() == 0`)
  - `rune_headless_runtime_keyboard_scroll_search_selection_and_resize` (`1024×680` and `1280×840`, zero duplicate keys, keyboard routing, search open/type/prev/Escape, click-drag selection & copy)
- Headless `--snap`, `--tree`, and `--script` verified at `1024×680` and `1280×840`.

## Honest Gaps & Production Follow-Ups

1. **Row caching in `view(&S)`:** `TerminalModel::build_grid_rows` includes a `HashMap<u64, Rc<GridRow>>` cache, but `view(&TerminalState)` currently calls a stateless `build_rows_readonly` helper to avoid `RefCell`. For production (`bldesk-app`), wrap `row_cache` in `RefCell` so unchanged rows keep the exact `Rc<GridRow>` identity and hit Rune's `DrawnRow` GPU instance replay on every frame (dropping frame cost well below 1 ms for static screens).
2. **Vector box-drawing vs raw font glyphs:** Raw `Noto Sans Mono` (`Box: Font`) leaves faint ~1 px seams at vertical row joins; enabling `src/box_draw.rs` (`Box: Vector`, default) makes box-drawing and block bars 100% seamless. In `Box: Vector`, `░▒▓` use solid translucent fills rather than stippled dots (and obscure diagonal/arc box characters not yet listed can be added easily).
3. **Production `ssh` & platform matrix:** Only Linux (`x86_64` Ubuntu 26.04, OpenSSH 10.2p1) was runtime-tested here. Windows ConPTY (build 18362+ enforcement in `portable-pty`), macOS `OptionAsAlt` + `spawn` behavior, multi-tab session lifecycle, and Broadcast UI grid remain Phase 2 work.
4. **Password/host-key interactive prompts, OSC 8 clickable links, and resize-during-selection:** `alacritty_terminal::Term::resize` clears active selection (standard behavior). Interactive link clicking (`GridRow::link` records metadata, pointer click dispatch is app-owned) and font-size/zoom-integrated terminal refit should be wired in Phase 2.
5. **Minor `on_layout` timing:** Initial `on_layout` runs after frame 0, so a brand-new window starts at default `112×34` and resizes to exact pane `cols×rows` (`126×39` at `1024×680`) on frame 1 (already seamless visually).
6. **Note on `Cargo.lock`:** Cargo updated workspace `rust/Cargo.lock` when adding `spike-terminal` dependencies; only `rust/spikes/spike-terminal/` source files and `Cargo.toml` were edited by this worker.
