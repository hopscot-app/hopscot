#![cfg(any(target_os = "linux", windows))]

use std::{fs, time::Duration};

use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use super::{
    CancellationToken, Certificate, FileTransfer, Receiver, SocketAddr, State, Status, TcpListener,
    http, manifest, tls,
};
use crate::crypto::certificate_fingerprint;

struct Pair {
    sender: FileTransfer,
    receiver: FileTransfer,
    sender_fingerprint: String,
    receiver_fingerprint: String,
    address: SocketAddr,
    destination: TempDir,
}

impl Pair {
    async fn new() -> Self {
        let sender_certificate = Certificate::generate_self_signed(["sender".into()]).unwrap();
        let receiver_certificate = Certificate::generate_self_signed(["receiver".into()]).unwrap();
        let sender_fingerprint = certificate_fingerprint(&sender_certificate);
        let receiver_fingerprint = certificate_fingerprint(&receiver_certificate);
        let sender = FileTransfer::new(sender_certificate);
        let receiver = FileTransfer::new(receiver_certificate);
        sender.set_peers([receiver_fingerprint.clone()].into());
        receiver.set_peers([sender_fingerprint.clone()].into());

        let destination = tempfile::tempdir().unwrap();
        let socket = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = socket.local_addr().unwrap();
        let tls = tls::server(&receiver.0.certificate, receiver.0.paired.clone()).unwrap();
        let stop = CancellationToken::new();
        receiver.0.inner.lock().unwrap().listener = Some(Receiver {
            directory: destination.path().to_path_buf(),
            stop: stop.clone(),
        });
        tokio::spawn(http::listen(receiver.clone(), socket, tls, stop));
        Self {
            sender,
            receiver,
            sender_fingerprint,
            receiver_fingerprint,
            address,
            destination,
        }
    }

    fn send(&self, path: std::path::PathBuf) -> String {
        self.sender
            .start_send(
                self.receiver_fingerprint.clone(),
                vec![self.address],
                vec![path],
            )
            .unwrap();
        self.sender
            .0
            .inner
            .lock()
            .unwrap()
            .outgoing
            .as_ref()
            .unwrap()
            .status
            .id
            .clone()
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.sender.shutdown();
        self.receiver.shutdown();
    }
}

async fn wait_for(transfer: &FileTransfer, state: State) -> Status {
    timeout(Duration::from_secs(8), async {
        loop {
            if let Some(status) = transfer
                .list()
                .into_iter()
                .find(|status| status.state == state)
            {
                return status;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {state:?}, observed {:?}", transfer.list()))
}

#[tokio::test]
async fn unreachable_address_falls_back_to_the_same_authenticated_receiver() {
    let pair = Pair::new().await;
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("fallback.txt");
    fs::write(&path, b"fallback contents").unwrap();
    let unreachable = SocketAddr::new("127.0.0.2".parse().unwrap(), pair.address.port());
    pair.sender
        .start_send(
            pair.receiver_fingerprint.clone(),
            vec![unreachable, pair.address],
            vec![path],
        )
        .unwrap();
    let offer = wait_for(&pair.receiver, State::Incoming).await;
    pair.receiver.accept(&offer.id).await.unwrap();
    wait_for(&pair.sender, State::Completed).await;
    assert_eq!(
        fs::read(pair.destination.path().join("fallback.txt")).unwrap(),
        b"fallback contents"
    );
    assert_eq!(pair.receiver.list().len(), 1);
}

#[tokio::test]
async fn paired_devices_wait_for_acceptance_and_publish_nested_transfer() {
    let pair = Pair::new().await;
    let source = tempfile::tempdir().unwrap();
    let folder = source.path().join("project");
    fs::create_dir_all(folder.join("nested/empty-directory")).unwrap();
    let payload: Vec<_> = (0..1_250_123).map(|index| (index % 251) as u8).collect();
    fs::write(folder.join("nested/data.bin"), &payload).unwrap();
    fs::write(folder.join("empty-file.txt"), []).unwrap();

    let job = pair.send(folder);
    let offer = wait_for(&pair.receiver, State::Incoming).await;
    assert_eq!(offer.peer, pair.sender_fingerprint);
    assert_eq!(offer.files, 2);
    assert_eq!(offer.total, payload.len() as u64);
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 0);
    assert_eq!(pair.sender.list()[0].state, State::Waiting);

    pair.receiver.accept(&offer.id).await.unwrap();
    let completed = wait_for(&pair.receiver, State::Completed).await;
    assert_eq!(completed.id, offer.id);
    assert_eq!(completed.received, payload.len() as u64);
    assert_eq!(wait_for(&pair.sender, State::Completed).await.id, job);

    let received = pair.destination.path().join("project");
    assert_eq!(fs::read(received.join("nested/data.bin")).unwrap(), payload);
    assert!(received.join("nested/empty-directory").is_dir());
    assert_eq!(
        fs::metadata(received.join("empty-file.txt")).unwrap().len(),
        0
    );
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn decline_and_sender_cancel_leave_destination_untouched() {
    let pair = Pair::new().await;
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("notes.txt");
    fs::write(&file, b"notes").unwrap();

    let declined = pair.send(file.clone());
    let offer = wait_for(&pair.receiver, State::Incoming).await;
    pair.receiver
        .set_decision(&offer.id, State::Declined)
        .unwrap();
    assert_eq!(wait_for(&pair.sender, State::Declined).await.id, declined);
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 0);

    let cancelled = pair.send(file);
    let offer = wait_for(&pair.receiver, State::Incoming).await;
    pair.sender
        .set_decision(&cancelled, State::Cancelled)
        .unwrap();
    assert_eq!(
        wait_for(&pair.receiver, State::Cancelled).await.id,
        offer.id
    );
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn receiver_cancel_removes_an_accepted_stage() {
    let pair = Pair::new().await;
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("notes.txt");
    fs::write(&file, b"notes").unwrap();
    let (manifest, _) = manifest::scan(vec![file]).unwrap();

    let offer = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest, None)
        .unwrap();
    pair.receiver.accept(&offer.id).await.unwrap();
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 1);
    assert!(!pair.destination.path().join("notes.txt").exists());
    pair.receiver
        .set_decision(&offer.id, State::Cancelled)
        .unwrap();
    timeout(Duration::from_secs(8), async {
        while fs::read_dir(pair.destination.path()).unwrap().count() != 0 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the cancelled staging directory should be removed");
}

#[tokio::test]
async fn disable_during_transferring_cancels_upload_and_removes_stage() {
    use http_body_util::{BodyExt, StreamBody};
    use hyper::{
        Method,
        body::{Bytes, Frame},
    };

    let pair = Pair::new().await;
    let mut updates = pair.receiver.subscribe();
    let manifest = manifest::Manifest {
        entries: vec![manifest::Entry {
            path: "stream.bin".into(),
            size: 1024,
            directory: false,
        }],
    };
    let offer = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest, None)
        .unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();

    pair.receiver.accept(&offer.id).await.unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();

    let mut client = http::Client::connect(
        &pair.sender.0.certificate,
        &pair.receiver_fingerprint,
        pair.address,
    )
    .await
    .unwrap();
    let (mut chunk_tx, chunk_rx) =
        futures::channel::mpsc::channel::<Result<Frame<Bytes>, std::io::Error>>(4);
    let offer_id = offer.id.clone();
    let upload_task = tokio::spawn(async move {
        let body = StreamBody::new(chunk_rx).boxed_unsync();
        let _ = client
            .request(Method::PUT, &format!("{offer_id}/0"), 1024, body)
            .await;
    });
    chunk_tx
        .try_send(Ok(Frame::data(Bytes::from_static(&[b'x'; 128]))))
        .unwrap();

    let transferring = wait_for(&pair.receiver, State::Transferring).await;
    assert_eq!(transferring.id, offer.id);
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 1);

    pair.receiver.disable();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    assert!(!pair.receiver.receiver_state().enabled);
    assert!(pair.receiver.receiver_state().directory.is_none());
    assert_eq!(
        wait_for(&pair.receiver, State::Cancelled).await.id,
        offer.id
    );
    drop(chunk_tx);
    let _ = upload_task.await;

    timeout(Duration::from_secs(8), async {
        while fs::read_dir(pair.destination.path()).unwrap().count() != 0 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("staging directory should be removed after disable during upload");
}

#[tokio::test]
async fn enable_validation_and_listener_lifecycle() {
    let cert = Certificate::generate_self_signed(["receiver".into()]).unwrap();
    let transfer = FileTransfer::new(cert);
    let mut updates = transfer.subscribe();

    assert!(!transfer.receiver_state().enabled);
    assert!(transfer.receiver_state().directory.is_none());

    // Empty path rejected cleanly before canonicalize.
    let err = transfer
        .enable(std::path::PathBuf::new(), 4242)
        .await
        .unwrap_err();
    assert!(err.contains("existing directory"));

    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("does-not-exist");
    assert!(transfer.enable(missing, 4242).await.is_err());

    let file_path = temp.path().join("not-a-dir.txt");
    fs::write(&file_path, b"hi").unwrap();
    assert!(transfer.enable(file_path, 4242).await.is_err());
    assert!(!updates.has_changed().unwrap());

    // Pick an available port.
    let probe = TcpListener::bind(("0.0.0.0", 0)).await.unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);

    let dest = temp.path().join("downloads");
    fs::create_dir(&dest).unwrap();
    transfer.enable(dest.clone(), port).await.unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();

    let state = transfer.receiver_state();
    assert!(state.enabled);
    assert_eq!(state.directory, Some(fs::canonicalize(&dest).unwrap()));

    // Re-enabling without disabling first fails.
    let other = temp.path().join("other");
    fs::create_dir(&other).unwrap();
    let err = transfer.enable(other, port).await.unwrap_err();
    assert!(err.contains("disable receiving"));

    // Disable stops listener and clears receiver state, allowing port rebind.
    transfer.disable();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    assert!(!transfer.receiver_state().enabled);
    assert!(transfer.receiver_state().directory.is_none());

    timeout(Duration::from_secs(2), async {
        loop {
            if TcpListener::bind(("0.0.0.0", port)).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("TCP port should be released after disable");
}

#[tokio::test]
async fn notifier_fires_on_lifecycle_expire_and_peer_revocation() {
    let pair = Pair::new().await;
    let mut updates = pair.receiver.subscribe();
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("item.txt");
    fs::write(&file, b"hello").unwrap();
    let (manifest, _) = manifest::scan(vec![file]).unwrap();

    // Offer -> Accept -> Decline/Cancel
    let offer = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest.clone(), None)
        .unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();

    pair.receiver
        .set_decision(&offer.id, State::Declined)
        .unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();

    // Offer -> Expire
    let expiring = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest.clone(), None)
        .unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    pair.receiver
        .0
        .inner
        .lock()
        .unwrap()
        .incoming
        .get_mut(&expiring.id)
        .unwrap()
        .expires = std::time::Instant::now() - Duration::from_secs(1);
    pair.receiver.expire();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    let expired_status = pair
        .receiver
        .list()
        .into_iter()
        .find(|s| s.id == expiring.id)
        .unwrap();
    assert_eq!(expired_status.state, State::Failed);
    assert_eq!(expired_status.detail.as_deref(), Some("transfer expired"));

    // Offer -> Revoke peer via set_peers
    let revoked = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest, None)
        .unwrap();
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    pair.receiver.set_peers(Default::default());
    assert!(updates.has_changed().unwrap());
    updates.borrow_and_update();
    let revoked_status = pair
        .receiver
        .list()
        .into_iter()
        .find(|s| s.id == revoked.id)
        .unwrap();
    assert_eq!(revoked_status.state, State::Cancelled);
}

#[tokio::test]
async fn zero_byte_file_and_empty_directory_only_transfers_complete() {
    let pair = Pair::new().await;
    let mut rx_updates = pair.receiver.subscribe();
    let mut tx_updates = pair.sender.subscribe();
    let source = tempfile::tempdir().unwrap();

    // 1. Single 0-byte file
    let zero_file = source.path().join("zero.txt");
    fs::write(&zero_file, []).unwrap();
    let job1 = pair.send(zero_file);
    assert!(tx_updates.has_changed().unwrap());
    tx_updates.borrow_and_update();

    let offer1 = wait_for(&pair.receiver, State::Incoming).await;
    assert_eq!(offer1.files, 1);
    assert_eq!(offer1.total, 0);
    assert!(rx_updates.has_changed().unwrap());
    rx_updates.borrow_and_update();

    pair.receiver.accept(&offer1.id).await.unwrap();
    assert_eq!(
        wait_for(&pair.receiver, State::Completed).await.id,
        offer1.id
    );
    assert_eq!(wait_for(&pair.sender, State::Completed).await.id, job1);
    assert_eq!(
        fs::metadata(pair.destination.path().join("zero.txt"))
            .unwrap()
            .len(),
        0
    );

    // 2. Empty-directory-only tree (0 files)
    let empty_tree = source.path().join("only-dirs");
    fs::create_dir_all(empty_tree.join("sub")).unwrap();
    let job2 = pair.send(empty_tree);
    let offer2 = wait_for(&pair.receiver, State::Incoming).await;
    assert_eq!(offer2.files, 0);
    assert_eq!(offer2.total, 0);

    pair.receiver.accept(&offer2.id).await.unwrap();
    let completed2 = timeout(Duration::from_secs(8), async {
        loop {
            if let Some(s) = pair
                .receiver
                .list()
                .into_iter()
                .find(|s| s.id == offer2.id && s.state == State::Completed)
            {
                return s;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed2.id, offer2.id);
    let tx_completed2 = timeout(Duration::from_secs(8), async {
        loop {
            if let Some(s) = pair
                .sender
                .list()
                .into_iter()
                .find(|s| s.id == job2 && s.state == State::Completed)
            {
                return s;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(tx_completed2.id, job2);
    assert!(pair.destination.path().join("only-dirs/sub").is_dir());
}

#[tokio::test]
async fn destination_collision_preserves_existing_file_and_marks_failed() {
    let pair = Pair::new().await;
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("report.txt");
    fs::write(&file, b"incoming-content").unwrap();

    let existing = pair.destination.path().join("report.txt");
    fs::write(&existing, b"original-content").unwrap();

    let job = pair.send(file);
    let offer = wait_for(&pair.receiver, State::Incoming).await;
    pair.receiver.accept(&offer.id).await.unwrap();

    let rx_failed = wait_for(&pair.receiver, State::Failed).await;
    assert_eq!(rx_failed.id, offer.id);
    assert_eq!(
        rx_failed.detail.as_deref(),
        Some("could not publish completed files")
    );
    assert_eq!(wait_for(&pair.sender, State::Failed).await.id, job);
    assert_eq!(fs::read(&existing).unwrap(), b"original-content");
    assert_eq!(fs::read_dir(pair.destination.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn aborted_upload_marks_failed_notifies_and_removes_stage() {
    use http_body_util::{BodyExt, StreamBody};
    use hyper::{
        Method,
        body::{Bytes, Frame},
    };

    let pair = Pair::new().await;
    let mut updates = pair.receiver.subscribe();
    let manifest = manifest::Manifest {
        entries: vec![manifest::Entry {
            path: "partial.bin".into(),
            size: 1024,
            directory: false,
        }],
    };
    let offer = pair
        .receiver
        .offer(&pair.sender_fingerprint, manifest, None)
        .unwrap();
    pair.receiver.accept(&offer.id).await.unwrap();
    updates.borrow_and_update();

    let mut client = http::Client::connect(
        &pair.sender.0.certificate,
        &pair.receiver_fingerprint,
        pair.address,
    )
    .await
    .unwrap();
    let (mut chunk_tx, chunk_rx) =
        futures::channel::mpsc::channel::<Result<Frame<Bytes>, std::io::Error>>(4);
    let offer_id = offer.id.clone();
    let upload_task = tokio::spawn(async move {
        let body = StreamBody::new(chunk_rx).boxed_unsync();
        let _ = client
            .request(Method::PUT, &format!("{offer_id}/0"), 1024, body)
            .await;
    });
    chunk_tx
        .try_send(Ok(Frame::data(Bytes::from_static(&[b'y'; 64]))))
        .unwrap();

    wait_for(&pair.receiver, State::Transferring).await;
    updates.borrow_and_update();

    // Abort the upload stream prematurely (only 64 of 1024 bytes sent).
    drop(chunk_tx);
    let _ = upload_task.await;

    let failed = wait_for(&pair.receiver, State::Failed).await;
    assert_eq!(failed.id, offer.id);
    assert!(updates.has_changed().unwrap());

    timeout(Duration::from_secs(8), async {
        while fs::read_dir(pair.destination.path()).unwrap().count() != 0 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("staging directory should be removed after aborted upload");
}
