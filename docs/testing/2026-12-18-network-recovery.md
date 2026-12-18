# Network recovery development checks (2026-12-18)

Release target `v0.11.1`, developed from `4ed616a` (`dev`). Automated tests ran on the Arch Linux development laptop. The Windows daemon was cross-checked for x86_64 Windows GNU. Integration tests used separate temporary local daemon profiles and dummy input backends.

| Command | Result |
| --- | --- |
| `cargo test --locked --no-default-features --features libei_capture,libei_emulation,rdp_emulation --workspace` | 88 passed, 0 failed, 1 KDE clipboard hardware test ignored |
| `cargo test --locked --manifest-path hopscot-ui/Cargo.toml` | 33 passed, 0 failed |
| `cargo check --locked --target x86_64-pc-windows-gnu --no-default-features` | Passed |
| `cargo test --locked --no-default-features --features libei_capture,libei_emulation,rdp_emulation --test file_transfer_acceptance saved_layout_retries_when_peer_returns` | Passed, layout retried automatically after restoring the receiving input port |
| `git diff --check` | Passed |
| `cargo fmt --check` | Existing formatting differences remain in the repository, including untouched build and display modules |

Regression coverage includes retaining configured IP addresses across discovery updates, rejecting another authorized certificate in place of the expected paired identity, authenticated file transfer fallback without duplicate offers, and automatic arrangement retry after an unreachable peer returns. A previously flaky transfer test helper was corrected to identify its current outgoing job instead of selecting the first sorted transfer ID from history.

## Hardware validation reserved for manual testing

- Pair from fresh installations over an isolated direct cable with working IPv4 link-local addresses, then repeat with only Wi-Fi available.
- With both network paths present, verify local idle connection preference, unplug Ethernet while controlling the peer, and reconnect. Repeat with Wi-Fi removed while a cable remains available.
- Disconnect all links during remote control with a modifier and mouse button held. Check the local cursor returns, the receiver releases both inputs, and reconnecting does not automatically recapture input.
- Disable the receiver, restart or sleep the peer, change its IP, and verify reconnection preserves pairing.
- Transfer small files and folders both ways. Interrupt an upload and retry, then verify the final files and absence of incomplete published data.
- Test screen arrangement edits while offline and both directions after reconnecting. Concurrent conflicting edits and persistent retry after daemon restart remain unverified.

No OS-level network settings were modified by Hopscot. A direct link depends on usable addresses and firewall policy. The new route preference is IPv4 link-local; static wired addresses share the ordinary candidate fallback. Byte-level transfer resume would require a separate protocol extension and is not implemented in this release.
