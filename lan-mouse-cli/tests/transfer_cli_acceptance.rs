use clap::Parser;
use lan_mouse_cli::CliArgs;

#[test]
fn cli_parses_all_transfer_subcommands_and_rejects_missing_args() {
    for args in [
        vec!["hopscot-cli", "transfer", "enable", "/tmp/downloads"],
        vec!["hopscot-cli", "transfer", "disable"],
        vec!["hopscot-cli", "transfer", "status"],
        vec!["hopscot-cli", "transfer", "list"],
        vec![
            "hopscot-cli",
            "transfer",
            "send",
            "aa:bb",
            "127.0.0.1:4242",
            "file.txt",
            "dir",
        ],
        vec!["hopscot-cli", "transfer", "accept", "0123"],
        vec!["hopscot-cli", "transfer", "decline", "0123"],
        vec!["hopscot-cli", "transfer", "cancel", "0123"],
    ] {
        assert!(
            CliArgs::try_parse_from(args.clone()).is_ok(),
            "expected valid args: {args:?}"
        );
    }

    for invalid in [
        vec!["hopscot-cli", "transfer", "enable"],
        vec!["hopscot-cli", "transfer", "send", "aa:bb", "127.0.0.1:4242"],
        vec!["hopscot-cli", "transfer", "accept"],
        vec!["hopscot-cli", "transfer", "decline"],
        vec!["hopscot-cli", "transfer", "cancel"],
    ] {
        assert!(
            CliArgs::try_parse_from(invalid.clone()).is_err(),
            "expected parse error for: {invalid:?}"
        );
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod unix_cli_ipc_acceptance {
    use super::*;
    use futures::StreamExt;
    use lan_mouse_cli::{CliError, run};
    use lan_mouse_ipc::{
        AsyncFrontendListener, FrontendEvent, FrontendRequest, TransferCommand,
        TransferReceiverState, TransferState, TransferStatus,
    };
    use std::{
        collections::HashMap,
        fs,
        net::{IpAddr, Ipv4Addr, SocketAddr},
        path::PathBuf,
        sync::{
            Mutex,
            atomic::{AtomicU64, Ordering},
        },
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
                .join(format!("hopscot-cli-accept-{}-{id}", std::process::id()));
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

    fn sample_status(id: &str, state: TransferState, detail: Option<&str>) -> TransferStatus {
        TransferStatus {
            id: id.into(),
            peer: "peer-fp".into(),
            state,
            total: 4096,
            received: if state == TransferState::Completed {
                4096
            } else {
                1024
            },
            files: 1,
            names: vec!["notes.txt".into()],
            detail: detail.map(str::to_owned),
            local: None,
        }
    }

    async fn serve_one_cli_exchange<F, Fut>(handler: F) -> tokio::task::JoinHandle<FrontendRequest>
    where
        F: FnOnce(AsyncFrontendListener, u64, FrontendRequest) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let mut listener = AsyncFrontendListener::new().await.unwrap();
        tokio::spawn(async move {
            // Initial connect generates an automatic Sync request.
            let (client, req) = listener.next().await.unwrap().unwrap();
            assert_eq!(client, None);
            assert_eq!(req, FrontendRequest::Sync);

            // Emit Sync burst with TransferUpdated strictly BEFORE AuthorizedUpdated so drain_sync
            // consumes TransferUpdated before returning.
            listener
                .broadcast(FrontendEvent::PublicKeyFingerprint("local-fp".into()))
                .await;
            listener
                .broadcast(FrontendEvent::TransferUpdated {
                    receiver: TransferReceiverState {
                        enabled: true,
                        directory: Some(PathBuf::from("/tmp/initial-rx")),
                    },
                    transfers: vec![sample_status("stale-sync", TransferState::Completed, None)],
                })
                .await;
            listener
                .broadcast(FrontendEvent::AuthorizedUpdated(HashMap::new()))
                .await;

            // Now read the single command request from the CLI.
            let (client, req) = listener.next().await.unwrap().unwrap();
            let client_id = client.expect("expected client id");
            let recorded = req.clone();
            handler(listener, client_id, req).await;
            recorded
        })
    }

    #[tokio::test]
    async fn cli_transfer_commands_round_trip_and_ignore_unsolicited_transfer_updated() {
        let _guard = ENV_LOCK.lock().unwrap();
        let _runtime = ScopedRuntimeDir::new();
        let cwd = std::env::current_dir().unwrap();

        // 1. `transfer enable <rel-dir>`: resolves relative path and ignores unsolicited TransferUpdated
        let server = serve_one_cli_exchange(|mut listener, client_id, req| async move {
            assert!(matches!(
                req,
                FrontendRequest::FileTransfer(TransferCommand::Enable { .. })
            ));
            // Interleave an unsolicited TransferUpdated broadcast BEFORE the targeted reply!
            listener
                .broadcast(FrontendEvent::TransferUpdated {
                    receiver: TransferReceiverState {
                        enabled: true,
                        directory: Some(PathBuf::from("/tmp/rx")),
                    },
                    transfers: vec![],
                })
                .await;
            listener
                .reply(client_id, FrontendEvent::FileTransfer(Ok(vec![])))
                .await;
        })
        .await;
        let args =
            CliArgs::try_parse_from(["hopscot-cli", "transfer", "enable", "rel-rx"]).unwrap();
        run(args).await.unwrap();
        let recorded = server.await.unwrap();
        assert_eq!(
            recorded,
            FrontendRequest::FileTransfer(TransferCommand::Enable {
                directory: cwd.join("rel-rx"),
            })
        );

        // 2. `transfer status`: sends GetTransferState and awaits TransferUpdated
        let server = serve_one_cli_exchange(|mut listener, client_id, req| async move {
            assert_eq!(req, FrontendRequest::GetTransferState);
            // Send an unrelated event first to prove read_transfer_state waits for TransferUpdated.
            listener
                .broadcast(FrontendEvent::PortChanged(4242, None))
                .await;
            listener
                .reply(
                    client_id,
                    FrontendEvent::TransferUpdated {
                        receiver: TransferReceiverState {
                            enabled: true,
                            directory: Some(PathBuf::from("/tmp/rx")),
                        },
                        transfers: vec![sample_status("t-status", TransferState::Incoming, None)],
                    },
                )
                .await;
        })
        .await;
        let args = CliArgs::try_parse_from(["hopscot-cli", "transfer", "status"]).unwrap();
        run(args).await.unwrap();
        assert_eq!(server.await.unwrap(), FrontendRequest::GetTransferState);

        // 3. `transfer list`: sends List and ignores unsolicited TransferUpdated before FileTransfer reply
        let server = serve_one_cli_exchange(|mut listener, client_id, _| async move {
            listener
                .broadcast(FrontendEvent::TransferUpdated {
                    receiver: TransferReceiverState::default(),
                    transfers: vec![],
                })
                .await;
            listener
                .reply(
                    client_id,
                    FrontendEvent::FileTransfer(Ok(vec![sample_status(
                        "t-list",
                        TransferState::Transferring,
                        None,
                    )])),
                )
                .await;
        })
        .await;
        let args = CliArgs::try_parse_from(["hopscot-cli", "transfer", "list"]).unwrap();
        run(args).await.unwrap();
        assert_eq!(
            server.await.unwrap(),
            FrontendRequest::FileTransfer(TransferCommand::List)
        );

        // 4. `transfer send`: preserves paths with commas/spaces, resolves relative paths, ignores unsolicited TransferUpdated
        let server = serve_one_cli_exchange(|mut listener, client_id, _| async move {
            listener
                .broadcast(FrontendEvent::TransferUpdated {
                    receiver: TransferReceiverState::default(),
                    transfers: vec![],
                })
                .await;
            listener
                .reply(
                    client_id,
                    FrontendEvent::FileTransfer(Ok(vec![sample_status(
                        "t-send",
                        TransferState::Waiting,
                        None,
                    )])),
                )
                .await;
        })
        .await;
        let args = CliArgs::try_parse_from([
            "hopscot-cli",
            "transfer",
            "send",
            "aa:bb:cc",
            "127.0.0.1:4242",
            "first, file.txt",
            "second_dir",
        ])
        .unwrap();
        run(args).await.unwrap();
        assert_eq!(
            server.await.unwrap(),
            FrontendRequest::FileTransfer(TransferCommand::Send {
                fingerprint: "aa:bb:cc".into(),
                address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4242),
                paths: vec![cwd.join("first, file.txt"), cwd.join("second_dir")],
            })
        );

        // 5. `accept`, `decline`, `cancel`, `disable`
        for (cli_args, expected_cmd) in [
            (
                vec!["hopscot-cli", "transfer", "accept", "id-1"],
                TransferCommand::Accept { id: "id-1".into() },
            ),
            (
                vec!["hopscot-cli", "transfer", "decline", "id-2"],
                TransferCommand::Decline { id: "id-2".into() },
            ),
            (
                vec!["hopscot-cli", "transfer", "cancel", "id-3"],
                TransferCommand::Cancel { id: "id-3".into() },
            ),
            (
                vec!["hopscot-cli", "transfer", "disable"],
                TransferCommand::Disable,
            ),
        ] {
            let server = serve_one_cli_exchange(|mut listener, client_id, _| async move {
                listener
                    .broadcast(FrontendEvent::TransferUpdated {
                        receiver: TransferReceiverState::default(),
                        transfers: vec![],
                    })
                    .await;
                listener
                    .reply(client_id, FrontendEvent::FileTransfer(Ok(vec![])))
                    .await;
            })
            .await;
            let parsed = CliArgs::try_parse_from(cli_args).unwrap();
            run(parsed).await.unwrap();
            assert_eq!(
                server.await.unwrap(),
                FrontendRequest::FileTransfer(expected_cmd)
            );
        }

        // 6. Targeted FileTransfer error propagates as CliError::FileTransfer even after unsolicited TransferUpdated
        let server = serve_one_cli_exchange(|mut listener, client_id, _| async move {
            listener
                .broadcast(FrontendEvent::TransferUpdated {
                    receiver: TransferReceiverState::default(),
                    transfers: vec![],
                })
                .await;
            listener
                .reply(
                    client_id,
                    FrontendEvent::FileTransfer(Err("unknown offer".into())),
                )
                .await;
        })
        .await;
        let args =
            CliArgs::try_parse_from(["hopscot-cli", "transfer", "accept", "missing"]).unwrap();
        let err = run(args).await.unwrap_err();
        assert!(matches!(err, CliError::FileTransfer(ref msg) if msg == "unknown offer"));
        let _ = server.await.unwrap();
    }
}
