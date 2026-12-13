# ThinkPad GUI deployment, 2026-12-13

Tested on the Arch Linux KDE laptop and the Windows 11 Pro x64 ThinkPad over a private Wi-Fi LAN. Core revision `60933e3`. The Windows GUI is a release candidate built from the local `gui/antigravity` working tree at that revision.

- The ThinkPad's installed daemon matched the existing Flint candidate. The elevated interactive task started it in the desktop session. The CLI listed the existing active peer and the daemon listened on UDP 4242.
- The transferred GUI matched its local SHA-256 (`ad9572bdebdd55c0fb6d3fa6f12991cdc230b5342aa709d0472d993793cdc12e`). It opened a responding Hopscot window in the console session and established a loopback connection to the daemon on TCP 5252. A Hopscot Start menu shortcut was added.
- The Linux GUI test suite passed all six tests. The Linux daemon listed the ThinkPad as active and the current Linux GUI was running.

Physical checks pending: pointer and keyboard crossing both ways, return landing and the Flint overlay, pause and resume, and navigation after idle. Use the existing peer for crossing. For a fresh-code test, select Share, generate a code, regenerate it, then cancel if keeping the current peer relationship. To test a fresh pairing, host it on Linux and join from Windows. The ThinkPad's inbound Hopscot firewall rule covers UDP 4242 only.
