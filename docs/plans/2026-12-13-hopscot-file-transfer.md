# Hopscot File Transfer Implementation Plan

> Implement in the `core/file-transfer` worktree in small, independently testable steps.

**Goal** — Send files or a folder between two code-paired Hopscot peers, starting with the Windows ↔ KDE CLI workflow.

**Architecture** — The receiving daemon accepts a bounded metadata offer and asks for explicit user approval. After acceptance, the sender streams file bodies over a separate HTTPS connection pinned to the receiving peer. Both directions authenticate with the existing Hopscot pairing certificates. Input and clipboard keep their current DTLS paths. Only a lightweight listener runs while receiving is enabled. Transfer work starts after acceptance.

**Tech stack** — The existing Tokio, rustls, certificate helpers, IPC and CLI. Evaluate Hyper with streaming bodies and tokio-rustls against the current lockfile. Keep storage and offer state in Hopscot. Use the LocalSend v2.2 offer/accept/upload sequence as a reference.

**Base** — `352c9c5` (`core/clipboard`). Antigravity’s GUI and deployment work uses its own branch.

---

## Scope and approval

- v1 communicates with paired Hopscot devices. Stock LocalSend interop, discovery, relays, resume, compression and auto-accept are outside v1.
- Propose listening on TCP at the configured Hopscot input port number (default 4242). UDP remains the input transport. The TCP listener is explicitly enabled. Windows may need a scoped inbound TCP rule on the test network.
- The user approved the separate HTTPS wire protocol on the configured TCP port. The local test fixture binds only to loopback.
- Start with one accepted incoming transfer and one outgoing transfer per daemon. Run the CLI first. Add only local IPC contracts for future GUI wiring.
- Candidate resource limits for validation: 4,096 entries, 256 KiB encoded metadata, 64 KiB streaming buffers, a short offer expiry, and one active upload body per receiving transfer. Cap actual byte counts using accepted metadata. Test limits before finalizing values.

## 1. Model offers and portable relative paths

**Create** `src/file_transfer/mod.rs` and `src/file_transfer/manifest.rs`. **Modify** `src/lib.rs`.

1. Define the offer metadata with relative paths, entry types and declared byte counts. Keep absolute local source paths on the sender.
2. Add focused tests for path portability, duplicate or case-colliding entries, file/directory conflicts, metadata limits, and total-size overflow. Reject symlinks, reparse points, special files, parent components, absolute or drive paths, Windows reserved names, trailing dots/spaces and alternate-stream separators.
3. Implement bounded folder scanning and checked length totals. Preserve empty directories. Ensure work happens off the input task, and recheck an opened file before streaming so a source change fails the transfer instead of silently sending unexpected bytes.
4. Run `cargo test --locked --no-default-features -p hopscot --lib file_transfer::manifest`. Expect all manifest tests to pass.

## 2. Stage and publish accepted data

**Create** `src/file_transfer/storage.rs`. Reuse `tempfile`.

1. Test that truncated, oversized, cancelled, interrupted or duplicate uploads leave no completed output and preserve any existing destination.
2. Create private, sibling staging paths within the confirmed destination volume. Stream each accepted file to its staged path. Enforce the exact manifest byte count, including early EOF and excess bytes.
3. Publish only complete outputs using a no-overwrite operation. Cover file and folder collisions on Windows and Linux. Clean staging files on declined, expired, cancelled and failed transfers. A final receipt should reflect disk completion.
4. Run `cargo test --locked --no-default-features -p hopscot --lib file_transfer::storage`. Expect staging and collision tests to pass.

## 3. Add the authenticated transfer service

**Create** `src/file_transfer/http.rs` and `src/file_transfer/session.rs`. **Modify** `Cargo.toml`, `Cargo.lock`, `src/crypto.rs` and `src/service.rs` as needed.

1. Add loopback TLS tests before wiring the service. Test unauthenticated clients, a trusted certificate for the wrong selected peer, revoked authorization, and expired, reused or wrong-peer transfer IDs.
2. Stream HTTPS using established Rust libraries and the existing certificate identity. The client pins the exact selected peer. The server verifies the client certificate and checks that the fingerprint still represents a code-paired, authorized peer on offer, acceptance and upload. Preserve TLS proof-of-possession verification. Keep certificate and trust checks scoped to transfers.
3. Provide bounded offer, status, upload, and cancel operations. Issue opaque short-lived transfer IDs bound to the paired client certificate. A body upload requires an accepted offer, a matching entry, and the same peer and transfer ID. Accept and decline come from local IPC. Neither a remote offer nor a filename opens a local destination.
4. Send progress events at a bounded rate. Cancel a stalled upload, reap expired offers, and stop work on daemon shutdown. Ensure blocking file work and network data do not run on the input event loop.
5. Run `cargo test --locked --no-default-features -p hopscot --lib file_transfer`. Expect all transfer tests to pass. Verify an existing older daemon can still pair and share input.

## 4. Expose and test the CLI

**Modify** `lan-mouse-ipc/src/lib.rs`, `lan-mouse-cli/src/lib.rs`, `src/service.rs`, and the existing frontend event matches for compatibility. Document the CLI in `docs/testing/file-transfer.md`.

1. Add a backward-compatible transfer capability advertisement and local requests for send, list offers, accept to a destination, decline and cancel. Emit explicit state changes and progress without exposing file contents, tokens, or absolute source paths.
2. Make duplicate accepts and cancels idempotent. Keep legacy capture, pairing and clipboard commands working with or without transfer enabled.
3. Build the core on Windows and KDE. Use two paired test machines to send one file, a nested folder with an empty directory, and a large file while crossing and typing. Check checksums on completed files, cancellation from either side, interrupted Wi-Fi, destination collisions, insufficient disk space, and bounded memory and CPU. Inspect actual received files and cleanup paths.
4. Give Antigravity the finished IPC contract for the tray flow. Ship the GUI wiring separately after CLI acceptance.

Sources: [LocalSend v2.2 protocol](https://github.com/localsend/protocol), [LocalSend Rust core](https://github.com/localsend/localsend/tree/main/packages/core).
