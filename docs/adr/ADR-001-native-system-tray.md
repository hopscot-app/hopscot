# ADR-001: Native System Tray & Close-Mode Lifecycle

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Hopscot needs a native system tray on both Linux (KDE Plasma Wayland) and Windows without reintroducing the removed GTK frontend dependencies (`libadwaita`/`gtk4`) into `hopscot-ui`. Users also want a choice between instant window reopen and minimal idle RAM usage while keeping the tray accessible in both modes.

## Decision

1. **Unified `tray` seam (`hopscot-ui/src/tray.rs`)**:
   - Exposes a small interface (`TrayHandle`, `TraySnapshot`, `TrayEvent`) and deduplicates state updates so `hopscot-ui/src/main.rs` never touches platform tray or menu APIs directly.
2. **Backend (`tray-icon`)**:
   - Uses `tray-icon` (matching `ytm-rs`'s `tray-icon` + `muda` menu architecture).
   - **Windows**: Native Win32 `Shell_NotifyIconW` + `HMENU`.
   - **Linux**: `tray-icon` with `default-features = false, features = ["ksni"]` to speak native `org.kde.StatusNotifierItem` over D-Bus with zero GTK3/C dependencies.
3. **Close Modes (Settings -> Window & Tray)**:
   - **Normal mode (`NormalHideToTray`, default)**: Window Close hides the `eframe` viewport (`Visible(false)`). Reopening takes ~16 ms; combined daemon + hidden GUI RAM is ~60–115 MiB with ~0% idle CPU/GPU.
   - **Performance mode (`PerformanceExitGui`)**: Window Close spawns `hopscot-ui --tray` (a headless tray-only IPC host with no `eframe`/OpenGL context) and exits the GUI process to free GUI/GL memory while keeping all tray actions (`Pause/Resume`, `Send file…`, `Open Hopscot`, `Quit`) accessible.

## Glossary

- **Module (`tray`)**: Owns tray icon creation, menu synchronization, and event polling.
- **Snapshot (`TraySnapshot`)**: Immutable summary (`connected`, `paused`, `active_peers`, `file_transfer_capable`) synced to the tray menu only on change.
- **Close Mode (`CloseMode`)**: User-selectable window close policy (`NormalHideToTray` vs `PerformanceExitGui`) stored in `ui.toml`.
