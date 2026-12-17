# Build and run Hopscot on Linux and Windows

For the Windows setup executable and the Linux curl installer, see [Install Hopscot](../README.md#install-hopscot). The instructions below cover the source build.

Use the consolidated `hopscot-dev` branch for development. The daemon and CLI
are built from the root workspace. The optional product GUI is a separate app
that connects to the local daemon.

## Linux with KDE Wayland

```sh
cargo build --locked --no-default-features --features libei_capture,libei_emulation,rdp_emulation --bin hopscot
./target/debug/hopscot daemon
```

Run in the graphical user session and accept the desktop's input-sharing
permission prompts. Run the CLI from a second terminal in that same session.

## Windows

In a Windows desktop session with Rust and the native build tools installed:

```powershell
cargo build --locked --no-default-features --bin hopscot
.\target\debug\hopscot.exe daemon
```

Keep that window open. The regular desktop is the first test target. Optional
elevation and operation on the secure desktop are separate test scenarios.

## Pair and test

Follow the [code pairing procedure](testing/code-pairing.md). The default input
port is UDP 4242 and pairing uses UDP 4243. Use a network that lets the two
machines reach each other. A private hotspot or direct LAN is useful when campus
Wi-Fi isolates devices. Keep the existing config directory and certificate when
updating a machine that is already paired.

Screen arrangement sync needs each peer to reach the other computer’s input
port, UDP 4242 by default. A pairing code can succeed through UDP 4243 while
layout sync is blocked. If the arrangement shows a local save and an unreachable
input port, check both inbound firewall rules on the trusted LAN and retry sync.

Set the other device on the physical edge where it sits, then try both directions.
The default release chord is **Left Ctrl + Left Shift + Left Alt + Left Super**.
To check disconnect recovery, cross to the other computer, hold a modifier and
a mouse button, and disconnect the LAN while the mouse is still. Verify that
the sender gets its cursor back and the receiver releases the held inputs. After
reconnecting, verify that control stays local until the next intentional crossing.
See [hardware validation](testing/hardware-2026-12-13.md) for the tested matrix and
[the roadmap](plans/2026-12-13-hopscot-product-roadmap.md) for open scenarios.

## Optional GUI

```sh
cargo run --locked --manifest-path hopscot-ui/Cargo.toml
```

Use the GUI to inspect or manage the running local daemon. For GUI development,
follow the [Antigravity handoff](ui/ANTIGRAVITY-HANDOFF.md).
