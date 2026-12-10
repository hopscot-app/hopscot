# Hopscot six-digit pairing: protocol design review

Status: **approved for candidate implementation**. The original review is kept below; the implemented choices are recorded at the end.

## Recommendation

Do not add a hand-written PAKE or begin exchanging six-digit codes over the existing authenticated DTLS session. Today both DTLS endpoints reject an unknown certificate before application messages can be read. Pairing therefore needs a distinct, short-lived unauthenticated admission path before it can authenticate and pin the peer. That admission path is the main protocol change, not a small addition to the current fingerprint prompt.

Keep manual fingerprint authorization as the only pairing path until this review is accepted and the transport design is specified. Never turn off certificate verification on the established input-control channel.

## Threat model and required properties

- A nearby LAN attacker can observe, drop, replay, reorder, and inject UDP datagrams, run a rogue Hopscot-like listener, and repeatedly guess the six-digit code.
- The code is a short-lived user-verification secret, not a high-entropy device key. Rate limiting must be enforced by the device issuing the code and survive reconnect attempts for the full pairing window.
- A successful exchange must authenticate the exact two device certificates and the pairing session, not merely prove that both endpoints know the displayed code. Bind the protocol role, protocol version, both certificate fingerprints, both nonces, and all PAKE messages into a transcript and key confirmation.
- Expired, consumed, mismatched, or rate-limited sessions fail closed. A pairing attempt must never grant input control by itself.
- Only after mutual key confirmation may each endpoint persist the other endpoint's SHA-256 fingerprint through the existing authorization store.

## Existing transport constraint

`LanMouseListener` configures DTLS client authentication as required and verifies the client certificate against `authorized_fingerprints`; the outbound connector applies the same policy. A new peer is rejected during the DTLS handshake, before a PAKE message could be exchanged. A design must choose and specify one of:

1. a separate temporary pairing listener/port with a tightly scoped certificate-admission callback and a distinct message protocol; or
2. a carefully constrained DTLS mode that admits an unpinned certificate only into a pairing-only state, disables all input events until pairing succeeds, then closes and reconnects through normal pinned DTLS.

Option 2 reuses less socket plumbing but increases state-machine and downgrade risk. The implementation review should prefer a separate pairing-only endpoint unless platform constraints demonstrate otherwise. Both options need source and destination certificate fingerprints from the same authenticated DTLS channel that carried the PAKE exchange.

## Candidate primitives

### 1Password `cpace`

The 1Password implementation reports a Cure53 audit with no significant findings and implements CPace over Ristretto255 with SHA-512 plus explicit mutual key confirmation. Its repository says it tracks revision 6 (2022) of the CPace IETF draft. It is the strongest audited candidate found, but its tracked draft revision and current crate maintenance/API need independent review before selection. The audit is evidence about the reviewed version, not every later source revision or Hopscot integration.

Source: https://github.com/1Password/cpace

### RustCrypto `spake2`

This crate implements SPAKE2 described by RFC 9382, but its documentation explicitly says it has not received an independent third-party audit. The RFC specifies transcript-based key derivation and mutual key confirmation; the application still has to supply correct peer identities, roles, and channel binding. Treat this as a higher review burden than the audited CPace candidate.

Sources: https://docs.rs/spake2/latest/spake2/ and https://www.rfc-editor.org/rfc/rfc9382.html

Do not substitute SPAKE2+ (RFC 9383): it is an augmented protocol with different provisioning assumptions. Hopscot's six-digit code is shared ephemeral input, so a balanced PAKE is the relevant family.

## Proposed protocol shape for discussion

This is a design sketch, not an approved wire format:

1. Device A opens an explicitly enabled pairing window and creates a random session identifier, a random six-digit code, a monotonic expiry of 60 seconds, and a strict per-session and per-source attempt budget.
2. Device B connects to a pairing-only endpoint and both sides exchange protocol version, role, session identifier, certificate fingerprints, and fresh nonces.
3. Both sides run a maintained balanced PAKE implementation. Use fixed initiator/responder roles and protocol-specific domain separation. Derive only the keys provided by the PAKE API; do not invent a key schedule.
4. Include the canonical transcript and both certificate fingerprints in the library-supported context/identities where available. If the primitive cannot bind arbitrary context safely, derive a separate confirmation key from the PAKE output using a reviewed HKDF construction and explicit domain label, then MAC the full canonical transcript in both directions.
5. Require and verify confirmation from both sides before either device writes a fingerprint. Consume the session atomically, close the temporary channel, and reconnect using normal pinned DTLS before enabling any input.
6. On expiry, cancellation, wrong code, fingerprint change, duplicate session, replay, or rate limit, erase ephemeral code/session state and leave authorization unchanged.

## Open design decisions before implementation

- Whether pairing requires the receiving device to click an explicit “accept” action in addition to entering the code.
- The exact two-endpoint user flow when both sides can initiate the same session, and how role collisions are prevented.
- A persistent rate-limit policy that remains effective across service restart without storing the code itself.
- Whether one code authorizes exactly one peer certificate or supports a second confirmation to pin both directions in a desktop-to-desktop setup.
- How the temporary endpoint is advertised without mDNS (manual IP/port remains the initial option).
- The capability/version negotiation and timeout behavior for mixed Hopscot versions.
- How to abort pairing cleanly when the DTLS peer key changes while a flow is pending.

## Approval gate

Before coding, review and approve the endpoint choice, primitive/version, exact transcript fields, role model, rate-limit limits, persistence semantics, and failure behavior. After approval, implement protocol state and tests before exposing GTK/CLI controls. Until then, keep fingerprint authorization unchanged.

## Approved implementation

The pairing branch uses the 1Password CPace implementation pinned at
`7e2e42c7d359969f4356292c2bd2cf3ff6eeeecc`. Hopscot's integration has not
received the upstream library's independent audit.

- Host pairing opens a second IPv4 UDP DTLS socket on port 4243 by default.
  It closes after 60 seconds, cancellation, a successful pairing, or five unsuccessful
  remote attempts. Each window generates an independent six-digit OS-random code.
  Five online guesses have a maximum success probability of 5 in 1,000,000 per
  window. Reopening pairing generates a new code and a new attempt budget.
- Pairing DTLS verifies the peers' certificate signatures and requires extended
  master secret. Its separate endpoint accepts unknown self-signed certificates
  only for pairing frames. CPace binds role-ordered SHA-256 hashes of the exact
  certificates, the version label, and an exporter from that same DTLS channel.
  The exporter also supplies the unique session ID. Input listen and connect
  certificate checks remain pinned and do not accept unpaired peers.
- The four bounded application frames carry the version, two public CPace offers
  with authenticated input ports, reciprocal key confirmation, and completion.
  The six-digit code is never sent on the network. Both devices may store the
  other fingerprint only after verifying the peer confirmation. Each writes its
  own file atomically. Packet loss or a local disk failure can still leave one
  device paired; a new code can retry that pairing.
- A successful pairing adds the peer configuration if needed. New peers remain
  inactive until the user chooses an edge and enables them. No recurring code or
  background pairing listener is needed once the certificate has been saved.
- The host displays its LAN IPv4 addresses and pairing port. These are entered
  alongside the code. Code-only device discovery would require a separate LAN
  discovery feature. Local IPC clients already have authority to manage keys;
  debug logging redacts the entered code. Linux GTK and the Windows/Linux CLI
  offer the same pairing flow.
- Cost is a DTLS handshake and a short Ristretto255 exchange per pairing attempt.
  No PAKE work runs while forwarding mouse or keyboard events. There is no
  account, authenticator service, or periodic background polling to install.
