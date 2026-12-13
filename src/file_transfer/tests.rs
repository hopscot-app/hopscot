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
            .start_send(self.receiver_fingerprint.clone(), self.address, vec![path])
            .unwrap();
        self.sender.list().into_iter().next().unwrap().id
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
        .offer(&pair.sender_fingerprint, manifest)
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
