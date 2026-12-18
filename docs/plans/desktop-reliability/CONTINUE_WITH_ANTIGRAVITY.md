# Continuation prompt for Antigravity

Copy the text below into the implementing session.

---

You are working on Hopscot, a Rust desktop software KVM with egui GUI and local daemon. Repo: /home/rev/Documents/projects/hopscot; origin hopscot-app/hopscot. Read AGENTS.md, check branch/HEAD/status and remote refs, read the [priority index](README.md), [v0.11.3 acceptance checklist](../../testing/v0.11.3-desktop-acceptance.md), and latest release notes. Start from dev and use a scoped branch. Preserve untracked design archives, archived worktrees, current configuration/certificates, required upstream credits and existing authenticated TLS/DTLS. No new protocol/crypto changes without approval. macOS deferred.

Prior implementation: explicit bounded pairing rejection, stale input connection event rejection and release on exit, unified verified paired identity, authenticated missing workspace recovery after restart, revocation delivered even when remover offline, diagnostics and stable tray send identity. Recheck actual CI and latest release assets; historical test results apply only to the tested revision.

1. Fix actual final Rust/GUI CI failures, especially Windows wrong-code pairing and native runtime. Record exact commands/results. Do not suppress failures.
2. Use maintainer hardware results and logs from the checklist. Diagnose actual observed issues, prioritizing local input recovery, certificate trust, geometry and networking. Verify real clipboard/transfer and shared effects.
3. Finish transfer retry UX if requested: restage exact sources of failed job, keeping unrelated newly added files. Retain one outgoing transfer, consent, TLS and no overwrite. Do not weaken recipient identity.
4. Complete install/upgrade/uninstall/login behavior on both platforms. SignPath requires approval and credentials; inspect status without exposing secrets. Verify actual signatures if configured.
5. Measure idle and active runtime cost and crossing visuals before optimizing. Preserve native tray ADR and branding. Scope optional extensions individually and obtain approval for new wire/backend requirements.

Use small meaningful changes and focused tests. Record actual coverage separately from CI and physical validation. Update handoff index and dated test notes. When shipping is authorized, fast-forward main/dev, version and tag, publish release through existing workflow, confirm actual assets and signing status. Avoid force pushes and preserve config. Do not replace installations or reset devices unless requested.

---
