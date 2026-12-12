#[derive(Clone, Copy, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy)]
pub struct Monitor {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Monitor {
    fn contains(self, (x, y): (i32, i32)) -> bool {
        self.left <= x && x < self.right && self.top <= y && y < self.bottom
    }
}

pub fn fraction_at_exposed_edge(
    monitors: &[Monitor],
    edge: Edge,
    point: (i32, i32),
) -> Option<u16> {
    let (x, y) = point;
    let (outside, along) = match edge {
        Edge::Left => ((x - 1, y), y),
        Edge::Right => ((x + 1, y), y),
        Edge::Top => ((x, y - 1), x),
        Edge::Bottom => ((x, y + 1), x),
    };
    if !monitors.iter().any(|m| m.contains(point)) || monitors.iter().any(|m| m.contains(outside)) {
        return None;
    }
    let start = monitors.iter().map(|m| edge.span(m).0).min()?;
    let end = monitors.iter().map(|m| edge.span(m).1).max()?;
    if start == end {
        return Some(32768);
    }
    let ratio = f64::from(along - start) / f64::from(end - start);
    Some((ratio * f64::from(u16::MAX)).round() as u16)
}

impl Edge {
    fn span(self, m: &Monitor) -> (i32, i32) {
        match self {
            Edge::Left | Edge::Right => (m.top, m.bottom - 1),
            Edge::Top | Edge::Bottom => (m.left, m.right - 1),
        }
    }
}

// Adapted from Beamer's GPL-3.0 return-edge geometry by Toby George Read Kalkman.
// https://github.com/kalkman-code/beamer/blob/17edf46700ab7a7d96e984dabe0e61017a789702/core/return_edge.py
pub fn landing_point(monitors: &[Monitor], edge: Edge, fraction: u16) -> Option<(i32, i32)> {
    let vertical = matches!(edge, Edge::Left | Edge::Right);
    let span = |m: &Monitor| edge.span(m);
    let start = monitors.iter().map(|m| span(m).0).min()?;
    let end = monitors.iter().map(|m| span(m).1).max()?;
    let along =
        start + (f64::from(end - start) * f64::from(fraction) / f64::from(u16::MAX)).round() as i32;

    let monitor = monitors.iter().min_by_key(|m| {
        let (low, high) = span(m);
        let distance = (low - along).max(along - high).max(0);
        let outside = match edge {
            Edge::Left => m.left,
            Edge::Right => -m.right,
            Edge::Top => m.top,
            Edge::Bottom => -m.bottom,
        };
        let primary = m.left == 0 && m.top == 0;
        (distance, outside, !primary, low, high)
    })?;

    let (low, high) = span(monitor);
    let corner_clearance = 10.min((high - low) / 2);
    let point = |along, inset| match edge {
        Edge::Left => (monitor.left + inset, along),
        Edge::Right => (monitor.right - 1 - inset, along),
        Edge::Top => (along, monitor.top + inset),
        Edge::Bottom => (along, monitor.bottom - 1 - inset),
    };
    let cleared = along.clamp(low + corner_clearance, high - corner_clearance);
    let (x, y) = point(cleared, -1);
    // Corner clearance can move the arrival along a staggered monitor's seam.
    let along = if monitors.iter().any(|m| m.contains((x, y))) {
        along.clamp(low, high)
    } else {
        cleared
    };
    let depth = if vertical {
        monitor.right - monitor.left
    } else {
        monitor.bottom - monitor.top
    };
    Some(point(along, 2.min(depth - 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, right: i32, bottom: i32) -> Monitor {
        Monitor {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn lands_inside_all_four_edges_of_one_monitor() {
        let displays = [monitor(0, 0, 1920, 1080)];
        assert_eq!(landing_point(&displays, Edge::Left, 0), Some((2, 10)));
        assert_eq!(
            landing_point(&displays, Edge::Right, u16::MAX),
            Some((1917, 1069))
        );
        assert_eq!(landing_point(&displays, Edge::Top, 0), Some((10, 2)));
        assert_eq!(
            landing_point(&displays, Edge::Bottom, u16::MAX),
            Some((1909, 1077))
        );
    }

    #[test]
    fn uses_the_monitor_at_the_arrival_height_on_a_staggered_desktop() {
        let displays = [monitor(-1280, 400, 0, 1424), monitor(0, 0, 1920, 1080)];
        assert_eq!(landing_point(&displays, Edge::Left, 0), Some((2, 10)));
        assert_eq!(
            landing_point(&displays, Edge::Left, u16::MAX),
            Some((-1278, 1413))
        );
    }

    #[test]
    fn snaps_a_gap_to_the_nearest_monitor_and_handles_tiny_displays() {
        let displays = [monitor(0, 0, 100, 100), monitor(200, 300, 300, 400)];
        assert_eq!(landing_point(&displays, Edge::Left, 30_000), Some((2, 89)));
        assert_eq!(
            landing_point(&[monitor(-1, -1, 0, 0)], Edge::Left, 0),
            Some((-1, -1))
        );
        assert_eq!(landing_point(&[], Edge::Left, 0), None);
    }

    #[test]
    fn corner_clearance_does_not_move_arrival_onto_a_staggered_seam() {
        let displays = [monitor(0, 0, 100, 100), monitor(-100, 5, 0, 100)];
        assert_eq!(landing_point(&displays, Edge::Left, 0), Some((2, 0)));
    }

    #[test]
    fn reports_a_fraction_only_at_an_exposed_edge() {
        let displays = [monitor(0, 0, 100, 101), monitor(100, 0, 200, 101)];
        assert_eq!(
            fraction_at_exposed_edge(&displays, Edge::Right, (99, 50)),
            None
        );
        assert_eq!(
            fraction_at_exposed_edge(&displays, Edge::Right, (199, 50)),
            Some(32768)
        );
    }
}
