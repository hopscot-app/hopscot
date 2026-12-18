# 01 — CI and pairing reliability (P0)

## Evidence

Release v0.11.2 compiled and published. Separate Rust CI on b769770 failed on Windows: `pairing::tests::bad_codes_never_pair_and_exhaust_the_window` expected `PairError::Authentication`, received `Err(TimedOut)`. Windows library results 48 passed, 1 failed; Ubuntu tests passed. Rustfmt and Clippy failed. Windows Clippy flagged a single-pattern match in lan-mouse-cli; Ubuntu reported manual non-exhaustive, manual is-multiple-of and type complexity in input-emulation. CI root workspace excludes the separate egui workspace. Nix Binary Cache failed independently. See index for run links.

## Design and implementation

1. Read `src/pairing.rs` (host/join/exchange, retry/close, timeout and bad-code tests), `src/service.rs::start_pairing/handle_pairing_update`, `lan-mouse-ipc/src/lib.rs` constants. Trace the lifecycle on both ends after wrong code, including DTLS close and listener acceptance. Establish whether the observed timeout is a lost close/error, attempt consumed by failed handshake, or another cause. Preserve 120-second code lifetime and attempt limit, CPace authentication, exact cert identity, and save acknowledgements.
2. Reproduce on Windows CI or local target when available. Use focused tests and non-sensitive stage logging. Never log pairing codes or derived keys. Do not merely widen the assertion or increase timeout to turn a failure green. A timeout before authentication is a network error; an explicit code rejection should be reported accurately. Ensure retries cannot save an unauthenticated peer or permit unlimited guesses.
3. Fix formatting and actionable Clippy findings with small, reviewable changes. Run both workspaces' checks. Inspect Nix failure logs; repair supported packaging or report precise external/deprecated dependency blocker. Keep unrelated platform work out of scope.
4. Extend Rust CI to run the separate GUI workspace's locked tests/checks on Linux and Windows. Use the release feature combinations and installed dependencies. Do not bypass checks or mark failure as success.

## Checks

- `cargo test --locked --no-default-features --features libei_capture,libei_emulation,rdp_emulation -p hopscot --lib pairing::tests` on Linux.
- `cargo test --locked --no-default-features -p hopscot --lib pairing::tests` on Windows; wrong codes, expiry, cancellation, self-pairing, successful persistence and failed save.
- Repeat the focused wrong-code regression to catch timing failures; preserve explicit expected error where justified.
- `cargo test --locked --no-default-features --features libei_capture,libei_emulation,rdp_emulation --workspace`
- `cargo test --locked --manifest-path hopscot-ui/Cargo.toml`
- `cargo fmt --all --check`, `cargo fmt --manifest-path hopscot-ui/Cargo.toml --check`, relevant Clippy commands, `git diff --check`
- Verify real pairing in both directions when hardware is available. No deployment required to complete developer checks.

Acceptance: clear pairing errors, no incomplete or unauthorized trust, bounded retries, known supported CI checks pass. Record any Windows/hardware checks still pending.

## Implementation progress (2026-12-18)

- Approved HSP2 rejection handling: a joiner that cannot verify the CPace tag sends an empty AUTH_REJECTED message, retries briefly while waiting for host closure, and retains the Authentication error. Host exits the attempt on the message; pairing authentication and persistence conditions are unchanged. Previous peers ignore the new failure message; successful exchanges remain unchanged. The host's active exchange also respects the overall code deadline.
- Source evidence: webrtc-util 0.11.0 UDP listener read_loop breaks on any recv_from error. A late DTLS response to a closed Windows UDP port is a plausible explanation for the CI timeout. The Windows runner has not reproduced or confirmed the causal chain on this patch.
- Both workspaces formatted; Rust CI now includes locked GUI tests for Linux and Windows. The stale GUI status test now checks Paired, Input unavailable, Connected and Offline, consistent with v0.11.2 behavior. Corrected local Clippy findings; existing functions with legitimately explicit parameters use narrowly scoped lint allowances.
- Linux focused pairing tests: 5 passed. Scoped Linux root workspace: 91 passed, 1 ignored, 0 failed (including all seven acceptance tests). GUI: 33 passed, 0 failed. Scoped strict Clippy and Windows GNU daemon cross-check passed. Root all-features strict Clippy passed on Linux. Actual Windows runtime test and the updated GitHub workflow remain pending.
- Nix log confirms Nixpkgs 26.11 drops x86_64-darwin. Mac platform changes are deferred by user request. Leave this failure documented rather than changing Mac packaging in this task.

## v0.11.3 CI follow-up

On release commit 2d3708e, Windows runtime tests and Windows GUI tests both passed in GitHub Actions, and formatting/Linux Clippy passed. Windows Clippy exposed a type-complexity warning in input-capture/src/windows/display_util.rs. A follow-up aliases the existing function pointer type; Windows GNU cross-target strict Clippy passed. Native CI after the follow-up and physical desktop pairing remain to be checked. macOS-specific lint/cache failures remain deferred.
