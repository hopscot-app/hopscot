use crate::{
    capture::{Capture, CaptureType, ICaptureEvent},
    client::ClientManager,
    config::{Config, ConfigClient},
    connect::LanMouseConnection,
    crypto,
    dns::{DnsEvent, DnsResolver},
    emulation::{Emulation, EmulationEvent},
    listen::{LanMouseListener, ListenerCreationError},
    pairing::{self, PairedPeer},
};
use futures::StreamExt;
use lan_mouse_ipc::{
    AsyncFrontendListener, ClientConfig, ClientHandle, ClientState, FrontendCapabilities,
    FrontendEvent, FrontendRequest, IpcError, IpcListenerCreationError, Position, Status,
};
use local_channel::mpsc::{Receiver, Sender, channel};
use log;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use thiserror::Error;
use tokio::{process::Command, signal, sync::Notify};
use tokio_util::sync::CancellationToken;
use webrtc_dtls::crypto::Certificate;
use zeroize::Zeroizing;

enum PairingRequest {
    Host(u16),
    Join(SocketAddr, Zeroizing<String>),
}

enum PairingUpdate {
    Code {
        id: u64,
        code: String,
        port: u16,
    },
    Persist {
        id: u64,
        hosting: bool,
        peer: PairedPeer,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    Finished {
        id: u64,
        hosting: bool,
        result: Result<PairedPeer, pairing::PairError>,
    },
}

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error(transparent)]
    IpcListen(#[from] IpcListenerCreationError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    ListenError(#[from] ListenerCreationError),
    #[error("failed to load certificate: `{0}`")]
    Certificate(#[from] crypto::Error),
}

type TransferReply = (u64, Result<Vec<lan_mouse_ipc::TransferStatus>, String>);

enum OutboundControlReply {
    WorkspaceReplicated {
        target: String,
        acknowledged: Vec<(String, crate::workspace::Revision)>,
        failed: bool,
    },
    PeerProfile {
        fingerprint: String,
        outcome: crate::peer_control::SendOutcome,
    },
    LayoutSync {
        handle: ClientHandle,
        revision: u64,
        outcome: lan_mouse_ipc::LayoutSyncOutcome,
    },
    CrossingPush {
        fingerprint: String,
        outcome: crate::peer_control::SendOutcome,
    },
    CrossingFetch {
        fingerprint: String,
        outcome: crate::peer_control::SendOutcome,
    },
}

struct PendingLayout {
    fingerprint: String,
    edge: Position,
    offset: f32,
    revision: u64,
    retry_at: Instant,
    failed_once: bool,
}

pub struct Service {
    file_transfer: crate::file_transfer::FileTransfer,
    transfer_updates: tokio::sync::watch::Receiver<u64>,
    transfer_reply_tx: tokio::sync::mpsc::Sender<TransferReply>,
    transfer_reply_rx: tokio::sync::mpsc::Receiver<TransferReply>,
    transfer_jobs: std::sync::Arc<tokio::sync::Semaphore>,
    control_rx: tokio::sync::mpsc::UnboundedReceiver<crate::peer_control::InboundControl>,
    control_reply_tx: tokio::sync::mpsc::UnboundedSender<OutboundControlReply>,
    control_reply_rx: tokio::sync::mpsc::UnboundedReceiver<OutboundControlReply>,
    pending_layouts: HashMap<ClientHandle, PendingLayout>,
    workspace: crate::workspace::Workspace,
    workspace_acks: HashMap<String, HashMap<String, crate::workspace::Revision>>,
    workspace_in_flight: HashSet<String>,
    workspace_retry: HashMap<String, Instant>,
    workspace_layout_waiting: HashMap<ClientHandle, (String, crate::workspace::Revision, bool)>,
    profile_retry: HashMap<String, Instant>,
    layouts_in_flight: HashSet<ClientHandle>,
    layout_revision: u64,
    crossing_transfer: HashMap<String, (lan_mouse_ipc::CrossingTransferState, Option<String>)>,
    crossing_selected_handle: Option<ClientHandle>,
    local_gui_screen_size: Option<(u32, u32)>,
    clipboard: crate::clipboard::Clipboard,
    /// configuration
    config: Config,
    /// input capture
    capture: Capture,
    /// input emulation
    emulation: Emulation,
    /// dns resolver
    resolver: DnsResolver,
    discovery: Option<crate::discovery::Discovery>,
    pairing_hosts: Vec<SocketAddr>,
    network_states: HashMap<ClientHandle, ClientState>,
    /// frontend listener
    frontend_listener: AsyncFrontendListener,
    /// authorized public key sha256 fingerprints
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
    /// (outgoing) client information
    client_manager: ClientManager,
    /// current port
    port: u16,
    /// the public key fingerprint for (D)TLS
    public_key_fingerprint: String,
    certificate: Certificate,
    pairing: Option<(u64, CancellationToken)>,
    pairing_tx: Sender<PairingUpdate>,
    pairing_rx: Receiver<PairingUpdate>,
    /// notify for pending frontend events
    frontend_event_pending: Notify,
    /// frontend events queued for sending
    pending_frontend_events: VecDeque<FrontendEvent>,
    /// status of input capture (enabled / disabled)
    capture_status: Status,
    capture_error: Option<String>,
    emulation_error: Option<String>,
    /// status of input emulation (enabled / disabled)
    emulation_status: Status,
    /// keep track of registered connections to avoid duplicate barriers
    incoming_conns: HashSet<SocketAddr>,
    /// incoming peers currently controlling this device
    incoming_controlling: HashSet<SocketAddr>,
    /// virtual return-edge travel accumulated while OS privilege boundary blocks injection
    uipi_escape: UipiEscapeTracker,
    /// map from capture handle to connection info
    incoming_conn_info: HashMap<ClientHandle, Incoming>,
    next_trigger_handle: u64,
    /// fingerprints of peers we refused to connect to
    rejected_peers: Receiver<String>,
}

#[derive(Debug)]
struct Incoming {
    fingerprint: String,
    addr: SocketAddr,
    pos: Position,
}

impl Service {
    pub async fn new(mut config: Config) -> Result<Self, ServiceError> {
        // load certificate
        let cert = crypto::load_or_generate_key_and_cert(config.cert_path())?;
        let public_key_fingerprint = crypto::certificate_fingerprint(&cert);

        // create frontend communication adapter, exit if already running
        let frontend_listener = AsyncFrontendListener::new().await?;
        config.prune_revoked_clients()?;
        let client_manager = ClientManager::default();
        for client in config.clients() {
            client_manager.add_with_config(client);
        }

        let authorized_keys = Arc::new(RwLock::new(config.authorized_fingerprints()));
        let clipboard = crate::clipboard::Clipboard::new(
            public_key_fingerprint.clone(),
            authorized_keys.clone(),
            client_manager.clone(),
        );
        let (control_tx, control_rx) = tokio::sync::mpsc::unbounded_channel();
        let (control_reply_tx, control_reply_rx) = tokio::sync::mpsc::unbounded_channel();
        let listener = LanMouseListener::new(
            config.port(),
            cert.clone(),
            authorized_keys.clone(),
            clipboard.clone(),
            control_tx,
        )
        .await?;
        let (rejected_tx, rejected_peers) = channel();
        let conn = LanMouseConnection::new(
            cert.clone(),
            client_manager.clone(),
            authorized_keys.clone(),
            rejected_tx,
        );

        // input capture + emulation
        let capture_backend = config.capture_backend().map(|b| b.into());
        let capture = Capture::new(capture_backend, conn, config.release_bind());
        let emulation_backend = config.emulation_backend().map(|b| b.into());
        let emulation = Emulation::new(emulation_backend, listener);

        crate::design_sync::configure(
            config.crossing_settings(),
            config.crossing_sync(),
            authorized_keys.clone(),
        );

        // create dns resolver
        let resolver = DnsResolver::new()?;
        let discovery = match crate::discovery::Discovery::new(public_key_fingerprint.clone()) {
            Ok(discovery) => Some(discovery),
            Err(error) => {
                log::warn!("LAN discovery unavailable: {error}");
                None
            }
        };

        let port = config.port();
        let (pairing_tx, pairing_rx) = channel();
        let (transfer_reply_tx, transfer_reply_rx) = tokio::sync::mpsc::channel(8);
        let file_transfer = crate::file_transfer::FileTransfer::new(cert.clone());
        let transfer_updates = file_transfer.subscribe();
        let workspace = config.workspace();
        let service = Self {
            file_transfer,
            transfer_updates,
            transfer_reply_tx,
            transfer_reply_rx,
            transfer_jobs: std::sync::Arc::new(tokio::sync::Semaphore::new(8)),
            control_rx,
            control_reply_tx,
            control_reply_rx,
            pending_layouts: HashMap::new(),
            workspace,
            workspace_acks: HashMap::new(),
            workspace_in_flight: HashSet::new(),
            workspace_retry: HashMap::new(),
            workspace_layout_waiting: HashMap::new(),
            profile_retry: HashMap::new(),
            layouts_in_flight: HashSet::new(),
            layout_revision: 0,
            crossing_transfer: HashMap::new(),
            crossing_selected_handle: None,
            local_gui_screen_size: None,
            clipboard,
            config,
            capture,
            emulation,
            frontend_listener,
            resolver,
            discovery,
            pairing_hosts: Vec::new(),
            network_states: HashMap::new(),
            authorized_keys,
            public_key_fingerprint,
            certificate: cert,
            pairing: None,
            pairing_tx,
            pairing_rx,
            client_manager,
            frontend_event_pending: Default::default(),
            port,
            pending_frontend_events: Default::default(),
            capture_status: Default::default(),
            capture_error: None,
            emulation_error: None,
            emulation_status: Default::default(),
            incoming_conn_info: Default::default(),
            incoming_conns: Default::default(),
            incoming_controlling: Default::default(),
            uipi_escape: Default::default(),
            next_trigger_handle: 0,
            rejected_peers,
        };
        service.reload_clipboard_settings();
        service.reload_transfer_peers();
        Ok(service)
    }

    pub async fn run(&mut self) -> Result<(), ServiceError> {
        let active = self.client_manager.active_clients();
        for handle in active.iter() {
            // small hack: `activate_client()` checks, if the client
            // is already active in client_manager and does not create a
            // capture barrier in that case so we have to deactivate it first
            self.client_manager.deactivate_client(*handle);
        }

        for handle in active {
            self.activate_client(handle);
        }

        self.restore_workspace();
        let clipboard = self.clipboard.clone();
        let clipboard_worker = clipboard.run(self.certificate.clone());
        tokio::pin!(clipboard_worker);
        self.transfer_updates.borrow_and_update();
        self.refresh_network();
        let mut network_tick = tokio::time::interval(Duration::from_secs(2));
        network_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = network_tick.tick() => self.refresh_network(),
                _ = &mut clipboard_worker => unreachable!("clipboard driver exited"),
                request = self.frontend_listener.next() => self.handle_frontend_request(request).await,
                Some((client, result)) = self.transfer_reply_rx.recv() => {
                    let _ = self.frontend_listener.reply(client, FrontendEvent::FileTransfer(result)).await;
                }
                Some(control) = self.control_rx.recv() => {
                    self.handle_inbound_control(control);
                }
                Some(reply) = self.control_reply_rx.recv() => {
                    self.handle_outbound_control_reply(reply);
                }
                Ok(()) = self.transfer_updates.changed() => {
                    let (receiver, transfers) = self.file_transfer.state();
                    self.notify_frontend(FrontendEvent::TransferUpdated { receiver, transfers });
                }
                _ = self.frontend_event_pending.notified() => self.handle_frontend_pending().await,
                event = self.emulation.event() => self.handle_emulation_event(event),
                event = self.capture.event() => self.handle_capture_event(event),
                event = self.resolver.event() => self.handle_resolver_event(event),
                Some(update) = self.pairing_rx.recv() => self.handle_pairing_update(update).await,
                fingerprint = self.rejected_peers.recv() => {
                    let fingerprint = fingerprint.expect("channel closed");
                    self.notify_frontend(FrontendEvent::ConnectionAttempt { fingerprint });
                }
                change = self.config.changed() => match change {
                    Ok(true) => self.handle_config_change(),
                    Ok(false) => {
                        self.reload_crossing_settings();
                        self.reload_clipboard_settings();
                    },
                    Err(error) => log::warn!("could not reload config: {error}"),
                },
                r = signal::ctrl_c() => break r.expect("failed to wait for CTRL+C"),
            }
        }

        if let Some((_, cancel)) = self.pairing.take() {
            cancel.cancel();
        }
        self.file_transfer.shutdown();
        log::info!("terminating service ...");
        log::debug!("terminating capture ...");
        self.capture.terminate().await;
        log::debug!("terminating emulation ...");
        self.emulation.terminate().await;
        log::debug!("terminating dns resolver ...");
        self.resolver.terminate().await;

        Ok(())
    }

    async fn handle_frontend_request(
        &mut self,
        request: Option<Result<(Option<u64>, FrontendRequest), IpcError>>,
    ) {
        let (client, request) = match request.expect("frontend listener closed") {
            Ok(r) => r,
            Err(e) => return log::error!("error receiving request: {e}"),
        };
        match request {
            FrontendRequest::FileTransfer(command) => {
                if let Some(client) = client {
                    if let Ok(permit) = self.transfer_jobs.clone().try_acquire_owned() {
                        let addresses = match &command {
                            lan_mouse_ipc::TransferCommand::Send {
                                fingerprint,
                                address,
                                ..
                            } => {
                                let mut addresses = self
                                    .client_manager
                                    .peer_addresses(&fingerprint.to_ascii_lowercase());
                                if !addresses.contains(address) {
                                    addresses.push(*address);
                                }
                                addresses.sort_by_key(|addr| !crate::discovery::direct_link(*addr));
                                addresses
                            }
                            _ => Vec::new(),
                        };
                        let (service, port, reply) = (
                            self.file_transfer.clone(),
                            self.port,
                            self.transfer_reply_tx.clone(),
                        );
                        tokio::spawn(async move {
                            let _permit = permit;
                            let result = service.command(command, port, addresses).await;
                            let _ = reply.send((client, result)).await;
                        });
                    } else {
                        let _ = self
                            .frontend_listener
                            .reply(
                                client,
                                FrontendEvent::FileTransfer(Err("file transfer is busy".into())),
                            )
                            .await;
                    }
                }
            }
            FrontendRequest::GetTransferState => {
                if let Some(client) = client {
                    let (receiver, transfers) = self.file_transfer.state();
                    let _ = self
                        .frontend_listener
                        .reply(
                            client,
                            FrontendEvent::TransferUpdated {
                                receiver,
                                transfers,
                            },
                        )
                        .await;
                }
            }
            FrontendRequest::GetClipboardTrust(handle) => {
                if let Some(client) = client {
                    let trust = self.clipboard_trust(handle);
                    let _ = self
                        .frontend_listener
                        .reply(client, FrontendEvent::ClipboardTrust(trust))
                        .await;
                }
            }
            FrontendRequest::GetClipboardStatus | FrontendRequest::SetClipboardPeer(_) => {
                let result = match request {
                    FrontendRequest::SetClipboardPeer(peer) => self.set_clipboard_peer(peer),
                    _ => Ok(self.clipboard.status()),
                };
                if let Some(client) = client {
                    let _ = self
                        .frontend_listener
                        .reply(client, FrontendEvent::ClipboardStatus(result))
                        .await;
                }
            }
            FrontendRequest::GetCapabilities => {
                if let Some(client) = client {
                    self.frontend_listener
                        .reply(
                            client,
                            FrontendEvent::Capabilities(FrontendCapabilities {
                                alignment_offsets: true,
                                pairing_codes: true,
                                manual_peers: true,
                                clipboard_sync: cfg!(any(target_os = "linux", windows)),
                                clipboard_trust: true,
                                file_transfer: cfg!(any(target_os = "linux", windows)),
                                input_settings: true,
                                arrangement_sync: true,
                                crossing_sync: true,
                            }),
                        )
                        .await;
                }
            }
            FrontendRequest::GetInputSettings => {
                if let Some(client) = client {
                    let release_bind = self
                        .config
                        .release_bind()
                        .iter()
                        .map(|key| format!("{key:?}"))
                        .collect();
                    let crossing_effects =
                        serde_json::to_value(crate::design_sync::local_settings())
                            .expect("bounded crossing settings are serializable");
                    self.frontend_listener
                        .reply(
                            client,
                            FrontendEvent::InputSettings {
                                release_bind,
                                crossing_effects,
                            },
                        )
                        .await;
                }
            }
            FrontendRequest::ReportDisplaySize((w, h)) => {
                if w > 0 && h > 0 && w <= 32768 && h <= 32768 {
                    self.local_gui_screen_size = Some((w, h));
                    self.refresh_local_profile();
                }
            }
            FrontendRequest::SaveReleaseShortcut(keys) => {
                let result = self.save_release_shortcut(keys);
                self.notify_frontend(FrontendEvent::ReleaseShortcutSaved(result));
            }
            FrontendRequest::SaveCrossingSettings(value) => {
                if let Some(client) = client {
                    let result = self.save_crossing_settings(value);
                    self.frontend_listener
                        .reply(client, FrontendEvent::CrossingSettingsSaved(result))
                        .await;
                }
            }
            FrontendRequest::GetCrossingSyncState(handle) => {
                self.crossing_selected_handle = handle;
                if let Some(client) = client {
                    let snapshot = self.crossing_sync_snapshot(handle);
                    let _ = self
                        .frontend_listener
                        .reply(client, FrontendEvent::CrossingSyncState(snapshot))
                        .await;
                }
            }
            FrontendRequest::SaveCrossingSync {
                value,
                handle,
                approve,
                sync_now,
            } => {
                self.crossing_selected_handle = handle;
                let result = self.save_crossing_sync(value, handle, approve, sync_now);
                if let Some(client) = client {
                    let _ = self
                        .frontend_listener
                        .reply(client, FrontendEvent::CrossingSettingsSaved(result))
                        .await;
                }
                let snapshot = self.crossing_sync_snapshot(handle);
                self.notify_frontend(FrontendEvent::CrossingSyncState(snapshot));
            }
            FrontendRequest::MoveWorkspaceScreen { handle, left, top } => {
                let result = self.move_workspace_screen(handle, left, top);
                self.notify_frontend(FrontendEvent::WorkspaceLayoutSaved(result));
            }
            FrontendRequest::UpdateLayout {
                handle,
                pos,
                offset,
                screen_size,
            } => {
                if let Some(size) = screen_size.filter(|(w, h)| *w > 0 && *h > 0) {
                    self.local_gui_screen_size = Some(size);
                }
                if self
                    .clipboard_trust(handle)
                    .verified
                    .is_some_and(|key| self.workspace.member(&key).is_some())
                {
                    if let Err(err) = self.move_workspace_edge(handle, pos, offset) {
                        self.notify_frontend(FrontendEvent::LayoutSync {
                            handle,
                            outcome: lan_mouse_ipc::LayoutSyncOutcome::DiskError(err),
                        });
                    }
                    return;
                }
                match self.apply_local_layout(handle, pos, offset) {
                    Ok(_) => self.spawn_layout_sync(handle, pos, offset),
                    Err(err) => self.notify_frontend(FrontendEvent::LayoutSync {
                        handle,
                        outcome: lan_mouse_ipc::LayoutSyncOutcome::DiskError(err),
                    }),
                }
            }
            FrontendRequest::SyncLayout {
                handle,
                screen_size,
            } => {
                if let Some(size) = screen_size.filter(|(w, h)| *w > 0 && *h > 0) {
                    self.local_gui_screen_size = Some(size);
                }
                if let Some(key) = self
                    .clipboard_trust(handle)
                    .verified
                    .filter(|key| self.workspace.member(key).is_some())
                {
                    self.workspace_acks.remove(&key);
                    self.workspace_retry.remove(&key);
                    self.replicate_workspace();
                } else if let Some((config, _)) = self.client_manager.get_state(handle) {
                    self.spawn_layout_sync(handle, config.pos, config.offset);
                }
            }
            FrontendRequest::AddManualPeer { host, port } => {
                if let Some(client) = client {
                    let result = self.add_manual_peer(&host, port);
                    self.frontend_listener
                        .reply(client, FrontendEvent::ManualPeerAdded(result))
                        .await;
                }
            }
            FrontendRequest::HostPairing { id, port } => {
                self.start_pairing(id, PairingRequest::Host(port))
            }
            FrontendRequest::JoinPairing { id, address, code } => {
                self.start_pairing(id, PairingRequest::Join(address, Zeroizing::new(code)));
            }
            FrontendRequest::CancelPairing { id } => {
                if let Some((active_id, cancel)) = &self.pairing {
                    if id == *active_id {
                        cancel.cancel();
                    }
                }
            }
            FrontendRequest::Activate(handle, active) => {
                if let Some(key) = self
                    .clipboard_trust(handle)
                    .verified
                    .filter(|key| self.workspace.member(key).is_some())
                {
                    self.config.set_workspace_sharing(&key, active);
                    if let Err(error) = self.apply_workspace_state() {
                        self.notify_frontend(FrontendEvent::Error(error));
                    }
                } else {
                    self.set_client_active(handle, active);
                    self.save_config();
                }
            }
            FrontendRequest::AuthorizeKey(desc, fp) => {
                self.add_authorized_key(desc, fp);
                self.save_config();
            }
            FrontendRequest::ChangePort(port) => self.change_port(port),
            FrontendRequest::Create => {
                self.add_client();
                self.save_config();
            }
            FrontendRequest::Delete(handle) => {
                if let Some(fingerprint) = self.clipboard_trust(handle).verified {
                    if self.workspace.member(&fingerprint).is_some() {
                        if let Err(error) = self.remove_workspace_member(&fingerprint) {
                            self.notify_frontend(FrontendEvent::Error(error));
                        }
                    } else {
                        self.remove_authorized_key(fingerprint);
                        self.remove_client(handle);
                        self.save_config();
                    }
                } else {
                    self.remove_client(handle);
                    self.save_config();
                }
            }
            FrontendRequest::EnableCapture => self.capture.reenable(),
            FrontendRequest::ReleaseCapture => self.capture.release(),
            FrontendRequest::EnableEmulation => self.emulation.reenable(),
            FrontendRequest::Enumerate() => self.enumerate(),
            FrontendRequest::UpdateFixIps(handle, fix_ips) => {
                self.update_fix_ips(handle, fix_ips);
                self.save_config();
            }
            FrontendRequest::UpdateHostname(handle, host) => {
                self.update_hostname(handle, host);
                self.save_config();
            }
            FrontendRequest::UpdatePort(handle, port) => {
                self.update_port(handle, port);
                self.save_config();
            }
            FrontendRequest::UpdatePosition(handle, pos) => {
                self.update_pos(handle, pos);
                self.save_config();
            }
            FrontendRequest::UpdateOffset(handle, offset) => {
                if offset.is_finite() && (-1.0..=1.0).contains(&offset) {
                    self.client_manager.set_offset(handle, offset);
                    self.broadcast_client(handle);
                    self.save_config();
                }
            }
            FrontendRequest::ResolveDns(handle) => self.resolve(handle),
            FrontendRequest::Sync => self.sync_frontend(),
            FrontendRequest::RemoveAuthorizedKey(key) => {
                if self.workspace.member(&key).is_some() {
                    if let Err(error) = self.remove_workspace_member(&key) {
                        self.notify_frontend(FrontendEvent::Error(error));
                    }
                } else {
                    self.remove_authorized_key(key);
                    self.save_config();
                }
            }
            FrontendRequest::UpdateEnterHook(handle, enter_hook) => {
                self.update_enter_hook(handle, enter_hook)
            }
            FrontendRequest::UpdateLeaveHook(handle, leave_hook) => {
                self.update_leave_hook(handle, leave_hook)
            }
            FrontendRequest::SaveConfiguration => self.save_config(),
        }
    }

    fn save_release_shortcut(&mut self, keys: Vec<String>) -> Result<Vec<String>, String> {
        use input_event::scancode::{Linux, Windows};
        let keys = keys
            .into_iter()
            .map(|key| {
                serde_json::from_value::<Linux>(serde_json::Value::String(key))
                    .map_err(|_| "Unsupported shortcut key.".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let modifiers = [
            Linux::KeyLeftCtrl,
            Linux::KeyRightCtrl,
            Linux::KeyLeftAlt,
            Linux::KeyRightalt,
            Linux::KeyLeftShift,
            Linux::KeyRightShift,
            Linux::KeyLeftMeta,
            Linux::KeyRightmeta,
        ];
        if !(2..=5).contains(&keys.len())
            || !keys.iter().any(|key| modifiers.contains(key))
            || keys.iter().collect::<HashSet<_>>().len() != keys.len()
            || keys
                .iter()
                .any(|key| *key == Linux::KeyReserved || Windows::try_from(*key).is_err())
        {
            return Err(
                "Choose a shortcut with at least two distinct keys, including a modifier.".into(),
            );
        }
        self.config
            .save_release_bind(keys.clone())
            .map_err(|error| format!("Could not save shortcut: {error}"))?;
        self.capture.set_release_bind(keys.clone());
        log::info!("updated input recovery shortcut");
        Ok(keys.iter().map(|key| format!("{key:?}")).collect())
    }

    fn start_pairing(&mut self, id: u64, request: PairingRequest) {
        if self.pairing.is_some() || self.port == 0 {
            let error = if self.port == 0 {
                "set a nonzero Hopscot input port before pairing"
            } else {
                "a pairing operation is already in progress"
            };
            self.notify_frontend(FrontendEvent::PairingFinished {
                id,
                result: Err(error.to_owned()),
            });
            return;
        }
        let cancel = CancellationToken::new();
        self.pairing = Some((id, cancel.clone()));
        let tx = self.pairing_tx.clone();
        let cert = self.certificate.clone();
        let input_port = self.port;
        let resolution = self.local_display_size();
        tokio::task::spawn_local(async move {
            let hosting = matches!(request, PairingRequest::Host(_));
            log::info!("pairing request {id} started (host={hosting})");
            let persist = |peer| {
                let tx = tx.clone();
                async move {
                    let (reply, result) = tokio::sync::oneshot::channel();
                    tx.send(PairingUpdate::Persist {
                        id,
                        hosting,
                        peer,
                        reply,
                    })
                    .map_err(|_| "local service is shutting down".to_owned())?;
                    result
                        .await
                        .map_err(|_| "local service did not save the pairing".to_owned())?
                }
            };
            let result = match request {
                PairingRequest::Host(port) => {
                    pairing::host(
                        SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port),
                        cert,
                        input_port,
                        resolution,
                        cancel,
                        |code, address| {
                            let _ = tx.send(PairingUpdate::Code {
                                id,
                                code: code.to_owned(),
                                port: address.port(),
                            });
                        },
                        persist,
                    )
                    .await
                }
                PairingRequest::Join(address, code) => {
                    pairing::join(address, cert, input_port, resolution, code, cancel, persist)
                        .await
                }
            };
            let _ = tx.send(PairingUpdate::Finished {
                id,
                hosting,
                result,
            });
        });
    }

    async fn handle_pairing_update(&mut self, update: PairingUpdate) {
        match update {
            PairingUpdate::Code { id, code, port } => {
                if self
                    .pairing
                    .as_ref()
                    .is_some_and(|(active, cancel)| *active == id && !cancel.is_cancelled())
                {
                    if let Some(discovery) = self.discovery.as_mut() {
                        discovery.set_pairing(Some(port));
                    }
                    self.notify_frontend(FrontendEvent::PairingCode {
                        id,
                        code,
                        port,
                        ips: pairing::lan_addresses(),
                        seconds: pairing::LIFETIME.as_secs(),
                    });
                }
            }
            PairingUpdate::Persist {
                id,
                hosting,
                peer,
                reply,
            } => {
                let result = if self
                    .pairing
                    .as_ref()
                    .is_some_and(|(active, cancel)| *active == id && !cancel.is_cancelled())
                {
                    log::info!(
                        "authenticated pairing request {id}, saving peer {}",
                        peer.address
                    );
                    self.persist_pairing(peer, hosting).await.map(|_| ())
                } else {
                    Err("pairing was canceled".into())
                };
                if let Err(error) = &result {
                    log::warn!("pairing {id} save failed: {error}");
                }
                let _ = reply.send(result);
            }
            PairingUpdate::Finished {
                id,
                hosting,
                result,
            } => {
                let Some((active, cancel)) = &self.pairing else {
                    return;
                };
                if *active != id {
                    return;
                }
                let result = if cancel.is_cancelled()
                    && !matches!(result, Ok(_) | Err(pairing::PairError::SavedUnconfirmed))
                {
                    Err(pairing::PairError::Canceled)
                } else {
                    result
                };
                self.pairing = None;
                if let Some(discovery) = self.discovery.as_mut() {
                    discovery.set_pairing(None);
                }
                let result = match result {
                    Ok(peer) => self
                        .add_workspace_pair(&peer, hosting)
                        .map(|_| peer.address),
                    Err(error) => Err(error.to_string()),
                };
                match &result {
                    Ok(addr) => log::info!("pairing {id} completed with {addr}"),
                    Err(error) => log::warn!("pairing {id} failed: {error}"),
                }
                self.notify_frontend(FrontendEvent::PairingFinished { id, result });
            }
        }
    }

    async fn persist_pairing(
        &mut self,
        peer: PairedPeer,
        hosting: bool,
    ) -> Result<SocketAddr, String> {
        let mut keys = self.authorized_keys.read().expect("lock").clone();
        let mut policy = self.config.crossing_sync();
        let first_pairing = !keys.keys().any(|key| policy.has_pairing(key));
        policy.record_pairing(&peer.fingerprint, hosting);
        keys.entry(peer.fingerprint.clone())
            .or_insert_with(|| peer.address.ip().to_string());
        let mut clients = self.client_configs();
        let existing =
            self.resolve_client_by_fingerprint(&peer.fingerprint)
                .ok()
                .and_then(|handle| {
                    self.client_manager
                        .get_state(handle)
                        .map(|(config, state)| (handle, config, state))
                })
                .or_else(|| {
                    self.client_manager.get_client_states().into_iter().find(
                        |(_, config, state)| clipboard_address_matches(config, state, peer.address),
                    )
                });
        if let Some((handle, _, _)) = &existing {
            if self
                .clipboard_trust(*handle)
                .verified
                .is_some_and(|key| key != peer.fingerprint)
            {
                return Err("This address belongs to a different paired device. Remove that device before pairing again.".into());
            }
        }
        if let Some((_, config, _)) = &existing {
            for client in clients.iter_mut().filter(|client| {
                client.port == config.port
                    && client.hostname == config.hostname
                    && client.ips.len() == config.fix_ips.len()
                    && config.fix_ips.iter().all(|ip| client.ips.contains(ip))
            }) {
                client.device_info = peer.device_info.clone();
                client.paired_fingerprint = Some(peer.fingerprint.clone());
                client.ips.insert(peer.address.ip());
                client.port = peer.address.port();
            }
        }
        let preferred_edge = if hosting {
            Position::Right
        } else {
            Position::Left
        };
        let starting_edge = [
            preferred_edge,
            Position::Right,
            Position::Left,
            Position::Top,
            Position::Bottom,
        ]
        .into_iter()
        .find(|edge| {
            self.client_manager.client_at(*edge).is_none()
                && clients.iter().all(|client| client.pos != *edge)
        })
        .unwrap_or(preferred_edge);
        let new_client = existing.is_none().then(|| ConfigClient {
            hostname: Some(peer.address.ip().to_string()),
            device_info: peer.device_info.clone(),
            paired_fingerprint: Some(peer.fingerprint.clone()),
            ips: HashSet::from([peer.address.ip()]),
            port: peer.address.port(),
            pos: starting_edge,
            offset: 0.0,
            active: first_pairing && self.client_manager.client_at(starting_edge).is_none(),
            enter_hook: None,
            leave_hook: None,
        });
        clients.extend(new_client.iter().cloned());
        self.config
            .save_pairing(
                clients,
                keys.clone(),
                policy,
                Some((&peer.fingerprint, peer.address)),
                first_pairing,
            )
            .map_err(|error| format!("could not save the paired peer: {error}"))?;
        *self.authorized_keys.write().expect("lock") = keys.clone();
        self.reload_crossing_settings();
        self.reload_clipboard_settings();
        self.notify_frontend(FrontendEvent::AuthorizedUpdated(keys));
        if let Some(client) = new_client {
            let active = client.active;
            let handle = self.client_manager.add_with_config(ConfigClient {
                active: false,
                ..client
            });
            if active {
                self.activate_client(handle);
            }
            if let Some((config, state)) = self.client_manager.get_state(handle) {
                self.notify_frontend(FrontendEvent::Created(handle, config, state));
            }
        }
        if let Some((handle, mut config, state)) = existing {
            config.device_info = peer.device_info.clone();
            config.paired_fingerprint = Some(peer.fingerprint.clone());
            if !config.fix_ips.contains(&peer.address.ip()) {
                config.fix_ips.push(peer.address.ip());
            }
            config.port = peer.address.port();
            let pos = config.pos;
            self.client_manager.set_config(handle, config);
            if first_pairing && !state.active && self.client_manager.client_at(pos).is_none() {
                self.activate_client(handle);
                self.save_config();
            }
            self.broadcast_client(handle);
        }
        if first_pairing {
            if self.capture_error.is_some() {
                self.capture.reenable();
            }
            if self.emulation_error.is_some() {
                self.emulation.reenable();
            }
            self.file_transfer.enable_default_receiver(self.port).await;
        }
        self.refresh_network();
        Ok(peer.address)
    }

    fn add_manual_peer(
        &mut self,
        host: &str,
        port: u16,
    ) -> Result<(ClientHandle, ClientConfig, ClientState), String> {
        let host = host.trim();
        let ip = host.parse::<IpAddr>().ok();
        if port == 0 || (ip.is_none() && !valid_peer_hostname(host)) {
            return Err("Enter a hostname or IP address and a port from 1 to 65535.".into());
        }
        let mut clients = self.client_configs();
        if clients.iter().any(|client| {
            client.port == port
                && (client.hostname.as_deref().is_some_and(|name| {
                    name.trim_end_matches('.')
                        .eq_ignore_ascii_case(host.trim_end_matches('.'))
                        || ip.is_some_and(|ip| name.parse::<IpAddr>() == Ok(ip))
                }) || ip.is_some_and(|ip| client.ips.contains(&ip)))
        }) {
            return Err("A device already uses this address and port.".into());
        }
        let edge = [
            Position::Right,
            Position::Left,
            Position::Top,
            Position::Bottom,
        ]
        .into_iter()
        .find(|edge| clients.iter().all(|client| client.pos != *edge))
        .ok_or("All four screen edges already have a device.")?;
        let client = ConfigClient {
            hostname: Some(ip.map_or_else(|| host.to_owned(), |ip| ip.to_string())),
            device_info: None,
            paired_fingerprint: None,
            ips: ip.into_iter().collect(),
            port,
            pos: edge,
            offset: 0.0,
            active: false,
            enter_hook: None,
            leave_hook: None,
        };
        clients.push(client.clone());
        let keys = self.authorized_keys.read().expect("lock").clone();
        self.config
            .save_pairing(clients, keys, self.config.crossing_sync(), None, false)
            .map_err(|error| format!("Could not save the device: {error}"))?;
        let handle = self.client_manager.add_with_config(client);
        let (config, state) = self.client_manager.get_state(handle).expect("new client");
        self.notify_frontend(FrontendEvent::Created(
            handle,
            config.clone(),
            state.clone(),
        ));
        Ok((handle, config, state))
    }

    fn client_configs(&self) -> Vec<ConfigClient> {
        self.client_manager
            .clients()
            .into_iter()
            .map(|(c, s)| ConfigClient {
                ips: HashSet::from_iter(c.fix_ips),
                hostname: c.hostname,
                device_info: c.device_info,
                paired_fingerprint: c.paired_fingerprint,
                port: c.port,
                pos: c.pos,
                offset: c.offset,
                active: s.active,
                enter_hook: c.cmd,
                leave_hook: c.leave_cmd,
            })
            .collect()
    }

    fn save_config(&mut self) {
        self.config.set_clients(self.client_configs());
        let authorized_keys = self.authorized_keys.read().expect("lock").clone();
        self.config.set_authorized_keys(authorized_keys);
        if let Err(e) = self.config.write_back() {
            log::warn!("failed to write config: {e}");
        }
    }

    fn handle_config_change(&mut self) {
        self.workspace = self.config.workspace();
        for h in self.client_manager.registered_clients() {
            self.remove_client(h);
        }
        for c in self.config.clients() {
            let handle = self.client_manager.add_with_config(c);
            log::info!("added client {handle}");
            let (c, s) = self.client_manager.get_state(handle).unwrap();
            if s.active {
                self.client_manager.deactivate_client(handle);
                self.activate_client(handle);
            }
            self.notify_frontend(FrontendEvent::Created(handle, c, s));
        }
        let release_bind = self.config.release_bind();
        self.capture.set_release_bind(release_bind);
        let authorized_keys = self.config.authorized_fingerprints();
        self.authorized_keys
            .write()
            .unwrap()
            .clone_from(&authorized_keys);
        self.reload_crossing_settings();
        self.reload_clipboard_settings();
        self.restore_workspace();
        self.refresh_network();
        self.sync_frontend();
    }

    fn refresh_network(&mut self) {
        if let Some(discovery) = self.discovery.as_mut() {
            discovery.refresh(self.port);
            let hosts = discovery.pairing_addresses();
            if self.pairing_hosts != hosts {
                self.pairing_hosts = hosts;
                self.notify_frontend(FrontendEvent::PairingHosts(self.pairing_hosts.clone()));
            }
        }
        for (handle, config, _) in self.client_manager.get_client_states() {
            let peer = self
                .clipboard_trust(handle)
                .verified
                .filter(|fingerprint| {
                    self.resolve_client_by_fingerprint(fingerprint).ok() == Some(handle)
                })
                .map(|fingerprint| {
                    let addresses = self.discovery.as_ref().map_or_else(Vec::new, |discovery| {
                        discovery.addresses(&fingerprint, config.port)
                    });
                    (fingerprint, addresses)
                });
            self.client_manager.set_discovered(handle, peer);
            if let Some((config, state)) = self.client_manager.get_state(handle) {
                if self.network_states.get(&handle) != Some(&state) {
                    self.network_states.insert(handle, state.clone());
                    self.notify_frontend(FrontendEvent::State(handle, config, state));
                }
            }
        }
        let ready: Vec<_> = self
            .pending_layouts
            .iter()
            .filter(|(handle, pending)| {
                !self.layouts_in_flight.contains(handle) && pending.retry_at <= Instant::now()
            })
            .map(|(handle, _)| *handle)
            .collect();
        for handle in ready {
            self.send_pending_layout(handle);
        }
        self.replicate_workspace();
        self.refresh_profiles();
    }

    fn reload_transfer_peers(&self) {
        let policy = self.config.crossing_sync();
        let peers = self
            .authorized_keys
            .read()
            .expect("authorized keys")
            .keys()
            .filter(|fingerprint| policy.has_pairing(fingerprint))
            .cloned()
            .collect();
        self.file_transfer.set_peers(peers);
    }

    fn reload_crossing_settings(&self) {
        self.reload_transfer_peers();
        crate::design_sync::configure(
            self.config.crossing_settings(),
            self.config.crossing_sync(),
            self.authorized_keys.clone(),
        );
    }

    fn save_crossing_settings(
        &mut self,
        value: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let settings = serde_json::from_value::<input_emulation::CrossingSettings>(value)
            .map_err(|error| format!("Invalid crossing settings: {error}"))?
            .bounded();
        self.config
            .save_crossing_settings(settings)
            .map_err(|error| format!("Could not save crossing settings: {error}"))?;
        crate::design_sync::configure(
            Some(settings),
            self.config.crossing_sync(),
            self.authorized_keys.clone(),
        );
        serde_json::to_value(settings).map_err(|error| error.to_string())
    }

    fn local_display_size(&self) -> Option<(u32, u32)> {
        crate::display::primary_display_size().or(self.local_gui_screen_size)
    }

    fn peer_display_name(config: &ClientConfig) -> String {
        config
            .device_info
            .as_ref()
            .map(|info| info.hostname.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| config.hostname.clone().filter(|name| !name.is_empty()))
            .or_else(|| config.fix_ips.first().map(ToString::to_string))
            .unwrap_or_else(|| "Paired computer".into())
    }

    fn collect_peer_addrs(
        config: &ClientConfig,
        state: &ClientState,
        paired_addr: Option<SocketAddr>,
    ) -> Vec<SocketAddr> {
        let mut addrs = Vec::new();
        let mut push_unique = |addr: SocketAddr| {
            if !addrs.contains(&addr) {
                addrs.push(addr);
            }
        };
        if let Some(active) = state.active_addr {
            push_unique(SocketAddr::new(active.ip(), config.port));
            push_unique(active);
        }
        for ip in config
            .fix_ips
            .iter()
            .chain(state.dns_ips.iter())
            .chain(state.ips.iter())
        {
            push_unique(SocketAddr::new(*ip, config.port));
        }
        if let Some(addr) = paired_addr {
            push_unique(SocketAddr::new(addr.ip(), config.port));
            push_unique(addr);
        }
        addrs.sort_by_key(|addr| !crate::discovery::direct_link(*addr));
        addrs
    }

    fn resolve_paired_peer(
        &self,
        handle: ClientHandle,
    ) -> Option<(String, String, Vec<SocketAddr>)> {
        let (config, state) = self.client_manager.get_state(handle)?;
        let trust = self.clipboard_trust(handle);
        let fp = trust.verified?;
        let name = trust
            .candidates
            .iter()
            .find(|(k, _)| *k == fp)
            .map(|(_, n)| n.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| Self::peer_display_name(&config));
        let paired_addr = self
            .config
            .clipboard_pairings()
            .into_iter()
            .flatten()
            .find(|(_, key)| **key == fp)
            .and_then(|(addr, _)| addr.parse::<SocketAddr>().ok());
        let addrs = Self::collect_peer_addrs(&config, &state, paired_addr);
        Some((fp, name, addrs))
    }

    fn resolve_client_by_fingerprint(&self, fingerprint: &str) -> Result<ClientHandle, String> {
        if !self
            .authorized_keys
            .read()
            .expect("lock")
            .contains_key(fingerprint)
        {
            return Err("Peer certificate is not authorized.".into());
        }
        if !self.config.crossing_sync().has_pairing(fingerprint) {
            return Err("Peer has no active code pairing.".into());
        }
        let explicit: Vec<_> = self
            .client_manager
            .get_client_states()
            .into_iter()
            .filter(|(_, config, _)| config.paired_fingerprint.as_deref() == Some(fingerprint))
            .map(|(handle, _, _)| handle)
            .collect();
        if explicit.len() == 1 {
            return Ok(explicit[0]);
        }
        if explicit.len() > 1 {
            return Err("Duplicate device identity in configuration.".into());
        }
        let paired_addrs: Vec<SocketAddr> = self
            .config
            .clipboard_pairings()
            .into_iter()
            .flatten()
            .filter(|(_, key)| **key == fingerprint)
            .filter_map(|(addr, _)| addr.parse::<SocketAddr>().ok())
            .collect();
        let mut matches = Vec::new();
        for (handle, config, state) in self.client_manager.get_client_states() {
            if config.paired_fingerprint.is_none()
                && paired_addrs
                    .iter()
                    .any(|addr| clipboard_address_matches(&config, &state, *addr))
            {
                matches.push(handle);
            }
        }
        if matches.len() == 1 {
            Ok(matches[0])
        } else if matches.is_empty() {
            Err("No configured device matches that pairing.".into())
        } else {
            Err("Multiple configured devices match that pairing.".into())
        }
    }

    fn resolve_addrs_for_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Option<(String, Vec<SocketAddr>)> {
        let handle = self.resolve_client_by_fingerprint(fingerprint).ok()?;
        let (_, name, addrs) = self.resolve_paired_peer(handle)?;
        Some((name, addrs))
    }

    fn try_save_config(&mut self) -> Result<(), String> {
        self.config.set_clients(self.client_configs());
        let authorized_keys = self.authorized_keys.read().expect("lock").clone();
        self.config.set_authorized_keys(authorized_keys);
        self.config
            .write_back()
            .map_err(|error| format!("Could not save configuration: {error}"))
    }

    fn apply_local_layout(
        &mut self,
        handle: ClientHandle,
        pos: Position,
        offset: f32,
    ) -> Result<Option<String>, String> {
        if !offset.is_finite() || !(-1.0..=1.0).contains(&offset) {
            return Err("Alignment offset must be finite and within -1.0..=1.0.".into());
        }
        let Some((prev_config, prev_state)) = self.client_manager.get_state(handle) else {
            return Err("Selected device no longer exists.".into());
        };
        let displaced_handle = if prev_state.active {
            self.client_manager
                .client_at(pos)
                .filter(|other| *other != handle)
        } else {
            None
        };
        let displaced_name = displaced_handle.and_then(|other| {
            self.client_manager
                .get_state(other)
                .map(|(cfg, _)| Self::peer_display_name(&cfg))
        });

        self.client_manager.set_offset(handle, offset);
        let pos_changed = self.client_manager.set_pos(handle, pos);
        if let Err(err) = self.try_save_config() {
            self.client_manager.set_offset(handle, prev_config.offset);
            self.client_manager.set_pos(handle, prev_config.pos);
            return Err(err);
        }

        if pos_changed {
            self.deactivate_client(handle);
            self.activate_client(handle);
        }
        self.broadcast_client(handle);
        Ok(displaced_name)
    }

    fn spawn_layout_sync(&mut self, handle: ClientHandle, edge: Position, offset: f32) {
        let Some((fingerprint, _, _)) = self.resolve_paired_peer(handle) else {
            self.notify_frontend(FrontendEvent::LayoutSync {
                handle,
                outcome: lan_mouse_ipc::LayoutSyncOutcome::NotPaired,
            });
            return;
        };
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.pending_layouts.insert(
            handle,
            PendingLayout {
                fingerprint,
                edge,
                offset,
                revision: self.layout_revision,
                retry_at: Instant::now(),
                failed_once: false,
            },
        );
        self.send_pending_layout(handle);
    }

    fn send_pending_layout(&mut self, handle: ClientHandle) {
        if self.layouts_in_flight.contains(&handle) {
            return;
        }
        let Some(pending) = self.pending_layouts.get(&handle) else {
            return;
        };
        let Some((fingerprint, name, addrs)) = self
            .resolve_paired_peer(handle)
            .filter(|(key, _, _)| *key == pending.fingerprint)
        else {
            self.pending_layouts.remove(&handle);
            return;
        };
        let (edge, offset, revision) = (pending.edge, pending.offset, pending.revision);
        self.layouts_in_flight.insert(handle);
        let screen_size = self.local_display_size();
        let cert = self.certificate.clone();
        let tx = self.control_reply_tx.clone();
        tokio::task::spawn_local(async move {
            let outcome = match crate::peer_control::send_request(
                &addrs,
                &fingerprint,
                &name,
                &cert,
                &crate::peer_control::ControlRequest::SetLayout {
                    edge,
                    offset,
                    screen_size,
                },
            )
            .await
            {
                crate::peer_control::SendOutcome::Response(
                    crate::peer_control::ControlResponse::LayoutResult {
                        ok: true,
                        displaced,
                        ..
                    },
                ) => lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced },
                crate::peer_control::SendOutcome::Response(
                    crate::peer_control::ControlResponse::LayoutResult {
                        ok: false, error, ..
                    },
                ) => lan_mouse_ipc::LayoutSyncOutcome::Rejected(
                    error.unwrap_or_else(|| "Peer rejected the layout update.".into()),
                ),
                crate::peer_control::SendOutcome::Response(_) => {
                    lan_mouse_ipc::LayoutSyncOutcome::PeerUnsupported
                }
                crate::peer_control::SendOutcome::PeerOffline => {
                    lan_mouse_ipc::LayoutSyncOutcome::PeerOffline
                }
                crate::peer_control::SendOutcome::AuthenticationFailed => {
                    lan_mouse_ipc::LayoutSyncOutcome::Rejected(
                        "The peer certificate does not match this pairing. Verify the peer before pairing again.".into(),
                    )
                }
                crate::peer_control::SendOutcome::PeerUnsupported => {
                    lan_mouse_ipc::LayoutSyncOutcome::PeerUnsupported
                }
                crate::peer_control::SendOutcome::TimedOut => {
                    lan_mouse_ipc::LayoutSyncOutcome::TimedOut
                }
            };
            let _ = tx.send(OutboundControlReply::LayoutSync {
                handle,
                revision,
                outcome,
            });
        });
    }

    fn save_crossing_sync(
        &mut self,
        value: serde_json::Value,
        handle: Option<ClientHandle>,
        approve: bool,
        sync_now: bool,
    ) -> Result<serde_json::Value, String> {
        let settings = serde_json::from_value::<input_emulation::CrossingSettings>(value)
            .map_err(|error| format!("Invalid crossing settings: {error}"))?
            .bounded();
        let mut policy = self.config.crossing_sync();
        let selected_peer = handle.and_then(|h| self.resolve_paired_peer(h));
        if let Some((fp, _, _)) = &selected_peer {
            policy.approve_peer(fp, approve);
        }
        self.config
            .save_crossing_state(settings, policy.clone())
            .map_err(|error| format!("Could not save crossing settings: {error}"))?;
        crate::design_sync::configure(Some(settings), policy.clone(), self.authorized_keys.clone());

        if sync_now && settings.mode == input_emulation::CrossingMode::Shared {
            if let Some((fp, _, _)) = &selected_peer {
                match policy.role_for(fp) {
                    Some(crate::design_sync::PeerRole::Follower) => {
                        self.spawn_crossing_push(fp);
                        // Also push updated host settings to all other approved followers.
                        let others: Vec<String> = policy
                            .share_with
                            .iter()
                            .filter(|other| *other != fp)
                            .cloned()
                            .collect();
                        for other_fp in others {
                            self.spawn_crossing_push(&other_fp);
                        }
                    }
                    Some(crate::design_sync::PeerRole::Owner) if approve => {
                        self.spawn_crossing_fetch(fp);
                    }
                    _ => {}
                }
            } else {
                // No specific peer selected on host: sync to all approved followers.
                for follower_fp in policy.share_with.clone() {
                    self.spawn_crossing_push(&follower_fp);
                }
            }
        }

        serde_json::to_value(settings).map_err(|error| error.to_string())
    }

    fn spawn_crossing_push(&mut self, fingerprint: &str) {
        let Ok(preset_toml) = crate::design_sync::export_preset_for_peer(fingerprint) else {
            return;
        };
        let Some((name, addrs)) = self.resolve_addrs_for_fingerprint(fingerprint) else {
            self.crossing_transfer.insert(
                fingerprint.to_owned(),
                (
                    lan_mouse_ipc::CrossingTransferState::PeerOffline,
                    Some("Device address is unavailable.".into()),
                ),
            );
            return;
        };
        let fp = fingerprint.to_owned();
        let cert = self.certificate.clone();
        let tx = self.control_reply_tx.clone();
        tokio::task::spawn_local(async move {
            let outcome = crate::peer_control::send_request(
                &addrs,
                &fp,
                &name,
                &cert,
                &crate::peer_control::ControlRequest::PushCrossingPreset { preset_toml },
            )
            .await;
            let _ = tx.send(OutboundControlReply::CrossingPush {
                fingerprint: fp,
                outcome,
            });
        });
    }

    fn spawn_crossing_fetch(&mut self, fingerprint: &str) {
        let Some((name, addrs)) = self.resolve_addrs_for_fingerprint(fingerprint) else {
            self.crossing_transfer.insert(
                fingerprint.to_owned(),
                (
                    lan_mouse_ipc::CrossingTransferState::PeerOffline,
                    Some("Owner device address is unavailable.".into()),
                ),
            );
            return;
        };
        let fp = fingerprint.to_owned();
        let cert = self.certificate.clone();
        let tx = self.control_reply_tx.clone();
        tokio::task::spawn_local(async move {
            let outcome = crate::peer_control::send_request(
                &addrs,
                &fp,
                &name,
                &cert,
                &crate::peer_control::ControlRequest::FetchCrossingPreset,
            )
            .await;
            let _ = tx.send(OutboundControlReply::CrossingFetch {
                fingerprint: fp,
                outcome,
            });
        });
    }

    fn crossing_sync_snapshot(
        &self,
        handle: Option<ClientHandle>,
    ) -> lan_mouse_ipc::CrossingSyncSnapshot {
        let policy = self.config.crossing_sync();
        let effective_shared = crate::design_sync::received_preset()
            .and_then(|preset| serde_json::to_value(preset).ok());
        let selected = handle.map(|h| {
            let config_name = self
                .client_manager
                .get_state(h)
                .map(|(c, _)| Self::peer_display_name(&c))
                .unwrap_or_else(|| "Selected computer".into());
            let Some((fp, name, _)) = self.resolve_paired_peer(h) else {
                return lan_mouse_ipc::CrossingSyncPeerState {
                    handle: h,
                    name: config_name,
                    fingerprint: String::new(),
                    role: lan_mouse_ipc::CrossingSyncRole::None,
                    approved: false,
                    transfer: lan_mouse_ipc::CrossingTransferState::Unpaired,
                    detail: Some("Pair with a code to share crossing animations.".into()),
                };
            };
            let role = match policy.role_for(&fp) {
                Some(crate::design_sync::PeerRole::Owner) => lan_mouse_ipc::CrossingSyncRole::Owner,
                Some(crate::design_sync::PeerRole::Follower) => {
                    lan_mouse_ipc::CrossingSyncRole::Follower
                }
                None => lan_mouse_ipc::CrossingSyncRole::None,
            };
            let approved = policy.is_approved_for(&fp);
            let (transfer, detail) = if !approved {
                (
                    lan_mouse_ipc::CrossingTransferState::NeedsApproval,
                    Some("Local approval is off for this paired device.".into()),
                )
            } else if let Some((state, msg)) = self.crossing_transfer.get(&fp) {
                (*state, msg.clone())
            } else if role == lan_mouse_ipc::CrossingSyncRole::Owner && effective_shared.is_some() {
                (
                    lan_mouse_ipc::CrossingTransferState::Synced,
                    Some("Received Shared preset from pairing host.".into()),
                )
            } else {
                (
                    lan_mouse_ipc::CrossingTransferState::WaitingForOwner,
                    Some(match role {
                        lan_mouse_ipc::CrossingSyncRole::Follower => {
                            "Approved locally; click Apply & Sync to push to this computer.".into()
                        }
                        lan_mouse_ipc::CrossingSyncRole::Owner => {
                            "Approved locally; waiting for the pairing host to share.".into()
                        }
                        lan_mouse_ipc::CrossingSyncRole::None => String::new(),
                    }),
                )
            };
            lan_mouse_ipc::CrossingSyncPeerState {
                handle: h,
                name,
                fingerprint: fp,
                role,
                approved,
                transfer,
                detail,
            }
        });
        lan_mouse_ipc::CrossingSyncSnapshot {
            selected,
            effective_shared,
        }
    }

    fn handle_inbound_control(&mut self, control: crate::peer_control::InboundControl) {
        let crate::peer_control::InboundControl {
            fingerprint,
            request,
            reply,
        } = control;
        let response = match request {
            crate::peer_control::ControlRequest::WorkspaceRecord(record) => {
                let result = self.receive_workspace_record(&fingerprint, record);
                crate::peer_control::ControlResponse::WorkspaceAck {
                    ok: result.is_ok(),
                    error: result.err(),
                }
            }
            crate::peer_control::ControlRequest::GetDeviceInfo => {
                if self.resolve_client_by_fingerprint(&fingerprint).is_ok() {
                    let mut info = crate::pairing::local_device_info();
                    info.resolution = self.local_display_size();
                    crate::peer_control::ControlResponse::DeviceInfo(info)
                } else {
                    crate::peer_control::ControlResponse::UnsupportedVersion
                }
            }
            crate::peer_control::ControlRequest::SetLayout {
                edge,
                offset,
                screen_size,
            } => {
                if !offset.is_finite() || !(-1.0..=1.0).contains(&offset) {
                    crate::peer_control::ControlResponse::LayoutResult {
                        ok: false,
                        displaced: None,
                        error: Some("Out-of-bounds offset.".into()),
                    }
                } else {
                    match self.resolve_client_by_fingerprint(&fingerprint) {
                        Ok(handle) => {
                            let target_edge = edge.opposite();
                            let target_offset = crate::display::mirror_offset(
                                edge,
                                offset,
                                screen_size,
                                self.local_display_size(),
                            );
                            match self.apply_local_layout(handle, target_edge, target_offset) {
                                Ok(displaced) => {
                                    self.pending_layouts.remove(&handle);
                                    self.notify_frontend(FrontendEvent::LayoutSync {
                                        handle,
                                        outcome: lan_mouse_ipc::LayoutSyncOutcome::Synced {
                                            displaced: displaced.clone(),
                                        },
                                    });
                                    crate::peer_control::ControlResponse::LayoutResult {
                                        ok: true,
                                        displaced,
                                        error: None,
                                    }
                                }
                                Err(err) => crate::peer_control::ControlResponse::LayoutResult {
                                    ok: false,
                                    displaced: None,
                                    error: Some(err),
                                },
                            }
                        }
                        Err(err) => crate::peer_control::ControlResponse::LayoutResult {
                            ok: false,
                            displaced: None,
                            error: Some(err),
                        },
                    }
                }
            }
            crate::peer_control::ControlRequest::PushCrossingPreset { preset_toml } => {
                match crate::design_sync::apply_received_preset(&fingerprint, &preset_toml) {
                    Ok(()) => {
                        self.crossing_transfer.insert(
                            fingerprint,
                            (
                                lan_mouse_ipc::CrossingTransferState::Synced,
                                Some("Synced from pairing host.".into()),
                            ),
                        );
                        let snapshot = self.crossing_sync_snapshot(self.crossing_selected_handle);
                        self.notify_frontend(FrontendEvent::CrossingSyncState(snapshot));
                        crate::peer_control::ControlResponse::CrossingPushResult {
                            ok: true,
                            error: None,
                        }
                    }
                    Err(err) => crate::peer_control::ControlResponse::CrossingPushResult {
                        ok: false,
                        error: Some(err),
                    },
                }
            }
            crate::peer_control::ControlRequest::FetchCrossingPreset => {
                match crate::design_sync::export_preset_for_peer(&fingerprint) {
                    Ok(preset_toml) => crate::peer_control::ControlResponse::CrossingFetchResult {
                        ok: true,
                        preset_toml: Some(preset_toml),
                        error: None,
                    },
                    Err(err) => crate::peer_control::ControlResponse::CrossingFetchResult {
                        ok: false,
                        preset_toml: None,
                        error: Some(err),
                    },
                }
            }
        };
        let _ = reply.send(response);
    }

    fn handle_outbound_control_reply(&mut self, reply: OutboundControlReply) {
        match reply {
            OutboundControlReply::WorkspaceReplicated {
                target,
                acknowledged,
                failed,
            } => {
                self.workspace_in_flight.remove(&target);
                let acks = self.workspace_acks.entry(target.clone()).or_default();
                for (key, revision) in acknowledged {
                    acks.insert(key, revision);
                }
                if failed {
                    self.workspace_retry
                        .insert(target.clone(), Instant::now() + Duration::from_secs(5));
                } else {
                    self.workspace_retry.remove(&target);
                }
                self.finish_workspace_layouts(failed.then_some(target.as_str()));
                self.broadcast_workspace();
            }
            OutboundControlReply::PeerProfile {
                fingerprint,
                outcome,
            } => {
                if let Ok(handle) = self.resolve_client_by_fingerprint(&fingerprint) {
                    let reachable = matches!(
                        outcome,
                        crate::peer_control::SendOutcome::Response(
                            crate::peer_control::ControlResponse::DeviceInfo(_)
                        )
                    );
                    self.client_manager.set_peer_reachable(handle, reachable);
                    if let crate::peer_control::SendOutcome::Response(
                        crate::peer_control::ControlResponse::DeviceInfo(info),
                    ) = outcome
                    {
                        let old = self.workspace.clone();
                        if self
                            .workspace
                            .refresh_profile(
                                &fingerprint,
                                info.clone(),
                                None,
                                &self.public_key_fingerprint,
                            )
                            .unwrap_or(false)
                        {
                            if let Err(error) = self.apply_workspace_state() {
                                self.workspace = old;
                                log::warn!("could not sync peer profile: {error}");
                            }
                        } else if let Some((mut config, _)) = self.client_manager.get_state(handle)
                        {
                            if config.device_info.as_ref() != Some(&info) {
                                config.device_info = Some(info);
                                self.client_manager.set_config(handle, config);
                                self.save_config();
                            }
                        }
                    }
                    self.broadcast_client(handle);
                }
            }
            OutboundControlReply::LayoutSync {
                handle,
                revision,
                outcome,
            } => {
                self.layouts_in_flight.remove(&handle);
                let Some(pending) = self.pending_layouts.get_mut(&handle) else {
                    return;
                };
                if pending.revision != revision {
                    self.send_pending_layout(handle);
                    return;
                }
                let retry = matches!(
                    outcome,
                    lan_mouse_ipc::LayoutSyncOutcome::PeerOffline
                        | lan_mouse_ipc::LayoutSyncOutcome::TimedOut
                );
                let notify = !retry || !pending.failed_once;
                if retry {
                    pending.failed_once = true;
                    pending.retry_at = Instant::now() + Duration::from_secs(8);
                } else {
                    self.pending_layouts.remove(&handle);
                }
                if notify {
                    self.notify_frontend(FrontendEvent::LayoutSync { handle, outcome });
                }
            }
            OutboundControlReply::CrossingPush {
                fingerprint,
                outcome,
            } => {
                let entry = match outcome {
                    crate::peer_control::SendOutcome::Response(
                        crate::peer_control::ControlResponse::CrossingPushResult {
                            ok: true, ..
                        },
                    ) => (
                        lan_mouse_ipc::CrossingTransferState::Synced,
                        Some("Preset pushed to connected peer.".into()),
                    ),
                    crate::peer_control::SendOutcome::Response(
                        crate::peer_control::ControlResponse::CrossingPushResult {
                            ok: false,
                            error,
                        },
                    ) => (
                        lan_mouse_ipc::CrossingTransferState::WaitingForOwner,
                        Some(error.unwrap_or_else(|| {
                            "Waiting for peer to enable Shared mode & approve this host.".into()
                        })),
                    ),
                    crate::peer_control::SendOutcome::PeerOffline => (
                        lan_mouse_ipc::CrossingTransferState::PeerOffline,
                        Some("Peer is offline or unreachable.".into()),
                    ),
                    crate::peer_control::SendOutcome::AuthenticationFailed => (
                        lan_mouse_ipc::CrossingTransferState::Unpaired,
                        Some("Peer certificate does not match the pairing.".into()),
                    ),
                    crate::peer_control::SendOutcome::PeerUnsupported
                    | crate::peer_control::SendOutcome::Response(_) => (
                        lan_mouse_ipc::CrossingTransferState::PeerUnsupported,
                        Some("Peer is running an older build without control sync.".into()),
                    ),
                    crate::peer_control::SendOutcome::TimedOut => (
                        lan_mouse_ipc::CrossingTransferState::PeerOffline,
                        Some("Timed out waiting for peer confirmation.".into()),
                    ),
                };
                self.crossing_transfer.insert(fingerprint, entry);
                let snapshot = self.crossing_sync_snapshot(self.crossing_selected_handle);
                self.notify_frontend(FrontendEvent::CrossingSyncState(snapshot));
            }
            OutboundControlReply::CrossingFetch {
                fingerprint,
                outcome,
            } => {
                let entry = match outcome {
                    crate::peer_control::SendOutcome::Response(
                        crate::peer_control::ControlResponse::CrossingFetchResult {
                            ok: true,
                            preset_toml: Some(toml),
                            ..
                        },
                    ) => match crate::design_sync::apply_received_preset(&fingerprint, &toml) {
                        Ok(()) => (
                            lan_mouse_ipc::CrossingTransferState::Synced,
                            Some("Received Shared preset from pairing host.".into()),
                        ),
                        Err(err) => (
                            lan_mouse_ipc::CrossingTransferState::WaitingForOwner,
                            Some(err),
                        ),
                    },
                    crate::peer_control::SendOutcome::Response(
                        crate::peer_control::ControlResponse::CrossingFetchResult { error, .. },
                    ) => (
                        lan_mouse_ipc::CrossingTransferState::WaitingForOwner,
                        Some(error.unwrap_or_else(|| {
                            "Waiting for the pairing host to approve sharing.".into()
                        })),
                    ),
                    crate::peer_control::SendOutcome::PeerOffline => (
                        lan_mouse_ipc::CrossingTransferState::PeerOffline,
                        Some("Pairing host is offline or unreachable.".into()),
                    ),
                    crate::peer_control::SendOutcome::AuthenticationFailed => (
                        lan_mouse_ipc::CrossingTransferState::Unpaired,
                        Some("Host certificate does not match the pairing.".into()),
                    ),
                    crate::peer_control::SendOutcome::PeerUnsupported
                    | crate::peer_control::SendOutcome::Response(_) => (
                        lan_mouse_ipc::CrossingTransferState::PeerUnsupported,
                        Some("Pairing host is running an older build without control sync.".into()),
                    ),
                    crate::peer_control::SendOutcome::TimedOut => (
                        lan_mouse_ipc::CrossingTransferState::PeerOffline,
                        Some("Timed out contacting pairing host.".into()),
                    ),
                };
                self.crossing_transfer.insert(fingerprint, entry);
                let snapshot = self.crossing_sync_snapshot(self.crossing_selected_handle);
                self.notify_frontend(FrontendEvent::CrossingSyncState(snapshot));
            }
        }
    }

    fn reload_clipboard_settings(&self) {
        let peer = self
            .config
            .clipboard_peer()
            .filter(|peer| self.config.crossing_sync().has_pairing(&peer.fingerprint));
        self.clipboard.configure(peer);
    }

    fn clipboard_trust(&self, handle: ClientHandle) -> lan_mouse_ipc::ClipboardTrust {
        let policy = self.config.crossing_sync();
        let mut candidates: Vec<_> = self
            .authorized_keys
            .read()
            .expect("lock")
            .iter()
            .filter(|(key, _)| policy.has_pairing(key))
            .map(|(key, name)| (key.clone(), name.clone()))
            .collect();
        candidates.sort_by(|(a_key, a_name), (b_key, b_name)| {
            a_name.cmp(b_name).then_with(|| a_key.cmp(b_key))
        });
        let selected = self.client_manager.get_state(handle);
        let matches_selected = |addr| {
            selected
                .as_ref()
                .is_some_and(|(config, state)| clipboard_address_matches(config, state, addr))
        };
        let configured = self
            .config
            .clipboard_peer()
            .filter(|peer| candidates.iter().any(|(key, _)| *key == peer.fingerprint));
        let configured_here = configured.as_ref().is_some_and(|peer| {
            selected
                .as_ref()
                .and_then(|(config, _)| config.paired_fingerprint.as_ref())
                .map_or_else(
                    || matches_selected(peer.address),
                    |key| *key == peer.fingerprint,
                )
        });
        let verified = if let Some(fingerprint) = selected
            .as_ref()
            .and_then(|(config, _)| config.paired_fingerprint.clone())
        {
            candidates
                .iter()
                .any(|(key, _)| *key == fingerprint)
                .then_some(fingerprint)
        } else {
            let mut keys = self
                .config
                .clipboard_pairings()
                .into_iter()
                .flatten()
                .filter(|(address, key)| {
                    address.parse().is_ok_and(matches_selected)
                        && candidates.iter().any(|(candidate, _)| candidate == *key)
                })
                .map(|(_, key)| key);
            keys.next()
                .filter(|first| keys.all(|key| key == *first))
                .cloned()
        };
        lan_mouse_ipc::ClipboardTrust {
            handle,
            verified,
            configured: configured.is_some(),
            configured_here,
            configured_fingerprint: configured
                .filter(|_| configured_here)
                .map(|peer| peer.fingerprint),
            candidates,
        }
    }

    fn set_clipboard_peer(
        &mut self,
        peer: Option<(String, SocketAddr)>,
    ) -> Result<lan_mouse_ipc::ClipboardStatus, String> {
        let peer = if let Some((fingerprint, address)) = peer {
            let fingerprint = fingerprint.to_ascii_lowercase();
            if !self.config.crossing_sync().has_pairing(&fingerprint)
                || !self
                    .authorized_keys
                    .read()
                    .expect("lock")
                    .contains_key(&fingerprint)
            {
                return Err(
                    "clipboard requires the certificate fingerprint of a code-paired device".into(),
                );
            }
            let handle = self.resolve_client_by_fingerprint(&fingerprint)?;
            let (config, state) = self
                .client_manager
                .get_state(handle)
                .ok_or("Selected peer no longer exists.")?;
            if config.port != address.port()
                || !state.ips.contains(&address.ip()) && !config.fix_ips.contains(&address.ip())
            {
                return Err(
                    "Clipboard requires a known address and port of the chosen paired device."
                        .into(),
                );
            }
            Some(crate::clipboard::Peer {
                fingerprint,
                address,
            })
        } else {
            None
        };
        self.config
            .save_clipboard_peer(peer)
            .map_err(|error| format!("could not save clipboard preference: {error}"))?;
        self.reload_clipboard_settings();
        Ok(self.clipboard.status())
    }

    async fn handle_frontend_pending(&mut self) {
        while let Some(event) = self.pending_frontend_events.pop_front() {
            self.frontend_listener.broadcast(event).await;
        }
    }

    fn handle_emulation_event(&mut self, event: EmulationEvent) {
        match event {
            EmulationEvent::ConnectionAttempt { fingerprint } => {
                self.notify_frontend(FrontendEvent::ConnectionAttempt { fingerprint });
            }
            EmulationEvent::Entered {
                addr,
                pos,
                fraction,
                fingerprint,
            } => {
                self.notify_crossing(pos, fraction, true);
                // check if already registered
                if !self.incoming_conns.contains(&addr) {
                    self.add_incoming(addr, pos, fingerprint.clone());
                    self.notify_frontend(FrontendEvent::DeviceEntered {
                        fingerprint,
                        addr,
                        pos,
                    });
                } else {
                    self.update_incoming(addr, pos, fingerprint);
                }
                self.uipi_escape.clear(addr);
                if self.incoming_controlling.insert(addr) {
                    self.capture.incoming_entered(pos);
                }
            }
            EmulationEvent::Left { addr } => {
                if let Some(pos) = self
                    .incoming_conn_info
                    .values()
                    .find(|info| info.addr == addr)
                    .map(|info| info.pos)
                {
                    self.notify_crossing(pos, None, false);
                }
                self.uipi_escape.clear(addr);
                if self.incoming_controlling.remove(&addr) {
                    if let Some(pos) = self
                        .incoming_conn_info
                        .values()
                        .find(|i| i.addr == addr)
                        .map(|i| i.pos)
                    {
                        self.capture.incoming_left(pos);
                    }
                }
            }
            EmulationEvent::Disconnected { addr } => {
                self.uipi_escape.clear(addr);
                if self.incoming_controlling.remove(&addr) {
                    if let Some(pos) = self
                        .incoming_conn_info
                        .values()
                        .find(|i| i.addr == addr)
                        .map(|i| i.pos)
                    {
                        self.capture.incoming_left(pos);
                    }
                }
                if let Some(addr) = self.remove_incoming(addr) {
                    self.notify_frontend(FrontendEvent::IncomingDisconnected(addr));
                }
            }
            EmulationEvent::PortChanged(port) => match port {
                Ok(port) => {
                    self.port = port;
                    self.file_transfer.disable();
                    let (receiver, transfers) = self.file_transfer.state();
                    self.transfer_updates.borrow_and_update();
                    self.notify_frontend(FrontendEvent::TransferUpdated {
                        receiver,
                        transfers,
                    });
                    self.save_input_port();
                }
                Err(e) => self
                    .notify_frontend(FrontendEvent::PortChanged(self.port, Some(format!("{e}")))),
            },
            EmulationEvent::EmulationDisabled => {
                self.emulation_status = Status::Disabled;
                self.notify_frontend(FrontendEvent::EmulationStatus(self.emulation_status));
            }
            EmulationEvent::EmulationFailed(error) => {
                self.emulation_status = Status::Disabled;
                self.emulation_error = Some(error.clone());
                self.notify_frontend(FrontendEvent::EmulationStatus(self.emulation_status));
                self.notify_frontend(FrontendEvent::InputBackendError {
                    capture: false,
                    error: Some(error),
                });
            }
            EmulationEvent::EmulationEnabled => {
                self.emulation_error = None;
                self.notify_frontend(FrontendEvent::InputBackendError {
                    capture: false,
                    error: None,
                });
                self.emulation_status = Status::Enabled;
                self.notify_frontend(FrontendEvent::EmulationStatus(self.emulation_status));
            }
            EmulationEvent::ReleaseNotify => self.capture.release(),
            EmulationEvent::Connected { addr, fingerprint } => {
                self.notify_frontend(FrontendEvent::DeviceConnected { addr, fingerprint });
            }
            EmulationEvent::MotionResumed { addr } => {
                self.uipi_escape.clear(addr);
            }
            EmulationEvent::MotionRefused { addr, dx, dy } => {
                if !self.incoming_controlling.contains(&addr) {
                    return;
                }
                let Some(pos) = self
                    .incoming_conn_info
                    .values()
                    .find(|i| i.addr == addr)
                    .map(|i| i.pos)
                else {
                    return;
                };
                if self
                    .uipi_escape
                    .record_refused(addr, pos, dx, dy, Instant::now())
                {
                    log::info!(
                        "releasing control back to {addr} ({pos}) after UIPI-blocked edge swipe"
                    );
                    self.incoming_controlling.remove(&addr);
                    self.capture.incoming_left(pos);
                    #[cfg(windows)]
                    let fraction = input_emulation::position_at_edge(emulation_edge(pos));
                    #[cfg(not(windows))]
                    let fraction = None;
                    input_emulation::show_crossing(emulation_edge(pos), fraction, true);
                    self.emulation.send_leave_event(addr, fraction);
                }
            }
            EmulationEvent::PeerHello { addr, commit } => {
                // Map the peer's source addr back to its client handle
                // and stamp the commit. Skip if we don't have an
                // outgoing client configured for this peer (incoming-
                // only setup) — there's nowhere to display the version
                // in that case anyway.
                if let Some(handle) = self.client_manager.get_client(addr) {
                    self.client_manager.set_peer_commit(handle, Some(commit));
                    self.broadcast_client(handle);
                }
            }
        }
    }

    fn handle_capture_event(&mut self, event: ICaptureEvent) {
        match event {
            ICaptureEvent::CaptureBegin(handle, fraction) => {
                // we entered the capture zone for an incoming connection
                // => notify it that its capture should be released
                if let Some(incoming) = self.incoming_conn_info.get(&handle) {
                    let was_controlling = self.incoming_controlling.remove(&incoming.addr);
                    let fraction = fraction.filter(|_| was_controlling);
                    if was_controlling {
                        input_emulation::show_crossing(
                            emulation_edge(incoming.pos),
                            fraction,
                            true,
                        );
                    }
                    self.emulation.send_leave_event(incoming.addr, fraction);
                }
            }
            ICaptureEvent::CaptureDisabled => {
                self.capture_status = Status::Disabled;
                self.notify_frontend(FrontendEvent::CaptureStatus(self.capture_status));
            }
            ICaptureEvent::CaptureFailed(error) => {
                self.capture_status = Status::Disabled;
                self.capture_error = Some(error.clone());
                self.notify_frontend(FrontendEvent::CaptureStatus(self.capture_status));
                self.notify_frontend(FrontendEvent::InputBackendError {
                    capture: true,
                    error: Some(error),
                });
            }
            ICaptureEvent::CaptureEnabled => {
                self.capture_error = None;
                self.notify_frontend(FrontendEvent::InputBackendError {
                    capture: true,
                    error: None,
                });
                self.capture_status = Status::Enabled;
                self.notify_frontend(FrontendEvent::CaptureStatus(self.capture_status));
            }
            ICaptureEvent::ClientEntered(handle, fraction) => {
                log::info!("entering client {handle} ...");
                if let Some((config, _)) = self.client_manager.get_state(handle) {
                    self.notify_crossing(config.pos, fraction, true);
                }
                self.spawn_hook_command(handle, HookKind::Enter);
            }
            ICaptureEvent::ClientCrossed(pos, fraction) => {
                input_emulation::show_crossing(capture_edge(pos), fraction, true);
            }
            ICaptureEvent::ClientReturned(pos, fraction) => {
                input_emulation::show_crossing(capture_edge(pos), Some(fraction), false);
            }
            ICaptureEvent::ClientLeft(handle, fraction) => {
                log::info!("leaving client {handle} ...");
                if let Some((config, _)) = self.client_manager.get_state(handle) {
                    self.notify_crossing(config.pos, fraction, false);
                }
                self.spawn_hook_command(handle, HookKind::Leave);
            }
        }
    }

    fn handle_resolver_event(&mut self, event: DnsEvent) {
        let handle = match event {
            DnsEvent::Resolving(handle) => {
                self.client_manager.set_resolving(handle, true);
                handle
            }
            DnsEvent::Resolved(handle, hostname, ips) => {
                self.client_manager.set_resolving(handle, false);
                if let Err(e) = &ips {
                    log::warn!("could not resolve {hostname}: {e}");
                }
                let ips = ips.unwrap_or_default();
                self.client_manager.set_dns_ips(handle, ips);
                handle
            }
        };
        self.broadcast_client(handle);
    }

    fn resolve(&self, handle: ClientHandle) {
        if let Some(hostname) = self.client_manager.get_hostname(handle) {
            self.resolver.resolve(handle, hostname);
        }
    }

    fn sync_frontend(&mut self) {
        self.enumerate();
        self.notify_frontend(FrontendEvent::EmulationStatus(self.emulation_status));
        self.notify_frontend(FrontendEvent::CaptureStatus(self.capture_status));
        if let Some(error) = self.capture_error.clone() {
            self.notify_frontend(FrontendEvent::InputBackendError {
                capture: true,
                error: Some(error),
            });
        }
        if let Some(error) = self.emulation_error.clone() {
            self.notify_frontend(FrontendEvent::InputBackendError {
                capture: false,
                error: Some(error),
            });
        }
        self.notify_frontend(FrontendEvent::PortChanged(self.port, None));
        self.notify_frontend(FrontendEvent::PairingHosts(self.pairing_hosts.clone()));
        self.broadcast_workspace();
        self.notify_frontend(FrontendEvent::PublicKeyFingerprint(
            self.public_key_fingerprint.clone(),
        ));
        let (receiver, transfers) = self.file_transfer.state();
        self.notify_frontend(FrontendEvent::TransferUpdated {
            receiver,
            transfers,
        });
        let keys = self.authorized_keys.read().expect("lock").clone();
        self.notify_frontend(FrontendEvent::AuthorizedUpdated(keys));
    }

    const ENTER_HANDLE_BEGIN: u64 = u64::MAX / 2 + 1;

    fn add_incoming(&mut self, addr: SocketAddr, pos: Position, fingerprint: String) {
        let handle = Self::ENTER_HANDLE_BEGIN + self.next_trigger_handle;
        self.next_trigger_handle += 1;
        self.capture.create(handle, pos, CaptureType::EnterOnly);
        self.incoming_conns.insert(addr);
        self.incoming_conn_info.insert(
            handle,
            Incoming {
                fingerprint,
                addr,
                pos,
            },
        );
    }

    fn update_incoming(&mut self, addr: SocketAddr, pos: Position, fingerprint: String) {
        let incoming = self
            .incoming_conn_info
            .iter_mut()
            .find(|(_, i)| i.addr == addr)
            .map(|(_, i)| i)
            .expect("no such client");
        let mut changed = false;
        if incoming.fingerprint != fingerprint {
            incoming.fingerprint = fingerprint.clone();
            changed = true;
        }
        if incoming.pos != pos {
            incoming.pos = pos;
            changed = true;
        }
        if changed {
            self.remove_incoming(addr);
            self.add_incoming(addr, pos, fingerprint.clone());
            self.notify_frontend(FrontendEvent::IncomingDisconnected(addr));
            self.notify_frontend(FrontendEvent::DeviceEntered {
                fingerprint,
                addr,
                pos,
            });
        }
    }

    fn remove_incoming(&mut self, addr: SocketAddr) -> Option<SocketAddr> {
        let handle = self
            .incoming_conn_info
            .iter()
            .find(|(_, incoming)| incoming.addr == addr)
            .map(|(k, _)| *k)?;
        self.capture.destroy(handle);
        self.incoming_conns.remove(&addr);
        self.incoming_conn_info
            .remove(&handle)
            .map(|incoming| incoming.addr)
    }

    fn notify_crossing(&mut self, pos: Position, fraction: Option<u16>, entering: bool) {
        self.notify_frontend(FrontendEvent::DeviceCrossing {
            pos,
            fraction,
            entering,
        });
    }

    fn notify_frontend(&mut self, event: FrontendEvent) {
        self.pending_frontend_events.push_back(event);
        self.frontend_event_pending.notify_one();
    }

    fn add_authorized_key(&mut self, desc: String, fp: String) {
        self.authorized_keys.write().expect("lock").insert(fp, desc);
        let keys = self.authorized_keys.read().expect("lock").clone();
        self.notify_frontend(FrontendEvent::AuthorizedUpdated(keys));
    }

    fn remove_authorized_key(&mut self, fp: String) {
        self.authorized_keys.write().expect("lock").remove(&fp);
        self.config.forget_pairing(&fp);
        self.reload_clipboard_settings();
        self.reload_crossing_settings();
        self.refresh_network();
        let keys = self.authorized_keys.read().expect("lock").clone();
        self.notify_frontend(FrontendEvent::AuthorizedUpdated(keys));
    }

    fn enumerate(&mut self) {
        let clients = self.client_manager.get_client_states();
        self.notify_frontend(FrontendEvent::Enumerate(clients));
    }

    fn add_client(&mut self) {
        let handle = self.client_manager.add_client();
        log::info!("added client {handle}");
        let (c, s) = self.client_manager.get_state(handle).unwrap();
        self.notify_frontend(FrontendEvent::Created(handle, c, s));
    }

    fn set_client_active(&mut self, handle: ClientHandle, active: bool) {
        if active {
            self.activate_client(handle);
        } else {
            self.deactivate_client(handle);
        }
    }

    fn deactivate_client(&mut self, handle: ClientHandle) {
        log::debug!("deactivating client {handle}");
        if self.client_manager.deactivate_client(handle) {
            self.capture.destroy(handle);
            self.broadcast_client(handle);
            log::info!("deactivated client {handle}");
        }
    }

    fn activate_client(&mut self, handle: ClientHandle) {
        log::debug!("activating client {handle}");

        /* resolve dns on activate */
        self.resolve(handle);

        /* deactivate potential other client at this position */
        let Some(pos) = self.client_manager.get_pos(handle) else {
            return;
        };

        if let Some(other) = self.client_manager.client_at(pos) {
            if other != handle {
                self.deactivate_client(other);
            }
        }

        /* activate the client */
        if self.client_manager.activate_client(handle) {
            /* notify capture and frontends */
            self.capture.create(handle, pos, CaptureType::Default);
            self.broadcast_client(handle);
            log::info!("activated client {handle} ({pos})");
        }
    }

    fn change_port(&mut self, port: u16) {
        if port == 0 {
            self.notify_frontend(FrontendEvent::PortChanged(
                self.port,
                Some("Choose a port from 1 to 65535.".into()),
            ));
        } else if self.port != port {
            self.emulation.request_port_change(port);
        } else {
            self.save_input_port();
        }
    }

    fn save_input_port(&mut self) {
        let error = self.config.save_input_port(self.port).err().map(|error| {
            format!(
                "Port {} is active but could not be saved: {error}",
                self.port
            )
        });
        self.notify_frontend(FrontendEvent::PortChanged(self.port, error));
    }

    fn remove_client(&mut self, handle: ClientHandle) {
        self.pending_layouts.remove(&handle);
        self.workspace_layout_waiting.remove(&handle);
        self.network_states.remove(&handle);
        if self
            .client_manager
            .remove_client(handle)
            .map(|(_, s)| s.active)
            .unwrap_or(false)
        {
            self.capture.destroy(handle);
        }
        self.notify_frontend(FrontendEvent::Deleted(handle));
    }

    fn update_fix_ips(&mut self, handle: ClientHandle, fix_ips: Vec<IpAddr>) {
        self.client_manager.set_fix_ips(handle, fix_ips);
        self.broadcast_client(handle);
    }

    fn update_hostname(&mut self, handle: ClientHandle, hostname: Option<String>) {
        log::info!("hostname changed: {hostname:?}");
        if self.client_manager.set_hostname(handle, hostname.clone()) {
            self.resolve(handle);
        }
        self.broadcast_client(handle);
    }

    fn update_port(&mut self, handle: ClientHandle, port: u16) {
        self.client_manager.set_port(handle, port);
        self.broadcast_client(handle);
    }

    fn update_pos(&mut self, handle: ClientHandle, pos: Position) {
        // update state in event input emulator & input capture
        if self.client_manager.set_pos(handle, pos) {
            self.deactivate_client(handle);
            self.activate_client(handle);
        }
        self.broadcast_client(handle);
    }

    fn update_enter_hook(&mut self, handle: ClientHandle, enter_hook: Option<String>) {
        self.client_manager.set_enter_hook(handle, enter_hook);
        self.broadcast_client(handle);
    }

    fn update_leave_hook(&mut self, handle: ClientHandle, leave_hook: Option<String>) {
        self.client_manager.set_leave_hook(handle, leave_hook);
        self.broadcast_client(handle);
    }

    fn broadcast_client(&mut self, handle: ClientHandle) {
        let event = self
            .client_manager
            .get_state(handle)
            .map(|(c, s)| FrontendEvent::State(handle, c, s))
            .unwrap_or(FrontendEvent::NoSuchClient(handle));
        self.notify_frontend(event);
    }

    fn spawn_hook_command(&self, handle: ClientHandle, kind: HookKind) {
        let cmd = match kind {
            HookKind::Enter => self.client_manager.get_enter_cmd(handle),
            HookKind::Leave => self.client_manager.get_leave_cmd(handle),
        };
        let Some(cmd) = cmd else { return };
        tokio::task::spawn_local(async move {
            log::info!("spawning {kind} hook for client {handle}");
            let mut child = match Command::new("sh").arg("-c").arg(cmd.as_str()).spawn() {
                Ok(c) => c,
                Err(e) => {
                    log::warn!("could not execute {kind} hook for client {handle}: {e}");
                    return;
                }
            };
            match child.wait().await {
                Ok(s) => {
                    if s.success() {
                        log::info!("{kind} hook for client {handle} ({cmd}) exited successfully");
                    } else {
                        log::warn!("{kind} hook for client {handle} ({cmd}) exited with {s}");
                    }
                }
                Err(e) => log::warn!("{kind} hook for client {handle} ({cmd}): {e}"),
            }
        });
    }
}

#[derive(Clone, Copy, Debug)]
enum HookKind {
    Enter,
    Leave,
}

impl std::fmt::Display for HookKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookKind::Enter => f.write_str("enter"),
            HookKind::Leave => f.write_str("leave"),
        }
    }
}

const UIPI_ESCAPE_TRAVEL_PX: f64 = 120.0;
const UIPI_ESCAPE_DECAY: Duration = Duration::from_millis(400);

#[derive(Default)]
struct UipiEscapeTracker {
    per_peer: HashMap<SocketAddr, (f64, Instant)>,
}

impl UipiEscapeTracker {
    fn clear(&mut self, addr: SocketAddr) {
        self.per_peer.remove(&addr);
    }

    /// Accumulates refused motion toward the edge where `pos` connects; returns true
    /// once net outward travel crosses `UIPI_ESCAPE_TRAVEL_PX` so control can return cleanly.
    fn record_refused(
        &mut self,
        addr: SocketAddr,
        pos: Position,
        dx: f64,
        dy: f64,
        now: Instant,
    ) -> bool {
        let outward = match pos {
            Position::Left => -dx,
            Position::Right => dx,
            Position::Top => -dy,
            Position::Bottom => dy,
        };
        let (mut travel, last_at) = self.per_peer.get(&addr).copied().unwrap_or((0.0, now));
        if now.saturating_duration_since(last_at) > UIPI_ESCAPE_DECAY {
            travel = 0.0;
        }
        travel = (travel + outward).max(0.0);
        if travel >= UIPI_ESCAPE_TRAVEL_PX {
            self.per_peer.remove(&addr);
            return true;
        }
        self.per_peer.insert(addr, (travel, now));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV4};

    #[test]
    fn uipi_escape_triggers_when_swiping_back_toward_peer() {
        let mut tracker = UipiEscapeTracker::default();
        let peer = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 168, 0, 111), 4242));
        let start = Instant::now();

        // Moving left (inward onto Windows) never trips escape back to right peer.
        assert!(!tracker.record_refused(peer, Position::Right, -200.0, 0.0, start));
        // Small rightward nudges below threshold keep accumulating.
        assert!(!tracker.record_refused(
            peer,
            Position::Right,
            60.0,
            0.0,
            start + Duration::from_millis(20),
        ));
        // Crossing threshold releases back to Linux.
        assert!(tracker.record_refused(
            peer,
            Position::Right,
            70.0,
            0.0,
            start + Duration::from_millis(40),
        ));
    }

    #[test]
    fn uipi_escape_decays_after_pause() {
        let mut tracker = UipiEscapeTracker::default();
        let peer = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 168, 0, 111), 4242));
        let start = Instant::now();

        assert!(!tracker.record_refused(peer, Position::Right, 90.0, 0.0, start));
        assert!(!tracker.record_refused(
            peer,
            Position::Right,
            90.0,
            0.0,
            start + Duration::from_millis(500),
        ));
    }
}

fn capture_edge(pos: input_capture::Position) -> input_emulation::Edge {
    match pos {
        input_capture::Position::Left => input_emulation::Edge::Left,
        input_capture::Position::Right => input_emulation::Edge::Right,
        input_capture::Position::Top => input_emulation::Edge::Top,
        input_capture::Position::Bottom => input_emulation::Edge::Bottom,
    }
}

fn emulation_edge(pos: Position) -> input_emulation::Edge {
    match pos {
        Position::Left => input_emulation::Edge::Left,
        Position::Right => input_emulation::Edge::Right,
        Position::Top => input_emulation::Edge::Top,
        Position::Bottom => input_emulation::Edge::Bottom,
    }
}

fn valid_peer_hostname(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.len() <= 253
        && host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn clipboard_address_matches(
    config: &lan_mouse_ipc::ClientConfig,
    state: &lan_mouse_ipc::ClientState,
    address: SocketAddr,
) -> bool {
    config.port == address.port()
        && (state.dns_ips.contains(&address.ip())
            || config.fix_ips.contains(&address.ip())
            || config
                .hostname
                .as_deref()
                .and_then(|host| host.parse().ok())
                == Some(address.ip()))
}

#[path = "service_workspace.rs"]
mod service_workspace;
