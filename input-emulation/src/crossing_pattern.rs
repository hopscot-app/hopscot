// SPDX-License-Identifier: GPL-3.0-only
// Instrument, Folio and Selvedge adapted from Beamer v1.5.21 by Toby George Read Kalkman.
// https://github.com/kalkman-code/beamer/tree/e918475585904f76948df9cd4d8cee9bd6433d5b/core

use std::f32::consts::{PI, TAU};

use super::{Aperture, Edge, membrane::composite, pixel};
use crate::{ApertureSettings, CrossingStyle};

type Point = (f32, f32);

pub(super) struct Pattern {
    geometry: Aperture,
    settings: ApertureSettings,
    style: CrossingStyle,
}

impl Pattern {
    pub fn new(geometry: Aperture, settings: ApertureSettings, style: CrossingStyle) -> Self {
        Self {
            geometry,
            settings,
            style,
        }
    }

    fn authored_duration(&self) -> f32 {
        use CrossingStyle::*;
        match self.style {
            Rule if self.geometry.departing => 0.45,
            Rule => 0.60,
            Gauge if self.geometry.departing => 0.60,
            Gauge => 0.70,
            Rangefinder => 0.80,
            Crease | Thread => 0.48,
            Pleat => 0.62,
            Weave => 0.64,
            _ => 0.78,
        }
    }

    pub fn duration(&self) -> f32 {
        self.authored_duration() * self.settings.appearance.duration
    }

    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        use CrossingStyle::*;
        let g = self.geometry;
        let d = g.display;
        let (x, y) = g.point;
        let (along, inward) = match self.style {
            Rule => (78.0, 54.0),
            Gauge => (115.0, 115.0),
            Rangefinder => (158.0, 123.0),
            Crease => (99.0, 22.0),
            Pleat => (183.0, 38.0),
            Concertina => (292.0, 58.0),
            Thread => (52.0, 52.0),
            Weave => (92.0, 61.0),
            _ => (137.0, 70.0),
        };
        let along = ((along + 3.0 * self.settings.outline) * g.scale).ceil() as i32;
        let inward = ((inward + 3.0 * self.settings.outline) * g.scale).ceil() as i32;
        match g.edge {
            Edge::Left => (
                d.left,
                (y - along).max(d.top),
                (x + inward).min(d.right),
                (y + along).min(d.bottom),
            ),
            Edge::Right => (
                (x - inward).max(d.left),
                (y - along).max(d.top),
                d.right,
                (y + along).min(d.bottom),
            ),
            Edge::Top => (
                (x - along).max(d.left),
                d.top,
                (x + along).min(d.right),
                (y + inward).min(d.bottom),
            ),
            Edge::Bottom => (
                (x - along).max(d.left),
                (y - inward).max(d.top),
                (x + along).min(d.right),
                d.bottom,
            ),
        }
    }

    pub fn paint(&self, pixels: &mut [u32], elapsed: f32) {
        pixels.fill(0);
        let t = elapsed / self.settings.appearance.duration;
        if t >= self.authored_duration() {
            return;
        }
        let g = self.geometry;
        let (x, y) = g.point;
        let edge_point = match g.edge {
            Edge::Left => (g.display.left, y),
            Edge::Right => (g.display.right, y),
            Edge::Top => (x, g.display.top),
            Edge::Bottom => (x, g.display.bottom),
        };
        let mut canvas = Canvas {
            effect: self,
            bounds: self.bounds(),
            pixels,
            origin: edge_point,
        };
        match self.style {
            CrossingStyle::Rule => self.rule(&mut canvas, t),
            CrossingStyle::Gauge => self.gauge(&mut canvas, t),
            CrossingStyle::Rangefinder => self.rangefinder(&mut canvas, t),
            CrossingStyle::Crease => self.folio(&mut canvas, t, 0),
            CrossingStyle::Pleat => self.folio(&mut canvas, t, 1),
            CrossingStyle::Concertina => self.folio(&mut canvas, t, 2),
            CrossingStyle::Thread => self.selvedge(&mut canvas, t, 0),
            CrossingStyle::Weave => self.selvedge(&mut canvas, t, 1),
            CrossingStyle::Jacquard => self.selvedge(&mut canvas, t, 2),
            _ => unreachable!(),
        }
    }

    fn step(&self, time: f32, count: f32) -> f32 {
        let x = unit(time) * count;
        let mut index = x.floor();
        let lead = 0.6 * (1.0 - self.settings.appearance.duration.max(1.0).recip());
        if index + 1.0 < count && x >= index + 1.0 - lead {
            index += 1.0;
        }
        let early = if index > 0.0 { lead } else { 0.0 };
        unit((index + unit((x - index + early) / (0.4 + early))) / count)
    }

    fn rule(&self, c: &mut Canvas<'_>, t: f32) {
        let reduced = self.geometry.reduced_motion;
        let (reach, count, opacity) = if self.geometry.departing {
            let u = t / 0.45;
            if reduced {
                (72.0, 12, 1.0 - self.step(u, 4.0))
            } else {
                (72.0 * (1.0 - self.step(u, 4.0)), 12, fade(t, 0.3375, 0.45))
            }
        } else {
            (24.0, 4, fade(t, 0.38, 0.60))
        };
        if self.geometry.departing {
            c.line((-reach, 2.0), (reach, 2.0), 1.0, 0.65, opacity * 0.45);
        }
        for sign in [-1.0, 1.0] {
            for index in 1..=count {
                let d = index as f32 * 6.0;
                if d <= reach {
                    let major = if self.geometry.departing {
                        index % 3 == 0
                    } else {
                        index == 4
                    };
                    c.line(
                        (sign * d, 2.0),
                        (sign * d, if major { 12.0 } else { 7.0 }),
                        1.25,
                        1.0,
                        opacity,
                    );
                }
            }
        }
        c.line(
            (0.0, 2.0),
            (0.0, if self.geometry.departing { 17.0 } else { 12.0 }),
            1.5,
            1.0,
            opacity,
        );
        if !self.geometry.departing {
            c.origin = self.geometry.point;
            let phase = if reduced {
                1.0
            } else {
                self.step(t / 0.28, 3.0)
            };
            c.cross(40.0 - 18.0 * phase, 9.0, opacity);
        }
    }

    fn gauge(&self, c: &mut Canvas<'_>, t: f32) {
        let reduced = self.geometry.reduced_motion;
        if self.geometry.departing {
            let opacity = if reduced {
                1.0 - self.step(t / 0.60, 4.0)
            } else {
                fade(t, 0.4, 0.6)
            };
            let shut = if reduced {
                1.0
            } else {
                self.step(t / 0.36, 4.0)
            };
            let inner = 46.0 * (1.0 - shut);
            c.arc(49.0, PI, 2.0, opacity);
            for i in 0..=16 {
                let angle = i as f32 * PI / 16.0;
                c.line(
                    radial(angle, if i % 4 == 0 { 36.0 } else { 41.0 }),
                    radial(angle, 46.0),
                    1.25,
                    1.0,
                    opacity * 0.9,
                );
            }
            for i in 0..6 {
                let angle = i as f32 * TAU / 6.0 + shut * PI / 6.0;
                let a = radial(angle, inner);
                let v = radial(angle + PI / 2.0, (46.0_f32.powi(2) - inner.powi(2)).sqrt());
                c.line(a, (a.0 + v.0, a.1 + v.1), 1.25, 0.8, opacity);
            }
        } else {
            c.origin = self.geometry.point;
            let phase = if reduced {
                1.0
            } else {
                self.step(t / 0.34, 4.0)
            };
            let r = 96.0 - 66.0 * phase;
            let opacity = fade(t, 0.46, 0.70);
            let flash = if t >= 0.30 { fade(t, 0.30, 0.44) } else { 0.0 };
            c.arc(r, TAU, 1.5, opacity);
            for j in 0..24 {
                let a = j as f32 * TAU / 24.0 + phase * PI / 3.0;
                c.line(
                    radial(a, r),
                    radial(a, r - if j % 6 == 0 { 8.0 } else { 4.0 }),
                    1.25 + 0.5 * flash,
                    0.6 + 0.4 * phase,
                    opacity,
                );
            }
            c.cross(r + 3.0, 12.0, opacity);
        }
    }

    fn rangefinder(&self, c: &mut Canvas<'_>, t: f32) {
        let reduced = self.geometry.reduced_motion;
        let departing = self.geometry.departing;
        let opacity = fade(t, 0.55, 0.80);
        let phase = if reduced {
            1.0
        } else {
            self.step(t / 0.40, 4.0)
        };
        let jaw = if departing {
            150.0
                * (1.0
                    - if reduced {
                        1.0
                    } else {
                        self.step(t / 0.42, 4.0)
                    })
        } else {
            104.0 * phase
        };
        for sign in [-1.0, 1.0] {
            for j in 1..=(jaw / 6.0) as usize {
                let x = sign * j as f32 * 6.0;
                c.line(
                    (x, 1.0),
                    (x, if j % 5 == 0 { 13.0 } else { 6.0 }),
                    1.25,
                    1.0,
                    opacity,
                );
            }
            let x = sign * jaw;
            let depth = if departing { 26.0 } else { 22.0 };
            c.line((x, 0.0), (x, depth), 2.0, 1.0, opacity);
            if departing {
                c.quad(
                    [
                        (x, 0.0),
                        (sign * 150.0, 0.0),
                        (sign * 150.0, depth),
                        (x, depth),
                    ],
                    0.0,
                    opacity * 0.5,
                );
                c.line((x, depth), (sign * 150.0, depth), 1.0, 0.68, opacity);
            } else {
                c.line((x, depth), (x + sign * 7.0, depth), 2.0, 1.0, opacity);
            }
        }
        if departing {
            let slit = if reduced {
                70.0
            } else {
                70.0 * (1.0 - self.step(t / 0.55, 5.0))
            };
            c.line((0.0, 0.0), (0.0, slit), 2.5, 1.0, opacity);
            for index in -1..=1 {
                let x = index as f32 * 9.0;
                c.line((x, 30.0), (x, 32.0), 2.0, 0.9, opacity);
            }
        } else {
            c.origin = self.geometry.point;
            let r = 96.0 - 62.0 * phase;
            let flash = if t >= 0.34 { fade(t, 0.34, 0.52) } else { 0.0 };
            c.arc(r, TAU, 1.5, opacity);
            for j in 0..36 {
                let angle = (j as f32 + phase * 8.0) * TAU / 36.0;
                c.line(
                    radial(angle, r),
                    radial(angle, r + if j % 9 == 0 { 9.0 } else { 4.0 }),
                    1.1 + 0.4 * flash,
                    0.7 + 0.3 * flash,
                    opacity * 0.85,
                );
            }
            c.cross(r + 12.0, 10.0, opacity);
            let b = r * 0.66;
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    let corner = (sx * b, sy * b);
                    c.line(
                        (sx * (b - 9.0), sy * b),
                        corner,
                        1.75,
                        0.8 + 0.2 * flash,
                        opacity,
                    );
                    c.line(
                        corner,
                        (sx * b, sy * (b - 9.0)),
                        1.75,
                        0.8 + 0.2 * flash,
                        opacity,
                    );
                }
            }
        }
    }

    fn folio(&self, c: &mut Canvas<'_>, t: f32, level: usize) {
        let u = t / self.authored_duration();
        let span = [48.0, 90.0, 144.0][level];
        let count = [2, 6, 12][level];
        let depth = [12.0, 28.0, 46.0][level];
        let (motion, gap, alpha) = if self.geometry.reduced_motion {
            (0.65, 0.0, 1.0 - u)
        } else if self.geometry.departing {
            (1.0 - ease(u), span * ease(u / 0.8), fade(u, 0.58, 1.0))
        } else {
            (
                1.0 - ease(u) + 0.22 * (PI * u).sin(),
                span * (1.0 - ease(u / 0.55)) * 0.5,
                fade(u, 0.58, 1.0),
            )
        };
        let step = 2.0 * span / count as f32;
        let ridge = |i: usize| {
            3.0 + depth
                * motion
                * (PI * i as f32 / count as f32).sin().max(0.0).powf(0.7)
                * if i.is_multiple_of(2) { 0.64 } else { 1.0 }
        };
        for i in 0..count {
            let a = -span + i as f32 * step + if i < count / 2 { -gap } else { gap };
            let b = a + step;
            let ra = ridge(i);
            let rb = ridge(i + 1);
            c.quad(
                [(a, 2.0), (a, ra), (b, rb), (b, 2.0)],
                [0.71, 0.51, 0.82][i % 3],
                alpha * 0.9,
            );
            c.line((a, 2.0), (a, ra), 1.0, 0.9, alpha * 0.9);
            c.line((a, ra), (b, rb), 1.0, 1.0, alpha * 0.9);
            if level == 2 {
                for k in [0.34, 0.67] {
                    c.line(
                        (a, lerp(2.0, ra, k)),
                        (b, lerp(2.0, rb, k)),
                        0.65,
                        0.85,
                        alpha * 0.45,
                    );
                }
            }
        }
    }

    fn selvedge(&self, c: &mut Canvas<'_>, t: f32, level: usize) {
        let u = t / self.authored_duration();
        let (tension, opening, alpha) = if self.geometry.reduced_motion {
            (0.55, 0.0, 1.0 - u)
        } else if self.geometry.departing {
            (
                1.0 - ease(u),
                (PI * ease(u)).sin() * 29.0,
                fade(u, 0.55, 1.0),
            )
        } else {
            (
                0.65 * (1.0 - ease(u)),
                24.0 * (1.0 - ease(u / 0.65)),
                fade(u, 0.55, 1.0),
            )
        };
        let span = [48.0, 88.0, 132.0][level];
        let rows = [2, 4, 6][level];
        let samples = [8, 10, 12][level];
        let envelope = |x: f32| (1.0 - (x / span).powi(2)).max(0.0);
        if level > 0 {
            let count = if level == 2 { 8 } else { 5 };
            for i in -count..=count {
                let x = i as f32 * 14.0;
                let env = (1.0 - x.abs() / span).max(0.0);
                c.line(
                    (x, 2.0),
                    (
                        x + (opening * env).copysign(if x == 0.0 { 1.0 } else { x }),
                        5.0 + (rows - 1) as f32 * 4.0 + 13.0 * tension * env,
                    ),
                    1.0,
                    0.7,
                    alpha * 0.62,
                );
            }
        }
        for row in 0..rows {
            let yarn = |x| {
                let split = opening * envelope(x) * if row % 2 == 0 { -0.12 } else { 1.0 };
                (7.0 + row as f32 * 4.0
                    + (10.0 + 5.0 * level as f32) * tension * envelope(x)
                    + split)
                    .max(2.0)
            };
            let step = 2.0 * span / samples as f32;
            for segment in 0..samples {
                let a = -span + segment as f32 * step;
                let b = a + step;
                let wave = if level < 2 { 3.0 } else { 7.0 }
                    * (1.0 - 0.65 * tension)
                    * if (segment + row) % 2 == 0 { 1.0 } else { -1.0 };
                let y1 = (yarn(a + step / 3.0) + wave).max(2.0);
                let y2 = (yarn(b - step / 3.0) + wave).max(2.0);
                let mut previous = (a, yarn(a));
                for j in 1..=8 {
                    let t = j as f32 / 8.0;
                    let inv = 1.0 - t;
                    let next = (
                        lerp(a, b, t),
                        yarn(a) * inv.powi(3)
                            + 3.0 * y1 * inv * inv * t
                            + 3.0 * y2 * inv * t * t
                            + yarn(b) * t.powi(3),
                    );
                    c.line(
                        previous,
                        next,
                        if level == 0 { 1.8 } else { 1.6 },
                        [1.0, 0.73, 0.85][row % 3],
                        alpha,
                    );
                    previous = next;
                }
            }
        }
        if level > 0 {
            for i in -4..=4 {
                let x = i as f32 * 14.0;
                let y = 9.0 + ((10.0 + 5.0 * level as f32) * tension + opening) * envelope(x);
                c.line(
                    (x - 2.0, y - 1.0),
                    (x + 2.0, y + 1.0),
                    2.1,
                    1.0,
                    alpha * 0.85,
                );
            }
        }
    }
}

struct Canvas<'a> {
    effect: &'a Pattern,
    bounds: (i32, i32, i32, i32),
    pixels: &'a mut [u32],
    origin: (i32, i32),
}

impl Canvas<'_> {
    fn point(&self, (along, inward): Point) -> Point {
        let (x, y) = match self.effect.geometry.edge {
            Edge::Left => (inward, along),
            Edge::Right => (-inward, along),
            Edge::Top => (along, inward),
            Edge::Bottom => (along, -inward),
        };
        let scale = self.effect.geometry.scale;
        (
            self.origin.0 as f32 + x * scale,
            self.origin.1 as f32 + y * scale,
        )
    }

    fn region(&mut self, points: &[Point], pad: f32, mut raster: impl FnMut(Point, u32) -> u32) {
        let (l, t, r, b) = self.bounds;
        let width = (r - l) as usize;
        let left = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let right = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let top = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let bottom = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        for y in ((top - pad).floor() as i32).max(t)..((bottom + pad).ceil() as i32).min(b) {
            for x in ((left - pad).floor() as i32).max(l)..((right + pad).ceil() as i32).min(r) {
                let at = (y - t) as usize * width + (x - l) as usize;
                self.pixels[at] = raster((x as f32 + 0.5, y as f32 + 0.5), self.pixels[at]);
            }
        }
    }

    fn line(&mut self, a: Point, b: Point, width: f32, tone: f32, opacity: f32) {
        if opacity <= 0.0 {
            return;
        }
        let a = self.point(a);
        let b = self.point(b);
        let scale = self.effect.geometry.scale;
        let radius = width * self.effect.settings.outline * scale * 0.5;
        let halo = 0.8 * scale;
        let shade = if self.effect.geometry.dark { 0.4 } else { 0.62 };
        let ink = self.effect.settings.appearance;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let inverse = (dx * dx + dy * dy).max(f32::EPSILON).recip();
        self.region(&[a, b], radius + halo + 0.5, |(x, y), dst| {
            let (x, y) = (x - a.0, y - a.1);
            let u = unit((x * dx + y * dy) * inverse);
            let d = (x - dx * u).hypot(y - dy * u);
            let fill = unit(radius + 0.5 - d) * opacity;
            let outline = unit(radius + halo + 0.5 - d) * opacity * shade;
            composite(
                composite(dst, pixel(ink, 0.0, outline), false),
                pixel(ink, fill * tone, fill),
                false,
            )
        });
    }

    fn quad(&mut self, points: [Point; 4], tone: f32, opacity: f32) {
        let points = points.map(|p| self.point(p));
        let ink = self.effect.settings.appearance;
        self.region(&points, 0.5, |(x, y), dst| {
            let cross = |i: usize| {
                let a = points[i];
                let b = points[(i + 1) % 4];
                (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0)
            };
            if (0..4).all(|i| cross(i) >= 0.0) || (0..4).all(|i| cross(i) <= 0.0) {
                composite(dst, pixel(ink, tone * opacity, opacity), false)
            } else {
                dst
            }
        });
    }

    fn arc(&mut self, r: f32, angle: f32, width: f32, alpha: f32) {
        let steps = if angle > PI { 64 } else { 32 };
        let mut previous = radial(0.0, r);
        for index in 1..=steps {
            let next = radial(angle * index as f32 / steps as f32, r);
            self.line(previous, next, width, 1.0, alpha);
            previous = next;
        }
    }

    fn cross(&mut self, radius: f32, length: f32, alpha: f32) {
        for i in 0..4 {
            let angle = i as f32 * PI / 2.0;
            self.line(
                radial(angle, radius),
                radial(angle, radius + length),
                1.5,
                1.0,
                alpha,
            );
        }
    }
}

fn radial(angle: f32, radius: f32) -> Point {
    let (sin, cos) = angle.sin_cos();
    (cos * radius, sin * radius)
}

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
fn ease(x: f32) -> f32 {
    1.0 - (1.0 - unit(x)).powi(3)
}
fn fade(x: f32, begin: f32, end: f32) -> f32 {
    1.0 - unit((x - begin) / (end - begin))
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
