//! Standalone tray interaction mock (lifecycle wiring deferred to a separate pass).

use egui::{RichText, Stroke, Vec2};
use hopscot_ui::{theme, widgets};

pub enum TrayAction {
    TogglePause,
    SendFile,
    OpenHopscot,
    Quit,
}

pub fn show(
    ui: &mut egui::Ui,
    connected: bool,
    paused: bool,
    active_peers: usize,
    file_transfer_capable: bool,
    palette: theme::Palette,
) -> Option<TrayAction> {
    let mut action = None;
    ui.label(
        RichText::new("System tray menu (mock)")
            .font(theme::bold(17.0))
            .color(palette.text()),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("Preview of tray actions without wiring window close/daemon lifecycle yet.")
            .font(theme::regular(12.0))
            .color(palette.text_dim()),
    );
    ui.add_space(12.0);

    egui::Frame::new()
        .fill(palette.menu())
        .corner_radius(theme::SURFACE_RADIUS)
        .stroke(Stroke::new(1.0, palette.glass(0.12)))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_max_width(260.0);
            ui.set_min_width(240.0);
            let status = if !connected {
                "Service offline"
            } else if paused {
                "Sharing paused"
            } else if active_peers > 0 {
                "Sharing active"
            } else {
                "Ready (no active peers)"
            };
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                let color = if !connected {
                    palette.text_faint()
                } else if paused {
                    palette.text_dim()
                } else {
                    egui::Color32::from_rgb(75, 176, 112)
                };
                ui.painter().circle_filled(dot.center(), 4.0, color);
                ui.label(
                    RichText::new(status)
                        .font(theme::semibold(12.5))
                        .color(palette.text()),
                );
            });
            ui.add_space(8.0);
            widgets::separator(ui, palette);
            ui.add_space(8.0);

            let pause_label = if paused {
                "Resume sharing"
            } else {
                "Pause sharing"
            };
            if widgets::sidebar_item(ui, pause_label, theme::glyph::RADIO, false, 0.0, palette)
                .clicked()
            {
                action = Some(TrayAction::TogglePause);
            }
            let send_enabled = send_file_enabled(connected, file_transfer_capable);
            if ui
                .add_enabled_ui(send_enabled, |ui| {
                    widgets::sidebar_item(
                        ui,
                        "Send file…",
                        theme::glyph::CHEVRON_RIGHT,
                        false,
                        0.0,
                        palette,
                    )
                })
                .inner
                .clicked()
            {
                action = Some(TrayAction::SendFile);
            }
            if widgets::sidebar_item(ui, "Open Hopscot", theme::glyph::MONITOR, false, 0.0, palette)
                .clicked()
            {
                action = Some(TrayAction::OpenHopscot);
            }
            ui.add_space(4.0);
            widgets::separator(ui, palette);
            ui.add_space(4.0);
            if widgets::sidebar_item(ui, "Quit", theme::glyph::X, false, 0.0, palette).clicked() {
                action = Some(TrayAction::Quit);
            }
        });

    action
}

pub fn send_file_enabled(connected: bool, file_transfer_capable: bool) -> bool {
    connected && file_transfer_capable
}

#[cfg(test)]
mod tests {
    use super::send_file_enabled;

    #[test]
    fn send_file_requires_connection_and_capability() {
        assert!(!send_file_enabled(false, false));
        assert!(!send_file_enabled(false, true));
        assert!(!send_file_enabled(true, false));
        assert!(send_file_enabled(true, true));
    }
}
