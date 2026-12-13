# Hopscot UI

This is the product GUI binary, separate from the interactive component gallery.
It connects to the existing Hopscot service through `lan-mouse-ipc`; input
capture, networking, pairing, and platform emulation remain in the service.

The first UI slice provides device listing and activation, peer layout editing,
temporary-code pairing, local port/fingerprint settings, and authorized-device
management. The gallery remains a separate preview app.

## Run

From this directory:

```sh
cargo run
```

The UI retries the local IPC connection while the Hopscot service starts. On
Linux the process needs the user's `XDG_RUNTIME_DIR`; on Windows it connects to
the existing loopback IPC listener.

Use the service built from the same checkout for alignment offsets and pairing
codes and manual device entry. The UI queries support over local IPC. Older services still provide device
status, sharing controls, and basic edge placement.

Under **Devices → Add device**, use a pairing code or expand **Add by hostname
or IP**. Manual entries start with sharing disabled. Use **Settings → Trust by
fingerprint** after checking the other computer’s fingerprint.

## Visual source

The reusable theme, fonts, logo rendering, and widgets are adapted from ytm-rs.
See [UPSTREAM.md](UPSTREAM.md) and the retained license files for attribution.

## Appearance and crossing settings

Settings includes light and dark appearances and a session control for reducing
interface motion. The crossing preset editor prepares separate Shared and
Individual drafts and copies TOML for the daemon configuration. Merge only its
`crossing_effects` tables into the current config to apply the draft. The editor
does not read or save the daemon's config directly. Pairing and device changes
use the normal local IPC connection.

Closing the GUI releases its window and renderer. The daemon continues running
if it was started independently. The native tray companion is planned separately.
