//! Native system tray module (`tray-icon` with `ksni` on Linux, Win32 on Windows).
//!
//! Provides a small interface (`TrayHandle`, `TraySnapshot`, `TrayEvent`) behind a
//! single seam so `hopscot-ui` stays decoupled from platform tray/menu details,
//! plus a headless `--tray` IPC runner for Performance close mode.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    net::SocketAddr,
    path::PathBuf,
    process,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};

use crate::file_transfer::{Picker, default_downloads_dir, native_picker, recipient_address};
use futures::StreamExt;
use hopscot_ui::brand;
use lan_mouse_ipc::{
    ClientConfig, ClientHandle, ClientState, FrontendCapabilities, FrontendEvent, FrontendRequest,
    TransferCommand, TransferState, TransferStatus,
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};

/// Actions triggered from the native system tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    TogglePause,
    SendTo(ClientHandle, Picker),
    OpenHopscot,
    Quit,
}

/// Window close behavior selectable in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseMode {
    /// Hide the GUI window to tray (instant reopen; ~60-115 MiB combined RAM).
    NormalHideToTray,
    /// Exit the GUI process on close and hand the tray to `hopscot-ui --tray`.
    PerformanceExitGui,
}

impl CloseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NormalHideToTray => "normal",
            Self::PerformanceExitGui => "performance",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "performance" => Self::PerformanceExitGui,
            _ => Self::NormalHideToTray,
        }
    }

    pub fn load() -> Self {
        Self::parse(&load_ui_pref("close_mode").unwrap_or_default())
    }

    pub fn save(self) {
        let _ = save_ui_pref("close_mode", &format!("\"{}\"", self.as_str()));
    }
}

pub(crate) fn load_ui_pref(key: &str) -> Option<String> {
    let contents = fs::read_to_string(ui_prefs_dir()?.join("ui.toml")).ok()?;
    contents.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
    })
}

pub(crate) fn save_ui_pref(key: &str, value: &str) -> std::io::Result<()> {
    use std::io::Write;

    let Some(dir) = ui_prefs_dir() else {
        return Ok(());
    };
    let path = dir.join("ui.toml");
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(&dir)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    for line in contents.lines() {
        if !line
            .split_once('=')
            .is_some_and(|(name, _)| name.trim() == key)
        {
            writeln!(file, "{line}")?;
        }
    }
    writeln!(file, "{key} = {value}")?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn ui_prefs_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|dir| dir.join("hopscot"))
}

/// Compact state mirrored into the native tray menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraySnapshot {
    pub connected: bool,
    pub paused: bool,
    pub active_peers: usize,
    pub file_transfer_capable: bool,
}

impl TraySnapshot {
    pub fn status_label(self) -> &'static str {
        if !self.connected {
            "Service offline"
        } else if self.paused {
            "Sharing paused"
        } else if self.active_peers > 0 {
            "Sharing active"
        } else {
            "Ready (no active peers)"
        }
    }

    pub fn pause_label(self) -> &'static str {
        if self.paused {
            "Resume sharing"
        } else {
            "Pause sharing"
        }
    }

    pub fn send_file_enabled(self) -> bool {
        self.connected && self.file_transfer_capable
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TrayRecipient {
    handle: ClientHandle,
    name: String,
    address: SocketAddr,
    fingerprint: Option<String>,
}

impl TrayRecipient {
    pub fn new(handle: ClientHandle, config: &ClientConfig, state: &ClientState) -> Option<Self> {
        let address = recipient_address(config, state)
            .filter(|address| address.is_ipv4() && address.port() != 0)?;
        let name = device_name(config).map_or_else(|| address.ip().to_string(), str::to_owned);
        Some(Self {
            handle,
            name,
            address,
            fingerprint: config.paired_fingerprint.clone(),
        })
    }
}

pub(crate) fn device_name(config: &ClientConfig) -> Option<&str> {
    config
        .device_info
        .as_ref()
        .map(|info| info.hostname.as_str())
        .filter(|name| !name.is_empty())
        .or(config.hostname.as_deref())
}

#[cfg(windows)]
const TRAY_GUID: u128 = 0x45ca1bde_e3df_4317_91ca_78fe82ef19ac;
const IPC_TIMEOUT: Duration = Duration::from_secs(4);

/// Owns the native tray icon, context menu items, and event channel.
pub struct TrayHandle {
    _tray: TrayIcon,
    status_item: MenuItem,
    pause_item: MenuItem,
    send_menu: Submenu,
    recipients: Vec<TrayRecipient>,
    recipient_items: Vec<Submenu>,
    picker: Option<Receiver<Result<bool, String>>>,
    transfer_states: Option<BTreeMap<String, TransferState>>,
    events: Receiver<TrayEvent>,
    last: Option<TraySnapshot>,
    repaint_ctx: Option<egui::Context>,
}

impl TrayHandle {
    /// Creates the native tray icon and registers click/menu handlers.
    /// When `repaint_ctx` is provided, tray events immediately wake a hidden `eframe` window.
    pub fn new(repaint_ctx: Option<egui::Context>) -> Result<Self, String> {
        let logo = brand::icon();
        let icon = Icon::from_rgba(logo.rgba.clone(), logo.width, logo.height)
            .map_err(|e| format!("tray icon image: {e}"))?;

        let status_item = MenuItem::new("Connecting to Hopscot…", false, None);
        let pause_item = MenuItem::new("Pause sharing", false, None);
        let send_menu = Submenu::new("Send to", false);
        let open_item = MenuItem::new("Open Hopscot", true, None);
        let quit_item = MenuItem::new("Quit", true, None);

        let menu = Menu::new();
        menu.append_items(&[
            &status_item,
            &PredefinedMenuItem::separator(),
            &pause_item,
            &send_menu,
            &open_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ])
        .map_err(|e| format!("tray menu: {e}"))?;

        let pause_id = pause_item.id().clone();
        let open_id = open_item.id().clone();
        let quit_id = quit_item.id().clone();

        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(Mutex::new(tx));
        let tx_menu = Arc::clone(&tx);
        let ctx_menu = repaint_ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if let Some(mapped) = map_menu_id(ev.id(), &pause_id, &open_id, &quit_id) {
                if let Ok(guard) = tx_menu.lock() {
                    let _ = guard.send(mapped);
                }
                if let Some(ctx) = &ctx_menu {
                    ctx.request_repaint();
                }
            }
        })));

        let ctx_icon = repaint_ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            let open = matches!(
                ev,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if open {
                if let Ok(guard) = tx.lock() {
                    let _ = guard.send(TrayEvent::OpenHopscot);
                }
                if let Some(ctx) = &ctx_icon {
                    ctx.request_repaint();
                }
            }
        }));

        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Hopscot")
            .with_icon(icon);
        #[cfg(windows)]
        let builder = builder.with_guid(TRAY_GUID);
        let tray = builder
            .build()
            .map_err(|e| format!("tray icon build: {e}"))?;

        Ok(Self {
            _tray: tray,
            status_item,
            pause_item,
            send_menu,
            recipients: Vec::new(),
            recipient_items: Vec::new(),
            picker: None,
            transfer_states: None,
            events: rx,
            last: None,
            repaint_ctx,
        })
    }

    /// Updates menu labels/enabled state only when `snapshot` changes.
    pub fn sync(&mut self, snapshot: TraySnapshot, recipients: Vec<TrayRecipient>) {
        if self.last != Some(snapshot) {
            self.status_item.set_text(snapshot.status_label());
            self.pause_item.set_text(snapshot.pause_label());
            self.pause_item.set_enabled(snapshot.connected);
            self.last = Some(snapshot);
        }
        if self.recipients != recipients {
            for item in self.recipient_items.drain(..) {
                let _ = self.send_menu.remove(&item);
            }
            for recipient in &recipients {
                let label = format!("{} · {}", recipient.name, recipient.address.ip());
                let device = Submenu::new(label, true);
                let files = MenuItem::with_id(
                    format!("files:{}", recipient.handle),
                    "Send files…",
                    true,
                    None,
                );
                let folder = MenuItem::with_id(
                    format!("folder:{}", recipient.handle),
                    "Send folder…",
                    true,
                    None,
                );
                if device.append_items(&[&files, &folder]).is_ok()
                    && self.send_menu.append(&device).is_ok()
                {
                    self.recipient_items.push(device);
                }
            }
            self.recipients = recipients;
        }
        self.send_menu.set_enabled(
            snapshot.send_file_enabled()
                && !self.recipient_items.is_empty()
                && self.picker.is_none(),
        );
    }

    pub fn send_to(&mut self, handle: ClientHandle, kind: Picker) {
        if self.picker.is_some() {
            return;
        }
        let Some(recipient) = self
            .recipients
            .iter()
            .find(|peer| peer.handle == handle)
            .cloned()
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.send_menu.set_enabled(false);
        self.picker = Some(rx);
        let ctx = self.repaint_ctx.clone();
        thread::spawn(move || {
            let result = send_from_tray(recipient, kind);
            let _ = tx.send(result);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    pub fn picker_feedback(&mut self) -> Option<(&'static str, String)> {
        let result = self.picker.as_ref()?.try_recv();
        let result = match result {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("The file picker stopped.".into()),
        };
        self.picker = None;
        match result {
            Ok(true) => Some((
                "File send started",
                "Waiting for the recipient to accept.".into(),
            )),
            Ok(false) => None,
            Err(error) => Some(("Could not send files", error)),
        }
    }

    pub fn transfer_notices(
        &mut self,
        transfers: &[TransferStatus],
    ) -> Vec<(&'static str, String)> {
        let previous = self.transfer_states.replace(
            transfers
                .iter()
                .map(|row| (row.id.clone(), row.state))
                .collect(),
        );
        transfers
            .iter()
            .filter_map(|row| {
                if previous.as_ref().and_then(|states| states.get(&row.id)) == Some(&row.state) {
                    return None;
                }
                let title = match row.state {
                    TransferState::Incoming => "Incoming file offer",
                    _ if previous.is_none() => return None,
                    TransferState::Completed
                        if row.local.as_ref().is_some_and(|info| info.incoming) =>
                    {
                        "Files received"
                    }
                    TransferState::Completed => "Files sent",
                    TransferState::Failed => "File transfer failed",
                    TransferState::Declined
                        if row.local.as_ref().is_some_and(|info| !info.incoming) =>
                    {
                        "File offer declined"
                    }
                    _ => return None,
                };
                let detail = row
                    .detail
                    .clone()
                    .unwrap_or_else(|| crate::file_transfer::transfer_summary(row));
                Some((title, detail))
            })
            .collect()
    }

    pub fn reset_transfers(&mut self) {
        self.transfer_states = None;
    }

    pub fn notify(&self, title: &str, detail: &str) {
        #[cfg(target_os = "linux")]
        {
            let detail = detail
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            if let Ok(mut child) = process::Command::new("notify-send")
                .args([
                    "--app-name=Hopscot",
                    "--icon=io.github.revanthlol.Hopscot",
                    "--",
                    title,
                    &detail,
                ])
                .spawn()
            {
                thread::spawn(move || {
                    let _ = child.wait();
                });
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::Shell::{
                NIF_GUID, NIF_INFO, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
            };
            let mut notification = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self._tray.window_handle(),
                uFlags: NIF_GUID | NIF_INFO,
                dwInfoFlags: NIIF_INFO,
                guidItem: windows_sys::core::GUID::from_u128(TRAY_GUID),
                ..Default::default()
            };
            for (dest, source) in notification.szInfoTitle[..63]
                .iter_mut()
                .zip(title.encode_utf16())
            {
                *dest = source;
            }
            for (dest, source) in notification.szInfo[..255]
                .iter_mut()
                .zip(detail.encode_utf16())
            {
                *dest = source;
            }
            // The tray handle owns this window and the GUID identifies its registered icon.
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &notification) };
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = (title, detail);
    }

    /// Non-blocking poll for tray menu or click actions.
    pub fn poll(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }

    /// Blocking wait for the headless `--tray` loop.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<TrayEvent> {
        self.events.recv_timeout(timeout).ok()
    }
}

fn map_menu_id(
    id: &MenuId,
    pause_id: &MenuId,
    open_id: &MenuId,
    quit_id: &MenuId,
) -> Option<TrayEvent> {
    if id == pause_id {
        Some(TrayEvent::TogglePause)
    } else if id == open_id {
        Some(TrayEvent::OpenHopscot)
    } else if id == quit_id {
        Some(TrayEvent::Quit)
    } else {
        let (kind, handle) = id.as_ref().split_once(':')?;
        let kind = match kind {
            "files" => Picker::Files,
            "folder" => Picker::Folder,
            _ => return None,
        };
        Some(TrayEvent::SendTo(handle.parse().ok()?, kind))
    }
}

fn send_from_tray(recipient: TrayRecipient, kind: Picker) -> Result<bool, String> {
    let paths = native_picker(kind, &PathBuf::from(default_downloads_dir()))?;
    if paths.is_empty() {
        return Ok(false);
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(async {
            tokio::time::timeout(IPC_TIMEOUT, submit_tray_send(recipient, paths))
                .await
                .map_err(|_| "The Hopscot service did not respond.".to_owned())?
        })?;
    Ok(true)
}

async fn submit_tray_send(recipient: TrayRecipient, paths: Vec<PathBuf>) -> Result<(), String> {
    let (mut events, mut requests) = lan_mouse_ipc::connect_async(Some(IPC_TIMEOUT))
        .await
        .map_err(|error| error.to_string())?;
    // A code-paired fingerprint survives address and handle changes while the
    // native picker is open. The daemon resolves the current verified routes.
    let fingerprint = if let Some(fingerprint) = recipient.fingerprint {
        fingerprint
    } else {
        // Older configurations may lack an explicit identity. Keep their
        // address check until the pairing is migrated.
        requests
            .request(FrontendRequest::Enumerate())
            .await
            .map_err(|error| error.to_string())?;
        requests
            .request(FrontendRequest::GetClipboardTrust(recipient.handle))
            .await
            .map_err(|error| error.to_string())?;
        let mut current_address_matches = false;
        loop {
            let event = events
                .next()
                .await
                .ok_or("The Hopscot service disconnected.")?
                .map_err(|error| error.to_string())?;
            match event {
                FrontendEvent::Enumerate(devices) => {
                    current_address_matches = devices.iter().any(|(handle, config, state)| {
                        *handle == recipient.handle
                            && recipient_address(config, state) == Some(recipient.address)
                    });
                }
                FrontendEvent::ClipboardTrust(trust) if trust.handle == recipient.handle => {
                    break trust
                        .verified
                        .filter(|_| current_address_matches)
                        .ok_or("This recipient needs to be code-paired before sending files.")?;
                }
                _ => {}
            }
        }
    };
    requests
        .request(FrontendRequest::FileTransfer(TransferCommand::Send {
            fingerprint,
            address: recipient.address,
            paths,
        }))
        .await
        .map_err(|error| error.to_string())?;
    while let Some(event) = events.next().await {
        if let FrontendEvent::FileTransfer(result) = event.map_err(|error| error.to_string())? {
            return result.map(|_| ());
        }
    }
    Err("The Hopscot service disconnected.".into())
}

/// Runs the lightweight headless tray host (`hopscot-ui --tray`) for Performance mode.
/// Holds zero `eframe`/OpenGL state and spawns `hopscot-ui` when the user opens the GUI.
pub fn run_headless_tray() {
    let mut tray = match TrayHandle::new(None) {
        Ok(tray) => tray,
        Err(err) => {
            eprintln!("hopscot-ui --tray failed: {err}");
            return;
        }
    };

    let (req_tx, req_rx) = mpsc::channel::<FrontendRequest>();
    let (ev_tx, ev_rx) = mpsc::channel::<HeadlessMsg>();

    thread::spawn(move || headless_ipc_worker(req_rx, ev_tx));

    let mut connected = false;
    let mut capabilities = FrontendCapabilities::default();
    let mut devices: BTreeMap<ClientHandle, (ClientConfig, ClientState)> = BTreeMap::new();
    let mut paused_outgoing: BTreeSet<ClientHandle> = BTreeSet::new();

    loop {
        #[cfg(windows)]
        pump_tray_messages();
        while let Ok(msg) = ev_rx.try_recv() {
            match msg {
                HeadlessMsg::Connected => {
                    connected = true;
                    let _ = req_tx.send(FrontendRequest::GetCapabilities);
                    let _ = req_tx.send(FrontendRequest::Sync);
                }
                HeadlessMsg::Disconnected => {
                    connected = false;
                    tray.reset_transfers();
                    devices.clear();
                    paused_outgoing.clear();
                }
                HeadlessMsg::Event(FrontendEvent::Capabilities(caps)) => {
                    capabilities = caps;
                }
                HeadlessMsg::Event(FrontendEvent::Enumerate(clients)) => {
                    devices = clients
                        .into_iter()
                        .map(|(h, cfg, st)| (h, (cfg, st)))
                        .collect();
                    paused_outgoing.retain(|h| devices.contains_key(h));
                }
                HeadlessMsg::Event(FrontendEvent::Created(h, cfg, st)) => {
                    devices.insert(h, (cfg, st));
                }
                HeadlessMsg::Event(FrontendEvent::Deleted(h)) => {
                    devices.remove(&h);
                    paused_outgoing.remove(&h);
                }
                HeadlessMsg::Event(FrontendEvent::State(h, cfg, st)) => {
                    let active = st.active;
                    devices.insert(h, (cfg, st));
                    if active {
                        paused_outgoing.remove(&h);
                    }
                }
                HeadlessMsg::Event(FrontendEvent::TransferUpdated { transfers, .. }) => {
                    for (title, detail) in tray.transfer_notices(&transfers) {
                        tray.notify(title, &detail);
                    }
                }
                HeadlessMsg::Event(_) => {}
            }
        }

        let active_peers = devices.values().filter(|(_, s)| s.active).count();
        if let Some((title, detail)) = tray.picker_feedback() {
            tray.notify(title, &detail);
        }
        let recipients = devices
            .iter()
            .filter_map(|(handle, (config, state))| TrayRecipient::new(*handle, config, state))
            .collect();
        tray.sync(
            TraySnapshot {
                connected,
                paused: !paused_outgoing.is_empty(),
                active_peers,
                file_transfer_capable: capabilities.file_transfer,
            },
            recipients,
        );

        if let Some(action) = tray.recv_timeout(Duration::from_millis(120)) {
            match action {
                TrayEvent::TogglePause => {
                    if connected {
                        if !paused_outgoing.is_empty() {
                            let targets: Vec<_> = paused_outgoing
                                .iter()
                                .copied()
                                .filter(|h| devices.contains_key(h))
                                .collect();
                            for h in targets {
                                let _ = req_tx.send(FrontendRequest::Activate(h, true));
                                paused_outgoing.remove(&h);
                            }
                        } else {
                            let active: Vec<_> = devices
                                .iter()
                                .filter_map(|(&h, (_, s))| s.active.then_some(h))
                                .collect();
                            paused_outgoing.extend(active.iter().copied());
                            for h in active {
                                let _ = req_tx.send(FrontendRequest::Activate(h, false));
                            }
                        }
                    }
                }
                TrayEvent::SendTo(handle, kind) => tray.send_to(handle, kind),
                TrayEvent::OpenHopscot => {
                    if spawn_gui_window(None) {
                        break;
                    }
                }
                TrayEvent::Quit => break,
            }
        }
    }
}

#[cfg(windows)]
fn pump_tray_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    let mut message = MSG::default();
    // The native tray window is owned by the thread running this loop.
    unsafe {
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn spawn_gui_window(page: Option<&str>) -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    let mut cmd = process::Command::new(exe);
    if let Some(page) = page {
        cmd.arg("--page").arg(page);
    }
    cmd.spawn().is_ok()
}

pub fn spawn_headless_tray() -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    process::Command::new(exe).arg("--tray").spawn().is_ok()
}

enum HeadlessMsg {
    Connected,
    Disconnected,
    Event(FrontendEvent),
}

fn headless_ipc_worker(req_rx: Receiver<FrontendRequest>, ev_tx: mpsc::Sender<HeadlessMsg>) {
    loop {
        let Ok((mut reader, mut writer)) = lan_mouse_ipc::try_connect() else {
            let _ = ev_tx.send(HeadlessMsg::Disconnected);
            thread::sleep(Duration::from_millis(600));
            continue;
        };
        let _ = ev_tx.send(HeadlessMsg::Connected);
        let alive = Arc::new(AtomicBool::new(true));
        let reader_alive = Arc::clone(&alive);
        let reader_tx = ev_tx.clone();
        let reader_thread = thread::spawn(move || {
            while let Some(event) = reader.next_event() {
                match event {
                    Ok(ev) => {
                        if reader_tx.send(HeadlessMsg::Event(ev)).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            reader_alive.store(false, Ordering::Release);
        });
        while alive.load(Ordering::Acquire) {
            match req_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(req) => {
                    if writer.request(req).is_err() {
                        alive.store(false, Ordering::Release);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        drop(writer);
        let _ = reader_thread.join();
        let _ = ev_tx.send(HeadlessMsg::Disconnected);
        thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseMode, TraySnapshot};

    #[test]
    fn snapshot_status_labels_and_send_file_gating() {
        let offline = TraySnapshot {
            connected: false,
            paused: false,
            active_peers: 1,
            file_transfer_capable: true,
        };
        assert_eq!(offline.status_label(), "Service offline");
        assert!(!offline.send_file_enabled());

        let paused = TraySnapshot {
            connected: true,
            paused: true,
            active_peers: 0,
            file_transfer_capable: true,
        };
        assert_eq!(paused.status_label(), "Sharing paused");
        assert_eq!(paused.pause_label(), "Resume sharing");

        let active = TraySnapshot {
            connected: true,
            paused: false,
            active_peers: 2,
            file_transfer_capable: true,
        };
        assert_eq!(active.status_label(), "Sharing active");
        assert!(active.send_file_enabled());

        let ready = TraySnapshot {
            connected: true,
            paused: false,
            active_peers: 0,
            file_transfer_capable: false,
        };
        assert_eq!(ready.status_label(), "Ready (no active peers)");
        assert!(!ready.send_file_enabled());
    }

    #[test]
    fn close_mode_parses_with_normal_default() {
        assert_eq!(
            CloseMode::parse("performance"),
            CloseMode::PerformanceExitGui
        );
        assert_eq!(CloseMode::parse("normal"), CloseMode::NormalHideToTray);
        assert_eq!(
            CloseMode::parse("anything-else"),
            CloseMode::NormalHideToTray
        );
    }
}
