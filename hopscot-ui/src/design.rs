//! Build crossing presets for the daemon's TOML config and preview all 18 effects on demand.

use std::time::Instant;

use egui::{Color32, ColorImage, Rect, RichText, Stroke, TextureHandle, Ui, pos2, vec2};
use hopscot_ui::{theme::{self, Palette}, widgets};
use input_emulation::{
    ApertureSettings, CrossingPreset, CrossingPreview, CrossingStyle, Edge, EdgeLightSettings,
};

const EFFECTS: [(CrossingStyle, &str, &str); 19] = [
    (CrossingStyle::Off, "Off", "off"),
    (CrossingStyle::Glow, "Glow", "glow"),
    (CrossingStyle::Beam, "Beam", "beam"),
    (CrossingStyle::Aperture, "Aperture", "aperture"),
    (CrossingStyle::Skin, "Skin", "skin"),
    (CrossingStyle::Film, "Film", "film"),
    (CrossingStyle::Rupture, "Rupture", "rupture"),
    (CrossingStyle::Flint, "Flint", "flint"),
    (CrossingStyle::Filings, "Filings", "filings"),
    (CrossingStyle::Discharge, "Discharge", "discharge"),
    (CrossingStyle::Rule, "Rule", "rule"),
    (CrossingStyle::Gauge, "Gauge", "gauge"),
    (CrossingStyle::Rangefinder, "Rangefinder", "rangefinder"),
    (CrossingStyle::Crease, "Crease", "crease"),
    (CrossingStyle::Pleat, "Pleat", "pleat"),
    (CrossingStyle::Concertina, "Concertina", "concertina"),
    (CrossingStyle::Thread, "Thread", "thread"),
    (CrossingStyle::Weave, "Weave", "weave"),
    (CrossingStyle::Jacquard, "Jacquard", "jacquard"),
];

const SEAM_HIT_WIDTH: f32 = 10.0;

#[derive(Clone, Copy)]
struct Trigger {
    started: Instant,
    along: f32,
    forward: bool,
}

pub(crate) struct Design {
    individual: bool,
    profiles: [CrossingPreset; 2],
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
    pub(crate) fn show(&mut self, ui: &mut Ui, palette: Palette) -> bool {
        ui.label(
            RichText::new("Crossing animation")
                .font(theme::bold(17.0))
                .color(palette.text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Draft only — editing controls or copying TOML does not apply changes to the running daemon. Merge the exported [crossing_effects] tables into config.toml.",
            )
            .font(theme::regular(12.0))
            .color(palette.text_dim()),
        );
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            if widgets::chip(ui, "Shared", !self.individual, palette).clicked() {
                self.individual = false;
            }
            if widgets::chip(ui, "Individual", self.individual, palette).clicked() {
                self.individual = true;
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(if self.individual {
                "Individual settings apply only to this computer."
            } else {
                "The computer that displayed the pairing code owns the shared preset after both computers approve sharing."
            })
            .font(theme::regular(11.5))
            .color(palette.text_faint()),
        );
        ui.add_space(10.0);

        let profile = &mut self.profiles[usize::from(self.individual)];
        let current_name = EFFECTS
            .iter()
            .find(|(style, _, _)| *style == profile.style)
            .map_or("Off", |(_, name, _)| *name);
        let mut trigger_preview = false;

        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("crossing-style")
                .width(180.0)
                .selected_text(current_name)
                .show_ui(ui, |ui| {
                    for &(style, name, _) in &EFFECTS {
                        if ui.selectable_value(&mut profile.style, style, name).changed() {
                            trigger_preview = true;
                        }
                    }
                });
            let idx = EFFECTS
                .iter()
                .position(|(style, _, _)| *style == profile.style)
                .unwrap_or(0);
            if ui.add_enabled(idx > 0, egui::Button::new("Previous")).clicked() {
                profile.style = EFFECTS[idx - 1].0;
                trigger_preview = true;
            }
            if ui
                .add_enabled(idx + 1 < EFFECTS.len(), egui::Button::new("Next"))
                .clicked()
            {
                profile.style = EFFECTS[idx + 1].0;
                trigger_preview = true;
            }
        });

        ui.add_space(10.0);
        if profile.style != CrossingStyle::Off {
            let (appearance, size, outline, size_label, outline_label) =
                effect_fields_mut(profile, profile.style);
            ui.horizontal(|ui| {
                ui.label("Color");
                if ui.color_edit_button_srgb(&mut appearance.color).changed() {
                    trigger_preview = true;
                }
            });
            ui.add_space(6.0);
            let max_size = if size_label == "Width" { 2.0 } else { 1.5 };
            for (value, range, label) in [
                (&mut appearance.brightness, 0.0..=1.0, "Brightness"),
                (&mut appearance.duration, 0.5..=2.0, "Duration ×"),
                (size, 0.5..=max_size, size_label),
                (outline, 0.5..=2.0, outline_label),
            ] {
                if ui
                    .add(egui::Slider::new(value, range).fixed_decimals(2).text(label))
                    .changed()
                {
                    trigger_preview = true;
                }
            }
        } else {
            ui.label(
                RichText::new("Crossing animations are disabled for this profile.")
                    .font(theme::regular(12.0))
                    .color(palette.text_dim()),
            );
        }

        ui.add_space(10.0);
        let copy = ui
            .horizontal_wrapped(|ui| {
                if profile.style != CrossingStyle::Off
                    && widgets::pill(ui, "Reset effect", None, false, palette).clicked()
                {
                    let (appearance, size, outline, _, _) =
                        effect_fields_mut(profile, profile.style);
                    *appearance = Default::default();
                    *size = 1.0;
                    *outline = 1.0;
                    trigger_preview = true;
                }
                if widgets::pill(ui, "Preview", None, false, palette).clicked() {
                    trigger_preview = true;
                }
                widgets::pill(ui, "Copy preset TOML", Some(theme::glyph::COPY), true, palette)
                    .clicked()
            })
            .inner;

        if copy {
            ui.ctx().copy_text(self.toml());
        }

        ui.add_space(12.0);
        self.preview_canvas(ui, palette, trigger_preview);
        copy
    }

    fn preview_canvas(&mut self, ui: &mut Ui, palette: Palette, trigger_preview: bool) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("On-demand preview (hover or click seam)")
                    .font(theme::regular(11.5))
                    .color(palette.text_faint()),
            );
            if ui.checkbox(&mut self.horizontal, "Horizontal seam").changed() {
                self.previous_side = None;
                self.near_seam = false;
            }
        });
        ui.add_space(6.0);

        let width = ui.available_width();
        let (canvas, response) =
            ui.allocate_exact_size(vec2(width, 200.0), egui::Sense::click());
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
        }

        if trigger_preview {
            self.last_trigger.started = Instant::now();
            self.play = Some(self.last_trigger);
        }

        if let Some(trigger) = self.play {
            let elapsed = trigger.started.elapsed().as_secs_f32();
            let preset = self.profiles[usize::from(self.individual)];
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

    pub(crate) fn toml(&self) -> String {
        use std::fmt::Write as _;
        let mode = if self.individual {
            "individual"
        } else {
            "shared"
        };
        let mut text = format!("[crossing_effects]\nmode = \"{mode}\"\n");
        for (name, profile) in ["shared", "individual"].into_iter().zip(&self.profiles) {
            let style_id = EFFECTS
                .iter()
                .find(|(style, _, _)| *style == profile.style)
                .map_or("off", |(_, _, id)| *id);
            let mut key = format!("crossing_effects.{name}");
            writeln!(text, "\n[{key}]\nstyle = \"{style_id}\"").unwrap();
            for &(style, _, id) in &EFFECTS {
                if style == CrossingStyle::Off {
                    continue;
                }
                let mut copy = *profile;
                let (appearance, size, outline, size_key, outline_key) =
                    effect_fields_mut(&mut copy, style);
                let length = key.len();
                write!(key, ".{id}").unwrap();
                writeln!(
                    text,
                    "\n[{key}]\n{} = {:.3}\n{} = {:.3}\n\n[{key}.appearance]\ncolor = {:?}\nbrightness = {:.3}\nduration = {:.3}",
                    size_key.to_ascii_lowercase(),
                    *size,
                    outline_key.to_ascii_lowercase(),
                    *outline,
                    appearance.color,
                    appearance.brightness,
                    appearance.duration,
                )
                .unwrap();
                key.truncate(length);
            }
        }
        text
    }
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
            format!("settings-crossing-{index}"),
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
    fn toml_exports_all_eighteen_effects_with_distinct_edge_light_keys() {
        let mut design = Design::default();
        design.individual = true;
        design.profiles[1].style = CrossingStyle::Jacquard;
        let toml = design.toml();
        assert!(toml.contains("mode = \"individual\""));
        assert!(toml.contains("style = \"jacquard\""));
        assert!(toml.contains("[crossing_effects.shared.glow]\nwidth = "));
        assert!(toml.contains("[crossing_effects.shared.beam]\nwidth = "));
        assert!(toml.contains("[crossing_effects.shared.jacquard]\nsize = "));
        assert!(toml.contains("[crossing_effects.individual.filings]\nsize = "));
    }
}
