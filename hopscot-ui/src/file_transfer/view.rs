use super::*;
use crate::workspace_preview::{
    config_text_input,
    icons::{IconCache, IconKind},
    settings::section_heading,
};
use egui::{Align, Color32, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};
use hopscot_ui::theme::{self, Palette};
use hopscot_ui::widgets;
use std::process::Command;

macro_rules! transfer_icon {
    ($name:literal) => {
        IconKind::TransferSvg(
            concat!("transfer/", $name),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/icons/transfers/",
                $name,
                ".svg"
            )),
        )
    };
}
pub(crate) const SHARE_ICON: IconKind = transfer_icon!("send-files");

#[derive(Copy, Clone, PartialEq)]
pub(super) enum Filter {
    All,
    Sending,
    Receiving,
    Completed,
    Failed,
}

impl Filter {
    fn matches(self, transfer: &TransferStatus) -> bool {
        match self {
            Self::All => true,
            Self::Sending => direction(transfer) == Some(false) && !is_terminal(transfer.state),
            Self::Receiving => {
                direction(transfer) == Some(true)
                    && matches!(
                        transfer.state,
                        TransferState::Accepted | TransferState::Transferring
                    )
            }
            Self::Completed => transfer.state == TransferState::Completed,
            Self::Failed => matches!(
                transfer.state,
                TransferState::Failed | TransferState::Cancelled | TransferState::Declined
            ),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Picker {
    Files,
    Folder,
    Destination,
}

impl FileTransferUi {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        target: FileTransferTarget<'_>,
        p: Palette,
        icons: &mut IconCache,
        recipient: impl FnOnce(&mut Ui, &mut IconCache),
    ) -> Option<TransferCommand> {
        self.finish_picker();
        self.scan_folders(ui.ctx());
        let mut command = None;
        widgets::card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                section_heading(
                    ui,
                    |ui| icons.draw(ui, SHARE_ICON, 24.0, p.text_dim()),
                    "File transfers",
                    Some("Send and receive files between your paired computers."),
                    p,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (status, color) = if !target.connected || !target.capable {
                        ("Receiving unavailable".into(), p.text_faint())
                    } else if self.receiver.enabled {
                        (
                            format!("Listening · TCP {}", target.listen_port),
                            success(p),
                        )
                    } else {
                        ("Receiving off".into(), p.text_dim())
                    };
                    let text = ui
                        .painter()
                        .layout_no_wrap(status, theme::semibold(13.0), p.text());
                    let (badge, _) =
                        ui.allocate_exact_size(vec2(text.size().x + 37.0, 30.0), Sense::hover());
                    ui.painter().rect_filled(badge, 12.0, p.glass(0.06));
                    icons.paint_at(
                        ui.ctx(),
                        ui.painter(),
                        badge.left_center() + vec2(15.0, 0.0),
                        18.0,
                        transfer_icon!("status-dot"),
                        color,
                    );
                    ui.painter().galley(
                        badge.left_center() + vec2(27.0, -text.size().y / 2.0),
                        text,
                        p.text(),
                    );
                });
            });
            ui.add_space(12.0);
            if let Some(tab) = widgets::segmented_tabs_with_icons(
                ui,
                "live-transfer-tabs",
                usize::from(self.receiving_tab),
                &[
                    ("Send files", SHARE_ICON),
                    ("Receive files", transfer_icon!("receive-files")),
                ],
                p,
                18.0,
                |ui, center, icon, color| {
                    icons.paint_at(ui.ctx(), ui.painter(), center, 18.0, icon, color)
                },
            ) {
                self.receiving_tab = tab == 1;
            }
            let offers = self.incoming_offers().len();
            if !self.receiving_tab && offers > 0 {
                ui.vertical_centered(|ui| {
                    if widgets::chip(ui, &format!("Incoming requests ({offers})"), false, p)
                        .clicked()
                    {
                        self.receiving_tab = true;
                    }
                });
            }
            if let Some(error) = &self.error {
                ui.label(
                    RichText::new(error)
                        .font(theme::regular(13.0))
                        .color(failure(p)),
                );
            }
            ui.add_space(12.0);
            let since = crate::arrive::group(ui, ("transfer-panel", self.receiving_tab));
            crate::arrive::item(ui, since, 0, |ui| {
                command = ui.vertical_centered(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width().min(650.0), 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            if self.receiving_tab {
                                self.receive(ui, &target, p, icons)
                            } else {
                                self.send(ui, &target, p, icons, recipient)
                            }
                        },
                    ).inner
                }).inner;
            });
        });
        ui.add_space(14.0);
        let history_command = self.history(ui, &target, p, icons);
        command.or(history_command)
    }

    fn send(
        &mut self,
        ui: &mut Ui,
        target: &FileTransferTarget<'_>,
        p: Palette,
        icons: &mut IconCache,
        recipient: impl FnOnce(&mut Ui, &mut IconCache),
    ) -> Option<TransferCommand> {
        section_heading(
            ui,
            |ui| icons.draw(ui, SHARE_ICON, 24.0, p.text_dim()),
            "Send files",
            Some("Choose a device and add files or folders to send."),
            p,
        );
        ui.add_space(8.0);
        recipient(ui, icons);
        let mut key = target.verified.map(str::to_owned).or_else(|| {
            self.selected_fingerprint
                .get(&target.handle)
                .filter(|fp| target.authorized.iter().any(|(known, _)| known == *fp))
                .cloned()
        });
        if key.is_none() && target.authorized.len() == 1 {
            key = Some(target.authorized[0].0.clone());
        }
        if target.verified.is_none() && target.authorized.len() > 1 {
            egui::ComboBox::from_id_salt(("transfer-identity", target.handle))
                .selected_text(
                    key.as_deref()
                        .map(|fp| peer_label(fp, target.authorized))
                        .unwrap_or_else(|| "Choose trusted identity".into()),
                )
                .show_ui(ui, |ui| {
                    for (fp, name) in target.authorized {
                        if ui
                            .selectable_label(
                                key.as_ref() == Some(fp),
                                format!("{name} ({}…)", short_fp(fp)),
                            )
                            .clicked()
                        {
                            self.selected_fingerprint.insert(target.handle, fp.clone());
                            key = Some(fp.clone());
                        }
                    }
                });
        }
        ui.add_space(10.0);

        let dragging = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
        let drop_zone = Frame::new()
            .fill(p.glass(if dragging { 0.10 } else { 0.028 }))
            .corner_radius(12)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    icons.draw(ui, SHARE_ICON, 32.0, p.text_dim());
                    ui.label(
                        RichText::new("Drop files or folders here")
                            .font(theme::bold(16.0))
                            .color(p.text()),
                    );
                    ui.label(
                        RichText::new("Or choose items below to add to the queue.")
                            .font(theme::regular(13.0))
                            .color(p.text_dim()),
                    );
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        vec2(300.0, 36.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_enabled_ui(self.picker.is_none(), |ui| {
                                if icons
                                    .pill_svg(ui, "Choose files", transfer_icon!("file"), false, p)
                                    .clicked()
                                {
                                    self.pick(ui, Picker::Files);
                                }
                                if icons
                                    .pill_svg(
                                        ui,
                                        "Choose folder",
                                        transfer_icon!("folder"),
                                        false,
                                        p,
                                    )
                                    .clicked()
                                {
                                    self.pick(ui, Picker::Folder);
                                }
                            });
                        },
                    );
                });
            })
            .response
            .rect;
        ui.painter().add(egui::Shape::dashed_line(
            &[
                drop_zone.left_top() + vec2(8.0, 0.0),
                drop_zone.right_top() - vec2(8.0, 0.0),
                drop_zone.right_top() + vec2(0.0, 8.0),
                drop_zone.right_bottom() - vec2(0.0, 8.0),
                drop_zone.right_bottom() - vec2(8.0, 0.0),
                drop_zone.left_bottom() + vec2(8.0, 0.0),
                drop_zone.left_bottom() - vec2(0.0, 8.0),
                drop_zone.left_top() + vec2(0.0, 8.0),
                drop_zone.left_top() + vec2(8.0, 0.0),
            ],
            Stroke::new(1.0, p.glass(if dragging { 0.55 } else { 0.24 })),
            5.0,
            4.0,
        ));
        ui.add_space(8.0);
        if self.staged_paths.is_empty() {
            ui.label(
                RichText::new("No files queued.")
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        }
        let mut removed = None;
        egui::ScrollArea::vertical()
            .id_salt("transfer-queue")
            .max_height(170.0)
            .show(ui, |ui| {
                for (index, path) in self.staged_paths.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        let (folder, bytes) = self.staged_details[path];
                        ui.horizontal(|ui| {
                            let filename = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            icons.draw(ui, file_icon(&filename, folder), 20.0, p.text_dim());
                            ui.vertical(|ui| {
                                clipped(ui, &filename, p);
                                ui.label(
                                    RichText::new(if folder {
                                        self.folder_label(path)
                                    } else {
                                        format_bytes(bytes)
                                    })
                                    .font(theme::regular(12.0))
                                    .color(p.text_dim()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icons
                                    .icon_button(
                                        ui,
                                        "Remove queued item",
                                        transfer_icon!("close"),
                                        28.0,
                                        p,
                                    )
                                    .clicked()
                                {
                                    removed = Some(index);
                                }
                            });
                        });
                        if index + 1 < self.staged_paths.len() {
                            ui.separator();
                        }
                    });
                }
            });
        if let Some(index) = removed {
            let path = self.staged_paths.remove(index);
            self.staged_details.remove(&path);
            self.folder_sizes.remove(&path);
        }
        ui.separator();
        let mut command = None;
        ui.horizontal(|ui| {
            icons.draw(ui, transfer_icon!("queue-layers"), 18.0, p.text_dim());
            let mut unknown = false;
            let size = self
                .staged_details
                .iter()
                .fold(0u64, |sum, (path, (folder, bytes))| {
                    let size = if *folder {
                        let known = self.folder_sizes.get(path).copied().flatten();
                        unknown |= known.is_none();
                        known.map_or(0, |(bytes, _)| bytes)
                    } else {
                        *bytes
                    };
                    sum.saturating_add(size)
                });
            let prefix = if unknown { "At least " } else { "" };
            let summary = format!(
                "{} queued · {prefix}{}",
                self.staged_paths.len(),
                format_bytes(size)
            );
            ui.label(
                RichText::new(summary)
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let address = target.peer_addr.filter(|a| a.is_ipv4() && a.port() != 0);
                let ready = target.capable
                    && target.connected
                    && target.reachable
                    && address.is_some()
                    && key.is_some()
                    && self.pending.is_none()
                    && !self
                        .transfers
                        .iter()
                        .any(|row| Filter::Sending.matches(row))
                    && !self.staged_paths.is_empty();
                if ui
                    .add_enabled_ui(ready, |ui| {
                        icons.pill_svg(ui, "Send files", transfer_icon!("send-button"), true, p)
                    })
                    .inner
                    .on_disabled_hover_text(
                        "Choose a reachable paired device and add files or folders.",
                    )
                    .clicked()
                    && let (Some(address), Some(fingerprint)) = (address, key)
                {
                    command = Some(TransferCommand::Send {
                        address,
                        fingerprint,
                        paths: self.staged_paths.clone(),
                    });
                }
            });
        });
        command
    }

    fn receive(
        &mut self,
        ui: &mut Ui,
        target: &FileTransferTarget<'_>,
        p: Palette,
        icons: &mut IconCache,
    ) -> Option<TransferCommand> {
        let enabled = self.receiver.enabled;
        let ready = target.connected && target.capable && self.pending.is_none();
        let mut receiving = enabled;
        ui.horizontal(|ui| {
            section_heading(
                ui,
                |ui| icons.draw(ui, transfer_icon!("receive-files"), 24.0, p.text_dim()),
                "Receive files",
                Some("Incoming offers are accepted individually."),
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(ready, |ui| {
                    widgets::switch(ui, &mut receiving, "Enable receiving", p)
                });
                ui.label(
                    RichText::new("Enable receiving")
                        .font(theme::semibold(13.0))
                        .color(p.text()),
                );
            });
        });
        let mut command = if receiving != enabled {
            if enabled {
                Some(TransferCommand::Disable)
            } else {
                self.validate_receive_dir()
                    .ok()
                    .map(|directory| TransferCommand::Enable { directory })
            }
        } else {
            None
        };
        ui.add_space(10.0);
        ui.label(
            RichText::new("Destination directory")
                .font(theme::regular(13.0))
                .color(p.text_dim()),
        );
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 130.0).max(110.0);
            config_text_input(
                ui,
                egui::TextEdit::singleline(&mut self.receive_dir_input)
                    .interactive(!enabled && self.pending.is_none())
                    .desired_width(width),
                0.0,
                p,
            );
            if ui
                .add_enabled_ui(
                    !enabled && self.pending.is_none() && self.picker.is_none(),
                    |ui| icons.pill_svg(ui, "Browse", transfer_icon!("folder-open"), false, p),
                )
                .inner
                .clicked()
            {
                self.pick(ui, Picker::Destination);
            }
        });
        ui.horizontal(|ui| {
            icons.draw(ui, transfer_icon!("info"), 16.0, p.text_dim());
            let tip = if !target.connected || !target.capable {
                "File receiving requires a compatible local service.".into()
            } else if enabled {
                format!(
                    "Listening on TCP {}. Disable receiving to change the destination.",
                    target.listen_port
                )
            } else {
                "Enable receiving to accept incoming transfer requests.".into()
            };
            ui.label(
                RichText::new(tip)
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        });
        ui.add_space(8.0);
        ui.separator();
        let offers = self.incoming_offers();
        ui.label(
            RichText::new(format!("Incoming requests ({})", offers.len()))
                .font(theme::bold(15.0))
                .color(p.text()),
        );
        if offers.is_empty() {
            ui.label(
                RichText::new("No incoming requests.")
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        }
        for offer in offers {
            Frame::new()
                .fill(p.glass(0.035))
                .corner_radius(9)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let name = transfer_name(offer);
                        icons.draw(
                            ui,
                            file_icon(&name, name.ends_with('/')),
                            20.0,
                            p.text_dim(),
                        );
                        ui.allocate_ui_with_layout(
                            vec2((ui.available_width() - 202.0).max(60.0), 34.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                clipped(ui, &name, p);
                                let peer = peer_name(offer, target.authorized);
                                let peer = offer
                                    .local
                                    .as_ref()
                                    .and_then(|local| local.peer_ip)
                                    .filter(|ip| peer != ip.to_string())
                                    .map_or_else(|| peer.clone(), |ip| format!("{peer} ({ip})"));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "From {peer} · {}",
                                            format_bytes(offer.total)
                                        ))
                                        .font(theme::regular(12.0))
                                        .color(p.text_dim()),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(ready && enabled, |ui| {
                                if icons
                                    .pill_svg(ui, "Accept", transfer_icon!("check"), true, p)
                                    .clicked()
                                {
                                    command = Some(TransferCommand::Accept {
                                        id: offer.id.clone(),
                                    });
                                }
                                if widgets::pill(ui, "Decline", None, false, p).clicked() {
                                    command = Some(TransferCommand::Decline {
                                        id: offer.id.clone(),
                                    });
                                }
                            });
                        });
                    });
                });
        }
        command
    }

    fn history(
        &mut self,
        ui: &mut Ui,
        target: &FileTransferTarget<'_>,
        p: Palette,
        icons: &mut IconCache,
    ) -> Option<TransferCommand> {
        let mut command = None;
        widgets::card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            let mut controls = |ui: &mut Ui, icons: &mut IconCache, reverse: bool| {
                let mut filters = [
                    (Filter::All, "All", transfer_icon!("queue-layers")),
                    (Filter::Sending, "Sending", transfer_icon!("arrow-up")),
                    (Filter::Receiving, "Receiving", transfer_icon!("arrow-down")),
                    (Filter::Completed, "Completed", transfer_icon!("check")),
                    (Filter::Failed, "Failed", transfer_icon!("alert-circle")),
                ];
                if reverse {
                    filters.reverse();
                }
                for (filter, label, icon) in filters {
                    let count = self
                        .transfers
                        .iter()
                        .filter(|row| filter.matches(row))
                        .count();
                    if icons
                        .pill_svg(
                            ui,
                            &format!("{label} ({count})"),
                            icon,
                            filter == self.filter,
                            p,
                        )
                        .clicked()
                    {
                        self.filter = filter;
                    }
                }
            };
            let heading = |ui: &mut Ui, icons: &mut IconCache| {
                section_heading(
                    ui,
                    |ui| icons.draw(ui, transfer_icon!("history"), 24.0, p.text_dim()),
                    "Transfers",
                    Some("Active and recent file transfers."),
                    p,
                );
            };
            if ui.available_width() >= 970.0 {
                ui.horizontal(|ui| {
                    heading(ui, icons);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        controls(ui, icons, true)
                    });
                });
            } else {
                heading(ui, icons);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| controls(ui, icons, false));
            }
            ui.add_space(10.0);
            let mut rows: Vec<_> = self
                .transfers
                .iter()
                .filter(|row| self.filter.matches(row))
                .collect();
            rows.sort_by_key(|row| {
                (
                    is_terminal(row.state),
                    std::cmp::Reverse(row.local.as_ref().and_then(|local| local.completed_at)),
                )
            });
            if rows.is_empty() {
                ui.label(
                    RichText::new("No transfers in this view.")
                        .font(theme::regular(13.0))
                        .color(p.text_dim()),
                );
                return;
            }
            let width = ui.available_width().max(900.0);
            let widths =
                [0.20, 0.145, 0.115, 0.135, 0.13, 0.125, 0.08, 0.07].map(|part| width * part);
            egui::ScrollArea::horizontal()
                .id_salt("history-width")
                .show(ui, |ui| {
                    ui.set_width(width);
                    Frame::new()
                        .fill(p.glass(0.055))
                        .corner_radius(8)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                for (label, size) in [
                                    "File",
                                    "Peer",
                                    "Direction",
                                    "Progress",
                                    "Size",
                                    "Status",
                                    "Time",
                                    "Action",
                                ]
                                .into_iter()
                                .zip(widths)
                                {
                                    cell(ui, size, |ui| {
                                        ui.label(
                                            RichText::new(label)
                                                .font(theme::semibold(12.0))
                                                .color(p.text_dim()),
                                        );
                                    });
                                }
                            });
                        });
                    egui::ScrollArea::vertical()
                        .id_salt("history-rows")
                        .max_height(340.0)
                        .show_rows(ui, 42.0, rows.len(), |ui, range| {
                            for index in range {
                                let row = rows[index];
                                ui.push_id(&row.id, |ui| {
                                    let response = ui
                                        .horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let name = transfer_name(row);
                                            let peer = peer_name(row, target.authorized);
                                            cell(ui, widths[0], |ui| {
                                                icons.draw(
                                                    ui,
                                                    file_icon(&name, name.ends_with('/')),
                                                    16.0,
                                                    p.text_dim(),
                                                );
                                                clipped(ui, &name, p);
                                            });
                                            cell(ui, widths[1], |ui| {
                                                let os = IconKind::from_os_label(&peer);
                                                icons.draw(
                                                    ui,
                                                    if os == IconKind::Unknown {
                                                        transfer_icon!("monitor")
                                                    } else {
                                                        os
                                                    },
                                                    16.0,
                                                    p.text_dim(),
                                                );
                                                clipped(ui, &peer, p);
                                            });
                                            cell(ui, widths[2], |ui| {
                                                let done = row.state == TransferState::Completed;
                                                let label = match direction(row) {
                                                    Some(true) => {
                                                        icons.draw(
                                                            ui,
                                                            transfer_icon!("arrow-down"),
                                                            15.0,
                                                            p.text_dim(),
                                                        );
                                                        if done { "Received" } else { "Receiving" }
                                                    }
                                                    Some(false) => {
                                                        icons.draw(
                                                            ui,
                                                            transfer_icon!("arrow-up"),
                                                            15.0,
                                                            p.text_dim(),
                                                        );
                                                        if done { "Sent" } else { "Sending" }
                                                    }
                                                    None => "—",
                                                };
                                                clipped(ui, label, p);
                                            });
                                            cell(ui, widths[3], |ui| {
                                                let fraction =
                                                    if row.state == TransferState::Completed {
                                                        1.0
                                                    } else if row.total == 0 {
                                                        0.0
                                                    } else {
                                                        (row.received as f32 / row.total as f32)
                                                            .clamp(0.0, 1.0)
                                                    };
                                                let (rail, _) = ui.allocate_exact_size(
                                                    vec2(
                                                        (ui.available_width() - 42.0).max(20.0),
                                                        6.0,
                                                    ),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(rail, 3.0, p.glass(0.12));
                                                if fraction > 0.0 {
                                                    let fill = egui::Rect::from_min_size(
                                                        rail.min,
                                                        vec2(
                                                            rail.width() * fraction,
                                                            rail.height(),
                                                        ),
                                                    );
                                                    let color =
                                                        if row.state == TransferState::Failed {
                                                            failure(p)
                                                        } else if matches!(
                                                            row.state,
                                                            TransferState::Cancelled
                                                                | TransferState::Declined
                                                        ) {
                                                            p.text_faint()
                                                        } else {
                                                            success(p)
                                                        };
                                                    ui.painter().rect_filled(fill, 3.0, color);
                                                }
                                                number(ui, &format!("{:.0}%", fraction * 100.0), p);
                                            });
                                            cell(ui, widths[4], |ui| {
                                                number(
                                                    ui,
                                                    &format!(
                                                        "{} / {}",
                                                        format_bytes(row.received),
                                                        format_bytes(row.total)
                                                    ),
                                                    p,
                                                )
                                            });
                                            cell(ui, widths[5], |ui| {
                                                let (icon, color) = match row.state {
                                                    TransferState::Completed => {
                                                        (transfer_icon!("check"), success(p))
                                                    }
                                                    TransferState::Failed => {
                                                        (transfer_icon!("alert-circle"), failure(p))
                                                    }
                                                    TransferState::Transferring => {
                                                        (transfer_icon!("spinner"), p.text_dim())
                                                    }
                                                    _ => {
                                                        (transfer_icon!("status-dot"), p.text_dim())
                                                    }
                                                };
                                                icons.draw(ui, icon, 15.0, color);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(state_label(row.state))
                                                            .font(theme::semibold(12.0))
                                                            .color(color),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(
                                                    row.detail
                                                        .as_deref()
                                                        .unwrap_or(state_label(row.state)),
                                                );
                                            });
                                            cell(ui, widths[6], |ui| {
                                                let time = row
                                                    .local
                                                    .as_ref()
                                                    .and_then(|local| local.completed_at)
                                                    .map(|secs| {
                                                        format!(
                                                            "{:02}:{:02} UTC",
                                                            secs / 3600 % 24,
                                                            secs / 60 % 60
                                                        )
                                                    });
                                                number(ui, time.as_deref().unwrap_or("—"), p);
                                            });
                                            cell(ui, widths[7], |ui| {
                                                if row.state == TransferState::Incoming {
                                                    if icons
                                                        .icon_button(
                                                            ui,
                                                            "View incoming request",
                                                            transfer_icon!("receive-files"),
                                                            26.0,
                                                            p,
                                                        )
                                                        .clicked()
                                                    {
                                                        self.receiving_tab = true;
                                                        ui.ctx().data_mut(|data| {
                                                            data.insert_temp(
                                                                egui::Id::unique(
                                                                    "transfer-scroll-top",
                                                                ),
                                                                true,
                                                            )
                                                        });
                                                    }
                                                } else if !is_terminal(row.state) {
                                                    if ui
                                                        .add_enabled_ui(
                                                            target.connected
                                                                && self.pending.is_none(),
                                                            |ui| {
                                                                icons.icon_button(
                                                                    ui,
                                                                    "Cancel transfer",
                                                                    transfer_icon!("close"),
                                                                    26.0,
                                                                    p,
                                                                )
                                                            },
                                                        )
                                                        .inner
                                                        .clicked()
                                                    {
                                                        command = Some(TransferCommand::Cancel {
                                                            id: row.id.clone(),
                                                        });
                                                    }
                                                } else if let Some(path) = row
                                                    .local
                                                    .as_ref()
                                                    .and_then(|local| local.local_path.as_ref())
                                                    .filter(|path| path.exists())
                                                {
                                                    if icons
                                                        .icon_button(
                                                            ui,
                                                            "Open folder",
                                                            transfer_icon!("folder-open"),
                                                            26.0,
                                                            p,
                                                        )
                                                        .clicked()
                                                    {
                                                        let directory = if path.is_dir() {
                                                            Some(path.as_path())
                                                        } else {
                                                            path.parent()
                                                        };
                                                        if let Some(directory) = directory
                                                            && let Err(error) =
                                                                open_folder(directory)
                                                        {
                                                            self.error = Some(format!(
                                                                "Could not open folder: {error}"
                                                            ));
                                                        }
                                                    }
                                                } else if let Some(detail) = &row.detail {
                                                    let (rect, hint) = ui.allocate_exact_size(
                                                        vec2(26.0, 26.0),
                                                        Sense::hover(),
                                                    );
                                                    icons.paint_at(
                                                        ui.ctx(),
                                                        ui.painter(),
                                                        rect.center(),
                                                        16.0,
                                                        transfer_icon!("info"),
                                                        p.text_dim(),
                                                    );
                                                    hint.on_hover_text(detail);
                                                }
                                            });
                                        })
                                        .response;
                                    ui.painter().hline(
                                        response.rect.x_range(),
                                        response.rect.bottom(),
                                        Stroke::new(1.0, p.glass(0.08)),
                                    );
                                });
                            }
                        });
                });
        });
        command
    }

    fn folder_label(&self, path: &Path) -> String {
        match self.folder_sizes.get(path) {
            Some(Some((bytes, files))) => format!("{} · {files} files", format_bytes(*bytes)),
            Some(None) => "Folder size unavailable".into(),
            None => "Calculating folder size…".into(),
        }
    }

    fn scan_folders(&mut self, ctx: &egui::Context) {
        if let Some(scan) = &self.folder_scan {
            if let Ok(results) = scan.try_recv() {
                self.folder_sizes.extend(
                    results
                        .into_iter()
                        .filter(|(path, _)| self.staged_details.contains_key(path)),
                );
                self.folder_scan = None;
            } else {
                return;
            }
        }
        let folders: Vec<_> = self
            .staged_details
            .iter()
            .filter(|(path, (folder, _))| *folder && !self.folder_sizes.contains_key(*path))
            .map(|(path, _)| path.clone())
            .collect();
        if folders.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.folder_scan = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let results = folders
                .into_iter()
                .map(|path| {
                    let stats = folder_stats(&path);
                    (path, stats)
                })
                .collect();
            let _ = tx.send(results);
            ctx.request_repaint();
        });
    }

    fn finish_picker(&mut self) {
        let Some((kind, result)) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.try_recv().ok())
        else {
            return;
        };
        self.picker = None;
        match result {
            Ok(paths) if matches!(kind, Picker::Destination) => {
                if !self.receiver.enabled
                    && let Some(path) = paths.first()
                {
                    self.receive_dir_input = path.to_string_lossy().into_owned();
                }
            }
            Ok(paths) if !paths.is_empty() => {
                self.add_dropped_paths(paths);
            }
            Ok(_) => {}
            Err(error) => self.error = Some(error),
        }
    }

    fn pick(&mut self, ui: &Ui, kind: Picker) {
        let start = PathBuf::from(&self.receive_dir_input);
        let ctx = ui.ctx().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.picker = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send((kind, native_picker(kind, &start)));
            ctx.request_repaint();
        });
    }
}

fn cell(ui: &mut Ui, width: f32, content: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(width, 42.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 5.0;
            content(ui);
        },
    );
}

fn clipped(ui: &mut Ui, text: &str, p: Palette) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(theme::regular(13.0))
                .color(p.text()),
        )
        .truncate(),
    )
    .on_hover_text(text);
}

fn number(ui: &mut Ui, value: &str, p: Palette) {
    ui.add(
        egui::Label::new(
            RichText::new(value)
                .monospace()
                .size(11.5)
                .color(p.text_dim()),
        )
        .truncate(),
    )
    .on_hover_text(value);
}

fn transfer_name(row: &TransferStatus) -> String {
    row.names.first().map_or_else(
        || {
            if row.files == 0 {
                "Files".into()
            } else {
                format!("{} files", row.files)
            }
        },
        |name| {
            if row.names.len() > 1 {
                format!("{name} +{}", row.names.len() - 1)
            } else {
                name.clone()
            }
        },
    )
}

fn peer_name(row: &TransferStatus, authorized: &[(String, String)]) -> String {
    authorized
        .iter()
        .find(|(fp, _)| fp == &row.peer)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| peer_label(&row.peer, authorized))
}

fn direction(row: &TransferStatus) -> Option<bool> {
    row.local
        .as_ref()
        .map(|local| local.incoming)
        .or(match row.state {
            TransferState::Incoming => Some(true),
            TransferState::Waiting => Some(false),
            _ => None,
        })
}

fn file_icon(name: &str, folder: bool) -> IconKind {
    if folder {
        return transfer_icon!("folder");
    }
    match Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("zip" | "tar" | "gz" | "7z" | "xz" | "rar" | "zst") => transfer_icon!("archive"),
        _ => transfer_icon!("file"),
    }
}

fn success(p: Palette) -> Color32 {
    if p.light {
        Color32::from_rgb(32, 120, 66)
    } else {
        Color32::from_rgb(117, 205, 150)
    }
}

fn failure(p: Palette) -> Color32 {
    if p.light {
        Color32::from_rgb(174, 39, 45)
    } else {
        Color32::from_rgb(255, 129, 134)
    }
}

fn folder_stats(path: &Path) -> Option<(u64, usize)> {
    let mut folders = vec![path.to_path_buf()];
    let (mut bytes, mut files, mut entries) = (0u64, 0, 0);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            entries += 1;
            // shortcut: report no size above the manifest entry limit, revisit if larger transfers are supported.
            if entries > 4096 {
                return None;
            }
            let kind = entry.file_type().ok()?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                bytes = bytes.checked_add(entry.metadata().ok()?.len())?;
                files += 1;
            }
        }
    }
    Some((bytes, files))
}

fn open_folder(path: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(path).spawn().map(|_| ())
}

fn native_picker(kind: Picker, start: &Path) -> Result<Vec<PathBuf>, String> {
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        let picker = match kind {
            Picker::Files => {
                "$d=New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect=$true; if($d.ShowDialog() -eq 'OK'){$d.FileNames}"
            }
            _ => {
                "$d=New-Object System.Windows.Forms.FolderBrowserDialog; if($d.ShowDialog() -eq 'OK'){$d.SelectedPath}"
            }
        };
        Command::new("powershell.exe")
            .creation_flags(0x0800_0000)
            .args(["-NoProfile", "-STA", "-Command", &format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; {picker}")])
            .output()
    };
    #[cfg(not(windows))]
    let output = {
        let start = if start.is_dir() {
            start
        } else {
            Path::new(".")
        };
        let mut kde = Command::new("kdialog");
        if matches!(kind, Picker::Files) {
            kde.arg("--getopenfilename")
                .arg(start)
                .args(["--multiple", "--separate-output"]);
        } else {
            kde.arg("--getexistingdirectory").arg(start);
        }
        kde.output().or_else(|error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error);
            }
            let mut gtk = Command::new("zenity");
            gtk.arg("--file-selection");
            if matches!(kind, Picker::Files) {
                gtk.args(["--multiple", "--separator=\n"]);
            } else {
                gtk.arg("--directory");
            }
            gtk.output()
        })
    };
    let output = output.map_err(|error| format!("Could not open the system picker: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect())
    } else if output.status.code() == Some(1) {
        Ok(Vec::new())
    } else {
        Err("The system picker closed unexpectedly.".into())
    }
}
