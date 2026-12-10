use std::{cell::Cell, rc::Rc};

use gtk::{DrawingArea, GestureDrag, cairo, gio, prelude::*};
use lan_mouse_ipc::{ClientHandle, Position};

use crate::client_object::ClientObject;

const LOCAL_WIDTH: f64 = 136.0;
const LOCAL_HEIGHT: f64 = 82.0;
const PEER_WIDTH: f64 = 78.0;
const PEER_HEIGHT: f64 = 48.0;
const GAP: f64 = 12.0;

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn contains(self, x: f64, y: f64) -> bool {
        (self.x..=self.x + self.w).contains(&x) && (self.y..=self.y + self.h).contains(&y)
    }
}

pub fn setup(
    area: &DrawingArea,
    clients: gio::ListStore,
    on_arrangement: impl Fn(ClientHandle, Position, Position, f32) + 'static,
) {
    area.set_content_width(440);
    area.set_content_height(216);
    area.set_tooltip_text(Some(
        "Drag a peer to an edge. Use its position and alignment controls for keyboard access.",
    ));

    let drag_state = Rc::new(Cell::new(
        None::<(ClientHandle, Position, Rect, Position, f64)>,
    ));
    let draw_state = drag_state.clone();
    let draw_clients = clients.clone();
    area.set_draw_func(move |_, context, width, height| {
        let preview = draw_state
            .get()
            .map(|(handle, _, _, edge, offset)| (handle, edge, offset));
        draw(context, width as f64, height as f64, &draw_clients, preview);
    });

    let drag = GestureDrag::new();
    let begin_clients = clients.clone();
    let begin_state = drag_state.clone();
    drag.connect_drag_begin(move |gesture, x, y| {
        let Some(area) = gesture.widget() else { return };
        let local = local_rect(area.width() as f64, area.height() as f64);
        let found = begin_clients
            .iter::<ClientObject>()
            .filter_map(Result::ok)
            .filter_map(|client| {
                let data = client.get_data();
                let edge = data.position.parse::<Position>().ok()?;
                let peer = peer_rect(local, edge, data.offset);
                peer.contains(x, y)
                    .then_some((data.handle, edge, peer, edge, data.offset))
            })
            .last();
        begin_state.set(found);
    });

    let update_state = drag_state.clone();
    drag.connect_drag_update(move |gesture, dx, dy| {
        let Some((handle, original, peer, _, _)) = update_state.get() else {
            return;
        };
        let Some(area) = gesture.widget() else { return };
        let local = local_rect(area.width() as f64, area.height() as f64);
        let (edge, offset) = snap(local, peer, dx, dy);
        update_state.set(Some((handle, original, peer, edge, offset)));
        area.queue_draw();
    });
    let end_state = drag_state;
    drag.connect_drag_end(move |gesture, dx, dy| {
        if let Some(area) = gesture.widget() {
            if let Some((handle, original, peer, _, _)) = end_state.take() {
                let local = local_rect(area.width() as f64, area.height() as f64);
                let (edge, offset) = snap(local, peer, dx, dy);
                if dx != 0.0 || dy != 0.0 {
                    on_arrangement(handle, original, edge, offset as f32);
                }
            }
            area.queue_draw();
        }
    });
    area.add_controller(drag);
}

fn snap(local: Rect, peer: Rect, dx: f64, dy: f64) -> (Position, f64) {
    let x = (peer.x + peer.w / 2.0 + dx - local.x - local.w / 2.0)
        / (local.w / 2.0 + GAP + PEER_WIDTH / 2.0);
    let y = (peer.y + peer.h / 2.0 + dy - local.y - local.h / 2.0)
        / (local.h / 2.0 + GAP + PEER_HEIGHT / 2.0);
    let (edge, offset) = if x.abs() >= y.abs() {
        (
            if x < 0.0 {
                Position::Left
            } else {
                Position::Right
            },
            y * (local.h / 2.0 + GAP + PEER_HEIGHT / 2.0) / (local.h / 2.0),
        )
    } else {
        (
            if y < 0.0 {
                Position::Top
            } else {
                Position::Bottom
            },
            x * (local.w / 2.0 + GAP + PEER_WIDTH / 2.0) / (local.w / 2.0),
        )
    };
    (edge, offset.clamp(-1.0, 1.0))
}

fn local_rect(width: f64, height: f64) -> Rect {
    Rect {
        x: (width - LOCAL_WIDTH) / 2.0,
        y: (height - LOCAL_HEIGHT) / 2.0,
        w: LOCAL_WIDTH,
        h: LOCAL_HEIGHT,
    }
}

fn peer_rect(local: Rect, position: Position, offset: f64) -> Rect {
    let center_x = local.x + local.w / 2.0;
    let center_y = local.y + local.h / 2.0;
    match position {
        Position::Left => Rect {
            x: local.x - PEER_WIDTH - GAP,
            y: center_y - PEER_HEIGHT / 2.0 + offset * (local.h / 2.0),
            w: PEER_WIDTH,
            h: PEER_HEIGHT,
        },
        Position::Right => Rect {
            x: local.x + local.w + GAP,
            y: center_y - PEER_HEIGHT / 2.0 + offset * (local.h / 2.0),
            w: PEER_WIDTH,
            h: PEER_HEIGHT,
        },
        Position::Top => Rect {
            x: center_x - PEER_WIDTH / 2.0 + offset * (local.w / 2.0),
            y: local.y - PEER_HEIGHT - GAP,
            w: PEER_WIDTH,
            h: PEER_HEIGHT,
        },
        Position::Bottom => Rect {
            x: center_x - PEER_WIDTH / 2.0 + offset * (local.w / 2.0),
            y: local.y + local.h + GAP,
            w: PEER_WIDTH,
            h: PEER_HEIGHT,
        },
    }
}

fn draw(
    context: &cairo::Context,
    width: f64,
    height: f64,
    clients: &gio::ListStore,
    preview: Option<(ClientHandle, Position, f64)>,
) {
    context.set_source_rgb(0.94, 0.95, 0.96);
    let _ = context.paint();

    let local = local_rect(width, height);
    for client in clients.iter::<ClientObject>().filter_map(Result::ok) {
        let data = client.get_data();
        let (edge, offset) = match preview {
            Some((handle, edge, offset)) if handle == data.handle => (edge, offset),
            _ => (
                data.position.parse().unwrap_or(Position::Right),
                data.offset,
            ),
        };
        draw_screen(
            context,
            peer_rect(local, edge, offset),
            data.hostname.as_deref().unwrap_or("Peer"),
            data.active,
        );
    }
    draw_screen(context, local, "This computer", true);
}

fn draw_screen(context: &cairo::Context, rect: Rect, label: &str, active: bool) {
    context.set_source_rgb(1.0, 1.0, 1.0);
    context.rectangle(rect.x, rect.y, rect.w, rect.h);
    let _ = context.fill_preserve();
    if active {
        context.set_source_rgb(0.23, 0.48, 0.72);
    } else {
        context.set_source_rgb(0.48, 0.51, 0.54);
    }
    context.set_line_width(2.0);
    let _ = context.stroke();

    context.set_source_rgb(0.13, 0.15, 0.17);
    context.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    context.set_font_size(11.0);
    let label = if label.chars().count() > 13 {
        format!("{}…", label.chars().take(12).collect::<String>())
    } else {
        label.to_owned()
    };
    if let Ok(extents) = context.text_extents(&label) {
        let x = rect.x + (rect.w - extents.width()) / 2.0;
        let y = rect.y + rect.h / 2.0 + 4.0;
        let _ = context.move_to(x, y);
        let _ = context.show_text(&label);
    }
}
