//! The supplied Hopscot mark is shared by the window chrome and the gallery.

use std::sync::{Arc, OnceLock};

static LOGO: OnceLock<Arc<egui::IconData>> = OnceLock::new();

pub fn icon() -> Arc<egui::IconData> {
    LOGO.get_or_init(|| {
        Arc::new(
            eframe::icon_data::from_png_bytes(include_bytes!("../assets/hopscot-logo.png"))
                .expect("bundled Hopscot logo must decode"),
        )
    })
    .clone()
}

pub fn texture(ctx: &egui::Context) -> egui::TextureHandle {
    let logo = icon();
    ctx.load_texture(
        "Hopscot logo",
        egui::ColorImage::from_rgba_unmultiplied(
            [logo.width as usize, logo.height as usize],
            &logo.rgba,
        ),
        egui::TextureOptions::LINEAR,
    )
}

pub fn mark(ui: &mut egui::Ui, texture: &egui::TextureHandle) {
    // Crop only the transparent padding at render time; retain the supplied pixels.
    let uv = egui::Rect::from_min_max(egui::pos2(0.10, 0.18), egui::pos2(0.90, 0.82));
    ui.add(
        egui::Image::new((texture.id(), egui::vec2(40.0, 32.0)))
            .uv(uv)
            .alt_text("Hopscot logo"),
    );
}
