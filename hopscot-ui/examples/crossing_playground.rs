// SPDX-License-Identifier: GPL-3.0-only

use std::time::Instant;

use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, Vec2, pos2, vec2};
use input_emulation::{
    ApertureSettings, CrossingPreset, CrossingPreview, CrossingStyle, Edge, EdgeLightSettings,
};

const EFFECTS: [(CrossingStyle, &str); 18] = [
    (CrossingStyle::Glow, "Glow"),
    (CrossingStyle::Beam, "Beam"),
    (CrossingStyle::Aperture, "Aperture"),
    (CrossingStyle::Skin, "Skin"),
    (CrossingStyle::Film, "Film"),
    (CrossingStyle::Rupture, "Rupture"),
    (CrossingStyle::Flint, "Flint"),
    (CrossingStyle::Filings, "Filings"),
    (CrossingStyle::Discharge, "Discharge"),
    (CrossingStyle::Rule, "Rule"),
    (CrossingStyle::Gauge, "Gauge"),
    (CrossingStyle::Rangefinder, "Rangefinder"),
    (CrossingStyle::Crease, "Crease"),
    (CrossingStyle::Pleat, "Pleat"),
    (CrossingStyle::Concertina, "Concertina"),
    (CrossingStyle::Thread, "Thread"),
    (CrossingStyle::Weave, "Weave"),
    (CrossingStyle::Jacquard, "Jacquard"),
];
const SEAM_HIT_WIDTH: f32 = 8.0;

#[derive(Clone, Copy)]
struct Trigger {
    started: Instant,
    along: f32,
    forward: bool,
}

struct Playground {
    preset: CrossingPreset,
    play: Option<Trigger>,
    near_seam: bool,
    previous_side: Option<bool>,
    last_trigger: Trigger,
    horizontal: bool,
    dark: bool,
    reduced_motion: bool,
    replay: bool,
    pixels: Vec<u32>,
    textures: [Option<TextureHandle>; 2],
}

impl Default for Playground {
    fn default() -> Self {
        Self {
            preset: CrossingPreset::default(),
            play: None,
            near_seam: false,
            previous_side: None,
            last_trigger: Trigger {
                started: Instant::now(),
                along: 0.5,
                forward: true,
            },
            horizontal: false,
            dark: true,
            reduced_motion: false,
            replay: false,
            pixels: Vec::new(),
            textures: [None, None],
        }
    }
}

impl Playground {
    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Crossing playground");
        ui.add_space(12.0);
        ui.label("Effect");
        let preset = &mut self.preset;
        egui::ComboBox::from_id_salt("effect")
            .width(185.0)
            .selected_text(
                EFFECTS
                    .iter()
                    .find(|(style, _)| *style == preset.style)
                    .map_or("Off", |(_, name)| *name),
            )
            .show_ui(ui, |ui| {
                for (style, name) in EFFECTS {
                    self.replay |= ui
                        .selectable_value(&mut preset.style, style, name)
                        .changed();
                }
            });
        let index = EFFECTS
            .iter()
            .position(|(style, _)| *style == preset.style)
            .unwrap_or(0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(index > 0, egui::Button::new("Previous"))
                .clicked()
            {
                preset.style = EFFECTS[index - 1].0;
                self.replay = true;
            }
            if ui
                .add_enabled(index + 1 < EFFECTS.len(), egui::Button::new("Next"))
                .clicked()
            {
                preset.style = EFFECTS[index + 1].0;
                self.replay = true;
            }
        });
        ui.add_space(10.0);
        let (appearance, size, outline, size_label, outline_label) = match preset.style {
            CrossingStyle::Glow | CrossingStyle::Beam => {
                let EdgeLightSettings {
                    appearance,
                    width,
                    falloff,
                } = if preset.style == CrossingStyle::Glow {
                    &mut preset.glow
                } else {
                    &mut preset.beam
                };
                (appearance, width, falloff, "Width", "Falloff")
            }
            style => {
                let ApertureSettings {
                    appearance,
                    size,
                    outline,
                } = match style {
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
        };
        ui.horizontal(|ui| {
            ui.label("Color");
            self.replay |= ui.color_edit_button_srgb(&mut appearance.color).changed();
        });
        ui.add_space(8.0);
        let max_size = if size_label == "Width" { 2.0 } else { 1.5 };
        for (value, range, label) in [
            (&mut appearance.brightness, 0.0..=1.0, "Brightness"),
            (&mut appearance.duration, 0.5..=2.0, "Duration ×"),
            (size, 0.5..=max_size, size_label),
            (outline, 0.5..=2.0, outline_label),
        ] {
            ui.label(label);
            self.replay |= ui
                .add(egui::Slider::new(value, range).fixed_decimals(2))
                .changed();
        }
        if ui.button("Reset effect").clicked() {
            *appearance = Default::default();
            *size = 1.0;
            *outline = 1.0;
            self.replay = true;
        }
        ui.separator();
        if ui
            .checkbox(&mut self.horizontal, "Horizontal seam")
            .changed()
        {
            self.previous_side = None;
            self.near_seam = false;
            self.replay = true;
        }
        self.replay |= ui.checkbox(&mut self.dark, "Dark background").changed();
        self.replay |= ui
            .checkbox(&mut self.reduced_motion, "Reduced motion")
            .changed();
        ui.add_space(10.0);
        if ui.button("Replay").on_hover_text("Space").clicked() {
            self.replay = true;
        }
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        ui.label("Hover over the line or move across it. Press Space to replay.");
        ui.add_space(12.0);
        let (canvas, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
        let left_background = Color32::from_gray(if self.dark { 19 } else { 237 });
        let right_background = Color32::from_gray(if self.dark { 25 } else { 248 });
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
        for (pane, fill) in panes.into_iter().zip([left_background, right_background]) {
            ui.painter().rect_filled(pane, 0, fill);
        }
        if self.horizontal {
            ui.painter()
                .hline(canvas.x_range(), midpoint.y, (1.0, Color32::GRAY));
        } else {
            ui.painter()
                .vline(midpoint.x, canvas.y_range(), (1.0, Color32::GRAY));
        }

        if let Some(pointer) = response.hover_pos() {
            let (across, along) = if self.horizontal {
                (
                    pointer.y - midpoint.y,
                    (pointer.x - canvas.left()) / canvas.width(),
                )
            } else {
                (
                    pointer.x - midpoint.x,
                    (pointer.y - canvas.top()) / canvas.height(),
                )
            };
            let before = across < 0.0;
            let near = across.abs() <= SEAM_HIT_WIDTH;
            let crossed = self.previous_side.is_some_and(|side| side != before);
            if (near && !self.near_seam) || crossed || (near && response.clicked()) {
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
        }

        if self.replay
            || (!ui.ctx().egui_wants_keyboard_input()
                && ui.input(|i| i.key_pressed(egui::Key::Space)))
        {
            self.last_trigger.started = Instant::now();
            self.play = Some(self.last_trigger);
            self.replay = false;
        }

        if let Some(trigger) = self.play {
            let elapsed = trigger.started.elapsed().as_secs_f32();
            let mut active = false;
            for (index, pane) in panes.into_iter().enumerate() {
                let near_edge = if self.horizontal {
                    [Edge::Bottom, Edge::Top][index]
                } else {
                    [Edge::Right, Edge::Left][index]
                };
                let departing = (index == 0) == trigger.forward;
                active |= self.draw(
                    ui,
                    pane,
                    index,
                    near_edge,
                    departing,
                    trigger.along,
                    elapsed,
                );
            }
            if active {
                ui.ctx().request_repaint();
            } else {
                self.play = None;
            }
        }
    }

    fn draw(
        &mut self,
        ui: &egui::Ui,
        pane: Rect,
        index: usize,
        edge: Edge,
        departing: bool,
        along: f32,
        elapsed: f32,
    ) -> bool {
        let density = ui.ctx().pixels_per_point();
        let size = [
            (pane.width() * density).round() as u16,
            (pane.height() * density).round() as u16,
        ];
        let fraction = (along * f32::from(u16::MAX)).round() as u16;
        let Some(effect) = CrossingPreview::new(
            size,
            edge,
            fraction,
            departing,
            self.dark,
            self.reduced_motion,
            self.preset,
        ) else {
            return false;
        };
        if elapsed >= effect.duration() {
            return false;
        }
        let [left, top, right, bottom] = effect.paint(&mut self.pixels, elapsed);
        if self.pixels.is_empty() {
            return true;
        }
        let colors = self
            .pixels
            .iter()
            .map(|argb| {
                let [alpha, red, green, blue] = argb.to_be_bytes();
                Color32::from_rgba_premultiplied(red, green, blue, alpha)
            })
            .collect();
        let image = ColorImage::new([(right - left) as usize, (bottom - top) as usize], colors);
        let texture = if let Some(texture) = &mut self.textures[index] {
            texture.set(image, egui::TextureOptions::NEAREST);
            texture
        } else {
            self.textures[index].insert(ui.ctx().load_texture(
                format!("crossing-{index}"),
                image,
                egui::TextureOptions::NEAREST,
            ))
        };
        let from_pixel = |x, y| pane.min + vec2(x as f32, y as f32) / density;
        ui.painter().with_clip_rect(pane).image(
            texture.id(),
            Rect::from_min_max(from_pixel(left, top), from_pixel(right, bottom)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        true
    }
}

impl eframe::App for Playground {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::Panel::left("controls")
            .resizable(false)
            .exact_size(220.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.settings(ui));
            });
        egui::CentralPanel::default().show(ui, |ui| self.preview(ui));
    }
}

fn main() -> eframe::Result {
    eframe::run_native(
        "Hopscot Crossing Playground",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size(Vec2::new(1100.0, 690.0))
                .with_min_inner_size(Vec2::new(680.0, 460.0))
                .with_icon(hopscot_ui::brand::icon()),
            ..Default::default()
        },
        Box::new(|cc| {
            hopscot_ui::theme::install_fonts(&cc.egui_ctx);
            Ok(Box::new(Playground::default()))
        }),
    )
}
