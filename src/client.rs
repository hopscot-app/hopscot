use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    rc::Rc,
};

use slab::Slab;

use lan_mouse_ipc::{ClientConfig, ClientHandle, ClientState, Position};

use crate::config::ConfigClient;

type DiscoveredPeers = HashMap<ClientHandle, (String, Vec<IpAddr>)>;

#[derive(Clone, Default)]
pub struct ClientManager {
    clients: Rc<RefCell<Slab<(ClientConfig, ClientState)>>>,
    discovered: Rc<RefCell<DiscoveredPeers>>,
}

impl ClientManager {
    /// get all clients
    pub fn clients(&self) -> Vec<(ClientConfig, ClientState)> {
        self.clients
            .borrow()
            .iter()
            .map(|(_, c)| c.clone())
            .collect::<Vec<_>>()
    }

    pub fn add_with_config(&self, config_client: ConfigClient) -> ClientHandle {
        let config = ClientConfig {
            hostname: config_client.hostname,
            device_info: config_client.device_info,
            paired_fingerprint: config_client.paired_fingerprint,
            fix_ips: config_client.ips.into_iter().collect(),
            port: config_client.port,
            pos: config_client.pos,
            offset: config_client.offset,
            cmd: config_client.enter_hook,
            leave_cmd: config_client.leave_hook,
        };
        let state = ClientState {
            active: config_client.active,
            ips: HashSet::from_iter(config.fix_ips.iter().cloned()),
            ..Default::default()
        };
        let handle = self.add_client();
        self.set_config(handle, config);
        self.set_state(handle, state);
        handle
    }

    /// add a new client to this manager
    pub fn add_client(&self) -> ClientHandle {
        self.clients.borrow_mut().insert(Default::default()) as ClientHandle
    }

    /// set the config of the given client
    pub fn set_config(&self, handle: ClientHandle, config: ClientConfig) {
        if let Some((c, _)) = self.clients.borrow_mut().get_mut(handle as usize) {
            *c = config;
        }
        self.update_ips(handle);
    }

    /// set the state of the given client
    pub fn set_state(&self, handle: ClientHandle, state: ClientState) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            *s = state;
        }
    }

    /// activate the given client
    /// returns, whether the client was activated
    pub fn activate_client(&self, handle: ClientHandle) -> bool {
        let mut clients = self.clients.borrow_mut();
        match clients.get_mut(handle as usize) {
            Some((_, s)) if !s.active => {
                s.active = true;
                true
            }
            _ => false,
        }
    }

    /// deactivate the given client
    /// returns, whether the client was deactivated
    pub fn deactivate_client(&self, handle: ClientHandle) -> bool {
        let mut clients = self.clients.borrow_mut();
        match clients.get_mut(handle as usize) {
            Some((_, s)) if s.active => {
                s.active = false;
                true
            }
            _ => false,
        }
    }

    /// find a client by its address
    pub fn get_client(&self, addr: SocketAddr) -> Option<ClientHandle> {
        // since there shouldn't be more than a handful of clients at any given
        // time this is likely faster than using a HashMap
        self.clients
            .borrow()
            .iter()
            .find_map(|(k, (_, s))| {
                if s.active && s.ips.contains(&addr.ip()) {
                    Some(k)
                } else {
                    None
                }
            })
            .map(|p| p as ClientHandle)
    }

    /// get the client at the given position
    pub fn client_at(&self, pos: Position) -> Option<ClientHandle> {
        self.clients
            .borrow()
            .iter()
            .find_map(|(k, (c, s))| {
                if s.active && c.pos == pos {
                    Some(k)
                } else {
                    None
                }
            })
            .map(|p| p as ClientHandle)
    }

    pub(crate) fn get_hostname(&self, handle: ClientHandle) -> Option<String> {
        self.clients
            .borrow_mut()
            .get_mut(handle as usize)
            .and_then(|(c, _)| c.hostname.clone())
    }

    /// get the position of the corresponding client
    pub(crate) fn get_pos(&self, handle: ClientHandle) -> Option<Position> {
        self.clients
            .borrow()
            .get(handle as usize)
            .map(|(c, _)| c.pos)
    }

    pub(crate) fn set_offset(&self, handle: ClientHandle, offset: f32) {
        if let Some((config, _)) = self.clients.borrow_mut().get_mut(handle as usize) {
            config.offset = offset.clamp(-1.0, 1.0);
        }
    }

    /// remove a client from the list
    pub fn remove_client(&self, client: ClientHandle) -> Option<(ClientConfig, ClientState)> {
        self.discovered.borrow_mut().remove(&client);
        // remove id from occupied ids
        self.clients.borrow_mut().try_remove(client as usize)
    }

    /// get the config & state of the given client
    pub fn get_state(&self, handle: ClientHandle) -> Option<(ClientConfig, ClientState)> {
        self.clients.borrow().get(handle as usize).cloned()
    }

    /// get the current config & state of all clients
    pub fn get_client_states(&self) -> Vec<(ClientHandle, ClientConfig, ClientState)> {
        self.clients
            .borrow()
            .iter()
            .map(|(k, v)| (k as ClientHandle, v.0.clone(), v.1.clone()))
            .collect()
    }

    /// update the fix ips of the client
    pub fn set_fix_ips(&self, handle: ClientHandle, fix_ips: Vec<IpAddr>) {
        if let Some((c, _)) = self.clients.borrow_mut().get_mut(handle as usize) {
            c.fix_ips = fix_ips
        }
        self.update_ips(handle);
    }

    /// update the dns-ips of the client
    pub fn set_dns_ips(&self, handle: ClientHandle, dns_ips: Vec<IpAddr>) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.dns_ips = dns_ips
        }
        self.update_ips(handle);
    }

    /// Address hints belong to one previously code-paired identity.
    pub(crate) fn set_discovered(
        &self,
        handle: ClientHandle,
        peer: Option<(String, Vec<IpAddr>)>,
    ) -> bool {
        let mut discovered = self.discovered.borrow_mut();
        if discovered.get(&handle) == peer.as_ref() {
            return false;
        }
        if let Some(peer) = peer {
            discovered.insert(handle, peer);
        } else {
            discovered.remove(&handle);
        }
        drop(discovered);
        self.update_ips(handle);
        true
    }

    pub(crate) fn paired_fingerprint(&self, handle: ClientHandle) -> Option<String> {
        self.clients
            .borrow()
            .get(handle as usize)
            .and_then(|(config, _)| config.paired_fingerprint.clone())
            .or_else(|| {
                self.discovered
                    .borrow()
                    .get(&handle)
                    .map(|(key, _)| key.clone())
            })
    }

    /// Resolve code-paired identities in both directions, rejecting ambiguous legacy routes.
    pub(crate) fn verified_pairings(
        &self,
        authorized: &HashSet<String>,
        saved: Option<&HashMap<String, String>>,
    ) -> HashMap<ClientHandle, String> {
        let clients = self.clients.borrow();
        let explicit: HashSet<&str> = clients
            .iter()
            .filter_map(|(_, (config, _))| config.paired_fingerprint.as_deref())
            .collect();
        let mut matches: HashMap<String, Vec<ClientHandle>> = HashMap::new();
        for (handle, (config, state)) in clients.iter() {
            let identity = if let Some(key) = &config.paired_fingerprint {
                authorized.contains(key).then_some(key)
            } else {
                let mut candidates = saved.into_iter().flatten().filter_map(|(address, key)| {
                    (authorized.contains(key)
                        && !explicit.contains(key.as_str())
                        && address
                            .parse()
                            .is_ok_and(|addr| configured_address_matches(config, state, addr)))
                    .then_some(key)
                });
                candidates
                    .next()
                    .filter(|first| candidates.all(|key| key == *first))
            };
            if let Some(key) = identity {
                matches
                    .entry(key.clone())
                    .or_default()
                    .push(handle as ClientHandle);
            }
        }
        matches
            .into_iter()
            .filter_map(|(key, handles)| (handles.len() == 1).then(|| (handles[0], key)))
            .collect()
    }

    pub(crate) fn discovered_direct(&self, handle: ClientHandle) -> HashSet<IpAddr> {
        self.discovered
            .borrow()
            .get(&handle)
            .into_iter()
            .flat_map(|(_, ips)| ips.iter().copied())
            .filter(|ip| matches!(ip, IpAddr::V4(ip) if ip.is_link_local()))
            .collect()
    }

    pub(crate) fn peer_addresses(&self, fingerprint: &str) -> Vec<SocketAddr> {
        let mut result = Vec::new();
        for (handle, config, state) in self.get_client_states() {
            if self.paired_fingerprint(handle).as_deref() == Some(fingerprint) {
                result.extend(state.ips.iter().map(|ip| SocketAddr::new(*ip, config.port)));
            }
        }
        result.sort_unstable_by_key(|addr| (!crate::discovery::direct_link(*addr), *addr));
        result.dedup();
        result
    }

    fn update_ips(&self, handle: ClientHandle) {
        if let Some((c, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.ips = c
                .fix_ips
                .iter()
                .cloned()
                .chain(s.dns_ips.iter().cloned())
                .chain(
                    self.discovered
                        .borrow()
                        .get(&handle)
                        .into_iter()
                        .flat_map(|(_, ips)| ips.iter().copied()),
                )
                .collect::<HashSet<_>>();
        }
    }

    /// update the hostname of the given client
    /// this automatically clears the active ip address and ips from dns
    pub fn set_hostname(&self, handle: ClientHandle, hostname: Option<String>) -> bool {
        let mut clients = self.clients.borrow_mut();
        let Some((c, s)) = clients.get_mut(handle as usize) else {
            return false;
        };

        // hostname changed
        if c.hostname != hostname {
            c.hostname = hostname;
            s.active_addr = None;
            s.dns_ips.clear();
            drop(clients);
            self.update_ips(handle);
            true
        } else {
            false
        }
    }

    /// update the port of the client
    pub(crate) fn set_port(&self, handle: ClientHandle, port: u16) {
        match self.clients.borrow_mut().get_mut(handle as usize) {
            Some((c, s)) if c.port != port => {
                c.port = port;
                s.active_addr = s.active_addr.map(|a| SocketAddr::new(a.ip(), port));
            }
            _ => {}
        };
    }

    /// update the position of the client
    /// returns true, if a change in capture position is required (pos changed & client is active)
    pub(crate) fn set_pos(&self, handle: ClientHandle, pos: Position) -> bool {
        match self.clients.borrow_mut().get_mut(handle as usize) {
            Some((c, s)) if c.pos != pos => {
                log::info!("update pos {handle} {} -> {}", c.pos, pos);
                c.pos = pos;
                s.active
            }
            _ => false,
        }
    }

    /// update the enter hook command of the client
    pub(crate) fn set_enter_hook(&self, handle: ClientHandle, enter_hook: Option<String>) {
        if let Some((c, _s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            c.cmd = enter_hook;
        }
    }

    /// update the leave hook command of the client
    pub(crate) fn set_leave_hook(&self, handle: ClientHandle, leave_hook: Option<String>) {
        if let Some((c, _s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            c.leave_cmd = leave_hook;
        }
    }

    /// set resolving status of the client
    pub(crate) fn set_resolving(&self, handle: ClientHandle, status: bool) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.resolving = status;
        }
    }

    /// get the enter hook command
    pub(crate) fn get_enter_cmd(&self, handle: ClientHandle) -> Option<String> {
        self.clients
            .borrow()
            .get(handle as usize)
            .and_then(|(c, _)| c.cmd.clone())
    }

    /// get the leave hook command
    pub(crate) fn get_leave_cmd(&self, handle: ClientHandle) -> Option<String> {
        self.clients
            .borrow()
            .get(handle as usize)
            .and_then(|(c, _)| c.leave_cmd.clone())
    }

    /// returns all clients that are currently registered
    pub(crate) fn registered_clients(&self) -> Vec<ClientHandle> {
        self.clients
            .borrow()
            .iter()
            .map(|(h, _)| h as ClientHandle)
            .collect()
    }

    /// returns all clients that are currently active
    pub(crate) fn active_clients(&self) -> Vec<ClientHandle> {
        self.clients
            .borrow()
            .iter()
            .filter(|(_, (_, s))| s.active)
            .map(|(h, _)| h as ClientHandle)
            .collect()
    }

    pub(crate) fn set_active_addr(&self, handle: ClientHandle, addr: Option<SocketAddr>) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.active_addr = addr;
        }
    }

    pub(crate) fn set_workspace_sharing(&self, handle: ClientHandle, enabled: Option<bool>) {
        if let Some((_, state)) = self.clients.borrow_mut().get_mut(handle as usize) {
            state.workspace_sharing = enabled;
        }
    }

    pub(crate) fn set_peer_probe(&self, handle: ClientHandle, error: Option<String>) {
        if let Some((_, state)) = self.clients.borrow_mut().get_mut(handle as usize) {
            state.peer_reachable = error.is_none();
            state.peer_control_error = error;
        }
    }

    pub(crate) fn set_alive(&self, handle: ClientHandle, alive: bool) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.alive = alive;
        }
    }

    pub(crate) fn set_peer_commit(&self, handle: ClientHandle, commit: Option<[u8; 8]>) {
        if let Some((_, s)) = self.clients.borrow_mut().get_mut(handle as usize) {
            s.peer_commit = commit;
        }
    }

    pub(crate) fn set_peer_enter_at(&self, handle: ClientHandle, supported: bool) {
        if let Some((_, state)) = self.clients.borrow_mut().get_mut(handle as usize) {
            state.enter_at = supported;
        }
    }

    pub(crate) fn supports_enter_at(&self, handle: ClientHandle) -> bool {
        self.clients
            .borrow()
            .get(handle as usize)
            .is_some_and(|(_, state)| state.enter_at)
    }

    pub(crate) fn get_offset(&self, handle: ClientHandle) -> f32 {
        self.clients
            .borrow()
            .get(handle as usize)
            .map_or(0.0, |(config, _)| config.offset)
    }

    pub(crate) fn active_addr(&self, handle: ClientHandle) -> Option<SocketAddr> {
        self.clients
            .borrow()
            .get(handle as usize)
            .and_then(|(_, s)| s.active_addr)
    }

    pub(crate) fn alive(&self, handle: ClientHandle) -> bool {
        self.clients
            .borrow()
            .get(handle as usize)
            .map(|(_, s)| s.alive)
            .unwrap_or(false)
    }

    pub(crate) fn get_port(&self, handle: ClientHandle) -> Option<u16> {
        self.clients
            .borrow()
            .get(handle as usize)
            .map(|(c, _)| c.port)
    }

    pub(crate) fn get_ips(&self, handle: ClientHandle) -> Option<HashSet<IpAddr>> {
        self.clients
            .borrow()
            .get(handle as usize)
            .map(|(_, s)| s.ips.clone())
    }
}

pub(crate) fn configured_address_matches(
    config: &ClientConfig,
    state: &ClientState,
    address: SocketAddr,
) -> bool {
    config.port == address.port()
        && (state.dns_ips.contains(&address.ip())
            || config.fix_ips.contains(&address.ip())
            || config
                .hostname
                .as_deref()
                .and_then(|host| host.parse().ok())
                == Some(address.ip()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_pairings_prefer_explicit_identity_and_reject_ambiguous_legacy_peers() {
        let manager = ClientManager::default();
        let first = manager.add_client();
        let second = manager.add_client();
        let ip = "192.168.1.2".parse().unwrap();
        let other = "192.168.1.3".parse().unwrap();
        manager.set_fix_ips(first, vec![ip]);
        manager.set_fix_ips(second, vec![ip]);
        let authorized = HashSet::from(["first".to_owned(), "second".to_owned()]);
        let saved = HashMap::from([
            ("192.168.1.2:4242".to_owned(), "first".to_owned()),
            ("192.168.1.3:4242".to_owned(), "second".to_owned()),
        ]);
        assert!(
            manager
                .verified_pairings(&authorized, Some(&saved))
                .is_empty()
        );
        manager.set_fix_ips(second, vec![other]);
        assert_eq!(
            manager.verified_pairings(&authorized, Some(&saved)),
            HashMap::from([(first, "first".to_owned()), (second, "second".to_owned())])
        );
        manager.set_fix_ips(first, vec![ip, other]);
        assert!(
            !manager
                .verified_pairings(&authorized, Some(&saved))
                .contains_key(&first)
        );
        let (mut config, _) = manager.get_state(first).unwrap();
        config.paired_fingerprint = Some("first".to_owned());
        manager.set_config(first, config);
        manager.set_fix_ips(first, vec![other]);
        assert_eq!(
            manager.verified_pairings(&authorized, Some(&saved))[&first],
            "first"
        );
        manager.set_fix_ips(second, vec![ip]);
        assert_eq!(
            manager.verified_pairings(&authorized, Some(&saved)),
            HashMap::from([(first, "first".to_owned())])
        );
        let (mut config, _) = manager.get_state(second).unwrap();
        config.paired_fingerprint = Some("first".to_owned());
        manager.set_config(second, config);
        assert!(
            manager
                .verified_pairings(&authorized, Some(&saved))
                .is_empty()
        );
    }

    #[test]
    fn reconnect_keeps_saved_address_but_replaces_discovered_candidates() {
        let manager = ClientManager::default();
        let handle = manager.add_client();
        let saved: IpAddr = "192.168.1.2".parse().unwrap();
        let direct: IpAddr = "169.254.9.2".parse().unwrap();
        let changed: IpAddr = "192.168.1.20".parse().unwrap();
        manager.set_fix_ips(handle, vec![saved]);
        assert!(manager.set_discovered(handle, Some(("peer".into(), vec![direct, changed]))));
        assert_eq!(
            manager.peer_addresses("peer"),
            vec![
                SocketAddr::new(direct, 4242),
                SocketAddr::new(saved, 4242),
                SocketAddr::new(changed, 4242)
            ]
        );
        assert!(manager.peer_addresses("other").is_empty());
        assert!(!manager.set_discovered(handle, Some(("peer".into(), vec![direct, changed]))));
        assert!(manager.set_discovered(handle, Some(("peer".into(), vec![changed]))));
        assert_eq!(
            manager.get_ips(handle).unwrap(),
            HashSet::from([saved, changed])
        );
        assert_eq!(manager.get_state(handle).unwrap().0.fix_ips, vec![saved]);
        manager.remove_client(handle);
        assert!(manager.peer_addresses("peer").is_empty());
    }
}
