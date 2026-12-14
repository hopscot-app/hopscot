//! Wheel easing and touchpad coasting adapted from grapedjuice/ytm-rs.
//! Upstream source and GPL-3.0-only attribution are recorded in UPSTREAM.md.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};

/// How far one wheel notch scrolls, in points.
const NOTCH_PX: f32 = 70.0;
/// A wheel glide's time constant, seconds (settles in ~0.18 s).
const GLIDE: f32 = 0.06;
/// A touchpad coast's time constant, seconds: it goes the lift-off speed × this far.
/// GTK 4's kinetic scrolling slows the same way (friction 4/s).
const COAST: f32 = 0.25;
/// How much of a swipe's end sets its lift-off speed, seconds (GTK 4 uses 150 ms too).
const SPEED_WINDOW: f64 = 0.15;

/// How far a touchpad's pixel delta scrolls, in points. Wayland sends libinput's scroll
/// units, which scroll slowly 1:1; GTK 4 scrolls 2.5× them (its `MAGIC_SCROLL_FACTOR`,
/// coast included), Firefox 4× and Chromium 12× (#124).
const TOUCHPAD_SCALE: f32 = 2.5;
/// The fastest a lift-off can coast at, points per second: a hard flick, 6000 touchpad
/// units a second.
const MAX_SPEED: f32 = 6000.0 * TOUCHPAD_SCALE;
/// How long a pause ends a scroll, seconds, as egui's own timeout does.
const PAUSE: f64 = 0.15;

pub(super) struct Glide {
    /// Points still to scroll, handed out a frame's share at a time.
    pending: Vec2,
    /// The current glide's time constant, seconds.
    tau: f32,
    mods: Modifiers,
    /// Whether `pending` is a touchpad coast, rather than a wheel glide.
    coasting: bool,
    /// The touchpad swipe's last moves (frame time, time since the frame before, points),
    /// for its lift-off speed.
    swipe: Vec<(f64, f32, Vec2)>,
    /// The last frame's time.
    last_time: f64,
    /// Whether the scroll going on is a mouse wheel's. On Wayland a high-resolution wheel
    /// sends its part notches as pixel deltas between its whole ones, and winit doesn't say
    /// which device sent them. A touchpad never sends a notch, so a scroll is the wheel's
    /// from its first notch until a pause or a touch; its pixels pass unscaled.
    wheel_spin: bool,
    /// The last scroll event's frame time.
    last_scroll: f64,
    /// Whether a touchpad swipe scales up and coasts on after the fingers lift.
    kinetic: bool,
}

impl Default for Glide {
    fn default() -> Self {
        Self {
            pending: Vec2::ZERO,
            tau: GLIDE,
            mods: Modifiers::NONE,
            coasting: false,
            swipe: Vec::new(),
            last_time: f64::NEG_INFINITY,
            wheel_spin: false,
            last_scroll: f64::NEG_INFINITY,
            kinetic: !cfg!(target_os = "macos"),
        }
    }
}

impl Glide {
    /// Rewrites one frame's `events`, at frame time `time` (seconds). `predicted_dt` paces
    /// a wheel glide, as it always has. Returns whether a glide is still going, which
    /// needs another frame.
    pub(super) fn filter(
        &mut self,
        events: &mut Vec<Event>,
        time: f64,
        predicted_dt: f32,
        viewport_h: f32,
    ) -> bool {
        // How long this frame's events took to come in. A swipe's first frame is woken by
        // its first event, so however long the window sat idle before, it counts one frame.
        let gap = ((time - self.last_time) as f32).clamp(0.001, SPEED_WINDOW as f32);
        let first_gap = gap.min(predicted_dt.max(0.001));
        self.last_time = time;
        // A notch anywhere in the frame makes it the wheel's, whatever order its events are in.
        let notched = events.iter().any(|e| {
            matches!(e, Event::MouseWheel { unit: MouseWheelUnit::Line | MouseWheelUnit::Page, modifiers, .. }
                if !(modifiers.command || modifiers.ctrl))
        });
        for e in std::mem::take(events) {
            let Event::MouseWheel {
                unit,
                delta,
                phase,
                modifiers,
                source,
            } = e
            else {
                // A click or a key press stops a coast. On Wayland, fingers resting on the
                // touchpad send nothing, so that's the other way to stop one.
                if matches!(
                    e,
                    Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. }
                ) {
                    self.stop_coast();
                }
                events.push(e);
                continue;
            };
            if modifiers.command || modifiers.ctrl {
                // Zooming stops a coast, which would otherwise pick up the Ctrl and zoom on.
                self.stop_coast();
                events.push(e);
                continue;
            }
            let new_scroll = time - self.last_scroll > PAUSE || phase == TouchPhase::Start;
            self.wheel_spin = notched || (self.wheel_spin && !new_scroll);
            self.last_scroll = time;
            let px = match unit {
                MouseWheelUnit::Line => delta * NOTCH_PX,
                MouseWheelUnit::Page => delta * viewport_h * 0.8,
                MouseWheelUnit::Point if !self.kinetic => {
                    events.push(e);
                    continue;
                }
                // A wheel's part notch. egui ignores a Start's delta, so it goes on as a move
                // too. An End can't be the wheel's; egui would drop this frame's moves with it.
                MouseWheelUnit::Point if self.wheel_spin => {
                    match phase {
                        TouchPhase::End => {}
                        TouchPhase::Start => {
                            events.push(e);
                            events.push(Event::MouseWheel {
                                unit,
                                delta,
                                phase: TouchPhase::Move,
                                modifiers,
                                source,
                            });
                        }
                        _ => events.push(e),
                    }
                    continue;
                }
                MouseWheelUnit::Point => {
                    let delta = delta * TOUCHPAD_SCALE;
                    let e = Event::MouseWheel {
                        unit,
                        delta,
                        phase,
                        modifiers,
                        source,
                    };
                    match phase {
                        TouchPhase::Start => {
                            // Fingers on the touchpad stop a coast (a wheel glide plays
                            // out). egui ignores a Start's delta, so it goes on as a move
                            // of its own.
                            self.stop_coast();
                            self.swipe.clear();
                            self.swipe.push((time, first_gap, delta));
                            events.push(e);
                            events.push(Event::MouseWheel {
                                unit,
                                delta,
                                phase: TouchPhase::Move,
                                modifiers,
                                source,
                            });
                        }
                        TouchPhase::Move => {
                            // A swipe after a mouse-wheel notch comes without a Start, and
                            // egui ends a touch that pauses. Either way it stops a coast, and
                            // starts the touch for egui, which would otherwise smooth its
                            // bigger moves like a wheel's and lag.
                            self.swipe.retain(|(t, ..)| *t > time - SPEED_WINDOW);
                            let gap = if self.swipe.is_empty() {
                                self.stop_coast();
                                events.push(Event::MouseWheel {
                                    unit,
                                    delta: Vec2::ZERO,
                                    phase: TouchPhase::Start,
                                    modifiers,
                                    source,
                                });
                                first_gap
                            } else {
                                gap
                            };
                            self.swipe.push((time, gap, delta));
                            events.push(e);
                        }
                        // The fingers lifted: coast. The End itself stays out of egui, which
                        // would drop this frame's moves with it and smooth the coast. What's
                        // left of a wheel glide goes on with it.
                        TouchPhase::End => {
                            let coast = delta + lift_off_speed(&self.swipe, time) * COAST;
                            if coast.length() >= 0.5 {
                                self.pending += coast;
                                self.tau = COAST;
                                self.coasting = true;
                                self.mods = modifiers;
                            }
                            self.swipe.clear();
                        }
                        TouchPhase::Cancel => {
                            self.swipe.clear();
                            events.push(e);
                        }
                    }
                    continue;
                }
            };
            // A notch stops a coast rather than speeding up the rest of it. Reversing
            // direction cancels the remaining glide instead of fighting it.
            self.stop_coast();
            self.swipe.clear();
            if self.pending.y * px.y < 0.0 || self.pending.x * px.x < 0.0 {
                self.pending = Vec2::ZERO;
            }
            self.pending += px;
            self.tau = GLIDE;
            self.coasting = false;
            self.mods = modifiers;
        }
        if self.pending.length() < 0.5 {
            self.coasting = false;
            self.pending = Vec2::ZERO;
            return false;
        }
        // A coast slows down in real time, however fast the frames come.
        let dt = if self.coasting {
            gap.min(0.05)
        } else {
            predicted_dt.clamp(0.001, 0.05)
        };
        let step = self.pending * (1.0 - (-dt / self.tau).exp());
        self.pending -= step;
        // Keep steps below egui's own smoothing threshold, including Shift axis folding.
        let count = ((step.x.abs() + step.y.abs()) / 7.5).ceil() as u32;
        for _ in 0..count {
            events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: step / count as f32,
                phase: TouchPhase::Move,
                modifiers: self.mods,
                source: MouseWheelSource::Wheel,
            });
        }
        true
    }

    /// Drops whatever is still to glide, the wheel's or a coast, and a swipe's coast to come.
    pub(super) fn stop(&mut self) {
        self.pending = Vec2::ZERO;
        self.coasting = false;
        self.swipe.clear();
    }

    pub(super) fn stop_coast(&mut self) {
        if self.coasting {
            self.pending = Vec2::ZERO;
            self.coasting = false;
        }
    }
}

/// A swipe's speed at lift-off at `time`, points per second: its moves over the last
/// [`SPEED_WINDOW`], so fingers that stopped before lifting don't coast, over the time
/// they took to come in (the oldest one over the frame gap before it). `swipe` is in time
/// order.
fn lift_off_speed(swipe: &[(f64, f32, Vec2)], time: f64) -> Vec2 {
    let Some(i) = swipe.iter().position(|(t, ..)| *t > time - SPEED_WINDOW) else {
        return Vec2::ZERO;
    };
    let (first, gap, _) = swipe[i];
    let speed =
        swipe[i..].iter().fold(Vec2::ZERO, |sum, (.., d)| sum + *d) / ((time - first) as f32 + gap);
    if speed.length() > MAX_SPEED {
        speed * (MAX_SPEED / speed.length())
    } else {
        speed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    const FRAME: f32 = 1.0 / 60.0;

    fn wheel(unit: MouseWheelUnit, phase: TouchPhase, y: f32) -> Event {
        Event::MouseWheel {
            unit,
            delta: vec2(0.0, y),
            phase,
            modifiers: Modifiers::NONE,
            source: MouseWheelSource::Unknown,
        }
    }

    fn pad(phase: TouchPhase, y: f32) -> Event {
        wheel(MouseWheelUnit::Point, phase, y)
    }

    /// A glide that coasts, with a frame already drawn at time 0.
    fn glide() -> Glide {
        let mut g = Glide {
            kinetic: true,
            ..Glide::default()
        };
        g.filter(&mut Vec::new(), 0.0, FRAME, 800.0);
        g
    }

    /// Runs one frame of `events` and returns how far egui is told to scroll, counting
    /// the delta a Start carries as egui does (not at all).
    fn frame(g: &mut Glide, mut events: Vec<Event>, time: f64) -> f32 {
        g.filter(&mut events, time, FRAME, 800.0);
        events
            .iter()
            .map(|e| match e {
                Event::MouseWheel {
                    delta,
                    phase: TouchPhase::Move,
                    ..
                } => delta.y,
                _ => 0.0,
            })
            .sum()
    }

    /// Runs frames until the glide stops (at most 10 s of them); returns the distance.
    fn settle(g: &mut Glide, mut time: f64) -> f32 {
        let mut total = 0.0;
        for _ in 0..600 {
            time += f64::from(FRAME);
            let mut events = Vec::new();
            if !g.filter(&mut events, time, FRAME, 800.0) {
                break;
            }
            total += events
                .iter()
                .map(|e| {
                    if let Event::MouseWheel { delta, .. } = e {
                        delta.y
                    } else {
                        0.0
                    }
                })
                .sum::<f32>();
        }
        total
    }

    #[test]
    fn a_wheel_notch_glides_its_whole_distance() {
        let mut g = glide();
        let first = frame(
            &mut g,
            vec![wheel(MouseWheelUnit::Line, TouchPhase::Move, -1.0)],
            1.0,
        );
        // The first step is a frame's share, as before: predicted_dt paces a wheel glide.
        let share = NOTCH_PX * (1.0 - (-FRAME / GLIDE).exp());
        assert!((first + share).abs() < 0.01, "{first}");
        let total = first + settle(&mut g, 1.0);
        assert!((total + NOTCH_PX).abs() < 0.5, "{total}");
    }

    #[test]
    fn first_notch_after_idle_reaches_the_scroll_area_without_a_second_easing_pass() {
        let ctx = egui::Context::default();
        let mut glide = glide();
        let mut offset = 0.0;
        for frame in -1..60 {
            let time = if frame < 0 {
                0.0
            } else {
                60.0 + f64::from(FRAME) * f64::from(frame)
            };
            let mut events = if frame == 0 {
                vec![
                    Event::PointerMoved(egui::pos2(50.0, 50.0)),
                    wheel(MouseWheelUnit::Line, TouchPhase::Move, -1.0),
                ]
            } else if frame < 0 {
                vec![Event::PointerMoved(egui::pos2(50.0, 50.0))]
            } else {
                Vec::new()
            };
            glide.filter(&mut events, time, FRAME, 200.0);
            ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(200.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    offset = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| ui.add_space(1000.0))
                        .state
                        .clamped_offset()
                        .y;
                },
            )
            .textures_delta
            .clear();
            if frame == 0 {
                let first = NOTCH_PX * (1.0 - (-FRAME / GLIDE).exp());
                assert!((offset - first).abs() < 0.01, "{offset}");
            }
        }
        assert!((offset - NOTCH_PX).abs() < 0.5, "{offset}");
    }

    /// A quick flick on a window idle for a second: 1200 px/s, 20 px a frame for six
    /// frames, with the fingers lifting at `lift` (s) after the last move. Returns
    /// (distance while touching, coast after).
    fn swipe(lift: f64) -> (f32, f32) {
        let mut g = glide();
        let mut t = 1.0;
        let mut touching = frame(&mut g, vec![pad(TouchPhase::Start, -20.0)], t);
        for _ in 0..5 {
            t += f64::from(FRAME);
            touching += frame(&mut g, vec![pad(TouchPhase::Move, -20.0)], t);
        }
        // Wayland's stop carries no distance; the coast starts in its frame.
        t += lift;
        let coast = frame(&mut g, vec![pad(TouchPhase::End, 0.0)], t);
        (touching, coast + settle(&mut g, t))
    }

    #[test]
    fn a_touchpad_swipe_scrolls_every_move_then_coasts() {
        let (touching, coast) = swipe(0.0);
        // Every move counts, scaled up, the Start's too: egui would drop that one.
        assert!(
            (touching + 120.0 * TOUCHPAD_SCALE).abs() < 0.5,
            "{touching}"
        );
        // Then the swipe's speed × COAST more, in the same direction: the idle second
        // before the swipe doesn't slow it.
        assert!(
            (coast + 1200.0 * TOUCHPAD_SCALE * COAST).abs() < 50.0,
            "{coast}"
        );
    }

    #[test]
    fn fingers_that_stop_before_lifting_dont_coast() {
        let (touching, coast) = swipe(0.5);
        assert!(
            (touching + 120.0 * TOUCHPAD_SCALE).abs() < 0.5,
            "{touching}"
        );
        assert_eq!(coast, 0.0);
    }
}
