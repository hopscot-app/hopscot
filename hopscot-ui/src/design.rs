//! Edit and preview the daemon's crossing presets.

mod color_picker;

use std::{ops::RangeInclusive, time::Instant};

use crate::workspace_preview::{
    choice_popup,
    icons::{EFFECT_ICON_SIZE, IconCache, IconKind, effect_icon},
    picker_row,
};
use egui::{Color32, ColorImage, Rect, RichText, Stroke, TextureHandle, Ui, pos2, vec2};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};
use input_emulation::{
    ApertureSettings, CrossingMode, CrossingPreset, CrossingPreview, CrossingSettings,
    CrossingStyle, Edge, EdgeLightSettings,
};
use lan_mouse_ipc::{CrossingSyncRole, CrossingSyncSnapshot, CrossingTransferState};

const EFFECTS: [(CrossingStyle, &str, IconKind); 19] = [
    (CrossingStyle::Off, "Off", effect_icon!("disabled/off")),
    (CrossingStyle::Glow, "Glow", effect_icon!("light/glow")),
    (CrossingStyle::Beam, "Beam", effect_icon!("light/beam")),
    (
        CrossingStyle::Aperture,
        "Aperture",
        effect_icon!("light/aperture"),
    ),
    (CrossingStyle::Skin, "Skin", effect_icon!("membrane/skin")),
    (CrossingStyle::Film, "Film", effect_icon!("membrane/film")),
    (
        CrossingStyle::Rupture,
        "Rupture",
        effect_icon!("membrane/rupture"),
    ),
    (CrossingStyle::Flint, "Flint", effect_icon!("sparks/flint")),
    (
        CrossingStyle::Filings,
        "Filings",
        effect_icon!("sparks/filings"),
    ),
    (
        CrossingStyle::Discharge,
        "Discharge",
        effect_icon!("sparks/discharge"),
    ),
    (CrossingStyle::Rule, "Rule", effect_icon!("instrument/rule")),
    (
        CrossingStyle::Gauge,
        "Gauge",
        effect_icon!("instrument/gauge"),
    ),
    (
        CrossingStyle::Rangefinder,
        "Rangefinder",
        effect_icon!("instrument/rangefinder"),
    ),
    (
        CrossingStyle::Crease,
        "Crease",
        effect_icon!("folio/crease"),
    ),
    (CrossingStyle::Pleat, "Pleat", effect_icon!("folio/pleat")),
    (
        CrossingStyle::Concertina,
        "Concertina",
        effect_icon!("folio/concertina"),
    ),
    (
        CrossingStyle::Thread,
        "Thread",
        effect_icon!("selvedge/thread"),
    ),
    (
        CrossingStyle::Weave,
        "Weave",
        effect_icon!("selvedge/weave"),
    ),
    (
        CrossingStyle::Jacquard,
        "Jacquard",
        effect_icon!("selvedge/jacquard"),
    ),
];

const SEAM_HIT_WIDTH: f32 = 10.0;
const FIELD_LABEL_WIDTH: f32 = 132.0;
const FIELD_VALUE_WIDTH: f32 = 56.0;
const HEADER_HEIGHT: f32 = 44.0;

#[derive(Clone, Copy)]
struct Trigger {
    started: Instant,
    along: f32,
    forward: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DesignAction {
    None,
    SaveSettings,
    SaveApproveAndSync,
}

pub(crate) struct Design {
    individual: bool,
    profiles: [CrossingPreset; 2],
    last_enabled_styles: [CrossingStyle; 2],
    applied: Option<CrossingSettings>,
    received_shared: Option<CrossingPreset>,
    saving: bool,
    play: Option<Trigger>,
    near_seam: bool,
    previous_side: Option<bool>,
    last_trigger: Trigger,
    horizontal: bool,
    pixels: Vec<u32>,
    textures: [Option<TextureHandle>; 2],
}

impl Default for Design {
    fn default() -> Self {
        Self {
            individual: false,
            profiles: [CrossingPreset::default(), CrossingPreset::default()],
            last_enabled_styles: [CrossingStyle::default(); 2],
            applied: None,
            received_shared: None,
            saving: false,
            play: None,
            near_seam: false,
            previous_side: None,
            last_trigger: Trigger {
                started: Instant::now(),
                along: 0.5,
                forward: true,
            },
            horizontal: false,
            pixels: Vec::new(),
            textures: [None, None],
        }
    }
}

impl Design {
    pub(crate) fn settings(&self) -> CrossingSettings {
        CrossingSettings {
            mode: if self.individual {
                CrossingMode::Individual
            } else {
                CrossingMode::Shared
            },
            shared: self.profiles[0],
            individual: self.profiles[1],
        }
    }

    pub(crate) fn load(&mut self, settings: CrossingSettings) {
        if self
            .applied
            .is_none_or(|applied| applied == self.settings())
        {
            self.individual = settings.mode == CrossingMode::Individual;
            self.profiles = [settings.shared, settings.individual];
        }
        self.applied = Some(settings);
    }

    pub(crate) fn save_finished(&mut self, settings: Option<CrossingSettings>) {
        self.saving = false;
        if let Some(settings) = settings {
            self.applied = Some(settings);
        }
    }

    pub(crate) fn set_received_shared(&mut self, received: Option<CrossingPreset>) {
        self.received_shared = received;
    }

    fn effective_preview_preset(&self, sync: Option<&CrossingSyncSnapshot>) -> (CrossingPreset, bool) {
        if !self.individual
            && let Some(peer) = sync.and_then(|s| s.selected.as_ref())
            && peer.role == CrossingSyncRole::Owner
            && let Some(received) = self.received_shared
        {
            return (received, true);
        }
        (self.profiles[usize::from(self.individual)], false)
    }

    pub(crate) fn show_with_sync(
        &mut self,
        ui: &mut Ui,
        palette: Palette,
        icons: &mut IconCache,
        service_ready: bool,
        sync: Option<&CrossingSyncSnapshot>,
    ) -> DesignAction {
        let (preview_preset, following_host) = self.effective_preview_preset(sync);
        if ui.available_width() >= 720.0 {
            ui.columns(2, |columns| {
                let editor = self.editor(&mut columns[0], palette, icons, service_ready, sync);
                self.preview_canvas(
                    &mut columns[1],
                    palette,
                    icons,
                    editor.response.rect.height(),
                    editor.inner.1,
                    preview_preset,
                    following_host,
                );
                editor.inner.0
            })
        } else {
            let editor = self.editor(ui, palette, icons, service_ready, sync);
            ui.add_space(16.0);
            self.preview_canvas(
                ui,
                palette,
                icons,
                290.0,
                editor.inner.1,
                preview_preset,
                following_host,
            );
            editor.inner.0
        }
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        palette: Palette,
        icons: &mut IconCache,
        service_ready: bool,
        sync: Option<&CrossingSyncSnapshot>,
    ) -> egui::InnerResponse<(DesignAction, bool)> {
        ui.vertical(|ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), HEADER_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new("Crossing animation")
                            .font(theme::bold(17.0))
                            .color(palette.text()),
                    );
                },
            );
            ui.add_space(8.0);
            let mode = ui
                .allocate_ui(vec2(264.0, 44.0), |ui| {
                    widgets::segmented_tabs_with_icons(
                        ui,
                        "crossing-profile-tabs",
                        usize::from(self.individual),
                        &[
                            ("Shared", effect_icon!("actions-modes/shared")),
                            ("Individual", effect_icon!("actions-modes/individual")),
                        ],
                        palette,
                        EFFECT_ICON_SIZE,
                        |ui, center, icon, color| {
                            icons.paint_at(
                                ui.ctx(),
                                ui.painter(),
                                center,
                                EFFECT_ICON_SIZE,
                                icon,
                                color,
                            );
                        },
                    )
                })
                .inner;
            if let Some(mode) = mode {
                self.individual = mode == 1;
            }
            let selected_sync = sync.and_then(|s| s.selected.as_ref());
            let follower_read_only = !self.individual
                && selected_sync.is_some_and(|peer| peer.role == CrossingSyncRole::Owner);
            if self.individual {
                ui.label(
                    RichText::new("Applies only to this computer.")
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                );
            } else {
                let (role_text, status_text) = match selected_sync {
                    Some(peer) => {
                        let role = match peer.role {
                            CrossingSyncRole::Owner => {
                                format!("Pairing host: {} (controls Shared preset)", peer.name)
                            }
                            CrossingSyncRole::Follower => {
                                format!("Connected device: {} (receives your preset)", peer.name)
                            }
                            CrossingSyncRole::None => {
                                format!("{}: pair with a code to share presets", peer.name)
                            }
                        };
                        let status = match peer.transfer {
                            CrossingTransferState::Off => "Shared sync off",
                            CrossingTransferState::NeedsApproval => {
                                "Not approved locally — click Approve & Sync"
                            }
                            CrossingTransferState::WaitingForOwner => {
                                if peer.role == CrossingSyncRole::Follower {
                                    "Approved locally · click Apply & Sync to send"
                                } else {
                                    "Approved locally · waiting for pairing host"
                                }
                            }
                            CrossingTransferState::Synced => "Synced with paired device",
                            CrossingTransferState::PeerOffline => {
                                "Approved locally · peer offline"
                            }
                            CrossingTransferState::PeerUnsupported => {
                                "Approved locally · peer build lacks control sync"
                            }
                            CrossingTransferState::Unpaired => {
                                "Pair this computer with a code to share effects"
                            }
                        };
                        (role, status)
                    }
                    None => (
                        "Uses the pairing host’s preset after both computers approve sharing."
                            .into(),
                        "Select a paired computer above to approve or sync.",
                    ),
                };
                ui.label(
                    RichText::new(role_text)
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                );
                ui.label(
                    RichText::new(status_text)
                        .font(theme::semibold(11.5))
                        .color(palette.text()),
                );
            }
            ui.add_space(10.0);

            let profile_index = usize::from(self.individual);
            let mut follower_display = self
                .received_shared
                .filter(|_| follower_read_only)
                .unwrap_or(self.profiles[profile_index]);
            let profile = if follower_read_only {
                &mut follower_display
            } else {
                &mut self.profiles[profile_index]
            };
            let mut trigger_preview = mode.is_some();
            ui.add_enabled_ui(!follower_read_only, |ui| {
                ui.horizontal(|ui| {
                    let idx = EFFECTS
                        .iter()
                        .position(|(style, _, _)| *style == profile.style)
                        .unwrap_or(0);
                    if ui
                        .add_enabled_ui(idx > 0, |ui| {
                            icons.icon_button(
                                ui,
                                "Previous preset",
                                effect_icon!("actions-modes/previous"),
                                39.0,
                                palette,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        profile.style = EFFECTS[idx - 1].0;
                        trigger_preview = true;
                    }

                    let (_, name, icon) = EFFECTS
                        .iter()
                        .find(|effect| effect.0 == profile.style)
                        .copied()
                        .unwrap_or(EFFECTS[0]);
                    let picker_width = (ui.available_width() - 49.0).clamp(150.0, 244.0);
                    let trigger = ui
                        .allocate_ui(vec2(picker_width, 39.0), |ui| {
                            picker_row(ui, name, Some((icons, icon)), false, true, palette)
                        })
                        .inner;
                    choice_popup(&trigger, palette).show(|ui| {
                        ui.set_width(trigger.rect.width() - 12.0);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        egui::ScrollArea::vertical()
                            .max_height(300.0)
                            .show(ui, |ui| {
                                for &(style, name, icon) in &EFFECTS {
                                    if picker_row(
                                        ui,
                                        name,
                                        Some((icons, icon)),
                                        style == profile.style,
                                        false,
                                        palette,
                                    )
                                    .clicked()
                                    {
                                        trigger_preview |= profile.style != style;
                                        profile.style = style;
                                        ui.close();
                                    }
                                }
                            });
                    });
                    if ui
                        .add_enabled_ui(idx + 1 < EFFECTS.len(), |ui| {
                            icons.icon_button(
                                ui,
                                "Next preset",
                                effect_icon!("actions-modes/next"),
                                39.0,
                                palette,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        profile.style = EFFECTS[idx + 1].0;
                        trigger_preview = true;
                    }
                });

                ui.add_space(8.0);
                let enabled = profile.style != CrossingStyle::Off;
                if enabled {
                    self.last_enabled_styles[profile_index] = profile.style;
                }
                ui.add_enabled_ui(enabled, |ui| {
                    let (appearance, size, outline, size_label, outline_label) =
                        effect_fields_mut(profile, self.last_enabled_styles[profile_index]);
                    ui.horizontal(|ui| {
                        field_label(ui, "Color", effect_icon!("controls/color"), icons, palette);
                        trigger_preview |= color_picker::show(ui, &mut appearance.color, palette);
                    });
                    let edge_light = size_label == "Width";
                    let (size_icon, outline_icon, max_size) = if edge_light {
                        (
                            effect_icon!("controls/width"),
                            effect_icon!("controls/falloff"),
                            2.0,
                        )
                    } else {
                        (
                            effect_icon!("controls/size"),
                            effect_icon!("controls/outline"),
                            1.5,
                        )
                    };
                    for (value, range, label, icon) in [
                        (
                            &mut appearance.brightness,
                            0.0..=1.0,
                            "Brightness",
                            effect_icon!("controls/brightness"),
                        ),
                        (
                            &mut appearance.duration,
                            0.5..=2.0,
                            "Duration ×",
                            effect_icon!("controls/duration"),
                        ),
                        (size, 0.5..=max_size, size_label, size_icon),
                        (outline, 0.5..=2.0, outline_label, outline_icon),
                    ] {
                        trigger_preview |=
                            effect_slider(ui, label, icon, icons, value, range, palette);
                    }
                });
            });
            ui.add_space(10.0);
            let action = ui
                .horizontal_wrapped(|ui| {
                    let reset_enabled = !follower_read_only
                        && self.profiles[profile_index].style != CrossingStyle::Off;
                    if ui
                        .add_enabled_ui(reset_enabled, |ui| {
                            icons.pill_svg(
                                ui,
                                "Reset effect",
                                effect_icon!("actions-modes/reset-effect"),
                                false,
                                palette,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        let profile = &mut self.profiles[profile_index];
                        let (appearance, size, outline, _, _) =
                            effect_fields_mut(profile, profile.style);
                        *appearance = Default::default();
                        *size = 1.0;
                        *outline = 1.0;
                        trigger_preview = true;
                    }

                    let needs_sync_action = !self.individual
                        && selected_sync.is_some_and(|peer| {
                            peer.role != CrossingSyncRole::None
                                && (!peer.approved || peer.transfer != CrossingTransferState::Synced)
                        });
                    let dirty = self.applied != Some(self.settings());
                    let can_apply = service_ready && !self.saving && (dirty || needs_sync_action);
                    let apply_label = if self.saving {
                        "Applying…"
                    } else if !self.individual {
                        if selected_sync.is_some_and(|peer| {
                            peer.role != CrossingSyncRole::None && !peer.approved
                        }) {
                            "Approve & Sync"
                        } else {
                            "Apply & Sync"
                        }
                    } else {
                        "Apply"
                    };
                    let apply = ui
                        .add_enabled_ui(can_apply, |ui| {
                            icons.pill_svg(
                                ui,
                                apply_label,
                                effect_icon!("actions-modes/apply"),
                                true,
                                palette,
                            )
                        })
                        .inner;
                    let clicked = if !service_ready {
                        apply
                            .on_disabled_hover_text("A compatible Hopscot service is required.")
                            .clicked()
                    } else {
                        apply.clicked()
                    };
                    if clicked {
                        self.saving = true;
                        if self.individual {
                            DesignAction::SaveSettings
                        } else {
                            DesignAction::SaveApproveAndSync
                        }
                    } else {
                        DesignAction::None
                    }
                })
                .inner;
            (action, trigger_preview)
        })
    }

    fn preview_canvas(
        &mut self,
        ui: &mut Ui,
        palette: Palette,
        icons: &mut IconCache,
        height: f32,
        mut trigger_preview: bool,
        preview_preset: CrossingPreset,
        following_host: bool,
    ) {
        let enabled = preview_preset.style != CrossingStyle::Off;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), HEADER_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    RichText::new(if following_host {
                        "Preview (received Shared preset)"
                    } else {
                        "Preview"
                    })
                    .font(theme::bold(17.0))
                    .color(palette.text()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let (orientation, icon) = if self.horizontal {
                            (
                                "Horizontal seam. Switch to vertical",
                                effect_icon!("actions-modes/horizontal-seam"),
                            )
                        } else {
                            (
                                "Vertical seam. Switch to horizontal",
                                effect_icon!("actions-modes/vertical-seam"),
                            )
                        };
                        if icons
                            .icon_button(ui, orientation, icon, HEADER_HEIGHT, palette)
                            .clicked()
                        {
                            self.horizontal = !self.horizontal;
                            self.previous_side = None;
                            self.near_seam = false;
                            trigger_preview = true;
                        }
                        trigger_preview |= icons
                            .icon_button(
                                ui,
                                "Play preview",
                                effect_icon!("actions-modes/preview"),
                                HEADER_HEIGHT,
                                palette,
                            )
                            .clicked();
                    });
                });
            },
        );
        ui.add_space(6.0);
        let width = ui.available_width();
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (canvas, response) = ui.allocate_exact_size(
            vec2(width, (height - HEADER_HEIGHT - 10.0).max(180.0)),
            sense,
        );
        let response = if enabled {
            widgets::named(response, "Play crossing preview")
        } else {
            response
        };
        let left_bg = palette.inset();
        let right_bg = palette.bg();
        let midpoint = canvas.center();
        let panes = if self.horizontal {
            [
                Rect::from_min_max(canvas.min, pos2(canvas.right(), midpoint.y)),
                Rect::from_min_max(pos2(canvas.left(), midpoint.y), canvas.max),
            ]
        } else {
            [
                Rect::from_min_max(canvas.min, pos2(midpoint.x, canvas.bottom())),
                Rect::from_min_max(pos2(midpoint.x, canvas.top()), canvas.max),
            ]
        };
        let radius = theme::SURFACE_RADIUS;
        let pane_corners = if self.horizontal {
            [
                egui::CornerRadius {
                    nw: radius,
                    ne: radius,
                    ..Default::default()
                },
                egui::CornerRadius {
                    sw: radius,
                    se: radius,
                    ..Default::default()
                },
            ]
        } else {
            [
                egui::CornerRadius {
                    nw: radius,
                    sw: radius,
                    ..Default::default()
                },
                egui::CornerRadius {
                    ne: radius,
                    se: radius,
                    ..Default::default()
                },
            ]
        };
        for ((pane, corners), fill) in panes.into_iter().zip(pane_corners).zip([left_bg, right_bg])
        {
            ui.painter().rect_filled(pane, corners, fill);
        }
        ui.painter().rect_stroke(
            canvas,
            radius,
            Stroke::new(1.0, palette.glass(0.10)),
            egui::StrokeKind::Inside,
        );
        let seam_stroke = Stroke::new(1.0, palette.glass(0.24));
        if self.horizontal {
            ui.painter()
                .hline(canvas.x_range(), midpoint.y, seam_stroke);
        } else {
            ui.painter()
                .vline(midpoint.x, canvas.y_range(), seam_stroke);
        }

        if !enabled {
            self.play = None;
            self.near_seam = false;
            self.previous_side = None;
            return;
        }

        if let Some(pointer) = response.hover_pos() {
            let (across, along) = if self.horizontal {
                (
                    pointer.y - midpoint.y,
                    (pointer.x - canvas.left()) / canvas.width().max(1.0),
                )
            } else {
                (
                    pointer.x - midpoint.x,
                    (pointer.y - canvas.top()) / canvas.height().max(1.0),
                )
            };
            let before = across < 0.0;
            let near = across.abs() <= SEAM_HIT_WIDTH;
            let crossed = self.previous_side.is_some_and(|side| side != before);
            if (near && !self.near_seam) || crossed || response.clicked() {
                self.last_trigger = Trigger {
                    started: Instant::now(),
                    along: along.clamp(0.0, 1.0),
                    forward: if crossed { !before } else { before },
                };
                self.play = Some(self.last_trigger);
            }
            self.near_seam = near;
            self.previous_side = Some(before);
        } else {
            self.near_seam = false;
            self.previous_side = None;
            trigger_preview |= response.clicked();
        }

        if trigger_preview {
            self.last_trigger.started = Instant::now();
            self.play = Some(self.last_trigger);
        }

        if let Some(trigger) = self.play {
            let elapsed = trigger.started.elapsed().as_secs_f32();
            let preset = preview_preset;
            let reduced_motion = theme::reduced_motion(ui.ctx());
            let mut active = false;
            for (index, pane) in panes.into_iter().enumerate() {
                let near_edge = if self.horizontal {
                    [Edge::Bottom, Edge::Top][index]
                } else {
                    [Edge::Right, Edge::Left][index]
                };
                let departing = (index == 0) == trigger.forward;
                active |= draw_preview_pane(
                    ui,
                    pane,
                    index,
                    near_edge,
                    departing,
                    trigger.along,
                    elapsed,
                    !palette.light,
                    reduced_motion,
                    preset,
                    &mut self.pixels,
                    &mut self.textures,
                );
            }
            if active {
                ui.ctx().request_repaint();
            } else {
                self.play = None;
            }
        }
    }
}

fn field_label(
    ui: &mut Ui,
    label: &str,
    icon: IconKind,
    icons: &mut IconCache,
    palette: Palette,
) -> egui::Response {
    ui.allocate_ui_with_layout(
        vec2(FIELD_LABEL_WIDTH, 30.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(FIELD_LABEL_WIDTH);
            icons.draw(ui, icon, EFFECT_ICON_SIZE, palette.text_dim());
            ui.label(
                RichText::new(label)
                    .font(theme::semibold(13.0))
                    .color(palette.text()),
            )
        },
    )
    .inner
}

fn effect_slider(
    ui: &mut Ui,
    label: &str,
    icon: IconKind,
    icons: &mut IconCache,
    value: &mut f32,
    range: RangeInclusive<f32>,
    palette: Palette,
) -> bool {
    let rail_width = (ui.available_width()
        - FIELD_LABEL_WIDTH
        - FIELD_VALUE_WIDTH
        - ui.spacing().item_spacing.x * 2.0)
        .clamp(60.0, 380.0);
    ui.horizontal(|ui| {
        let label = field_label(ui, label, icon, icons, palette);
        let slider_changed = ui
            .scope(|ui| {
                ui.spacing_mut().slider_width = rail_width;
                ui.spacing_mut().slider_rail_height = 5.0;
                ui.spacing_mut().interact_size = vec2(48.0, 24.0);
                let visuals = ui.visuals_mut();
                visuals.selection.bg_fill = palette.accent;
                visuals.widgets.inactive.bg_fill = palette.glass(0.13);
                visuals.widgets.inactive.fg_stroke = Stroke::new(2.0, palette.text());
                visuals.widgets.inactive.corner_radius = 4.into();
                visuals.widgets.hovered.bg_fill = palette.accent;
                visuals.widgets.active.bg_fill = palette.accent;
                visuals.widgets.hovered.fg_stroke =
                    Stroke::new(1.0, widgets::on_fill(palette.accent));
                visuals.widgets.active.fg_stroke = visuals.widgets.hovered.fg_stroke;
                let slider = ui
                    .add(
                        egui::Slider::new(value, range.clone())
                            .fixed_decimals(2)
                            .show_value(false)
                            .trailing_fill(true)
                            .handle_shape(egui::style::HandleShape::Circle),
                    )
                    .labelled_by(label.id);
                if slider.drag_started() {
                    slider.request_focus();
                }
                widgets::focus_ring(ui, &slider, slider.rect, 6.0, palette);
                slider.changed()
            })
            .inner;
        let number = ui
            .add_sized(
                vec2(FIELD_VALUE_WIDTH, 32.0),
                egui::DragValue::new(value)
                    .range(range)
                    .speed(0.01)
                    .fixed_decimals(2),
            )
            .labelled_by(label.id);
        slider_changed || number.changed()
    })
    .inner
}

fn effect_fields_mut(
    preset: &mut CrossingPreset,
    style: CrossingStyle,
) -> (
    &mut input_emulation::CrossingAppearance,
    &mut f32,
    &mut f32,
    &'static str,
    &'static str,
) {
    match style {
        CrossingStyle::Glow | CrossingStyle::Beam => {
            let EdgeLightSettings {
                appearance,
                width,
                falloff,
            } = if style == CrossingStyle::Glow {
                &mut preset.glow
            } else {
                &mut preset.beam
            };
            (appearance, width, falloff, "Width", "Falloff")
        }
        other => {
            let ApertureSettings {
                appearance,
                size,
                outline,
            } = match other {
                CrossingStyle::Skin => &mut preset.skin,
                CrossingStyle::Film => &mut preset.film,
                CrossingStyle::Rupture => &mut preset.rupture,
                CrossingStyle::Flint => &mut preset.flint,
                CrossingStyle::Filings => &mut preset.filings,
                CrossingStyle::Discharge => &mut preset.discharge,
                CrossingStyle::Rule => &mut preset.rule,
                CrossingStyle::Gauge => &mut preset.gauge,
                CrossingStyle::Rangefinder => &mut preset.rangefinder,
                CrossingStyle::Crease => &mut preset.crease,
                CrossingStyle::Pleat => &mut preset.pleat,
                CrossingStyle::Concertina => &mut preset.concertina,
                CrossingStyle::Thread => &mut preset.thread,
                CrossingStyle::Weave => &mut preset.weave,
                CrossingStyle::Jacquard => &mut preset.jacquard,
                _ => &mut preset.aperture,
            };
            (appearance, size, outline, "Size", "Outline")
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_preview_pane(
    ui: &Ui,
    pane: Rect,
    index: usize,
    edge: Edge,
    departing: bool,
    along: f32,
    elapsed: f32,
    dark: bool,
    reduced_motion: bool,
    preset: CrossingPreset,
    pixels: &mut Vec<u32>,
    textures: &mut [Option<TextureHandle>; 2],
) -> bool {
    let density = ui.ctx().pixels_per_point();
    let size = [
        (pane.width() * density).round().max(1.0) as u16,
        (pane.height() * density).round().max(1.0) as u16,
    ];
    let fraction = (along * f32::from(u16::MAX)).round() as u16;
    let Some(effect) = CrossingPreview::new(
        size,
        edge,
        fraction,
        departing,
        dark,
        reduced_motion,
        preset,
    ) else {
        return false;
    };
    if elapsed >= effect.duration() {
        return false;
    }
    let [left, top, right, bottom] = effect.paint(pixels, elapsed);
    if pixels.is_empty() {
        return true;
    }
    let colors = pixels
        .iter()
        .map(|argb| {
            let [alpha, red, green, blue] = argb.to_be_bytes();
            Color32::from_rgba_premultiplied(red, green, blue, alpha)
        })
        .collect();
    let image = ColorImage::new([(right - left) as usize, (bottom - top) as usize], colors);
    let texture = if let Some(texture) = &mut textures[index] {
        texture.set(image, egui::TextureOptions::NEAREST);
        texture
    } else {
        textures[index].insert(ui.ctx().load_texture(
            format!("crossing-preview-{index}"),
            image,
            egui::TextureOptions::NEAREST,
        ))
    };
    let from_pixel = |x, y| pane.min + vec2(x as f32, y as f32) / density;
    ui.painter().with_clip_rect(pane).image(
        texture.id(),
        Rect::from_min_max(from_pixel(left, top), from_pixel(right, bottom)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_picker_icons_are_unique_and_renderable() {
        let mut paths = std::collections::HashSet::new();
        for (_, _, icon) in EFFECTS {
            let IconKind::Bundled(path, svg) = icon else {
                panic!("preset needs a bundled SVG");
            };
            assert!(paths.insert(path));
            egui_extras::image::load_svg_bytes(
                svg.replace("currentColor", "#ffffff").as_bytes(),
                &Default::default(),
            )
            .unwrap();
        }
    }
}
