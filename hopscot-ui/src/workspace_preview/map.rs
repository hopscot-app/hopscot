use egui::{
    Align, Align2, Color32, CursorIcon, Key, Painter, PointerButton, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};
use lan_mouse_ipc::Position;

use super::icons::{IconCache, IconKind};
use crate::arrangement::Placement;

const TILE: Vec2 = vec2(168.0, 95.0);
pub(super) const MIN_CANVAS_HEIGHT: f32 = 574.0;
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
            self.zoom = (self.zoom * factor).clamp(0.15, 2.5);
            self.pan += anchor - self.to_screen(canvas, world);
        }
    }
}

pub(super) enum ZoomAction {
    Scale(f32),
    Reset,
}

pub(super) fn zoom_controls(ui: &mut Ui, p: Palette) -> Option<ZoomAction> {
    let (zoom_panel, _) = ui.allocate_exact_size(vec2(100.0, 34.0), Sense::hover());
    let painter = ui.painter();
    painter.rect(
        zoom_panel,
        9,
        p.inset(),
        Stroke::new(1.0, p.glass(0.10)),
        StrokeKind::Inside,
    );
    let mut action = None;
    for (index, (tooltip, zoom)) in [
        ("Zoom out", Some(ZOOM_STEP.recip())),
        ("Zoom in", Some(ZOOM_STEP)),
        ("Reset view", None),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = Rect::from_min_size(
            zoom_panel.min + vec2(4.0 + 31.0 * index as f32, 3.0),
            vec2(28.0, 28.0),
        );
        let hit = widgets::named(
            ui.interact(rect, ui.scope_id().with(("camera", index)), Sense::click()),
            tooltip,
        )
        .on_hover_text(tooltip)
        .on_hover_cursor(CursorIcon::PointingHand);
        if hit.hovered() {
            painter.rect_filled(rect, 6, p.glass(0.10));
        }
        if index == 2 {
            widgets::icon_at(ui, rect.center(), theme::glyph::REPEAT, 22.0, p.text());
        } else {
            let c = rect.center();
            let lens = c - vec2(2.0, 2.0);
            let pen = Stroke::new(1.8, p.text());
            painter.circle_stroke(lens, 7.0, pen);
            painter.line_segment([c + vec2(3.0, 3.0), c + vec2(8.0, 8.0)], pen);
            painter.hline(lens.x - 3.5..=lens.x + 3.5, lens.y, pen);
            if index == 1 {
                painter.vline(lens.x, lens.y - 3.5..=lens.y + 3.5, pen);
            }
        }
        widgets::focus_ring(ui, &hit, rect, 6.0, p);
        if hit.clicked() {
            action = Some(zoom.map_or(ZoomAction::Reset, ZoomAction::Scale));
        }
    }
    action
}

#[derive(Default)]
pub(super) struct ScreenMap {
    draft: Option<(usize, Placement, Placement)>,
    camera: Option<Camera>,
    grab: Option<(usize, Vec2, Option<Alignment>)>,
    workspace_draft: Option<(
        usize,
        lan_mouse_ipc::WorkspaceRect,
        lan_mouse_ipc::WorkspaceRect,
    )>,
    workspace_grab: Option<(usize, Vec2)>,
}

impl ScreenMap {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    fn show_workspace(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        height: f32,
        icons: &mut IconCache,
        local: &super::Device,
        peers: &mut [super::Device],
        selected: &mut usize,
        local_selected: &mut bool,
        origin: lan_mouse_ipc::WorkspaceRect,
        zoom: Option<ZoomAction>,
        editable: bool,
        crossing: Option<crate::arrangement::Crossing>,
    ) {
        use lan_mouse_ipc::WorkspaceRect;
        const SCALE: f32 = 168.0 / 1920.0;
        let local_center = vec2(
            origin.left as f32 + origin.width as f32 / 2.0,
            origin.top as f32 + origin.height as f32 / 2.0,
        );
        let point = |r: WorkspaceRect| {
            (vec2(
                r.left as f32 + r.width as f32 / 2.0,
                r.top as f32 + r.height as f32 / 2.0,
            ) - local_center)
                * SCALE
        };
        let size = |r: WorkspaceRect| vec2(r.width as f32, r.height as f32) * SCALE;
        let (canvas, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(canvas, 12, p.bg());
        let mut map = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("shared-workspace-map")
                .max_rect(canvas),
        );
        map.set_clip_rect(map.clip_rect().intersect(canvas));
        let fit = || {
            let extent = peers
                .iter()
                .filter_map(|peer| peer.workspace_rect)
                .fold(size(origin) / 2.0, |extent, r| {
                    extent.max(point(r).abs() + size(r) / 2.0)
                });
            let scale = (canvas.size() - vec2(36.0, 90.0)) / (extent * 2.0);
            Camera {
                pan: Vec2::ZERO,
                zoom: scale.x.min(scale.y).clamp(0.15, 1.0),
            }
        };
        let mut camera = self.camera.unwrap_or_else(fit);
        match zoom {
            Some(ZoomAction::Scale(factor)) => camera.zoom_at(canvas, canvas.center(), factor),
            Some(ZoomAction::Reset) => camera = fit(),
            None => {}
        }
        let background = map.interact(canvas, map.scope_id().with("pan"), Sense::drag());
        camera.pan += background.drag_delta();
        if self.workspace_draft.is_some_and(|(i, old, _)| {
            peers.get(i).and_then(|peer| peer.workspace_rect) != Some(old)
        }) {
            self.workspace_draft = None;
        }
        let local_screen = Rect::from_center_size(
            camera.to_screen(canvas, Vec2::ZERO),
            size(origin) * camera.zoom,
        );
        if map
            .interact(local_screen, map.scope_id().with("local"), Sense::click())
            .clicked()
        {
            *local_selected = true;
        }
        monitor(
            &map,
            map.painter(),
            local_screen,
            camera.zoom,
            local.name(),
            &local.endpoint(),
            &format!("{} · Local", local.display_resolution()),
            1,
            IconKind::from_os_label(&local.os_label),
            *local_selected,
            p,
            icons,
        );
        if let Some(crossing) = crossing {
            crossing.paint(&map, map.painter(), local_screen, p);
        }
        let originals: Vec<_> = peers
            .iter()
            .enumerate()
            .filter_map(|(index, peer)| peer.workspace_rect.map(|rect| (index, rect)))
            .collect();
        for (i, peer) in peers.iter().enumerate() {
            let Some(original) = peer.workspace_rect else {
                continue;
            };
            let mut rect = self
                .workspace_draft
                .filter(|(index, _, _)| *index == i)
                .map_or(original, |(_, _, r)| r);
            let display = Rect::from_center_size(
                camera.to_screen(canvas, point(rect)),
                size(rect) * camera.zoom,
            );
            let hit = map.interact(
                display,
                map.scope_id().with(("workspace-peer", i)),
                if editable {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            );
            if hit.clicked() || hit.drag_started() {
                *selected = i;
                *local_selected = false;
            }
            if editable && hit.drag_started_by(PointerButton::Primary) {
                self.workspace_grab = hit
                    .interact_pointer_pos()
                    .map(|pointer| (i, camera.to_world(canvas, pointer) - point(rect)));
            }
            if let (Some((index, grab)), Some(pointer)) =
                (self.workspace_grab, hit.interact_pointer_pos())
            {
                if index == i {
                    let desired = (camera.to_world(canvas, pointer) - grab) / SCALE + local_center;
                    let others = std::iter::once(origin)
                        .chain(
                            originals
                                .iter()
                                .filter(|(index, _)| *index != i)
                                .map(|(_, other)| *other),
                        )
                        .collect::<Vec<_>>();
                    if let Some(candidate) = snap_workspace_rect(original, desired, &others) {
                        rect = candidate;
                    }
                    if hit.drag_stopped_by(PointerButton::Primary) {
                        self.workspace_draft = (rect != original).then_some((i, original, rect));
                        self.workspace_grab = None;
                    }
                }
            }
            let display = Rect::from_center_size(
                camera.to_screen(canvas, point(rect)),
                size(rect) * camera.zoom,
            );
            monitor(
                &map,
                map.painter(),
                display,
                camera.zoom,
                peer.name(),
                &peer.endpoint(),
                &peer.display_resolution(),
                peer.number,
                IconKind::from_os_label(&peer.os_label),
                !*local_selected && *selected == i,
                p,
                icons,
            );
        }
        if !map.input(|input| input.pointer.primary_down()) {
            self.workspace_grab = None;
        }
        let controls =
            Rect::from_min_size(canvas.right_bottom() - vec2(216.0, 52.0), vec2(206.0, 42.0));
        let mut buttons = map.new_child(
            egui::UiBuilder::new()
                .id_salt("workspace-actions")
                .max_rect(controls)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        if buttons
            .add_enabled(
                editable && self.workspace_draft.is_some(),
                egui::Button::new("Apply"),
            )
            .clicked()
        {
            if let Some((index, _, rect)) = self.workspace_draft.take() {
                if let Some(peer) = peers.get_mut(index) {
                    peer.workspace_rect = Some(rect);
                }
            }
        }
        if buttons
            .add_enabled(self.workspace_draft.is_some(), egui::Button::new("Reset"))
            .clicked()
        {
            self.workspace_draft = None;
        }
        self.camera = Some(camera);
    }

    fn placement(&self, i: usize, peer: &super::Device) -> Placement {
        self.draft
            .filter(|(index, _, _)| *index == i)
            .map_or(peer.placement, |(_, _, p)| p)
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        height: f32,
        icons: &mut IconCache,
        local: &super::Device,
        peers: &mut [super::Device],
        selected: &mut usize,
        local_selected: &mut bool,
        paused: bool,
        multi: bool,
        zoom: Option<ZoomAction>,
        editable: bool,
        crossing: Option<crate::arrangement::Crossing>,
    ) {
        if let Some(origin) = local.workspace_rect {
            {
                self.show_workspace(
                    ui,
                    p,
                    height,
                    icons,
                    local,
                    peers,
                    selected,
                    local_selected,
                    origin,
                    zoom,
                    editable,
                    crossing,
                );
                return;
            }
        }
        let (canvas, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(canvas, 12, p.bg());
        ui.painter()
            .rect_filled(canvas, 12, p.glass(0.055 * p.light_mix));
        let inset = canvas.shrink(10.0);
        let placement_panel =
            Rect::from_min_size(inset.left_bottom() - vec2(0.0, 144.0), vec2(184.0, 144.0));
        let actions_panel =
            Rect::from_min_size(inset.right_bottom() - vec2(224.0, 50.0), vec2(224.0, 50.0));
        let mut map = ui.new_child(egui::UiBuilder::new().id_salt("map").max_rect(canvas));
        map.set_clip_rect(map.clip_rect().intersect(canvas));
        let panning = map
            .interact(canvas, map.scope_id().with("pan"), Sense::drag())
            .on_hover_and_drag_cursor(CursorIcon::Grab);
        let mut camera = self.camera.unwrap_or_else(|| Camera::fit(canvas, peers));
        match zoom {
            Some(ZoomAction::Scale(factor)) => camera.zoom_at(canvas, canvas.center(), factor),
            Some(ZoomAction::Reset) => camera = Camera::fit(canvas, peers),
            None => {}
        }
        let local_hit = map
            .interact(
                Rect::from_center_size(camera.to_screen(canvas, Vec2::ZERO), TILE * camera.zoom)
                    .intersect(canvas),
                map.scope_id().with("local-host"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if local_hit.clicked() {
            *local_selected = true;
        }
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
                    if editable {
                        Sense::click_and_drag()
                    } else {
                        Sense::click()
                    },
                )
                .on_hover_and_drag_cursor(CursorIcon::Grab)
            })
            .collect();
        let mut moving = None;
        if map.input(|i| i.multi_touch().is_some()) {
            self.grab = None;
        } else {
            camera.pan += panning.drag_delta();
            for (i, hit) in hits.iter().enumerate() {
                let peer = &peers[i];
                let placement = self.placement(i, peer);
                if hit.clicked() || hit.drag_started_by(PointerButton::Primary) {
                    *local_selected = false;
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
                                None,
                            )
                        });
                }
                if let (Some((index, grab, locked)), Some(pointer)) =
                    (self.grab, hit.interact_pointer_pos())
                    && index == i
                {
                    let point = camera.to_world(canvas, pointer) - grab;
                    let snap = drag_snap(point, peer.size(), camera.zoom, locked);
                    if hit.drag_stopped_by(PointerButton::Primary) {
                        self.stage(i, peer.placement, snap.placement);
                        self.grab = None;
                    } else {
                        self.grab = Some((index, grab, snap.alignment));
                        moving = Some((i, snap));
                    }
                }
                if editable
                    && hit.has_focus()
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
        let anchor = camera.to_screen(canvas, Vec2::ZERO);
        let grid = canvas.shrink(8.0);
        let spacing = (28.0 * camera.zoom).max(14.0);
        let minor = Stroke::new(1.0, p.glass(0.045));
        let mut x = grid.left() + (anchor.x - grid.left()).rem_euclid(spacing);
        while x < grid.right() {
            painter.vline(x, grid.y_range(), minor);
            x += spacing;
        }
        let mut y = grid.top() + (anchor.y - grid.top()).rem_euclid(spacing);
        while y < grid.bottom() {
            painter.hline(grid.x_range(), y, minor);
            y += spacing;
        }
        let guide = Stroke::new(1.0, p.glass(0.24));
        painter.hline(grid.x_range(), anchor.y, guide);
        painter.vline(anchor.x, grid.y_range(), guide);
        if let Some((_, snap)) = &moving
            && let Some(alignment) = snap.alignment
        {
            let color = if p.light {
                Color32::from_rgb(36, 96, 175)
            } else {
                Color32::from_rgb(121, 181, 255)
            };
            let stroke = Stroke::new(1.5, color);
            let line = camera.to_screen(canvas, Vec2::splat(alignment.line));
            match alignment.edge {
                Position::Left | Position::Right => {
                    painter.hline(canvas.x_range().shrink(12.0), line.y, stroke);
                }
                Position::Top | Position::Bottom => {
                    painter.vline(line.x, canvas.y_range().shrink(12.0), stroke);
                }
            }
        }
        if multi {
            let secondary =
                Rect::from_center_size(anchor + vec2(37.0, 22.0) * camera.zoom, TILE * camera.zoom);
            painter.rect(secondary, 9, p.sidebar(), guide, StrokeKind::Inside);
        }
        monitor(
            &map,
            painter,
            Rect::from_center_size(anchor, TILE * camera.zoom),
            camera.zoom,
            local.name(),
            &local.endpoint(),
            &format!("{} · Local", local.display_resolution()),
            1,
            IconKind::from_os_label(&local.os_label),
            *local_selected,
            p,
            icons,
        );
        if let Some(crossing) = crossing {
            crossing.paint(
                &map,
                painter,
                Rect::from_center_size(anchor, TILE * camera.zoom),
                p,
            );
        }
        let active = *selected;
        for (i, peer) in peers
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != active)
            .chain(peers.get(active).map(|peer| (active, peer)))
        {
            let size = peer.size();
            let mut point = center(self.placement(i, peer), size);
            if let Some((index, snap)) = &moving
                && i == *index
            {
                point = snap.point;
                if point != center(snap.placement, size) {
                    painter.rect_stroke(
                        Rect::from_center_size(
                            camera.to_screen(canvas, center(snap.placement, size)),
                            size * camera.zoom,
                        ),
                        9,
                        Stroke::new(1.0, p.glass(0.25)),
                        StrokeKind::Inside,
                    );
                }
            }
            let rect = Rect::from_center_size(camera.to_screen(canvas, point), size * camera.zoom);
            monitor(
                &map,
                painter,
                rect,
                camera.zoom,
                peer.name(),
                &peer.endpoint(),
                &format!("{} · {}", peer.display_resolution(), peer.status(paused)),
                peer.number,
                IconKind::from_os_label(&peer.os_label),
                !*local_selected && i == *selected,
                p,
                icons,
            );
            widgets::focus_ring(&map, &hits[i], rect, 9.0, p);
        }

        let show_placement = editable && !*local_selected && peers.get(*selected).is_some();
        for (id, rect) in std::iter::once(actions_panel)
            .chain(show_placement.then_some(placement_panel))
            .enumerate()
        {
            map.interact(rect, map.scope_id().with(("overlay", id)), Sense::drag());
            if rect != actions_panel {
                painter.rect(
                    rect,
                    8,
                    p.surface(),
                    Stroke::new(1.0, p.glass(0.10)),
                    StrokeKind::Inside,
                );
            }
        }
        self.camera = Some(camera);

        if editable
            && !*local_selected
            && let Some(peer) = peers.get(*selected)
        {
            let original = self.placement(*selected, peer);
            let mut edit = original;
            let hub = placement_panel.center_top() + vec2(0.0, 58.0);
            for (edge, label, direction) in [
                (Position::Top, "Place on top edge", -Vec2::Y),
                (Position::Left, "Place on left edge", -Vec2::X),
                (Position::Right, "Place on right edge", Vec2::X),
                (Position::Bottom, "Place on bottom edge", Vec2::Y),
            ] {
                let rect = Rect::from_center_size(hub + direction * 34.0, Vec2::splat(32.0));
                if placement_button(
                    &map,
                    rect,
                    label,
                    edit.edge == edge,
                    p,
                    |painter, point, pen| {
                        painter.arrow(point - direction * 9.0, direction * 18.0, pen);
                    },
                ) {
                    edit.edge = edge;
                }
            }
            let center = Rect::from_center_size(hub, Vec2::splat(32.0));
            if placement_button(
                &map,
                center,
                "Center alignment",
                edit.offset.abs() < 0.01,
                p,
                |painter, point, pen| {
                    painter.circle_stroke(point, 8.0, pen);
                    painter.circle_filled(point, 2.8, pen.color);
                },
            ) {
                edit.offset = 0.0;
            }

            let slider = Rect::from_min_size(
                placement_panel.left_bottom() + vec2(10.0, -32.0),
                vec2(120.0, 24.0),
            );
            map.scope_builder(egui::UiBuilder::new().max_rect(slider), |ui| {
                widgets::slider(ui, &mut edit.offset, -1.0..=1.0, "Alignment offset", p)
                    .on_hover_text("Alignment offset");
            });
            map.painter().text(
                placement_panel.right_bottom() + vec2(-10.0, -20.0),
                Align2::RIGHT_CENTER,
                format!("{:+.0}%", edit.offset * 100.0),
                theme::regular(12.0),
                p.text(),
            );
            if edit != original {
                self.stage(*selected, peer.placement, edit);
            }
        }

        let occupied = self.draft.and_then(|(i, _, draft)| {
            peers.iter().enumerate().find_map(|(index, peer)| {
                (i != index && peer.placement.edge == draft.edge).then(|| peer.name().to_owned())
            })
        });
        let stale = self.draft.is_some_and(|(i, original, _)| {
            peers.get(i).is_none_or(|peer| peer.placement != original)
        });
        let conflict = if stale {
            Some("This layout changed. Revert to load the current layout.".to_owned())
        } else {
            occupied.as_ref().map(|name| {
                format!("{name} already uses this edge. Choose another edge or revert.")
            })
        };
        if let Some(text) = &conflict {
            let painter = map.painter();
            let clearance = (actions_panel.left() - canvas.center().x)
                .min(canvas.center().x - placement_panel.right());
            let footer_width = 2.0 * (clearance - 10.0);
            let (width, bottom) = if footer_width >= 260.0 {
                (footer_width.min(440.0), inset.bottom())
            } else {
                (inset.width().min(440.0), placement_panel.top() - 8.0)
            };
            let warning = if p.light {
                Color32::from_rgb(153, 83, 15)
            } else {
                Color32::from_rgb(255, 187, 90)
            };
            let galley =
                painter.layout(text.clone(), theme::semibold(12.5), p.text(), width - 38.0);
            let size = galley.size() + vec2(38.0, 16.0);
            let message = Rect::from_min_size(
                pos2(canvas.center().x - size.x / 2.0, bottom - size.y),
                size,
            );
            painter.rect(
                message,
                8,
                p.surface(),
                Stroke::new(1.0, warning),
                StrokeKind::Inside,
            );
            let icon = message.left_center() + vec2(17.0, 0.0);
            let pen = Stroke::new(1.4, warning);
            painter.add(egui::Shape::closed_line(
                vec![
                    icon + vec2(0.0, -7.0),
                    icon + vec2(7.0, 6.0),
                    icon + vec2(-7.0, 6.0),
                ],
                pen,
            ));
            painter.line_segment([icon + vec2(0.0, -2.0), icon + vec2(0.0, 1.0)], pen);
            painter.circle_filled(icon + vec2(0.0, 3.5), 0.8, warning);
            painter.galley(message.min + vec2(28.0, 8.0), galley, p.text());
            map.interact(
                message,
                map.scope_id().with("edge-conflict"),
                Sense::hover(),
            )
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
        }
        let action_layout = egui::Layout::right_to_left(Align::Center);
        map.scope_builder(
            egui::UiBuilder::new()
                .max_rect(actions_panel.shrink(6.0))
                .layout(action_layout),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let can_apply = editable && self.draft.is_some() && conflict.is_none();
                let mut apply = ui
                    .add_enabled_ui(can_apply, |ui| {
                        widgets::pill(ui, "Apply", Some(theme::glyph::CHECK), can_apply, p)
                    })
                    .inner;
                if let Some(text) = &conflict {
                    apply = apply.on_disabled_hover_text(text);
                }
                if apply.clicked()
                    && let Some((i, _, draft)) = self.draft.take()
                    && let Some(peer) = peers.get_mut(i)
                {
                    peer.placement = draft;
                }
                if ui
                    .add_enabled_ui(self.draft.is_some(), |ui| {
                        widgets::pill(ui, "Revert", Some(theme::glyph::REPEAT), false, p)
                    })
                    .inner
                    .clicked()
                {
                    self.draft = None;
                }
            },
        );
    }

    fn stage(&mut self, index: usize, original: Placement, next: Placement) {
        let original = self
            .draft
            .filter(|(i, _, _)| *i == index)
            .map_or(original, |(_, original, _)| original);
        self.draft = (next != original).then_some((index, original, next));
    }
}

fn snap_workspace_rect(
    rect: lan_mouse_ipc::WorkspaceRect,
    desired: Vec2,
    others: &[lan_mouse_ipc::WorkspaceRect],
) -> Option<lan_mouse_ipc::WorkspaceRect> {
    use lan_mouse_ipc::{Position, WorkspaceRect};
    let left = (desired.x - rect.width as f32 / 2.0).round() as i32;
    let top = (desired.y - rect.height as f32 / 2.0).round() as i32;
    let mut candidates = Vec::new();
    for other in others {
        let y = top.clamp(other.top - rect.height as i32 + 1, other.bottom() - 1);
        let x = left.clamp(other.left - rect.width as i32 + 1, other.right() - 1);
        for (left, top) in [
            (other.right(), y),
            (other.left - rect.width as i32, y),
            (x, other.bottom()),
            (x, other.top - rect.height as i32),
        ] {
            let candidate = WorkspaceRect { left, top, ..rect };
            if candidate.valid()
                && !others.iter().any(|other| candidate.overlaps(*other))
                && [
                    Position::Left,
                    Position::Right,
                    Position::Top,
                    Position::Bottom,
                ]
                .into_iter()
                .all(|edge| {
                    others
                        .iter()
                        .filter(|other| {
                            candidate
                                .connection(**other)
                                .is_some_and(|(side, _)| side == edge)
                        })
                        .count()
                        <= 1
                })
                && !others.iter().any(|a| {
                    a.connection(candidate).is_some_and(|(side, _)| {
                        others
                            .iter()
                            .any(|b| a.connection(*b).is_some_and(|(edge, _)| edge == side))
                    })
                })
            {
                let center = vec2(
                    left as f32 + rect.width as f32 / 2.0,
                    top as f32 + rect.height as f32 / 2.0,
                );
                candidates.push(((center - desired).length_sq(), candidate));
            }
        }
    }
    candidates
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, rect)| rect)
}

fn center(placement: Placement, size: Vec2) -> Vec2 {
    placement.center(TILE, size)
}

#[derive(Clone, Copy)]
struct Alignment {
    edge: Position,
    line: f32,
}

struct DragSnap {
    placement: Placement,
    point: Vec2,
    alignment: Option<Alignment>,
}

fn drag_snap(mut point: Vec2, size: Vec2, zoom: f32, locked: Option<Alignment>) -> DragSnap {
    let mut placement = Placement::snap(point, TILE, size);
    let target = center(placement, size);
    let side = matches!(placement.edge, Position::Left | Position::Right);
    let (along, normal) = if side { (1, 0) } else { (0, 1) };
    let local_half = TILE[along] / 2.0;
    let peer_half = size[along] / 2.0;
    let threshold = 8.0 / zoom;
    let alignment = [
        (0.0, 0.0),
        (-local_half, -peer_half),
        (local_half, peer_half),
    ]
    .into_iter()
    .filter_map(|(line, peer_edge)| {
        let offset = line - peer_edge;
        if line != 0.0 && offset.abs() * zoom <= 1.0 {
            return None;
        }
        let distance = (point[along] - offset).abs();
        let held = locked.is_some_and(|snap| snap.edge == placement.edge && snap.line == line);
        (offset.abs() <= local_half && distance <= threshold * if held { 1.75 } else { 1.0 })
            .then_some((!held, distance, line, offset))
    })
    .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
    .map(|(_, _, line, offset)| {
        placement.offset = offset / local_half;
        point[along] = offset;
        Alignment {
            edge: placement.edge,
            line,
        }
    });
    if (point[normal] - target[normal]).abs() <= 14.0 / zoom {
        point[normal] = target[normal];
    }
    DragSnap {
        placement,
        point,
        alignment,
    }
}

fn placement_button(
    ui: &Ui,
    rect: Rect,
    label: &str,
    selected: bool,
    p: Palette,
    draw: impl FnOnce(&Painter, Pos2, Stroke),
) -> bool {
    let response = ui
        .interact(rect, ui.scope_id().with(label), Sense::click())
        .on_hover_text(label)
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));

    let (fill, icon) = if selected {
        (p.text(), widgets::on_fill(p.text()))
    } else {
        (
            p.glass(if response.hovered() { 0.13 } else { 0.08 }),
            p.text(),
        )
    };
    ui.painter().rect_filled(rect, 8, fill);
    draw(ui.painter(), rect.center(), Stroke::new(2.0, icon));
    widgets::focus_ring(ui, &response, rect, 8.0, p);
    response.clicked()
}

#[expect(clippy::too_many_arguments)]
fn monitor(
    ui: &Ui,
    painter: &Painter,
    rect: Rect,
    zoom: f32,
    name: &str,
    endpoint: &str,
    status: &str,
    number: usize,
    os_icon: IconKind,
    selected: bool,
    p: Palette,
    icons: &mut IconCache,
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
    painter.circle_filled(badge, 7.5, if selected { p.accent } else { p.sidebar() });
    painter.text(
        badge,
        Align2::CENTER_CENTER,
        number,
        theme::semibold(9.0),
        if selected {
            widgets::on_fill(p.accent)
        } else {
            p.text()
        },
    );
    let os_size = (18.0 * zoom).clamp(8.0, 20.0);
    icons.paint_at(
        ui.ctx(),
        &painter,
        pos2(badge.x + 10.5 + os_size / 2.0, badge.y),
        os_size,
        os_icon,
        p.text_dim(),
    );
    let dot_color = if status.contains("Connected") || status.contains("Local") {
        egui::Color32::from_rgb(75, 176, 112)
    } else if status.contains("Paused") {
        egui::Color32::from_rgb(218, 165, 65)
    } else {
        p.text_dim()
    };
    painter.circle_filled(pos2(rect.right() - 10.0, rect.top() + 10.0), 3.0, dot_color);
    let mut layout = egui::text::LayoutJob::simple(
        name.to_owned(),
        theme::semibold((14.0 * zoom).clamp(9.0, 20.0)),
        p.text(),
        (rect.width() - 14.0).max(1.0),
    );
    layout.wrap.max_rows = 1;
    layout.wrap.break_anywhere = true;
    layout.halign = Align::Center;
    let title = painter.layout_job(layout);
    painter.galley(rect.center() - vec2(0.0, 20.0 * zoom), title, p.text());
    let details = theme::regular((10.0 * zoom).clamp(7.0, 14.0));
    for (line, y) in [(endpoint, 4.0), (status, 20.0)] {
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
    fn dragging_aligns_edges_and_keeps_the_snap_until_the_pointer_moves_away() {
        let peer = vec2(168.0, 75.0);
        let snap = drag_snap(vec2(-167.0, -9.0), peer, 1.0, None);
        assert_eq!(snap.placement.edge, Position::Left);
        assert_eq!(snap.point, vec2(-171.0, -10.0));
        assert_eq!(snap.alignment.unwrap().line, -47.5);

        let held = drag_snap(vec2(-171.0, -21.0), peer, 1.0, snap.alignment);
        assert_eq!(held.point.y, -10.0);
        let released = drag_snap(vec2(-171.0, -26.0), peer, 1.0, held.alignment);
        assert!(released.alignment.is_none());
        assert_eq!(released.point.y, -26.0);

        let centered = drag_snap(vec2(3.0, 92.0), TILE, 2.0, None);
        assert_eq!(centered.placement.edge, Position::Bottom);
        assert_eq!(centered.placement.offset, 0.0);
        assert_eq!(centered.point, vec2(0.0, 98.0));
        let almost_same_width = drag_snap(vec2(0.5, 98.0), vec2(167.0, 95.0), 1.0, None);
        assert_eq!(almost_same_width.placement.offset, 0.0);
        assert_eq!(almost_same_width.alignment.unwrap().line, 0.0);
    }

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
