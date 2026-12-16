//! Native system tray module (`tray-icon` with `ksni` on Linux, Win32 on Windows).
//!
//! Provides a small interface (`TrayHandle`, `TraySnapshot`, `TrayEvent`) behind a
//! single seam so `hopscot-ui` stays decoupled from platform tray/menu details,
//! plus a headless `--tray` IPC runner for Performance close mode.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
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

use hopscot_ui::brand;
use lan_mouse_ipc::{
    ClientConfig, ClientHandle, ClientState, FrontendCapabilities, FrontendEvent, FrontendRequest,
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
};

/// Actions triggered from the native system tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    TogglePause,
    SendFile,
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

/// Owns the native tray icon, context menu items, and event channel.
pub struct TrayHandle {
    _tray: TrayIcon,
    status_item: MenuItem,
    pause_item: MenuItem,
    send_file_item: MenuItem,
    events: Receiver<TrayEvent>,
    last: Option<TraySnapshot>,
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
        let send_file_item = MenuItem::new("Send file…", false, None);
        let open_item = MenuItem::new("Open Hopscot", true, None);
        let quit_item = MenuItem::new("Quit", true, None);

        let menu = Menu::new();
        menu.append_items(&[
            &status_item,
            &PredefinedMenuItem::separator(),
            &pause_item,
            &send_file_item,
            &open_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ])
        .map_err(|e| format!("tray menu: {e}"))?;

        let pause_id = pause_item.id().clone();
        let send_id = send_file_item.id().clone();
        let open_id = open_item.id().clone();
        let quit_id = quit_item.id().clone();

        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(Mutex::new(tx));
        let tx_menu = Arc::clone(&tx);
        let ctx_menu = repaint_ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if let Some(mapped) = map_menu_id(ev.id(), &pause_id, &send_id, &open_id, &quit_id) {
                if let Ok(guard) = tx_menu.lock() {
                    let _ = guard.send(mapped);
                }
                if let Some(ctx) = &ctx_menu {
                    ctx.request_repaint();
                }
            }
        })));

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
                if let Some(ctx) = &repaint_ctx {
                    ctx.request_repaint();
                }
            }
        }));

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Hopscot")
            .with_icon(icon)
            .build()
            .map_err(|e| format!("tray icon build: {e}"))?;

        Ok(Self {
            _tray: tray,
            status_item,
            pause_item,
            send_file_item,
            events: rx,
            last: None,
        })
    }

    /// Updates menu labels/enabled state only when `snapshot` changes.
    pub fn sync(&mut self, snapshot: TraySnapshot) {
        if self.last == Some(snapshot) {
            return;
        }
        self.status_item.set_text(snapshot.status_label());
        self.pause_item.set_text(snapshot.pause_label());
        self.pause_item.set_enabled(snapshot.connected);
        self.send_file_item.set_enabled(snapshot.send_file_enabled());
        self.last = Some(snapshot);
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
    send_id: &MenuId,
    open_id: &MenuId,
    quit_id: &MenuId,
) -> Option<TrayEvent> {
    if id == pause_id {
        Some(TrayEvent::TogglePause)
    } else if id == send_id {
        Some(TrayEvent::SendFile)
    } else if id == open_id {
        Some(TrayEvent::OpenHopscot)
    } else if id == quit_id {
        Some(TrayEvent::Quit)
    } else {
        None
    }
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
        while let Ok(msg) = ev_rx.try_recv() {
            match msg {
                HeadlessMsg::Connected => {
                    connected = true;
                    let _ = req_tx.send(FrontendRequest::Sync);
                }
                HeadlessMsg::Disconnected => {
                    connected = false;
                    devices.clear();
                    paused_outgoing.clear();
                }
                HeadlessMsg::Event(FrontendEvent::Capabilities(caps)) => {
                    capabilities = caps;
                }
                HeadlessMsg::Event(FrontendEvent::Enumerate(clients)) => {
                    devices = clients.into_iter().map(|(h, cfg, st)| (h, (cfg, st))).collect();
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
                HeadlessMsg::Event(_) => {}
            }
        }

        let active_peers = devices.values().filter(|(_, s)| s.active).count();
        tray.sync(TraySnapshot {
            connected,
            paused: !paused_outgoing.is_empty(),
            active_peers,
            file_transfer_capable: capabilities.file_transfer,
        });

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
                TrayEvent::SendFile => {
                    if spawn_gui_window(Some("devices")) {
                        break;
                    }
                }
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
        assert_eq!(CloseMode::parse("performance"), CloseMode::PerformanceExitGui);
        assert_eq!(CloseMode::parse("normal"), CloseMode::NormalHideToTray);
        assert_eq!(CloseMode::parse("anything-else"), CloseMode::NormalHideToTray);
    }
}
