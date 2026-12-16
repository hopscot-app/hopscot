//! Revamped Settings screen preview (`--settings-preview` or Settings tab in `--workspace-preview`).
//!
//! Uses Hopscot's native `theme`, `widgets`, and bundled SVG icons, plus
//! preview-scoped components (theme segmented pill, port stepper, fingerprint
//! well, keycap badges, and inline authorized-peer rows) for visual review
//! before integrating into `main.rs`.

use std::time::{Duration, Instant};

use egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Rect, Response, RichText,
    Sense, Stroke, Ui, pos2, vec2,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};

use super::icons::{IconCache, IconKind, settings_icon};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseModePreview {
    NormalHideToTray,
    PerformanceExitGui,
}

#[derive(Clone)]
struct AuthorizedPeer {
    name: String,
    os_label: String,
    fingerprint: String,
}

pub(crate) struct SettingsPreview {
    pub light_theme: bool,
    reduced_motion: bool,
    applied_port: u16,
    port_draft: String,
    port_feedback: Option<(String, bool, Instant)>,
    local_fingerprint: String,
    copied_until: Option<Instant>,
    authorized: Vec<AuthorizedPeer>,
    revoking_idx: Option<usize>,
    trust_open: bool,
    trust_name: String,
    trust_fp: String,
    trust_error: Option<String>,
    recovery_feedback: Option<(String, Instant)>,
    close_mode: CloseModePreview,
}

impl Default for SettingsPreview {
    fn default() -> Self {
        Self {
            light_theme: true,
            reduced_motion: false,
            applied_port: 4242,
            port_draft: "4242".into(),
            port_feedback: None,
            local_fingerprint:
                "94:e6:f6:b2:4a:08:55:09:17:61:a4:7d:fe:87:d4:28:a9:11:74:0e:d3:30:2e:47:c2:94:f0:02:ff:b0:79"
                    .into(),
            copied_until: None,
            authorized: vec![
                AuthorizedPeer {
                    name: "windows".into(),
                    os_label: "Windows 11".into(),
                    fingerprint:
                        "52:d8:03:7f:d7:13:51:d6:31:94:ca:d1:7d:e3:d4:36:4a:ff:69:4b:41:08:d4:cb:bd:b2:53:e9:b2:eb:7c:58"
                            .into(),
                },
                AuthorizedPeer {
                    name: "192.168.66.120".into(),
                    os_label: "Windows 10".into(),
                    fingerprint:
                        "91:0c:5d:0d:86:77:60:c1:44:60:56:f5:11:11:5c:85:b9:6a:95:44:a6:87:75:6f:e4:39:1c:77:14:72:62:ae"
                            .into(),
                },
            ],
            revoking_idx: None,
            trust_open: false,
            trust_name: String::new(),
            trust_fp: String::new(),
            trust_error: None,
            recovery_feedback: None,
            close_mode: CloseModePreview::NormalHideToTray,
        }
    }
}

impl SettingsPreview {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        p: Palette,
        icons: &mut IconCache,
    ) {
        self.clear_expired_feedback(ctx);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 14.0;

            self.appearance_card(ui, ctx, p, icons);
            self.this_computer_card(ui, ctx, p, icons);
            self.authorized_computers_card(ui, p, icons);
            self.input_recovery_card(ui, ctx, p, icons);
            self.window_tray_card(ui, p, icons);
        });
    }

    fn clear_expired_feedback(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut needs_repaint_in: Option<Duration> = None;

        if let Some(until) = self.copied_until {
            if now >= until {
                self.copied_until = None;
            } else {
                needs_repaint_in = Some(until - now);
            }
        }
        if let Some((_, _, until)) = &self.port_feedback {
            if now >= *until {
                self.port_feedback = None;
            } else {
                let rem = *until - now;
                needs_repaint_in = Some(needs_repaint_in.map_or(rem, |d| d.min(rem)));
            }
        }
        if let Some((_, until)) = &self.recovery_feedback {
            if now >= *until {
                self.recovery_feedback = None;
            } else {
                let rem = *until - now;
                needs_repaint_in = Some(needs_repaint_in.map_or(rem, |d| d.min(rem)));
            }
        }
        if let Some(delay) = needs_repaint_in {
            ctx.request_repaint_after(delay);
        }
    }

    fn appearance_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        p: Palette,
        icons: &mut IconCache,
    ) {
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
                icons.draw(ui, settings_icon!("appearance"), 30.0, p.text_dim());
                ui.label(
                    RichText::new("Appearance")
                        .font(theme::bold(16.5))
                        .color(p.text()),
                );
                ui.add_space(6.0);
                if let Some(next) =
                    theme_segmented_pill(ui, self.light_theme, p, icons)
                {
                    self.light_theme = next;
                    ctx.request_repaint();
                }
                vertical_divider(ui, 22.0, p);
                if widgets::checkbox(ui, &mut self.reduced_motion, "Reduce interface motion", p)
                    .changed()
                {
                    theme::set_reduced_motion(ctx, self.reduced_motion);
                }
            });
        });
    }

    fn this_computer_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        p: Palette,
        icons: &mut IconCache,
    ) {
        let label_w = 158.0;
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| icons.draw(ui, settings_icon!("this-computer"), 30.0, p.text_dim()),
                "This computer",
                None,
                p,
            );
            ui.add_space(12.0);

            // Row 1: Input port
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 36.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    fixed_label(ui, "Input port", label_w, p);
                    let port_input = port_stepper(ui, &mut self.port_draft, p);
                    let submitted =
                        port_input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let dirty = self.port_draft.trim() != self.applied_port.to_string();
                    if icons
                        .pill_svg(ui, "Apply port", settings_icon!("apply"), true, p)
                        .clicked()
                        || submitted
                    {
                        match self.port_draft.trim().parse::<u16>() {
                            Ok(port) if port > 0 => {
                                self.applied_port = port;
                                self.port_draft = port.to_string();
                                self.port_feedback = Some((
                                    format!("Listening on UDP/TCP {port} (preview)."),
                                    false,
                                    Instant::now() + Duration::from_secs(3),
                                ));
                            }
                            _ => {
                                self.port_feedback = Some((
                                    "Enter a valid port from 1 to 65535.".into(),
                                    true,
                                    Instant::now() + Duration::from_secs(4),
                                ));
                            }
                        }
                    }
                    if dirty {
                        ui.label(
                            RichText::new("Unsaved")
                                .font(theme::regular(12.0))
                                .color(p.text_dim()),
                        );
                    }
                    if let Some((msg, is_err, _)) = &self.port_feedback {
                        let color = if *is_err {
                            Color32::from_rgb(200, 62, 62)
                        } else {
                            p.text_dim()
                        };
                        ui.label(RichText::new(msg).font(theme::regular(12.0)).color(color));
                    }
                },
            );

            ui.add_space(10.0);

            // Row 2: Public key fingerprint
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 36.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    fixed_label(ui, "Public key fingerprint", label_w, p);

                    let copy_w = 104.0;
                    let well_w = (ui.available_width() - copy_w - 12.0).max(160.0);
                    fingerprint_well(ui, &self.local_fingerprint, well_w, p);

                    let copied = self
                        .copied_until
                        .is_some_and(|until| Instant::now() < until);
                    let clicked = if copied {
                        action_pill(ui, "Copied", Some(theme::glyph::CHECK), false, p).clicked()
                    } else {
                        icons
                            .pill_svg(ui, "Copy", settings_icon!("copy"), false, p)
                            .clicked()
                    };
                    if clicked {
                        ctx.copy_text(self.local_fingerprint.clone());
                        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
                    }
                },
            );
        });
    }

    fn authorized_computers_card(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        icons: &mut IconCache,
    ) {
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    section_heading(
                        ui,
                        |ui| {
                            icons.draw(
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
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.trust_open {
                        "Close"
                    } else {
                        "Trust by fingerprint"
                    };
                    if icons
                        .pill_svg(ui, label, settings_icon!("fingerprint"), self.trust_open, p)
                        .clicked()
                    {
                        self.trust_open = !self.trust_open;
                        self.trust_error = None;
                    }
                });
            });

            if self.trust_open {
                ui.add_space(10.0);
                self.trust_inline_form(ui, p);
            }

            ui.add_space(12.0);
            if self.authorized.is_empty() {
                inset_box(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("No authorized computers yet. Pair a device or trust a SHA-256 fingerprint.")
                            .font(theme::regular(12.5))
                            .color(p.text_dim()),
                    );
                });
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let mut remove_idx = None;
                    for (idx, peer) in self.authorized.iter().enumerate() {
                        let confirming = self.revoking_idx == Some(idx);
                        inset_box(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                let os_icon = IconKind::from_os_label(&peer.os_label);
                                icons.draw(ui, os_icon, 28.0, p.text_dim());

                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new(&peer.name)
                                            .font(theme::semibold(13.5))
                                            .color(p.text()),
                                    );
                                    ui.label(
                                        RichText::new(&peer.fingerprint)
                                            .font(egui::FontId::monospace(11.5))
                                            .color(p.text_dim()),
                                    );
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if confirming {
                                        if action_pill(ui, "Cancel", None, false, p).clicked() {
                                            self.revoking_idx = None;
                                        }
                                        if destructive_pill(ui, "Confirm revoke", p).clicked() {
                                            remove_idx = Some(idx);
                                            self.revoking_idx = None;
                                        }
                                    } else if icons
                                        .pill_svg(ui, "Revoke", settings_icon!("revoke"), false, p)
                                        .clicked()
                                    {
                                        self.revoking_idx = Some(idx);
                                    }
                                });
                            });
                        });
                    }
                    if let Some(idx) = remove_idx {
                        self.authorized.remove(idx);
                    }
                });
            }
        });
    }

    fn trust_inline_form(&mut self, ui: &mut Ui, p: Palette) {
        inset_box(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                ui.add_sized(
                    [180.0, 34.0],
                    egui::TextEdit::singleline(&mut self.trust_name)
                        .hint_text("Computer name (e.g. Lab PC)"),
                );
                ui.add_sized(
                    [340.0, 34.0],
                    egui::TextEdit::singleline(&mut self.trust_fp)
                        .font(egui::FontId::monospace(12.0))
                        .hint_text("SHA-256 fingerprint (aa:bb:cc:...)"),
                );
                if action_pill(ui, "Trust device", Some(theme::glyph::CHECK), true, p).clicked() {
                    let fp = self.trust_fp.trim().to_owned();
                    let name = if self.trust_name.trim().is_empty() {
                        "Trusted computer".to_owned()
                    } else {
                        self.trust_name.trim().to_owned()
                    };
                    if fp.is_empty() {
                        self.trust_error = Some("Enter a SHA-256 fingerprint.".into());
                    } else {
                        self.authorized.push(AuthorizedPeer {
                            name,
                            os_label: "Unknown".into(),
                            fingerprint: fp,
                        });
                        self.trust_name.clear();
                        self.trust_fp.clear();
                        self.trust_error = None;
                        self.trust_open = false;
                    }
                }
            });
            if let Some(err) = &self.trust_error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(err)
                        .font(theme::regular(12.0))
                        .color(Color32::from_rgb(200, 62, 62)),
                );
            }
        });
    }

    fn input_recovery_card(
        &mut self,
        ui: &mut Ui,
        _ctx: &egui::Context,
        p: Palette,
        icons: &mut IconCache,
    ) {
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| {
                    icons.draw(
                        ui,
                        settings_icon!("input-recovery"),
                        30.0,
                        p.text_dim(),
                    )
                },
                "Input recovery",
                Some("Release the input capture if it gets stuck or isn't working."),
                p,
            );
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                icons.draw(ui, settings_icon!("keyboard"), 26.0, p.text_dim());
                ui.label(
                    RichText::new("Release shortcut")
                        .font(theme::regular(13.0))
                        .color(p.text_dim()),
                );
                ui.add_space(4.0);
                keycap(ui, "Ctrl", p);
                key_plus(ui, p);
                keycap(ui, "Shift", p);
                key_plus(ui, p);
                meta_keycap(ui, icons, p);
                key_plus(ui, p);
                keycap(ui, "Alt", p);

                ui.add_space(4.0);
                vertical_divider(ui, 22.0, p);
                ui.add_space(4.0);

                if icons
                    .pill_svg(
                        ui,
                        "Retry capture",
                        settings_icon!("retry"),
                        false,
                        p,
                    )
                    .clicked()
                {
                    self.recovery_feedback = Some((
                        "Capture session re-requested (preview).".into(),
                        Instant::now() + Duration::from_secs(3),
                    ));
                }
                if icons
                    .pill_svg(
                        ui,
                        "Retry emulation",
                        settings_icon!("retry"),
                        false,
                        p,
                    )
                    .clicked()
                {
                    self.recovery_feedback = Some((
                        "Emulation backend re-requested (preview).".into(),
                        Instant::now() + Duration::from_secs(3),
                    ));
                }

                if let Some((msg, _)) = &self.recovery_feedback {
                    ui.label(
                        RichText::new(msg)
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                }
            });
        });
    }

    fn window_tray_card(&mut self, ui: &mut Ui, p: Palette, icons: &mut IconCache) {
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            section_heading(
                ui,
                |ui| icons.draw(ui, settings_icon!("window-system-tray"), 30.0, p.text_dim()),
                "Window & system tray",
                Some("Choose what happens when you close the Hopscot window. The system tray stays accessible in both modes."),
                p,
            );
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                let normal_active = self.close_mode == CloseModePreview::NormalHideToTray;
                if action_pill(
                    ui,
                    "Normal mode (Hide to tray)",
                    normal_active.then_some(theme::glyph::CHECK),
                    normal_active,
                    p,
                )
                .clicked()
                {
                    self.close_mode = CloseModePreview::NormalHideToTray;
                }

                let perf_active = self.close_mode == CloseModePreview::PerformanceExitGui;
                if action_pill(
                    ui,
                    "Performance mode (Exit GUI on close)",
                    perf_active.then_some(theme::glyph::CHECK),
                    perf_active,
                    p,
                )
                .clicked()
                {
                    self.close_mode = CloseModePreview::PerformanceExitGui;
                }
            });
            ui.add_space(8.0);
            let note = match self.close_mode {
                CloseModePreview::NormalHideToTray => {
                    "Normal mode keeps the window hidden for instant (~16 ms) reopen (~60–115 MiB combined RAM, ~0% idle CPU/GPU)."
                }
                CloseModePreview::PerformanceExitGui => {
                    "Performance mode exits the GUI to free OpenGL memory and hands the tray to a lightweight headless tray process."
                }
            };
            ui.label(
                RichText::new(note)
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
        });
    }
}

// ---------------------------------------------------------------------------
// Preview-scoped design components
// ---------------------------------------------------------------------------

fn card<R>(ui: &mut Ui, p: Palette, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    Frame::new()
        .fill(p.surface())
        .stroke(Stroke::new(1.0, p.glass(0.08)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, add)
}

pub(crate) fn inset_box<R>(
    ui: &mut Ui,
    p: Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    Frame::new()
        .fill(p.inset())
        .stroke(Stroke::new(1.0, p.glass(0.08)))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, add)
}

pub(crate) fn section_heading(
    ui: &mut Ui,
    draw_icon: impl FnOnce(&mut Ui),
    title: &str,
    subtitle: Option<&str>,
    p: Palette,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.allocate_ui_with_layout(
            vec2(32.0, 32.0),
            Layout::centered_and_justified(egui::Direction::LeftToRight),
            draw_icon,
        );
        let mut heading = egui::text::LayoutJob::default();
        heading.append(
            title,
            0.0,
            egui::TextFormat::simple(theme::bold(16.5), p.text()),
        );
        if let Some(subtitle) = subtitle {
            heading.append("\n", 0.0, egui::TextFormat::default());
            heading.append(
                subtitle,
                0.0,
                egui::TextFormat::simple(theme::regular(12.5), p.text_dim()),
            );
        }
        ui.label(heading);
    });
}

pub(crate) fn fixed_label(ui: &mut Ui, text: &str, width: f32, p: Palette) {
    ui.allocate_ui_with_layout(
        vec2(width, 36.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.label(
                RichText::new(text)
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        },
    );
}

pub(crate) fn vertical_divider(ui: &mut Ui, height: f32, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter().line_segment(
        [rect.center_top(), rect.center_bottom()],
        Stroke::new(1.0, p.glass(0.10)),
    );
}

pub(crate) fn theme_segmented_pill(
    ui: &mut Ui,
    light_theme: bool,
    p: Palette,
    icons: &mut IconCache,
) -> Option<bool> {
    let seg_w = 104.0;
    let seg_h = 34.0;
    let pad = 3.0;
    let total = vec2(seg_w * 2.0 + pad * 2.0, seg_h + pad * 2.0);
    let (outer, _) = ui.allocate_exact_size(total, Sense::hover());
    ui.painter().rect(
        outer,
        total.y / 2.0,
        p.inset(),
        Stroke::new(1.0, p.glass(0.08)),
        egui::StrokeKind::Inside,
    );

    let selected_idx = if light_theme { 1.0 } else { 0.0 };
    let anim = theme::ease_out(theme::anim(
        ui.ctx(),
        "settings-preview-theme-seg",
        selected_idx,
        0.22,
    ));
    let pill = Rect::from_min_size(
        pos2(outer.left() + pad + anim * seg_w, outer.top() + pad),
        vec2(seg_w, seg_h),
    );
    ui.painter().rect_filled(pill, seg_h / 2.0, p.accent);

    let mut next = None;
    let items = [
        ("Dark", settings_icon!("theme-dark"), false),
        ("Light", settings_icon!("theme-light"), true),
    ];
    for (idx, (label, icon, target_light)) in items.into_iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            pos2(outer.left() + pad + idx as f32 * seg_w, outer.top() + pad),
            vec2(seg_w, seg_h),
        );
        let resp = ui
            .interact(
                seg_rect,
                egui::Id::unique(("settings-theme-seg", idx)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = widgets::named(resp, label);

        let sel_t = theme::anim_bool(
            ui.ctx(),
            egui::Id::unique(("settings-theme-sel", idx)),
            light_theme == target_light,
            0.16,
        );
        let text_color = widgets::lerp(p.text_dim(), widgets::on_fill(p.accent), sel_t);
        let icon_center = pos2(seg_rect.left() + 26.0, seg_rect.center().y);
        icons.paint_at(ui.ctx(), ui.painter(), icon_center, 22.0, icon, text_color);
        ui.painter().text(
            pos2(seg_rect.left() + 44.0, seg_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::semibold(13.0),
            text_color,
        );
        widgets::focus_ring(ui, &resp, seg_rect, seg_h / 2.0, p);
        if resp.clicked() && light_theme != target_light {
            next = Some(target_light);
        }
    }
    next
}

pub(crate) fn port_stepper(ui: &mut Ui, draft: &mut String, p: Palette) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(152.0, 36.0), Sense::hover());
    ui.painter().rect(
        rect,
        9.0,
        p.inset(),
        Stroke::new(1.0, p.glass(0.10)),
        egui::StrokeKind::Inside,
    );

    let text_rect = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.top()),
        pos2(rect.right() - 36.0, rect.bottom()),
    );
    let input = ui.place(
        text_rect,
        egui::TextEdit::singleline(draft)
            .frame(Frame::NONE)
            .clip_text(true)
            .align(Align2::LEFT_CENTER)
            .font(theme::semibold(14.0))
            .text_color(p.text())
            .desired_width(text_rect.width()),
    );
    widgets::focus_ring(ui, &input, rect, 9.0, p);
    let divider_x = rect.right() - 32.0;
    ui.painter().vline(
        divider_x,
        rect.top() + 6.0..=rect.bottom() - 6.0,
        Stroke::new(1.0, p.glass(0.12)),
    );

    let cx = rect.right() - 15.0;
    let cy = rect.center().y;
    for (offset_y, label, delta) in [(-8.0, "Increase port", 1i32), (8.0, "Decrease port", -1i32)] {
        let hit = Rect::from_center_size(pos2(cx, cy + offset_y), vec2(28.0, 16.0));
        let resp = widgets::named(
            ui.interact(hit, input.id.with(label), Sense::click()),
            label,
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            ui.painter().rect_filled(hit, 4.0, p.glass(0.09));
        }
        widgets::focus_ring(ui, &resp, hit, 4.0, p);
        let c = hit.center();
        let dy = if delta > 0 { -2.0 } else { 2.0 };
        let stroke = Stroke::new(1.5, p.text_dim());
        ui.painter()
            .line_segment([pos2(c.x - 3.2, c.y - dy), pos2(c.x, c.y + dy)], stroke);
        ui.painter()
            .line_segment([pos2(c.x, c.y + dy), pos2(c.x + 3.2, c.y - dy)], stroke);
        if resp.clicked() {
            let port = draft
                .trim()
                .parse::<u16>()
                .unwrap_or(lan_mouse_ipc::DEFAULT_PORT);
            let next = (i32::from(port) + delta).clamp(1, i32::from(u16::MAX));
            *draft = next.to_string();
        }
    }
    input
}

pub(crate) fn fingerprint_well(ui: &mut Ui, fp: &str, width: f32, p: Palette) {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
    ui.painter().rect(
        rect,
        9.0,
        p.inset(),
        Stroke::new(1.0, p.glass(0.08)),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(12.0, 0.0));
    let galley = ui.painter().layout_no_wrap(
        fp.to_owned(),
        egui::FontId::monospace(12.0),
        p.text(),
    );
    let clip_painter = ui.painter().with_clip_rect(inner);
    clip_painter.galley(
        pos2(inner.left(), inner.center().y - galley.size().y / 2.0),
        galley,
        p.text(),
    );
    resp.on_hover_text(fp);
}

pub(crate) fn key_plus(ui: &mut Ui, p: Palette) {
    ui.label(
        RichText::new("+")
            .font(theme::regular(12.5))
            .color(p.text_dim()),
    );
}

pub(crate) fn meta_keycap(ui: &mut Ui, icons: &mut IconCache, p: Palette) {
    if cfg!(target_os = "windows") {
        let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 28.0), Sense::hover());
        ui.painter().rect(
            rect,
            7.0,
            p.inset(),
            Stroke::new(1.0, p.glass(0.14)),
            egui::StrokeKind::Inside,
        );
        icons.paint_at(
            ui.ctx(),
            ui.painter(),
            rect.center(),
            13.0,
            IconKind::Windows,
            p.text(),
        );
        resp.on_hover_text("Windows key (Meta)");
    } else {
        keycap(ui, "Meta", p);
    }
}

pub(crate) fn keycap(ui: &mut Ui, label: &str, p: Palette) {
    let font = theme::semibold(12.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, p.text());
    let size = vec2((galley.size().x + 18.0).max(36.0), 28.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        7.0,
        p.inset(),
        Stroke::new(1.0, p.glass(0.14)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        p.text(),
    );
}

pub(crate) fn action_pill(
    ui: &mut Ui,
    label: &str,
    glyph: Option<char>,
    active: bool,
    p: Palette,
) -> Response {
    let font = theme::semibold(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let icon_w = if glyph.is_some() { 20.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 28.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = widgets::named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);

    let hover = theme::anim_bool(ui.ctx(), response.id.with("h"), response.hovered(), 0.14);
    let press = if response.is_pointer_button_down_on() {
        0.97
    } else {
        1.0
    };
    let draw_rect = Rect::from_center_size(rect.center(), rect.size() * press);

    let fill = if active {
        if response.hovered() {
            widgets::lerp(p.accent, p.text_dim(), 0.14)
        } else {
            p.accent
        }
    } else {
        widgets::lerp(p.inset(), p.glass(0.10), hover)
    };
    let fg = if active {
        widgets::on_fill(p.accent)
    } else {
        p.text()
    };
    let stroke = if active {
        Stroke::NONE
    } else {
        Stroke::new(1.0, p.glass(0.10))
    };

    ui.painter()
        .rect(draw_rect, draw_rect.height() / 2.0, fill, stroke, egui::StrokeKind::Inside);

    let content_w = icon_w + galley.size().x;
    let mut x = draw_rect.center().x - content_w / 2.0;
    if let Some(g) = glyph {
        widgets::icon_at(ui, pos2(x + 7.0, draw_rect.center().y), g, 14.0, fg);
        x += icon_w;
    }
    ui.painter().galley(
        pos2(x, draw_rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    widgets::focus_ring(ui, &response, draw_rect, draw_rect.height() / 2.0, p);
    response
}

fn destructive_pill(ui: &mut Ui, label: &str, p: Palette) -> Response {
    let danger = Color32::from_rgb(165, 41, 49);
    let font = theme::semibold(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    let size = vec2(galley.size().x + 28.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = widgets::named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if response.hovered() {
        Color32::from_rgb(190, 48, 57)
    } else {
        danger
    };
    ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        Color32::WHITE,
    );
    widgets::focus_ring(ui, &response, rect, rect.height() / 2.0, p);
    response
}
