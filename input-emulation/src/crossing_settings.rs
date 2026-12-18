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
    #[serde(alias = "two_portals")]
    Aperture,
    Glow,
    Beam,
    Skin,
    Film,
    Rupture,
    Flint,
    Filings,
    Discharge,
    Rule,
    Gauge,
    Rangefinder,
    Crease,
    Pleat,
    Concertina,
    Thread,
    Weave,
    Jacquard,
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

impl ApertureSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn bounded(&mut self) {
        self.appearance.bounded();
        self.size = bounded(self.size, 0.5, 1.5);
        self.outline = bounded(self.outline, 0.5, 2.0);
    }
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

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::manual_non_exhaustive)] // Keep accepting retired two_portals in saved profiles.
pub struct CrossingPreset {
    pub style: CrossingStyle,
    pub aperture: ApertureSettings,
    pub glow: EdgeLightSettings,
    #[serde(skip_serializing_if = "EdgeLightSettings::is_default")]
    pub beam: EdgeLightSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub skin: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub film: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub rupture: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub flint: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub filings: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub discharge: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub rule: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub gauge: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub rangefinder: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub crease: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub pleat: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub concertina: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub thread: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub weave: ApertureSettings,
    #[serde(skip_serializing_if = "ApertureSettings::is_default")]
    pub jacquard: ApertureSettings,
    #[serde(
        rename = "two_portals",
        skip_serializing,
        deserialize_with = "ignore_retired"
    )]
    pub(crate) retired_portals: (),
}

fn ignore_retired<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(deserializer).map(|_| ())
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
        self.aperture.bounded();
        self.skin.bounded();
        self.film.bounded();
        self.rupture.bounded();
        self.flint.bounded();
        self.filings.bounded();
        self.discharge.bounded();
        self.rule.bounded();
        self.gauge.bounded();
        self.rangefinder.bounded();
        self.crease.bounded();
        self.pleat.bounded();
        self.concertina.bounded();
        self.thread.bounded();
        self.weave.bounded();
        self.jacquard.bounded();
        for edge_light in [&mut self.glow, &mut self.beam] {
            edge_light.appearance.bounded();
            edge_light.width = bounded(edge_light.width, 0.5, 2.0);
            edge_light.falloff = bounded(edge_light.falloff, 0.5, 2.0);
        }
        self
    }
}

impl CrossingSettings {
    pub fn from_environment() -> Self {
        Self {
            shared: CrossingPreset {
                style: match std::env::var("HOPSCOT_CROSSING_EFFECT").as_deref() {
                    Ok("glow") => CrossingStyle::Glow,
                    Ok("beam") => CrossingStyle::Beam,
                    Ok("skin") => CrossingStyle::Skin,
                    Ok("film") => CrossingStyle::Film,
                    Ok("rupture") => CrossingStyle::Rupture,
                    Ok("flint") => CrossingStyle::Flint,
                    Ok("filings") => CrossingStyle::Filings,
                    Ok("discharge") => CrossingStyle::Discharge,
                    Ok("rule") => CrossingStyle::Rule,
                    Ok("gauge") => CrossingStyle::Gauge,
                    Ok("rangefinder") => CrossingStyle::Rangefinder,
                    Ok("crease") => CrossingStyle::Crease,
                    Ok("pleat") => CrossingStyle::Pleat,
                    Ok("concertina") => CrossingStyle::Concertina,
                    Ok("thread") => CrossingStyle::Thread,
                    Ok("weave") => CrossingStyle::Weave,
                    Ok("jacquard") => CrossingStyle::Jacquard,
                    _ => CrossingStyle::Aperture,
                },
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub fn bounded(self) -> Self {
        Self {
            shared: self.shared.bounded(),
            individual: self.individual.bounded(),
            ..self
        }
    }
}

pub fn set_crossing_settings(settings: Option<CrossingSettings>) {
    let settings = settings.unwrap_or_else(CrossingSettings::from_environment);
    let preset = match settings.mode {
        CrossingMode::Shared => settings.shared,
        CrossingMode::Individual => settings.individual,
    };
    *ACTIVE.write().expect("crossing settings lock") = preset.bounded();
}

#[cfg(any(windows, all(unix, not(target_os = "macos")), test))]
pub(crate) fn crossing_preset() -> CrossingPreset {
    *ACTIVE.read().expect("crossing settings lock")
}
