use crate::capture_test::TestCaptureArgs;
use crate::emulation_test::TestEmulationArgs;
use clap::{Parser, Subcommand, ValueEnum};
use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env::{self, VarError};
use std::fmt::Display;
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::{collections::HashSet, io};
use thiserror::Error;
use toml;
use toml_edit::{self, DocumentMut};

use lan_mouse_cli::CliArgs;
use lan_mouse_ipc::{DEFAULT_PORT, Position};

use input_event::scancode::{
    self,
    Linux::{KeyLeftAlt, KeyLeftCtrl, KeyLeftMeta, KeyLeftShift},
};

use shadow_rs::shadow;

shadow!(build);

/// Local build's 8-byte ASCII short commit hash, suitable for use
/// in [`lan_mouse_proto::ProtoEvent::Hello`]. Pads with `'?'` if
/// shadow_rs returns an unexpected length so the field is always
/// well-formed on the wire.
pub fn local_commit() -> [u8; 8] {
    let bytes = build::SHORT_COMMIT.as_bytes();
    let mut out = [b'?'; 8];
    let n = bytes.len().min(8);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

const CONFIG_FILE_NAME: &str = "config.toml";
const CERT_FILE_NAME: &str = "lan-mouse.pem";

fn default_path() -> Result<PathBuf, VarError> {
    #[cfg(unix)]
    let default_path = {
        let xdg_config_home =
            env::var("XDG_CONFIG_HOME").unwrap_or(format!("{}/.config", env::var("HOME")?));
        format!("{xdg_config_home}/hopscot/")
    };

    #[cfg(not(unix))]
    let default_path = {
        let app_data =
            env::var("LOCALAPPDATA").unwrap_or(format!("{}/.config", env::var("USERPROFILE")?));
        format!("{app_data}\\hopscot\\")
    };
    Ok(PathBuf::from(default_path))
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct ConfigToml {
    capture_backend: Option<CaptureBackend>,
    emulation_backend: Option<EmulationBackend>,
    port: Option<u16>,
    release_bind: Option<Vec<scancode::Linux>>,
    cert_path: Option<PathBuf>,
    clients: Option<Vec<TomlClient>>,
    authorized_fingerprints: Option<HashMap<String, String>>,
    crossing_effects: Option<input_emulation::CrossingSettings>,
    crossing_effect_sync: Option<crate::design_sync::Policy>,
    clipboard_peer: Option<crate::clipboard::Peer>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    clipboard_pairings: HashMap<String, String>,
    #[serde(default)]
    workspace: crate::workspace::Workspace,
    #[serde(default)]
    workspace_disabled: HashSet<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct TomlClient {
    hostname: Option<String>,
    device_info: Option<lan_mouse_ipc::DeviceInfo>,
    paired_fingerprint: Option<String>,
    host_name: Option<String>,
    ips: Option<Vec<IpAddr>>,
    port: Option<u16>,
    position: Option<Position>,
    #[serde(default)]
    offset: Option<f32>,
    activate_on_startup: Option<bool>,
    enter_hook: Option<String>,
    leave_hook: Option<String>,
}

impl ConfigToml {
    fn without_crossing(mut self) -> Self {
        self.crossing_effects = None;
        self.crossing_effect_sync = None;
        self.clipboard_peer = None;
        self.clipboard_pairings.clear();
        self
    }

    fn new(path: &Path) -> Result<ConfigToml, ConfigError> {
        let config = fs::read_to_string(path)?;
        Ok(toml::from_str::<_>(&config)?)
    }
}

#[derive(Parser, Debug)]
#[command(author, version=build::CLAP_LONG_VERSION, about, long_about = None)]
struct Args {
    /// the listen port for Hopscot
    #[arg(short, long)]
    port: Option<u16>,

    /// non-default config file location
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// capture backend override
    #[arg(long)]
    capture_backend: Option<CaptureBackend>,

    /// emulation backend override
    #[arg(long)]
    emulation_backend: Option<EmulationBackend>,

    /// path to non-default certificate location
    #[arg(long)]
    cert_path: Option<PathBuf>,

    /// subcommands
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Clone, Debug, Eq, PartialEq)]
pub enum Command {
    /// test input emulation
    TestEmulation(TestEmulationArgs),
    /// test input capture
    TestCapture(TestCaptureArgs),
    /// Hopscot commandline interface
    Cli(CliArgs),
    /// run in daemon mode
    Daemon,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
pub enum CaptureBackend {
    #[cfg(libei_capture)]
    #[serde(rename = "input-capture-portal")]
    InputCapturePortal,
    #[cfg(layer_shell_capture)]
    #[serde(rename = "layer-shell")]
    LayerShell,
    #[cfg(x11_capture)]
    #[serde(rename = "x11")]
    X11,
    #[cfg(windows)]
    #[serde(rename = "windows")]
    Windows,
    #[cfg(target_os = "macos")]
    #[serde(rename = "macos")]
    MacOs,
    #[serde(rename = "dummy")]
    Dummy,
}

impl Display for CaptureBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            #[cfg(libei_capture)]
            CaptureBackend::InputCapturePortal => write!(f, "input-capture-portal"),
            #[cfg(layer_shell_capture)]
            CaptureBackend::LayerShell => write!(f, "layer-shell"),
            #[cfg(x11_capture)]
            CaptureBackend::X11 => write!(f, "X11"),
            #[cfg(windows)]
            CaptureBackend::Windows => write!(f, "windows"),
            #[cfg(target_os = "macos")]
            CaptureBackend::MacOs => write!(f, "MacOS"),
            CaptureBackend::Dummy => write!(f, "dummy"),
        }
    }
}

impl From<CaptureBackend> for input_capture::Backend {
    fn from(backend: CaptureBackend) -> Self {
        match backend {
            #[cfg(libei_capture)]
            CaptureBackend::InputCapturePortal => Self::InputCapturePortal,
            #[cfg(layer_shell_capture)]
            CaptureBackend::LayerShell => Self::LayerShell,
            #[cfg(x11_capture)]
            CaptureBackend::X11 => Self::X11,
            #[cfg(windows)]
            CaptureBackend::Windows => Self::Windows,
            #[cfg(target_os = "macos")]
            CaptureBackend::MacOs => Self::MacOs,
            CaptureBackend::Dummy => Self::Dummy,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
pub enum EmulationBackend {
    #[cfg(wlroots_emulation)]
    #[serde(rename = "wlroots")]
    Wlroots,
    #[cfg(libei_emulation)]
    #[serde(rename = "libei")]
    Libei,
    #[cfg(rdp_emulation)]
    #[serde(rename = "xdp")]
    Xdp,
    #[cfg(x11_emulation)]
    #[serde(rename = "x11")]
    X11,
    #[cfg(windows)]
    #[serde(rename = "windows")]
    Windows,
    #[cfg(target_os = "macos")]
    #[serde(rename = "macos")]
    MacOs,
    #[serde(rename = "dummy")]
    Dummy,
}

impl From<EmulationBackend> for input_emulation::Backend {
    fn from(backend: EmulationBackend) -> Self {
        match backend {
            #[cfg(wlroots_emulation)]
            EmulationBackend::Wlroots => Self::Wlroots,
            #[cfg(libei_emulation)]
            EmulationBackend::Libei => Self::Libei,
            #[cfg(rdp_emulation)]
            EmulationBackend::Xdp => Self::Xdp,
            #[cfg(x11_emulation)]
            EmulationBackend::X11 => Self::X11,
            #[cfg(windows)]
            EmulationBackend::Windows => Self::Windows,
            #[cfg(target_os = "macos")]
            EmulationBackend::MacOs => Self::MacOs,
            EmulationBackend::Dummy => Self::Dummy,
        }
    }
}

impl Display for EmulationBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            #[cfg(wlroots_emulation)]
            EmulationBackend::Wlroots => write!(f, "wlroots"),
            #[cfg(libei_emulation)]
            EmulationBackend::Libei => write!(f, "libei"),
            #[cfg(rdp_emulation)]
            EmulationBackend::Xdp => write!(f, "xdg-desktop-portal"),
            #[cfg(x11_emulation)]
            EmulationBackend::X11 => write!(f, "X11"),
            #[cfg(windows)]
            EmulationBackend::Windows => write!(f, "windows"),
            #[cfg(target_os = "macos")]
            EmulationBackend::MacOs => write!(f, "macos"),
            EmulationBackend::Dummy => write!(f, "dummy"),
        }
    }
}

#[derive(Debug)]
pub struct Config {
    /// command line arguments
    args: Args,
    /// path to the certificate file used
    cert_path: PathBuf,
    /// path to the config file used
    config_path: PathBuf,
    /// path to config directory (parent of above)
    config_dir: PathBuf,
    /// the (optional) toml config and it's path
    config_toml: Option<ConfigToml>,
    // filesystem watcher
    watcher: notify::RecommendedWatcher,
    // channel for filesystem events
    watch_rx: tokio::sync::mpsc::Receiver<Result<notify::Event, notify::Error>>,
}

#[derive(Clone)]
pub struct ConfigClient {
    pub ips: HashSet<IpAddr>,
    pub hostname: Option<String>,
    pub device_info: Option<lan_mouse_ipc::DeviceInfo>,
    pub paired_fingerprint: Option<String>,
    pub port: u16,
    pub pos: Position,
    pub offset: f32,
    pub active: bool,
    pub enter_hook: Option<String>,
    pub leave_hook: Option<String>,
}

impl From<TomlClient> for ConfigClient {
    fn from(toml: TomlClient) -> Self {
        let active = toml.activate_on_startup.unwrap_or(false);
        let enter_hook = toml.enter_hook;
        let leave_hook = toml.leave_hook;
        let hostname = toml.hostname;
        let ips = HashSet::from_iter(toml.ips.into_iter().flatten());
        let port = toml.port.unwrap_or(DEFAULT_PORT);
        let pos = toml.position.unwrap_or_default();
        let offset = toml
            .offset
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0);
        Self {
            ips,
            hostname,
            device_info: toml.device_info,
            paired_fingerprint: toml.paired_fingerprint,
            port,
            pos,
            offset,
            active,
            enter_hook,
            leave_hook,
        }
    }
}

impl From<ConfigClient> for TomlClient {
    fn from(client: ConfigClient) -> Self {
        let hostname = client.hostname;
        let host_name = None;
        let mut ips = client.ips.into_iter().collect::<Vec<_>>();
        ips.sort();
        let ips = Some(ips);
        let port = if client.port == DEFAULT_PORT {
            None
        } else {
            Some(client.port)
        };
        let position = Some(client.pos);
        let offset = (client.offset != 0.0).then_some(client.offset.clamp(-1.0, 1.0));
        let activate_on_startup = if client.active { Some(true) } else { None };
        let enter_hook = client.enter_hook;
        let leave_hook = client.leave_hook;
        Self {
            hostname,
            device_info: client.device_info,
            paired_fingerprint: client.paired_fingerprint,
            host_name,
            ips,
            port,
            position,
            offset,
            activate_on_startup,
            enter_hook,
            leave_hook,
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Var(#[from] VarError),
    #[error(transparent)]
    Watcher(#[from] notify::Error),
}

pub(crate) const DEFAULT_RELEASE_KEYS: [scancode::Linux; 4] =
    [KeyLeftCtrl, KeyLeftShift, KeyLeftMeta, KeyLeftAlt];

impl Config {
    pub fn new() -> Result<Self, ConfigError> {
        let args = Args::parse();

        // --config <file> overrules default location
        let config_path = args
            .config
            .clone()
            .unwrap_or(default_path()?.join(CONFIG_FILE_NAME));
        let config_dir = config_path
            .parent()
            .expect("config directory")
            .to_path_buf();

        // Ensure the config directory exists and write a default config file
        // if none is present. Runs on every Config::new(), regardless of which
        // entry path (GUI main, spawned daemon, CLI, test commands) we're on,
        // so a fresh Mac never hits "No such file or directory" on config.toml
        // and notify::Watcher (which requires the dir to exist on macOS
        // FSEvents and some Linux backends) has a concrete path to watch.
        fs::create_dir_all(&config_dir)?;
        if !config_path.exists() {
            let default_toml = toml::to_string_pretty(&ConfigToml::default())
                .expect("default ConfigToml serialization cannot fail");
            fs::write(&config_path, default_toml)?;
        }

        let config_toml = match ConfigToml::new(&config_path) {
            Err(e) => {
                log::warn!("{config_path:?}: {e}");
                log::warn!("Continuing without config file ...");
                None
            }
            Ok(c) => Some(c),
        };

        // --cert-path <file> overrules default location
        let cert_path = args
            .cert_path
            .clone()
            .or(config_toml.as_ref().and_then(|c| c.cert_path.clone()))
            .unwrap_or(default_path()?.join(CERT_FILE_NAME));

        let (tx, watch_rx) = tokio::sync::mpsc::channel(16);
        let watcher = RecommendedWatcher::new(
            move |res| {
                let _ = tx.blocking_send(res);
            },
            notify::Config::default(),
        )?;
        let mut config = Config {
            args,
            cert_path,
            config_path,
            config_dir,
            config_toml,
            watcher,
            watch_rx,
        };
        config.watch()?;
        Ok(config)
    }

    fn watch(&mut self) -> Result<(), notify::Error> {
        self.watcher
            .watch(&self.config_dir, notify::RecursiveMode::NonRecursive)?;
        Ok(())
    }

    fn unwatch(&mut self) -> Result<(), notify::Error> {
        self.watcher.unwatch(&self.config_dir)?;
        Ok(())
    }

    pub async fn changed(&mut self) -> Result<bool, notify::Error> {
        loop {
            let event = self.watch_rx.recv().await.expect("channel closed");
            let event = event.expect("filesystem event");
            if event.paths.contains(&self.config_path)
                && matches!(
                    event.kind,
                    EventKind::Create(_)
                        | EventKind::Modify(ModifyKind::Data(_))
                        | EventKind::Remove(_)
                )
            {
                let previous = self.config_toml.clone().unwrap_or_default();
                if self.read_from_disk()? {
                    let updated = self.config_toml.clone().unwrap_or_default();
                    return Ok(previous.without_crossing() != updated.without_crossing());
                }
            }
        }
    }

    /// the command to run
    pub fn command(&self) -> Option<Command> {
        self.args.command.clone()
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn crossing_settings(&self) -> Option<input_emulation::CrossingSettings> {
        self.config_toml
            .as_ref()
            .and_then(|config| config.crossing_effects)
    }

    pub(crate) fn save_crossing_settings(
        &mut self,
        settings: input_emulation::CrossingSettings,
    ) -> Result<(), io::Error> {
        let previous = self.config_toml.clone();
        self.config_toml
            .get_or_insert_with(Default::default)
            .crossing_effects = Some(settings);
        if let Err(error) = self.write_back() {
            self.config_toml = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn save_crossing_state(
        &mut self,
        settings: input_emulation::CrossingSettings,
        policy: crate::design_sync::Policy,
    ) -> Result<(), io::Error> {
        let previous = self.config_toml.clone();
        let toml = self.config_toml.get_or_insert_with(Default::default);
        toml.crossing_effects = Some(settings);
        toml.crossing_effect_sync = Some(policy);
        if let Err(error) = self.write_back() {
            self.config_toml = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn crossing_sync(&self) -> crate::design_sync::Policy {
        self.config_toml
            .as_ref()
            .and_then(|config| config.crossing_effect_sync.clone())
            .unwrap_or_default()
    }

    /// public key fingerprints authorized for connection
    pub fn authorized_fingerprints(&self) -> HashMap<String, String> {
        self.config_toml
            .as_ref()
            .and_then(|c| c.authorized_fingerprints.clone())
            .unwrap_or_default()
    }

    /// path to certificate
    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    /// optional input-capture backend override
    pub fn capture_backend(&self) -> Option<CaptureBackend> {
        self.args
            .capture_backend
            .or(self.config_toml.as_ref().and_then(|c| c.capture_backend))
    }

    /// optional input-emulation backend override
    pub fn emulation_backend(&self) -> Option<EmulationBackend> {
        self.args
            .emulation_backend
            .or(self.config_toml.as_ref().and_then(|c| c.emulation_backend))
    }

    /// the port to use (initially)
    pub fn port(&self) -> u16 {
        self.args
            .port
            .or(self.config_toml.as_ref().and_then(|c| c.port))
            .unwrap_or(DEFAULT_PORT)
    }

    pub(crate) fn save_input_port(&mut self, port: u16) -> io::Result<()> {
        let previous = self.config_toml.clone();
        self.config_toml.get_or_insert_with(Default::default).port = Some(port);
        if let Err(error) = self.write_back() {
            self.config_toml = previous;
            return Err(error);
        }
        Ok(())
    }

    /// list of configured clients
    pub fn clients(&self) -> Vec<ConfigClient> {
        self.config_toml
            .as_ref()
            .map(|c| c.clients.clone())
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .map(From::<TomlClient>::from)
            .collect()
    }

    /// release bind for returning control to the host
    pub fn release_bind(&self) -> Vec<scancode::Linux> {
        self.config_toml
            .as_ref()
            .and_then(|c| c.release_bind.clone())
            .unwrap_or(Vec::from_iter(DEFAULT_RELEASE_KEYS.iter().cloned()))
    }

    pub(crate) fn save_release_bind(
        &mut self,
        keys: Vec<scancode::Linux>,
    ) -> Result<(), io::Error> {
        let previous = self.config_toml.clone();
        self.config_toml
            .get_or_insert_with(Default::default)
            .release_bind = Some(keys);
        if let Err(error) = self.write_back() {
            self.config_toml = previous;
            return Err(error);
        }
        Ok(())
    }

    /// set configured clients
    pub fn set_clients(&mut self, clients: Vec<ConfigClient>) {
        if self.config_toml.is_none() {
            self.config_toml = Some(Default::default());
        }
        self.config_toml.as_mut().expect("config").clients =
            Some(clients.into_iter().map(|c| c.into()).collect::<Vec<_>>());
    }

    /// set authorized keys
    pub fn set_authorized_keys(&mut self, fingerprints: HashMap<String, String>) {
        if self.config_toml.is_none() {
            self.config_toml = Some(Default::default());
        }
        self.config_toml
            .as_mut()
            .expect("config")
            .authorized_fingerprints = Some(fingerprints);
    }

    pub fn read_from_disk(&mut self) -> Result<bool, io::Error> {
        log::info!("reading config from {:?}", self.config_path);

        let current_config = fs::read_to_string(&self.config_path)?;
        let current_config = match current_config.parse::<DocumentMut>() {
            Ok(c) => c,
            Err(e) => {
                log::warn!("{:?} {e}", self.config_path());
                return Ok(false);
            }
        };
        let mut changed = false;
        match toml_edit::de::from_document::<ConfigToml>(current_config) {
            Ok(current_config) => {
                changed = self
                    .config_toml
                    .as_ref()
                    .is_none_or(|c| c != &current_config);
                self.config_toml.replace(current_config);
            }
            Err(e) => log::warn!("{:?} {e}", self.config_path()),
        };
        if changed {
            log::info!("config changed");
        } else {
            log::info!("config unchanged");
        }
        Ok(changed)
    }

    pub(crate) fn clipboard_pairings(&self) -> Option<&HashMap<String, String>> {
        self.config_toml
            .as_ref()
            .map(|config| &config.clipboard_pairings)
    }

    pub(crate) fn clipboard_peer(&self) -> Option<crate::clipboard::Peer> {
        self.config_toml.as_ref()?.clipboard_peer.clone()
    }

    pub(crate) fn set_clipboard_peer(&mut self, peer: Option<crate::clipboard::Peer>) {
        self.config_toml
            .get_or_insert_with(Default::default)
            .clipboard_peer = peer;
    }

    pub(crate) fn save_clipboard_peer(
        &mut self,
        peer: Option<crate::clipboard::Peer>,
    ) -> Result<(), io::Error> {
        let old = self.config_toml.clone();
        self.set_clipboard_peer(peer);
        if let Err(error) = self.write_back() {
            self.config_toml = old;
            return Err(error);
        }
        Ok(())
    }

    /// Older releases retained an empty client's last serialized entry and
    /// its pairing lookup even after authorization had been revoked.
    pub(crate) fn prune_revoked_clients(&mut self) -> io::Result<()> {
        let authorized = self.authorized_fingerprints();
        let stale: Vec<_> = self
            .clipboard_pairings()
            .into_iter()
            .flatten()
            .filter(|(_, key)| !authorized.contains_key(*key))
            .map(|(address, key)| (address.clone(), key.clone()))
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        let old = self.config_toml.clone();
        let clients = self
            .clients()
            .into_iter()
            .filter(|client| {
                !stale.iter().any(|(address, key)| {
                    client.paired_fingerprint.as_ref() == Some(key)
                        || client.paired_fingerprint.is_none()
                            && address.parse::<std::net::SocketAddr>().is_ok_and(|addr| {
                                client.port == addr.port()
                                    && (client.ips.contains(&addr.ip())
                                        || client
                                            .hostname
                                            .as_deref()
                                            .and_then(|host| host.parse::<IpAddr>().ok())
                                            == Some(addr.ip()))
                            })
                })
            })
            .collect();
        self.set_clients(clients);
        for (_, key) in stale {
            self.forget_pairing(&key);
        }
        if let Err(error) = self.write_back() {
            self.config_toml = old;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn workspace(&self) -> crate::workspace::Workspace {
        self.config_toml
            .as_ref()
            .map(|config| config.workspace.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_workspace(&mut self, workspace: crate::workspace::Workspace) {
        self.config_toml
            .get_or_insert_with(Default::default)
            .workspace = workspace;
    }

    pub(crate) fn trust_workspace_member(
        &mut self,
        fingerprint: &str,
        address: std::net::SocketAddr,
    ) {
        let config = self.config_toml.get_or_insert_with(Default::default);
        let policy = config
            .crossing_effect_sync
            .get_or_insert_with(Default::default);
        if !policy.has_pairing(fingerprint) {
            policy.record_pairing(fingerprint, true);
        }
        config
            .clipboard_pairings
            .retain(|_, key| key != fingerprint);
        config
            .clipboard_pairings
            .insert(address.to_string(), fingerprint.to_owned());
    }

    pub(crate) fn workspace_sharing(&self, fingerprint: &str) -> bool {
        self.config_toml
            .as_ref()
            .is_none_or(|config| !config.workspace_disabled.contains(fingerprint))
    }

    pub(crate) fn set_workspace_sharing(&mut self, fingerprint: &str, enabled: bool) {
        let disabled = &mut self
            .config_toml
            .get_or_insert_with(Default::default)
            .workspace_disabled;
        if enabled {
            disabled.remove(fingerprint);
        } else {
            disabled.insert(fingerprint.to_owned());
        }
    }

    pub(crate) fn save_workspace_state(
        &mut self,
        workspace: crate::workspace::Workspace,
        local_key: &str,
        clients: Vec<ConfigClient>,
        keys: HashMap<String, String>,
    ) -> io::Result<()> {
        let old = self.config_toml.clone();
        self.set_clients(clients);
        self.set_authorized_keys(keys);
        let local_removed = workspace
            .member(local_key)
            .is_some_and(|member| member.removed);
        for member in workspace
            .members()
            .filter(|member| member.fingerprint != local_key)
        {
            if member.removed || local_removed {
                self.forget_pairing(&member.fingerprint);
            } else {
                self.trust_workspace_member(&member.fingerprint, member.address);
            }
        }
        self.set_workspace(workspace);
        if let Err(error) = self.write_back() {
            self.config_toml = old;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn forget_pairing(&mut self, fingerprint: &str) {
        if let Some(config) = self.config_toml.as_mut() {
            config
                .clipboard_pairings
                .retain(|_, key| key != fingerprint);
            config.workspace_disabled.remove(fingerprint);
            if config
                .clipboard_peer
                .as_ref()
                .is_some_and(|peer| peer.fingerprint == fingerprint)
            {
                config.clipboard_peer = None;
            }
            if let Some(policy) = config.crossing_effect_sync.as_mut() {
                policy.forget_pairing(fingerprint);
            }
        }
    }

    pub(crate) fn save_pairing(
        &mut self,
        clients: Vec<ConfigClient>,
        fingerprints: HashMap<String, String>,
        crossing_sync: crate::design_sync::Policy,
        repairing: Option<(&str, std::net::SocketAddr)>,
        enable_clipboard: bool,
    ) -> Result<(), io::Error> {
        let old = self.config_toml.clone();
        self.set_clients(clients);
        self.set_authorized_keys(fingerprints);
        self.config_toml
            .as_mut()
            .expect("config")
            .crossing_effect_sync = Some(crossing_sync);
        if let Some((fingerprint, address)) = repairing {
            let config = self.config_toml.as_mut().expect("config");
            config
                .clipboard_pairings
                .retain(|_, key| key != fingerprint);
            config
                .clipboard_pairings
                .insert(address.to_string(), fingerprint.to_owned());
            let was_selected = config
                .clipboard_peer
                .as_ref()
                .is_some_and(|peer| peer.fingerprint == fingerprint);
            if (enable_clipboard || was_selected) && cfg!(any(target_os = "linux", windows)) {
                config.clipboard_peer = Some(crate::clipboard::Peer {
                    fingerprint: fingerprint.to_owned(),
                    address,
                });
            } else if config
                .clipboard_peer
                .as_ref()
                .is_some_and(|peer| peer.fingerprint == fingerprint || peer.address == address)
            {
                config.clipboard_peer = None;
            }
        }
        if let Err(error) = self.write_back() {
            self.config_toml = old;
            return Err(error);
        }
        Ok(())
    }

    pub fn write_back(&mut self) -> Result<(), io::Error> {
        log::info!("writing config to {:?}", self.config_path);
        /* the new config */
        let new_config = self.config_toml.clone().unwrap_or_default();
        let new_config = toml_edit::ser::to_string_pretty(&new_config).expect("config");

        /*
         * TODO merge with current config file to preserve comments
         * => eventually we might want to split this up into clients configured
         * via the config file and clients managed through the GUI / frontend.
         * The latter should be saved to $XDG_DATA_HOME instead of $XDG_CONFIG_HOME,
         * and clients configured through .config could be made permanent.
         * For now we just override the config file.
         */

        let _ = self.unwatch();
        let result = (|| {
            let path = self.config_path();
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(new_config.as_bytes())?;
            file.as_file().sync_all()?;
            file.persist(path)?;
            Ok(())
        })();
        let _ = self.watch();
        result
    }
}

#[cfg(test)]
mod crossing_settings_tests {
    use super::*;
    use input_emulation::{CrossingMode, CrossingStyle};

    #[test]
    fn crossing_profiles_round_trip_independently() {
        let raw = r#"
[crossing_effects.shared]
style = "glow"

[crossing_effects.shared.glow]
width = 1.5
falloff = 0.7

[crossing_effects.shared.glow.appearance]
color = [255, 140, 32]
brightness = 0.75

[crossing_effects.individual.aperture]
size = 1.25
outline = 1.5
"#;
        let config: ConfigToml = toml::from_str(raw).unwrap();
        let settings = config.crossing_effects.unwrap();
        assert_eq!(settings.mode, CrossingMode::Shared);
        assert_eq!(settings.shared.style, CrossingStyle::Glow);
        assert_eq!(settings.shared.glow.appearance.color, [255, 140, 32]);
        assert_eq!(settings.individual.style, CrossingStyle::Aperture);
        assert_eq!(settings.individual.aperture.size, 1.25);
        let serialized = toml_edit::ser::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<ConfigToml>(&serialized).unwrap(), config);
    }
}
