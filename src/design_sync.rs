// Design frames use the existing authenticated DTLS link. Old peers skip these tags.
use crate::crypto;
use input_emulation::{CrossingMode, CrossingPreset, CrossingSettings, set_crossing_settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Instant,
};
use webrtc_dtls::conn::DTLSConn;
use webrtc_util::Conn;

pub const REQUEST: u8 = 0xd0;
const PRESET: u8 = 0xd1;
pub const MAX_FRAME: usize = 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PeerRole {
    Owner,
    Follower,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Policy {
    pub source: Option<String>,
    pub share_with: Vec<String>,
    roles: HashMap<String, PeerRole>,
}

impl Policy {
    pub fn has_pairing(&self, fingerprint: &str) -> bool {
        self.roles.contains_key(fingerprint)
    }

    pub fn role_for(&self, fingerprint: &str) -> Option<PeerRole> {
        self.roles.get(fingerprint).copied()
    }

    pub fn is_approved_for(&self, fingerprint: &str) -> bool {
        match self.role_for(fingerprint) {
            Some(PeerRole::Owner) => self.source.as_deref() == Some(fingerprint),
            Some(PeerRole::Follower) => self.share_with.iter().any(|k| k == fingerprint),
            None => false,
        }
    }

    pub fn approve_peer(&mut self, fingerprint: &str, approve: bool) -> bool {
        match self.role_for(fingerprint) {
            Some(PeerRole::Follower) => {
                if approve {
                    if !self.share_with.iter().any(|k| k == fingerprint) {
                        self.share_with.push(fingerprint.to_owned());
                    }
                } else {
                    self.share_with.retain(|k| k != fingerprint);
                }
                true
            }
            Some(PeerRole::Owner) => {
                if approve {
                    self.source = Some(fingerprint.to_owned());
                } else if self.source.as_deref() == Some(fingerprint) {
                    self.source = None;
                }
                true
            }
            None => false,
        }
    }

    pub fn forget_pairing(&mut self, fingerprint: &str) {
        self.roles.remove(fingerprint);
        self.share_with.retain(|key| key != fingerprint);
        if self.source.as_deref() == Some(fingerprint) {
            self.source = None;
        }
    }

    pub fn record_pairing(&mut self, fingerprint: &str, hosting: bool) {
        let role = if hosting {
            PeerRole::Follower
        } else {
            PeerRole::Owner
        };
        self.roles.insert(fingerprint.to_owned(), role);
        // Re-pairing starts a new approval and may reverse ownership.
        if self.source.as_deref() == Some(fingerprint) {
            self.source = None;
        }
        self.share_with.retain(|recipient| recipient != fingerprint);
    }
}

struct Design {
    settings: Option<CrossingSettings>,
    policy: Policy,
    received: Option<CrossingPreset>,
    authorized: Arc<RwLock<HashMap<String, String>>>,
}

static DESIGN: RwLock<Option<Design>> = RwLock::new(None);

pub(crate) fn local_settings() -> CrossingSettings {
    DESIGN
        .read()
        .expect("design sync lock")
        .as_ref()
        .and_then(|design| design.settings)
        .unwrap_or_else(CrossingSettings::from_environment)
        .bounded()
}

pub(crate) fn configure(
    settings: Option<CrossingSettings>,
    policy: Policy,
    authorized: Arc<RwLock<HashMap<String, String>>>,
) {
    let mut current = DESIGN.write().expect("design sync lock");
    let received = current
        .as_ref()
        .filter(|design| design.policy.source == policy.source)
        .and_then(|design| design.received);
    let design = Design {
        settings: settings.or_else(|| (!policy.roles.is_empty()).then(CrossingSettings::default)),
        policy,
        received,
        authorized,
    };
    design.apply();
    *current = Some(design);
}

impl Design {
    fn shared(&self) -> bool {
        self.settings
            .is_some_and(|settings| settings.mode == CrossingMode::Shared)
    }

    fn authorized(&self, fingerprint: &str) -> bool {
        self.authorized
            .read()
            .expect("authorized keys lock")
            .contains_key(fingerprint)
    }

    fn accepts_source(&self, fingerprint: &str) -> bool {
        self.shared()
            && self.policy.source.as_deref() == Some(fingerprint)
            && self.policy.roles.get(fingerprint) == Some(&PeerRole::Owner)
            && self.authorized(fingerprint)
    }

    fn apply(&self) {
        let mut settings = self.settings;
        if let Some(received) = self.received.filter(|_| {
            self.policy
                .source
                .as_deref()
                .is_some_and(|source| self.accepts_source(source))
        }) {
            if let Some(settings) = settings.as_mut() {
                settings.shared = received;
            }
        }
        set_crossing_settings(settings);
    }
}

pub(crate) async fn fingerprint(conn: &dyn Conn) -> Option<String> {
    let dtls = conn.as_any().downcast_ref::<DTLSConn>()?;
    let state = dtls.connection_state().await;
    Some(crypto::generate_fingerprint(
        state.peer_certificates.first()?,
    ))
}

pub(crate) fn wants(fingerprint: &str) -> bool {
    DESIGN
        .read()
        .expect("design sync lock")
        .as_ref()
        .is_some_and(|design| design.accepts_source(fingerprint))
}

pub(crate) fn reply(fingerprint: &str) -> Option<Vec<u8>> {
    let current = DESIGN.read().expect("design sync lock");
    let design = current.as_ref()?;
    if !design.shared()
        || design.policy.roles.get(fingerprint) != Some(&PeerRole::Follower)
        || !design
            .policy
            .share_with
            .iter()
            .any(|allowed| allowed == fingerprint)
        || !design.authorized(fingerprint)
    {
        return None;
    }
    preset_frame(design.settings?.shared.bounded())
}

fn preset_frame(preset: CrossingPreset) -> Option<Vec<u8>> {
    let mut text = toml::to_string(&preset).ok()?;
    if text.len() >= MAX_FRAME {
        // Large catalogs may exceed one datagram. Send the selected effect and its settings.
        let mut value = toml::Value::try_from(preset).ok()?;
        let table = value.as_table_mut()?;
        let selected = table.get("style")?.as_str()?.to_owned();
        table.retain(|key, _| key == "style" || key == selected);
        text = toml::to_string(&value).ok()?;
    }
    if text.len() >= MAX_FRAME {
        return None;
    }
    let mut frame = vec![PRESET];
    frame.extend(text.as_bytes());
    Some(frame)
}

fn preset_toml_bounded(preset: CrossingPreset) -> Option<String> {
    let mut text = toml::to_string(&preset).ok()?;
    if text.len() >= MAX_FRAME - 160 {
        let mut value = toml::Value::try_from(preset).ok()?;
        let table = value.as_table_mut()?;
        let selected = table.get("style")?.as_str()?.to_owned();
        table.retain(|key, _| key == "style" || key == selected);
        text = toml::to_string(&value).ok()?;
    }
    (text.len() < MAX_FRAME - 160).then_some(text)
}

pub(crate) fn export_preset_for_peer(fingerprint: &str) -> Result<String, String> {
    let current = DESIGN.read().expect("design sync lock");
    let design = current
        .as_ref()
        .ok_or_else(|| "Crossing settings are not configured.".to_owned())?;
    if !design.shared() {
        return Err("Host is currently using Individual mode.".to_owned());
    }
    if design.policy.roles.get(fingerprint) != Some(&PeerRole::Follower) {
        return Err("This computer is not the pairing owner for that peer.".to_owned());
    }
    if !design
        .policy
        .share_with
        .iter()
        .any(|allowed| allowed == fingerprint)
    {
        return Err("Host has not approved sharing with this computer yet.".to_owned());
    }
    if !design.authorized(fingerprint) {
        return Err("Peer fingerprint is not authorized.".to_owned());
    }
    let preset = design
        .settings
        .ok_or_else(|| "Crossing settings are not configured.".to_owned())?
        .shared
        .bounded();
    preset_toml_bounded(preset)
        .ok_or_else(|| "Shared preset exceeds control frame limit.".to_owned())
}

pub(crate) fn apply_received_preset(fingerprint: &str, preset_toml: &str) -> Result<(), String> {
    let preset = toml::from_str::<CrossingPreset>(preset_toml)
        .map_err(|e| format!("Invalid crossing preset: {e}"))?
        .bounded();
    let mut current = DESIGN.write().expect("design sync lock");
    let design = current
        .as_mut()
        .ok_or_else(|| "Crossing settings are not configured.".to_owned())?;
    if !design.shared() {
        return Err("Receiver is currently in Individual mode.".to_owned());
    }
    if design.policy.roles.get(fingerprint) != Some(&PeerRole::Owner) {
        return Err("Sender is not the pairing owner.".to_owned());
    }
    if design.policy.source.as_deref() != Some(fingerprint) {
        return Err("Receiver has not approved Shared effects from this host yet.".to_owned());
    }
    if !design.authorized(fingerprint) {
        return Err("Sender fingerprint is not authorized.".to_owned());
    }
    if design.received != Some(preset) {
        design.received = Some(preset);
        design.apply();
    }
    Ok(())
}

pub(crate) fn received_preset() -> Option<CrossingPreset> {
    let current = DESIGN.read().expect("design sync lock");
    let design = current.as_ref()?;
    let source = design.policy.source.as_deref()?;
    design
        .accepts_source(source)
        .then_some(design.received)
        .flatten()
}

pub(crate) fn receive(fingerprint: &str, frame: &[u8]) -> bool {
    let Some((&PRESET, body)) = frame.split_first() else {
        return false;
    };
    if body.is_empty() || frame.len() > MAX_FRAME || !wants(fingerprint) {
        return true;
    }
    let preset = std::str::from_utf8(body)
        .ok()
        .and_then(|text| toml::from_str::<CrossingPreset>(text).ok());
    if let Some(preset) = preset {
        let mut current = DESIGN.write().expect("design sync lock");
        if let Some(design) = current.as_mut().filter(|d| d.accepts_source(fingerprint)) {
            let preset = preset.bounded();
            if design.received != Some(preset) {
                design.received = Some(preset);
                design.apply();
            }
        }
    }
    true
}

pub(crate) struct Link {
    peer: Option<String>,
    last_request: Option<Instant>,
    last_reply: Option<Instant>,
}

impl Link {
    pub async fn new(conn: &dyn Conn) -> Self {
        Self {
            peer: fingerprint(conn).await,
            last_request: None,
            last_reply: None,
        }
    }

    pub async fn handle(&mut self, conn: &dyn Conn, frame: &[u8]) -> bool {
        if frame == [REQUEST] {
            if self
                .last_reply
                .is_none_or(|last| last.elapsed().as_secs() >= 1)
            {
                self.last_reply = Some(Instant::now());
                if let Some(frame) = self.peer.as_deref().and_then(reply) {
                    let _ = conn.send(&frame).await;
                }
            }
            return true;
        }
        self.peer
            .as_deref()
            .is_some_and(|peer| receive(peer, frame))
    }

    pub async fn heartbeat(&mut self, conn: &dyn Conn) {
        if self
            .last_request
            .is_none_or(|last| last.elapsed().as_secs() >= 5)
            && self.peer.as_deref().is_some_and(wants)
        {
            self.last_request = Some(Instant::now());
            let _ = conn.send(&[REQUEST]).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_emulation::CrossingStyle;

    static DESIGN_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn oversized_presets_share_the_selected_style_without_exceeding_the_frame() {
        let style = CrossingStyle::Jacquard;
        let settings = input_emulation::ApertureSettings {
            size: 1.25,
            outline: 1.5,
            ..Default::default()
        };
        let mut preset = CrossingPreset::default();
        preset.style = style;
        for draft in [
            &mut preset.flint,
            &mut preset.filings,
            &mut preset.discharge,
            &mut preset.rule,
            &mut preset.gauge,
            &mut preset.rangefinder,
            &mut preset.crease,
            &mut preset.pleat,
            &mut preset.concertina,
            &mut preset.thread,
            &mut preset.weave,
            &mut preset.jacquard,
        ] {
            *draft = settings;
        }
        assert!(toml::to_string(&preset).unwrap().len() >= MAX_FRAME);
        let frame = preset_frame(preset).unwrap();
        assert!(frame.len() <= MAX_FRAME);
        let received: CrossingPreset =
            toml::from_str(std::str::from_utf8(&frame[1..]).unwrap()).unwrap();
        assert_eq!(received.style, style);
        assert_eq!(received.jacquard, settings);
    }

    #[test]
    fn shared_design_requires_explicit_approval_and_the_paired_source() {
        let _guard = DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let authorized = Arc::new(RwLock::new(HashMap::from([
            ("source".into(), "Source".into()),
            ("follower".into(), "Follower".into()),
        ])));
        let mut settings = CrossingSettings::default();
        settings.shared.style = CrossingStyle::Glow;
        settings.shared.glow.appearance.color = [255, 120, 0];
        settings.shared.glow.appearance.brightness = 0.4;
        configure(
            Some(settings),
            Policy {
                source: None,
                share_with: vec!["follower".into()],
                roles: HashMap::from([("follower".into(), PeerRole::Follower)]),
            },
            authorized.clone(),
        );
        assert!(reply("source").is_none());
        let frame = reply("follower").unwrap();
        configure(
            Some(CrossingSettings::default()),
            Policy {
                source: Some("source".into()),
                share_with: vec![],
                roles: HashMap::from([("source".into(), PeerRole::Owner)]),
            },
            authorized.clone(),
        );
        assert!(receive("follower", &frame));
        assert!(DESIGN.read().unwrap().as_ref().unwrap().received.is_none());
        assert!(receive("source", &[PRESET]));
        assert!(DESIGN.read().unwrap().as_ref().unwrap().received.is_none());
        assert!(receive("source", &frame));
        assert_eq!(
            DESIGN.read().unwrap().as_ref().unwrap().received,
            Some(settings.shared)
        );
        authorized.write().unwrap().remove("source");
        assert!(!wants("source"));
        configure(None, Policy::default(), authorized);
    }

    #[test]
    fn control_sync_enforces_approval_and_role_before_export_and_receive() {
        let _guard = DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let authorized = Arc::new(RwLock::new(HashMap::from([
            ("host".into(), "Host".into()),
            ("child".into(), "Child".into()),
        ])));
        let mut host_policy = Policy::default();
        host_policy.record_pairing("child", true);
        let mut settings = CrossingSettings {
            mode: CrossingMode::Shared,
            ..Default::default()
        };
        settings.shared.style = CrossingStyle::Beam;

        // Before host approves follower, export is refused
        configure(Some(settings), host_policy.clone(), authorized.clone());
        assert!(export_preset_for_peer("child").is_err());

        // Host approves follower -> export succeeds
        assert!(host_policy.approve_peer("child", true));
        assert!(host_policy.is_approved_for("child"));
        configure(Some(settings), host_policy, authorized.clone());
        let toml = export_preset_for_peer("child").expect("approved host exports preset");

        // Follower starts unapproved -> push rejected
        let mut child_policy = Policy::default();
        child_policy.record_pairing("host", false);
        configure(
            Some(CrossingSettings {
                mode: CrossingMode::Shared,
                ..Default::default()
            }),
            child_policy.clone(),
            authorized.clone(),
        );
        assert!(apply_received_preset("host", &toml).is_err());
        assert!(received_preset().is_none());

        // Follower approves host -> push succeeds and received_preset updates
        assert!(child_policy.approve_peer("host", true));
        configure(
            Some(CrossingSettings {
                mode: CrossingMode::Shared,
                ..Default::default()
            }),
            child_policy,
            authorized.clone(),
        );
        apply_received_preset("host", &toml).expect("approved follower accepts host preset");
        assert_eq!(received_preset(), Some(settings.shared));

        configure(None, Policy::default(), authorized);
    }
}
