# Build and run Hopscot on Linux and Windows

For the Windows setup executable and the Linux curl installer, see [Install Hopscot](../README.md#install-hopscot). The instructions below cover the source build.

Use the consolidated `dev` branch for development. The daemon and CLI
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

Use matching updated Hopscot builds on every computer for the new pairing exchange.
Any member can invite another computer using the pairing code. All members gain
mutual trust, so only invite computers you intend to share the workspace with.
Removing a member revokes its trust and removes its screen from the shared layout.

Drag a screen to an adjacent edge and click Apply. The workspace saves the
arrangement locally and distributes it over the authenticated input port (UDP
4242 by default). Offline members receive updates when they reconnect. If updates
remain pending, check inbound firewall rules on the trusted LAN.

Set the other device on the physical edge where it sits, then try both directions.
The default release chord is **Left Ctrl + Left Shift + Left Alt + Left Super**.
Use Diagnostics → Input recovery → Change shortcut to record and save a custom
chord. The default emergency chord remains available. Diagnostics also exposes
capture and receiving backend errors. For GUI-launched daemons, `daemon.log` and
`daemon.previous.log` are stored in the GUI preferences directory (`~/.config/hopscot`
on Linux and `%LOCALAPPDATA%\hopscot` on Windows).
To check disconnect recovery, cross to the other computer, hold a modifier and
a mouse button, and disconnect the LAN while the mouse is still. Verify that
the sender gets its cursor back and the receiver releases the held inputs. After
reconnecting, verify that control stays local until the next intentional crossing.
See [hardware validation](testing/hardware-2026-12-13.md) for the tested matrix and
[the roadmap](plans/2026-12-13-hopscot-product-roadmap.md) for open scenarios.

## Direct Ethernet

1. Connect the computers with an Ethernet cable. Hopscot needs usable IPv4 addresses on both ends. Windows can assign an automatic private address in `169.254.0.0/16` without a DHCP server. On KDE with NetworkManager, select the Ethernet connection's **IPv4 → Link-Local Only** method if it does not acquire a link-local address automatically. Alternatively, assign compatible static IPv4 addresses, such as `10.77.0.1/24` and `10.77.0.2/24`, with no gateway.
2. Open Hopscot and generate a pairing code on one computer. On the other, choose the advertised address in the nearby-computers dropdown and enter the code. The host's IP and port can also be entered manually. A code never appears in discovery advertisements.
3. Ensure the firewall allows the Hopscot daemon on the connected local network. Default ports are UDP 4242 (input and control), UDP 4243 (pairing), TCP 4242 (files), and UDP 5353 (multicast DNS discovery). If multicast is unavailable, manual address pairing remains usable.
4. Keep both computers paired and intentionally cross an edge. If the cable is removed mid-session, Hopscot releases the capture and tries the remaining known addresses. When link-local discovery becomes available again, it prefers that route while local control is idle. Existing certificates and pairing settings stay in place.

The link-local address preference applies to IPv4 link-local paths. Static Ethernet and Wi-Fi addresses can both be tried, but Hopscot does not identify all physical interface types or reconfigure the system's network connections. File uploads that fail after an offer has been sent must be retried. Layout changes that fail to reach the peer retry while the daemon remains running.

For addressing background, see [RFC 3927](https://www.rfc-editor.org/rfc/rfc3927) and the [NetworkManager IPv4 settings](https://networkmanager.dev/docs/api/latest/settings-ipv4.html).

## Optional GUI

```sh
cargo run --locked --manifest-path hopscot-ui/Cargo.toml
```

Use the GUI to inspect or manage the running local daemon. For GUI development,
follow the [Antigravity handoff](ui/ANTIGRAVITY-HANDOFF.md).
