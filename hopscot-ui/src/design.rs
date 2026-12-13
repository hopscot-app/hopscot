//! Build crossing presets for the daemon's TOML config.
use egui::Ui;
use hopscot_ui::{theme::Palette, widgets};

const STYLES: &[(&str, &str, bool)] = &[
    ("Aperture", "aperture", false),
    ("Glow", "glow", true),
    ("Beam", "beam", true),
    ("Skin", "skin", false),
    ("Film", "film", false),
    ("Rupture", "rupture", false),
    ("Flint", "flint", false),
];

#[derive(Clone, Copy)]
struct Appearance {
    color: [u8; 3],
    brightness: f32,
    duration: f32,
    size: f32,
    outline: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            color: [95, 212, 244],
            brightness: 1.0,
            duration: 1.0,
            size: 1.0,
            outline: 1.0,
        }
    }
}

#[derive(Default)]
struct Profile {
    style: usize,
    effects: [Appearance; STYLES.len()],
}

#[derive(Default)]
pub(crate) struct Design {
    individual: bool,
    profiles: [Profile; 2],
}

impl Design {
    pub(crate) fn show(&mut self, ui: &mut Ui, palette: Palette) -> bool {
        ui.heading("Crossing animation");
        ui.label("Prepare a preset and copy it into the daemon’s config.toml. This editor keeps a draft for each profile while the window is open.");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.individual, false, "Shared");
            ui.selectable_value(&mut self.individual, true, "Individual");
        });
        ui.label(if self.individual {
            "Individual settings apply to this computer."
        } else {
            "The computer that displayed the pairing code owns the shared settings after both computers approve sharing."
        });
        ui.add_space(8.0);
        let profile = &mut self.profiles[usize::from(self.individual)];
        egui::ComboBox::from_id_salt("crossing-style")
            .selected_text(STYLES[profile.style].0)
            .show_ui(ui, |ui| {
                for (i, (name, _, _)) in STYLES.iter().enumerate() {
                    ui.selectable_value(&mut profile.style, i, *name);
                }
            });
        let (_, _, edge_light) = STYLES[profile.style];
        let effect = &mut profile.effects[profile.style];
        ui.horizontal(|ui| {
            ui.label("Color");
            ui.color_edit_button_srgb(&mut effect.color);
        });
        ui.add(egui::Slider::new(&mut effect.brightness, 0.0..=1.0).text("Brightness"));
        ui.add(egui::Slider::new(&mut effect.duration, 0.5..=2.0).text("Duration multiplier"));
        ui.add(
            egui::Slider::new(&mut effect.size, 0.5..=if edge_light { 2.0 } else { 1.5 })
                .text(if edge_light { "Width" } else { "Size" }),
        );
        ui.add(
            egui::Slider::new(&mut effect.outline, 0.5..=2.0).text(if edge_light {
                "Falloff"
            } else {
                "Outline"
            }),
        );
        let copy = ui
            .horizontal_wrapped(|ui| {
                if widgets::pill(ui, "Reset effect", None, false, palette).clicked() {
                    *effect = Appearance::default();
                }
                widgets::pill(ui, "Copy preset TOML", None, true, palette).clicked()
            })
            .inner;
        if copy {
            ui.ctx().copy_text(self.toml());
        }
        copy
    }

    fn toml(&self) -> String {
        use std::fmt::Write as _;
        let mode = if self.individual {
            "individual"
        } else {
            "shared"
        };
        let mut text = format!("[crossing_effects]\nmode = \"{mode}\"\n");
        for (name, profile) in ["shared", "individual"].into_iter().zip(&self.profiles) {
            let mut key = format!("crossing_effects.{name}");
            writeln!(text, "\n[{key}]\nstyle = \"{}\"", STYLES[profile.style].1).unwrap();
            for ((_, id, edge_light), effect) in STYLES.iter().zip(profile.effects) {
                let length = key.len();
                write!(key, ".{id}").unwrap();
                let (size, outline) = if *edge_light {
                    ("width", "falloff")
                } else {
                    ("size", "outline")
                };
                writeln!(text, "\n[{key}]\n{size} = {:.3}\n{outline} = {:.3}\n\n[{key}.appearance]\ncolor = {:?}\nbrightness = {:.3}\nduration = {:.3}",
                    effect.size, effect.outline, effect.color, effect.brightness, effect.duration).unwrap();
                key.truncate(length);
            }
        }
        text
    }
}
