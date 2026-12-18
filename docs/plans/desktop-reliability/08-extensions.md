# 08 — Remaining product decisions

These are potential extensions, separate from fixing the existing desktop product. Implement after P0/P1 stability and after confirming any required wire/backend scope.

| Item | Existing state | Design and acceptance |
|---|---|---|
| Resumable file transfer | Interrupted transfer fails and can retry from beginning | Define authenticated transfer identity, validated range offsets, checksums, durable partial state, stop/restart policy and receiver consent. Never publish incomplete files or overwrite existing files. New wire messages require approval. Test interrupted transfers, concurrent resume, stale partial and corrupted bytes. |
| Native Wayland crossing animation | Existing Linux overlay uses XWayland | Evaluate available compositor APIs on KDE, preserve input capture and reduced motion, no click interception. Native backend scope requires approval. |
| Pressure-trigger crossing effects | Existing effects play at crossing; pressure is deferred in roadmap | Define non-blocking observed pressure and reset; ensure no delay to handoff and no stuck state. Compare visual behavior and frame cost. |
| Network relay for isolated LAN | Direct LAN only; hotspot/cable workaround exists | Discuss deployment and threat model, preserve existing exact peer authentication, decide if overlay route integration suffices. Protocol/crypto changes require approval. |
| Broader Linux desktop support | KDE Wayland primary target, some existing other backends | Test present backend support first. Obtain scope approval for new or modified backends, validate recovery and actual platform requirements. |
| Windows signing | Existing SignPath request and CI integration | Wait for provider approval, confirm certificate and policy, verify actual signed installer. |

macOS is covered by the separate macOS roadmap. Do not treat Android as a desktop fix. Record intentional deferrals and user decisions; do not invent new product requirements.
