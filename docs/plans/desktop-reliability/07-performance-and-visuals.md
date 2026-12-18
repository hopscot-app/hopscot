# 07 — Performance, accessibility and visuals (P2)

## Existing evidence

See `docs/testing/performance-2026-12-13.md` and `docs/plans/2026-12-13-hopscot-product-roadmap.md`. Measurements predate v0.11.2. The GUI has native tray normal and performance close modes, 18 crossing effects, themed widgets and transfer notifications. Linux crossing overlay currently uses XWayland.

## Steps

1. Measure release builds before changing optimizations. Daemon only, tray only, main window, minimized/hidden, repeated opens, active input, clipboard, file transfer and crossing effects. Record Linux PSS/RSS, Windows private commit/working set, CPU per logical core, wakeups, GPU/compositor cost, startup time and frame times. Use consistent hardware and idle duration.
2. Read recent hot spots `hopscot-ui/src/main.rs`, `workspace_preview/{live,map}.rs`, `design.rs`, `tray.rs`, `theme.rs`, `input-emulation/src/crossing_effect.rs`, `crossing_x11.rs`. Identify repaint and texture ownership, event-driven updates, hidden animation and preview work. Optimize evidenced bottlenecks; preserve normal and performance mode design.
3. Validate dark theme contrast, labels, keyboard focus, reduced motion, small windows, DPI scaling and modal/tray navigation. Fix actual visual problems using existing palette and widgets. Keep current branding and hierarchy. Verify crossing-effect sharing and individual settings on both platforms.
4. Benchmark 1080p/4K effects including Aperture, compare timing and frames to intended design, verify overlay click-through and no input stalls. A native Wayland overlay requires an approved backend scope and evidence of suitable compositor interfaces; plan separately if needed.
5. Record before/after metrics. Prior provisional performance targets are in the roadmap; adjust only with measured source evidence and agreement. No speculative dependency swaps.

## Acceptance

Build and run UI tests plus rendered checks on physical Linux and Windows. Record memory, idle CPU, startup, crossing frame performance and accessibility observations. Do not claim visual quality or performance improvements without measurements.
