//! DNS-SD provides address hints only. The paired certificate is checked by
//! every transport before any input, clipboard data or files are sent.
use mdns_sd::{IfKind, Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

const SERVICE: &str = "_hopscot._udp.local.";
const PAIRING_SERVICE: &str = "_hopscot-pair._udp.local.";

pub(crate) struct Discovery {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    pairing_events: Receiver<ServiceEvent>,
    pairing_name: Option<String>,
    pairing_hosts: HashMap<String, (u16, Vec<Ipv4Addr>)>,
    fingerprint: String,
    port: Option<u16>,
    peers: HashMap<String, (String, u16, Vec<Ipv4Addr>)>,
}

impl Discovery {
    pub(crate) fn new(fingerprint: String) -> Result<Self, mdns_sd::Error> {
        let daemon = ServiceDaemon::new()?;
        daemon.disable_interface(vec![IfKind::IPv6, IfKind::LoopbackV4])?;
        let events = daemon.browse(SERVICE)?;
        let pairing_events = daemon.browse(PAIRING_SERVICE)?;
        Ok(Self {
            daemon,
            events,
            pairing_events,
            pairing_name: None,
            pairing_hosts: HashMap::new(),
            fingerprint,
            port: None,
            peers: HashMap::new(),
        })
    }

    pub(crate) fn refresh(&mut self, port: u16) {
        if self.port != Some(port) && port != 0 {
            let instance = self.fingerprint.replace(':', "");
            // DNS labels are limited to 63 bytes; the full identity is in TXT.
            let instance = &instance[..32];
            let host = format!("hopscot-{instance}.local.");
            let result = ServiceInfo::new(
                SERVICE,
                instance,
                &host,
                "",
                port,
                &[("fingerprint", self.fingerprint.as_str())][..],
            )
            .and_then(|info| self.daemon.register(info.enable_addr_auto()));
            match result {
                Ok(()) => self.port = Some(port),
                Err(error) => log::warn!("could not advertise Hopscot: {error}"),
            }
        }
        while let Ok(event) = self.pairing_events.try_recv() {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    if self.pairing_name.as_deref() != Some(info.get_fullname()) {
                        self.pairing_hosts.insert(
                            info.get_fullname().to_owned(),
                            (
                                info.get_port(),
                                info.get_addresses_v4().into_iter().collect(),
                            ),
                        );
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    self.pairing_hosts.remove(&name);
                }
                _ => {}
            }
        }
        while let Ok(event) = self.events.try_recv() {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    let Some(fingerprint) = info.get_property_val_str("fingerprint") else {
                        continue;
                    };
                    if fingerprint == self.fingerprint || !valid_fingerprint(fingerprint) {
                        continue;
                    }
                    self.peers.insert(
                        info.get_fullname().to_owned(),
                        (
                            fingerprint.to_owned(),
                            info.get_port(),
                            info.get_addresses_v4().into_iter().collect(),
                        ),
                    );
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    self.peers.remove(&name);
                }
                _ => {}
            }
        }
    }

    /// Advertise that a host is accepting a code only while its pairing socket is open.
    pub(crate) fn set_pairing(&mut self, port: Option<u16>) {
        if let Some(name) = self.pairing_name.take() {
            let _ = self.daemon.unregister(&name);
        }
        let Some(port) = port else { return };
        let fingerprint = self.fingerprint.replace(':', "");
        let instance = &fingerprint[..32];
        let host = format!("hopscot-{instance}.local.");
        match ServiceInfo::new(PAIRING_SERVICE, instance, &host, "", port, None)
            .map(ServiceInfo::enable_addr_auto)
        {
            Ok(info) => {
                let name = info.get_fullname().to_owned();
                match self.daemon.register(info) {
                    Ok(()) => self.pairing_name = Some(name),
                    Err(error) => log::warn!("could not advertise pairing offer: {error}"),
                }
            }
            Err(error) => log::warn!("invalid pairing advertisement: {error}"),
        }
    }

    pub(crate) fn pairing_addresses(&self) -> Vec<SocketAddr> {
        let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
        let mut addresses = Vec::new();
        for (port, ips) in self.pairing_hosts.values() {
            if *port == 0 {
                continue;
            }
            addresses.extend(
                ips.iter()
                    .copied()
                    .filter(|ip| usable_address(*ip, &interfaces))
                    .map(|ip| SocketAddr::new(IpAddr::V4(ip), *port)),
            );
        }
        addresses.sort_unstable_by_key(|addr| (!direct_link(*addr), *addr));
        addresses.dedup();
        addresses
    }

    pub(crate) fn addresses(&self, fingerprint: &str, port: u16) -> Vec<IpAddr> {
        let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
        let mut addresses: Vec<_> = self
            .peers
            .values()
            .filter(|(key, peer_port, _)| key == fingerprint && *peer_port == port)
            .flat_map(|(_, _, ips)| ips.iter().copied())
            .filter(|ip| usable_address(*ip, &interfaces))
            .map(IpAddr::V4)
            .collect();
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 95
        && value
            .split(':')
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn usable_address(ip: Ipv4Addr, interfaces: &[if_addrs::Interface]) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() {
        return false;
    }
    let ip_bits = u32::from(ip);
    !interfaces
        .iter()
        .any(|interface| interface.ip() == IpAddr::V4(ip))
        && interfaces.iter().any(|interface| match &interface.addr {
            if_addrs::IfAddr::V4(local)
                if !local.ip.is_loopback() && !local.ip.is_unspecified() =>
            {
                let mask = u32::from(local.netmask);
                mask != 0 && ip_bits & mask == u32::from(local.ip) & mask
            }
            _ => false,
        })
}

pub(crate) fn direct_link(addr: SocketAddr) -> bool {
    matches!(addr.ip(), IpAddr::V4(ip) if ip.is_link_local())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_local_addresses_take_priority() {
        assert!(direct_link("169.254.5.4:4242".parse().unwrap()));
        assert!(!direct_link("192.168.0.4:4242".parse().unwrap()));
        assert!(!direct_link("[::1]:4242".parse().unwrap()));
    }
}
