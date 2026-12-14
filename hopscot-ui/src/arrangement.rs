use egui::{self, Align2, Pos2, Rect, Response, Sense, Stroke, Vec2, pos2, vec2};
use hopscot_ui::theme::{self, Palette};
use lan_mouse_ipc::{ClientHandle, Position};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Default for Resolution {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

impl Resolution {
    pub fn label(self) -> String {
        format!("{}×{}", self.width, self.height)
    }

    /// Logical canvas size proportional to real pixel dimensions (1920×1080 -> 144×81).
    pub fn canvas_size(self) -> Vec2 {
        let w = (self.width.max(640) as f32 / 1920.0 * 144.0).clamp(84.0, 220.0);
        let aspect = self.height.max(480) as f32 / self.width.max(640) as f32;
        let h = (w * aspect).clamp(52.0, 180.0);
        vec2(w, h)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Placement {
    pub edge: Position,
    pub offset: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    Local,
    Reachable,
    Enabled,
    Paused,
}

pub struct Screen<'a> {
    pub handle: ClientHandle,
    pub index: usize,
    pub name: &'a str,
    pub ip: &'a str,
    pub status: &'static str,
    pub kind: TileKind,
    pub resolution: Resolution,
    pub placement: Placement,
}

pub struct Drag {
    handle: ClientHandle,
    start: Placement,
}

#[derive(Clone, Copy)]
pub struct Crossing {
    pub edge: Position,
    pub fraction: Option<u16>,
    pub entering: bool,
    pub started: f64,
}

impl Crossing {
    fn point(self, screen: Rect) -> Pos2 {
        let fraction = self
            .fraction
            .map_or(0.5, |value| f32::from(value) / f32::from(u16::MAX));
        match self.edge {
            Position::Left => pos2(screen.left(), egui::lerp(screen.y_range(), fraction)),
            Position::Right => pos2(screen.right(), egui::lerp(screen.y_range(), fraction)),
            Position::Top => pos2(egui::lerp(screen.x_range(), fraction), screen.top()),
            Position::Bottom => pos2(egui::lerp(screen.x_range(), fraction), screen.bottom()),
        }
    }

    fn paint(self, ui: &egui::Ui, painter: &egui::Painter, screen: Rect, palette: Palette) {
        let elapsed = ui.input(|input| input.time) - self.started;
        let opacity = (1.0 - elapsed / 0.55).clamp(0.0, 1.0) as f32;
        if opacity == 0.0 {
            return;
        }
        ui.ctx().request_repaint();
        let point = self.point(screen);
        let color = if self.entering {
            palette.accent
        } else {
            palette.text_dim()
        };
        painter.circle_stroke(
            point,
            5.0 + 6.0 * (1.0 - opacity),
            Stroke::new(1.5, color.gamma_multiply(opacity)),
        );
        painter.circle_filled(point, 3.0, color.gamma_multiply(opacity));
    }
}

const GAP: f32 = 3.0;

impl Placement {
    pub(crate) fn center(self, local_size: Vec2, peer_size: Vec2) -> Vec2 {
        let reach = (local_size + peer_size) / 2.0 + Vec2::splat(GAP);
        let shift = local_size / 2.0 * self.offset;
        match self.edge {
            Position::Left => vec2(-reach.x, shift.y),
            Position::Right => vec2(reach.x, shift.y),
            Position::Top => vec2(shift.x, -reach.y),
            Position::Bottom => vec2(shift.x, reach.y),
        }
    }

    pub(crate) fn snap(center: Vec2, local_size: Vec2, peer_size: Vec2) -> Self {
        let reach = (local_size + peer_size) / 2.0 + Vec2::splat(GAP);
        let (edge, along, half) = if (center.x / reach.x).abs() >= (center.y / reach.y).abs() {
            (
                if center.x < 0.0 {
                    Position::Left
                } else {
                    Position::Right
                },
                center.y,
                local_size.y / 2.0,
            )
        } else {
            (
                if center.y < 0.0 {
                    Position::Top
                } else {
                    Position::Bottom
                },
                center.x,
                local_size.x / 2.0,
            )
        };
        let offset = if along.abs() <= 6.0 {
            0.0
        } else {
            (along / half).clamp(-1.0, 1.0)
        };
        Self { edge, offset }
    }
}

pub fn show(
    ui: &mut egui::Ui,
    palette: Palette,
    local_name: &str,
    local_ip: &str,
    local_resolution: Resolution,
    screens: &[Screen<'_>],
    selected: Option<ClientHandle>,
    editable: bool,
    multi_monitor_preview: bool,
    drag: &mut Option<Drag>,
    crossing: Option<Crossing>,
) -> (Option<ClientHandle>, Option<(ClientHandle, Placement)>) {
    let local_base = local_resolution.canvas_size();
    let max_peer_w = screens
        .iter()
        .map(|s| s.resolution.canvas_size().x)
        .fold(144.0_f32, f32::max);
    let max_peer_h = screens
        .iter()
        .map(|s| s.resolution.canvas_size().y)
        .fold(81.0_f32, f32::max);

    let width = ui.available_width();
    let scale = ((width - 32.0) / (local_base.x + 2.0 * (max_peer_w + GAP))).clamp(0.4, 1.0);
    let height = ((local_base.y + 2.0 * (max_peer_h + GAP)) * scale + 36.0).max(260.0);
    let (canvas, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(canvas);
    let center = canvas.center();
    painter.rect_filled(canvas, theme::SURFACE_RADIUS, palette.bg());
    painter.rect_stroke(
        canvas,
        theme::SURFACE_RADIUS,
        Stroke::new(1.0, palette.glass(0.08)),
        egui::StrokeKind::Inside,
    );

    let guide = Stroke::new(1.0, palette.glass(0.08));
    painter.hline(canvas.x_range().shrink(14.0), center.y, guide);
    painter.vline(center.x, canvas.y_range().shrink(14.0), guide);
    let local = Rect::from_center_size(center, local_base * scale);
    let local_res_label = local_resolution.label();
    tile(
        &painter,
        local,
        1,
        local_name,
        local_ip,
        &local_res_label,
        "Local",
        TileKind::Local,
        true,
        false,
        palette,
    );
    if multi_monitor_preview {
        let secondary = Rect::from_min_size(
            pos2(local.right() + 4.0 * scale, local.top() + 8.0 * scale),
            vec2(52.0, 34.0) * scale,
        );
        painter.rect(
            secondary,
            5,
            palette.surface().gamma_multiply(0.7),
            Stroke::new(1.0, palette.secondary_accent().gamma_multiply(0.65)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            secondary.center(),
            Align2::CENTER_CENTER,
            "Ext 2",
            theme::regular(9.0),
            palette.text_dim(),
        );
        painter.text(
            pos2(canvas.left() + 14.0, canvas.top() + 10.0),
            Align2::LEFT_TOP,
            "Preview: multi-monitor layout (2D routing not yet supported)",
            theme::semibold(10.5),
            palette.secondary_accent(),
        );
    }

    let mut selection = None;
    let mut edit = None;
    for screen in screens
        .iter()
        .filter(|s| Some(s.handle) != selected)
        .chain(screens.iter().filter(|s| Some(s.handle) == selected))
    {
        let peer_base = screen.resolution.canvas_size();
        let rect = Rect::from_center_size(
            center + screen.placement.center(local_base, peer_base) * scale,
            peer_base * scale,
        );
        let response = ui.interact(
            rect,
            ui.scope_id().with(("screen", screen.handle)),
            if editable {
                Sense::click_and_drag()
            } else {
                Sense::click()
            },
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, screen.name));
        let response = response.on_hover_cursor(if editable {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::PointingHand
        });
        if response.clicked() || response.drag_started() {
            selection = Some(screen.handle);
        }
        if response.drag_started() {
            *drag = Some(Drag {
                handle: screen.handle,
                start: screen.placement,
            });
        }
        if let Some(active) = drag
            .as_ref()
            .filter(|active| active.handle == screen.handle)
        {
            if let Some(delta) = drag_displacement(ui, &response) {
                let snapped = Placement::snap(
                    active.start.center(local_base, peer_base) + delta / scale,
                    local_base,
                    peer_base,
                );
                let snap_rect = Rect::from_center_size(
                    center + snapped.center(local_base, peer_base) * scale,
                    peer_base * scale,
                );
                painter.rect_stroke(
                    snap_rect.expand(3.0),
                    10,
                    Stroke::new(1.0, palette.accent.gamma_multiply(0.45)),
                    egui::StrokeKind::Outside,
                );
                edit = Some((screen.handle, snapped));
            }
            if response.drag_stopped() {
                *drag = None;
            }
        }
        if editable && response.has_focus() {
            let step = if ui.input(|i| i.modifiers.shift) {
                0.05
            } else {
                0.15
            };
            let mut next = screen.placement;
            if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                match next.edge {
                    Position::Top | Position::Bottom => {
                        next.offset = (next.offset - step).clamp(-1.0, 1.0)
                    }
                    Position::Right => next.edge = Position::Left,
                    Position::Left => {}
                }
            } else if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                match next.edge {
                    Position::Top | Position::Bottom => {
                        next.offset = (next.offset + step).clamp(-1.0, 1.0)
                    }
                    Position::Left => next.edge = Position::Right,
                    Position::Right => {}
                }
            } else if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                match next.edge {
                    Position::Left | Position::Right => {
                        next.offset = (next.offset - step).clamp(-1.0, 1.0)
                    }
                    Position::Bottom => next.edge = Position::Top,
                    Position::Top => {}
                }
            } else if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                match next.edge {
                    Position::Left | Position::Right => {
                        next.offset = (next.offset + step).clamp(-1.0, 1.0)
                    }
                    Position::Top => next.edge = Position::Bottom,
                    Position::Bottom => {}
                }
            }
            if next != screen.placement {
                edit = Some((screen.handle, next));
            }
        }
        let peer_res_label = screen.resolution.label();
        tile(
            &painter,
            rect,
            screen.index,
            screen.name,
            screen.ip,
            &peer_res_label,
            screen.status,
            screen.kind,
            Some(screen.handle) == selected,
            response.has_focus(),
            palette,
        );
    }
    if let Some(crossing) = crossing {
        crossing.paint(ui, &painter, local, palette);
    }
    (selection, edit)
}

fn drag_displacement(ui: &egui::Ui, response: &Response) -> Option<Vec2> {
    if response.drag_stopped() {
        let pointer = response.interact_pointer_pos()?;
        ui.input(|input| input.pointer.press_origin().map(|origin| pointer - origin))
    } else {
        response.total_drag_delta()
    }
}

#[allow(clippy::too_many_arguments)]
fn tile(
    painter: &egui::Painter,
    rect: Rect,
    index: usize,
    name: &str,
    ip: &str,
    resolution: &str,
    status: &str,
    kind: TileKind,
    selected: bool,
    focused: bool,
    palette: Palette,
) {
    let emphasized = selected || focused;
    let border_color = if emphasized {
        palette.accent
    } else {
        match kind {
            TileKind::Local => palette.accent.gamma_multiply(0.65),
            TileKind::Reachable => palette.glass(0.24),
            TileKind::Enabled => palette.glass(0.18),
            TileKind::Paused => palette.glass(0.10),
        }
    };
    painter.rect(
        rect,
        9,
        palette.surface(),
        Stroke::new(if emphasized { 1.75 } else { 1.0 }, border_color),
        egui::StrokeKind::Inside,
    );
    if focused {
        painter.rect_stroke(
            rect.expand(2.5),
            11,
            Stroke::new(1.5, palette.accent.gamma_multiply(0.55)),
            egui::StrokeKind::Outside,
        );
    }

    let inner = rect.shrink(6.0);
    let badge_rect = Rect::from_min_size(inner.left_top(), vec2(18.0, 16.0));
    let badge_fill = if kind == TileKind::Local || selected {
        palette.accent.gamma_multiply(0.20)
    } else {
        palette.glass(0.10)
    };
    let badge_fg = if kind == TileKind::Local || selected {
        palette.accent
    } else {
        palette.text_dim()
    };
    painter.rect_filled(badge_rect, 5, badge_fill);
    painter.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        index.to_string(),
        theme::bold(10.0),
        badge_fg,
    );

    let dot_pos = pos2(inner.right() - 4.0, badge_rect.center().y);
    match kind {
        TileKind::Local => {
            painter.circle_filled(dot_pos, 3.0, palette.accent);
        }
        TileKind::Reachable => {
            painter.circle_filled(dot_pos, 3.0, egui::Color32::from_rgb(75, 176, 112));
        }
        TileKind::Enabled => {
            painter.circle_stroke(dot_pos, 3.0, Stroke::new(1.3, palette.text_dim()));
        }
        TileKind::Paused => {
            painter.line_segment(
                [
                    pos2(dot_pos.x - 3.0, dot_pos.y),
                    pos2(dot_pos.x + 3.0, dot_pos.y),
                ],
                Stroke::new(1.5, palette.text_faint()),
            );
        }
    }

    let painter = painter.with_clip_rect(inner);
    let max_w = (inner.width() - 4.0).max(1.0);
    let mut name_job = egui::text::LayoutJob::simple(
        name.to_owned(),
        theme::semibold(12.0),
        palette.text(),
        max_w,
    );
    name_job.wrap.max_rows = 1;
    let name_galley = painter.layout_job(name_job);
    let mid_y = rect.center().y - 3.0;
    painter.galley(
        pos2(
            rect.center().x - name_galley.size().x / 2.0,
            mid_y - name_galley.size().y,
        ),
        name_galley,
        palette.text(),
    );

    let mut ip_job = egui::text::LayoutJob::simple(
        ip.to_owned(),
        theme::regular(10.0),
        palette.text_dim(),
        max_w,
    );
    ip_job.wrap.max_rows = 1;
    let ip_galley = painter.layout_job(ip_job);
    painter.galley(
        pos2(rect.center().x - ip_galley.size().x / 2.0, mid_y + 2.0),
        ip_galley,
        palette.text_dim(),
    );

    painter.text(
        pos2(rect.center().x, inner.bottom()),
        Align2::CENTER_BOTTOM,
        format!("{resolution} · {status}"),
        theme::regular(9.0),
        palette.text_faint(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_points_match_screen_edges() {
        let screen = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 80.0));
        let mark = |edge, fraction| {
            Crossing {
                edge,
                fraction,
                entering: true,
                started: 0.0,
            }
            .point(screen)
        };
        assert_eq!(mark(Position::Left, None), pos2(10.0, 60.0));
        assert_eq!(mark(Position::Right, Some(u16::MAX)), screen.right_bottom());
        assert_eq!(mark(Position::Top, Some(0)), screen.left_top());
        assert_eq!(mark(Position::Bottom, None), pos2(60.0, 100.0));
    }

    #[test]
    fn snap_preserves_edges_and_clamps_signed_offsets() {
        for edge in [
            Position::Left,
            Position::Right,
            Position::Top,
            Position::Bottom,
        ] {
            for offset in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                let placement = Placement { edge, offset };
                let local = Resolution::default().canvas_size();
                let peer = Resolution {
                    width: 2560,
                    height: 1440,
                }
                .canvas_size();
                assert!(Placement::snap(placement.center(local, peer), local, peer) == placement);
            }
        }
        let local = Resolution::default().canvas_size();
        let peer = Resolution::default().canvas_size();
        assert_eq!(Placement::snap(vec2(-150.0, 50.0), local, peer).offset, 1.0);
        assert_eq!(Placement::snap(vec2(4.0, -90.0), local, peer).offset, 0.0);
    }
}
