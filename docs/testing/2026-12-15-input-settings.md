# Input Settings verification

- Source was the Linux development checkout at `eb5f8d9` with local changes.
- The Linux desktop GUI and daemon were rebuilt. Both user services started,
  and the daemon returned the configured release shortcut and shared mode.
- In an isolated Xvfb window, dragging Aperture brightness from 1.00 and
  clicking Apply saved 0.38 in the test daemon's TOML file.
- Daemon acceptance tests used two dummy-backend instances on loopback.
  The crossing settings test verified both profiles, value bounds, rejection
  of an invalid mode, and preservation of the paired-device configuration.
- Core tests reported 40 passes and one skipped KDE-only test. The UI suite
  passed 27 tests, the local IPC contract suite passed six, and the daemon
  acceptance suite passed four.
- Physical release shortcuts, live crossings between two machines and the
  Windows GUI still need hardware verification.

After moving the editor to Devices, Xvfb checks at 1400×865 and 1000×820
verified the side-by-side and stacked layouts. The arrow buttons changed
presets, Apply saved Beam through the isolated daemon, and the orientation
button switched the preview to a horizontal seam. The Linux GUI suite passed
27 tests, including SVG decoding for every preset.

After enlarging the icons and aligning the preview toolbar, the isolated GUI
kept the effect controls visible and disabled with Off selected. Dragging the
disabled Brightness slider preserved its 0.72 value when Apply saved Off.
