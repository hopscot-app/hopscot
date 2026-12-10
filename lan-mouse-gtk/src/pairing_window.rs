use std::{
    cell::Cell,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{
    Align, Box as GtkBox, Button, Entry, InputPurpose, Label, Orientation, Window, glib, prelude::*,
};
use lan_mouse_ipc::{DEFAULT_PAIRING_PORT, FrontendRequest, pairing_request_id};

pub(super) struct PairingWindow {
    pub window: Window,
    active: Rc<Cell<Option<u64>>>,
    status: Label,
    code: Label,
    actions: GtkBox,
    host: Button,
}

impl PairingWindow {
    pub fn new(parent: &super::window::Window) -> Self {
        let window = Window::builder()
            .title("Pair a device")
            .default_width(420)
            .transient_for(parent)
            .destroy_with_parent(true)
            .modal(true)
            .build();
        let body = GtkBox::new(Orientation::Vertical, 12);
        body.set_margin_top(20);
        body.set_margin_bottom(20);
        body.set_margin_start(20);
        body.set_margin_end(20);
        window.set_child(Some(&body));

        let host = Button::with_label("Show a pairing code");
        let header = Label::new(Some("Choose one device to show a code."));
        header.set_xalign(0.0);
        body.append(&header);
        body.append(&host);
        let divider = gtk::Separator::new(Orientation::Horizontal);
        body.append(&divider);

        let actions = GtkBox::new(Orientation::Vertical, 8);
        body.append(&actions);
        let ip = Entry::new();
        ip.set_placeholder_text(Some("192.168.1.10"));
        append_field(&actions, "Other device’s _IPv4 address", &ip);
        let port = Entry::new();
        port.set_input_purpose(InputPurpose::Digits);
        port.set_text(&DEFAULT_PAIRING_PORT.to_string());
        port.set_max_length(5);
        append_field(&actions, "Pairing _port", &port);
        let pin = Entry::new();
        pin.set_visibility(false);
        pin.set_input_purpose(InputPurpose::Pin);
        pin.set_max_length(6);
        append_field(&actions, "Six-digit _code", &pin);
        let join = Button::with_label("Pair with other device");
        join.add_css_class("suggested-action");
        actions.append(&join);
        let activate_join = join.downgrade();
        pin.connect_activate(move |_| {
            if let Some(join) = activate_join.upgrade() {
                join.emit_clicked();
            }
        });

        let code = Label::new(None);
        code.add_css_class("title-1");
        code.add_css_class("monospace");
        code.set_selectable(true);
        body.append(&code);
        let status = Label::new(None);
        status.set_wrap(true);
        status.set_xalign(0.0);
        body.append(&status);
        let active = Rc::new(Cell::new(None));

        {
            let (parent, active, actions, status, code) = (
                parent.downgrade(),
                active.clone(),
                actions.clone(),
                status.clone(),
                code.clone(),
            );
            host.connect_clicked(move |button| {
                if let Some(parent) = parent.upgrade() {
                    if active.get().is_some() {
                        return;
                    }
                    let id = pairing_request_id();
                    active.set(Some(id));
                    actions.set_sensitive(false);
                    button.set_sensitive(false);
                    code.set_text("");
                    status.set_text("Opening a one-minute pairing window…");
                    parent.request(FrontendRequest::HostPairing {
                        id,
                        port: DEFAULT_PAIRING_PORT,
                    });
                }
            });
        }
        {
            let (parent, active, actions, host, status, code) = (
                parent.downgrade(),
                active.clone(),
                actions.clone(),
                host.clone(),
                status.clone(),
                code.clone(),
            );
            join.connect_clicked(move |_| {
                let Some(parent) = parent.upgrade() else {
                    return;
                };
                if active.get().is_some() {
                    return;
                }
                let (Ok(ip), Ok(port)) =
                    (ip.text().parse::<Ipv4Addr>(), port.text().parse::<u16>())
                else {
                    status.set_text("Enter the other device’s IPv4 address and pairing port.");
                    return;
                };
                let entered = pin.text();
                if port == 0
                    || entered.len() != 6
                    || !entered.bytes().all(|digit| digit.is_ascii_digit())
                {
                    status.set_text("Enter a valid port and all six digits.");
                    return;
                }
                let id = pairing_request_id();
                active.set(Some(id));
                actions.set_sensitive(false);
                host.set_sensitive(false);
                code.set_text("");
                status.set_text("Confirming the code…");
                pin.set_text("");
                parent.request(FrontendRequest::JoinPairing {
                    id,
                    address: (ip, port).into(),
                    code: entered.into(),
                });
            });
        }
        {
            let (parent, active, code) = (parent.downgrade(), active.clone(), code.clone());
            window.connect_close_request(move |_| {
                code.set_text("");
                if let (Some(parent), Some(id)) = (parent.upgrade(), active.take()) {
                    parent.request(FrontendRequest::CancelPairing { id });
                }
                glib::Propagation::Proceed
            });
        }

        Self {
            window,
            active,
            status,
            code,
            actions,
            host,
        }
    }

    pub fn matches(&self, id: u64) -> bool {
        self.active.get() == Some(id)
    }

    pub fn show_code(&self, id: u64, code: &str, ips: Vec<IpAddr>, port: u16, seconds: u64) {
        self.code.set_text(code);
        let endpoint = if ips.is_empty() {
            format!("Use this device’s LAN IPv4 address and pairing port {port}.")
        } else {
            let addresses: Vec<_> = ips
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port).to_string())
                .collect();
            format!(
                "On the other device, connect to {}.",
                addresses.join(" or ")
            )
        };
        self.status
            .set_text(&format!("{endpoint}\nExpires in {seconds} seconds."));
        let active = self.active.clone();
        let label = self.status.downgrade();
        let code = self.code.downgrade();
        let deadline = Instant::now() + Duration::from_secs(seconds);
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let (Some(label), Some(code)) = (label.upgrade(), code.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if active.get() != Some(id) {
                return glib::ControlFlow::Break;
            }
            let left = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .div_ceil(1000);
            if left == 0 {
                code.set_text("");
                label.set_text("The code has expired.");
                return glib::ControlFlow::Break;
            }
            label.set_text(&format!("{endpoint}\nExpires in {left} seconds."));
            glib::ControlFlow::Continue
        });
    }

    pub fn finish(&self, result: &Result<SocketAddr, String>) {
        self.active.set(None);
        self.code.set_text("");
        self.actions.set_sensitive(true);
        self.host.set_sensitive(true);
        let status = match result {
            Ok(address) => {
                format!("Paired with {address}. Choose a screen edge, then enable the peer.")
            }
            Err(error) => format!("{error}. Try again with a fresh code."),
        };
        self.status.set_text(&status);
    }
}

fn append_field(parent: &GtkBox, text: &str, entry: &Entry) {
    let label = Label::with_mnemonic(text);
    label.set_halign(Align::Start);
    label.set_mnemonic_widget(Some(entry));
    parent.append(&label);
    parent.append(entry);
}
