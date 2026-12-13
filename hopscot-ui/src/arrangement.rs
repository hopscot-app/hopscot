use egui::{self, Align2, Pos2, Rect, Response, Sense, Stroke, Vec2, pos2, vec2};
use hopscot_ui::theme::{self, Palette};
use lan_mouse_ipc::{ClientHandle, Position};

#[derive(Clone, Copy, PartialEq)]
pub struct Placement {
    pub edge: Position,
    pub offset: f32,
}

pub struct Screen<'a> {
    pub handle: ClientHandle,
    pub name: &'a str,
    pub status: &'static str,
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

const LOCAL: Vec2 = vec2(154.0, 94.0);
const PEER: Vec2 = vec2(120.0, 68.0);
const GAP: f32 = 12.0;

impl Placement {
    fn center(self) -> Vec2 {
        let reach = (LOCAL + PEER) / 2.0 + Vec2::splat(GAP);
        let shift = LOCAL / 2.0 * self.offset;
        match self.edge {
            Position::Left => vec2(-reach.x, shift.y),
            Position::Right => vec2(reach.x, shift.y),
            Position::Top => vec2(shift.x, -reach.y),
            Position::Bottom => vec2(shift.x, reach.y),
        }
    }

    fn snap(center: Vec2) -> Self {
        let reach = (LOCAL + PEER) / 2.0 + Vec2::splat(GAP);
        let (edge, along, half) = if (center.x / reach.x).abs() >= (center.y / reach.y).abs() {
            (
                if center.x < 0.0 {
                    Position::Left
                } else {
                    Position::Right
                },
                center.y,
                LOCAL.y / 2.0,
            )
        } else {
            (
                if center.y < 0.0 {
                    Position::Top
                } else {
                    Position::Bottom
                },
                center.x,
                LOCAL.x / 2.0,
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
    screens: &[Screen<'_>],
    selected: Option<ClientHandle>,
    editable: bool,
    drag: &mut Option<Drag>,
    crossing: Option<Crossing>,
) -> (Option<ClientHandle>, Option<(ClientHandle, Placement)>) {
    let width = ui.available_width();
    let scale = ((width - 24.0) / (LOCAL.x + 2.0 * (PEER.x + GAP))).clamp(0.35, 1.0);
    let height = (LOCAL.y + 2.0 * (PEER.y + GAP)) * scale + 24.0;
    let (canvas, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(canvas);
    let center = canvas.center();
    painter.rect_filled(canvas, 12, palette.bg());

    let guide = Stroke::new(1.0, palette.glass(0.09));
    painter.hline(canvas.x_range().shrink(12.0), center.y, guide);
    painter.vline(center.x, canvas.y_range().shrink(12.0), guide);
    let local = Rect::from_center_size(center, LOCAL * scale);
    tile(&painter, local, "This computer", "Local", true, palette);

    let mut selection = None;
    let mut edit = None;
    for screen in screens
        .iter()
        .filter(|s| Some(s.handle) != selected)
        .chain(screens.iter().filter(|s| Some(s.handle) == selected))
    {
        let rect = Rect::from_center_size(center + screen.placement.center() * scale, PEER * scale);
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
                edit = Some((
                    screen.handle,
                    Placement::snap(active.start.center() + delta / scale),
                ));
            }
            if response.drag_stopped() {
                *drag = None;
            }
        }
        tile(
            &painter,
            rect,
            screen.name,
            screen.status,
            Some(screen.handle) == selected || response.has_focus(),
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

fn tile(
    painter: &egui::Painter,
    rect: Rect,
    name: &str,
    detail: &str,
    emphasized: bool,
    palette: Palette,
) {
    painter.rect(
        rect,
        8,
        palette.surface(),
        Stroke::new(
            if emphasized { 1.5 } else { 1.0 },
            if emphasized {
                palette.accent
            } else {
                palette.glass(0.16)
            },
        ),
        egui::StrokeKind::Inside,
    );
    let painter = painter.with_clip_rect(rect.shrink(4.0));
    let mut name = egui::text::LayoutJob::simple(
        name.to_owned(),
        theme::semibold(12.0),
        palette.text(),
        (rect.width() - 10.0).max(1.0),
    );
    name.wrap.max_rows = 1;
    let label = painter.layout_job(name);
    let y = rect.center().y;
    painter.galley(
        pos2(
            rect.center().x - label.size().x / 2.0,
            y - label.size().y - 1.0,
        ),
        label,
        palette.text(),
    );
    painter.text(
        pos2(rect.center().x, y + 4.0),
        Align2::CENTER_TOP,
        detail,
        theme::regular(10.0),
        palette.text_dim(),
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
                assert!(Placement::snap(placement.center()) == placement);
            }
        }
        assert_eq!(Placement::snap(vec2(-150.0, 50.0)).offset, 1.0);
        assert_eq!(Placement::snap(vec2(4.0, -90.0)).offset, 0.0);
    }
}
