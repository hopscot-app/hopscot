# Clipboard sync candidate

Scope: Windows and KDE Wayland, one selected code-paired peer, bidirectional plain text, 64 KiB UTF-8. Each device must opt in and have the peer active for input sharing. A clipboard link is a separate DTLS association on the peer's existing Hopscot input port, using the same certificate identity. The clipboard payload and acknowledgement messages are outside the input event loop. The receiver checks the selected fingerprint and the sender's consent before enabling the desktop adapter. Closing the clipboard link drops pending data. Copies observed while the desktop adapter is disabled are not sent when the link returns.

## Try the CLI

Run matching candidate daemons in both desktop sessions. Use a test pairing and non-sensitive sample text. On each machine, obtain its own fingerprint, then enable clipboard sync using the other machine's fingerprint and address as listed by Hopscot.

```sh
hopscot cli fingerprint
hopscot cli list
hopscot cli clipboard enable <other-device-fingerprint> <other-device-IP:input-port>
hopscot cli clipboard status
hopscot cli clipboard disable
```

Run `clipboard enable` on both sides and wait for `Active`. The local opt-in is saved in the daemon config. Re-pairing or revoking the peer resets it. Set up a fresh code pairing if the peer was only authorized manually. The CLI currently uses an explicit address, so reselect the peer if its IP changes.

For GUI integration, check `FrontendCapabilities.clipboard_sync`. Send `GetClipboardStatus` or `SetClipboardPeer(Option<(String, SocketAddr)>)` and read the targeted `ClipboardStatus(Result<ClipboardStatus, String>)` reply. The inner status is one of Off, Waiting, Active, Paused, PeerOffline, and Unsupported. Poll while the relevant page is visible. Unsupported may mean an unavailable local adapter or a peer that did not answer the version probe. A listener that has not received a probe cannot distinguish an offline peer from a peer that has not enabled sharing. The reply contains no clipboard data.

## Hardware acceptance

- One opt-in: confirm normal input works and neither clipboard changes. Opt in on the second device and copy plain text each way without crossing first.
- Copy Unicode and multiline text up to 64 KiB. Try an oversized value, an image, and a file selection. Confirm the peer's existing clipboard survives.
- Copy on both sides at about the same time and rapidly copy several values on one side. Check convergence, no echo, and pointer and keyboard responsiveness.
- While active, disable or pause sharing. Copy fresh text, reconnect, and confirm both clipboards retain their local values until the next copy.
- Test a legacy daemon, reconnect after sleep or Wi-Fi loss, and re-pair to confirm consent resets. Observe Windows clipboard ownership and KDE Klipper behavior.
- Measure idle and active CPU, RSS/PSS and crossing responsiveness before release. The local clipboard workers wake periodically after first use, so include an enabled-versus-disabled comparison.
