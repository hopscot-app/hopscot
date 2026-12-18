//! Per-peer file transfer controls and status view for Hopscot.

use std::{
    collections::BTreeMap,
    env,
    net::SocketAddr,
    path::{Path, PathBuf},
};

mod view;
pub(crate) use view::{Picker, SHARE_ICON, native_picker};

use lan_mouse_ipc::{TransferCommand, TransferReceiverState, TransferState, TransferStatus};

pub struct FileTransferTarget<'a> {
    pub peer_addr: Option<SocketAddr>,
    pub verified: Option<&'a str>,
    pub authorized: &'a [(String, String)],
    pub listen_port: u16,
    pub connected: bool,
    pub capable: bool,
}

impl FileTransferTarget<'_> {
    pub fn address_for(device: &crate::Device) -> Option<SocketAddr> {
        recipient_address(&device.config, &device.state)
    }
}

pub(crate) fn recipient_address(
    config: &lan_mouse_ipc::ClientConfig,
    state: &lan_mouse_ipc::ClientState,
) -> Option<SocketAddr> {
    let ip = state
        .active_addr
        .map(|address| address.ip())
        .or_else(|| config.fix_ips.first().copied())
        .or_else(|| state.ips.iter().next().copied())?;
    Some(SocketAddr::new(ip, config.port))
}

pub struct FileTransferUi {
    receiver: TransferReceiverState,
    transfers: Vec<TransferStatus>,
    receive_dir_input: String,
    staged_paths: Vec<PathBuf>,
    receiving_tab: bool,
    filter: view::Filter,
    pending: Option<TransferCommand>,
    picker: Option<std::sync::mpsc::Receiver<(view::Picker, Result<Vec<PathBuf>, String>)>>,
    staged_details: BTreeMap<PathBuf, (bool, u64)>,
    folder_sizes: BTreeMap<PathBuf, Option<(u64, usize)>>,
    folder_scan: Option<std::sync::mpsc::Receiver<Vec<(PathBuf, Option<(u64, usize)>)>>>,
    dropped_scan: Option<std::sync::mpsc::Receiver<Vec<(PathBuf, Result<(bool, u64), String>)>>>,
    error: Option<String>,
    send_error: Option<String>,
}

impl Default for FileTransferUi {
    fn default() -> Self {
        Self {
            receiver: TransferReceiverState::default(),
            transfers: Vec::new(),
            receive_dir_input: default_downloads_dir(),
            staged_paths: Vec::new(),
            receiving_tab: false,
            filter: view::Filter::All,
            pending: None,
            picker: None,
            staged_details: BTreeMap::new(),
            folder_sizes: BTreeMap::new(),
            folder_scan: None,
            dropped_scan: None,
            error: None,
            send_error: None,
        }
    }
}

impl FileTransferUi {
    pub fn reset_live_state(&mut self) {
        self.receiver = TransferReceiverState::default();
        self.transfers.clear();
        self.pending = None;
        self.error = None;
        self.send_error = None;
    }

    #[cfg(test)]
    pub fn receiver(&self) -> &TransferReceiverState {
        &self.receiver
    }

    #[cfg(test)]
    pub fn transfers(&self) -> &[TransferStatus] {
        &self.transfers
    }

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
        if let Some(detail) = transfers.iter().find_map(|row| {
            (row.state == TransferState::Failed
                && row.local.as_ref().is_some_and(|local| !local.incoming)
                && !self.transfers.contains(row))
            .then_some(row.detail.as_ref())
            .flatten()
        }) {
            self.send_error = Some(detail.clone());
        }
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
        let pending = self.pending.take();
        match result {
            Ok(transfers) => {
                if let Some(TransferCommand::Send { paths, .. }) = pending {
                    // The send reply can arrive after a newer TransferUpdated event.
                    self.staged_paths.retain(|path| !paths.contains(path));
                    for path in paths {
                        self.staged_details.remove(&path);
                        self.folder_sizes.remove(&path);
                    }
                } else {
                    self.transfers = transfers;
                }
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }

    pub fn command_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn begin_command(&mut self, command: &TransferCommand) -> bool {
        if self.pending.is_some() {
            return false;
        }
        self.error = None;
        if matches!(command, TransferCommand::Send { .. }) {
            self.send_error = None;
        }
        self.pending = Some(command.clone());
        true
    }

    pub fn is_receiving_tab(&self) -> bool {
        self.receiving_tab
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

    #[cfg(test)]
    pub fn add_staged_path_str(&mut self, raw: &str) -> Result<(), String> {
        let result = expand_and_validate_path(raw).and_then(|path| self.stage_path(path));
        self.error = result.as_ref().err().cloned();
        result
    }

    fn stage_path(&mut self, path: PathBuf) -> Result<(), String> {
        let details = inspect_dropped_path(&path)?;
        if !self.staged_paths.contains(&path) {
            self.staged_details.insert(path.clone(), details);
            self.staged_paths.push(path);
        }
        Ok(())
    }

    pub fn begin_dropped_files(
        &mut self,
        dropped: &[egui::DroppedFileHandle],
        ctx: &egui::Context,
    ) {
        let paths: Vec<_> = dropped
            .iter()
            .map(|file| file.path().to_path_buf())
            .collect();
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.dropped_scan = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let results = paths
                .into_iter()
                .map(|path| {
                    let result = inspect_dropped_path(&path);
                    (path, result)
                })
                .collect();
            let _ = tx.send(results);
            ctx.request_repaint();
        });
    }

    #[cfg(test)]
    pub fn add_dropped_files(&mut self, dropped: &[egui::DroppedFileHandle]) -> usize {
        self.add_dropped_paths(dropped.iter().map(|file| file.path().to_path_buf()))
    }

    pub fn finish_dropped_files(&mut self) {
        let Some(scan) = &self.dropped_scan else {
            return;
        };
        let Ok(results) = scan.try_recv() else {
            return;
        };
        self.dropped_scan = None;
        for (path, result) in results {
            match result {
                Ok(details) if !self.staged_paths.contains(&path) => {
                    self.staged_details.insert(path.clone(), details);
                    self.staged_paths.push(path);
                    self.error = None;
                }
                Ok(_) => {}
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub fn add_dropped_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let starting_count = self.staged_paths.len();
        let mut error = None;
        for path in paths {
            if let Err(failure) = self.stage_path(path) {
                error = Some(failure);
            }
        }
        self.error = error;
        self.staged_paths.len() - starting_count
    }

    pub fn validate_receive_dir(&mut self) -> Result<PathBuf, String> {
        match expand_and_validate_path(&self.receive_dir_input).and_then(|path| {
            if path.is_dir() {
                Ok(path)
            } else {
                Err("Choose an existing destination folder.".into())
            }
        }) {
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
}

fn inspect_dropped_path(path: &Path) -> Result<(bool, u64), String> {
    if !path.is_absolute() {
        return Err("Choose an absolute local path.".into());
    }
    let metadata = path
        .symlink_metadata()
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(format!(
            "Choose a regular file or folder: {}",
            path.display()
        ));
    }
    Ok((
        metadata.is_dir(),
        if metadata.is_file() {
            metadata.len()
        } else {
            0
        },
    ))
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
        TransferState::Waiting => "Awaiting acceptance",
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

pub(crate) fn default_downloads_dir() -> String {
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
        let directory = tempfile::tempdir().unwrap();
        let p1 = directory.path().join("report, final.pdf");
        let p2 = directory.path().join("folder, with, commas");
        std::fs::write(&p1, b"test").unwrap();
        std::fs::create_dir(&p2).unwrap();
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
            local: None,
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
    fn keeps_queued_paths_until_send_is_acknowledged() {
        let mut ui = FileTransferUi::default();
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged");
        let added_later = dir.path().join("added-later");
        std::fs::write(&staged, b"queued").unwrap();
        std::fs::write(&added_later, b"new").unwrap();
        ui.stage_path(staged.clone()).unwrap();
        let send = TransferCommand::Send {
            fingerprint: "test".into(),
            address: "127.0.0.1:4242".parse().unwrap(),
            paths: vec![staged.clone()],
        };
        assert!(ui.begin_command(&send));
        assert!(!ui.begin_command(&send));
        ui.handle_command_result(Err("busy".into()));
        assert_eq!(ui.staged_paths(), &[staged]);
        assert!(ui.begin_command(&send));
        ui.stage_path(added_later.clone()).unwrap();
        ui.handle_command_result(Ok(Vec::new()));
        assert_eq!(ui.staged_paths(), &[added_later]);
    }

    #[test]
    fn sends_to_a_code_paired_recipient_without_input_liveness() {
        let address: SocketAddr = "192.0.2.10:4242".parse().unwrap();
        let device = crate::Device {
            config: lan_mouse_ipc::ClientConfig {
                fix_ips: vec![address.ip()],
                port: address.port(),
                ..Default::default()
            },
            state: lan_mouse_ipc::ClientState {
                alive: false,
                ..Default::default()
            },
        };
        let mut target = FileTransferTarget {
            peer_addr: FileTransferTarget::address_for(&device),
            verified: Some("code-paired-fingerprint"),
            authorized: &[],
            listen_port: 4242,
            connected: true,
            capable: true,
        };
        let mut ui = FileTransferUi::default();
        let file = tempfile::NamedTempFile::new().unwrap();
        ui.stage_path(file.path().to_owned()).unwrap();
        assert_eq!(
            ui.send_recipient(&target),
            Some((address, "code-paired-fingerprint"))
        );
        target.verified = None;
        assert_eq!(ui.send_recipient(&target), None);
    }

    #[test]
    fn reports_connection_failure_even_if_the_send_reply_arrives_late() {
        let mut ui = FileTransferUi::default();
        let command = TransferCommand::Send {
            fingerprint: "peer".into(),
            address: "192.0.2.10:4242".parse().unwrap(),
            paths: Vec::new(),
        };
        let waiting = TransferStatus {
            id: "send".into(),
            peer: "peer".into(),
            state: TransferState::Waiting,
            total: 0,
            received: 0,
            files: 0,
            names: Vec::new(),
            detail: None,
            local: Some(lan_mouse_ipc::LocalTransferInfo {
                incoming: false,
                peer_ip: None,
                local_path: None,
                completed_at: None,
            }),
        };
        let failed = TransferStatus {
            state: TransferState::Failed,
            detail: Some("could not connect to transfer port".into()),
            ..waiting.clone()
        };
        assert!(ui.begin_command(&command));
        ui.apply_update(TransferReceiverState::default(), vec![failed.clone()]);
        ui.handle_command_result(Ok(vec![waiting]));
        assert_eq!(ui.send_error.as_deref(), failed.detail.as_deref());
        assert_eq!(ui.transfers(), &[failed]);
        assert!(ui.begin_command(&command));
        assert_eq!(ui.send_error, None);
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
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let abs = root.join("photo, 1.png");
        std::fs::write(&abs, b"test").unwrap();
        let rel = PathBuf::from("relative.png");
        let dropped: Vec<egui::DroppedFileHandle> = vec![
            std::sync::Arc::new(TestDroppedFile(abs.clone())),
            std::sync::Arc::new(TestDroppedFile(rel)),
            std::sync::Arc::new(TestDroppedFile(PathBuf::new())),
        ];
        assert_eq!(ui.add_dropped_files(&dropped), 1);
        assert_eq!(ui.staged_paths(), std::slice::from_ref(&abs));
        assert!(ui.error().is_some());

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
                local: None,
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
