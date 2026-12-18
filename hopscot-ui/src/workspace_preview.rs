//! Standalone Devices redesign preview (`hopscot-ui --workspace-preview`).
//!
//! Consolidates screen arrangement, paired-device management, clipboard sync,
//! and file transfers into two clean sections using Hopscot's native `theme`,
//! `widgets`, and provided SVG icons.

pub(crate) mod icons;
pub(crate) mod live;
mod map;
pub(crate) mod settings;
mod transfers;

use std::{
    net::IpAddr,
    time::{Duration, Instant},
};

use egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2, vec2,
};
use hopscot_ui::{
    brand,
    theme::{self, Palette},
    widgets,
};
use lan_mouse_ipc::Position;

use crate::arrangement::{Placement, Resolution};
use crate::clipboard_fixture::ClipboardState;
use icons::{IconCache, IconKind};

#[derive(Clone)]
pub(super) struct Device {
    pub number: usize,
    pub handle: Option<lan_mouse_ipc::ClientHandle>,
    pub nickname: String,
    pub hostname: String,
    pub paired_hostname: String,
    pub username: String,
    pub ip: String,
    pub ips: Vec<IpAddr>,
    pub port: u16,
    pub os_label: String,
    pub placement: Placement,
    pub workspace_rect: Option<lan_mouse_ipc::WorkspaceRect>,
    pub resolution: Resolution,
    pub resolution_known: bool,
    pub online: bool,
    pub input_ready: bool,
    pub adjacent: bool,
    pub sharing: bool,
    pub local_clipboard: bool,
    pub remote_clipboard: bool,
}

impl Device {
    #[expect(clippy::too_many_arguments)]
    fn sample(
        number: usize,
        nickname: &str,
        hostname: &str,
        ip: &str,
        os_label: &str,
        edge: Position,
        online: bool,
        local_clipboard: bool,
        remote_clipboard: bool,
    ) -> Self {
        let parsed: IpAddr = ip.parse().expect("valid sample IP");
        Self {
            number,
            handle: None,
            nickname: nickname.into(),
            hostname: hostname.into(),
            paired_hostname: String::new(),
            username: String::new(),
            ip: ip.into(),
            ips: vec![parsed],
            port: lan_mouse_ipc::DEFAULT_PORT,
            os_label: os_label.into(),
            placement: Placement { edge, offset: 0.0 },
            workspace_rect: None,
            resolution: Resolution {
                width: 1920,
                height: 1080,
            },
            resolution_known: true,
            online,
            input_ready: online,
            adjacent: true,
            sharing: true,
            local_clipboard,
            remote_clipboard,
        }
    }

    pub fn name(&self) -> &str {
        if !self.nickname.trim().is_empty() {
            self.nickname.trim()
        } else if !self.paired_hostname.is_empty() {
            &self.paired_hostname
        } else if !self.hostname.trim().is_empty() {
            self.hostname.trim()
        } else {
            "Paired computer"
        }
    }

    pub fn endpoint(&self) -> String {
        if self.ip.is_empty() {
            format!("Port {}", self.port)
        } else if let Ok(ip) = self.ip.parse::<IpAddr>() {
            std::net::SocketAddr::new(ip, self.port).to_string()
        } else {
            format!("{}:{}", self.ip, self.port)
        }
    }

    pub fn ips_display(&self) -> String {
        self.ips
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn display_resolution(&self) -> String {
        if self.resolution_known {
            self.resolution.label()
        } else {
            "Unknown".into()
        }
    }

    pub fn size(&self) -> Vec2 {
        let ratio =
            (self.resolution.width as f32 / self.resolution.height.max(1) as f32).clamp(1.2, 2.2);
        vec2((95.0 * ratio).round(), 95.0)
    }

    pub fn status(&self, paused: bool) -> &'static str {
        if paused || !self.sharing {
            "Paused"
        } else if self.online && (self.input_ready || !self.adjacent) {
            "Connected"
        } else if self.online {
            "Input unavailable"
        } else if self.handle.is_some() {
            "Paired"
        } else {
            "Offline"
        }
    }

    pub fn clipboard_state(&self, paused: bool) -> ClipboardState {
        if !self.local_clipboard {
            ClipboardState::Off
        } else if !self.online {
            ClipboardState::PeerOffline
        } else if !self.remote_clipboard {
            ClipboardState::Waiting
        } else if paused || !self.sharing {
            ClipboardState::Paused
        } else {
            ClipboardState::Active
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct EditDraft {
    device_number: usize,
    editing: bool,
    nickname: String,
    hostname: String,
    ips_text: String,
    port_text: String,
    error: Option<String>,
    saved_notice: Option<Instant>,
    confirm_remove: bool,
}

impl EditDraft {
    fn from_device(d: &Device) -> Self {
        Self {
            device_number: d.number,
            editing: false,
            nickname: d.nickname.clone(),
            hostname: d.hostname.clone(),
            ips_text: d.ips_display(),
            port_text: d.port.to_string(),
            error: None,
            saved_notice: None,
            confirm_remove: false,
        }
    }

    fn cancel(&mut self, d: &Device) {
        *self = Self::from_device(d);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewPage {
    Devices,
    FileTransfers,
    Settings,
}

struct Preview {
    page: PreviewPage,
    palette: Palette,
    icons: IconCache,
    paused: bool,
    devices: Vec<Device>,
    selected: usize,
    local_selected: bool,
    local: Device,
    draft: EditDraft,
    multi: bool,
    transfers: transfers::Transfers,
    settings: settings::SettingsPreview,
    notice: Option<String>,
    map: map::ScreenMap,
}

impl Preview {
    fn sync_draft_to_selection(&mut self) {
        if self.local_selected {
            return;
        }
        if let Some(d) = self.devices.get(self.selected) {
            if self.draft.device_number != d.number {
                self.draft = EditDraft::from_device(d);
            }
        }
    }

    fn select_peer(&mut self, index: usize) {
        if index < self.devices.len() {
            self.local_selected = false;
            self.selected = index;
            self.draft = EditDraft::from_device(&self.devices[index]);
            let num = self.devices[index].number;
            self.transfers.focus_recipient(num);
        }
    }

    fn save_draft(&mut self) {
        let Some(device) = self.devices.get_mut(self.selected) else {
            return;
        };
        let hostname = self.draft.hostname.trim().to_owned();
        let raw_ips: Vec<&str> = self
            .draft
            .ips_text
            .split([',', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut parsed_ips = Vec::new();
        for token in &raw_ips {
            match token.parse::<IpAddr>() {
                Ok(ip) => parsed_ips.push(ip),
                Err(_) => {
                    self.draft.error = Some(format!("Invalid IP address: {token}"));
                    self.draft.saved_notice = None;
                    return;
                }
            }
        }
        if hostname.is_empty() && parsed_ips.is_empty() {
            self.draft.error = Some("Enter a hostname or at least one IP address.".into());
            self.draft.saved_notice = None;
            return;
        }
        let Ok(port) = self.draft.port_text.trim().parse::<u16>() else {
            self.draft.error = Some("Port must be between 1 and 65535.".into());
            self.draft.saved_notice = None;
            return;
        };
        if port == 0 {
            self.draft.error = Some("Port must be between 1 and 65535.".into());
            self.draft.saved_notice = None;
            return;
        }

        device.nickname = self.draft.nickname.trim().to_owned();
        device.hostname = hostname;
        if let Some(first) = parsed_ips.first() {
            device.ip = first.to_string();
        } else {
            device.ip = device.hostname.clone();
        }
        device.ips = parsed_ips;
        device.port = port;
        self.draft = EditDraft::from_device(device);
        self.draft.saved_notice = Some(Instant::now());
    }

    fn remove_selected(&mut self) {
        if self.local_selected || self.selected >= self.devices.len() {
            return;
        }
        let removed_name = self.devices[self.selected].name().to_owned();
        self.devices.remove(self.selected);
        self.map.clear();
        if self.devices.is_empty() {
            self.local_selected = true;
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.devices.len() - 1);
            self.draft = EditDraft::from_device(&self.devices[self.selected]);
            let num = self.devices[self.selected].number;
            self.transfers.focus_recipient(num);
        }
        self.notice = Some(format!("Removed {removed_name} (preview)."));
    }
}

pub(crate) fn run() -> eframe::Result {
    run_page(PreviewPage::Devices)
}

pub(crate) fn run_settings() -> eframe::Result {
    run_page(PreviewPage::Settings)
}

fn run_page(initial: PreviewPage) -> eframe::Result {
    let title = match initial {
        PreviewPage::Devices => "Hopscot · Devices preview",
        PreviewPage::FileTransfers => "Hopscot · File transfers preview",
        PreviewPage::Settings => "Hopscot · Settings preview",
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.github.revanthlol.Hopscot.WorkspacePreview")
            .with_title(title)
            .with_decorations(false)
            .with_transparent(true)
            .with_inner_size(crate::window_state::DEFAULT_SIZE)
            .with_min_inner_size([1000.0, 700.0])
            .with_icon(brand::icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Hopscot Preview",
        options,
        Box::new(move |cc| {
            let palette = Palette::hopscot(true);
            theme::install_fonts(&cc.egui_ctx);
            theme::install_style(&cc.egui_ctx, palette);
            cc.egui_ctx
                .options_mut(|o| o.input_options.line_scroll_speed = 120.0);
            let devices = vec![
                Device::sample(
                    2,
                    "ThinkPad",
                    "rupesh-thinkpad",
                    "192.168.0.102",
                    "Windows 11",
                    Position::Left,
                    true,
                    true,
                    true,
                ),
                Device::sample(
                    3,
                    "Studio PC",
                    "studio-pc",
                    "192.168.66.120",
                    "macOS 15",
                    Position::Right,
                    true,
                    true,
                    false,
                ),
                Device::sample(
                    4,
                    "Travel Laptop",
                    "travel-laptop",
                    "192.168.0.142",
                    "Linux (Wayland)",
                    Position::Top,
                    false,
                    true,
                    true,
                ),
            ];
            let draft = EditDraft::from_device(&devices[0]);
            Ok(Box::new(Preview {
                page: initial,
                palette,
                icons: IconCache::default(),
                paused: false,
                devices,
                selected: 0,
                local_selected: false,
                local: Device::sample(
                    1,
                    "KDE Laptop",
                    "hp",
                    "192.0.2.10",
                    "Linux (Wayland)",
                    Position::Left,
                    true,
                    false,
                    false,
                ),
                draft,
                multi: false,
                transfers: transfers::Transfers::default(),
                settings: settings::SettingsPreview::default(),
                notice: None,
                map: map::ScreenMap::default(),
            }))
        }),
    )
}

impl eframe::App for Preview {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.transfers.update(&ctx);
        let light_mix =
            theme::anim_bool(&ctx, "preview-theme-mix", self.settings.light_theme, 0.28);
        self.palette = Palette::hopscot_mix(light_mix);
        theme::install_style(&ctx, self.palette);
        let p = self.palette;
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let radius = if maximized { 0 } else { theme::SURFACE_RADIUS };
        let stroke = if maximized {
            Stroke::NONE
        } else {
            Stroke::new(1.0, p.glass(0.10))
        };

        Frame::new()
            .fill(p.bg())
            .corner_radius(CornerRadius::same(radius))
            .stroke(stroke)
            .show(ui, |ui| {
                crate::titlebar::drag_strip(ui, &ctx, frame);
                self.main_area(ui, &ctx);
                if crate::titlebar::draw(ui, &ctx, p) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        if self.remove_dialog(&ctx) {
            self.remove_selected();
        }
    }
}

impl Preview {
    fn main_area(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = self.palette;
        egui::ScrollArea::vertical()
            .id_salt("devices-preview-scroll")
            .animated(!theme::reduced_motion(ctx))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        left: 28,
                        right: 28,
                        top: 24,
                        bottom: 28,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 18.0;

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let (heading, subtitle) = match self.page {
                                    PreviewPage::Devices => (
                                        "Devices",
                                        "Arrange displays, manage paired computers, and sync clipboards.",
                                    ),
                                    PreviewPage::FileTransfers => (
                                        "File transfers",
                                        "Send and receive files over your local network.",
                                    ),
                                    PreviewPage::Settings => (
                                        "Settings",
                                        "Adjust appearance, pairing, recovery, and window behavior.",
                                    ),
                                };
                                ui.label(
                                    RichText::new(heading)
                                        .font(theme::bold(24.0))
                                        .color(p.text()),
                                );
                                ui.label(
                                    RichText::new(subtitle)
                                        .font(theme::regular(13.0))
                                        .color(p.text_dim()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                ui.add_space(104.0);
                                if widgets::chip(
                                    ui,
                                    "Settings",
                                    self.page == PreviewPage::Settings,
                                    p,
                                )
                                .clicked()
                                {
                                    self.page = PreviewPage::Settings;
                                }
                                if widgets::chip(
                                    ui,
                                    "File transfers",
                                    self.page == PreviewPage::FileTransfers,
                                    p,
                                ).clicked() {
                                    self.page = PreviewPage::FileTransfers;
                                }
                                if widgets::chip(
                                    ui,
                                    "Devices",
                                    self.page == PreviewPage::Devices,
                                    p,
                                )
                                .clicked()
                                {
                                    self.page = PreviewPage::Devices;
                                }
                            });
                        });

                        match self.page {
                            PreviewPage::Devices => {
                                if let Some(note) = self.notice.clone() {
                                    widgets::card(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&note)
                                                    .font(theme::regular(12.5))
                                                    .color(p.text()),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if widgets::chip(ui, "Dismiss", false, p)
                                                        .clicked()
                                                    {
                                                        self.notice = None;
                                                    }
                                                },
                                            );
                                        });
                                    });
                                }

                                // Section 1: Screen arrangement + integrated Device Management panel
                                self.arrangement_and_device_panel(ui, None);
                            }
                            PreviewPage::FileTransfers => {
                                self.transfers
                                    .show_inline(ui, &self.devices, p, &mut self.icons);
                            }
                            PreviewPage::Settings => {
                                self.settings.show(ui, ctx, p, &mut self.icons);
                            }
                        }
                    });
            });
    }

    fn arrangement_and_device_panel(
        &mut self,
        ui: &mut Ui,
        mut live: Option<&mut crate::HopscotApp>,
    ) {
        let width = ui.available_width();
        let panel_w = 444.0;
        let gap = 16.0;
        let crossing = live.as_ref().and_then(|app| app.crossing);
        let connected = live.as_ref().is_none_or(|app| app.connected);
        let layout_editable = connected
            && live.as_ref().is_none_or(|app| {
                app.arrangement_sent_at.is_none() && app.layout_sync_in_flight.is_empty()
            });

        if width < 980.0 {
            widgets::card(ui, self.palette, |ui| {
                let zoom = self.arrangement_header(ui);
                self.arrangement_map(ui, map::MIN_CANVAS_HEIGHT, zoom, layout_editable, crossing);
            });
            widgets::card(ui, self.palette, |ui| {
                self.device_management_panel(ui, None, live.take())
            });
            return;
        }

        let canvas_w = width - panel_w - gap;
        let origin = ui.cursor().min;
        let mut column =
            |id, x, width| {
                ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(
                    egui::Rect::from_min_size(origin + vec2(x, 0.0), vec2(width, 0.0)),
                ))
            };
        let mut left = column("arrangement-column", 0.0, canvas_w);
        let mut right = column("device-column", canvas_w + gap, panel_w);
        let mut arrangement = widgets::card_frame(self.palette).begin(&mut left);
        let mut inspector = widgets::card_frame(self.palette).begin(&mut right);
        let zoom = self.arrangement_header(&mut arrangement.content_ui);
        let map_top = arrangement.content_ui.cursor().min.y;
        let min_bottom = map_top + map::MIN_CANVAS_HEIGHT;
        self.device_management_panel(&mut inspector.content_ui, Some(min_bottom), live);
        let bottom = min_bottom.max(inspector.content_ui.min_rect().bottom());
        self.arrangement_map(
            &mut arrangement.content_ui,
            bottom - map_top,
            zoom,
            layout_editable,
            crossing,
        );
        inspector.content_ui.expand_to_include_y(bottom);
        ui.allocate_rect(
            arrangement
                .end(&mut left)
                .rect
                .union(inspector.end(&mut right).rect),
            egui::Sense::hover(),
        );
    }

    fn arrangement_header(&self, ui: &mut Ui) -> Option<map::ZoomAction> {
        let p = self.palette;
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.spacing_mut().interact_size.y = 20.0;
        let zoom = ui
            .horizontal(|ui| {
                ui.label(
                    RichText::new("Screen arrangement")
                        .font(theme::bold(17.0))
                        .color(p.text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    map::zoom_controls(ui, p)
                })
                .inner
            })
            .inner;
        ui.add_space(2.0);
        ui.label(
            RichText::new("Drag monitors or click a tile to inspect and configure that device.")
                .font(theme::regular(12.5))
                .color(p.text_dim()),
        );
        ui.add_space(10.0);

        zoom
    }

    fn arrangement_map(
        &mut self,
        ui: &mut Ui,
        height: f32,
        zoom: Option<map::ZoomAction>,
        editable: bool,
        crossing: Option<crate::arrangement::Crossing>,
    ) {
        let prev_selected = self.selected;
        let prev_local = self.local_selected;
        self.map.show(
            ui,
            self.palette,
            height,
            &mut self.icons,
            &self.local,
            &mut self.devices,
            &mut self.selected,
            &mut self.local_selected,
            self.paused,
            self.multi,
            zoom,
            editable,
            crossing,
        );
        if self.selected != prev_selected || self.local_selected != prev_local {
            if !self.local_selected {
                self.sync_draft_to_selection();
                if let Some(d) = self.devices.get(self.selected) {
                    self.transfers.focus_recipient(d.number);
                }
            }
            ui.ctx().request_repaint();
        }
    }

    fn device_management_panel(
        &mut self,
        ui: &mut Ui,
        footer_bottom: Option<f32>,
        mut live: Option<&mut crate::HopscotApp>,
    ) {
        let p = self.palette;
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 9.0;
        ui.spacing_mut().interact_size.y = 24.0;

        self.device_picker(ui);
        let connected = live.as_ref().is_none_or(|app| app.connected);
        let config_ready = connected
            && live
                .as_ref()
                .is_none_or(|app| !app.live_devices.is_saving());

        let peer = (!self.local_selected)
            .then(|| self.devices.get(self.selected))
            .flatten();
        let (name, endpoint, hostname, display, platform) = match peer {
            Some(d) => (
                d.name().to_owned(),
                d.endpoint(),
                if d.paired_hostname.is_empty() {
                    d.hostname.as_str()
                } else {
                    d.paired_hostname.as_str()
                },
                d.display_resolution(),
                d.os_label.as_str(),
            ),
            None => (
                self.local.name().to_owned(),
                self.local.endpoint(),
                self.local.hostname.as_str(),
                self.local.display_resolution(),
                self.local.os_label.as_str(),
            ),
        };
        let os_icon = IconKind::from_os_label(platform);
        let mut hostname = hostname.to_owned();
        let platform = platform.to_owned();
        let username = peer
            .filter(|device| !device.username.is_empty())
            .map(|device| device.username.clone());

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let (badge, _) = ui.allocate_exact_size(vec2(42.0, 42.0), egui::Sense::hover());
            ui.painter().rect(
                badge,
                10,
                p.inset(),
                Stroke::new(1.0, p.glass(0.08)),
                egui::StrokeKind::Inside,
            );
            self.icons.paint_at(
                ui.ctx(),
                ui.painter(),
                badge.center(),
                24.0,
                os_icon,
                p.text(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(app) = live.as_deref_mut() {
                    app.all_sharing_button(ui);
                }
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    inspector_text(ui, &name, theme::bold(17.0), p.text());
                    inspector_text(ui, &endpoint, theme::regular(12.0), p.text_dim());
                });
            });
        });
        inspector_divider(ui, p);

        if !self.local_selected
            && let Some(device) = self.devices.get_mut(self.selected)
        {
            ui.add_enabled_ui(connected, |ui| {
                sharing_row(
                    ui,
                    &mut device.sharing,
                    "Keyboard and mouse",
                    theme::glyph::MONITOR,
                    p,
                );
            });
            if let Some(app) = live.as_deref_mut()
                && let Some(handle) = device.handle
            {
                app.live_layout_sync_row(ui, handle, p);
                app.live_clipboard_row(ui, &mut self.icons, handle, p);
            } else {
                sharing_row(
                    ui,
                    &mut device.local_clipboard,
                    "Clipboard sync",
                    theme::glyph::COPY,
                    p,
                );
                let status = match device.clipboard_state(self.paused) {
                    ClipboardState::Waiting => Some("Awaiting peer consent"),
                    ClipboardState::Paused => Some("Sharing paused"),
                    _ => None,
                };
                if let Some(status) = status {
                    ui.label(
                        RichText::new(status)
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                }
            }
            inspector_divider(ui, p);
        }

        inspector_heading(ui, "Connection details", p);
        ui.columns(2, |cols| {
            detail_cell(
                &mut cols[0],
                "Transport",
                "DTLS / UDP",
                theme::glyph::LINK,
                p,
            );
            detail_cell(&mut cols[1], "Display", &display, theme::glyph::MONITOR, p);
        });
        ui.columns(2, |cols| {
            detail_cell(&mut cols[0], "Hostname", &hostname, theme::glyph::RADIO, p);
            detail_cell(
                &mut cols[1],
                "Platform",
                &platform,
                theme::glyph::MONITOR,
                p,
            );
        });

        if let Some(username) = username {
            detail_cell(ui, "Username", &username, theme::glyph::USER, p);
        }

        inspector_divider(ui, p);
        ui.horizontal(|ui| {
            inspector_heading(ui, "Configuration", p);
            let remaining = self.draft.saved_notice.map_or(Duration::ZERO, |at| {
                Duration::from_secs(10).saturating_sub(at.elapsed())
            });
            if !remaining.is_zero() && !self.draft.editing && !self.local_selected {
                ui.ctx().request_repaint_after(remaining);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Saved")
                            .font(theme::semibold(12.0))
                            .color(Color32::from_rgb(42, 124, 72)),
                    );
                });
            }
        });

        if self.local_selected || self.devices.is_empty() {
            config_field(
                ui,
                "Hostname",
                &mut hostname,
                theme::glyph::RADIO,
                false,
                0.0,
                p,
            );
            config_field(
                ui,
                "Listen port",
                &mut self.local.port.to_string(),
                theme::glyph::LINK,
                false,
                0.0,
                p,
            );
            return;
        }

        let editing = self.draft.editing;
        let edit_strength = theme::anim_bool(
            ui.ctx(),
            ("device-config-edit", self.draft.device_number),
            editing,
            0.18,
        );
        for (label, value, glyph) in [
            (
                "Display nickname",
                &mut self.draft.nickname,
                theme::glyph::USER,
            ),
            ("Hostname", &mut self.draft.hostname, theme::glyph::RADIO),
            ("IP addresses", &mut self.draft.ips_text, theme::glyph::LINK),
            (
                "Connection port",
                &mut self.draft.port_text,
                theme::glyph::SETTINGS,
            ),
        ] {
            config_field(ui, label, value, glyph, editing, edit_strength, p);
        }
        if editing && let Some(err) = &self.draft.error {
            ui.label(
                RichText::new(err)
                    .font(theme::semibold(12.0))
                    .color(Color32::from_rgb(165, 56, 56)),
            );
        }

        if let Some(bottom) = footer_bottom {
            ui.add_space((bottom - ui.cursor().min.y - 58.0).max(0.0));
        }
        inspector_divider(ui, p);
        ui.add_enabled_ui(config_ready, |ui| {
            ui.horizontal(|ui| {
                if self
                    .icons
                    .pill_svg(ui, "Remove device", IconKind::DeleteDevice, false, p)
                    .clicked()
                {
                    self.draft.confirm_remove = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    if self.draft.editing {
                        if self
                            .icons
                            .pill_svg(ui, "Save changes", IconKind::SaveChanges, true, p)
                            .clicked()
                        {
                            self.save_draft();
                        }
                        if widgets::pill(ui, "Cancel", None, false, p).clicked() {
                            self.draft.cancel(&self.devices[self.selected]);
                        }
                    } else if self
                        .icons
                        .pill_svg(ui, "Edit configuration", IconKind::EditConfig, true, p)
                        .clicked()
                    {
                        self.draft = EditDraft::from_device(&self.devices[self.selected]);
                        self.draft.editing = true;
                    }
                });
            })
        });
    }

    fn device_picker(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let current = (!self.local_selected)
            .then_some(self.selected)
            .filter(|i| *i < self.devices.len());
        let local_name = format!("{} (Local)", self.local.name());
        let local_kind = IconKind::from_os_label(&self.local.os_label);
        let (name, kind) = current.map_or((local_name.as_str(), local_kind), |i| {
            let device = &self.devices[i];
            (device.name(), IconKind::from_os_label(&device.os_label))
        });
        let trigger = device_choice(ui, &mut self.icons, name, kind, false, true, p);
        let mut next = current;
        choice_popup(&trigger, p).show(|ui| {
            ui.set_width(trigger.rect.width() - 12.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            let choices = std::iter::once((None, local_name.as_str(), local_kind)).chain(
                self.devices
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (Some(i), d.name(), IconKind::from_os_label(&d.os_label))),
            );
            for (index, name, kind) in choices {
                if device_choice(ui, &mut self.icons, name, kind, index == current, false, p)
                    .clicked()
                {
                    next = index;
                    ui.close();
                }
            }
        });
        if next != current {
            if let Some(index) = next {
                self.select_peer(index);
            } else {
                self.local_selected = true;
            }
        }
    }

    fn remove_dialog(&mut self, ctx: &egui::Context) -> bool {
        if !self.draft.confirm_remove {
            return false;
        }
        let Some(device) = self
            .devices
            .get(self.selected)
            .filter(|d| !self.local_selected && d.number == self.draft.device_number)
        else {
            self.draft.confirm_remove = false;
            return false;
        };
        let p = self.palette;
        let mut confirmed = false;
        let modal = widgets::dialog("preview-remove-device", p).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(
                RichText::new("Remove device?")
                    .font(theme::bold(19.0))
                    .color(p.text()),
            );
            ui.label(
                RichText::new(format!(
                    "Remove {} from your paired devices? You can pair it again later.",
                    device.name()
                ))
                .font(theme::regular(14.0))
                .color(p.text_dim())
                .line_height(Some(21.0)),
            );
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self
                    .icons
                    .pill_svg(ui, "Remove device", IconKind::DeleteDevice, true, p)
                    .clicked()
                {
                    confirmed = true;
                    ui.close();
                }
                if widgets::pill(ui, "Cancel", None, false, p).clicked() {
                    ui.close();
                }
            });
        });
        if confirmed || modal.should_close() {
            self.draft.confirm_remove = false;
        }
        confirmed
    }
}

fn inspector_divider(ui: &mut Ui, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0, p.glass(0.10));
}

fn inspector_heading(ui: &mut Ui, label: &str, p: Palette) {
    ui.label(
        RichText::new(label)
            .font(theme::semibold(13.0))
            .color(p.text_dim()),
    );
}

fn inspector_text(ui: &mut Ui, value: &str, font: egui::FontId, color: Color32) {
    ui.add(egui::Label::new(RichText::new(value).font(font).color(color)).truncate())
        .on_hover_text(value);
}

fn inspector_icon(ui: &mut Ui, glyph: char, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 18.0), egui::Sense::hover());
    widgets::icon_at(ui, rect.center(), glyph, 15.0, p.text_dim());
}

pub(crate) fn sharing_row(
    ui: &mut Ui,
    enabled: &mut bool,
    label: &str,
    glyph: char,
    p: Palette,
) -> egui::Response {
    ui.horizontal(|ui| {
        inspector_icon(ui, glyph, p);
        ui.label(RichText::new(label).font(theme::semibold(13.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::switch(ui, enabled, label, p)
        })
        .inner
    })
    .inner
}

fn detail_cell(ui: &mut Ui, label: &str, value: &str, glyph: char, p: Palette) {
    ui.horizontal(|ui| {
        inspector_icon(ui, glyph, p);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            inspector_text(ui, label, theme::regular(12.0), p.text_dim());
            inspector_text(ui, value, theme::semibold(13.0), p.text());
        });
    });
}

fn config_field(
    ui: &mut Ui,
    name: &str,
    value: &mut String,
    glyph: char,
    editing: bool,
    strength: f32,
    p: Palette,
) {
    ui.horizontal(|ui| {
        inspector_icon(ui, glyph, p);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let label = ui.label(
                RichText::new(name)
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
            let field = config_text_input(
                ui,
                egui::TextEdit::singleline(value)
                    .interactive(editing)
                    .hint_text("Unset")
                    .desired_width(f32::INFINITY),
                strength,
                p,
            )
            .labelled_by(label.id);
            if editing && name == "IP addresses" {
                field.on_hover_text("Separate multiple IP addresses with commas.");
            } else if !editing {
                field.on_hover_text(value.as_str());
            }
        });
    });
}

pub(crate) fn config_text_input(
    ui: &mut Ui,
    input: egui::TextEdit<'_>,
    strength: f32,
    p: Palette,
) -> egui::Response {
    let frame = Frame::new()
        .fill(widgets::lerp(p.inset(), p.surface(), strength))
        .inner_margin(Margin::symmetric(8, 3))
        .corner_radius(8)
        .stroke(Stroke::new(1.0, p.glass(0.08 + 0.15 * strength)));
    let field = ui.add(
        input
            .font(theme::regular(14.0))
            .text_color(p.text())
            .align(egui::Align2::LEFT_CENTER)
            .frame(frame),
    );
    if field.has_focus() {
        ui.painter().rect_stroke(
            field.rect,
            8,
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    field
}

pub(crate) fn choice_popup<'a>(trigger: &'a egui::Response, p: Palette) -> egui::Popup<'a> {
    egui::Popup::menu(trigger).gap(5.0).frame(
        Frame::new()
            .fill(p.menu())
            .stroke(Stroke::new(1.0, p.control_border()))
            .corner_radius(12)
            .inner_margin(5)
            .shadow(egui::Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_black_alpha(26),
            }),
    )
}

pub(crate) fn device_choice(
    ui: &mut Ui,
    icons: &mut IconCache,
    name: &str,
    kind: IconKind,
    selected: bool,
    trigger: bool,
    p: Palette,
) -> egui::Response {
    picker_row(ui, name, Some((icons, kind)), selected, trigger, p)
}

pub(crate) fn picker_row(
    ui: &mut Ui,
    name: &str,
    icon: Option<(&mut IconCache, IconKind)>,
    selected: bool,
    trigger: bool,
    p: Palette,
) -> egui::Response {
    use egui::{CursorIcon, Rect, Sense};
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    if trigger {
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    } else {
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
        });
    }
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let fill = if trigger || selected {
        p.control(hover)
    } else {
        p.glass(0.055 * hover)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        9,
        fill,
        if trigger {
            Stroke::new(1.0, p.control_border())
        } else {
            Stroke::NONE
        },
        egui::StrokeKind::Inside,
    );
    widgets::focus_ring(ui, &response, rect, 9.0, p);
    let mut text_left = 12.0;
    if let Some((icons, kind)) = icon {
        let icon_size = kind.size(16.0).min(26.0);
        let tile_size = (icon_size + 6.0).max(25.0);
        let center = rect.left_center() + vec2(9.5 + tile_size / 2.0, 0.0);
        painter.rect_filled(
            Rect::from_center_size(center, Vec2::splat(tile_size)),
            7,
            p.surface(),
        );
        icons.paint_at(ui.ctx(), painter, center, icon_size, kind, p.text());
        text_left = 17.0 + tile_size;
    }
    let text_right = if trigger || selected { 36.0 } else { 12.0 };
    let mut text = egui::text::LayoutJob::simple(
        name.to_owned(),
        theme::semibold(14.0),
        p.text(),
        (rect.width() - text_left - text_right).max(1.0),
    );
    text.wrap.max_rows = 1;
    let galley = painter.layout_job(text);
    painter.galley(
        rect.left_center() + vec2(text_left, -galley.size().y / 2.0),
        galley,
        p.text(),
    );
    if trigger || selected {
        let glyph = if trigger {
            theme::glyph::CHEVRON_DOWN
        } else {
            theme::glyph::CHECK
        };
        widgets::icon_at(
            ui,
            rect.right_center() - vec2(16.0, 0.0),
            glyph,
            15.0,
            p.text(),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nickname_edit_keeps_hostname_and_ips_separate() {
        let mut device = Device::sample(
            2,
            "ThinkPad",
            "rupesh-thinkpad",
            "192.168.0.102",
            "Windows 11",
            Position::Left,
            true,
            true,
            true,
        );
        device.nickname = "Work Laptop".into();
        assert_eq!(device.name(), "Work Laptop");
        assert_eq!(device.hostname, "rupesh-thinkpad");
        assert_eq!(device.ip, "192.168.0.102");

        device.nickname.clear();
        assert_eq!(device.name(), "rupesh-thinkpad");
    }

    #[test]
    fn clipboard_state_reflects_consent_offline_and_pause() {
        let mut d = Device::sample(
            2,
            "ThinkPad",
            "rupesh-thinkpad",
            "192.168.0.102",
            "Windows 11",
            Position::Left,
            true,
            true,
            true,
        );
        assert_eq!(d.clipboard_state(false), ClipboardState::Active);
        assert_eq!(d.clipboard_state(true), ClipboardState::Paused);
        d.remote_clipboard = false;
        assert_eq!(d.clipboard_state(false), ClipboardState::Waiting);
        d.online = false;
        assert_eq!(d.clipboard_state(false), ClipboardState::PeerOffline);
        assert_eq!(d.status(false), "Offline");
        d.handle = Some(0);
        assert_eq!(d.status(false), "Paired");
        assert_eq!(d.status(true), "Paused");
        d.online = true;
        d.input_ready = false;
        assert_eq!(d.status(false), "Input unavailable");
        d.adjacent = false;
        assert_eq!(d.status(false), "Connected");
        d.local_clipboard = false;
        assert_eq!(d.clipboard_state(false), ClipboardState::Off);
    }

    #[test]
    fn edit_mode_cancel_restores_saved_fields() {
        let d = Device::sample(
            2,
            "ThinkPad",
            "rupesh-thinkpad",
            "192.168.0.102",
            "Windows 11",
            Position::Left,
            true,
            true,
            true,
        );
        let mut draft = EditDraft::from_device(&d);
        assert!(!draft.editing);
        draft.editing = true;
        draft.nickname = "Temp".into();
        draft.port_text = "9999".into();
        draft.cancel(&d);
        assert!(!draft.editing);
        assert_eq!(draft.nickname, "ThinkPad");
        assert_eq!(draft.port_text, d.port.to_string());
    }
}
