//! Theme tokens and motion helpers extracted from ytm-rs `src/theme.rs`.
//!
//! Upstream: grapedjuice/ytm-rs, commit d451ca2d12d85caf28b91545444950d370d235f1.
//! Copyright and GPL-3.0-only terms are recorded in `../licenses/` and `UPSTREAM.md`.

use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId};

/// Corner radius for windows, panels, cards, and other major surfaces.
pub const SURFACE_RADIUS: u8 = 16;

#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub light_mix: f32,
    pub accent: Color32,
    branded: bool,
}

impl Palette {
    pub const fn dark() -> Self {
        Self {
            light: false,
            light_mix: 0.0,
            accent: ACCENT,
            branded: false,
        }
    }

    pub const fn light() -> Self {
        Self {
            light: true,
            light_mix: 1.0,
            accent: ACCENT,
            branded: false,
        }
    }

    pub const fn hopscot(light: bool) -> Self {
        let light_mix = if light { 1.0 } else { 0.0 };
        Self {
            light,
            light_mix,
            accent: if light {
                HOPSCOT_ACCENT_LIGHT
            } else {
                HOPSCOT_ACCENT_DARK
            },
            branded: true,
        }
    }

    pub fn hopscot_mix(light_mix: f32) -> Self {
        let light_mix = light_mix.clamp(0.0, 1.0);
        let light = light_mix >= 0.5;
        let accent = if light_mix <= 0.0 {
            HOPSCOT_ACCENT_DARK
        } else if light_mix >= 1.0 {
            HOPSCOT_ACCENT_LIGHT
        } else {
            lerp_srgb(HOPSCOT_ACCENT_DARK, HOPSCOT_ACCENT_LIGHT, light_mix)
        };
        Self {
            light,
            light_mix,
            accent,
            branded: true,
        }
    }

    fn mix(self, dark: Color32, light: Color32) -> Color32 {
        if self.light_mix <= 0.0 {
            dark
        } else if self.light_mix >= 1.0 {
            light
        } else {
            lerp_srgb(dark, light, self.light_mix)
        }
    }

    pub fn secondary_accent(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(161, 161, 170),
                Color32::from_rgb(82, 82, 91),
            )
        } else {
            self.accent
        }
    }

    pub fn bg(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(15, 17, 21),
                Color32::from_rgb(247, 247, 248),
            )
        } else {
            self.mix(BG, BG_LIGHT)
        }
    }

    pub fn surface(self) -> Color32 {
        if self.branded {
            self.mix(Color32::from_rgb(32, 37, 46), Color32::WHITE)
        } else {
            self.mix(SURFACE, Color32::from_rgb(252, 251, 253))
        }
    }

    pub fn inset(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(22, 25, 32),
                Color32::from_rgb(242, 242, 244),
            )
        } else {
            self.glass(0.06)
        }
    }

    pub fn chrome(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(36, 42, 52),
                Color32::from_rgb(234, 234, 239),
            )
        } else {
            self.bg()
        }
    }

    pub fn sidebar(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(20, 23, 29),
                Color32::from_rgb(239, 239, 241),
            )
        } else {
            self.glass(0.035)
        }
    }

    pub fn text(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(245, 245, 247),
                Color32::from_rgb(17, 17, 19),
            )
        } else {
            self.mix(TEXT, TEXT_LIGHT)
        }
    }

    pub fn text_dim(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(191, 201, 215),
                Color32::from_rgb(82, 82, 91),
            )
        } else {
            self.mix(TEXT_DIM, TEXT_DIM_LIGHT)
        }
    }

    pub fn text_faint(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(167, 178, 194),
                Color32::from_rgb(113, 113, 122),
            )
        } else {
            self.mix(TEXT_FAINT, TEXT_FAINT_LIGHT)
        }
    }

    pub fn menu(self) -> Color32 {
        if self.branded {
            self.mix(Color32::from_rgb(45, 52, 65), Color32::WHITE)
        } else {
            self.mix(MENU, Color32::WHITE)
        }
    }

    /// Opaque dark controls keep their contrast across cards and menus.
    pub fn control(self, hover: f32) -> Color32 {
        if self.branded {
            self.mix(
                lerp_srgb(
                    Color32::from_rgb(57, 65, 79),
                    Color32::from_rgb(75, 86, 103),
                    hover,
                ),
                Color32::from_black_alpha((255.0 * (0.08 + 0.08 * hover)).round() as u8),
            )
        } else {
            self.glass(0.08 + 0.08 * hover)
        }
    }

    pub fn control_border(self) -> Color32 {
        if self.branded {
            self.mix(
                Color32::from_rgb(111, 124, 144),
                Color32::from_black_alpha(20),
            )
        } else {
            self.glass(0.08)
        }
    }

    pub fn field(self) -> Color32 {
        if self.branded {
            self.mix(Color32::from_rgb(24, 28, 36), Color32::from_black_alpha(20))
        } else {
            self.glass(0.08)
        }
    }

    pub fn glass(self, a: f32) -> Color32 {
        let a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        lerp_srgb(
            Color32::from_white_alpha(a),
            Color32::from_black_alpha(a),
            self.light_mix,
        )
    }
}

fn lerp_srgb(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_premultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

pub const ACCENT: Color32 = Color32::from_rgb(255, 48, 72);
const HOPSCOT_ACCENT_DARK: Color32 = Color32::from_rgb(255, 255, 255);
const HOPSCOT_ACCENT_LIGHT: Color32 = Color32::from_rgb(17, 17, 19);
const BG: Color32 = Color32::from_rgb(12, 10, 14);
const TEXT: Color32 = Color32::from_rgb(242, 240, 245);
const TEXT_DIM: Color32 = Color32::from_rgb(178, 172, 186);
const TEXT_FAINT: Color32 = Color32::from_rgb(130, 124, 140);
const BG_LIGHT: Color32 = Color32::from_rgb(246, 244, 248);
const TEXT_LIGHT: Color32 = Color32::from_rgb(22, 20, 26);
const TEXT_DIM_LIGHT: Color32 = Color32::from_rgb(86, 82, 94);
const TEXT_FAINT_LIGHT: Color32 = Color32::from_rgb(124, 118, 132);
const SURFACE: Color32 = Color32::from_rgb(28, 24, 32);
const MENU: Color32 = Color32::from_rgb(38, 34, 42);

/// ytm-rs's cubic ease-out motion curve, copied from `src/theme.rs`.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// ytm-rs's cubic ease-in-out motion curve, copied from `src/theme.rs`.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[derive(Clone, Copy)]
struct AnimState {
    target: f32,
    from: f32,
    current: f32,
    started: std::time::Instant,
}

pub fn reduced_motion(ctx: &egui::Context) -> bool {
    ctx.data(|data| {
        data.get_temp(egui::Id::unique("hopscot-reduced-motion"))
            .unwrap_or(false)
    })
}

pub fn set_reduced_motion(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("hopscot-reduced-motion"), enabled));
    ctx.request_repaint();
}

/// Wall-clock `Instant`-backed animation (immune to egui idle `dt` jumps).
pub fn anim_linear(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target: f32,
    seconds: f32,
) -> f32 {
    let id = egui::Id::unique(id);
    let now = std::time::Instant::now();
    if reduced_motion(ctx) {
        ctx.data_mut(|data| {
            data.insert_temp(
                id,
                AnimState {
                    target,
                    from: target,
                    current: target,
                    started: now,
                },
            )
        });
        return target;
    }
    let duration = (seconds * 0.65).max(0.001);
    let state = ctx.data_mut(|d| {
        let entry = d.get_temp::<AnimState>(id);
        match entry {
            None => {
                let s = AnimState {
                    target,
                    from: target,
                    current: target,
                    started: now,
                };
                d.insert_temp(id, s);
                s
            }
            Some(mut s) => {
                if (s.target - target).abs() > 0.0001 {
                    let elapsed = now.saturating_duration_since(s.started).as_secs_f32();
                    let progress = (elapsed / duration).clamp(0.0, 1.0);
                    s.from += (s.target - s.from) * progress;
                    s.target = target;
                    s.started = now;
                }
                let t = (now.saturating_duration_since(s.started).as_secs_f32() / duration)
                    .clamp(0.0, 1.0);
                s.current = s.from + (s.target - s.from) * t;
                d.insert_temp(id, s);
                s
            }
        }
    });
    if (state.current - state.target).abs() > 0.0001 {
        ctx.request_repaint();
    }
    state.current
}

/// Uses the upstream 0.65 UI timing multiplier with wall-clock `Instant` interpolation.
pub fn anim_bool(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    seconds: f32,
) -> f32 {
    let raw = anim_linear(ctx, id, if on { 1.0 } else { 0.0 }, seconds);
    ease_out(raw)
}

pub fn anim(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target: f32,
    seconds: f32,
) -> f32 {
    anim_linear(ctx, id, target, seconds)
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ytm-inter-regular".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ytm-inter-semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ytm-inter-extrabold".into()))
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ytm-lucide".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let faces = [
        (
            "ytm-inter-regular",
            include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
        ),
        (
            "ytm-inter-semibold",
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice(),
        ),
        (
            "ytm-inter-extrabold",
            include_bytes!("../assets/fonts/Inter-ExtraBold.ttf").as_slice(),
        ),
        (
            "ytm-inter-medium",
            include_bytes!("../assets/fonts/Inter-Medium.ttf").as_slice(),
        ),
        (
            "ytm-inter-light",
            include_bytes!("../assets/fonts/Inter-Light.ttf").as_slice(),
        ),
        (
            "ytm-lucide",
            include_bytes!("../assets/fonts/lucide.ttf").as_slice(),
        ),
    ];
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["ytm-inter-regular".into()]);
    fonts.families.insert(
        FontFamily::Name("ytm-inter-regular".into()),
        vec!["ytm-inter-regular".into()],
    );
    fonts.families.insert(
        FontFamily::Name("ytm-inter-semibold".into()),
        vec!["ytm-inter-semibold".into()],
    );
    fonts.families.insert(
        FontFamily::Name("ytm-inter-extrabold".into()),
        vec!["ytm-inter-extrabold".into()],
    );
    fonts.families.insert(
        FontFamily::Name("ytm-inter-medium".into()),
        vec!["ytm-inter-medium".into()],
    );
    fonts.families.insert(
        FontFamily::Name("ytm-inter-light".into()),
        vec!["ytm-inter-light".into()],
    );
    fonts.families.insert(
        FontFamily::Name("ytm-lucide".into()),
        vec!["ytm-lucide".into()],
    );
    ctx.set_fonts(fonts);
}

/// The shape and interaction values follow the current upstream theme visuals, without
/// importing ytm-rs's preset engine or its application state.
pub fn install_style(ctx: &egui::Context, palette: Palette) {
    let theme = if palette.light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    if palette.light_mix <= 0.0 || palette.light_mix >= 1.0 {
        ctx.set_theme(theme);
    }
    ctx.all_styles_mut(|style| {
        let mut visuals = egui::Visuals::dark();
        visuals.dark_mode = !palette.light;
        visuals.panel_fill = palette.bg();
        visuals.window_fill = palette.menu();
        visuals.window_stroke = egui::Stroke::new(1.0, palette.control_border());
        visuals.extreme_bg_color = palette.field();
        visuals.override_text_color = Some(palette.text());
        visuals.selection.bg_fill = palette.accent.gamma_multiply(0.5 - 0.2 * palette.light_mix);
        visuals.hyperlink_color = palette.secondary_accent();
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        visuals.window_corner_radius = egui::CornerRadius::same(SURFACE_RADIUS);
        visuals.menu_corner_radius = egui::CornerRadius::same(SURFACE_RADIUS);
        let shadow_alpha = (128.0 - 87.0 * palette.light_mix).round() as u8;
        visuals.popup_shadow = egui::epaint::Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };
        let radius = egui::CornerRadius::same(16);
        for (widget, emphasis) in [
            (&mut visuals.widgets.inactive, 0.0),
            (&mut visuals.widgets.hovered, 1.0),
            (&mut visuals.widgets.active, 1.0),
            (&mut visuals.widgets.open, 1.0),
        ] {
            widget.bg_fill = palette.control(emphasis);
            widget.weak_bg_fill = widget.bg_fill;
            widget.bg_stroke = egui::Stroke::new(1.0, palette.control_border());
            widget.corner_radius = radius;
            widget.fg_stroke.color = palette.text();
        }
        visuals.widgets.noninteractive.bg_fill = palette.glass(0.04);
        visuals.widgets.noninteractive.weak_bg_fill = palette.glass(0.04);
        visuals.widgets.noninteractive.corner_radius = radius;
        visuals.widgets.noninteractive.fg_stroke.color = palette.text();
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, palette.glass(0.08));
        visuals.text_edit_bg_color = Some(palette.field());
        style.visuals = visuals;
        style.animation_time = 0.18 * 0.65;
        style
            .text_styles
            .insert(egui::TextStyle::Body, regular(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, semibold(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, bold(22.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, regular(12.0));
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 9.0);
        style.spacing.interact_size = egui::vec2(38.0, 38.0);
        style.interaction.tooltip_delay = 0.08;
        style.interaction.selectable_labels = false;
    });
}

pub mod glyph {
    pub const HOUSE: char = '\u{e0f5}';
    pub const CHEVRON_DOWN: char = '\u{e06d}';
    pub const CHECK: char = '\u{e06c}';
    pub const X: char = '\u{e1b2}';
    pub const SETTINGS: char = '\u{e154}';
    pub const MONITOR: char = '\u{e210}';
    pub const USERS: char = '\u{e1a4}';
    pub const RADIO: char = '\u{e142}';
    pub const COPY: char = '\u{e09e}';
    pub const LINK: char = '\u{e102}';
    pub const PLUS: char = '\u{e23f}';
    pub const USER: char = '\u{e19f}';
    pub const TRASH: char = '\u{e18e}';
    pub const SPARKLES: char = '\u{e412}';
    pub const CHEVRON_RIGHT: char = '\u{e06f}';
    pub const REPEAT: char = '\u{e146}';
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color32) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    #[test]
    fn dark_text_and_menu_controls_are_distinct() {
        let p = Palette::hopscot(false);
        let contrast = |text, fill| (luminance(text) + 0.05) / (luminance(fill) + 0.05);
        assert!(contrast(p.text_dim(), p.menu()) >= 4.5);
        assert!(contrast(p.text(), p.control(1.0)) >= 4.5);
        assert!(luminance(p.menu()) > luminance(p.surface()));
        assert!(luminance(p.control(0.0)) > luminance(p.menu()));
        assert_eq!(p.glass(0.12), Color32::from_white_alpha(31));
    }
}
