use std::{
    convert::Infallible,
    io,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Full, Limited, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Frame, Incoming},
    client::conn::http1 as client,
    server::conn::http1 as server,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_util::{io::ReaderStream, sync::CancellationToken};

use super::{
    FileTransfer, Manifest, OFFER_LIFETIME, State, Status, UPLOAD_IDLE, lookup,
    manifest::{MAX_MANIFEST_BYTES, open_source, scan},
    terminal, tls,
};

type Body = UnsyncBoxBody<Bytes, io::Error>;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const BUFFER: usize = 64 * 1024;
const PROGRESS_STEP: u64 = 1024 * 1024;

pub(super) async fn listen(
    service: FileTransfer,
    socket: TcpListener,
    tls: rustls::ServerConfig,
    stop: CancellationToken,
) {
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let limit = Arc::new(Semaphore::new(8));
    let mut cleanup = tokio::time::interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = cleanup.tick() => service.expire(),
            accepted = socket.accept() => {
                let Ok((tcp, address)) = accepted else {
                    sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let Ok(permit) = limit.clone().try_acquire_owned() else { continue; };
                let (acceptor, service, stop) = (acceptor.clone(), service.clone(), stop.clone());
                tokio::spawn(async move {
                    let _permit = permit;
                    let Ok(Ok(tls)) = timeout(IO_TIMEOUT, acceptor.accept(tcp)).await else { return; };
                    let Some(cert) = tls.get_ref().1.peer_certificates().and_then(|chain| chain.first()) else { return; };
                    let peer = crate::crypto::generate_fingerprint(cert.as_ref());
                    let handler = hyper::service::service_fn(|request| serve(request, &service, &peer, address.ip()));
                    let mut http = server::Builder::new();
                    http.timer(TokioTimer::new()).header_read_timeout(IO_TIMEOUT).max_headers(32).max_buf_size(BUFFER);
                    tokio::select! {
                        _ = stop.cancelled() => {}
                        _ = http.serve_connection(TokioIo::new(tls), handler) => {}
                    }
                });
            }
        }
    }
}

async fn serve(
    request: Request<Incoming>,
    service: &FileTransfer,
    peer: &str,
    peer_ip: std::net::IpAddr,
) -> Result<Response<Body>, Infallible> {
    if !service.is_paired(peer) {
        return Ok(error(StatusCode::FORBIDDEN, "peer is not authorized"));
    }
    let uri = request.uri().path();
    let result = match (
        request.method(),
        uri.split('/').collect::<Vec<_>>().as_slice(),
    ) {
        (&Method::POST, ["", "hopscot", "transfer", "v1", "offer"]) => {
            let Some(length) = content_length(&request).filter(|n| *n <= MAX_MANIFEST_BYTES as u64)
            else {
                return Ok(error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "manifest is missing or too large",
                ));
            };
            let body = Limited::new(request.into_body(), length as usize);
            match timeout(IO_TIMEOUT, body.collect()).await {
                Ok(Ok(payload)) => match serde_json::from_slice::<Manifest>(&payload.to_bytes()) {
                    Ok(manifest) => service.offer(peer, manifest, Some(peer_ip)),
                    Err(_) => Err("invalid manifest".into()),
                },
                _ => Err("manifest body was incomplete".into()),
            }
        }
        (&Method::GET, ["", "hopscot", "transfer", "v1", id]) => service.remote_status(peer, id),
        (&Method::DELETE, ["", "hopscot", "transfer", "v1", id]) => service.cancel_remote(peer, id),
        (&Method::PUT, ["", "hopscot", "transfer", "v1", id, index]) => {
            let (Some(length), Ok(index)) = (content_length(&request), index.parse()) else {
                return Ok(error(
                    StatusCode::BAD_REQUEST,
                    "file requires a length and entry number",
                ));
            };
            let id = id.to_string();
            upload(service, peer, &id, index, length, request.into_body()).await
        }
        _ => {
            return Ok(error(
                StatusCode::NOT_FOUND,
                "transfer API endpoint not found",
            ));
        }
    };
    Ok(match result {
        Ok(mut status) => {
            // Only metadata held by both sides belongs on the wire.
            status.detail = None;
            status.local = None;
            status.names.clear();
            json(&status)
        }
        Err(_) => error(StatusCode::CONFLICT, "transfer request rejected"),
    })
}

fn content_length(request: &Request<Incoming>) -> Option<u64> {
    request
        .headers()
        .get(hyper::header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

async fn upload(
    service: &FileTransfer,
    peer: &str,
    id: &str,
    index: usize,
    length: u64,
    mut body: Incoming,
) -> Result<Status, String> {
    let pre = {
        let mut inner = service.0.inner.lock().expect("transfers");
        let expired = super::expire_offers(&mut inner);
        let result = match lookup(&mut inner, peer, id) {
            Err(err) => Err(err),
            Ok(job)
                if job.status.state != State::Accepted
                    || job.next != Some(index)
                    || !service.is_paired(peer) =>
            {
                Err("file was not accepted".into())
            }
            Ok(job) => {
                let entry = job.manifest.entries[index].clone();
                if entry.size != length {
                    Err("file differs from manifest".into())
                } else {
                    match job.stage.take() {
                        Some(stage) => {
                            job.status.state = State::Transferring;
                            Ok((stage, entry, job.status.received, job.stop.clone()))
                        }
                        None => Err("staging is not ready".into()),
                    }
                }
            }
        };
        (result, expired)
    };
    if pre.0.is_ok() || pre.1 {
        service.notify();
    }
    let (stage, entry, initial, stop) = pre.0?;
    let mut lease = UploadLease {
        service,
        id,
        peer,
        stage: Some(stage),
    };
    let path = lease
        .stage
        .as_ref()
        .expect("upload stage")
        .file_path(&entry)?;
    let applied = upload_body(
        service, peer, id, &path, entry.size, initial, &stop, &mut body,
    )
    .await;
    applied?;
    let stage = {
        let mut inner = service.0.inner.lock().expect("transfers");
        let job = lookup(&mut inner, peer, id)?;
        if terminal(&job.status.state) || stop.is_cancelled() || !service.is_paired(peer) {
            return Err("upload was cancelled".into());
        }
        job.status.received = initial + entry.size;
        job.next = job
            .manifest
            .entries
            .iter()
            .enumerate()
            .skip(index + 1)
            .find(|(_, item)| !item.directory)
            .map(|(index, _)| index);
        let stage = lease.stage.take().expect("upload stage");
        if job.next.is_some() {
            job.status.state = State::Accepted;
            job.expires = Instant::now() + UPLOAD_IDLE;
            job.stage = Some(stage);
            let status = job.status.clone();
            drop(inner);
            service.notify();
            return Ok(status);
        }
        job.begin_publish();
        stage
    };
    service.notify();
    service.publish(id, stage).await
}

struct UploadLease<'a> {
    service: &'a FileTransfer,
    id: &'a str,
    peer: &'a str,
    stage: Option<super::Stage>,
}

impl Drop for UploadLease<'_> {
    fn drop(&mut self) {
        if let Some(stage) = self.stage.take() {
            let changed = {
                let mut inner = self.service.0.inner.lock().expect("transfers");
                if let Ok(job) = lookup(&mut inner, self.peer, self.id) {
                    if !terminal(&job.status.state) {
                        let before = job.status.state;
                        job.cancel(State::Failed);
                        job.status.detail =
                            Some("upload interrupted, incomplete, or failed to write".into());
                        job.status.state != before
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                self.service.notify();
            }
            tokio::task::spawn_blocking(move || drop(stage));
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Keep the validated upload inputs explicit"
)]
async fn upload_body(
    service: &FileTransfer,
    peer: &str,
    id: &str,
    path: &std::path::Path,
    size: u64,
    initial: u64,
    stop: &CancellationToken,
    body: &mut Incoming,
) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
        .map_err(|_| "could not open staging file")?;
    let mut received = 0_u64;
    let mut reported = 0_u64;
    loop {
        let frame = tokio::select! {
            _ = stop.cancelled() => return Err("cancelled".into()),
            frame = timeout(UPLOAD_IDLE, body.frame()) => frame.map_err(|_| "upload stalled")?,
        };
        let Some(frame) = frame else {
            break;
        };
        let chunk = frame
            .map_err(|_| "upload read failed")?
            .into_data()
            .map_err(|_| "unexpected HTTP trailers")?;
        received = received
            .checked_add(chunk.len() as u64)
            .filter(|n| *n <= size)
            .ok_or("upload exceeded file size")?;
        file.write_all(&chunk)
            .await
            .map_err(|_| "could not write staging file")?;
        if received - reported >= PROGRESS_STEP {
            {
                let mut inner = service.0.inner.lock().expect("transfers");
                lookup(&mut inner, peer, id)?.status.received = initial + received;
            }
            service.notify();
            reported = received;
        }
    }
    if received != size {
        return Err("file ended early".into());
    }
    file.sync_all()
        .await
        .map_err(|_| "could not flush staging file".into())
}

fn full(data: impl Into<Bytes>) -> Body {
    Full::new(data.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}
fn json(status: &Status) -> Response<Body> {
    Response::builder()
        .header("content-type", "application/json")
        .body(full(
            serde_json::to_vec(status).expect("serializable transfer status"),
        ))
        .expect("valid response")
}
fn error(code: StatusCode, text: &'static str) -> Response<Body> {
    Response::builder()
        .status(code)
        .body(full(text))
        .expect("valid response")
}

pub(super) struct Client {
    tx: client::SendRequest<Body>,
    io: tokio::task::JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.io.abort();
    }
}

impl Client {
    pub(super) async fn connect(
        certificate: &super::Certificate,
        peer: &str,
        address: super::SocketAddr,
    ) -> Result<Self, String> {
        let tcp = timeout(IO_TIMEOUT, TcpStream::connect(address))
            .await
            .map_err(|_| "transfer port timed out")?
            .map_err(|error| format!("could not connect to transfer port: {error}"))?;
        let connector = TlsConnector::from(Arc::new(tls::client(certificate, peer)?));
        let name = rustls::pki_types::ServerName::try_from("hopscot").expect("static DNS name");
        let tls = timeout(IO_TIMEOUT, connector.connect(name, tcp))
            .await
            .map_err(|_| "paired TLS handshake timed out")?
            .map_err(|_| "paired TLS authentication failed")?;
        let (tx, connection) = client::handshake(TokioIo::new(tls))
            .await
            .map_err(|_| "could not initialize HTTPS")?;
        let io = tokio::spawn(async move {
            let _ = connection.await;
        });
        Ok(Self { tx, io })
    }

    pub(super) async fn request(
        &mut self,
        method: Method,
        path: &str,
        length: u64,
        body: Body,
    ) -> Result<Status, String> {
        let request = Request::builder()
            .method(method)
            .uri(format!("/hopscot/transfer/v1/{path}"))
            .header("host", "hopscot")
            .header("content-length", length)
            .body(body)
            .map_err(|_| "invalid transfer request")?;
        let response = self
            .tx
            .send_request(request)
            .await
            .map_err(|_| "transfer connection closed")?;
        if !response.status().is_success() {
            return Err(format!(
                "peer rejected the transfer request ({})",
                response.status().as_u16()
            ));
        }
        let bytes = Limited::new(response.into_body(), 4096)
            .collect()
            .await
            .map_err(|_| "invalid transfer response")?
            .to_bytes();
        let status: Status =
            serde_json::from_slice(&bytes).map_err(|_| "invalid transfer status")?;
        if status.id.len() != 32 || !status.id.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err("invalid transfer ID".into());
        }
        Ok(status)
    }

    async fn status(&mut self, method: Method, id: &str) -> Result<Status, String> {
        timeout(IO_TIMEOUT, self.request(method, id, 0, full(Bytes::new())))
            .await
            .map_err(|_| "peer response timed out".to_owned())?
    }
}

// Race authenticated connections only. An offer is sent once, to the winner.
async fn connect_candidates(
    certificate: &super::Certificate,
    peer: &str,
    addresses: &[super::SocketAddr],
) -> Result<(Client, super::SocketAddr), String> {
    use futures::{StreamExt, stream::FuturesUnordered};
    let direct = addresses.iter().copied().any(crate::discovery::direct_link);
    let mut attempts = FuturesUnordered::new();
    for &address in addresses {
        attempts.push(async move {
            if direct && !crate::discovery::direct_link(address) {
                sleep(Duration::from_millis(750)).await;
            }
            (Client::connect(certificate, peer, address).await, address)
        });
    }
    let mut errors = Vec::new();
    while let Some((result, address)) = attempts.next().await {
        match result {
            Ok(client) => return Ok((client, address)),
            Err(error) => errors.push(format!("{address}: {error}")),
        }
    }
    Err(if errors.is_empty() {
        "No recipient address available".into()
    } else {
        errors.join("; ")
    })
}

pub(super) async fn send_files(
    service: &FileTransfer,
    job: &str,
    peer: &str,
    addresses: Vec<super::SocketAddr>,
    paths: Vec<PathBuf>,
    stop: CancellationToken,
) -> Result<(), String> {
    let (manifest, sources) = tokio::select! {
        _ = stop.cancelled() => return Ok(()),
        scanned = tokio::task::spawn_blocking(move || scan(paths)) => scanned.map_err(|_| "file scan stopped")??,
    };
    let total = manifest.entries.iter().map(|item| item.size).sum();
    let files = sources.iter().flatten().count();
    service.update_outgoing(job, |status| {
        status.total = total;
        status.files = files;
        status.names = manifest
            .entries
            .iter()
            .filter(|entry| !entry.path.contains('/'))
            .take(8)
            .map(|entry| {
                if entry.directory {
                    format!("{}/", entry.path)
                } else {
                    entry.path.clone()
                }
            })
            .collect();
    });
    let (mut client, address) = tokio::select! {
        _ = stop.cancelled() => return Ok(()),
        client = connect_candidates(&service.0.certificate, peer, &addresses) => client?,
    };
    service.update_outgoing(job, |status| {
        if let Some(local) = status.local.as_mut() {
            local.peer_ip = Some(address.ip());
        }
    });
    if !service.is_paired(peer) {
        return Err("peer pairing status changed".into());
    }
    let data = serde_json::to_vec(&manifest).map_err(|_| "could not encode manifest")?;
    if stop.is_cancelled() {
        return Ok(());
    }
    // Once the offer is sent, wait for its ID so a concurrent cancel can withdraw it.
    let offer = timeout(
        IO_TIMEOUT,
        client.request(Method::POST, "offer", data.len() as u64, full(data)),
    )
    .await
    .map_err(|_| "file offer timed out")??;
    let id = offer.id;
    let result = tokio::select! {
        _ = stop.cancelled() => Err("transfer cancelled".into()),
        result = send_accepted(service, &mut client, job, &id, manifest, sources) => result,
    };
    match result {
        Ok(state) => {
            service.update_outgoing(job, |status| {
                if status.state != State::Cancelled {
                    status.state = state;
                }
            });
            Ok(())
        }
        Err(error) => {
            // Send explicit cancellation first when possible so the peer
            // can distinguish it from the connection dropping mid-body.
            let _held_upload = if stop.is_cancelled() {
                Some(client)
            } else {
                drop(client);
                None
            };
            if let Ok((mut control, _)) =
                connect_candidates(&service.0.certificate, peer, &addresses).await
            {
                let _ = control.status(Method::DELETE, &id).await;
            }
            Err(error)
        }
    }
}

async fn send_accepted(
    service: &FileTransfer,
    client: &mut Client,
    job: &str,
    id: &str,
    manifest: Manifest,
    sources: Vec<Option<PathBuf>>,
) -> Result<State, String> {
    let until = Instant::now() + OFFER_LIFETIME;
    loop {
        let offer = client.status(Method::GET, id).await?;
        match offer.state {
            State::Accepted => break,
            state if terminal(&state) => return Ok(state),
            State::Incoming | State::Transferring if Instant::now() < until => {
                sleep(Duration::from_millis(500)).await
            }
            _ => return Err("peer did not accept the offer in time".into()),
        }
    }
    if sources.iter().all(Option::is_none) {
        let publish_until = Instant::now() + UPLOAD_IDLE;
        loop {
            let offer = client.status(Method::GET, id).await?;
            if terminal(&offer.state) {
                return Ok(offer.state);
            }
            if Instant::now() >= publish_until {
                return Err("peer did not confirm completed files".into());
            }
            sleep(Duration::from_millis(200)).await;
        }
    }
    let mut sent = 0;
    for (index, (entry, source)) in manifest.entries.into_iter().zip(sources).enumerate() {
        let Some(source) = source else {
            continue;
        };
        let size = entry.size;
        let file = tokio::task::spawn_blocking(move || open_source(&source, size))
            .await
            .map_err(|_| "source file task stopped")??;
        let body = ReaderStream::with_capacity(tokio::fs::File::from_std(file).take(size), BUFFER);
        let counter = service.clone();
        let job_id = job.to_owned();
        let mut observed = 0;
        let mut reported = 0;
        use futures::StreamExt;
        let body = body.map(move |next| {
            next.map(|data| {
                observed += data.len() as u64;
                if observed - reported >= PROGRESS_STEP {
                    reported = observed;
                    counter.update_outgoing(&job_id, |status| status.received = sent + observed);
                }
                Frame::data(data)
            })
        });
        service.update_outgoing(job, |status| status.state = State::Transferring);
        let body = StreamBody::new(body).boxed_unsync();
        let reply = timeout(
            Duration::from_secs(3600),
            client.request(Method::PUT, &format!("{id}/{index}"), size, body),
        )
        .await
        .map_err(|_| "upload timed out")??;
        sent += size;
        service.update_outgoing(job, |status| status.received = sent);
        if terminal(&reply.state) {
            return Ok(reply.state);
        }
    }
    Err("peer did not confirm completed files".into())
}
