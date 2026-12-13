use futures::{Stream, StreamExt, stream::SelectAll};
#[cfg(unix)]
use std::path::PathBuf;
use std::{
    collections::HashMap,
    io::ErrorKind,
    pin::Pin,
    task::{Context, Poll},
};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, WriteHalf};
use tokio_stream::wrappers::LinesStream;

#[cfg(unix)]
use tokio::net::UnixListener;
#[cfg(unix)]
use tokio::net::UnixStream;

#[cfg(windows)]
use tokio::net::TcpListener;
#[cfg(windows)]
use tokio::net::TcpStream;

use crate::{FrontendEvent, FrontendRequest, IpcError, IpcListenerCreationError};

#[cfg(unix)]
type FrontendStream = UnixStream;
#[cfg(windows)]
type FrontendStream = TcpStream;

type IncomingLine = (u64, Option<std::io::Result<String>>);
type FrontendLines = Pin<Box<dyn Stream<Item = IncomingLine> + Send>>;

pub struct AsyncFrontendListener {
    #[cfg(windows)]
    listener: TcpListener,
    #[cfg(unix)]
    listener: UnixListener,
    #[cfg(unix)]
    socket_path: PathBuf,
    line_streams: SelectAll<FrontendLines>,
    tx_streams: HashMap<u64, WriteHalf<FrontendStream>>,
    next_client: u64,
}

impl AsyncFrontendListener {
    pub async fn new() -> Result<Self, IpcListenerCreationError> {
        #[cfg(unix)]
        let (socket_path, listener) = {
            let socket_path = crate::default_socket_path()?;

            log::debug!("remove socket: {socket_path:?}");
            if socket_path.exists() {
                // try to connect to see if some other instance
                // of lan-mouse is already running
                match UnixStream::connect(&socket_path).await {
                    // connected -> lan-mouse is already running
                    Ok(_) => return Err(IpcListenerCreationError::AlreadyRunning),
                    // lan-mouse is not running but a socket was left behind
                    Err(e) => {
                        log::debug!("{socket_path:?}: {e} - removing left behind socket");
                        let _ = std::fs::remove_file(&socket_path);
                    }
                }
            }
            let listener = match UnixListener::bind(&socket_path) {
                Ok(ls) => ls,
                // some other lan-mouse instance has bound the socket in the meantime
                Err(e) if e.kind() == ErrorKind::AddrInUse => {
                    return Err(IpcListenerCreationError::AlreadyRunning);
                }
                Err(e) => return Err(IpcListenerCreationError::Bind(e)),
            };
            (socket_path, listener)
        };

        #[cfg(windows)]
        let listener = match TcpListener::bind("127.0.0.1:5252").await {
            Ok(ls) => ls,
            // some other lan-mouse instance has bound the socket in the meantime
            Err(e) if e.kind() == ErrorKind::AddrInUse => {
                return Err(IpcListenerCreationError::AlreadyRunning);
            }
            Err(e) => return Err(IpcListenerCreationError::Bind(e)),
        };

        let adapter = Self {
            listener,
            #[cfg(unix)]
            socket_path,
            line_streams: SelectAll::new(),
            tx_streams: HashMap::new(),
            next_client: 0,
        };

        Ok(adapter)
    }

    pub async fn broadcast(&mut self, notify: FrontendEvent) {
        // encode event
        let mut json = serde_json::to_string(&notify).unwrap();
        json.push('\n');

        let mut closed = vec![];
        for (&client, tx) in &mut self.tx_streams {
            if tx.write_all(json.as_bytes()).await.is_err() {
                closed.push(client);
            }
        }
        for client in closed {
            self.tx_streams.remove(&client);
        }
    }

    pub async fn reply(&mut self, client: u64, event: FrontendEvent) {
        if let Some(tx) = self.tx_streams.get_mut(&client) {
            let mut json = serde_json::to_string(&event).unwrap();
            json.push('\n');
            if tx.write_all(json.as_bytes()).await.is_err() {
                self.tx_streams.remove(&client);
            }
        }
    }
}

#[cfg(unix)]
impl Drop for AsyncFrontendListener {
    fn drop(&mut self) {
        log::debug!("remove socket: {:?}", self.socket_path);
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Stream for AsyncFrontendListener {
    type Item = Result<(Option<u64>, FrontendRequest), IpcError>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match self.line_streams.poll_next_unpin(cx) {
                Poll::Ready(Some((client, Some(Ok(l))))) => {
                    let request = serde_json::from_str(l.as_str())
                        .map(|request| (Some(client), request))
                        .map_err(|e| e.into());
                    return Poll::Ready(Some(request));
                }
                Poll::Ready(Some((client, Some(Err(e))))) => {
                    self.tx_streams.remove(&client);
                    log::debug!("frontend ipc read error: {e}");
                    continue;
                }
                Poll::Ready(Some((client, None))) => {
                    self.tx_streams.remove(&client);
                    continue;
                }
                Poll::Ready(None) | Poll::Pending => break,
            }
        }
        let mut sync = false;
        while let Poll::Ready(Ok((stream, _))) = self.listener.poll_accept(cx) {
            let (rx, tx) = tokio::io::split(stream);
            let buf_reader = BufReader::new(rx);
            let lines = buf_reader.lines();
            let client = self.next_client;
            self.next_client += 1;
            let lines = LinesStream::new(lines)
                .map(Some)
                .chain(futures::stream::once(async { None }))
                .map(move |line| (client, line));
            self.line_streams.push(Box::pin(lines));
            self.tx_streams.insert(client, tx);
            sync = true;
        }
        if sync {
            Poll::Ready(Some(Ok((None, FrontendRequest::Sync))))
        } else {
            Poll::Pending
        }
    }
}
