//! Theme tokens and motion helpers extracted from ytm-rs `src/theme.rs`.
//!
//! Upstream: grapedjuice/ytm-rs, commit d451ca2d12d85caf28b91545444950d370d235f1.
//! Copyright and GPL-3.0-only terms are recorded in `../licenses/` and `UPSTREAM.md`.

use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId};

#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub accent: Color32,
    branded: bool,
}

impl Palette {
    pub const fn dark() -> Self {
        Self {
            light: false,
            accent: ACCENT,
            branded: false,
        }
    }

    pub const fn light() -> Self {
        Self {
            light: true,
            accent: ACCENT,
            branded: false,
        }
    }

    pub const fn hopscot(light: bool) -> Self {
        Self {
            light,
            accent: if light {
                HOPSCOT_ORANGE_LIGHT
            } else {
                HOPSCOT_ORANGE_DARK
            },
            branded: true,
        }
    }

    pub fn secondary_accent(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(29, 91, 167),
            (true, false) => Color32::from_rgb(105, 169, 236),
            _ => self.accent,
        }
    }

    pub fn bg(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(249, 244, 236),
            (true, false) => Color32::from_rgb(24, 20, 17),
            (false, true) => BG_LIGHT,
            (false, false) => BG,
        }
    }

    pub fn surface(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::WHITE,
            (true, false) => Color32::from_rgb(36, 29, 23),
            (false, true) => Color32::from_rgb(252, 251, 253),
            (false, false) => SURFACE,
        }
    }

    pub fn chrome(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(245, 231, 214),
            (true, false) => Color32::from_rgb(45, 31, 23),
            _ => self.bg(),
        }
    }

    pub fn sidebar(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(242, 232, 219),
            (true, false) => Color32::from_rgb(32, 24, 19),
            _ => self.glass(0.035),
        }
    }

    pub fn text(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(44, 30, 22),
            (true, false) => Color32::from_rgb(250, 238, 225),
            (false, true) => TEXT_LIGHT,
            (false, false) => TEXT,
        }
    }

    pub fn text_dim(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(101, 78, 63),
            (true, false) => Color32::from_rgb(216, 189, 167),
            (false, true) => TEXT_DIM_LIGHT,
            (false, false) => TEXT_DIM,
        }
    }

    pub fn text_faint(self) -> Color32 {
        match (self.branded, self.light) {
            (true, true) => Color32::from_rgb(119, 92, 73),
            (true, false) => Color32::from_rgb(179, 151, 130),
            (false, true) => TEXT_FAINT_LIGHT,
            (false, false) => TEXT_FAINT,
        }
    }

    pub fn menu(self) -> Color32 {
        match (self.branded, self.light) {
            (_, true) => Color32::WHITE,
            (true, false) => Color32::from_rgb(51, 37, 27),
            (false, false) => MENU,
        }
    }

    pub fn glass(self, a: f32) -> Color32 {
        let a = (a.clamp(0.0, 1.0) * 255.0) as u8;
        if self.light {
            Color32::from_black_alpha(a)
        } else {
            Color32::from_white_alpha(a)
        }
    }
}

pub const ACCENT: Color32 = Color32::from_rgb(255, 48, 72);
const HOPSCOT_ORANGE_DARK: Color32 = Color32::from_rgb(250, 158, 70);
const HOPSCOT_ORANGE_LIGHT: Color32 = Color32::from_rgb(166, 69, 17);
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

/// Uses the upstream 0.65 UI timing multiplier and its `animate_bool` primitive.
pub fn anim_bool(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    seconds: f32,
) -> f32 {
    ease_out(ctx.animate_bool_with_time(egui::Id::unique(id), on, seconds * 0.65))
}

pub fn anim(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target: f32,
    seconds: f32,
) -> f32 {
    ctx.animate_value_with_time(egui::Id::unique(id), target, seconds * 0.65)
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
    ctx.set_theme(theme);
    let mut style = (*ctx.style_of(theme)).clone();
    let mut visuals = if palette.light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.panel_fill = palette.bg();
    visuals.window_fill = palette.surface();
    visuals.extreme_bg_color = palette.glass(0.08);
    visuals.override_text_color = Some(palette.text());
    visuals.selection.bg_fill =
        palette
            .accent
            .gamma_multiply(if palette.light { 0.3 } else { 0.5 });
    visuals.hyperlink_color = palette.secondary_accent();
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    visuals.window_corner_radius = egui::CornerRadius::same(18);
    visuals.menu_corner_radius = egui::CornerRadius::same(16);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if palette.light { 41 } else { 128 }),
    };
    let radius = egui::CornerRadius::same(16);
    for (widget, alpha) in [
        (&mut visuals.widgets.inactive, 0.08),
        (&mut visuals.widgets.hovered, 0.14),
        (&mut visuals.widgets.active, 0.08),
        (&mut visuals.widgets.open, 0.08),
    ] {
        widget.bg_fill = palette.glass(alpha);
        widget.weak_bg_fill = widget.bg_fill;
        widget.bg_stroke = egui::Stroke::NONE;
        widget.corner_radius = radius;
        widget.fg_stroke.color = palette.text();
    }
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, palette.glass(0.08));
    visuals.text_edit_bg_color = Some(palette.glass(0.08));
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
    ctx.set_style_of(theme, style);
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
}
