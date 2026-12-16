# Clipboard and input recovery deployment

Date: 2026-12-16  
Source: `design/workspace-preview` at `911c6f584a931fa1aea52b629e53a67e7698096c`  
Machines: Linux KDE Wayland development laptop and Windows x64 test laptop on a private LAN. Machine names and addresses are omitted.

## Changes

- Enabled eframe's native clipboard integration. Existing `ctx.copy_text` actions and egui text-edit copy/paste now have the platform clipboard backend enabled.
- Changed the Settings recovery actions to remain available while the local service is connected. Capture recovery releases any active peer and recreates the capture backend; emulation recovery recreates the emulation backend while retaining peer handles. No IPC or network protocol changed.

## Verification

- `cargo test --locked --workspace`: 77 passed, 1 ignored; file-transfer acceptance tests included.
- `cargo test --locked --manifest-path hopscot-ui/Cargo.toml`: 30 passed.
- Linux release daemon and UI builds succeeded. Both were installed and launched in the desktop session; the daemon answered `cli list`.
- Windows release daemon and UI builds succeeded natively. Installed daemon hash: `0EEF1C48D58A1DF2DAD528968C86D0031D56100962672A03E97B8825DF7A0D00`. Installed UI hash: `0F79B32F6D0C19DAD0F2CDCF62B27A34E893B289C6B962426CE63AD9649B8F2C`.
- Windows daemon reports commit `911c6f58`, listens on local IPC port 5252, and responds to `cli list`. The GUI is running in interactive session 1. Existing configuration was left intact; previous executables are backed up beside the installed binaries with suffix `.bak-input-recovery-20261216-173821`.
- `rustfmt --check --edition 2024 src/capture.rs src/emulation.rs` and `git diff --check` passed.

## Not yet manually exercised

The Linux and Windows GUIs have not had physical copy-button, Ctrl+C/Ctrl+V, or input-recovery button interactions performed after deployment. Those are ready for desktop verification. The Windows UI build reports one existing unused-variable warning in `hopscot-ui/src/file_transfer/view.rs` on this target.

`cargo fmt --check --all` reports existing formatting differences in unrelated file-transfer and service files; they were left untouched.
