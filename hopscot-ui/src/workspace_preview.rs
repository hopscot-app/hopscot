//! In-app design review for the combined Workspace. All displayed data is illustrative.

mod map;
mod transfers;

use crate::arrangement::{Placement, Resolution};
use crate::clipboard_fixture::ClipboardState;
use lan_mouse_ipc::Position;

use egui::{self, Align, Align2, Color32, Frame, Layout, Margin, RichText, Ui, vec2};
use hopscot_ui::{
    brand,
    theme::{self, Palette, glyph},
    widgets,
};

pub(crate) fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.github.revanthlol.Hopscot.WorkspacePreview")
            .with_title("Hopscot · Workspace preview")
            .with_decorations(false)
            .with_transparent(true)
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1000.0, 700.0])
            .with_icon(brand::icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Hopscot Workspace preview",
        options,
        Box::new(|cc| {
            let palette = Palette::hopscot(true);
            theme::install_fonts(&cc.egui_ctx);
            theme::install_style(&cc.egui_ctx, palette);
            Ok(Box::new(Preview {
                palette,
                logo: brand::texture(&cc.egui_ctx),
                paused: false,
                devices: vec![
                    Device::sample(
                        2,
                        "ThinkPad",
                        "rupesh-thinkpad",
                        "192.0.2.20",
                        Position::Left,
                        true,
                        true,
                        true,
                    ),
                    Device::sample(
                        3,
                        "Studio PC",
                        "studio-pc",
                        "192.0.2.30",
                        Position::Right,
                        true,
                        false,
                        false,
                    ),
                    Device::sample(
                        4,
                        "Travel Laptop",
                        "travel-laptop",
                        "192.0.2.40",
                        Position::Top,
                        false,
                        true,
                        true,
                    ),
                ],
                selected: 0,
                edit: None,
                remove: false,
                multi: false,
                transfers: transfers::Transfers::default(),
                notice: None,
                map: map::ScreenMap::default(),
            }))
        }),
    )
}

struct Preview {
    palette: Palette,
    logo: egui::TextureHandle,
    paused: bool,
    devices: Vec<Device>,
    selected: usize,
    edit: Option<Device>,
    remove: bool,
    multi: bool,
    transfers: transfers::Transfers,
    notice: Option<&'static str>,
    map: map::ScreenMap,
}

#[derive(Clone)]
struct Device {
    number: usize,
    nickname: String,
    computer_name: String,
    hostname: String,
    ips: String,
    port: String,
    placement: Placement,
    resolution: Resolution,
    online: bool,
    sharing: bool,
    clipboard: bool,
    peer_consent: bool,
    clipboard_key: usize,
}

impl Device {
    #[expect(clippy::too_many_arguments)]
    fn sample(
        number: usize,
        name: &str,
        hostname: &str,
        ip: &str,
        edge: Position,
        online: bool,
        sharing: bool,
        consent: bool,
    ) -> Self {
        Self {
            number,
            nickname: name.into(),
            computer_name: hostname.into(),
            hostname: hostname.into(),
            ips: ip.into(),
            port: "4242".into(),
            placement: Placement { edge, offset: 0.0 },
            resolution: Resolution::default(),
            online,
            sharing,
            clipboard: consent,
            peer_consent: consent,
            clipboard_key: 0,
        }
    }

    fn name(&self) -> &str {
        if self.nickname.trim().is_empty() {
            &self.computer_name
        } else {
            self.nickname.trim()
        }
    }

    fn endpoint(&self) -> String {
        let addr = self
            .ips
            .split(',')
            .map(str::trim)
            .find(|ip| !ip.is_empty())
            .unwrap_or(&self.hostname);
        if addr.contains(':') {
            format!("[{addr}]:{}", self.port)
        } else {
            format!("{addr}:{}", self.port)
        }
    }

    fn size(&self) -> egui::Vec2 {
        self.resolution.canvas_size() * (168.0 / 144.0)
    }

    fn status(&self, paused: bool) -> &'static str {
        if !self.online {
            "Offline"
        } else if paused || !self.sharing {
            "Paused"
        } else {
            "Connected"
        }
    }

    fn clipboard_state(&self, paused: bool) -> ClipboardState {
        if !self.clipboard {
            ClipboardState::Off
        } else if !self.online {
            ClipboardState::PeerOffline
        } else if paused || !self.sharing {
            ClipboardState::Paused
        } else if !self.peer_consent || self.clipboard_key != 0 {
            ClipboardState::Waiting
        } else {
            ClipboardState::Active
        }
    }
}

impl Preview {
    fn sidebar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        egui::Panel::left("workspace_preview_sidebar")
            .exact_size(228.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar())
                    .corner_radius(theme::SURFACE_RADIUS)
                    .outer_margin(Margin::same(12))
                    .inner_margin(Margin::symmetric(12, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    brand::mark(ui, &self.logo);
                    ui.label(
                        RichText::new("HOPSCOT")
                            .font(theme::bold(17.5))
                            .extra_letter_spacing(1.0),
                    );
                });
                ui.add_space(22.0);
                if widgets::sidebar_cta(ui, "Pair device", glyph::LINK, false, 0.0, p).clicked() {
                    self.notice = Some("Pairing stays in its existing flow.");
                }
                ui.add_space(10.0);
                widgets::sidebar_item(ui, "Workspace", glyph::MONITOR, true, 0.0, p);
                for (name, icon) in [("Settings", glyph::SETTINGS), ("Diagnostics", glyph::RADIO)] {
                    if widgets::sidebar_item(ui, name, icon, false, 0.0, p).clicked() {
                        self.notice = Some("This preview covers Workspace.");
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(
                        RichText::new("Design preview · sample devices")
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                });
            });
    }

    fn header(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Workspace")
                    .font(theme::bold(27.0))
                    .extra_letter_spacing(-0.4),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(96.0);
                let label = if self.paused {
                    "Resume input sharing"
                } else {
                    "Pause input sharing"
                };
                if ui.button(label).clicked() {
                    self.paused = !self.paused;
                }
                ui.add_space(6.0);
                let count = self.transfers.incoming_count();
                let label = if count == 0 {
                    "Transfers".into()
                } else {
                    format!("Transfers ({count})")
                };
                if ui.button(label).clicked() {
                    self.transfers.open_for(
                        self.devices
                            .get(self.selected)
                            .map_or(0, |device| device.number),
                    );
                }
                let (status, color) =
                    if self.paused || !self.devices.iter().any(|peer| peer.sharing) {
                        ("Sharing paused", p.text_dim())
                    } else {
                        ("Sharing active", Color32::from_rgb(32, 104, 65))
                    };
                ui.label(
                    RichText::new(status)
                        .font(theme::semibold(13.0))
                        .color(color),
                );
            });
        });
        ui.add_space(3.0);
        ui.label(
            RichText::new("Arrange screens and manage sharing between your computers.")
                .font(theme::regular(14.0))
                .color(p.text_dim()),
        );
        if let Some(notice) = self.notice {
            ui.label(
                RichText::new(notice)
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        }
    }

    fn arrangement(&mut self, ui: &mut Ui) {
        let p = self.palette;
        widgets::card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Screen arrangement").font(theme::bold(19.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(&mut self.multi, "Multi-monitor preview");
                });
            });
            ui.label(RichText::new("Drag a display to arrange it. Drag the background or scroll with two fingers to pan.")
                .font(theme::regular(13.0)).color(p.text_dim()));
            ui.add_space(9.0);
            self.map.show(
                ui,
                p,
                &mut self.devices,
                &mut self.selected,
                self.paused,
                self.multi,
            );
        });
    }

    fn inspector(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(device) = self.devices.get_mut(self.selected) else {
            widgets::card(ui, p, |ui| {
                ui.label("No paired computers");
            });
            return;
        };
        widgets::card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(device.name()).font(theme::bold(21.0))).truncate(),
            )
            .on_hover_text(device.name());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(device.status(self.paused))
                        .font(theme::semibold(13.0))
                        .color(p.text_dim()),
                );
                if ui.button("Edit device").clicked() {
                    self.edit = Some(device.clone());
                    self.remove = false;
                    self.notice = None;
                }
            });
            ui.label(
                RichText::new(device.endpoint())
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(6.0);

            for (label, value) in [
                ("Keyboard and mouse", &mut device.sharing),
                ("Clipboard sync", &mut device.clipboard),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).font(theme::regular(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::switch(ui, value, label, p);
                    });
                });
            }
            let clipboard = device.clipboard_state(self.paused);
            ui.label(RichText::new(clipboard.label()).font(theme::semibold(13.0)));
            egui::CollapsingHeader::new("Clipboard details").show(ui, |ui| {
                ui.label(clipboard.detail());
                egui::ComboBox::from_id_salt(("clipboard-identity", device.number))
                    .selected_text(if device.clipboard_key == 0 { "Paired certificate" } else { "Manually authorized key" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut device.clipboard_key, 0, "Paired certificate");
                        ui.selectable_value(&mut device.clipboard_key, 1, "Manually authorized key");
                    });
                if device.clipboard_key != 0 {
                    ui.label("This sample key has no code pairing. Select the paired certificate to continue.");
                }
                ui.label("Both computers opt in once per pairing. Plain text up to 64 KiB. Offline copies stay local.");
                if clipboard == ClipboardState::Waiting && ui.button("Simulate other computer opting in").clicked() {
                    device.peer_consent = true;
                }
            });
            ui.add_space(10.0);
            let transfers = self.transfers.incoming_count();
            let label = if transfers == 0 {
                "File transfers".into()
            } else {
                format!("File transfers ({transfers} incoming)")
            };
            if ui.button(label).clicked() {
                self.transfers.open_for(device.number);
            }
            ui.add_space(12.0);
            ui.separator();
            for (label, value) in [
                ("Hostname", device.hostname.as_str()),
                ("IP addresses", device.ips.as_str()),
                ("Port", device.port.as_str()),
            ] {
                ui.label(
                    RichText::new(label)
                        .font(theme::semibold(12.0))
                        .color(p.text_dim()),
                );
                ui.add(
                    egui::Label::new(RichText::new(value).font(theme::regular(13.0)))
                        .wrap()
                        .selectable(true),
                );
            }
        });
    }

    fn paired_computers(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Paired computers").font(theme::bold(17.0)));
        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            for (i, peer) in self.devices.iter().enumerate() {
                let label = format!("{} · {}", peer.name(), peer.status(self.paused));
                if ui
                    .selectable_label(i == self.selected, label)
                    .on_hover_text(peer.endpoint())
                    .clicked()
                {
                    self.selected = i;
                }
            }
        });
    }

    fn device_editor(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.edit else { return };
        let mut close = false;
        let mut delete = false;
        let mut open = true;
        egui::Window::new("Edit device")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(426.0)
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                if self.remove {
                    ui.label(format!("Remove {} from this preview?", edit.name()));
                    ui.horizontal(|ui| {
                        if ui.button("Keep device").clicked() {
                            self.remove = false;
                        }
                        if ui.button("Remove device").clicked() {
                            delete = true;
                        }
                    });
                    return;
                }
                for (label, value, hint) in [
                    (
                        "Display nickname",
                        &mut edit.nickname,
                        edit.computer_name.as_str(),
                    ),
                    (
                        "Hostname",
                        &mut edit.hostname,
                        "Optional with an IP address",
                    ),
                    ("IP addresses", &mut edit.ips, "Comma-separated addresses"),
                    ("Input port", &mut edit.port, "4242"),
                ] {
                    ui.label(label);
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .hint_text(hint)
                            .desired_width(410.0),
                    );
                }
                ui.label("The nickname only changes how this computer appears here.");
                if let Some(error) = self.notice {
                    ui.label(error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Remove device").clicked() {
                        self.remove = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                    if widgets::pill(ui, "Save device", Some(glyph::CHECK), true, self.palette)
                        .clicked()
                    {
                        edit.hostname = edit.hostname.trim().into();
                        edit.ips = edit.ips.trim().into();
                        edit.port = edit.port.trim().into();
                        let valid_ips = edit.ips.is_empty()
                            || edit
                                .ips
                                .split(',')
                                .all(|ip| ip.trim().parse::<std::net::IpAddr>().is_ok());
                        if !valid_ips || (edit.ips.is_empty() && edit.hostname.is_empty()) {
                            self.notice =
                                Some("Enter a hostname or valid comma-separated IP addresses.");
                        } else if edit
                            .port
                            .parse::<u16>()
                            .ok()
                            .filter(|port| *port > 0)
                            .is_none()
                        {
                            self.notice = Some("Enter a port from 1 to 65535.");
                        } else if let Some(device) = self
                            .devices
                            .iter_mut()
                            .find(|device| device.number == edit.number)
                        {
                            *device = edit.clone();
                            close = true;
                        }
                    }
                });
            });
        if delete {
            self.devices.retain(|device| device.number != edit.number);
            self.selected = self.selected.min(self.devices.len().saturating_sub(1));
            self.map.clear();
        }
        if close || delete || !open {
            self.edit = None;
            self.notice = None;
        }
    }
}

impl eframe::App for Preview {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        self.transfers.update(&ctx);
        let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        Frame::new()
            .fill(p.bg())
            .corner_radius(if maximized { 0 } else { theme::SURFACE_RADIUS })
            .show(ui, |ui| {
                super::titlebar::drag_strip(ui, &ctx, frame);
                self.sidebar(ui);
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                Frame::new()
                                    .inner_margin(Margin {
                                        left: 18,
                                        right: 24,
                                        top: 22,
                                        bottom: 22,
                                    })
                                    .show(ui, |ui| {
                                        self.header(ui);
                                        ui.add_space(21.0);
                                        let width = ui.available_width();
                                        let inspector = (width * 0.29).clamp(260.0, 316.0);
                                        if width >= 850.0 {
                                            ui.horizontal_top(|ui| {
                                                ui.spacing_mut().item_spacing.x = 20.0;
                                                ui.allocate_ui_with_layout(
                                                    vec2(width - inspector - 20.0, 0.0),
                                                    Layout::top_down(Align::Min),
                                                    |ui| self.arrangement(ui),
                                                );
                                                ui.allocate_ui_with_layout(
                                                    vec2(inspector, 0.0),
                                                    Layout::top_down(Align::Min),
                                                    |ui| self.inspector(ui),
                                                );
                                            });
                                        } else {
                                            self.arrangement(ui);
                                            ui.add_space(16.0);
                                            self.inspector(ui);
                                        }
                                        ui.add_space(20.0);
                                        self.paired_computers(ui);
                                    });
                            });
                    });
                if super::titlebar::draw(ui, &ctx, p) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        self.device_editor(&ctx);
        self.transfers.show(&ctx, &self.devices, self.palette);
    }
}
