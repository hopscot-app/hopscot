# Antigravity handoff · Hopscot Workspace preview

Continue in `/home/rev/Documents/projects/hopscot` on `design/workspace-preview`. The user requested another **preview-only review**. Keep daemon IPC, pairing, clipboard and file-transfer behavior in the installed production app as-is until the user approves an implementation pass. Build and test on Linux only.

## Build and open

```bash
cargo test --locked --offline --manifest-path hopscot-ui/Cargo.toml
cargo build --locked --offline --manifest-path hopscot-ui/Cargo.toml
hopscot-ui/target/debug/hopscot-ui --workspace-preview
```

The preview uses sample devices and transfer state. It opens without starting or contacting the daemon. On this laptop, the optional KDE picker uses `kdialog`. The preview starts with a three-peer arrangement and sample incoming/recent transfers. Accept/decline, cancellation, simulated recipient acceptance, receiving enable/disable, destination selection and file staging work within the model. Selecting files opens a local dialog. The preview sends no files and never writes to the selected receiving directory.

## Source

- `docs/plans/workspace-redesign-proposal.md` holds the design proposal, decisions and feature audit. Read the updated four-computer section first.
- `hopscot-ui/src/workspace_preview.rs` holds the sample devices, inspector, clipboard state and edit-device flow.
- `hopscot-ui/src/workspace_preview/map.rs` holds the camera and arrangement drafts.
- `hopscot-ui/src/workspace_preview/transfers.rs` holds the dedicated transfer workbench and picker.
- Compare against the production `workspace`, `device_detail`, `incoming_offer_banner` and tray routing in `hopscot-ui/src/main.rs`, and the two existing feature modules `file_transfer.rs` and `clipboard_fixture.rs`.

## Verification and next steps

Linux build and all 24 tests passed. The new multi-computer preview needs a fresh rendered inspection at 1440 × 900 and 1200 × 840. Exercise peer selection, drag to a free and occupied edge, keyboard moves, Apply/Revert, zoom and panning, resolution and multi-monitor changes, all clipboard states, and edit/save/remove including hostname-only and multiple-IP entries. Verify native file/folder/destination dialogs, drop/manual staging, receiving toggle, accept/decline, simulated progress and cancel. Also compare the compact viewport and long names for clipped labels or inaccessible actions.

The existing backend has additional readiness and failure states, incoming notifications, and a tray route. The proposal calls out where those belong. Wire them only after review. Keep Ctrl+two-finger scroll as the Linux zoom gesture with the locked winit, which does not expose native touchpad pinch on Linux.
