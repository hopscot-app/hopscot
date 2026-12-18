#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod arrangement;
mod arrive;
mod clipboard_fixture;
mod design;
mod file_transfer;
mod titlebar;
mod tray;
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
    Status, TransferCommand,
};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Page {
    Devices,
    FileTransfers,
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
    lifetime: Duration,
}

#[derive(Clone)]
enum DeviceConfirmation {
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
    choose_start_page: bool,
    page_changed_at: Option<Instant>,
    devices: BTreeMap<ClientHandle, Device>,
    paused_outgoing: BTreeSet<ClientHandle>,
    selected: Option<ClientHandle>,
    live_devices: workspace_preview::live::LiveDevices,
    arrangement_draft: Option<(ClientHandle, arrangement::Placement, arrangement::Placement)>,
    crossing: Option<arrangement::Crossing>,
    arrangement_sent_at: Option<std::time::Instant>,
    layout_sync: BTreeMap<ClientHandle, lan_mouse_ipc::LayoutSyncOutcome>,
    workspace_local: Option<lan_mouse_ipc::WorkspaceRect>,
    workspace_peers: BTreeMap<ClientHandle, lan_mouse_ipc::WorkspaceRect>,
    workspace_pending: usize,
    workspace_saving: bool,
    reported_display: Option<(u32, u32)>,
    layout_sync_in_flight: BTreeSet<ClientHandle>,
    message: Option<String>,
    toast_shown: Option<(String, Instant)>,
    capture_enabled: bool,
    emulation_enabled: bool,
    capture_error: Option<String>,
    emulation_error: Option<String>,
    release_bind: Option<Vec<String>>,
    release_recording: Option<Vec<String>>,
    release_saving: bool,
    listen_port: u16,
    port_draft: String,
    port_request: Option<u16>,
    fingerprint: String,
    copied_fp_until: Option<Instant>,
    authorized: Vec<(String, String)>,
    pair_code: Option<PairCode>,
    pairing_hosts: Vec<SocketAddr>,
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
    crossing_sync: Option<lan_mouse_ipc::CrossingSyncSnapshot>,
    crossing_sync_polled_for: Option<Option<ClientHandle>>,
    effect_icons: workspace_preview::icons::IconCache,
    clipboard: clipboard_fixture::ClipboardControls,
    clipboard_status: Option<clipboard_fixture::ClipboardState>,
    clipboard_error: Option<String>,
    clipboard_polled_at: Option<Instant>,
    file_transfer: file_transfer::FileTransferUi,
    deferred_file_offers: BTreeSet<String>,
    last_theme_t: f32,
    sidebar_collapsed: bool,
    multi_monitor_preview: bool,
    tray: Option<tray::TrayHandle>,
    close_mode: tray::CloseMode,
    quitting: bool,
    wheel: wheel::Glide,
    window_state: window_state::WindowState,
    startup_window_fitted: bool,
}

impl HopscotApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        initial_page: Option<Page>,
        window_state: window_state::WindowState,
    ) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let light_theme = tray::load_ui_pref("light_theme").as_deref() != Some("false");
        let reduced_motion = tray::load_ui_pref("reduced_motion").as_deref() == Some("true");
        let palette = theme::Palette::hopscot(light_theme);
        theme::install_style(&cc.egui_ctx, palette);
        theme::set_reduced_motion(&cc.egui_ctx, reduced_motion);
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
            page: initial_page.unwrap_or(Page::Pair),
            shown_page: initial_page.unwrap_or(Page::Pair),
            choose_start_page: initial_page.is_none(),
            page_changed_at: None,
            devices: BTreeMap::new(),
            paused_outgoing: BTreeSet::new(),
            selected: None,
            live_devices: Default::default(),
            arrangement_draft: None,
            crossing: None,
            arrangement_sent_at: None,
            layout_sync: BTreeMap::new(),
            workspace_local: None,
            workspace_peers: BTreeMap::new(),
            workspace_pending: 0,
            workspace_saving: false,
            reported_display: None,
            layout_sync_in_flight: BTreeSet::new(),
            message: None,
            toast_shown: None,
            capture_enabled: false,
            emulation_enabled: false,
            capture_error: None,
            emulation_error: None,
            release_bind: None,
            release_recording: None,
            release_saving: false,
            listen_port: lan_mouse_ipc::DEFAULT_PORT,
            port_draft: lan_mouse_ipc::DEFAULT_PORT.to_string(),
            port_request: None,
            fingerprint: String::new(),
            copied_fp_until: None,
            authorized: Vec::new(),
            pair_code: None,
            pairing_hosts: Vec::new(),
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
            light_theme,
            crossing_design: design::Design::default(),
            crossing_sync: None,
            crossing_sync_polled_for: None,
            effect_icons: Default::default(),
            clipboard: clipboard_fixture::ClipboardControls::default(),
            clipboard_status: None,
            clipboard_error: None,
            clipboard_polled_at: None,
            file_transfer: file_transfer::FileTransferUi::default(),
            deferred_file_offers: BTreeSet::new(),
            last_theme_t: if light_theme { 1.0 } else { 0.0 },
            sidebar_collapsed: false,
            multi_monitor_preview: false,
            tray,
            close_mode,
            quitting: false,
            wheel: wheel::Glide::default(),
            window_state,
            startup_window_fitted: false,
        }
    }

    fn request(&mut self, request: FrontendRequest) {
        if !self.connected {
            return;
        }
        if self.request_tx.send(request).is_err() {
            self.connected = false;
            self.port_request = None;
            self.connection_error = Some("The Hopscot service connection closed.".into());
        }
    }

    fn request_transfer(&mut self, command: TransferCommand) {
        if self.connected && self.file_transfer.begin_command(&command) {
            self.request(FrontendRequest::FileTransfer(command));
        }
    }

    fn set_light_theme(&mut self, light: bool) {
        self.light_theme = light;
        if let Err(error) = tray::save_ui_pref("light_theme", &light.to_string()) {
            self.message = Some(format!("Could not save theme preference: {error}"));
        }
    }

    fn handle_message(&mut self, message: BackendMessage, ctx: &egui::Context) {
        match message {
            BackendMessage::Connected => {
                self.connected = true;
                self.connection_error = None;
                self.layout_sync.clear();
                self.workspace_local = None;
                self.workspace_peers.clear();
                self.workspace_pending = 0;
                self.workspace_saving = false;
                self.reported_display = None;
                self.layout_sync_in_flight.clear();
                self.request(FrontendRequest::GetCapabilities);
            }
            BackendMessage::Disconnected => {
                self.connected = false;
                self.port_request = None;
                self.capture_enabled = false;
                self.emulation_enabled = false;
                self.capture_error = None;
                self.emulation_error = None;
                self.release_bind = None;
                self.release_recording = None;
                self.release_saving = false;
                self.crossing_design.save_finished(None);
                self.capabilities = FrontendCapabilities::default();
                self.clipboard_status = None;
                self.clipboard_error = None;
                self.clipboard_polled_at = None;
                self.file_transfer.reset_live_state();
                self.deferred_file_offers.clear();
                if let Some(tray) = &mut self.tray {
                    tray.reset_transfers();
                }
                self.paused_outgoing.clear();
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.arrangement_draft = None;
                self.live_devices.disconnected();
                self.pairing_id = None;
                self.pending_host_regenerate = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.pairing_hosts.clear();
                self.connection_error.get_or_insert_with(|| {
                    "Lost connection to the local Hopscot service. Reconnecting…".into()
                });
            }
            BackendMessage::Offline(error) => {
                self.connected = false;
                self.port_request = None;
                self.capture_enabled = false;
                self.emulation_enabled = false;
                self.capture_error = None;
                self.emulation_error = None;
                self.release_bind = None;
                self.release_recording = None;
                self.release_saving = false;
                self.crossing_design.save_finished(None);
                self.capabilities = FrontendCapabilities::default();
                self.clipboard_status = None;
                self.clipboard_error = None;
                self.clipboard_polled_at = None;
                self.file_transfer.reset_live_state();
                self.deferred_file_offers.clear();
                if let Some(tray) = &mut self.tray {
                    tray.reset_transfers();
                }
                self.paused_outgoing.clear();
                self.crossing = None;
                self.device_confirmation = None;
                self.adding_manual_peer = false;
                self.pending_authorization = None;
                self.arrangement_sent_at = None;
                self.arrangement_draft = None;
                self.live_devices.disconnected();
                self.pairing_id = None;
                self.pending_host_regenerate = None;
                self.pairing_reply_by = None;
                self.pair_code = None;
                self.pairing_hosts.clear();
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
                self.deferred_file_offers.retain(|id| {
                    transfers.iter().any(|offer| {
                        &offer.id == id && offer.state == lan_mouse_ipc::TransferState::Incoming
                    })
                });
                if let Some(tray) = &mut self.tray {
                    let notices = tray.transfer_notices(&transfers);
                    for (title, detail) in notices {
                        self.show_transfer_notice(ctx, title, detail);
                    }
                }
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
                if capabilities.input_settings {
                    self.request(FrontendRequest::GetInputSettings);
                }
                if capabilities.crossing_sync {
                    self.crossing_sync_polled_for = Some(self.selected);
                    self.request(FrontendRequest::GetCrossingSyncState(self.selected));
                }
            }
            FrontendEvent::CrossingSyncState(snapshot) => {
                let received = snapshot
                    .effective_shared
                    .as_ref()
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                self.crossing_design.set_received_shared(received);
                self.crossing_sync = Some(snapshot);
            }
            FrontendEvent::WorkspaceLayout {
                local,
                peers,
                pending,
            } => {
                self.workspace_local = local;
                self.workspace_peers = peers.into_iter().collect();
                self.workspace_pending = pending;
            }
            FrontendEvent::WorkspaceLayoutSaved(result) => {
                self.workspace_saving = false;
                self.message = Some(
                    result
                        .map(|_| {
                            "Workspace arrangement saved. Synchronizing automatically.".to_owned()
                        })
                        .unwrap_or_else(|error| error),
                );
            }
            FrontendEvent::LayoutSync { handle, outcome } => {
                self.layout_sync_in_flight.remove(&handle);
                if let lan_mouse_ipc::LayoutSyncOutcome::Synced {
                    displaced: Some(other),
                } = &outcome
                {
                    self.message = Some(format!(
                        "Arrangement synced with peer (paused {other} on occupied edge)."
                    ));
                }
                self.layout_sync.insert(handle, outcome);
            }
            FrontendEvent::InputSettings {
                release_bind,
                crossing_effects,
            } => match serde_json::from_value(crossing_effects) {
                Ok(settings) => {
                    self.release_bind = Some(release_bind);
                    self.crossing_design.load(settings);
                }
                Err(error) => {
                    self.message = Some(format!("Could not load crossing settings: {error}"))
                }
            },
            FrontendEvent::ReleaseShortcutSaved(result) => {
                self.release_saving = false;
                match result {
                    Ok(keys) => {
                        self.release_bind = Some(keys);
                        self.release_recording = None;
                        self.message = Some("Release shortcut saved.".into());
                    }
                    Err(error) => self.message = Some(error),
                }
            }
            FrontendEvent::CrossingSettingsSaved(result) => {
                match result.and_then(|value| {
                    serde_json::from_value(value).map_err(|error| error.to_string())
                }) {
                    Ok(settings) => {
                        self.crossing_design.save_finished(Some(settings));
                        self.message = Some("Crossing settings applied.".into());
                    }
                    Err(error) => {
                        self.crossing_design.save_finished(None);
                        self.message = Some(error);
                    }
                }
            }
            FrontendEvent::ClipboardTrust(trust) => self.live_devices.clipboard_trust = Some(trust),
            FrontendEvent::ClipboardStatus(result) => match result {
                Ok(status) => {
                    self.clipboard_status = Some(status.into());
                    self.clipboard_error = None;
                }
                Err(error) => {
                    self.clipboard_error = Some(error);
                }
            },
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
                if self.devices.get(&handle).is_some_and(|device| {
                    device.config.pos != config.pos || device.config.offset != config.offset
                }) && !self.layout_sync_in_flight.contains(&handle)
                {
                    self.layout_sync.remove(&handle);
                }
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
                if std::mem::take(&mut self.choose_start_page)
                    && self.page == Page::Pair
                    && self.pairing_id.is_none()
                    && !self.devices.is_empty()
                {
                    self.page = Page::Devices;
                    self.shown_page = Page::Devices;
                }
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
                self.layout_sync.remove(&handle);
                self.layout_sync_in_flight.remove(&handle);
                self.paused_outgoing.remove(&handle);
                if self.selected == Some(handle) {
                    self.selected = self.devices.keys().next().copied();
                    if let Some(next) = self.selected {
                        self.select_device(next);
                    }
                }
            }
            FrontendEvent::Error(error) => self.message = Some(error),
            FrontendEvent::InputBackendError { capture, error } => {
                if capture {
                    self.capture_error = error;
                } else {
                    self.emulation_error = error;
                }
            }
            FrontendEvent::CaptureStatus(status) => {
                self.capture_enabled = status == Status::Enabled
            }
            FrontendEvent::EmulationStatus(status) => {
                self.emulation_enabled = status == Status::Enabled
            }
            FrontendEvent::PortChanged(port, error) => {
                let requested = self.port_request.take();
                if error.is_none()
                    && (requested.is_some() || self.port_draft == self.listen_port.to_string())
                {
                    self.port_draft = port.to_string();
                }
                self.listen_port = port;
                if error.is_some() || requested == Some(port) {
                    self.message = error.or_else(|| Some(format!("Input port saved as {port}.")));
                }
            }
            FrontendEvent::PublicKeyFingerprint(fingerprint) => self.fingerprint = fingerprint,
            FrontendEvent::AuthorizedUpdated(keys) => {
                self.authorized = keys.into_iter().collect();
                self.authorized.sort_by(|a, b| a.0.cmp(&b.0));
            }
            FrontendEvent::PairingHosts(hosts) => self.pairing_hosts = hosts,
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
                        expires_at: Instant::now() + Duration::from_secs(seconds),
                        lifetime: Duration::from_secs(seconds),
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
                            Ok(address) => {
                                let peer = self.devices.iter().find_map(|(&handle, device)| {
                                    (device.config.port == address.port()
                                        && (device.config.fix_ips.contains(&address.ip())
                                            || device.state.ips.contains(&address.ip())))
                                    .then_some(handle)
                                });
                                if let Some(handle) = peer {
                                    self.select_device(handle);
                                }
                                self.choose_start_page = false;
                                self.join_code.clear();
                                self.join_digits = Default::default();
                                self.page = Page::Devices;
                                self.message = Some(format!("Paired with {address}"));
                            }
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
        if self.selected != Some(handle) {
            self.crossing_sync_polled_for = None;
        }
        self.selected = Some(handle);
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
                    (Page::Devices, "Devices", theme::glyph::MONITOR),
                    (Page::FileTransfers, "File transfers", theme::glyph::COPY),
                    (Page::Settings, "Settings", theme::glyph::SETTINGS),
                    (Page::Diagnostics, "Diagnostics", theme::glyph::RADIO),
                ] {
                    let selected = self.page == page;
                    let response =
                        widgets::sidebar_item(ui, title, selected, t, p, |ui, point, color| {
                            if page == Page::FileTransfers {
                                self.effect_icons.paint_at(
                                    ui.ctx(),
                                    ui.painter(),
                                    point,
                                    16.0,
                                    file_transfer::SHARE_ICON,
                                    color,
                                );
                            } else {
                                widgets::icon_at(ui, point, icon, 16.0, color);
                            }
                        });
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
                        self.set_light_theme(!self.light_theme);
                        ui.ctx().request_repaint();
                    }
                });
            });
    }

    fn placement(device: &Device) -> arrangement::Placement {
        arrangement::Placement {
            edge: device.config.pos,
            offset: device.config.offset,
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

    fn show_transfer_notice(&mut self, ctx: &egui::Context, title: &str, detail: String) {
        if !ctx.input(|input| input.viewport().focused.unwrap_or(false))
            && let Some(tray) = &self.tray
        {
            tray.notify(title, &detail);
        } else if title != "Incoming file offer" {
            self.message = Some(format!("{title} · {detail}"));
        }
    }

    fn incoming_offer_dialog(&mut self, ctx: &egui::Context) {
        if !self.capabilities.file_transfer || !self.connected {
            return;
        }
        let offers: Vec<_> = self
            .file_transfer
            .incoming_offers()
            .into_iter()
            .filter(|offer| !self.deferred_file_offers.contains(&offer.id))
            .collect();
        let selection = egui::Id::unique("incoming-file-offer-selection");
        let Some(offer) = ctx.data_mut(|data| {
            let selected = data.remove_temp::<String>(selection);
            let offer = offers
                .iter()
                .copied()
                .find(|offer| selected.as_ref() == Some(&offer.id))
                .or_else(|| offers.first().copied())?;
            data.insert_temp(selection, offer.id.clone());
            Some(offer)
        }) else {
            return;
        };

        let p = self.palette;
        let mut command = None;
        let modal = widgets::dialog("incoming-file-offers", p).show(ctx, |ui| {
            ui.set_width(420.0_f32.min((ctx.content_rect().width() - 60.0).max(0.0)));
            ui.heading("Incoming file offer");
            let sender = file_transfer::peer_label(&offer.peer, &self.authorized);
            ui.label(RichText::new(format!("From {sender}")).color(p.text_dim()));
            ui.add_space(8.0);
            Frame::new()
                .fill(p.inset())
                .corner_radius(10)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for name in offer.names.iter().take(3) {
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate())
                            .on_hover_text(name);
                    }
                    let unit = if offer.files == 1 { "file" } else { "files" };
                    let total = file_transfer::format_bytes(offer.total);
                    ui.label(
                        RichText::new(format!("{} {unit} · {total}", offer.files))
                            .color(p.text_dim()),
                    );
                });
            if offers.len() > 1 {
                ui.label(
                    RichText::new(format!("{} more pending", offers.len() - 1)).color(p.text_dim()),
                );
            }
            if let Some(error) = self.file_transfer.error() {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if widgets::pill(ui, "Review later", None, false, p).clicked() {
                    ui.close();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.push_id(&offer.id, |ui| {
                        ui.add_enabled_ui(!self.file_transfer.command_pending(), |ui| {
                            if widgets::pill(ui, "Accept", Some(theme::glyph::CHECK), true, p)
                                .clicked()
                            {
                                command = Some(TransferCommand::Accept {
                                    id: offer.id.clone(),
                                });
                            }
                            if widgets::destructive_pill(ui, "Decline", theme::glyph::X, p)
                                .clicked()
                            {
                                command = Some(TransferCommand::Decline {
                                    id: offer.id.clone(),
                                });
                            }
                        });
                    });
                });
            });
        });
        if modal.should_close() {
            self.deferred_file_offers
                .extend(offers.iter().map(|offer| offer.id.clone()));
        }
        if let Some(command) = command {
            self.request_transfer(command);
        }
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
                ui.with_layout(Layout::top_down(Align::Min), |ui| match self.pair_tab {
                    PairTab::Share => self.pair_host_card(ui),
                    PairTab::Connect => self.pair_join_card(ui),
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
            "The code expires after two minutes. Joining a workspace shares trust with its members."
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

            let (display_ip, extra_ips): (String, Vec<String>) =
                if let Some((code, _)) = active_code {
                    let all: Vec<String> = code
                        .ips
                        .iter()
                        .map(|ip| SocketAddr::new(*ip, code.port).to_string())
                        .collect();
                    let primary = all
                        .get(self.selected_host_ip)
                        .or_else(|| all.first())
                        .cloned()
                        .unwrap_or_else(|| "Waiting for a local IP address".into());
                    (primary, all)
                } else {
                    let ip = local_lan_ip()
                        .map(|ip| format!("{ip}:{}", lan_mouse_ipc::DEFAULT_PAIRING_PORT))
                        .unwrap_or_else(|| "Generate code to see local addresses".into());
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
                                if ui
                                    .add_enabled_ui(
                                        display_ip.parse::<SocketAddr>().is_ok(),
                                        |ui| {
                                            widgets::pill(
                                                ui,
                                                "Copy IP",
                                                Some(theme::glyph::COPY),
                                                false,
                                                p,
                                            )
                                        },
                                    )
                                    .inner
                                    .clicked()
                                {
                                    self.message =
                                        Some(match copy_pair_address(ui.ctx(), &display_ip) {
                                            Ok(()) => format!("Copied {display_ip}"),
                                            Err(error) => error,
                                        });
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
                let code_lifetime = code.lifetime;
                ui.scope(|ui| {
                    ui.multiply_opacity(active_t);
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
                    let fraction =
                        (remaining.as_secs_f32() / code_lifetime.as_secs_f32()).clamp(0.0, 1.0);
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

                    ui.add_space(8.0);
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
                                    "Waiting for final pairing confirmation…"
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
            "Connect by Ethernet or Wi-Fi. Joining shares trust with existing workspace members."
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
            if !self.pairing_hosts.is_empty() {
                egui::ComboBox::from_id_salt("discovered-pairing-host")
                    .selected_text("Nearby computers accepting a code")
                    .show_ui(ui, |ui| {
                        for addr in &self.pairing_hosts {
                            let label = if matches!(addr.ip(), IpAddr::V4(ip) if ip.is_link_local())
                            {
                                format!("{addr} · Direct link")
                            } else {
                                addr.to_string()
                            };
                            if ui
                                .selectable_label(self.join_address == addr.to_string(), label)
                                .clicked()
                            {
                                self.join_address = addr.to_string();
                            }
                        }
                    });
            }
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
        arrive::card(ui, p, "settings-manual-peer", 2, |ui| {
            ui.set_min_width(ui.available_width());
            let id = ui.make_persistent_id("settings-manual-peer-expanded");
            let mut expanded = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(id).unwrap_or(false));
            let label = if expanded {
                "⌄  Add manually by hostname or IP"
            } else {
                "›  Add manually by hostname or IP"
            };
            if widgets::pill(ui, label, None, false, p).clicked() {
                expanded = !expanded;
            }
            ui.ctx().data_mut(|data| data.insert_temp(id, expanded));
            if expanded {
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
        use workspace_preview::icons::{IconKind, settings_icon};
        use workspace_preview::settings::{
            action_pill, fingerprint_well, fixed_label, inset_box, key_plus, keycap, meta_keycap,
            port_stepper, section_heading, theme_segmented_pill, vertical_divider,
        };

        let p = self.palette;
        if let Some(until) = self.copied_fp_until {
            let now = Instant::now();
            if now >= until {
                self.copied_fp_until = None;
            } else {
                ui.ctx().request_repaint_after(until - now);
            }
        }

        ui.label(
            RichText::new("Settings")
                .font(theme::bold(24.0))
                .color(p.text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Adjust appearance, pairing, recovery, and window behavior.")
                .font(theme::regular(13.0))
                .color(p.text_dim()),
        );
        ui.add_space(16.0);

        self.manual_peer_form(ui);
        ui.add_space(14.0);

        arrive::card(ui, p, "settings-appearance", 0, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(14.0, 8.0);
                self.effect_icons
                    .draw(ui, settings_icon!("appearance"), 30.0, p.text_dim());
                ui.label(
                    RichText::new("Appearance")
                        .font(theme::bold(16.5))
                        .color(p.text()),
                );
                ui.add_space(6.0);
                if let Some(next) =
                    theme_segmented_pill(ui, self.light_theme, p, &mut self.effect_icons)
                {
                    self.set_light_theme(next);
                    ui.ctx().request_repaint();
                }
                vertical_divider(ui, 22.0, p);
                let mut reduced = theme::reduced_motion(ui.ctx());
                if widgets::checkbox(ui, &mut reduced, "Reduce interface motion", p).changed() {
                    theme::set_reduced_motion(ui.ctx(), reduced);
                    if let Err(error) = tray::save_ui_pref("reduced_motion", &reduced.to_string()) {
                        self.message = Some(format!("Could not save motion preferences: {error}"));
                    }
                }
            });
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "settings-computer", 1, |ui| {
            let label_w = 158.0;
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    self.effect_icons
                        .draw(ui, settings_icon!("this-computer"), 30.0, p.text_dim())
                },
                "This computer",
                None,
                p,
            );
            ui.add_space(12.0);

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 36.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    fixed_label(ui, "Input port", label_w, p);
                    let ready = self.connected && self.port_request.is_none();
                    let port_input = ui
                        .add_enabled_ui(ready, |ui| port_stepper(ui, &mut self.port_draft, p))
                        .inner;
                    let dirty = self.port_draft.trim() != self.listen_port.to_string();
                    let enter =
                        port_input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let apply = ui
                        .add_enabled_ui(ready, |ui| {
                            self.effect_icons.pill_svg(
                                ui,
                                "Apply port",
                                settings_icon!("apply"),
                                true,
                                p,
                            )
                        })
                        .inner
                        .clicked();
                    if ready && (apply || enter) {
                        match self.port_draft.trim().parse::<u16>() {
                            Ok(port) if port > 0 => {
                                self.port_request = Some(port);
                                self.request(FrontendRequest::ChangePort(port));
                            }
                            _ => self.message = Some("Choose a port from 1 to 65535.".into()),
                        }
                    }
                    if dirty || self.port_request.is_some() {
                        ui.label(
                            RichText::new(if self.port_request.is_some() {
                                "Applying…"
                            } else {
                                "Unsaved"
                            })
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                        );
                    }
                },
            );

            ui.add_space(10.0);

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 36.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    fixed_label(ui, "Public key fingerprint", label_w, p);
                    if self.fingerprint.is_empty() {
                        ui.label(
                            RichText::new("Waiting for service…")
                                .font(theme::regular(13.0))
                                .color(p.text_dim()),
                        );
                    } else {
                        let copy_w = 104.0;
                        let well_w = (ui.available_width() - copy_w - 12.0).max(160.0);
                        fingerprint_well(ui, &self.fingerprint, well_w, p);

                        let copied = self
                            .copied_fp_until
                            .is_some_and(|until| Instant::now() < until);
                        let clicked = if copied {
                            action_pill(ui, "Copied", Some(theme::glyph::CHECK), false, p).clicked()
                        } else {
                            self.effect_icons
                                .pill_svg(ui, "Copy", settings_icon!("copy"), false, p)
                                .clicked()
                        };
                        if clicked {
                            ui.ctx().copy_text(self.fingerprint.clone());
                            self.copied_fp_until = Some(Instant::now() + Duration::from_secs(2));
                        }
                    }
                },
            );
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "settings-authorized", 2, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                section_heading(
                    ui,
                    |ui| {
                        self.effect_icons.draw(
                            ui,
                            settings_icon!("authorized-computers"),
                            30.0,
                            p.text_dim(),
                        )
                    },
                    "Authorized computers",
                    Some("Computers allowed to connect and share input with this device."),
                    p,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(self.connected, |ui| {
                            self.effect_icons.pill_svg(
                                ui,
                                "Trust by fingerprint",
                                settings_icon!("fingerprint"),
                                false,
                                p,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        self.pending_authorization = Some(Authorization::Manual(String::new()));
                        self.authorization_name.clear();
                    }
                });
            });

            ui.add_space(12.0);
            if self.authorized.is_empty() {
                inset_box(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("No computers paired yet.")
                            .font(theme::regular(12.5))
                            .color(p.text_dim()),
                    );
                });
            } else {
                let entries = self.authorized.clone();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    for (fingerprint, name) in entries {
                        inset_box(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                let os_icon = IconKind::from_os_label(&name);
                                self.effect_icons.draw(ui, os_icon, 28.0, p.text_dim());

                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new(&name)
                                            .font(theme::semibold(13.5))
                                            .color(p.text()),
                                    );
                                    ui.label(
                                        RichText::new(&fingerprint)
                                            .font(egui::FontId::monospace(11.5))
                                            .color(p.text_dim()),
                                    );
                                });

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled_ui(self.connected, |ui| {
                                                self.effect_icons.pill_svg(
                                                    ui,
                                                    "Revoke",
                                                    settings_icon!("revoke"),
                                                    false,
                                                    p,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            self.device_confirmation =
                                                Some(DeviceConfirmation::Revoke {
                                                    name,
                                                    fingerprint: fingerprint.clone(),
                                                });
                                        }
                                    },
                                );
                            });
                        });
                    }
                });
            }
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "settings-input-recovery", 3, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    self.effect_icons
                        .draw(ui, settings_icon!("input-recovery"), 30.0, p.text_dim())
                },
                "Input recovery",
                Some("Release the input capture if it gets stuck or isn't working."),
                p,
            );
            ui.add_space(12.0);
            if let Some(error) = &self.capture_error {
                ui.label(
                    RichText::new(format!("Capture unavailable: {error}")).color(p.text_dim()),
                );
            }
            if let Some(error) = &self.emulation_error {
                ui.label(
                    RichText::new(format!("Receiving input unavailable: {error}"))
                        .color(p.text_dim()),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                self.effect_icons
                    .draw(ui, settings_icon!("keyboard"), 26.0, p.text_dim());
                ui.label(
                    RichText::new("Release shortcut")
                        .font(theme::regular(13.0))
                        .color(p.text_dim()),
                );
                ui.add_space(4.0);
                match self.release_bind.as_deref() {
                    Some([]) => {
                        ui.label(
                            RichText::new("No shortcut configured")
                                .font(theme::regular(13.0))
                                .color(p.text_dim()),
                        );
                    }
                    Some(keys) => {
                        for (i, key) in keys.iter().enumerate() {
                            if i > 0 {
                                key_plus(ui, p);
                            }
                            match key.as_str() {
                                "KeyLeftMeta" | "KeyRightmeta" => {
                                    meta_keycap(ui, &mut self.effect_icons, p);
                                }
                                "KeyLeftCtrl" => keycap(ui, "Left Ctrl", p),
                                "KeyLeftShift" => keycap(ui, "Left Shift", p),
                                "KeyLeftAlt" => keycap(ui, "Left Alt", p),
                                "KeyRightCtrl" => keycap(ui, "Right Ctrl", p),
                                "KeyRightShift" => keycap(ui, "Right Shift", p),
                                "KeyRightalt" => keycap(ui, "Right Alt", p),
                                other => keycap(ui, other.strip_prefix("Key").unwrap_or(other), p),
                            }
                        }
                    }
                    None => {
                        ui.label(
                            RichText::new("Waiting for a compatible local service…")
                                .font(theme::regular(13.0))
                                .color(p.text_dim()),
                        );
                    }
                }

                ui.add_space(4.0);
                vertical_divider(ui, 22.0, p);
                ui.add_space(4.0);

                if ui
                    .add_enabled(
                        self.connected && self.release_bind.is_some(),
                        egui::Button::new("Change shortcut"),
                    )
                    .clicked()
                {
                    self.release_recording = Some(Vec::new());
                }
                self.input_recovery_actions(ui);
            });
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "settings-window-tray", 4, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    self.effect_icons.draw(
                        ui,
                        settings_icon!("window-system-tray"),
                        30.0,
                        p.text_dim(),
                    )
                },
                "Window & system tray",
                Some(
                    "Choose what happens when you close the Hopscot window. The system tray stays accessible in both modes.",
                ),
                p,
            );
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                let normal_active = self.close_mode == tray::CloseMode::NormalHideToTray;
                if action_pill(
                    ui,
                    "Normal mode (Hide to tray)",
                    normal_active.then_some(theme::glyph::CHECK),
                    normal_active,
                    p,
                )
                .clicked()
                {
                    self.close_mode = tray::CloseMode::NormalHideToTray;
                    self.close_mode.save();
                }
                let perf_active = self.close_mode == tray::CloseMode::PerformanceExitGui;
                if action_pill(
                    ui,
                    "Performance mode (Exit GUI on close)",
                    perf_active.then_some(theme::glyph::CHECK),
                    perf_active,
                    p,
                )
                .clicked()
                {
                    self.close_mode = tray::CloseMode::PerformanceExitGui;
                    self.close_mode.save();
                }
            });
            ui.add_space(8.0);
            let mode_note = match self.close_mode {
                tray::CloseMode::NormalHideToTray => {
                    "Normal mode keeps the window hidden for instant (~16 ms) reopen (~60–115 MiB combined RAM, ~0% idle CPU/GPU)."
                }
                tray::CloseMode::PerformanceExitGui => {
                    "Performance mode exits the GUI to free OpenGL memory and hands the tray to a lightweight headless tray process."
                }
            };
            ui.label(
                RichText::new(mode_note)
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
        });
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

    fn handle_tray_action(&mut self, action: tray::TrayEvent, ctx: &egui::Context) {
        let paused = !self.paused_outgoing.is_empty();
        match action {
            tray::TrayEvent::TogglePause => {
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
            tray::TrayEvent::SendTo(handle, kind) => {
                if let Some(tray) = &mut self.tray {
                    tray.send_to(handle, kind);
                }
            }
            tray::TrayEvent::OpenHopscot => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            tray::TrayEvent::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn release_shortcut_dialog(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.release_recording.as_mut() else {
            return;
        };
        if !self.release_saving {
            let chord = ctx.input(|input| {
                let modifiers = input.modifiers;
                let mut keys = Vec::new();
                if modifiers.ctrl {
                    keys.push("KeyLeftCtrl".to_owned());
                }
                if modifiers.shift {
                    keys.push("KeyLeftShift".to_owned());
                }
                if modifiers.alt {
                    keys.push("KeyLeftAlt".to_owned());
                }
                if modifiers.mac_cmd || modifiers.command && !modifiers.ctrl {
                    keys.push("KeyLeftMeta".to_owned());
                }
                for event in &input.events {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        repeat: false,
                        ..
                    } = event
                    {
                        if let Some(key) = release_key_name(physical_key.unwrap_or(*key)) {
                            keys.push(key);
                        }
                    }
                }
                keys
            });
            if chord.len() >= 2
                && (chord.len() >= draft.len()
                    || chord.last().is_some_and(|key| !key.starts_with("KeyLeft")))
            {
                *draft = chord;
            }
        }
        let mut save = false;
        let mut reset = false;
        let mut cancel = false;
        widgets::dialog("record-release-shortcut", self.palette).show(ctx, |ui| {
            ui.set_max_width(370.0);
            ui.heading("Change release shortcut");
            ui.label("Press a combination with a modifier and at least one other key. Save when the combination appears.");
            ui.add_space(8.0);
            ui.label(if draft.is_empty() { "Waiting for shortcut…".to_owned() } else {
                draft.iter().map(|key| key.strip_prefix("KeyLeft").or_else(|| key.strip_prefix("Key")).unwrap_or(key)).collect::<Vec<_>>().join(" + ")
            });
            ui.label("The original Ctrl + Shift + Alt + Super emergency shortcut remains available.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                cancel = ui.add_enabled(!self.release_saving, egui::Button::new("Cancel")).clicked();
                reset = ui.add_enabled(!self.release_saving, egui::Button::new("Restore default")).clicked();
                save = ui.add_enabled(!self.release_saving && draft.len() >= 2, egui::Button::new("Save shortcut")).clicked();
            });
        });
        if cancel {
            self.release_recording = None;
        } else if reset || save {
            let keys = if reset {
                vec![
                    "KeyLeftCtrl".into(),
                    "KeyLeftShift".into(),
                    "KeyLeftAlt".into(),
                    "KeyLeftMeta".into(),
                ]
            } else {
                draft.clone()
            };
            self.release_saving = true;
            self.request(FrontendRequest::SaveReleaseShortcut(keys));
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn input_recovery_actions(&mut self, ui: &mut egui::Ui) {
        use workspace_preview::icons::settings_icon;

        let p = self.palette;
        for (label, request, tip) in [
            (
                "Release input now",
                FrontendRequest::ReleaseCapture,
                "Return control to this computer.",
            ),
            (
                if self.capture_enabled {
                    "Restart capture"
                } else {
                    "Enable capture"
                },
                FrontendRequest::EnableCapture,
                "Reopen the backend that sends keyboard and mouse input to other computers.",
            ),
            (
                if self.emulation_enabled {
                    "Restart receiving input"
                } else {
                    "Enable receiving input"
                },
                FrontendRequest::EnableEmulation,
                "Reopen the backend that receives keyboard and mouse input from other computers.",
            ),
        ] {
            let button = ui
                .add_enabled_ui(self.connected, |ui| {
                    self.effect_icons
                        .pill_svg(ui, label, settings_icon!("retry"), false, p)
                })
                .inner;
            if button.on_hover_text(tip).clicked() {
                self.request(request);
                self.message = Some(format!("{label} requested."));
            }
        }
    }

    fn diagnostics_page(&mut self, ui: &mut egui::Ui) {
        use workspace_preview::{
            icons::settings_icon,
            settings::{inset_box, section_heading},
        };

        let p = self.palette;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Diagnostics").font(theme::bold(24.0)).color(p.text()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.effect_icons.pill_svg(ui, "Copy redacted report", settings_icon!("copy"), false, p).clicked() {
                    let backend = |enabled| if !self.connected { "Unavailable" } else if enabled { "Active" } else { "Inactive" };
                    let reachable = self.devices.values().filter(|device| connected_peer(&device.state)).count();
                    let enabled = self.devices.values().filter(|device| device.state.active).count();
                    let port = if self.connected { self.listen_port.to_string() } else { "Unavailable".into() };
                    ui.ctx().copy_text(format!(
                        "Hopscot diagnostics (redacted)\nService: {}\nInput port: {port}\nCapture: {}\nEmulation: {}\nDevices: {} configured, {reachable} observed, {enabled} enabled, {} paused",
                        if self.connected { "Connected" } else { "Offline" },
                        backend(self.capture_enabled),
                        backend(self.emulation_enabled),
                        self.devices.len(),
                        self.paused_outgoing.len(),
                    ));
                    self.message = Some("Copied redacted diagnostics.".into());
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("Check the local service, input backends, and paired devices.")
                .font(theme::regular(13.0))
                .color(p.text_dim()),
        );
        ui.add_space(16.0);

        let connected = self.connected;
        let backend = |enabled| {
            if !connected {
                "Unavailable"
            } else if enabled {
                "Active"
            } else {
                "Inactive"
            }
        };
        let reachable = self
            .devices
            .values()
            .filter(|device| connected_peer(&device.state))
            .count();

        arrive::card(ui, p, "diagnostics-service", 0, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    let (_, rect) = ui.allocate_space(egui::vec2(30.0, 30.0));
                    widgets::icon_at(ui, rect.center(), theme::glyph::RADIO, 28.0, p.text_dim());
                },
                "Local service",
                None,
                p,
            );
            ui.add_space(10.0);
            ui.columns(3, |columns| {
                diagnostic_readout(
                    &mut columns[0],
                    "Connection",
                    if connected { "Connected" } else { "Offline" },
                    p,
                );
                diagnostic_readout(
                    &mut columns[1],
                    "Input port",
                    &if connected {
                        self.listen_port.to_string()
                    } else {
                        "Unavailable".into()
                    },
                    p,
                );
                diagnostic_readout(
                    &mut columns[2],
                    "Observed peers",
                    &format!("{reachable} / {}", self.devices.len()),
                    p,
                );
            });
            if let Some(error) = &self.connection_error {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(error)
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
            }
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "diagnostics-input", 1, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    self.effect_icons.draw(
                        ui,
                        settings_icon!("input-recovery"),
                        30.0,
                        p.text_dim(),
                    );
                },
                "Input backends",
                None,
                p,
            );
            ui.add_space(10.0);
            ui.columns(2, |columns| {
                diagnostic_readout(
                    &mut columns[0],
                    "Keyboard and mouse capture",
                    backend(self.capture_enabled),
                    p,
                );
                diagnostic_readout(
                    &mut columns[1],
                    "Remote input emulation",
                    backend(self.emulation_enabled),
                    p,
                );
            });
            if connected && !(self.capture_enabled && self.emulation_enabled) {
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| self.input_recovery_actions(ui));
            }
        });
        ui.add_space(14.0);

        arrive::card(ui, p, "diagnostics-peers", 2, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    self.effect_icons.draw(
                        ui,
                        settings_icon!("authorized-computers"),
                        30.0,
                        p.text_dim(),
                    );
                },
                "Paired devices",
                None,
                p,
            );
            ui.add_space(10.0);
            if self.devices.is_empty() {
                ui.label(
                    RichText::new("No paired devices yet.")
                        .font(theme::regular(13.0))
                        .color(p.text_dim()),
                );
            }
            for (&handle, device) in &self.devices {
                let name = device
                    .config
                    .device_info
                    .as_ref()
                    .map(|info| info.hostname.as_str())
                    .filter(|name| !name.is_empty())
                    .or(device.config.hostname.as_deref())
                    .unwrap_or("Paired device");
                let active = device.state.active_addr.filter(|_| connected);
                let route = active
                    .map(|address| {
                        let link_local =
                            matches!(address.ip(), IpAddr::V4(ip) if ip.is_link_local());
                        if link_local {
                            format!("{address} (IPv4 link-local)")
                        } else {
                            address.to_string()
                        }
                    })
                    .unwrap_or_else(|| "No active input route".into());
                let mut candidates: Vec<_> = device
                    .state
                    .ips
                    .iter()
                    .chain(&device.config.fix_ips)
                    .map(|ip| SocketAddr::new(*ip, device.config.port))
                    .collect();
                candidates.sort_unstable();
                candidates.dedup();
                let candidates = if candidates.is_empty() {
                    "No known address".into()
                } else {
                    candidates
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let sharing = if !connected {
                    "Unavailable"
                } else if self.paused_outgoing.contains(&handle) {
                    "Paused"
                } else if device.state.active {
                    "Enabled"
                } else if device.state.workspace_sharing == Some(true) {
                    "Enabled (no adjacent edge)"
                } else {
                    "Disabled"
                };
                let input = if active.is_none() {
                    "Unconfirmed"
                } else if device.state.alive {
                    "Ready"
                } else {
                    "Unavailable"
                };
                inset_box(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(name)
                            .font(theme::semibold(14.0))
                            .color(p.text()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        diagnostic_readout(
                            ui,
                            "Control probe",
                            peer_probe_label(&device.state, connected),
                            p,
                        );
                        diagnostic_readout(ui, "Remote input", input, p);
                        diagnostic_readout(ui, "Input sharing", sharing, p);
                    });
                    diagnostic_readout(ui, "Active input route", &route, p);
                    diagnostic_readout(ui, "Known addresses", &candidates, p);
                    if connected {
                        if let Some(error) = &device.state.peer_control_error {
                            ui.label(
                                RichText::new(error)
                                    .font(theme::regular(12.0))
                                    .color(p.text_dim()),
                            );
                        }
                    }
                });
                ui.add_space(6.0);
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
        if self.startup_window_fitted {
            let zoom = ctx.zoom_factor();
            ctx.input(|input| {
                self.window_state
                    .observe(input.viewport(), input.viewport_rect().size() * zoom);
            });
        } else {
            self.startup_window_fitted = self.window_state.fit_at_startup(&ctx);
        }
        let messages: Vec<_> = self.backend_rx.try_iter().collect();
        for message in messages {
            self.handle_message(message, &ctx);
        }
        if self.connected {
            if let Some(size) = Self::local_measured_screen_size(&ctx) {
                if self.reported_display != Some(size) {
                    self.reported_display = Some(size);
                    self.request(FrontendRequest::ReportDisplaySize(size));
                }
            }
        }
        if self.capabilities.file_transfer
            && self.page == Page::FileTransfers
            && !self.file_transfer.is_receiving_tab()
        {
            let dropped = ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                self.file_transfer.begin_dropped_files(&dropped, &ctx);
            }
        }
        self.file_transfer.finish_dropped_files();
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
            let recipients = self
                .devices
                .iter()
                .filter_map(|(handle, device)| {
                    tray::TrayRecipient::new(*handle, &device.config, &device.state)
                })
                .collect();
            let feedback = tray_handle.picker_feedback();
            tray_handle.sync(snapshot, recipients);
            if let Some((title, detail)) = feedback {
                self.show_transfer_notice(&ctx, title, detail);
            }
        }
        while let Some(ev) = self.tray.as_ref().and_then(|t| t.poll()) {
            self.handle_tray_action(ev, &ctx);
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
                        ui.add_space(titlebar::DRAG_STRIP_H);
                        ui.multiply_opacity(0.15 + 0.85 * t);
                        egui::ScrollArea::vertical()
                            .id_salt(("product-page", self.page))
                            .animated(!theme::reduced_motion(&ctx))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let margin = if self.page == Page::Devices {
                                    Margin {
                                        left: 28,
                                        right: 28,
                                        top: 6,
                                        bottom: 24,
                                    }
                                } else {
                                    Margin::symmetric(28, 24)
                                };
                                Frame::new().inner_margin(margin).show(ui, |ui| {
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
                                        Page::Pair => self.pair_page(ui),
                                        Page::Devices => self.devices_page(ui),
                                        Page::FileTransfers => self.file_transfers_page(ui),
                                        Page::Settings => self.settings_page(ui),
                                        Page::Diagnostics => self.diagnostics_page(ui),
                                    }
                                });
                            });
                    });
                if titlebar::draw(ui, &ctx, p) {
                    self.handle_close_request(&ctx);
                }
            });
        self.toast(&ctx, now);
        if self.release_recording.is_some() {
            self.release_shortcut_dialog(&ctx);
        } else if self.device_confirmation.is_some() {
            self.device_confirmation(&ctx);
        } else if self.pending_authorization.is_some() {
            self.authorization_dialog(&ctx);
        } else {
            self.incoming_offer_dialog(&ctx);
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
    arrive::card(ui, palette, key, index, |ui| {
        ui.set_min_width(ui.available_width());
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 0.0),
            Layout::top_down(Align::Min),
            body,
        );
        ui.add_space(8.0);
        Frame::new()
            .fill(palette.inset())
            .corner_radius(theme::SURFACE_RADIUS)
            .stroke(Stroke::new(1.0, palette.glass(0.08)))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new(note)
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                );
            });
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

fn connected_peer(state: &ClientState) -> bool {
    state.peer_reachable || state.active_addr.is_some()
}

fn peer_probe_label(state: &ClientState, connected: bool) -> &'static str {
    if !connected {
        "Unavailable"
    } else if state.peer_reachable {
        "Responded"
    } else if state.peer_control_error.is_some() {
        "Failed"
    } else {
        "Unconfirmed"
    }
}

fn diagnostic_readout(ui: &mut egui::Ui, label: &str, value: &str, p: theme::Palette) {
    ui.vertical(|ui| {
        ui.set_min_width(150.0);
        ui.label(
            RichText::new(label)
                .font(theme::regular(12.0))
                .color(p.text_dim()),
        );
        ui.label(
            RichText::new(value)
                .font(theme::semibold(14.0))
                .color(p.text()),
        );
    });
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
    use lan_mouse_ipc::Position;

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
    fn diagnostics_distinguishes_input_backend_from_peer_probe() {
        let mut state = ClientState::default();
        assert_eq!(peer_probe_label(&state, true), "Unconfirmed");
        state.peer_reachable = true;
        assert!(connected_peer(&state));
        assert_eq!(peer_probe_label(&state, true), "Responded");
        state.peer_reachable = false;
        state.peer_control_error = Some("Timed out".into());
        state.active_addr = Some("192.168.0.1:4242".parse().unwrap());
        assert!(connected_peer(&state));
        assert_eq!(peer_probe_label(&state, true), "Failed");
        assert_eq!(peer_probe_label(&state, false), "Unavailable");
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

fn release_key_name(key: egui::Key) -> Option<String> {
    use egui::Key;
    match key {
        Key::Escape => Some("KeyEsc".into()),
        Key::ArrowLeft => Some("KeyLeft".into()),
        Key::ArrowRight => Some("KeyRight".into()),
        Key::ArrowUp => Some("KeyUp".into()),
        Key::ArrowDown => Some("KeyDown".into()),
        Key::Enter
        | Key::Tab
        | Key::Space
        | Key::Backspace
        | Key::Delete
        | Key::Home
        | Key::End
        | Key::Insert => Some(format!("Key{key:?}")),
        _ => {
            let name = format!("{key:?}");
            if name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase() {
                return Some(format!("Key{name}"));
            }
            if let Some(digit) = name
                .strip_prefix("Num")
                .filter(|value| value.len() == 1 && value.as_bytes()[0].is_ascii_digit())
            {
                return Some(format!("Key{digit}"));
            }
            if name
                .strip_prefix('F')
                .and_then(|value| value.parse::<u8>().ok())
                .is_some_and(|number| (1..=12).contains(&number))
            {
                return Some(format!("Key{name}"));
            }
            None
        }
    }
}

fn copy_pair_address(ctx: &egui::Context, text: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = ctx;
        clipboard_win::set_clipboard_string(text)
            .map_err(|error| format!("Could not copy address: {error}"))?;
        let copied = clipboard_win::get_clipboard_string()
            .map_err(|error| format!("Could not verify clipboard: {error}"))?;
        if copied != text {
            return Err("The clipboard address did not match. Try copying again.".into());
        }
    }
    #[cfg(not(windows))]
    ctx.copy_text(text.to_owned());
    Ok(())
}

fn local_lan_ip() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let addr = socket.local_addr().ok()?.ip();
    (!addr.is_loopback()).then_some(addr)
}

fn ensure_daemon_running() {
    if lan_mouse_ipc::is_service_running() {
        return;
    }
    let daemon_name = if cfg!(windows) {
        "hopscot.exe"
    } else {
        "hopscot"
    };
    let daemon_path = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(daemon_name)))
        .filter(|candidate| candidate.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from(daemon_name));

    let log = tray::ui_prefs_dir().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("daemon.log");
        if path.exists() {
            let previous = dir.join("daemon.previous.log");
            let _ = std::fs::remove_file(&previous);
            let _ = std::fs::rename(&path, &previous);
        }
        std::fs::File::create(path).ok()
    });
    let mut cmd = std::process::Command::new(daemon_path);
    cmd.arg("daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(log) = log {
        if let Ok(stdout) = log.try_clone() {
            cmd.stdout(std::process::Stdio::from(stdout));
            cmd.stderr(std::process::Stdio::from(log));
        }
    }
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
    let mut initial_page = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tray" => tray_only = true,
            "--workspace-preview" => return workspace_preview::run(),
            "--settings-preview" => return workspace_preview::run_settings(),
            "--page" => {
                if let Some(name) = args.next() {
                    initial_page = Some(match name.as_str() {
                        "devices" => Page::Devices,
                        "file-transfers" => Page::FileTransfers,
                        "pair" => Page::Pair,
                        "settings" => Page::Settings,
                        "diagnostics" => Page::Diagnostics,
                        _ => Page::Devices,
                    });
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
            .with_icon(brand::icon()),
        ..Default::default()
    };
    eframe::run_native(
        "io.github.revanthlol.Hopscot",
        options,
        Box::new(move |cc| Ok(Box::new(HopscotApp::new(cc, initial_page, window_state)))),
    )
}
