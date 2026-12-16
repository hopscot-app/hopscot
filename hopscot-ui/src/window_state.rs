use std::{fs, io::Write, path::Path};

use egui::{Vec2, ViewportInfo, vec2};

pub(crate) const MIN_SIZE: Vec2 = vec2(1200.0, 700.0);
const MIN_SCALE: f32 = 0.55;
pub(crate) const DEFAULT_SIZE: Vec2 = vec2(1400.0, 865.0);

#[derive(Clone, Copy)]
pub(crate) struct WindowState {
    pub(crate) normal_size: Vec2,
    pub(crate) maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            normal_size: DEFAULT_SIZE,
            maximized: false,
        }
    }
}

impl WindowState {
    pub(crate) fn load() -> Self {
        crate::tray::ui_prefs_dir()
            .and_then(|dir| fs::read_to_string(dir.join("window-state")).ok())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Self> {
        let mut fields = text.split_whitespace();
        let maximized = fields.next()?.parse().ok()?;
        let size = vec2(fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
        Some(Self {
            normal_size: normal_size(size)?,
            maximized,
        })
    }

    pub(crate) fn fit_at_startup(&self, ctx: &egui::Context) -> bool {
        let zoom = ctx.zoom_factor();
        let Some(monitor) = ctx.input(|input| input.viewport().monitor_size) else {
            return false;
        };
        let bounds = monitor * zoom;
        let scale = fit_scale(DEFAULT_SIZE, bounds);
        let minimum = MIN_SIZE * scale;
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(minimum / zoom));
        if !self.maximized {
            let size = self.normal_size.max(minimum);
            let fitted = size * fit_scale(size, bounds);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fitted / zoom));
        }
        if scale < 1.0 {
            ctx.set_zoom_factor(scale.max(MIN_SCALE));
        }
        true
    }

    pub(crate) fn observe(&mut self, viewport: &ViewportInfo, size: Vec2) {
        if viewport.minimized == Some(true) || viewport.fullscreen == Some(true) {
            return;
        }
        if let Some(maximized) = viewport.maximized {
            self.maximized = maximized;
            if !maximized && let Some(size) = normal_size(size) {
                self.normal_size = size;
            }
        }
    }

    pub(crate) fn save(self) {
        if let Some(dir) = crate::tray::ui_prefs_dir()
            && let Err(err) = self.write(&dir)
        {
            eprintln!("hopscot-ui could not save window state: {err}");
        }
    }

    fn write(self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(
            file,
            "{} {} {}",
            self.maximized, self.normal_size.x, self.normal_size.y
        )?;
        file.persist(dir.join("window-state"))?;
        Ok(())
    }
}

fn normal_size(size: Vec2) -> Option<Vec2> {
    (size.is_finite() && size.x > 0.0 && size.y > 0.0).then(|| size.max(MIN_SIZE * MIN_SCALE))
}

fn fit_scale(size: Vec2, bounds: Vec2) -> f32 {
    (bounds.x / size.x).min(bounds.y / size.y).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_default_proportionally_on_small_displays() {
        assert_eq!(fit_scale(DEFAULT_SIZE, vec2(1920.0, 1080.0)), 1.0);
        let fit = DEFAULT_SIZE * fit_scale(DEFAULT_SIZE, vec2(1024.0, 768.0));
        assert!((fit.x - 1024.0).abs() < 0.01);
        assert!((fit.x / fit.y - 280.0 / 173.0).abs() < 0.001);
    }

    #[test]
    fn remembers_restored_size_after_maximizing_and_minimizing() {
        let mut window = WindowState::default();
        assert_eq!(window.normal_size, DEFAULT_SIZE);
        assert!(!window.maximized);
        let normal = vec2(1360.0, 940.0);
        let mut viewport = ViewportInfo {
            maximized: Some(false),
            ..Default::default()
        };
        window.observe(&viewport, normal);
        viewport.maximized = Some(true);
        window.observe(&viewport, vec2(1920.0, 1040.0));
        viewport.minimized = Some(true);
        viewport.maximized = Some(false);
        window.observe(&viewport, Vec2::ZERO);

        let dir = tempfile::tempdir().unwrap();
        window.write(dir.path()).unwrap();
        let saved =
            WindowState::parse(&fs::read_to_string(dir.path().join("window-state")).unwrap())
                .unwrap();
        assert!(saved.maximized);
        assert_eq!(saved.normal_size, normal);
        assert!(WindowState::parse("true NaN 700").is_none());
        assert_eq!(
            WindowState::parse("false 400 200").unwrap().normal_size,
            MIN_SIZE * MIN_SCALE
        );
    }
}
