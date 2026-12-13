# Hopscot Integration, File-Transfer Completion & GUI Unification Plan

Date: 2026-12-13
Base revision: `60933e3` (`hopscot-dev`)
Integration branch: `integrate/hopscot-v1`

## 1. Branch & Worktree Audit

### Active Worktrees
- `/home/rev/Documents/projects/hopscot` (`gui/antigravity` at `60933e3`, dirty):
  - `hopscot-ui/` matches `gui/antigravity-wip` (`d27bce0`) byte-for-byte (verified excluding `target/`).
  - Contains unique uncommitted non-`hopscot-ui` work:
    - `input-emulation/` 18-effect `crossing-preview` catalog (`crossing_pattern.rs`, `crossing_sparks.rs`, deleted `crossing_flint.rs`, updated `crossing_effect.rs`, `crossing_settings.rs`, `lib.rs`, `Cargo.toml`) — required by `hopscot-ui`'s `crossing-preview` feature.
    - `src/design_sync.rs`: `preset_frame` oversized-catalog truncation + unit test.
    - `lan-mouse-gtk/src/lib.rs`: `FrontendEvent::Capabilities | FrontendEvent::ManualPeerAdded` arms.
    - `docs/plans/2026-12-13-hopscot-product-roadmap.md` & `docs/testing/2026-12-13-thinkpad-gui.md`.
- `/home/rev/Documents/projects/hopscot-gui-wip` (`gui/antigravity-wip` at `d27bce0`, clean):
  - 3 commits over `60933e3` (`55de747`, `b99a8eb`, `d27bce0`): monochrome logo, 18-effect `design.rs` `CrossingPreview`, `examples/crossing_playground.rs`, `tray_preview.rs`, `titlebar.rs`, `clipboard_fixture.rs` dev fixture, `assets/icons/`.
- `/home/rev/Documents/projects/hopscot-clipboard` (`gui/clipboard-wired` at `1cd1d72`, clean):
  - Branched from `core/clipboard` (`352c9c5`). Contains `55de747`-era `hopscot-ui` snapshot plus live clipboard IPC wiring in `hopscot-ui/src/clipboard_fixture.rs` (`show_live`) and `hopscot-ui/src/main.rs` (`GetClipboardStatus`, `SetClipboardPeer`, `FrontendEvent::ClipboardStatus`). Missing `b99a8eb` and `d27bce0`.
- `/home/rev/Documents/projects/hopscot-file-transfer` (`core/file-transfer` at `582ef5e`, clean):
  - Branched from `core/clipboard` (`352c9c5`). Implements `src/file_transfer/*` (streaming HTTPS over mTLS 1.3), `lan-mouse-ipc` transfer commands/events, `lan-mouse-cli` `transfer` subcommands, `src/service.rs` wiring, and `docs/plans/2026-12-13-hopscot-file-transfer.md` + `docs/testing/file-transfer.md`.

### Archive Worktrees & Superseded Branches
- `/home/rev/Documents/archive/hopscot-2026-12-13/worktrees/hopscot-capture-runtime-fix` (`8b2f020`, dirty `src/capture.rs` & `src/emulation.rs`) and `hopscot-pairing` (`637d2c6`, dirty `src/capture.rs`):
  - Both contain an identical prototype `handle_idle_request` / `ProxyRequest::Activate` snippet gating portal startup when `captures.is_empty()` / `handles.is_empty()`. Both base commits (`8b2f020`, `637d2c6`) are ancestors of `hopscot-dev` (`60933e3`), which intentionally evolved `src/capture.rs` and `src/emulation.rs` across 17 subsequent commits (PR #515 `restore_token` persistence, `EnterAt`, `MotionRefused`/`MotionResumed`). Superseded by `hopscot-dev`; archive worktrees remain untouched.
- Other archive worktrees (`crossing-effect-settings` `ee78e90`, `hopscot-baseline` `69958c6`, `hopscot-input-test` `4c0c012`, `hopscot-product-ui` `b189af2`, `hopscot-ui-showcase` `933b532`) are all ancestors or superseded prototypes.
- `hopscot-dev` (`60933e3`) already includes `pr-515-hopscot` (`999c4b3`) and `pr-533-hopscot` (`f8bab58` `verify_peer` / `authorized_keys` / `rejected_tx` in `src/connect.rs`), and intentionally supersedes `pr-516-hopscot` (`c7e7c70`) via `handle_send_result` + `UipiEscapeTracker`.
- `clipboard-test` (`352c9c5`) points to the same commit as `core/clipboard`.
- `main` == `rename-hopscot` (`5951585`), a strict ancestor of `60933e3`.

## 2. Branch Consolidation Order (`integrate/hopscot-v1`)

1. Branch `integrate/hopscot-v1` from `60933e3` (`hopscot-dev`) and commit this plan first.
2. Commit the preserved local non-`hopscot-ui` uncommitted changes (`input-emulation/*`, `src/design_sync.rs`, `lan-mouse-gtk/src/lib.rs`, `docs/plans/2026-12-13-hopscot-product-roadmap.md`, `docs/testing/2026-12-13-thinkpad-gui.md`) on `integrate/hopscot-v1`.
3. Reset `hopscot-ui/` (verified byte-identical to `d27bce0`) and merge `--no-ff gui/antigravity-wip` (`d27bce0`), preserving the `55de747..d27bce0` history cleanly.
4. Merge `--no-ff core/file-transfer` (`582ef5e`), bringing in both `core/clipboard` (`352c9c5`) and `core/file-transfer` (`582ef5e`), resolving expected conflicts in `lan-mouse-gtk/src/lib.rs`, `hopscot-ui/src/main.rs`, and `src/design_sync.rs` without dropping any feature arms or truncation fixes.
5. Port the live clipboard IPC wiring delta (`git diff 55de747..1cd1d72 -- hopscot-ui/src/clipboard_fixture.rs hopscot-ui/src/main.rs`) onto `integrate/hopscot-v1` while retaining `d27bce0`'s monochrome theme, logo, 18-effect `design.rs`, `crossing_playground.rs`, and `tray_preview.rs`.
6. Verify baseline builds and tests on `integrate/hopscot-v1` before touching feature code.

## 3. File Transfer Completion & Fixes (Milestone 1)

Starting from `core/file-transfer` (`582ef5e`), close remaining gaps across IPC, daemon, and CLI:
- **Unsolicited offer/progress push events**: Add `TransferReceiverState { enabled, directory }`, `FrontendRequest::GetTransferState`, and `FrontendEvent::TransferUpdated { receiver, transfers }` in `lan-mouse-ipc/src/lib.rs`. Wire a `FileTransfer` change notifier into `Service` (`src/service.rs`) covering `enable`, `disable`, `offer`, `accept`, `publish`, `set_decision`, `cancel_remote`, `expire` (including the 3s periodic sweep), `set_peers`, `start_send`, `update_outgoing`, `UploadLease::drop`, and `upload` progress/publish.
- **`Sync` burst ordering & port change**: Emit `FrontendEvent::TransferUpdated` in `Service::sync_frontend()` **before** `FrontendEvent::AuthorizedUpdated` so `lan-mouse-cli::drain_sync()` drains the full burst cleanly. Emit `TransferUpdated` immediately in `Service::change_port` when `self.file_transfer.disable()` runs.
- **Validation & defensive edge cases**: Reject empty directory paths in `FileTransfer::enable`; handle 0-file manifests defensively in `http.rs::send_accepted`; keep `lan-mouse-cli` ignoring `TransferUpdated` while waiting for targeted `FrontendEvent::FileTransfer` replies and expose receiver status cleanly (`transfer status` / `list`).
- **Tests**: Add unit tests for unsolicited update notification, receiver state, disable-during-upload cleanup, port change listener stop, 0-byte/empty-dir transfers, and destination collision safety.

## 4. GUI Unification & File-Transfer Controls (Milestone 2)

Implement pending file-transfer controls in `hopscot-ui` using the monochrome `gui/antigravity-wip` palette (`Palette::hopscot`) with zero new dependencies (`--locked`):
- Add `hopscot-ui/src/file_transfer.rs` (`FileTransferUi`) with env-resolved default download folder (`XDG_DOWNLOAD_DIR` / `HOME` / `USERPROFILE`), `~/` expansion and absolute-path validation, multi-path `Vec<PathBuf>` staging plus drag-and-drop (`dropped_files`), locked destination input while receiver is enabled, persistent inline error display, byte/progress formatting, and per-transfer `Accept`/`Decline`/`Cancel` actions.
- Wire `GetTransferState`, `FileTransfer(...)`, `FrontendEvent::FileTransfer`, `FrontendEvent::TransferUpdated`, global incoming-offer notice, and the `Devices` `FILE TRANSFER` inset card in `hopscot-ui/src/main.rs` (with graceful `!capabilities.file_transfer` fallback).
- Add `"Send file…"` (`TrayAction::SendFile`) in `hopscot-ui/src/tray_preview.rs` routing to `Page::Devices`.

## 5. Verification, `main` Update & Cleanup Plan (Milestone 3)

- Run full Linux KDE build (`cargo build --locked --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation,gtk_crossing_overlay`), `hopscot-ui` tests and examples, `hopscot --lib` and `lan-mouse-cli`/`lan-mouse-ipc` tests, `cargo check --locked --target x86_64-pc-windows-gnu --no-default-features -p hopscot`, and `cargo fmt --check`.
- Test SSH reachability to `192.168.0.102` (without guessing credentials if none are configured) and record results in `docs/testing/2026-12-13-integration-verification.md`.
- Only after all checks pass: fast-forward/merge `integrate/hopscot-v1` into `main` (and `hopscot-dev`), never force-pushing or rewriting shared history; remove merged feature worktrees (`hopscot-clipboard`, `hopscot-file-transfer`, `hopscot-gui-wip`) and redundant local branches while leaving `origin/*`, `rename-hopscot`, `pr-*-hopscot`, `input-test-2026-12-07`, and the 6 archive worktree branches untouched.
