# Antigravity handoff for Hopscot desktop sync

## Checkout and user intent

- Repository is `/home/rev/Documents/projects/hopscot`. Read `AGENTS.md` before editing.
- Current task branch is `design/file-offer-modal-polish`, based on `8bbcc0439c94cff428ee1ec68fa5f2bd3ee9a423` from `origin/feature/tray-file-sharing`.
- The KDE Wayland laptop and Windows Rupesh-ThinkPad were deployed with GUI and daemon build `8bbcc04` before this task. The user has since been doing their own pairing and transfer tests. Preserve their current configs, certificates, pairings, portal tokens, and receive directories during any upgrade.
- The user asked for three changes. Polish the incoming file-offer modal, mirror screen arrangement changes in both directions, and fix Shared crossing animation sync.
- The user explicitly approved a wire-format extension over the existing authenticated connection for bidirectional arrangement sync. Reuse existing DTLS certificates and trust. Keep the crossing preset’s existing host ownership and mutual approval rules.
- The user reserved hands-on testing. Compile, validate the source, and report any controlled checks separately from desktop testing. Four unrelated, pre-existing ZIP archives in the checkout are untracked and should stay out of commits.

## Incoming file-offer modal

Commit `cd5148a` changes `hopscot-ui/src/main.rs` and `hopscot-ui/src/widgets.rs`. It has no daemon or IPC changes.

- Filename and total size sit in an inset panel. The sender is separate, and the pre-acceptance `0 B / total` progress line is gone.
- Review later sits on the left of one footer, with Decline and Accept aligned at the right. Decline transitions from neutral to red on hover using the existing button painter. The button retains the existing focus and press behavior.
- One pending offer is shown at a time. Its ID is retained in egui state while that offer is pending, and the actions are scoped to the specific offer ID. A newly arrived offer cannot swap the target of an in-progress click. Review later and dismissal still defer the currently pending offers to the Receive tab.
- The modal revision has not been installed on either laptop. `cargo build --locked --offline --manifest-path hopscot-ui/Cargo.toml` completed on KDE with no warnings. Visual checks for the footer row, hover color, dark mode, narrow windows, and multiple pending offers are still for the user.

## Screen arrangement sync

### Confirmed in source

- `hopscot-ui/src/workspace_preview/live.rs`, `apply_live_layout`, sends separate local IPC requests `UpdatePosition` and `UpdateOffset`. Its optimistic draft expects a local state echo within three seconds.
- `src/service.rs` handles those requests locally, writes local config, and broadcasts local frontend state. No peer placement message exists. `persist_pairing` assigns `Position::Right` to a new peer on both sides.
- `src/service.rs::update_pos` preserves existing capture lifecycle through `ClientManager::set_pos`, `deactivate_client`, and `activate_client`. Reuse that path to update barriers. It can displace another active client on the target edge through `activate_client`, so validate remotely requested edge conflicts before calling it.
- `src/service.rs::clipboard_trust` already resolves the unique code-paired fingerprint for a configured client and validates current authorization. The source map is `Config::clipboard_pairings()`. Reuse that resolution rather than parsing device names or accepting IP alone.
- `lan-mouse-ipc::Position::opposite()` flips edges. `hopscot-ui/src/arrangement.rs::Placement::center` scales the offset by half of the local screen's extent along the edge. For equal sizes the reciprocal offset is the negative. For exact visual mirroring of unequal displays, convert with the sender and receiver along-edge size ratio, then clamp to the existing representable range. Document the normalized fallback if no real monitor size is available. The UI's fallback display resolution is a placeholder and should not be used as measured data.

### Suggested implementation

1. Add one local IPC request containing handle, edge and offset for the arrangement Apply action. Keep the existing single-field requests for current callers. Add a capability or compatible fallback for an older daemon, since the GUI and service can be installed separately.
2. Add a small, versioned peer control frame on the existing authenticated DTLS input port. Use `src/connect.rs::connect` with a pin set containing only the selected paired fingerprint. On the inbound side, dispatch the control frame before `src/listen.rs::read_loop` emits an input connection event, just as the clipboard handshake is separated there. A short-lived control connection avoids requiring cursor crossing, input emulation readiness or clipboard sharing.
3. Resolve the inbound certificate to exactly one locally configured, still-authorized code-paired client. Validate bounds and finite offset. Apply the reciprocal layout through the service, persist it and broadcast the resulting state to the remote GUI. Acknowledge only once the service has accepted and saved the change. The receive path must never send a new placement commit for the same update.
4. Treat timeouts, older peers, disk errors and occupied edges as explicit sync outcomes. Provide a retry path even if the local draft already matches the saved layout. Make retry idempotent and make simultaneous edits converge or surface a conflict. Do not quietly claim both computers are in sync based on the local state echo.
5. For future fresh pairings, use complementary starting edges when free. Existing pairings should be repairable by Apply and should not require a config reset.

## Shared crossing animations

### Confirmed in source

- The screenshot is the existing Shared-mode pane. Its help says both computers approve sharing. There is no GUI action that saves the approval.
- `hopscot-ui/src/workspace_preview/live.rs` sends `SaveCrossingSettings`. `src/service.rs::save_crossing_settings` saves the local effect settings only. `src/config.rs::save_crossing_settings` does not write the existing `crossing_effect_sync` approval fields.
- `src/design_sync.rs::Policy::record_pairing` records roles by fingerprint. The laptop displaying the code owns Shared for that pairing. Its policy must include the follower fingerprint in `share_with`. The laptop entering the code must set `source` to the host fingerprint. Pairing itself clears old approvals.
- `Design::accepts_source` and `reply` require Shared mode, the correct paired role, an authorized fingerprint, and the approval. The old workflow is documented in `docs/plans/2026-12-12-windows-core-and-feature-discussion.md` under crossing effects.
- `design_sync::Link::heartbeat` currently runs after input Ping or Pong on an existing DTLS link. It does not establish a connection while the cursor stays local. `design_sync::local_settings` returns the local draft settings. A follower can render a received Shared preset via `Design::apply` while the GUI preview still displays the local preset, so the status and preview both need attention.

### Suggested implementation

1. Make Shared Apply for the selected paired device save local approval as well as effect settings. On the owner, authorize sharing with that follower. On the follower, select the verified owner as its source. Keep Individual local. Represent approval and transfer status separately so selecting Shared or saving a local slider never implies remote receipt.
2. Ensure a user can approve an already-saved Shared preset even without moving a slider. Preserve pairing role, authorization revocation, and existing one-source-at-a-time behavior. A follower’s effective read-only preview should reflect the latest received Shared preset while keeping its Individual preset available.
3. Run the existing bounded preset request/response independently from cursor crossing. Reuse the short-lived control connection for an approved follower fetch, or reuse the existing `0xd0` request and `0xd1` bounded response in a dedicated first-frame path. A remote peer must still approve before its preset can be fetched. Report waiting or unavailable separately from synced.
4. Verify later with a deliberately distinct effect and color, an Apply on each side, and the pointer staying home until the actual visual crossing check. Selecting Individual must restore the local effect.

## Verification and upgrade boundaries

Development build commands for the affected binaries:

```sh
cargo build --locked --offline --manifest-path hopscot-ui/Cargo.toml
cargo build --locked --offline --no-default-features --features libei_capture,libei_emulation,rdp_emulation
```

The last successful Windows cross-build used `x86_64-pc-windows-gnu`, GUI target directory `target-windows`, and daemon target directory `target/windows-daemon`. If upgrading both laptops after review, back up and replace only the appropriate binaries, relaunch in each existing desktop session, and leave application configuration in place. The previous reset script rotates pairing material and is unsuitable for this upgrade.

For the user's desktop check, start on the current paired setup. Move and Apply the peer on KDE with the cursor staying local, inspect the reciprocal placement on Windows, then reverse the test from Windows. Check horizontal and vertical edges, equal and unequal display sizes, offset signs, active and paused peers, an offline peer, and an occupied edge. Verify Shared effects separately from screen placement and confirm that the configured release shortcut still returns input. Neither sync fix was implemented during the modal pass.
