//! Native display-dimension query and proportional arrangement mirroring.

use lan_mouse_ipc::Position;

/// Compute the reciprocal along-edge alignment offset on the receiving computer.
///
/// When both sides report measured display dimensions `(width, height)`, the
/// offset scales by `(sender_extent / receiver_extent)` along the shared edge so
/// unequal monitors remain visually aligned. When either dimension is unknown,
/// it falls back to symmetric normalized mirroring (`-offset`).
pub(crate) fn mirror_offset(
    edge: Position,
    offset: f32,
    sender_size: Option<(u32, u32)>,
    receiver_size: Option<(u32, u32)>,
) -> f32 {
    let along = |size: (u32, u32)| -> Option<f32> {
        let extent = match edge {
            Position::Left | Position::Right => size.1,
            Position::Top | Position::Bottom => size.0,
        };
        (extent > 0).then_some(extent as f32)
    };
    let ratio = match (sender_size.and_then(along), receiver_size.and_then(along)) {
        (Some(s), Some(r)) => s / r,
        _ => 1.0,
    };
    let mirrored = (-offset * ratio).clamp(-1.0, 1.0);
    if mirrored == 0.0 { 0.0 } else { mirrored }
}

/// Query the primary display dimensions `(width, height)` from the OS when available.
/// Returns `None` rather than a hardcoded fallback so callers know whether sizes
/// are measured.
pub(crate) fn primary_display_size() -> Option<(u32, u32)> {
    #[cfg(windows)]
    {
        input_capture::primary_display_size()
    }
    #[cfg(target_os = "linux")]
    {
        wayland_primary_display_size()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn wayland_primary_display_size() -> Option<(u32, u32)> {
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        protocol::{
            wl_output::{self, Transform, WlOutput},
            wl_registry::{self, WlRegistry},
        },
    };

    #[derive(Default)]
    struct OutputInfo {
        size: Option<(u32, u32)>,
        rotated: bool,
    }

    #[derive(Default)]
    struct State {
        outputs: Vec<OutputInfo>,
    }

    impl Dispatch<WlRegistry, ()> for State {
        fn event(
            state: &mut Self,
            registry: &WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                if interface == "wl_output" {
                    let idx = state.outputs.len();
                    state.outputs.push(OutputInfo::default());
                    let _ = registry.bind::<WlOutput, usize, State>(name, version.min(4), qh, idx);
                }
            }
        }
    }

    impl Dispatch<WlOutput, usize> for State {
        fn event(
            state: &mut Self,
            _: &WlOutput,
            event: wl_output::Event,
            &idx: &usize,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let Some(info) = state.outputs.get_mut(idx) else {
                return;
            };
            match event {
                wl_output::Event::Mode {
                    flags,
                    width,
                    height,
                    ..
                } if flags
                    .into_result()
                    .is_ok_and(|f| f.contains(wl_output::Mode::Current))
                    && width > 0
                    && height > 0 =>
                {
                    info.size = Some((width as u32, height as u32));
                }
                wl_output::Event::Geometry { transform, .. } => {
                    info.rotated = matches!(
                        transform.into_result(),
                        Ok(Transform::_90
                            | Transform::_270
                            | Transform::Flipped90
                            | Transform::Flipped270)
                    );
                }
                _ => {}
            }
        }
    }

    let conn = Connection::connect_to_env().ok()?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let _registry = conn.display().get_registry(&qh, ());
    let mut state = State::default();
    queue.roundtrip(&mut state).ok()?;
    queue.roundtrip(&mut state).ok()?;
    state.outputs.into_iter().find_map(|o| {
        let (w, h) = o.size?;
        Some(if o.rotated { (h, w) } else { (w, h) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_offset_scales_proportionally_and_falls_back_when_unknown() {
        // Equal displays negate directly
        assert_eq!(
            mirror_offset(Position::Right, 0.5, Some((1920, 1080)), Some((1920, 1080))),
            -0.5
        );
        // Unequal vertical heights along Left/Right edge: 1080 * 0.5 == 1440 * 0.375
        let offset = mirror_offset(Position::Right, 0.5, Some((1920, 1080)), Some((2560, 1440)));
        assert!((offset + 0.375).abs() < 1e-5);
        // Unequal horizontal widths along Top/Bottom edge: 2560 / 1920 = 4/3, clamped to [-1, 1]
        assert_eq!(
            mirror_offset(Position::Top, -0.9, Some((2560, 1440)), Some((1920, 1080))),
            1.0
        );
        // Unknown display dimensions fall back to symmetric normalized negation
        assert_eq!(
            mirror_offset(Position::Left, 0.4, None, Some((1920, 1080))),
            -0.4
        );
        assert_eq!(
            mirror_offset(Position::Bottom, -0.6, Some((1920, 1080)), None),
            0.6
        );
    }
}
