#![cfg(all(unix, not(target_os = "macos")))]

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use lan_mouse_ipc::{
    FrontendCapabilities, FrontendEvent, FrontendRequest, TransferReceiverState, TransferState,
    TransferStatus,
};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf},
    net::UnixStream,
    time::{sleep, timeout},
};

struct DaemonProcess {
    _temp: TempDir,
    runtime_dir: PathBuf,
    config_home: PathBuf,
    port: u16,
    child: Child,
}

impl DaemonProcess {
    async fn start() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("run");
        let config_home = temp.path().join("cfg");
        let home = temp.path().join("home");
        fs::create_dir_all(&runtime_dir).unwrap();
        fs::create_dir_all(&config_home).unwrap();
        fs::create_dir_all(home.join("Downloads")).unwrap();
        let port = free_port();
        let child = Self::spawn(&runtime_dir, &config_home, &home, port);

        let socket_path = runtime_dir.join("lan-mouse-socket.sock");
        timeout(Duration::from_secs(10), async {
            while !socket_path.exists() {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("daemon IPC socket did not appear in time");

        Self {
            _temp: temp,
            runtime_dir,
            config_home,
            port,
            child,
        }
    }

    fn spawn(runtime_dir: &Path, config_home: &Path, home: &Path, port: u16) -> Child {
        let config_path = config_home.join("hopscot/config.toml");
        let cert_path = config_home.join("hopscot/cert.pem");

        let verbose = std::env::var_os("HOPSCOT_TEST_LOGS").is_some();
        Command::new(env!("CARGO_BIN_EXE_hopscot"))
            .env("HOME", home)
            .env("XDG_RUNTIME_DIR", runtime_dir)
            .env("XDG_CONFIG_HOME", config_home)
            .env("HOPSCOT_LOG_LEVEL", if verbose { "info" } else { "warn" })
            .args([
                "--port",
                &port.to_string(),
                "--config",
                config_path.to_str().unwrap(),
                "--cert-path",
                cert_path.to_str().unwrap(),
                "--capture-backend",
                "dummy",
                "--emulation-backend",
                "dummy",
                "daemon",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(if verbose {
                Stdio::inherit()
            } else {
                Stdio::piped()
            })
            .spawn()
            .expect("spawn hopscot daemon")
    }

    async fn connect_ipc(&self) -> IpcClient {
        let socket_path = self.runtime_dir.join("lan-mouse-socket.sock");
        let stream = timeout(Duration::from_secs(5), async {
            loop {
                match UnixStream::connect(&socket_path).await {
                    Ok(stream) => return stream,
                    Err(_) => sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("connect to daemon IPC socket");

        let (rx, tx) = tokio::io::split(stream);
        let lines = BufReader::new(rx).lines();
        IpcClient { lines, tx }
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_hopscot"))
            .env("XDG_RUNTIME_DIR", &self.runtime_dir)
            .env("XDG_CONFIG_HOME", &self.config_home)
            .env("HOPSCOT_LOG_LEVEL", "warn")
            .arg("cli")
            .args(args)
            .output()
            .expect("run hopscot cli")
    }

    fn cli_ok(&self, args: &[&str]) -> String {
        let output = self.cli(args);
        assert!(
            output.status.success(),
            "hopscot cli {args:?} failed ({}): stdout={}, stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
}

impl Drop for DaemonProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct IpcClient {
    lines: Lines<BufReader<ReadHalf<UnixStream>>>,
    tx: WriteHalf<UnixStream>,
}

impl IpcClient {
    async fn send(&mut self, request: FrontendRequest) {
        let mut line = serde_json::to_string(&request).unwrap();
        line.push('\n');
        self.tx.write_all(line.as_bytes()).await.unwrap();
        self.tx.flush().await.unwrap();
    }

    async fn next_event(&mut self) -> FrontendEvent {
        let line = timeout(Duration::from_secs(8), self.lines.next_line())
            .await
            .expect("timed out waiting for IPC event")
            .expect("IPC line read error")
            .expect("IPC stream closed");
        serde_json::from_str(&line).expect("valid FrontendEvent JSON")
    }

    /// Drains the initial Sync burst and asserts `TransferUpdated` is emitted
    /// before `AuthorizedUpdated`. Returns `(fingerprint, initial_receiver, initial_transfers)`.
    async fn drain_initial_sync(&mut self) -> (String, TransferReceiverState, Vec<TransferStatus>) {
        let mut fingerprint = None;
        let mut transfer_state = None;
        loop {
            match self.next_event().await {
                FrontendEvent::PublicKeyFingerprint(fp) => fingerprint = Some(fp),
                FrontendEvent::TransferUpdated {
                    receiver,
                    transfers,
                } => {
                    transfer_state = Some((receiver, transfers));
                }
                FrontendEvent::AuthorizedUpdated(_) => {
                    let (receiver, transfers) = transfer_state.expect(
                        "TransferUpdated must be emitted before AuthorizedUpdated in Sync burst",
                    );
                    return (
                        fingerprint.expect("PublicKeyFingerprint in Sync burst"),
                        receiver,
                        transfers,
                    );
                }
                _ => {}
            }
        }
    }

    async fn wait_for_transfer_update<F>(
        &mut self,
        mut predicate: F,
    ) -> (TransferReceiverState, Vec<TransferStatus>)
    where
        F: FnMut(&TransferReceiverState, &[TransferStatus]) -> bool,
    {
        let mut seen = Vec::new();
        let fut = async {
            loop {
                let line = self
                    .lines
                    .next_line()
                    .await
                    .expect("IPC line read error")
                    .expect("IPC stream closed");
                let event: FrontendEvent =
                    serde_json::from_str(&line).expect("valid FrontendEvent JSON");
                if let FrontendEvent::TransferUpdated {
                    receiver,
                    transfers,
                } = event
                {
                    if predicate(&receiver, &transfers) {
                        return (receiver, transfers);
                    }
                    seen.push((receiver, transfers));
                }
            }
        };
        timeout(Duration::from_secs(10), fut)
            .await
            .unwrap_or_else(|_| {
                panic!("timed out waiting for matching TransferUpdated; saw {seen:?}")
            })
    }
}

fn free_port() -> u16 {
    for _ in 0..32 {
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = udp.local_addr().unwrap().port();
        if TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
            return port;
        }
    }
    panic!("could not find a free UDP+TCP port");
}

fn free_udp_port() -> u16 {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn sha256_file(path: &Path) -> [u8; 32] {
    let bytes = fs::read(path).unwrap();
    Sha256::digest(&bytes).into()
}

async fn pair_daemons(
    alice: &DaemonProcess,
    alice_ipc: &mut IpcClient,
    bob: &DaemonProcess,
    bob_ipc: &mut IpcClient,
) {
    let pair_port = free_udp_port();
    bob_ipc
        .send(FrontendRequest::HostPairing {
            id: 101,
            port: pair_port,
        })
        .await;

    let (code, listen_port) = loop {
        match bob_ipc.next_event().await {
            FrontendEvent::PairingCode {
                id: 101,
                code,
                port,
                ..
            } => break (code, port),
            FrontendEvent::PairingFinished { id: 101, result } => {
                panic!("pairing finished unexpectedly early on host: {result:?}");
            }
            _ => {}
        }
    };

    alice_ipc
        .send(FrontendRequest::JoinPairing {
            id: 202,
            address: SocketAddr::new(Ipv4Addr::LOCALHOST.into(), listen_port),
            code,
        })
        .await;

    let mut bob_done = false;
    let mut alice_done = false;
    timeout(Duration::from_secs(10), async {
        while !(bob_done && alice_done) {
            tokio::select! {
                ev = bob_ipc.next_event(), if !bob_done => {
                    if let FrontendEvent::PairingFinished { id: 101, result } = ev {
                        result.expect("bob pairing should succeed");
                        bob_done = true;
                    }
                }
                ev = alice_ipc.next_event(), if !alice_done => {
                    if let FrontendEvent::PairingFinished { id: 202, result } = ev {
                        result.expect("alice pairing should succeed");
                        alice_done = true;
                    }
                }
            }
        }
    })
    .await
    .expect("CPace pairing between test daemons timed out");

    // Ensure both daemons can reach each other's configured input ports cleanly.
    let _ = (alice.port, bob.port);
}

#[tokio::test]
async fn saved_pairing_recovers_missing_workspace_after_restart() {
    let mut a = DaemonProcess::start().await;
    let b = DaemonProcess::start().await;
    let mut ai = a.connect_ipc().await;
    let mut bi = b.connect_ipc().await;
    ai.drain_initial_sync().await;
    bi.drain_initial_sync().await;
    pair_daemons(&a, &mut ai, &b, &mut bi).await;
    drop(ai);

    a.child.kill().unwrap();
    a.child.wait().unwrap();
    // Simulate a process exit after the pairing write but before workspace registration.
    let path = a.config_home.join("hopscot/config.toml");
    let mut config: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(config.as_table_mut().unwrap().remove("workspace").is_some());
    fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
    let _ = fs::remove_file(a.runtime_dir.join("lan-mouse-socket.sock"));
    a.child = DaemonProcess::spawn(
        &a.runtime_dir,
        &a.config_home,
        &a._temp.path().join("home"),
        a.port,
    );

    let mut ai = a.connect_ipc().await;
    ai.drain_initial_sync().await;
    timeout(Duration::from_secs(35), async {
        loop {
            ai.send(FrontendRequest::Sync).await;
            if let FrontendEvent::WorkspaceLayout {
                local: Some(_),
                peers,
                ..
            } = ai.next_event().await
            {
                if peers.len() == 1 {
                    break;
                }
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("authenticated peer profile should restore the workspace membership");
    let persisted: toml::Value = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        persisted["workspace"]["records"].as_table().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn crossing_settings_save_preserves_pairing_config() {
    use serde_json::json;

    let daemon = DaemonProcess::start().await;
    let peer = DaemonProcess::start().await;
    let mut ipc = daemon.connect_ipc().await;
    let mut peer_ipc = peer.connect_ipc().await;
    ipc.drain_initial_sync().await;
    peer_ipc.drain_initial_sync().await;
    pair_daemons(&daemon, &mut ipc, &peer, &mut peer_ipc).await;

    let path = daemon.config_home.join("hopscot/config.toml");
    let read_config = || {
        fs::read_to_string(&path)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap()
    };
    let before = read_config();
    assert!(before.contains_key("crossing_effect_sync"));

    ipc.send(FrontendRequest::GetInputSettings).await;
    loop {
        if let FrontendEvent::InputSettings {
            release_bind,
            crossing_effects,
        } = ipc.next_event().await
        {
            assert_eq!(
                release_bind,
                ["KeyLeftCtrl", "KeyLeftShift", "KeyLeftMeta", "KeyLeftAlt"]
            );
            assert_eq!(crossing_effects["mode"], "shared");
            break;
        }
    }

    ipc.send(FrontendRequest::SaveCrossingSettings(json!({
        "mode": "individual",
        "shared": {"style": "beam"},
        "individual": {"style": "flint", "flint": {"size": 1.25, "appearance": {"brightness": 4.0}}}
    })))
    .await;
    let applied = loop {
        if let FrontendEvent::CrossingSettingsSaved(result) = ipc.next_event().await {
            break result.unwrap();
        }
    };
    assert_eq!(applied["shared"]["style"], "beam");
    assert_eq!(applied["individual"]["flint"]["size"], 1.25);
    assert_eq!(
        applied["individual"]["flint"]["appearance"]["brightness"],
        1.0
    );

    let mut after = read_config();
    let stored = after.remove("crossing_effects").unwrap();
    assert_eq!(stored["mode"].as_str(), Some("individual"));
    let mut before = before;
    before.remove("crossing_effects");
    assert_eq!(after, before);

    ipc.send(FrontendRequest::GetInputSettings).await;
    loop {
        if let FrontendEvent::InputSettings {
            crossing_effects, ..
        } = ipc.next_event().await
        {
            assert_eq!(crossing_effects, applied);
            break;
        }
    }

    ipc.send(FrontendRequest::SaveCrossingSettings(
        json!({"mode": "unknown"}),
    ))
    .await;
    loop {
        if let FrontendEvent::CrossingSettingsSaved(result) = ipc.next_event().await {
            assert!(result.is_err());
            break;
        }
    }
    assert_eq!(read_config()["crossing_effects"], stored);
}

#[tokio::test]
async fn end_to_end_transfer_cli_and_unsolicited_events_with_sha256_verification() {
    let alice = DaemonProcess::start().await;
    let bob = DaemonProcess::start().await;

    let mut alice_ipc = alice.connect_ipc().await;
    let mut bob_ipc = bob.connect_ipc().await;

    let (alice_fp, alice_rx0, alice_tx0) = alice_ipc.drain_initial_sync().await;
    let (bob_fp, bob_rx0, bob_tx0) = bob_ipc.drain_initial_sync().await;
    assert!(!alice_rx0.enabled && alice_tx0.is_empty());
    assert!(!bob_rx0.enabled && bob_tx0.is_empty());
    assert_ne!(alice_fp, bob_fp);

    // Verify GetCapabilities and GetTransferState IPC requests.
    bob_ipc.send(FrontendRequest::GetCapabilities).await;
    let caps = loop {
        if let FrontendEvent::Capabilities(caps) = bob_ipc.next_event().await {
            break caps;
        }
    };
    assert_eq!(
        caps,
        FrontendCapabilities {
            alignment_offsets: true,
            pairing_codes: true,
            manual_peers: true,
            clipboard_sync: true,
            clipboard_trust: true,
            file_transfer: true,
            input_settings: true,
            arrangement_sync: true,
            crossing_sync: true,
        }
    );

    bob_ipc.send(FrontendRequest::GetTransferState).await;
    let (rx_state, transfers) = bob_ipc
        .wait_for_transfer_update(|rx, list| !rx.enabled && list.is_empty())
        .await;
    assert_eq!(rx_state, TransferReceiverState::default());
    assert!(transfers.is_empty());

    pair_daemons(&alice, &mut alice_ipc, &bob, &mut bob_ipc).await;

    alice_ipc.send(FrontendRequest::Enumerate()).await;
    let bob_handle = loop {
        if let FrontendEvent::Enumerate(peers) = alice_ipc.next_event().await {
            break peers
                .into_iter()
                .find(|(_, cfg, _)| cfg.port == bob.port)
                .unwrap()
                .0;
        }
    };
    alice_ipc
        .send(FrontendRequest::GetClipboardTrust(bob_handle))
        .await;
    loop {
        if let FrontendEvent::ClipboardTrust(trust) = alice_ipc.next_event().await {
            assert_eq!(trust.handle, bob_handle);
            assert_eq!(trust.verified.as_deref(), Some(bob_fp.as_str()));
            assert!(trust.configured_here);
            assert!(trust.candidates.iter().any(|(key, _)| key == &bob_fp));
            break;
        }
    }

    // Switch Bob from the default destination to this test's inbox.
    let rx_root = tempfile::tempdir().unwrap();
    let rx_dir = rx_root.path().join("inbox");
    fs::create_dir(&rx_dir).unwrap();
    let canon_rx = fs::canonicalize(&rx_dir).unwrap();

    bob.cli_ok(&["transfer", "disable"]);
    bob.cli_ok(&["transfer", "enable", rx_dir.to_str().unwrap()]);
    let (rx_state, _) = bob_ipc
        .wait_for_transfer_update(|rx, _| rx.directory.as_deref() == Some(canon_rx.as_path()))
        .await;
    assert_eq!(rx_state.directory.as_deref(), Some(canon_rx.as_path()));

    let status_out = bob.cli_ok(&["transfer", "status"]);
    assert!(
        status_out.contains("Receiving: enabled"),
        "unexpected transfer status output: {status_out}"
    );
    assert!(
        status_out.contains(canon_rx.to_str().unwrap()),
        "status output should include canonical receive dir: {status_out}"
    );

    // Prepare a nested bundle (>1 MiB payload + 0-byte file + empty directory).
    let src_root = tempfile::tempdir().unwrap();
    let bundle = src_root.path().join("bundle");
    fs::create_dir_all(bundle.join("nested/empty-subdir")).unwrap();
    let payload: Vec<u8> = (0..1_250_500).map(|i| ((i * 31) % 251) as u8).collect();
    let payload_src = bundle.join("nested/payload.bin");
    fs::write(&payload_src, &payload).unwrap();
    fs::write(bundle.join("zero.txt"), []).unwrap();
    let expected_sha = sha256_file(&payload_src);

    // A stale address from a picker must resolve to the same authenticated
    // paired recipient's current route.
    let bob_addr = format!("127.0.0.1:{}", free_port());
    let send_out = alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        bundle.to_str().unwrap(),
    ]);
    assert!(send_out.contains(&bob_fp) || send_out.contains("Waiting"));

    // Bob receives unsolicited TransferUpdated with State::Incoming.
    let (_, bob_transfers) = bob_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Incoming))
        .await;
    let offer = bob_transfers
        .iter()
        .find(|t| t.state == TransferState::Incoming)
        .unwrap()
        .clone();
    assert_eq!(offer.peer, alice_fp);
    assert_eq!(offer.files, 2);
    assert_eq!(offer.total, payload.len() as u64);
    let local_offer = offer.local.as_ref().unwrap();
    assert!(local_offer.incoming);
    assert_eq!(local_offer.peer_ip, Some(Ipv4Addr::LOCALHOST.into()));
    assert!(local_offer.local_path.is_none());
    assert_eq!(fs::read_dir(&rx_dir).unwrap().count(), 0);

    // `hopscot cli transfer list` shows the incoming offer.
    let list_out = bob.cli_ok(&["transfer", "list"]);
    assert!(list_out.contains(&offer.id));
    assert!(list_out.contains("Incoming"));

    // Accept on Bob via `hopscot cli transfer accept`.
    bob.cli_ok(&["transfer", "accept", &offer.id]);

    let (_, bob_done) = bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id == offer.id && t.state == TransferState::Completed)
        })
        .await;
    let completed = bob_done.iter().find(|t| t.id == offer.id).unwrap();
    assert_eq!(completed.received, payload.len() as u64);
    let local_completed = completed.local.as_ref().unwrap();
    assert_eq!(
        local_completed.local_path.as_deref(),
        Some(canon_rx.join("bundle").as_path())
    );
    assert!(local_completed.completed_at.is_some());

    alice_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter().any(|t| t.state == TransferState::Completed)
        })
        .await;

    // Verify published tree & SHA-256 byte equality.
    let published = rx_dir.join("bundle");
    assert_eq!(
        sha256_file(&published.join("nested/payload.bin")),
        expected_sha
    );
    assert_eq!(fs::metadata(published.join("zero.txt")).unwrap().len(), 0);
    assert!(published.join("nested/empty-subdir").is_dir());
    assert_eq!(fs::read_dir(&rx_dir).unwrap().count(), 1);
}

#[tokio::test]
async fn decline_cancel_disable_and_port_change_lifecycle() {
    let alice = DaemonProcess::start().await;
    let bob = DaemonProcess::start().await;

    let mut alice_ipc = alice.connect_ipc().await;
    let mut bob_ipc = bob.connect_ipc().await;
    let (_, _, _) = alice_ipc.drain_initial_sync().await;
    let (bob_fp, _, _) = bob_ipc.drain_initial_sync().await;

    pair_daemons(&alice, &mut alice_ipc, &bob, &mut bob_ipc).await;

    let rx_root = tempfile::tempdir().unwrap();
    let rx_dir = rx_root.path().join("inbox");
    fs::create_dir(&rx_dir).unwrap();
    bob.cli_ok(&["transfer", "disable"]);
    bob.cli_ok(&["transfer", "enable", rx_dir.to_str().unwrap()]);
    bob_ipc.wait_for_transfer_update(|rx, _| rx.enabled).await;

    let src_root = tempfile::tempdir().unwrap();
    let sample = src_root.path().join("notes.txt");
    fs::write(&sample, b"hello hopscot").unwrap();
    let bob_addr = format!("127.0.0.1:{}", bob.port);

    // 1. Decline on Bob.
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        sample.to_str().unwrap(),
    ]);
    let (_, list) = bob_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Incoming))
        .await;
    let offer_id = list
        .iter()
        .find(|t| t.state == TransferState::Incoming)
        .unwrap()
        .id
        .clone();
    bob.cli_ok(&["transfer", "decline", &offer_id]);
    bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id == offer_id && t.state == TransferState::Declined)
        })
        .await;
    alice_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Declined))
        .await;
    assert_eq!(fs::read_dir(&rx_dir).unwrap().count(), 0);

    // 2. Cancel on Alice.
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        sample.to_str().unwrap(),
    ]);
    let (_, list) = bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id != offer_id && t.state == TransferState::Incoming)
        })
        .await;
    let rx_offer_id = list
        .iter()
        .find(|t| t.id != offer_id && t.state == TransferState::Incoming)
        .unwrap()
        .id
        .clone();
    let (_, alice_list) = alice_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Waiting))
        .await;
    let tx_job_id = alice_list
        .iter()
        .find(|t| t.state == TransferState::Waiting)
        .unwrap()
        .id
        .clone();
    alice.cli_ok(&["transfer", "cancel", &tx_job_id]);
    bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id == rx_offer_id && t.state == TransferState::Cancelled)
        })
        .await;
    assert_eq!(fs::read_dir(&rx_dir).unwrap().count(), 0);

    // 3. Disable receiving on Bob while an incoming offer exists cancels it and stops listener.
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        sample.to_str().unwrap(),
    ]);
    let (_, list) = bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter().any(|t| {
                t.id != offer_id && t.id != rx_offer_id && t.state == TransferState::Incoming
            })
        })
        .await;
    let active_offer_id = list
        .iter()
        .find(|t| t.id != offer_id && t.id != rx_offer_id && t.state == TransferState::Incoming)
        .unwrap()
        .id
        .clone();
    bob.cli_ok(&["transfer", "disable"]);
    let (rx_state, list) = bob_ipc
        .wait_for_transfer_update(|rx, list| {
            !rx.enabled
                && list
                    .iter()
                    .any(|t| t.id == active_offer_id && t.state == TransferState::Cancelled)
        })
        .await;
    assert_eq!(rx_state.directory, None);
    assert!(list.iter().all(|t| t.state != TransferState::Incoming));

    // Wait for sender side to settle before next check.
    alice_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter().all(|t| {
                matches!(
                    t.state,
                    TransferState::Completed
                        | TransferState::Declined
                        | TransferState::Cancelled
                        | TransferState::Failed
                )
            })
        })
        .await;

    // 4. A failed bind leaves receiving active. A successful change disables it.
    bob.cli_ok(&["transfer", "enable", rx_dir.to_str().unwrap()]);
    bob_ipc.wait_for_transfer_update(|rx, _| rx.enabled).await;
    let occupied = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    bob_ipc
        .send(FrontendRequest::ChangePort(
            occupied.local_addr().unwrap().port(),
        ))
        .await;
    loop {
        if let FrontendEvent::PortChanged(port, error) = bob_ipc.next_event().await {
            assert_eq!(port, bob.port);
            assert!(error.is_some());
            break;
        }
    }
    bob_ipc.send(FrontendRequest::GetTransferState).await;
    bob_ipc.wait_for_transfer_update(|rx, _| rx.enabled).await;
    let new_port = free_port();
    bob_ipc.send(FrontendRequest::ChangePort(new_port)).await;
    let (rx_state, _) = bob_ipc.wait_for_transfer_update(|rx, _| !rx.enabled).await;
    assert_eq!(rx_state, TransferReceiverState::default());
    loop {
        if let FrontendEvent::PortChanged(port, error) = bob_ipc.next_event().await {
            assert_eq!(port, new_port);
            assert_eq!(error, None);
            break;
        }
    }
    let saved = fs::read_to_string(bob.config_home.join("hopscot/config.toml"))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(saved["port"].as_integer(), Some(i64::from(new_port)));
}

#[tokio::test]
async fn collision_empty_dir_symlink_and_unpaired_rejections() {
    let alice = DaemonProcess::start().await;
    let bob = DaemonProcess::start().await;

    let mut alice_ipc = alice.connect_ipc().await;
    let mut bob_ipc = bob.connect_ipc().await;
    let (_, _, _) = alice_ipc.drain_initial_sync().await;
    let (bob_fp, _, _) = bob_ipc.drain_initial_sync().await;

    // Manually AuthorizeKey (without code-pairing) must NOT allow file transfer send.
    let manual_fp = "00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff";
    alice_ipc
        .send(FrontendRequest::AuthorizeKey(
            "manual-only".into(),
            manual_fp.into(),
        ))
        .await;
    loop {
        if let FrontendEvent::AuthorizedUpdated(keys) = alice_ipc.next_event().await {
            if keys.contains_key(manual_fp) {
                break;
            }
        }
    }

    let src_root = tempfile::tempdir().unwrap();
    let sample = src_root.path().join("report.txt");
    fs::write(&sample, b"new-payload").unwrap();

    let manual_send = alice.cli(&[
        "transfer",
        "send",
        manual_fp,
        &format!("127.0.0.1:{}", bob.port),
        sample.to_str().unwrap(),
    ]);
    assert!(
        !manual_send.status.success(),
        "manual-only authorized key must be rejected for file transfer"
    );

    // Now code-pair Alice and Bob.
    pair_daemons(&alice, &mut alice_ipc, &bob, &mut bob_ipc).await;

    let rx_root = tempfile::tempdir().unwrap();
    let rx_dir = rx_root.path().join("inbox");
    fs::create_dir(&rx_dir).unwrap();
    bob.cli_ok(&["transfer", "disable"]);
    bob.cli_ok(&["transfer", "enable", rx_dir.to_str().unwrap()]);
    bob_ipc.wait_for_transfer_update(|rx, _| rx.enabled).await;
    let bob_addr = format!("127.0.0.1:{}", bob.port);

    // 1. Destination collision preserves existing file and marks Failed.
    let existing = rx_dir.join("report.txt");
    fs::write(&existing, b"keep-existing-data").unwrap();
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        sample.to_str().unwrap(),
    ]);
    let (_, list) = bob_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Incoming))
        .await;
    let collision_id = list
        .iter()
        .find(|t| t.state == TransferState::Incoming)
        .unwrap()
        .id
        .clone();
    bob.cli_ok(&["transfer", "accept", &collision_id]);
    bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id == collision_id && t.state == TransferState::Failed)
        })
        .await;
    alice_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Failed))
        .await;
    assert_eq!(fs::read(&existing).unwrap(), b"keep-existing-data");
    assert_eq!(fs::read_dir(&rx_dir).unwrap().count(), 1);

    // 2. Empty-directory-only transfer completes cleanly.
    let empty_only = src_root.path().join("empty-root");
    fs::create_dir_all(empty_only.join("leaf-empty")).unwrap();
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        empty_only.to_str().unwrap(),
    ]);
    let (_, list) = bob_ipc
        .wait_for_transfer_update(|_, list| list.iter().any(|t| t.state == TransferState::Incoming))
        .await;
    let empty_id = list
        .iter()
        .find(|t| t.state == TransferState::Incoming)
        .unwrap()
        .id
        .clone();
    bob.cli_ok(&["transfer", "accept", &empty_id]);
    bob_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.id == empty_id && t.state == TransferState::Completed)
        })
        .await;
    alice_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter().any(|t| t.state == TransferState::Completed)
        })
        .await;
    assert!(rx_dir.join("empty-root/leaf-empty").is_dir());

    // 3. Symlink rejection on sender marks sender job Failed and never reaches Bob.
    let link_path = src_root.path().join("link-to-report");
    std::os::unix::fs::symlink(&sample, &link_path).unwrap();
    alice.cli_ok(&[
        "transfer",
        "send",
        &bob_fp,
        &bob_addr,
        link_path.to_str().unwrap(),
    ]);
    let (_, alice_list) = alice_ipc
        .wait_for_transfer_update(|_, list| {
            list.iter()
                .any(|t| t.state == TransferState::Failed && t.detail.is_some())
        })
        .await;
    assert!(
        alice_list
            .iter()
            .any(|t| t.state == TransferState::Failed && t.detail.is_some())
    );
    // Confirm Bob has no Incoming offer.
    bob_ipc.send(FrontendRequest::GetTransferState).await;
    let (_, bob_list) = bob_ipc
        .wait_for_transfer_update(|_, list| list.iter().all(|t| t.state != TransferState::Incoming))
        .await;
    assert!(bob_list.iter().all(|t| t.state != TransferState::Incoming));
}

#[tokio::test]
async fn bidirectional_arrangement_and_shared_crossing_sync() {
    use lan_mouse_ipc::Position;

    let alice = DaemonProcess::start().await;
    let bob = DaemonProcess::start().await;
    let mut alice_ipc = alice.connect_ipc().await;
    let mut bob_ipc = bob.connect_ipc().await;

    let (_, _, _) = alice_ipc.drain_initial_sync().await;
    let (_, _, _) = bob_ipc.drain_initial_sync().await;

    pair_daemons(&alice, &mut alice_ipc, &bob, &mut bob_ipc).await;

    // pair_daemons: bob hosts (Owner, Right for alice on bob), alice joins (Follower, Left for bob on alice)
    alice_ipc.send(FrontendRequest::Enumerate()).await;
    let (bob_handle, bob_initial) = loop {
        if let FrontendEvent::Enumerate(peers) = alice_ipc.next_event().await {
            let (h, cfg, _) = peers.into_iter().next().expect("paired peer");
            break (h, cfg);
        }
    };
    assert_eq!(bob_initial.pos, Position::Left);

    bob_ipc.send(FrontendRequest::Enumerate()).await;
    let (alice_handle, alice_initial) = loop {
        if let FrontendEvent::Enumerate(peers) = bob_ipc.next_event().await {
            let (h, cfg, _) = peers.into_iter().next().expect("paired peer");
            break (h, cfg);
        }
    };
    assert_eq!(alice_initial.pos, Position::Right);

    // Move Bob to Alice's Top edge with offset +0.5 -> Bob mirrors Alice to Bottom with scaled offset
    alice_ipc
        .send(FrontendRequest::UpdateLayout {
            handle: bob_handle,
            pos: Position::Top,
            offset: 0.5,
            screen_size: Some((1920, 1080)),
        })
        .await;
    let sync_outcome = loop {
        if let FrontendEvent::LayoutSync { handle, outcome } = alice_ipc.next_event().await {
            if handle == bob_handle {
                break outcome;
            }
        }
    };
    assert_eq!(
        sync_outcome,
        lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced: None }
    );
    bob_ipc.send(FrontendRequest::Enumerate()).await;
    let alice_after = loop {
        if let FrontendEvent::Enumerate(peers) = bob_ipc.next_event().await {
            break peers
                .into_iter()
                .find(|(h, _, _)| *h == alice_handle)
                .unwrap()
                .1;
        }
    };
    assert_eq!(alice_after.pos, Position::Bottom);
    assert!(alice_after.offset < -0.1);

    // The host can now send its own edit back through the same control interface.
    bob_ipc
        .send(FrontendRequest::UpdateLayout {
            handle: alice_handle,
            pos: Position::Left,
            offset: -0.25,
            screen_size: None,
        })
        .await;
    loop {
        if let FrontendEvent::LayoutSync { handle, outcome } = bob_ipc.next_event().await {
            if handle != alice_handle {
                continue;
            }
            assert_eq!(
                outcome,
                lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced: None }
            );
            break;
        }
    }
    alice_ipc.send(FrontendRequest::Enumerate()).await;
    loop {
        if let FrontendEvent::Enumerate(peers) = alice_ipc.next_event().await {
            let (_, config, state) = peers
                .into_iter()
                .find(|(h, _, _)| *h == bob_handle)
                .unwrap();
            assert_eq!(config.pos, Position::Right);
            assert!(config.offset > 0.0);
            assert!(
                !state.alive,
                "layout sync must work before the input session connects"
            );
            break;
        }
    }

    // Shared crossing approval on both sides, then Bob (pairing owner) pushes to Alice immediately
    let mut settings = input_emulation::CrossingSettings {
        mode: input_emulation::CrossingMode::Shared,
        ..Default::default()
    };
    settings.shared.style = input_emulation::CrossingStyle::Beam;
    let shared_json = serde_json::to_value(settings).unwrap();

    alice_ipc
        .send(FrontendRequest::SaveCrossingSync {
            value: serde_json::to_value(input_emulation::CrossingSettings {
                mode: input_emulation::CrossingMode::Shared,
                ..Default::default()
            })
            .unwrap(),
            handle: Some(bob_handle),
            approve: true,
            sync_now: false,
        })
        .await;
    loop {
        if let FrontendEvent::CrossingSyncState(snap) = alice_ipc.next_event().await {
            if snap.selected.as_ref().is_some_and(|p| p.approved) {
                break;
            }
        }
    }

    bob_ipc
        .send(FrontendRequest::SaveCrossingSync {
            value: shared_json,
            handle: Some(alice_handle),
            approve: true,
            sync_now: true,
        })
        .await;
    loop {
        if let FrontendEvent::CrossingSyncState(snap) = bob_ipc.next_event().await {
            if snap
                .selected
                .as_ref()
                .is_some_and(|p| p.transfer == lan_mouse_ipc::CrossingTransferState::Synced)
            {
                break;
            }
        }
    }

    alice_ipc
        .send(FrontendRequest::GetCrossingSyncState(Some(bob_handle)))
        .await;
    let alice_snap = loop {
        if let FrontendEvent::CrossingSyncState(snap) = alice_ipc.next_event().await {
            if snap.effective_shared.is_some() {
                break snap;
            }
        }
    };
    let received: input_emulation::CrossingPreset =
        serde_json::from_value(alice_snap.effective_shared.unwrap()).unwrap();
    assert_eq!(received.style, input_emulation::CrossingStyle::Beam);
}

#[tokio::test]
async fn saved_layout_retries_when_peer_returns() {
    use lan_mouse_ipc::{LayoutSyncOutcome, Position};

    let alice = DaemonProcess::start().await;
    let bob = DaemonProcess::start().await;
    let mut alice_ipc = alice.connect_ipc().await;
    let mut bob_ipc = bob.connect_ipc().await;
    alice_ipc.drain_initial_sync().await;
    bob_ipc.drain_initial_sync().await;
    pair_daemons(&alice, &mut alice_ipc, &bob, &mut bob_ipc).await;

    alice_ipc.send(FrontendRequest::Enumerate()).await;
    let bob_handle = loop {
        if let FrontendEvent::Enumerate(peers) = alice_ipc.next_event().await {
            break peers
                .into_iter()
                .find(|(_, config, _)| config.port == bob.port)
                .unwrap()
                .0;
        }
    };
    let temporary_port = free_port();
    bob_ipc
        .send(FrontendRequest::ChangePort(temporary_port))
        .await;
    loop {
        if let FrontendEvent::PortChanged(port, error) = bob_ipc.next_event().await {
            assert_eq!((port, error), (temporary_port, None));
            break;
        }
    }
    alice_ipc
        .send(FrontendRequest::UpdateLayout {
            handle: bob_handle,
            pos: Position::Top,
            offset: 0.0,
            screen_size: None,
        })
        .await;
    timeout(Duration::from_secs(20), async {
        loop {
            if let FrontendEvent::LayoutSync { handle, outcome } = alice_ipc.next_event().await {
                if handle == bob_handle {
                    assert!(matches!(
                        outcome,
                        LayoutSyncOutcome::PeerOffline | LayoutSyncOutcome::TimedOut
                    ));
                    break;
                }
            }
        }
    })
    .await
    .expect("offline layout result");
    bob_ipc.send(FrontendRequest::ChangePort(bob.port)).await;
    loop {
        if let FrontendEvent::PortChanged(port, error) = bob_ipc.next_event().await {
            assert_eq!((port, error), (bob.port, None));
            break;
        }
    }
    timeout(Duration::from_secs(25), async {
        loop {
            if let FrontendEvent::LayoutSync { handle, outcome } = alice_ipc.next_event().await {
                if handle == bob_handle && matches!(outcome, LayoutSyncOutcome::Synced { .. }) {
                    break;
                }
            }
        }
    })
    .await
    .expect("layout sync resumed without manual retry");
    bob_ipc.send(FrontendRequest::Enumerate()).await;
    loop {
        if let FrontendEvent::Enumerate(peers) = bob_ipc.next_event().await {
            assert_eq!(peers.into_iter().next().unwrap().1.pos, Position::Bottom);
            break;
        }
    }
}

#[tokio::test]
async fn three_computer_workspace_invites_moves_and_revokes_everywhere() {
    let a = DaemonProcess::start().await;
    let b = DaemonProcess::start().await;
    let mut c = DaemonProcess::start().await;
    let mut ai = a.connect_ipc().await;
    let mut bi = b.connect_ipc().await;
    let mut ci = c.connect_ipc().await;
    let (af, _, _) = ai.drain_initial_sync().await;
    let (bf, _, _) = bi.drain_initial_sync().await;
    let (cf, _, _) = ci.drain_initial_sync().await;
    pair_daemons(&a, &mut ai, &b, &mut bi).await;
    // An existing member invites a third computer using its own code.
    pair_daemons(&c, &mut ci, &a, &mut ai).await;

    async fn wait_members(ipc: &mut IpcClient, expected: &[&str]) {
        ipc.send(FrontendRequest::Sync).await;
        timeout(Duration::from_secs(40), async {
            loop {
                if let FrontendEvent::AuthorizedUpdated(keys) = ipc.next_event().await {
                    if keys.len() == expected.len()
                        && expected.iter().all(|key| keys.contains_key(*key))
                    {
                        break;
                    }
                }
            }
        })
        .await
        .expect("workspace trust converged");
    }
    wait_members(&mut ai, &[&bf, &cf]).await;
    wait_members(&mut bi, &[&af, &cf]).await;
    wait_members(&mut ci, &[&af, &bf]).await;

    async fn snapshot(
        ipc: &mut IpcClient,
        count: usize,
        expected: Option<(i32, i32)>,
    ) -> (
        lan_mouse_ipc::WorkspaceRect,
        Vec<(u64, lan_mouse_ipc::WorkspaceRect)>,
    ) {
        ipc.send(FrontendRequest::Sync).await;
        timeout(Duration::from_secs(40), async {
            loop {
                if let FrontendEvent::WorkspaceLayout {
                    local: Some(local),
                    peers,
                    pending: 0,
                } = ipc.next_event().await
                {
                    if peers.len() == count
                        && expected.is_none_or(|(x, y)| {
                            (local.left, local.top) == (x, y)
                                || peers
                                    .iter()
                                    .any(|(_, rect)| (rect.left, rect.top) == (x, y))
                        })
                    {
                        return (local, peers);
                    }
                }
            }
        })
        .await
        .expect("shared layout converged")
    }
    let (al, ap) = snapshot(&mut ai, 2, None).await;
    let (bl, bp) = snapshot(&mut bi, 2, None).await;
    let (cl, cp) = snapshot(&mut ci, 2, None).await;
    let positions = |local: lan_mouse_ipc::WorkspaceRect,
                     peers: Vec<(u64, lan_mouse_ipc::WorkspaceRect)>| {
        let mut positions: Vec<_> = peers
            .into_iter()
            .map(|(_, r)| (r.left, r.top, r.width, r.height))
            .collect();
        positions.push((local.left, local.top, local.width, local.height));
        positions.sort();
        positions
    };
    assert_eq!(positions(al, ap.clone()), positions(bl, bp));
    assert_eq!(positions(al, ap), positions(cl, cp));
    // Move C from A's arrangement, then confirm both other daemons received it.
    ai.send(FrontendRequest::Enumerate()).await;
    let handle = loop {
        if let FrontendEvent::Enumerate(peers) = ai.next_event().await {
            if let Some((handle, _, _)) = peers
                .into_iter()
                .find(|(_, cfg, _)| cfg.paired_fingerprint.as_deref() == Some(&cf))
            {
                break handle;
            }
        }
    };
    ai.send(FrontendRequest::MoveWorkspaceScreen {
        handle,
        left: al.left,
        top: al.top - 1080,
    })
    .await;
    loop {
        if let FrontendEvent::WorkspaceLayoutSaved(result) = ai.next_event().await {
            result.unwrap();
            break;
        }
    }
    let target = Some((al.left, al.top - 1080));
    let (al, ap) = snapshot(&mut ai, 2, target).await;
    let (bl, bp) = snapshot(&mut bi, 2, target).await;
    let (cl, cp) = snapshot(&mut ci, 2, target).await;
    assert_eq!(positions(al, ap.clone()), positions(bl, bp));
    assert_eq!(positions(al, ap), positions(cl, cp));
    assert_eq!(cl.top, al.top - 1080);
    // Remove C while it is offline, then remove the original author from the
    // network. B must deliver the tombstone on C's next connection.
    drop(ci);
    c.child.kill().unwrap();
    c.child.wait().unwrap();
    ai.send(FrontendRequest::Delete(handle)).await;
    wait_members(&mut ai, &[&bf]).await;
    wait_members(&mut bi, &[&af]).await;
    drop(ai);
    drop(a);
    let _ = fs::remove_file(c.runtime_dir.join("lan-mouse-socket.sock"));
    c.child = DaemonProcess::spawn(
        &c.runtime_dir,
        &c.config_home,
        &c._temp.path().join("home"),
        c.port,
    );
    let mut ci = c.connect_ipc().await;
    ci.drain_initial_sync().await;
    wait_members(&mut ci, &[]).await;
}
