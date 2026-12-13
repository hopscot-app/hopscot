use clap::{Args, Parser, Subcommand};
use futures::StreamExt;

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use thiserror::Error;

use lan_mouse_ipc::{
    AsyncFrontendEventReader, ClientHandle, ConnectionError, DEFAULT_PAIRING_PORT, FrontendEvent,
    FrontendRequest, IpcError, Position, connect_async, pairing_request_id,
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
}

async fn drain_sync(rx: &mut AsyncFrontendEventReader) -> Result<Option<String>, CliError> {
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

async fn finish_pairing(
    id: u64,
    rx: &mut AsyncFrontendEventReader,
    tx: &mut lan_mouse_ipc::AsyncFrontendRequestWriter,
) -> Result<(), CliError> {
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
