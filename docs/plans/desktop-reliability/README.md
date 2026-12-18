# Hopscot desktop reliability implementation handoff

Baseline: v0.11.2, b769770, Linux and Windows only. The release workflow completed and published the three installer architectures. The independent Rust workflow failed formatting, Clippy and the Windows wrong-code pairing regression. The real laptop acceptance matrix remains incomplete.

This is the ordered fix plan for Codex, Antigravity or another implementation agent. Read the repository AGENTS.md before editing. Preserve untracked design archives, existing peer configuration, user data, upstream attribution, the native tray ADR and the existing authenticated transports. Treat current source and observed behavior as authoritative if they differ from this plan. No protocol or crypto changes without the user's explicit approval. No macOS implementation in these tasks.

## Order and state

| Order | Handoff | State |
|---|---|---|
| 01 | [CI and pairing reliability](01-ci-and-pairing.md) | Implemented; Windows runtime/CI verification pending |
| 02 | [Input handoff and recovery](02-input-recovery.md) | Targeted fixes implemented; physical verification pending |
| 03 | [Paired identity and workspace replication](03-workspace-trust.md) | Targeted fixes implemented; physical verification pending |
| 04 | [Network diagnostics and direct Ethernet](04-network.md) | Diagnostics implemented; cable testing pending |
| 05 | [Clipboard and file transfer](05-sharing.md) | Send identity fix implemented; physical sharing and retry UX pending |
| 06 | [Installation, lifecycle and signing](06-release-lifecycle.md) | Linux upgrade lifecycle improved; physical install/signing pending |
| 07 | [Performance, accessibility and visuals](07-performance-and-visuals.md) | Planned |
| 08 | [Optional extensions and remaining product decisions](08-extensions.md) | Planned, scope approval where needed |

## Operating instructions

- Work one priority at a time. Within a priority, reproduce, identify the root cause, implement the smallest complete fix and run focused checks. Then record evidence and move to the next.
- A module should hide actual behavior behind a smaller interface. Do not add a facade that merely moves the same decisions to callers. Reuse concrete OS adapters, preserve safety and prefer a small diff.
- Real laptop checks may be reserved for the maintainer. Record them explicitly as pending and continue independent implementation. Do not claim device behavior from compilation or dummy-backend tests.
- Keep commits scoped. Recheck branch and working tree before editing. Do not deploy, overwrite releases or reset pairing/configuration without explicit authorization. Existing releases are historical artifacts.
- At any interruption, leave this index updated with completed and outstanding work, commit hashes, exact command results and the next actionable step. Do not infer a remaining usage quota without a measurement.
- Use `docs/testing/` for durable test results with commit/date, platform and network. Keep raw logs, credentials, fingerprints and private machine details local.

## Evidence

- [v0.11.2 release](https://github.com/hopscot-app/hopscot/releases/tag/v0.11.2)
- [Successful release pipeline](https://github.com/hopscot-app/hopscot/actions/runs/50253703890)
- [Failed Rust CI (Windows test, formatting and Clippy)](https://github.com/hopscot-app/hopscot/actions/runs/50253704341)
- [Failed Nix cache pipeline](https://github.com/hopscot-app/hopscot/actions/runs/50253704373)
- [Previous network recovery verification](../../testing/2026-12-18-network-recovery.md)
- [Product roadmap](../2026-12-13-hopscot-product-roadmap.md)
- [Native tray ADR](../../adr/ADR-001-native-system-tray.md)

## End-of-session checklist

- [x] Eight priority-specific handoff documents and index committed.
- [x] Format both workspaces, correct identified lint issues, add Linux/Windows GUI test job.
- [x] Implement explicit bounded wrong-code rejection and preserve the existing authenticated pairing.
- [x] Release input on capture exit, discard stale connection events, stop forwarding ended EIS activation.
- [x] Consolidate identity resolution, recover missing workspace membership from a verified peer response, deliver global removal after the original remover goes offline.
- [x] Separate authenticated control observations from input-backend status and show routes, address candidates and failure reason.
- [x] Use stable paired fingerprint for tray send and daemon-authoritative known addresses for GUI, tray and CLI.
- [x] Final Linux aggregate checks on 6cf8df7: 94 workspace tests passed, 1 ignored; 34 GUI tests passed; strict all-features Clippy passed; Windows GNU daemon cross-check passed. Updated remote CI and actual Windows desktop runtime remain pending.
- [ ] Verify actual Linux/Windows physical pairing, input, cable/Wi-Fi failures, clipboard/files, shared screen geometry, multi-device removal/rejoin and custom shortcut.
- [ ] Finish file retry UX (current failure is displayed and paths can be selected again; one-click restaging of asynchronous failure is not implemented).
- [ ] Installer and lifecycle clean-machine acceptance, check SignPath approval, verify actual signatures.
- [ ] Performance benchmarks, visual/accessibility checks and native Wayland overlay decision.
- [ ] Scope and implement optional later feature decisions in 08 with approval where required.
- [ ] Fix or revisit Nix Intel macOS cache failure when macOS work resumes; current user deferred Mac work.

The follow-up release preparation adds [the manual v0.11.3 acceptance checklist](../../testing/v0.11.3-desktop-acceptance.md), [Antigravity continuation prompt](CONTINUE_WITH_ANTIGRAVITY.md), and an automatic Linux upgrade shutdown after staging the verified package. Remaining work is the manual desktop acceptance, final remote CI, retry UX improvements, signing, actual performance measurement, and approved optional extensions. Pre-existing design ZIPs are preserved. No installation or pairing reset was performed.
