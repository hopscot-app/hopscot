//! Inline file-transfer workbench using Hopscot's native `theme` and `widgets`.

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

use egui::{Align, Color32, Frame, Layout, Margin, RichText, Stroke, Ui, vec2};
use hopscot_ui::{
    theme::{self, Palette},
    widgets,
};
use lan_mouse_ipc::{TransferState, TransferStatus};

use super::{
    Device,
    icons::{IconCache, IconKind},
};
use crate::file_transfer::{expand_and_validate_path, format_bytes};

#[derive(Clone, Copy)]
enum Picker {
    Files,
    Folder,
    Destination,
}

pub(super) struct Transfers {
    tab: usize,
    pub(super) receiver: bool,
    pub(super) directory: String,
    pub(super) recipient: usize,
    pub(super) path: String,
    pub(super) staged: Vec<PathBuf>,
    pub(super) jobs: Vec<TransferStatus>,
    picker: Option<mpsc::Receiver<Result<(Picker, Vec<PathBuf>), String>>>,
    pub(super) error: Option<String>,
    tick: Instant,
    next: usize,
}

impl Default for Transfers {
    fn default() -> Self {
        let directory = env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("Downloads")
            .display()
            .to_string();
        Self {
            tab: 0,
            receiver: true,
            directory,
            recipient: 2,
            path: String::new(),
            staged: vec![],
            picker: None,
            error: None,
            tick: Instant::now(),
            next: 3,
            jobs: vec![
                job(
                    "preview-1",
                    2,
                    TransferState::Incoming,
                    vec!["design-specs-v4.pdf".into()],
                    12_400_000,
                ),
                job(
                    "preview-2",
                    3,
                    TransferState::Completed,
                    vec!["wayland-compositor-patch.diff".into()],
                    42_100,
                ),
            ],
        }
    }
}

impl Transfers {
    pub(super) fn focus_recipient(&mut self, recipient: usize) {
        if recipient != 0 {
            self.recipient = recipient;
        }
    }

    pub(super) fn incoming_count(&self) -> usize {
        self.jobs
            .iter()
            .filter(|t| t.state == TransferState::Incoming)
            .count()
    }

    pub(super) fn update(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.picker.as_ref().and_then(|r| r.try_recv().ok()) {
            self.picker = None;
            match result {
                Ok((Picker::Destination, paths)) => {
                    if let Some(path) = paths.first() {
                        self.directory = path.display().to_string();
                    }
                }
                Ok((_, paths)) => self.stage(paths),
                Err(error) => self.error = Some(error),
            }
        }
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty() {
            self.stage(dropped);
        }

        let dt = self.tick.elapsed();
        self.tick = Instant::now();
        for transfer in &mut self.jobs {
            if transfer.state == TransferState::Transferring {
                transfer.received = (transfer.received
                    + (transfer.total.max(1) as f64 * dt.as_secs_f64() / 4.5) as u64)
                    .min(transfer.total);
                if transfer.received >= transfer.total {
                    transfer.state = TransferState::Completed;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
            }
        }
    }

    pub(super) fn show_inline(
        &mut self,
        ui: &mut Ui,
        devices: &[Device],
        p: Palette,
        icons: &mut IconCache,
    ) {
        widgets::card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("File transfers")
                        .font(theme::bold(17.0))
                        .color(p.text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let incoming = self.incoming_count();
                    let label = if incoming > 0 {
                        format!("{incoming} incoming · TCP 4242")
                    } else {
                        "TCP 4242 · TLS".to_owned()
                    };
                    ui.label(
                        RichText::new(label)
                            .font(theme::regular(11.5))
                            .color(p.text_dim()),
                    );
                });
            });
            ui.add_space(12.0);
            if let Some(tab) = widgets::segmented_tabs_with_icons(
                ui,
                "preview-transfer-tabs",
                self.tab,
                &[
                    ("Send files", IconKind::SendTray),
                    ("Receive files", IconKind::ReceiveTray),
                ],
                p,
                16.0,
                |ui, point, icon, color| {
                    icons.paint_at(ui.ctx(), ui.painter(), point, 15.0, icon, color);
                },
            ) {
                self.tab = tab;
                ui.ctx().request_repaint();
            }
            ui.add_space(12.0);
            if self.tab == 0 {
                self.send_view(ui, devices, p, icons);
            } else {
                self.receive_view(ui, devices, p, icons);
            }
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(error)
                        .font(theme::semibold(12.0))
                        .color(p.text()),
                );
            }

            ui.add_space(14.0);
            widgets::separator(ui, p);
            ui.add_space(12.0);
            self.transfers_table(ui, devices, p);
        });
    }

    fn send_view(&mut self, ui: &mut Ui, devices: &[Device], p: Palette, icons: &mut IconCache) {
        ui.horizontal(|ui| {
            icons.draw(ui, IconKind::SendTray, 16.0, p.text());
            ui.label(
                RichText::new("Sending files")
                    .font(theme::semibold(14.5))
                    .color(p.text()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let selected_label = devices
                    .iter()
                    .find(|d| d.number == self.recipient)
                    .map(|d| format!("{} ({})", d.name(), d.ip))
                    .unwrap_or_else(|| "Choose peer".into());
                egui::ComboBox::from_id_salt("preview-transfer-recipient")
                    .width(200.0)
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        for peer in devices {
                            ui.selectable_value(
                                &mut self.recipient,
                                peer.number,
                                format!("{} ({})", peer.name(), peer.ip),
                            );
                        }
                    });
                ui.label(
                    RichText::new("Recipient")
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
            });
        });
        ui.add_space(10.0);

        Frame::new()
            .fill(p.menu())
            .corner_radius(10)
            .stroke(Stroke::new(1.0, p.glass(0.10)))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("Drop files or folders here")
                        .font(theme::semibold(13.0))
                        .color(p.text()),
                );
                ui.label(
                    RichText::new("Or choose items using the native file dialog")
                        .font(theme::regular(12.0))
                        .color(p.text_dim()),
                );
                ui.add_space(8.0);
                let available = self.picker.is_none();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add_enabled_ui(available, |ui| {
                            widgets::pill(ui, "Choose files", None, false, p)
                        })
                        .inner
                        .clicked()
                    {
                        self.pick(ui.ctx(), Picker::Files);
                    }
                    if ui
                        .add_enabled_ui(available, |ui| {
                            widgets::pill(ui, "Choose folder", None, false, p)
                        })
                        .inner
                        .clicked()
                    {
                        self.pick(ui.ctx(), Picker::Folder);
                    }
                });
            });
        ui.add_space(10.0);

        widgets::small_label(ui, "Manual path (optional)", p);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 80.0).max(120.0);
            let field = ui.allocate_ui(vec2(w, 38.0), |ui| {
                widgets::text_field(ui, &mut self.path, "/path/to/item or ~/folder", p)
            });
            if widgets::pill(ui, "Add", None, false, p).clicked()
                || (field.inner.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                match expand_and_validate_path(&self.path) {
                    Ok(path) if path.exists() => {
                        self.stage(vec![path]);
                        self.path.clear();
                    }
                    Ok(_) => self.error = Some("That path does not exist.".into()),
                    Err(error) => self.error = Some(error),
                }
            }
        });
        ui.add_space(10.0);

        Frame::new()
            .fill(p.menu())
            .corner_radius(10)
            .stroke(Stroke::new(1.0, p.glass(0.08)))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if self.staged.is_empty() {
                    ui.label(
                        RichText::new("No files or folders queued.")
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                } else {
                    let mut remove = None;
                    for (i, path) in self.staged.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(4.0);
                            widgets::separator(ui, p);
                            ui.add_space(4.0);
                        }
                        ui.horizontal(|ui| {
                            let name = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            let suffix = if path.is_dir() { "/" } else { "" };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{name}{suffix}"))
                                        .font(theme::regular(12.0))
                                        .color(p.text()),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::chip(ui, "Remove", false, p).clicked() {
                                    remove = Some(i);
                                }
                                ui.label(
                                    RichText::new(path_size_hint(path))
                                        .font(theme::regular(11.0))
                                        .color(p.text_dim()),
                                );
                            });
                        });
                    }
                    if let Some(i) = remove {
                        self.staged.remove(i);
                    }
                }
            });
        ui.add_space(10.0);

        let total_bytes: u64 = self.staged.iter().map(|p| path_bytes(p)).sum();
        let can_send = devices
            .iter()
            .any(|peer| peer.number == self.recipient && peer.online)
            && !self.staged.is_empty();
        ui.horizontal(|ui| {
            let summary = if self.staged.is_empty() {
                "0 items queued".to_owned()
            } else {
                format!(
                    "{} {} queued · {}",
                    self.staged.len(),
                    if self.staged.len() == 1 {
                        "item"
                    } else {
                        "items"
                    },
                    format_bytes(total_bytes)
                )
            };
            ui.label(
                RichText::new(summary)
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled_ui(can_send, |ui| {
                        icons.pill_svg(ui, "Send files", IconKind::SendButton, true, p)
                    })
                    .inner
                    .clicked()
                {
                    let total = total_bytes.max(1_024_000);
                    let names = self
                        .staged
                        .drain(..)
                        .map(|path| {
                            path.file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy()
                                .into_owned()
                        })
                        .collect();
                    let id = format!("preview-{}", self.next);
                    self.next += 1;
                    self.jobs.push(job(
                        &id,
                        self.recipient,
                        TransferState::Waiting,
                        names,
                        total,
                    ));
                    self.error = None;
                }
                if !self.staged.is_empty() && widgets::pill(ui, "Clear", None, false, p).clicked() {
                    self.staged.clear();
                }
            });
        });
    }

    fn receive_view(&mut self, ui: &mut Ui, devices: &[Device], p: Palette, icons: &mut IconCache) {
        ui.horizontal(|ui| {
            icons.draw(ui, IconKind::ReceiveTray, 16.0, p.text());
            ui.label(
                RichText::new("Receiving files")
                    .font(theme::semibold(14.5))
                    .color(p.text()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut rx = self.receiver;
                if widgets::switch(ui, &mut rx, "Accept incoming", p).changed() {
                    if rx {
                        match expand_and_validate_path(&self.directory) {
                            Ok(path) if path.is_dir() => {
                                self.receiver = true;
                                self.error = None;
                            }
                            _ => {
                                self.error =
                                    Some("Choose an existing destination directory.".into())
                            }
                        }
                    } else {
                        self.receiver = false;
                        for job in &mut self.jobs {
                            if job.state == TransferState::Incoming
                                || (job.detail.as_deref() == Some("Incoming · simulated")
                                    && job.state == TransferState::Transferring)
                            {
                                job.state = TransferState::Cancelled;
                            }
                        }
                    }
                }
            });
        });
        ui.add_space(10.0);

        widgets::small_label(ui, "Destination directory", p);
        ui.add_enabled_ui(!self.receiver, |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 128.0).max(120.0);
                ui.allocate_ui(vec2(w, 38.0), |ui| {
                    widgets::text_field(ui, &mut self.directory, "/home/user/Downloads", p);
                });
                if ui
                    .add_enabled_ui(self.picker.is_none(), |ui| {
                        widgets::pill(ui, "Browse", None, false, p)
                    })
                    .inner
                    .clicked()
                {
                    self.pick(ui.ctx(), Picker::Destination);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(if self.receiver {
                "Listening on TCP 4242. Disable Accept incoming to change folder."
            } else {
                "Receiving paused. Enable Accept incoming to receive files."
            })
            .font(theme::regular(11.5))
            .color(p.text_dim()),
        );
        ui.add_space(12.0);

        let incoming_count = self.incoming_count();
        ui.label(
            RichText::new(format!("Incoming requests ({incoming_count})"))
                .font(theme::semibold(13.0))
                .color(p.text()),
        );
        ui.add_space(6.0);

        if incoming_count == 0 {
            Frame::new()
                .fill(p.menu())
                .corner_radius(10)
                .stroke(Stroke::new(1.0, p.glass(0.08)))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("No pending incoming file offers.")
                            .font(theme::regular(12.0))
                            .color(p.text_dim()),
                    );
                });
        } else {
            for transfer in self
                .jobs
                .iter_mut()
                .rev()
                .filter(|j| j.state == TransferState::Incoming)
            {
                Frame::new()
                    .fill(p.menu())
                    .corner_radius(10)
                    .stroke(Stroke::new(1.0, p.glass(0.10)))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let title = transfer
                            .names
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "Incoming transfer".into());
                        let sender_name = devices
                            .iter()
                            .find(|d| d.number.to_string() == transfer.peer)
                            .map(|d| format!("From {} ({})", d.name(), d.ip))
                            .unwrap_or_else(|| format!("From Peer #{}", transfer.peer));
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(
                                    RichText::new(title)
                                        .font(theme::semibold(13.0))
                                        .color(p.text()),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{sender_name} · {}",
                                        format_bytes(transfer.total)
                                    ))
                                    .font(theme::regular(11.5))
                                    .color(p.text_dim()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled_ui(self.receiver, |ui| {
                                        widgets::pill(ui, "Accept", None, true, p)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    transfer.state = TransferState::Transferring;
                                    transfer.detail = Some("Incoming · simulated".into());
                                }
                                if widgets::pill(ui, "Decline", None, false, p).clicked() {
                                    transfer.state = TransferState::Declined;
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        }
    }

    fn transfers_table(&mut self, ui: &mut Ui, devices: &[Device], p: Palette) {
        let count = self
            .jobs
            .iter()
            .filter(|j| j.state != TransferState::Incoming)
            .count();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Active & recent transfers")
                    .font(theme::semibold(14.5))
                    .color(p.text()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{count} entries"))
                        .font(theme::regular(11.5))
                        .color(p.text_dim()),
                );
            });
        });
        ui.add_space(10.0);

        if count == 0 {
            ui.label(
                RichText::new("No active or recent transfers.")
                    .font(theme::regular(12.0))
                    .color(p.text_dim()),
            );
            return;
        }

        egui::Grid::new("preview-transfers-table")
            .num_columns(6)
            .spacing(vec2(20.0, 10.0))
            .min_col_width(80.0)
            .show(ui, |ui| {
                for heading in [
                    "File",
                    "Peer",
                    "Progress",
                    "Transferred",
                    "Status",
                    "Action",
                ] {
                    ui.label(
                        RichText::new(heading)
                            .font(theme::semibold(11.5))
                            .color(p.text_dim()),
                    );
                }
                ui.end_row();

                for transfer in self
                    .jobs
                    .iter_mut()
                    .rev()
                    .filter(|j| j.state != TransferState::Incoming)
                {
                    let file_label = if transfer.files <= 1 {
                        transfer
                            .names
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "Transfer".into())
                    } else {
                        format!(
                            "{} (+{} more)",
                            transfer
                                .names
                                .first()
                                .map(String::as_str)
                                .unwrap_or("Files"),
                            transfer.files - 1
                        )
                    };
                    let peer_name = devices
                        .iter()
                        .find(|d| d.number.to_string() == transfer.peer)
                        .map(|d| d.name().to_owned())
                        .unwrap_or_else(|| format!("Peer #{}", transfer.peer));
                    let incoming = transfer.detail.as_deref() == Some("Incoming · simulated");
                    let peer_dir = if incoming {
                        format!("From {peer_name}")
                    } else {
                        format!("To {peer_name}")
                    };
                    let fraction = if transfer.total == 0 {
                        if transfer.state == TransferState::Completed {
                            1.0
                        } else {
                            0.0
                        }
                    } else {
                        (transfer.received as f32 / transfer.total as f32).clamp(0.0, 1.0)
                    };
                    let bytes_label = format!(
                        "{} / {}",
                        format_bytes(transfer.received),
                        format_bytes(transfer.total)
                    );
                    let (status_text, dot_color) = match transfer.state {
                        TransferState::Waiting | TransferState::Accepted => {
                            ("Waiting", Color32::from_rgb(218, 165, 65))
                        }
                        TransferState::Transferring => {
                            ("Transferring", Color32::from_rgb(75, 176, 112))
                        }
                        TransferState::Completed => ("Completed", Color32::from_rgb(75, 176, 112)),
                        TransferState::Declined => ("Declined", p.text_dim()),
                        TransferState::Cancelled => ("Cancelled", p.text_dim()),
                        TransferState::Failed => ("Failed", Color32::from_rgb(218, 80, 80)),
                        TransferState::Incoming => unreachable!(),
                    };

                    ui.add(
                        egui::Label::new(
                            RichText::new(&file_label)
                                .font(theme::regular(12.0))
                                .color(p.text()),
                        )
                        .truncate(),
                    );
                    ui.label(
                        RichText::new(peer_dir)
                            .font(theme::regular(12.5))
                            .color(p.text_dim()),
                    );
                    let (bar_rect, _) =
                        ui.allocate_exact_size(vec2(120.0, 6.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar_rect, 3.0, p.glass(0.14));
                    let fill_rect = egui::Rect::from_min_size(
                        bar_rect.min,
                        vec2(bar_rect.width() * fraction, bar_rect.height()),
                    );
                    ui.painter().rect_filled(fill_rect, 3.0, dot_color);

                    ui.label(
                        RichText::new(bytes_label)
                            .font(theme::regular(11.5))
                            .color(p.text_dim()),
                    );
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, dot_color);
                        ui.label(
                            RichText::new(status_text)
                                .font(theme::semibold(12.0))
                                .color(p.text()),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        match transfer.state {
                            TransferState::Waiting | TransferState::Accepted => {
                                if widgets::chip(ui, "Simulate accept", false, p).clicked() {
                                    transfer.state = TransferState::Transferring;
                                    transfer.detail = Some("Outgoing · simulated".into());
                                }
                                if widgets::chip(ui, "Cancel", false, p).clicked() {
                                    transfer.state = TransferState::Cancelled;
                                }
                            }
                            TransferState::Transferring => {
                                if widgets::chip(ui, "Cancel", false, p).clicked() {
                                    transfer.state = TransferState::Cancelled;
                                }
                            }
                            TransferState::Failed | TransferState::Cancelled => {
                                if widgets::chip(ui, "Retry", false, p).clicked() {
                                    transfer.received = 0;
                                    transfer.state = TransferState::Waiting;
                                }
                            }
                            TransferState::Completed => {
                                if widgets::chip(ui, "Open folder", false, p).clicked() {
                                    let _ = Command::new("xdg-open").arg(&self.directory).spawn();
                                }
                            }
                            TransferState::Declined | TransferState::Incoming => {}
                        }
                    });
                    ui.end_row();
                }
            });
    }

    pub(super) fn stage(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if !self.staged.contains(&path) {
                self.staged.push(path);
            }
        }
        self.error = None;
    }

    fn pick(&mut self, ctx: &egui::Context, kind: Picker) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let start = if PathBuf::from(&self.directory).is_dir() {
            self.directory.clone()
        } else {
            String::new()
        };
        self.picker = Some(rx);
        std::thread::spawn(move || {
            let mut command = Command::new("kdialog");
            match kind {
                Picker::Files => {
                    command.args([
                        "--getopenfilename",
                        &start,
                        "--multiple",
                        "--separate-output",
                    ]);
                }
                Picker::Folder | Picker::Destination => {
                    command.args(["--getexistingdirectory", &start]);
                }
            }
            let result = command
                .output()
                .map(|output| {
                    let paths = if output.status.success() {
                        String::from_utf8_lossy(&output.stdout)
                            .lines()
                            .filter(|line| !line.is_empty())
                            .map(PathBuf::from)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    (kind, paths)
                })
                .map_err(|error| format!("Could not open the KDE picker: {error}"));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

fn path_bytes(path: &Path) -> u64 {
    path.metadata().map(|m| m.len()).unwrap_or(0)
}

fn path_size_hint(path: &Path) -> String {
    if path.is_dir() {
        "Folder".into()
    } else if let Ok(meta) = path.metadata() {
        format_bytes(meta.len())
    } else {
        "—".into()
    }
}

fn job(
    id: &str,
    peer: usize,
    state: TransferState,
    names: Vec<String>,
    total: u64,
) -> TransferStatus {
    TransferStatus {
        id: id.into(),
        peer: peer.to_string(),
        state,
        total,
        received: if state == TransferState::Completed {
            total
        } else {
            0
        },
        files: names.len(),
        names,
        detail: None,
        local: None,
    }
}
