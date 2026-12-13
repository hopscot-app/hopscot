# Hopscot Windows core and feature discussion

December 12, 2026

Windows-to-Windows is supported by the current architecture, but it still needs verification on two physical Windows laptops. The hotspot test established that Windows and Linux could connect on a network that lets the devices talk. The demo milestone is two Windows laptops that can install, pair, cross screens in both directions, and recover from a dropped connection. Keep the existing cursor handoff and release shortcut.

## Current work order

1. **Next: disconnect and reconnect.** Use the paired Linux laptop and ThinkPad to test a daemon stop during remote control, a Wi-Fi interruption, and sleep/wake. Record local control recovery time, whether held keys or buttons clear, and whether the next crossing works without re-pairing. Fix failures and repeat in both directions.
2. Finish the backend and CLI. Validate pairing, unpairing, clean install, Windows elevation, direct Ethernet fallback, and the two-Windows acceptance test.
3. Port the desktop crossing effects once the core is stable.
4. Implement opt-in plain-text clipboard sync, then file and folder transfer. Add daemon and CLI entry points before GUI integration.
5. Build and integrate the product GUI and tray workflows.

## 1. Finish the Windows core and CLI

| Priority | What to finish | What passes on real hardware |
| --- | --- | --- |
| Input and screen crossing | Fix where the pointer lands. Keep button and modifier state consistent through handoff and release. | Cross both ways at the top, middle, and bottom of a shared edge. Test typing, scrolling, dragging, the release chord, and different display scaling. |
| Disconnect and reconnect | Return local control promptly when the peer drops. Clear held inputs and reconnect to the same trusted device when its address changes. | Kill one daemon, unplug Ethernet, change Wi-Fi, and sleep or wake a laptop during a session. Both machines recover local control and reconnect without pairing again. |
| Pairing and setup | Verify the two-minute code, persistent trust, unpairing, and clear CLI errors for unreachable peers, expiry, and rejection. Package a single Windows installer. | Start with two clean installs and get from **Install → Pair → choose screen side → cross** without PowerShell, SSH, or manual firewall edits. Restart both and verify the pairing survives. |

**Administrator windows.** Give the receiving Windows laptop an optional **Run Hopscot as administrator** mode with a UAC prompt and a way back to normal mode. Installer elevation can configure the firewall. The daemon needs its own elevation in subsequent desktop sessions. Hopscot already has an [elevated-mode prototype](../../scripts/windows-elevated-mode.ps1). Before shipping it, make switching modes replace only the running Hopscot daemon and preserve pairing. Test against an elevated editor on the ordinary desktop. The UAC consent screen and lock screen stay outside the release scope. Linux Wayland has its own input-permission model. [Microsoft SendInput documentation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput)

**Screen crossing.** Windows now maps the crossing coordinate onto a real destination monitor and lands slightly inside its edge. Peers also send the crossing coordinate on return, so the cursor can land at the new location. The return-position fix passed a manual test in both directions on the Linux laptop and ThinkPad. Mixed-DPI and Windows-to-Windows validation remain open. [Capture geometry](../../input-capture/src/windows/display_util.rs#L103) · [Destination placement](../../input-emulation/src/windows.rs#L99)

## 2. Make the demo independent of campus Wi-Fi

Build direct Ethernet as the first fallback. The same SSID, classroom, or access point can still have client-to-client filtering. The hotspot succeeding fits that explanation. The exact campus network policy remains unverified.

The target flow is **plug both laptops into each other → Hopscot shows Direct Ethernet → pair once**. Use interface-scoped IPv6 link-local discovery and connections so the cable needs no router or gateway. Both laptops keep their Wi-Fi internet routes and DNS. The current pairing flow is IPv4-oriented, so this needs transport and discovery work. Test a newly connected Ethernet interface on Windows, including the firewall, with a narrowly scoped Hopscot rule. The existing [static-address Ethernet setup](../SETUP.md#5-direct-laptop-to-laptop-ethernet-cable--wi-fi-together-low-latency-setup) is a demo backup. [IPv6 link-local autoconfiguration](https://www.rfc-editor.org/rfc/rfc4862)

**Network fallback and callbacks.** Let the daemon own path selection and publish events such as `connecting`, `connected via Ethernet`, `peer unreachable`, and `reconnected`. Prefer a verified Ethernet path when available, with direct Wi-Fi as fallback. If a path drops while dragging or holding a key, release input before resuming on another path. The CLI can expose these events first and the tray can consume them later. A VPN or relay can be a separate option where direct connections are unavailable.

## 3. Port Beamer crossing effects after landing is correct

Beamer’s GPL-3.0 Python effect engine contains paths, gradients, compositing, and animation logic. Port its effect definitions, timing, easing, and drawing behavior to Rust. Use a Windows desktop overlay that passes clicks through and never takes focus. This keeps the animation logic while avoiding a Python runtime. Pin the upstream revision, retain attribution and license notices, and inventory the effects before promising full parity. Trigger the overlay from a confirmed crossing, using the same monitor and landing point as the cursor. [Beamer effect source](https://github.com/kalkman-code/beamer/blob/main/core/effects.py) · [Beamer license](https://github.com/kalkman-code/beamer/blob/main/LICENSE)

**First port.** Aperture uses Beamer’s 620 ms opening and closing timeline, scalable lens geometry, keyline, and Signal palette. The desktop overlay plays after an acknowledged departure or cursor placement. The Linux implementation uses X11 or XWayland with an empty input region. The Windows implementation uses a non-activating layered window. The Aperture animation was confirmed visually during the Linux and ThinkPad test. [Pinned Aperture source](https://github.com/kalkman-code/beamer/blob/17edf46700ab7a7d96e984dabe0e61017a789702/core/fx_light.py)

**Second port.** Set `HOPSCOT_CROSSING_EFFECT=glow` in the daemon environment and restart it to try Glow. Unset it to return to Aperture, the default. Glow uses the shared reference renderer’s 180 ms breakthrough flash and ten-band falloff. It lights the departure edge only. The pre-crossing pressure buildup and desktop additive compositing are pending. [Pinned Glow source](https://github.com/kalkman-code/beamer/blob/17edf46700ab7a7d96e984dabe0e61017a789702/core/effects.py#L725)

## 4. Clipboard and file transfer research

Schedule both features after backend and CLI acceptance, immediately before product GUI integration. Start with opt-in plain text between paired devices. Follow with a separate HTTPS file-transfer service modeled on LocalSend’s metadata-first offer and receiver acceptance. Bind both features to the specific paired device selected by the user. [Windows clipboard notifications](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-addclipboardformatlistener) · [LocalSend protocol](https://github.com/localsend/protocol)

### Clipboard sync research prompt

```text
Research plain-text clipboard sync for Hopscot, a Rust keyboard-and-mouse
sharing app with authenticated peer pairing. Prioritize Windows↔Windows.
If the repo is available, inspect its daemon and peer transport first.

Compare Windows AddClipboardFormatListener plus native clipboard access,
arboard for clipboard I/O, and Deskflow’s sync behavior. Cite exact files,
revisions, and licenses. Recommend the smallest design for opt-in
bidirectional copy/paste between paired peers. Cover echo suppression,
simultaneous copies, Unicode and newlines, a busy clipboard, size limits,
disconnect/reconnect, and keeping clipboard contents out of logs. Explain
how to deliver updates reliably without delaying input. Give a two-Windows
test matrix and flag Linux/Wayland differences for later. Research only.
```

### File and folder transfer research prompt

```text
Research reusing LocalSend in Hopscot, a Rust app with authenticated paired
devices. Inspect localsend/protocol and localsend/localsend packages/core.
Identify exact reusable Rust modules, dependency footprint, revision and
license obligations. Compare extracting those modules with implementing a
small LocalSend-style HTTPS transfer service. Recommend one.

Target UX: tray → Send files or folder → native picker → paired device →
receiver accepts → progress and cancel. Preselect the device if there’s
only one active peer. Keep that target fixed for the transfer. Explain how
to bind transfer authorization to Hopscot’s existing peer identity and
stream large files without affecting mouse or keyboard latency. Cover
safe folder paths, symlinks, collisions, partial files, cancellation and
disconnects. Flag any compatibility work needed for stock LocalSend.
Return an integration sketch and Windows test matrix. Research only.
```

## 5. Product GUI

Plan onboarding, screen layout, recovery states, and tray workflows separately. Start product GUI integration after the preceding milestones. Linux-to-Linux, macOS, and Android can wait.

## Verification status

Cursor return passed on the Linux laptop and ThinkPad in both directions. Windows-to-Windows, elevated-window input, and plug-and-pair Ethernet still need physical validation. The hotspot is the already demonstrated path for Windows and Linux. Clipboard and file-transfer research has been received.

### Crossing animation controls

Hopscot keeps one custom preset per effect in each of its Shared and Individual
profiles. The default profile is Shared and the default style is Aperture.
Changing only the animation tables reloads the controls without rebuilding the
screen layout. Each control applies to the next animation.

```toml
[crossing_effects]
mode = "shared"          # shared or individual

[crossing_effects.shared]
style = "glow"           # aperture, glow, beam, or off

[crossing_effects.shared.glow]
width = 1.25
falloff = 0.8

[crossing_effects.shared.glow.appearance]
color = [255, 146, 40]
brightness = 0.8
duration = 1.0

[crossing_effects.individual.aperture]
size = 1.25
outline = 1.0

[crossing_effects.individual.aperture.appearance]
color = [95, 212, 244]
```

Each effect takes RGB channels from 0 to 255, brightness from 0 to 1, and a
duration multiplier from 0.5 to 2. Aperture size is 0.5 to 1.5 and its outline is
0.5 to 2. Glow and Beam each have width and falloff from 0.5 to 2 and separate appearance
settings. Omit a control to use its default. All multipliers default to 1. Glow
and Beam play on departure only. Beam uses Beamer’s 600 ms comet run-off from
the shared reference renderer. Pressure buildup is still pending. Update both
peers before sharing a custom Beam preset.

The laptop that runs `hopscot cli accept-pair` and displays the code owns the
shared preset for that pairing. Pairing records the role against the verified
peer fingerprint. To confirm sharing once, set `share_with` on the owner and
`source` on the laptop that entered the code. Add these keys under the existing
`[crossing_effect_sync]` table and keep its generated `roles` table:

- Owner: `share_with = ["<fingerprint of the laptop that entered the code>"]`
- Follower: `source = "<fingerprint of the laptop that displayed the code>"`

Existing pairings need to pair again to record ownership for design sharing. The
code host and follower must both run a build that supports design sync. A
follower uses one confirmed source at a time. Either side can turn off sharing
for itself by selecting Individual. Re-pairing clears the approval for that
peer. Once a Hopscot link is established, the follower checks for changes on
that authenticated link, roughly every five seconds. The received preset is
kept in memory for the daemon session. On restart, the follower uses its local
Shared preset until it reconnects to the owner. The Individual preset remains
in the local config throughout.

The DTLS link uses the single-byte design request `0xd0` and response `0xd1`
followed by the Shared preset as UTF-8 TOML. Frames are capped at 1024 bytes.
The peer must match the recorded role and the locally approved fingerprint.
Older Hopscot peers skip the new design request.

### Skin

Select `style = "skin"` in the active Shared or Individual profile. Skin uses
the Beamer 1.5.21 timing for the 450 ms departing tear, 600 ms healing edge and
500 ms arrival ripple. The active profile's `skin` settings support `size`,
`outline`, and the usual `appearance` controls for color, brightness and duration.
The default is Signal cyan. Reduced motion holds the arrival bulge and ripple
geometry still while they fade. The departure-side pressure buildup remains
pending. [Pinned Skin source](https://github.com/kalkman-code/beamer/blob/e918475585904f76948df9cd4d8cee9bd6433d5b/core/fx_membrane.py)

Two Portals is retired. An existing preset selecting it falls back to Aperture.

### Film

Select `style = "film"` in a Shared or Individual profile. Film uses the
Beamer 1.5.21 reference's 550 ms departure, four retracting fringes, 700 ms
arrival, and two staggered ripples. The `film` table has independent size,
outline, color, brightness and duration controls. The departure pressure ticks
remain pending, so all four fringes enter at the confirmed handoff.

### Rupture

Select `style = "rupture"` in the active profile. Rupture uses the Beamer 1.5.21
reference's 700 ms departure and 800 ms arrival, with four torn fringes, sheen,
beads, and a healing wave with three staggered rings. Its independent appearance
settings use `rupture.size`, `rupture.outline` and `rupture.appearance` in the
profile. Like Skin and Film, the overlay starts at confirmed handoff, so
Beamer's pre-crossing pressure shudder remains pending.
