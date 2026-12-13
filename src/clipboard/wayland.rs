use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use tokio::sync::watch;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};

use super::{Control, wire::MAX_TEXT};
const TEXT: &str = "text/plain;charset=utf-8";
const OWNED: &str = "application/x-hopscot-clipboard";
const TIMEOUT_MS: i32 = 250;

#[derive(Default)]
struct Offer {
    mime: Option<String>,
    owned: bool,
}

struct State {
    enabled: bool,
    initialized: bool,
    offers: std::collections::HashMap<ExtDataControlOfferV1, Offer>,
    events: watch::Sender<Option<String>>,
}

pub(super) fn run(
    mut commands: watch::Receiver<Control>,
    events: watch::Sender<Option<String>>,
    available: &AtomicU8,
) {
    let Ok(conn) = Connection::connect_to_env() else {
        return;
    };
    let Ok((globals, mut queue)) = registry_queue_init::<State>(&conn) else {
        return;
    };
    let handle = queue.handle();
    let Ok(manager) = globals.bind::<ExtDataControlManagerV1, _, _>(&handle, 1..=1, ()) else {
        return;
    };
    let Ok(seat) = globals.bind::<WlSeat, _, _>(&handle, 1..=1, ()) else {
        return;
    };
    let device = manager.get_data_device(&seat, &handle, ());
    let mut state = State {
        enabled: false,
        initialized: false,
        offers: Default::default(),
        events,
    };
    if queue.roundtrip(&mut state).is_err() {
        return;
    }
    state.initialized = true;
    available.store(1, Ordering::Relaxed);
    loop {
        match commands.has_changed() {
            Err(_) => return,
            Ok(true) => {
                let (enabled, pending) = commands.borrow_and_update().clone();
                if state.enabled != enabled {
                    // Drain selection events queued before this session was active.
                    if enabled && queue.roundtrip(&mut state).is_err() {
                        return;
                    }
                    if !matches!(commands.has_changed(), Ok(false)) {
                        continue;
                    }
                    state.enabled = enabled;
                    state.events.send_replace(None);
                }
                if let (true, Some(text)) = (enabled, pending) {
                    let source = manager.create_data_source(&handle, Arc::new(text));
                    source.offer(TEXT.into());
                    source.offer("text/plain".into());
                    source.offer(OWNED.into());
                    device.set_selection(Some(&source));
                }
            }
            Ok(false) => {}
        }

        if queue.dispatch_pending(&mut state).is_err() || queue.flush().is_err() {
            return;
        }
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        if ready(read.connection_fd().as_raw_fd(), libc::POLLIN, 75) && read.read().is_err() {
            return;
        }
    }
}

fn ready(fd: i32, flags: i16, timeout: i32) -> bool {
    let mut poll_fd = libc::pollfd {
        fd,
        events: flags,
        revents: 0,
    };
    (unsafe { libc::poll(&mut poll_fd, 1, timeout) }) > 0
}

fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fd = [-1; 2];
    if unsafe { libc::pipe2(fd.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (reader, writer) = unsafe { (OwnedFd::from_raw_fd(fd[0]), OwnedFd::from_raw_fd(fd[1])) };
    let flags = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_GETFL) };
    if flags == -1
        || unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1
    {
        return None;
    }
    Some((reader, writer))
}

fn read_text(mut input: File) -> Option<String> {
    let mut data = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(TIMEOUT_MS as u64);
    let mut buffer = [0; 8192];
    while std::time::Instant::now() < deadline {
        if !ready(input.as_raw_fd(), libc::POLLIN, 25) {
            continue;
        }
        match input.read(&mut buffer) {
            Ok(0) => return String::from_utf8(data).ok().filter(|text| !text.is_empty()),
            Ok(n) if data.len() + n <= MAX_TEXT => data.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            _ => return None,
        }
    }
    None
}

fn write_text(fd: OwnedFd, mut data: &[u8]) {
    let mut output = File::from(fd);
    let flags = unsafe { libc::fcntl(output.as_raw_fd(), libc::F_GETFL) };
    if flags == -1
        || unsafe { libc::fcntl(output.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1
    {
        return;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(TIMEOUT_MS as u64);
    while !data.is_empty() && std::time::Instant::now() < deadline {
        if !ready(output.as_raw_fd(), libc::POLLOUT, 25) {
            continue;
        }
        match output.write(data) {
            Ok(n) if n > 0 => data = &data[n..],
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            _ => return,
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    wayland_client::event_created_child!(State, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ())
    ]);

    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => {
                state.offers.insert(id, Offer::default());
            }
            device::Event::Selection { id } => {
                let Some(id) = id else {
                    state.events.send_replace(None);
                    return;
                };
                let info = state.offers.remove(&id);
                if let Some(mime) = info
                    .filter(|o| !o.owned && state.initialized && state.enabled)
                    .and_then(|o| o.mime)
                {
                    let text = pipe().and_then(|(reader, writer)| {
                        id.receive(mime, writer.as_fd());
                        drop(writer);
                        conn.flush().ok()?;
                        read_text(File::from(reader))
                    });
                    state.events.send_replace(text);
                } else {
                    state.events.send_replace(None);
                }
                id.destroy();
            }
            device::Event::PrimarySelection { id: Some(id) } => {
                state.offers.remove(&id);
                id.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            let Some(offer) = state.offers.get_mut(proxy) else {
                return;
            };
            match mime_type.as_str() {
                OWNED => offer.owned = true,
                TEXT => offer.mime = Some(mime_type),
                "text/plain" | "UTF8_STRING" if offer.mime.is_none() => {
                    offer.mime = Some(mime_type)
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Arc<String>> for State {
    fn event(
        _: &mut Self,
        proxy: &ExtDataControlSourceV1,
        event: source::Event,
        text: &Arc<String>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } if mime_type != OWNED => {
                write_text(fd, text.as_bytes());
            }
            source::Event::Cancelled => proxy.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore ExtDataControlManagerV1);
