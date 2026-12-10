# Hopscot A–D implementation candidate

Status: **candidate build; physical two-machine checks pending**

## Included

- Proportional edge entry sends a Q0.16 fraction only after the peer advertises the capability. Older peers stay on the original `Enter(Position)` handshake.
- Windows capture and Wayland/libei capture compute the source fraction. Windows virtual-screen and libei absolute-pointer backends apply the landing coordinate with a 10-pixel corner margin when the available extent permits.
- Per-peer offset persists in `config.toml`, is exposed in GTK, and can be adjusted by dragging a peer to an edge in the screen arrangement canvas. The editor previews the snap as you drag and applies the position and offset on release. The signed range is `-1..=1`; zero aligns centers; positive shifts the peer down/right.
- GTK emits a short click-through edge flash on Wayland compositors that support layer shell. Unsupported compositors receive an in-app toast. Windows displays a short, click-through, no-activate edge flash at both ends of the handoff.
- PAKE work is design review only. Manual certificate fingerprint authorization remains the pairing flow.

## Build commands

Linux/KDE candidate:

```sh
cargo build --release --locked --no-default-features --features gtk_crossing_overlay,libei_capture,libei_emulation,rdp_emulation
```

The optional `gtk_crossing_overlay` Cargo feature dynamically links `gtk4-layer-shell` and its system library (`gtk4-layer-shell-0`). Without this feature or compositor support, the frontend falls back to an Adw toast. The KDE candidate archive was built on Arch Linux and requires compatible system GTK, libadwaita and GTK4 layer shell libraries.

Windows x86-64 candidate built from Linux with the GNU target:

```sh
cargo build --release --locked --target x86_64-pc-windows-gnu --no-default-features
```

This is a cross-compiled GNU candidate, not the project’s native Windows MSVC package. It has not been launched on Windows. Native Windows build instructions remain in `docs/testing/ANTIGRAVITY-WINDOWS.md`.

## Two-machine checklist

1. Run reciprocal Linux → Windows and Windows → Linux crossing with the capability enabled.
2. Verify top/middle/bottom and left/center/right arrivals across mismatched resolutions and display scaling. Set peer offsets to `-1`, `0`, and `1` and confirm the direction/sign.
3. Verify legacy-peer fallback by using a pre-capability build. It must complete the normal `Enter`/`Ack` path and continue forwarding input.
4. Verify keyboard, modifier, button and scroll release after repeated crossings, disconnection, disable/enable and use of the release chord.
5. On Windows, confirm the flash does not activate the window, take focus, or consume a click. Repeat while an elevated application has focus; existing UIPI/admin limitations still apply.
6. On KDE Plasma Wayland, confirm the flash is click-through and does not block input or induce a return bounce. Verify the toast fallback on an unsupported compositor if one is available.
7. Confirm the screen arrangement updates the daemon immediately, persists offset to `config.toml`, and survives restart.

No physical input, compositor, elevated-window or GUI interaction checks have been run for this candidate. Do not promote or merge it as a release until the checklist is completed on hardware.
