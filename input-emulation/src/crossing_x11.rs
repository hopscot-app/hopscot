// XWayland uses the same input-transparent X11 surface as the native X11 session.
use crate::{
    Edge,
    crossing_effect::{Aperture, CrossingEffect, reference_scale, select_display},
};
use input_event::screen_edge::Monitor;
use std::{
    error::Error,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        randr::ConnectionExt as _,
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            ClipOrdering, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux,
            ImageFormat, ImageOrder, VisualClass, WindowClass,
        },
    },
};

static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn show_crossing(edge: Edge, fraction: Option<u16>, departing: bool) {
    show_at(edge, fraction, departing, None);
}

pub(crate) fn show_at(
    edge: Edge,
    fraction: Option<u16>,
    departing: bool,
    landed: Option<(i32, i32)>,
) {
    if std::env::var_os("DISPLAY").is_none() {
        return;
    }
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = thread::Builder::new()
        .name("hopscot-crossing".into())
        .spawn(move || {
            if let Err(error) = animate(edge, fraction, departing, landed, generation) {
                log::debug!("could not display crossing effect: {error}");
            }
        });
}

fn animate(
    edge: Edge,
    fraction: Option<u16>,
    departing: bool,
    landed: Option<(i32, i32)>,
    generation: u64,
) -> Result<(), Box<dyn Error>> {
    let (conn, screen_index) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_index];
    let root = screen.root;
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    if !wayland {
        let compositor = conn
            .intern_atom(false, format!("_NET_WM_CM_S{screen_index}").as_bytes())?
            .reply()?
            .atom;
        if conn.get_selection_owner(compositor)?.reply()?.owner == 0 {
            return Ok(());
        }
    }
    let Some(visual) = screen
        .allowed_depths
        .iter()
        .find(|d| d.depth == 32)
        .and_then(|d| {
            d.visuals.iter().find(|v| {
                v.class == VisualClass::TRUE_COLOR
                    && v.red_mask == 0xff0000
                    && v.green_mask == 0xff00
                    && v.blue_mask == 0xff
            })
        })
    else {
        return Ok(());
    };
    let monitors = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| {
            reply
                .monitors
                .iter()
                .map(|m| Monitor {
                    left: i32::from(m.x),
                    top: i32::from(m.y),
                    right: i32::from(m.x) + i32::from(m.width),
                    bottom: i32::from(m.y) + i32::from(m.height),
                })
                .collect::<Vec<_>>()
        })
        .filter(|monitors| !monitors.is_empty())
        .unwrap_or_else(|| {
            vec![Monitor {
                left: 0,
                top: 0,
                right: i32::from(screen.width_in_pixels),
                bottom: i32::from(screen.height_in_pixels),
            }]
        });
    let Some((display, point)) = crossing_location(
        &monitors,
        edge,
        fraction,
        departing,
        landed,
        wayland,
        || {
            let pointer = conn.query_pointer(root).ok()?.reply().ok()?;
            pointer
                .same_screen
                .then_some((i32::from(pointer.root_x), i32::from(pointer.root_y)))
        },
    ) else {
        return Ok(());
    };
    let reduced_motion = std::env::var_os("HOPSCOT_REDUCED_MOTION").is_some_and(|v| v == "1");
    let Some(effect) = CrossingEffect::selected(Aperture {
        display,
        point,
        edge,
        departing,
        reduced_motion,
        dark: true,
        scale: reference_scale(display, 1.0),
    }) else {
        return Ok(());
    };
    let (left, top, right, bottom) = effect.bounds();
    let width = u16::try_from(right - left)?;
    let height = u16::try_from(bottom - top)?;
    if width == 0 || height == 0 {
        return Ok(());
    }

    // All resources below are owned by this short-lived connection and released on disconnect.
    let window = conn.generate_id()?;
    let colormap = conn.generate_id()?;
    let pixmap = conn.generate_id()?;
    let gc = conn.generate_id()?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual.visual_id)?
        .check()?;
    conn.create_pixmap(32, pixmap, root, width, height)?
        .check()?;
    conn.create_gc(gc, pixmap, &CreateGCAux::default())?
        .check()?;
    conn.create_window(
        32,
        window,
        root,
        i16::try_from(left)?,
        i16::try_from(top)?,
        width,
        height,
        0,
        WindowClass::INPUT_OUTPUT,
        visual.visual_id,
        &CreateWindowAux::default()
            .background_pixmap(pixmap)
            .border_pixel(0)
            .colormap(colormap)
            .override_redirect(1),
    )?
    .check()?;
    conn.shape_rectangles(
        SO::SET,
        SK::INPUT,
        ClipOrdering::UNSORTED,
        window,
        0,
        0,
        &[],
    )?
    .check()?;
    let mut pixels = vec![0; usize::from(width) * usize::from(height)];
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    let little_endian = conn.setup().image_byte_order == ImageOrder::LSB_FIRST;
    let started = Instant::now();
    let mut shown = false;
    while GENERATION.load(Ordering::Relaxed) == generation {
        let seconds = started.elapsed().as_secs_f32();
        if seconds >= effect.duration() {
            break;
        }
        effect.paint(&mut pixels, seconds);
        bytes.clear();
        bytes.extend(pixels.iter().flat_map(|pixel| {
            if little_endian {
                pixel.to_le_bytes()
            } else {
                pixel.to_be_bytes()
            }
        }));
        let stride = usize::from(width) * 4;
        let rows = (conn.maximum_request_bytes().saturating_sub(64) / stride)
            .clamp(1, usize::from(height));
        for (index, chunk) in bytes.chunks(stride * rows).enumerate() {
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                gc,
                width,
                (chunk.len() / stride) as u16,
                0,
                (index * rows) as i16,
                0,
                32,
                chunk,
            )?;
        }
        if !shown {
            conn.map_window(window)?.check()?;
            shown = true;
        } else {
            conn.clear_area(false, window, 0, 0, 0, 0)?;
        }
        conn.flush()?;
        let frame = (started.elapsed().as_secs_f64() * 60.0).floor() + 1.0;
        thread::sleep(
            (started + Duration::from_secs_f64(frame / 60.0))
                .saturating_duration_since(Instant::now()),
        );
    }
    conn.destroy_window(window)?.check()?;
    Ok(())
}

fn crossing_location(
    monitors: &[Monitor],
    edge: Edge,
    fraction: Option<u16>,
    departing: bool,
    landed: Option<(i32, i32)>,
    wayland: bool,
    query_pointer: impl FnOnce() -> Option<(i32, i32)>,
) -> Option<(Monitor, (i32, i32))> {
    // During portal capture XWayland can retain the pointer's last visible position.
    let cursor = if departing && landed.is_none() && (!wayland || fraction.is_none()) {
        query_pointer()
    } else {
        None
    };
    select_display(monitors, edge, fraction, departing, landed, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_departures_use_the_event_position_even_with_a_stale_pointer_at_the_edge() {
        let monitors = [Monitor {
            left: 0,
            top: 0,
            right: 101,
            bottom: 101,
        }];
        for (edge, stale, first, second) in [
            (Edge::Left, (0, 50), (2, 25), (2, 75)),
            (Edge::Right, (100, 50), (98, 25), (98, 75)),
            (Edge::Top, (50, 0), (25, 2), (75, 2)),
            (Edge::Bottom, (50, 100), (25, 98), (75, 98)),
        ] {
            for (fraction, expected) in [(16_384, first), (49_151, second)] {
                let (_, point) =
                    crossing_location(&monitors, edge, Some(fraction), true, None, true, || {
                        Some(stale)
                    })
                    .unwrap();
                assert_eq!(point, expected);
            }
        }
    }

    #[test]
    fn native_x11_and_legacy_wayland_departures_can_use_the_pointer_sample() {
        let monitors = [Monitor {
            left: 0,
            top: 0,
            right: 101,
            bottom: 101,
        }];
        for (wayland, fraction) in [(false, Some(16_384)), (true, None)] {
            let (_, point) =
                crossing_location(&monitors, Edge::Left, fraction, true, None, wayland, || {
                    Some((0, 60))
                })
                .unwrap();
            assert_eq!(point, (0, 60));
        }
    }
}
