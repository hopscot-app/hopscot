//! Versioned short-lived DTLS control channel (`[0xd3, 1, ...]`) on the input port.
//!
//! Used for immediate bidirectional arrangement mirroring and explicit Shared
//! crossing-effect approval/sync without waiting for pointer crossing.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::Duration,
};

use lan_mouse_ipc::Position;
use serde::{Deserialize, Serialize};
use tokio::{sync::oneshot, time::timeout};
use webrtc_dtls::crypto::Certificate;
use webrtc_util::Conn;

use crate::connect::LanMouseConnectionError;

const TAG: u8 = 0xd3;
const VERSION: u8 = 1;
pub(crate) const MAX_FRAME: usize = 1200;
const CONTROL_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum ControlRequest {
    WorkspaceRecord(crate::workspace::Member),
    GetDeviceInfo,
    SetLayout {
        edge: Position,
        offset: f32,
        screen_size: Option<(u32, u32)>,
    },
    PushCrossingPreset {
        preset_toml: String,
    },
    FetchCrossingPreset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ControlResponse {
    WorkspaceAck {
        ok: bool,
        error: Option<String>,
    },
    DeviceInfo(lan_mouse_ipc::DeviceInfo),
    LayoutResult {
        ok: bool,
        displaced: Option<String>,
        error: Option<String>,
    },
    CrossingPushResult {
        ok: bool,
        error: Option<String>,
    },
    CrossingFetchResult {
        ok: bool,
        preset_toml: Option<String>,
        error: Option<String>,
    },
    UnsupportedVersion,
}

pub(crate) struct InboundControl {
    pub fingerprint: String,
    pub request: ControlRequest,
    pub reply: oneshot::Sender<ControlResponse>,
}

#[derive(Debug)]
pub(crate) enum SendOutcome {
    Response(ControlResponse),
    PeerOffline,
    AuthenticationFailed,
    PeerUnsupported,
    TimedOut,
}

pub(crate) fn is_control_frame(frame: &[u8]) -> bool {
    frame.first().copied() == Some(TAG)
}

pub(crate) fn encode_request(req: &ControlRequest) -> Option<Vec<u8>> {
    encode_payload(req)
}

pub(crate) fn encode_response(resp: &ControlResponse) -> Option<Vec<u8>> {
    encode_payload(resp)
}

fn encode_payload<T: Serialize>(value: &T) -> Option<Vec<u8>> {
    let body = serde_json::to_vec(value).ok()?;
    let mut frame = Vec::with_capacity(2 + body.len());
    frame.push(TAG);
    frame.push(VERSION);
    frame.extend_from_slice(&body);
    (frame.len() <= MAX_FRAME).then_some(frame)
}

pub(crate) fn decode_request(frame: &[u8]) -> Result<ControlRequest, ControlResponse> {
    if frame.len() < 2 || frame[0] != TAG {
        return Err(ControlResponse::UnsupportedVersion);
    }
    if frame[1] != VERSION {
        return Err(ControlResponse::UnsupportedVersion);
    }
    serde_json::from_slice(&frame[2..]).map_err(|_| ControlResponse::UnsupportedVersion)
}

pub(crate) fn decode_response(frame: &[u8]) -> Option<ControlResponse> {
    if frame.len() < 2 || frame[0] != TAG || frame[1] != VERSION {
        return None;
    }
    serde_json::from_slice(&frame[2..]).ok()
}

pub(crate) async fn send_request(
    addrs: &[SocketAddr],
    fingerprint: &str,
    peer_name: &str,
    cert: &Certificate,
    req: &ControlRequest,
) -> SendOutcome {
    let Some(frame) = encode_request(req) else {
        return SendOutcome::Response(ControlResponse::LayoutResult {
            ok: false,
            displaced: None,
            error: Some("Control payload exceeds frame size limit.".into()),
        });
    };
    let pin_set = Arc::new(RwLock::new(HashMap::from([(
        fingerprint.to_owned(),
        peer_name.to_owned(),
    )])));
    let mut last_failure = SendOutcome::PeerOffline;
    let mut tried = Vec::new();
    for &addr in addrs {
        if tried.contains(&addr) {
            continue;
        }
        tried.push(addr);
        let conn = match crate::connect::connect(addr, cert.clone(), pin_set.clone()).await {
            Ok((conn, _)) => conn,
            Err((_, LanMouseConnectionError::Unauthorized(_))) => {
                last_failure = SendOutcome::AuthenticationFailed;
                continue;
            }
            Err((addr, error)) => {
                log::debug!("could not connect to {addr} for peer control: {error}");
                continue;
            }
        };
        match timeout(CONTROL_TIMEOUT, conn.send(&frame)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                log::debug!("could not send peer control request to {addr}: {error}");
                let _ = conn.close().await;
                continue;
            }
            Err(_) => {
                let _ = conn.close().await;
                last_failure = SendOutcome::TimedOut;
                continue;
            }
        }
        let mut buf = [0u8; MAX_FRAME + 1];
        let outcome = match timeout(CONTROL_TIMEOUT, conn.recv(&mut buf)).await {
            Ok(Ok(len)) => match decode_response(&buf[..len]) {
                Some(ControlResponse::UnsupportedVersion) | None => SendOutcome::PeerUnsupported,
                Some(resp) => SendOutcome::Response(resp),
            },
            // An older peer that does not recognize 0xd3 sends no control response before timing out.
            Ok(Err(_)) => SendOutcome::PeerUnsupported,
            Err(_) => SendOutcome::TimedOut,
        };
        let _ = conn.close().await;
        match outcome {
            SendOutcome::Response(_) => return outcome,
            other => last_failure = other,
        }
    }
    last_failure
}

pub(crate) async fn handle_inbound(
    conn: &dyn Conn,
    fingerprint: &str,
    frame: &[u8],
    tx: &tokio::sync::mpsc::UnboundedSender<InboundControl>,
) {
    let response = match decode_request(frame) {
        Ok(request) => {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .send(InboundControl {
                    fingerprint: fingerprint.to_owned(),
                    request,
                    reply: reply_tx,
                })
                .is_err()
            {
                return;
            }
            match timeout(CONTROL_TIMEOUT, reply_rx).await {
                Ok(Ok(resp)) => resp,
                _ => return,
            }
        }
        Err(resp) => resp,
    };
    if let Some(bytes) = encode_response(&response) {
        let _ = timeout(CONTROL_TIMEOUT, conn.send(&bytes)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_frames_roundtrip_and_reject_unknown_version() {
        let req = ControlRequest::SetLayout {
            edge: Position::Left,
            offset: -0.25,
            screen_size: Some((2560, 1440)),
        };
        let bytes = encode_request(&req).expect("encoded");
        assert!(is_control_frame(&bytes));
        assert!(bytes.len() <= MAX_FRAME);
        assert_eq!(decode_request(&bytes), Ok(req));

        let mut bad_ver = bytes.clone();
        bad_ver[1] = 99;
        assert_eq!(
            decode_request(&bad_ver),
            Err(ControlResponse::UnsupportedVersion)
        );

        let resp = ControlResponse::LayoutResult {
            ok: true,
            displaced: Some("192.168.0.105".into()),
            error: None,
        };
        let resp_bytes = encode_response(&resp).expect("encoded response");
        assert_eq!(decode_response(&resp_bytes), Some(resp));
    }
}
