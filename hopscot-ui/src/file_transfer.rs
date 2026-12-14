//! Per-peer file transfer controls and status view for Hopscot.

use std::{
    collections::BTreeMap,
    env,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use egui::{Align, Layout, Margin, RichText, Stroke, Vec2};
use hopscot_ui::{theme, widgets};
use lan_mouse_ipc::{
    ClientHandle, TransferCommand, TransferReceiverState, TransferState, TransferStatus,
};

pub struct FileTransferTarget<'a> {
    pub handle: ClientHandle,
    pub peer_addr: Option<SocketAddr>,
    pub authorized: &'a [(String, String)],
    pub listen_port: u16,
    pub connected: bool,
    pub capable: bool,
}

pub struct FileTransferUi {
    receiver: TransferReceiverState,
    transfers: Vec<TransferStatus>,
    receive_dir_input: String,
    send_path_input: String,
    staged_paths: Vec<PathBuf>,
    selected_fingerprint: BTreeMap<ClientHandle, usize>,
    error: Option<String>,
}

impl Default for FileTransferUi {
    fn default() -> Self {
        Self {
            receiver: TransferReceiverState::default(),
            transfers: Vec::new(),
            receive_dir_input: default_downloads_dir(),
            send_path_input: String::new(),
            staged_paths: Vec::new(),
            selected_fingerprint: BTreeMap::new(),
            error: None,
        }
    }
}

impl FileTransferUi {
    pub fn reset_live_state(&mut self) {
        self.receiver = TransferReceiverState::default();
        self.transfers.clear();
        self.error = None;
    }

    #[cfg(test)]
    pub fn receiver(&self) -> &TransferReceiverState {
        &self.receiver
    }

    #[cfg(test)]
    pub fn transfers(&self) -> &[TransferStatus] {
        &self.transfers
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(test)]
    pub fn staged_paths(&self) -> &[PathBuf] {
        &self.staged_paths
    }

    pub fn apply_update(
        &mut self,
        receiver: TransferReceiverState,
        transfers: Vec<TransferStatus>,
    ) {
        let changed = self.receiver != receiver || self.transfers != transfers;
        if receiver.enabled
            && let Some(dir) = &receiver.directory
        {
            self.receive_dir_input = dir.to_string_lossy().into_owned();
        }
        self.receiver = receiver;
        self.transfers = transfers;
        if changed {
            self.error = None;
        }
    }

    pub fn handle_command_result(&mut self, result: Result<Vec<TransferStatus>, String>) {
        match result {
            Ok(transfers) => {
                self.transfers = transfers;
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }

    pub fn incoming_offers(&self) -> Vec<&TransferStatus> {
        let mut offers: Vec<_> = self
            .transfers
            .iter()
            .filter(|t| t.state == TransferState::Incoming)
            .collect();
        offers.sort_by(|a, b| a.id.cmp(&b.id));
        offers
    }

    pub fn add_staged_path_str(&mut self, raw: &str) -> Result<(), String> {
        match expand_and_validate_path(raw) {
            Ok(path) => {
                if !self.staged_paths.contains(&path) {
                    self.staged_paths.push(path);
                }
                self.error = None;
                Ok(())
            }
            Err(err) => {
                self.error = Some(err.clone());
                Err(err)
            }
        }
    }

    pub fn add_dropped_files(&mut self, dropped: &[egui::DroppedFileHandle]) -> usize {
        self.add_dropped_paths(dropped.iter().map(|file| file.path().to_path_buf()))
    }

    pub fn add_dropped_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let mut added = 0;
        let mut saw_invalid = false;
        for path in paths {
            if !path.as_os_str().is_empty() && path.is_absolute() {
                if !self.staged_paths.contains(&path) {
                    self.staged_paths.push(path);
                }
                added += 1;
            } else {
                saw_invalid = true;
            }
        }
        if added > 0 {
            self.error = None;
        } else if saw_invalid {
            self.error = Some("Dropped item does not have an absolute local file path.".into());
        }
        added
    }

    pub fn validate_receive_dir(&mut self) -> Result<PathBuf, String> {
        match expand_and_validate_path(&self.receive_dir_input) {
            Ok(path) => {
                self.error = None;
                Ok(path)
            }
            Err(err) => {
                self.error = Some(err.clone());
                Err(err)
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        target: FileTransferTarget<'_>,
        palette: theme::Palette,
    ) -> Option<TransferCommand> {
        let mut command = None;

        egui::Frame::new()
            .fill(palette.inset())
            .corner_radius(theme::SURFACE_RADIUS)
            .stroke(Stroke::new(1.0, palette.glass(0.08)))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("FILE TRANSFER")
                            .font(theme::semibold(10.5))
                            .color(palette.text_faint()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (status_text, status_color) = if !target.capable {
                            ("Unavailable".to_owned(), palette.text_dim())
                        } else if self.receiver.enabled {
                            (
                                format!("Listening on TCP {}", target.listen_port),
                                palette.accent,
                            )
                        } else {
                            ("Receiving off".to_owned(), palette.text_dim())
                        };
                        ui.label(
                            RichText::new(status_text)
                                .font(theme::semibold(12.0))
                                .color(status_color),
                        );
                    });
                });
                ui.add_space(8.0);

                if !target.capable {
                    ui.label(
                        RichText::new("File transfer requires the matching Hopscot service.")
                            .font(theme::regular(12.0))
                            .color(palette.text_dim()),
                    );
                    return;
                }

                if let Some(err) = self.error.clone() {
                    let mut dismiss = false;
                    egui::Frame::new()
                        .fill(palette.surface())
                        .corner_radius(theme::SURFACE_RADIUS)
                        .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.35)))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&err)
                                            .font(theme::regular(12.0))
                                            .color(palette.accent),
                                    )
                                    .wrap(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::icon_button(
                                        ui,
                                        theme::glyph::X,
                                        12.0,
                                        "Dismiss error",
                                        false,
                                        palette,
                                    )
                                    .clicked()
                                    {
                                        dismiss = true;
                                    }
                                });
                            });
                        });
                    if dismiss {
                        self.error = None;
                    }
                    ui.add_space(8.0);
                }

                ui.label(
                    RichText::new("RECEIVE FILES")
                        .font(theme::semibold(10.0))
                        .color(palette.text_faint()),
                );
                ui.add_space(4.0);
                if self.receiver.enabled {
                    let mut active_dir = self
                        .receiver
                        .directory
                        .as_ref()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.receive_dir_input.clone());
                    ui.add_enabled_ui(false, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut active_dir)
                                .desired_width(f32::INFINITY),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(target.connected, |ui| {
                                widgets::pill(ui, "Disable receiving", None, false, palette)
                            })
                            .inner
                            .clicked()
                        {
                            self.error = None;
                            command = Some(TransferCommand::Disable);
                        }
                        ui.label(
                            RichText::new(format!(
                                "Listening on TCP {} · disable to change destination",
                                target.listen_port
                            ))
                            .font(theme::regular(11.5))
                            .color(palette.text_dim()),
                        );
                    });
                } else {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.receive_dir_input)
                            .hint_text("~/Downloads")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(target.connected, |ui| {
                                widgets::pill(ui, "Enable receiving", None, true, palette)
                            })
                            .inner
                            .clicked()
                            && let Ok(directory) = self.validate_receive_dir()
                        {
                            command = Some(TransferCommand::Enable { directory });
                        }
                        ui.label(
                            RichText::new("Choose an existing destination directory before accepting incoming offers.")
                                .font(theme::regular(11.5))
                                .color(palette.text_dim()),
                        );
                    });
                }

                widgets::separator(ui, palette);

                ui.label(
                    RichText::new("SEND FILES")
                        .font(theme::semibold(10.0))
                        .color(palette.text_faint()),
                );
                ui.add_space(6.0);

                let fp_idx = self
                    .selected_fingerprint
                    .get(&target.handle)
                    .copied()
                    .unwrap_or(0)
                    .min(target.authorized.len().saturating_sub(1));

                if target.authorized.is_empty() {
                    ui.label(
                        RichText::new("No paired fingerprints available. Pair a computer first.")
                            .font(theme::regular(12.0))
                            .color(palette.text_dim()),
                    );
                } else {
                    let current = &target.authorized[fp_idx];
                    egui::ComboBox::from_id_salt(("file-transfer-fp", target.handle))
                        .selected_text(format!(
                            "{} ({}…)",
                            current.1,
                            short_fp(&current.0)
                        ))
                        .show_ui(ui, |ui| {
                            for (idx, (fp, name)) in target.authorized.iter().enumerate() {
                                let label = format!("{name} ({}…)", short_fp(fp));
                                if ui.selectable_label(idx == fp_idx, label).clicked() {
                                    self.selected_fingerprint.insert(target.handle, idx);
                                }
                            }
                        });
                }

                ui.add_space(4.0);
                let valid_ipv4_addr = target.peer_addr.filter(|a| a.is_ipv4() && a.port() != 0);
                match (target.peer_addr, valid_ipv4_addr) {
                    (_, Some(addr)) => {
                        ui.label(
                            RichText::new(format!("Target address: {addr}"))
                                .font(theme::regular(11.5))
                                .color(palette.text_faint()),
                        );
                    }
                    (Some(addr), None) => {
                        ui.label(
                            RichText::new(format!(
                                "Target {addr} is not a reachable IPv4 address:port."
                            ))
                            .font(theme::regular(11.5))
                            .color(palette.accent),
                        );
                    }
                    (None, None) => {
                        ui.label(
                            RichText::new("No reachable peer address yet (waiting for peer IP).")
                                .font(theme::regular(11.5))
                                .color(palette.text_dim()),
                        );
                    }
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Add an absolute path (or ~/...) or drag & drop files or folders onto the window.",
                    )
                    .font(theme::regular(11.5))
                    .color(palette.text_dim()),
                );
                ui.add_space(4.0);

                let mut trigger_add = false;
                ui.horizontal(|ui| {
                    let field_w = (ui.available_width() - 96.0).max(120.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.send_path_input)
                            .hint_text("/path/to/file or ~/folder")
                            .desired_width(field_w),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        trigger_add = true;
                    }
                    if ui.button("Add path").clicked() {
                        trigger_add = true;
                    }
                });
                if trigger_add {
                    let raw = self.send_path_input.clone();
                    if self.add_staged_path_str(&raw).is_ok() {
                        self.send_path_input.clear();
                    }
                }

                if !self.staged_paths.is_empty() {
                    ui.add_space(6.0);
                    let mut remove_idx = None;
                    for (idx, path) in self.staged_paths.iter().enumerate() {
                        let text = path.to_string_lossy();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text.as_ref())
                                        .font(theme::regular(12.0))
                                        .color(palette.text()),
                                )
                                .truncate(),
                            )
                            .on_hover_text(text.as_ref());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    theme::glyph::X,
                                    11.0,
                                    "Remove staged path",
                                    false,
                                    palette,
                                )
                                .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                    }
                    if let Some(idx) = remove_idx {
                        self.staged_paths.remove(idx);
                    }
                }

                ui.add_space(8.0);
                let can_send = target.connected
                    && !self.staged_paths.is_empty()
                    && valid_ipv4_addr.is_some()
                    && !target.authorized.is_empty();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled_ui(can_send, |ui| {
                            widgets::pill(ui, "Send files", Some(theme::glyph::CHEVRON_RIGHT), true, palette)
                        })
                        .inner
                        .clicked()
                        && let (Some(address), Some((fingerprint, _))) =
                            (valid_ipv4_addr, target.authorized.get(fp_idx))
                    {
                        self.error = None;
                        command = Some(TransferCommand::Send {
                            fingerprint: fingerprint.clone(),
                            address,
                            paths: self.staged_paths.clone(),
                        });
                    }
                    if !self.staged_paths.is_empty() && ui.button("Clear").clicked() {
                        self.staged_paths.clear();
                        self.error = None;
                    }
                });

                widgets::separator(ui, palette);

                ui.label(
                    RichText::new("TRANSFERS")
                        .font(theme::semibold(10.0))
                        .color(palette.text_faint()),
                );
                ui.add_space(6.0);

                if self.transfers.is_empty() {
                    ui.label(
                        RichText::new("No active or recent transfers.")
                            .font(theme::regular(12.0))
                            .color(palette.text_faint()),
                    );
                } else {
                    let mut ordered: Vec<&TransferStatus> = self.transfers.iter().collect();
                    ordered.sort_by(|a, b| {
                        is_terminal(a.state)
                            .cmp(&is_terminal(b.state))
                            .then_with(|| a.id.cmp(&b.id))
                    });
                    for transfer in ordered {
                        if let Some(cmd) =
                            render_transfer_row(ui, transfer, target.authorized, target.connected, palette)
                        {
                            self.error = None;
                            command = Some(cmd);
                        }
                        ui.add_space(6.0);
                    }
                }
            });

        command
    }
}

pub(crate) fn render_transfer_row(
    ui: &mut egui::Ui,
    transfer: &TransferStatus,
    authorized: &[(String, String)],
    connected: bool,
    palette: theme::Palette,
) -> Option<TransferCommand> {
    let mut command = None;

    egui::Frame::new()
        .fill(palette.surface())
        .corner_radius(theme::SURFACE_RADIUS)
        .stroke(Stroke::new(1.0, palette.glass(0.06)))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let state_color = match transfer.state {
                    TransferState::Incoming
                    | TransferState::Transferring
                    | TransferState::Failed => palette.accent,
                    _ => palette.text_dim(),
                };
                ui.label(
                    RichText::new(state_label(transfer.state))
                        .font(theme::semibold(12.0))
                        .color(state_color),
                );
                ui.label(
                    RichText::new(format!("· #{}", short_id(&transfer.id)))
                        .font(theme::regular(11.5))
                        .color(palette.text_faint()),
                )
                .on_hover_text(&transfer.id);
                ui.label(
                    RichText::new(format!("· {}", peer_label(&transfer.peer, authorized)))
                        .font(theme::regular(11.5))
                        .color(palette.text_dim()),
                )
                .on_hover_text(&transfer.peer);
            });

            ui.add_space(2.0);
            ui.label(
                RichText::new(transfer_summary(transfer))
                    .font(theme::regular(12.0))
                    .color(palette.text()),
            );

            if matches!(
                transfer.state,
                TransferState::Accepted | TransferState::Transferring | TransferState::Completed
            ) || transfer.received > 0
            {
                ui.add_space(4.0);
                let fraction = if transfer.total > 0 {
                    (transfer.received as f32 / transfer.total as f32).clamp(0.0, 1.0)
                } else if transfer.state == TransferState::Completed {
                    1.0
                } else {
                    0.0
                };
                let (bar_rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 6.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(bar_rect, 3.0, palette.glass(0.10));
                if fraction > 0.0 {
                    let fill_rect = egui::Rect::from_min_size(
                        bar_rect.min,
                        Vec2::new(bar_rect.width() * fraction, bar_rect.height()),
                    );
                    ui.painter().rect_filled(fill_rect, 3.0, palette.accent);
                }
            }

            if let Some(detail) = &transfer.detail {
                ui.add_space(4.0);
                ui.label(RichText::new(detail).font(theme::regular(11.5)).color(
                    if transfer.state == TransferState::Failed {
                        palette.accent
                    } else {
                        palette.text_dim()
                    },
                ));
            }

            match transfer.state {
                TransferState::Incoming => {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled_ui(connected, |ui| {
                                widgets::pill(
                                    ui,
                                    "Accept",
                                    Some(theme::glyph::CHECK),
                                    true,
                                    palette,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            command = Some(TransferCommand::Accept {
                                id: transfer.id.clone(),
                            });
                        }
                        if ui
                            .add_enabled_ui(connected, |ui| {
                                widgets::pill(ui, "Decline", Some(theme::glyph::X), false, palette)
                            })
                            .inner
                            .clicked()
                        {
                            command = Some(TransferCommand::Decline {
                                id: transfer.id.clone(),
                            });
                        }
                    });
                }
                TransferState::Waiting | TransferState::Accepted | TransferState::Transferring => {
                    ui.add_space(6.0);
                    if ui
                        .add_enabled_ui(connected, |ui| {
                            widgets::pill(ui, "Cancel", Some(theme::glyph::X), false, palette)
                        })
                        .inner
                        .clicked()
                    {
                        command = Some(TransferCommand::Cancel {
                            id: transfer.id.clone(),
                        });
                    }
                }
                TransferState::Completed
                | TransferState::Declined
                | TransferState::Cancelled
                | TransferState::Failed => {}
            }
        });

    command
}

pub fn peer_label(fingerprint: &str, authorized: &[(String, String)]) -> String {
    if let Some((_, name)) = authorized.iter().find(|(fp, _)| fp == fingerprint) {
        format!("{name} ({}…)", short_fp(fingerprint))
    } else {
        format!("{}…", short_fp(fingerprint))
    }
}

pub fn transfer_summary(transfer: &TransferStatus) -> String {
    let items = if transfer.names.is_empty() {
        format!(
            "{} {}",
            transfer.files,
            if transfer.files == 1 { "file" } else { "files" }
        )
    } else {
        let shown: Vec<&str> = transfer.names.iter().take(3).map(String::as_str).collect();
        let mut names = shown.join(", ");
        let extra = transfer.files.saturating_sub(shown.len());
        if extra > 0 {
            names.push_str(&format!(" (+{extra} more)"));
        }
        format!(
            "{names} · {} {}",
            transfer.files,
            if transfer.files == 1 { "file" } else { "files" }
        )
    };
    format!(
        "{items} · {} / {}",
        format_bytes(transfer.received),
        format_bytes(transfer.total)
    )
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn state_label(state: TransferState) -> &'static str {
    match state {
        TransferState::Incoming => "Incoming offer",
        TransferState::Waiting => "Waiting for peer",
        TransferState::Accepted => "Accepted",
        TransferState::Transferring => "Transferring",
        TransferState::Completed => "Completed",
        TransferState::Declined => "Declined",
        TransferState::Cancelled => "Cancelled",
        TransferState::Failed => "Failed",
    }
}

fn is_terminal(state: TransferState) -> bool {
    matches!(
        state,
        TransferState::Completed
            | TransferState::Declined
            | TransferState::Cancelled
            | TransferState::Failed
    )
}

fn short_fp(fp: &str) -> &str {
    &fp[..fp.len().min(11)]
}

fn short_id(id: &str) -> &str {
    &id[..id.len().min(8)]
}

fn default_downloads_dir() -> String {
    resolve_downloads_dir_with(
        cfg!(windows),
        |key| env::var(key).ok(),
        |path| path.is_dir(),
    )
}

fn resolve_downloads_dir_with(
    windows: bool,
    env_var: impl Fn(&str) -> Option<String>,
    is_dir: impl Fn(&Path) -> bool,
) -> String {
    let home = if windows {
        env_var("USERPROFILE").or_else(|| env_var("HOME"))
    } else {
        env_var("HOME")
    }
    .map(|v| v.trim().to_owned())
    .filter(|v| !v.is_empty());

    if let Some(xdg) = env_var("XDG_DOWNLOAD_DIR") {
        let xdg = xdg.trim();
        if !xdg.is_empty()
            && let Ok(expanded) = expand_home_with(xdg, home.as_deref())
            && (expanded.is_absolute()
                || (windows && is_windows_absolute(&expanded.to_string_lossy())))
        {
            return expanded.to_string_lossy().into_owned();
        }
    }

    if let Some(home) = home {
        let downloads = if windows {
            PathBuf::from(format!("{}\\Downloads", home.trim_end_matches(['\\', '/'])))
        } else {
            PathBuf::from(format!("{}/Downloads", home.trim_end_matches('/')))
        };
        if is_dir(&downloads) {
            return downloads.to_string_lossy().into_owned();
        }
        return home;
    }

    String::new()
}

fn is_windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn expand_home_with(raw: &str, home: Option<&str>) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an absolute file or folder path.".into());
    }
    if trimmed == "~" {
        let home = home
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| "Could not resolve home directory for '~'.".to_owned())?;
        return Ok(PathBuf::from(home));
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        let home = home
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| "Could not resolve home directory for '~/'.".to_owned())?;
        return if rest.is_empty() {
            Ok(PathBuf::from(home))
        } else {
            Ok(Path::new(home).join(rest))
        };
    }
    Ok(PathBuf::from(trimmed))
}

fn expand_and_validate_path_with(raw: &str, home: Option<&str>) -> Result<PathBuf, String> {
    let path = expand_home_with(raw, home)?;
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return Err(
            "Path must be absolute (or start with ~/); relative paths are not allowed.".into(),
        );
    }
    Ok(path)
}

pub fn expand_and_validate_path(raw: &str) -> Result<PathBuf, String> {
    let home = if cfg!(windows) {
        env::var("USERPROFILE").or_else(|_| env::var("HOME")).ok()
    } else {
        env::var("HOME").ok()
    };
    expand_and_validate_path_with(raw, home.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_downloads_directory_from_env() {
        let xdg_path = if cfg!(windows) {
            r"D:\downloads"
        } else {
            "/data/downloads"
        };
        let xdg_home = if cfg!(windows) {
            r"C:\Users\alice"
        } else {
            "/home/alice"
        };
        let xdg = resolve_downloads_dir_with(
            cfg!(windows),
            |key| match key {
                "XDG_DOWNLOAD_DIR" => Some(xdg_path.into()),
                "HOME" | "USERPROFILE" => Some(xdg_home.into()),
                _ => None,
            },
            |_| false,
        );
        assert_eq!(xdg, xdg_path);

        let unix_downloads = resolve_downloads_dir_with(
            false,
            |key| match key {
                "HOME" => Some("/home/alice".into()),
                _ => None,
            },
            |path| path == Path::new("/home/alice/Downloads"),
        );
        assert_eq!(unix_downloads, "/home/alice/Downloads");

        let unix_fallback = resolve_downloads_dir_with(
            false,
            |key| match key {
                "HOME" => Some("/home/alice".into()),
                _ => None,
            },
            |_| false,
        );
        assert_eq!(unix_fallback, "/home/alice");

        let win_downloads = resolve_downloads_dir_with(
            true,
            |key| match key {
                "USERPROFILE" => Some(r"C:\Users\alice".into()),
                _ => None,
            },
            |path| path == Path::new(r"C:\Users\alice\Downloads"),
        );
        assert_eq!(win_downloads, r"C:\Users\alice\Downloads");

        let win_fallback = resolve_downloads_dir_with(
            true,
            |key| match key {
                "USERPROFILE" => Some(r"C:\Users\alice".into()),
                _ => None,
            },
            |_| false,
        );
        assert_eq!(win_fallback, r"C:\Users\alice");
    }

    #[test]
    fn expands_tilde_and_rejects_empty_or_relative_paths() {
        let home = if cfg!(windows) {
            r"C:\Users\alice"
        } else {
            "/home/alice"
        };
        let expected_notes = Path::new(home).join("Downloads").join("notes.txt");
        assert_eq!(
            expand_and_validate_path_with("~/Downloads/notes.txt", Some(home)).unwrap(),
            expected_notes
        );
        assert_eq!(
            expand_and_validate_path_with("~", Some(home)).unwrap(),
            PathBuf::from(home)
        );
        assert!(expand_and_validate_path_with("", Some(home)).is_err());
        assert!(expand_and_validate_path_with("   ", Some(home)).is_err());
        assert!(expand_and_validate_path_with("relative/file.txt", Some(home)).is_err());
        assert!(expand_and_validate_path_with("./file.txt", Some(home)).is_err());
        assert!(expand_and_validate_path_with("~/file.txt", None).is_err());
    }

    #[test]
    fn stages_multiple_paths_including_commas_without_splitting() {
        let mut ui = FileTransferUi::default();
        let root = if cfg!(windows) { r"C:\tmp" } else { "/tmp" };
        let p1 = Path::new(root).join("report, final.pdf");
        let p2 = Path::new(root).join("folder, with, commas");
        ui.add_staged_path_str(&p1.to_string_lossy()).unwrap();
        ui.add_staged_path_str(&p2.to_string_lossy()).unwrap();
        ui.add_staged_path_str(&p1.to_string_lossy()).unwrap();
        assert_eq!(ui.staged_paths(), &[p1, p2]);

        assert!(ui.add_staged_path_str("relative,name.txt").is_err());
        assert!(ui.error().is_some());
    }

    #[test]
    fn syncs_transfer_updates_and_persists_or_clears_errors() {
        let mut ui = FileTransferUi::default();
        ui.handle_command_result(Err("peer is not code-paired".into()));
        assert_eq!(ui.error(), Some("peer is not code-paired"));

        let receiver = TransferReceiverState {
            enabled: true,
            directory: Some(PathBuf::from("/tmp/incoming")),
        };
        let offer = TransferStatus {
            id: "abcd1234abcd1234abcd1234abcd1234".into(),
            peer: "aa:bb:cc".into(),
            state: TransferState::Incoming,
            total: 2048,
            received: 0,
            files: 1,
            names: vec!["archive.zip".into()],
            detail: None,
        };
        ui.apply_update(receiver.clone(), vec![offer.clone()]);
        assert!(ui.receiver().enabled);
        assert_eq!(ui.receive_dir_input, "/tmp/incoming");
        assert_eq!(ui.transfers(), &[offer]);
        assert_eq!(ui.incoming_offers().len(), 1);
        assert_eq!(ui.error(), None);

        ui.handle_command_result(Err("another outgoing transfer is active".into()));
        assert_eq!(ui.error(), Some("another outgoing transfer is active"));
        ui.handle_command_result(Ok(Vec::new()));
        assert_eq!(ui.error(), None);
    }

    #[test]
    fn formats_bytes_human_readably() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }

    #[derive(Debug)]
    struct TestDroppedFile(PathBuf);

    impl egui::DroppedFile for TestDroppedFile {
        fn path(&self) -> &Path {
            &self.0
        }

        #[cfg(not(target_arch = "wasm32"))]
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn dropped_files_append_absolute_paths_and_reset_clears_live_state() {
        let mut ui = FileTransferUi::default();
        let root = if cfg!(windows) { r"C:\tmp" } else { "/tmp" };
        let abs = Path::new(root).join("photo, 1.png");
        let rel = PathBuf::from("relative.png");
        let dropped: Vec<egui::DroppedFileHandle> = vec![
            std::sync::Arc::new(TestDroppedFile(abs.clone())),
            std::sync::Arc::new(TestDroppedFile(rel)),
            std::sync::Arc::new(TestDroppedFile(PathBuf::new())),
        ];
        assert_eq!(ui.add_dropped_files(&dropped), 1);
        assert_eq!(ui.staged_paths(), std::slice::from_ref(&abs));
        assert_eq!(ui.error(), None);

        ui.apply_update(
            TransferReceiverState {
                enabled: true,
                directory: Some(Path::new(root).to_path_buf()),
            },
            vec![TransferStatus {
                id: "1234".into(),
                peer: "fp".into(),
                state: TransferState::Incoming,
                total: 10,
                received: 0,
                files: 1,
                names: vec!["a.txt".into()],
                detail: None,
            }],
        );
        assert!(ui.receiver().enabled);
        assert_eq!(ui.transfers().len(), 1);

        ui.reset_live_state();
        assert!(!ui.receiver().enabled);
        assert!(ui.transfers().is_empty());
        assert_eq!(ui.staged_paths(), &[abs]);
    }
}
