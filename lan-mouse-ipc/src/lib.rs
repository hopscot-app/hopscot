use std::{
    collections::{HashMap, HashSet},
    env::VarError,
    fmt::Display,
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    str::FromStr,
};
use thiserror::Error;

#[cfg(unix)]
use std::{env, path::Path};

use serde::{Deserialize, Serialize};

mod connect;
mod connect_async;
mod listen;

pub use connect::{FrontendEventReader, FrontendRequestWriter, connect, try_connect};
pub use connect_async::{AsyncFrontendEventReader, AsyncFrontendRequestWriter, connect_async};
pub use listen::AsyncFrontendListener;

#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error(transparent)]
    SocketPath(#[from] SocketPathError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("connection timed out")]
    Timeout,
}

#[derive(Debug, Error)]
pub enum IpcListenerCreationError {
    #[error("could not determine socket-path: `{0}`")]
    SocketPath(#[from] SocketPathError),
    #[error("service already running!")]
    AlreadyRunning,
    #[error("failed to bind lan-mouse socket: `{0}`")]
    Bind(io::Error),
}

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("io error occured: `{0}`")]
    Io(#[from] io::Error),
    #[error("invalid json: `{0}`")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Connection(#[from] ConnectionError),
    #[error(transparent)]
    Listen(#[from] IpcListenerCreationError),
}

pub const DEFAULT_PORT: u16 = 4242;
pub const DEFAULT_PAIRING_PORT: u16 = 4243;
pub const PAIRING_CODE_LIFETIME_SECS: u64 = 120;
pub const PAIRING_ATTEMPT_TIMEOUT_SECS: u64 = 15;

pub fn pairing_request_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let t = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_nanos() as u64;
    t ^ u64::from(std::process::id()).rotate_left(17) ^ serial.rotate_left(37)
}

#[derive(Debug, Default, Eq, Hash, PartialEq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

impl Position {
    pub fn opposite(&self) -> Self {
        match self {
            Position::Left => Position::Right,
            Position::Right => Position::Left,
            Position::Top => Position::Bottom,
            Position::Bottom => Position::Top,
        }
    }
}

#[derive(Debug, Error)]
#[error("not a valid position: {pos}")]
pub struct PositionParseError {
    pos: String,
}

impl FromStr for Position {
    type Err = PositionParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "top" => Ok(Self::Top),
            "bottom" => Ok(Self::Bottom),
            _ => Err(PositionParseError { pos: s.into() }),
        }
    }
}

impl Display for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Position::Left => "left",
                Position::Right => "right",
                Position::Top => "top",
                Position::Bottom => "bottom",
            }
        )
    }
}

impl TryFrom<&str> for Position {
    type Error = ();

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        match s {
            "left" => Ok(Position::Left),
            "right" => Ok(Position::Right),
            "top" => Ok(Position::Top),
            "bottom" => Ok(Position::Bottom),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub os: String,
    pub hostname: String,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<(u32, u32)>,
}

/// Pixel geometry in the shared workspace coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}
impl WorkspaceRect {
    pub fn valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= 32768
            && self.height <= 32768
            && self.left.abs_diff(0) <= 1_000_000
            && self.top.abs_diff(0) <= 1_000_000
    }
    pub fn right(self) -> i32 {
        self.left + self.width as i32
    }
    pub fn bottom(self) -> i32 {
        self.top + self.height as i32
    }
    pub fn overlaps(self, other: Self) -> bool {
        self.left < other.right()
            && other.left < self.right()
            && self.top < other.bottom()
            && other.top < self.bottom()
    }
    pub fn connection(self, other: Self) -> Option<(Position, f32)> {
        let x_overlap = self.left < other.right() && other.left < self.right();
        let y_overlap = self.top < other.bottom() && other.top < self.bottom();
        let (edge, offset) = if y_overlap && self.right() == other.left {
            (
                Position::Right,
                (2.0 * (other.top - self.top) as f32 + other.height as f32 - self.height as f32)
                    / self.height as f32,
            )
        } else if y_overlap && other.right() == self.left {
            (
                Position::Left,
                (2.0 * (other.top - self.top) as f32 + other.height as f32 - self.height as f32)
                    / self.height as f32,
            )
        } else if x_overlap && self.bottom() == other.top {
            (
                Position::Bottom,
                (2.0 * (other.left - self.left) as f32 + other.width as f32 - self.width as f32)
                    / self.width as f32,
            )
        } else if x_overlap && other.bottom() == self.top {
            (
                Position::Top,
                (2.0 * (other.left - self.left) as f32 + other.width as f32 - self.width as f32)
                    / self.width as f32,
            )
        } else {
            return None;
        };
        Some((edge, offset.clamp(-1.0, 1.0)))
    }
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    /// hostname of this client
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_info: Option<DeviceInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired_fingerprint: Option<String>,
    /// fix ips, determined by the user
    pub fix_ips: Vec<IpAddr>,
    /// both active_addr and addrs can be None / empty so port needs to be stored seperately
    pub port: u16,
    /// position of a client on screen
    pub pos: Position,
    /// Signed normalized alignment offset; positive moves the peer down/right.
    #[serde(default)]
    pub offset: f32,
    /// enter hook
    pub cmd: Option<String>,
    /// leave hook
    pub leave_cmd: Option<String>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            hostname: Default::default(),
            device_info: None,
            paired_fingerprint: None,
            fix_ips: Default::default(),
            pos: Default::default(),
            offset: 0.0,
            cmd: None,
            leave_cmd: None,
        }
    }
}

pub type ClientHandle = u64;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientState {
    /// events should be sent to and received from the client
    pub active: bool,
    /// `active` address of the client, used to send data to.
    /// This should generally be the socket address where data
    /// was last received from.
    pub active_addr: Option<SocketAddr>,
    /// tracks whether or not the client is available for emulation
    pub alive: bool,
    /// Authenticated peer-control response observed independently of input capture.
    #[serde(default)]
    pub peer_reachable: bool,
    /// Last failed authenticated control probe, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_control_error: Option<String>,
    /// Local sharing preference for a workspace member. Crossing also requires adjacent screens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_sharing: Option<bool>,
    /// ips from dns
    pub dns_ips: Vec<IpAddr>,
    /// all ip addresses associated with a particular client
    /// e.g. Laptops usually have at least an ethernet and a wifi port
    /// which have different ip addresses
    pub ips: HashSet<IpAddr>,
    /// client has pressed keys
    pub has_pressed_keys: bool,
    /// dns resolving in progress
    pub resolving: bool,
    /// Peer's build short commit hash from the [`Hello`] proto
    /// event. `None` means we haven't received a Hello yet — either
    /// the connection is fresh, or the peer is on an older build
    /// that predates the Hello event. The frontend uses this to
    /// soft-warn on version mismatch.
    pub peer_commit: Option<[u8; 8]>,
    /// negotiated peer support for proportional pointer entry
    #[serde(default)]
    pub enter_at: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipboardStatus {
    Off,
    Waiting,
    Active,
    Paused,
    PeerOffline,
    Unsupported,
}

/// Clipboard identity for a selected desktop peer, reported over local IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardTrust {
    pub handle: ClientHandle,
    pub verified: Option<String>,
    pub configured: bool,
    pub configured_here: bool,
    pub configured_fingerprint: Option<String>,
    pub candidates: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferCommand {
    Enable {
        directory: PathBuf,
    },
    Disable,
    Send {
        fingerprint: String,
        address: SocketAddr,
        paths: Vec<PathBuf>,
    },
    List,
    Accept {
        id: String,
    },
    Decline {
        id: String,
    },
    Cancel {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferState {
    Incoming,
    Waiting,
    Accepted,
    Transferring,
    Completed,
    Declined,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTransferInfo {
    pub incoming: bool,
    pub peer_ip: Option<IpAddr>,
    pub local_path: Option<PathBuf>,
    pub completed_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferStatus {
    pub id: String,
    pub peer: String,
    pub state: TransferState,
    pub total: u64,
    pub received: u64,
    pub files: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalTransferInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferReceiverState {
    pub enabled: bool,
    pub directory: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutSyncOutcome {
    Synced { displaced: Option<String> },
    PeerOffline,
    PeerUnsupported,
    TimedOut,
    Rejected(String),
    DiskError(String),
    NotPaired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrossingSyncRole {
    None,
    Owner,
    Follower,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrossingTransferState {
    Off,
    NeedsApproval,
    WaitingForOwner,
    Synced,
    PeerOffline,
    PeerUnsupported,
    Unpaired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossingSyncPeerState {
    pub handle: ClientHandle,
    pub name: String,
    pub fingerprint: String,
    pub role: CrossingSyncRole,
    pub approved: bool,
    pub transfer: CrossingTransferState,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossingSyncSnapshot {
    pub selected: Option<CrossingSyncPeerState>,
    pub effective_shared: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FrontendEvent {
    ClipboardStatus(Result<ClipboardStatus, String>),
    ClipboardTrust(ClipboardTrust),
    FileTransfer(Result<Vec<TransferStatus>, String>),
    TransferUpdated {
        receiver: TransferReceiverState,
        transfers: Vec<TransferStatus>,
    },
    /// Reply to a capability query from this frontend connection.
    Capabilities(FrontendCapabilities),
    InputSettings {
        release_bind: Vec<String>,
        crossing_effects: serde_json::Value,
    },
    ReleaseShortcutSaved(Result<Vec<String>, String>),
    CrossingSettingsSaved(Result<serde_json::Value, String>),
    CrossingSyncState(CrossingSyncSnapshot),
    WorkspaceLayout {
        local: Option<WorkspaceRect>,
        peers: Vec<(ClientHandle, WorkspaceRect)>,
        pending: usize,
    },
    WorkspaceLayoutSaved(Result<(), String>),
    LayoutSync {
        handle: ClientHandle,
        outcome: LayoutSyncOutcome,
    },
    ManualPeerAdded(Result<(ClientHandle, ClientConfig, ClientState), String>),
    /// a client was created
    Created(ClientHandle, ClientConfig, ClientState),
    /// no such client
    NoSuchClient(ClientHandle),
    /// state changed
    State(ClientHandle, ClientConfig, ClientState),
    /// the client was deleted
    Deleted(ClientHandle),
    /// new port, reason of failure (if failed)
    PortChanged(u16, Option<String>),
    /// list of all clients, used for initial state synchronization
    Enumerate(Vec<(ClientHandle, ClientConfig, ClientState)>),
    /// an error occured
    Error(String),
    /// capture status
    CaptureStatus(Status),
    /// emulation status
    EmulationStatus(Status),
    InputBackendError {
        capture: bool,
        error: Option<String>,
    },
    /// authorized public key fingerprints have been updated
    AuthorizedUpdated(HashMap<String, String>),
    /// public key fingerprint of this device
    PublicKeyFingerprint(String),
    /// new device connected
    DeviceConnected {
        addr: SocketAddr,
        fingerprint: String,
    },
    /// incoming device entered the screen
    DeviceEntered {
        fingerprint: String,
        addr: SocketAddr,
        pos: Position,
    },
    /// brief non-blocking feedback when control enters or leaves a peer edge
    DeviceCrossing {
        pos: Position,
        fraction: Option<u16>,
        entering: bool,
    },
    /// incoming disconnected
    IncomingDisconnected(SocketAddr),
    /// failed connection attempt (approval for fingerprint required)
    ConnectionAttempt {
        fingerprint: String,
    },
    PairingCode {
        id: u64,
        code: String,
        ips: Vec<IpAddr>,
        port: u16,
        seconds: u64,
    },
    PairingHosts(Vec<SocketAddr>),
    PairingFinished {
        id: u64,
        result: Result<SocketAddr, String>,
    },
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct FrontendCapabilities {
    pub alignment_offsets: bool,
    pub pairing_codes: bool,
    pub manual_peers: bool,
    pub clipboard_sync: bool,
    pub clipboard_trust: bool,
    pub file_transfer: bool,
    pub input_settings: bool,
    pub arrangement_sync: bool,
    pub crossing_sync: bool,
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub enum FrontendRequest {
    GetClipboardStatus,
    GetClipboardTrust(ClientHandle),
    SetClipboardPeer(Option<(String, SocketAddr)>),
    FileTransfer(TransferCommand),
    GetTransferState,
    GetCapabilities,
    GetInputSettings,
    ReportDisplaySize((u32, u32)),
    SaveReleaseShortcut(Vec<String>),
    SaveCrossingSettings(serde_json::Value),
    GetCrossingSyncState(Option<ClientHandle>),
    SaveCrossingSync {
        value: serde_json::Value,
        handle: Option<ClientHandle>,
        approve: bool,
        sync_now: bool,
    },
    MoveWorkspaceScreen {
        handle: ClientHandle,
        left: i32,
        top: i32,
    },
    UpdateLayout {
        handle: ClientHandle,
        pos: Position,
        offset: f32,
        screen_size: Option<(u32, u32)>,
    },
    SyncLayout {
        handle: ClientHandle,
        screen_size: Option<(u32, u32)>,
    },
    AddManualPeer {
        host: String,
        port: u16,
    },
    HostPairing {
        id: u64,
        port: u16,
    },
    JoinPairing {
        id: u64,
        address: SocketAddr,
        code: String,
    },
    CancelPairing {
        id: u64,
    },
    /// activate/deactivate client
    Activate(ClientHandle, bool),
    /// add a new client
    Create,
    /// change the listen port (recreate udp listener)
    ChangePort(u16),
    /// remove a client
    Delete(ClientHandle),
    /// request an enumeration of all clients
    Enumerate(),
    /// resolve dns
    ResolveDns(ClientHandle),
    /// update hostname
    UpdateHostname(ClientHandle, Option<String>),
    /// update port
    UpdatePort(ClientHandle, u16),
    /// update position
    UpdatePosition(ClientHandle, Position),
    /// update signed normalized alignment offset (-1..=1)
    UpdateOffset(ClientHandle, f32),
    /// update fix-ips
    UpdateFixIps(ClientHandle, Vec<IpAddr>),
    /// request reenabling input capture
    EnableCapture,
    ReleaseCapture,
    /// request reenabling input emulation
    EnableEmulation,
    /// synchronize all state
    Sync,
    /// authorize fingerprint (description, fingerprint)
    AuthorizeKey(String, String),
    /// remove fingerprint (fingerprint)
    RemoveAuthorizedKey(String),
    /// change the hook command
    UpdateEnterHook(u64, Option<String>),
    /// change the leave hook command
    UpdateLeaveHook(u64, Option<String>),
    /// save config file
    SaveConfiguration,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Status {
    #[default]
    Disabled,
    Enabled,
}

impl From<Status> for bool {
    fn from(status: Status) -> Self {
        match status {
            Status::Enabled => true,
            Status::Disabled => false,
        }
    }
}

#[cfg(unix)]
const LAN_MOUSE_SOCKET_NAME: &str = "lan-mouse-socket.sock";

#[derive(Debug, Error)]
pub enum SocketPathError {
    #[error("could not determine $XDG_RUNTIME_DIR: `{0}`")]
    XdgRuntimeDirNotFound(VarError),
    #[error("could not determine $HOME: `{0}`")]
    HomeDirNotFound(VarError),
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn default_socket_path() -> Result<PathBuf, SocketPathError> {
    let xdg_runtime_dir =
        env::var("XDG_RUNTIME_DIR").map_err(SocketPathError::XdgRuntimeDirNotFound)?;
    Ok(Path::new(xdg_runtime_dir.as_str()).join(LAN_MOUSE_SOCKET_NAME))
}

#[cfg(all(unix, target_os = "macos"))]
pub fn default_socket_path() -> Result<PathBuf, SocketPathError> {
    let home = env::var("HOME").map_err(SocketPathError::HomeDirNotFound)?;
    Ok(Path::new(home.as_str())
        .join("Library")
        .join("Caches")
        .join(LAN_MOUSE_SOCKET_NAME))
}

/// Check if a lan-mouse service is already running by probing the IPC socket.
#[cfg(unix)]
pub fn is_service_running() -> bool {
    let Ok(socket_path) = default_socket_path() else {
        return false;
    };
    std::os::unix::net::UnixStream::connect(socket_path).is_ok()
}

/// Check if a lan-mouse service is already running by probing the IPC socket.
#[cfg(windows)]
pub fn is_service_running() -> bool {
    std::net::TcpStream::connect("127.0.0.1:5252").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_state_ipc_round_trip() {
        let req = FrontendRequest::GetTransferState;
        let json = serde_json::to_string(&req).unwrap();
        let decoded: FrontendRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, req);

        let event = FrontendEvent::TransferUpdated {
            receiver: TransferReceiverState {
                enabled: true,
                directory: Some(PathBuf::from("/tmp/downloads")),
            },
            transfers: vec![TransferStatus {
                id: "0123456789abcdef0123456789abcdef".into(),
                peer: "peer-fp".into(),
                state: TransferState::Incoming,
                total: 1024,
                received: 0,
                files: 1,
                names: vec!["notes.txt".into()],
                detail: None,
                local: None,
            }],
        };
        let json = serde_json::to_string(&event).unwrap();
        let decoded: FrontendEvent = serde_json::from_str(&json).unwrap();
        let FrontendEvent::TransferUpdated {
            receiver,
            transfers,
        } = decoded
        else {
            panic!("expected TransferUpdated");
        };
        assert!(receiver.enabled);
        assert_eq!(receiver.directory, Some(PathBuf::from("/tmp/downloads")));
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].state, TransferState::Incoming);
    }
}
