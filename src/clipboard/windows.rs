use clipboard_win::{Clipboard, formats::Unicode, get, monitor::Monitor, raw, set};
use std::{
    sync::atomic::{AtomicU8, Ordering},
    thread,
    time::Duration,
};
use tokio::sync::watch;
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

use super::{Control, wire::MAX_TEXT};

pub(super) fn run(
    mut commands: watch::Receiver<Control>,
    events: watch::Sender<Option<String>>,
    available: &AtomicU8,
) {
    let Ok(mut monitor) = Monitor::new() else {
        return;
    };
    available.store(1, Ordering::Relaxed);
    let sequence = || unsafe { GetClipboardSequenceNumber() };
    let mut seen = sequence();
    let mut enabled = false;
    loop {
        match commands.has_changed() {
            Err(_) => return,
            Ok(true) => {
                let (active, pending) = commands.borrow_and_update().clone();
                if active != enabled {
                    enabled = active;
                    seen = sequence();
                    events.send_replace(None);
                }
                if let (true, Some(text)) = (enabled, pending) {
                    if let Ok(_clipboard) = Clipboard::new_attempts(4) {
                        if set(Unicode, text.as_str()).is_ok() {
                            seen = sequence();
                        }
                    }
                }
            }
            Ok(false) => {}
        }
        let Ok(changed) = monitor.try_recv() else {
            return;
        };
        if enabled && (changed || sequence() != seen) {
            if let Ok(_clipboard) = Clipboard::new() {
                let current = sequence();
                if current != seen {
                    seen = current;
                    let text = raw::size(13)
                        .filter(|size| size.get() <= (MAX_TEXT + 1) * 2)
                        .and_then(|_| get::<String, _>(Unicode).ok())
                        .filter(|value| !value.is_empty() && value.len() <= MAX_TEXT);
                    events.send_replace(text);
                }
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
}
