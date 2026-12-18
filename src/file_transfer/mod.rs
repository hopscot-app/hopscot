mod http;
mod manifest;
mod storage;
mod tls;

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

use lan_mouse_ipc::{
    LocalTransferInfo, TransferCommand, TransferReceiverState, TransferState as State,
    TransferStatus as Status,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use webrtc_dtls::crypto::Certificate;

use manifest::Manifest;
use storage::Stage;

const OFFER_LIFETIME: Duration = Duration::from_secs(120);
const UPLOAD_IDLE: Duration = Duration::from_secs(15);
const HISTORY: usize = 16;

#[derive(Clone)]
pub(crate) struct FileTransfer(Arc<Shared>);

struct Shared {
    certificate: Certificate,
    paired: Arc<RwLock<HashSet<String>>>,
    inner: Mutex<Transfers>,
    updates: tokio::sync::watch::Sender<u64>,
}

#[derive(Default)]
struct Transfers {
    listener: Option<Receiver>,
    listener_generation: u64,
    incoming: HashMap<String, Incoming>,
    outgoing: Option<Outgoing>,
    sent_history: Vec<Status>,
}

struct Receiver {
    directory: PathBuf,
    stop: CancellationToken,
}

struct Incoming {
    status: Status,
    manifest: Manifest,
    expires: Instant,
    stage: Option<Stage>,
    finalizing: bool,
    next: Option<usize>,
    stop: CancellationToken,
}

struct Outgoing {
    status: Status,
    stop: CancellationToken,
}

impl FileTransfer {
    pub fn new(certificate: Certificate) -> Self {
        let (updates, _) = tokio::sync::watch::channel(0);
        Self(Arc::new(Shared {
            certificate,
            paired: Default::default(),
            inner: Default::default(),
            updates,
        }))
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.0.updates.subscribe()
    }

    fn notify(&self) {
        self.0
            .updates
            .send_modify(|version| *version = version.wrapping_add(1));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn receiver_state(&self) -> TransferReceiverState {
        let inner = self.0.inner.lock().expect("transfers");
        receiver_state(&inner)
    }

    pub fn state(&self) -> (TransferReceiverState, Vec<Status>) {
        let (receiver, statuses, expired) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let expired = expire_offers(&mut inner);
            let receiver = receiver_state(&inner);
            let mut statuses: Vec<_> = inner
                .incoming
                .values()
                .map(|item| item.status.clone())
                .collect();
            if let Some(outgoing) = &inner.outgoing {
                statuses.push(outgoing.status.clone());
            }
            statuses.extend(inner.sent_history.iter().cloned());
            statuses.sort_by(|a, b| a.id.cmp(&b.id));
            (receiver, statuses, expired)
        };
        if expired {
            self.notify();
        }
        (receiver, statuses)
    }

    pub async fn enable_default_receiver(&self, port: u16) {
        if !cfg!(any(target_os = "linux", windows)) || self.receiver_state().enabled {
            return;
        }
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let Some(home) = std::env::var_os(home) else {
            return;
        };
        if let Err(error) = self
            .enable(PathBuf::from(home).join("Downloads"), port)
            .await
        {
            log::warn!("could not enable file receiving for the first pairing: {error}");
        }
    }

    pub fn set_peers(&self, paired: HashSet<String>) {
        *self.0.paired.write().expect("paired peers") = paired;
        let changed = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let mut changed = false;
            for transfer in inner.incoming.values_mut() {
                if !self.is_paired(&transfer.status.peer) && !terminal(&transfer.status.state) {
                    let before = transfer.status.state;
                    transfer.cancel(State::Cancelled);
                    if transfer.status.state != before {
                        changed = true;
                    }
                }
            }
            if let Some(outgoing) = inner
                .outgoing
                .as_mut()
                .filter(|job| !self.is_paired(&job.status.peer) && !terminal(&job.status.state))
            {
                outgoing.status.state = State::Cancelled;
                outgoing.stop.cancel();
                changed = true;
            }
            changed
        };
        if changed {
            self.notify();
        }
    }

    fn is_paired(&self, fingerprint: &str) -> bool {
        self.0
            .paired
            .read()
            .expect("paired peers")
            .contains(fingerprint)
    }

    pub async fn command(
        &self,
        command: TransferCommand,
        port: u16,
        mut addresses: Vec<SocketAddr>,
    ) -> Result<Vec<Status>, String> {
        if !cfg!(any(target_os = "linux", windows)) {
            return Err("file transfer is supported on Linux and Windows".into());
        }
        match command {
            TransferCommand::Enable { directory } => self.enable(directory, port).await?,
            TransferCommand::Disable => self.disable(),
            TransferCommand::Send {
                fingerprint,
                address,
                paths,
            } => {
                if !address.is_ipv4() || address.port() == 0 {
                    return Err("provide a valid IPv4 transfer address:port".into());
                }
                if !addresses.contains(&address) {
                    addresses.push(address);
                }
                self.start_send(fingerprint.to_ascii_lowercase(), addresses, paths)?;
            }
            TransferCommand::Accept { id } => self.accept(&id).await?,
            TransferCommand::Decline { id } => self.set_decision(&id, State::Declined)?,
            TransferCommand::Cancel { id } => self.set_decision(&id, State::Cancelled)?,
            TransferCommand::List => {}
        }
        Ok(self.list())
    }

    async fn enable(&self, directory: PathBuf, port: u16) -> Result<(), String> {
        if directory.as_os_str().is_empty() {
            return Err("receive destination must be an existing directory".into());
        }
        let generation = {
            let inner = self.0.inner.lock().expect("transfers");
            if inner.listener.is_some() {
                return Err("disable receiving before selecting another destination".into());
            }
            inner.listener_generation
        };
        let directory = tokio::fs::canonicalize(directory)
            .await
            .map_err(|e| format!("invalid receive directory: {e}"))?;
        if !tokio::fs::metadata(&directory)
            .await
            .is_ok_and(|meta| meta.is_dir())
        {
            return Err("receive destination must be an existing directory".into());
        }
        if port == 0 {
            return Err("file transfers require a configured, nonzero input port".into());
        }
        let listener = TcpListener::bind(("0.0.0.0", port))
            .await
            .map_err(|e| format!("could not listen for transfers on TCP {port}: {e}"))?;
        let tls = tls::server(&self.0.certificate, self.0.paired.clone())?;
        let stop = CancellationToken::new();
        {
            let mut inner = self.0.inner.lock().expect("transfers");
            if inner.listener.is_some() || inner.listener_generation != generation {
                return Err("receive listener changed while opening".into());
            }
            inner.listener = Some(Receiver {
                directory,
                stop: stop.clone(),
            });
        }
        tokio::spawn(http::listen(self.clone(), listener, tls, stop));
        self.notify();
        Ok(())
    }

    pub fn disable(&self) {
        let changed = {
            let mut inner = self.0.inner.lock().expect("transfers");
            inner.listener_generation = inner.listener_generation.wrapping_add(1);
            let mut changed = false;
            if let Some(listener) = inner.listener.take() {
                listener.stop.cancel();
                changed = true;
            }
            for transfer in inner
                .incoming
                .values_mut()
                .filter(|item| !terminal(&item.status.state))
            {
                let before = transfer.status.state;
                transfer.cancel(State::Cancelled);
                if transfer.status.state != before {
                    changed = true;
                }
            }
            changed
        };
        if changed {
            self.notify();
        }
    }

    pub fn shutdown(&self) {
        self.disable();
        let changed = {
            let mut inner = self.0.inner.lock().expect("transfers");
            if let Some(outgoing) = inner
                .outgoing
                .as_mut()
                .filter(|job| !terminal(&job.status.state))
            {
                outgoing.status.state = State::Cancelled;
                outgoing.stop.cancel();
                true
            } else {
                false
            }
        };
        if changed {
            self.notify();
        }
    }

    fn expire(&self) {
        let changed = {
            let mut inner = self.0.inner.lock().expect("transfers");
            expire_offers(&mut inner)
        };
        if changed {
            self.notify();
        }
    }

    fn list(&self) -> Vec<Status> {
        self.state().1
    }

    fn offer(
        &self,
        peer: &str,
        manifest: Manifest,
        peer_ip: Option<IpAddr>,
    ) -> Result<Status, String> {
        manifest.validate()?;
        let (result, expired) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let expired = expire_offers(&mut inner);
            let result = if !self.is_paired(peer) || inner.listener.is_none() {
                Err("receiving is disabled or peer is unauthorized".into())
            } else {
                let mut overflow = false;
                while inner.incoming.len() >= HISTORY {
                    let Some(expired_id) = inner
                        .incoming
                        .values()
                        .filter(|item| terminal(&item.status.state))
                        .min_by_key(|item| item.expires)
                        .map(|item| item.status.id.clone())
                    else {
                        overflow = true;
                        break;
                    };
                    inner.incoming.remove(&expired_id);
                }
                if overflow {
                    Err("too many pending offers".into())
                } else {
                    new_id().map(|id| {
                        let mut status = new_status(id.clone(), peer.to_owned(), State::Incoming);
                        status.local.as_mut().unwrap().peer_ip = peer_ip;
                        status.total = manifest.entries.iter().map(|entry| entry.size).sum();
                        status.names = manifest
                            .entries
                            .iter()
                            .filter(|entry| !entry.path.contains('/'))
                            .take(8)
                            .map(|entry| {
                                if entry.directory {
                                    format!("{}/", entry.path)
                                } else {
                                    entry.path.clone()
                                }
                            })
                            .collect();
                        status.files = manifest
                            .entries
                            .iter()
                            .filter(|item| !item.directory)
                            .count();
                        inner.incoming.insert(
                            id,
                            Incoming {
                                status: status.clone(),
                                manifest,
                                expires: Instant::now() + OFFER_LIFETIME,
                                stage: None,
                                finalizing: false,
                                next: None,
                                stop: CancellationToken::new(),
                            },
                        );
                        status
                    })
                }
            };
            (result, expired)
        };
        if result.is_ok() || expired {
            self.notify();
        }
        result
    }

    fn remote_status(&self, peer: &str, id: &str) -> Result<Status, String> {
        let (result, expired) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let expired = expire_offers(&mut inner);
            let result = lookup(&mut inner, peer, id).map(|job| job.status.clone());
            (result, expired)
        };
        if expired {
            self.notify();
        }
        result
    }

    fn cancel_remote(&self, peer: &str, id: &str) -> Result<Status, String> {
        let (result, changed) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            match lookup(&mut inner, peer, id) {
                Ok(job) => {
                    let mut changed = false;
                    if !terminal(&job.status.state) && !job.finalizing {
                        let before = job.status.state;
                        job.cancel(State::Cancelled);
                        changed = job.status.state != before;
                    }
                    (Ok(job.status.clone()), changed)
                }
                Err(err) => (Err(err), false),
            }
        };
        if changed {
            self.notify();
        }
        result
    }

    async fn accept(&self, id: &str) -> Result<(), String> {
        let pre = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let expired = expire_offers(&mut inner);
            let step: Result<_, String> = match inner.incoming.get(id) {
                None => Err("unknown offer".into()),
                Some(job)
                    if matches!(
                        job.status.state,
                        State::Accepted | State::Transferring | State::Completed
                    ) =>
                {
                    Ok(None)
                }
                Some(job)
                    if job.status.state != State::Incoming || !self.is_paired(&job.status.peer) =>
                {
                    Err("this offer is no longer available".into())
                }
                Some(_) if has_active_receiver(&inner) => {
                    Err("another incoming transfer is active".into())
                }
                Some(job) => match inner.listener.as_ref() {
                    Some(receiver) => Ok(Some((
                        job.manifest.clone(),
                        receiver.directory.clone(),
                        job.status.peer.clone(),
                    ))),
                    None => Err("receiving is disabled".into()),
                },
            };
            (step, expired)
        };
        if pre.1 {
            self.notify();
        }
        let Some((manifest, directory, peer)) = pre.0? else {
            return Ok(());
        };
        let mut stage = Some(
            tokio::task::spawn_blocking(move || Stage::new(&directory, &manifest))
                .await
                .map_err(|_| "staging task stopped".to_owned())??,
        );
        let publish_stage = {
            let mut inner = self.0.inner.lock().expect("transfers");
            let expired = expire_offers(&mut inner);
            let outcome = if has_active_receiver(&inner) {
                Err("another incoming transfer is active".into())
            } else {
                match lookup(&mut inner, &peer, id) {
                    Err(err) => Err(err),
                    Ok(job) if job.status.state != State::Incoming || !self.is_paired(&peer) => {
                        Err("this offer is no longer available".into())
                    }
                    Ok(job) => {
                        job.expires = Instant::now() + UPLOAD_IDLE;
                        job.next = job
                            .manifest
                            .entries
                            .iter()
                            .position(|entry| !entry.directory);
                        if job.next.is_some() {
                            job.stage = stage.take();
                            job.status.state = State::Accepted;
                            Ok(None)
                        } else {
                            job.begin_publish();
                            Ok(stage.take())
                        }
                    }
                }
            };
            (outcome, expired)
        };
        if let Some(unused_stage) = stage {
            tokio::task::spawn_blocking(move || drop(unused_stage));
        }
        if publish_stage.0.is_ok() || publish_stage.1 {
            self.notify();
        }
        if let Some(stage) = publish_stage.0? {
            self.publish(id, stage).await.map(|_| ())
        } else {
            Ok(())
        }
    }

    async fn publish(&self, id: &str, stage: Stage) -> Result<Status, String> {
        let service = self.clone();
        let id = id.to_owned();
        let status = tokio::task::spawn_blocking(move || {
            let result = stage.publish();
            let mut inner = service.0.inner.lock().expect("transfers");
            let job = inner.incoming.get_mut(&id).expect("active transfer");
            job.finalizing = false;
            match result {
                Ok(path) => {
                    job.status.state = State::Completed;
                    let local = job.status.local.as_mut().expect("local incoming transfer");
                    local.local_path = Some(path);
                    local.completed_at = Some(unix_time());
                }
                Err(_) => {
                    job.status.state = State::Failed;
                    job.status.detail = Some("could not publish completed files".into());
                }
            }
            job.status.clone()
        })
        .await
        .map_err(|_| "file publication stopped".to_owned())?;
        self.notify();
        Ok(status)
    }

    fn set_decision(&self, id: &str, state: State) -> Result<(), String> {
        let (result, changed) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            if let Some(job) = inner.incoming.get_mut(id) {
                if terminal(&job.status.state) {
                    (Ok(()), false)
                } else if job.finalizing {
                    (Err("transfer is being published".into()), false)
                } else if state == State::Declined && job.status.state != State::Incoming {
                    (Err("cancel an accepted transfer instead".into()), false)
                } else {
                    let before = job.status.state;
                    job.cancel(state);
                    (Ok(()), job.status.state != before)
                }
            } else if let Some(job) = inner.outgoing.as_mut().filter(|job| job.status.id == id) {
                if state != State::Cancelled {
                    (Err("only incoming offers can be declined".into()), false)
                } else if !terminal(&job.status.state) {
                    job.status.state = state;
                    job.stop.cancel();
                    (Ok(()), true)
                } else {
                    (Ok(()), false)
                }
            } else {
                (Err("unknown transfer".into()), false)
            }
        };
        if changed {
            self.notify();
        }
        result
    }

    fn start_send(
        &self,
        peer: String,
        addresses: Vec<SocketAddr>,
        paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        if !self.is_paired(&peer)
            || addresses.is_empty()
            || addresses
                .iter()
                .any(|addr| !addr.is_ipv4() || addr.port() == 0)
        {
            return Err(
                "provide the fingerprint and IPv4 address:port of a code-paired peer".into(),
            );
        }
        let id = new_id()?;
        let stop = CancellationToken::new();
        {
            let mut inner = self.0.inner.lock().expect("transfers");
            if !self.is_paired(&peer) {
                return Err("peer pairing status changed".into());
            }
            if inner
                .outgoing
                .as_ref()
                .is_some_and(|job| !terminal(&job.status.state))
            {
                return Err("another outgoing transfer is active".into());
            }
            if let Some(previous) = inner.outgoing.take() {
                if inner.sent_history.len() >= HISTORY - 1 {
                    inner.sent_history.remove(0);
                }
                inner.sent_history.push(previous.status);
            }
            let mut status = new_status(id.clone(), peer.clone(), State::Waiting);
            let local = status.local.as_mut().expect("local outgoing transfer");
            local.peer_ip = Some(addresses[0].ip());
            local.local_path = paths.first().cloned();
            inner.outgoing = Some(Outgoing {
                status,
                stop: stop.clone(),
            });
        }
        self.notify();
        let service = self.clone();
        tokio::spawn(async move {
            let result = http::send_files(&service, &id, &peer, addresses, paths, stop).await;
            if let Err(message) = result {
                service.update_outgoing(&id, |status| {
                    if !terminal(&status.state) {
                        status.state = State::Failed;
                        status.detail = Some(message);
                    }
                });
            }
        });
        Ok(())
    }

    fn update_outgoing(&self, id: &str, update: impl FnOnce(&mut Status)) {
        let changed = {
            let mut inner = self.0.inner.lock().expect("transfers");
            if let Some(job) = inner.outgoing.as_mut().filter(|job| job.status.id == id) {
                let before = job.status.clone();
                update(&mut job.status);
                if before.state != State::Completed && job.status.state == State::Completed {
                    job.status
                        .local
                        .as_mut()
                        .expect("local outgoing transfer")
                        .completed_at = Some(unix_time());
                }
                job.status != before
            } else {
                false
            }
        };
        if changed {
            self.notify();
        }
    }
}

fn receiver_state(inner: &Transfers) -> TransferReceiverState {
    TransferReceiverState {
        enabled: inner.listener.is_some(),
        directory: inner
            .listener
            .as_ref()
            .map(|listener| listener.directory.clone()),
    }
}

fn lookup<'a>(inner: &'a mut Transfers, peer: &str, id: &str) -> Result<&'a mut Incoming, String> {
    inner
        .incoming
        .get_mut(id)
        .filter(|item| item.status.peer == peer)
        .ok_or_else(|| "unknown offer".into())
}

fn has_active_receiver(inner: &Transfers) -> bool {
    inner
        .incoming
        .values()
        .any(|item| matches!(item.status.state, State::Accepted | State::Transferring))
}

fn expire_offers(inner: &mut Transfers) -> bool {
    let now = Instant::now();
    let mut changed = false;
    for job in inner.incoming.values_mut().filter(|job| {
        matches!(job.status.state, State::Incoming | State::Accepted) && job.expires <= now
    }) {
        job.cancel(State::Failed);
        job.status.detail = Some("transfer expired".into());
        changed = true;
    }
    changed
}

impl Incoming {
    fn begin_publish(&mut self) {
        self.status.state = State::Transferring;
        self.finalizing = true;
    }

    fn cancel(&mut self, state: State) {
        if self.finalizing {
            return;
        }
        self.status.state = state;
        self.stop.cancel();
        if let Some(stage) = self.stage.take() {
            // Deleting a partially written folder can block.
            tokio::task::spawn_blocking(move || drop(stage));
        }
    }
}

fn new_id() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|_| "could not generate a transfer ID")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn new_status(id: String, peer: String, state: State) -> Status {
    Status {
        id,
        peer,
        state,
        total: 0,
        received: 0,
        files: 0,
        names: Vec::new(),
        detail: None,
        local: Some(LocalTransferInfo {
            incoming: state == State::Incoming,
            peer_ip: None,
            local_path: None,
            completed_at: None,
        }),
    }
}

fn terminal(state: &State) -> bool {
    matches!(
        state,
        State::Completed | State::Declined | State::Cancelled | State::Failed
    )
}

#[cfg(test)]
mod tests;
