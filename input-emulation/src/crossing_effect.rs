// SPDX-License-Identifier: GPL-3.0-only
// Aperture adapted from Beamer by Toby George Read Kalkman (Kalkman Code).
// https://github.com/kalkman-code/beamer/blob/17edf46700ab7a7d96e984dabe0e61017a789702/core/fx_light.py
// Boundary transforms and rim styling follow fx_instrument.py and fx_material.py at that revision.

use crate::Edge;
use crate::crossing_settings::{
    CrossingAppearance, CrossingPreset, CrossingStyle, crossing_preset,
};
use input_event::screen_edge::{Monitor, landing_point};

#[path = "crossing_membrane.rs"]
mod membrane;
#[path = "crossing_pattern.rs"]
mod pattern;
#[path = "crossing_sparks.rs"]
mod sparks;

pub(crate) const DURATION: f32 = 0.62;
fn pixel(appearance: CrossingAppearance, colour: f32, alpha: f32) -> u32 {
    let brightness = appearance.brightness;
    let [r, g, b] = appearance
        .color
        .map(|c| (f32::from(c) * colour * brightness).round() as u32);
    ((alpha * brightness * 255.0).round() as u32) << 24 | r << 16 | g << 8 | b
}

pub(crate) fn reference_scale(display: Monitor, pixel_ratio: f32) -> f32 {
    let short_side = (display.right - display.left).min(display.bottom - display.top) as f32;
    (short_side * 0.045).max(24.0 * pixel_ratio) / 36.0
}

#[derive(Clone, Copy)]
pub(crate) struct Aperture {
    pub display: Monitor,
    pub point: (i32, i32),
    pub edge: Edge,
    pub departing: bool,
    pub reduced_motion: bool,
    pub dark: bool,
    pub scale: f32,
}

impl Aperture {
    pub fn bounds(self, outline: f32) -> (i32, i32, i32, i32) {
        let (x, y) = self.point;
        let scale = self.scale;
        let vertical = matches!(self.edge, Edge::Left | Edge::Right);
        let d = self.display;
        // The largest span is 132 points. Leave room for the round keyline.
        let along = ((134.0 + 2.0 * outline) * scale).ceil() as i32;
        let inward = ((30.0 + 2.0 * outline) * scale).ceil() as i32;
        let corner = (24.0 * scale).ceil() as i32;
        let corner_reach = along + inward;
        if let Some((right, bottom)) = self.corner(corner) {
            let (left, right) = if right {
                (d.right - corner_reach, d.right)
            } else {
                (d.left, d.left + corner_reach)
            };
            let (top, bottom) = if bottom {
                (d.bottom - corner_reach, d.bottom)
            } else {
                (d.top, d.top + corner_reach)
            };
            return (
                left.max(d.left),
                top.max(d.top),
                right.min(d.right),
                bottom.min(d.bottom),
            );
        }
        if vertical {
            let (left, right) = match self.edge {
                Edge::Left => (d.left, (d.left + inward).min(d.right)),
                _ => ((d.right - inward).max(d.left), d.right),
            };
            (
                left,
                (y - along).max(d.top),
                right,
                (y + along).min(d.bottom),
            )
        } else {
            let (top, bottom) = match self.edge {
                Edge::Top => (d.top, (d.top + inward).min(d.bottom)),
                _ => ((d.bottom - inward).max(d.top), d.bottom),
            };
            (
                (x - along).max(d.left),
                top,
                (x + along).min(d.right),
                bottom,
            )
        }
    }

    fn corner(self, distance: i32) -> Option<(bool, bool)> {
        if self.departing {
            return None;
        }
        let d = self.display;
        let (x, y) = self.point;
        let right = x > d.right - distance;
        let bottom = y > d.bottom - distance;
        ((right || x < d.left + distance) && (bottom || y < d.top + distance))
            .then_some((right, bottom))
    }

    fn path(self, elapsed: f32) -> [(f32, f32); 34] {
        let u = (elapsed / DURATION).clamp(0.0, 1.0);
        let opening = if self.reduced_motion {
            0.65
        } else if self.departing {
            1.0 + (std::f32::consts::PI * u).sin() * 0.8
        } else {
            (1.0 - u).powi(3)
        };
        let span = 38.0 + 52.0 * opening;
        let depth = 3.0 + 13.0 * opening;
        let corner = self.corner((24.0 * self.scale).ceil() as i32);
        let d = self.display;
        std::array::from_fn(|i| {
            let first = i < 17;
            let x = (-span + 2.0 * span * (i % 17) as f32 / 16.0) * if first { 1.0 } else { -1.0 };
            let y =
                3.0 + (1.0 - (x / span).powi(2)).max(0.0) * depth * if first { 1.0 } else { 0.18 };
            let (x, y) = (x * self.scale, y * self.scale);
            if let Some((right, bottom)) = corner {
                let (u, v) = if x >= 0.0 { (x + y, y) } else { (y, -x + y) };
                return (
                    (if right {
                        d.right as f32 - u
                    } else {
                        d.left as f32 + u
                    }),
                    (if bottom {
                        d.bottom as f32 - v
                    } else {
                        d.top as f32 + v
                    }),
                );
            }
            match self.edge {
                Edge::Left => (d.left as f32 + y, self.point.1 as f32 + x),
                Edge::Right => (d.right as f32 - y, self.point.1 as f32 + x),
                Edge::Top => (self.point.0 as f32 + x, d.top as f32 + y),
                Edge::Bottom => (self.point.0 as f32 + x, d.bottom as f32 - y),
            }
        })
    }

    /// Paint into a top-down, premultiplied BGRA surface.
    pub fn paint(
        self,
        pixels: &mut [u32],
        seconds: f32,
        appearance: CrossingAppearance,
        outline: f32,
    ) {
        let (left, top, right, _) = self.bounds(outline);
        let width = (right - left) as usize;
        let fade = 1.0 - (seconds / DURATION).clamp(0.0, 1.0);
        if width == 0 || fade == 0.0 {
            pixels.fill(0);
            return;
        }
        let path = self.path(seconds);
        let edges: [_; 34] = std::array::from_fn(|index| {
            let (ax, ay) = path[index];
            let (bx, by) = path[(index + 1) % path.len()];
            let (dx, dy) = (bx - ax, by - ay);
            (ax, ay, bx, by, dx, dy, (dx * dx + dy * dy).recip())
        });
        let stroke = self.scale * 0.7 * outline;
        let halo = stroke + self.scale * 0.8;
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (
                left as f32 + (i % width) as f32 + 0.5,
                top as f32 + (i / width) as f32 + 0.5,
            );
            let mut inside = false;
            let mut nearest = (halo + 1.0).powi(2);
            for &(ax, ay, bx, by, dx, dy, inverse) in &edges {
                if (ay > y) != (by > y) && x < ax + dx * (y - ay) / dy {
                    inside = !inside;
                }
                let pad = halo + 1.0;
                if x < ax.min(bx) - pad
                    || x > ax.max(bx) + pad
                    || y < ay.min(by) - pad
                    || y > ay.max(by) + pad
                {
                    continue;
                }
                let u = (((x - ax) * dx + (y - ay) * dy) * inverse).clamp(0.0, 1.0);
                nearest = nearest.min((x - ax - u * dx).powi(2) + (y - ay - u * dy).powi(2));
            }
            let distance = nearest.sqrt();
            let fill =
                (0.5 + if inside { distance } else { -distance }).clamp(0.0, 1.0) * 0.24 * fade;
            let keyline =
                (halo + 0.5 - distance).clamp(0.0, 1.0) * fade * if self.dark { 0.4 } else { 0.62 };
            let rim = (stroke + 0.5 - distance).clamp(0.0, 1.0) * fade;
            let colour = rim + fill * (1.0 - keyline) * (1.0 - rim);
            let alpha = rim + (keyline + fill * (1.0 - keyline)) * (1.0 - rim);
            *pixel = self::pixel(appearance, colour, alpha);
        }
    }
}

// Glow and Beam reference departure profiles are from Beamer core/effects.py at revision 17edf467.
pub(crate) struct CrossingEffect {
    aperture: Aperture,
    preset: CrossingPreset,
}

impl CrossingEffect {
    pub fn selected(aperture: Aperture) -> Option<Self> {
        Self::with_preset(aperture, crossing_preset())
    }

    fn with_preset(mut aperture: Aperture, preset: CrossingPreset) -> Option<Self> {
        let size = match preset.style {
            CrossingStyle::Off => return None,
            CrossingStyle::Glow | CrossingStyle::Beam if !aperture.departing => return None,
            CrossingStyle::Glow => preset.glow.width,
            CrossingStyle::Beam => preset.beam.width,
            CrossingStyle::Skin => preset.skin.size,
            CrossingStyle::Film => preset.film.size,
            CrossingStyle::Rupture => preset.rupture.size,
            CrossingStyle::Flint => preset.flint.size,
            CrossingStyle::Filings => preset.filings.size,
            CrossingStyle::Discharge => preset.discharge.size,
            CrossingStyle::Aperture => preset.aperture.size,
            style => Self::pattern_settings(preset, style).size,
        };
        aperture.scale *= size;
        Some(Self { aperture, preset })
    }

    pub fn duration(&self) -> f32 {
        if let Some(pattern) = self.pattern() {
            return pattern.duration();
        }
        match self.preset.style {
            CrossingStyle::Flint | CrossingStyle::Filings | CrossingStyle::Discharge => {
                self.sparks().duration()
            }
            CrossingStyle::Glow => GLOW_DURATION * self.preset.glow.appearance.duration,
            CrossingStyle::Beam => BEAM_DURATION * self.preset.beam.appearance.duration,
            CrossingStyle::Skin | CrossingStyle::Film | CrossingStyle::Rupture => {
                self.membrane().duration()
            }
            _ => DURATION * self.preset.aperture.appearance.duration,
        }
    }

    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        if let Some(pattern) = self.pattern() {
            return pattern.bounds();
        }
        let reach = match self.preset.style {
            CrossingStyle::Flint | CrossingStyle::Filings | CrossingStyle::Discharge => {
                return self.sparks().bounds();
            }
            CrossingStyle::Glow => 1.0,
            CrossingStyle::Beam => 0.45,
            CrossingStyle::Skin | CrossingStyle::Film | CrossingStyle::Rupture => {
                return self.membrane().bounds();
            }
            _ => return self.aperture.bounds(self.preset.aperture.outline),
        };
        let d = self.aperture.display;
        let depth = (36.0 * self.aperture.scale * reach).ceil() as i32;
        match self.aperture.edge {
            Edge::Left => (d.left, d.top, (d.left + depth).min(d.right), d.bottom),
            Edge::Right => ((d.right - depth).max(d.left), d.top, d.right, d.bottom),
            Edge::Top => (d.left, d.top, d.right, (d.top + depth).min(d.bottom)),
            Edge::Bottom => (d.left, (d.bottom - depth).max(d.top), d.right, d.bottom),
        }
    }

    fn membrane(&self) -> membrane::Membrane {
        let settings = match self.preset.style {
            CrossingStyle::Film => self.preset.film,
            CrossingStyle::Rupture => self.preset.rupture,
            _ => self.preset.skin,
        };
        membrane::Membrane::new(self.aperture, settings, self.preset.style)
    }

    fn pattern_settings(preset: CrossingPreset, style: CrossingStyle) -> crate::ApertureSettings {
        match style {
            CrossingStyle::Rule => preset.rule,
            CrossingStyle::Gauge => preset.gauge,
            CrossingStyle::Rangefinder => preset.rangefinder,
            CrossingStyle::Crease => preset.crease,
            CrossingStyle::Pleat => preset.pleat,
            CrossingStyle::Concertina => preset.concertina,
            CrossingStyle::Thread => preset.thread,
            CrossingStyle::Weave => preset.weave,
            CrossingStyle::Jacquard => preset.jacquard,
            _ => unreachable!(),
        }
    }

    fn pattern(&self) -> Option<pattern::Pattern> {
        let style = self.preset.style;
        match style {
            CrossingStyle::Rule
            | CrossingStyle::Gauge
            | CrossingStyle::Rangefinder
            | CrossingStyle::Crease
            | CrossingStyle::Pleat
            | CrossingStyle::Concertina
            | CrossingStyle::Thread
            | CrossingStyle::Weave
            | CrossingStyle::Jacquard => Some(pattern::Pattern::new(
                self.aperture,
                Self::pattern_settings(self.preset, style),
                style,
            )),
            _ => None,
        }
    }

    fn sparks(&self) -> sparks::Sparks {
        let (settings, profile) = match self.preset.style {
            CrossingStyle::Filings => (self.preset.filings, sparks::Profile::FILINGS),
            CrossingStyle::Discharge => (self.preset.discharge, sparks::Profile::DISCHARGE),
            _ => (self.preset.flint, sparks::Profile::FLINT),
        };
        sparks::Sparks::new(self.aperture, settings, profile)
    }

    pub fn paint(&self, pixels: &mut [u32], elapsed: f32) {
        if let Some(pattern) = self.pattern() {
            pattern.paint(pixels, elapsed);
            return;
        }
        if matches!(
            self.preset.style,
            CrossingStyle::Flint | CrossingStyle::Filings | CrossingStyle::Discharge
        ) {
            self.sparks().paint(pixels, elapsed);
            return;
        }
        if matches!(
            self.preset.style,
            CrossingStyle::Skin | CrossingStyle::Film | CrossingStyle::Rupture
        ) {
            self.membrane().paint(pixels, elapsed);
            return;
        }
        if self.preset.style == CrossingStyle::Beam {
            self.paint_beam(pixels, elapsed);
            return;
        }
        if self.preset.style != CrossingStyle::Glow {
            let settings = self.preset.aperture;
            self.aperture.paint(
                pixels,
                elapsed / settings.appearance.duration,
                settings.appearance,
                settings.outline,
            );
            return;
        }
        let (left, top, right, bottom) = self.bounds();
        let width = (right - left) as usize;
        let height = (bottom - top) as usize;
        if width == 0 || height == 0 {
            return;
        }
        let flash = (1.0 - elapsed / self.duration()).clamp(0.0, 1.0);
        let depth = self.aperture.scale
            * 36.0
            * if self.aperture.reduced_motion {
                1.0
            } else {
                0.35 + 0.65 * flash
            };
        let pixel = |offset: usize| {
            let coverage = (1..=10)
                .map(|band| (depth * band as f32 / 10.0 - offset as f32).clamp(0.0, 1.0))
                .sum::<f32>();
            let alpha = flash * (coverage / 10.0).powf(self.preset.glow.falloff);
            self::pixel(self.preset.glow.appearance, alpha, alpha)
        };
        match self.aperture.edge {
            Edge::Left | Edge::Right => {
                let (first, rem) = pixels.split_at_mut(width);
                for (x, p) in first.iter_mut().enumerate() {
                    *p = pixel(if matches!(self.aperture.edge, Edge::Left) {
                        x
                    } else {
                        width - 1 - x
                    });
                }
                for row in rem.chunks_exact_mut(width) {
                    row.copy_from_slice(first);
                }
            }
            Edge::Top | Edge::Bottom => {
                for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
                    row.fill(pixel(if matches!(self.aperture.edge, Edge::Top) {
                        y
                    } else {
                        height - 1 - y
                    }));
                }
            }
        }
    }
    fn paint_beam(&self, pixels: &mut [u32], elapsed: f32) {
        let (left, top, right, bottom) = self.bounds();
        let width = (right - left) as usize;
        let height = (bottom - top) as usize;
        if width == 0 || height == 0 {
            return;
        }
        let settings = self.preset.beam;
        let t = elapsed / settings.appearance.duration;
        let flash = (1.0 - t / GLOW_DURATION).clamp(0.0, 1.0);
        let finish = (1.0 - t / BEAM_DURATION).clamp(0.0, 1.0);
        let centre = if self.aperture.reduced_motion {
            0.95
        } else {
            0.95 + 1.3 * (1.0 - finish)
        };
        let base = flash.max(0.2);
        // Beamer builds the comet gradient from 25 equally spaced stops along the wall.
        let stops: [f32; 25] = std::array::from_fn(|i| {
            let reach = (1.0 - (i as f32 / 24.0 - centre).abs() / 0.15).max(0.0);
            flash.max(finish) * (base + (1.0 - base) * reach * reach)
        });
        let vertical = matches!(self.aperture.edge, Edge::Left | Edge::Right);
        let (length, thickness) = if vertical {
            (height, width)
        } else {
            (width, height)
        };
        let depth = 36.0 * self.aperture.scale;
        let profile: Vec<_> = (0..thickness)
            .map(|offset| {
                let coverage = [(0.05, 0.75), (0.16, 0.30), (0.45, 0.12)]
                    .into_iter()
                    .map(|(reach, alpha)| (depth * reach - offset as f32).clamp(0.0, 1.0) * alpha)
                    .sum::<f32>()
                    .min(1.0);
                coverage.powf(settings.falloff)
            })
            .collect();
        for along in 0..length {
            let at = (along as f32 + 0.5) * 24.0 / length as f32;
            let stop = (at as usize).min(23);
            let light = stops[stop] + (stops[stop + 1] - stops[stop]) * (at - stop as f32);
            for (inward, &coverage) in profile.iter().enumerate() {
                let index = match self.aperture.edge {
                    Edge::Left => along * width + inward,
                    Edge::Right => along * width + width - 1 - inward,
                    Edge::Top => inward * width + along,
                    Edge::Bottom => (height - 1 - inward) * width + along,
                };
                let alpha = light * coverage;
                pixels[index] = pixel(settings.appearance, alpha, alpha);
            }
        }
    }
}

const GLOW_DURATION: f32 = 0.18;
const BEAM_DURATION: f32 = 0.6;

/// An in-window crossing, using the same rasterizer and preset as the real overlay.
#[cfg(feature = "crossing-preview")]
pub struct CrossingPreview(CrossingEffect);

#[cfg(feature = "crossing-preview")]
impl CrossingPreview {
    pub fn new(
        size: [u16; 2],
        edge: Edge,
        fraction: u16,
        departing: bool,
        dark: bool,
        reduced_motion: bool,
        preset: CrossingPreset,
    ) -> Option<Self> {
        let display = Monitor {
            left: 0,
            top: 0,
            right: i32::from(size[0].min(4096)),
            bottom: i32::from(size[1].min(4096)),
        };
        if display.right < 2 || display.bottom < 2 {
            return None;
        }
        let mut point = landing_point(&[display], edge, fraction)?;
        if departing {
            match edge {
                Edge::Left => point.0 = display.left,
                Edge::Right => point.0 = display.right - 1,
                Edge::Top => point.1 = display.top,
                Edge::Bottom => point.1 = display.bottom - 1,
            }
        }
        CrossingEffect::with_preset(
            Aperture {
                display,
                point,
                edge,
                departing,
                dark,
                reduced_motion,
                scale: reference_scale(display, 1.0),
            },
            preset.bounded(),
        )
        .map(Self)
    }

    pub fn duration(&self) -> f32 {
        self.0.duration()
    }

    /// Paint premultiplied ARGB pixels and return the painted rectangle in panel pixels.
    pub fn paint(&self, pixels: &mut Vec<u32>, elapsed: f32) -> [i32; 4] {
        let (left, top, right, bottom) = self.0.bounds();
        pixels.resize(((right - left) * (bottom - top)) as usize, 0);
        self.0.paint(pixels, elapsed);
        [left, top, right, bottom]
    }
}

pub(crate) fn select_display(
    monitors: &[Monitor],
    edge: Edge,
    fraction: Option<u16>,
    departing: bool,
    landed: Option<(i32, i32)>,
    cursor: Option<(i32, i32)>,
) -> Option<(Monitor, (i32, i32))> {
    let contains = |d: &Monitor, (x, y)| d.left <= x && x < d.right && d.top <= y && y < d.bottom;
    if let Some(point) = landed.or_else(|| cursor.filter(|_| departing)) {
        if let Some(&display) = monitors.iter().find(|d| contains(d, point)) {
            let (x, y) = point;
            let distance = match edge {
                Edge::Left => x - display.left,
                Edge::Right => display.right - 1 - x,
                Edge::Top => y - display.top,
                Edge::Bottom => display.bottom - 1 - y,
            };
            if landed.is_some() || distance <= 32 {
                return Some((display, point));
            }
        }
    }
    let point = landing_point(monitors, edge, fraction.unwrap_or(u16::MAX / 2))?;
    monitors
        .iter()
        .copied()
        .find(|d| contains(d, point))
        .map(|d| (d, point))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_styles_paint_and_clear_on_every_edge_in_both_directions() {
        use CrossingStyle::{
            Concertina, Crease, Discharge, Filings, Gauge, Jacquard, Pleat, Rangefinder, Rule,
            Thread, Weave,
        };
        let styles = [
            Filings,
            Discharge,
            Rule,
            Gauge,
            Rangefinder,
            Crease,
            Pleat,
            Concertina,
            Thread,
            Weave,
            Jacquard,
        ];
        let mut signatures = std::collections::HashSet::new();
        for style in styles {
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                for departing in [true, false] {
                    let display = Monitor {
                        left: 0,
                        top: 0,
                        right: 300,
                        bottom: 220,
                    };
                    let effect = CrossingEffect::with_preset(
                        Aperture {
                            display,
                            point: landing_point(&[display], edge, u16::MAX / 2).unwrap(),
                            edge,
                            departing,
                            reduced_motion: false,
                            dark: true,
                            scale: 0.7,
                        },
                        CrossingPreset {
                            style,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                    let (left, top, right, bottom) = effect.bounds();
                    assert!(left >= 0 && top >= 0 && right <= 300 && bottom <= 220);
                    assert!(right > left && bottom > top);
                    let mut pixels = vec![0; ((right - left) * (bottom - top)) as usize];
                    effect.paint(&mut pixels, 0.09);
                    let painted = pixels.iter().filter(|&&p| p != 0).count();
                    assert!(painted > 0, "{style:?} {edge:?} departing={departing}");
                    if matches!(edge, Edge::Left) && departing {
                        let signature = pixels
                            .iter()
                            .fold(0_u64, |a, &v| a.rotate_left(5) ^ u64::from(v));
                        assert!(
                            signatures.insert(signature),
                            "duplicate frame for {style:?}"
                        );
                    }
                    effect.paint(&mut pixels, effect.duration());
                    assert!(pixels.iter().all(|&p| p == 0));
                }
            }
        }
    }

    #[test]
    fn beam_comet_leads_the_wall_light_and_clears_after_runoff() {
        let effect = CrossingEffect {
            aperture: Aperture {
                display: Monitor {
                    left: 0,
                    top: 0,
                    right: 800,
                    bottom: 600,
                },
                point: (0, 300),
                edge: Edge::Left,
                departing: true,
                reduced_motion: false,
                dark: true,
                scale: 1.0,
            },
            preset: CrossingPreset {
                style: CrossingStyle::Beam,
                ..Default::default()
            },
        };
        let (_, _, width, height) = effect.bounds();
        let mut pixels = vec![0; (width * height) as usize];
        effect.paint(&mut pixels, 0.03);
        assert!(pixels[590 * width as usize] > pixels[100 * width as usize]);
        assert!(pixels[0] > pixels[10]);
        effect.paint(&mut pixels, effect.duration());
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn glow_starts_on_the_selected_wall_and_fades_out() {
        let effect = CrossingEffect {
            aperture: Aperture {
                display: Monitor {
                    left: -400,
                    top: 0,
                    right: 0,
                    bottom: 300,
                },
                point: (-1, 150),
                edge: Edge::Right,
                departing: true,
                reduced_motion: false,
                dark: true,
                scale: 1.0,
            },
            preset: CrossingPreset {
                style: CrossingStyle::Glow,
                ..Default::default()
            },
        };
        assert_eq!(effect.bounds(), (-36, 0, 0, 300));
        let mut pixels = vec![0; 36 * 300];
        effect.paint(&mut pixels, 0.0);
        assert_eq!(pixels[35], 0xff5fd4f4);
        assert!(pixels[0] < pixels[35]);
        assert_eq!(&pixels[..36], &pixels[36..72]);
        effect.paint(&mut pixels, effect.duration());
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn aperture_opens_on_departure_and_closes_on_arrival() {
        let mut aperture = Aperture {
            display: Monitor {
                left: 0,
                top: 0,
                right: 800,
                bottom: 600,
            },
            point: (0, 300),
            edge: Edge::Left,
            departing: true,
            reduced_motion: false,
            dark: true,
            scale: 0.75,
        };
        assert!((reference_scale(aperture.display, 1.0) - 0.75).abs() < 0.001);
        // First and midpoint vertices from the pinned Beamer renderer at 800×600.
        let depart = aperture.path(0.31);
        assert!((depart[0].1 - 201.30).abs() < 0.001);
        assert!((depart[8].0 - 22.05).abs() < 0.001);
        assert!(aperture.path(DURATION / 2.0)[0].1 < aperture.path(0.0)[0].1);
        aperture.departing = false;
        let arrive = aperture.path(0.31);
        assert!((arrive[0].1 - 266.625).abs() < 0.001);
        assert!((arrive[8].0 - 5.71875).abs() < 0.001);
        assert!(aperture.path(DURATION / 2.0)[0].1 > aperture.path(0.0)[0].1);
        let (l, t, r, b) = aperture.bounds(1.0);
        let mut pixels = vec![0; ((r - l) * (b - t)) as usize];
        aperture.paint(&mut pixels, 0.2, CrossingAppearance::default(), 1.0);
        assert!(pixels.iter().any(|&pixel| pixel != 0));
        aperture.paint(&mut pixels, DURATION, CrossingAppearance::default(), 1.0);
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn reduced_motion_holds_the_geometry_and_keeps_to_the_selected_display() {
        let display = Monitor {
            left: -800,
            top: -120,
            right: 0,
            bottom: 480,
        };
        let (display, point) =
            select_display(&[display], Edge::Right, Some(16_384), false, None, None).unwrap();
        let aperture = Aperture {
            display,
            point,
            edge: Edge::Right,
            departing: false,
            reduced_motion: true,
            dark: true,
            scale: reference_scale(display, 1.0),
        };
        assert_eq!(aperture.path(0.05), aperture.path(0.5));
        let (left, top, right, bottom) = aperture.bounds(1.0);
        assert!(left >= display.left && top >= display.top);
        assert_eq!(right, display.right);
        assert!(bottom <= display.bottom);
    }
}
