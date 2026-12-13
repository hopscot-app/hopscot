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
    Beam,
    TwoPortals,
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
pub struct EdgeLightSettings {
    pub appearance: CrossingAppearance,
    pub width: f32,
    pub falloff: f32,
}

impl EdgeLightSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for EdgeLightSettings {
    fn default() -> Self {
        Self {
            appearance: CrossingAppearance::default(),
            width: 1.0,
            falloff: 1.0,
        }
    }
}

pub(crate) const PORTAL_BLUE: [u8; 3] = [24, 123, 205];
pub(crate) const PORTAL_ORANGE: [u8; 3] = [217, 104, 22];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TwoPortalsSettings {
    pub appearance: CrossingAppearance,
    pub arrival_color: [u8; 3],
    pub size: f32,
    pub rim: f32,
}

impl Default for TwoPortalsSettings {
    fn default() -> Self {
        Self {
            appearance: CrossingAppearance {
                color: PORTAL_BLUE,
                ..Default::default()
            },
            arrival_color: PORTAL_ORANGE,
            size: 1.0,
            rim: 1.0,
        }
    }
}

impl TwoPortalsSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CrossingPreset {
    pub style: CrossingStyle,
    pub aperture: ApertureSettings,
    pub glow: EdgeLightSettings,
    #[serde(skip_serializing_if = "EdgeLightSettings::is_default")]
    pub beam: EdgeLightSettings,
    #[serde(skip_serializing_if = "TwoPortalsSettings::is_default")]
    pub two_portals: TwoPortalsSettings,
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
        self.two_portals.appearance.bounded();
        self.two_portals.size = bounded(self.two_portals.size, 0.5, 1.5);
        self.two_portals.rim = bounded(self.two_portals.rim, 0.5, 2.0);
        self.aperture.appearance.bounded();
        self.aperture.size = bounded(self.aperture.size, 0.5, 1.5);
        self.aperture.outline = bounded(self.aperture.outline, 0.5, 2.0);
        for edge_light in [&mut self.glow, &mut self.beam] {
            edge_light.appearance.bounded();
            edge_light.width = bounded(edge_light.width, 0.5, 2.0);
            edge_light.falloff = bounded(edge_light.falloff, 0.5, 2.0);
        }
        self
    }
}

pub fn set_crossing_settings(settings: Option<CrossingSettings>) {
    let preset = match settings {
        Some(settings) => match settings.mode {
            CrossingMode::Shared => settings.shared,
            CrossingMode::Individual => settings.individual,
        },
        None => CrossingPreset {
            style: match std::env::var("HOPSCOT_CROSSING_EFFECT").as_deref() {
                Ok("glow") => CrossingStyle::Glow,
                Ok("beam") => CrossingStyle::Beam,
                Ok("two_portals") => CrossingStyle::TwoPortals,
                _ => CrossingStyle::Aperture,
            },
            ..Default::default()
        },
    };
    *ACTIVE.write().expect("crossing settings lock") = preset.bounded();
}

#[cfg(any(windows, all(unix, not(target_os = "macos")), test))]
pub(crate) fn crossing_preset() -> CrossingPreset {
    *ACTIVE.read().expect("crossing settings lock")
}
