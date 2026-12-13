// SPDX-License-Identifier: GPL-3.0-only
// Two Portals adapted from Beamer by Toby George Read Kalkman (Kalkman Code).
// https://github.com/kalkman-code/beamer/blob/17edf46700ab7a7d96e984dabe0e61017a789702/core/fx_two_portals.py

use super::{Aperture, Edge};
use crate::crossing_settings::{PORTAL_BLUE, PORTAL_ORANGE, TwoPortalsSettings};
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

const DEPART_SECONDS: f32 = 0.52;
const ARRIVE_SECONDS: f32 = 0.64;

pub(super) struct Portal {
    geometry: Aperture,
    settings: TwoPortalsSettings,
    center: (f32, f32),
    tangent: (f32, f32),
    corner: bool,
}

impl Portal {
    pub fn new(geometry: Aperture, settings: TwoPortalsSettings) -> Self {
        let d = geometry.display;
        let (x, y) = geometry.point;
        let scale = geometry.scale;
        let right = x - d.left > d.right - x;
        let bottom = y - d.top > d.bottom - y;
        let corner = !geometry.departing
            && ((x - d.left).min(d.right - x) as f32) < 12.0 * scale
            && ((y - d.top).min(d.bottom - y) as f32) < 12.0 * scale;
        let (x, y) = (x as f32, y as f32);
        let (x, y, tangent, inset) = if corner {
            let s = FRAC_1_SQRT_2;
            (
                if right {
                    d.right as f32 - 2.0 * scale
                } else {
                    d.left as f32 + 2.0 * scale
                },
                if bottom {
                    d.bottom as f32 - 2.0 * scale
                } else {
                    d.top as f32 + 2.0 * scale
                },
                (if bottom { -s } else { s }, if right { s } else { -s }),
                44.0,
            )
        } else {
            let tangent = match geometry.edge {
                Edge::Top => (1.0, 0.0),
                Edge::Right => (0.0, 1.0),
                Edge::Bottom => (-1.0, 0.0),
                Edge::Left => (0.0, -1.0),
            };
            (x, y, tangent, 24.0)
        };
        Self {
            geometry,
            settings,
            tangent,
            corner,
            center: (x - tangent.1 * inset * scale, y + tangent.0 * inset * scale),
        }
    }

    fn authored_duration(&self) -> f32 {
        if self.geometry.departing {
            DEPART_SECONDS
        } else {
            ARRIVE_SECONDS
        }
    }

    pub fn duration(&self) -> f32 {
        self.authored_duration() * self.settings.appearance.duration
    }

    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        let d = self.geometry.display;
        let (cos, sin) = self.tangent;
        let (cx, cy) = self.center;
        let scale = self.geometry.scale;
        let pad = 5.5 * self.settings.rim + 1.0;
        let rx = if self.corner { 27.0 } else { 38.0 };
        let ry = if self.corner { 12.0 } else { 17.0 };
        let dx = (cos * rx).hypot(sin * ry) * scale + pad * scale + 1.0;
        let dy = (sin * rx).hypot(cos * ry) * scale + pad * scale + 1.0;
        (
            ((cx - dx).floor() as i32).max(d.left),
            ((cy - dy).floor() as i32).max(d.top),
            ((cx + dx).ceil() as i32).min(d.right),
            ((cy + dy).ceil() as i32).min(d.bottom),
        )
    }

    fn timeline(&self, t: f32) -> (f32, f32, f32) {
        if self.geometry.reduced_motion {
            (0.85, unit(1.0 - t / self.authored_duration()), 0.5)
        } else if self.geometry.departing {
            (
                1.0 - ease_in_out(unit((t - 0.07) / 0.36)),
                1.0 - unit((t - 0.38) / 0.14),
                -3.0 * t,
            )
        } else {
            let open = if t < 0.12 {
                0.18 + ease_out(unit(t / 0.12))
            } else if t < 0.24 {
                1.18 - 0.18 * ease_out(unit((t - 0.12) / 0.12))
            } else {
                1.0 - ease_in_out(unit((t - 0.30) / 0.34))
            };
            (
                open,
                unit(t / 0.025) * (1.0 - unit((t - 0.52) / 0.12)),
                3.0 * t,
            )
        }
    }

    pub fn paint(&self, pixels: &mut [u32], elapsed: f32) {
        let (l, t, r, _) = self.bounds();
        let width = (r - l).max(0) as usize;
        let (open, alpha, phase) = self.timeline(elapsed / self.settings.appearance.duration);
        let alpha = alpha * self.settings.appearance.brightness;
        if width == 0 || elapsed >= self.duration() || alpha <= 0.0 {
            pixels.fill(0);
            return;
        }
        let scale = self.geometry.scale;
        let rx = if self.corner { 24.0 } else { 34.0 } * (0.8 + 0.2 * open) * scale;
        let ry = (if self.corner { 9.0 } else { 13.0 } * open).max(0.7) * scale;
        let rim = scale * self.settings.rim;
        let (base, mut cavity, mut energy, mut highlight, reference) = if self.geometry.departing {
            (
                self.settings.appearance.color,
                [5, 20, 36],
                [85, 200, 255],
                [211, 245, 255],
                PORTAL_BLUE,
            )
        } else {
            (
                self.settings.arrival_color,
                [39, 16, 6],
                [255, 179, 76],
                [255, 240, 208],
                PORTAL_ORANGE,
            )
        };
        if base != reference {
            cavity = base.map(|c| (f32::from(c) * 0.18) as u8);
            energy = base.map(|c| c.saturating_add((255 - c) / 3));
            highlight = base.map(|c| c.saturating_add(((255 - u16::from(c)) * 3 / 4) as u8));
        }
        let (cx, cy) = self.center;
        let (cos, sin) = self.tangent;
        let ellipse = Ellipse::new(rx, ry);
        let outer = Ellipse::new(rx + 2.0 * scale, ry + scale);
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let px = l as f32 + (i % width) as f32 + 0.5 - cx;
            let py = t as f32 + (i / width) as f32 + 0.5 - cy;
            let (x, y) = (px * cos + py * sin, -px * sin + py * cos);
            let distance = ellipse.distance(x, y);
            let mut rgba = [0.0; 4];
            blend(&mut rgba, cavity, unit(0.5 - distance) * alpha * 0.94);
            for (w, color, opacity) in [
                (11.0, base, 0.18),
                (7.0, base, 0.48),
                (4.5, base, 1.0),
                (2.2, energy, 1.0),
            ] {
                blend(
                    &mut rgba,
                    color,
                    unit(w * rim * 0.5 + 0.5 - distance.abs()) * alpha * opacity,
                );
            }
            if distance.abs() < 1.0 + rim {
                let angle = ellipse.angle(x, y);
                let opacity = arc_coverage(
                    angle,
                    phase,
                    ellipse.speed(angle),
                    distance,
                    rim * 0.625,
                    6,
                    false,
                );
                blend(&mut rgba, highlight, alpha * opacity);
            }
            if !self.geometry.reduced_motion {
                let distance = outer.distance(x, y);
                if distance.abs() < 1.0 + rim {
                    let angle = outer.angle(x, y);
                    let opacity = arc_coverage(
                        angle,
                        -phase,
                        outer.speed(angle),
                        distance,
                        rim * 0.55,
                        3,
                        true,
                    );
                    blend(&mut rgba, energy, alpha * opacity);
                }
            }
            let [r, g, b, a] = rgba.map(|channel| (255.0 * channel).round() as u32);
            *pixel = a << 24 | r << 16 | g << 8 | b;
        }
    }
}

struct Ellipse {
    rx: f32,
    ry: f32,
    inv_x: f32,
    inv_y: f32,
}

impl Ellipse {
    fn new(rx: f32, ry: f32) -> Self {
        Self {
            rx,
            ry,
            inv_x: rx.recip(),
            inv_y: ry.recip(),
        }
    }

    // Implicit ellipse distance near the rim. Accuracy falls off away from the rim,
    // where the pixel is already fully inside or outside the stroke.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let x = x * self.inv_x;
        let y = y * self.inv_y;
        (x * x + y * y - 1.0) / (2.0 * (x * self.inv_x).hypot(y * self.inv_y)).max(0.000_01)
    }

    fn angle(&self, x: f32, y: f32) -> f32 {
        (y * self.inv_y).atan2(x * self.inv_x)
    }

    fn speed(&self, angle: f32) -> f32 {
        let (sin, cos) = angle.sin_cos();
        (self.rx * sin).hypot(self.ry * cos)
    }
}

fn arc_coverage(
    angle: f32,
    phase: f32,
    speed: f32,
    distance: f32,
    half_stroke: f32,
    count: u8,
    outer: bool,
) -> f32 {
    let step = TAU / f32::from(count);
    let relative = (angle - phase).rem_euclid(TAU);
    // Rounding to the nearest centre also tests the cap immediately before an arc.
    let index = (relative / step).round() as u8;
    let sweep = if outer {
        0.16
    } else {
        0.26 + 0.06 * f32::from(index % 3)
    };
    let opacity = if outer || index % 2 == 0 { 0.65 } else { 0.95 };
    let offset = relative - f32::from(index) * step;
    let cap_distance = (-offset).max(offset - sweep).max(0.0) * speed;
    unit(half_stroke + 0.5 - distance.hypot(cap_distance)) * opacity
}

fn blend(dst: &mut [f32; 4], color: [u8; 3], alpha: f32) {
    let keep = 1.0 - alpha;
    for i in 0..3 {
        dst[i] = f32::from(color[i]) * (alpha / 255.0) + dst[i] * keep;
    }
    dst[3] = alpha + dst[3] * keep;
}

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x).powi(3)
}
fn ease_in_out(x: f32) -> f32 {
    if x < 0.5 {
        2.0 * x * x
    } else {
        1.0 - 2.0 * (1.0 - x).powi(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_event::screen_edge::Monitor;

    fn portal(departing: bool, point: (i32, i32), edge: Edge) -> Portal {
        Portal::new(
            Aperture {
                display: Monitor {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
                point,
                edge,
                departing,
                reduced_motion: false,
                dark: true,
                scale: 1.0,
            },
            TwoPortalsSettings::default(),
        )
    }

    fn render(portal: &Portal, time: f32) -> Vec<u32> {
        let (l, t, r, b) = portal.bounds();
        let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
        portal.paint(&mut pixels, time);
        pixels
    }

    #[test]
    fn departure_and_arrival_follow_beamer_timelines_and_colors() {
        let departing = portal(true, (0, 540), Edge::Left);
        assert_eq!(departing.duration(), 0.52);
        assert!((departing.timeline(0.25).0 - 0.5).abs() < 0.001);
        let arriving = portal(false, (1919, 540), Edge::Right);
        assert_eq!(arriving.duration(), 0.64);
        assert!((arriving.timeline(0.12).0 - 1.18).abs() < 0.001);
        assert!((arriving.timeline(0.24).0 - 1.0).abs() < 0.001);
        assert!(render(&arriving, 0.0).iter().all(|&p| p == 0));
        for (portal, color_shift) in [(&departing, 0), (&arriving, 16)] {
            let pixels = render(portal, 0.12);
            assert!(pixels.iter().any(|&p| ((p >> color_shift) & 255) > 170));
            assert!(pixels.iter().all(|&p| {
                [0, 8, 16]
                    .into_iter()
                    .all(|shift| ((p >> shift) & 255) <= (p >> 24))
            }));
            assert!(render(portal, portal.duration()).iter().all(|&p| p == 0));
        }
    }

    #[test]
    fn corner_and_reduced_motion_stay_bounded_with_custom_colors() {
        let mut arriving = portal(false, (1919, 1), Edge::Top);
        assert!(arriving.corner);
        assert!(arriving.center.0 < 1919.0 && arriving.center.1 > 1.0);
        let (l, t, r, b) = arriving.bounds();
        assert!(l >= 0 && t >= 0 && r <= 1920 && b <= 1080);
        arriving.geometry.reduced_motion = true;
        arriving.settings.arrival_color = [0, 0, 1];
        assert_eq!(arriving.timeline(0.12).0, arriving.timeline(0.42).0);
        assert_eq!(arriving.timeline(0.12).2, arriving.timeline(0.42).2);
        assert!(render(&arriving, 0.3).iter().any(|&p| p != 0));
    }
}
