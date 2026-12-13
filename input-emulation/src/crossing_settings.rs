use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, RwLock};

pub(crate) const SIGNAL: [u8; 3] = [95, 212, 244];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossingMode {
    #[default]
    Shared,
    Individual,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossingStyle {
    #[default]
    Aperture,
    Glow,
    Off,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CrossingAppearance {
    pub color: [u8; 3],
    pub brightness: f32,
    pub duration: f32,
}

impl Default for CrossingAppearance {
    fn default() -> Self {
        Self {
            color: SIGNAL,
            brightness: 1.0,
            duration: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApertureSettings {
    pub appearance: CrossingAppearance,
    pub size: f32,
    pub outline: f32,
}

impl Default for ApertureSettings {
    fn default() -> Self {
        Self {
            appearance: CrossingAppearance::default(),
            size: 1.0,
            outline: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlowSettings {
    pub appearance: CrossingAppearance,
    pub width: f32,
    pub falloff: f32,
}

impl Default for GlowSettings {
    fn default() -> Self {
        Self {
            appearance: CrossingAppearance::default(),
            width: 1.0,
            falloff: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CrossingPreset {
    pub style: CrossingStyle,
    pub aperture: ApertureSettings,
    pub glow: GlowSettings,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CrossingSettings {
    pub mode: CrossingMode,
    pub shared: CrossingPreset,
    pub individual: CrossingPreset,
}

static ACTIVE: LazyLock<RwLock<CrossingPreset>> = LazyLock::new(RwLock::default);

fn bounded(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        1.0
    }
}

impl CrossingAppearance {
    fn bounded(&mut self) {
        self.brightness = bounded(self.brightness, 0.0, 1.0);
        self.duration = bounded(self.duration, 0.5, 2.0);
    }
}

impl CrossingPreset {
    pub fn bounded(mut self) -> Self {
        self.aperture.appearance.bounded();
        self.aperture.size = bounded(self.aperture.size, 0.5, 1.5);
        self.aperture.outline = bounded(self.aperture.outline, 0.5, 2.0);
        self.glow.appearance.bounded();
        self.glow.width = bounded(self.glow.width, 0.5, 2.0);
        self.glow.falloff = bounded(self.glow.falloff, 0.5, 2.0);
        self
    }
}

pub fn set_crossing_settings(settings: Option<CrossingSettings>) {
    let preset = match settings {
        Some(settings) => match settings.mode {
            CrossingMode::Shared => settings.shared,
            CrossingMode::Individual => settings.individual,
        },
        None => {
            let mut preset = CrossingPreset::default();
            if std::env::var_os("HOPSCOT_CROSSING_EFFECT").is_some_and(|value| value == "glow") {
                preset.style = CrossingStyle::Glow;
            }
            preset
        }
    };
    *ACTIVE.write().expect("crossing settings lock") = preset.bounded();
}

#[cfg(any(windows, all(unix, not(target_os = "macos")), test))]
pub(crate) fn crossing_preset() -> CrossingPreset {
    *ACTIVE.read().expect("crossing settings lock")
}
