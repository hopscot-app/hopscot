//! Section arrival adapted from ytm-rs `ui/arrive.rs`. See UPSTREAM.md.

use std::{collections::HashMap, hash::Hash};

use egui::{Id, Rect, Shape, Ui, emath::TSTransform, vec2};

const FADE: f64 = 0.86;
const STEP: f64 = 0.07;
const MOTION: f64 = 0.65;
const MAX_SEQ: usize = 14;

#[derive(Clone, Default)]
struct Shown {
    page: f64,
    sections: HashMap<Id, f64>,
}

pub(crate) fn page(ctx: &egui::Context, changed: f64) {
    ctx.data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<Shown>(Id::unique("arrive-shown"));
        if shown.page != changed {
            shown.page = changed;
            shown.sections.clear();
        }
    });
}

pub(crate) fn group(ui: &Ui, key: impl Hash + std::fmt::Debug) -> Option<f64> {
    let top = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width().max(1.0), 24.0));
    let id = Id::unique(("arrive-section", key));
    let visible = ui.is_rect_visible(top);
    let now = ui.input(|i| i.time);
    ui.ctx().data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<Shown>(Id::unique("arrive-shown"));
        if visible {
            Some(*shown.sections.entry(id).or_insert(now))
        } else {
            shown.sections.get(&id).copied()
        }
    })
}

fn progress(since: f64, seq: usize, now: f64) -> f32 {
    let delay = seq.min(MAX_SEQ) as f64 * STEP * MOTION;
    ((now - since - delay) / (FADE * MOTION)).clamp(0.0, 1.0) as f32
}

pub(crate) fn item<R>(
    ui: &mut Ui,
    since: Option<f64>,
    index: usize,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let Some(since) = since else {
        return add(ui);
    };
    let progress = progress(since, index, ui.input(|i| i.time));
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
        assert!(progress(0.0, 0, step) > 0.0);
        assert_eq!(progress(0.0, 1, step), 0.0);
        assert_eq!(progress(0.0, 0, FADE * MOTION), 1.0);
        assert_eq!(progress(0.0, 20, 0.8), progress(0.0, MAX_SEQ, 0.8));
    }
}
