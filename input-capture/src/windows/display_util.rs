use std::collections::HashSet;
use windows::Win32::Foundation::RECT;

use crate::Position;

pub(crate) fn is_within_dp_region(point: (i32, i32), display: &RECT) -> bool {
    [
        Position::Left,
        Position::Right,
        Position::Top,
        Position::Bottom,
    ]
    .iter()
    .all(|&pos| is_within_dp_boundary(point, display, pos))
}

fn is_within_dp_boundary(point: (i32, i32), display: &RECT, pos: Position) -> bool {
    let (x, y) = point;
    match pos {
        Position::Left => display.left <= x,
        Position::Right => display.right > x,
        Position::Top => display.top <= y,
        Position::Bottom => display.bottom > y,
    }
}

/// returns whether the given position is within the display bounds with respect to the given
/// barrier position
///
/// # Arguments
///
/// * `x`:
/// * `y`:
/// * `displays`:
/// * `pos`:
///
/// returns: bool
///
fn in_bounds(point: (i32, i32), displays: &[RECT], pos: Position) -> bool {
    displays
        .iter()
        .any(|d| is_within_dp_boundary(point, d, pos))
}

fn in_display_region(point: (i32, i32), displays: &[RECT]) -> bool {
    displays.iter().any(|d| is_within_dp_region(point, d))
}

fn moved_across_boundary(
    prev_pos: (i32, i32),
    curr_pos: (i32, i32),
    displays: &[RECT],
    pos: Position,
) -> bool {
    /* was within bounds, but is not anymore */
    in_display_region(prev_pos, displays) && !in_bounds(curr_pos, displays, pos)
}

pub(crate) fn entered_barrier(
    prev_pos: (i32, i32),
    curr_pos: (i32, i32),
    displays: &[RECT],
) -> Option<Position> {
    [
        Position::Left,
        Position::Right,
        Position::Top,
        Position::Bottom,
    ]
    .into_iter()
    .find(|&pos| moved_across_boundary(prev_pos, curr_pos, displays, pos))
}

///
/// clamp point to display bounds
///
/// # Arguments
///
/// * `prev_point`: coordinates, the cursor was before entering, within bounds of a display
/// * `entry_point`: point to clamp
///
/// returns: (i32, i32), the corrected entry point
///
pub(crate) fn clamp_to_display_bounds(
    display_regions: &[RECT],
    prev_point: (i32, i32),
    point: (i32, i32),
) -> (i32, i32) {
    /* find display where movement came from */
    let display = display_regions
        .iter()
        .find(|&d| is_within_dp_region(prev_point, d))
        .unwrap();

    /* clamp to bounds (inclusive) */
    let (x, y) = point;
    let (min_x, max_x) = (display.left, display.right - 1);
    let (min_y, max_y) = (display.top, display.bottom - 1);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// Return the point's normalized coordinate along the desktop edge as Q0.16.
pub(crate) fn edge_fraction(point: (i32, i32), displays: &[RECT], pos: Position) -> Option<u16> {
    let (first, rest) = displays.split_first()?;
    type EdgeSpan = fn(&RECT) -> (i32, i32);
    let (coord, span): (_, EdgeSpan) = match pos {
        Position::Left | Position::Right => (point.1, |d| (d.top, d.bottom - 1)),
        Position::Top | Position::Bottom => (point.0, |d| (d.left, d.right - 1)),
    };
    let (start, end) = rest
        .iter()
        .map(span)
        .fold(span(first), |(low, high), (a, b)| (low.min(a), high.max(b)));
    if end <= start {
        return Some(32768);
    }
    let normalized = (coord.clamp(start, end) - start) as f64 / (end - start) as f64;
    Some((normalized * u16::MAX as f64).round() as u16)
}

/// Detects an outward push from Raw Input while the Windows cursor is already clamped
/// at a registered screen edge (`Left` / `Right` / `Top` / `Bottom`).
pub(crate) fn edge_push_at_boundary(
    cursor: (i32, i32),
    dx: i32,
    dy: i32,
    displays: &[RECT],
    clients: &HashSet<Position>,
) -> Option<Position> {
    if dx == 0 && dy == 0 {
        return None;
    }
    let (x, y) = cursor;
    for d in displays {
        let on_y = y >= d.top && y < d.bottom;
        let on_x = x >= d.left && x < d.right;
        if on_y && x == d.left && dx < 0 && clients.contains(&Position::Left) {
            let next = (x + dx.signum(), y);
            if !in_display_region(next, displays) {
                return Some(Position::Left);
            }
        }
        if on_y && x == d.right - 1 && dx > 0 && clients.contains(&Position::Right) {
            let next = (x + dx.signum(), y);
            if !in_display_region(next, displays) {
                return Some(Position::Right);
            }
        }
        if on_x && y == d.top && dy < 0 && clients.contains(&Position::Top) {
            let next = (x, y + dy.signum());
            if !in_display_region(next, displays) {
                return Some(Position::Top);
            }
        }
        if on_x && y == d.bottom - 1 && dy > 0 && clients.contains(&Position::Bottom) {
            let next = (x, y + dy.signum());
            if !in_display_region(next, displays) {
                return Some(Position::Bottom);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hd() -> Vec<RECT> {
        vec![RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }]
    }

    #[test]
    fn edge_push_triggers_when_cursor_clamped_on_right_edge() {
        let clients = HashSet::from([Position::Right]);
        assert_eq!(
            edge_push_at_boundary((1919, 500), 4, 0, &hd(), &clients),
            Some(Position::Right)
        );
        assert_eq!(
            edge_push_at_boundary((1918, 500), 4, 0, &hd(), &clients),
            None
        );
    }

    #[test]
    fn edge_push_does_not_fire_across_internal_monitor_seam() {
        let displays = vec![
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            RECT {
                left: 1920,
                top: 0,
                right: 3840,
                bottom: 1080,
            },
        ];
        let clients = HashSet::from([Position::Right]);
        // At x=1919 on monitor 1, monitor 2 is to the right, so don't capture.
        assert_eq!(
            edge_push_at_boundary((1919, 500), 5, 0, &displays, &clients),
            None
        );
        // At x=3839 on monitor 2, outer right edge fires.
        assert_eq!(
            edge_push_at_boundary((3839, 500), 5, 0, &displays, &clients),
            Some(Position::Right)
        );
    }

    #[test]
    fn edge_push_does_not_use_the_far_side_of_a_gapped_desktop() {
        let mut displays = hd();
        displays.push(RECT {
            left: 2000,
            top: 0,
            right: 3920,
            bottom: 1080,
        });
        let clients = HashSet::from([Position::Right]);
        assert_eq!(
            edge_push_at_boundary((1950, 500), 5, 0, &displays, &clients),
            None
        );
    }

    #[test]
    fn stacked_monitors_send_distinct_positions_along_the_desktop_edge() {
        let displays = [
            RECT {
                left: 0,
                top: -100,
                right: 100,
                bottom: 0,
            },
            RECT {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
        ];
        let upper = edge_fraction((0, -50), &displays, Position::Left).unwrap();
        let lower = edge_fraction((0, 50), &displays, Position::Left).unwrap();
        assert!(upper < u16::MAX / 2 && lower > u16::MAX / 2);
    }
}
