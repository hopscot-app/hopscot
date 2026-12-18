#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
mod windows;
mod wire;

use std::sync::Arc;
#[cfg(any(target_os = "linux", windows))]
use std::sync::atomic::Ordering;
use tokio::sync::watch;

type Control = (bool, Option<String>);

pub(super) struct Desktop {
    pub controls: watch::Sender<Control>,
    pub updates: watch::Receiver<Option<String>>,
    available: Arc<std::sync::atomic::AtomicU8>,
}

impl Desktop {
    pub fn start() -> Self {
        let (controls, commands) = watch::channel((false, None));
        let (events, updates) = watch::channel(None);
        let available = Arc::new(std::sync::atomic::AtomicU8::new(0));
        #[cfg(any(target_os = "linux", windows))]
        {
            let available = available.clone();
            let worker = std::thread::Builder::new().name("hopscot-clipboard".into());
            let failure = available.clone();
            if worker
                .spawn(move || {
                    #[cfg(target_os = "linux")]
                    wayland::run(commands, events, &available);
                    #[cfg(windows)]
                    windows::run(commands, events, &available);
                    available.store(2, Ordering::Relaxed);
                })
                .is_err()
            {
                failure.store(2, Ordering::Relaxed);
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            drop((commands, events));
            available.store(2, std::sync::atomic::Ordering::Relaxed);
        }
        Self {
            controls,
            updates,
            available,
        }
    }

    pub fn available(&self) -> bool {
        self.available.load(std::sync::atomic::Ordering::Relaxed) == 1
    }
}

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    net::SocketAddr,
    rc::Rc,
    sync::RwLock,
    time::{Duration, Instant},
};

use lan_mouse_ipc::ClipboardStatus;
use serde::{Deserialize, Serialize};
use tokio::time::{interval, sleep, timeout};
use webrtc_dtls::crypto::Certificate;
use webrtc_util::Conn;

use crate::client::ClientManager;
use wire::{FRAME_SIZE, Frame, HELLO, READY, Transfer};

const WAIT: [u8; 3] = [0xd2, 1, 4];
const HEARTBEAT: Duration = Duration::from_millis(350);
const DISCONNECTED: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Peer {
    pub fingerprint: String,
    pub address: SocketAddr,
}

#[derive(Clone)]
pub(crate) struct Clipboard(Rc<Inner>);

struct Inner {
    local: String,
    keys: Arc<RwLock<HashMap<String, String>>>,
    clients: ClientManager,
    peer: RefCell<Option<Peer>>,
    desktop: RefCell<Option<Desktop>>,
    session: Cell<bool>,
    configured: tokio::sync::Notify,
    status: Cell<ClipboardStatus>,
}

impl Clipboard {
    pub fn new(
        local: String,
        keys: Arc<RwLock<HashMap<String, String>>>,
        clients: ClientManager,
    ) -> Self {
        Self(Rc::new(Inner {
            local,
            keys,
            clients,
            peer: Default::default(),
            desktop: Default::default(),
            session: Cell::new(false),
            configured: Default::default(),
            status: Cell::new(ClipboardStatus::Off),
        }))
    }

    pub fn configure(&self, peer: Option<Peer>) {
        if *self.0.peer.borrow() != peer {
            self.0.peer.replace(peer);
            self.deactivate_desktop();
            self.0.status.set(ClipboardStatus::Off);
            self.0.configured.notify_one();
        }
    }

    fn selected(&self) -> Option<Peer> {
        let peer = self.0.peer.borrow().clone()?;
        self.0
            .keys
            .read()
            .ok()?
            .contains_key(&peer.fingerprint)
            .then_some(peer)
    }

    fn sharing(&self, peer: &Peer) -> bool {
        self.0.clients.clients().into_iter().any(|(config, state)| {
            state.workspace_sharing.unwrap_or(state.active)
                && config.paired_fingerprint.as_ref().map_or_else(
                    || {
                        config.port == peer.address.port()
                            && (state.ips.contains(&peer.address.ip())
                                || config.fix_ips.contains(&peer.address.ip())
                                || config
                                    .hostname
                                    .as_deref()
                                    .and_then(|host| host.parse().ok())
                                    == Some(peer.address.ip()))
                    },
                    |key| *key == peer.fingerprint,
                )
        })
    }

    fn allows(&self, peer: &Peer) -> bool {
        self.selected().as_ref() == Some(peer) && self.sharing(peer)
    }

    fn desktop_available(&self) -> bool {
        self.0
            .desktop
            .borrow_mut()
            .get_or_insert_with(Desktop::start)
            .available()
    }

    fn deactivate_desktop(&self) {
        if let Some(desktop) = self.0.desktop.borrow().as_ref() {
            desktop.controls.send_replace((false, None));
        }
    }

    pub fn status(&self) -> ClipboardStatus {
        let Some(peer) = self.selected() else {
            return ClipboardStatus::Off;
        };
        if !self.sharing(&peer) {
            return ClipboardStatus::Paused;
        }
        let _ = self.desktop_available();
        let desktop = self.0.desktop.borrow();
        let readiness = desktop
            .as_ref()
            .expect("desktop initialized")
            .available
            .load(std::sync::atomic::Ordering::Relaxed);
        if readiness == 0 {
            return ClipboardStatus::Waiting;
        }
        if readiness == 2 {
            return ClipboardStatus::Unsupported;
        }
        match self.0.status.get() {
            ClipboardStatus::Off => ClipboardStatus::PeerOffline,
            status => status,
        }
    }

    /// A separate authenticated association on the existing input port keeps
    /// bulk clipboard datagrams off the pointer/keyboard receive loop.
    pub async fn run(&self, cert: Certificate) {
        loop {
            let Some(peer) = self
                .selected()
                .filter(|peer| self.0.local < peer.fingerprint)
            else {
                self.0.configured.notified().await;
                continue;
            };
            let pause = match self.0.status.get() {
                ClipboardStatus::Unsupported => Duration::from_secs(10),
                ClipboardStatus::Waiting => Duration::from_secs(2),
                _ => HEARTBEAT,
            };
            tokio::select! {
                _ = self.0.configured.notified() => continue,
                _ = sleep(pause) => {}
            }
            if !self.allows(&peer) || !self.desktop_available() {
                continue;
            }
            let keys = Arc::new(RwLock::new(HashMap::from([(
                peer.fingerprint.clone(),
                String::new(),
            )])));
            let mut addresses = self.0.clients.peer_addresses(&peer.fingerprint);
            if !addresses.contains(&peer.address) {
                addresses.push(peer.address);
            }
            let Ok((conn, _)) = crate::connect::connect_any(
                &addresses,
                cert.clone(),
                keys,
                Some(peer.fingerprint.clone()),
                None,
            )
            .await
            else {
                self.0.status.set(ClipboardStatus::PeerOffline);
                continue;
            };
            if self.allows(&peer) {
                self.session(conn.as_ref(), peer, true).await;
            }
            let _ = conn.close().await;
        }
    }

    pub fn is_hello(frame: &[u8]) -> bool {
        frame == HELLO
    }

    pub async fn incoming(&self, conn: &dyn Conn, fingerprint: &str) {
        let Some(peer) = self.selected().filter(|peer| {
            peer.fingerprint == fingerprint
                && fingerprint < self.0.local.as_str()
                && self.sharing(peer)
                && self.desktop_available()
        }) else {
            let _ = timeout(HEARTBEAT, conn.send(&WAIT)).await;
            return;
        };
        self.session(conn, peer, false).await;
    }

    async fn session(&self, conn: &dyn Conn, peer: Peer, initiating: bool) {
        if self.0.session.replace(true) {
            return;
        }
        let _hold = SessionGuard(self.clone());
        self.0.status.set(ClipboardStatus::Waiting);
        let first = if initiating { &HELLO } else { &READY };
        if !send(conn, first).await {
            return;
        }
        let mut buffer = [0; FRAME_SIZE + 1];
        let mut heartbeat = interval(HEARTBEAT);
        let mut last_ready = Instant::now();
        let mut active = false;
        let mut updates = self
            .0
            .desktop
            .borrow()
            .as_ref()
            .expect("desktop ready")
            .updates
            .clone();
        let mut transfer = Transfer::new(!initiating);
        loop {
            if !self.allows(&peer) || !self.desktop_available() {
                return;
            }
            if active {
                if let Some(data) = transfer.next_data(Instant::now()) {
                    if !send(conn, &data).await {
                        return;
                    }
                }
            }
            let retry = transfer.next_wakeup();
            tokio::select! {
                result = conn.recv(&mut buffer) => {
                    let Ok(size) = result else { return; };
                    if !self.allows(&peer) { return; }
                    if &buffer[..size] == WAIT {
                        return;
                    }
                    match Frame::parse(&buffer[..size]) {
                        Some(Frame::Hello) if !initiating && !active => {
                            if !send(conn, &READY).await { return; }
                        }
                        Some(Frame::Ready) => {
                            last_ready = Instant::now();
                            if !active {
                                self.0.desktop.borrow().as_ref().expect("desktop ready")
                                    .controls.send_replace((true, None));
                                updates.borrow_and_update();
                                active = true;
                                self.0.status.set(ClipboardStatus::Active);
                                if !send(conn, &READY).await { return; }
                            }
                        }
                        Some(Frame::Data { revision, index, length, chunk }) if active => {
                            let (accepted, text) = transfer.receive(revision, index, length, chunk, Instant::now());
                            if let Some(text) = text {
                                self.0.desktop.borrow().as_ref().expect("desktop ready")
                                    .controls.send_replace((true, Some(text)));
                            }
                            if accepted && !send(conn, &wire::ack(revision, index)).await { return; }
                        }
                        Some(Frame::Ack { revision, index }) if active => {
                            transfer.acknowledged(revision, index, Instant::now());
                        }
                        _ => {}
                    }
                }
                _ = heartbeat.tick() => {
                    if last_ready.elapsed() >= DISCONNECTED {
                        if !active && initiating {
                            self.0.status.set(ClipboardStatus::Unsupported);
                        }
                        return;
                    }
                    let ping = if initiating && !active { &HELLO } else { &READY };
                    if !send(conn, ping).await { return; }
                }
                result = updates.changed(), if active => {
                    if result.is_err() { return; }
                    let newest = updates.borrow_and_update().clone();
                    if let Some(text) = newest {
                        transfer.copy(text, Instant::now());
                    }
                }
                _ = async {
                    if let Some(next) = retry {
                        tokio::time::sleep_until(next.into()).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
            }
        }
    }
}

struct SessionGuard(Clipboard);

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.0.deactivate_desktop();
        self.0.0.session.set(false);
        if self.0.0.status.get() == ClipboardStatus::Active {
            self.0.0.status.set(ClipboardStatus::PeerOffline);
        }
    }
}

async fn send(conn: &dyn Conn, bytes: &[u8]) -> bool {
    matches!(timeout(HEARTBEAT, conn.send(bytes)).await, Ok(Ok(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigClient;
    use tokio::net::UdpSocket;

    fn desktop_fixture(
        local: &str,
        remote: &str,
        address: SocketAddr,
    ) -> (
        Clipboard,
        watch::Sender<Option<String>>,
        watch::Receiver<Control>,
    ) {
        let clients = ClientManager::default();
        clients.add_with_config(ConfigClient {
            ips: [address.ip()].into_iter().collect(),
            hostname: None,
            device_info: None,
            paired_fingerprint: None,
            port: address.port(),
            pos: lan_mouse_ipc::Position::Right,
            offset: 0.0,
            active: true,
            enter_hook: None,
            leave_hook: None,
        });
        let authorized = Arc::new(RwLock::new(HashMap::from([(remote.into(), "peer".into())])));
        let bridge = Clipboard::new(local.into(), authorized, clients);
        let (controls, receiver) = watch::channel((false, None));
        let (events, updates) = watch::channel(None);
        bridge.0.desktop.replace(Some(Desktop {
            controls,
            updates,
            available: Arc::new(std::sync::atomic::AtomicU8::new(1)),
        }));
        bridge.configure(Some(Peer {
            fingerprint: remote.into(),
            address,
        }));
        (bridge, events, receiver)
    }

    async fn wait_for(control: &mut watch::Receiver<Control>, matches: impl Fn(&Control) -> bool) {
        timeout(Duration::from_secs(2), async {
            while !matches(&control.borrow_and_update()) {
                control.changed().await.unwrap();
            }
        })
        .await
        .expect("clipboard control did not reach expected state");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn mutually_enabled_session_syncs_both_ways_and_pause_clears_it() {
        let left = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let right = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let left_address = left.local_addr().unwrap();
        let right_address = right.local_addr().unwrap();
        left.connect(right_address).await.unwrap();
        right.connect(left_address).await.unwrap();
        let (a, a_copy, mut a_control) = desktop_fixture("a", "b", right_address);
        let (b, b_copy, mut b_control) = desktop_fixture("b", "a", left_address);
        let a_peer = a.selected().unwrap();
        a_copy.send_replace(Some("offline text".into()));
        let receiver = async {
            let mut first = [0; 8];
            let size = right.recv(&mut first).await.unwrap();
            assert!(Clipboard::is_hello(&first[..size]));
            b.incoming(&right, "a").await;
        };
        let check = async {
            wait_for(&mut a_control, |c| c.0).await;
            wait_for(&mut b_control, |c| c.0).await;
            assert!(b_control.borrow().1.is_none());
            a_copy.send_replace(Some("from KDE".into()));
            wait_for(&mut b_control, |c| c.1.as_deref() == Some("from KDE")).await;
            b_copy.send_replace(Some("from Windows".into()));
            wait_for(&mut a_control, |c| c.1.as_deref() == Some("from Windows")).await;
            b.configure(None);
            wait_for(&mut b_control, |c| !c.0).await;
        };
        timeout(Duration::from_secs(4), async {
            tokio::join!(a.session(&left, a_peer, true), receiver, check);
        })
        .await
        .unwrap();
        assert_eq!(b.status(), ClipboardStatus::Off);
        assert_ne!(a.status(), ClipboardStatus::Active);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn recipient_without_consent_never_opens_the_clipboard() {
        let left = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let right = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let left_address = left.local_addr().unwrap();
        let right_address = right.local_addr().unwrap();
        left.connect(right_address).await.unwrap();
        right.connect(left_address).await.unwrap();
        let (b, _, control) = desktop_fixture("b", "a", left_address);
        b.configure(None);
        b.incoming(&right, "a").await;
        let mut reply = [0; 8];
        let size = timeout(Duration::from_secs(1), left.recv(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&reply[..size], &WAIT);
        assert!(!control.borrow().0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dtls_listener_routes_clipboard_and_normal_input_on_one_port() {
        use crate::listen::{LanMouseListener, ListenEvent};
        use futures::StreamExt;
        use lan_mouse_proto::{MAX_EVENT_SIZE, ProtoEvent};
        tokio::task::LocalSet::new()
            .run_until(async {
                let mut a = Certificate::generate_self_signed(vec!["one".into()]).unwrap();
                let mut b = Certificate::generate_self_signed(vec!["two".into()]).unwrap();
                let fingerprint = crate::crypto::certificate_fingerprint;
                if fingerprint(&a) > fingerprint(&b) {
                    std::mem::swap(&mut a, &mut b);
                }
                let afp = fingerprint(&a);
                let bfp = fingerprint(&b);
                let port_probe = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let address = port_probe.local_addr().unwrap();
                drop(port_probe);
                let (receiver, _, mut control) = desktop_fixture(&bfp, &afp, address);
                let (control_tx, _control_rx) = tokio::sync::mpsc::unbounded_channel();
                let mut listener = LanMouseListener::new(
                    address.port(),
                    b,
                    receiver.0.keys.clone(),
                    receiver,
                    control_tx,
                )
                .await
                .unwrap();
                let keys = Arc::new(RwLock::new(HashMap::from([(bfp, "peer".into())])));
                let (normal, _) = crate::connect::connect(address, a.clone(), keys.clone())
                    .await
                    .unwrap();
                let (clipboard, _) = crate::connect::connect(address, a, keys).await.unwrap();
                let (ping, size): ([u8; MAX_EVENT_SIZE], _) = ProtoEvent::Ping.into();
                normal.send(&ping[..size]).await.unwrap();
                clipboard.send(&HELLO).await.unwrap();
                let mut buffer = [0; 32];
                let n = timeout(Duration::from_secs(1), clipboard.recv(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(&buffer[..n], &READY);
                assert!(!control.borrow().0);
                clipboard.send(&READY).await.unwrap();
                wait_for(&mut control, |state| state.0).await;
                assert!(matches!(
                    timeout(Duration::from_secs(1), listener.next())
                        .await
                        .unwrap(),
                    Some(ListenEvent::Accept { .. })
                ));
                assert!(matches!(
                    timeout(Duration::from_secs(1), listener.next())
                        .await
                        .unwrap(),
                    Some(ListenEvent::Msg {
                        event: ProtoEvent::Ping,
                        ..
                    })
                ));
                let _ = clipboard.close().await;
                let _ = normal.close().await;
                listener.terminate().await;
            })
            .await;
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a KDE Wayland session"]
    fn kde_adapter_binds_without_enabling_clipboard_reads() {
        let desktop = Desktop::start();
        for _ in 0..20 {
            if desktop.available() {
                assert!(desktop.updates.borrow().is_none());
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("could not bind the KDE Wayland data-control interface");
    }
}
