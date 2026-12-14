use egui::{
    Align, Align2, Button, CursorIcon, Event, Key, MouseWheelSource, MouseWheelUnit, Painter,
    PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, TouchPhase, Ui, Vec2, pos2, vec2,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};
use lan_mouse_ipc::Position;

use crate::arrangement::Placement;

const TILE: Vec2 = vec2(168.0, 95.0);
const SPACING: Vec2 = vec2(28.0, 28.0);
const ZOOM_STEP: f32 = 1.15;

#[derive(Clone, Copy)]
struct Camera {
    pan: Vec2,
    zoom: f32,
}

impl Camera {
    fn fit(canvas: Rect, peers: &[super::Device]) -> Self {
        let extent = peers.iter().fold(TILE / 2.0, |extent, peer| {
            extent.max(center(peer.placement, peer.size()).abs() + peer.size() / 2.0)
        });
        let fit = (canvas.size() - vec2(36.0, 34.0)) / (extent * 2.0);
        Self {
            pan: Vec2::ZERO,
            zoom: fit.x.min(fit.y).clamp(0.35, 1.0),
        }
    }

    fn to_screen(self, canvas: Rect, world: Vec2) -> Pos2 {
        canvas.center() + self.pan + world * self.zoom
    }

    fn to_world(self, canvas: Rect, screen: Pos2) -> Vec2 {
        (screen - self.to_screen(canvas, Vec2::ZERO)) / self.zoom
    }

    fn zoom_at(&mut self, canvas: Rect, anchor: Pos2, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            let world = self.to_world(canvas, anchor);
            self.zoom = (self.zoom * factor).clamp(0.35, 2.5);
            self.pan += anchor - self.to_screen(canvas, world);
        }
    }
}

#[derive(Default)]
pub(super) struct ScreenMap {
    draft: Option<(usize, Placement)>,
    camera: Option<Camera>,
    grab: Option<(usize, Vec2)>,
}

impl ScreenMap {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn placement(&self, i: usize, peer: &super::Device) -> Placement {
        self.draft
            .filter(|(index, _)| *index == i)
            .map_or(peer.placement, |(_, p)| p)
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        peers: &mut [super::Device],
        selected: &mut usize,
        paused: bool,
        multi: bool,
    ) {
        let (canvas, _) = ui.allocate_exact_size(vec2(ui.available_width(), 360.0), Sense::hover());
        let mut map = ui.new_child(egui::UiBuilder::new().id_salt("map").max_rect(canvas));
        map.set_clip_rect(map.clip_rect().intersect(canvas));
        let panning = map
            .interact(canvas, map.scope_id().with("pan"), Sense::drag())
            .on_hover_and_drag_cursor(CursorIcon::Grab);
        let mut camera = self.camera.unwrap_or_else(|| Camera::fit(canvas, peers));
        let hits: Vec<_> = peers
            .iter()
            .enumerate()
            .map(|(i, peer)| {
                let rect = Rect::from_center_size(
                    camera.to_screen(canvas, center(self.placement(i, peer), peer.size())),
                    peer.size() * camera.zoom,
                );
                map.interact(
                    rect.intersect(canvas),
                    map.scope_id().with(("peer", peer.number)),
                    Sense::click_and_drag(),
                )
                .on_hover_and_drag_cursor(CursorIcon::Grab)
            })
            .collect();
        let two_finger = map.input(|i| i.multi_touch());
        if map.rect_contains_pointer(canvas)
            || two_finger.is_some_and(|touch| canvas.contains(touch.start_pos))
        {
            map.input_mut(|input| {
                let mut pan = Vec2::ZERO;
                let mut zoom = input.zoom_delta();
                for event in &input.events {
                    if let Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        phase,
                        source,
                    } = event
                    {
                        if modifiers.ctrl
                            || modifiers.command
                            || matches!(phase, TouchPhase::End | TouchPhase::Cancel)
                        {
                            continue;
                        }
                        if *unit == MouseWheelUnit::Point
                            || matches!(
                                source,
                                MouseWheelSource::Trackpad | MouseWheelSource::Momentum
                            )
                        {
                            pan += *delta;
                        } else if modifiers.shift || delta.x.abs() > delta.y.abs() {
                            pan += vec2(delta.x + delta.y, 0.0) * 32.0;
                        } else if delta.y.fract() != 0.0 {
                            pan += *delta * 32.0;
                        } else {
                            zoom *= ZOOM_STEP.powf(delta.y);
                        }
                    }
                }
                let anchor = if let Some(touch) = two_finger {
                    pan += touch.translation_delta;
                    touch.center_pos
                } else {
                    input.pointer.hover_pos().unwrap_or(canvas.center())
                };
                if pan.is_finite() {
                    camera.pan += pan;
                }
                camera.zoom_at(canvas, anchor, zoom);
                input.smooth_scroll_delta = Vec2::ZERO;
            });
        }

        let mut moving = None;
        if two_finger.is_some() {
            self.grab = None;
        } else {
            camera.pan += panning.drag_delta();
            for (i, hit) in hits.iter().enumerate() {
                let peer = &peers[i];
                let placement = self.placement(i, peer);
                if hit.clicked() || hit.drag_started_by(PointerButton::Primary) {
                    *selected = i;
                }
                if hit.dragged_by(PointerButton::Middle) {
                    camera.pan += hit.drag_delta();
                }
                if hit.drag_started_by(PointerButton::Primary) {
                    self.grab = map
                        .input(|input| input.pointer.press_origin())
                        .map(|press| {
                            (
                                i,
                                camera.to_world(canvas, press) - center(placement, peer.size()),
                            )
                        });
                }
                if let (Some((index, grab)), Some(pointer)) =
                    (self.grab, hit.interact_pointer_pos())
                    && index == i
                {
                    let point = camera.to_world(canvas, pointer) - grab;
                    if hit.drag_stopped_by(PointerButton::Primary) {
                        self.stage(
                            i,
                            peer.placement,
                            Placement::snap(point, TILE, peer.size() + SPACING),
                        );
                        self.grab = None;
                    } else {
                        moving = Some((i, point));
                    }
                }
                if hit.has_focus()
                    && let Some(edge) = map.input(|input| {
                        [
                            (Key::ArrowLeft, Position::Left),
                            (Key::ArrowRight, Position::Right),
                            (Key::ArrowUp, Position::Top),
                            (Key::ArrowDown, Position::Bottom),
                        ]
                        .into_iter()
                        .find_map(|(key, edge)| input.key_pressed(key).then_some(edge))
                    })
                {
                    *selected = i;
                    self.stage(i, peer.placement, Placement { edge, offset: 0.0 });
                }
            }
            if !map.input(|i| i.pointer.primary_down()) {
                self.grab = None;
            }
        }

        let painter = map.painter();
        painter.rect_filled(canvas, theme::SURFACE_RADIUS, p.bg());
        let anchor = camera.to_screen(canvas, Vec2::ZERO);
        let guide = Stroke::new(1.0, p.glass(0.13));
        painter.hline(canvas.x_range().shrink(12.0), anchor.y, guide);
        painter.vline(anchor.x, canvas.y_range().shrink(12.0), guide);
        if multi {
            let secondary =
                Rect::from_center_size(anchor + vec2(37.0, 22.0) * camera.zoom, TILE * camera.zoom);
            painter.rect(secondary, 9, p.sidebar(), guide, StrokeKind::Inside);
        }
        monitor(
            painter,
            Rect::from_center_size(anchor, TILE * camera.zoom),
            camera.zoom,
            "KDE Laptop",
            "192.0.2.10:4242",
            "1920×1080 · Local",
            1,
            false,
            p,
        );
        for (i, peer) in peers.iter().enumerate() {
            let size = peer.size();
            let mut point = center(self.placement(i, peer), size);
            if let Some((index, drag)) = moving
                && i == index
            {
                let snap = Placement::snap(drag, TILE, size + SPACING);
                painter.rect_stroke(
                    Rect::from_center_size(
                        camera.to_screen(canvas, center(snap, size)),
                        size * camera.zoom,
                    ),
                    9,
                    Stroke::new(1.5, p.text_dim()),
                    StrokeKind::Inside,
                );
                point = drag;
            }
            let rect = Rect::from_center_size(camera.to_screen(canvas, point), size * camera.zoom);
            monitor(
                painter,
                rect,
                camera.zoom,
                peer.name(),
                &peer.endpoint(),
                &format!("{} · {}", peer.resolution.label(), peer.status(paused)),
                peer.number,
                i == *selected,
                p,
            );
            widgets::focus_ring(&map, &hits[i], rect, 9.0, p);
        }

        let toolbar = Rect::from_min_size(
            pos2(canvas.right() - 116.0, canvas.bottom() - 44.0),
            vec2(106.0, 36.0),
        );
        painter.rect(toolbar, 8, p.surface(), guide, StrokeKind::Inside);
        for (index, (tooltip, zoom)) in [
            ("Zoom out", Some(ZOOM_STEP.recip())),
            ("Zoom in", Some(ZOOM_STEP)),
            ("Reset view", None),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect::from_min_size(
                toolbar.min + vec2(4.0 + 33.0 * index as f32, 4.0),
                vec2(32.0, 28.0),
            );
            let hit = widgets::named(
                map.interact(rect, map.scope_id().with(("camera", index)), Sense::click()),
                tooltip,
            )
            .on_hover_text(tooltip)
            .on_hover_cursor(CursorIcon::PointingHand);
            if hit.hovered() {
                painter.rect_filled(rect, 6, p.glass(0.10));
            }
            if index == 2 {
                widgets::icon_at(&map, rect.center(), theme::glyph::REPEAT, 16.0, p.text());
            } else {
                let c = rect.center();
                let pen = Stroke::new(1.4, p.text());
                painter.circle_stroke(c - vec2(1.0, 1.0), 5.0, pen);
                painter.line_segment([c + vec2(2.5, 2.5), c + vec2(6.0, 6.0)], pen);
                painter.line_segment([c - vec2(3.5, 1.0), c + vec2(1.5, -1.0)], pen);
                if index == 1 {
                    painter.line_segment([c - vec2(1.0, 3.5), c + vec2(-1.0, 1.5)], pen);
                }
            }
            widgets::focus_ring(&map, &hit, rect, 6.0, p);
            if hit.clicked() {
                if let Some(zoom) = zoom {
                    camera.zoom_at(canvas, canvas.center(), zoom);
                } else {
                    camera = Camera::fit(canvas, peers);
                }
                map.ctx().request_repaint();
            }
        }
        self.camera = Some(camera);

        ui.add_space(9.0);
        if let Some(peer) = peers.get_mut(*selected) {
            let mut edit = self.placement(*selected, peer);
            let original = edit;
            ui.horizontal_wrapped(|ui| {
                ui.label("Edge");
                egui::ComboBox::from_id_salt("edge")
                    .width(72.0)
                    .selected_text(edge_label(edit.edge))
                    .show_ui(ui, |ui| {
                        for edge in [
                            Position::Left,
                            Position::Right,
                            Position::Top,
                            Position::Bottom,
                        ] {
                            ui.selectable_value(&mut edit.edge, edge, edge_label(edge));
                        }
                    });
                ui.label("Alignment");
                ui.add(egui::Slider::new(&mut edit.offset, -1.0..=1.0).show_value(false));
                ui.monospace(format!("{:+.0}%", edit.offset * 100.0));
                if ui.button("Center").clicked() {
                    edit.offset = 0.0;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Display resolution");
                if egui::ComboBox::from_id_salt("resolution")
                    .selected_text(peer.resolution.label())
                    .show_ui(ui, |ui| {
                        [
                            (1280, 720),
                            (1920, 1080),
                            (1920, 1200),
                            (2560, 1440),
                            (3840, 2160),
                        ]
                        .into_iter()
                        .any(|(width, height)| {
                            let res = crate::arrangement::Resolution { width, height };
                            ui.selectable_value(&mut peer.resolution, res, res.label())
                                .changed()
                        })
                    })
                    .inner
                    .unwrap_or(false)
                {
                    self.camera = None;
                }
            });
            if edit != original {
                self.stage(*selected, peer.placement, edit);
            }
        }
        if let Some((i, draft)) = self.draft {
            let occupied = peers
                .iter()
                .enumerate()
                .find(|(index, peer)| i != *index && peer.placement.edge == draft.edge)
                .map(|(_, peer)| peer.name().to_owned());
            ui.horizontal_wrapped(|ui| {
                ui.label(occupied.as_deref().map_or_else(
                    || "Unsaved layout change".into(),
                    |name| format!("{name} already uses this edge."),
                ));
                if ui
                    .add_enabled(occupied.is_none(), Button::new("Apply layout"))
                    .clicked()
                {
                    if let Some(peer) = peers.get_mut(i) {
                        peer.placement = draft;
                    }
                    self.draft = None;
                }
                if ui.button("Revert").clicked() {
                    self.draft = None;
                }
            });
        }
    }

    fn stage(&mut self, index: usize, original: Placement, next: Placement) {
        self.draft = (next != original).then_some((index, next));
    }
}

fn center(placement: Placement, size: Vec2) -> Vec2 {
    placement.center(TILE, size + SPACING)
}

fn edge_label(edge: Position) -> &'static str {
    match edge {
        Position::Left => "Left",
        Position::Right => "Right",
        Position::Top => "Top",
        Position::Bottom => "Bottom",
    }
}

#[expect(clippy::too_many_arguments)]
fn monitor(
    painter: &Painter,
    rect: Rect,
    zoom: f32,
    name: &str,
    endpoint: &str,
    status: &str,
    number: usize,
    selected: bool,
    p: Palette,
) {
    let painter = painter.with_clip_rect(rect);
    painter.rect(
        rect,
        9,
        p.surface(),
        Stroke::new(
            if selected { 2.0 } else { 1.0 },
            if selected { p.accent } else { p.glass(0.18) },
        ),
        StrokeKind::Inside,
    );
    let badge = rect.min + vec2(11.0, 11.0);
    painter.circle_filled(badge, 7.0, p.sidebar());
    painter.text(
        badge,
        Align2::CENTER_CENTER,
        number,
        theme::semibold(9.0),
        p.text(),
    );
    let color = if status.ends_with("Connected") {
        egui::Color32::from_rgb(35, 120, 71)
    } else {
        p.text_dim()
    };
    painter.circle_filled(pos2(rect.right() - 10.0, rect.top() + 10.0), 3.0, color);
    let mut layout = egui::text::LayoutJob::simple(
        name.to_owned(),
        theme::bold((15.0 * zoom).clamp(9.0, 21.0)),
        p.text(),
        (rect.width() - 14.0).max(1.0),
    );
    layout.wrap.max_rows = 1;
    layout.wrap.break_anywhere = true;
    layout.halign = Align::Center;
    let title = painter.layout_job(layout);
    painter.galley(rect.center() - vec2(0.0, 21.0 * zoom), title, p.text());
    let details = theme::regular((10.0 * zoom).clamp(7.0, 15.0));
    for (line, y) in [(endpoint, 5.0), (status, 22.0)] {
        painter.text(
            rect.center() + vec2(0.0, y * zoom),
            Align2::CENTER_CENTER,
            line,
            details.clone(),
            p.text_dim(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_centers_local_and_zoom_keeps_pointer_anchor() {
        let canvas = Rect::from_min_size(pos2(10.0, 10.0), vec2(720.0, 360.0));
        let mut camera = Camera::fit(canvas, &[]);
        assert_eq!(camera.to_screen(canvas, Vec2::ZERO), canvas.center());
        let anchor = pos2(243.0, 191.0);
        let world = camera.to_world(canvas, anchor);
        camera.zoom_at(canvas, anchor, 1.5);
        assert!((camera.to_screen(canvas, world) - anchor).length() < 0.01);
    }
}
