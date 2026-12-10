# Beamer UX Roadmap Implementation Plan

> **For Codex:** Apply the Rust patterns and async-patterns skills; keep each change small and reviewable.

**Goal:** Implement Hopscot roadmap Phases A–D on the existing Rust stack, then prepare Linux and Windows test-candidate builds.

**Architecture:** Preserve the existing capture → service → DTLS → emulation pipeline. Carry a normalized edge-entry coordinate through capture and a capability-negotiated protocol event; persist a signed peer alignment offset and expose it through GTK. Keep effects in a UI/overlay layer. Phase D pairing crypto stays blocked until its separate PAKE design review is approved.

**Tech Stack:** Rust, Tokio, existing `lan-mouse-proto`/IPC crates, GTK4, Win32 layered windows, libei/xdg-desktop-portal.

---

## Decisions and release boundaries

- Scope is roadmap Phases A–D. Phase E remains deferred.
- Proceed with implementation while physical Windows testing is unavailable.
- Produce test candidates only. Do not call them release-ready until reciprocal two-machine hardware checks pass.
- Default new peers to legacy `Enter(Position)`. Add a capability announcement and send `EnterAt` only after support is known; an old receiver skipping an unknown event would never ACK it.
- Arrangement offset is signed and normalized: `-1..=1`, zero aligns centers, and positive moves the peer toward bottom/right. Landing fraction is `source_fraction - offset`, clamped to corner clearance.
- Phase D may not alter pairing or wire crypto until the separate PAKE review and explicit approval.
- Preserve GPL notices and Beamer attribution for any adapted algorithm/design.

## Task 1: Carry source edge coordinates

**Files:** `input-capture/src/lib.rs`, `input-capture/src/windows/event_thread.rs`, `input-capture/src/windows/display_util.rs`, `input-capture/src/libei.rs`, `input-capture/src/layer_shell.rs`, `src/capture.rs`.

1. Extend capture begin metadata with a normalized coordinate along the actual activated edge segment.
2. Windows derives it from the clamped entry point and matching monitor rectangle; Wayland derives it from the activated barrier and cursor position.
3. Keep dummy/macOS/X11 paths compiling with explicit legacy/no-coordinate behavior until supported.
4. Add pure geometry checks for all four edges, reversed directions, clamping, and corner clearance.

## Task 2: Negotiate proportional-enter protocol safely

**Files:** `lan-mouse-proto/src/lib.rs`, `src/connect.rs`, `src/listen.rs`, `src/capture.rs`, `src/emulation.rs`.

1. Append new event identifiers; never renumber existing wire events.
2. Announce an `EnterAt` capability through an optional event understood by new peers and ignored by old peers.
3. Until the remote capability is observed, use the existing `Enter(Position)` handshake.
4. Preserve ACK/retry semantics; unknown-event fallback must not strand a crossing in `WaitingForAck`.
5. Add codec and compatibility checks, including old-peer/no-capability fallback and new-peer handshake ordering.

## Task 3: Land the pointer proportionally

**Files:** `input-emulation/src/lib.rs`, `input-emulation/src/windows.rs`, `input-emulation/src/libei.rs`, `input-emulation/src/xdg_desktop_portal.rs`, `src/emulation.rs`, `src/listen.rs`.

1. Carry the normalized coordinate and configured alignment offset to the receiving backend.
2. Windows maps it to the receiving virtual-screen edge and uses `SetCursorPos` before replaying subsequent relative motion.
3. Add libei absolute-pointer support only when the compositor exposes the interface and the destination region is known; otherwise retain relative behavior and report that limitation.
4. Check whether the RemoteDesktop portal has a usable stream/region for absolute motion before enabling that path.
5. Clamp away from perpendicular corners and make unsupported backends fall back without breaking input delivery.

## Task 4: Persist per-peer alignment offsets

**Files:** `src/config.rs`, `lan-mouse-ipc/src/lib.rs`, `src/service.rs`, `src/client.rs`, `lan-mouse-cli/src/lib.rs`.

1. Add a serde-defaulted signed normalized offset; existing config files load as zero.
2. Add IPC update/sync support and keep runtime client state, TOML save, and config reload consistent.
3. Add CLI read/update only if the existing CLI conventions need it for headless setup.
4. Reject non-finite/out-of-range values at the config/IPC boundary.

## Task 5: Add the GTK screen arrangement editor

**Files:** `lan-mouse-gtk/resources/window.ui`, `lan-mouse-gtk/src/window.rs`, new GTK arrangement component, `lan-mouse-gtk/src/client_row.rs`.

1. Draw the local screen and configured peers with `DrawingArea`; make peers draggable along their selected edge.
2. Convert drag position to the agreed normalized offset and send the existing frontend request path.
3. Keep the client list/dropdowns and keyboard-accessible controls synchronized.
4. Verify live changes update edge capture without restarting the daemon.

## Task 6: Add crossing and arrival feedback

**Files:** `lan-mouse-ipc/src/lib.rs`, `src/service.rs`, `lan-mouse-gtk/src/*`, Windows overlay module, Linux overlay module, `Cargo.toml` only if a platform dependency is required.

1. Emit bounded crossing metadata at enter/leave; UI events must never block capture, protocol ACKs, or input replay.
2. Windows uses a click-through, no-activate layered window with a short edge/arrival animation.
3. Wayland uses a transparent layer-shell surface with pointer passthrough; X11/unsupported compositors degrade cleanly.
4. Avoid focus changes and ensure overlay teardown on disable, disconnect, and app exit.

## Task 7: Review six-digit PAKE design before Phase D implementation

**Files:** create `docs/plans/2026-12-10-hopscot-pairing-pake-review.md` after researching maintained implementations and the existing DTLS certificate flow.

1. Specify threat model, one-minute/one-use code lifetime, rate limits, transcript binding to both certificate fingerprints, key confirmation, and protocol-version behavior.
2. Compare established PAKE implementations, their audit/version status, and integration constraints; do not implement cryptographic primitives locally.
3. Present the proposed wire flow and fallback/upgrade behavior for explicit user approval.
4. Only after approval, implement Phase D pairing UI/CLI and automatic mutual fingerprint pinning. Until then, retain manual fingerprint pairing.

## Task 8: Build test-candidate artifacts

**Files:** existing `scripts/build-windows.ps1`, `scripts/install-windows.ps1`, `scripts/install-linux.sh`, packaging docs as needed.

1. Build the KDE/Linux release with the documented feature set and produce the existing Linux archive/package formats.
2. Produce an x86-64 Windows test candidate; use a native Windows build if cross-compilation cannot faithfully link the required MSVC components.
3. Include commit/build metadata and the reciprocal hardware checklist.
4. Mark Windows-to-Linux, proportional landing, editor live reload, animations, and pairing as hardware-pending until Rev runs the two-machine matrix.

## Completion gates

- Local format/build and focused protocol/geometry/config/UI checks pass for the supported targets.
- Linux and Windows test candidates are reproducible and identify the source commit.
- The user’s later hardware test covers reciprocal crossing, scaled/mismatched displays, keyboard/button release recovery, overlay click-through/focus, and legacy-peer fallback.
- Phase D cryptography remains unimplemented until the separate design is approved.
