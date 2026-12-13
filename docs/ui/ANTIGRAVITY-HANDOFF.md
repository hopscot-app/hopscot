# Antigravity task: build the Hopscot desktop GUI

Use [revanthlol/hopscot](https://github.com/revanthlol/hopscot) and base your
work on `hopscot-dev`. That branch is the consolidated desktop development
base. Keep your GUI commits in a separate branch so the core and effects work
can continue in parallel.

```sh
git clone --branch hopscot-dev https://github.com/revanthlol/hopscot.git hopscot
cd hopscot
git switch -c gui/antigravity
cargo check --locked --manifest-path hopscot-ui/Cargo.toml
cargo run --locked --manifest-path hopscot-ui/Cargo.toml
```

If you already have the repository, fetch origin and create your GUI branch
from `origin/hopscot-dev` in a clean worktree. Retain the committed lockfiles.
Use stable Rust and the platform's normal build toolchain. On Windows that means
the x64 MSVC Rust toolchain, Visual Studio C++ Build Tools and Windows SDK.
A Windows cross-compile from Linux is useful, but does not verify the desktop UI.

## Read in this order

1. [Repository instructions](../../AGENTS.md) and [current product roadmap](../plans/2026-12-13-hopscot-product-roadmap.md).
2. [Hopscot UI Specification](Hopscot_UI_Specification.docx), for page behavior,
   arrangement interactions, licensing and the visual direction.
3. [Existing product UI](../../hopscot-ui/README.md) and its
   [YTM-RS adaptation and license map](../../hopscot-ui/UPSTREAM.md).
4. [Measured performance](../testing/performance-2026-12-13.md) and
   [hardware status](../testing/hardware-2026-12-13.md).

Where the older spec and current roadmap differ, follow this handoff. Use the
actual YTM-RS component source already credited in `hopscot-ui/UPSTREAM.md`.
Refine the existing native Rust egui/eframe app in `hopscot-ui/`. Keep Hopscot's
logo, orange primary accent, blue as a secondary accent where it earns its
place, and working light and dark themes. Do not bring back the removed
animated background modes. Use restrained, purposeful motion and support
reduced motion. Preserve existing code, font and icon notices.

## What to build

- Begin with information hierarchy. Show the user an agreed page map and a
  concrete Workspace design before broad changes. Use the existing theme,
  widgets and spacing instead of creating a second UI foundation.
- Workspace: service and sharing state, local computer, peers, pause/resume,
  four-edge display arrangement with signed offsets, and clear Apply and Reset
  behavior. Keep draft arrangement edits separate from live state. Richer
  multi-monitor diagrams may be previewed when clearly labeled. Avoid implying
  arbitrary 2D routing is already supported.
- Devices: known peers, status, a device pairing flow with a two-minute code,
  expiry, cancellation, trust approval, and readable offline or failure states.
  Keep manual entry an optional fallback. Pairing belongs within Devices.
- Settings: group design controls, local input preferences, and appropriate
  window/tray preferences. Design shows **Glow, Beam, Aperture, Skin, Film, Rupture and Flint**
  in the current preview. Use Beamer **v1.5.21** as the effect catalog reference.
  Plan effect-specific settings, a Shared default and an Individual option,
  reset, and a preview. The laptop that displays the pairing code owns the
  shared preset for that pairing. Keep individual settings when switching modes.
- Diagnostics: distinguish disconnected service, inactive peer, permissions,
  routing and input status. Use realistic preview data and actionable copy.
  Keep sensitive data out of copied diagnostics.
- Tray: design a small status menu for pause/resume, opening settings, future
  Send File and Quit. Closing the full window should release its renderer
  process. The eventual tray path should avoid loading the full egui renderer.
  Demonstrate the tray workflow separately before wiring lifecycle changes.

## Boundaries for this pass

I am finishing the core, live input tests and crossing effects separately.
Work on GUI layout, components, interactions, previews and the presentation of
state. Preserve the existing IPC adapter and working behavior. For new screens,
use an explicitly labeled preview or fixture if the capability does not exist.
Do not add backend or wire features, alter authentication, request elevations,
change live pairings, or install scheduled tasks while designing the GUI.
Clipboard and file transfer are future features; do not simulate them as
working. Linux/KDE and Windows are the test targets. macOS and Android are out
of this pass.

Keep startup small. Render only visible previews and rows, use repaint
deadlines or state changes, and avoid decoding all assets or starting workers
at launch. Test with the window idle, minimized and closed. Compare PSS on Linux
and working set/private commit on Windows against the report. Keep expected
cost separate from measurements. Do not replace the toolkit on an unmeasured
memory assumption.

## Handoff back

Commit focused GUI changes on your own branch and provide the branch/hash,
screenshots or a short clip, the exact build/run commands, the state scenarios
you exercised, and the remaining issues. Verify both dark and light themes,
keyboard focus, arrangement edits, portal-permission UI states, small and large
window sizes, transitions and disabled controls. Identify which OS checks ran
on physical hardware. Keep any live input, permissions and sync test outside
this GUI pass unless authorized separately.
