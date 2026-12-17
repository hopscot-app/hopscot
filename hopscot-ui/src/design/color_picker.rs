use crate::workspace_preview::config_text_input;
use egui::{
    Align2, Color32, Frame, Mesh, Popup, PopupCloseBehavior, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, ecolor::HsvaGamma, pos2, vec2,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};

#[derive(Clone)]
struct Draft {
    rgb: [u8; 3],
    hsv: HsvaGamma,
    hex: String,
}

impl Draft {
    fn sync(&mut self, rgb: [u8; 3]) {
        let mut hsv = HsvaGamma::from(rgb_color(rgb));
        if hsv.s == 0.0 {
            hsv.h = self.hsv.h;
        }
        *self = Self {
            rgb,
            hsv,
            hex: format_hex(rgb),
        };
    }
}

pub(super) fn show(ui: &mut Ui, rgb: &mut [u8; 3], p: Palette) -> bool {
    let initial = *rgb;
    let hex = format_hex(*rgb);
    let (rect, response) = ui.allocate_exact_size(vec2(148.0, 36.0), Sense::click());
    let response = widgets::named(response, &format!("Effect color {hex}"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect(
        rect,
        9,
        p.control(if response.hovered() { 1.0 } else { 0.0 }),
        Stroke::new(1.0, p.control_border()),
        StrokeKind::Inside,
    );
    let chip = Rect::from_center_size(rect.left_center() + vec2(19.0, 0.0), vec2(20.0, 20.0));
    ui.painter().rect(
        chip,
        5,
        rgb_color(*rgb),
        Stroke::new(1.0, Color32::from_black_alpha(45)),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.left_center() + vec2(36.0, 0.0),
        Align2::LEFT_CENTER,
        &hex,
        theme::semibold(13.0),
        p.text(),
    );
    widgets::icon_at(
        ui,
        rect.right_center() - vec2(15.0, 0.0),
        theme::glyph::CHEVRON_DOWN,
        14.0,
        p.text_dim(),
    );
    widgets::focus_ring(ui, &response, rect, 9.0, p);
    if !ui.is_enabled() {
        return false;
    }

    Popup::menu(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .gap(6.0)
        .frame(
            Frame::new()
                .fill(p.menu())
                .stroke(Stroke::new(1.0, p.control_border()))
                .corner_radius(12)
                .inner_margin(12),
        )
        .show(|ui| {
            let id = response.id.with("effect-color");
            let mut draft = ui
                .data_mut(|data| data.get_temp::<Draft>(id))
                .unwrap_or_else(|| Draft {
                    rgb: *rgb,
                    hsv: rgb_color(*rgb).into(),
                    hex,
                });
            if draft.rgb != *rgb {
                draft.sync(*rgb);
            }

            let width = 248.0;
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(
                RichText::new("Effect color")
                    .font(theme::semibold(14.0))
                    .color(p.text()),
            );
            let (area, sv) = ui.allocate_exact_size(vec2(width, 140.0), Sense::click_and_drag());
            let (strip, hue) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
            let mut moved = false;
            if let Some(pos) = sv.interact_pointer_pos() {
                draft.hsv.s = ((pos.x - area.left()) / area.width()).clamp(0.0, 1.0);
                draft.hsv.v = ((area.bottom() - pos.y) / area.height()).clamp(0.0, 1.0);
                moved = true;
            }
            if let Some(pos) = hue.interact_pointer_pos() {
                draft.hsv.h = ((pos.x - strip.left()) / strip.width()).clamp(0.0, 1.0);
                moved = true;
            }
            if moved {
                let [r, g, b, _] = Color32::from(draft.hsv).to_array();
                draft.rgb = [r, g, b];
                draft.hex = format_hex(draft.rgb);
            }

            gradient(ui, area, 8, |x, y| {
                HsvaGamma {
                    s: x,
                    v: 1.0 - y,
                    ..draft.hsv
                }
                .into()
            });
            gradient(ui, strip, 1, |x, _| {
                HsvaGamma {
                    h: x,
                    s: 1.0,
                    v: 1.0,
                    a: 1.0,
                }
                .into()
            });
            let marker = area.min
                + vec2(
                    draft.hsv.s * area.width(),
                    (1.0 - draft.hsv.v) * area.height(),
                );
            ui.painter()
                .circle_stroke(marker, 5.5, Stroke::new(3.0, Color32::BLACK));
            ui.painter()
                .circle_stroke(marker, 5.5, Stroke::new(1.5, Color32::WHITE));
            let thumb = Rect::from_center_size(
                pos2(strip.left() + draft.hsv.h * strip.width(), strip.center().y),
                vec2(8.0, strip.height() + 3.0),
            );
            ui.painter().rect_stroke(
                thumb,
                3,
                Stroke::new(3.0, Color32::BLACK),
                StrokeKind::Outside,
            );
            ui.painter().rect_stroke(
                thumb,
                3,
                Stroke::new(2.0, Color32::WHITE),
                StrokeKind::Inside,
            );
            sv.on_hover_cursor(egui::CursorIcon::Crosshair)
                .on_hover_text("Saturation and brightness");
            hue.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Hue");

            ui.horizontal(|ui| {
                let label = ui.label(
                    RichText::new("Hex")
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
                let field = config_text_input(
                    ui,
                    egui::TextEdit::singleline(&mut draft.hex)
                        .desired_width(104.0)
                        .char_limit(7),
                    1.0,
                    p,
                )
                .labelled_by(label.id);
                if field.changed()
                    && let Some(value) = parse_hex(&draft.hex)
                {
                    let typed = std::mem::take(&mut draft.hex);
                    draft.sync(value);
                    draft.hex = typed;
                }
                if field.lost_focus() {
                    draft.hex = format_hex(draft.rgb);
                }
            });
            *rgb = draft.rgb;
            ui.data_mut(|data| data.insert_temp(id, draft));
        });

    *rgb != initial
}

fn gradient(ui: &Ui, rect: Rect, rows: u32, color: impl Fn(f32, f32) -> Color32) {
    const COLUMNS: u32 = 12;
    let mut mesh = Mesh::default();
    for y in 0..=rows {
        for x in 0..=COLUMNS {
            let u = x as f32 / COLUMNS as f32;
            let v = y as f32 / rows as f32;
            mesh.colored_vertex(
                rect.min + vec2(u * rect.width(), v * rect.height()),
                color(u, v),
            );
            if x > 0 && y > 0 {
                let lower_right = y * (COLUMNS + 1) + x;
                let upper_right = lower_right - COLUMNS - 1;
                mesh.add_triangle(upper_right - 1, upper_right, lower_right);
                mesh.add_triangle(upper_right - 1, lower_right, lower_right - 1);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn rgb_color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn format_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let text = text.strip_prefix('#').unwrap_or(text);
    if text.len() != 6 || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_input_accepts_rgb_and_rejects_partial_values() {
        assert_eq!(parse_hex("#2c6EeF"), Some([44, 110, 239]));
        assert_eq!(parse_hex("abcdef"), Some([171, 205, 239]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("é1234"), None);
    }
}
