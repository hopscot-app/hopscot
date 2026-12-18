# 03 — Paired identity, shared workspace and replication (P0)

## Evidence and architecture

Code pairing persists trust/client state in `Service::persist_pairing`, then adds workspace membership after final confirmation. An interruption between those operations may leave durable trust without a membership record. Workspace reconciliation separately derives clients, authorized keys, capture barriers and configuration. Clipboard trust, file targets and crossing policy re-derive paired identity from explicit fingerprint or legacy address lookup. This is a high-leverage module because every paired action relies on its result.

## Files

`src/service.rs` persist_pairing, resolve_paired_peer, resolve_client_by_fingerprint, clipboard_trust; `src/service_workspace.rs` add_workspace_pair, restore_workspace, apply_workspace_state, receive_workspace_record, replicate_workspace, finish_workspace_layouts; `src/config.rs` save_pairing, save_workspace_state, forget_pairing; `src/client.rs`; `src/workspace.rs`; `src/design_sync.rs`; `tests/file_transfer_acceptance.rs`; `hopscot-ui/src/workspace_preview/map.rs`.

## Steps

1. Document identity invariants: code pairing establishes exact cert identity; DNS-SD addresses are hints; any current member can invite and remove globally (previously approved); removal wins over stale edits from the same invitation; only explicit re-invitation restores revoked trust. Keep manual legacy peers supported. Distinguish address identity, configured sharing and adjacency.
2. Inventory writes and readers of authorized keys, clipboard_pairings and workspace records. Concentrate trust reconciliation in the existing module. Migrate legacy address mapping once; use fingerprint where known; reject ambiguous legacy matches. Avoid an extra facade or public interface for one caller.
3. Resolve the local durability gap. Decide how an authenticated pairing becomes a durable workspace member and how partial completion recovers safely after restart. Persist a coherent state before publishing it in memory or transport. Do not infer unknown remote consent or trust from discovery. Preserve user config, exact pinning, file and clipboard policy. Explicitly document each failure point.
4. Concentrate workspace acknowledgement, retry and pending state in the existing replication module where locality improves. Track revisions across reconnect and restart, actual acknowledgement and global removal. Keep deterministic placement, one barrier per local edge, update from any member and no manual Sync requirement. Keep backward-compatible IPC paths unless an approved change is required.
5. Regression-test the real mutation seam and existing three-daemon scenario: invite by A or B, all three authenticated, layout Apply from B/C, offline member receives updates, remove while offline, stale edits rejected, explicit re-invite, interrupted save/restart, conflicting IPs and simultaneous edits. Verify independent local sharing preferences.

## Acceptance

Run matching root workspace tests and GUI tests. Add focused regressions for persistence and identity cases that existing cases miss; run existing `three_computer_workspace_invites_moves_and_revokes_everywhere` and `saved_layout_retries_when_peer_returns`. On actual laptops (third computer if available), verify all device resolutions, per-edge crossings, layout convergence, removal and reconnection. Report blocked hardware separately. No protocol/crypto changes without approval.

## Implementation progress

- ClientManager now resolves a single map of verified code-paired identities. Explicit fingerprints take precedence over legacy address matches; ambiguous routes and duplicate identities are rejected. Clipboard UI, workspace, file recipient and profile lookup use the same result. Discovery remains a route hint.
- A pairing updates exactly the chosen client record and rejects duplicate/ambiguous records rather than rewriting clients that happen to share the same address fields.
- An explicit, locally saved code pairing missing its workspace record is recovered only after an authenticated DeviceInfo response from the peer, proving both daemons recognize the pairing. Skip active pairing, existing member records and local revocation. Tombstoned members are never revived by this recovery path.
- All surviving members can deliver the removed target's own tombstone even if the original removal author is offline. Existing authorization checks and restricted record delivery remain.
- Regression: two local daemon processes, restart one with its workspace record deliberately removed from the temporary paired config; membership recovered and persisted. Three-daemon scenario now also removes an offline device, stops the original remover and verifies the surviving member delivers revocation after restart. Both focused scenarios passed. Scoped root workspace run: 94 passed, 1 ignored, 0 failed, including all eight acceptance tests; the updated offline-author scenario was run separately afterward.
- Remaining: physical three-device validation, monitor-resolution changes and concurrent layouts in the desktop. The existing replication bookkeeping remains in the daemon/workspace module because moving fields alone would not deepen its behavior.
