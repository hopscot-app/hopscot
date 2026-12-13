// SPDX-License-Identifier: GPL-3.0-only
// Skin, Film and Rupture adapted from Beamer by Toby George Read Kalkman (Kalkman Code).
// https://github.com/kalkman-code/beamer/blob/e918475585904f76948df9cd4d8cee9bd6433d5b/core/fx_membrane.py
use super::{Aperture, Edge, pixel};
use crate::crossing_settings::{ApertureSettings, CrossingStyle};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const LEAVE: f32 = 0.45;
const ARRIVE: f32 = 0.6;
type Point = (f32, f32);

pub(super) struct Membrane {
    style: CrossingStyle,
    g: Aperture,
    settings: ApertureSettings,
    center: Point,
    corner: Option<(f32, f32)>,
}

impl Membrane {
    pub fn new(g: Aperture, settings: ApertureSettings, style: CrossingStyle) -> Self {
        let d = g.display;
        let (x, y) = (g.point.0 as f32, g.point.1 as f32);
        let (l, t, r, b) = (d.left as f32, d.top as f32, d.right as f32, d.bottom as f32);
        let limit = 20.0 * g.scale;
        let cx = if x - l < limit {
            Some((l, 1.0))
        } else if r - x < limit {
            Some((r, -1.0))
        } else {
            None
        };
        let cy = if y - t < limit {
            Some((t, 1.0))
        } else if b - y < limit {
            Some((b, -1.0))
        } else {
            None
        };
        let corner = if g.departing { None } else { cx.zip(cy) };
        let (center, corner) = if let Some(((x, sx), (y, sy))) = corner {
            ((x, y), Some((sx, sy)))
        } else {
            (
                match g.edge {
                    Edge::Left => (l, y),
                    Edge::Right => (r, y),
                    Edge::Top => (x, t),
                    Edge::Bottom => (x, b),
                },
                None,
            )
        };
        Self {
            style,
            g,
            settings,
            center,
            corner,
        }
    }

    fn reference_duration(&self) -> f32 {
        match (self.style, self.g.departing) {
            (CrossingStyle::Rupture, true) => 0.7,
            (CrossingStyle::Rupture, false) => 0.8,
            (CrossingStyle::Film, true) => 0.55,
            (CrossingStyle::Film, false) => 0.7,
            (_, true) => LEAVE,
            (_, false) => ARRIVE,
        }
    }

    pub fn duration(&self) -> f32 {
        self.reference_duration() * self.settings.appearance.duration
    }

    fn span(&self) -> f32 {
        match (self.style, self.g.departing) {
            (CrossingStyle::Rupture, true) => 220.0,
            (CrossingStyle::Rupture, false) => 118.0,
            (CrossingStyle::Film, true) => 150.0,
            (CrossingStyle::Film, false) | (_, true) => 110.0,
            (_, false) => 84.0,
        }
    }

    fn inset(&self) -> f32 {
        self.parameter(6.0, 7.0, 8.0)
    }

    fn parameter(&self, skin: f32, film: f32, rupture: f32) -> f32 {
        match self.style {
            CrossingStyle::Rupture => rupture,
            CrossingStyle::Film => film,
            _ => skin,
        }
    }

    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        let g = self.g;
        let d = g.display;
        let vertical = matches!(g.edge, Edge::Left | Edge::Right);
        let along = self.span();
        let inward = if g.departing {
            self.parameter(12.0, 28.0, 32.0)
        } else {
            self.parameter(60.0, 106.0, 120.0)
        };
        let pad = (2.0 + self.settings.outline) * g.scale + 1.0;
        let (dx, dy) = if self.corner.is_some() {
            (along.max(inward), along.max(inward))
        } else if vertical {
            (inward, along)
        } else {
            (along, inward)
        };
        let (x, y) = self.center;
        (
            ((x - dx * g.scale - pad).floor() as i32).max(d.left),
            ((y - dy * g.scale - pad).floor() as i32).max(d.top),
            ((x + dx * g.scale + pad).ceil() as i32).min(d.right),
            ((y + dy * g.scale + pad).ceil() as i32).min(d.bottom),
        )
    }

    fn time_state(&self, time: f32) -> (f32, f32, f32, f32) {
        let reduced = self.g.reduced_motion;
        let progress = time / self.reference_duration();
        let inset = self.inset();
        let width = self.parameter(2.0, 2.2, 2.6);
        if self.g.departing {
            let alpha = (1.0 - progress).max(0.0).powf(1.25) * (1.0 + 0.6 * (-18.0 * time).exp());
            let gap = if reduced {
                18.0
            } else {
                3.0 + self.parameter(300.0, 330.0, 420.0) * time
            };
            let offset = if reduced {
                -0.6 * inset
            } else {
                -inset * (-7.0 * time).exp() * (21.0 * time).cos()
            };
            (alpha, gap, offset, width * if reduced { 0.85 } else { 0.7 })
        } else {
            let alpha = if reduced {
                smooth(0.0, 0.05, time) * (1.0 - smooth(0.4, 1.0, progress))
            } else {
                1.0 - smooth(0.45, 1.0, progress)
            };
            let gap = if reduced {
                -1.0
            } else {
                self.parameter(16.0, 26.0, 34.0) * (1.0 - time / 0.2).max(0.0).powf(1.5)
            };
            let bulge = self.parameter(9.0, 14.0, 18.0);
            let offset = if reduced {
                0.45 * bulge
            } else {
                (bulge * (-6.5 * time).exp() * (17.0 * time).cos()).max(-0.7 * inset)
            };
            (alpha, gap, offset, width)
        }
    }

    pub fn paint(&self, pixels: &mut [u32], elapsed: f32) {
        pixels.fill(0);
        let (l, t, r, b) = self.bounds();
        if elapsed >= self.duration() || r <= l || b <= t {
            return;
        }
        let time = elapsed / self.settings.appearance.duration;
        let (alpha, gap, shift, line_width) = self.time_state(time);
        let reduced = self.g.reduced_motion;
        let departing = self.g.departing;
        let scale = self.g.scale;
        let rim = line_width * self.settings.outline * scale * 0.5;
        let halo = if self.g.dark { 0.8 } else { 1.2 } * scale;
        let ink = if self.g.dark { 0.32 } else { 0.58 };
        let taper = if departing { 0.45 } else { 0.5 };
        let end_taper = if departing { 24.0 } else { 20.0 };
        let span = self.span()
            * if !departing && self.corner.is_some() {
                0.85
            } else {
                1.0
            };
        let curl = if departing && !reduced {
            self.parameter(3.0, 5.0, 6.0) * (time * 14.0).min(1.0)
        } else {
            0.0
        };
        let profile = if reduced && departing {
            44.0
        } else if departing {
            34.0
        } else {
            30.0
        };
        let box_width = (r - l) as usize;
        let appearance = self.settings.appearance;
        let rupture = self.style == CrossingStyle::Rupture;
        if rupture && !departing {
            let progress = time / self.reference_duration();
            let radius = if reduced {
                64.0
            } else {
                10.0 + 104.0 * (1.0 - (1.0 - (time / 0.55).min(1.0)).powi(3))
            } * scale;
            let opacity = if reduced {
                0.5 * (PI * progress).sin()
            } else {
                0.6 * (1.0 - progress).powf(1.2)
            } * if self.g.dark { 1.0 } else { 0.7 };
            let stops: [f32; 17] = std::array::from_fn(|i| {
                let q = i as f32 / 16.0;
                opacity
                    * (0.5 + 0.5 * (q * TAU * 3.5).cos())
                    * (1.0 - q).powf(0.8)
                    * smooth(0.0, 0.15, q)
            });
            radial(
                pixels,
                (l, t, r, b),
                self.center,
                radius,
                |distance| {
                    let k = (distance / radius * 16.0).clamp(0.0, 16.0);
                    let i = (k as usize).min(15);
                    let value = stops[i] + (stops[i + 1] - stops[i]) * (k - i as f32);
                    pixel(appearance, value, value)
                },
                self.g.dark,
            );
        }
        let mut beads = [None; 2];
        let fringes = if self.style != CrossingStyle::Skin && departing {
            4
        } else {
            1
        };
        let mut scratch = if fringes > 1 || (rupture && !departing) {
            vec![0; pixels.len()]
        } else {
            Vec::new()
        };
        for fringe in 0..fringes {
            let spacing = self.parameter(0.0, 3.6, 4.0) * fringe as f32;
            let crowd = spacing * 0.62 * if reduced { 0.5 } else { 1.0 };
            let rim = if fringe == 0 {
                rim
            } else {
                (if self.g.dark { 1.1 } else { 1.4 }) * self.settings.outline * scale * 0.5
            };
            let halo_weight = if fringe == 0 {
                1.0
            } else if self.g.dark {
                0.7
            } else {
                0.4
            };
            let fringe_halo = halo * halo_weight;
            let alpha = alpha * if fringe == 0 { 1.0 } else { 0.8 };
            let contour = self.contour(span, self.inset() + spacing);
            let end = contour.last().map_or(0.0, |point| point.0);
            let origin = contour
                .iter()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(0.0, |point| point.0);
            let mut previous: Option<(Point, f32)> = None;
            let separate_layer = fringe > 0 || (rupture && !departing);
            let layer: &mut [u32] = if !separate_layer {
                pixels
            } else {
                scratch.fill(0);
                &mut scratch
            };
            for (track, _, point, normal) in contour {
                let d = track - origin;
                if d.abs() < gap {
                    previous = None;
                    continue;
                }
                let wave = if rupture && !departing && !reduced {
                    let front = d.abs() - 300.0 * time;
                    2.6 * (-3.0 * time - (front / 26.0).powi(2)).exp() * (front / 5.0).sin()
                } else {
                    0.0
                };
                let offset = (shift - crowd) * (-(d / profile).powi(2)).exp()
                    + curl * smooth(gap + 16.0, gap, d.abs())
                    + wave;
                let position = (
                    point.0 + normal.0 * offset * scale,
                    point.1 + normal.1 * offset * scale,
                );
                let opacity = (alpha
                    * (1.0 - smooth(taper * span, span, d.abs()))
                    * smooth(0.0, end_taper, track.min(end - track)))
                .clamp(0.0, 1.0);
                let sheen = rupture && departing && fringe == 0;
                if sheen && !reduced && opacity > 0.01 {
                    let bead = &mut beads[usize::from(d >= 0.0)];
                    if bead.is_none_or(|(distance, _, _): (f32, Point, f32)| d.abs() < distance) {
                        *bead = Some((d.abs(), position, opacity));
                    }
                }
                if let Some((start, start_alpha)) = previous {
                    let sheen_depth = if sheen {
                        (self.inset() + offset).max(0.0) * scale
                    } else {
                        0.0
                    };
                    let pad = rim + fringe_halo + 0.5 + sheen_depth;
                    let x0 = ((start.0.min(position.0) - pad).floor() as i32).max(l);
                    let y0 = ((start.1.min(position.1) - pad).floor() as i32).max(t);
                    let x1 = ((start.0.max(position.0) + pad).ceil() as i32).min(r);
                    let y1 = ((start.1.max(position.1) + pad).ceil() as i32).min(b);
                    let (dx, dy) = (position.0 - start.0, position.1 - start.1);
                    let inv_len = (dx * dx + dy * dy).max(f32::EPSILON).recip();
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let (px, py) = (x as f32 + 0.5 - start.0, y as f32 + 0.5 - start.1);
                            let k = ((px * dx + py * dy) * inv_len).clamp(0.0, 1.0);
                            let distance = (px - dx * k).hypot(py - dy * k);
                            let frame_alpha = start_alpha + (opacity - start_alpha) * k;
                            let color = coverage(rim, distance) * frame_alpha;
                            let outline = coverage(rim + fringe_halo, distance)
                                * frame_alpha
                                * ink
                                * halo_weight;
                            let mut candidate =
                                pixel(appearance, color, color + outline * (1.0 - color));
                            if sheen_depth > 0.0 {
                                let outward = -(px - dx * k) * normal.0 - (py - dy * k) * normal.1;
                                let end = (px * dx + py * dy) * inv_len;
                                if (0.0..=1.0).contains(&end) {
                                    let fill = (outward + 0.5)
                                        .min(sheen_depth - outward + 0.5)
                                        .clamp(0.0, 1.0)
                                        * frame_alpha
                                        * if self.g.dark { 0.2 } else { 0.3 };
                                    candidate = composite(
                                        pixel(appearance, fill, fill),
                                        candidate,
                                        self.g.dark,
                                    );
                                }
                            }
                            let dst = &mut layer[(y - t) as usize * box_width + (x - l) as usize];
                            if candidate > *dst {
                                *dst = candidate;
                            }
                        }
                    }
                }
                previous = Some((position, opacity));
            }

            if separate_layer {
                for (dst, &src) in pixels.iter_mut().zip(scratch.iter()) {
                    *dst = composite(*dst, src, self.g.dark);
                }
            }
        }

        for (_, center, alpha) in beads.into_iter().flatten() {
            let radius = (1.4 + 2.2 * (time * 6.0).min(1.0)) * scale;
            radial(
                pixels,
                (l, t, r, b),
                center,
                radius + 1.2 * scale + 0.5,
                |distance| {
                    let color = coverage(radius, distance) * alpha;
                    let outline = coverage(radius + 1.2 * scale, distance) * alpha * ink;
                    pixel(appearance, color, color + outline * (1.0 - color))
                },
                self.g.dark,
            );
        }

        let ripples: &[(f32, f32, f32, f32)] = if departing {
            &[]
        } else if self.style == CrossingStyle::Rupture {
            &[
                (0.0, 0.6, 70.0, 36.0),
                (0.08, 0.6, 96.0, 64.0),
                (0.16, 0.6, 118.0, 92.0),
            ]
        } else if self.style == CrossingStyle::Film {
            &[(0.0, 0.55, 74.0, 44.0), (0.09, 0.55, 104.0, 80.0)]
        } else {
            &[(0.0, 0.5, 58.0, 40.0)]
        };
        for (index, &(delay, duration, reach, still)) in ripples.iter().enumerate() {
            let age = time - delay;
            if age < 0.0 || age >= duration {
                continue;
            }
            let progress = age / duration;
            let radius = if reduced {
                still
            } else {
                8.0 + (reach - 8.0) * (1.0 - (1.0 - progress).powi(3))
            } * scale;
            let alpha = (if reduced {
                (PI * progress).sin()
            } else {
                (1.0 - progress).powf(1.3)
            }) * if index == 0 { 1.0 } else { 0.85 };
            let rim = (if reduced { 1.5 } else { 2.6 - 1.7 * progress })
                * scale
                * self.settings.outline
                * 0.5;
            let (cx, cy) = self.center;
            let extent = radius + rim + halo + 0.5;
            let y0 = ((cy - extent).floor() as i32).max(t);
            let y1 = ((cy + extent).ceil() as i32).min(b);
            let x0 = ((cx - extent).floor() as i32).max(l);
            let x1 = ((cx + extent).ceil() as i32).min(r);
            for y in y0..y1 {
                for x in x0..x1 {
                    let distance =
                        ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - radius).abs();
                    let color = coverage(rim, distance) * alpha;
                    let outline = coverage(rim + halo, distance) * alpha * ink;
                    let source = pixel(appearance, color, color + outline * (1.0 - color));
                    let dst = &mut pixels[(y - t) as usize * box_width + (x - l) as usize];
                    *dst = composite(*dst, source, self.g.dark);
                }
            }
        }
    }

    fn contour(&self, span: f32, inset: f32) -> Vec<(f32, f32, Point, Point)> {
        let scale = self.g.scale;
        let (cx, cy) = self.center;
        let mut points = Vec::new();
        let mut add_line = |start: f32, end: f32, map: &dyn Fn(f32) -> (Point, Point)| {
            let n = ((end - start).abs() / 4.0).ceil() as u32;
            for i in u32::from(!points.is_empty())..=n {
                points.push(map(start + (end - start) * i as f32 / n as f32));
            }
        };
        let anchor = if let Some((sx, sy)) = self.corner {
            let center = inset + 22.0;
            let arm = (center + 12.0).max(span);
            let map = |x, y| (cx + sx * x * scale, cy + sy * y * scale);
            add_line(arm, center, &|u| (map(u, inset), (0.0, sy)));
            add_line(0.0, FRAC_PI_2 * 22.0, &|u| {
                let (sin, cos) = (-FRAC_PI_2 - u / 22.0).sin_cos();
                (
                    map(center + 22.0 * cos, center + 22.0 * sin),
                    (-sx * cos, -sy * sin),
                )
            });
            add_line(center, arm, &|u| (map(inset, u), (sx, 0.0)));
            let near = center - 22.0 * std::f32::consts::FRAC_1_SQRT_2;
            map(near, near)
        } else {
            let (tangent, normal) = match self.g.edge {
                Edge::Top => ((1.0, 0.0), (0.0, 1.0)),
                Edge::Bottom => ((1.0, 0.0), (0.0, -1.0)),
                Edge::Left => ((0.0, 1.0), (1.0, 0.0)),
                Edge::Right => ((0.0, 1.0), (-1.0, 0.0)),
            };
            let anchor = (cx + inset * normal.0 * scale, cy + inset * normal.1 * scale);
            add_line(-span, span, &|u| {
                (
                    (
                        anchor.0 + u * scale * tangent.0,
                        anchor.1 + u * scale * tangent.1,
                    ),
                    normal,
                )
            });
            anchor
        };
        let mut last = points[0].0;
        let mut track = 0.0;
        points
            .into_iter()
            .map(|(point, normal)| {
                track += (point.0 - last.0).hypot(point.1 - last.1) / scale;
                last = point;
                let d = (point.0 - anchor.0).powi(2) + (point.1 - anchor.1).powi(2);
                (track, d, point, normal)
            })
            .collect()
    }
}

fn radial(
    pixels: &mut [u32],
    bounds: (i32, i32, i32, i32),
    center: Point,
    radius: f32,
    color: impl Fn(f32) -> u32,
    dark: bool,
) {
    let (l, t, r, b) = bounds;
    let (cx, cy) = center;
    let width = (r - l) as usize;
    let (x0, x1) = (
        ((cx - radius).floor() as i32).max(l),
        ((cx + radius).ceil() as i32).min(r),
    );
    let (y0, y1) = (
        ((cy - radius).floor() as i32).max(t),
        ((cy + radius).ceil() as i32).min(b),
    );
    for y in y0..y1 {
        for x in x0..x1 {
            let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            if distance <= radius {
                let dst = &mut pixels[(y - t) as usize * width + (x - l) as usize];
                *dst = composite(*dst, color(distance), dark);
            }
        }
    }
}

pub(super) fn composite(dst: u32, source: u32, additive: bool) -> u32 {
    let remain = 255 - (source >> 24);
    let channel = |shift: u32| {
        let src = (source >> shift) & 255;
        let dst = (dst >> shift) & 255;
        let combined = if additive {
            (src + dst).min(255)
        } else {
            src + (dst * remain + 127) / 255
        };
        combined << shift
    };
    channel(24) | channel(16) | channel(8) | channel(0)
}

fn coverage(radius: f32, distance: f32) -> f32 {
    (radius + 0.5 - distance).clamp(0.0, 1.0)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_event::screen_edge::Monitor;

    fn skin(departing: bool, point: (i32, i32), reduced_motion: bool) -> Membrane {
        Membrane::new(
            Aperture {
                display: Monitor {
                    left: 0,
                    top: 0,
                    right: 800,
                    bottom: 600,
                },
                point,
                edge: Edge::Left,
                departing,
                reduced_motion,
                dark: true,
                scale: 1.0,
            },
            ApertureSettings::default(),
            CrossingStyle::Skin,
        )
    }

    #[test]
    fn rupture_retracts_faster_and_draws_its_third_arrival_ripple() {
        let mut leaving = skin(true, (0, 300), false);
        leaving.style = CrossingStyle::Rupture;
        assert_eq!(leaving.duration(), 0.7);
        assert!((leaving.time_state(0.1).1 - 45.0).abs() < 0.001);
        let mut arriving = skin(false, (0, 300), false);
        arriving.style = CrossingStyle::Rupture;
        assert_eq!(arriving.duration(), 0.8);
        let (l, t, r, b) = arriving.bounds();
        let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
        arriving.paint(&mut pixels, 0.69);
        let row = (300 - t) as usize * (r - l) as usize;
        assert!(pixels[row + 115..row + 120].iter().any(|&pixel| pixel != 0));
        arriving.paint(&mut pixels, arriving.duration());
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn film_uses_four_fringe_slots_and_the_longer_arrival_bounds() {
        let mut departure = skin(true, (0, 300), false);
        departure.style = CrossingStyle::Film;
        assert_eq!(departure.duration(), 0.55);
        let (l, t, r, b) = departure.bounds();
        let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
        departure.paint(&mut pixels, 0.1);
        assert!(pixels.iter().any(|&p| p != 0));
        let mut arrival = skin(false, (0, 300), false);
        arrival.style = CrossingStyle::Film;
        assert_eq!(arrival.duration(), 0.7);
        assert!(arrival.bounds().2 > 104);
        let (l, t, r, b) = arrival.bounds();
        let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
        arrival.paint(&mut pixels, 0.62);
        assert!(pixels.iter().any(|&p| p != 0));
        arrival.paint(&mut pixels, arrival.duration());
        assert!(pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn skin_retracts_then_heals_and_renders_in_the_overlay() {
        let leaving = skin(true, (0, 300), false);
        assert_eq!(leaving.duration(), 0.45);
        assert!((leaving.time_state(0.2).1 - 63.0).abs() < 0.001);
        let arriving = skin(false, (1, 1), false);
        assert_eq!(arriving.duration(), 0.6);
        assert_eq!(arriving.time_state(0.0).1, 16.0);
        assert_eq!(arriving.time_state(0.2).1, 0.0);
        assert!(arriving.corner.is_some());
        let still = skin(false, (0, 300), true);
        assert_eq!(still.time_state(0.0).2, still.time_state(0.2).2);
        for effect in [leaving, arriving, still] {
            let (l, t, r, b) = effect.bounds();
            let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
            effect.paint(&mut pixels, 0.10);
            assert!(pixels.iter().any(|&p| p != 0));
            effect.paint(&mut pixels, effect.duration());
            assert!(pixels.iter().all(|&p| p == 0));
        }
    }
}
