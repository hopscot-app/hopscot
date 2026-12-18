# 06 — Installation, lifecycle and Windows signing (P1)

v0.11.2 has Windows x64 installer and Linux x64/ARM64 packages and SHA-256 checksums published. SignPath approval is external and still needs confirmation. Windows elevated mode already has a script. Native tray close modes were accepted in ADR-001; keep normal hide and performance exit behavior.

## Steps

- Inspect `.github/workflows/release.yml`, `.github/workflows/rust.yml`, `scripts/install-linux.sh`, `scripts/package-linux.sh`, Windows packaging and `hopscot-ui/src/{main,tray}.rs`. Check release version and lockfile, artifact names/checksums and signing path. Ensure a successful tagged build is gated by the intended verification workflow if agreed.
- Verify normal installation and upgrade, GUI launching correct daemon, single daemon instance, IPC readiness, startup/login expectations, process shutdown, tray reopen in both modes, no stale tray if GUI starts/stops, app icon, UI prefs and logging. Preserve config and fingerprint for upgrade; explicit reset only for user-approved clean-slate testing.
- Verify uninstaller stops active GUI/daemon, removes installed files and correctly honors preserve/reset contract. Check firewall rules and no orphaned processes/listeners after uninstall. Never delete unrelated data.
- Inspect signing status using existing workflow variables and external approval evidence. Use SignPath only with actual approved credentials/policies; test signed artifact with Windows signature verification. Do not expose signing secrets or substitute self-signed files as trusted. No release until requested by maintainer.
- Update setup, release notes and test evidence. Check fresh install and upgrade from v0.11.2 on both operating systems, rollback where supported, repeat launch/reboot. Record what actually happened on Windows elevated and normal desktops.

Blocked item: SignPath application acceptance/certificate availability must be confirmed by maintainer/provider. Implement independent improvements first.

## v0.11.3 follow-up

- Linux upgrades now prepare the package and desktop metadata first, then stop installed GUI and daemon before the current symlink is replaced. The daemon receives SIGINT, the existing graceful shutdown path; the packaged user systemd unit uses the same signal. Installed process matching remains scoped to the Hopscot install.
- Release downloads use the canonical hopscot-app/hopscot repository. The installer preserves pairing and preferences.
- bash syntax and diff checks passed. Actual clean-machine install/upgrade/uninstall, Windows lifecycle and boot behavior require manual validation using the release acceptance checklist. Repository signing variables/secrets were absent when inspected, so trusted signing is still pending.
