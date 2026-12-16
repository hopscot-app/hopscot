//! Clipboard status and trust controls for the live device inspector.

use std::{collections::BTreeMap, net::SocketAddr};

use egui::RichText;
use hopscot_ui::theme;
use lan_mouse_ipc::{ClientHandle, ClipboardStatus as IpcClipboardStatus, ClipboardTrust};

use crate::workspace_preview::{
    choice_popup, device_choice,
    icons::{IconCache, IconKind},
    sharing_row,
};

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

pub enum ClipboardAction {
    Enable(String, SocketAddr),
    Disable,
}

#[derive(Default)]
pub struct ClipboardControls {
    selected_fingerprint: BTreeMap<ClientHandle, String>,
}

pub struct ClipboardTarget<'a> {
    pub handle: ClientHandle,
    pub addr: Option<SocketAddr>,
    pub trust: Option<&'a ClipboardTrust>,
    pub legacy_candidates: &'a [(String, String)],
    pub pending_trust: bool,
    pub status: ClipboardState,
    pub error: Option<&'a str>,
    pub connected: bool,
    pub configured_elsewhere: bool,
}

impl ClipboardControls {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        icons: &mut IconCache,
        target: ClipboardTarget<'_>,
        p: theme::Palette,
    ) -> Option<ClipboardAction> {
        let candidates = target
            .trust
            .map_or(target.legacy_candidates, |trust| &trust.candidates);
        let identified = target.trust.and_then(|trust| {
            trust
                .verified
                .as_ref()
                .or(trust.configured_fingerprint.as_ref())
        });
        let mut opted_in = !target.configured_elsewhere
            && (target.trust.is_some_and(|trust| trust.configured_here)
                || !matches!(
                    target.status,
                    ClipboardState::Off | ClipboardState::Unsupported
                ));
        let verified = target.trust.is_some_and(|trust| trust.verified.is_some());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Clipboard trust")
                    .font(theme::semibold(12.0))
                    .color(p.text_dim()),
            );
            if verified {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Verified")
                            .font(theme::semibold(12.0))
                            .color(p.text_dim()),
                    )
                    .on_hover_text("Verified by code pairing");
                });
            }
        });
        let selection = identified.or_else(|| self.selected_fingerprint.get(&target.handle));
        let selected = selection.and_then(|key| {
            candidates
                .iter()
                .position(|(fingerprint, _)| fingerprint == key)
        });
        let current = selected.and_then(|i| candidates.get(i));
        let label = if target.pending_trust {
            "Checking device trust…"
        } else if target.status == ClipboardState::Unsupported {
            "Clipboard sync unavailable"
        } else if let Some((_, name)) = current {
            name
        } else if candidates.is_empty() {
            "Pair with a code to verify this device"
        } else {
            "Choose a trusted device"
        };
        let can_pick = target.connected
            && !target.pending_trust
            && !target.configured_elsewhere
            && !opted_in
            && identified.is_none()
            && !candidates.is_empty()
            && target.status != ClipboardState::Unsupported;
        let trigger = ui
            .add_enabled_ui(can_pick, |ui| {
                device_choice(ui, icons, label, IconKind::Unknown, false, true, p)
            })
            .inner;
        if can_pick {
            choice_popup(&trigger, p).show(|ui| {
                ui.set_width(trigger.rect.width() - 12.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                for (i, (key, name)) in candidates.iter().enumerate() {
                    let choice = format!("{name} ({key:.11}…)");
                    if device_choice(
                        ui,
                        icons,
                        &choice,
                        IconKind::Unknown,
                        selected == Some(i),
                        false,
                        p,
                    )
                    .clicked()
                    {
                        self.selected_fingerprint.insert(target.handle, key.clone());
                        ui.close();
                    }
                }
            });
        } else {
            egui::Popup::close_id(ui.ctx(), egui::Popup::default_response_id(&trigger));
            trigger.on_disabled_hover_text(if opted_in {
                "Turn off clipboard sync to change trust."
            } else {
                label
            });
        }

        let can_toggle = target.connected
            && !target.pending_trust
            && !target.configured_elsewhere
            && target.status != ClipboardState::Unsupported
            && (opted_in || (target.addr.is_some() && current.is_some()));
        let toggled = ui
            .add_enabled_ui(can_toggle, |ui| {
                sharing_row(ui, &mut opted_in, "Clipboard sync", theme::glyph::COPY, p)
            })
            .inner
            .on_hover_text("Both computers must opt in. Plain UTF-8 text up to 64 KiB.")
            .changed();
        let status = if target.configured_elsewhere {
            Some("Clipboard sync is enabled for another computer.")
        } else {
            match target.status {
                ClipboardState::Waiting => Some("Waiting for the other computer to opt in."),
                ClipboardState::Paused => Some("Clipboard sync paused."),
                _ => None,
            }
        };
        if let Some(text) = target.error.or(status) {
            ui.label(
                RichText::new(text)
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
        }
        if !toggled {
            return None;
        }
        if opted_in {
            target
                .addr
                .zip(current)
                .map(|(address, (key, _))| ClipboardAction::Enable(key.clone(), address))
        } else {
            Some(ClipboardAction::Disable)
        }
    }
}
