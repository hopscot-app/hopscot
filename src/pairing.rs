//! The opt-in pairing socket selects only this protocol. Input DTLS still requires a pinned peer.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use pake_cpace::{BIG_Y_BYTES, CPace, ChannelIdentifier, NetworkEncoder, Packet};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::{
    net::UdpSocket,
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;
use webrtc_dtls::{
    config::{ClientAuthType, Config, ExtendedMasterSecretType},
    conn::DTLSConn,
    crypto::Certificate,
    listener::listen,
};
use webrtc_util::{Conn, KeyingMaterialExporter, conn::Listener};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const LIFETIME: Duration = Duration::from_secs(60);
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(8);
const ATTEMPTS: u8 = 5;
const PREFIX: &[u8; 4] = b"HSP1";
const HELLO: u8 = 1;
const REPLY: u8 = 2;
const CONFIRM: u8 = 3;
const DONE: u8 = 4;
const DEVICE_INFO: u8 = 5;
const DEVICE_INFO_TIMEOUT: Duration = Duration::from_millis(350);
const CONFIRM_LEN: usize = 64;
const OFFER_LEN: usize = BIG_Y_BYTES + 2;

#[derive(Debug, Error)]
pub(crate) enum PairError {
    #[error("the pairing code must be six digits")]
    CodeFormat,
    #[error("pairing expired or the other device did not respond")]
    TimedOut,
    #[error("pairing canceled")]
    Canceled,
    #[error("pairing could not confirm the code or the peer identity")]
    Authentication,
    #[error("too many unsuccessful pairing attempts; create a new code")]
    AttemptLimit,
    #[error("could not generate a pairing code")]
    Random,
    #[error("pairing network error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not open the pairing connection: {0}")]
    Dtls(#[from] webrtc_dtls::Error),
    #[error("pairing connection failed: {0}")]
    Transport(#[from] webrtc_util::Error),
}

#[derive(Debug)]
pub(crate) struct PairedPeer {
    pub fingerprint: String,
    pub address: SocketAddr,
    pub device_info: Option<lan_mouse_ipc::DeviceInfo>,
}

#[derive(Clone, Copy)]
struct InputPort(u16);

impl NetworkEncoder for InputPort {
    fn network_encode_with(&self, point: &Packet) -> Vec<u8> {
        [&self.0.to_be_bytes()[..], point].concat()
    }

    fn network_decode_from(message: &[u8]) -> Result<(Self, Packet), pake_cpace::Error> {
        if message.len() != OFFER_LEN {
            return Err(pake_cpace::Error::InvalidMsgSize);
        }
        let port = u16::from_be_bytes([message[0], message[1]]);
        if port == 0 {
            return Err(pake_cpace::Error::InvalidMsgEncoding);
        }
        let point = message[2..]
            .try_into()
            .map_err(|_| pake_cpace::Error::InvalidMsgSize)?;
        Ok((Self(port), point))
    }
}

pub(crate) fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|digit| digit.is_ascii_digit())
}

fn random_code() -> Result<Zeroizing<String>, PairError> {
    const RANGE: u32 = 1_000_000;
    let cutoff = u32::MAX - u32::MAX % RANGE;
    loop {
        let mut bytes = [0; 4];
        getrandom::getrandom(&mut bytes).map_err(|_| PairError::Random)?;
        let value = u32::from_ne_bytes(bytes);
        if value < cutoff {
            return Ok(Zeroizing::new(format!("{:06}", value % RANGE)));
        }
    }
}

fn settings(cert: Certificate, initiator: bool) -> Config {
    Config {
        certificates: vec![cert],
        server_name: "ignored".to_owned(),
        // Both DTLS signatures are still checked. CPace below authenticates the
        // exporter and exact certificate pair before either key can be pinned.
        insecure_skip_verify: initiator,
        client_auth: ClientAuthType::RequireAnyClientCert,
        extended_master_secret: ExtendedMasterSecretType::Require,
        ..Default::default()
    }
}

pub(crate) async fn host(
    bind: SocketAddr,
    cert: Certificate,
    input_port: u16,
    cancel: CancellationToken,
    display: impl FnOnce(&str, SocketAddr),
) -> Result<PairedPeer, PairError> {
    host_with_lifetime(bind, cert, input_port, cancel, display, LIFETIME).await
}

async fn host_with_lifetime(
    bind: SocketAddr,
    cert: Certificate,
    input_port: u16,
    cancel: CancellationToken,
    display: impl FnOnce(&str, SocketAddr),
    lifetime: Duration,
) -> Result<PairedPeer, PairError> {
    let code = random_code()?;
    let listener = listen(bind, settings(cert.clone(), false)).await?;
    let address = listener.addr().await?;
    let deadline = Instant::now() + lifetime;
    display(&code, address);
    let result = listen_for_peer(&listener, &cert, input_port, &code, deadline, &cancel).await;
    let _ = listener.close().await;
    result
}

async fn listen_for_peer(
    listener: &impl Listener,
    cert: &Certificate,
    input_port: u16,
    code: &str,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<PairedPeer, PairError> {
    for _ in 0..ATTEMPTS {
        let accept = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(PairError::Canceled),
            _ = tokio::time::sleep_until(deadline) => return Err(PairError::TimedOut),
            accept = listener.accept() => accept,
        };
        let (conn, addr) = match accept {
            Ok(value) => value,
            Err(_) => continue,
        };
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(PairError::Canceled),
            _ = tokio::time::sleep_until(deadline.min(Instant::now() + ATTEMPT_TIMEOUT)) => Err(PairError::TimedOut),
            result = exchange(&*conn, addr, cert, input_port, code, false) => result,
        };
        let _ = timeout(Duration::from_millis(250), conn.close()).await;
        match result {
            Ok(peer) if !cancel.is_cancelled() && Instant::now() < deadline => return Ok(peer),
            _ if cancel.is_cancelled() => return Err(PairError::Canceled),
            _ if Instant::now() >= deadline => return Err(PairError::TimedOut),
            _ => {}
        }
    }
    Err(PairError::AttemptLimit)
}

pub(crate) async fn join(
    addr: SocketAddr,
    cert: Certificate,
    input_port: u16,
    code: Zeroizing<String>,
    cancel: CancellationToken,
) -> Result<PairedPeer, PairError> {
    if !valid_code(&code) {
        return Err(PairError::CodeFormat);
    }
    if !addr.is_ipv4() {
        return Err(PairError::Io(std::io::Error::other(
            "Hopscot pairing requires an IPv4 address",
        )));
    }
    let deadline = Instant::now() + ATTEMPT_TIMEOUT;
    let socket = Arc::new(UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?);
    socket.connect(addr).await?;
    let conn = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(PairError::Canceled),
        _ = tokio::time::sleep_until(deadline) => return Err(PairError::TimedOut),
        result = DTLSConn::new(socket, settings(cert.clone(), true), true, None) => result?,
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(PairError::Canceled),
        _ = tokio::time::sleep_until(deadline) => Err(PairError::TimedOut),
        result = exchange(&conn, addr, &cert, input_port, &code, true) => result,
    };
    let _ = timeout(Duration::from_millis(250), conn.close()).await;
    result
}

async fn exchange(
    conn: &(dyn Conn + Send + Sync),
    addr: SocketAddr,
    cert: &Certificate,
    input_port: u16,
    code: &str,
    initiator: bool,
) -> Result<PairedPeer, PairError> {
    let conn = conn
        .as_any()
        .downcast_ref::<DTLSConn>()
        .ok_or(PairError::Authentication)?;
    let state = conn.connection_state().await;
    let remote = state
        .peer_certificates
        .first()
        .ok_or(PairError::Authentication)?;
    let own = cert.certificate.first().ok_or(PairError::Authentication)?;
    let own_digest = Sha256::digest(own.as_ref());
    let peer_digest = Sha256::digest(remote);
    if own_digest == peer_digest {
        return Err(PairError::Authentication);
    }
    let exporter = Zeroizing::new(
        state
            .export_keying_material("EXPORTER-Hopscot-pairing-v1", &[], 48)
            .await
            .map_err(|_| PairError::Authentication)?,
    );
    let nonce = exporter[..16]
        .try_into()
        .map_err(|_| PairError::Authentication)?;
    let (client, server) = if initiator {
        (&own_digest, &peer_digest)
    } else {
        (&peer_digest, &own_digest)
    };
    let context = [PREFIX.as_slice(), &exporter[16..]];
    let channel = ChannelIdentifier {
        id_a: client,
        id_b: server,
        extra_context: &context,
    };
    let local = CPace::new(&nonce, code.as_bytes(), &channel, &InputPort(input_port))
        .map_err(|_| PairError::Random)?;

    let remote_port = if initiator {
        send(conn, HELLO, local.message()).await?;
        let reply = receive::<{ OFFER_LEN + CONFIRM_LEN }>(conn, REPLY).await?;
        let (negotiation, peer_port) = local
            .initiator_process_message::<InputPort>(reply[..OFFER_LEN].to_vec())
            .map_err(|_| PairError::Authentication)?;
        let tag = negotiation.tag();
        let mut key = negotiation
            .verify_tag(&reply[OFFER_LEN..])
            .map_err(|_| PairError::Authentication)?;
        key.zeroize();
        send(conn, CONFIRM, &tag).await?;
        receive::<0>(conn, DONE).await?;
        peer_port
    } else {
        let offer = receive::<OFFER_LEN>(conn, HELLO).await?;
        let (process, peer_port) = CPace::responder_process_message::<InputPort>(offer.to_vec())
            .map_err(|_| PairError::Authentication)?;
        let negotiation = process
            .finish(local)
            .map_err(|_| PairError::Authentication)?;
        let reply = [negotiation.own_message(), &negotiation.tag()].concat();
        send(conn, REPLY, &reply).await?;
        let tag = receive::<CONFIRM_LEN>(conn, CONFIRM).await?;
        let mut key = negotiation
            .verify_tag(&tag)
            .map_err(|_| PairError::Authentication)?;
        key.zeroize();
        send(conn, DONE, &[]).await?;
        peer_port
    };

    Ok(PairedPeer {
        fingerprint: crate::crypto::generate_fingerprint(remote),
        address: SocketAddr::new(addr.ip(), remote_port.0),
        device_info: timeout(DEVICE_INFO_TIMEOUT, exchange_device_info(conn, initiator))
            .await
            .ok()
            .flatten(),
    })
}

// Profiles are optional and exchanged only after the code and certificates are confirmed.
async fn exchange_device_info(conn: &DTLSConn, initiator: bool) -> Option<lan_mouse_ipc::DeviceInfo> {
    let local = lan_mouse_ipc::DeviceInfo {
        os: std::env::consts::OS.to_owned(),
        hostname: device_label(
            std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .or_else(|_| std::fs::read_to_string("/etc/hostname"))
                .unwrap_or_default(),
        ),
        username: device_label(
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_default(),
        ),
    };
    let payload = serde_json::to_vec(&local).ok()?;
    if initiator {
        send(conn, DEVICE_INFO, &payload).await.ok()?;
    }
    let mut frame = [0; 1024];
    let size = Conn::recv(conn, &mut frame).await.ok()?;
    if size <= 5 || &frame[..4] != PREFIX || frame[4] != DEVICE_INFO {
        return None;
    }
    let peer: lan_mouse_ipc::DeviceInfo = serde_json::from_slice(&frame[5..size]).ok()?;
    if !initiator {
        send(conn, DEVICE_INFO, &payload).await.ok()?;
    }
    Some(lan_mouse_ipc::DeviceInfo {
        os: device_label(peer.os),
        hostname: device_label(peer.hostname),
        username: device_label(peer.username),
    })
}

fn device_label(value: String) -> String {
    value.trim().chars().filter(|c| !c.is_control()).take(64).collect()
}

async fn send(conn: &DTLSConn, kind: u8, body: &[u8]) -> Result<(), PairError> {
    let message = [PREFIX.as_slice(), &[kind], body].concat();
    if Conn::send(conn, &message).await? != message.len() {
        return Err(PairError::Authentication);
    }
    Ok(())
}

async fn receive<const N: usize>(conn: &DTLSConn, kind: u8) -> Result<[u8; N], PairError> {
    let mut buf = [0; 128];
    let len = Conn::recv(conn, &mut buf).await?;
    if len != N + 5 || &buf[..4] != PREFIX || buf[4] != kind {
        return Err(PairError::Authentication);
    }
    buf[5..len]
        .try_into()
        .map_err(|_| PairError::Authentication)
}

pub(crate) fn lan_addresses() -> Vec<IpAddr> {
    let mut addresses: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .iter()
        .map(|interface| interface.ip())
        .filter(|ip| ip.is_ipv4() && !ip.is_loopback())
        .collect();
    addresses.sort_unstable_by_key(|ip| (!matches!(ip, IpAddr::V4(ip) if ip.is_link_local()), *ip));
    addresses.dedup();
    addresses
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    fn cert() -> Certificate {
        Certificate::generate_self_signed(["ignored".to_owned()]).unwrap()
    }

    async fn offer(
        certificate: Certificate,
        lifetime: Duration,
    ) -> (
        String,
        SocketAddr,
        CancellationToken,
        tokio::task::JoinHandle<Result<PairedPeer, PairError>>,
    ) {
        let (ready, waiting) = oneshot::channel();
        let cancel = CancellationToken::new();
        let task = tokio::spawn(host_with_lifetime(
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            certificate,
            4242,
            cancel.clone(),
            move |code, addr| {
                ready.send((code.to_owned(), addr)).unwrap();
            },
            lifetime,
        ));
        let (code, addr) = waiting.await.unwrap();
        (code, addr, cancel, task)
    }

    #[tokio::test]
    async fn confirmed_join_pins_the_exact_certificates_and_input_ports() {
        let (server, client) = (cert(), cert());
        let (code, addr, _, task) = offer(server.clone(), LIFETIME).await;
        let start = Instant::now();
        let host = join(
            addr,
            client.clone(),
            4342,
            Zeroizing::new(code),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let guest = task.await.unwrap().unwrap();
        assert_eq!(
            host.fingerprint,
            crate::crypto::certificate_fingerprint(&server)
        );
        assert_eq!(
            guest.fingerprint,
            crate::crypto::certificate_fingerprint(&client)
        );
        assert_eq!((host.address.port(), guest.address.port()), (4242, 4342));
        assert_eq!(host.device_info.unwrap().os, std::env::consts::OS);
        assert_eq!(guest.device_info.unwrap().os, std::env::consts::OS);
        println!(
            "Local DTLS + CPace exchange completed in {:?}",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn bad_codes_never_pair_and_exhaust_the_window() {
        let (code, addr, _, task) = offer(cert(), LIFETIME).await;
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..ATTEMPTS {
            let result = join(
                addr,
                cert(),
                4342,
                Zeroizing::new(wrong.to_owned()),
                CancellationToken::new(),
            )
            .await;
            assert!(
                matches!(result, Err(PairError::Authentication)),
                "{result:?}"
            );
        }
        assert!(matches!(task.await.unwrap(), Err(PairError::AttemptLimit)));
    }

    #[tokio::test]
    async fn expired_or_canceled_windows_yield_no_peer() {
        let (_, _, _, expired) = offer(cert(), Duration::from_millis(25)).await;
        assert!(matches!(expired.await.unwrap(), Err(PairError::TimedOut)));
        let (_, _, cancellation, canceled) = offer(cert(), LIFETIME).await;
        cancellation.cancel();
        assert!(matches!(canceled.await.unwrap(), Err(PairError::Canceled)));
    }

    #[tokio::test]
    async fn matching_certificates_cannot_pair_with_themselves() {
        let certificate = cert();
        let (code, addr, cancel, task) = offer(certificate.clone(), LIFETIME).await;
        let result = join(
            addr,
            certificate,
            4342,
            Zeroizing::new(code),
            CancellationToken::new(),
        )
        .await;
        assert!(matches!(result, Err(PairError::Authentication)));
        cancel.cancel();
        assert!(matches!(task.await.unwrap(), Err(PairError::Canceled)));
    }
}
