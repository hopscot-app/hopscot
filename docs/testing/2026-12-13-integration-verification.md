# Hopscot Integration Build & Automated Verification

- **Date**: 2026-12-13
- **Branch**: `integrate/hopscot-v1`
- **Verified code commit**: `d2b6153` (`feat(ui): wire monochrome file-transfer controls, offer banner, and tray action`)
- **Acceptance tests commit**: `cc31ba0` (`test(file-transfer): add IPC contract, CLI, and daemon acceptance tests`)
- **Host**: Arch Linux (KDE Plasma / Wayland, `x86_64-unknown-linux-gnu`)
- **References**:
  - `docs/plans/2026-12-13-hopscot-integration-plan.md`
  - `docs/testing/file-transfer.md`

---

## 1. Builds Verified

| Target / Profile | Command | Result | Artifact |
| --- | --- | --- | --- |
| Linux daemon/CLI dev (with crossing overlay) | `cargo build --locked --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation,gtk_crossing_overlay` | PASS | `target/debug/hopscot` (335M) |
| Linux daemon/CLI release | `cargo build --release --locked --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation` | PASS | `target/release/hopscot` (11M) |
| `hopscot-ui` dev | `cargo build --locked --manifest-path hopscot-ui/Cargo.toml` | PASS | `hopscot-ui/target/debug/hopscot-ui` (248M) |
| `hopscot-ui` release | `cargo build --release --locked --manifest-path hopscot-ui/Cargo.toml` | PASS | `hopscot-ui/target/release/hopscot-ui` (15M) |
| `hopscot-ui` examples | `cargo check --locked --manifest-path hopscot-ui/Cargo.toml --examples` | PASS | `crossing_playground` checked |
| Windows cross-compile check | `cargo check --locked --target x86_64-pc-windows-gnu --no-default-features -p hopscot` | PASS | 0 errors (1 pre-existing `dead_code` warning on `start_service` at `src/main.rs:129`) |

---

## 2. Automated Test Suites

### 2.1 File-Transfer Acceptance & Contract Suites (`cc31ba0`)

- `cargo test --locked -p lan-mouse-ipc --test transfer_contract`: **5 passed, 0 failed**
- `cargo test --locked -p lan-mouse-cli --test transfer_cli_acceptance`: **2 passed, 0 failed**
- `cargo test --locked --test file_transfer_acceptance --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation`: **3 passed, 0 failed** (1.60s; `CARGO_BIN_EXE_hopscot` built with the feature-scoped flags)

### 2.2 Workspace & Library Suites

- `cargo test --locked --no-default-features --features gtk,libei_capture,libei_emulation,rdp_emulation,gtk_crossing_overlay -p hopscot --lib`: **40 passed, 0 failed, 1 ignored** (`clipboard::tests::kde_adapter_binds_without_enabling_clipboard_reads`, requires a KDE Wayland session)
- `cargo test --workspace --locked`: **73 passed, 0 failed, 1 ignored**
  - `hopscot` (`src/lib.rs`): 40 passed, 0 failed, 1 ignored
  - `hopscot` (`tests/file_transfer_acceptance.rs`, default features / `CARGO_BIN_EXE_hopscot`): 3 passed, 0 failed
  - `input-capture`: 2 passed, 0 failed
  - `input-emulation`: 9 passed, 0 failed
  - `input-event`: 5 passed, 0 failed
  - `lan-mouse-cli`: 5 unit + 2 acceptance passed, 0 failed
  - `lan-mouse-ipc`: 1 unit + 5 contract passed, 0 failed
  - `lan-mouse-proto`: 1 passed, 0 failed
  - `lan-mouse-gtk` & `hopscot` bin (`src/main.rs`) & doc-tests: 0 tests
- `cargo test --locked --manifest-path hopscot-ui/Cargo.toml`: **15 passed, 0 failed** (1 in `src/lib.rs`, 14 in `src/main.rs`)

### 2.3 Formatting Check (`cargo fmt --check`)

- Root workspace (`cargo fmt --check`): exits 1 solely for 1 pre-existing line-wrapping diff in untouched `lan-mouse-gtk/src/macos_privacy.rs:331`; the three new acceptance test files pass `rustfmt --edition 2021 --check` with 0 diffs.
- `hopscot-ui` (`cargo fmt --check --manifest-path hopscot-ui/Cargo.toml`): exits 1 on pre-existing diffs in `design.rs`, `main.rs`, `titlebar.rs`, `tray_preview.rs`, and `widgets.rs`; `hopscot-ui/src/file_transfer.rs` passes `rustfmt --edition 2024 --check` with 0 diffs.

---

## 3. Skipped / Deferred Checks (Windows Box Offline)

- **Windows SSH build/check and physical Linux ↔ Windows hardware testing**: **Skipped** — the Windows test box is offline during this integration verification pass.
- Pending physical hardware verification (see `docs/testing/file-transfer.md` checklist):
  - Windows ↔ KDE bidirectional file transfer (single file, nested directory with empty subdir, >1 MiB payload while sharing keyboard/mouse)
  - Windows firewall TCP port `4242` rule, wrong-certificate refusal, side-by-side cancel/decline, collision preservation, Wi-Fi loss recovery, and `hopscot-ui` interactive GUI verification on live desktop.
