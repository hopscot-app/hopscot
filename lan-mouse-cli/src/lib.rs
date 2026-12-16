use clap::{Args, Parser, Subcommand};
use futures::StreamExt;

use std::{
    net::{IpAddr, SocketAddr},
    path::{PathBuf, absolute},
    time::Duration,
};
use thiserror::Error;

use lan_mouse_ipc::{
    ClientHandle, ConnectionError, DEFAULT_PAIRING_PORT, FrontendEvent, FrontendRequest, IpcError,
    Position, TransferCommand, TransferReceiverState, TransferStatus, connect_async,
    pairing_request_id,
};

#[derive(Debug, Error)]
pub enum CliError {
    /// is the service running?
    #[error("could not connect: `{0}` - is the service running?")]
    ServiceNotRunning(#[from] ConnectionError),
    #[error("error communicating with service: {0}")]
    Ipc(#[from] IpcError),
    #[error("service did not return its public fingerprint")]
    FingerprintUnavailable,
    #[error("service did not acknowledge request in time")]
    ResponseTimeout,
    #[error("pairing failed: {0}")]
    Pairing(String),
    #[error("clipboard: {0}")]
    Clipboard(String),
    #[error("file transfer: {0}")]
    FileTransfer(String),
}

#[derive(Parser, Clone, Debug, PartialEq, Eq)]
#[command(name = "hopscot-cli", about = "Hopscot CLI interface")]
pub struct CliArgs {
    #[command(subcommand)]
    command: CliSubcommand,
}

#[derive(Args, Clone, Debug, PartialEq, Eq)]
struct Client {
    #[arg(long)]
    hostname: Option<String>,
    #[arg(long)]
    port: Option<u16>,
    #[arg(long)]
    ips: Option<Vec<IpAddr>>,
    #[arg(long)]
    enter_hook: Option<String>,
    #[arg(long)]
    leave_hook: Option<String>,
}

#[derive(Clone, Subcommand, Debug, PartialEq, Eq)]
enum CliSubcommand {
    /// manage plain-text clipboard sync with a paired device
    Clipboard {
        #[command(subcommand)]
        command: ClipboardCommand,
    },
    /// Send and receive files with paired devices
    Transfer {
        #[command(subcommand)]
        command: TransferArgs,
    },
    /// show this device's public certificate fingerprint for pairing
    Fingerprint,
    /// display a one-minute code for a nearby device to join
    AcceptPair {
        #[arg(long, default_value_t = DEFAULT_PAIRING_PORT)]
        port: u16,
    },
    /// pair with a device that is displaying a code
    Pair {
        ip: std::net::Ipv4Addr,
        #[arg(long, default_value_t = DEFAULT_PAIRING_PORT)]
        port: u16,
    },
    /// add a new client
    AddClient(Client),
    /// remove an existing client
    RemoveClient { id: ClientHandle },
    /// activate a client
    Activate { id: ClientHandle },
    /// deactivate a client
    Deactivate { id: ClientHandle },
    /// list configured clients
    List,
    /// change hostname
    SetHost {
        id: ClientHandle,
        host: Option<String>,
    },
    /// change port
    SetPort { id: ClientHandle, port: u16 },
    /// set position
    SetPosition { id: ClientHandle, pos: Position },
    /// set ips
    SetIps { id: ClientHandle, ips: Vec<IpAddr> },
    /// re-enable capture
    EnableCapture,
    /// re-enable emulation
    EnableEmulation,
    /// authorize a public key
    AuthorizeKey {
        description: String,
        sha256_fingerprint: String,
    },
    /// deauthorize a public key
    RemoveAuthorizedKey { sha256_fingerprint: String },
    /// save configuration to file
    SaveConfig,
}

#[derive(Clone, Subcommand, Debug, PartialEq, Eq)]
enum ClipboardCommand {
    /// opt in for a code-paired device (address includes its Hopscot input port)
    Enable {
        fingerprint: String,
        address: SocketAddr,
    },
    /// turn clipboard sync off on this device
    Disable,
    /// show clipboard sync status
    Status,
}

#[derive(Clone, Subcommand, Debug, PartialEq, Eq)]
enum TransferArgs {
    /// Allow incoming offers and choose the directory for accepted files
    Enable { directory: PathBuf },
    /// Stop accepting incoming offers
    Disable,
    /// Offer one or more files or directories to a paired device
    Send {
        fingerprint: String,
        address: SocketAddr,
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
    },
    /// Show receiver state and local transfers
    Status,
    /// Show local transfer status and progress
    List,
    /// Accept an incoming offer
    Accept { id: String },
    /// Decline an incoming offer
    Decline { id: String },
    /// Cancel a transfer
    Cancel { id: String },
}

impl TransferArgs {
    fn into_request(self) -> Result<TransferCommand, CliError> {
        // Relative arguments belong to the terminal, not the daemon.
        let absolute_path = |path: PathBuf| {
            absolute(path).map_err(|error| CliError::FileTransfer(error.to_string()))
        };
        Ok(match self {
            Self::Enable { directory } => TransferCommand::Enable {
                directory: absolute_path(directory)?,
            },
            Self::Disable => TransferCommand::Disable,
            Self::Send {
                fingerprint,
                address,
                paths,
            } => TransferCommand::Send {
                fingerprint,
                address,
                paths: paths
                    .into_iter()
                    .map(absolute_path)
                    .collect::<Result<_, _>>()?,
            },
            Self::List | Self::Status => TransferCommand::List,
            Self::Accept { id } => TransferCommand::Accept { id },
            Self::Decline { id } => TransferCommand::Decline { id },
            Self::Cancel { id } => TransferCommand::Cancel { id },
        })
    }
}

pub async fn run(args: CliArgs) -> Result<(), CliError> {
    execute(args.command).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_command_is_available_for_console_pairing() {
        assert!(CliArgs::try_parse_from(["hopscot-cli", "fingerprint"]).is_ok());
    }

    #[test]
    fn transfer_send_requires_and_resolves_paths() {
        let args = ["hopscot-cli", "transfer", "send", "peer", "127.0.0.1:4242"];
        assert!(CliArgs::try_parse_from(args).is_err());
        let cli =
            CliArgs::try_parse_from(args.into_iter().chain(["first file", "folder"])).unwrap();
        let CliSubcommand::Transfer { command } = cli.command else {
            panic!("expected a transfer command");
        };
        let TransferCommand::Send { paths, .. } = command.into_request().unwrap() else {
            panic!("expected a send request");
        };
        assert!(paths.iter().all(|path| path.is_absolute()));
        assert!(paths[0].ends_with("first file"));
        assert!(paths[1].ends_with("folder"));
    }

    #[test]
    fn transfer_status_and_control_commands_parse() {
        for (args, expected) in [
            (
                vec!["hopscot-cli", "transfer", "status"],
                TransferArgs::Status,
            ),
            (vec!["hopscot-cli", "transfer", "list"], TransferArgs::List),
            (
                vec!["hopscot-cli", "transfer", "disable"],
                TransferArgs::Disable,
            ),
            (
                vec!["hopscot-cli", "transfer", "accept", "abc"],
                TransferArgs::Accept { id: "abc".into() },
            ),
            (
                vec!["hopscot-cli", "transfer", "decline", "abc"],
                TransferArgs::Decline { id: "abc".into() },
            ),
            (
                vec!["hopscot-cli", "transfer", "cancel", "abc"],
                TransferArgs::Cancel { id: "abc".into() },
            ),
        ] {
            let cli = CliArgs::try_parse_from(args).unwrap();
            assert_eq!(cli.command, CliSubcommand::Transfer { command: expected });
        }
    }

    #[tokio::test]
    async fn transfer_reply_ignores_unsolicited_transfer_updated() {
        let status = TransferStatus {
            id: "0123456789abcdef0123456789abcdef".into(),
            peer: "peer".into(),
            state: lan_mouse_ipc::TransferState::Incoming,
            total: 42,
            received: 0,
            files: 1,
            names: vec!["notes.txt".into()],
            detail: None,
            local: None,
        };
        let mut events = futures::stream::iter([
            Ok(FrontendEvent::TransferUpdated {
                receiver: TransferReceiverState {
                    enabled: true,
                    directory: Some(PathBuf::from("/tmp")),
                },
                transfers: vec![],
            }),
            Ok(FrontendEvent::FileTransfer(Ok(vec![status.clone()]))),
        ]);
        let reply = read_transfer_reply(&mut events).await.unwrap();
        assert_eq!(reply, vec![status]);
    }

    #[tokio::test]
    async fn transfer_state_and_drain_sync_handle_transfer_updated() {
        let receiver_state = TransferReceiverState {
            enabled: true,
            directory: Some(PathBuf::from("/tmp/rx")),
        };
        let mut events = futures::stream::iter([Ok(FrontendEvent::TransferUpdated {
            receiver: receiver_state.clone(),
            transfers: vec![],
        })]);
        let (receiver, transfers) = read_transfer_state(&mut events).await.unwrap();
        assert_eq!(receiver, receiver_state);
        assert!(transfers.is_empty());

        let mut sync_events = futures::stream::iter([
            Ok(FrontendEvent::PublicKeyFingerprint("local-fp".into())),
            Ok(FrontendEvent::TransferUpdated {
                receiver: receiver_state,
                transfers: vec![],
            }),
            Ok(FrontendEvent::AuthorizedUpdated(Default::default())),
        ]);
        let fp = drain_sync(&mut sync_events).await.unwrap();
        assert_eq!(fp.as_deref(), Some("local-fp"));
        assert!(sync_events.next().await.is_none());
    }
}

async fn drain_sync<S>(rx: &mut S) -> Result<Option<String>, CliError>
where
    S: futures::Stream<Item = Result<FrontendEvent, IpcError>> + Unpin,
{
    let mut fingerprint = None;
    tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(event) = rx.next().await {
            match event? {
                FrontendEvent::PublicKeyFingerprint(fp) => fingerprint = Some(fp),
                FrontendEvent::AuthorizedUpdated(_) => return Ok(fingerprint),
                _ => {}
            }
        }
        Err(CliError::ResponseTimeout)
    })
    .await
    .map_err(|_| CliError::ResponseTimeout)?
}

async fn read_transfer_reply<S>(rx: &mut S) -> Result<Vec<TransferStatus>, CliError>
where
    S: futures::Stream<Item = Result<FrontendEvent, IpcError>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.next().await {
            match event? {
                FrontendEvent::TransferUpdated { .. } => continue,
                FrontendEvent::FileTransfer(result) => {
                    return result.map_err(CliError::FileTransfer);
                }
                _ => {}
            }
        }
        Err(CliError::ResponseTimeout)
    })
    .await
    .map_err(|_| CliError::ResponseTimeout)?
}

async fn read_transfer_state<S>(
    rx: &mut S,
) -> Result<(TransferReceiverState, Vec<TransferStatus>), CliError>
where
    S: futures::Stream<Item = Result<FrontendEvent, IpcError>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.next().await {
            match event? {
                FrontendEvent::TransferUpdated {
                    receiver,
                    transfers,
                } => return Ok((receiver, transfers)),
                _ => {}
            }
        }
        Err(CliError::ResponseTimeout)
    })
    .await
    .map_err(|_| CliError::ResponseTimeout)?
}

fn print_transfers(transfers: Vec<TransferStatus>, empty_message: &str) {
    if transfers.is_empty() {
        println!("{empty_message}");
    }
    for transfer in transfers {
        println!(
            "{}  {:?}  {}/{} bytes  {} files  peer {}",
            transfer.id.escape_default(),
            transfer.state,
            transfer.received,
            transfer.total,
            transfer.files,
            transfer.peer.escape_default()
        );
        if !transfer.names.is_empty() {
            let names = transfer
                .names
                .iter()
                .map(|name| format!("\"{}\"", name.escape_default()))
                .collect::<Vec<_>>()
                .join(", ");
            println!("  {names}");
        }
        if let Some(detail) = transfer.detail {
            println!("  {}", detail.escape_default());
        }
    }
}

async fn finish_pairing<S>(
    id: u64,
    rx: &mut S,
    tx: &mut lan_mouse_ipc::AsyncFrontendRequestWriter,
) -> Result<(), CliError>
where
    S: futures::Stream<Item = Result<FrontendEvent, IpcError>> + Unpin,
{
    let events = async {
        while let Some(event) = rx.next().await {
            match event? {
                FrontendEvent::PairingCode {
                    id: current,
                    code,
                    ips,
                    port,
                    seconds,
                } if current == id => {
                    println!("Pairing code: {code} (expires in {seconds} seconds)");
                    if ips.is_empty() {
                        println!("Use this device's LAN IPv4 address and UDP port {port}.");
                    } else {
                        let endpoints: Vec<_> = ips
                            .into_iter()
                            .map(|ip| SocketAddr::new(ip, port).to_string())
                            .collect();
                        println!("Connect to {}", endpoints.join(" or "));
                    }
                }
                FrontendEvent::PairingFinished {
                    id: current,
                    result,
                } if current == id => {
                    let address = result.map_err(CliError::Pairing)?;
                    println!(
                        "Paired with {address}. Choose an edge and activate the new peer to share input."
                    );
                    return Ok(());
                }
                _ => {}
            }
        }
        Err(CliError::ResponseTimeout)
    };
    let result = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(70), events) => result,
        _ = tokio::signal::ctrl_c() => {
            let _ = tx.request(FrontendRequest::CancelPairing { id }).await;
            return Err(CliError::Pairing("canceled".into()));
        }
    };
    match result {
        Ok(result) => result,
        Err(_) => {
            let _ = tx.request(FrontendRequest::CancelPairing { id }).await;
            Err(CliError::ResponseTimeout)
        }
    }
}

async fn execute(cmd: CliSubcommand) -> Result<(), CliError> {
    let (mut rx, mut tx) = connect_async(Some(Duration::from_millis(500))).await?;
    // Drain the automatic initial Sync burst before sending requests so a fast
    // close on Windows loopback TCP cannot trigger RST while unread Sync data
    // remains in the receive buffer.
    let initial_fp = drain_sync(&mut rx).await?;
    let mut needs_sync_ack = false;

    match cmd {
        CliSubcommand::Clipboard { command } => {
            let request = match command {
                ClipboardCommand::Enable {
                    fingerprint,
                    address,
                } => FrontendRequest::SetClipboardPeer(Some((fingerprint, address))),
                ClipboardCommand::Disable => FrontendRequest::SetClipboardPeer(None),
                ClipboardCommand::Status => FrontendRequest::GetClipboardStatus,
            };
            tx.request(request).await?;
            tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(event) = rx.next().await {
                    if let FrontendEvent::ClipboardStatus(result) = event? {
                        let state = result.map_err(CliError::Clipboard)?;
                        println!("{state:?}");
                        return Ok(());
                    }
                }
                Err(CliError::ResponseTimeout)
            })
            .await
            .map_err(|_| CliError::ResponseTimeout)??;
        }
        CliSubcommand::Transfer { command } => {
            if matches!(command, TransferArgs::Status) {
                tx.request(FrontendRequest::GetTransferState).await?;
                let (receiver, transfers) = read_transfer_state(&mut rx).await?;
                match receiver.directory {
                    Some(dir) if receiver.enabled => {
                        println!("Receiving: enabled ({})", dir.display());
                    }
                    _ => println!("Receiving: disabled"),
                }
                print_transfers(transfers, "No file transfers.");
            } else {
                let request = command.into_request()?;
                let listing = request == TransferCommand::List;
                tx.request(FrontendRequest::FileTransfer(request)).await?;
                let transfers = read_transfer_reply(&mut rx).await?;
                print_transfers(
                    transfers,
                    if listing {
                        "No file transfers."
                    } else {
                        "File transfer request accepted."
                    },
                );
            }
        }
        CliSubcommand::AcceptPair { port } => {
            let id = pairing_request_id();
            tx.request(FrontendRequest::HostPairing { id, port })
                .await?;
            finish_pairing(id, &mut rx, &mut tx).await?;
        }
        CliSubcommand::Pair { ip, port } => {
            let id = pairing_request_id();
            let code =
                tokio::task::spawn_blocking(|| rpassword::prompt_password("Six-digit code: "))
                    .await
                    .map_err(|error| CliError::Pairing(error.to_string()))?
                    .map_err(|error| CliError::Pairing(error.to_string()))?;
            tx.request(FrontendRequest::JoinPairing {
                id,
                address: SocketAddr::from((ip, port)),
                code,
            })
            .await?;
            finish_pairing(id, &mut rx, &mut tx).await?;
        }
        CliSubcommand::Fingerprint => {
            let fingerprint = if let Some(fp) = initial_fp {
                fp
            } else {
                tx.request(FrontendRequest::Sync).await?;
                drain_sync(&mut rx)
                    .await
                    .ok()
                    .flatten()
                    .ok_or(CliError::FingerprintUnavailable)?
            };
            println!("{fingerprint}");
        }
        CliSubcommand::AddClient(Client {
            hostname,
            port,
            ips,
            enter_hook,
            leave_hook,
        }) => {
            tx.request(FrontendRequest::Create).await?;
            tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(e) = rx.next().await {
                    if let FrontendEvent::Created(handle, _, _) = e? {
                        if let Some(hostname) = hostname {
                            tx.request(FrontendRequest::UpdateHostname(handle, Some(hostname)))
                                .await?;
                        }
                        if let Some(port) = port {
                            tx.request(FrontendRequest::UpdatePort(handle, port))
                                .await?;
                        }
                        if let Some(ips) = ips {
                            tx.request(FrontendRequest::UpdateFixIps(handle, ips))
                                .await?;
                        }
                        if let Some(enter_hook) = enter_hook {
                            tx.request(FrontendRequest::UpdateEnterHook(handle, Some(enter_hook)))
                                .await?;
                        }
                        if let Some(leave_hook) = leave_hook {
                            tx.request(FrontendRequest::UpdateLeaveHook(handle, Some(leave_hook)))
                                .await?;
                        }
                        return Ok::<(), CliError>(());
                    }
                }
                Err(CliError::ResponseTimeout)
            })
            .await
            .map_err(|_| CliError::ResponseTimeout)??;
            needs_sync_ack = true;
        }
        CliSubcommand::RemoveClient { id } => {
            tx.request(FrontendRequest::Delete(id)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::Activate { id } => {
            tx.request(FrontendRequest::Activate(id, true)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::Deactivate { id } => {
            tx.request(FrontendRequest::Activate(id, false)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::List => {
            tx.request(FrontendRequest::Enumerate()).await?;
            tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(e) = rx.next().await {
                    if let FrontendEvent::Enumerate(clients) = e? {
                        for (handle, config, state) in clients {
                            let host = config.hostname.unwrap_or("unknown".to_owned());
                            let port = config.port;
                            let pos = config.pos;
                            let active = state.active;
                            let ips = state.ips;
                            println!(
                                "id {handle}: {host}:{port} ({pos}) active: {active}, ips: {ips:?}"
                            );
                        }
                        return Ok::<(), CliError>(());
                    }
                }
                Err(CliError::ResponseTimeout)
            })
            .await
            .map_err(|_| CliError::ResponseTimeout)??;
        }
        CliSubcommand::SetHost { id, host } => {
            tx.request(FrontendRequest::UpdateHostname(id, host))
                .await?;
            needs_sync_ack = true;
        }
        CliSubcommand::SetPort { id, port } => {
            tx.request(FrontendRequest::UpdatePort(id, port)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::SetPosition { id, pos } => {
            tx.request(FrontendRequest::UpdatePosition(id, pos)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::SetIps { id, ips } => {
            tx.request(FrontendRequest::UpdateFixIps(id, ips)).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::EnableCapture => {
            tx.request(FrontendRequest::EnableCapture).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::EnableEmulation => {
            tx.request(FrontendRequest::EnableEmulation).await?;
            needs_sync_ack = true;
        }
        CliSubcommand::AuthorizeKey {
            description,
            sha256_fingerprint,
        } => {
            tx.request(FrontendRequest::AuthorizeKey(
                description,
                sha256_fingerprint,
            ))
            .await?;
            needs_sync_ack = true;
        }
        CliSubcommand::RemoveAuthorizedKey { sha256_fingerprint } => {
            tx.request(FrontendRequest::RemoveAuthorizedKey(sha256_fingerprint))
                .await?;
            needs_sync_ack = true;
        }
        CliSubcommand::SaveConfig => {
            tx.request(FrontendRequest::SaveConfiguration).await?;
            needs_sync_ack = true;
        }
    }

    if needs_sync_ack {
        tx.request(FrontendRequest::Sync).await?;
        let _ = drain_sync(&mut rx).await?;
    }
    let _ = tx.shutdown().await;
    Ok(())
}
