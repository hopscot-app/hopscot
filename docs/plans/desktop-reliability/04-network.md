# 04 — Network diagnostics and direct Ethernet (P1)

The existing implementation supports IP transport, mDNS discovery, certificate-authenticated address fallback and IPv4 link-local preference. Direct cable operation depends on compatible addresses; it does not reconfigure adapters. DNS-SD hints are untrusted until DTLS/TLS authentication. Preserve those properties.

## Investigation and changes

- Read `src/discovery.rs`, `src/client.rs`, `src/connect.rs`, `src/peer_control.rs`, `src/service.rs`, `hopscot-ui/src/main.rs` Diagnostics, `docs/SETUP.md#direct-ethernet`. Inventory current candidate addresses and how active route is selected.
- Expose selected authenticated address, known candidates, whether route is IPv4 link-local and actionable last connection failure in existing diagnostics. Distinguish input backend state from authenticated reachability and file-receiver state. Avoid false Online labels and identifying a physical interface as Ethernet merely from its address.
- Check route fallback and stale discovery expiration. Preserve configured addresses, pairing identity and current session safety. Do not add network reconfiguration or automatic firewall exceptions without necessity.
- Use existing mDNS and current address-resolution seams; avoid another discovery system. Keep default UDP 4242 input/control, UDP 4243 pairing, TCP 4242 files and UDP 5353 discovery.

## Verification

Test candidate fallback, address changes and certificate mismatch via existing tests. Real hardware: link-local direct cable with no router, both Ethernet and Wi-Fi present, unplug each in turn during active capture, no link for a period, replug, peer IP changes, sleep/wake. Record selected route and time until local control. Verify subsequent intentional crossing and transfer without re-pairing. Check firewall and isolated network guidance with actual observations. Relay/overlay transport is a separate feature in 08.

## Implementation progress

- Diagnostics now uses authenticated peer-control observations and active input association separately from remote emulation availability. It shows current input route (including IPv4 link-local), all known address candidates, local sharing preference, remote backend readiness and last control probe outcome/error. No claim that link-local necessarily means a physical Ethernet adapter.
- Optional IPC probe error is backward-compatible with older serialized client state; the network protocol is unchanged. Redacted diagnostic report keeps counts and local status without addresses or fingerprints.
- Linux daemon check passed; GUI tests 34 passed, zero failed, including probe-vs-input regression. Earlier authenticated address fallback and reconnection tests passed. Physical direct cable, interface changes and reconnect latency remain unverified.
