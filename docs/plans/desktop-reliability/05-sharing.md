# 05 — Clipboard, file transfers and shared send initiation (P1)

## Evidence

Transfer transport already authenticates TLS and requires receiver acceptance. Earlier fix removed input Pong liveness from Send eligibility. GUI and tray resolve recipient identity/address in different paths; tray rechecks exact address from its previously selected recipient, which can reject a valid peer whose address changes. FileTransfer replies are scoped to the requesting IPC client, with unsolicited progress through TransferUpdated. Preserve that distinction.

## Implementation

1. Read `hopscot-ui/src/file_transfer.rs`, `file_transfer/view.rs`, `workspace_preview/live.rs`, `tray.rs::submit_tray_send`, `src/service.rs::resolve_paired_peer`, `src/file_transfer/{mod,http,manifest,storage}.rs`, `src/clipboard/mod.rs` and platform adapters. Reuse paired identity from 03.
2. Deepen the send initiation module so GUI and tray use the same receiver resolution, eligibility and outcome semantics. One recipient per operation, multiple files or folder path. Address change should re-resolve the same verified identity safely. Do not rely on cursor state or add unauthenticated addresses. Preserve actual connection errors and retry.
3. Ensure file offer modal, accept/decline/review later, progress and notifications remain correct. Preserve tray ADR, scoped IPC replies, native pickers, existing file manifest validation, atomic no-replace publication and bounded streaming. Verify failure does not discard queued files or publish partial data.
4. Review clipboard messaging, echo suppression, consent/sharing defaults and size limit, rapid consecutive copies and pause/reconnect. Verify clean configuration and code-pair identity, including changed IP. Avoid clipboard history or extra protocols.
5. Regression-test observed failures with real interface or loopback. File cancel/decline must remain safe even if completion races. Address any reproducible unknown-transfer race; inspect existing tests first.

## Acceptance

Run relevant daemon/GUI/acceptance tests. Physical test with cursor staying on home displays: disposable text and folders both directions from GUI and tray, accept, verify bytes, decline, cancel, disabled receiver, interrupted upload retry, filename conflicts, low disk space/permission error, large transfer and memory usage. Confirm clipboard text, Unicode and no duplicate paste both ways. Byte-level resume is a separate optional extension. Record limitations honestly.

## Implementation progress

- Daemon now uses the same unique code-paired identity resolution for GUI, tray and CLI sends, using current verified addresses with explicit supplied address as fallback. Incompatible IPv6/zero-port discovered candidates no longer invalidate a valid IPv4 send. Transfer TLS and offer/accept flow remain unchanged.
- Native tray preserves the explicit fingerprint selected before the file picker opens and uses the daemon's current route, even if the address or local handle changes. Legacy configurations without a fingerprint retain the address/handle verification flow. The GUI will not use a cached verified fingerprint that differs from the selected device's explicit identity.
- Eight daemon acceptance tests passed. The end-to-end file-transfer regression now deliberately passes a stale port and verifies authenticated delivery and SHA-256 contents over the actual paired route; focused test passed. Desktop tests passed (34 total).
- Pending: real both-direction clipboard/file tests, native tray picker, failure/decline UI, large payload performance and one-click restoration of paths after asynchronous failure. The existing retry path remains available by reselecting source files.
