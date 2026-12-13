mod arrangement;
mod arrive;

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
    Position, Status,
};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Page {
    Workspace,
    Devices,
    Pair,
    Settings,
    Diagnostics,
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
    page_changed_at: Option<f64>,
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
    capture_enabled: bool,
    emulation_enabled: bool,
    listen_port: u16,
    port_draft: String,
    fingerprint: String,
    authorized: Vec<(String, String)>,
    pair_code: Option<PairCode>,
    pairing_id: Option<u64>,
    pairing_reply_by: Option<Instant>,
    manual_host: String,
    manual_port: String,
    adding_manual_peer: bool,
    join_address: String,
    join_code: String,
    pending_authorization: Option<Authorization>,
    device_confirmation: Option<DeviceConfirmation>,
    authorization_name: String,
    light_theme: bool,
}

impl HopscotApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let palette = theme::Palette::hopscot(false);
        theme::install_style(&cc.egui_ctx, palette);
        let (request_tx, request_rx) = mpsc::channel();
        let (backend_tx, backend_rx) = mpsc::channel();
        start_backend(request_rx, backend_tx, cc.egui_ctx.clone());

        Self {
            palette,
            logo: brand::texture(&cc.egui_ctx),
            request_tx,
            backend_rx,
            connected: false,
            capabilities: FrontendCapabilities::default(),
            connection_error: None,
            page: Page::Workspace,
            shown_page: Page::Workspace,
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
            capture_enabled: false,
            emulation_enabled: false,
            listen_port: lan_mouse_ipc::DEFAULT_PORT,
            port_draft: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            fingerprint: String::new(),
            authorized: Vec::new(),
            pair_code: None,
            pairing_id: None,
            pairing_reply_by: None,
            manual_host: String::new(),
            manual_port: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            adding_manual_peer: false,
            join_address: String::new(),
            join_code: String::new(),
            pending_authorization: None,
            device_confirmation: None,
            authorization_name: "Computer".into(),
            light_theme: false,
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
                self.paused_outgoing.clear();
                self.outgoing_pause_started = None;
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.pairing_id = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.connection_error.get_or_insert_with(|| {
                    "Lost connection to the local Hopscot service. Reconnecting…".into()
                });
            }
            BackendMessage::Offline(error) => {
                self.connected = false;
                self.capabilities = FrontendCapabilities::default();
                self.paused_outgoing.clear();
                self.outgoing_pause_started = None;
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.pairing_id = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.connection_error = Some(format!("Local Hopscot service: {error}"));
            }
            BackendMessage::Event(event) => self.handle_event(event, ctx),
        }
    }

    fn handle_event(&mut self, event: FrontendEvent, ctx: &egui::Context) {
        match event {
            FrontendEvent::ClipboardStatus(_) | FrontendEvent::FileTransfer(_) => {}
            FrontendEvent::Capabilities(capabilities) => self.capabilities = capabilities,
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
                    match result {
                        Ok(address) => self.message = Some(format!("Paired with {address}")),
                        Err(error) => self.message = Some(error),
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
        egui::Panel::left("product_sidebar")
            .exact_size(240.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar())
                    .corner_radius(20)
                    .outer_margin(Margin::same(12))
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    brand::mark(ui, &self.logo);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("HOPSCOT")
                                .font(theme::bold(14.0))
                                .color(p.text()),
                        );
                        ui.label(
                            RichText::new("Input sharing")
                                .font(theme::regular(11.5))
                                .color(p.text_faint()),
                        );
                    });
                });
                ui.add_space(32.0);
                widgets::small_label(ui, "WORKSPACE", p);
                ui.add_space(8.0);
                for (page, title, icon) in [
                    (Page::Workspace, "Workspace", theme::glyph::MONITOR),
                    (Page::Devices, "Devices", theme::glyph::PLUS),
                    (Page::Settings, "Settings", theme::glyph::SETTINGS),
                    (Page::Diagnostics, "Diagnostics", theme::glyph::SETTINGS),
                ] {
                    let selected =
                        self.page == page || (page == Page::Devices && self.page == Page::Pair);
                    let response = widgets::sidebar_item(ui, title, icon, selected, p);
                    if response.clicked() {
                        self.page = page;
                    }
                    ui.add_space(4.0);
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    widgets::separator(ui, p);
                    ui.add_space(10.0);
                    let (label, color) = if !self.connected {
                        ("Service offline", p.text_faint())
                    } else if self.capture_enabled {
                        ("Ready to share input", Color32::from_rgb(75, 176, 112))
                    } else if self.emulation_enabled {
                        ("Receiving remote input", Color32::from_rgb(75, 176, 112))
                    } else {
                        ("Service connected", Color32::from_rgb(75, 176, 112))
                    };
                    ui.horizontal(|ui| {
                        ui.painter().circle_filled(
                            ui.cursor().min + Vec2::new(6.0, 10.0),
                            4.0,
                            color,
                        );
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(label)
                                .font(theme::semibold(12.0))
                                .color(p.text()),
                        );
                    });
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Keyboard + mouse over LAN")
                            .font(theme::regular(10.5))
                            .color(p.text_faint()),
                    );
                });
            });
    }

    fn topbar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        egui::Panel::top("product_topbar")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.chrome())
                    .corner_radius(20)
                    .outer_margin(Margin::same(12))
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        let title = match self.page {
                            Page::Workspace => "Workspace",
                            Page::Devices => "Your devices",
                            Page::Pair => "Pair a device",
                            Page::Settings => "Settings",
                            Page::Diagnostics => "Diagnostics",
                        };
                        ui.label(RichText::new(title).font(theme::bold(22.0)).color(p.text()));
                        ui.label(
                            RichText::new("One keyboard and mouse, across your computers")
                                .font(theme::regular(12.0))
                                .color(p.text_faint()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if self.light_theme { "Light" } else { "Dark" };
                        if widgets::chip(ui, label, true, p).clicked() {
                            self.light_theme = !self.light_theme;
                            self.palette = theme::Palette::hopscot(self.light_theme);
                            theme::install_style(ui.ctx(), self.palette);
                        }
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(if self.connected {
                                "CONNECTED"
                            } else {
                                "CONNECTING"
                            })
                            .font(theme::semibold(10.0))
                            .color(p.text_faint()),
                        );
                    });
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
        arrive::card(ui, palette, "arrangement", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.heading("Screen arrangement");
                let active = self
                    .devices
                    .values()
                    .filter(|device| device.state.active)
                    .count();
                ui.label(format!("{active} enabled"));
                if !self.paused_outgoing.is_empty() {
                    if ui
                        .add_enabled(
                            self.connected && self.outgoing_pause_started.is_none(),
                            egui::Button::new(if self.outgoing_pause_started.is_some() {
                                "Pausing…"
                            } else {
                                "Resume outgoing sharing"
                            }),
                        )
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
                        .add_enabled(self.connected, egui::Button::new("Pause outgoing sharing"))
                        .clicked()
                {
                    let active: Vec<_> = self
                        .devices
                        .iter()
                        .filter_map(|(&handle, device)| device.state.active.then_some(handle))
                        .collect();
                    self.paused_outgoing.extend(active.iter().copied());
                    self.outgoing_pause_started = Some(Instant::now());
                    ui.ctx().request_repaint_after(Duration::from_secs(3));
                    for handle in active {
                        self.request(FrontendRequest::Activate(handle, false));
                    }
                }
            });
            ui.label("Drag a computer to an edge, or choose an edge below.");
            if self.connected && !self.capabilities.alignment_offsets {
                ui.label("Alignment offsets require the matching Hopscot service.");
            }
            ui.add_space(8.0);

            let screens: Vec<_> = self
                .devices
                .iter()
                .map(|(&handle, device)| {
                    let placement = self
                        .arrangement_draft
                        .filter(|draft| draft.0 == handle)
                        .map_or_else(|| Self::placement(device), |draft| draft.2);
                    arrangement::Screen {
                        handle,
                        placement,
                        name: device
                            .config
                            .hostname
                            .as_deref()
                            .unwrap_or("Unnamed device"),
                        status: if device.state.alive {
                            "Reachable"
                        } else if device.state.active {
                            "Enabled"
                        } else {
                            "Paused"
                        },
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
                &screens,
                self.selected,
                editable,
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
                                ui.add(
                                    egui::Slider::new(&mut placement.offset, -1.0..=1.0)
                                        .step_by(0.01)
                                        .text("Alignment"),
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
                    if ui
                        .add_enabled(
                            self.connected
                                && self.arrangement_sent_at.is_none()
                                && !unavailable
                                && !occupied
                                && (self.capabilities.alignment_offsets
                                    || placement.offset == original.offset),
                            egui::Button::new("Apply"),
                        )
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
                        .add_enabled(
                            self.arrangement_sent_at.is_none(),
                            egui::Button::new("Revert"),
                        )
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

    fn devices_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Configured devices")
                    .font(theme::bold(17.0))
                    .color(p.text()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::pill(ui, "Add device", Some(theme::glyph::PLUS), true, p).clicked() {
                    self.page = Page::Pair;
                }
            });
        });
        ui.add_space(14.0);
        if self.devices.is_empty() {
            arrive::card(ui, p, "devices-empty", 0, |ui| {
                ui.heading("No configured devices");
                ui.label("Pair another computer to share your keyboard and mouse.");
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
        if ui.button("Back to devices").clicked() {
            self.page = Page::Devices;
            return;
        }
        if !self.capabilities.pairing_codes {
            ui.label(if self.connected {
                "Pairing codes require the matching Hopscot service."
            } else {
                "Connect to the Hopscot service to pair a device."
            });
            if self.connected && ui.button("Open fingerprint settings").clicked() {
                self.page = Page::Settings;
            }
            self.manual_peer_form(ui);
            return;
        }
        ui.vertical(|ui| {
            arrive::card(ui, p, "pair-create", 0, |ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(360.0);
                    ui.label(RichText::new("Create a pairing code").font(theme::bold(17.0)).color(p.text()));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Show a temporary code here, then enter it on the computer you want to pair.").font(theme::regular(12.0)).color(p.text_dim()));
                    ui.add_space(14.0);
                    let can_start = self.connected && self.pairing_id.is_none();
                    if ui.add_enabled_ui(can_start, |ui| {
                        widgets::pill(ui, "Generate code", Some(theme::glyph::PLUS), true, p)
                    }).inner.clicked() {
                        let id = lan_mouse_ipc::pairing_request_id();
                        self.pairing_id = Some(id);
                        self.pairing_reply_by = Some(Instant::now() + Duration::from_secs(5));
                        self.request(FrontendRequest::HostPairing { id, port: lan_mouse_ipc::DEFAULT_PAIRING_PORT });
                    }
                    if let Some(code) = &self.pair_code {
                        let remaining = code.expires_at.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            ui.label("This code has expired.");
                        } else {
                            ui.ctx().request_repaint_after(remaining.min(Duration::from_secs(1)));
                            let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
                            ui.add_space(16.0);
                            ui.label(RichText::new(&code.code).font(FontId::monospace(34.0)).strong().color(p.accent));
                            ui.label(format!("Expires in {seconds} seconds"));
                            ui.label(format!("Port {} · {}", code.port, code.ips.iter().map(ToString::to_string).collect::<Vec<_>>().join(" · ")));
                        }
                    }
                    if let Some(id) = self.pairing_id
                        && widgets::pill(ui, "Cancel pairing", Some(theme::glyph::X), false, p).clicked()
                    {
                        self.request(FrontendRequest::CancelPairing { id });
                        self.pairing_id = None;
                        self.pairing_reply_by = None;
                        self.pair_code = None;
                        self.message = None;
                    }
                });
            });
            ui.add_space(14.0);
            arrive::card(ui, p, "pair-join", 1, |ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(360.0);
                    ui.label(RichText::new("Join a computer").font(theme::bold(17.0)).color(p.text()));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Enter the address and temporary code shown on the other computer.").font(theme::regular(12.0)).color(p.text_dim()));
                    ui.add_space(14.0);
                    ui.label(RichText::new("Address").font(theme::regular(11.0)).color(p.text_dim()));
                    ui.add(egui::TextEdit::singleline(&mut self.join_address).hint_text("192.168.1.20:4243").desired_width(280.0));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Six-digit code").font(theme::regular(11.0)).color(p.text_dim()));
                    ui.add(egui::TextEdit::singleline(&mut self.join_code).hint_text("000000").desired_width(160.0).char_limit(6));
                    ui.add_space(14.0);
                    if ui.add_enabled_ui(self.connected && self.pairing_id.is_none(), |ui| {
                        widgets::pill(ui, "Pair", Some(theme::glyph::LINK), true, p)
                    }).inner.clicked() {
                        self.join();
                    }
                });
            });
        });
        ui.add_space(14.0);
        self.manual_peer_form(ui);
    }

    fn manual_peer_form(&mut self, ui: &mut egui::Ui) {
        if !self.capabilities.manual_peers {
            return;
        }
        egui::CollapsingHeader::new("Add by hostname or IP").show(ui, |ui| {
            ui.label("This adds a layout entry. You still need to verify the peer's fingerprint.");
            ui.horizontal_wrapped(|ui| {
                ui.label("Hostname or IP");
                ui.add(egui::TextEdit::singleline(&mut self.manual_host).desired_width(220.0));
                ui.label("Port");
                ui.add(egui::TextEdit::singleline(&mut self.manual_port).desired_width(65.0));
            });
            if ui
                .add_enabled(
                    self.connected && !self.adding_manual_peer,
                    egui::Button::new(if self.adding_manual_peer {
                        "Adding device…"
                    } else {
                        "Add to layout"
                    }),
                )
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
    }

    fn diagnostics_page(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        arrive::card(ui, p, "diagnostics", 0, |ui| {
            ui.heading("Service and input");
            let status = if self.connected {
                "Connected"
            } else {
                "Offline"
            };
            let input_status = |enabled| match (self.connected, enabled) {
                (false, _) => "Unavailable",
                (true, true) => "Enabled",
                (true, false) => "Inactive",
            };
            let capture = input_status(self.capture_enabled);
            let emulation = input_status(self.emulation_enabled);
            egui::Grid::new("diagnostic-status").show(ui, |ui| {
                for (label, value) in [
                    ("Local service", status),
                    ("Input capture", capture),
                    ("Remote input emulation", emulation),
                ] {
                    ui.label(label);
                    ui.label(value);
                    ui.end_row();
                }
            });
            if ui.button("Copy service status").clicked() {
                ui.ctx().copy_text(format!(
                    "Hopscot service: {status}\nInput capture: {capture}\nRemote input emulation: {emulation}"
                ));
            }
        });
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some(message) = self.message.clone() else {
            return;
        };
        egui::Area::new(egui::Id::unique("hopscot_notice"))
            .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-20.0, -20.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(self.palette.chrome())
                    .stroke(Stroke::new(1.0, self.palette.glass(0.1)))
                    .corner_radius(14)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_max_width(430.0);
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            if ui.small_button("×").clicked() {
                                self.message = None;
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(message)
                                        .font(theme::regular(12.0))
                                        .color(self.palette.text()),
                                )
                                .wrap(),
                            );
                        });
                    });
            });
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
            ui.set_max_width(525.0);
            ui.heading("Trust a computer");
            ui.label("Verify this fingerprint against the one displayed on the other computer before authorizing it.");
            ui.add_space(8.0);
            ui.label("Public key fingerprint");
            let input = match authorization {
                Authorization::Manual(value) => {
                    ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                    value.as_str()
                }
                Authorization::Incoming(value) => {
                    widgets::fingerprint(ui, value, self.palette.text());
                    value.as_str()
                }
            };
            let fingerprint = normalized_fingerprint(input);
            ui.label("Computer name");
            ui.text_edit_singleline(&mut self.authorization_name);
            if !input.trim().is_empty() && fingerprint.is_none() {
                ui.label("Enter a 32-byte SHA-256 fingerprint with colons between the bytes.");
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                if let Some(fingerprint) = fingerprint {
                    let name = self.authorization_name.trim();
                    let already_trusted = self.authorized.iter().any(|entry| entry.0 == fingerprint);
                    if already_trusted {
                        ui.label("This fingerprint is already trusted.");
                    } else if ui.add_enabled(self.connected && !name.is_empty(), egui::Button::new("Trust fingerprint")).clicked() {
                        request = Some(FrontendRequest::AuthorizeKey(name.to_owned(), fingerprint));
                        ui.close();
                    }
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let messages: Vec<_> = self.backend_rx.try_iter().collect();
        for message in messages {
            self.handle_message(message, &ctx);
        }
        if let Some(deadline) = self.pairing_reply_by {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.pairing_reply_by = None;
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
        let p = self.palette;
        Frame::new().fill(p.bg()).show(ui, |ui| {
            self.sidebar(ui);
            self.topbar(ui);
            let now = ctx.input(|i| i.time);
            if self.shown_page != self.page {
                self.shown_page = self.page;
                self.page_changed_at = Some(now);
            }
            arrive::page(&ctx, self.page_changed_at.unwrap_or_default());
            let t = self
                .page_changed_at
                .map_or(1.0, |start| theme::ease_out(((now - start) / 0.32) as f32));
            if t < 1.0 {
                ctx.request_repaint();
            }
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(p.bg())
                        .inner_margin(Margin::symmetric(28, 24)),
                )
                .show(ui, |ui| {
                    ui.multiply_opacity(0.15 + 0.85 * t);
                    egui::ScrollArea::vertical()
                        .id_salt(("product-page", self.page))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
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
                                Page::Devices => self.devices_page(ui),
                                Page::Pair => self.pair_page(ui),
                                Page::Settings => self.settings_page(ui),
                                Page::Diagnostics => self.diagnostics_page(ui),
                            }
                        });
                });
        });
        self.toast(&ctx);
        if self.device_confirmation.is_some() {
            self.device_confirmation(&ctx);
        } else {
            self.authorization_dialog(&ctx);
        }
        if !self.connected {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

fn start_backend(
    request_rx: Receiver<FrontendRequest>,
    event_tx: Sender<BackendMessage>,
    ctx: egui::Context,
) {
    let failure_tx = event_tx.clone();
    if let Err(error) = thread::Builder::new()
        .name("hopscot-ipc".into())
        .spawn(move || {
            loop {
                let (mut reader, mut writer) = match lan_mouse_ipc::try_connect() {
                    Ok(connection) => connection,
                    Err(error) => {
                        let _ = event_tx.send(BackendMessage::Offline(error.to_string()));
                        match request_rx.recv_timeout(Duration::from_secs(2)) {
                            Ok(_) | Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                };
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

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hopscot")
            .with_inner_size([1180.0, 760.0])
            .with_maximized(true)
            .with_min_inner_size([860.0, 600.0])
            .with_icon(brand::icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Hopscot",
        options,
        Box::new(|cc| Ok(Box::new(HopscotApp::new(cc)))),
    )
}
