//! Production Embedded SSH Terminal and Parallel Broadcast views (owned by `@app-detail`).
//!
//! Combines `alacritty_terminal 0.26` + `bldesk_core::pty::PtySession` (`ssh`-only via
//! `ssh_argv`) + Rune's native `rune::grid` with **`RefCell` `Rc<GridRow>` caching** so
//! unchanged rows replay Rune's GPU `DrawnRow` instance cache across frames.

pub mod box_draw;
pub mod broadcast;
pub mod key_encode;
pub mod term_model;

use std::collections::BTreeMap;
use std::sync::Arc;

use alacritty_terminal::selection::SelectionType;
use bldesk_core::api::schema::{NetworkType, Server};
use bldesk_core::pty::{PtySession, SessionStatus};
use bldesk_core::ssh::{LocalSshKeyMeta, RememberedSession, SshTarget, validate_ssh_target};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{
    Align, Color, Cursor, Cx, Drag, El, Key, KeyEvent, Phase, TextEdit, Tx, WheelEvent, col, el,
    grid, row, text, text_input,
};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::state::{AppIntent, AppState};
use crate::theme::{ThemePalette, action_btn, badge, card, pill, primary_btn, secondary_btn};

use self::broadcast::BroadcastState;
use self::key_encode::{
    encode_key, encode_paste, is_copy_shortcut, is_paste_shortcut, is_search_shortcut,
};
use self::term_model::{BG_HEX, CURSOR_HEX, CellMetrics, FG_HEX, TerminalModel, color_u32};

pub const FONT_SIZE: f32 = 13.0;
pub const LINE_HEIGHT_RATIO: f32 = 1.25;
pub const PADDING_X: f32 = 10.0;
pub const PADDING_Y: f32 = 8.0;
pub const SCROLLBAR_W: f32 = 10.0;

/// Per-server SSH connection address preference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectAddressMode {
    Public,
    Name,
    Custom(String),
}

/// One persistent embedded SSH terminal tab.
pub struct TerminalTabSession {
    pub id: u64,
    pub server_id: Option<i64>,
    pub server_name: String,
    pub host: String,
    pub username: String,
    pub port: u16,
    pub key_path: Option<String>,
    pub model: TerminalModel,
    pub pty: Option<Arc<PtySession>>,
    pub status: String,
    pub exit_code: Option<u32>,
    pub exited: bool,
    pub search_open: bool,
    pub search_edit: TextEdit,
    pub drag_origin: Option<(usize, usize)>,
    pub wheel_accum_px: f32,
    pub last_pane_size: [f32; 2],
    pub last_copied: String,
}

impl TerminalTabSession {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u64,
        server_id: Option<i64>,
        server_name: impl Into<String>,
        host: impl Into<String>,
        username: impl Into<String>,
        port: u16,
        key_path: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self {
            id,
            server_id,
            server_name: server_name.into(),
            host: host.into(),
            username: username.into(),
            port,
            key_path,
            model: TerminalModel::new(cols, rows),
            pty: None,
            status: "connecting".to_owned(),
            exit_code: None,
            exited: false,
            search_open: false,
            search_edit: TextEdit::new(""),
            drag_origin: None,
            wheel_accum_px: 0.0,
            last_pane_size: [800.0, 420.0],
            last_copied: String::new(),
        }
    }

    pub fn recompute_grid_size(&mut self, pane_w: f32, pane_h: f32, metrics: CellMetrics) -> bool {
        self.last_pane_size = [pane_w, pane_h];
        let avail_w = (pane_w - PADDING_X * 2.0 - SCROLLBAR_W).max(metrics.cell_w * 2.0);
        let avail_h = (pane_h - PADDING_Y * 2.0).max(metrics.cell_h);
        let cols = (avail_w / metrics.cell_w).floor().clamp(2.0, 1000.0) as u16;
        let rows = (avail_h / metrics.cell_h).floor().clamp(1.0, 1000.0) as u16;
        let changed = self.model.resize(cols, rows);
        if changed && let Some(pty) = &self.pty {
            let _ = pty.resize(cols, rows);
        }
        changed
    }

    pub fn send_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(pty) = &self.pty {
            let _ = pty.write(bytes);
        }
    }
}

/// Messages emitted by terminal controls (for clean unit-testable `update`).
#[derive(Clone, Debug)]
pub enum TerminalMsg {
    OpenSession {
        server_id: Option<i64>,
        server_name: String,
        host: String,
        username: String,
        port: u16,
        key_path: Option<String>,
    },
    SelectTab(u64),
    CloseTab(u64),
    ToggleConnectBar,
    ToggleBroadcast,
    TogglePreferNative,
    SetAddressMode {
        server_id: i64,
        mode: ConnectAddressMode,
    },
    SetKeyAssociation {
        server_id: i64,
        key_path: Option<String>,
    },
    DismissReopen,
    ReopenRemembered,
    OpenNativeSsh(i64),
    OpenRescueConsole(i64),
}

/// Complete state for embedded SSH multi-tab terminal, remote-access preferences, and Broadcast.
pub struct TerminalState {
    pub next_tab_id: u64,
    pub tabs: Vec<TerminalTabSession>,
    pub active_tab_id: Option<u64>,
    pub broadcast_open: bool,
    pub broadcast: BroadcastState,
    pub connect_bar_open: bool,
    pub prefer_native_terminal: bool,
    pub connect_user: TextEdit,
    pub connect_host: TextEdit,
    pub connect_port: TextEdit,
    pub connect_key: TextEdit,
    pub custom_host_edit: TextEdit,
    pub default_address_is_name: bool,
    pub server_address_modes: BTreeMap<i64, ConnectAddressMode>,
    pub key_associations: BTreeMap<i64, String>,
    pub local_keys: Vec<LocalSshKeyMeta>,
    pub remembered_sessions: Vec<RememberedSession>,
    pub last_error: Option<String>,
    pub pending_intents: Vec<AppIntent>,
}

impl Default for TerminalState {
    fn default() -> Self {
        Self {
            next_tab_id: 1,
            tabs: Vec::new(),
            active_tab_id: None,
            broadcast_open: false,
            broadcast: BroadcastState::default(),
            connect_bar_open: true,
            prefer_native_terminal: false,
            connect_user: TextEdit::new("root"),
            connect_host: TextEdit::new(""),
            connect_port: TextEdit::new("22"),
            connect_key: TextEdit::new(""),
            custom_host_edit: TextEdit::new(""),
            default_address_is_name: false,
            server_address_modes: BTreeMap::new(),
            key_associations: BTreeMap::new(),
            local_keys: Vec::new(),
            remembered_sessions: Vec::new(),
            last_error: None,
            pending_intents: Vec::new(),
        }
    }
}

impl TerminalState {
    /// Resolves the SSH address for a server according to per-server override or profile default.
    pub fn resolve_host(&self, server: &Server) -> Option<String> {
        let public_ip = server
            .networks
            .v4
            .iter()
            .find(|n| n.r#type == NetworkType::Public)
            .or_else(|| server.networks.v4.first())
            .map(|n| n.ip_address.clone());
        match self.server_address_modes.get(&server.id) {
            Some(ConnectAddressMode::Public) => public_ip,
            Some(ConnectAddressMode::Name) => Some(server.name.clone()),
            Some(ConnectAddressMode::Custom(c)) => {
                (!c.trim().is_empty()).then(|| c.trim().to_owned())
            }
            None => {
                if self.default_address_is_name {
                    Some(server.name.clone())
                } else {
                    public_ip
                }
            }
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TerminalTabSession> {
        let id = self.active_tab_id?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn active_tab(&self) -> Option<&TerminalTabSession> {
        let id = self.active_tab_id?;
        self.tabs.iter().find(|t| t.id == id)
    }

    /// Opens a real SSH PTY session (ONLY spawns `ssh` via `bldesk_core::pty::PtySession`).
    pub fn open_ssh_tab(
        &mut self,
        server_id: Option<i64>,
        server_name: impl Into<String>,
        host: impl Into<String>,
        username: impl Into<String>,
        port: u16,
        key_path: Option<String>,
    ) -> Result<u64, String> {
        let host_s = host.into();
        let user_s = username.into();
        let name_s = server_name.into();
        let mut target = SshTarget::new(&host_s)
            .user(if user_s.trim().is_empty() {
                "root"
            } else {
                user_s.trim()
            })
            .port(port);
        if let Some(kp) = &key_path
            && !kp.trim().is_empty()
        {
            target = target.key(kp);
        }
        validate_ssh_target(&target)?;
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = TerminalTabSession::new(
            id, server_id, name_s, host_s, user_s, port, key_path, 80, 24,
        );
        match PtySession::open(&target, None, 80, 24, None, None) {
            Ok(pty) => {
                tab.pty = Some(Arc::new(pty));
                tab.status = "live".to_owned();
                self.tabs.push(tab);
                self.active_tab_id = Some(id);
                self.connect_bar_open = false;
                self.broadcast_open = false;
                self.last_error = None;
                Ok(id)
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                Err(err)
            }
        }
    }

    pub fn close_tab(&mut self, id: u64) {
        if let Some(pos) = self.tabs.iter().position(|t| t.id == id) {
            let tab = self.tabs.remove(pos);
            if let Some(pty) = tab.pty {
                pty.close();
            }
            if self.active_tab_id == Some(id) {
                self.active_tab_id = self.tabs.first().map(|t| t.id);
            }
        }
    }
}

/// Pure update function handling `TerminalMsg` and returning `AppIntent`s.
pub fn update(s: &mut AppState, msg: TerminalMsg) -> Vec<AppIntent> {
    let mut intents = Vec::new();
    match msg {
        TerminalMsg::OpenSession {
            server_id,
            server_name,
            host,
            username,
            port,
            key_path,
        } => {
            if let Err(err) =
                s.terminal
                    .open_ssh_tab(server_id, server_name, host, username, port, key_path)
            {
                intents.push(AppIntent::NotifyFailure {
                    title: "SSH connection failed".to_owned(),
                    detail: err,
                });
            }
        }
        TerminalMsg::SelectTab(id) => {
            s.terminal.active_tab_id = Some(id);
            s.terminal.broadcast_open = false;
        }
        TerminalMsg::CloseTab(id) => {
            s.terminal.close_tab(id);
        }
        TerminalMsg::ToggleConnectBar => {
            s.terminal.connect_bar_open = !s.terminal.connect_bar_open;
            if s.terminal.connect_bar_open {
                s.terminal.broadcast_open = false;
            }
        }
        TerminalMsg::ToggleBroadcast => {
            s.terminal.broadcast_open = !s.terminal.broadcast_open;
        }
        TerminalMsg::TogglePreferNative => {
            s.terminal.prefer_native_terminal = !s.terminal.prefer_native_terminal;
        }
        TerminalMsg::SetAddressMode { server_id, mode } => {
            s.terminal.server_address_modes.insert(server_id, mode);
        }
        TerminalMsg::SetKeyAssociation {
            server_id,
            key_path,
        } => match key_path.filter(|k| !k.trim().is_empty()) {
            Some(k) => {
                s.terminal.key_associations.insert(server_id, k);
            }
            None => {
                s.terminal.key_associations.remove(&server_id);
            }
        },
        TerminalMsg::DismissReopen => {
            s.terminal.remembered_sessions.clear();
        }
        TerminalMsg::ReopenRemembered => {
            let list = std::mem::take(&mut s.terminal.remembered_sessions);
            for item in list {
                let key = item
                    .server_id
                    .and_then(|id| s.terminal.key_associations.get(&id).cloned());
                let _ = s.terminal.open_ssh_tab(
                    item.server_id,
                    item.server_name,
                    item.host,
                    item.username,
                    22,
                    key,
                );
            }
        }
        TerminalMsg::OpenNativeSsh(id) => {
            intents.push(AppIntent::OpenSsh(id));
        }
        TerminalMsg::OpenRescueConsole(id) => {
            intents.push(AppIntent::OpenConsole(id));
        }
    }
    intents
}

/// Polls all live embedded SSH PTYs and broadcast panes.
pub fn poll(s: &mut AppState) -> bool {
    let mut changed = false;
    for tab in &mut s.terminal.tabs {
        if let Some(pty) = &tab.pty {
            let data = pty.drain_output();
            if !data.is_empty() {
                tab.model.feed(&data);
                changed = true;
            }
            for reply in tab.model.take_pty_replies() {
                let _ = pty.write(&reply);
            }
            let (next_status, exited, exit_code) = match pty.status() {
                SessionStatus::Live => ("live".to_owned(), false, None),
                SessionStatus::Exited {
                    code,
                    signal: Some(sig),
                } => (format!("exit {code} ({sig})"), true, Some(code)),
                SessionStatus::Exited { code, signal: None } => {
                    (format!("exit {code}"), true, Some(code))
                }
            };
            if next_status != tab.status || exited != tab.exited {
                tab.status = next_status;
                tab.exited = exited;
                tab.exit_code = exit_code;
                changed = true;
            }
        }
        if tab.search_open && tab.search_edit.text != tab.model.search_query {
            let q = tab.search_edit.text.clone();
            tab.model.set_search_query(q);
            changed = true;
        }
    }
    if broadcast::poll_broadcast(s) {
        changed = true;
    }
    changed
}

/// Global keyboard hook for `Ctrl+Shift+F` search shortcut inside the active terminal tab.
pub fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_search_shortcut(ev)
        && let Some(tab) = s.terminal.active_tab_mut()
    {
        tab.search_open = true;
        tab.search_edit.set_selection(0, tab.search_edit.text.len());
        tx.focus("terminal-search-input", true);
        return true;
    }
    if ev.key == Key::Escape
        && let Some(tab) = s.terminal.active_tab_mut()
        && tab.search_open
    {
        tab.search_open = false;
        tab.model.clear_search();
        tx.focus("terminal-grid", false);
        return true;
    }
    false
}

/// Drains any intents queued by terminal widget callbacks.
pub fn drain_intents(s: &mut AppState) -> Vec<AppIntent> {
    std::mem::take(&mut s.terminal.pending_intents)
}

/// Renders the Remote Access & Embedded SSH Terminal view for the selected server.
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    let server = s
        .nav
        .selected_server_id
        .and_then(|id| s.fleet.server(id))
        .or_else(|| s.fleet.servers.first());

    let t = &s.terminal;
    let term_bg = color_u32(BG_HEX);
    let term_fg = color_u32(FG_HEX);
    let accent = color_u32(CURSOR_HEX);
    let metrics = CellMetrics::measure(FONT_SIZE, LINE_HEIGHT_RATIO);

    // Remote Access bar (address selector, key association, native SSH, rescue console)
    let mut remote_access_bar = col().w_full().gap(6.0);
    if let Some(srv) = server {
        let srv_id = srv.id;
        let resolved = t.resolve_host(srv).unwrap_or_default();
        let mode = t
            .server_address_modes
            .get(&srv_id)
            .cloned()
            .unwrap_or(ConnectAddressMode::Public);
        let pub_ip = srv
            .networks
            .v4
            .iter()
            .find(|n| n.r#type == NetworkType::Public)
            .map(|n| n.ip_address.clone())
            .unwrap_or_else(|| "none".to_owned());
        let addr_warn = validate_ssh_target(&SshTarget::new(&resolved)).err();
        let key_selected = t.key_associations.get(&srv_id).cloned().unwrap_or_default();

        let mode_btn = |id: &'static str, lbl: String, active: bool, target: ConnectAddressMode| {
            action_btn(
                id,
                lbl,
                if active { p.accent } else { p.text_muted },
                if active { p.accent_soft } else { p.surface_alt },
                if active { p.accent } else { p.border },
                true,
            )
            .on_press(move |app: &mut AppState| {
                app.terminal
                    .server_address_modes
                    .insert(srv_id, target.clone());
            })
        };

        remote_access_bar = remote_access_bar.child(
            card(&p)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            text("SSH Terminal & Local Keys")
                                .font(type_::LABEL)
                                .color(p.text),
                        )
                        .child(mode_btn(
                            "ssh-addr-public",
                            format!("Public ({pub_ip})"),
                            matches!(mode, ConnectAddressMode::Public),
                            ConnectAddressMode::Public,
                        ))
                        .child(mode_btn(
                            "ssh-addr-name",
                            format!("Name ({})", srv.name),
                            matches!(mode, ConnectAddressMode::Name),
                            ConnectAddressMode::Name,
                        ))
                        .child(mode_btn(
                            "ssh-addr-custom",
                            "Custom…".to_owned(),
                            matches!(mode, ConnectAddressMode::Custom(_)),
                            ConnectAddressMode::Custom(t.custom_host_edit.text.clone()),
                        ))
                        .child(el().grow(1.0))
                        .child(
                            primary_btn("btn-ssh-native", "Open in native terminal", &p).on_press(
                                move |app: &mut AppState| {
                                    app.terminal
                                        .pending_intents
                                        .push(AppIntent::OpenSsh(srv_id));
                                },
                            ),
                        )
                        .child(
                            secondary_btn("btn-rescue-vnc", "Open Out-of-Band Rescue VNC", &p)
                                .on_press(move |app: &mut AppState| {
                                    app.terminal
                                        .pending_intents
                                        .push(AppIntent::OpenConsole(srv_id));
                                }),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            text(format!(
                                "Resolved SSH address: {}",
                                if resolved.is_empty() {
                                    "none"
                                } else {
                                    &resolved
                                }
                            ))
                            .font(mono_style())
                            .color(p.text_muted),
                        )
                        .child(pill(
                            if key_selected.is_empty() {
                                "Key: SSH default".to_owned()
                            } else {
                                format!("Key: {key_selected}")
                            },
                            &p,
                        ))
                        .child(if let Some(w) = addr_warn {
                            badge(w, p.warning, p.warning_soft)
                        } else {
                            el()
                        }),
                ),
        );
    }

    // Opt-in session reopen banner (nothing connects until user clicks Reopen!)
    let reopen_banner = if !t.remembered_sessions.is_empty() {
        let count = t.remembered_sessions.len();
        Some(
            col()
                .key("ssh-reopen-banner")
                .w_full()
                .gap(6.0)
                .padding(10.0)
                .radius(radius::MD)
                .fill(p.info_soft)
                .border(1.0, p.accent)
                .child(
                    text("Reopen previous SSH tabs? Nothing connects until you choose Reopen. Keys resolve from this profile’s associations, then SSH defaults.")
                        .font(type_::LABEL)
                        .color(p.text)
                        .wrap(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            primary_btn("btn-reopen-confirm", format!("Reopen {count} sessions"), &p)
                                .on_press(|app: &mut AppState| {
                                    let _ = update(app, TerminalMsg::ReopenRemembered);
                                }),
                        )
                        .child(
                            secondary_btn("btn-reopen-dismiss", "Dismiss", &p).on_press(
                                |app: &mut AppState| {
                                    let _ = update(app, TerminalMsg::DismissReopen);
                                },
                            ),
                        ),
                ),
        )
    } else {
        None
    };

    // Embedded SSH toolbar
    let toolbar = row()
        .w_full()
        .gap(8.0)
        .px(10.0)
        .py(6.0)
        .center_y()
        .flex_wrap()
        .fill(p.surface)
        .border(1.0, p.border)
        .radius(radius::SM)
        .child(text("Embedded SSH").font(type_::LABEL).color(p.text))
        .child(
            secondary_btn("btn-term-connect-toggle", "+ Connect", &p).on_press(
                |app: &mut AppState| {
                    let _ = update(app, TerminalMsg::ToggleConnectBar);
                },
            ),
        )
        .child(
            action_btn(
                "btn-term-broadcast-toggle",
                "Broadcast",
                if t.broadcast_open {
                    Color::WHITE
                } else {
                    p.text
                },
                if t.broadcast_open {
                    p.accent
                } else {
                    p.surface_alt
                },
                if t.broadcast_open { p.accent } else { p.border },
                true,
            )
            .on_press(|app: &mut AppState| {
                let _ = update(app, TerminalMsg::ToggleBroadcast);
            }),
        )
        .child(
            action_btn(
                "btn-term-prefer-native",
                if t.prefer_native_terminal {
                    "☑ Prefer native terminal"
                } else {
                    "☐ Prefer native terminal"
                },
                p.text_muted,
                p.surface_alt,
                p.border,
                true,
            )
            .on_press(|app: &mut AppState| {
                let _ = update(app, TerminalMsg::TogglePreferNative);
            }),
        )
        .child(el().grow(1.0))
        .child(pill(
            format!(
                "{} active tab{}",
                t.tabs.len(),
                if t.tabs.len() == 1 { "" } else { "s" }
            ),
            &p,
        ));

    // Connect bar
    let connect_bar = if t.connect_bar_open && !t.broadcast_open {
        let srv_name = server.map(|s| s.name.clone()).unwrap_or_default();
        let srv_id = server.map(|s| s.id);
        let default_host = server.and_then(|s| t.resolve_host(s)).unwrap_or_default();
        Some(
            row()
                .key("term-connect-bar")
                .w_full()
                .gap(6.0)
                .padding(8.0)
                .center_y()
                .flex_wrap()
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .radius(radius::SM)
                .child(
                    text_input(&t.connect_user, mono_style())
                        .key("term-connect-user")
                        .label("SSH user")
                        .placeholder("root", p.text_dim)
                        .single_line()
                        .w(80.0)
                        .h(28.0)
                        .px(6.0)
                        .radius(radius::SM)
                        .fill(p.surface)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.terminal.connect_user),
                )
                .child(
                    text_input(&t.connect_host, mono_style())
                        .key("term-connect-host")
                        .label("SSH host")
                        .placeholder(
                            if default_host.is_empty() {
                                "203.0.113.10"
                            } else {
                                "server host"
                            },
                            p.text_dim,
                        )
                        .single_line()
                        .w(180.0)
                        .h(28.0)
                        .px(6.0)
                        .radius(radius::SM)
                        .fill(p.surface)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.terminal.connect_host),
                )
                .child(
                    text_input(&t.connect_port, mono_style())
                        .key("term-connect-port")
                        .label("SSH port")
                        .placeholder("22", p.text_dim)
                        .single_line()
                        .w(56.0)
                        .h(28.0)
                        .px(6.0)
                        .radius(radius::SM)
                        .fill(p.surface)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.terminal.connect_port),
                )
                .child(
                    primary_btn("btn-term-connect-submit", "Connect in BLDesk", &p).on_press(
                        move |app: &mut AppState| {
                            let host = if app.terminal.connect_host.text.trim().is_empty() {
                                default_host.clone()
                            } else {
                                app.terminal.connect_host.text.trim().to_owned()
                            };
                            if host.is_empty() {
                                app.terminal.last_error =
                                    Some("There is no SSH address to connect to.".to_owned());
                                return;
                            }
                            let user = if app.terminal.connect_user.text.trim().is_empty() {
                                "root".to_owned()
                            } else {
                                app.terminal.connect_user.text.trim().to_owned()
                            };
                            let port = app
                                .terminal
                                .connect_port
                                .text
                                .trim()
                                .parse::<u16>()
                                .unwrap_or(22);
                            let key = srv_id
                                .and_then(|id| app.terminal.key_associations.get(&id).cloned())
                                .or_else(|| {
                                    let k = app.terminal.connect_key.text.trim();
                                    (!k.is_empty()).then(|| k.to_owned())
                                });
                            let _ = app.terminal.open_ssh_tab(
                                srv_id,
                                if srv_name.is_empty() {
                                    host.clone()
                                } else {
                                    srv_name.clone()
                                },
                                host,
                                user,
                                port,
                                key,
                            );
                        },
                    ),
                ),
        )
    } else {
        None
    };

    // Tab strip styled with BLDesk's dark #343a40 terminal chrome
    let mut tab_strip = row()
        .w_full()
        .gap(4.0)
        .px(6.0)
        .py(5.0)
        .radius(radius::SM)
        .fill(p.chrome_bg)
        .border(1.0, p.chrome_border)
        .scroll_x();
    for tab in &t.tabs {
        let tid = tab.id;
        let selected = t.active_tab_id == Some(tid) && !t.broadcast_open;
        let dot_color = if tab.exited {
            p.chrome_muted
        } else {
            p.success
        };
        tab_strip = tab_strip.child(
            row()
                .key(format!("ssh-tab-{tid}"))
                .gap(6.0)
                .px(10.0)
                .py(5.0)
                .center_y()
                .radius(5.0)
                .fill(if selected {
                    Color::srgb_u8(26, 29, 33)
                } else {
                    Color::WHITE.alpha(0.06)
                })
                .border(
                    1.0,
                    if selected {
                        p.brand_blue
                    } else {
                        p.chrome_divider
                    },
                )
                .child(el().size(7.0, 7.0).radius(3.5).fill(dot_color))
                .child(
                    el().role("tab")
                        .label(format!("{} · {}", tab.server_name, tab.status))
                        .cursor(Cursor::Pointer)
                        .on_press(move |app: &mut AppState| {
                            let _ = update(app, TerminalMsg::SelectTab(tid));
                        })
                        .child(
                            text(format!("{} · {}", tab.server_name, tab.status))
                                .font(type_::LABEL)
                                .color(if selected {
                                    p.chrome_text
                                } else {
                                    p.chrome_muted
                                }),
                        ),
                )
                .child(
                    el().role("button")
                        .label(format!("Close SSH {}", tab.server_name))
                        .cursor(Cursor::Pointer)
                        .px(3.0)
                        .on_press(move |app: &mut AppState| {
                            let _ = update(app, TerminalMsg::CloseTab(tid));
                        })
                        .child(text("×").font(type_::LABEL).color(p.chrome_muted)),
                ),
        );
    }

    // Main viewport: Broadcast panel OR active Terminal tab OR empty hint
    let body = if t.broadcast_open {
        broadcast::view_broadcast_panel(s, &p, cx)
    } else if let Some(tab) = t.active_tab() {
        let tid = tab.id;
        let rows = tab.model.build_grid_rows_cached(metrics);
        let history = tab.model.history_size();
        let offset = tab.model.display_offset();
        let visible_rows = tab.model.rows();
        let pane_h = (tab.last_pane_size[1] - PADDING_Y * 2.0).max(120.0);
        let total_lines = (history + usize::from(visible_rows)).max(1) as f32;
        let vis_frac = (f32::from(visible_rows) / total_lines).clamp(0.06, 1.0);
        let top_frac =
            ((history.saturating_sub(offset)) as f32 / total_lines).clamp(0.0, 1.0 - vis_frac);

        let mut search_bar = None;
        if tab.search_open {
            let (cur, total) = tab.model.search_count();
            let count_txt = if tab.model.search_query.is_empty() {
                "type to search".to_owned()
            } else if total == 0 {
                "No match".to_owned()
            } else {
                format!("{cur} / {total}")
            };
            search_bar = Some(
                row()
                    .key("terminal-search-bar")
                    .w_full()
                    .gap(8.0)
                    .px(10.0)
                    .py(5.0)
                    .center_y()
                    .fill(p.surface)
                    .border(1.0, p.border)
                    .child(
                        text_input(&tab.search_edit, mono_style())
                            .key("terminal-search-input")
                            .label("Find in terminal")
                            .single_line()
                            .align_y(Align::Center)
                            .w(200.0)
                            .h(26.0)
                            .px(6.0)
                            .radius(radius::SM)
                            .fill(term_bg)
                            .border(1.0, p.accent)
                            .color(term_fg)
                            .on_edit(move |app: &mut AppState| {
                                &mut app
                                    .terminal
                                    .tabs
                                    .iter_mut()
                                    .find(|x| x.id == tid)
                                    .expect("active tab")
                                    .search_edit
                            }),
                    )
                    .child(text(count_txt).font(mono_style()).color(p.text_muted))
                    .child(
                        secondary_btn("btn-term-find-prev", "Previous", &p).on_press(
                            move |app: &mut AppState| {
                                if let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid)
                                {
                                    let q = x.search_edit.text.clone();
                                    x.model.set_search_query(q);
                                    x.model.search_prev();
                                }
                            },
                        ),
                    )
                    .child(
                        secondary_btn("btn-term-find-next", "Find next", &p).on_press(
                            move |app: &mut AppState| {
                                if let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid)
                                {
                                    let q = x.search_edit.text.clone();
                                    x.model.set_search_query(q);
                                    x.model.search_next();
                                }
                            },
                        ),
                    )
                    .child(el().grow(1.0))
                    .child(secondary_btn("btn-term-find-close", "×", &p).on_press(
                        move |app: &mut AppState, tx: &mut Tx| {
                            if let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid) {
                                x.search_open = false;
                                x.model.clear_search();
                            }
                            tx.focus("terminal-grid", false);
                        },
                    )),
            );
        }

        let mut term_el = grid(tab.model.cols(), metrics.cell_w, metrics.cell_h, rows)
            .key("terminal-grid")
            .label(format!("SSH {}", tab.server_name))
            .focusable(true)
            .cursor(Cursor::Text)
            .color(term_fg)
            .ime_cursor()
            .on_drag(move |app: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid) else {
                    return;
                };
                let col_i = (drag.x / metrics.cell_w)
                    .floor()
                    .clamp(0.0, x.model.cols().saturating_sub(1) as f32)
                    as usize;
                let row_i = (drag.y / metrics.cell_h)
                    .floor()
                    .clamp(0.0, x.model.rows().saturating_sub(1) as f32)
                    as usize;
                let ty = match drag.clicks {
                    2 => SelectionType::Semantic,
                    n if n >= 3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                match drag.phase {
                    Phase::Down => {
                        tx.focus("terminal-grid", false);
                        x.drag_origin = Some((col_i, row_i));
                        x.model.start_selection(col_i, row_i, ty);
                    }
                    Phase::Move => x.model.update_selection(col_i, row_i),
                    Phase::Up => {
                        if !drag.cancelled {
                            x.model.update_selection(col_i, row_i);
                            if drag.clicks == 1 && x.drag_origin == Some((col_i, row_i)) {
                                x.model.clear_selection();
                            } else if let Some(txt) = x.model.selected_text() {
                                x.last_copied = txt.clone();
                                tx.copy(txt);
                            }
                        }
                        x.drag_origin = None;
                    }
                }
            });
        if let Some((cx_pos, cy_pos)) = tab.model.cursor_viewport_pos() {
            term_el = term_el.grid_caret(cx_pos, cy_pos).grid_caret_color(accent);
        }

        let scrollbar = el()
            .key("terminal-scrollbar")
            .w(SCROLLBAR_W)
            .h_full()
            .shrink()
            .fill(Color::srgba_u8(0, 0, 0, 45))
            .on_drag(move |app: &mut AppState, drag: &mut Drag, _tx: &mut Tx| {
                if let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid) {
                    let h = (x.last_pane_size[1] - PADDING_Y * 2.0).max(1.0);
                    let frac = (drag.y / h).clamp(0.0, 1.0);
                    let hist = x.model.history_size();
                    let target_offset = hist.saturating_sub((frac * hist as f32).round() as usize);
                    let delta = target_offset as i32 - x.model.display_offset() as i32;
                    x.model.scroll_lines(delta);
                }
            })
            .child(
                el().absolute(2.0, top_frac * pane_h)
                    .w(SCROLLBAR_W - 4.0)
                    .h((vis_frac * pane_h).max(24.0))
                    .radius(3.0)
                    .fill(if offset > 0 {
                        accent
                    } else {
                        Color::srgba_u8(0xad, 0xb5, 0xbd, 120)
                    }),
            );

        let pane = row()
            .key("terminal-pane")
            .w_full()
            .h(380.0)
            .fill(Color::srgb_u8(26, 29, 33))
            .border(1.0, p.chrome_border)
            .radius(radius::SM)
            .on_layout(move |app: &mut AppState, rect: [f32; 4]| {
                if rect[2] > 20.0
                    && rect[3] > 20.0
                    && let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid)
                {
                    x.recompute_grid_size(rect[2], rect[3], metrics);
                }
            })
            .on_wheel(move |app: &mut AppState, ev: WheelEvent, _tx: &mut Tx| {
                let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid) else {
                    return false;
                };
                let lines = if let Some(ticks) = ev.ticks {
                    (ticks * 3.0).round() as i32
                } else {
                    x.wheel_accum_px += ev.dy;
                    let step = metrics.cell_h.max(12.0);
                    let l = (x.wheel_accum_px / step).trunc() as i32;
                    x.wheel_accum_px -= l as f32 * step;
                    l
                };
                if lines != 0 {
                    x.model.scroll_lines(lines);
                    true
                } else {
                    false
                }
            })
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .min_h(0.0)
                    .h_full()
                    .px(PADDING_X)
                    .py(PADDING_Y)
                    .clip_soft(0.0)
                    .on_key_preview(move |app: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                        let Some(x) = app.terminal.tabs.iter_mut().find(|x| x.id == tid) else {
                            return false;
                        };
                        if is_search_shortcut(ev) {
                            x.search_open = true;
                            x.search_edit.set_selection(0, x.search_edit.text.len());
                            tx.focus("terminal-search-input", true);
                            return true;
                        }
                        if is_copy_shortcut(ev) {
                            if let Some(txt) = x.model.selected_text() {
                                x.last_copied = txt.clone();
                                tx.copy(txt);
                                return true;
                            }
                            return false;
                        }
                        if is_paste_shortcut(ev) {
                            tx.read_clipboard(move |app: &mut AppState, content, _tx| {
                                let txt = content.text();
                                if !txt.is_empty()
                                    && let Some(x) =
                                        app.terminal.tabs.iter_mut().find(|x| x.id == tid)
                                {
                                    let encoded = encode_paste(txt, x.model.mode());
                                    x.send_bytes(&encoded);
                                }
                            });
                            return true;
                        }
                        if ev.mods.shift && ev.key == Key::PageUp {
                            x.model.scroll_page_up();
                            return true;
                        }
                        if ev.mods.shift && ev.key == Key::PageDown {
                            x.model.scroll_page_down();
                            return true;
                        }
                        if let Some(bytes) = encode_key(ev, x.model.mode()) {
                            if !x.model.is_at_bottom() {
                                x.model.scroll_bottom();
                            }
                            x.send_bytes(&bytes);
                            return true;
                        }
                        false
                    })
                    .child(term_el),
            )
            .child(scrollbar);

        let mut tab_view = col().w_full().gap(4.0);
        if let Some(sb) = search_bar {
            tab_view = tab_view.child(sb);
        }
        tab_view = tab_view.child(pane);
        if tab.exited {
            let host = tab.host.clone();
            let user = tab.username.clone();
            let port = tab.port;
            let key = tab.key_path.clone();
            let name = tab.server_name.clone();
            let sid = tab.server_id;
            tab_view = tab_view.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .px(10.0)
                    .py(6.0)
                    .center_y()
                    .fill(p.surface_alt)
                    .border(1.0, p.border)
                    .child(
                        text(format!(
                            "SSH exited: {}",
                            tab.exit_code
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "unknown".to_owned())
                        ))
                        .font(type_::LABEL)
                        .color(p.text),
                    )
                    .child(
                        secondary_btn("btn-term-reconnect", "Reconnect", &p).on_press(
                            move |app: &mut AppState| {
                                app.terminal.close_tab(tid);
                                let _ = app.terminal.open_ssh_tab(
                                    sid,
                                    name.clone(),
                                    host.clone(),
                                    user.clone(),
                                    port,
                                    key.clone(),
                                );
                            },
                        ),
                    )
                    .child(
                        secondary_btn("btn-term-close-exited", "Close", &p).on_press(
                            move |app: &mut AppState| {
                                app.terminal.close_tab(tid);
                            },
                        ),
                    ),
            );
        }
        tab_view
    } else {
        card(&p).child(
            text("Open SSH here, from a server, or with `ssh <server>` in the palette. Tabs stay connected while you use other views. “Live” means the SSH process is running; authentication may still be required.")
                .font(type_::BODY)
                .color(p.text_muted)
                .wrap(),
        )
    };

    let mut root = col()
        .key("terminal-view")
        .w_full()
        .gap(10.0)
        .child(remote_access_bar);
    if let Some(rb) = reopen_banner {
        root = root.child(rb);
    }
    root = root.child(toolbar);
    if let Some(cb) = connect_bar {
        root = root.child(cb);
    }
    if let Some(err) = &t.last_error {
        root = root.child(crate::theme::error_banner("SSH error", Some(err), &p));
    }
    if !t.tabs.is_empty() {
        root = root.child(tab_strip);
    }
    root.child(body)
}
