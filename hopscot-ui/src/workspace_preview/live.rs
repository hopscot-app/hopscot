use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    time::{Duration, Instant},
};

use egui::{Align, Layout, RichText, Ui};
use lan_mouse_ipc::{ClientConfig, ClientHandle, FrontendRequest};

use super::{Device, EditDraft, Preview};
use crate::{
    HopscotApp,
    arrangement::{Placement, Resolution},
    clipboard_fixture::{ClipboardAction, ClipboardState, ClipboardTarget},
    file_transfer::FileTransferTarget,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};

const ACK_TIMEOUT: Duration = Duration::from_secs(3);

struct PendingSave {
    handle: ClientHandle,
    original: ClientConfig,
    target: ClientConfig,
    nickname: String,
    started: Instant,
}

pub(crate) struct LiveDevices {
    view: Option<Preview>,
    crossing_height: f32,
    nicknames: BTreeMap<String, String>,
    pending_save: Option<PendingSave>,
    clipboard_owner: Option<ClientHandle>,
    pub(crate) clipboard_trust: Option<lan_mouse_ipc::ClipboardTrust>,
    trust_polled_at: Option<(ClientHandle, Instant)>,
    local_ip: Option<std::net::IpAddr>,
    local_name: String,
}

impl Default for LiveDevices {
    fn default() -> Self {
        let nicknames = crate::tray::ui_prefs_dir()
            .and_then(|dir| fs::read_to_string(dir.join("device-nicknames")).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|line| line.split_once('\t'))
                    .map(|(key, name)| (key.to_owned(), name.to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            view: None,
            crossing_height: 560.0,
            nicknames,
            pending_save: None,
            clipboard_owner: None,
            clipboard_trust: None,
            trust_polled_at: None,
            local_ip: crate::local_lan_ip(),
            local_name: std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .ok()
                .or_else(|| fs::read_to_string("/etc/hostname").ok())
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "This computer".into()),
        }
    }
}

fn peer_platform(config: &ClientConfig) -> &str {
    match config.device_info.as_ref().map(|info| info.os.as_str()) {
        Some("linux") => "Linux",
        Some("windows") => "Windows",
        Some("macos") => "macOS",
        Some(os) if !os.is_empty() => os,
        _ => "Unknown",
    }
}

fn nickname_key(config: &ClientConfig) -> String {
    let mut ips = config.fix_ips.clone();
    ips.sort_unstable();
    ips.dedup();
    format!("{:?}|{ips:?}|{}", config.hostname, config.port)
}

impl LiveDevices {
    pub(super) fn is_saving(&self) -> bool {
        self.pending_save.is_some()
    }

    pub(crate) fn disconnected(&mut self) {
        self.pending_save = None;
        self.clipboard_owner = None;
        self.clipboard_trust = None;
        self.trust_polled_at = None;
        self.local_ip = crate::local_lan_ip();
        if let Some(view) = &mut self.view {
            view.map.clear();
            view.draft.confirm_remove = false;
            view.draft.editing = false;
        }
    }

    fn persist_nicknames(&self) -> std::io::Result<()> {
        let Some(dir) = crate::tray::ui_prefs_dir() else {
            return Ok(());
        };
        fs::create_dir_all(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        for (key, nickname) in &self.nicknames {
            writeln!(file, "{key}\t{nickname}")?;
        }
        file.persist(dir.join("device-nicknames"))?;
        Ok(())
    }
}

impl HopscotApp {
    pub(crate) fn devices_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        let local = self.local_device(&ctx);
        let mut view = self.live_devices.view.take().unwrap_or_else(|| Preview {
            page: super::PreviewPage::Devices,
            palette: p,
            icons: Default::default(),
            paused: false,
            devices: Vec::new(),
            selected: 0,
            local_selected: true,
            local: local.clone(),
            draft: EditDraft::default(),
            multi: false,
            transfers: Default::default(),
            settings: Default::default(),
            notice: None,
            map: Default::default(),
        });
        view.palette = p;
        view.local = local;
        view.paused = false;
        view.multi = self.multi_monitor_preview;
        let peers: Vec<_> = self
            .devices
            .iter()
            .enumerate()
            .map(|(index, (&handle, device))| Device {
                number: index + 2,
                handle: Some(handle),
                nickname: self
                    .live_devices
                    .nicknames
                    .get(&nickname_key(&device.config))
                    .cloned()
                    .unwrap_or_default(),
                hostname: device.config.hostname.clone().unwrap_or_default(),
                paired_hostname: device
                    .config
                    .device_info
                    .as_ref()
                    .map_or(String::new(), |info| info.hostname.clone()),
                username: device
                    .config
                    .device_info
                    .as_ref()
                    .map_or(String::new(), |info| info.username.clone()),
                ip: Self::peer_addr(device)
                    .map(|addr| addr.ip().to_string())
                    .unwrap_or_else(|| device.config.hostname.clone().unwrap_or_default()),
                ips: device.config.fix_ips.clone(),
                port: device.config.port,
                os_label: peer_platform(&device.config).into(),
                placement: Self::placement(device),
                workspace_rect: self.workspace_peers.get(&handle).copied(),
                resolution: device
                    .config
                    .device_info
                    .as_ref()
                    .and_then(|info| info.resolution)
                    .map(|(width, height)| Resolution { width, height })
                    .unwrap_or_default(),
                resolution_known: device
                    .config
                    .device_info
                    .as_ref()
                    .and_then(|info| info.resolution)
                    .is_some(),
                online: self.connected
                    && (device.state.active_addr.is_some() || device.state.peer_reachable),
                input_ready: device.state.alive,
                adjacent: self
                    .workspace_local
                    .zip(self.workspace_peers.get(&handle).copied())
                    .map_or(true, |(local, peer)| local.connection(peer).is_some()),
                sharing: device
                    .state
                    .workspace_sharing
                    .unwrap_or(device.state.active),
                local_clipboard: false,
                remote_clipboard: false,
            })
            .collect();
        let old_selection = view.devices.get(view.selected).and_then(|peer| peer.handle);
        let selected = self
            .selected
            .and_then(|handle| peers.iter().position(|peer| peer.handle == Some(handle)));
        if view
            .devices
            .iter()
            .map(|d| d.handle)
            .ne(peers.iter().map(|d| d.handle))
        {
            view.map.clear();
        }
        view.devices = peers;
        if let Some(index) = selected {
            view.selected = index;
            if old_selection != self.selected {
                view.local_selected = false;
                view.draft = EditDraft::from_device(&view.devices[index]);
            } else if !view.draft.editing {
                let saved = view.draft.saved_notice;
                view.draft = EditDraft {
                    saved_notice: saved,
                    confirm_remove: view.draft.confirm_remove,
                    ..EditDraft::from_device(&view.devices[index])
                };
            }
        } else {
            view.local_selected = true;
        }
        self.finish_device_save(&mut view, &ctx);
        if let Some(sent) = self.arrangement_sent_at {
            let remaining = ACK_TIMEOUT.saturating_sub(sent.elapsed());
            if remaining.is_zero() {
                self.arrangement_sent_at = None;
                self.arrangement_draft = None;
                self.message = Some("The service did not confirm the layout.".into());
            } else {
                ctx.request_repaint_after(remaining);
                if let Some((handle, _, requested)) = self.arrangement_draft
                    && let Some(peer) = view
                        .devices
                        .iter_mut()
                        .find(|peer| peer.handle == Some(handle))
                {
                    peer.placement = requested;
                }
            }
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Devices")
                        .font(theme::bold(24.0))
                        .color(p.text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::pill(ui, "Pair device", Some(theme::glyph::LINK), true, p).clicked()
                    {
                        self.page = crate::Page::Pair;
                    }
                });
            });
            ui.label(
                RichText::new("Arrange displays, manage paired computers, and sync clipboards.")
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );

            let since = crate::arrive::group(ui, "devices-arrangement");
            crate::arrive::item(ui, since, 0, |ui| {
                view.arrangement_and_device_panel(ui, Some(self))
            });
            if !view.local_selected
                && let Some(peer) = view.devices.get(view.selected)
            {
                if self.selected != peer.handle {
                    self.crossing_sync_polled_for = None;
                }
                self.selected = peer.handle;
            }
            if self.connected
                && self.capabilities.crossing_sync
                && self.crossing_sync_polled_for != Some(self.selected)
            {
                self.crossing_sync_polled_for = Some(self.selected);
                self.request(FrontendRequest::GetCrossingSyncState(self.selected));
            }
            if self.connected {
                for peer in &view.devices {
                    let Some(handle) = peer.handle else {
                        continue;
                    };
                    let Some(device) = self.devices.get(&handle) else {
                        continue;
                    };
                    let original = Self::placement(device);
                    let active = device
                        .state
                        .workspace_sharing
                        .unwrap_or(device.state.active);
                    if peer.sharing != active {
                        self.paused_outgoing.remove(&handle);
                        self.request(FrontendRequest::Activate(handle, peer.sharing));
                    }
                    if let Some(rect) = peer.workspace_rect {
                        if !self.workspace_saving
                            && self.workspace_peers.get(&handle).is_some_and(|saved| {
                                saved.left != rect.left || saved.top != rect.top
                            })
                        {
                            self.workspace_saving = true;
                            self.request(FrontendRequest::MoveWorkspaceScreen {
                                handle,
                                left: rect.left,
                                top: rect.top,
                            });
                        }
                    } else if self.arrangement_sent_at.is_none() && peer.placement != original {
                        let mut placement = peer.placement;
                        if !self.capabilities.alignment_offsets {
                            placement.offset = original.offset;
                        }
                        self.apply_live_layout(handle, original, placement, &ctx);
                    }
                }
                if !view.local_selected
                    && view.draft.saved_notice.is_some()
                    && let Some(peer) = view.devices.get(view.selected)
                    && let Some(handle) = peer.handle
                    && self.devices.get(&handle).is_some_and(|device| {
                        let config = &device.config;
                        config.hostname.as_deref().unwrap_or_default() != peer.hostname
                            || config.fix_ips != peer.ips
                            || config.port != peer.port
                            || self
                                .live_devices
                                .nicknames
                                .get(&nickname_key(config))
                                .map_or("", String::as_str)
                                != peer.nickname
                    })
                {
                    view.draft.saved_notice = None;
                    self.submit_device_save(peer, &ctx);
                }
                if view.remove_dialog(&ctx)
                    && let Some(handle) =
                        view.devices.get(view.selected).and_then(|peer| peer.handle)
                {
                    self.request(FrontendRequest::Delete(handle));
                }
            }
            let reserved = egui::Rect::from_min_size(
                ui.cursor().min,
                egui::vec2(ui.available_width(), self.live_devices.crossing_height),
            );
            if ui.is_rect_visible(reserved) {
                let since = crate::arrive::group(ui, "devices-crossing");
                let measured = crate::arrive::item(ui, since, 0, |ui| {
                    widgets::card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        match self.crossing_design.show_with_sync(
                            ui,
                            p,
                            &mut self.effect_icons,
                            self.connected && self.release_bind.is_some(),
                            self.crossing_sync.as_ref(),
                        ) {
                            crate::design::DesignAction::None => {}
                            crate::design::DesignAction::SaveSettings => {
                                let value = serde_json::to_value(self.crossing_design.settings())
                                    .expect("bounded crossing settings");
                                self.request(FrontendRequest::SaveCrossingSettings(value));
                            }
                            crate::design::DesignAction::SaveApproveAndSync => {
                                let value = serde_json::to_value(self.crossing_design.settings())
                                    .expect("bounded crossing settings");
                                if self.capabilities.crossing_sync {
                                    self.request(FrontendRequest::SaveCrossingSync {
                                        value,
                                        handle: self.selected,
                                        approve: true,
                                        sync_now: true,
                                    });
                                } else {
                                    self.request(FrontendRequest::SaveCrossingSettings(value));
                                }
                            }
                        }
                    })
                })
                .response
                .rect
                .height();
                self.live_devices.crossing_height = measured;
            } else {
                ui.allocate_space(reserved.size());
            }
        });
        self.live_devices.view = Some(view);
    }

    fn local_device(&self, ctx: &egui::Context) -> Device {
        let hostname = &self.live_devices.local_name;
        let os = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            _ => "Unknown",
        };
        let mut local = Device::sample(
            1,
            hostname,
            hostname,
            "127.0.0.1",
            os,
            lan_mouse_ipc::Position::Left,
            true,
            false,
            false,
        );
        local.ip = self
            .live_devices
            .local_ip
            .map(|ip| ip.to_string())
            .unwrap_or_default();
        local.port = self.listen_port;
        local.workspace_rect = self.workspace_local;
        if let Some(size) = ctx.input(|input| input.viewport().monitor_size) {
            let scale = ctx.pixels_per_point();
            local.resolution = Resolution {
                width: (size.x * scale).round() as u32,
                height: (size.y * scale).round() as u32,
            };
        }
        local
    }

    pub(crate) fn local_measured_screen_size(ctx: &egui::Context) -> Option<(u32, u32)> {
        let size = ctx.input(|input| input.viewport().monitor_size)?;
        let scale = ctx.pixels_per_point();
        let w = (size.x * scale).round() as u32;
        let h = (size.y * scale).round() as u32;
        (w > 0 && h > 0).then_some((w, h))
    }

    fn apply_live_layout(
        &mut self,
        handle: ClientHandle,
        before: Placement,
        after: Placement,
        ctx: &egui::Context,
    ) {
        if before == after {
            return;
        }
        self.layout_sync.remove(&handle);
        if self.capabilities.arrangement_sync {
            self.layout_sync_in_flight.insert(handle);
            self.request(FrontendRequest::UpdateLayout {
                handle,
                pos: after.edge,
                offset: after.offset,
                screen_size: Self::local_measured_screen_size(ctx),
            });
        } else {
            if before.edge != after.edge {
                self.request(FrontendRequest::UpdatePosition(handle, after.edge));
            }
            if before.offset != after.offset {
                self.request(FrontendRequest::UpdateOffset(handle, after.offset));
            }
        }
        self.arrangement_draft = Some((handle, before, after));
        self.arrangement_sent_at = Some(Instant::now());
        ctx.request_repaint_after(ACK_TIMEOUT);
    }

    pub(super) fn live_layout_sync_row(&mut self, ui: &mut Ui, handle: ClientHandle, p: Palette) {
        if self.workspace_local.is_some() && self.workspace_peers.contains_key(&handle) {
            let label = if self.workspace_saving {
                "Saving workspace layout…".to_owned()
            } else if self.workspace_pending > 0 {
                format!(
                    "Saved. Synchronizing with {} computer(s)…",
                    self.workspace_pending
                )
            } else {
                "Workspace layout synchronized".to_owned()
            };
            ui.label(
                RichText::new(label)
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            return;
        }
        let in_flight = self.layout_sync_in_flight.contains(&handle);
        let outcome = self.layout_sync.get(&handle).cloned();
        let (text, _can_retry) = if !self.capabilities.arrangement_sync {
            ("Local daemon only (older build)", false)
        } else if in_flight {
            ("Syncing arrangement with peer…", false)
        } else {
            match &outcome {
                Some(lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced: None }) => {
                    ("Arrangement synced with peer", true)
                }
                Some(lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced: Some(_) }) => {
                    ("Arrangement synced (displaced colliding peer)", true)
                }
                Some(lan_mouse_ipc::LayoutSyncOutcome::PeerOffline) => (
                    "Saved here. Waiting to sync when the peer reconnects.",
                    true,
                ),
                Some(lan_mouse_ipc::LayoutSyncOutcome::TimedOut) => {
                    ("Sync timed out. Retrying automatically.", true)
                }
                Some(lan_mouse_ipc::LayoutSyncOutcome::PeerUnsupported) => {
                    ("Peer lacks layout sync — saved locally only", true)
                }
                Some(lan_mouse_ipc::LayoutSyncOutcome::Rejected(err))
                | Some(lan_mouse_ipc::LayoutSyncOutcome::DiskError(err)) => (err.as_str(), true),
                Some(lan_mouse_ipc::LayoutSyncOutcome::NotPaired) => {
                    ("Pair with a code to mirror arrangement", false)
                }
                None => ("Saved locally", true),
            }
        };

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(text)
                    .font(theme::regular(11.5))
                    .color(p.text_dim()),
            );
            if matches!(outcome, Some(lan_mouse_ipc::LayoutSyncOutcome::PeerOffline))
                && let Some(device) = self.devices.get(&handle)
            {
                ui.label(
                    RichText::new(format!("UDP {}", device.config.port))
                        .font(theme::regular(11.5))
                        .color(p.text_dim()),
                );
            }
        });
    }

    fn submit_device_save(&mut self, peer: &Device, ctx: &egui::Context) {
        let Some(handle) = peer.handle else {
            return;
        };
        let Some(device) = self.devices.get(&handle) else {
            return;
        };
        if self.live_devices.pending_save.is_some() {
            return;
        }
        let original = device.config.clone();
        let mut target = original.clone();
        target.hostname = Some(peer.hostname.clone()).filter(|name| !name.is_empty());
        target.fix_ips = peer.ips.clone();
        target.port = peer.port;
        if original.hostname != target.hostname {
            self.request(FrontendRequest::UpdateHostname(
                handle,
                target.hostname.clone(),
            ));
        }
        if original.fix_ips != target.fix_ips {
            self.request(FrontendRequest::UpdateFixIps(
                handle,
                target.fix_ips.clone(),
            ));
        }
        if original.port != target.port {
            self.request(FrontendRequest::UpdatePort(handle, target.port));
        }
        self.live_devices.pending_save = Some(PendingSave {
            handle,
            original,
            target,
            nickname: peer.nickname.replace(['\r', '\n'], " "),
            started: Instant::now(),
        });
        ctx.request_repaint();
    }

    fn finish_device_save(&mut self, view: &mut Preview, ctx: &egui::Context) {
        let Some(pending) = &self.live_devices.pending_save else {
            return;
        };
        let confirmed = self.devices.get(&pending.handle).is_some_and(|device| {
            let (actual, target) = (&device.config, &pending.target);
            actual.hostname == target.hostname
                && actual.fix_ips == target.fix_ips
                && actual.port == target.port
        });
        if !confirmed {
            let remaining = ACK_TIMEOUT.saturating_sub(pending.started.elapsed());
            if remaining.is_zero() {
                self.live_devices.pending_save = None;
                self.message = Some("The service did not confirm the device settings.".into());
            } else {
                ctx.request_repaint_after(remaining);
            }
            return;
        }
        let pending = self.live_devices.pending_save.take().unwrap();
        self.live_devices
            .nicknames
            .remove(&nickname_key(&pending.original));
        if !pending.nickname.is_empty() {
            self.live_devices
                .nicknames
                .insert(nickname_key(&pending.target), pending.nickname.clone());
        }
        if let Err(error) = self.live_devices.persist_nicknames() {
            self.message = Some(format!("Could not save the display nickname: {error}"));
        } else if let Some(peer) = view.devices.get_mut(view.selected)
            && peer.handle == Some(pending.handle)
            && !view.draft.editing
        {
            peer.nickname = pending.nickname;
            view.draft = EditDraft {
                saved_notice: Some(Instant::now()),
                ..EditDraft::from_device(peer)
            };
        }
    }

    pub(super) fn all_sharing_button(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let paused = !self.paused_outgoing.is_empty();
        let active = self.devices.values().any(|d| d.state.active);
        let label = if paused { "Resume all" } else { "Pause all" };
        let pending_pause = paused
            && self
                .paused_outgoing
                .iter()
                .any(|handle| self.devices.get(handle).is_some_and(|d| d.state.active));
        let enabled = self.connected && (active || paused) && !pending_pause;
        let clicked = ui
            .add_enabled_ui(enabled, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(106.0, 32.0), egui::Sense::click());
                let response = widgets::named(response, label)
                    .on_hover_text(if paused {
                        "Resume sharing on all paused devices"
                    } else {
                        "Pause sharing on all devices"
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let hover = theme::anim_bool(
                    ui.ctx(),
                    response.id.with("hover"),
                    response.hovered(),
                    0.15,
                );
                let painter = ui.painter();
                painter.rect_filled(rect, 9, p.control(hover));
                widgets::focus_ring(ui, &response, rect, 9.0, p);
                let center = rect.left_center() + egui::vec2(16.0, 0.0);
                if paused {
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            center + egui::vec2(-4.0, -5.0),
                            center + egui::vec2(5.0, 0.0),
                            center + egui::vec2(-4.0, 5.0),
                        ],
                        p.text(),
                        egui::Stroke::NONE,
                    ));
                } else {
                    for x in [-2.5, 2.5] {
                        painter.line_segment(
                            [center + egui::vec2(x, -5.0), center + egui::vec2(x, 5.0)],
                            egui::Stroke::new(2.0, p.text()),
                        );
                    }
                }
                painter.text(
                    rect.left_center() + egui::vec2(29.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    label,
                    theme::semibold(12.0),
                    p.text(),
                );
                response.clicked()
            })
            .inner;
        if clicked {
            self.handle_tray_action(crate::tray::TrayEvent::TogglePause, ui.ctx());
        }
    }

    pub(super) fn live_clipboard_row(
        &mut self,
        ui: &mut Ui,
        icons: &mut super::IconCache,
        handle: ClientHandle,
        p: Palette,
    ) {
        let interval = Duration::from_millis(1500);
        if self.connected
            && self.capabilities.clipboard_sync
            && self
                .clipboard_polled_at
                .is_none_or(|t| t.elapsed() >= interval)
        {
            self.request(FrontendRequest::GetClipboardStatus);
            self.clipboard_polled_at = Some(Instant::now());
        }
        if self.connected
            && self.capabilities.clipboard_trust
            && self
                .live_devices
                .trust_polled_at
                .is_none_or(|(previous, t)| previous != handle || t.elapsed() >= interval)
        {
            self.request(FrontendRequest::GetClipboardTrust(handle));
            self.live_devices.trust_polled_at = Some((handle, Instant::now()));
        }
        if self.connected && self.capabilities.clipboard_sync {
            ui.ctx().request_repaint_after(interval);
        }

        let trust = self
            .live_devices
            .clipboard_trust
            .as_ref()
            .filter(|trust| trust.handle == handle);
        let pending_trust = self.capabilities.clipboard_trust && trust.is_none();
        let state = if self.capabilities.clipboard_sync {
            self.clipboard_status.unwrap_or_default()
        } else {
            ClipboardState::Unsupported
        };
        let enabled = !matches!(state, ClipboardState::Off | ClipboardState::Unsupported);
        let configured_elsewhere = trust.map_or_else(
            || {
                enabled
                    && self.live_devices.clipboard_owner != Some(handle)
                    && self.devices.len() != 1
            },
            |trust| trust.configured && !trust.configured_here,
        );
        let action = self.clipboard.show(
            ui,
            icons,
            ClipboardTarget {
                handle,
                addr: self.devices.get(&handle).and_then(Self::peer_addr),
                trust,
                legacy_candidates: &self.authorized,
                pending_trust,
                status: state,
                error: self.clipboard_error.as_deref(),
                connected: self.connected,
                configured_elsewhere,
            },
            p,
        );

        if configured_elsewhere
            && trust.is_none()
            && !pending_trust
            && ui
                .add_enabled(self.connected, egui::Button::new("Turn off clipboard sync"))
                .clicked()
        {
            self.request(FrontendRequest::SetClipboardPeer(None));
        }
        match action {
            Some(ClipboardAction::Enable(key, addr)) => {
                self.live_devices.clipboard_owner = Some(handle);
                self.live_devices.trust_polled_at = None;
                self.request(FrontendRequest::SetClipboardPeer(Some((key, addr))));
            }
            Some(ClipboardAction::Disable) => {
                self.live_devices.trust_polled_at = None;
                self.request(FrontendRequest::SetClipboardPeer(None));
            }
            None => {}
        }
    }

    pub(crate) fn file_transfers_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let handle = self.selected.unwrap_or(ClientHandle::MAX);
        if self.connected
            && self.capabilities.clipboard_trust
            && handle != ClientHandle::MAX
            && self
                .live_devices
                .trust_polled_at
                .is_none_or(|(previous, at)| previous != handle || at.elapsed() > ACK_TIMEOUT)
        {
            self.live_devices.trust_polled_at = Some((handle, Instant::now()));
            self.request(FrontendRequest::GetClipboardTrust(handle));
        }
        let device = self.devices.get(&handle);
        let peer_addr = device.and_then(FileTransferTarget::address_for);
        let name = |device: &crate::Device| {
            self.live_devices
                .nicknames
                .get(&nickname_key(&device.config))
                .cloned()
                .or_else(|| crate::tray::device_name(&device.config).map(str::to_owned))
                .or_else(|| Self::peer_addr(device).map(|address| address.ip().to_string()))
                .unwrap_or_else(|| "Paired computer".into())
        };
        let mut selected = None;
        let mut top = None;
        let command = self.file_transfer.show(
            ui,
            FileTransferTarget {
                peer_addr,
                verified: self
                    .live_devices
                    .clipboard_trust
                    .as_ref()
                    .filter(|trust| trust.handle == handle)
                    .and_then(|trust| trust.verified.as_deref())
                    .filter(|fingerprint| {
                        device.is_some_and(|device| {
                            device
                                .config
                                .paired_fingerprint
                                .as_deref()
                                .is_none_or(|key| key == *fingerprint)
                        })
                    }),
                authorized: &self.authorized,
                listen_port: self.listen_port,
                connected: self.connected,
                capable: self.capabilities.file_transfer,
            },
            p,
            &mut self.effect_icons,
            |ui, icons| {
                let label = ui.label(
                    RichText::new("Send to")
                        .font(theme::semibold(13.0))
                        .color(p.text()),
                );
                top = Some(label.rect);
                let current = device
                    .map(&name)
                    .unwrap_or_else(|| "Choose a device".into());
                let trigger = super::picker_row(
                    ui,
                    &current,
                    device.map(|device| {
                        (
                            &mut *icons,
                            super::icons::IconKind::from_os_label(peer_platform(&device.config)),
                        )
                    }),
                    false,
                    true,
                    p,
                )
                .labelled_by(label.id);
                super::choice_popup(&trigger, p).show(|ui| {
                    ui.set_width(trigger.rect.width() - 10.0);
                    egui::ScrollArea::vertical()
                        .max_height(290.0)
                        .show(ui, |ui| {
                            for (&entry, device) in &self.devices {
                                let name = name(device);
                                let address = Self::peer_addr(device)
                                    .map(|addr| addr.ip().to_string())
                                    .unwrap_or_else(|| "No address".into());
                                let text = format!("{name} · {address}");
                                let kind = super::icons::IconKind::from_os_label(peer_platform(
                                    &device.config,
                                ));
                                if super::picker_row(
                                    ui,
                                    &text,
                                    Some((icons, kind)),
                                    entry == handle,
                                    false,
                                    p,
                                )
                                .clicked()
                                {
                                    selected = Some(entry);
                                    ui.close();
                                }
                            }
                        });
                });
                if let Some(address) = peer_addr {
                    ui.label(
                        RichText::new(address.to_string())
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                }
            },
        );
        if let Some(handle) = selected {
            self.select_device(handle);
        }
        if let Some(command) = command {
            self.request_transfer(command);
        }
        if ui
            .ctx()
            .data_mut(|data| data.remove_temp::<bool>(egui::Id::unique("transfer-scroll-top")))
            .unwrap_or(false)
        {
            ui.scroll_to_rect(
                top.unwrap_or_else(|| {
                    egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(1.0, 1.0))
                }),
                Some(Align::Min),
            );
        }
    }
}
