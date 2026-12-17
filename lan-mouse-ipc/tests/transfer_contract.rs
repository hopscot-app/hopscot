use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
};

use lan_mouse_ipc::{
    FrontendCapabilities, FrontendEvent, FrontendRequest, TransferCommand, TransferReceiverState,
    TransferState, TransferStatus,
};

#[test]
fn transfer_receiver_state_defaults_and_round_trips() {
    let default_state = TransferReceiverState::default();
    assert!(!default_state.enabled);
    assert_eq!(default_state.directory, None);

    let json = serde_json::to_string(&default_state).unwrap();
    let decoded: TransferReceiverState = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, default_state);

    let active_state = TransferReceiverState {
        enabled: true,
        directory: Some(PathBuf::from("/tmp/hopscot-downloads")),
    };
    let json = serde_json::to_string(&active_state).unwrap();
    let decoded: TransferReceiverState = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, active_state);
}

#[test]
fn transfer_commands_and_get_state_round_trip() {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42)), 4242);
    let requests = [
        FrontendRequest::GetTransferState,
        FrontendRequest::FileTransfer(TransferCommand::Enable {
            directory: PathBuf::from("/home/user/Downloads"),
        }),
        FrontendRequest::FileTransfer(TransferCommand::Disable),
        FrontendRequest::FileTransfer(TransferCommand::Send {
            fingerprint: "aa:bb:cc".into(),
            address: addr,
            paths: vec![
                PathBuf::from("/tmp/a,b.txt"),
                PathBuf::from("/tmp/folder with spaces"),
            ],
        }),
        FrontendRequest::FileTransfer(TransferCommand::List),
        FrontendRequest::FileTransfer(TransferCommand::Accept {
            id: "0123456789abcdef0123456789abcdef".into(),
        }),
        FrontendRequest::FileTransfer(TransferCommand::Decline {
            id: "0123456789abcdef0123456789abcdef".into(),
        }),
        FrontendRequest::FileTransfer(TransferCommand::Cancel {
            id: "0123456789abcdef0123456789abcdef".into(),
        }),
    ];

    for request in requests {
        let json = serde_json::to_string(&request).unwrap();
        let decoded: FrontendRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, request);
    }
}

#[test]
fn transfer_status_and_events_round_trip_across_all_states() {
    let all_states = [
        TransferState::Incoming,
        TransferState::Waiting,
        TransferState::Accepted,
        TransferState::Transferring,
        TransferState::Completed,
        TransferState::Declined,
        TransferState::Cancelled,
        TransferState::Failed,
    ];

    let mut statuses = Vec::new();
    for (idx, state) in all_states.into_iter().enumerate() {
        let status = TransferStatus {
            id: format!("id-{idx:02}"),
            peer: "de:ad:be:ef".into(),
            state,
            total: 2048,
            received: if state == TransferState::Completed {
                2048
            } else {
                512
            },
            files: 2,
            names: if idx % 2 == 0 {
                vec!["report.pdf".into(), "folder".into()]
            } else {
                Vec::new()
            },
            detail: (state == TransferState::Failed).then(|| "transfer expired".into()),
            local: None,
        };

        let raw_status = serde_json::to_string(&status).unwrap();
        if status.names.is_empty() {
            assert!(
                !raw_status.contains("\"names\""),
                "empty names should be skipped on serialization: {raw_status}"
            );
        }
        let decoded_status: TransferStatus = serde_json::from_str(&raw_status).unwrap();
        assert_eq!(decoded_status, status);
        statuses.push(status);
    }

    // Backward-compatible deserialization when `names` field is omitted.
    let legacy_json = r#"{"id":"legacy","peer":"fp","state":"Incoming","total":10,"received":0,"files":1,"detail":null}"#;
    let legacy: TransferStatus = serde_json::from_str(legacy_json).unwrap();
    assert!(legacy.names.is_empty());

    // FrontendEvent::TransferUpdated round-trip
    let updated_event = FrontendEvent::TransferUpdated {
        receiver: TransferReceiverState {
            enabled: true,
            directory: Some(PathBuf::from("/tmp/rx")),
        },
        transfers: statuses.clone(),
    };
    let json = serde_json::to_string(&updated_event).unwrap();
    let decoded: FrontendEvent = serde_json::from_str(&json).unwrap();
    let FrontendEvent::TransferUpdated {
        receiver,
        transfers,
    } = decoded
    else {
        panic!("expected TransferUpdated");
    };
    assert!(receiver.enabled);
    assert_eq!(receiver.directory, Some(PathBuf::from("/tmp/rx")));
    assert_eq!(transfers, statuses);

    // FrontendEvent::FileTransfer Ok and Err round-trips
    let ok_event = FrontendEvent::FileTransfer(Ok(statuses.clone()));
    let decoded_ok: FrontendEvent =
        serde_json::from_str(&serde_json::to_string(&ok_event).unwrap()).unwrap();
    match decoded_ok {
        FrontendEvent::FileTransfer(Ok(got)) => assert_eq!(got, statuses),
        other => panic!("unexpected event: {other:?}"),
    }

    let err_event = FrontendEvent::FileTransfer(Err("receiving is disabled".into()));
    let decoded_err: FrontendEvent =
        serde_json::from_str(&serde_json::to_string(&err_event).unwrap()).unwrap();
    match decoded_err {
        FrontendEvent::FileTransfer(Err(msg)) => assert_eq!(msg, "receiving is disabled"),
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn frontend_capabilities_defaults_and_round_trip() {
    // Old services omitting `file_transfer` or `clipboard_sync` must deserialize cleanly.
    let legacy_caps: FrontendCapabilities = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy_caps, FrontendCapabilities::default());
    assert!(!legacy_caps.file_transfer);

    let full_caps = FrontendCapabilities {
        alignment_offsets: true,
        pairing_codes: true,
        manual_peers: true,
        clipboard_sync: true,
        clipboard_trust: true,
        file_transfer: true,
        input_settings: true,
        arrangement_sync: true,
        crossing_sync: true,
    };
    let json = serde_json::to_string(&FrontendEvent::Capabilities(full_caps)).unwrap();
    let decoded: FrontendEvent = serde_json::from_str(&json).unwrap();
    match decoded {
        FrontendEvent::Capabilities(caps) => assert_eq!(caps, full_caps),
        other => panic!("unexpected event: {other:?}"),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod unix_socket_contract {
    use super::*;
    use lan_mouse_ipc::{default_socket_path, is_service_running, try_connect};
    use std::{
        collections::HashMap,
        fs,
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        sync::{
            Mutex,
            atomic::{AtomicU64, Ordering},
        },
        thread,
    };

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct ScopedRuntimeDir {
        path: PathBuf,
        prev: Option<std::ffi::OsString>,
    }

    impl ScopedRuntimeDir {
        fn new() -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hopscot-ipc-contract-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            let prev = std::env::var_os("XDG_RUNTIME_DIR");
            std::env::set_var("XDG_RUNTIME_DIR", &path);
            Self { path, prev }
        }
    }

    impl Drop for ScopedRuntimeDir {
        fn drop(&mut self) {
            match &self.prev {
                Some(val) => std::env::set_var("XDG_RUNTIME_DIR", val),
                None => std::env::remove_var("XDG_RUNTIME_DIR"),
            }
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn sync_socket_round_trip_delivers_transfer_state_and_command_replies() {
        let _guard = ENV_LOCK.lock().unwrap();
        let _runtime = ScopedRuntimeDir::new();

        let socket_path = default_socket_path().unwrap();
        assert!(!is_service_running());
        let listener = UnixListener::bind(&socket_path).unwrap();
        assert!(is_service_running());
        // Drain the probe connection created by `is_service_running()`.
        let _probe = listener.accept().unwrap();

        let receiver_state = TransferReceiverState {
            enabled: true,
            directory: Some(PathBuf::from("/tmp/hopscot-rx")),
        };
        let status = TransferStatus {
            id: "abcd".into(),
            peer: "peer-fp".into(),
            state: TransferState::Incoming,
            total: 128,
            received: 0,
            files: 1,
            names: vec!["hello.txt".into()],
            detail: None,
            local: None,
        };

        let expected_receiver = receiver_state.clone();
        let expected_status = status.clone();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut writer = stream.try_clone().unwrap();
            let mut lines = BufReader::new(stream).lines();

            // Send Sync-like burst: TransferUpdated before AuthorizedUpdated.
            let burst = [
                FrontendEvent::TransferUpdated {
                    receiver: expected_receiver.clone(),
                    transfers: vec![expected_status.clone()],
                },
                FrontendEvent::AuthorizedUpdated(HashMap::from([(
                    "peer-fp".into(),
                    "peer".into(),
                )])),
            ];
            for event in burst {
                let mut line = serde_json::to_string(&event).unwrap();
                line.push('\n');
                writer.write_all(line.as_bytes()).unwrap();
            }
            writer.flush().unwrap();

            // Serve GetTransferState
            let req1: FrontendRequest =
                serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(req1, FrontendRequest::GetTransferState);
            let mut line = serde_json::to_string(&FrontendEvent::TransferUpdated {
                receiver: expected_receiver,
                transfers: vec![expected_status.clone()],
            })
            .unwrap();
            line.push('\n');
            writer.write_all(line.as_bytes()).unwrap();
            writer.flush().unwrap();

            // Serve FileTransfer(List)
            let req2: FrontendRequest =
                serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(req2, FrontendRequest::FileTransfer(TransferCommand::List));
            let mut line =
                serde_json::to_string(&FrontendEvent::FileTransfer(Ok(vec![expected_status])))
                    .unwrap();
            line.push('\n');
            writer.write_all(line.as_bytes()).unwrap();
            writer.flush().unwrap();
        });

        let (mut rx, mut tx) = try_connect().unwrap();
        assert!(matches!(
            rx.next_event().unwrap().unwrap(),
            FrontendEvent::TransferUpdated { .. }
        ));
        assert!(matches!(
            rx.next_event().unwrap().unwrap(),
            FrontendEvent::AuthorizedUpdated(_)
        ));

        tx.request(FrontendRequest::GetTransferState).unwrap();
        match rx.next_event().unwrap().unwrap() {
            FrontendEvent::TransferUpdated {
                receiver,
                transfers,
            } => {
                assert_eq!(receiver, receiver_state);
                assert_eq!(transfers, vec![status.clone()]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        tx.request(FrontendRequest::FileTransfer(TransferCommand::List))
            .unwrap();
        match rx.next_event().unwrap().unwrap() {
            FrontendEvent::FileTransfer(Ok(items)) => assert_eq!(items, vec![status]),
            other => panic!("unexpected event: {other:?}"),
        }

        server.join().unwrap();
    }
}

#[test]
fn clipboard_trust_keeps_identity_scoped_to_the_selected_handle() {
    use lan_mouse_ipc::ClipboardTrust;
    let request = FrontendRequest::GetClipboardTrust(7);
    assert_eq!(
        serde_json::from_str::<FrontendRequest>(&serde_json::to_string(&request).unwrap()).unwrap(),
        request
    );
    let trust = ClipboardTrust {
        handle: 7,
        verified: Some("peer-key".into()),
        configured: true,
        configured_here: false,
        configured_fingerprint: None,
        candidates: vec![("peer-key".into(), "Notebook".into())],
    };
    let event = FrontendEvent::ClipboardTrust(trust.clone());
    let decoded =
        serde_json::from_str::<FrontendEvent>(&serde_json::to_string(&event).unwrap()).unwrap();
    assert!(matches!(decoded, FrontendEvent::ClipboardTrust(actual) if actual == trust));
}
