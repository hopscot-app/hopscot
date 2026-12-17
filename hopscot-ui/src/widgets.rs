//! Extracted/adapted ytm-rs component paint and motion patterns.
//! See `UPSTREAM.md` for an exact copy/adaptation inventory.

use egui::{Align2, Color32, Frame, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::{self, Palette};

pub fn card<R>(
    ui: &mut Ui,
    palette: Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    card_frame(palette).show(ui, add)
}

pub fn card_frame(palette: Palette) -> Frame {
    Frame::new()
        .fill(palette.surface())
        .stroke(Stroke::new(1.0, palette.glass(0.08)))
        .corner_radius(theme::SURFACE_RADIUS)
        .inner_margin(18)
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
                .fill(palette.menu())
                .stroke(Stroke::new(1.0, palette.control_border()))
                .corner_radius(theme::SURFACE_RADIUS)
                .inner_margin(22),
        )
        .backdrop_color(Color32::from_black_alpha(90))
}

/// Collapsible sidebar toggle button adapted from ytm-rs's `shell::sidebar_button`.
pub fn sidebar_button(ui: &mut Ui, collapsed: bool, palette: Palette) -> Response {
    let label = if collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
    let mut response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    response = response.on_hover_text(label);
    let hover = theme::anim_bool(ui.ctx(), response.id.with("h"), response.hovered(), 0.15);
    let color = lerp(palette.text_dim(), palette.text(), hover);
    let fill_alpha = if response.is_pointer_button_down_on() {
        0.14
    } else {
        0.08 * hover
    };
    ui.painter()
        .circle_filled(rect.center(), 16.0, palette.glass(fill_alpha));
    for dy in [-5.0, 0.0, 5.0] {
        let y = rect.center().y + dy;
        ui.painter().line_segment(
            [
                egui::pos2(rect.center().x - 7.5, y),
                egui::pos2(rect.center().x + 7.5, y),
            ],
            Stroke::new(1.75, color),
        );
    }
    focus_ring(ui, &response, rect, 16.0, palette);
    response
}

/// Sidebar motion adapted from ytm-rs's shell and the Hopscot component showcase.
pub fn sidebar_item(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    collapse_t: f32,
    palette: Palette,
    draw_icon: impl FnOnce(&Ui, Pos2, Color32),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let mut response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let collapsed = collapse_t > 0.5;
    if collapsed {
        response = tooltip(response, label);
    }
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
    let label_alpha = ((1.0 - collapse_t) * 1.5 - 0.5).clamp(0.0, 1.0);
    let slide = 4.0 * hover * (1.0 - collapse_t);
    let fg = lerp(
        palette.text_dim(),
        palette.text(),
        (hover + selection).min(1.0),
    );
    let icon_fg = lerp(fg, palette.accent, selection);
    draw_icon(ui, rect.left_center() + vec2(20.0 + slide, 0.0), icon_fg);
    if label_alpha > 0.01 {
        let text_painter = ui.painter().with_clip_rect(rect);
        let font = if selected {
            theme::semibold(13.5)
        } else {
            theme::regular(13.5)
        };
        text_painter.text(
            rect.left_center() + vec2(42.0 + slide, 0.0),
            Align2::LEFT_CENTER,
            label,
            font,
            fg.gamma_multiply(label_alpha),
        );
    }
    focus_ring(ui, &response, rect, 11.0, palette);
    response
}

/// Primary solid-accent CTA button in the sidebar that collapses cleanly to an icon rail.
pub fn sidebar_cta(
    ui: &mut Ui,
    label: &str,
    glyph: char,
    selected: bool,
    collapse_t: f32,
    palette: Palette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let mut response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    if collapse_t > 0.5 {
        response = tooltip(response, label);
    }
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.15,
    );
    let fill = if response.is_pointer_button_down_on() {
        palette.accent.gamma_multiply(0.84)
    } else if hover > 0.0 || selected {
        palette.accent.gamma_multiply(0.92 + 0.08 * hover)
    } else {
        palette.accent
    };
    ui.painter().rect_filled(rect, 12.0, fill);
    let fg = on_fill(palette.accent);
    let label_alpha = ((1.0 - collapse_t) * 1.5 - 0.5).clamp(0.0, 1.0);
    icon_at(ui, rect.left_center() + vec2(20.0, 0.0), glyph, 16.0, fg);
    if label_alpha > 0.01 {
        ui.painter().with_clip_rect(rect).text(
            rect.left_center() + vec2(42.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            theme::semibold(13.5),
            fg.gamma_multiply(label_alpha),
        );
    }
    focus_ring(ui, &response, rect, 12.0, palette);
    response
}

/// Theme toggle row using the exact `theme-light.svg` / `theme-dark.svg` geometry
/// with a 240 ms rotation and opacity transition on theme change.
pub fn theme_toggle_item(
    ui: &mut Ui,
    light_theme: bool,
    collapse_t: f32,
    palette: Palette,
) -> Response {
    let label = if light_theme {
        "Light theme"
    } else {
        "Dark theme"
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let mut response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    if collapse_t > 0.5 {
        response = tooltip(response, label);
    }
    let hover = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.15,
    );
    let theme_t = theme::anim_bool(ui.ctx(), response.id.with("mode"), light_theme, 0.24);
    ui.painter()
        .rect_filled(rect, 11.0, palette.glass(0.06 * hover));
    if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 11.0, palette.glass(0.12));
    }
    let label_alpha = ((1.0 - collapse_t) * 1.5 - 0.5).clamp(0.0, 1.0);
    let slide = 4.0 * hover * (1.0 - collapse_t);
    let fg = lerp(palette.text_dim(), palette.text(), hover);
    let center = rect.left_center() + vec2(20.0 + slide, 0.0);
    let scale = 18.0 / 24.0;
    let stroke_w = 1.8 * scale;

    let rotate = |p: Pos2, angle: f32| -> Pos2 {
        let v = p - egui::pos2(12.0, 12.0);
        let (s, c) = angle.sin_cos();
        center + vec2(v.x * c - v.y * s, v.x * s + v.y * c) * scale
    };

    if theme_t > 0.01 {
        let alpha = theme_t;
        let angle = (1.0 - theme_t) * -std::f32::consts::FRAC_PI_4;
        let stroke = Stroke::new(stroke_w, fg.gamma_multiply(alpha));
        ui.painter().circle_stroke(center, 4.2 * scale, stroke);
        let rays = [
            (egui::pos2(12.0, 2.75), egui::pos2(12.0, 5.25)),
            (egui::pos2(12.0, 18.75), egui::pos2(12.0, 21.25)),
            (egui::pos2(2.75, 12.0), egui::pos2(5.25, 12.0)),
            (egui::pos2(18.75, 12.0), egui::pos2(21.25, 12.0)),
            (egui::pos2(5.46, 5.46), egui::pos2(7.23, 7.23)),
            (egui::pos2(16.77, 16.77), egui::pos2(18.54, 18.54)),
            (egui::pos2(18.54, 5.46), egui::pos2(16.77, 7.23)),
            (egui::pos2(7.23, 16.77), egui::pos2(5.46, 18.54)),
        ];
        for (a, b) in rays {
            ui.painter()
                .line_segment([rotate(a, angle), rotate(b, angle)], stroke);
        }
    }
    if theme_t < 0.99 {
        let alpha = 1.0 - theme_t;
        let angle = theme_t * std::f32::consts::FRAC_PI_4;
        let stroke = Stroke::new(stroke_w, fg.gamma_multiply(alpha));
        // Exact crescent from theme-dark.svg:
        // Outer arc center (12, 12), r=8.8 from angle(20.7,13.1) clockwise/sweep=1 to (10.9,3.3)
        // Inner arc center (16.45, 7.55), r=7.15 from (10.9,3.3) back to (20.7,13.1)
        let mut pts = Vec::with_capacity(42);
        let outer_start = (13.1_f32 - 12.0).atan2(20.7 - 12.0);
        let outer_end = (3.3_f32 - 12.0).atan2(10.9 - 12.0) + std::f32::consts::TAU;
        for i in 0..=24 {
            let a = egui::lerp(outer_start..=outer_end, i as f32 / 24.0);
            pts.push(rotate(
                egui::pos2(12.0 + 8.8 * a.cos(), 12.0 + 8.8 * a.sin()),
                angle,
            ));
        }
        let inner_c = egui::pos2(16.45, 7.55);
        let inner_start = (3.3_f32 - inner_c.y).atan2(10.9 - inner_c.x);
        let inner_end = (13.1_f32 - inner_c.y).atan2(20.7 - inner_c.x);
        let inner_delta = (inner_end - inner_start).rem_euclid(std::f32::consts::TAU);
        let inner_span = inner_delta - std::f32::consts::TAU;
        for i in 1..16 {
            let a = inner_start + inner_span * (i as f32 / 15.0);
            pts.push(rotate(
                egui::pos2(inner_c.x + 7.15 * a.cos(), inner_c.y + 7.15 * a.sin()),
                angle,
            ));
        }
        ui.painter().add(egui::Shape::closed_line(pts, stroke));
    }
    if label_alpha > 0.01 {
        ui.painter().with_clip_rect(rect).text(
            rect.left_center() + vec2(42.0 + slide, 0.0),
            Align2::LEFT_CENTER,
            label,
            theme::regular(13.5),
            fg.gamma_multiply(label_alpha),
        );
    }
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
    pill_with_hover(ui, label, glyph, primary, palette, None)
}

pub fn destructive_pill(ui: &mut Ui, label: &str, glyph: char, palette: Palette) -> Response {
    pill_with_hover(
        ui,
        label,
        Some(glyph),
        false,
        palette,
        Some(Color32::from_rgb(175, 37, 47)),
    )
}

fn pill_with_hover(
    ui: &mut Ui,
    label: &str,
    glyph: Option<char>,
    primary: bool,
    palette: Palette,
    hover_fill: Option<Color32>,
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
        palette.control(hover)
    };
    let fg = if primary {
        on_fill(palette.accent)
    } else {
        palette.text()
    };
    let (fill, fg) = hover_fill.map_or((fill, fg), |color| {
        (lerp(fill, color, hover), lerp(fg, on_fill(color), hover))
    });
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
            Stroke::new(1.0, palette.control_border()),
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
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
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
    let base = palette.control(hover);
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
    ui.painter().rect_filled(rect, 10.0, palette.field());
    ui.painter().rect_stroke(
        rect,
        10.0,
        Stroke::new(
            1.0,
            lerp(palette.control_border(), palette.secondary_accent(), focus),
        ),
        egui::StrokeKind::Inside,
    );
    response
}

pub fn tooltip(response: Response, message: &str) -> Response {
    // This is ytm-rs `side_tip`, retained with its beside-the-widget popup alignment.
    let mut tip = egui::containers::Tooltip::for_enabled(&response);
    tip.popup = tip.popup.align(egui::RectAlign::RIGHT).gap(8.0);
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

/// Centered segmented pill switcher with smooth sliding active indicator.
pub fn segmented_tabs(
    ui: &mut Ui,
    id_salt: &str,
    selected: usize,
    items: &[(&str, char)],
    palette: Palette,
) -> Option<usize> {
    segmented_tabs_with_icons(
        ui,
        id_salt,
        selected,
        items,
        palette,
        16.0,
        |ui, point, glyph, color| {
            icon_at(ui, point, glyph, 15.0, color);
        },
    )
}

pub fn segmented_tabs_with_icons<Icon: Copy>(
    ui: &mut Ui,
    id_salt: &str,
    selected: usize,
    items: &[(&str, Icon)],
    palette: Palette,
    icon_size: f32,
    mut paint_icon: impl FnMut(&Ui, Pos2, Icon, Color32),
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let tab_w = 128.0;
    let tab_h = 36.0;
    let pad = 4.0;
    let total_w = items.len() as f32 * tab_w + pad * 2.0;
    let total_h = tab_h + pad * 2.0;
    let mut clicked = None;

    ui.vertical_centered(|ui| {
        let (outer_rect, _) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());
        ui.painter().rect(
            outer_rect,
            total_h / 2.0,
            palette.surface(),
            Stroke::new(1.0, palette.glass(0.10)),
            egui::StrokeKind::Inside,
        );

        let anim_pos = theme::ease_out(theme::anim(
            ui.ctx(),
            (id_salt, "pos"),
            selected as f32,
            0.28,
        ));
        let pill_rect = Rect::from_min_size(
            pos2(
                outer_rect.left() + pad + anim_pos * tab_w,
                outer_rect.top() + pad,
            ),
            vec2(tab_w, tab_h),
        );
        ui.painter()
            .rect_filled(pill_rect, tab_h / 2.0, palette.accent);

        for (idx, &(label, glyph)) in items.iter().enumerate() {
            let tab_rect = Rect::from_min_size(
                pos2(
                    outer_rect.left() + pad + idx as f32 * tab_w,
                    outer_rect.top() + pad,
                ),
                vec2(tab_w, tab_h),
            );
            let resp = ui
                .interact(tab_rect, egui::Id::unique((id_salt, idx)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let resp = named(resp, label);
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Tab, true, idx == selected, label)
            });

            let sel_t = theme::anim_bool(
                ui.ctx(),
                egui::Id::unique((id_salt, "sel", idx)),
                idx == selected,
                0.18,
            );
            let hover_t = theme::anim_bool(
                ui.ctx(),
                egui::Id::unique((id_salt, "hov", idx)),
                resp.hovered() && idx != selected,
                0.14,
            );
            if hover_t > 0.01 {
                ui.painter()
                    .rect_filled(tab_rect, tab_h / 2.0, palette.glass(0.06 * hover_t));
            }
            focus_ring(ui, &resp, tab_rect, tab_h / 2.0, palette);

            let inactive_fg = lerp(palette.text_dim(), palette.text(), hover_t);
            let fg = lerp(inactive_fg, on_fill(palette.accent), sel_t);
            let text_galley =
                ui.painter()
                    .layout_no_wrap(label.to_owned(), theme::semibold(13.5), fg);
            let label_offset = icon_size + 7.0;
            let content_w = label_offset + text_galley.size().x;
            let start_x = tab_rect.center().x - content_w / 2.0;
            paint_icon(
                ui,
                pos2(start_x + icon_size / 2.0, tab_rect.center().y),
                glyph,
                fg,
            );
            ui.painter().galley(
                pos2(
                    start_x + label_offset,
                    tab_rect.center().y - text_galley.size().y / 2.0,
                ),
                text_galley,
                fg,
            );

            if resp.clicked() {
                clicked = Some(idx);
            }
        }
    });

    clicked
}

/// Read-only 6-digit code display in a 3 – 3 tile layout with smooth staggered reveal.
pub fn digit_tiles_readonly(ui: &mut Ui, code: &str, palette: Palette) {
    let chars: Vec<char> = code.chars().take(6).collect();
    let has_code = !chars.is_empty();
    let tile_w = 56.0;
    let tile_h = 64.0;
    let gap = 8.0;
    let dash_w = 20.0;
    let total_w = 6.0 * tile_w + 4.0 * gap + dash_w + 2.0 * gap;

    let now = std::time::Instant::now();
    let anim_id = egui::Id::unique("digit-tiles-reveal");
    let (last_code, started_at): (String, std::time::Instant) = ui
        .ctx()
        .data(|d| d.get_temp(anim_id))
        .unwrap_or_else(|| (String::new(), now));
    let started_at = if last_code != code {
        ui.ctx()
            .data_mut(|d| d.insert_temp(anim_id, (code.to_owned(), now)));
        now
    } else {
        started_at
    };

    ui.vertical_centered(|ui| {
        let (row_rect, _) = ui.allocate_exact_size(vec2(total_w, tile_h), Sense::hover());
        let mut x = row_rect.left();
        for i in 0..6 {
            if i == 3 {
                let dash_rect = Rect::from_min_size(pos2(x, row_rect.top()), vec2(dash_w, tile_h));
                ui.painter().text(
                    dash_rect.center(),
                    Align2::CENTER_CENTER,
                    "–",
                    theme::semibold(18.0),
                    palette.text_faint(),
                );
                x += dash_w + gap;
            }
            let rect = Rect::from_min_size(pos2(x, row_rect.top()), vec2(tile_w, tile_h));
            ui.painter().rect(
                rect,
                14.0,
                palette.inset(),
                Stroke::new(1.0, palette.glass(0.10)),
                egui::StrokeKind::Inside,
            );
            let ch = chars.get(i).copied().unwrap_or('·');
            let elapsed = now.saturating_duration_since(started_at).as_secs_f64();
            let delay = i as f64 * 0.03;
            let raw = if has_code && !theme::reduced_motion(ui.ctx()) {
                ((elapsed - delay) / 0.22).clamp(0.0, 1.0) as f32
            } else {
                1.0
            };
            if has_code && raw < 1.0 {
                ui.ctx().request_repaint();
            }
            let t = theme::ease_out(raw);
            let fg = if has_code {
                palette.text().gamma_multiply(t)
            } else {
                palette.text_faint()
            };
            let y_shift = if has_code { 4.0 * (1.0 - t) } else { 0.0 };
            ui.painter().text(
                rect.center() + vec2(0.0, y_shift),
                Align2::CENTER_CENTER,
                ch.to_string(),
                theme::bold(24.0),
                fg,
            );
            x += tile_w + gap;
        }
    });
}

/// Extracts 6 ASCII digits from pasted/typed text if present.
pub fn parse_otp_paste(input: &str) -> Option<[String; 6]> {
    let digits: Vec<char> = input.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 2 {
        return None;
    }
    let mut out = std::array::from_fn(|_| String::new());
    for (slot, ch) in out.iter_mut().zip(digits.into_iter().take(6)) {
        slot.push(ch);
    }
    Some(out)
}

/// Interactive 6-digit OTP input tiles (3 – 3) with auto-advance, backspace nav, and paste.
/// Returns `true` if Enter was pressed in any tile.
pub fn otp_digit_inputs(
    ui: &mut Ui,
    id_salt: &str,
    digits: &mut [String; 6],
    palette: Palette,
) -> bool {
    let tile_w = 56.0;
    let tile_h = 64.0;
    let gap = 8.0;
    let dash_w = 20.0;
    let total_w = 6.0 * tile_w + 4.0 * gap + dash_w + 2.0 * gap;
    let ids: [egui::Id; 6] = std::array::from_fn(|i| egui::Id::unique((id_salt, i)));
    let mut submit = false;
    let mut next_focus = None;

    ui.vertical_centered(|ui| {
        let (row_rect, _) = ui.allocate_exact_size(vec2(total_w, tile_h), Sense::hover());
        let mut x = row_rect.left();
        for i in 0..6 {
            if i == 3 {
                let dash_rect = Rect::from_min_size(pos2(x, row_rect.top()), vec2(dash_w, tile_h));
                ui.painter().text(
                    dash_rect.center(),
                    Align2::CENTER_CENTER,
                    "–",
                    theme::semibold(18.0),
                    palette.text_faint(),
                );
                x += dash_w + gap;
            }
            let rect = Rect::from_min_size(pos2(x, row_rect.top()), vec2(tile_w, tile_h));
            let was_empty = digits[i].is_empty();
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
            ));
            let focused = child.ctx().memory(|m| m.has_focus(ids[i]));
            child.painter().rect(
                rect,
                14.0,
                palette.inset(),
                Stroke::new(
                    if focused { 1.5 } else { 1.0 },
                    if focused {
                        palette.accent
                    } else {
                        palette.glass(0.10)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let resp = child.add(
                egui::TextEdit::singleline(&mut digits[i])
                    .id(ids[i])
                    .frame(egui::Frame::NONE)
                    .align(Align2::CENTER_CENTER)
                    .font(theme::bold(24.0))
                    .text_color(palette.text())
                    .desired_width(tile_w - 8.0),
            );
            if resp.changed() {
                if let Some(pasted) = parse_otp_paste(&digits[i]) {
                    let filled = pasted.iter().filter(|s| !s.is_empty()).count();
                    for (idx, val) in pasted.into_iter().enumerate() {
                        if !val.is_empty() && i + idx < 6 {
                            digits[i + idx] = val;
                        }
                    }
                    let next = (i + filled).min(5);
                    next_focus = Some(ids[next]);
                } else {
                    let clean: String = digits[i]
                        .chars()
                        .filter(|c| c.is_ascii_digit())
                        .take(1)
                        .collect();
                    digits[i] = clean;
                    if !digits[i].is_empty() && i < 5 {
                        next_focus = Some(ids[i + 1]);
                    }
                }
            }
            if resp.has_focus() {
                if was_empty && ui.input(|inp| inp.key_pressed(egui::Key::Backspace)) && i > 0 {
                    digits[i - 1].clear();
                    next_focus = Some(ids[i - 1]);
                }
                if ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
            }
            x += tile_w + gap;
        }
    });

    // Move focus after drawing every tile so siblings cannot replay this frame's input.
    if let Some(id) = next_focus {
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
    }
    submit
}

#[cfg(test)]
mod tests {
    use super::{Palette, otp_digit_inputs, parse_otp_paste};

    #[test]
    fn otp_keyboard_event_is_applied_once_per_frame() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let palette = Palette::hopscot(true);
        let mut digits: [String; 6] = Default::default();
        let render = |digits: &mut [String; 6], events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    otp_digit_inputs(ui, "test-otp", digits, palette);
                },
            );
            output.textures_delta.clear();
        };
        render(&mut digits, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique(("test-otp", 0))));
        render(&mut digits, vec![egui::Event::Text("4".into())]);
        assert_eq!(digits.concat(), "4");
        render(&mut digits, vec![egui::Event::Text("8".into())]);
        assert_eq!(digits.concat(), "48");
        render(
            &mut digits,
            vec![egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(digits.concat(), "4");
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique(("test-otp", 0))));
        digits[0].clear();
        render(&mut digits, vec![egui::Event::Paste("482 - 917".into())]);
        assert_eq!(digits.concat(), "482917");
    }

    #[test]
    fn parse_otp_paste_extracts_six_digits() {
        assert_eq!(
            parse_otp_paste("482 - 917"),
            Some([
                "4".into(),
                "8".into(),
                "2".into(),
                "9".into(),
                "1".into(),
                "7".into(),
            ])
        );
        assert_eq!(parse_otp_paste("4"), None);
    }
}
