use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use futures::StreamExt;
use input_capture::{
    CaptureError, CaptureEvent, CaptureHandle, InputCapture, InputCaptureError, Position,
};
use input_event::{Event, KeyboardEvent, scancode};
use lan_mouse_proto::ProtoEvent;
use local_channel::mpsc::{Receiver, Sender, channel};
use tokio::task::{JoinHandle, spawn_local};
use tokio_util::sync::CancellationToken;

use crate::connect::{ConnectionEvent, LanMouseConnection};

pub(crate) struct Capture {
    cancellation_token: CancellationToken,
    request_tx: Sender<CaptureRequest>,
    task: JoinHandle<()>,
    event_rx: Receiver<ICaptureEvent>,
}

pub(crate) enum ICaptureEvent {
    /// a client was entered
    CaptureBegin(CaptureHandle, Option<u16>),
    /// capture disabled
    CaptureDisabled,
    CaptureFailed(String),
    /// capture disabled
    CaptureEnabled,
    /// A (new) client was entered.
    /// In contrast to [`ICaptureEvent::CaptureBegin`] this
    /// event is only triggered when the capture was
    /// explicitly released in the meantime by
    /// either the remote client leaving its device region,
    /// a new device entering the screen or the release bind.
    ClientEntered(u64, Option<u16>),
    ClientCrossed(Position, Option<u16>),
    ClientReturned(Position, u16),
    /// The previously active client was left, i.e. capture
    /// was released for the given handle. Mirrors
    /// [`ICaptureEvent::ClientEntered`] for the leave side
    /// and fires on every release path (release-bind chord,
    /// remote `Leave`, explicit `Release` request, send
    /// failure, or destroy of the active capture).
    ClientLeft(u64, Option<u16>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureType {
    /// a normal input capture
    Default,
    /// A capture only interested in [`CaptureEvent::Begin`] events.
    /// The capture is released immediately, if there is no
    /// Default capture at the same position.
    EnterOnly,
}

#[derive(Clone, Debug)]
enum CaptureRequest {
    /// capture must release the mouse
    Release,
    /// add a capture client
    Create(CaptureHandle, Position, CaptureType),
    /// destory a capture client
    Destroy(CaptureHandle),
    /// reenable input capture
    Reenable,
    /// set release bind
    SetReleaseBind(Vec<scancode::Linux>),
    /// an incoming peer started controlling this device from `Position`
    IncomingEntered(Position),
    /// an incoming peer stopped controlling this device from `Position`
    IncomingLeft(Position),
}

impl Capture {
    pub(crate) fn new(
        backend: Option<input_capture::Backend>,
        conn: LanMouseConnection,
        release_bind: Vec<scancode::Linux>,
    ) -> Self {
        let (request_tx, request_rx) = channel();
        let (event_tx, event_rx) = channel();
        let cancellation_token = CancellationToken::new();
        let capture_task = CaptureTask {
            active_client: None,
            ack_deadline: None,
            entry_fraction: None,
            landing_fraction: None,
            backend,
            cancellation_token: cancellation_token.clone(),
            captures: Default::default(),
            conn,
            edge_guard: EdgeGuard::default(),
            event_tx,
            request_rx,
            release_bind: Rc::new(RefCell::new(release_bind)),
            state: Default::default(),
        };
        let task = spawn_local(capture_task.run());
        Self {
            cancellation_token,
            request_tx,
            task,
            event_rx,
        }
    }

    pub(crate) fn reenable(&self) {
        self.request_tx
            .send(CaptureRequest::Reenable)
            .expect("channel closed");
    }

    pub(crate) async fn terminate(&mut self) {
        self.cancellation_token.cancel();
        log::debug!("terminating capture");
        if let Err(e) = (&mut self.task).await {
            log::warn!("{e}");
        }
    }

    pub(crate) fn create(
        &self,
        handle: CaptureHandle,
        pos: lan_mouse_ipc::Position,
        capture_type: CaptureType,
    ) {
        let pos = to_capture_pos(pos);
        self.request_tx
            .send(CaptureRequest::Create(handle, pos, capture_type))
            .expect("channel closed");
    }

    pub(crate) fn destroy(&self, handle: CaptureHandle) {
        self.request_tx
            .send(CaptureRequest::Destroy(handle))
            .expect("channel closed");
    }

    pub(crate) fn release(&self) {
        self.request_tx
            .send(CaptureRequest::Release)
            .expect("channel closed");
    }

    pub(crate) async fn event(&mut self) -> ICaptureEvent {
        self.event_rx.recv().await.expect("channel closed")
    }

    pub(crate) fn set_release_bind(&mut self, bind: Vec<scancode::Linux>) {
        let _ = self.request_tx.send(CaptureRequest::SetReleaseBind(bind));
    }

    pub(crate) fn incoming_entered(&self, pos: lan_mouse_ipc::Position) {
        let _ = self
            .request_tx
            .send(CaptureRequest::IncomingEntered(to_capture_pos(pos)));
    }

    pub(crate) fn incoming_left(&self, pos: lan_mouse_ipc::Position) {
        let _ = self
            .request_tx
            .send(CaptureRequest::IncomingLeft(to_capture_pos(pos)));
    }
}

/// debounce a statement `$st`, i.e. the statement is executed only if the
/// time since the previous execution is at least `$dur`.
/// `$prev` is used to keep track of this timestamp
macro_rules! debounce {
    ($prev:ident, $dur:expr, $st:stmt) => {
        let exec = match $prev.get() {
            None => true,
            Some(instant) if instant.elapsed() > $dur => true,
            _ => false,
        };
        if exec {
            $prev.replace(Some(Instant::now()));
            $st
        }
    };
}

const ARRIVAL_GRACE: Duration = Duration::from_millis(250);
const RETURN_COOLDOWN: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BeginDecision {
    /// Suppress accidental bounce immediately after an incoming peer enters.
    SuppressIncomingBounce,
    /// Return control to the incoming peer at this edge and hold off outgoing capture.
    ReturnToIncoming,
    /// Suppress immediate re-entry right after returning from a peer.
    SuppressCooldown,
    /// Normal capture begin (either EnterOnly without tracked state, or outgoing Default).
    AllowNormal,
}

#[derive(Default)]
struct EdgeGuard {
    incoming_entered_at: HashMap<Position, Instant>,
    return_cooldown_at: HashMap<Position, Instant>,
}

impl EdgeGuard {
    fn on_incoming_entered(&mut self, pos: Position, now: Instant) {
        self.incoming_entered_at.insert(pos, now);
    }

    fn on_incoming_left(&mut self, pos: Position) {
        self.incoming_entered_at.remove(&pos);
    }

    fn on_peer_returned(&mut self, pos: Position, now: Instant) {
        self.return_cooldown_at.insert(pos, now);
    }

    fn on_begin(&mut self, pos: Position, now: Instant) -> BeginDecision {
        if let Some(&entered_at) = self.incoming_entered_at.get(&pos) {
            if now.saturating_duration_since(entered_at) < ARRIVAL_GRACE {
                return BeginDecision::SuppressIncomingBounce;
            }
            self.incoming_entered_at.remove(&pos);
            self.return_cooldown_at.insert(pos, now);
            return BeginDecision::ReturnToIncoming;
        }
        if let Some(&left_at) = self.return_cooldown_at.get(&pos) {
            if now.saturating_duration_since(left_at) < RETURN_COOLDOWN {
                return BeginDecision::SuppressCooldown;
            }
            self.return_cooldown_at.remove(&pos);
        }
        BeginDecision::AllowNormal
    }
}

struct CaptureTask {
    active_client: Option<CaptureHandle>,
    ack_deadline: Option<tokio::time::Instant>,
    entry_fraction: Option<u16>,
    landing_fraction: Option<u16>,
    backend: Option<input_capture::Backend>,
    cancellation_token: CancellationToken,
    captures: Vec<(CaptureHandle, Position, CaptureType)>,
    conn: LanMouseConnection,
    edge_guard: EdgeGuard,
    event_tx: Sender<ICaptureEvent>,
    release_bind: Rc<RefCell<Vec<scancode::Linux>>>,
    request_rx: Receiver<CaptureRequest>,
    state: State,
}

impl CaptureTask {
    fn add_capture(&mut self, handle: CaptureHandle, pos: Position, capture_type: CaptureType) {
        self.captures.push((handle, pos, capture_type));
    }

    fn remove_capture(&mut self, handle: CaptureHandle) {
        self.captures.retain(|&(h, ..)| handle != h);
    }

    fn is_default_capture_at(&self, pos: Position) -> bool {
        self.captures
            .iter()
            .any(|&(_, p, t)| p == pos && t == CaptureType::Default)
    }

    fn get_pos(&self, handle: CaptureHandle) -> Position {
        self.captures
            .iter()
            .find(|(h, ..)| *h == handle)
            .expect("no such capture")
            .1
    }

    fn get_type(&self, handle: CaptureHandle) -> CaptureType {
        self.captures
            .iter()
            .find(|(h, ..)| *h == handle)
            .expect("no such capture")
            .2
    }

    fn enter_only_at(&self, pos: Position) -> Option<CaptureHandle> {
        self.captures
            .iter()
            .find(|&&(_, p, t)| p == pos && t == CaptureType::EnterOnly)
            .map(|&(h, ..)| h)
    }

    async fn run(mut self) {
        loop {
            if let Err(e) = self.do_capture().await {
                log::warn!("input capture exited: {e}");
                let _ = self
                    .event_tx
                    .send(ICaptureEvent::CaptureFailed(e.to_string()));
            }
            if let Some(handle) = self.active_client.take() {
                self.conn.close_connection(handle).await;
                let _ = self.event_tx.send(ICaptureEvent::ClientLeft(
                    handle,
                    self.entry_fraction.take(),
                ));
            }
            self.ack_deadline = None;
            self.landing_fraction = None;
            self.state = State::WaitingForAck;
            loop {
                tokio::select! {
                    r = self.request_rx.recv() => match r.expect("channel closed") {
                        CaptureRequest::Reenable => break,
                        CaptureRequest::Create(h, p, t) => self.add_capture(h, p, t),
                        CaptureRequest::Destroy(h) => self.remove_capture(h),
                        CaptureRequest::Release => { /* nothing to do */ }
                        CaptureRequest::SetReleaseBind(bind) => {
                            self.release_bind.borrow_mut().clone_from(&bind);
                        }
                        CaptureRequest::IncomingEntered(pos) => {
                            self.edge_guard.on_incoming_entered(pos, Instant::now());
                        }
                        CaptureRequest::IncomingLeft(pos) => {
                            self.edge_guard.on_incoming_left(pos);
                        }
                    },
                    _ = self.cancellation_token.cancelled() => return,
                }
            }
        }
    }

    async fn do_capture(&mut self) -> Result<(), InputCaptureError> {
        /* allow cancelling capture request */
        let mut capture = tokio::select! {
            r = InputCapture::new(self.backend) => r?,
            _ = self.cancellation_token.cancelled() => return Ok(()),
        };

        let _capture_guard = DropGuard::new(
            self.event_tx.clone(),
            ICaptureEvent::CaptureEnabled,
            ICaptureEvent::CaptureDisabled,
        );

        /* create barriers for active clients */
        let r = self.create_captures(&mut capture).await;
        if let Err(e) = r {
            capture.terminate().await?;
            return Err(e.into());
        }

        let result = self.do_capture_session(&mut capture).await;
        // Shutdown and backend errors must use the same release path as a lost peer.
        let release = if self.active_client.is_some() {
            self.release_capture(&mut capture).await
        } else {
            Ok(())
        };
        let terminate = capture.terminate().await;
        result?;
        release?;
        terminate?;
        Ok(())
    }

    async fn create_captures(&mut self, capture: &mut InputCapture) -> Result<(), CaptureError> {
        let captures = self.captures.clone();
        for (handle, pos, _type) in captures {
            tokio::select! {
                r = capture.create(handle, pos) => r?,
                _ = self.cancellation_token.cancelled() => return Ok(()),
            }
        }
        Ok(())
    }

    async fn do_capture_session(
        &mut self,
        capture: &mut InputCapture,
    ) -> Result<(), InputCaptureError> {
        let mut reconnect = tokio::time::interval(Duration::from_secs(2));
        reconnect.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = reconnect.tick(), if self.active_client.is_none() => {
                    for &(handle, _, kind) in &self.captures {
                        if kind != CaptureType::EnterOnly { self.conn.warm_connection(handle).await; }
                    }
                }
                _ = async {
                    if let Some(deadline) = self.ack_deadline { tokio::time::sleep_until(deadline).await; }
                    else { std::future::pending::<()>().await; }
                } => {
                    if let Some(handle) = self.active_client {
                        self.edge_guard.on_peer_returned(self.get_pos(handle), Instant::now());
                        log::warn!("releasing capture: peer did not acknowledge entry");
                        self.release_capture(capture).await?;
                    }
                },
                event = capture.next() => match event {
                    Some(event) => self.handle_capture_event(capture, event?).await?,
                    None => return Ok(()),
                },
                (handle, event) = self.conn.recv() => {
                    if !self.conn.event_is_current(handle, &event).await {
                        continue;
                    }
                    if let Some(active) = self.active_client {
                        if handle != active {
                            // we only care about events coming from the client we are currently connected to
                            // only `Ack` and `Leave` are relevant
                            continue
                        }
                    }

                    match event {
                        // connection acknowlegded => set state to Sending
                        ConnectionEvent::Message(ProtoEvent::Ack(_), _) if self.active_client == Some(handle) => {
                            log::info!("client {handle} acknowledged the connection!");
                            if self.state != State::Sending {
                                self.ack_deadline = None;
                                self.state = State::Sending;
                                self.event_tx
                                    .send(ICaptureEvent::ClientCrossed(self.get_pos(handle), self.entry_fraction))
                                    .expect("channel closed");
                            }
                        }
                        ConnectionEvent::Closed if self.active_client == Some(handle) => {
                            let pos = self.get_pos(handle);
                            self.edge_guard.on_peer_returned(pos, Instant::now());
                            log::info!("releasing capture: peer connection closed");
                            self.release_capture(capture).await?;
                        }
                        ConnectionEvent::Message(ProtoEvent::Leave(serial), _) if self.active_client == Some(handle) => {
                            log::info!("releasing capture: left remote client device region");
                            if let Some(active_handle) = self.active_client {
                                let pos = self.get_pos(active_handle);
                                self.edge_guard.on_peer_returned(pos, Instant::now());
                            }
                            let fraction = ProtoEvent::return_position(serial)
                                .filter(|_| self.active_client == Some(handle))
                                .map(|value| offset_fraction(value, self.conn.get_offset(handle)));
                            self.release_capture_at(capture, fraction).await?;
                            if let Some(fraction) = fraction {
                                self.event_tx
                                    .send(ICaptureEvent::ClientReturned(self.get_pos(handle), fraction))
                                    .expect("channel closed");
                            }
                        },
                        _ => {}
                    }
                },
                e = self.request_rx.recv() => match e.expect("channel closed") {
                    CaptureRequest::Reenable => {
                        if let Err(e) = self.release_capture(capture).await {
                            log::warn!("capture release during recovery failed: {e}");
                        }
                        return Ok(());
                    },
                    CaptureRequest::Release => self.release_capture(capture).await?,
                    CaptureRequest::Create(h, p, t) => {
                        self.add_capture(h, p, t);
                        capture.create(h, p).await?;
                    }
                    CaptureRequest::Destroy(h) => {
                        // If the capture we're tearing down is the
                        // currently-active one, treat this as a
                        // release for hook purposes. The release_capture
                        // path also clears active_client and flushes
                        // pressed-key state to the peer; without this,
                        // `cli deactivate` (or a hostname change
                        // re-creating the client) would skip leave_hook.
                        if self.active_client == Some(h) {
                            self.release_capture(capture).await?;
                        }
                        self.conn.close_connection(h).await;
                        self.remove_capture(h);
                        capture.destroy(h).await?;
                    }
                    CaptureRequest::SetReleaseBind(bind) => {
                        self.release_bind.borrow_mut().clone_from(&bind);
                    }
                    CaptureRequest::IncomingEntered(pos) => {
                        self.edge_guard.on_incoming_entered(pos, Instant::now());
                    }
                    CaptureRequest::IncomingLeft(pos) => {
                        self.edge_guard.on_incoming_left(pos);
                    }
                },
                _ = self.cancellation_token.cancelled() => break,
            }
        }
        Ok(())
    }

    async fn handle_capture_event(
        &mut self,
        capture: &mut InputCapture,
        event: (CaptureHandle, CaptureEvent),
    ) -> Result<(), CaptureError> {
        let (handle, event) = event;
        log::trace!("({handle}): {event:?}");

        if capture.keys_pressed(&self.release_bind.borrow())
            || capture.keys_pressed(&crate::config::DEFAULT_RELEASE_KEYS)
        {
            log::info!("releasing capture: release-bind pressed");
            return self.release_capture(capture).await;
        }

        let fraction = match event {
            CaptureEvent::BeginAt(fraction) => Some(fraction),
            _ => None,
        };
        let is_begin = matches!(event, CaptureEvent::Begin | CaptureEvent::BeginAt(_));
        if is_begin {
            let pos = self.get_pos(handle);
            match self.edge_guard.on_begin(pos, Instant::now()) {
                BeginDecision::SuppressIncomingBounce => {
                    log::debug!("suppressing immediate return bounce @ {pos}");
                    capture.release().await?;
                    return Ok(());
                }
                BeginDecision::ReturnToIncoming => {
                    let return_handle = self.enter_only_at(pos).unwrap_or(handle);
                    self.event_tx
                        .send(ICaptureEvent::CaptureBegin(return_handle, fraction))
                        .expect("channel closed");
                    if self.active_client.is_some() {
                        self.release_capture(capture).await?;
                    } else {
                        capture.release().await?;
                    }
                    return Ok(());
                }
                BeginDecision::SuppressCooldown => {
                    capture.release().await?;
                    return Ok(());
                }
                BeginDecision::AllowNormal => {
                    self.event_tx
                        .send(ICaptureEvent::CaptureBegin(handle, fraction))
                        .expect("channel closed");
                }
            }
        }

        // enter only capture (for incoming connections)
        if self.get_type(handle) == CaptureType::EnterOnly {
            // if there is no active outgoing connection at the current capture,
            // we release the capture
            if !self.is_default_capture_at(self.get_pos(handle)) {
                log::info!("releasing capture: no active client at this position");
                capture.release().await?;
            }
            // we dont care about events from incoming handles except for releasing the capture
            return Ok(());
        }

        // activated a new client
        if is_begin && Some(handle) != self.active_client {
            self.state = State::WaitingForAck;
            self.ack_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(2));
            self.active_client.replace(handle);
            self.entry_fraction = fraction;
            self.landing_fraction = self
                .entry_fraction
                .filter(|_| self.conn.supports_enter_at(handle))
                .map(|fraction| offset_fraction(fraction, -self.conn.get_offset(handle)));
            self.event_tx
                .send(ICaptureEvent::ClientEntered(handle, self.entry_fraction))
                .expect("channel closed");
        }

        if Some(handle) != self.active_client {
            return Ok(());
        }

        let opposite_pos = to_proto_pos(self.get_pos(handle).opposite());

        let event = match (self.state, event) {
            (State::Sending, CaptureEvent::Input(event)) => ProtoEvent::Input(event),
            _ => self
                .landing_fraction
                .map_or(ProtoEvent::Enter(opposite_pos), |fraction| {
                    ProtoEvent::EnterAt {
                        pos: opposite_pos,
                        fraction,
                    }
                }),
        };

        if let Err(e) = self.conn.send(event, handle).await {
            const DUR: Duration = Duration::from_millis(500);
            debounce!(PREV_LOG, DUR, log::warn!("releasing capture: {e}"));
            if self.state == State::Sending {
                self.edge_guard
                    .on_peer_returned(self.get_pos(handle), Instant::now());
            }
            // Funnel through release_capture so the leave_hook
            // fires and active_client is cleared (without this the
            // active_client field would stay stale until the next
            // Begin from a different handle).
            self.release_capture(capture).await?;
        }
        Ok(())
    }

    async fn release_capture(&mut self, capture: &mut InputCapture) -> Result<(), CaptureError> {
        self.release_capture_at(capture, None).await
    }

    async fn release_capture_at(
        &mut self,
        capture: &mut InputCapture,
        fraction: Option<u16>,
    ) -> Result<(), CaptureError> {
        let pressed_keys = capture.take_pressed_keys();
        // Restoring the local cursor must not wait for a stalled peer.
        let local_release = capture.release_at(fraction).await;
        self.ack_deadline = None;
        self.landing_fraction = None;
        self.state = State::WaitingForAck;
        // If we have an active client, notify them we're leaving
        if let Some(handle) = self.active_client.take() {
            // Surface the leave to the service layer so it can fire
            // the per-client leave_hook. Sent before the network
            // teardown below so we never race against the peer
            // disappearing.
            self.event_tx
                .send(ICaptureEvent::ClientLeft(
                    handle,
                    self.entry_fraction.take(),
                ))
                .expect("channel closed");
            // Synthesize key-up events for every key still held in the
            // capture's pressed_keys set BEFORE sending Leave. Without
            // this, pressing the release-bind chord (typically all four
            // modifiers) leaves the peer with phantom held modifiers:
            // the down events were forwarded while capture was active,
            // but the matching up events arrive after the local tap
            // flips to passthrough and never reach the peer. The peer
            // then runs every subsequent keystroke through those held
            // mods until its watchdog times out or our Leave
            // arrives — and Leave can be lost over UDP/DTLS.
            let notify_peer = async {
                for key in pressed_keys {
                    let key_up = ProtoEvent::Input(Event::Keyboard(KeyboardEvent::Key {
                        time: 0,
                        key: key as u32,
                        state: 0,
                    }));
                    self.conn.send_connected(key_up, handle).await?;
                }
                // The peer tracks the modifier mask separately from key presses.
                let mods_zero = ProtoEvent::Input(Event::Keyboard(KeyboardEvent::Modifiers {
                    depressed: 0,
                    latched: 0,
                    locked: 0,
                    group: 0,
                }));
                self.conn.send_connected(mods_zero, handle).await?;
                self.conn.send_connected(ProtoEvent::Leave(0), handle).await
            };
            match tokio::time::timeout(Duration::from_millis(500), notify_peer).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    log::debug!("could not notify peer {handle} of capture release: {error}");
                }
                Err(_) => log::warn!("timed out notifying peer {handle} of capture release"),
            }
            // Stop heartbeats on the old session even if Leave was lost.
            // The receiver watchdog then releases any keys/buttons still held.
            self.conn.close_connection(handle).await;
            if local_release.is_ok() && !self.cancellation_token.is_cancelled() {
                self.conn.ensure_connection(handle).await;
            }
        }
        local_release
    }
}

fn offset_fraction(fraction: u16, offset: f32) -> u16 {
    let normalized = f32::from(fraction) / f32::from(u16::MAX);
    ((normalized + offset).clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
}

thread_local! {
    static PREV_LOG: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    WaitingForAck,
    Sending,
}

fn to_capture_pos(pos: lan_mouse_ipc::Position) -> input_capture::Position {
    match pos {
        lan_mouse_ipc::Position::Left => input_capture::Position::Left,
        lan_mouse_ipc::Position::Right => input_capture::Position::Right,
        lan_mouse_ipc::Position::Top => input_capture::Position::Top,
        lan_mouse_ipc::Position::Bottom => input_capture::Position::Bottom,
    }
}

fn to_proto_pos(pos: input_capture::Position) -> lan_mouse_proto::Position {
    match pos {
        input_capture::Position::Left => lan_mouse_proto::Position::Left,
        input_capture::Position::Right => lan_mouse_proto::Position::Right,
        input_capture::Position::Top => lan_mouse_proto::Position::Top,
        input_capture::Position::Bottom => lan_mouse_proto::Position::Bottom,
    }
}

struct DropGuard<T> {
    tx: Sender<T>,
    on_drop: Option<T>,
}

impl<T> DropGuard<T> {
    fn new(tx: Sender<T>, on_new: T, on_drop: T) -> Self {
        tx.send(on_new).expect("channel closed");
        let on_drop = Some(on_drop);
        Self { tx, on_drop }
    }
}

impl<T> Drop for DropGuard<T> {
    fn drop(&mut self) {
        self.tx
            .send(self.on_drop.take().expect("item"))
            .expect("channel closed");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn return_applies_the_inverse_of_the_outgoing_alignment() {
        let position = 30_000;
        let outgoing = super::offset_fraction(position, -0.1);
        assert!(super::offset_fraction(outgoing, 0.1).abs_diff(position) <= 1);
    }

    use super::*;

    #[test]
    fn edge_guard_suppresses_arrival_bounce_and_cooldown() {
        let mut guard = EdgeGuard::default();
        let t0 = Instant::now();
        guard.on_incoming_entered(Position::Left, t0);

        assert_eq!(
            guard.on_begin(Position::Left, t0 + Duration::from_millis(50)),
            BeginDecision::SuppressIncomingBounce
        );
        assert_eq!(
            guard.on_begin(Position::Left, t0 + Duration::from_millis(300)),
            BeginDecision::ReturnToIncoming
        );
        // Paired handle in the same crossing batch is suppressed cleanly.
        assert_eq!(
            guard.on_begin(Position::Left, t0 + Duration::from_millis(310)),
            BeginDecision::SuppressCooldown
        );
        // After cooldown expires, outgoing capture works normally.
        assert_eq!(
            guard.on_begin(Position::Left, t0 + Duration::from_millis(600)),
            BeginDecision::AllowNormal
        );
    }

    #[test]
    fn edge_guard_suppresses_immediate_reentry_after_peer_leave() {
        let mut guard = EdgeGuard::default();
        let t0 = Instant::now();
        guard.on_peer_returned(Position::Right, t0);
        assert_eq!(
            guard.on_begin(Position::Right, t0 + Duration::from_millis(100)),
            BeginDecision::SuppressCooldown
        );
        assert_eq!(
            guard.on_begin(Position::Right, t0 + Duration::from_millis(300)),
            BeginDecision::AllowNormal
        );
    }
}
