# Hopscot

Cross-platform software KVM (one keyboard and mouse, shared clipboard, and LAN file transfer) for KDE Plasma (Wayland) and Windows.

![Hopscot UI](screenshots/hopscot-ui.png)

## Overview

Hopscot is Revanth Roshan’s Rust software KVM for controlling multiple computers on a local network. It uses WebRTC.rs’s DTLS implementation for encrypted input over UDP and adds 6-digit pairing, bidirectional clipboard sync, and peer-to-peer file transfers. The transport builds on an adaptation of Lan Mouse, the crossing animations draw from Beamer, and the native desktop UI adapts elements of ytm-rs.

- **Daemon & CLI**: Root Rust workspace (`hopscot`, `hopscot cli`, `hopscot daemon`).
- **Desktop GUI**: Native `egui`/`eframe` application in `hopscot-ui/` (`hopscot-ui`), featuring a monochrome theme, Pair a device (6-digit LAN code + SHA-256 verification), Workspace arrangement canvas, Devices (clipboard & file-transfer controls), 18-effect crossing visuals, and Diagnostics.

## Documentation

- [Product roadmap](docs/plans/2026-12-13-hopscot-product-roadmap.md)
- [Build and setup](docs/SETUP.md)
- [GUI brief and Antigravity handoff](docs/ui/ANTIGRAVITY-HANDOFF.md)
- [Device pairing](docs/testing/code-pairing.md)
- [Hardware validation](docs/testing/hardware-2026-12-13.md)
- [Performance measurements](docs/testing/performance-2026-12-13.md)
- [Integration verification](docs/testing/2026-12-13-integration-verification.md)

## Features & Architecture

- **Input sharing**: Edge-based screen switching using `libei` / InputCapture portal v2 on KDE Plasma Wayland and low-level hooks / `SendInput` on Windows.
- **Encryption & pairing**. Input traffic uses WebRTC.rs DTLS over UDP with pinned SHA-256 certificate fingerprints. Code pairing uses a 6-digit code with a two-minute expiry. File transfers use a separate TLS connection.
- **Shared workspace**: Arrange screens from any paired computer. Apply saves the layout locally and synchronizes it to every workspace member, including after reconnection. Any member can invite a computer by code, granting mutual workspace trust. Removing a member revokes its workspace trust everywhere as the remaining members reconnect.
- **Clipboard sync**: Opt-in per paired peer, plain-text up to 64 KiB, synced immediately while active.
- **File transfer**: Peer-to-peer file and folder transfers with explicit receiver offer/accept/decline/cancel and progress tracking.
- **Direct Ethernet and reconnection**: Pair over a direct cable or Wi-Fi, discover address changes with DNS-SD, prefer IPv4 link-local connections, and return control locally when a connection fails. See [direct Ethernet setup](docs/SETUP.md#direct-ethernet).

## Install Hopscot

**Windows x64:** Download and run `Hopscot-Setup-x86_64.exe` from [Releases](https://github.com/revanthlol/hopscot/releases). Setup installs the desktop app and its background daemon and CLI together for the current user. Open **Hopscot** from the Start menu. Remove it from **Settings → Apps → Installed apps**. Pairing and preferences are preserved during upgrades and uninstall.

**Linux x64 or ARM64:** Run the installer as your desktop user. It downloads a prebuilt package and checks its SHA-256 checksum before installing.

```sh
curl -fsSL https://raw.githubusercontent.com/revanthlol/hopscot/main/scripts/install-linux.sh | bash -s -- --from-release
```

To install a prerelease, pass its GitHub release tag in place of `--from-release`.

```sh
curl -fsSL https://raw.githubusercontent.com/revanthlol/hopscot/main/scripts/install-linux.sh | bash -s -- --tag=RELEASE_TAG
```

Open **Hopscot** from your app menu. Upgrades prepare the new package before stopping the installed GUI and daemon. To uninstall, run the same script with `--uninstall`. It closes Hopscot, stops its daemon, and preserves your pairing and preferences.

## Code signing policy

See the [Windows code signing policy](docs/CODE_SIGNING.md) for approval status, signing scope, and how release installers are verified.

## Building from Source

### Linux (KDE Plasma Wayland)

Development build:

```sh
cargo build --locked --no-default-features \
  --features libei_capture,libei_emulation,rdp_emulation
cargo build --locked --manifest-path hopscot-ui/Cargo.toml
```

Release build:

```sh
cargo build --release --locked --no-default-features \
  --features libei_capture,libei_emulation,rdp_emulation
cargo build --release --locked --manifest-path hopscot-ui/Cargo.toml
```

### Windows

Development / release build (daemon & CLI):

```sh
cargo build --locked --no-default-features
cargo build --release --locked --no-default-features
```

GUI:

```sh
cargo build --release --locked --manifest-path hopscot-ui/Cargo.toml
```

## Usage

### Daemon & GUI

Start the background service:

```sh
hopscot daemon
```

Open Hopscot from your app menu or run `hopscot-ui`. The desktop app starts its daemon automatically. Set `HOPSCOT_HIDDEN=1` to start it hidden. Debug logging uses `HOPSCOT_LOG_LEVEL=debug`.

### Command Line Interface

```sh
hopscot cli help
hopscot cli <cmd> help
```

From PowerShell with the Windows setup installation:

```powershell
& "$env:LOCALAPPDATA\Programs\Hopscot\hopscot.exe" cli --help
```

### Systemd User Service (Linux)

```sh
cp service/hopscot.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now hopscot.service
```

> [!Important]
> Ensure `ExecStart` in `hopscot.service` points to your installed `hopscot` binary path.

### Desktop Icon & Entry (Linux)

```sh
sudo mkdir -p /usr/local/share/icons/hicolor/scalable/apps
sudo cp resources/io.github.revanthlol.Hopscot.svg /usr/local/share/icons/hicolor/scalable/apps/
sudo mkdir -p /usr/local/share/applications
sudo cp io.github.revanthlol.Hopscot.desktop /usr/local/share/applications/
```

## Configuration

- **Linux config**: `~/.config/hopscot/config.toml` (or `$XDG_CONFIG_HOME/hopscot/config.toml`)
- **Linux cache (portal tokens)**: `~/.cache/hopscot/` (or `$XDG_CACHE_HOME/hopscot/`)
- **Windows config & certificates**: `%LOCALAPPDATA%\hopscot\`
- **Default UDP port**: `4242` (code pairing uses `4243` UDP)

### Example `config.toml`

```toml
release_bind = [ "KeyA", "KeyS", "KeyD", "KeyF" ]
port = 4242

[authorized_fingerprints]
"bc:05:ab:7a:a4:de:88:8c:2f:92:ac:bc:b8:49:b8:24:0d:44:b3:e6:a4:ef:d7:0b:6c:69:6d:77:53:0b:14:80" = "thinkpad-win11"

[[clients]]
position = "right"
hostname = "thinkpad-win11"
activate_on_startup = true
ips = ["192.168.0.102"]
port = 4242
```

## Known Limitations

- **Windows UAC / lock screen**: `SendInput` cannot deliver input to elevated windows, UAC prompts, or the lock screen unless running elevated.
- **Windows cursor visibility**: The Windows cursor can be invisible when no physical mouse is attached.
- **X11 capture**: Emulation only; input capture on X11 is not supported.

## Attribution

Hopscot is based on a Rust adaptation of [Lan Mouse by feschber](https://github.com/feschber/lan-mouse) (GPL-3.0). The desktop theme, widgets, and scroll behavior adapt [ytm-rs](https://github.com/grapedjuice/ytm-rs), with source credits in the [UI attribution map](hopscot-ui/UPSTREAM.md). Crossing effects draw inspiration from and adapt work from [Beamer](https://github.com/kalkman-code/beamer). See the [crossing effect source notes](docs/plans/2026-12-12-windows-core-and-feature-discussion.md).

License is `GPL-3.0-or-later`; `LICENSE`, existing copyright notices, and upstream commit history are preserved.

### Hopscot Changes & Integrated Upstream PRs

- Added Hopscot’s desktop branding and per-user installers for Linux and Windows.
- Built the native monochrome `egui`/`eframe` desktop GUI (`hopscot-ui`) and removed the legacy GTK4/libadwaita frontend.
- Added 6-digit LAN code pairing, bidirectional plain-text clipboard sync, LAN file transfer, and 18-effect crossing visuals.
- Integrated upstream PRs `#515` (InputCapture v2 `restore_token` persistence), `#516` (`SendInput` fail-fast), and `#533` (outgoing peer fingerprint verification).
