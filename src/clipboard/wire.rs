use std::time::{Duration, Instant};

pub(super) const MAX_TEXT: usize = 64 * 1024;
pub(super) const FRAME_SIZE: usize = 1024;
const HEADER: usize = 15;
const CHUNK: usize = FRAME_SIZE - HEADER;
const PREFIX: [u8; 2] = [0xd2, 1];
pub(super) const HELLO: [u8; 3] = [PREFIX[0], PREFIX[1], 0];
pub(super) const READY: [u8; 3] = [PREFIX[0], PREFIX[1], 1];
const RETRY: Duration = Duration::from_millis(180);
const TTL: Duration = Duration::from_secs(4);

pub(super) enum Frame<'a> {
    Hello,
    Ready,
    Data {
        revision: u64,
        index: u16,
        length: usize,
        chunk: &'a [u8],
    },
    Ack {
        revision: u64,
        index: u16,
    },
}

impl<'a> Frame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > FRAME_SIZE || !bytes.starts_with(&PREFIX) {
            return None;
        }
        if bytes == HELLO {
            return Some(Self::Hello);
        }
        if bytes == READY {
            return Some(Self::Ready);
        }
        let revision = u64::from_be_bytes(bytes.get(3..11)?.try_into().ok()?);
        let index = u16::from_be_bytes(bytes.get(11..13)?.try_into().ok()?);
        if revision == 0 || revision >= u64::MAX / 2 || usize::from(index) * CHUNK >= MAX_TEXT {
            return None;
        }
        match bytes[2] {
            2 => {
                let length =
                    1 + usize::from(u16::from_be_bytes(bytes.get(13..15)?.try_into().ok()?));
                let chunk = &bytes[HEADER..];
                let start = usize::from(index) * CHUNK;
                if start >= length || chunk.len() != (length - start).min(CHUNK) {
                    return None;
                }
                Some(Self::Data {
                    revision,
                    index,
                    length,
                    chunk,
                })
            }
            3 if bytes.len() == 13 => Some(Self::Ack { revision, index }),
            _ => None,
        }
    }
}

fn header(kind: u8, revision: u64, index: u16) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(if kind == 2 { FRAME_SIZE } else { 13 });
    bytes.extend_from_slice(&[PREFIX[0], PREFIX[1], kind]);
    bytes.extend_from_slice(&revision.to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes
}

pub(super) fn ack(revision: u64, index: u16) -> Vec<u8> {
    header(3, revision, index)
}

struct Pending {
    bytes: String,
    revision: u64,
    index: u16,
    deadline: Instant,
    next_send: Instant,
}

struct Incoming {
    revision: u64,
    bytes: Vec<u8>,
    length: usize,
    deadline: Instant,
}

pub(super) struct Transfer {
    local_wins_ties: bool,
    watermark: (u64, bool),
    pending: Option<Pending>,
    incoming: Option<Incoming>,
    delivered: Option<(u64, u16)>,
}

impl Transfer {
    pub fn new(local_wins_ties: bool) -> Self {
        Self {
            local_wins_ties,
            watermark: (0, false),
            pending: None,
            incoming: None,
            delivered: None,
        }
    }

    pub fn copy(&mut self, text: String, now: Instant) {
        if text.is_empty() || text.len() > MAX_TEXT || text.contains('\0') {
            return;
        }
        let revision = self.watermark.0 + 1;
        if revision >= u64::MAX / 2 {
            return;
        }
        self.watermark = (revision, self.local_wins_ties);
        self.incoming = None;
        self.pending = Some(Pending {
            bytes: text,
            revision,
            index: 0,
            deadline: now + TTL,
            next_send: now,
        });
    }

    pub fn next_wakeup(&self) -> Option<Instant> {
        self.pending
            .as_ref()
            .map(|packet| packet.next_send.min(packet.deadline))
    }

    pub fn next_data(&mut self, now: Instant) -> Option<Vec<u8>> {
        let pending = self.pending.as_mut()?;
        if now >= pending.deadline {
            self.pending = None;
            return None;
        }
        if now < pending.next_send {
            return None;
        }
        pending.next_send = now + RETRY;
        let mut frame = header(2, pending.revision, pending.index);
        frame.extend_from_slice(&((pending.bytes.len() - 1) as u16).to_be_bytes());
        let start = usize::from(pending.index) * CHUNK;
        frame.extend_from_slice(
            &pending.bytes.as_bytes()[start..(start + CHUNK).min(pending.bytes.len())],
        );
        Some(frame)
    }

    pub fn acknowledged(&mut self, revision: u64, index: u16, now: Instant) {
        if let Some(pending) = self.pending.as_mut().filter(|state| {
            state.revision == revision && state.index == index && now < state.deadline
        }) {
            pending.index += 1;
            pending.next_send = now + Duration::from_millis(3);
            if usize::from(pending.index) * CHUNK >= pending.bytes.len() {
                self.pending = None;
            }
        }
    }

    pub fn receive(
        &mut self,
        revision: u64,
        index: u16,
        length: usize,
        chunk: &[u8],
        now: Instant,
    ) -> (bool, Option<String>) {
        if self.delivered == Some((revision, index)) {
            return (true, None);
        }
        let stamp = (revision, !self.local_wins_ties);
        if stamp < self.watermark {
            return (false, None);
        }
        if self
            .incoming
            .as_ref()
            .is_some_and(|state| now >= state.deadline)
        {
            self.incoming = None;
        }
        if stamp > self.watermark && index == 0 {
            self.watermark = stamp;
            self.pending = None;
            self.incoming = Some(Incoming {
                revision,
                bytes: Vec::with_capacity(length),
                length,
                deadline: now + TTL,
            });
        }
        let Some(state) = self
            .incoming
            .as_mut()
            .filter(|s| s.revision == revision && s.length == length)
        else {
            return (false, None);
        };
        let start = usize::from(index) * CHUNK;
        if start < state.bytes.len() {
            return (true, None);
        }
        if start != state.bytes.len() {
            return (false, None);
        }
        state.bytes.extend_from_slice(chunk);
        if state.bytes.len() != length {
            return (true, None);
        }
        let bytes = self.incoming.take().expect("completed incoming").bytes;
        let Ok(text) = String::from_utf8(bytes) else {
            return (false, None);
        };
        if text.contains('\0') {
            return (false, None);
        }
        self.delivered = Some((revision, index));
        (true, Some(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_round_trips_with_duplicate_chunks_and_one_delivery() {
        let text = "é".repeat(MAX_TEXT / 2);
        let now = Instant::now();
        let mut send = Transfer::new(false);
        let mut recv = Transfer::new(true);
        send.copy(text.clone(), now);
        let mut deliveries = Vec::new();
        let mut tick = now;
        while let Some(bytes) = send.next_data(tick) {
            let Frame::Data {
                revision,
                index,
                length,
                chunk,
            } = Frame::parse(&bytes).unwrap()
            else {
                panic!("expected data");
            };
            for _ in 0..2 {
                let (accepted, value) = recv.receive(revision, index, length, chunk, now);
                assert!(accepted);
                deliveries.extend(value);
            }
            assert!(matches!(
                Frame::parse(&ack(revision, index)),
                Some(Frame::Ack { .. })
            ));
            send.acknowledged(revision, index, tick);
            tick += Duration::from_millis(3);
        }
        assert_eq!(deliveries, [text]);
    }

    #[test]
    fn malformed_frames_and_oversize_text_are_rejected() {
        let now = Instant::now();
        let mut transfer = Transfer::new(false);
        transfer.copy("x".repeat(MAX_TEXT + 1), now);
        assert!(transfer.next_data(now).is_none());
        transfer.copy("a\0b".into(), now);
        assert!(transfer.next_data(now).is_none());
        let mut data = header(2, 1, u16::MAX);
        data.extend_from_slice(&[0, 0, b'x']);
        assert!(Frame::parse(&data).is_none());
        assert!(Frame::parse(&[0xd2, 2, 0]).is_none());
    }

    #[test]
    fn simultaneous_copies_converge_and_pending_updates_expire() {
        let now = Instant::now();
        let mut low = Transfer::new(false);
        let mut high = Transfer::new(true);
        low.copy("low".into(), now);
        high.copy("high".into(), now);
        assert_eq!(high.receive(1, 0, 3, b"low", now), (false, None));
        assert_eq!(
            low.receive(1, 0, 4, b"high", now),
            (true, Some("high".into()))
        );
        assert!(low.next_data(now).is_none());
        let first = high.next_data(now).unwrap();
        assert_eq!(high.next_data(now + RETRY), Some(first));
        assert!(high.next_data(now + TTL).is_none());
    }
}
