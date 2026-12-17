# File transfer candidate handoff

Worktree: `~/Documents/projects/hopscot-file-transfer`. Branch: `core/file-transfer`, based on clipboard core `352c9c5`. The clipboard GUI work is on a separate branch.

## Current implementation

- `src/file_transfer/manifest.rs` scans and validates bounded manifests and reopens source files without following symlinks or reparse points.
- `storage.rs` stages incoming data in a private destination-volume directory. Linux and Windows use a no-replace rename to publish completed transfers.
- `tls.rs` uses mutual TLS 1.3 with the existing pairing certificates. Sender pins the recipient fingerprint. Receiver admits currently authorized, code-paired peers.
- `mod.rs` and `http.rs` manage offer, local accept or decline, ordered streaming, progress, cancellation and expiry. The receiver opens TCP only when enabled. No daemon in the live desktop test pair has been replaced.
- Local IPC exposes `FrontendCapabilities.file_transfer`, `FrontendRequest::FileTransfer(TransferCommand)` and a targeted `FrontendEvent::FileTransfer` reply. The two existing frontends ignore replies they did not request. GUI controls are still pending.

## CLI test

Use two matching candidates and code-pair the devices first. Pass the other device's certificate fingerprint, as shown by `hopscot cli fingerprint` on the other laptop. Use its LAN IP and configured Hopscot port.

```sh
# Receiver
hopscot cli transfer enable <existing-receive-directory>
hopscot cli transfer status
hopscot cli transfer list
hopscot cli transfer accept <incoming-id>

# Sender
hopscot cli transfer send <receiver-fingerprint> <receiver-IP:4242> <file-or-folder>
hopscot cli transfer list

# Either side, using the ID shown on that side
hopscot cli transfer cancel <id>
# Receiver can also run transfer decline <incoming-id> or transfer disable.
```

Add a scoped inbound TCP rule for the test only if the receiving host's firewall requires one. Receiving uses TCP at the existing input port *number*. UDP 4242 is still used for input and clipboard. A port change stops the transfer listener. Re-enable receiving after the port change.

## Verification commands

```sh
cargo test --locked --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation,gtk_crossing_overlay -p hopscot --lib
cargo test --locked -p lan-mouse-cli -p lan-mouse-ipc
cargo check --locked --target x86_64-pc-windows-gnu --no-default-features -p hopscot
```

Next physical test: Windows ↔ KDE in both directions with one file, a nested folder including an empty subdirectory, and a large file while sharing mouse and keyboard. Check the received bytes, wrong-certificate refusal, cancel from each side, existing-name collisions, disk-full handling, and cleanup after Wi-Fi loss. Measure CPU, memory and input responsiveness while transferring. Avoid relying on results from a single OS to establish Windows filesystem or firewall behavior.

Known scope limits: IPv4, direct peer access, one accepted incoming and one outgoing job per daemon, no resume, and no LocalSend interoperability. Single roots retain their names. Multi-root transfers are published in one new folder.

## 2026-12-17 recipient eligibility check

GUI tested and deployed at `c095619`. KDE Wayland on Arch Linux and a Windows
ThinkPad on the same LAN used the existing one-time-code pairing. Both daemons
returned a verified recipient identity through `GetClipboardTrust` with
`alive=false`.

Using each laptop's local IPC, each sender offered a 40-byte text file while
input stayed local. Each receiver reported an incoming offer, accepted it, and
published bytes identical to the source. With Windows receiving disabled, KDE
reported `transfer port timed out`. Restoring the original receive directory
and listener let the retry complete. The Windows daemon needed a restart with
its existing binary after its installed CLI timed out waiting for IPC. The
pairing configuration checksum matched before and after the restart.
The installed GUIs showed the recipient address without a reachability label.
The KDE Send view displayed the timeout inline. The Windows view displayed a
completed receive in transfer history. The two-way test drove Send and Accept
through IPC.

| Check | Command | Result |
| --- | --- | --- |
| GUI tests | `CARGO_BUILD_JOBS=4 cargo test --locked --offline --manifest-path hopscot-ui/Cargo.toml` | 32 passed, including the false-liveness and late-reply regressions |
| Daemon acceptance | `CARGO_BUILD_JOBS=3 cargo test --locked --offline --no-default-features --features libei_capture,libei_emulation,rdp_emulation -p hopscot --test file_transfer_acceptance` | 4 passed outside the sandbox |
| Transfer unit tests | `CARGO_BUILD_JOBS=3 cargo test --locked --offline --no-default-features --features libei_capture,libei_emulation,rdp_emulation -p hopscot --lib file_transfer` | 18 passed, 1 failed. The cancellation fixture takes the first row of an ID-sorted list and can use the previous send's ID on the second attempt. |
| KDE GUI release | `CARGO_BUILD_JOBS=3 cargo build --locked --offline --release --manifest-path hopscot-ui/Cargo.toml` | Built successfully |
| Windows GUI release | `CARGO_BUILD_JOBS=2 cargo build --locked --offline --release --manifest-path hopscot-ui/Cargo.toml --target x86_64-pc-windows-gnu --target-dir target-windows` | Built successfully, with an existing unused `start` warning in the file picker |
