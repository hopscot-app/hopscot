//! Extracted/adapted ytm-rs component paint and motion patterns.
//! See `UPSTREAM.md` for an exact copy/adaptation inventory.

use egui::{Align2, Color32, Frame, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::{self, Palette};

pub fn card<R>(
    ui: &mut Ui,
    palette: Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    Frame::new()
        .fill(palette.surface())
        .stroke(Stroke::new(1.0, palette.glass(0.08)))
        .corner_radius(18)
        .inner_margin(18)
        .show(ui, add)
}

pub fn fingerprint(ui: &mut Ui, value: &str, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(
        value.to_owned(),
        egui::FontId::monospace(11.0),
        color,
        ui.available_width(),
    );
    job.wrap.break_anywhere = true;
    ui.add(egui::Label::new(job).wrap().selectable(true));
}

pub fn device_choice(ui: &mut Ui, label: &str, selected: bool) -> Response {
    ui.add(egui::Button::selectable(selected, label).truncate())
        .on_hover_text(label)
}

pub fn dialog(id: &'static str, palette: Palette) -> egui::Modal {
    egui::Modal::new(egui::Id::unique(id))
        .frame(
            Frame::new()
                .fill(palette.surface())
                .stroke(Stroke::new(1.0, palette.glass(0.1)))
                .corner_radius(18)
                .inner_margin(22),
        )
        .backdrop_color(Color32::from_black_alpha(90))
}

/// Sidebar motion adapted from ytm-rs's shell and the Hopscot component showcase.
pub fn sidebar_item(
    ui: &mut Ui,
    label: &str,
    glyph: char,
    selected: bool,
    palette: Palette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.15,
    );
    let selection = theme::anim_bool(ui.ctx(), response.id.with("selected"), selected, 0.2);
    ui.painter()
        .rect_filled(rect, 11.0, palette.glass(0.06 * hover + 0.11 * selection));
    if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 11.0, palette.glass(0.12));
    }
    let slide = 4.0 * hover;
    let fg = lerp(
        palette.text_dim(),
        palette.text(),
        (hover + selection).min(1.0),
    );
    icon_at(
        ui,
        rect.left_center() + vec2(19.0 + slide, 0.0),
        glyph,
        16.0,
        fg,
    );
    ui.painter().text(
        rect.left_center() + vec2(39.0 + slide, 0.0),
        Align2::LEFT_CENTER,
        label,
        theme::regular(13.0),
        fg,
    );
    focus_ring(ui, &response, rect, 11.0, palette);
    response
}

/// Derived from ytm-rs `pill_button`: same 38-point capsule, 19-point corners,
/// 0.15-second hover, pressed inset, accent/neutral color treatment and label layout.
pub fn pill(
    ui: &mut Ui,
    label: &str,
    glyph: Option<char>,
    primary: bool,
    palette: Palette,
) -> Response {
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        theme::semibold(14.0),
        Color32::PLACEHOLDER,
    );
    let icon_w = if glyph.is_some() { 24.0 } else { 0.0 };
    let width = text.size().x + icon_w + 36.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 38.0), Sense::click());
    let response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = theme::anim_bool(ui.ctx(), response.id.with("h"), response.hovered(), 0.15);
    let fill = if primary {
        lerp(palette.accent, Color32::WHITE, 0.12 * hover)
    } else {
        palette.glass(0.08 + 0.08 * hover)
    };
    let fg = if primary {
        on_fill(palette.accent)
    } else {
        palette.text()
    };
    let shrink = if response.is_pointer_button_down_on() {
        0.8
    } else {
        0.0
    };
    let drawn = rect.shrink(shrink);
    ui.painter().rect_filled(drawn, 19.0, fill);
    if !primary {
        ui.painter().rect_stroke(
            drawn,
            19.0,
            Stroke::new(1.0, palette.glass(0.05 + 0.06 * hover)),
            egui::StrokeKind::Inside,
        );
    }
    focus_ring(ui, &response, drawn, 19.0, palette);
    let mut x = drawn.left() + 18.0;
    if let Some(glyph) = glyph {
        icon_at(ui, pos2(x + 8.0, drawn.center().y), glyph, 16.0, fg);
        x += icon_w;
    }
    ui.painter()
        .galley(pos2(x, drawn.center().y - text.size().y / 2.0), text, fg);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    response
}

/// ytm-rs circular icon button: size plus 16 points, animated hover halo and tooltip.
pub fn icon_button(
    ui: &mut Ui,
    glyph: char,
    size: f32,
    name: &str,
    active: bool,
    palette: Palette,
) -> Response {
    let d = size + 16.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(d), Sense::click());
    let response = named(response, name)
        .on_hover_text(name)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("h"),
        response.hovered() || active,
        0.15,
    );
    if hover > 0.0 {
        ui.painter()
            .circle_filled(rect.center(), d / 2.0, palette.glass(0.10 * hover));
    }
    let color = lerp(palette.text_dim(), palette.text(), hover);
    icon_at(ui, rect.center(), glyph, size, color);
    response
}

pub fn chip(ui: &mut Ui, label: &str, selected: bool, palette: Palette) -> Response {
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        theme::semibold(13.0),
        Color32::PLACEHOLDER,
    );
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 28.0, 32.0), Sense::click());
    let response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = theme::anim_bool(ui.ctx(), response.id.with("h"), response.hovered(), 0.15);
    let chosen = theme::anim_bool(ui.ctx(), response.id.with("selected"), selected, 0.2);
    let base = palette.glass(0.08 + 0.05 * hover);
    let fill = lerp(base, palette.text(), chosen);
    ui.painter().rect_filled(rect, 16.0, fill);
    focus_ring(ui, &response, rect, 16.0, palette);
    ui.painter().galley(
        rect.center() - text.size() / 2.0,
        text,
        lerp(palette.text(), on_fill(palette.text()), chosen),
    );
    response
}

pub fn checkbox(ui: &mut Ui, value: &mut bool, text: &str, palette: Palette) -> Response {
    let gap = 10.0;
    let font = theme::regular(14.0);
    let galley = ui.painter().layout(
        text.to_owned(),
        font,
        Color32::PLACEHOLDER,
        (ui.available_width() - 38.0).max(40.0),
    );
    let (rect, mut response) = ui.allocate_exact_size(
        vec2(20.0 + gap + galley.size().x, galley.size().y.max(22.0)),
        Sense::click(),
    );
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let on = *value;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, text)
    });
    response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let first = galley
        .rows
        .first()
        .map_or(galley.size().y, |row| row.rect().height());
    let top = rect.top() + ((rect.height() - galley.size().y) / 2.0).max(0.0);
    let box_rect = Rect::from_center_size(
        pos2(rect.left() + 10.0, top + first / 2.0),
        vec2(18.0, 18.0),
    );
    let anim = theme::anim_bool(ui.ctx(), response.id.with("on"), on, 0.15);
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    ui.painter().rect_filled(
        box_rect,
        5.0,
        lerp(palette.glass(0.1), palette.accent, anim),
    );
    ui.painter().rect_stroke(
        box_rect,
        5.0,
        Stroke::new(
            1.0,
            lerp(
                palette.glass(0.24),
                palette.text_dim(),
                hover * (1.0 - anim),
            ),
        ),
        egui::StrokeKind::Inside,
    );
    if on {
        icon_at(
            ui,
            box_rect.center(),
            theme::glyph::CHECK,
            13.0,
            on_fill(palette.accent),
        );
    }
    let label_hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("label"),
        response.hovered(),
        0.12,
    );
    ui.painter().galley(
        pos2(rect.left() + 30.0, top),
        galley,
        lerp(palette.text_dim(), palette.text(), label_hover),
    );
    focus_ring(ui, &response, rect, 4.0, palette);
    response
}

/// The current ytm-rs source has no standalone reusable switch API; this uses its pill,
/// glass and motion tokens around egui's accessible checkbox role.
pub fn switch(ui: &mut Ui, value: &mut bool, label: &str, palette: Palette) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, label)
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = theme::anim_bool(ui.ctx(), response.id.with("switch"), *value, 0.18);
    ui.painter()
        .rect_filled(rect, 13.0, lerp(palette.glass(0.14), palette.accent, t));
    let cx = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    ui.painter().circle_filled(
        pos2(cx, rect.center().y),
        9.0,
        if *value {
            on_fill(palette.accent)
        } else {
            palette.text_dim()
        },
    );
    response
}

/// Painted slider adapted from ytm-rs `volume_slider` (shell.rs); value and tooltip respond
/// to click, drag, keyboard focus and hovered state.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label: &str,
    palette: Palette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width().max(120.0), 24.0),
        Sense::click_and_drag(),
    );
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::slider(true, *value as f64, label));
    if let Some(pointer) = response.interact_pointer_pos() {
        let t = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        *value = egui::lerp(range.clone(), t);
        response.mark_changed();
    }
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() || response.dragged(),
        0.15,
    );
    let t = ((*value - *range.start()) / (*range.end() - *range.start())).clamp(0.0, 1.0);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    let filled = Rect::from_min_max(
        track.min,
        pos2(track.left() + track.width() * t, track.bottom()),
    );
    ui.painter().rect_filled(track, 2.0, palette.glass(0.16));
    ui.painter()
        .rect_filled(filled, 2.0, lerp(palette.text_dim(), palette.accent, hover));
    let knob = pos2(filled.right(), rect.center().y);
    ui.painter()
        .circle_filled(knob, 5.0 + 1.3 * hover, palette.text());
    if response.hovered() || response.dragged() {
        ui.painter().text(
            pos2(knob.x, rect.top() - 3.0),
            Align2::CENTER_BOTTOM,
            format!("{}%", (t * 100.0).round()),
            theme::semibold(11.0),
            palette.text(),
        );
    }
    response
}

pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str, palette: Palette) -> Response {
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .font(theme::regular(14.0))
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(12, 10)),
    );
    let focus = theme::anim_bool(
        ui.ctx(),
        response.id.with("focus"),
        response.has_focus(),
        0.15,
    );
    let rect = response.rect;
    ui.painter()
        .rect_filled(rect, 10.0, palette.glass(0.08 + 0.03 * focus));
    ui.painter().rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0, palette.glass(0.06 + 0.18 * focus)),
        egui::StrokeKind::Inside,
    );
    response
}

pub fn tooltip(response: Response, message: &str) -> Response {
    // This is ytm-rs `side_tip`, retained with its beside-the-widget popup alignment.
    let mut tip = egui::containers::Tooltip::for_enabled(&response);
    tip.popup = tip.popup.align(egui::RectAlign::RIGHT);
    tip.show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(message);
    });
    response
}

pub fn combo(ui: &mut Ui, label: &str, selected: &mut usize, options: &[&str], palette: Palette) {
    use egui::emath::TSTransform;

    let id = ui.make_persistent_id(label);
    let opened = id.with("opened");
    if !egui::ComboBox::is_open(ui.ctx(), id) {
        ui.ctx().data_mut(|data| data.remove::<f64>(opened));
    }

    egui::ComboBox::new(label, label)
        .selected_text(options.get(*selected).copied().unwrap_or("Select"))
        .width(220.0)
        .popup_style(egui::style::StyleModifier::new(move |style| {
            style.visuals.window_fill = palette.menu();
        }))
        .show_ui(ui, |ui| {
            let now = ui.input(|i| i.time);
            let since = ui
                .ctx()
                .data_mut(|data| *data.get_temp_mut_or_insert_with(opened, || now));
            let age = (now - since) as f32;

            // ytm-rs Material 3 popup scale and menu row travel.
            let scale = egui::lerp(0.98..=1.0, theme::ease_out(age / 0.24));
            if age < 0.24 {
                ui.ctx().request_repaint();
            }
            let layer = ui.layer_id();
            if let Some(rect) = ui.ctx().memory(|memory| memory.area_rect(layer.id)) {
                let center = rect.center().to_vec2();
                ui.ctx().set_transform_layer(
                    layer,
                    TSTransform::from_translation(center)
                        * TSTransform::from_scaling(scale)
                        * TSTransform::from_translation(-center),
                );
            }

            let dx = 6.0 * (1.0 - theme::ease_out(age / 0.20));
            for (i, option) in options.iter().enumerate() {
                let active = *selected == i;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, *option)
                });
                if response.hovered() || active {
                    ui.painter().rect_filled(
                        rect,
                        8.0,
                        palette.glass(if active { 0.12 } else { 0.08 }),
                    );
                }
                ui.painter().text(
                    rect.left_center() + vec2(12.0 + dx, 0.0),
                    Align2::LEFT_CENTER,
                    option,
                    theme::regular(14.0),
                    if active || response.hovered() {
                        palette.text()
                    } else {
                        palette.text_dim()
                    },
                );
                focus_ring(ui, &response, rect, 8.0, palette);
                if response.clicked() {
                    *selected = i;
                    ui.close();
                }
            }
        });
}

pub fn icon_at(ui: &Ui, center: Pos2, glyph: char, size: f32, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(glyph.to_string(), theme::icon(size), color);
    let ink = galley.mesh_bounds;
    let pos = if ink.is_positive() {
        center - ink.center().to_vec2()
    } else {
        center - galley.size() / 2.0
    };
    ui.painter().galley(pos, galley, color);
}

pub fn named(response: Response, name: &str) -> Response {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    response
}

pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32, palette: Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            radius + 2.0,
            Stroke::new(1.5, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
        channel(a.a(), b.a()),
    )
}

pub fn on_fill(fill: Color32) -> Color32 {
    // Same contrast choice as ytm-rs theme::on_fill, using relative luminance.
    let lum = |color: Color32| {
        0.299 * color.r() as f32 + 0.587 * color.g() as f32 + 0.114 * color.b() as f32
    };
    let black = Color32::from_gray(15);
    if (lum(fill) - lum(black)).abs() > (lum(fill) - lum(Color32::WHITE)).abs() {
        black
    } else {
        Color32::WHITE
    }
}

pub fn separator(ui: &mut Ui, palette: Palette) {
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect.shrink2(vec2(8.0, 0.0)), 0.0, palette.glass(0.08));
    ui.add_space(6.0);
}

pub fn small_label(ui: &mut Ui, text: &str, palette: Palette) {
    ui.label(
        egui::RichText::new(text)
            .font(theme::semibold(11.0))
            .color(palette.text_faint()),
    );
}

pub fn window_button(ui: &mut Ui, glyph: char, label: &str, palette: Palette) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 24.0), Sense::click());
    let response = named(response, label)
        .on_hover_text(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 7.0, palette.glass(0.14 * hover));
    }
    focus_ring(ui, &response, rect, 7.0, palette);
    icon_at(
        ui,
        rect.center(),
        glyph,
        13.0,
        lerp(palette.text_dim(), palette.text(), hover),
    );
    response
}
