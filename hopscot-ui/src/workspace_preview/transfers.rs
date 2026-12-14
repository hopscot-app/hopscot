//! A transfer workbench backed by sample state. Pickers select local paths only.
use std::{
    env,
    path::PathBuf,
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

use egui::{Align, Layout, RichText, Ui};
use hopscot_ui::theme::{self, Palette};
use lan_mouse_ipc::{TransferCommand, TransferState, TransferStatus};

use super::Device;
use crate::file_transfer::{expand_and_validate_path, render_transfer_row};

#[derive(Clone, Copy)]
enum Picker {
    Files,
    Folder,
    Destination,
}

pub(super) struct Transfers {
    open: bool,
    receiver: bool,
    directory: String,
    recipient: usize,
    path: String,
    staged: Vec<PathBuf>,
    jobs: Vec<TransferStatus>,
    picker: Option<mpsc::Receiver<Result<(Picker, Vec<PathBuf>), String>>>,
    error: Option<String>,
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
            open: false,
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
                    vec!["presentation.pdf".into()],
                    12_500_000,
                ),
                job(
                    "preview-2",
                    3,
                    TransferState::Completed,
                    vec!["project-notes.md".into()],
                    35_000,
                ),
            ],
        }
    }
}

impl Transfers {
    pub(super) fn open_for(&mut self, recipient: usize) {
        if recipient != 0 {
            self.recipient = recipient;
        }
        self.open = true;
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
            self.open = true;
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

    pub(super) fn show(&mut self, ctx: &egui::Context, devices: &[Device], p: Palette) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        let width = (ctx.content_rect().width() - 72.0).clamp(650.0, 930.0);
        egui::Window::new("File transfers · preview")
            .open(&mut open)
            .default_width(width)
            .default_height(645.0)
            .min_width(600.0)
            .collapsible(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(width / 2.0, 320.0))
            .show(ctx, |ui| {
                ui.columns(2, |columns| {
                    egui::ScrollArea::vertical()
                        .id_salt("transfer-compose")
                        .max_height(625.0)
                        .show(&mut columns[0], |ui| self.compose(ui, devices, p));
                    egui::ScrollArea::vertical()
                        .id_salt("transfer-activity")
                        .max_height(625.0)
                        .show(&mut columns[1], |ui| self.activity(ui, devices, p));
                });
            });
        self.open = open;
    }

    fn compose(&mut self, ui: &mut Ui, devices: &[Device], p: Palette) {
        ui.label(RichText::new("Send files and folders").font(theme::bold(18.0)));
        let peer = devices.iter().find(|peer| peer.number == self.recipient);
        egui::ComboBox::from_id_salt("recipient")
            .width(220.0)
            .selected_text(peer.map_or("Choose a recipient", Device::name))
            .show_ui(ui, |ui| {
                for peer in devices {
                    ui.selectable_value(
                        &mut self.recipient,
                        peer.number,
                        format!("{} · {}", peer.name(), peer.status(false)),
                    );
                }
            });
        if let Some(peer) = devices.iter().find(|p| p.number == self.recipient) {
            ui.label(
                RichText::new(peer.endpoint())
                    .font(theme::regular(13.0))
                    .color(p.text_dim()),
            );
        }
        ui.add_space(7.0);
        ui.horizontal_wrapped(|ui| {
            let available = self.picker.is_none();
            if ui
                .add_enabled(available, egui::Button::new("Choose files…"))
                .clicked()
            {
                self.pick(ui.ctx(), Picker::Files);
            }
            if ui
                .add_enabled(available, egui::Button::new("Choose folder…"))
                .clicked()
            {
                self.pick(ui.ctx(), Picker::Folder);
            }
        });
        ui.label("Drop files or folders anywhere in this preview.");
        egui::CollapsingHeader::new("Add a path manually").show(ui, |ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.path)
                    .hint_text("/path/to/item or ~/folder")
                    .desired_width(ui.available_width()),
            );
            if ui.button("Add path").clicked()
                || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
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
        ui.add_space(6.0);
        if self.staged.is_empty() {
            ui.label("No files or folders selected.");
        }
        let mut remove = None;
        for (i, path) in self.staged.iter().enumerate() {
            ui.horizontal(|ui| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(path.display().to_string());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            self.staged.remove(i);
        }
        ui.horizontal_wrapped(|ui| {
            let can_send = devices
                .iter()
                .any(|peer| peer.number == self.recipient && peer.online)
                && !self.staged.is_empty();
            if ui
                .add_enabled(can_send, egui::Button::new("Send in preview"))
                .clicked()
            {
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
                    5_000_000,
                ));
                self.error = None;
            }
            if !self.staged.is_empty() && ui.button("Clear selection").clicked() {
                self.staged.clear();
            }
        });
        ui.add_space(14.0);
        ui.separator();
        ui.label(RichText::new("Receiving").font(theme::bold(17.0)));
        ui.label("Destination folder");
        ui.add_enabled_ui(!self.receiver, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.directory).desired_width(ui.available_width()),
            );
            if ui
                .add_enabled(
                    self.picker.is_none(),
                    egui::Button::new("Choose destination…"),
                )
                .clicked()
            {
                self.pick(ui.ctx(), Picker::Destination);
            }
        });
        if self.receiver {
            ui.label("Receiving on TCP 4242. Disable to change the folder.");
            if ui.button("Disable receiving").clicked() {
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
        } else if ui.button("Enable receiving").clicked() {
            match expand_and_validate_path(&self.directory) {
                Ok(path) if path.is_dir() => {
                    self.receiver = true;
                    self.error = None;
                }
                _ => self.error = Some("Choose an existing directory.".into()),
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(p.text(), error);
        }
    }

    fn activity(&mut self, ui: &mut Ui, devices: &[Device], p: Palette) {
        let mut names: Vec<_> = devices
            .iter()
            .map(|p| (p.number.to_string(), p.name().to_owned()))
            .collect();
        names.push(("2".into(), "ThinkPad".into()));
        names.push(("3".into(), "Studio PC".into()));
        for (title, group) in [
            ("Incoming offers", 0),
            ("Active transfers", 1),
            ("Recent transfers", 2),
        ] {
            ui.label(RichText::new(title).font(theme::bold(17.0)));
            let mut any = false;
            for transfer in self
                .jobs
                .iter_mut()
                .rev()
                .filter(|t| transfer_group(t.state) == group)
            {
                any = true;
                match render_transfer_row(ui, transfer, &names, group != 0 || self.receiver, p) {
                    Some(TransferCommand::Accept { .. }) => {
                        transfer.state = TransferState::Transferring;
                        transfer.detail = Some("Incoming · simulated".into());
                    }
                    Some(TransferCommand::Decline { .. }) => {
                        transfer.state = TransferState::Declined
                    }
                    Some(TransferCommand::Cancel { .. }) => {
                        transfer.state = TransferState::Cancelled
                    }
                    _ => {}
                }
                if transfer.state == TransferState::Waiting
                    && ui.small_button("Simulate recipient accepting").clicked()
                {
                    transfer.state = TransferState::Transferring;
                    transfer.detail = Some("Outgoing · simulated".into());
                }
                ui.add_space(4.0);
            }
            if !any {
                ui.label("None");
            }
            ui.add_space(11.0);
        }
    }

    fn stage(&mut self, paths: Vec<PathBuf>) {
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

fn transfer_group(state: TransferState) -> u8 {
    match state {
        TransferState::Incoming => 0,
        TransferState::Waiting | TransferState::Accepted | TransferState::Transferring => 1,
        _ => 2,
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
    }
}
