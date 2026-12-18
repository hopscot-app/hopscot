use super::*;
use crate::{
    peer_control::{ControlRequest, ControlResponse, SendOutcome},
    workspace::Member,
};

impl Service {
    fn workspace_local_addr(&self, peer: SocketAddr) -> Result<SocketAddr, String> {
        let socket =
            std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
        socket.connect(peer).map_err(|e| e.to_string())?;
        let ip = socket.local_addr().map_err(|e| e.to_string())?.ip();
        Ok(SocketAddr::new(ip, self.port))
    }

    pub(super) fn add_workspace_pair(
        &mut self,
        peer: &PairedPeer,
        hosting: bool,
    ) -> Result<(), String> {
        let mut local = pairing::local_device_info();
        local.resolution = self.local_display_size();
        let remote = peer
            .device_info
            .clone()
            .unwrap_or_else(|| lan_mouse_ipc::DeviceInfo {
                os: String::new(),
                hostname: peer.address.ip().to_string(),
                username: String::new(),
                resolution: None,
            });
        let address = self.workspace_local_addr(peer.address)?;
        let old = self.workspace.clone();
        if self
            .workspace
            .member(&self.public_key_fingerprint)
            .is_some_and(|member| member.removed)
        {
            self.workspace = Default::default();
        }
        if let Err(error) = self.workspace.pair(
            &self.public_key_fingerprint,
            address,
            local,
            &peer.fingerprint,
            peer.address,
            remote,
            hosting,
        ) {
            self.workspace = old;
            return Err(error);
        }
        if let Err(error) = self.apply_workspace_state() {
            self.workspace = old;
            return Err(error);
        }
        self.workspace_retry.clear();
        log::info!("workspace invitation saved for {}", peer.address);
        Ok(())
    }

    /// Called only after a pinned DeviceInfo response, which also proves the
    /// other daemon recognizes our code pairing.
    pub(super) fn recover_workspace_pair(
        &mut self,
        fingerprint: &str,
        info: lan_mouse_ipc::DeviceInfo,
    ) -> Result<(), String> {
        if self.pairing.is_some()
            || self.workspace.member(fingerprint).is_some()
            || self
                .workspace
                .member(&self.public_key_fingerprint)
                .is_some_and(|member| member.removed)
        {
            return Ok(());
        }
        let handle = self.resolve_client_by_fingerprint(fingerprint)?;
        let (config, state) = self
            .client_manager
            .get_state(handle)
            .ok_or("Peer unavailable.")?;
        if config.paired_fingerprint.as_deref() != Some(fingerprint) {
            return Ok(());
        }
        let address = state
            .active_addr
            .or_else(|| {
                self.config
                    .clipboard_pairings()
                    .into_iter()
                    .flatten()
                    .find(|(_, key)| key.as_str() == fingerprint)
                    .and_then(|(addr, _)| addr.parse().ok())
            })
            .ok_or("Saved pairing has no address.")?;
        let hosting = self.config.crossing_sync().role_for(fingerprint)
            == Some(crate::design_sync::PeerRole::Follower);
        self.add_workspace_pair(
            &PairedPeer {
                fingerprint: fingerprint.to_owned(),
                address,
                device_info: Some(info),
            },
            hosting,
        )
    }

    pub(super) fn restore_workspace(&mut self) {
        if self
            .workspace
            .member(&self.public_key_fingerprint)
            .is_some()
        {
            if let Err(error) = self.apply_workspace_state() {
                log::warn!("could not restore workspace: {error}");
            }
            return;
        }
        // Older profiles are migrated only from their established code pairing.
        let peers: Vec<_> = self
            .client_manager
            .get_client_states()
            .into_iter()
            .filter(|(_, cfg, _)| cfg.paired_fingerprint.is_none())
            .filter_map(|(handle, config, _)| {
                let (fingerprint, _, addrs) = self.resolve_paired_peer(handle)?;
                let address = addrs.into_iter().next()?;
                let hosting = self.config.crossing_sync().role_for(&fingerprint)
                    == Some(crate::design_sync::PeerRole::Follower);
                Some((
                    PairedPeer {
                        fingerprint,
                        address,
                        device_info: config.device_info,
                    },
                    hosting,
                ))
            })
            .collect();
        for (peer, hosting) in peers {
            if let Err(error) = self.add_workspace_pair(&peer, hosting) {
                log::warn!("workspace migration failed: {error}");
            }
        }
    }

    pub(super) fn move_workspace_screen(
        &mut self,
        handle: ClientHandle,
        left: i32,
        top: i32,
    ) -> Result<(), String> {
        let key = self
            .verified_pairings()
            .remove(&handle)
            .ok_or("Pair this device before arranging the workspace.")?;
        let old = self.workspace.clone();
        self.workspace
            .move_screen(&key, left, top, &self.public_key_fingerprint)?;
        if let Err(error) = self.apply_workspace_state() {
            self.workspace = old;
            return Err(error);
        }
        self.workspace_retry.clear();
        self.replicate_workspace();
        Ok(())
    }

    pub(super) fn move_workspace_edge(
        &mut self,
        handle: ClientHandle,
        edge: Position,
        offset: f32,
    ) -> Result<(), String> {
        if !offset.is_finite() || !(-1.0..=1.0).contains(&offset) {
            return Err("Alignment offset must be between -1 and 1.".into());
        }
        let key = self
            .verified_pairings()
            .remove(&handle)
            .ok_or("Peer is not paired.")?;
        let rects = self.workspace.rectangles();
        let local = rects
            .get(&self.public_key_fingerprint)
            .ok_or("Local workspace screen unavailable.")?;
        let peer = rects
            .get(&key)
            .ok_or("Peer workspace screen unavailable.")?;
        let top = local.top
            + ((local.height as f32 - peer.height as f32) / 2.0
                + offset * local.height as f32 / 2.0)
                .round() as i32;
        let left = local.left
            + ((local.width as f32 - peer.width as f32) / 2.0 + offset * local.width as f32 / 2.0)
                .round() as i32;
        let (left, top) = match edge {
            Position::Right => (
                local.right(),
                top.clamp(local.top - peer.height as i32 + 1, local.bottom() - 1),
            ),
            Position::Left => (
                local.left - peer.width as i32,
                top.clamp(local.top - peer.height as i32 + 1, local.bottom() - 1),
            ),
            Position::Top => (
                left.clamp(local.left - peer.width as i32 + 1, local.right() - 1),
                local.top - peer.height as i32,
            ),
            Position::Bottom => (
                left.clamp(local.left - peer.width as i32 + 1, local.right() - 1),
                local.bottom(),
            ),
        };
        self.move_workspace_screen(handle, left, top)?;
        let revision = self.workspace.member(&key).unwrap().revision.clone();
        self.workspace_layout_waiting
            .insert(handle, (key, revision, false));
        self.finish_workspace_layouts(None);
        Ok(())
    }

    pub(super) fn finish_workspace_layouts(&mut self, target: Option<&str>) {
        let mut notices = Vec::new();
        self.workspace_layout_waiting
            .retain(|handle, (key, revision, failed)| {
                let Some(member) = self.workspace.member(key) else {
                    return false;
                };
                if &member.revision != revision {
                    return false;
                }
                let pending = self
                    .workspace
                    .members()
                    .filter(|m| !m.removed && m.fingerprint != self.public_key_fingerprint)
                    .any(|peer| {
                        self.workspace_acks
                            .get(&peer.fingerprint)
                            .and_then(|acks| acks.get(key))
                            != Some(revision)
                    });
                if !pending {
                    notices.push((
                        *handle,
                        lan_mouse_ipc::LayoutSyncOutcome::Synced { displaced: None },
                    ));
                    return false;
                }
                if let Some(target) = target {
                    if self
                        .workspace_acks
                        .get(target)
                        .and_then(|acks| acks.get(key))
                        != Some(revision)
                        && !*failed
                    {
                        *failed = true;
                        notices.push((*handle, lan_mouse_ipc::LayoutSyncOutcome::PeerOffline));
                    }
                }
                true
            });
        for (handle, outcome) in notices {
            self.notify_frontend(FrontendEvent::LayoutSync { handle, outcome });
        }
    }

    pub(super) fn remove_workspace_member(&mut self, key: &str) -> Result<(), String> {
        let old = self.workspace.clone();
        self.workspace.remove(key, &self.public_key_fingerprint)?;
        if let Err(error) = self.apply_workspace_state() {
            self.workspace = old;
            return Err(error);
        }
        self.workspace_retry.clear();
        self.replicate_workspace();
        Ok(())
    }

    pub(super) fn receive_workspace_record(
        &mut self,
        sender: &str,
        record: Member,
    ) -> Result<(), String> {
        if self.resolve_client_by_fingerprint(sender).is_err()
            || self
                .workspace
                .member(sender)
                .is_none_or(|member| member.removed)
        {
            return Err("Workspace updates require an authenticated workspace member.".into());
        }
        let old = self.workspace.clone();
        let key = record.fingerprint.clone();
        let revision = record.revision.clone();
        if self.workspace.merge(record)? {
            if let Err(error) = self.apply_workspace_state() {
                self.workspace = old;
                return Err(error);
            }
            self.workspace_retry.clear();
        }
        // The sender already holds this revision; it need not be echoed back.
        self.workspace_acks
            .entry(sender.to_owned())
            .or_default()
            .insert(key, revision);
        self.finish_workspace_layouts(None);
        self.broadcast_workspace();
        Ok(())
    }

    /// Reconcile persistent group membership and the local capture barriers in one place.
    pub(super) fn apply_workspace_state(&mut self) -> Result<(), String> {
        let local_key = self.public_key_fingerprint.clone();
        let Some(local_record) = self.workspace.member(&local_key) else {
            return Ok(());
        };
        let local_removed = local_record.removed;
        let rects = self.workspace.rectangles();
        let local_rect = rects.get(&local_key).copied();
        let mut keys = self.authorized_keys.read().expect("lock").clone();
        let mut desired: Vec<(Option<ClientHandle>, ConfigClient)> = Vec::new();
        let mut pairings = self.verified_pairings();
        for (handle, cfg, state) in self.client_manager.get_client_states() {
            let identity = cfg
                .paired_fingerprint
                .clone()
                .or_else(|| pairings.remove(&handle));
            if let Some(record) = identity
                .as_deref()
                .and_then(|key| self.workspace.member(key))
            {
                if record.removed || local_removed {
                    continue;
                }
            }
            desired.push((
                Some(handle),
                ConfigClient {
                    ips: cfg.fix_ips.into_iter().collect(),
                    hostname: cfg.hostname,
                    device_info: cfg.device_info,
                    paired_fingerprint: identity,
                    port: cfg.port,
                    pos: cfg.pos,
                    offset: cfg.offset,
                    active: state.active,
                    enter_hook: cfg.cmd,
                    leave_hook: cfg.leave_cmd,
                },
            ));
        }
        let mut occupied = HashSet::new();
        for record in self
            .workspace
            .members()
            .filter(|record| record.fingerprint != local_key)
        {
            if record.removed || local_removed {
                keys.remove(&record.fingerprint);
                continue;
            }
            keys.entry(record.fingerprint.clone())
                .or_insert_with(|| record.info.hostname.clone());
            let contact = local_rect.and_then(|local| {
                rects
                    .get(&record.fingerprint)
                    .and_then(|peer| local.connection(*peer))
            });
            let active = contact.is_some() && self.config.workspace_sharing(&record.fingerprint);
            if let Some((edge, _)) = contact {
                if active {
                    occupied.insert(edge);
                }
            }
            let existing = desired.iter_mut().find(|(_, config)| {
                config.paired_fingerprint.as_deref() == Some(record.fingerprint.as_str())
            });
            if let Some((_, config)) = existing {
                config.ips.insert(record.address.ip());
                config.device_info = Some(record.info.clone());
                config.port = record.address.port();
                config.active = active;
                if let Some((pos, offset)) = contact {
                    config.pos = pos;
                    config.offset = offset;
                }
            } else {
                let (pos, offset) = contact.unwrap_or((Position::Right, 0.0));
                desired.push((
                    None,
                    ConfigClient {
                        ips: HashSet::from([record.address.ip()]),
                        hostname: Some(record.address.ip().to_string()),
                        device_info: Some(record.info.clone()),
                        paired_fingerprint: Some(record.fingerprint.clone()),
                        port: record.address.port(),
                        pos,
                        offset,
                        active,
                        enter_hook: None,
                        leave_hook: None,
                    },
                ));
            }
        }
        for (_, config) in &mut desired {
            if config.paired_fingerprint.is_none() && occupied.contains(&config.pos) {
                config.active = false;
            }
        }
        self.config
            .save_workspace_state(
                self.workspace.clone(),
                &local_key,
                desired.iter().map(|(_, cfg)| cfg.clone()).collect(),
                keys.clone(),
            )
            .map_err(|error| format!("Could not save workspace: {error}"))?;
        let old_keys = std::mem::replace(
            &mut *self.authorized_keys.write().expect("lock"),
            keys.clone(),
        );
        if old_keys != keys {
            self.notify_frontend(FrontendEvent::AuthorizedUpdated(keys));
        }
        for (handle, _, state) in self.client_manager.get_client_states() {
            let Some((_, wanted)) = desired.iter().find(|(id, _)| *id == Some(handle)) else {
                self.remove_client(handle);
                continue;
            };
            let current = self.client_manager.get_state(handle).unwrap().0;
            if state.active
                && (!wanted.active || current.pos != wanted.pos || current.port != wanted.port)
            {
                self.deactivate_client(handle);
            }
        }
        for (handle, wanted) in desired {
            if let Some(handle) = handle {
                let before = self.client_manager.get_state(handle).unwrap().0;
                let config = ClientConfig {
                    hostname: wanted.hostname,
                    device_info: wanted.device_info,
                    paired_fingerprint: wanted.paired_fingerprint,
                    fix_ips: wanted.ips.into_iter().collect(),
                    port: wanted.port,
                    pos: wanted.pos,
                    offset: wanted.offset,
                    cmd: wanted.enter_hook,
                    leave_cmd: wanted.leave_hook,
                };
                let sharing = config
                    .paired_fingerprint
                    .as_ref()
                    .filter(|key| self.workspace.member(key).is_some())
                    .map(|key| self.config.workspace_sharing(key));
                self.client_manager.set_config(handle, config.clone());
                self.client_manager.set_workspace_sharing(handle, sharing);
                if wanted.active {
                    self.activate_client(handle);
                }
                if before != config {
                    self.broadcast_client(handle);
                }
            } else {
                let active = wanted.active;
                let sharing = wanted
                    .paired_fingerprint
                    .as_ref()
                    .filter(|key| self.workspace.member(key).is_some())
                    .map(|key| self.config.workspace_sharing(key));
                let handle = self.client_manager.add_with_config(ConfigClient {
                    active: false,
                    ..wanted
                });
                self.client_manager.set_workspace_sharing(handle, sharing);
                if active {
                    self.activate_client(handle);
                }
                if let Some((config, state)) = self.client_manager.get_state(handle) {
                    self.notify_frontend(FrontendEvent::Created(handle, config, state));
                }
            }
        }
        self.reload_crossing_settings();
        self.reload_clipboard_settings();
        self.broadcast_workspace();
        Ok(())
    }

    pub(super) fn broadcast_workspace(&mut self) {
        let rects = self.workspace.rectangles();
        let local = rects.get(&self.public_key_fingerprint).copied();
        let peers = self
            .client_manager
            .get_client_states()
            .into_iter()
            .filter_map(|(handle, cfg, _)| {
                let key = cfg.paired_fingerprint?;
                Some((handle, *rects.get(&key)?))
            })
            .collect();
        let pending = if local.is_none() {
            0
        } else {
            self.workspace
                .members()
                .filter(|m| !m.removed && m.fingerprint != self.public_key_fingerprint)
                .filter(|target| {
                    self.workspace.members().any(|record| {
                        self.workspace_acks
                            .get(&target.fingerprint)
                            .and_then(|acks| acks.get(&record.fingerprint))
                            != Some(&record.revision)
                    })
                })
                .count()
        };
        self.notify_frontend(FrontendEvent::WorkspaceLayout {
            local,
            peers,
            pending,
        });
    }

    pub(super) fn replicate_workspace(&mut self) {
        if self
            .workspace
            .member(&self.public_key_fingerprint)
            .is_none_or(|member| member.removed)
        {
            return;
        }
        let targets: Vec<_> = self
            .workspace
            .members()
            // Any surviving workspace member can deliver a removal even if
            // its original author is now offline. Send only the target's tombstone.
            .filter(|record| record.fingerprint != self.public_key_fingerprint)
            .cloned()
            .collect();
        for target in targets {
            if self.workspace_in_flight.contains(&target.fingerprint)
                || self
                    .workspace_retry
                    .get(&target.fingerprint)
                    .is_some_and(|when| *when > Instant::now())
            {
                continue;
            }
            let records: Vec<_> = self
                .workspace
                .members()
                .filter(|record| !target.removed || record.fingerprint == target.fingerprint)
                .filter(|record| {
                    self.workspace_acks
                        .get(&target.fingerprint)
                        .and_then(|acks| acks.get(&record.fingerprint))
                        != Some(&record.revision)
                })
                .cloned()
                .collect();
            if records.is_empty() {
                continue;
            }
            let (name, mut addrs) = self
                .resolve_addrs_for_fingerprint(&target.fingerprint)
                .unwrap_or_else(|| (target.info.hostname.clone(), vec![]));
            if !addrs.contains(&target.address) {
                addrs.push(target.address);
            }
            let cert = self.certificate.clone();
            let tx = self.control_reply_tx.clone();
            let target_key = target.fingerprint.clone();
            self.workspace_in_flight.insert(target_key.clone());
            tokio::task::spawn_local(async move {
                let mut acknowledged = Vec::new();
                let mut failed = false;
                for record in records {
                    let key = record.fingerprint.clone();
                    let revision = record.revision.clone();
                    if matches!(
                        crate::peer_control::send_request(
                            &addrs,
                            &target_key,
                            &name,
                            &cert,
                            &ControlRequest::WorkspaceRecord(record)
                        )
                        .await,
                        SendOutcome::Response(ControlResponse::WorkspaceAck { ok: true, .. })
                    ) {
                        acknowledged.push((key, revision));
                    } else {
                        failed = true;
                        break;
                    }
                }
                let _ = tx.send(OutboundControlReply::WorkspaceReplicated {
                    target: target_key,
                    acknowledged,
                    failed,
                });
            });
        }
    }

    pub(super) fn refresh_local_profile(&mut self) {
        let mut info = pairing::local_device_info();
        info.resolution = self.local_display_size();
        let key = self.public_key_fingerprint.clone();
        let old = self.workspace.clone();
        if self
            .workspace
            .refresh_profile(&key, info, None, &key)
            .unwrap_or(false)
        {
            if let Err(error) = self.apply_workspace_state() {
                self.workspace = old;
                log::warn!("could not update local display profile: {error}");
            }
        }
    }

    pub(super) fn refresh_profiles(&mut self) {
        // Legacy paired peers may have no display information. The query uses the same pinned control connection.
        let peers: Vec<_> = self
            .client_manager
            .get_client_states()
            .into_iter()
            .filter_map(|(handle, _, _)| self.resolve_paired_peer(handle))
            .collect();
        for (fingerprint, name, addrs) in peers {
            if self
                .profile_retry
                .get(&fingerprint)
                .is_some_and(|when| *when > Instant::now())
            {
                continue;
            }
            self.profile_retry.insert(
                fingerprint.clone(),
                Instant::now() + Duration::from_secs(15),
            );
            let cert = self.certificate.clone();
            let tx = self.control_reply_tx.clone();
            tokio::task::spawn_local(async move {
                let outcome = crate::peer_control::send_request(
                    &addrs,
                    &fingerprint,
                    &name,
                    &cert,
                    &ControlRequest::GetDeviceInfo,
                )
                .await;
                let _ = tx.send(OutboundControlReply::PeerProfile {
                    fingerprint,
                    outcome,
                });
            });
        }
    }
}
