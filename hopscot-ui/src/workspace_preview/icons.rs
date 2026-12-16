//! Bundled monochrome SVG icon loader for the Devices preview.
//!
//! Normalizes `currentColor` and `#000000` fills to `#ffffff` at load time so
//! `egui::Image::tint(color)` renders crisply in both light and dark themes.

use std::collections::HashMap;

const DESTRUCTIVE: Color32 = Color32::from_rgb(165, 41, 49);
pub(crate) const EFFECT_ICON_SIZE: f32 = 32.0;

use egui::{
    Color32, Context, Pos2, Rect, Response, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
    pos2, vec2,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IconKind {
    SendTray,
    ReceiveTray,
    SendButton,
    EditConfig,
    SaveChanges,
    DeleteDevice,
    Linux,
    Windows,
    MacOs,
    Android,
    Unknown,
    Bundled(&'static str, &'static str),
    SettingsSvg(&'static str, &'static str),
    TransferSvg(&'static str, &'static str),
}

macro_rules! settings_icon {
    ($name:literal) => {
        $crate::workspace_preview::icons::IconKind::SettingsSvg(
            concat!("settings/", $name),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/icons/settings/",
                $name,
                ".svg"
            )),
        )
    };
}
pub(crate) use settings_icon;

macro_rules! effect_icon {
    ($path:literal) => {
        $crate::workspace_preview::icons::IconKind::Bundled(
            $path,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/effects/",
                $path,
                ".svg"
            )),
        )
    };
}
pub(crate) use effect_icon;

impl IconKind {
    pub fn size(self, standard: f32) -> f32 {
        match self {
            Self::Bundled(_, _) => EFFECT_ICON_SIZE,
            Self::SettingsSvg(_, _) => 26.0,
            Self::TransferSvg(_, _) => 18.0,
            _ => standard,
        }
    }

    pub fn from_os_label(os_label: &str) -> Self {
        let lower = os_label.to_ascii_lowercase();
        if lower.contains("windows") {
            Self::Windows
        } else if lower.contains("mac") || lower.contains("darwin") {
            Self::MacOs
        } else if lower.contains("android") {
            Self::Android
        } else if lower.contains("linux") {
            Self::Linux
        } else {
            Self::Unknown
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::SendTray => "svg-send-tray",
            Self::ReceiveTray => "svg-receive-tray",
            Self::SendButton => "svg-send-button",
            Self::EditConfig => "svg-edit-config",
            Self::SaveChanges => "svg-save-changes",
            Self::DeleteDevice => "svg-delete-device",
            Self::Linux => "svg-os-linux",
            Self::Windows => "svg-os-windows",
            Self::MacOs => "svg-os-macos",
            Self::Android => "svg-os-android",
            Self::Unknown => "unknown-os",
            Self::Bundled(key, _) | Self::SettingsSvg(key, _) | Self::TransferSvg(key, _) => key,
        }
    }

    fn raw_svg(self) -> &'static str {
        match self {
            Self::SendTray => include_str!("../../../02-tray-send.svg"),
            Self::ReceiveTray => include_str!("../../../02-tray-receive.svg"),
            Self::SendButton => include_str!("../../../send-button.svg"),
            Self::EditConfig => include_str!("../../../edit-configuration.svg"),
            Self::SaveChanges => include_str!("../../../save-changes.svg"),
            Self::DeleteDevice => include_str!("../../../delete-device.svg"),
            Self::Linux => include_str!("../../../linux-mono.svg"),
            Self::Windows => include_str!("../../../Windows_logo_-_2021_(Black).svg"),
            Self::MacOs => include_str!("../../../macos-svgrepo-com.svg"),
            Self::Android => include_str!("../../../android-mono.svg"),
            Self::Unknown => unreachable!("Unknown platforms use the monitor glyph"),
            Self::Bundled(_, svg) | Self::SettingsSvg(_, svg) | Self::TransferSvg(_, svg) => svg,
        }
    }
}

#[derive(Default)]
pub(crate) struct IconCache {
    textures: HashMap<&'static str, TextureHandle>,
}

impl IconCache {
    pub fn texture(&mut self, ctx: &Context, kind: IconKind) -> TextureHandle {
        if let Some(tex) = self.textures.get(kind.key()) {
            return tex.clone();
        }
        let normalized = normalize_svg_white(kind.raw_svg());
        let image = egui_extras::image::load_svg_bytes_with_size(
            normalized.as_bytes(),
            egui::SizeHint::Size {
                width: 48,
                height: 48,
                maintain_aspect_ratio: true,
            },
            &Default::default(),
        )
        .expect("bundled SVG must decode");
        let tex = ctx.load_texture(kind.key(), image, TextureOptions::LINEAR);
        self.textures.insert(kind.key(), tex.clone());
        tex
    }

    pub fn draw(&mut self, ui: &mut Ui, kind: IconKind, size: f32, tint: Color32) {
        if kind == IconKind::Unknown {
            ui.label(
                egui::RichText::new(theme::glyph::MONITOR)
                    .font(theme::icon(size))
                    .color(tint),
            );
            return;
        }
        let tex = self.texture(ui.ctx(), kind);
        ui.add(egui::Image::new((tex.id(), vec2(size, size))).tint(tint));
    }

    pub fn icon_button(
        &mut self,
        ui: &mut Ui,
        label: &str,
        kind: IconKind,
        size: f32,
        palette: Palette,
    ) -> Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        let visual = ui.style().interact(&response);
        ui.painter().rect_filled(rect, 9.0, visual.weak_bg_fill);
        self.paint_at(
            ui.ctx(),
            ui.painter(),
            rect.center(),
            kind.size(16.0),
            kind,
            palette.text(),
        );
        widgets::focus_ring(ui, &response, rect, 9.0, palette);
        widgets::named(response, label)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
            .on_disabled_hover_text(label)
    }

    pub fn paint_at(
        &mut self,
        ctx: &Context,
        painter: &egui::Painter,
        center: Pos2,
        size: f32,
        kind: IconKind,
        tint: Color32,
    ) {
        if kind == IconKind::Unknown {
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                theme::glyph::MONITOR,
                theme::icon(size),
                tint,
            );
            return;
        }
        let tex = self.texture(ctx, kind);
        let rect = Rect::from_center_size(center, vec2(size, size));
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }

    pub fn pill_svg(
        &mut self,
        ui: &mut Ui,
        label: &str,
        kind: IconKind,
        primary: bool,
        palette: Palette,
    ) -> Response {
        let text = ui.painter().layout_no_wrap(
            label.to_owned(),
            theme::semibold(13.5),
            Color32::PLACEHOLDER,
        );
        let icon_size = kind.size(15.0);
        let icon_w = icon_size + 7.0;
        let height = (icon_size + 10.0).max(36.0);
        let width = text.size().x + icon_w + 34.0;
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        let response =
            widgets::named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hover = theme::anim_bool(ui.ctx(), response.id.with("h"), response.hovered(), 0.15);
        let (fill, fg) = if kind == IconKind::DeleteDevice {
            let emphasis = if primary { 1.0 } else { hover };
            (
                widgets::lerp(palette.glass(0.08), DESTRUCTIVE, emphasis),
                widgets::lerp(palette.text(), Color32::WHITE, emphasis),
            )
        } else if primary {
            (
                widgets::lerp(palette.accent, Color32::WHITE, 0.12 * hover),
                widgets::on_fill(palette.accent),
            )
        } else {
            (palette.glass(0.08 + 0.08 * hover), palette.text())
        };
        let shrink = if response.is_pointer_button_down_on() {
            0.8
        } else {
            0.0
        };
        let drawn = rect.shrink(shrink);
        ui.painter().rect_filled(drawn, 18.0, fill);
        if !primary {
            ui.painter().rect_stroke(
                drawn,
                18.0,
                Stroke::new(1.0, palette.glass(0.05 + 0.06 * hover)),
                egui::StrokeKind::Inside,
            );
        }
        widgets::focus_ring(ui, &response, drawn, 18.0, palette);
        let x = drawn.left() + 16.0;
        self.paint_at(
            ui.ctx(),
            ui.painter(),
            pos2(x + icon_size / 2.0, drawn.center().y),
            icon_size,
            kind,
            fg,
        );
        ui.painter().galley(
            pos2(x + icon_w, drawn.center().y - text.size().y / 2.0),
            text,
            fg,
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        response
    }
}

fn normalize_svg_white(svg: &str) -> String {
    let mut out = svg
        .replace("currentColor", "#ffffff")
        .replace("#000000", "#ffffff")
        .replace("#000", "#ffffff");
    if !out.contains("fill=") {
        if let Some(pos) = out.find("<svg") {
            let insert_at = pos + 4;
            out.insert_str(insert_at, r##" fill="#ffffff""##);
        }
    }
    out
}
