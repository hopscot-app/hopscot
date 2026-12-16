use egui::{self, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use hopscot_ui::theme::Palette;
use lan_mouse_ipc::Position;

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
    #[cfg(test)]
    fn canvas_size(self) -> Vec2 {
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

    pub(crate) fn paint(
        self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        screen: Rect,
        palette: Palette,
    ) {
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
