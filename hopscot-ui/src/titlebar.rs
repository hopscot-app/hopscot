//! Frameless custom title bar adapted from ytm-rs `src/ui/titlebar.rs`.
//!
//! Draws a curved top-right notch with Minimize, Maximize/Restore, and Close controls,
//! a top drag strip (double-click to maximize), and 8-way window edge resize handles.

use egui::{
    Color32, CursorIcon, Id, LayerId, Order, Rect, ResizeDirection, Sense, Stroke, Ui, Vec2,
    ViewportCommand, pos2, vec2,
};
use hopscot_ui::{theme, widgets};

const NOTCH_H: f32 = 32.0;
const NOTCH_BUTTON: Vec2 = vec2(30.0, 24.0);
const NOTCH_TOP: f32 = 3.0;
const NOTCH_GAP: f32 = 2.0;
const NOTCH_PAD_EDGE: f32 = 4.0;
const NOTCH_PAD_IN: f32 = 8.0;
const NOTCH_FLARE: f32 = 8.0;
const BUTTONS_W: f32 = 3.0 * NOTCH_BUTTON.x + 2.0 * NOTCH_GAP;
pub(crate) const DRAG_STRIP_H: f32 = 36.0;
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

fn notch_rect(ctx: &egui::Context) -> Rect {
    let s = ctx.content_rect();
    let px = 1.0 / ctx.pixels_per_point();
    let snap = |x: f32| (x / px).round() * px;
    let w = NOTCH_PAD_EDGE + BUTTONS_W + NOTCH_PAD_IN;
    Rect::from_min_max(
        pos2(snap(s.right() - w), s.top()),
        pos2(s.right(), snap(s.top() + NOTCH_H)),
    )
}

fn paint_notch(painter: &egui::Painter, body: Rect, palette: theme::Palette, maximized: bool) {
    let fill = if palette.light {
        Color32::from_rgba_unmultiplied(255, 255, 255, 160)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 110)
    };
    let corner = egui::CornerRadius {
        sw: theme::SURFACE_RADIUS,
        ne: if maximized { 0 } else { theme::SURFACE_RADIUS },
        ..Default::default()
    };
    painter.rect_filled(body, corner, fill);

    let px = 1.0 / painter.ctx().pixels_per_point();
    let k = body.left_top();
    let c = pos2(body.left() - NOTCH_FLARE, body.top() + NOTCH_FLARE);
    let from = -std::f32::consts::FRAC_PI_2;
    let to = 0.0_f32;
    let clear = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(k, fill);
    const N: u32 = 12;
    for i in 0..=N {
        let a = from + (to - from) * i as f32 / N as f32;
        let dir = vec2(a.cos(), a.sin());
        mesh.colored_vertex(c + dir * (NOTCH_FLARE + px / 2.0), fill);
        mesh.colored_vertex(c + dir * (NOTCH_FLARE - px / 2.0), clear);
    }
    for i in 0..N {
        let (s0, t0, s1, t1) = (1 + 2 * i, 2 + 2 * i, 3 + 2 * i, 4 + 2 * i);
        mesh.add_triangle(0, s0, s1);
        mesh.add_triangle(s0, t0, s1);
        mesh.add_triangle(t0, t1, s1);
    }
    painter.add(mesh);
}

fn notch_button(
    ui: &mut Ui,
    kind: WindowAction,
    name: &str,
    palette: theme::Palette,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(NOTCH_BUTTON, Sense::click());
    let resp = widgets::named(resp, name)
        .on_hover_text(name)
        .on_hover_cursor(CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.0 {
        let fill = if kind == WindowAction::Close {
            Color32::from_rgb(218, 62, 62).gamma_multiply(if resp.is_pointer_button_down_on() {
                0.85
            } else {
                0.75 * h
            })
        } else {
            palette.glass(if resp.is_pointer_button_down_on() {
                0.20
            } else {
                0.14 * h
            })
        };
        ui.painter().rect_filled(r, 7.0, fill);
    }
    widgets::focus_ring(ui, &resp, r, 7.0, palette);
    let fg = if kind == WindowAction::Close && h > 0.5 {
        Color32::WHITE
    } else {
        widgets::lerp(palette.text_dim(), palette.text(), h)
    };
    let c = r.center();
    let stroke = Stroke::new(1.35, fg);
    match kind {
        WindowAction::Minimize => {
            ui.painter().line_segment(
                [pos2(c.x - 5.0, c.y + 0.5), pos2(c.x + 5.0, c.y + 0.5)],
                stroke,
            );
        }
        WindowAction::Maximize => {
            if maximized(ui.ctx()) {
                let back = Rect::from_center_size(c + vec2(1.5, -1.5), vec2(7.0, 7.0));
                let front = Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(7.0, 7.0));
                ui.painter()
                    .rect_stroke(back, 1.5, stroke, egui::StrokeKind::Inside);
                ui.painter().rect_filled(front, 1.5, palette.bg());
                ui.painter()
                    .rect_stroke(front, 1.5, stroke, egui::StrokeKind::Inside);
            } else {
                let box_rect = Rect::from_center_size(c, vec2(8.5, 8.5));
                ui.painter()
                    .rect_stroke(box_rect, 1.5, stroke, egui::StrokeKind::Inside);
            }
        }
        WindowAction::Close => {
            ui.painter().line_segment(
                [pos2(c.x - 4.2, c.y - 4.2), pos2(c.x + 4.2, c.y + 4.2)],
                stroke,
            );
            ui.painter().line_segment(
                [pos2(c.x + 4.2, c.y - 4.2), pos2(c.x - 4.2, c.y + 4.2)],
                stroke,
            );
        }
    }
    resp
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowAction {
    Minimize,
    Maximize,
    Close,
}

/// Top-strip drag area (double-click maximizes/restores). Call before foreground controls.
pub fn drag_strip(ui: &mut Ui, ctx: &egui::Context, _frame: &eframe::Frame) {
    let s = ctx.content_rect();
    let notch = notch_rect(ctx);
    let strip = Rect::from_min_max(
        pos2(
            s.left() + 84.0,
            s.top() + if maximized(ctx) { 0.0 } else { EDGE },
        ),
        pos2(
            (notch.left() - NOTCH_FLARE).max(s.left() + 84.0),
            s.top() + DRAG_STRIP_H,
        ),
    );
    let resp = ui.interact(strip, Id::unique("titlebar-drag"), Sense::click_and_drag());
    if resp.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized(ctx)));
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        #[cfg(target_os = "windows")]
        if start_windows_drag(_frame) {
            if let Some(pos) = resp.interact_pointer_pos() {
                ctx.data_mut(|data| data.insert_temp(Id::unique("titlebar-native-drag"), pos));
                ctx.request_repaint();
            }
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

#[cfg(target_os = "windows")]
pub fn release_drag_button(ctx: &egui::Context, raw: &mut egui::RawInput) {
    // The native move loop owns button-up. End egui's drag before it handles more input.
    if let Some(pos) = ctx.data_mut(|data| data.remove_temp(Id::unique("titlebar-native-drag"))) {
        raw.events.insert(
            0,
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: ctx.input(|input| input.modifiers),
            },
        );
    }
}

#[cfg(target_os = "windows")]
fn start_windows_drag(frame: &eframe::Frame) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT},
        UI::{
            Input::KeyboardAndMouse::ReleaseCapture,
            WindowsAndMessaging::{GetCursorPos, HTCAPTION, PostMessageW, WM_NCLBUTTONDOWN},
        },
    };

    let Ok(handle) = frame.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: called on the UI thread with a live handle to this frame's own HWND.
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return false;
        }
        // winit 0.30 passes a pointer here. WM_NCLBUTTONDOWN expects two packed coordinates.
        let screen_point = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
        ReleaseCapture();
        PostMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            HTCAPTION as usize,
            screen_point as isize,
        ) != 0
    }
}

/// Draw the custom notch window controls and 8-way resize edges.
/// Returns `true` when the close button is clicked.
pub fn draw(ui: &mut Ui, ctx: &egui::Context, palette: theme::Palette) -> bool {
    if !maximized(ctx) {
        resize_edges(ui, ctx);
    }
    let body = notch_rect(ctx);
    let layer = LayerId::new(Order::Foreground, Id::unique("window-notch"));
    let painter = ctx.layer_painter(layer);
    paint_notch(&painter, body, palette, maximized(ctx));

    let buttons_rect = Rect::from_min_max(
        pos2(body.left() + NOTCH_PAD_IN, body.top() + NOTCH_TOP),
        pos2(
            body.right() - NOTCH_PAD_EDGE,
            body.top() + NOTCH_TOP + NOTCH_BUTTON.y,
        ),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .layer_id(layer)
            .max_rect(buttons_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = NOTCH_GAP;
    if notch_button(&mut child, WindowAction::Minimize, "Minimize", palette).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    let max_label = if maximized(ctx) {
        "Restore"
    } else {
        "Maximize"
    };
    if notch_button(&mut child, WindowAction::Maximize, max_label, palette).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized(ctx)));
    }
    notch_button(&mut child, WindowAction::Close, "Close", palette).clicked()
}

fn resize_edges(ui: &mut Ui, ctx: &egui::Context) {
    let s = ctx.content_rect();
    let handles = [
        (
            "nw",
            Rect::from_min_max(s.min, pos2(s.left() + CORNER, s.top() + CORNER)),
            ResizeDirection::NorthWest,
            CursorIcon::ResizeNwSe,
        ),
        (
            "ne",
            Rect::from_min_max(
                pos2(s.right() - CORNER, s.top()),
                pos2(s.right(), s.top() + CORNER),
            ),
            ResizeDirection::NorthEast,
            CursorIcon::ResizeNeSw,
        ),
        (
            "sw",
            Rect::from_min_max(
                pos2(s.left(), s.bottom() - CORNER),
                pos2(s.left() + CORNER, s.bottom()),
            ),
            ResizeDirection::SouthWest,
            CursorIcon::ResizeNeSw,
        ),
        (
            "se",
            Rect::from_min_max(pos2(s.right() - CORNER, s.bottom() - CORNER), s.max),
            ResizeDirection::SouthEast,
            CursorIcon::ResizeNwSe,
        ),
        (
            "n",
            Rect::from_min_max(
                pos2(s.left() + CORNER, s.top()),
                pos2(s.right() - CORNER, s.top() + EDGE),
            ),
            ResizeDirection::North,
            CursorIcon::ResizeVertical,
        ),
        (
            "s",
            Rect::from_min_max(
                pos2(s.left() + CORNER, s.bottom() - EDGE),
                pos2(s.right() - CORNER, s.bottom()),
            ),
            ResizeDirection::South,
            CursorIcon::ResizeVertical,
        ),
        (
            "w",
            Rect::from_min_max(
                pos2(s.left(), s.top() + CORNER),
                pos2(s.left() + EDGE, s.bottom() - CORNER),
            ),
            ResizeDirection::West,
            CursorIcon::ResizeHorizontal,
        ),
        (
            "e",
            Rect::from_min_max(
                pos2(s.right() - EDGE, s.top() + CORNER),
                pos2(s.right(), s.bottom() - CORNER),
            ),
            ResizeDirection::East,
            CursorIcon::ResizeHorizontal,
        ),
    ];
    for (name, rect, dir, cursor) in handles {
        let resp = ui
            .interact(rect, Id::unique(("resize", name)), Sense::drag())
            .on_hover_cursor(cursor);
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titlebar_drag_emits_a_single_native_move_command() {
        let ctx = egui::Context::default();
        let frame = eframe::Frame::_new_kittest();
        let render = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 650.0))),
                    events,
                    ..Default::default()
                },
                |ui| drag_strip(ui, &ctx, &frame),
            );
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter(|command| matches!(command, ViewportCommand::StartDrag))
                .count()
        };
        let pos = pos2(350.0, 20.0);
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(render(vec![egui::Event::PointerMoved(pos)]), 0);
        assert_eq!(render(vec![press]), 0);
        assert_eq!(
            render(vec![egui::Event::PointerMoved(pos + vec2(30.0, 0.0))]),
            1
        );
        assert_eq!(
            render(vec![egui::Event::PointerMoved(pos + vec2(60.0, 0.0))]),
            0
        );
    }
}
