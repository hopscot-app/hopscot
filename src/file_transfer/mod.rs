mod http;
mod manifest;
mod storage;
mod tls;

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use lan_mouse_ipc::{TransferCommand, TransferState as State, TransferStatus as Status};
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
}

#[derive(Default)]
struct Transfers {
    listener: Option<Receiver>,
    listener_generation: u64,
    incoming: HashMap<String, Incoming>,
    outgoing: Option<Outgoing>,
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
        Self(Arc::new(Shared {
            certificate,
            paired: Default::default(),
            inner: Default::default(),
        }))
    }

    pub fn set_peers(&self, paired: HashSet<String>) {
        *self.0.paired.write().expect("paired peers") = paired;
        let mut inner = self.0.inner.lock().expect("transfers");
        for transfer in inner.incoming.values_mut() {
            if !self.is_paired(&transfer.status.peer) && !terminal(&transfer.status.state) {
                transfer.cancel(State::Cancelled);
            }
        }
        if let Some(outgoing) = inner
            .outgoing
            .as_mut()
            .filter(|job| !self.is_paired(&job.status.peer) && !terminal(&job.status.state))
        {
            outgoing.status.state = State::Cancelled;
            outgoing.stop.cancel();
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
                self.start_send(fingerprint.to_ascii_lowercase(), address, paths)?;
            }
            TransferCommand::Accept { id } => self.accept(&id).await?,
            TransferCommand::Decline { id } => self.set_decision(&id, State::Declined)?,
            TransferCommand::Cancel { id } => self.set_decision(&id, State::Cancelled)?,
            TransferCommand::List => {}
        }
        Ok(self.list())
    }

    async fn enable(&self, directory: PathBuf, port: u16) -> Result<(), String> {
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
        Ok(())
    }

    pub fn disable(&self) {
        let mut inner = self.0.inner.lock().expect("transfers");
        inner.listener_generation = inner.listener_generation.wrapping_add(1);
        if let Some(listener) = inner.listener.take() {
            listener.stop.cancel();
        }
        for transfer in inner
            .incoming
            .values_mut()
            .filter(|item| !terminal(&item.status.state))
        {
            transfer.cancel(State::Cancelled);
        }
    }

    pub fn shutdown(&self) {
        self.disable();
        if let Some(outgoing) = self.0.inner.lock().expect("transfers").outgoing.as_ref() {
            outgoing.stop.cancel();
        }
    }

    fn expire(&self) {
        let mut inner = self.0.inner.lock().expect("transfers");
        expire_offers(&mut inner);
    }

    fn list(&self) -> Vec<Status> {
        let mut inner = self.0.inner.lock().expect("transfers");
        expire_offers(&mut inner);
        let mut statuses: Vec<_> = inner
            .incoming
            .values()
            .map(|item| item.status.clone())
            .collect();
        if let Some(outgoing) = &inner.outgoing {
            statuses.push(outgoing.status.clone());
        }
        statuses.sort_by(|a, b| a.id.cmp(&b.id));
        statuses
    }

    fn offer(&self, peer: &str, manifest: Manifest) -> Result<Status, String> {
        manifest.validate()?;
        let mut inner = self.0.inner.lock().expect("transfers");
        expire_offers(&mut inner);
        if !self.is_paired(peer) || inner.listener.is_none() {
            return Err("receiving is disabled or peer is unauthorized".into());
        }
        while inner.incoming.len() >= HISTORY {
            let Some(expired) = inner
                .incoming
                .values()
                .filter(|item| terminal(&item.status.state))
                .min_by_key(|item| item.expires)
                .map(|item| item.status.id.clone())
            else {
                return Err("too many pending offers".into());
            };
            inner.incoming.remove(&expired);
        }
        let id = new_id()?;
        let mut status = new_status(id.clone(), peer.to_owned(), State::Incoming);
        status.total = manifest.entries.iter().map(|entry| entry.size).sum();
        status.names = manifest
            .entries
            .iter()
            .filter(|entry| !entry.path.contains('/'))
            .take(8)
            .map(|entry| entry.path.clone())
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
        Ok(status)
    }

    fn remote_status(&self, peer: &str, id: &str) -> Result<Status, String> {
        let mut inner = self.0.inner.lock().expect("transfers");
        expire_offers(&mut inner);
        let job = lookup(&mut inner, peer, id)?;
        Ok(job.status.clone())
    }

    fn cancel_remote(&self, peer: &str, id: &str) -> Result<Status, String> {
        let mut inner = self.0.inner.lock().expect("transfers");
        let job = lookup(&mut inner, peer, id)?;
        if !terminal(&job.status.state) && !job.finalizing {
            job.cancel(State::Cancelled);
        }
        Ok(job.status.clone())
    }

    async fn accept(&self, id: &str) -> Result<(), String> {
        let (manifest, directory, peer) = {
            let mut inner = self.0.inner.lock().expect("transfers");
            expire_offers(&mut inner);
            let job = inner.incoming.get(id).ok_or("unknown offer")?;
            if matches!(
                job.status.state,
                State::Accepted | State::Transferring | State::Completed
            ) {
                return Ok(());
            }
            if job.status.state != State::Incoming || !self.is_paired(&job.status.peer) {
                return Err("this offer is no longer available".into());
            }
            if has_active_receiver(&inner) {
                return Err("another incoming transfer is active".into());
            }
            let receiver = inner.listener.as_ref().ok_or("receiving is disabled")?;
            (
                job.manifest.clone(),
                receiver.directory.clone(),
                job.status.peer.clone(),
            )
        };
        let stage = tokio::task::spawn_blocking(move || Stage::new(&directory, &manifest))
            .await
            .map_err(|_| "staging task stopped".to_owned())??;
        {
            let mut inner = self.0.inner.lock().expect("transfers");
            expire_offers(&mut inner);
            if has_active_receiver(&inner) {
                return Err("another incoming transfer is active".into());
            }
            let job = lookup(&mut inner, &peer, id)?;
            if job.status.state != State::Incoming || !self.is_paired(&peer) {
                return Err("this offer is no longer available".into());
            }
            job.expires = Instant::now() + UPLOAD_IDLE;
            job.next = job
                .manifest
                .entries
                .iter()
                .position(|entry| !entry.directory);
            if job.next.is_some() {
                job.stage = Some(stage);
                job.status.state = State::Accepted;
                return Ok(());
            }
            job.begin_publish();
        }
        self.publish(id, stage).await.map(|_| ())
    }

    async fn publish(&self, id: &str, stage: Stage) -> Result<Status, String> {
        let service = self.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            let result = stage.publish();
            let mut inner = service.0.inner.lock().expect("transfers");
            let job = inner.incoming.get_mut(&id).expect("active transfer");
            job.finalizing = false;
            match result {
                Ok(_) => job.status.state = State::Completed,
                Err(_) => {
                    job.status.state = State::Failed;
                    job.status.detail = Some("could not publish completed files".into());
                }
            }
            Ok(job.status.clone())
        })
        .await
        .map_err(|_| "file publication stopped".to_owned())?
    }

    fn set_decision(&self, id: &str, state: State) -> Result<(), String> {
        let mut inner = self.0.inner.lock().expect("transfers");
        if let Some(job) = inner.incoming.get_mut(id) {
            if terminal(&job.status.state) {
                return Ok(());
            }
            if job.finalizing {
                return Err("transfer is being published".into());
            }
            if state == State::Declined && job.status.state != State::Incoming {
                return Err("cancel an accepted transfer instead".into());
            }
            job.cancel(state);
        } else if let Some(job) = inner.outgoing.as_mut().filter(|job| job.status.id == id) {
            if state != State::Cancelled {
                return Err("only incoming offers can be declined".into());
            }
            if !terminal(&job.status.state) {
                job.status.state = state;
                job.stop.cancel();
            }
        } else {
            return Err("unknown transfer".into());
        }
        Ok(())
    }

    fn start_send(
        &self,
        peer: String,
        address: SocketAddr,
        paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        if !self.is_paired(&peer) || !address.is_ipv4() || address.port() == 0 {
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
            inner.outgoing = Some(Outgoing {
                status: new_status(id.clone(), peer.clone(), State::Waiting),
                stop: stop.clone(),
            });
        }
        let service = self.clone();
        tokio::spawn(async move {
            let result = http::send_files(&service, &id, &peer, address, paths, stop).await;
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
        let mut inner = self.0.inner.lock().expect("transfers");
        if let Some(job) = inner.outgoing.as_mut().filter(|job| job.status.id == id) {
            update(&mut job.status);
        }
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

fn expire_offers(inner: &mut Transfers) {
    for job in inner.incoming.values_mut().filter(|job| {
        matches!(job.status.state, State::Incoming | State::Accepted)
            && job.expires <= Instant::now()
    }) {
        job.cancel(State::Failed);
        job.status.detail = Some("transfer expired".into());
    }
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
