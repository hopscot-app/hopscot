//! Per-peer plain-text clipboard sync UI (live IPC when supported, dev fixture otherwise).

use std::{collections::BTreeMap, net::SocketAddr};

use egui::{Align, Layout, RichText, Stroke};
use hopscot_ui::{theme, widgets};
use lan_mouse_ipc::{ClientHandle, ClipboardStatus as IpcClipboardStatus};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardState {
    #[default]
    Off,
    Waiting,
    Active,
    Paused,
    PeerOffline,
    Unsupported,
}

impl From<IpcClipboardStatus> for ClipboardState {
    fn from(status: IpcClipboardStatus) -> Self {
        match status {
            IpcClipboardStatus::Off => Self::Off,
            IpcClipboardStatus::Waiting => Self::Waiting,
            IpcClipboardStatus::Active => Self::Active,
            IpcClipboardStatus::Paused => Self::Paused,
            IpcClipboardStatus::PeerOffline => Self::PeerOffline,
            IpcClipboardStatus::Unsupported => Self::Unsupported,
        }
    }
}

impl ClipboardState {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Waiting,
        Self::Active,
        Self::Paused,
        Self::PeerOffline,
        Self::Unsupported,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Waiting => "Waiting for the other device",
            Self::Active => "Active",
            Self::Paused => "Paused",
            Self::PeerOffline => "Peer offline",
            Self::Unsupported => "Unsupported",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Off => "Clipboard sync is off for this pairing.",
            Self::Waiting => "Opted in on this computer. Waiting for the other device to opt in.",
            Self::Active => {
                "New plain-text copies sync immediately in either direction (up to 64 KiB)."
            }
            Self::Paused => "Sharing is paused. Offline copies stay local.",
            Self::PeerOffline => "Peer is offline. Copies stay local until it reconnects.",
            Self::Unsupported => "This peer or local adapter does not support clipboard sync.",
        }
    }
}

pub enum ClipboardAction {
    Enable(String, SocketAddr),
    Disable,
}

#[derive(Default)]
pub struct ClipboardFixture {
    per_peer: BTreeMap<ClientHandle, ClipboardState>,
    selected_fingerprint: BTreeMap<ClientHandle, usize>,
}

impl ClipboardFixture {
    pub fn state(&self, handle: ClientHandle) -> ClipboardState {
        self.per_peer.get(&handle).copied().unwrap_or_default()
    }

    pub fn set_opted_in(&mut self, handle: ClientHandle, opted_in: bool) {
        let next = if opted_in {
            match self.state(handle) {
                ClipboardState::Off => ClipboardState::Waiting,
                other => other,
            }
        } else {
            ClipboardState::Off
        };
        self.per_peer.insert(handle, next);
    }

    pub fn set_state(&mut self, handle: ClientHandle, state: ClipboardState) {
        self.per_peer.insert(handle, state);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_live(
        &mut self,
        ui: &mut egui::Ui,
        handle: ClientHandle,
        peer_addr: Option<SocketAddr>,
        authorized: &[(String, String)],
        live_status: Option<ClipboardState>,
        live_error: Option<&str>,
        connected: bool,
        palette: theme::Palette,
    ) -> Option<ClipboardAction> {
        let mut action = None;
        let state = live_status.unwrap_or(ClipboardState::Off);
        let mut opted_in = !matches!(state, ClipboardState::Off | ClipboardState::Unsupported);
        let fp_idx = self
            .selected_fingerprint
            .get(&handle)
            .copied()
            .unwrap_or(0)
            .min(authorized.len().saturating_sub(1));

        egui::Frame::new()
            .fill(palette.inset())
            .corner_radius(theme::SURFACE_RADIUS)
            .stroke(Stroke::new(1.0, palette.glass(0.08)))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("CLIPBOARD SYNC")
                            .font(theme::semibold(10.5))
                            .color(palette.text_faint()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(state.label())
                                .font(theme::semibold(12.0))
                                .color(if state == ClipboardState::Active {
                                    palette.accent
                                } else {
                                    palette.text_dim()
                                }),
                        );
                    });
                });
                ui.add_space(8.0);

                if !authorized.is_empty() {
                    let current = &authorized[fp_idx];
                    egui::ComboBox::from_id_salt(("clipboard-fp", handle))
                        .selected_text(format!("{} ({}…)", current.1, &current.0[..current.0.len().min(11)]))
                        .show_ui(ui, |ui| {
                            for (idx, (fp, name)) in authorized.iter().enumerate() {
                                let label = format!("{name} ({}…)", &fp[..fp.len().min(11)]);
                                if ui.selectable_label(idx == fp_idx, label).clicked() {
                                    self.selected_fingerprint.insert(handle, idx);
                                }
                            }
                        });
                    ui.add_space(6.0);
                }

                let can_toggle = connected
                    && state != ClipboardState::Unsupported
                    && (opted_in || (peer_addr.is_some() && !authorized.is_empty()));
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled_ui(can_toggle, |ui| {
                            widgets::switch(ui, &mut opted_in, "Opt in to plain-text sync", palette)
                        })
                        .inner
                        .changed()
                    {
                        if opted_in {
                            if let (Some(addr), Some((fp, _))) = (peer_addr, authorized.get(fp_idx))
                            {
                                action = Some(ClipboardAction::Enable(fp.clone(), addr));
                            }
                        } else {
                            action = Some(ClipboardAction::Disable);
                        }
                    }
                    ui.label(
                        RichText::new(if opted_in {
                            "Opted in on this computer"
                        } else {
                            "Off by default"
                        })
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                    );
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new(state.detail())
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                );
                if let Some(err) = live_error {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(err)
                            .font(theme::regular(11.5))
                            .color(palette.accent),
                    );
                }
                ui.label(
                    RichText::new(
                        "Both devices opt in once per pairing · Either can turn it off · 64 KiB plain-text limit · Offline copies stay local.",
                    )
                    .font(theme::regular(11.0))
                    .color(palette.text_faint()),
                );
            });

        action
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        handle: ClientHandle,
        peer_alive: bool,
        sharing_active: bool,
        palette: theme::Palette,
    ) {
        let mut state = self.state(handle);
        let mut opted_in = !matches!(state, ClipboardState::Off | ClipboardState::Unsupported);

        egui::Frame::new()
            .fill(palette.inset())
            .corner_radius(theme::SURFACE_RADIUS)
            .stroke(Stroke::new(1.0, palette.glass(0.08)))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("CLIPBOARD SYNC")
                            .font(theme::semibold(10.5))
                            .color(palette.text_faint()),
                    );
                    ui.label(
                        RichText::new("Dev fixture · daemon capability unavailable")
                            .font(theme::regular(11.0))
                            .color(palette.text_dim()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(state.label())
                                .font(theme::semibold(12.0))
                                .color(if state == ClipboardState::Active {
                                    palette.accent
                                } else {
                                    palette.text_dim()
                                }),
                        );
                    });
                });
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    let enabled = state != ClipboardState::Unsupported;
                    if ui
                        .add_enabled_ui(enabled, |ui| {
                            widgets::switch(ui, &mut opted_in, "Opt in to plain-text sync", palette)
                        })
                        .inner
                        .changed()
                    {
                        self.set_opted_in(handle, opted_in);
                        state = self.state(handle);
                    }
                    ui.label(
                        RichText::new(if opted_in {
                            "Opted in on this computer"
                        } else {
                            "Off by default"
                        })
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                    );
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new(state.detail())
                        .font(theme::regular(12.0))
                        .color(palette.text_dim()),
                );
                ui.label(
                    RichText::new(
                        "Both devices opt in once per pairing · Either can turn it off · 64 KiB plain-text limit · Offline copies stay local.",
                    )
                    .font(theme::regular(11.0))
                    .color(palette.text_faint()),
                );

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Preview state:")
                            .font(theme::regular(11.0))
                            .color(palette.text_faint()),
                    );
                    for candidate in ClipboardState::ALL {
                        if widgets::chip(ui, candidate.label(), state == candidate, palette).clicked()
                        {
                            self.set_state(handle, candidate);
                        }
                    }
                });
                if !peer_alive || !sharing_active {
                    ui.add_space(4.0);
                    let hint = if !peer_alive {
                        "Live peer is currently unreachable."
                    } else {
                        "Live sharing is currently paused for this peer."
                    };
                    ui.label(
                        RichText::new(hint)
                            .font(theme::regular(11.0))
                            .color(palette.text_faint()),
                    );
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_off_and_requires_opt_in() {
        let mut fixture = ClipboardFixture::default();
        assert_eq!(fixture.state(1), ClipboardState::Off);
        fixture.set_opted_in(1, true);
        assert_eq!(fixture.state(1), ClipboardState::Waiting);
        fixture.set_state(1, ClipboardState::Active);
        assert_eq!(fixture.state(1), ClipboardState::Active);
        fixture.set_opted_in(1, false);
        assert_eq!(fixture.state(1), ClipboardState::Off);
    }
}
