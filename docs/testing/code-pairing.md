# Pair two Hopscot candidates with a code

Both devices need the pairing build and a running Hopscot app or daemon.
Keep each device's normal Hopscot input port. The temporary pairing listener
uses UDP 4243 on the host by default, so allow it in the host firewall if needed.

## Desktop app

On a fresh install, Hopscot opens **Pair device**. On one computer, choose
**Generate code**. On the other, use the connect form and enter the displayed LAN
IPv4 address, pairing port, and six digits. The code expires after two minutes.
After pairing succeeds, Hopscot opens **Devices** with the new peer selected.

## CLI

On the host, including Windows:

```text
hopscot cli accept-pair
```

On the other computer:

```text
hopscot cli pair 192.168.1.10
```

Enter the six digits when prompted. They are hidden and stay out of shell
history. Both commands accept `--port` if you need a different pairing port.

After pairing, choose the other device's screen edge and enable it on each
computer that should send input. The saved certificates allow subsequent
connections without a code. Repeat pairing if a device replaces its certificate.
Manual fingerprint authorization is still available for older clients.

## 2026-12-17 desktop and disconnect checks

Code revision `f9c9d52`. Tested on the Arch Linux development laptop with an
isolated Xvfb desktop, two daemons on loopback, and dummy input backends.

- Fresh startup opened Pair device. An actual code exchange moved the GUI to
  Devices and selected the peer. The arrangement tile showed Idle before crossing.
- The open dark-theme device menu, card, and arrangement canvas rendered as
  distinct colors. The GUI’s 33 tests passed, including the dark contrast check.
- The daemon had 44 passing tests and one KDE-only test skipped. All five
  acceptance tests passed, including mirroring from the pairing joiner and then
  from the host before any live input session. The input-emulation test verified
  that destroying a peer sends a mouse button-up event.

Still to exercise on KDE Wayland and Windows hardware are a LAN interruption
while input is captured, held keys and buttons during that interruption, and
display arrangement changes from both pairing roles on the actual network.
