// SPDX-License-Identifier: GPL-3.0-only
// Flint, Filings, and Discharge adapted from Beamer by Toby George Read Kalkman (Kalkman Code).
// https://github.com/kalkman-code/beamer/blob/e918475585904f76948df9cd4d8cee9bd6433d5b/core/fx_sparks.py

use super::{Aperture, Edge, membrane::composite, pixel};
use crate::crossing_settings::ApertureSettings;

type Point = (f32, f32);

#[derive(Clone, Copy)]
pub(super) struct Profile {
    gather: u32,
    radius: f32,
    half_streak: f32,
    implode: f32,
    core: f32,
    flash: f32,
    depart: f32,
    arrive: f32,
    count: u32,
    velocity: f32,
    drag: f32,
    gravity: f32,
    life: f32,
    pop: f32,
    still: (u32, f32, f32),
    branches: u32,
}

impl Profile {
    pub const FLINT: Self = Self {
        gather: 8,
        radius: 40.0,
        half_streak: 3.5,
        implode: 0.14,
        core: 13.0,
        flash: 0.0,
        depart: 0.4,
        arrive: 0.45,
        count: 12,
        velocity: 420.0,
        drag: 7.0,
        gravity: 260.0,
        life: 0.45,
        pop: 11.0,
        still: (5, 8.0, 16.0),
        branches: 0,
    };
    pub const FILINGS: Self = Self {
        gather: 24,
        radius: 72.0,
        half_streak: 5.25,
        implode: 0.20,
        core: 18.0,
        flash: 70.0,
        depart: 0.55,
        arrive: 0.65,
        count: 26,
        velocity: 500.0,
        drag: 6.5,
        gravity: 320.0,
        life: 0.62,
        pop: 20.0,
        still: (9, 12.0, 26.0),
        branches: 0,
    };
    pub const DISCHARGE: Self = Self {
        gather: 40,
        radius: 104.0,
        half_streak: 7.0,
        implode: 0.24,
        core: 26.0,
        flash: 120.0,
        depart: 0.75,
        arrive: 0.78,
        count: 30,
        velocity: 600.0,
        drag: 6.0,
        gravity: 260.0,
        life: 0.72,
        pop: 30.0,
        still: (13, 14.0, 34.0),
        branches: 9,
    };
}

pub(super) struct Sparks {
    profile: Profile,
    geometry: Aperture,
    settings: ApertureSettings,
    origin: Point,
    normal: Point,
    corner: bool,
}

impl Sparks {
    pub fn new(geometry: Aperture, settings: ApertureSettings, profile: Profile) -> Self {
        let g = geometry;
        let d = g.display;
        let mut origin = (g.point.0 as f32, g.point.1 as f32);
        let mut normal = match g.edge {
            Edge::Left => (1.0, 0.0),
            Edge::Right => (-1.0, 0.0),
            Edge::Top => (0.0, 1.0),
            Edge::Bottom => (0.0, -1.0),
        };
        let dir = |v: f32, lo: i32, hi: i32| {
            if v - (lo as f32) < 30.0 * g.scale {
                1.0
            } else if (hi as f32) - v < 30.0 * g.scale {
                -1.0
            } else {
                0.0
            }
        };
        if !g.departing {
            if normal.0 == 0.0 {
                normal.0 = dir(origin.0, d.left, d.right);
            } else {
                normal.1 = dir(origin.1, d.top, d.bottom);
            }
        }
        let corner = normal.0 != 0.0 && normal.1 != 0.0;
        if corner {
            origin = (
                if normal.0 > 0.0 {
                    d.left as f32
                } else {
                    d.right as f32
                },
                if normal.1 > 0.0 {
                    d.top as f32
                } else {
                    d.bottom as f32
                },
            );
            origin = add(origin, normal, 3.0 * g.scale);
            let k = std::f32::consts::FRAC_1_SQRT_2;
            normal = (normal.0 * k, normal.1 * k);
        } else if g.departing {
            origin = add(origin, normal, g.scale);
        }
        Self {
            profile,
            geometry,
            settings,
            origin,
            normal,
            corner,
        }
    }

    fn authored_duration(&self) -> f32 {
        if self.geometry.departing {
            self.profile.depart
        } else {
            self.profile.arrive
        }
    }

    pub fn duration(&self) -> f32 {
        self.authored_duration() * self.settings.appearance.duration
    }

    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        let d = self.geometry.display;
        let p = self.profile;
        let reach = if self.geometry.reduced_motion {
            (p.still.2 * 1.55).max(27.0)
        } else if self.geometry.departing {
            (p.radius * 0.4 + p.half_streak + 7.0).max(p.flash + 4.0)
        } else if p.flash == 0.0 {
            90.0
        } else {
            p.velocity / p.drag + 0.5 * p.gravity * p.life.powi(2) + 8.0
        };
        let pad = (reach + self.settings.outline * 2.0) * self.geometry.scale;
        let (x, y) = self.origin;
        (
            ((x - pad).floor() as i32).max(d.left),
            ((y - pad).floor() as i32).max(d.top),
            ((x + pad).ceil() as i32).min(d.right),
            ((y + pad).ceil() as i32).min(d.bottom),
        )
    }

    pub fn paint(&self, pixels: &mut [u32], elapsed: f32) {
        pixels.fill(0);
        if elapsed >= self.duration() {
            return;
        }
        let t = elapsed / self.settings.appearance.duration;
        let g = self.geometry;
        let p = self.profile;
        let scale = g.scale;
        let start = self.origin;
        let spread = if self.corner { 0.66 } else { 1.34 };
        let mut stroke = |a, b, width, opacity| {
            self.draw(
                pixels,
                a,
                b,
                width * scale * self.settings.outline * 0.5,
                opacity,
                false,
            );
        };
        if g.reduced_motion {
            let length = if g.departing {
                (p.still.1, p.still.2)
            } else {
                (p.still.1 * 1.5, p.still.2 * 1.5)
            };
            let fade = if g.departing {
                1.0 - t / p.depart
            } else if t < 0.08 {
                0.35 + 0.65 * t / 0.08
            } else {
                1.0 - unit((t - 0.08) / (p.arrive - 0.08))
            };
            for i in 0..p.still.0 {
                let direction = rotate(
                    self.normal,
                    spread * 0.92 * (2.0 * i as f32 / (p.still.0 - 1) as f32 - 1.0),
                );
                let end = if i % 2 == 0 {
                    length.1
                } else {
                    length.0 + (length.1 - length.0) * 0.72
                };
                stroke(
                    add(start, direction, length.0 * scale),
                    add(start, direction, end * scale),
                    1.6,
                    fade,
                );
            }
            self.draw(
                pixels,
                start,
                start,
                (if g.departing {
                    p.core * 0.7
                } else {
                    p.pop * 0.8
                }) * scale,
                fade * if g.departing { 0.8 } else { 0.9 },
                true,
            );
            self.draw(
                pixels,
                start,
                start,
                (if g.departing { 2.2 } else { 2.4 }) * scale,
                fade,
                false,
            );
        } else if g.departing {
            let u = unit(t / p.implode);
            if u < 1.0 {
                let sink = add(start, self.normal, -9.0 * scale);
                for i in 0..p.gather {
                    let dir = rotate(self.normal, (2.0 * hash(i * 7 + 1) - 1.0) * spread);
                    let q = add(
                        start,
                        dir,
                        p.radius * 0.4 * (0.3 + 0.7 * hash(i * 7 + 2).sqrt()) * scale,
                    );
                    let dx = sink.0 - q.0;
                    let dy = sink.1 - q.1;
                    let k = p.half_streak * (1.0 - u) * scale / dx.hypot(dy).max(f32::EPSILON);
                    stroke(
                        add(add(q, (dx, dy), (u - 0.32).max(0.0).powi(2)), (dx, dy), -k),
                        add(add(q, (dx, dy), u * u), (dx, dy), k),
                        1.3 + 0.9 * u,
                        1.0,
                    );
                }
                if p.branches > 0 {
                    let tangent = (-self.normal.1, self.normal.0);
                    for i in 0..8 {
                        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                        let distance = p.radius * 1.3 * (1.0 - (hash(i * 5 + 200) + 1.7).fract());
                        let at = |d| {
                            add(
                                add(start, self.normal, 2.5 * scale),
                                tangent,
                                side * d * scale,
                            )
                        };
                        stroke(
                            at(distance * (1.0 - unit(u - 0.35).powi(2)) + 4.0),
                            at(distance * (1.0 - u * u)),
                            1.5,
                            1.0 - 0.5 * u,
                        );
                    }
                }
            }
            if p.branches > 0 && t < 0.14 {
                let tangent = (-self.normal.1, self.normal.0);
                for (index, side) in [-1.0, 1.0].into_iter().enumerate() {
                    let from = add(start, tangent, side * p.flash * 0.8 * scale);
                    let delta = (start.0 - from.0, start.1 - from.1);
                    let mut previous = from;
                    for step in 1..=7 {
                        let fraction = step as f32 / 7.0;
                        let offset = (hash((40 + index as u32) * 13 + step) * 2.0 - 1.0)
                            * 14.0
                            * scale
                            * (std::f32::consts::PI * fraction).sin();
                        let next = add(add(from, delta, fraction), self.normal, offset);
                        stroke(previous, next, 1.1, 1.0 - t / 0.14);
                        previous = next;
                    }
                }
            }
            let fade = 1.0 - t / p.depart;
            let tangent = (-self.normal.1, self.normal.0);
            let flash = p.flash * (1.0 - unit(t / (p.depart * 0.85))).powi(3) * scale;
            if flash > 0.5 {
                for side in [-1.0, 1.0] {
                    for index in 0..8 {
                        let from = index as f32 / 8.0;
                        let to = (index + 1) as f32 / 8.0;
                        stroke(
                            add(start, tangent, side * from * flash),
                            add(start, tangent, side * to * flash),
                            2.0,
                            fade * (1.0 - from),
                        );
                    }
                }
            }
            self.draw(
                pixels,
                start,
                start,
                p.core * 1.3 * (1.0 - unit(t / (p.implode + 0.1)).powi(2)) * scale,
                1.0,
                true,
            );
            let fade = 1.0 - t / p.depart;
            self.draw(pixels, start, start, 3.0 * fade * scale, fade, false);
        } else {
            let pop = unit(t / 0.16);
            self.draw(
                pixels,
                start,
                start,
                p.pop * (0.35 + 0.65 * (1.0 - (1.0 - pop).powi(3))) * scale,
                1.0 - pop,
                true,
            );
            for i in 0..p.count {
                let n = i * 5 + 101;
                let age = t - hash(n + 3) * 0.04;
                let life = p.life * (0.5 + 0.5 * hash(n + 2));
                if age <= 0.0 {
                    continue;
                }
                let direction = rotate(
                    self.normal,
                    (2.0 * hash(n) - 1.0) * spread * if self.corner { 1.0 } else { 0.86 },
                );
                let velocity = p.velocity * (0.5 + 0.5 * hash(n + 1));
                let spark = |origin, dir, v, time| spark(origin, dir, v, time, scale, p);
                if i < p.branches {
                    let split = life * 0.42;
                    let branch_age = age - split;
                    let branch_life = life * 0.55;
                    if branch_age > 0.0 && branch_age < branch_life {
                        let origin = spark(start, direction, velocity, split);
                        let speed = velocity * (-p.drag * split).exp() * 0.45;
                        let fade = 1.0 - branch_age / branch_life;
                        for side in [-1.0, 1.0] {
                            let dir = rotate(direction, side * (0.5 + 0.4 * hash(n + 3)));
                            self.draw(
                                pixels,
                                spark(origin, dir, speed, (branch_age - 0.03).max(0.0)),
                                spark(origin, dir, speed, branch_age),
                                (0.8 + 0.6 * fade) * scale * self.settings.outline * 0.5,
                                fade,
                                false,
                            );
                        }
                    }
                }
                if age >= life {
                    continue;
                }
                let head = spark(start, direction, velocity, age);
                let tail = spark(start, direction, velocity, (age - 0.045).max(0.0));
                let fade = 1.0 - age / life;
                let flick = if i % 3 != 0 {
                    1.0
                } else {
                    0.7 + 0.3 * (age * 70.0 + i as f32).cos()
                };
                self.draw(
                    pixels,
                    tail,
                    head,
                    (0.9 + 1.1 * fade) * scale * self.settings.outline * 0.5,
                    fade.powf(0.45) * flick,
                    false,
                );
            }
            let fade = 1.0 - unit(t / 0.3);
            self.draw(pixels, start, start, 2.6 * fade * scale, fade, false);
        }
    }

    fn draw(&self, pixels: &mut [u32], a: Point, b: Point, radius: f32, opacity: f32, glow: bool) {
        if opacity <= 0.01 || radius <= 0.2 {
            return;
        }
        let (l, t, r, bottom) = self.bounds();
        let width = (r - l).max(0) as usize;
        let halo = if glow {
            0.0
        } else if self.geometry.dark {
            0.9
        } else {
            0.7
        } * self.geometry.scale;
        let pad = radius + halo + 0.5;
        let x0 = ((a.0.min(b.0) - pad).floor() as i32).max(l);
        let x1 = ((a.0.max(b.0) + pad).ceil() as i32).min(r);
        let y0 = ((a.1.min(b.1) - pad).floor() as i32).max(t);
        let y1 = ((a.1.max(b.1) + pad).ceil() as i32).min(bottom);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let inv_len = (dx * dx + dy * dy).max(f32::EPSILON).recip();
        let ink = if self.geometry.dark { 0.3 } else { 0.62 };
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                let k = unit((px * dx + py * dy) * inv_len);
                let d = (px - dx * k).hypot(py - dy * k);
                let value = if glow {
                    let q = d / radius;
                    if q < 0.28 {
                        1.0 - q * (0.5 / 0.28)
                    } else {
                        0.5 * unit((1.0 - q) / 0.72)
                    }
                } else {
                    unit(radius + 0.5 - d)
                } * opacity;
                let dst = &mut pixels[(y - t) as usize * width + (x - l) as usize];
                if !glow {
                    let shade = unit(radius + halo + 0.5 - d) * opacity * ink;
                    *dst = composite(*dst, pixel(self.settings.appearance, 0.0, shade), false);
                }
                *dst = composite(
                    *dst,
                    pixel(self.settings.appearance, value, value),
                    self.geometry.dark,
                );
            }
        }
    }
}

fn add(origin: Point, direction: Point, distance: f32) -> Point {
    (
        origin.0 + direction.0 * distance,
        origin.1 + direction.1 * distance,
    )
}
fn rotate(n: Point, angle: f32) -> Point {
    let (sin, cos) = angle.sin_cos();
    (n.0 * cos - n.1 * sin, n.0 * sin + n.1 * cos)
}
fn spark(origin: Point, dir: Point, velocity: f32, t: f32, scale: f32, p: Profile) -> Point {
    let pos = add(
        origin,
        dir,
        velocity / p.drag * (1.0 - (-p.drag * t).exp()) * scale,
    );
    (pos.0, pos.1 + 0.5 * p.gravity * t * t * scale)
}
fn hash(n: u32) -> f32 {
    let x = (f64::from(n) * 127.1 + 311.7).sin() * 43758.5453;
    (x - x.floor()) as f32
}
fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_event::screen_edge::Monitor;

    #[test]
    fn flint_has_a_bounded_fan_and_finishes_transparent() {
        for departing in [true, false] {
            let effect = Sparks::new(
                Aperture {
                    display: Monitor {
                        left: 0,
                        top: 0,
                        right: 1920,
                        bottom: 1080,
                    },
                    point: (0, 540),
                    edge: Edge::Left,
                    departing,
                    reduced_motion: false,
                    dark: true,
                    scale: 1.0,
                },
                ApertureSettings::default(),
                Profile::FLINT,
            );
            let (l, t, r, b) = effect.bounds();
            assert_eq!(effect.duration(), if departing { 0.4 } else { 0.45 });
            let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
            effect.paint(&mut pixels, 0.07);
            assert!(pixels.iter().any(|&p| p != 0));
            effect.paint(&mut pixels, effect.duration());
            assert!(pixels.iter().all(|&p| p == 0));
        }
    }
}
