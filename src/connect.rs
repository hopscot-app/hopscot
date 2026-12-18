use crate::client::ClientManager;
use crate::config::local_commit;
use crate::crypto;
use lan_mouse_ipc::{ClientHandle, DEFAULT_PORT};
use lan_mouse_proto::{MAX_EVENT_SIZE, ProtoEvent};
use local_channel::mpsc::{Receiver, Sender, channel};
use rustls::pki_types::CertificateDer;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    io,
    net::{IpAddr, SocketAddr},
    rc::Rc,
    sync::{Arc, OnceLock, RwLock},
    time::Duration,
};
use thiserror::Error;
use tokio::{
    net::UdpSocket,
    sync::Mutex,
    task::{JoinSet, spawn_local},
};
use tokio_util::sync::CancellationToken;
use webrtc_dtls::{
    config::{Config, ExtendedMasterSecretType},
    conn::DTLSConn,
    crypto::Certificate,
};
use webrtc_util::Conn;

#[derive(Debug, Error)]
pub(crate) enum LanMouseConnectionError {
    #[error(transparent)]
    Bind(#[from] io::Error),
    #[error(transparent)]
    Dtls(#[from] webrtc_dtls::Error),
    #[error(transparent)]
    Webrtc(#[from] webrtc_util::Error),
    #[error("not connected")]
    NotConnected,
    #[error("emulation is disabled on the target device")]
    TargetEmulationDisabled,
    #[error("Connection timed out")]
    Timeout,
    #[error("peer certificate `{0}` is not authorized")]
    Unauthorized(String),
}

const DEFAULT_CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
const INPUT_SEND_TIMEOUT: Duration = Duration::from_millis(500);

pub(crate) enum ConnectionEvent {
    Message(ProtoEvent, Arc<dyn Conn + Send + Sync>),
    Closed,
}

/// Accept the peer only if its certificate fingerprint has been authorized,
/// recording the fingerprint of a rejected certificate in `rejected`.
fn verify_peer(
    certs: &[Vec<u8>],
    authorized_keys: &RwLock<HashMap<String, String>>,
    rejected: &OnceLock<String>,
    expected: Option<&str>,
) -> Result<(), webrtc_dtls::Error> {
    let cert = certs.first().ok_or(webrtc_dtls::Error::ErrNoCertificates)?;
    let fingerprint = crypto::generate_fingerprint(cert);
    if expected.is_none_or(|expected| expected == fingerprint)
        && authorized_keys
            .read()
            .expect("lock")
            .contains_key(&fingerprint)
    {
        Ok(())
    } else {
        let _ = rejected.set(fingerprint);
        Err(webrtc_dtls::Error::ErrVerifyDataMismatch)
    }
}

pub(crate) async fn connect(
    addr: SocketAddr,
    cert: Certificate,
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
) -> Result<(Arc<dyn Conn + Sync + Send>, SocketAddr), (SocketAddr, LanMouseConnectionError)> {
    connect_pinned(addr, cert, authorized_keys, None).await
}

async fn connect_pinned(
    addr: SocketAddr,
    cert: Certificate,
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
    expected: Option<String>,
) -> Result<(Arc<dyn Conn + Sync + Send>, SocketAddr), (SocketAddr, LanMouseConnectionError)> {
    log::info!("connecting to {addr} ...");
    let conn = Arc::new(
        UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| (addr, e.into()))?,
    );
    conn.connect(addr).await.map_err(|e| (addr, e.into()))?;
    // certificates are self-signed, so instead of verifying a chain we only
    // talk to peers whose fingerprint the user has authorized
    let rejected = Arc::new(OnceLock::new());
    let verify_peer_certificate = {
        let rejected = rejected.clone();
        Arc::new(move |certs: &[Vec<u8>], _: &[CertificateDer<'static>]| {
            verify_peer(certs, &authorized_keys, &rejected, expected.as_deref())
        })
    };
    let config = Config {
        certificates: vec![cert],
        server_name: "ignored".to_owned(),
        insecure_skip_verify: true,
        verify_peer_certificate: Some(verify_peer_certificate),
        extended_master_secret: ExtendedMasterSecretType::Require,
        ..Default::default()
    };
    let timeout = tokio::time::sleep(DEFAULT_CONNECTION_TIMEOUT);
    tokio::select! {
        _ = timeout => Err((addr, LanMouseConnectionError::Timeout)),
        result = DTLSConn::new(conn, config, true, None) => match result {
            Ok(dtls_conn) => Ok((Arc::new(dtls_conn), addr)),
            Err(e) => match rejected.get() {
                Some(fp) => Err((addr, LanMouseConnectionError::Unauthorized(fp.clone()))),
                None => Err((addr, e.into())),
            },
        }
    }
}

pub(crate) async fn connect_any(
    addrs: &[SocketAddr],
    cert: Certificate,
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
    expected: Option<String>,
    rejected_tx: Option<Sender<String>>,
) -> Result<(Arc<dyn Conn + Send + Sync>, SocketAddr), LanMouseConnectionError> {
    let mut joinset = JoinSet::new();
    let direct_available = addrs.iter().copied().any(crate::discovery::direct_link);
    for &addr in addrs {
        let cert = cert.clone();
        let keys = authorized_keys.clone();
        let expected = expected.clone();
        joinset.spawn_local(async move {
            if direct_available && !crate::discovery::direct_link(addr) {
                tokio::time::sleep(Duration::from_millis(750)).await;
            }
            connect_pinned(addr, cert, keys, expected).await
        });
    }
    loop {
        match joinset.join_next().await {
            None => return Err(LanMouseConnectionError::NotConnected),
            Some(r) => match r.expect("join error") {
                Ok(conn) => return Ok(conn),
                Err((a, e)) => {
                    log::warn!("failed to connect to {a}: `{e}`");
                    if let LanMouseConnectionError::Unauthorized(fingerprint) = e {
                        if let Some(tx) = &rejected_tx {
                            let _ = tx.send(fingerprint);
                        }
                    }
                }
            },
        };
    }
}

pub(crate) struct LanMouseConnection {
    cert: Certificate,
    client_manager: ClientManager,
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
    conns: Rc<Mutex<HashMap<ClientHandle, Arc<dyn Conn + Send + Sync>>>>,
    connecting: Rc<Mutex<HashSet<ClientHandle>>>,
    direct_attempts: RefCell<HashMap<ClientHandle, HashSet<IpAddr>>>,
    recv_rx: Receiver<(ClientHandle, ConnectionEvent)>,
    recv_tx: Sender<(ClientHandle, ConnectionEvent)>,
    rejected_tx: Sender<String>,
}

impl LanMouseConnection {
    pub(crate) fn new(
        cert: Certificate,
        client_manager: ClientManager,
        authorized_keys: Arc<RwLock<HashMap<String, String>>>,
        rejected_tx: Sender<String>,
    ) -> Self {
        let (recv_tx, recv_rx) = channel();
        Self {
            cert,
            client_manager,
            authorized_keys,
            rejected_tx,
            conns: Default::default(),
            connecting: Default::default(),
            direct_attempts: Default::default(),
            recv_rx,
            recv_tx,
        }
    }

    pub(crate) async fn recv(&mut self) -> (ClientHandle, ConnectionEvent) {
        self.recv_rx.recv().await.expect("channel closed")
    }

    pub(crate) async fn event_is_current(
        &self,
        handle: ClientHandle,
        event: &ConnectionEvent,
    ) -> bool {
        let connections = self.conns.lock().await;
        match event {
            ConnectionEvent::Message(_, source) => connections
                .get(&handle)
                .is_some_and(|current| Arc::ptr_eq(current, source)),
            ConnectionEvent::Closed => !connections.contains_key(&handle),
        }
    }

    pub(crate) fn supports_enter_at(&self, handle: ClientHandle) -> bool {
        self.client_manager.supports_enter_at(handle)
    }

    pub(crate) fn get_offset(&self, handle: ClientHandle) -> f32 {
        self.client_manager.get_offset(handle)
    }

    pub(crate) async fn send(
        &self,
        event: ProtoEvent,
        handle: ClientHandle,
    ) -> Result<(), LanMouseConnectionError> {
        match self.send_connected(event, handle).await {
            Err(LanMouseConnectionError::NotConnected) => {}
            other => return other,
        }

        self.ensure_connection(handle).await;
        Err(LanMouseConnectionError::NotConnected)
    }

    /// Prefer a newly discovered direct cable while input stays local. If it
    /// turns out to be unreachable, keep the fallback until the hints change.
    pub(crate) async fn warm_connection(&self, handle: ClientHandle) {
        let direct = self.client_manager.discovered_direct(handle);
        let changed = self
            .direct_attempts
            .borrow_mut()
            .insert(handle, direct.clone())
            .as_ref()
            != Some(&direct);
        if changed
            && !direct.is_empty()
            && self
                .client_manager
                .active_addr(handle)
                .is_some_and(|addr| !crate::discovery::direct_link(addr))
        {
            self.close_connection(handle).await;
        }
        self.ensure_connection(handle).await;
    }

    pub(crate) async fn close_connection(&self, handle: ClientHandle) {
        let conn = self.conns.lock().await.remove(&handle);
        self.client_manager.set_active_addr(handle, None);
        self.client_manager.set_alive(handle, false);
        self.client_manager.set_peer_commit(handle, None);
        self.client_manager.set_peer_enter_at(handle, false);
        if let Some(conn) = conn {
            spawn_local(async move {
                let _ = tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.close()).await;
            });
        }
    }

    /// Warm the connection while local control is idle, so a reconnect does
    /// not require pushing the cursor across the same edge twice.
    pub(crate) async fn ensure_connection(&self, handle: ClientHandle) {
        if self.client_manager.active_addr(handle).is_some()
            && self.conns.lock().await.contains_key(&handle)
        {
            return;
        }
        // check if we are already trying to connect
        let mut connecting = self.connecting.lock().await;
        if !connecting.contains(&handle) {
            connecting.insert(handle);
            // connect in the background
            spawn_local(connect_to_handle(
                self.client_manager.clone(),
                self.cert.clone(),
                self.authorized_keys.clone(),
                handle,
                self.conns.clone(),
                self.connecting.clone(),
                self.recv_tx.clone(),
                self.rejected_tx.clone(),
            ));
        }
    }

    pub(crate) async fn send_connected(
        &self,
        event: ProtoEvent,
        handle: ClientHandle,
    ) -> Result<(), LanMouseConnectionError> {
        let addr = self
            .client_manager
            .active_addr(handle)
            .ok_or(LanMouseConnectionError::NotConnected)?;
        let conn = self
            .conns
            .lock()
            .await
            .get(&handle)
            .cloned()
            .ok_or(LanMouseConnectionError::NotConnected)?;
        if !self.client_manager.alive(handle) {
            return Err(LanMouseConnectionError::TargetEmulationDisabled);
        }
        let (buf, len): ([u8; MAX_EVENT_SIZE], usize) = event.into();
        let error = match tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.send(&buf[..len])).await {
            Ok(Ok(_)) => {
                log::trace!("{event} >->->->->- {addr}");
                return Ok(());
            }
            Ok(Err(error)) => error.into(),
            Err(_) => LanMouseConnectionError::Timeout,
        };
        disconnect(&self.client_manager, handle, addr, &conn, &self.conns).await;
        spawn_local(async move {
            let _ = conn.close().await;
        });
        Err(error)
    }
}

#[allow(clippy::too_many_arguments)]
async fn connect_to_handle(
    client_manager: ClientManager,
    cert: Certificate,
    authorized_keys: Arc<RwLock<HashMap<String, String>>>,
    handle: ClientHandle,
    conns: Rc<Mutex<HashMap<ClientHandle, Arc<dyn Conn + Send + Sync>>>>,
    connecting: Rc<Mutex<HashSet<ClientHandle>>>,
    tx: Sender<(ClientHandle, ConnectionEvent)>,
    rejected_tx: Sender<String>,
) -> Result<(), LanMouseConnectionError> {
    log::info!("client {handle} connecting ...");
    // sending did not work, figure out active conn.
    if let Some(addrs) = client_manager.get_ips(handle) {
        let port = client_manager.get_port(handle).unwrap_or(DEFAULT_PORT);
        let addrs = addrs
            .into_iter()
            .map(|a| SocketAddr::new(a, port))
            .collect::<Vec<_>>();
        log::info!("client ({handle}) connecting ... (ips: {addrs:?})");
        let expected = client_manager.paired_fingerprint(handle);
        let res = connect_any(
            &addrs,
            cert,
            authorized_keys.clone(),
            expected.clone(),
            Some(rejected_tx),
        )
        .await;
        let (conn, addr) = match res {
            Ok(c) => c,
            Err(e) => {
                connecting.lock().await.remove(&handle);
                return Err(e);
            }
        };
        if !client_manager
            .get_state(handle)
            .is_some_and(|(_, state)| state.active)
            || expected
                .as_ref()
                .is_some_and(|key| !authorized_keys.read().expect("lock").contains_key(key))
            || client_manager.paired_fingerprint(handle) != expected
            || !client_manager
                .get_ips(handle)
                .is_some_and(|ips| ips.contains(&addr.ip()))
            || client_manager.get_port(handle) != Some(addr.port())
        {
            connecting.lock().await.remove(&handle);
            let _ = tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.close()).await;
            return Err(LanMouseConnectionError::NotConnected);
        }
        log::info!("client ({handle}) connected @ {addr}");
        client_manager.set_peer_enter_at(handle, false);
        client_manager.set_active_addr(handle, Some(addr));
        if let Some(old) = conns.lock().await.insert(handle, conn.clone()) {
            spawn_local(async move {
                let _ = tokio::time::timeout(INPUT_SEND_TIMEOUT, old.close()).await;
            });
        }
        connecting.lock().await.remove(&handle);

        // Best-effort version handshake. Send our commit hash once
        // immediately after the DTLS handshake; the listen side
        // mirrors a Hello back so the receive loop can populate
        // `peer_commit`. Old peers will silently skip this event
        // per the forward-compat handler in [`receive_loop`].
        let (buf, len) = ProtoEvent::Hello {
            commit: local_commit(),
        }
        .into();
        if let Ok(Err(e)) = tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.send(&buf[..len])).await {
            log::debug!("hello send to {addr} failed: {e}");
        }
        let (buf, len) = ProtoEvent::Capabilities(0b01).into();
        if let Ok(Err(e)) = tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.send(&buf[..len])).await {
            log::debug!("capability request to {addr} failed: {e}");
        }

        let stopped = CancellationToken::new();
        let ping_response = Rc::new(Cell::new(false));
        let ping_conn = conn.clone();
        let ping_stopped = stopped.clone();
        let answered = ping_response.clone();
        spawn_local(async move {
            tokio::select! {
                _ = ping_stopped.cancelled() => {}
                _ = ping_pong(addr, ping_conn.as_ref(), &answered) => ping_stopped.cancel(),
            }
            let _ = tokio::time::timeout(INPUT_SEND_TIMEOUT, ping_conn.close()).await;
        });

        // receiver
        spawn_local(receive_loop(
            client_manager,
            handle,
            addr,
            conn,
            conns,
            tx,
            ping_response,
            stopped,
            expected,
        ));
        return Ok(());
    }
    connecting.lock().await.remove(&handle);
    Err(LanMouseConnectionError::NotConnected)
}

async fn ping_pong(addr: SocketAddr, conn: &dyn Conn, ping_response: &Cell<bool>) {
    loop {
        let (buf, len) = ProtoEvent::Ping.into();

        // send 4 pings, at least one must be answered
        for _ in 0..4 {
            if !matches!(
                tokio::time::timeout(INPUT_SEND_TIMEOUT, conn.send(&buf[..len])).await,
                Ok(Ok(_))
            ) {
                log::warn!("{addr}: heartbeat send failed, closing connection");
                return;
            }
            log::trace!("PING >->->->->- {addr}");

            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        if !ping_response.replace(false) {
            log::warn!("{addr} did not respond, closing connection");
            return;
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Explicit connection state until the handoff lifecycle is consolidated"
)]
async fn receive_loop(
    client_manager: ClientManager,
    handle: ClientHandle,
    addr: SocketAddr,
    conn: Arc<dyn Conn + Send + Sync>,
    conns: Rc<Mutex<HashMap<ClientHandle, Arc<dyn Conn + Send + Sync>>>>,
    tx: Sender<(ClientHandle, ConnectionEvent)>,
    ping_response: Rc<Cell<bool>>,
    stopped: CancellationToken,
    expected: Option<String>,
) {
    let mut buf = [0u8; crate::design_sync::MAX_FRAME + 1];
    let mut design = crate::design_sync::Link::new(conn.as_ref()).await;
    loop {
        let received = tokio::select! {
            _ = stopped.cancelled() => break,
            result = conn.recv(&mut buf) => result,
        };
        let Ok(len) = received else { break };
        if client_manager.active_addr(handle) != Some(addr)
            || expected.is_some() && client_manager.paired_fingerprint(handle) != expected
            || !conns
                .lock()
                .await
                .get(&handle)
                .is_some_and(|current| Arc::ptr_eq(current, &conn))
        {
            break;
        }
        match tokio::time::timeout(
            INPUT_SEND_TIMEOUT,
            design.handle(conn.as_ref(), &buf[..len]),
        )
        .await
        {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) => break,
        }
        if len == 0 || len > MAX_EVENT_SIZE {
            continue;
        }
        let mut frame = [0u8; MAX_EVENT_SIZE];
        frame[..len].copy_from_slice(&buf[..len]);
        match frame.try_into() {
            Ok(event) => {
                log::trace!("{addr} <==<==<== {event}");
                match event {
                    ProtoEvent::Pong(b) => {
                        // Closing an old association must never resurrect it.
                        if !b && client_manager.alive(handle) {
                            break;
                        }
                        client_manager.set_alive(handle, b);
                        ping_response.set(true);
                        if tokio::time::timeout(INPUT_SEND_TIMEOUT, design.heartbeat(conn.as_ref()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    ProtoEvent::Hello { commit } => {
                        client_manager.set_peer_commit(handle, Some(commit));
                    }
                    ProtoEvent::Capabilities(flags) => {
                        if flags & 0b10 != 0 {
                            client_manager.set_peer_enter_at(handle, true);
                        }
                    }
                    event => tx
                        .send((handle, ConnectionEvent::Message(event, conn.clone())))
                        .expect("channel closed"),
                }
            }
            // Skip undecodable datagrams without dropping the
            // connection. Each DTLS recv is one framed message, so
            // skipping is safe and keeps us forward-compatible with
            // peers that send event types we don't yet know about.
            Err(e) => log::debug!("ignoring undecodable event from {addr}: {e}"),
        }
    }
    stopped.cancel();
    if disconnect(&client_manager, handle, addr, &conn, &conns).await {
        let _ = tx.send((handle, ConnectionEvent::Closed));
    }
}

async fn disconnect(
    client_manager: &ClientManager,
    handle: ClientHandle,
    addr: SocketAddr,
    conn: &Arc<dyn Conn + Send + Sync>,
    conns: &Mutex<HashMap<ClientHandle, Arc<dyn Conn + Send + Sync>>>,
) -> bool {
    let mut conns = conns.lock().await;
    if !conns
        .get(&handle)
        .is_some_and(|current| Arc::ptr_eq(current, conn))
    {
        return false;
    }
    log::warn!("client ({handle}) @ {addr} connection closed");
    conns.remove(&handle);
    if client_manager.active_addr(handle) != Some(addr) {
        return false;
    }
    client_manager.set_active_addr(handle, None);
    client_manager.set_alive(handle, false);
    client_manager.set_peer_commit(handle, None);
    client_manager.set_peer_enter_at(handle, false);
    let active: Vec<ClientHandle> = conns.keys().copied().collect();
    log::info!("active connections: {active:?}");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queued_events_from_a_replaced_connection_are_ignored() {
        let (rejected_tx, _) = channel();
        let clients = ClientManager::default();
        let handle = clients.add_client();
        let connection = LanMouseConnection::new(
            Certificate::generate_self_signed(vec!["ignored".to_owned()]).unwrap(),
            clients,
            Default::default(),
            rejected_tx,
        );
        let (old, _) = webrtc_util::conn::conn_pipe::pipe();
        let (new, _) = webrtc_util::conn::conn_pipe::pipe();
        let old: Arc<dyn Conn + Send + Sync> = Arc::new(old);
        let new: Arc<dyn Conn + Send + Sync> = Arc::new(new);
        connection.conns.lock().await.insert(handle, new.clone());
        assert!(
            !connection
                .event_is_current(
                    handle,
                    &ConnectionEvent::Message(ProtoEvent::Ack(0), old.clone())
                )
                .await
        );
        assert!(
            !connection
                .event_is_current(handle, &ConnectionEvent::Message(ProtoEvent::Leave(0), old))
                .await
        );
        assert!(
            !connection
                .event_is_current(handle, &ConnectionEvent::Closed)
                .await
        );
        assert!(
            connection
                .event_is_current(handle, &ConnectionEvent::Message(ProtoEvent::Ack(0), new))
                .await
        );
        connection.conns.lock().await.remove(&handle);
        assert!(
            connection
                .event_is_current(handle, &ConnectionEvent::Closed)
                .await
        );
    }

    #[tokio::test]
    async fn expired_connection_notifies_capture_without_more_input() {
        let clients = ClientManager::default();
        let handle = clients.add_client();
        let addr = "127.0.0.1:4242".parse().unwrap();
        clients.set_active_addr(handle, Some(addr));
        clients.set_alive(handle, true);
        let (conn, _peer) = webrtc_util::conn::conn_pipe::pipe();
        let conn: Arc<dyn Conn + Send + Sync> = Arc::new(conn);
        let conns = Rc::new(Mutex::new(HashMap::from([(handle, conn.clone())])));
        let (tx, mut rx) = channel();
        let stopped = CancellationToken::new();
        stopped.cancel();
        tokio::time::timeout(
            Duration::from_secs(1),
            receive_loop(
                clients.clone(),
                handle,
                addr,
                conn,
                conns,
                tx,
                Default::default(),
                stopped,
                None,
            ),
        )
        .await
        .expect("closed connection finishes the receiver");
        assert!(matches!(rx.recv().await, Some((id, ConnectionEvent::Closed)) if id == handle));
        assert_eq!(clients.active_addr(handle), None);
        assert!(!clients.alive(handle));
    }

    fn peer_cert() -> Vec<u8> {
        let cert =
            Certificate::generate_self_signed(vec!["ignored".to_owned()]).expect("certificate");
        cert.certificate[0].to_vec()
    }

    #[test]
    fn verify_peer_accepts_authorized_fingerprint() {
        let cert = peer_cert();
        let fingerprint = crypto::generate_fingerprint(&cert);
        let authorized = RwLock::new(HashMap::from([(fingerprint, "peer".to_owned())]));
        let rejected = OnceLock::new();
        assert!(verify_peer(&[cert], &authorized, &rejected, None).is_ok());
        assert!(rejected.get().is_none());
    }

    #[test]
    fn discovered_route_cannot_substitute_another_authorized_peer() {
        let cert = peer_cert();
        let fingerprint = crypto::generate_fingerprint(&cert);
        let other = crypto::generate_fingerprint(&peer_cert());
        let authorized = RwLock::new(HashMap::from([
            (fingerprint.clone(), "peer".to_owned()),
            (other.clone(), "other".to_owned()),
        ]));
        assert!(
            verify_peer(
                std::slice::from_ref(&cert),
                &authorized,
                &OnceLock::new(),
                Some(&other)
            )
            .is_err()
        );
        assert!(verify_peer(&[cert], &authorized, &OnceLock::new(), Some(&fingerprint)).is_ok());
    }

    #[test]
    fn verify_peer_rejects_unknown_fingerprint() {
        let cert = peer_cert();
        let fingerprint = crypto::generate_fingerprint(&cert);
        let authorized = RwLock::new(HashMap::new());
        let rejected = OnceLock::new();
        assert!(verify_peer(&[cert], &authorized, &rejected, None).is_err());
        assert_eq!(rejected.get(), Some(&fingerprint));
    }

    #[test]
    fn verify_peer_rejects_missing_certificate() {
        let authorized = RwLock::new(HashMap::new());
        let rejected = OnceLock::new();
        assert!(verify_peer(&[], &authorized, &rejected, None).is_err());
    }
}
