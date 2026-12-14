#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod arrangement;
mod arrive;
mod clipboard_fixture;
mod design;
mod file_transfer;
mod titlebar;
mod tray;
mod tray_preview;
mod wheel;
mod window_state;
mod workspace_preview;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    net::{IpAddr, SocketAddr},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, RichText, Stroke, Vec2,
};
use hopscot_ui::{brand, theme, widgets};
use lan_mouse_ipc::{
    ClientConfig, ClientHandle, ClientState, FrontendCapabilities, FrontendEvent, FrontendRequest,
    Position, Status, TransferCommand,
};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Page {
    Workspace,
    Devices,
    Pair,
    Settings,
    Diagnostics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairTab {
    Share,
    Connect,
}

struct Device {
    config: ClientConfig,
    state: ClientState,
}

enum BackendMessage {
    Connected,
    Disconnected,
    Offline(String),
    Event(FrontendEvent),
}

struct PairCode {
    code: String,
    ips: Vec<IpAddr>,
    port: u16,
    expires_at: Instant,
}

#[derive(Clone)]
enum DeviceConfirmation {
    Remove(ClientHandle, ClientConfig),
    Revoke { name: String, fingerprint: String },
}

enum Authorization {
    Incoming(String),
    Manual(String),
}

struct HopscotApp {
    palette: theme::Palette,
    logo: egui::TextureHandle,
    request_tx: Sender<FrontendRequest>,
    backend_rx: Receiver<BackendMessage>,
    connected: bool,
    capabilities: FrontendCapabilities,
    connection_error: Option<String>,
    page: Page,
    shown_page: Page,
    page_changed_at: Option<Instant>,
    devices: BTreeMap<ClientHandle, Device>,
    paused_outgoing: BTreeSet<ClientHandle>,
    outgoing_pause_started: Option<Instant>,
    selected: Option<ClientHandle>,
    hostname: String,
    port: String,
    ips: String,
    arrangement_draft: Option<(ClientHandle, arrangement::Placement, arrangement::Placement)>,
    arrangement_drag: Option<arrangement::Drag>,
    crossing: Option<arrangement::Crossing>,
    arrangement_sent_at: Option<std::time::Instant>,
    message: Option<String>,
    toast_shown: Option<(String, Instant)>,
    capture_enabled: bool,
    emulation_enabled: bool,
    listen_port: u16,
    port_draft: String,
    fingerprint: String,
    authorized: Vec<(String, String)>,
    pair_code: Option<PairCode>,
    pairing_id: Option<u64>,
    pairing_reply_by: Option<Instant>,
    pending_host_regenerate: Option<u64>,
    manual_host: String,
    manual_port: String,
    adding_manual_peer: bool,
    join_address: String,
    join_code: String,
    join_digits: [String; 6],
    pair_tab: PairTab,
    selected_host_ip: usize,
    pending_authorization: Option<Authorization>,
    device_confirmation: Option<DeviceConfirmation>,
    authorization_name: String,
    light_theme: bool,
    crossing_design: design::Design,
    clipboard: clipboard_fixture::ClipboardFixture,
    clipboard_status: Option<clipboard_fixture::ClipboardState>,
    clipboard_error: Option<String>,
    clipboard_polled_at: Option<Instant>,
    file_transfer: file_transfer::FileTransferUi,
    last_theme_t: f32,
    sidebar_collapsed: bool,
    multi_monitor_preview: bool,
    peer_resolutions: BTreeMap<ClientHandle, arrangement::Resolution>,
    tray: Option<tray::TrayHandle>,
    close_mode: tray::CloseMode,
    quitting: bool,
    wheel: wheel::Glide,
    window_state: window_state::WindowState,
}

impl HopscotApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        initial_page: Page,
        window_state: window_state::WindowState,
    ) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let palette = theme::Palette::hopscot(true);
        theme::install_style(&cc.egui_ctx, palette);
        let (request_tx, request_rx) = mpsc::channel();
        let (backend_tx, backend_rx) = mpsc::channel();
        start_backend(request_rx, backend_tx, cc.egui_ctx.clone());
        let tray = match tray::TrayHandle::new(Some(cc.egui_ctx.clone())) {
            Ok(handle) => Some(handle),
            Err(err) => {
                eprintln!("hopscot-ui tray unavailable: {err}");
                None
            }
        };
        let close_mode = tray::CloseMode::load();

        Self {
            palette,
            logo: brand::texture(&cc.egui_ctx),
            request_tx,
            backend_rx,
            connected: false,
            capabilities: FrontendCapabilities::default(),
            connection_error: None,
            page: initial_page,
            shown_page: initial_page,
            page_changed_at: None,
            devices: BTreeMap::new(),
            paused_outgoing: BTreeSet::new(),
            outgoing_pause_started: None,
            selected: None,
            hostname: String::new(),
            port: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            ips: String::new(),
            arrangement_draft: None,
            arrangement_drag: None,
            crossing: None,
            arrangement_sent_at: None,
            message: None,
            toast_shown: None,
            capture_enabled: false,
            emulation_enabled: false,
            listen_port: lan_mouse_ipc::DEFAULT_PORT,
            port_draft: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            fingerprint: String::new(),
            authorized: Vec::new(),
            pair_code: None,
            pairing_id: None,
            pairing_reply_by: None,
            pending_host_regenerate: None,
            manual_host: String::new(),
            manual_port: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            adding_manual_peer: false,
            join_address: String::new(),
            join_code: String::new(),
            join_digits: Default::default(),
            pair_tab: PairTab::Share,
            selected_host_ip: 0,
            pending_authorization: None,
            device_confirmation: None,
            authorization_name: "Computer".into(),
            light_theme: true,
            crossing_design: design::Design::default(),
            clipboard: clipboard_fixture::ClipboardFixture::default(),
            clipboard_status: None,
            clipboard_error: None,
            clipboard_polled_at: None,
            file_transfer: file_transfer::FileTransferUi::default(),
            last_theme_t: 1.0,
            sidebar_collapsed: false,
            multi_monitor_preview: false,
            peer_resolutions: BTreeMap::new(),
            tray,
            close_mode,
            quitting: false,
            wheel: wheel::Glide::default(),
            window_state,
        }
    }

    fn request(&mut self, request: FrontendRequest) {
        if !self.connected {
            return;
        }
        if self.request_tx.send(request).is_err() {
            self.connected = false;
            self.connection_error = Some("The Hopscot service connection closed.".into());
        }
    }

    fn handle_message(&mut self, message: BackendMessage, ctx: &egui::Context) {
        match message {
            BackendMessage::Connected => {
                self.connected = true;
                self.connection_error = None;
                self.request(FrontendRequest::GetCapabilities);
            }
            BackendMessage::Disconnected => {
                self.connected = false;
                self.capabilities = FrontendCapabilities::default();
                self.clipboard_status = None;
                self.clipboard_error = None;
                self.clipboard_polled_at = None;
                self.file_transfer.reset_live_state();
                self.paused_outgoing.clear();
                self.outgoing_pause_started = None;
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.pairing_id = None;
                self.pending_host_regenerate = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.connection_error.get_or_insert_with(|| {
                    "Lost connection to the local Hopscot service. Reconnecting…".into()
                });
            }
            BackendMessage::Offline(error) => {
                self.connected = false;
                self.capabilities = FrontendCapabilities::default();
                self.clipboard_status = None;
                self.clipboard_error = None;
                self.clipboard_polled_at = None;
                self.file_transfer.reset_live_state();
                self.paused_outgoing.clear();
                self.outgoing_pause_started = None;
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.pairing_id = None;
                self.pending_host_regenerate = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.connection_error = Some(format!("Local Hopscot service: {error}"));
            }
            BackendMessage::Event(event) => self.handle_event(event, ctx),
        }
    }

    fn handle_event(&mut self, event: FrontendEvent, ctx: &egui::Context) {
        match event {
            FrontendEvent::FileTransfer(result) => {
                self.file_transfer.handle_command_result(result);
            }
            FrontendEvent::TransferUpdated {
                receiver,
                transfers,
            } => {
                self.file_transfer.apply_update(receiver, transfers);
            }
            FrontendEvent::Capabilities(capabilities) => {
                self.capabilities = capabilities;
                if capabilities.clipboard_sync {
                    self.request(FrontendRequest::GetClipboardStatus);
                    self.clipboard_polled_at = Some(Instant::now());
                }
                if capabilities.file_transfer {
                    self.request(FrontendRequest::GetTransferState);
                }
            }
            FrontendEvent::ClipboardStatus(result) => match result {
                Ok(status) => {
                    self.clipboard_status = Some(status.into());
                    self.clipboard_error = None;
                }
                Err(error) => {
                    self.clipboard_error = Some(error);
                }
            }
            FrontendEvent::ManualPeerAdded(result) => {
                self.adding_manual_peer = false;
                match result {
                    Ok((handle, config, state)) => {
                        self.devices.insert(handle, Device { config, state });
                        self.select_device(handle);
                        self.manual_host.clear();
                        self.manual_port = lan_mouse_ipc::DEFAULT_PORT.to_string();
                        self.page = Page::Devices;
                        self.message = Some(
                            "Device added. Verify its fingerprint before enabling sharing.".into(),
                        );
                    }
                    Err(error) => self.message = Some(error),
                }
            }
            FrontendEvent::Created(handle, config, state)
            | FrontendEvent::State(handle, config, state) => {
                self.devices.insert(handle, Device { config, state });
                if self.selected.is_none() {
                    self.select_device(handle);
                }
            }
            FrontendEvent::Enumerate(devices) => {
                self.devices = devices
                    .into_iter()
                    .map(|(handle, config, state)| (handle, Device { config, state }))
                    .collect();
                if self
                    .selected
                    .is_none_or(|handle| !self.devices.contains_key(&handle))
                {
                    self.selected = self.devices.keys().next().copied();
                    if let Some(handle) = self.selected {
                        self.select_device(handle);
                    }
                }
            }
            FrontendEvent::Deleted(handle) => {
                self.devices.remove(&handle);
                self.paused_outgoing.remove(&handle);
                if matches!(&self.device_confirmation, Some(DeviceConfirmation::Remove(target, _)) if *target == handle)
                {
                    self.device_confirmation = None;
                }
                if self.selected == Some(handle) {
                    self.selected = self.devices.keys().next().copied();
                    if let Some(next) = self.selected {
                        self.select_device(next);
                    }
                }
            }
            FrontendEvent::Error(error) => self.message = Some(error),
            FrontendEvent::CaptureStatus(status) => {
                self.capture_enabled = status == Status::Enabled
            }
            FrontendEvent::EmulationStatus(status) => {
                self.emulation_enabled = status == Status::Enabled
            }
            FrontendEvent::PortChanged(port, error) => {
                self.listen_port = port;
                self.port_draft = port.to_string();
                self.message = error;
            }
            FrontendEvent::PublicKeyFingerprint(fingerprint) => self.fingerprint = fingerprint,
            FrontendEvent::AuthorizedUpdated(keys) => {
                self.authorized = keys.into_iter().collect();
                self.authorized.sort_by(|a, b| a.0.cmp(&b.0));
            }
            FrontendEvent::PairingCode {
                id,
                code,
                ips,
                port,
                seconds,
            } => {
                if self.pairing_id == Some(id) {
                    self.pairing_reply_by = None;
                    self.pair_code = Some(PairCode {
                        code,
                        ips,
                        port,
                        expires_at: Instant::now()
                            + Duration::from_secs(
                                seconds.min(lan_mouse_ipc::PAIRING_CODE_LIFETIME_SECS),
                            ),
                    });
                }
            }
            FrontendEvent::PairingFinished { id, result } => {
                if self.pairing_id == Some(id) {
                    self.pairing_id = None;
                    self.pairing_reply_by = None;
                    self.pair_code = None;
                    let regenerate = self.pending_host_regenerate.take() == Some(id);
                    if regenerate && result.is_err() {
                        self.generate_pairing_code();
                    } else {
                        match result {
                            Ok(address) => self.message = Some(format!("Paired with {address}")),
                            Err(error) => self.message = Some(error),
                        }
                    }
                }
            }
            FrontendEvent::ConnectionAttempt { fingerprint } => {
                if self.pending_authorization.is_none() {
                    self.pending_authorization = Some(Authorization::Incoming(fingerprint));
                    self.authorization_name.clear();
                }
            }
            FrontendEvent::DeviceConnected { addr, .. } => {
                self.message = Some(format!("Device connected: {addr}"))
            }
            FrontendEvent::DeviceEntered { addr, pos, .. } => {
                self.message = Some(format!("Control entered from {addr} ({pos})"))
            }
            FrontendEvent::DeviceCrossing {
                pos,
                fraction,
                entering,
            } => {
                self.crossing = Some(arrangement::Crossing {
                    edge: pos,
                    fraction,
                    entering,
                    started: ctx.input(|input| input.time),
                });
            }
            FrontendEvent::IncomingDisconnected(addr) => {
                self.message = Some(format!("Device disconnected: {addr}"))
            }
            FrontendEvent::NoSuchClient(_) => {
                self.message = Some("That device no longer exists.".into())
            }
        }
        if self.arrangement_sent_at.is_some()
            && self.arrangement_draft.is_some_and(|(handle, _, expected)| {
                self.devices
                    .get(&handle)
                    .is_some_and(|device| Self::placement(device) == expected)
            })
        {
            self.arrangement_draft = None;
            self.arrangement_sent_at = None;
        }
        ctx.request_repaint();
    }

    fn select_device(&mut self, handle: ClientHandle) {
        self.selected = Some(handle);
        if let Some(device) = self.devices.get(&handle) {
            self.hostname = device.config.hostname.clone().unwrap_or_default();
            self.port = device.config.port.to_string();
            self.ips = device
                .config
                .fix_ips
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let raw_t = theme::anim_linear(
            ui.ctx(),
            "sidebar-collapse",
            if self.sidebar_collapsed { 1.0 } else { 0.0 },
            0.40,
        );
        let t = theme::ease_in_out(raw_t);
        let label_alpha = ((1.0 - t) * 1.5 - 0.5).clamp(0.0, 1.0);
        let collapsed = self.sidebar_collapsed;

        egui::Panel::left("product_sidebar")
            .exact_size(egui::lerp(244.0..=84.0, t))
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar())
                    .corner_radius(theme::SURFACE_RADIUS)
                    .outer_margin(Margin::same(12))
                    .inner_margin(Margin::symmetric(10, 16)),
            )
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 36.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if widgets::sidebar_button(ui, collapsed, p).clicked() {
                            self.sidebar_collapsed = !self.sidebar_collapsed;
                            ui.ctx().request_repaint();
                        }
                        if label_alpha > 0.01 {
                            ui.add_space(6.0);
                            ui.multiply_opacity(label_alpha);
                            brand::mark(ui, &self.logo);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("HOPSCOT")
                                        .font(theme::bold(17.5))
                                        .extra_letter_spacing(1.0)
                                        .color(p.text()),
                                )
                                .truncate(),
                            );
                        }
                    },
                );
                ui.add_space(22.0);
                if widgets::sidebar_cta(
                    ui,
                    "Pair device",
                    theme::glyph::LINK,
                    self.page == Page::Pair,
                    t,
                    p,
                )
                .clicked()
                {
                    self.page = Page::Pair;
                }
                ui.add_space(10.0);
                for (page, title, icon) in [
                    (Page::Workspace, "Workspace", theme::glyph::MONITOR),
                    (Page::Devices, "Devices", theme::glyph::USERS),
                    (Page::Settings, "Settings", theme::glyph::SETTINGS),
                    (Page::Diagnostics, "Diagnostics", theme::glyph::RADIO),
                ] {
                    let selected = self.page == page;
                    let response = widgets::sidebar_item(ui, title, icon, selected, t, p);
                    if response.clicked() {
                        self.page = page;
                    }
                    ui.add_space(4.0);
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let (label, color) = if !self.connected {
                        ("Service offline", p.text_faint())
                    } else if self.capture_enabled {
                        ("Ready to share input", Color32::from_rgb(75, 176, 112))
                    } else if self.emulation_enabled {
                        ("Receiving remote input", Color32::from_rgb(75, 176, 112))
                    } else {
                        ("Service connected", Color32::from_rgb(75, 176, 112))
                    };
                    let (status_rect, status_resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 28.0),
                        egui::Sense::hover(),
                    );
                    if t > 0.5 {
                        widgets::tooltip(status_resp, label);
                    }
                    ui.painter().circle_filled(
                        status_rect.left_center() + Vec2::new(20.0, 0.0),
                        4.5,
                        color,
                    );
                    if label_alpha > 0.01 {
                        ui.painter().with_clip_rect(status_rect).text(
                            status_rect.left_center() + Vec2::new(36.0, 0.0),
                            Align2::LEFT_CENTER,
                            label,
                            theme::semibold(12.0),
                            p.text().gamma_multiply(label_alpha),
                        );
                    }
                    ui.add_space(8.0);
                    widgets::separator(ui, p);
                    ui.add_space(8.0);
                    if widgets::theme_toggle_item(ui, self.light_theme, t, p).clicked() {
                        self.light_theme = !self.light_theme;
                        ui.ctx().request_repaint();
                    }
                });
            });
    }

    fn workspace(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        if let Some(sent_at) = self.arrangement_sent_at {
            let timeout = Duration::from_secs(3);
            if sent_at.elapsed() >= timeout {
                self.arrangement_sent_at = None;
                self.message = Some("The service did not confirm the layout.".into());
            } else {
                ui.ctx()
                    .request_repaint_after(timeout.saturating_sub(sent_at.elapsed()));
            }
        }
        if let Some(start) = self.outgoing_pause_started {
            let awaiting_state = self.paused_outgoing.iter().any(|handle| {
                self.devices
                    .get(handle)
                    .is_some_and(|device| device.state.active)
            });
            let remaining = Duration::from_secs(3).saturating_sub(start.elapsed());
            if !awaiting_state || remaining.is_zero() {
                self.outgoing_pause_started = None;
            } else {
                ui.ctx().request_repaint_after(remaining);
            }
        }
        ui.label(
            RichText::new("Workspace")
                .font(theme::bold(24.0))
                .color(palette.text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Arrange connected screens and control active input sharing.")
                .font(theme::regular(13.0))
                .color(palette.text_faint()),
        );
        ui.add_space(16.0);
        self.incoming_offer_banner(ui);

        let total = self.devices.len();
        let active = self
            .devices
            .values()
            .filter(|device| device.state.active)
            .count();
        let reachable = self
            .devices
            .values()
            .filter(|device| device.state.alive)
            .count();

        arrive::card(ui, palette, "workspace-status", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    let service_label = if !self.connected {
                        "Service offline"
                    } else if self.capture_enabled && self.emulation_enabled {
                        "Sharing & receiving ready"
                    } else if self.capture_enabled {
                        "Input capture ready"
                    } else if self.emulation_enabled {
                        "Remote emulation ready"
                    } else {
                        "Service connected"
                    };
                    ui.label(
                        RichText::new(service_label)
                            .font(theme::semibold(15.0))
                            .color(palette.text()),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{reachable} reachable · {active} enabled · {total} paired"
                        ))
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.paused_outgoing.is_empty() {
                        let pausing = self.outgoing_pause_started.is_some();
                        let label = if pausing {
                            "Pausing…"
                        } else {
                            "Resume sharing"
                        };
                        if ui
                            .add_enabled_ui(self.connected && !pausing, |ui| {
                                widgets::pill(ui, label, None, true, palette)
                            })
                            .inner
                            .clicked()
                        {
                            let targets = resume_targets(&self.devices, &self.paused_outgoing);
                            self.paused_outgoing.retain(|handle| {
                                self.devices
                                    .get(handle)
                                    .is_some_and(|device| !device.state.active)
                            });
                            for handle in targets {
                                self.request(FrontendRequest::Activate(handle, true));
                                self.paused_outgoing.remove(&handle);
                            }
                            if !self.paused_outgoing.is_empty() {
                                self.message = Some(
                                    "Some devices are still paused because their edges are occupied."
                                        .into(),
                                );
                            }
                        }
                    } else if active > 0
                        && ui
                            .add_enabled_ui(self.connected, |ui| {
                                widgets::pill(ui, "Pause sharing", None, false, palette)
                            })
                            .inner
                            .clicked()
                    {
                        let active_handles: Vec<_> = self
                            .devices
                            .iter()
                            .filter_map(|(&handle, device)| device.state.active.then_some(handle))
                            .collect();
                        self.paused_outgoing.extend(active_handles.iter().copied());
                        self.outgoing_pause_started = Some(Instant::now());
                        ui.ctx().request_repaint_after(Duration::from_secs(3));
                        for handle in active_handles {
                            self.request(FrontendRequest::Activate(handle, false));
                        }
                    }
                    if widgets::chip(
                        ui,
                        "Multi-monitor preview",
                        self.multi_monitor_preview,
                        palette,
                    )
                    .clicked()
                    {
                        self.multi_monitor_preview = !self.multi_monitor_preview;
                    }
                });
            });
        });

        ui.add_space(14.0);

        arrive::card(ui, palette, "arrangement", 1, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Screen arrangement")
                        .font(theme::bold(17.0))
                        .color(palette.text()),
                );
                if self.arrangement_draft.is_some() {
                    ui.label(
                        RichText::new("• Unsaved draft")
                            .font(theme::semibold(12.0))
                            .color(palette.accent),
                    );
                }
            });
            ui.label(
                RichText::new("Drag a peer tile to an edge, use arrow keys when selected, or edit controls below.")
                    .font(theme::regular(12.0))
                    .color(palette.text_dim()),
            );
            if self.connected && !self.capabilities.alignment_offsets {
                ui.label(
                    RichText::new("Alignment offsets require the matching Hopscot service.")
                        .font(theme::regular(11.5))
                        .color(palette.text_faint()),
                );
            }
            ui.add_space(8.0);

            let local_resolution = ui.ctx().input(|i| i.viewport().monitor_size).map_or(
                arrangement::Resolution::default(),
                |size| {
                    let ppp = ui.ctx().pixels_per_point();
                    arrangement::Resolution {
                        width: (size.x * ppp).round().max(640.0) as u32,
                        height: (size.y * ppp).round().max(480.0) as u32,
                    }
                },
            );
            let local_ip = format!("Port {}", self.listen_port);
            let connected_devices: Vec<(ClientHandle, &Device)> = self
                .devices
                .iter()
                .map(|(&handle, device)| (handle, device))
                .collect();
            let peer_ips: Vec<String> = connected_devices
                .iter()
                .map(|(_, device)| {
                    device
                        .state
                        .active_addr
                        .map(|addr| addr.ip().to_string())
                        .or_else(|| device.config.fix_ips.first().map(ToString::to_string))
                        .or_else(|| device.state.ips.iter().next().map(ToString::to_string))
                        .unwrap_or_else(|| "No IP".to_string())
                })
                .collect();
            let screens: Vec<_> = connected_devices
                .iter()
                .enumerate()
                .map(|(idx, &(handle, device))| {
                    let placement = self
                        .arrangement_draft
                        .filter(|draft| draft.0 == handle)
                        .map_or_else(|| Self::placement(device), |draft| draft.2);
                    let (status, kind) = if device.state.alive {
                        ("Reachable", arrangement::TileKind::Reachable)
                    } else if device.state.active {
                        ("Enabled", arrangement::TileKind::Enabled)
                    } else {
                        ("Paused", arrangement::TileKind::Paused)
                    };
                    let resolution = self
                        .peer_resolutions
                        .get(&handle)
                        .copied()
                        .unwrap_or_default();
                    arrangement::Screen {
                        handle,
                        index: idx + 2,
                        placement,
                        kind,
                        resolution,
                        name: device
                            .config
                            .hostname
                            .as_deref()
                            .unwrap_or("Unnamed device"),
                        ip: &peer_ips[idx],
                        status,
                    }
                })
                .collect();
            let editable = self.connected
                && self.arrangement_sent_at.is_none()
                && self
                    .arrangement_draft
                    .is_none_or(|draft| Some(draft.0) == self.selected);
            let (selected, edited) = arrangement::show(
                ui,
                palette,
                "This computer",
                &local_ip,
                local_resolution,
                &screens,
                self.selected,
                editable,
                self.multi_monitor_preview,
                &mut self.arrangement_drag,
                self.crossing,
            );
            if let Some(handle) = selected {
                self.select_device(handle);
            }
            if let Some((handle, placement)) = edited {
                self.stage_placement(handle, placement);
            }

            ui.add_space(10.0);
            if self.devices.is_empty() && self.arrangement_draft.is_none() {
                if ui.button("Pair a device").clicked() {
                    self.page = Page::Pair;
                }
                return;
            }
            let mut selected = self.selected;
            ui.horizontal_wrapped(|ui| {
                for (&handle, device) in &self.devices {
                    let name = device
                        .config
                        .hostname
                        .as_deref()
                        .unwrap_or("Unnamed device");
                    if widgets::device_choice(ui, name, selected == Some(handle)).clicked() {
                        selected = Some(handle);
                    }
                }
            });
            if let Some(handle) = selected.filter(|handle| Some(*handle) != self.selected) {
                self.select_device(handle);
            }
            if let Some(handle) = self.selected {
                let draft = self.arrangement_draft.filter(|draft| draft.0 == handle);
                if let Some(device) = self.devices.get(&handle) {
                    let mut placement =
                        draft.map_or_else(|| Self::placement(device), |draft| draft.2);
                    let before = placement;
                    let can_edit = self.connected
                        && self.arrangement_sent_at.is_none()
                        && self.arrangement_draft.is_none_or(|draft| draft.0 == handle);
                    let sharing = device.state.active;
                    ui.add_enabled_ui(can_edit, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Edge");
                            egui::ComboBox::from_id_salt("arrangement-edge")
                                .selected_text(position_name(position_index(placement.edge)))
                                .show_ui(ui, |ui| {
                                    for edge in [
                                        Position::Left,
                                        Position::Right,
                                        Position::Top,
                                        Position::Bottom,
                                    ] {
                                        ui.selectable_value(
                                            &mut placement.edge,
                                            edge,
                                            position_name(position_index(edge)),
                                        );
                                    }
                                });
                            ui.add_enabled_ui(self.capabilities.alignment_offsets, |ui| {
                                widgets::slider(
                                    ui,
                                    &mut placement.offset,
                                    -1.0..=1.0,
                                    "Alignment",
                                    palette,
                                );
                                ui.label(
                                    RichText::new(format!("{:+.0}%", placement.offset * 100.0))
                                        .font(theme::regular(12.0))
                                        .color(palette.text_dim()),
                                );
                                if ui.button("Center").clicked() {
                                    placement.offset = 0.0;
                                }
                            });
                        });
                    });
                    if placement != before {
                        self.stage_placement(handle, placement);
                    }
                    ui.add_space(6.0);
                    let current_res = self
                        .peer_resolutions
                        .get(&handle)
                        .copied()
                        .unwrap_or_default();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Display size (preview)")
                                .font(theme::regular(12.0))
                                .color(palette.text_dim()),
                        );
                        for (label, w, h) in [
                            ("1280×720", 1280, 720),
                            ("1920×1080", 1920, 1080),
                            ("1920×1200", 1920, 1200),
                            ("2560×1440", 2560, 1440),
                            ("3840×2160", 3840, 2160),
                        ] {
                            let res = arrangement::Resolution {
                                width: w,
                                height: h,
                            };
                            if widgets::chip(ui, label, current_res == res, palette).clicked() {
                                self.peer_resolutions.insert(handle, res);
                            }
                        }
                    });
                    if !sharing
                        && self.connected
                        && ui.button("Enable sharing for selected device").clicked()
                    {
                        self.request(FrontendRequest::Activate(handle, true));
                    }
                }
            }
            if let Some((handle, original, placement)) = self.arrangement_draft {
                let unavailable = self
                    .devices
                    .get(&handle)
                    .is_none_or(|device| Self::placement(device) != original);
                let occupied = self
                    .devices
                    .iter()
                    .any(|(&other, device)| other != handle && device.config.pos == placement.edge);
                if self.arrangement_sent_at.is_some() {
                    ui.label("Applying layout…");
                } else if unavailable {
                    ui.label("This device or its layout changed. Revert the draft to load the current layout.");
                } else if occupied {
                    ui.label("That edge already has a device. Choose a free edge.");
                } else {
                    ui.label("Unsaved layout change");
                }
                ui.horizontal(|ui| {
                    let apply_ready = self.connected
                        && self.arrangement_sent_at.is_none()
                        && !unavailable
                        && !occupied
                        && (self.capabilities.alignment_offsets
                            || placement.offset == original.offset);
                    if ui
                        .add_enabled_ui(apply_ready, |ui| {
                            widgets::pill(ui, "Apply", None, true, palette)
                        })
                        .inner
                        .clicked()
                    {
                        if placement.edge != original.edge {
                            self.request(FrontendRequest::UpdatePosition(handle, placement.edge));
                        }
                        if placement.offset != original.offset {
                            self.request(FrontendRequest::UpdateOffset(handle, placement.offset));
                        }
                        self.arrangement_sent_at = Some(std::time::Instant::now());
                        ui.ctx().request_repaint_after(Duration::from_secs(3));
                    }
                    if ui
                        .add_enabled_ui(self.arrangement_sent_at.is_none(), |ui| {
                            widgets::pill(ui, "Reset", None, false, palette)
                        })
                        .inner
                        .clicked()
                    {
                        self.arrangement_draft = None;
                    }
                });
            }
        });
    }

    fn placement(device: &Device) -> arrangement::Placement {
        arrangement::Placement {
            edge: device.config.pos,
            offset: device.config.offset,
        }
    }

    fn stage_placement(&mut self, handle: ClientHandle, mut placement: arrangement::Placement) {
        if self
            .arrangement_draft
            .is_some_and(|draft| draft.0 != handle)
        {
            return;
        }
        if let Some(device) = self.devices.get(&handle) {
            let original = self
                .arrangement_draft
                .map_or_else(|| Self::placement(device), |draft| draft.1);
            if !self.capabilities.alignment_offsets {
                placement.offset = original.offset;
            }
            self.arrangement_draft =
                (original != placement).then_some((handle, original, placement));
        }
    }

    fn peer_addr(device: &Device) -> Option<SocketAddr> {
        device
            .state
            .active_addr
            .or_else(|| {
                device
                    .config
                    .fix_ips
                    .first()
                    .map(|ip| SocketAddr::new(*ip, device.config.port))
            })
            .or_else(|| {
                device
                    .state
                    .ips
                    .iter()
                    .next()
                    .map(|ip| SocketAddr::new(*ip, device.config.port))
            })
    }

    fn incoming_offer_banner(&mut self, ui: &mut egui::Ui) {
        if !self.capabilities.file_transfer {
            return;
        }
        let offers: Vec<(String, String, String)> = self
            .file_transfer
            .incoming_offers()
            .into_iter()
            .map(|offer| {
                (
                    offer.id.clone(),
                    file_transfer::peer_label(&offer.peer, &self.authorized),
                    file_transfer::transfer_summary(offer),
                )
            })
            .collect();
        if offers.is_empty() {
            return;
        }
        let p = self.palette;
        let mut action: Option<(bool, String)> = None;
        let mut view_clicked = false;
        Frame::new()
            .fill(p.inset())
            .corner_radius(theme::SURFACE_RADIUS)
            .stroke(Stroke::new(1.0, p.accent.gamma_multiply(0.35)))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("INCOMING FILE OFFER")
                        .font(theme::semibold(10.5))
                        .color(p.accent),
                );
                for (idx, (id, peer, summary)) in offers.into_iter().enumerate() {
                    if idx > 0 {
                        widgets::separator(ui, p);
                    } else {
                        ui.add_space(6.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{peer} · {summary}"))
                                .font(theme::regular(12.5))
                                .color(p.text()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled_ui(self.connected, |ui| {
                                    widgets::pill(ui, "Decline", Some(theme::glyph::X), false, p)
                                })
                                .inner
                                .clicked()
                            {
                                action = Some((false, id.clone()));
                            }
                            if ui
                                .add_enabled_ui(self.connected, |ui| {
                                    widgets::pill(ui, "Accept", Some(theme::glyph::CHECK), true, p)
                                })
                                .inner
                                .clicked()
                            {
                                action = Some((true, id.clone()));
                            }
                            if widgets::pill(ui, "View", None, false, p).clicked() {
                                view_clicked = true;
                            }
                        });
                    });
                }
            });
        ui.add_space(14.0);
        if view_clicked {
            if self.selected.is_none()
                && let Some(&first) = self.devices.keys().next()
            {
                self.select_device(first);
            }
            self.page = Page::Devices;
        }
        if let Some((accept, id)) = action {
            let cmd = if accept {
                TransferCommand::Accept { id }
            } else {
                TransferCommand::Decline { id }
            };
            self.request(FrontendRequest::FileTransfer(cmd));
        }
    }

    fn devices_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Devices")
                        .font(theme::bold(24.0))
                        .color(p.text()),
                );
                ui.label(
                    RichText::new("Manage paired computers, input sharing, and per-device sync.")
                        .font(theme::regular(13.0))
                        .color(p.text_faint()),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::pill(ui, "Pair a device", Some(theme::glyph::LINK), true, p).clicked()
                {
                    self.page = Page::Pair;
                }
            });
        });
        ui.add_space(16.0);
        self.incoming_offer_banner(ui);
        if self.devices.is_empty() {
            arrive::card(ui, p, "devices-empty", 0, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("No configured devices")
                        .font(theme::bold(17.0))
                        .color(p.text()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Pair another computer with a 2-minute code to share your keyboard and mouse.")
                        .font(theme::regular(12.5))
                        .color(p.text_dim()),
                );
                ui.add_space(12.0);
                if widgets::pill(ui, "Pair a device", Some(theme::glyph::LINK), true, p).clicked()
                {
                    self.page = Page::Pair;
                }
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let mut selected = self.selected;
            let since = arrive::group(ui, "paired-device-row");
            for (seq, (&handle, device)) in self.devices.iter().enumerate() {
                let name = device
                    .config
                    .hostname
                    .as_deref()
                    .unwrap_or("Unnamed device");
                arrive::item(ui, since, seq, |ui| {
                    if widgets::device_choice(ui, name, selected == Some(handle)).clicked() {
                        selected = Some(handle);
                    }
                });
            }
            if let Some(handle) = selected.filter(|handle| Some(*handle) != self.selected) {
                self.select_device(handle);
            }
        });
        ui.add_space(14.0);
        if let Some(handle) = self.selected {
            self.device_detail(ui, handle);
        }
    }

    fn device_detail(&mut self, ui: &mut egui::Ui, handle: ClientHandle) {
        let p = self.palette;
        let Some(device) = self.devices.get(&handle) else {
            return;
        };
        let active = device.state.active;
        let alive = device.state.alive;
        let peer_addr = Self::peer_addr(device);
        let saved = device.config.clone();
        arrive::card(ui, p, "device-details", 0, |ui| {
            let name = saved.hostname.as_deref().unwrap_or("Device settings");
            ui.add(
                egui::Label::new(RichText::new(name).font(theme::bold(18.0)).color(p.text()))
                    .truncate(),
            )
            .on_hover_text(name);
            ui.label(
                RichText::new(if alive {
                    "Available on the network"
                } else {
                    "Waiting for this device"
                })
                .font(theme::regular(12.0))
                .color(p.text_dim()),
            );
            ui.horizontal_wrapped(|ui| {
                let mut sharing = active;
                let response = ui.add_enabled_ui(self.connected, |ui| {
                    widgets::switch(ui, &mut sharing, "Sharing", p)
                });
                if response.inner.changed() {
                    self.request(FrontendRequest::Activate(handle, sharing));
                }
                ui.label(
                    RichText::new(if active {
                        "Input sharing enabled"
                    } else {
                        "Input sharing paused"
                    })
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
                );
            });
            ui.add_space(18.0);
            ui.label(
                RichText::new("DEVICE")
                    .font(theme::semibold(10.0))
                    .color(p.text_faint()),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Name")
                            .font(theme::regular(11.0))
                            .color(p.text_dim()),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.hostname)
                            .hint_text("Computer name")
                            .desired_width(230.0),
                    );
                });
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Port")
                            .font(theme::regular(11.0))
                            .color(p.text_dim()),
                    );
                    ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(90.0));
                });
            });
            ui.add_space(10.0);
            ui.label(
                RichText::new("IP addresses (comma separated, optional when using a hostname)")
                    .font(theme::regular(11.0))
                    .color(p.text_dim()),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.ips)
                    .hint_text("192.168.1.20")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(14.0);
            if self.capabilities.clipboard_sync {
                if self
                    .clipboard_polled_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(1500))
                {
                    self.request(FrontendRequest::GetClipboardStatus);
                    self.clipboard_polled_at = Some(Instant::now());
                }
                ui.ctx().request_repaint_after(Duration::from_millis(1500));
                let action = self.clipboard.show_live(
                    ui,
                    handle,
                    peer_addr,
                    &self.authorized,
                    self.clipboard_status,
                    self.clipboard_error.as_deref(),
                    self.connected,
                    p,
                );
                match action {
                    Some(clipboard_fixture::ClipboardAction::Enable(fp, addr)) => {
                        self.request(FrontendRequest::SetClipboardPeer(Some((fp, addr))));
                    }
                    Some(clipboard_fixture::ClipboardAction::Disable) => {
                        self.request(FrontendRequest::SetClipboardPeer(None));
                    }
                    None => {}
                }
            } else {
                self.clipboard.show(ui, handle, alive, active, p);
            }
            ui.add_space(14.0);
            if let Some(cmd) = self.file_transfer.show(
                ui,
                file_transfer::FileTransferTarget {
                    handle,
                    peer_addr,
                    authorized: &self.authorized,
                    listen_port: self.listen_port,
                    connected: self.connected,
                    capable: self.capabilities.file_transfer,
                },
                p,
            ) {
                self.request(FrontendRequest::FileTransfer(cmd));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if widgets::pill(ui, "Save device", Some(theme::glyph::CHECK), true, p).clicked() {
                    self.save_device(handle);
                }
                if ui
                    .add_enabled(self.connected, egui::Button::new("Remove device"))
                    .clicked()
                {
                    self.device_confirmation = Some(DeviceConfirmation::Remove(handle, saved));
                }
            });
        });
    }

    fn save_device(&mut self, handle: ClientHandle) {
        let Ok(port) = self.port.parse::<u16>() else {
            self.message = Some("Port must be between 1 and 65535.".into());
            return;
        };
        if port == 0 {
            self.message = Some("Port must be between 1 and 65535.".into());
            return;
        }
        let mut ips = Vec::new();
        for value in self
            .ips
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            match value.parse::<IpAddr>() {
                Ok(ip) => ips.push(ip),
                Err(_) => {
                    self.message = Some(format!("Invalid IP address: {value}"));
                    return;
                }
            }
        }
        self.request(FrontendRequest::UpdateHostname(
            handle,
            Some(self.hostname.trim().to_owned()).filter(|name| !name.is_empty()),
        ));
        self.request(FrontendRequest::UpdatePort(handle, port));
        self.request(FrontendRequest::UpdateFixIps(handle, ips));
        self.request(FrontendRequest::SaveConfiguration);
        self.message = Some("Device settings saved.".into());
    }

    fn pair_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("Pair a device")
                .font(theme::bold(24.0))
                .color(p.text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Link two computers on your local network with a temporary 2-minute code.",
            )
            .font(theme::regular(13.5))
            .color(p.text_faint()),
        );
        ui.add_space(14.0);

        if !self.capabilities.pairing_codes {
            let max_w = ui.available_width().min(672.0);
            ui.vertical_centered(|ui| {
                ui.allocate_ui(Vec2::new(max_w, 0.0), |ui| {
                    arrive::card(ui, p, "pair-unavailable", 0, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(if self.connected {
                                "Pairing codes require the matching Hopscot service."
                            } else {
                                "Service offline — start the Hopscot service to pair devices."
                            })
                            .font(theme::semibold(14.0))
                            .color(p.text()),
                        );
                        if self.connected {
                            ui.add_space(8.0);
                            if widgets::pill(ui, "Open fingerprint settings", None, false, p)
                                .clicked()
                            {
                                self.page = Page::Settings;
                            }
                        }
                    });
                    ui.add_space(12.0);
                    self.manual_peer_form(ui);
                });
            });
            return;
        }

        let current_tab = match self.pair_tab {
            PairTab::Share => 0,
            PairTab::Connect => 1,
        };
        if let Some(next) = widgets::segmented_tabs(
            ui,
            "pair-mode-tabs",
            current_tab,
            &[
                ("Share", theme::glyph::MONITOR),
                ("Connect", theme::glyph::LINK),
            ],
            p,
        ) {
            arrive::restart_sections(ui.ctx());
            ui.ctx().request_repaint();
            self.pair_tab = if next == 0 {
                PairTab::Share
            } else {
                PairTab::Connect
            };
        }

        ui.add_space(14.0);

        let max_w = ui.available_width().min(672.0);
        ui.vertical_centered(|ui| {
            ui.allocate_ui(Vec2::new(max_w, 0.0), |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    match self.pair_tab {
                        PairTab::Share => self.pair_host_card(ui),
                        PairTab::Connect => self.pair_join_card(ui),
                    }
                    ui.add_space(12.0);
                    self.manual_peer_form(ui);
                });
            });
        });
    }

    fn generate_pairing_code(&mut self) {
        self.pair_code = None;
        self.selected_host_ip = 0;
        let id = lan_mouse_ipc::pairing_request_id();
        self.pairing_id = Some(id);
        self.pairing_reply_by = Some(Instant::now() + Duration::from_secs(5));
        self.request(FrontendRequest::HostPairing {
            id,
            port: lan_mouse_ipc::DEFAULT_PAIRING_PORT,
        });
    }

    fn pair_host_card(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let note = if self.connected {
            "The other computer can use this code for up to two minutes."
        } else {
            "Start the local Hopscot service to generate a code."
        };
        pair_card(ui, p, "pair-create", 0, note, |ui| {
            let active_code = self.pair_code.as_ref().and_then(|c| {
                let rem = c.expires_at.saturating_duration_since(Instant::now());
                (!rem.is_zero()).then_some((c, rem))
            });
            let is_active = active_code.is_some();

            ui.horizontal(|ui| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(icon_rect, 10.0, p.accent.gamma_multiply(0.14));
                widgets::icon_at(
                    ui,
                    icon_rect.center(),
                    theme::glyph::MONITOR,
                    17.0,
                    p.accent,
                );
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Share this computer")
                            .font(theme::bold(16.5))
                            .color(p.text()),
                    );
                    ui.label(
                        RichText::new("Host a pairing code")
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(is_active, |ui| {
                            widgets::pill(ui, "Share", Some(theme::glyph::COPY), false, p)
                        })
                        .inner
                        .clicked()
                        && let Some((code, _)) = active_code
                    {
                        let ip_str = code
                            .ips
                            .get(self.selected_host_ip)
                            .or_else(|| code.ips.first())
                            .map(|ip| SocketAddr::new(*ip, code.port).to_string())
                            .unwrap_or_else(|| format!("Port {}", code.port));
                        ui.ctx().copy_text(format!("{ip_str} · {}", code.code));
                        self.message = Some("Copied host address and pairing code.".into());
                    }
                });
            });

            ui.add_space(12.0);
            ui.label(
                RichText::new("Host IP address")
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(6.0);

            let (display_ip, extra_ips): (String, Vec<String>) = if let Some((code, _)) =
                active_code
            {
                let all: Vec<String> = code
                    .ips
                    .iter()
                    .map(|ip| SocketAddr::new(*ip, code.port).to_string())
                    .collect();
                let primary = all
                    .get(self.selected_host_ip)
                    .or_else(|| all.first())
                    .cloned()
                    .unwrap_or_else(|| format!("0.0.0.0:{}", code.port));
                (primary, all)
            } else {
                let ip = local_lan_ip()
                    .map(|ip| format!("{ip}:{}", lan_mouse_ipc::DEFAULT_PAIRING_PORT))
                    .unwrap_or_else(|| format!("0.0.0.0:{}", lan_mouse_ipc::DEFAULT_PAIRING_PORT));
                (ip, Vec::new())
            };

            Frame::new()
                .fill(p.inset())
                .corner_radius(theme::SURFACE_RADIUS)
                .stroke(Stroke::new(1.0, p.glass(0.10)))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let (net_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                net_rect,
                                8.0,
                                p.secondary_accent().gamma_multiply(0.18),
                            );
                            widgets::icon_at(
                                ui,
                                net_rect.center(),
                                theme::glyph::RADIO,
                                15.0,
                                p.secondary_accent(),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(&display_ip)
                                    .font(FontId::monospace(14.5))
                                    .color(p.text()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::pill(ui, "Copy IP", Some(theme::glyph::COPY), false, p)
                                    .clicked()
                                {
                                    ui.ctx().copy_text(display_ip.clone());
                                    self.message = Some(format!("Copied {display_ip}"));
                                }
                            });
                        },
                    );
                });

            if extra_ips.len() > 1 {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (idx, addr) in extra_ips.iter().enumerate() {
                        if widgets::chip(ui, addr, idx == self.selected_host_ip, p).clicked() {
                            self.selected_host_ip = idx;
                        }
                    }
                });
            }

            ui.add_space(12.0);
            ui.label(
                RichText::new("6-digit pairing code")
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(6.0);
            let code_str = active_code.map_or("", |(c, _)| c.code.as_str());
            widgets::digit_tiles_readonly(ui, code_str, p);

            ui.add_space(12.0);
            let active_t = theme::anim_bool(ui.ctx(), "pair-share-active", is_active, 0.28);
            if let Some((code, remaining)) = active_code {
                ui.ctx()
                    .request_repaint_after(remaining.min(Duration::from_millis(250)));
                let mut regenerate = false;
                let mut cancel = false;
                let code_copy = code.code.clone();
                ui.scope(|ui| {
                    ui.multiply_opacity(active_t);
                    ui.vertical_centered(|ui| {
                        ui.horizontal(|ui| {
                            let gap_w = (ui.available_width() - 362.0).max(0.0) / 2.0;
                            ui.add_space(gap_w);
                            if widgets::pill(ui, "Copy code", Some(theme::glyph::COPY), false, p)
                                .clicked()
                            {
                                ui.ctx().copy_text(code_copy);
                                self.message = Some("Pairing code copied.".into());
                            }
                            if widgets::pill(
                                ui,
                                "Regenerate code",
                                Some(theme::glyph::REPEAT),
                                false,
                                p,
                            )
                            .clicked()
                            {
                                regenerate = true;
                            }
                            cancel = widgets::pill(ui, "Cancel", Some(theme::glyph::X), false, p)
                                .clicked();
                        });
                    });

                    ui.add_space(8.0);
                    let secs = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
                    let mins = secs / 60;
                    let rem_secs = secs % 60;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Expires in")
                                .font(theme::regular(12.0))
                                .color(p.text_dim()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{mins:02}:{rem_secs:02}"))
                                    .font(FontId::monospace(12.5))
                                    .strong()
                                    .color(p.accent),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    let fraction = (remaining.as_secs_f32() / 120.0).clamp(0.0, 1.0);
                    let (bar_rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 6.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(bar_rect, 3.0, p.glass(0.10));
                    let fill_rect = egui::Rect::from_min_size(
                        bar_rect.min,
                        Vec2::new(bar_rect.width() * fraction, bar_rect.height()),
                    );
                    ui.painter().rect_filled(fill_rect, 3.0, p.accent);

                    if regenerate {
                        if let Some(old_id) = self.pairing_id {
                            self.pending_host_regenerate = Some(old_id);
                            self.pair_code = None;
                            self.pairing_reply_by = Some(Instant::now() + Duration::from_secs(5));
                            self.request(FrontendRequest::CancelPairing { id: old_id });
                            ui.ctx().request_repaint();
                        }
                    } else if cancel {
                        self.pending_host_regenerate = None;
                        if let Some(id) = self.pairing_id.take() {
                            self.request(FrontendRequest::CancelPairing { id });
                        }
                        self.pairing_reply_by = None;
                        self.pair_code = None;
                        self.message = None;
                    }
                });
            } else {
                ui.vertical_centered(|ui| {
                    if let Some(id) = self.pairing_id {
                        ui.label(
                            RichText::new(if self.pending_host_regenerate.is_some() {
                                "Regenerating pairing code…"
                            } else {
                                if self.pair_code.is_some() {
                                    "Pairing code expired."
                                } else {
                                    "Requesting code from service…"
                                }
                            })
                            .font(theme::regular(12.5))
                            .color(p.text_dim()),
                        );
                        ui.add_space(8.0);
                        if widgets::pill(ui, "Cancel", Some(theme::glyph::X), false, p).clicked() {
                            self.pending_host_regenerate = None;
                            self.request(FrontendRequest::CancelPairing { id });
                            self.pairing_id = None;
                            self.pairing_reply_by = None;
                        }
                    } else if ui
                        .add_enabled_ui(self.connected, |ui| {
                            widgets::pill(ui, "Generate code", Some(theme::glyph::PLUS), true, p)
                        })
                        .inner
                        .clicked()
                    {
                        self.generate_pairing_code();
                        ui.ctx().request_repaint();
                    }
                });
            }
        });
    }

    fn pair_join_card(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let note = if self.connected {
            "Both computers must be on the same local network."
        } else {
            "Start the local Hopscot service to connect."
        };
        pair_card(ui, p, "pair-join", 1, note, |ui| {
            ui.horizontal(|ui| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    icon_rect,
                    10.0,
                    p.secondary_accent().gamma_multiply(0.16),
                );
                widgets::icon_at(
                    ui,
                    icon_rect.center(),
                    theme::glyph::LINK,
                    17.0,
                    p.secondary_accent(),
                );
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Connect to another computer")
                            .font(theme::bold(16.5))
                            .color(p.text()),
                    );
                    ui.label(
                        RichText::new("Join with code")
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (badge_rect, _) =
                        ui.allocate_exact_size(Vec2::new(48.0, 24.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        badge_rect,
                        12.0,
                        p.secondary_accent().gamma_multiply(0.16),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        Align2::CENTER_CENTER,
                        "LAN",
                        theme::semibold(11.0),
                        p.secondary_accent(),
                    );
                });
            });

            ui.add_space(12.0);
            ui.label(
                RichText::new("Host address")
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(6.0);
            let host_id = egui::Id::unique("pair-join-host");
            let host_focused = ui.ctx().memory(|m| m.has_focus(host_id));
            Frame::new()
                .fill(p.inset())
                .corner_radius(theme::SURFACE_RADIUS)
                .stroke(Stroke::new(
                    if host_focused { 1.5 } else { 1.0 },
                    if host_focused {
                        p.accent
                    } else {
                        p.glass(0.10)
                    },
                ))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let (net_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                net_rect,
                                8.0,
                                p.secondary_accent().gamma_multiply(0.18),
                            );
                            widgets::icon_at(
                                ui,
                                net_rect.center(),
                                theme::glyph::RADIO,
                                15.0,
                                p.secondary_accent(),
                            );
                            ui.add_space(8.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.join_address)
                                    .id(host_id)
                                    .frame(Frame::NONE)
                                    .align(Align2::LEFT_CENTER)
                                    .font(FontId::monospace(14.5))
                                    .text_color(p.text())
                                    .hint_text("192.168.1.42:4243")
                                    .desired_width(ui.available_width()),
                            );
                        },
                    );
                });

            ui.add_space(12.0);
            ui.label(
                RichText::new("6-digit pairing code")
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(6.0);
            let enter_pressed =
                widgets::otp_digit_inputs(ui, "pair-join-otp", &mut self.join_digits, p);
            self.join_code = self.join_digits.concat();

            ui.add_space(12.0);
            let joining = self.pairing_id.is_some() && self.pair_code.is_none();
            let mut trigger_connect = enter_pressed;
            ui.vertical_centered(|ui| {
                if ui
                    .add_enabled_ui(self.connected && self.pairing_id.is_none(), |ui| {
                        widgets::pill(
                            ui,
                            if joining { "Connecting…" } else { "Connect" },
                            Some(theme::glyph::LINK),
                            true,
                            p,
                        )
                    })
                    .inner
                    .clicked()
                {
                    trigger_connect = true;
                }
                if joining && let Some(id) = self.pairing_id {
                    ui.add_space(6.0);
                    if widgets::pill(ui, "Cancel", Some(theme::glyph::X), false, p).clicked() {
                        self.request(FrontendRequest::CancelPairing { id });
                        self.pairing_id = None;
                        self.pairing_reply_by = None;
                    }
                }
                ui.add_space(8.0);
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Button::new(
                            RichText::new("Verify prompt")
                                .font(theme::semibold(12.5))
                                .color(p.secondary_accent()),
                        )
                        .frame(false),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.pending_authorization = Some(Authorization::Manual(String::new()));
                    self.authorization_name.clear();
                }
            });
            if trigger_connect && self.connected && self.pairing_id.is_none() {
                self.join();
            }
        });
    }

    fn manual_peer_form(&mut self, ui: &mut egui::Ui) {
        if !self.capabilities.manual_peers {
            return;
        }
        let p = self.palette;
        arrive::card(ui, p, "pair-manual", 2, |ui| {
            ui.set_min_width(ui.available_width());
            egui::CollapsingHeader::new(
                RichText::new("Add manually by hostname or IP (advanced)")
                    .font(theme::semibold(13.0))
                    .color(p.text_dim()),
            )
            .show(ui, |ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Adds a layout entry without exchanging keys. You will still need to trust the peer's fingerprint in Settings.")
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Hostname or IP");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.manual_host)
                            .hint_text("workstation.local")
                            .desired_width(220.0),
                    );
                    ui.label("Port");
                    ui.add(egui::TextEdit::singleline(&mut self.manual_port).desired_width(72.0));
                });
                ui.add_space(8.0);
                if ui
                    .add_enabled_ui(self.connected && !self.adding_manual_peer, |ui| {
                        widgets::pill(
                            ui,
                            if self.adding_manual_peer {
                                "Adding device…"
                            } else {
                                "Add host"
                            },
                            Some(theme::glyph::PLUS),
                            false,
                            p,
                        )
                    })
                    .inner
                    .clicked()
                {
                    let host = self.manual_host.trim();
                    match self.manual_port.trim().parse::<u16>() {
                        Ok(port) if port > 0 && !host.is_empty() => {
                            self.adding_manual_peer = true;
                            self.request(FrontendRequest::AddManualPeer {
                                host: host.to_owned(),
                                port,
                            });
                        }
                        _ => {
                            self.message = Some(
                                "Enter a hostname or IP address and a port from 1 to 65535.".into(),
                            )
                        }
                    }
                }
            });
        });
    }

    fn join(&mut self) {
        let address = match self.join_address.parse::<SocketAddr>() {
            Ok(address) => address,
            Err(_) => {
                self.message =
                    Some("Enter an address with a port, for example 192.168.1.20:4243.".into());
                return;
            }
        };
        if self.join_code.len() != 6 || !self.join_code.chars().all(|c| c.is_ascii_digit()) {
            self.message = Some("The pairing code must contain six digits.".into());
            return;
        }
        let id = lan_mouse_ipc::pairing_request_id();
        self.pairing_id = Some(id);
        self.pairing_reply_by = Some(
            Instant::now() + Duration::from_secs(lan_mouse_ipc::PAIRING_ATTEMPT_TIMEOUT_SECS + 5),
        );
        self.request(FrontendRequest::JoinPairing {
            id,
            address,
            code: self.join_code.clone(),
        });
        self.message = Some("Pairing…".into());
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("Settings")
                .font(theme::bold(24.0))
                .color(p.text()),
        );
        ui.add_space(14.0);
        arrive::card(ui, p, "settings-appearance", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Appearance")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                let dark = widgets::chip(ui, "Dark", !self.light_theme, p);
                let light = widgets::chip(ui, "Light", self.light_theme, p);
                if dark.clicked() || light.clicked() {
                    self.light_theme = light.clicked();
                    ui.ctx().request_repaint();
                }
                let mut reduced = theme::reduced_motion(ui.ctx());
                if ui
                    .checkbox(&mut reduced, "Reduce interface motion")
                    .changed()
                {
                    theme::set_reduced_motion(ui.ctx(), reduced);
                }
            });
        });
        ui.add_space(14.0);
        arrive::card(ui, p, "settings-computer", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("This computer")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.add_space(12.0);
            ui.label(
                RichText::new("Input port")
                    .font(theme::regular(11.0))
                    .color(p.text_dim()),
            );
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.port_draft).desired_width(120.0));
                if widgets::pill(ui, "Apply port", None, true, p).clicked() {
                    match self.port_draft.parse::<u16>() {
                        Ok(port) if port > 0 => self.request(FrontendRequest::ChangePort(port)),
                        _ => self.message = Some("Choose a port from 1 to 65535.".into()),
                    }
                }
            });
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Public key fingerprint")
                        .font(theme::regular(11.0))
                        .color(p.text_dim()),
                );
                if !self.fingerprint.is_empty() && ui.button("Copy").clicked() {
                    ui.ctx().copy_text(self.fingerprint.clone());
                }
            });
            if self.fingerprint.is_empty() {
                ui.label("Waiting for service…");
            } else {
                widgets::fingerprint(ui, &self.fingerprint, p.text());
            }
        });
        ui.add_space(14.0);
        arrive::card(ui, p, "settings-authorized", 1, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Authorized computers")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.add_space(8.0);
            if ui
                .add_enabled(self.connected, egui::Button::new("Trust by fingerprint"))
                .clicked()
            {
                self.pending_authorization = Some(Authorization::Manual(String::new()));
                self.authorization_name.clear();
            }
            if self.authorized.is_empty() {
                ui.label(
                    RichText::new("No computers paired yet.")
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
            } else {
                let entries = self.authorized.clone();
                for (fingerprint, name) in entries {
                    ui.add_space(8.0);
                    widgets::separator(ui, p);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&name)
                                    .font(theme::semibold(13.0))
                                    .color(p.text()),
                            )
                            .wrap(),
                        );
                        if ui
                            .add_enabled(self.connected, egui::Button::new("Revoke"))
                            .clicked()
                        {
                            self.device_confirmation = Some(DeviceConfirmation::Revoke {
                                name,
                                fingerprint: fingerprint.clone(),
                            });
                        }
                    });
                    widgets::fingerprint(ui, &fingerprint, p.text_dim());
                }
            }
        });
        ui.add_space(14.0);
        arrive::card(ui, p, "settings-crossing-design", 3, |ui| {
            ui.set_min_width(ui.available_width());
            if self.crossing_design.show(ui, p) {
                self.message = Some(
                    "Copied crossing presets. Merge the crossing_effects tables into your config."
                        .into(),
                );
            }
        });
        ui.add_space(14.0);
        arrive::card(ui, p, "settings-window-tray", 4, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Window & System Tray")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Choose what happens when you close the Hopscot window. The system tray stays accessible in both modes.")
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::pill(
                    ui,
                    "Normal mode (Hide to tray)",
                    None,
                    self.close_mode == tray::CloseMode::NormalHideToTray,
                    p,
                )
                .clicked()
                {
                    self.close_mode = tray::CloseMode::NormalHideToTray;
                    self.close_mode.save();
                }
                if widgets::pill(
                    ui,
                    "Performance mode (Exit GUI on close)",
                    None,
                    self.close_mode == tray::CloseMode::PerformanceExitGui,
                    p,
                )
                .clicked()
                {
                    self.close_mode = tray::CloseMode::PerformanceExitGui;
                    self.close_mode.save();
                }
            });
            ui.add_space(6.0);
            let mode_note = match self.close_mode {
                tray::CloseMode::NormalHideToTray => {
                    "Normal mode keeps the window hidden for instant (~16 ms) reopen (~60-115 MiB combined RAM, ~0% idle CPU/GPU)."
                }
                tray::CloseMode::PerformanceExitGui => {
                    "Performance mode exits the GUI to free OpenGL memory and hands the tray to a lightweight headless tray process."
                }
            };
            ui.label(
                RichText::new(mode_note)
                    .font(theme::regular(11.5))
                    .color(p.text_faint()),
            );
        });
        ui.add_space(14.0);
        let active_peers = self.devices.values().filter(|d| d.state.active).count();
        let paused = !self.paused_outgoing.is_empty();
        let mut tray_action = None;
        arrive::card(ui, p, "settings-tray-mock", 5, |ui| {
            ui.set_min_width(ui.available_width());
            tray_action = tray_preview::show(
                ui,
                self.connected,
                paused,
                active_peers,
                self.capabilities.file_transfer,
                p,
            );
        });
        if let Some(action) = tray_action {
            self.handle_tray_action(action, ui.ctx());
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if self.quitting || self.tray.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some();
        if wayland || self.close_mode == tray::CloseMode::PerformanceExitGui {
            self.quitting = true;
            drop(self.tray.take());
            tray::spawn_headless_tray();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.window_state.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    fn handle_tray_action(&mut self, action: tray_preview::TrayAction, ctx: &egui::Context) {
        let paused = !self.paused_outgoing.is_empty();
        match action {
            tray_preview::TrayAction::TogglePause => {
                if !self.connected {
                    self.message = Some("Service offline — cannot toggle sharing.".into());
                } else if paused {
                    let targets = resume_targets(&self.devices, &self.paused_outgoing);
                    for handle in targets {
                        self.request(FrontendRequest::Activate(handle, true));
                        self.paused_outgoing.remove(&handle);
                    }
                } else {
                    let active_handles: Vec<_> = self
                        .devices
                        .iter()
                        .filter_map(|(&h, d)| d.state.active.then_some(h))
                        .collect();
                    self.paused_outgoing.extend(active_handles.iter().copied());
                    for handle in active_handles {
                        self.request(FrontendRequest::Activate(handle, false));
                    }
                }
            }
            tray_preview::TrayAction::SendFile => {
                if self.selected.is_none() {
                    let eligible = self
                        .devices
                        .iter()
                        .find(|(_, device)| {
                            Self::peer_addr(device)
                                .is_some_and(|addr| addr.is_ipv4() && addr.port() != 0)
                        })
                        .or_else(|| self.devices.iter().next())
                        .map(|(&handle, _)| handle);
                    if let Some(handle) = eligible {
                        self.select_device(handle);
                    }
                }
                self.page = Page::Devices;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            tray_preview::TrayAction::OpenHopscot => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            tray_preview::TrayAction::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn diagnostics_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("Diagnostics")
                .font(theme::bold(24.0))
                .color(p.text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Inspect daemon connectivity, input sharing, peer reachability, and portal permissions.")
                .font(theme::regular(13.0))
                .color(p.text_faint()),
        );
        ui.add_space(16.0);
        self.incoming_offer_banner(ui);

        let total = self.devices.len();
        let active = self.devices.values().filter(|d| d.state.active).count();
        let reachable = self.devices.values().filter(|d| d.state.alive).count();
        let paused_count = self.paused_outgoing.len();

        let daemon_status = if self.connected {
            "Connected"
        } else {
            "Daemon offline"
        };
        let sharing_status = if !self.connected {
            "Unavailable (daemon offline)"
        } else if paused_count > 0 {
            "Sharing paused"
        } else if active == 0 {
            "Idle (no enabled peers)"
        } else if self.capture_enabled {
            "Active (capture enabled)"
        } else {
            "Waiting for capture permission / activation"
        };
        let peer_status = if !self.connected {
            "Unavailable"
        } else if total == 0 {
            "No paired peers"
        } else if reachable == 0 {
            "Peer unreachable"
        } else {
            "Reachable"
        };
        let permissions_status = if !self.connected {
            "Cannot check while daemon offline"
        } else if self.capture_enabled && self.emulation_enabled {
            "Input capture & emulation granted"
        } else if !self.capture_enabled && !self.emulation_enabled {
            "Permissions / portal inactive (grant InputCapture or RemoteDesktop portal)"
        } else if !self.capture_enabled {
            "Input capture inactive (check Wayland InputCapture portal)"
        } else {
            "Remote emulation inactive (check portal / permissions)"
        };

        arrive::card(ui, p, "diagnostics", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Live status")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.add_space(10.0);
            egui::Grid::new("diagnostic-status")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .show(ui, |ui| {
                    for (label, value) in [
                        ("Daemon", daemon_status),
                        ("Local sharing", sharing_status),
                        ("Peers", peer_status),
                        ("Permissions & portals", permissions_status),
                    ] {
                        ui.label(
                            RichText::new(label)
                                .font(theme::semibold(13.0))
                                .color(p.text_dim()),
                        );
                        ui.label(
                            RichText::new(value)
                                .font(theme::regular(13.0))
                                .color(p.text()),
                        );
                        ui.end_row();
                    }
                });
            ui.add_space(10.0);
            ui.label(
                RichText::new(format!(
                    "Summary: {reachable} reachable · {active} enabled · {total} paired · {paused_count} paused"
                ))
                .font(theme::regular(12.0))
                .color(p.text_dim()),
            );
            if let Some(err) = &self.connection_error {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(err)
                        .font(theme::regular(12.0))
                        .color(p.accent),
                );
            }
            ui.add_space(12.0);
            if widgets::pill(ui, "Copy redacted diagnostics", Some(theme::glyph::COPY), true, p)
                .clicked()
            {
                let report = format!(
                    "Hopscot Diagnostics (redacted)\nDaemon: {daemon_status}\nLocal sharing: {sharing_status}\nPeers: {peer_status} ({reachable}/{active}/{total}, paused={paused_count})\nPermissions: {permissions_status}\nListen port: {}\nCapture: {}\nEmulation: {}",
                    self.listen_port, self.capture_enabled, self.emulation_enabled
                );
                ui.ctx().copy_text(report);
                self.message = Some("Copied redacted diagnostics.".into());
            }
        });
    }

    fn toast(&mut self, ctx: &egui::Context, now: Instant) {
        match (&self.message, &self.toast_shown) {
            (Some(msg), Some((shown_msg, _))) if msg == shown_msg => {}
            (Some(msg), _) => {
                self.toast_shown = Some((msg.clone(), now));
            }
            (None, _) => {
                self.toast_shown = None;
                return;
            }
        }
        let Some((msg, shown_at)) = self.toast_shown.clone() else {
            return;
        };
        let age = now.saturating_duration_since(shown_at).as_secs_f32();
        let hold = 3.6_f32;
        let fade_out = 0.4_f32;
        if age >= hold + fade_out {
            self.message = None;
            self.toast_shown = None;
            return;
        }
        let reduced = theme::reduced_motion(ctx);
        let enter = if reduced {
            1.0
        } else {
            theme::ease_out((age / 0.25).clamp(0.0, 1.0))
        };
        let exit = 1.0 - ((age - hold) / fade_out).clamp(0.0, 1.0);
        let t = if reduced { 1.0 } else { enter * exit };
        if !reduced && (enter < 1.0 || age >= hold) {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((hold - age).max(0.05)));
        }

        let screen = ctx.content_rect();
        let p = self.palette;
        let mut dismiss = false;
        egui::Area::new(egui::Id::unique("hopscot_toast"))
            .order(egui::Order::Tooltip)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(
                screen.center().x,
                screen.bottom() - 28.0 + 14.0 * (1.0 - t),
            ))
            .show(ctx, |ui| {
                ui.set_opacity(t);
                let resp = Frame::new()
                    .fill(p.menu())
                    .stroke(Stroke::new(1.0, p.glass(0.12)))
                    .corner_radius(theme::SURFACE_RADIUS)
                    .inner_margin(Margin::symmetric(18, 11))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 8],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(if p.light { 36 } else { 115 }),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.label(
                            RichText::new(&msg)
                                .font(theme::regular(13.5))
                                .color(p.text()),
                        );
                    })
                    .response;
                if resp.interact(egui::Sense::click()).clicked() {
                    dismiss = true;
                }
            });
        if dismiss {
            self.message = None;
            self.toast_shown = None;
        }
    }

    fn device_confirmation(&mut self, ctx: &egui::Context) {
        let Some(action) = self.device_confirmation.clone() else {
            return;
        };
        let (title, label, detail, request) = match action {
            DeviceConfirmation::Remove(handle, config) => {
                if !self
                    .devices
                    .get(&handle)
                    .is_some_and(|device| device.config == config)
                {
                    self.device_confirmation = None;
                    return;
                }
                let name = config.hostname.as_deref().unwrap_or("this computer");
                (
                    format!("Remove {name} from the layout?"),
                    "Remove from layout",
                    "This stops outgoing sharing to this layout entry. Any saved trust for the computer stays in Authorized computers.",
                    FrontendRequest::Delete(handle),
                )
            }
            DeviceConfirmation::Revoke { name, fingerprint } => {
                if !self.authorized.iter().any(|entry| entry.0 == fingerprint) {
                    self.device_confirmation = None;
                    return;
                }
                (
                    format!("Revoke trust for {name}?"),
                    "Revoke trust",
                    "Future connections using this fingerprint will need authorization again. An existing connection can remain open until it disconnects.",
                    FrontendRequest::RemoveAuthorizedKey(fingerprint),
                )
            }
        };
        let mut confirmed = false;
        let modal = widgets::dialog("device-confirmation", self.palette).show(ctx, |ui| {
            ui.set_max_width(390.0);
            ui.heading(title);
            ui.label(detail);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                if ui
                    .add_enabled(self.connected, egui::Button::new(label))
                    .clicked()
                {
                    confirmed = true;
                    ui.close();
                }
            });
        });
        if confirmed {
            self.request(request);
        }
        if confirmed || modal.should_close() {
            self.device_confirmation = None;
        }
    }

    fn authorization_dialog(&mut self, ctx: &egui::Context) {
        let Some(authorization) = self.pending_authorization.as_mut() else {
            return;
        };
        let mut request = None;
        let modal = widgets::dialog("authorize-computer", self.palette).show(ctx, |ui| {
            let p = self.palette;
            ui.set_max_width(500.0);
            ui.label(
                RichText::new("Verify computer fingerprint")
                    .font(theme::bold(18.0))
                    .color(p.text()),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Confirm this SHA-256 fingerprint matches the other computer before trusting it.")
                    .font(theme::regular(12.5))
                    .color(p.text_dim()),
            );
            ui.add_space(12.0);
            ui.label(
                RichText::new("SHA-256")
                    .font(theme::semibold(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(4.0);
            let input = match authorization {
                Authorization::Manual(value) => {
                    ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                    value.as_str()
                }
                Authorization::Incoming(value) => {
                    widgets::fingerprint(ui, value, p.text());
                    value.as_str()
                }
            };
            let fingerprint = normalized_fingerprint(input);
            ui.add_space(10.0);
            ui.label(
                RichText::new("Device name")
                    .font(theme::semibold(11.5))
                    .color(p.text_dim()),
            );
            ui.add_space(4.0);
            ui.add(egui::TextEdit::singleline(&mut self.authorization_name).desired_width(f32::INFINITY));
            if !input.trim().is_empty() && fingerprint.is_none() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Enter a 32-byte SHA-256 fingerprint with colons between the bytes.")
                        .font(theme::regular(11.5))
                        .color(p.accent),
                );
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if let Some(fingerprint) = fingerprint {
                    let name = self.authorization_name.trim();
                    let already_trusted = self.authorized.iter().any(|entry| entry.0 == fingerprint);
                    if already_trusted {
                        ui.label(
                            RichText::new("This fingerprint is already trusted.")
                                .font(theme::regular(12.0))
                                .color(p.text_dim()),
                        );
                    } else if ui
                        .add_enabled_ui(self.connected && !name.is_empty(), |ui| {
                            widgets::pill(ui, "Approve & Trust", None, true, p)
                        })
                        .inner
                        .clicked()
                    {
                        request = Some(FrontendRequest::AuthorizeKey(name.to_owned(), fingerprint));
                        ui.close();
                    }
                }
                if widgets::pill(ui, "Reject", None, false, p).clicked() {
                    ui.close();
                }
            });
        });
        let confirmed = request.is_some();
        if let Some(request) = request {
            self.request(request);
        }
        if confirmed || modal.should_close() {
            self.pending_authorization = None;
        }
    }
}

impl eframe::App for HopscotApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.window_state.save();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "windows")]
        titlebar::release_drag_button(ctx, raw);
        if !raw.focused || theme::reduced_motion(ctx) {
            self.wheel.stop();
            return;
        }
        let viewport_height = raw
            .screen_rect
            .map_or_else(|| ctx.content_rect().height(), |r| r.height());
        let time = raw
            .time
            .unwrap_or_else(|| ctx.input(|i| i.time) + f64::from(raw.predicted_dt));
        if self
            .wheel
            .filter(&mut raw.events, time, raw.predicted_dt, viewport_height)
        {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.input(|input| self.window_state.observe(input.viewport(), input.viewport_rect().size()));
        let messages: Vec<_> = self.backend_rx.try_iter().collect();
        for message in messages {
            self.handle_message(message, &ctx);
        }
        if self.capabilities.file_transfer {
            let dropped = ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                let added = self.file_transfer.add_dropped_files(&dropped);
                if added > 0 && self.page != Page::Devices {
                    self.message = Some(format!(
                        "Staged {added} dropped {} in File Transfer.",
                        if added == 1 { "path" } else { "paths" }
                    ));
                }
            }
        }
        if let Some(deadline) = self.pairing_reply_by {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.pairing_reply_by = None;
                self.pending_host_regenerate = None;
                self.pair_code = None;
                if let Some(id) = self.pairing_id.take() {
                    self.request(FrontendRequest::CancelPairing { id });
                }
                self.message = Some(
                    "The local Hopscot service did not report a pairing result. Check or restart the daemon on this computer.".into(),
                );
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        let raw_theme_t = theme::anim_linear(
            &ctx,
            "theme-mode",
            if self.light_theme { 1.0 } else { 0.0 },
            0.65,
        );
        let theme_t = theme::ease_in_out(raw_theme_t);
        if (theme_t - self.last_theme_t).abs() > 0.001 {
            self.last_theme_t = theme_t;
            self.palette = theme::Palette::hopscot_mix(theme_t);
            theme::install_style(&ctx, self.palette);
        }
        let active_peers = self.devices.values().filter(|d| d.state.active).count();
        let snapshot = tray::TraySnapshot {
            connected: self.connected,
            paused: !self.paused_outgoing.is_empty(),
            active_peers,
            file_transfer_capable: self.capabilities.file_transfer,
        };
        if let Some(tray_handle) = &mut self.tray {
            tray_handle.sync(snapshot);
        }
        while let Some(ev) = self.tray.as_ref().and_then(|t| t.poll()) {
            let mapped = match ev {
                tray::TrayEvent::TogglePause => tray_preview::TrayAction::TogglePause,
                tray::TrayEvent::SendFile => tray_preview::TrayAction::SendFile,
                tray::TrayEvent::OpenHopscot => tray_preview::TrayAction::OpenHopscot,
                tray::TrayEvent::Quit => tray_preview::TrayAction::Quit,
            };
            self.handle_tray_action(mapped, &ctx);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            self.handle_close_request(&ctx);
        }
        let p = self.palette;
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let window_radius = if maximized { 0 } else { theme::SURFACE_RADIUS };
        let window_stroke = if maximized {
            Stroke::NONE
        } else {
            Stroke::new(1.0, p.glass(0.10))
        };
        let now = Instant::now();
        Frame::new()
            .fill(p.bg())
            .corner_radius(window_radius)
            .stroke(window_stroke)
            .show(ui, |ui| {
                titlebar::drag_strip(ui, &ctx, frame);
                self.sidebar(ui);
                if self.shown_page != self.page {
                    self.wheel.stop();
                    self.shown_page = self.page;
                    self.page_changed_at = Some(now);
                }
                arrive::page(&ctx, self.page_changed_at);
                let t = self
                    .page_changed_at
                    .filter(|_| !theme::reduced_motion(&ctx))
                    .map_or(1.0, |start| {
                        theme::ease_out(
                            (now.saturating_duration_since(start).as_secs_f32() / 0.32)
                                .clamp(0.0, 1.0),
                        )
                    });
                if t < 1.0 {
                    ctx.request_repaint();
                }
                egui::CentralPanel::default()
                    .frame(
                        Frame::new()
                            .fill(Color32::TRANSPARENT)
                            .inner_margin(Margin::ZERO),
                    )
                    .show(ui, |ui| {
                        ui.add_space(36.0);
                        ui.multiply_opacity(0.15 + 0.85 * t);
                        egui::ScrollArea::vertical()
                            .id_salt(("product-page", self.page))
                            .animated(!theme::reduced_motion(&ctx))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                Frame::new().inner_margin(Margin::symmetric(28, 24)).show(
                                    ui,
                                    |ui| {
                                        ui.add_space(18.0 * (1.0 - t));
                                        if !self.connected {
                                            ui.label(
                                                RichText::new(
                                                    self.connection_error
                                                        .as_deref()
                                                        .unwrap_or("Connecting to Hopscot…"),
                                                )
                                                .font(theme::regular(12.0))
                                                .color(p.text_faint()),
                                            );
                                            ui.add_space(12.0);
                                        }
                                        match self.page {
                                            Page::Workspace => self.workspace(ui),
                                            Page::Pair => self.pair_page(ui),
                                            Page::Devices => self.devices_page(ui),
                                            Page::Settings => self.settings_page(ui),
                                            Page::Diagnostics => self.diagnostics_page(ui),
                                        }
                                    },
                                );
                            });
                    });
                if titlebar::draw(ui, &ctx, p) {
                    self.handle_close_request(&ctx);
                }
            });
        self.toast(&ctx, now);
        if self.device_confirmation.is_some() {
            self.device_confirmation(&ctx);
        } else {
            self.authorization_dialog(&ctx);
        }
    }
}

fn pair_card(
    ui: &mut egui::Ui,
    palette: theme::Palette,
    key: &'static str,
    index: usize,
    note: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    const HEIGHT: f32 = 440.0;
    const FOOTER: f32 = 50.0;
    arrive::card(ui, palette, key, index, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), HEIGHT),
            egui::Sense::hover(),
        );
        let body_rect =
            egui::Rect::from_min_max(rect.min, rect.right_bottom() - Vec2::new(0.0, FOOTER + 8.0));
        let footer_rect =
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - FOOTER), rect.max);
        let mut contents = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((key, "body"))
                .max_rect(body_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        contents.set_clip_rect(contents.clip_rect().intersect(body_rect));
        egui::ScrollArea::vertical()
            .id_salt(key)
            .animated(!theme::reduced_motion(ui.ctx()))
            .max_height(body_rect.height())
            .auto_shrink([false, false])
            .show(&mut contents, body);
        let mut footer = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((key, "footer"))
                .max_rect(footer_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        footer.set_clip_rect(footer.clip_rect().intersect(footer_rect));
        footer.painter().rect(
            footer_rect,
            theme::SURFACE_RADIUS,
            palette.inset(),
            Stroke::new(1.0, palette.glass(0.08)),
            egui::StrokeKind::Inside,
        );
        footer.add_space(14.0);
        footer.add(
            egui::Label::new(
                RichText::new(note)
                    .font(theme::regular(12.0))
                    .color(palette.text_dim()),
            )
            .wrap(),
        );
    });
}

fn start_backend(
    request_rx: Receiver<FrontendRequest>,
    event_tx: Sender<BackendMessage>,
    ctx: egui::Context,
) {
    let failure_tx = event_tx.clone();
    let failure_ctx = ctx.clone();
    if let Err(error) = thread::Builder::new()
        .name("hopscot-ipc".into())
        .spawn(move || {
            let mut last_connection_error = None;
            loop {
                let (mut reader, mut writer) = match lan_mouse_ipc::try_connect() {
                    Ok(connection) => connection,
                    Err(error) => {
                        let error = error.to_string();
                        if last_connection_error.as_ref() != Some(&error) {
                            last_connection_error = Some(error.clone());
                            if event_tx.send(BackendMessage::Offline(error)).is_err() {
                                return;
                            }
                            ctx.request_repaint();
                        }
                        match request_rx.recv_timeout(Duration::from_secs(2)) {
                            Ok(_) | Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                };
                last_connection_error = None;
                if event_tx.send(BackendMessage::Connected).is_err() {
                    return;
                }
                ctx.request_repaint();
                let reader_ctx = ctx.clone();
                let alive = Arc::new(AtomicBool::new(true));
                let reader_alive = Arc::clone(&alive);
                let reader_tx = event_tx.clone();
                let reader_thread = thread::spawn(move || {
                    while let Some(event) = reader.next_event() {
                        match event {
                            Ok(event) => {
                                if reader_tx.send(BackendMessage::Event(event)).is_err() {
                                    break;
                                }
                                reader_ctx.request_repaint();
                            }
                            Err(error) => {
                                let _ = reader_tx.send(BackendMessage::Offline(error.to_string()));
                                break;
                            }
                        }
                    }
                    reader_alive.store(false, Ordering::Release);
                    let _ = reader_tx.send(BackendMessage::Disconnected);
                    reader_ctx.request_repaint();
                });
                while alive.load(Ordering::Acquire) {
                    match request_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(request) => {
                            if let Err(error) = writer.request(request) {
                                let _ = event_tx.send(BackendMessage::Offline(error.to_string()));
                                alive.store(false, Ordering::Release);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                drop(writer);
                let _ = reader_thread.join();
                if event_tx.send(BackendMessage::Disconnected).is_err() {
                    return;
                }
                match request_rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
    {
        let _ = failure_tx.send(BackendMessage::Offline(format!(
            "Could not start Hopscot IPC worker: {error}"
        )));
        failure_ctx.request_repaint();
    }
}

fn normalized_fingerprint(input: &str) -> Option<String> {
    let input = input.trim();
    let mut bytes = input.split(':');
    ((0..32).all(|_| {
        bytes.next().is_some_and(|byte| {
            byte.len() == 2 && byte.bytes().all(|digit| digit.is_ascii_hexdigit())
        })
    }) && bytes.next().is_none())
    .then(|| input.to_ascii_lowercase())
}

fn resume_targets(
    devices: &BTreeMap<ClientHandle, Device>,
    paused: &BTreeSet<ClientHandle>,
) -> Vec<ClientHandle> {
    let mut occupied: HashSet<_> = devices
        .values()
        .filter_map(|device| device.state.active.then_some(device.config.pos))
        .collect();
    paused
        .iter()
        .copied()
        .filter(|handle| {
            devices
                .get(handle)
                .is_some_and(|device| !device.state.active && occupied.insert(device.config.pos))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_requires_exact_sha256_bytes() {
        let valid = ["AB"; 32].join(":");
        assert_eq!(
            normalized_fingerprint(&format!(" {valid} ")),
            Some(valid.to_lowercase())
        );
        for bad in [
            &valid[3..],
            "AA:BC",
            &format!("{valid}:"),
            &valid.replace("AB", "Ø"),
        ] {
            assert_eq!(normalized_fingerprint(bad), None);
        }
    }

    #[test]
    fn resume_preserves_active_edges_and_skips_removed_devices() {
        let peer = |pos, active| Device {
            config: ClientConfig {
                pos,
                ..Default::default()
            },
            state: ClientState {
                active,
                ..Default::default()
            },
        };
        let devices = BTreeMap::from([
            (0, peer(Position::Left, true)),
            (1, peer(Position::Left, false)),
            (2, peer(Position::Right, false)),
            (3, peer(Position::Right, false)),
            (4, peer(Position::Bottom, false)),
        ]);
        let paused = BTreeSet::from([1, 2, 3, 5]);
        assert_eq!(resume_targets(&devices, &paused), vec![2]);
    }
}

fn local_lan_ip() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let addr = socket.local_addr().ok()?.ip();
    (!addr.is_loopback()).then_some(addr)
}

fn position_name(index: usize) -> &'static str {
    ["Left", "Right", "Top", "Bottom"]
        .get(index)
        .copied()
        .unwrap_or("Right")
}

fn position_index(position: Position) -> usize {
    match position {
        Position::Left => 0,
        Position::Right => 1,
        Position::Top => 2,
        Position::Bottom => 3,
    }
}

fn ensure_daemon_running() {
    if lan_mouse_ipc::is_service_running() {
        return;
    }
    let daemon_name = if cfg!(windows) { "hopscot.exe" } else { "hopscot" };
    let daemon_path = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(daemon_name)))
        .filter(|candidate| candidate.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from(daemon_name));

    let mut cmd = std::process::Command::new(daemon_path);
    cmd.arg("daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Err(err) = cmd.spawn() {
        eprintln!("hopscot-ui could not auto-start daemon: {err}");
    }
}

fn main() -> eframe::Result {
    let mut args = std::env::args().skip(1);
    let mut tray_only = false;
    let mut initial_page = Page::Workspace;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tray" => tray_only = true,
            "--workspace-preview" => return workspace_preview::run(),
            "--page" => {
                if let Some(name) = args.next() {
                    initial_page = match name.as_str() {
                        "devices" => Page::Devices,
                        "pair" => Page::Pair,
                        "settings" => Page::Settings,
                        "diagnostics" => Page::Diagnostics,
                        _ => Page::Workspace,
                    };
                }
            }
            _ => {}
        }
    }
    if tray_only {
        ensure_daemon_running();
        tray::run_headless_tray();
        return Ok(());
    }

    ensure_daemon_running();
    let start_hidden = std::env::var("HOPSCOT_HIDDEN").ok().as_deref() == Some("1");
    let window_state = window_state::WindowState::load();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.github.revanthlol.Hopscot")
            .with_title("Hopscot")
            .with_decorations(false)
            .with_transparent(true)
            .with_visible(!start_hidden)
            .with_inner_size(window_state.normal_size)
            .with_maximized(window_state.maximized)
            .with_min_inner_size(window_state::MIN_SIZE)
            .with_icon(brand::icon()),
        ..Default::default()
    };
    eframe::run_native(
        "io.github.revanthlol.Hopscot",
        options,
        Box::new(move |cc| Ok(Box::new(HopscotApp::new(cc, initial_page, window_state)))),
    )
}
