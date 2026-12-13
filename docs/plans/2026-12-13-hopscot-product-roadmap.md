# Hopscot product roadmap

Windows is the first release and demo target. Linux remains a supported peer and
the development test platform. Defer macOS until there is hardware. Keep Android
outside the desktop release and scope it after checking its platform constraints.
Keep one active cursor handoff, with the existing emergency release chord.

## Build order and acceptance checklist

### 1. Finish the input core and CLI

- [x] Land the cursor proportionally on the destination and preserve its new
  height on return. The earlier Linux and ThinkPad builds passed the user’s
  physical return-position check.
- [ ] Prove disconnect recovery with Wi-Fi loss, process exit, sleep/wake and
  monitor changes. Record time to local control and check for held keys, repeated
  capture attempts, and the emergency chord.
- [ ] Run Windows to Windows on two physical machines. Check both directions,
  normal and elevated windows, keyboard modifiers and buttons, DPI changes, and
  multiple monitors. Retest Linux to Windows after each core change.
- [ ] Deliver install then pair. Preserve config and identity on updates. Give
  Windows users an optional elevated launch path for elevated apps and test its
  boundary at UAC and the secure desktop. Keep elevation out of the default flow.
- [ ] Improve pairing and network diagnostics: show the active interface,
  selected address, first reachable peer, and useful explanations for timeouts,
  firewall failures and networks that isolate clients.
- [ ] Build the direct Ethernet path. Test one cable between laptops while each
  keeps Wi-Fi and its default route. Validate discovery, interface selection,
  unplug/replug and fallback.
- [ ] Test an approved overlay or relay path for networks with client isolation,
  with explicit pairing and authentication. Keep the direct path as the first
  choice. Bring a tested hotspot or cable for the college demo.

### 2. Port crossing effects one at a time

- [x] Port Aperture and verify the effect visually on Linux and the ThinkPad.
- [x] Port the Glow breakthrough flash. Pre-crossing pressure is still pending.
- [x] Add per-effect controls, Shared and Individual profiles, and sync from the
  pairing host. Build both platforms and test the settings model and source
  approval logic. Live sync and customized visuals remain to be checked.
- [x] Port Beam's reference comet timing and edge profile, with adjustable
  width, falloff, color, brightness and duration. It plays on departure.
- [ ] Test Beam on both laptops.
- [ ] Add a pressure event model that observes input without delaying handoff.
  Test reset on abort, retreat and disconnect.
- [x] Port Skin's retracting hairline and healing ripple from Beamer 1.5.21.
- [x] User verified Skin visually on Linux and Windows.
- [x] Port Film with its four departing fringes and paired arrival ripples.
- [ ] Verify Film visually on both laptops. Rupture follows Film.
- [x] Implement the 18 edge-crossing styles in the Beamer 1.5.21 catalog
  (tag `v1.5.21`, commit `e918475`) and exercise the actual renderer in a local
  playground.
- [ ] Compare representative frames and timing to the reference. Test reduced
  motion, focus and click-through on the platform overlays.
- [ ] Record peak frame times at 1080p and 4K with default and largest settings.
  Fix Aperture’s 4K frame cost before declaring 60 Hz parity. Test Linux with
  and without XWayland and treat native Wayland rendering as its own milestone.

### 3. Reduce runtime cost and build a lightweight tray

- [ ] Reproduce the [initial performance report](../testing/performance-2026-12-13.md)
  from clean release builds. Benchmark daemon alone, tray alone, tray with main
  window, minimized and closed, startup, repeated crossings, pairing and long
  idle. Record PSS and RSS on Linux, private commit and working set on Windows,
  CPU as percent of one logical core, wakeups, and GPU/compositor cost separately.
- [ ] **Linux daemon:** split measured PSS into anonymous and file-backed pages.
  The first sample had about 2.1 MiB private dirty and 19.5 MiB private clean.
  Inspect the mapped binaries and libraries, feature flags, DTLS/portal buffers
  and per-peer allocations before changing dependencies. Keep the release hotkey
  and reconnect behavior intact. Provisional target: at least 25% lower steady
  PSS than the comparable release baseline.
- [ ] **Product GUI:** benchmark an empty eframe window, then fonts, icons,
  texture uploads, animations and IPC individually. Inspect renderer/driver
  memory and repaint reasons. Compare release builds of YTM-RS and Hopscot on
  the same laptop, under matching window state, metrics and sampling duration.
  Provisional target: at least 35% lower open-idle PSS on Linux and 30% lower
  open-idle private commit on Windows versus comparable product GUI baselines.
- [ ] Make a tray surface that hosts status and actions without starting the
  eframe renderer. Include device name, pause/resume, open settings, send file
  when available, and quit. Use native actions first and make any popover small
  and on demand. Verify keyboard navigation, screen reader labels and DPI.
- [ ] Launch the full GUI on demand. Closing it should exit its process and free
  renderer memory, while the tray and daemon remain usable. Verify repeated
  open/close, startup behavior, reopening during pairing, and clear stop/quit
  semantics. Budget the tray separately from the daemon and GUI.
- [ ] Make repaints event-driven. Stop animation and GPU work when hidden, keep
  only needed fonts and textures, and load effect previews only while visible.
  Check list bounds and arrangement rendering at realistic device counts.

### 4. Add clipboard and file transfer after core acceptance

- [ ] Clipboard starts with opt-in plain text. Bind it to the paired, selected
  peer; use a single current value, a payload limit and loop prevention, with no
  clipboard history. Pause when sharing is disabled. Measure idle and active
  deltas, rapid copy storms, large text, disconnect and empty clipboard states.
- [ ] File transfer starts on demand from the tray. Choose files or folders,
  send an offer, require receiver acceptance, and stream HTTPS in bounded chunks
  to a temporary file before final rename. Stop or idle out the transfer worker
  after completion. Compare the design to LocalSend’s existing protocol and keep
  upstream attribution for reused code. Test large folders, low disk space,
  cancellation, interrupted writes, filename safety, and peak RSS.
- [ ] Set measured memory and CPU budgets for both features before enabling them
  by default. Compare clipboard disabled vs enabled and file transfer idle vs
  streaming. A large payload must never translate to an equivalent RAM spike.

### 5. Finish product GUI and ship

- [ ] Agree on information hierarchy and flows in a separate GUI design pass:
  devices, layout, pairing, settings, diagnostics and tray. Prototype the
  interface separately while the core and CLI stabilize.
- [ ] Wire the accepted UI to the final backend. Show per-effect controls,
  Shared/Individual mode, ownership confirmation, reduced motion, preview and
  reset. Cover permissions, stale/older peers, and disconnected/error states.
- [ ] Validate install, upgrades, rollback, reboot, direct link, standard Wi-Fi,
  Windows to Windows, and tray/window lifecycle. Publish hardware results and
  release-build performance alongside the demo checklist.

## What YTM-RS actually does

YTM-RS and Hopscot both use eframe/egui 0.37. YTM-RS can choose OpenGL or
wgpu. It schedules repaints around deadlines, bounds image downloads and
evicts old textures. Its tray actions hide the main window, or minimize it on
Wayland. Hopscot should go further for a utility that spends most of its time
in the tray and let the main renderer process exit when the window closes.
[YTM-RS source at `89290ed`](https://github.com/grapedjuice/ytm-rs/tree/89290ed)

YTM-RS reports about 130 MB with music playing on Windows. Its published number
does not establish a same-machine memory advantage over Hopscot’s current
103.7 MiB Windows working set or 73.8 MiB Linux PSS. We need the matched
measurement before attributing any observed gap to a renderer or toolkit.
[Upstream benchmark description](https://github.com/grapedjuice/ytm-rs#why-ytm-rs)

## Remaining effect catalog

Track the styles visible in Beamer 1.5.21, in gallery order:

- [x] Rupture port. User saw a mismatch with Beamer. Compare the rendered effect to 1.5.21 before marking visual parity.
- [x] Flint port. Live visual check pending.
- [x] Filings, Discharge
- [x] Rule, Gauge, Rangefinder
- [x] Crease, Pleat, Concertina
- [x] Thread, Weave, Jacquard

Run the standalone playground from the repository root.

```sh
cargo run --locked --manifest-path hopscot-ui/Cargo.toml --example crossing_playground
```

Hover at the seam or cross it in either direction. Use Previous and Next to
step through the catalog. Controls edit local, per-effect drafts. The window
uses the production rasterizer and requires no daemon or second laptop.

The initial set is Glow, Beam, Aperture, Skin, Film, Rupture and Flint. Ring is a switch arrival
effect and needs a separate trigger. Two Portals came from a newer source
snapshot and is outside the 1.5.21 catalog.
