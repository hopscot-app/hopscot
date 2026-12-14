//! Section arrival adapted from ytm-rs `ui/arrive.rs`. See UPSTREAM.md.

use std::{collections::HashMap, hash::Hash};

use egui::{Id, Rect, Shape, Ui, emath::TSTransform, vec2};
use hopscot_ui::theme;

const FADE: f64 = 0.86;
const STEP: f64 = 0.07;
const MOTION: f64 = 0.65;
const MAX_SEQ: usize = 14;

#[derive(Clone)]
struct Shown {
    page: Option<std::time::Instant>,
    sections: HashMap<Id, std::time::Instant>,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            page: None,
            sections: HashMap::new(),
        }
    }
}

pub(crate) fn page(ctx: &egui::Context, changed: Option<std::time::Instant>) {
    ctx.data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<Shown>(Id::unique("arrive-shown"));
        if shown.page != changed {
            shown.page = changed;
            shown.sections.clear();
        }
    });
}

pub(crate) fn restart_sections(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Shown>(Id::unique("arrive-shown"))
            .sections
            .clear()
    });
}

pub(crate) fn group(ui: &Ui, key: impl Hash + std::fmt::Debug) -> Option<std::time::Instant> {
    let top = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width().max(1.0), 24.0));
    let id = Id::unique(("arrive-section", key));
    let visible = ui.is_rect_visible(top);
    let now = std::time::Instant::now();
    ui.ctx().data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<Shown>(Id::unique("arrive-shown"));
        // Once revealed, a section stays settled when scrolling away and back.
        shown
            .sections
            .get(&id)
            .copied()
            .or_else(|| visible.then(|| *shown.sections.entry(id).or_insert(now)))
    })
}

fn progress(elapsed: f64, seq: usize) -> f32 {
    let delay = seq.min(MAX_SEQ) as f64 * STEP * MOTION;
    ((elapsed - delay) / (FADE * MOTION)).clamp(0.0, 1.0) as f32
}

pub(crate) fn item<R>(
    ui: &mut Ui,
    since: Option<std::time::Instant>,
    index: usize,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let Some(since) = since.filter(|_| !theme::reduced_motion(ui.ctx())) else {
        return add(ui);
    };
    let progress = progress(since.elapsed().as_secs_f64(), index);
    if progress >= 1.0 {
        return add(ui);
    }
    ui.ctx().request_repaint();
    let layer = ui.layer_id();
    let first = ui.painter().add(Shape::Noop);
    let ease = 1.0 - (1.0 - progress).powi(5);
    let dy = 16.0 * (1.0 - ease);
    let (clip, opacity) = (ui.clip_rect(), ui.opacity());
    ui.set_clip_rect(clip.translate(vec2(0.0, -dy)));
    let fade = (progress / 0.85).clamp(0.0, 1.0);
    ui.multiply_opacity(fade * fade * (3.0 - 2.0 * fade));
    let result = add(ui);
    ui.set_clip_rect(clip);
    ui.set_opacity(opacity);
    // Move only the newly painted shapes so layout and widget IDs stay stable, as upstream.
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        list.transform_range(
            first,
            list.next_idx(),
            TSTransform::from_translation(vec2(0.0, dy)),
        );
    });
    result
}

pub(crate) fn card(
    ui: &mut Ui,
    palette: hopscot_ui::theme::Palette,
    key: &'static str,
    index: usize,
    add: impl FnOnce(&mut Ui),
) {
    let since = group(ui, key);
    item(ui, since, index, |ui| {
        hopscot_ui::widgets::card(ui, palette, add);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_cascade_and_settle() {
        let step = STEP * MOTION;
        assert!(progress(step, 0) > 0.0);
        assert_eq!(progress(step, 1), 0.0);
        assert_eq!(progress(FADE * MOTION, 0), 1.0);
        assert_eq!(progress(0.8, 20), progress(0.8, MAX_SEQ));
    }
}
