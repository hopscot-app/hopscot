# 02 — Input handoff and recovery lifecycle (P0)

## Problem

Capture, outgoing DTLS, entry acknowledgement, held-input state and incoming emulation cleanup span multiple asynchronous modules. Earlier one-way cursor behavior was reported; exact original cause was unconfirmed. v0.11.2 adds backend errors, shortcut recording and capture cleanup. It still needs real-device verification.

## Files and scope

- `src/capture.rs`: do_capture_session, handle_capture_event, release_capture_at, ack deadline and active client.
- `src/connect.rs`: connect_to_handle, ping_pong, receive_loop, disconnect.
- `src/emulation.rs`: incoming sessions, heartbeat and enter_at.
- `src/service.rs`: backend status, activation and capture/emulation events.
- `input-capture/src/lib.rs`, `input-emulation/src/lib.rs`, Windows and libei adapters, `hopscot-ui/src/main.rs` Diagnostics.

## Steps

1. Trace all transitions from idle/local → barrier → awaiting ACK → remote control → local, including backend start failures. Enumerate release triggers and who owns actual capture and held-key/button cleanup. Preserve emergency chord and user-defined chord.
2. Deepen the existing capture lifecycle module where duplicate transition knowledge is observed. Make deadline, current peer and release obligations consistent. Reuse existing transport and OS adapters. Reject late ACKs and events from ended sessions. Never automatically recapture after reconnect. Avoid rewriting session wire logic.
3. Exercise deterministic sequences through the existing seam: ACK arrives, ACK times out, disconnect before/after ACK, capture backend stops, peer changes address, manual release, repeated release. Check outgoing connection and local cursor cleanup, no abandoned timers, held buttons and modifiers released by receiver watchdog.
4. Improve actionable diagnostics where backend permission/privilege errors are already surfaced. Retain Windows elevated-mode semantics and Wayland permission handling. No unsupported claims about UAC or secure desktop.

## Acceptance

Run scoped Linux tests and Windows build/test commands in README/AGENTS. Capture/emulation dummy tests must cover late ACK and loss without user movement. Real laptop matrix: two-way crossing Linux↔Windows and Windows↔Windows, hold key and mouse then remove Wi-Fi/cable, measure return, peer process exit, sleep/wake, permission revoked, monitor disconnect, Windows elevated window and re-enable. Confirm cursor visibility, no held keys/buttons, and local control after every failure. Keep current emergency shortcut as fallback; test custom and default shortcuts.
