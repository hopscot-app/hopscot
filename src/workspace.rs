//! Replicated workspace membership and screen geometry. Records are accepted
//! only through an authenticated workspace member, never from LAN discovery.
use lan_mouse_ipc::{DeviceInfo, Position, WorkspaceRect};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::SocketAddr};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Revision {
    clock: u64,
    author: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Member {
    pub fingerprint: String,
    pub address: SocketAddr,
    pub info: DeviceInfo,
    pub rect: WorkspaceRect,
    pub removed: bool,
    invitation: u64,
    pub revision: Revision,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Workspace {
    records: BTreeMap<String, Member>,
}

impl Workspace {
    pub(crate) fn members(&self) -> impl Iterator<Item = &Member> {
        self.records.values()
    }

    pub(crate) fn member(&self, key: &str) -> Option<&Member> {
        self.records.get(key)
    }

    fn next_revision(&self, author: &str) -> Result<Revision, String> {
        let clock = self
            .records
            .values()
            .map(|member| member.revision.clock)
            .max()
            .unwrap_or(0);
        if clock >= i64::MAX as u64 - 1 {
            return Err("Workspace revision limit reached.".into());
        }
        Ok(Revision {
            clock: clock + 1,
            author: author.to_owned(),
        })
    }

    pub(crate) fn merge(&mut self, record: Member) -> Result<bool, String> {
        if !record.valid() {
            return Err("Invalid workspace member or screen dimensions.".into());
        }
        // A removal wins over any delayed layout/profile edit from the same invitation.
        let order = |member: &Member| (member.invitation, member.removed, member.revision.clone());
        match self.records.get(&record.fingerprint) {
            Some(existing) if order(existing) > order(&record) => Ok(false),
            Some(existing) if order(existing) == order(&record) => {
                if *existing != record {
                    return Err("Conflicting workspace record revision.".into());
                }
                Ok(false)
            }
            _ => {
                self.records.insert(record.fingerprint.clone(), record);
                Ok(true)
            }
        }
    }

    /// An invitation is authenticated separately by CPace. Existing positions
    /// survive re-pairing, and a new screen is placed at an unused edge.
    #[allow(
        clippy::too_many_arguments,
        reason = "Two explicit authenticated peer profiles"
    )]
    pub(crate) fn pair(
        &mut self,
        local_key: &str,
        local_addr: SocketAddr,
        local_info: DeviceInfo,
        peer_key: &str,
        peer_addr: SocketAddr,
        peer_info: DeviceInfo,
        hosting: bool,
    ) -> Result<(), String> {
        let (first_key, first_addr, first_info, second_key, second_addr, second_info) = if hosting {
            (
                local_key, local_addr, local_info, peer_key, peer_addr, peer_info,
            )
        } else {
            (
                peer_key, peer_addr, peer_info, local_key, local_addr, local_info,
            )
        };
        self.upsert(first_key, first_addr, first_info, local_key)?;
        self.upsert(second_key, second_addr, second_info, local_key)?;
        Ok(())
    }

    fn upsert(
        &mut self,
        key: &str,
        address: SocketAddr,
        info: DeviceInfo,
        author: &str,
    ) -> Result<(), String> {
        let (width, height) = info.resolution.unwrap_or((1920, 1080));
        let projected = self.rectangles();
        let mut rect = projected
            .get(key)
            .copied()
            .unwrap_or_else(|| free_rect(&projected, width, height));
        rect.width = width;
        rect.height = height;
        let revision = self.next_revision(author)?;
        let invitation = self
            .records
            .get(key)
            .filter(|member| !member.removed)
            .map_or(revision.clock, |member| member.invitation);
        let record = Member {
            fingerprint: key.to_owned(),
            address,
            info,
            rect,
            removed: false,
            invitation,
            revision,
        };
        self.merge(record)?;
        Ok(())
    }

    pub(crate) fn refresh_profile(
        &mut self,
        key: &str,
        info: DeviceInfo,
        address: Option<SocketAddr>,
        author: &str,
    ) -> Result<bool, String> {
        let Some(mut record) = self
            .records
            .get(key)
            .cloned()
            .filter(|record| !record.removed)
        else {
            return Ok(false);
        };
        if record.info == info && address.is_none_or(|addr| addr == record.address) {
            return Ok(false);
        }
        // Keep the placed geometry stable during display changes. The measured
        // profile is refreshed independently and can be arranged on the canvas.
        record.info = info;
        if let Some(addr) = address {
            record.address = addr;
        }
        record.revision = self.next_revision(author)?;
        self.merge(record)
    }

    pub(crate) fn remove(&mut self, key: &str, author: &str) -> Result<bool, String> {
        let Some(mut record) = self
            .records
            .get(key)
            .cloned()
            .filter(|member| !member.removed)
        else {
            return Ok(false);
        };
        record.removed = true;
        record.revision = self.next_revision(author)?;
        self.merge(record)
    }

    pub(crate) fn move_screen(
        &mut self,
        key: &str,
        left: i32,
        top: i32,
        author: &str,
    ) -> Result<(), String> {
        let Some(mut record) = self
            .records
            .get(key)
            .cloned()
            .filter(|member| !member.removed)
        else {
            return Err("Screen is no longer in the workspace.".into());
        };
        let mut rects = self.rectangles();
        let mut rect = rects
            .remove(key)
            .ok_or("Screen has no workspace position.")?;
        rect.left = left;
        rect.top = top;
        if !rect.valid() || !fits(&rects, rect) {
            return Err("Screens must not overlap or share an ambiguous crossing edge.".into());
        }
        if !rects.is_empty()
            && !rects
                .values()
                .any(|other| rect.connection(*other).is_some())
        {
            return Err("Drag the screen against an edge of another screen.".into());
        }
        record.rect = rect;
        record.revision = self.next_revision(author)?;
        self.merge(record)?;
        Ok(())
    }

    /// Concurrent offline edits use a deterministic revision order. A losing
    /// overlapping screen is relocated to a free edge on every replica.
    pub(crate) fn rectangles(&self) -> BTreeMap<String, WorkspaceRect> {
        let mut members: Vec<_> = self.members().filter(|record| !record.removed).collect();
        members.sort_by(|a, b| {
            b.revision
                .cmp(&a.revision)
                .then_with(|| a.fingerprint.cmp(&b.fingerprint))
        });
        let mut rects = BTreeMap::new();
        for record in members {
            let rect = if fits(&rects, record.rect) {
                record.rect
            } else {
                free_rect(&rects, record.rect.width, record.rect.height)
            };
            rects.insert(record.fingerprint.clone(), rect);
        }
        rects
    }
}

impl Member {
    pub(crate) fn author(&self) -> &str {
        &self.revision.author
    }
    fn valid(&self) -> bool {
        let key = |value: &str| {
            value.len() == 95
                && value.split(':').all(|part| {
                    part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        };
        key(&self.fingerprint)
            && key(&self.revision.author)
            && self.invitation > 0
            && self.invitation <= self.revision.clock
            && self.revision.clock > 0
            && self.revision.clock < i64::MAX as u64
            && self.address.is_ipv4()
            && !self.address.ip().is_unspecified()
            && !self.address.ip().is_multicast()
            && self.address.port() > 0
            && self
                .info
                .resolution
                .is_none_or(|(w, h)| (1..=32768).contains(&w) && (1..=32768).contains(&h))
            && self.rect.valid()
            && [
                self.info.os.as_str(),
                self.info.hostname.as_str(),
                self.info.username.as_str(),
            ]
            .iter()
            .all(|value| value.chars().count() <= 64 && !value.chars().any(char::is_control))
    }
}

fn fits(rects: &BTreeMap<String, WorkspaceRect>, candidate: WorkspaceRect) -> bool {
    if rects.values().any(|other| candidate.overlaps(*other)) {
        return false;
    }
    let edges = [
        Position::Left,
        Position::Right,
        Position::Top,
        Position::Bottom,
    ];
    for edge in edges {
        if rects
            .values()
            .filter(|other| {
                candidate
                    .connection(**other)
                    .is_some_and(|(side, _)| side == edge)
            })
            .count()
            > 1
        {
            return false;
        }
    }
    // A local input backend has one barrier per screen edge.
    for existing in rects.values() {
        if let Some((side, _)) = existing.connection(candidate) {
            if rects.values().any(|other| {
                existing
                    .connection(*other)
                    .is_some_and(|(edge, _)| edge == side)
            }) {
                return false;
            }
        }
    }
    true
}

fn free_rect(rects: &BTreeMap<String, WorkspaceRect>, width: u32, height: u32) -> WorkspaceRect {
    if rects.is_empty() {
        return WorkspaceRect {
            left: 0,
            top: 0,
            width,
            height,
        };
    }
    for other in rects.values() {
        for (left, top) in [
            (other.right(), other.top),
            (other.left - width as i32, other.top),
            (other.left, other.bottom()),
            (other.left, other.top - height as i32),
        ] {
            let candidate = WorkspaceRect {
                left,
                top,
                width,
                height,
            };
            if candidate.valid() && fits(rects, candidate) {
                return candidate;
            }
        }
    }
    WorkspaceRect {
        left: rects.values().map(|rect| rect.right()).max().unwrap_or(0) + 64,
        top: 0,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(n: u8) -> String {
        std::iter::repeat_n(format!("{n:02x}"), 32)
            .collect::<Vec<_>>()
            .join(":")
    }
    fn info() -> DeviceInfo {
        DeviceInfo {
            os: "linux".into(),
            hostname: "test".into(),
            username: "user".into(),
            resolution: Some((1920, 1080)),
        }
    }
    #[test]
    fn third_member_and_movement_converge_without_ambiguous_edges() {
        let a = key(1);
        let b = key(2);
        let c = key(3);
        let addr = |n: u8| format!("192.168.1.{n}:4242").parse().unwrap();
        let mut one = Workspace::default();
        one.pair(&a, addr(1), info(), &b, addr(2), info(), true)
            .unwrap();
        let mut two = one.clone();
        two.pair(&b, addr(2), info(), &c, addr(3), info(), true)
            .unwrap();
        for record in two.members().cloned().collect::<Vec<_>>() {
            one.merge(record).unwrap();
        }
        assert_eq!(one.rectangles(), two.rectangles());
        let r = one.rectangles();
        assert_eq!(r[&a].connection(r[&b]).unwrap().0, Position::Right);
        one.move_screen(&c, r[&a].left, r[&a].top - 1080, &a)
            .unwrap();
        for record in one.members().cloned().collect::<Vec<_>>() {
            two.merge(record).unwrap();
        }
        let r = two.rectangles();
        assert_eq!(r[&a].connection(r[&c]).unwrap().0, Position::Top);
        let mut stale = one.clone();
        assert!(two.remove(&c, &b).unwrap());
        for record in two.members().cloned().collect::<Vec<_>>() {
            one.merge(record).unwrap();
        }
        assert!(!one.rectangles().contains_key(&c));
        // An offline peer can have a higher layout revision without re-inviting C.
        let c_rect = stale.rectangles()[&c];
        stale
            .move_screen(&c, c_rect.left - 1, c_rect.top, &a)
            .unwrap();
        stale.move_screen(&c, c_rect.left, c_rect.top, &a).unwrap();
        one.merge(stale.member(&c).unwrap().clone()).unwrap();
        assert!(one.member(&c).unwrap().removed);
    }
}
