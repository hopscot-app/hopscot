# Hopscot macOS implementation roadmap

**Status:** Planning only. Source reviewed on 18 December 2026 against Hopscot v0.11.2, commit `b769770`. No macOS build or interactive hardware test was performed for this review. Recheck the current source and Apple requirements when implementation begins.

## 1. Goal

Support macOS as a full peer in Hopscot's shared workspace alongside Windows and Linux. A Mac should be able to originate and receive keyboard and mouse input, pair with a one-time code, share clipboard text and files, apply common screen arrangements, and recover local control during a network interruption. The same egui interface, tray sharing workflows, certificate-based trust and existing Rust daemon should be retained.

Start with Apple Silicon, then validate Intel. A provisional deployment target is macOS 13 or newer, subject to the deployment targets of the Rust dependencies and the macOS SDK available at implementation time. A real MacBook is needed for meaningful interactive input and permission validation.

## 2. Current implementation status

| Capability | Current state | Remaining work |
|---|---|---|
| Keyboard sharing | Native capture and emulation backends exist | Build, integrate and test modifier mapping and recovery |
| Mouse sharing | Core Graphics backends exist | Accurate landing, exposed edges, external displays and recovery |
| Scrolling | Event conversion and natural-scrolling handling exist | Validate mouse wheel and trackpad behavior |
| Code pairing | Shared authenticated Rust protocol | Validate both directions, permission prompts and device profiles |
| Shared 3+ device workspace | Shared Rust implementation | Native display geometry, trust and synchronization tests |
| Wi-Fi and direct Ethernet | Shared IP-based network transport and discovery | Local Network permission, firewall, link-local and failover tests |
| Clipboard text | Explicitly disabled on macOS | Native pasteboard worker and capability/configuration wiring |
| File and folder sharing | Explicitly disabled on macOS | Secure storage publication, native picker and transfer capability wiring |
| egui desktop UI | Existing frontend has a macOS compile blocker | Compile and resolve platform-specific feature gating |
| Menu bar app | Existing tray library has a macOS path | Native menu behavior, template artwork and lifecycle |
| System notifications | macOS implementation missing | Native notifications, authorization and offer actions |
| Crossing animations | macOS overlay missing | Shared effect rendering and native transparent overlay |
| Installer | Old optional macOS bundle jobs exist | Bundle modern UI, daemon, CLI and artwork; publish artifacts |
| Signing and notarization | Not configured | Developer ID, hardened runtime, notarization, Gatekeeper validation |

## 3. Existing code and implementation gaps

### Input capture and emulation

The project already uses Core Graphics event taps to observe and capture input, and Core Graphics events to synthesize remote keyboard, pointer and wheel events. The existing backend includes permission checks, modifier handling, natural scrolling, display reconfiguration and event-tap timeout recovery.

Relevant files:

- [macOS input capture](../../input-capture/src/macos.rs)
- [macOS input emulation](../../input-emulation/src/macos.rs)
- [Input-capture abstraction](../../input-capture/src/lib.rs)
- [Emulation abstraction and held-key/button cleanup](../../input-emulation/src/lib.rs)
- [Capture lifecycle](../../src/capture.rs)
- [Emulation lifecycle](../../src/emulation.rs)
- [Screen-edge geometry](../../input-event/src/screen_edge.rs)

Specific gaps identified during source review:

- macOS capture currently checks the overall bounding rectangle of active displays. It should use exposed monitor edges and account for gaps, offsets, different display sizes and negative display coordinates. Monitor-bound recalculation must reset old bounds when a display is removed.
- `MacOSInputCapture::release` ignores the optional return-position fraction. Implement proportional cursor restoration during a crossing or network failure.
- The macOS emulation backend does not override the shared `enter_at` method. Implement cursor landing at the correct edge and proportional position, using the same coordinate convention as capture.
- Test the shared emergency release chord with Command, Option, Control and Shift, including custom shortcuts and the default fallback. Validate held-key/button cleanup and cursor visibility on event-tap disable, backend failure, shutdown, sleep and network loss.
- Verify modifier mapping (Command, Option, Meta, Control, Shift), keyboard layouts, Caps Lock, repeated keys, button dragging, natural scrolling and high-resolution wheel events. Multitouch gestures can be evaluated separately from basic pointer and wheel sharing.
- Validate Retina logical points versus physical pixels. The workspace should use consistent geometry so a scaled display does not distort screen alignment or the cursor landing position.

Apple references:

- [Core Graphics CGEvent](https://developer.apple.com/documentation/coregraphics/cgevent)
- [Core Graphics CGDisplayBounds](https://developer.apple.com/documentation/coregraphics/cgdisplaybounds(_:))
- [Core Graphics CGEvent tap creation](https://developer.apple.com/documentation/coregraphics/cgevent/tapcreate(tap:place:options:eventsofinterest:callback:userinfo:))
- [Input Monitoring settings](https://support.apple.com/en-asia/guide/mac-help/mchl4cedafb6/mac)
- [Accessibility settings](https://support.apple.com/en-ie/guide/mac-help/mh43185/mac)

### First-launch permission onboarding

The native backends currently call `AXIsProcessTrusted`, `CGPreflightListenEventAccess` and `CGPreflightPostEventAccess`. Their comments refer to permission prompting in the removed GTK frontend. The current egui frontend needs its own onboarding for the native helper that captures and injects input.

| Permission | Reason | UX requirement |
|---|---|---|
| Accessibility | Synthesize and control keyboard and mouse | Explain purpose, open System Settings, recheck grant |
| Input Monitoring | Observe keyboard, mouse and trackpad input | Ask on first use, explain how to enable and restart if necessary |
| Local Network | Find and communicate with paired computers | Explain Bonjour/mDNS and direct LAN sharing |
| Notifications | Present file offers and transfer status | Ask before enabling system notifications; retain in-app offers |
| Files and Folders | Read chosen sources and write files to selected destination | Respect native access controls and expose denied-access errors |

Implementation should retain a stable bundle identifier and correctly associate permission consent with the helper executable. Provide a diagnostic status for each permission, actionable errors, a link to the relevant System Settings pane, and a manual retry. Test permission denial, later approval and revocation during an active session. The service must return local input safely if permission changes interrupt capture.

Apple references:

- [Accessibility access](https://support.apple.com/en-ie/guide/mac-help/mh43185/mac)
- [Input Monitoring](https://support.apple.com/en-asia/guide/mac-help/mchl4cedafb6/mac)
- [Local Network privacy](https://support.apple.com/en-tm/guide/mac-help/mchla4f49138/mac)
- [Understanding local network privacy](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)
- [NSLocalNetworkUsageDescription](https://developer.apple.com/documentation/bundleresources/information-property-list/nslocalnetworkusagedescription)
- [AXIsProcessTrustedWithOptions](https://developer.apple.com/documentation/applicationservices/1459186-axisprocesstrustedwithoptions)
- [CGRequestListenEventAccess](https://developer.apple.com/documentation/coregraphics/cgrequestlisteneventaccess())
- [CGRequestPostEventAccess](https://developer.apple.com/documentation/coregraphics/cgrequestposteventaccess())

### Display information and workspace synchronization

[The daemon's primary display query](../../src/display.rs) has Windows and Linux implementations and returns `None` on macOS. GUI-reported dimensions offer a fallback, but native display geometry is necessary for reliable capture and positioning.

- Add a macOS primary-display and exposed-edge query through Core Graphics, using consistent logical coordinates.
- Verify host name, OS, username and dimensions during code pairing. Existing OS icons recognize `macos` and `darwin`.
- Use the existing authenticated shared workspace and Apply flow. Validate layouts from Mac, Windows and Linux, including a three-device arrangement, offline updates and global removal.
- Do not introduce a separate Mac pairing or layout protocol. Keep the same identity and trust model.

Relevant files: [pairing](../../src/pairing.rs), [workspace](../../src/workspace.rs), [workspace service](../../src/service_workspace.rs), [workspace canvas](../../hopscot-ui/src/workspace_preview/map.rs), [OS icons](../../hopscot-ui/src/workspace_preview/icons.rs).

### Clipboard

[The clipboard desktop worker](../../src/clipboard/mod.rs) currently starts on Linux and Windows only. macOS also needs to be enabled in config persistence and IPC capability reporting after a native worker is available.

Use `NSPasteboard.general`, observe `changeCount` while the existing clipboard sharing policy is enabled, read and write plain text through the pasteboard, and suppress the echo of a remote write. Reuse the existing authenticated clipboard wire format, size limits and peer-selection behavior. Confirm Unicode, external copy/paste, fast consecutive copies, multiple peers, disabled sharing and recovery after reconnect.

Relevant files: [clipboard worker](../../src/clipboard/mod.rs), [configuration](../../src/config.rs), [service capabilities](../../src/service.rs).

Apple reference: [NSPasteboard](https://developer.apple.com/documentation/appkit/nspasteboard).

### File and folder sharing

The authenticated TLS transport, transfer manifests, offer acceptance and staging logic already exist. The receiver and advertised capability are currently restricted to Linux and Windows. Storage publishing has platform-specific atomic, no-overwrite operations and returns an unsupported-platform error on macOS.

- Add a native macOS atomic no-replace publication operation, evaluating Darwin `renamex_np` with `RENAME_EXCL`. Keep staged-file validation and avoid overwriting existing user files even during concurrent receives.
- Test case-insensitive and Unicode-normalizing APFS paths, file/folder names, existing destinations, symlinks, permissions and partial/cancelled transfers. Preserve the existing manifest and no-overwrite security guarantees.
- Enable macOS transfer capabilities after the secure storage backend works. Preserve the authenticated receiver Accept/Decline flow and actual connection errors.
- Add native multi-file and folder selection for the GUI and menu-bar workflows using `NSOpenPanel`. Replace the non-Windows generic picker branch that currently invokes `kdialog` or `zenity`. Use macOS Finder via `open` for opening received folders instead of `xdg-open`.
- Validate accessible default downloads location and custom receiving folders, including denied access and clean retry behavior.

Relevant files: [transfer service](../../src/file_transfer/mod.rs), [secure staging and publishing](../../src/file_transfer/storage.rs), [manifest](../../src/file_transfer/manifest.rs), [native picker and file-transfer view](../../hopscot-ui/src/file_transfer/view.rs), [tray integration](../../hopscot-ui/src/tray.rs).

Apple reference: [NSOpenPanel](https://developer.apple.com/documentation/appkit/nsopenpanel).

### GUI, menu bar, system notifications and crossing animations

The existing egui application is the intended macOS UI. Its [design code](../../hopscot-ui/src/design.rs) imports `CrossingPreview` unconditionally, while [input-emulation](../../input-emulation/src/lib.rs) excludes that export on macOS. This is a concrete source-level compile blocker. Actual compilation may reveal additional issues.

- Make the platform-independent crossing preview renderer available on macOS. Real crossing effects should use a click-through, non-activating transparent AppKit overlay with correct screen placement, Retina scale and reduced-motion behavior. Currently `show_crossing` is a no-op on macOS.
- Use the existing `tray-icon` integration to build a native menu-bar experience, with a monochrome template icon that works in light and dark appearances. Check show/hide, close-to-menu-bar, quit and event-loop lifecycle.
- Keep the existing send workflow: one recipient, choice of files or folders, multiple files in the picker, followed by notifications. Incoming offers remain a modal in the app and may also use a system notification.
- Implement `UNUserNotificationCenter` authorization and notifications for incoming offers, completion, decline and failures. Provide a way to open the existing offer for review and prevent duplicate or stale notifications.
- Use `SMAppService` for user-session login-item registration on supported macOS versions. Capture and emulation need the graphical user session. Avoid a root/system daemon for regular desktop use.
- Decide on Mac-standard `~/Library/Application Support/Hopscot` and `~/Library/Logs/Hopscot` locations, including migration from the current XDG-style Unix preferences. Preserve pairing certificates and verify local IPC access. The existing macOS IPC path uses `~/Library/Caches/lan-mouse-socket.sock`.

Relevant files: [tray](../../hopscot-ui/src/tray.rs), [frontend startup and daemon launch](../../hopscot-ui/src/main.rs), [crossing renderer](../../input-emulation/src/crossing_effect.rs), [IPC](../../lan-mouse-ipc/src/lib.rs), [config](../../src/config.rs).

Apple references:

- [AppKit](https://developer.apple.com/documentation/appkit)
- [NSStatusItem](https://developer.apple.com/documentation/appkit/nsstatusitem)
- [NSWindow](https://developer.apple.com/documentation/appkit/nswindow)
- [UNUserNotificationCenter](https://developer.apple.com/documentation/usernotifications/unusernotificationcenter)
- [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice)

## 4. LAN, direct Ethernet and disconnection recovery

The same DTLS input transport, authenticated pairing, mDNS discovery and TLS file transfer architecture should operate over compatible IP connections on macOS. No new networking protocol is proposed.

- Wi-Fi, Ethernet and IPv4 link-local operation need physical verification with a Mac and the existing Windows/Linux systems.
- Test the default UDP 4242 input/control port, UDP 4243 pairing port, TCP 4242 file receiver and UDP 5353 multicast DNS on the selected network. Check Local Network consent and the macOS firewall before treating missing discovery as a pairing failure.
- Use the existing [direct Ethernet instructions](../SETUP.md#direct-ethernet) as the starting point. On a direct cable, verify compatible addresses and link establishment without assuming a DHCP server. A USB-C Ethernet adapter may be required on a MacBook.
- On link loss during capture, local input must return and remote held inputs must be released. Measure recovery time. Reconnecting should restore pairing and availability for the next intentional crossing.
- Test Ethernet-to-Wi-Fi fallback, IP address changes, sleep/wake, screen lock/unlock, display reconfiguration, process termination and permission revocation. Report behavior in the secure/login desktop explicitly; support there is unverified.
- Interrupted file transfers should surface their error and remain retryable, consistent with the existing transfer implementation.

Apple reference: [Understanding local network privacy](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).

## 5. Packaging and release workflow

Ship one Mac application distributed as a DMG, with the GUI, background daemon and CLI inside it. A user should be able to drag Hopscot into Applications, open it and complete first-launch permissions. The CLI can be invoked from the bundle; an optional command-line installation can be considered later.

Proposed bundle layout:

```text
Hopscot-macOS.dmg
└── Hopscot.app
    └── Contents
        ├── Info.plist
        ├── MacOS
        │   ├── hopscot-ui          # Main executable
        │   └── hopscot             # Daemon and CLI
        └── Resources
            └── Hopscot.icns
```

Choose the final layout in conjunction with signing and helper identity requirements. Current frontend daemon discovery expects a sibling executable, which suits this proposed structure.

The [release workflow](../../.github/workflows/release.yml) contains optional Intel and ARM64 macOS jobs using `cargo bundle`, icon generation and dylib copying. They currently build the root daemon executable as the app, omit the egui frontend, upload artifacts under names which the main release aggregation does not select, and are excluded from the normal tag publication path. They require modernization before promising a Mac release.

- Build the daemon and GUI separately with locked dependencies on native macOS runners.
- Target `aarch64-apple-darwin` and `x86_64-apple-darwin`. Initially ship architecture-specific DMGs or evaluate a universal app once both architectures pass validation.
- Update the app bundle metadata, icon and native permission descriptions. Review legacy `LSUIElement` handling to ensure the main window behaves correctly in the Dock and menu bar.
- Bundle all required runtime libraries or link them appropriately. Confirm on a clean Mac without Homebrew or Rust installed.
- Sign nested executables and the final bundle, verify signatures, notarize and staple the distribution artifact when credentials are available.
- Produce SHA-256 checksums, upload the DMGs to the GitHub release alongside Windows and Linux assets, and document installation, upgrade and uninstall.
- Upgrades should preserve pairing identities, settings and permission continuity where macOS permits. Provide explicit reset instructions for removing data and pairing fingerprints.

Existing packaging inputs: [makeicns script](../../scripts/makeicns.sh), [dylib copy script](../../scripts/copy-macos-dylib.sh), [legacy plist extension](../../build-aux/macos-lsui-element.plist), [root Cargo metadata](../../Cargo.toml).

Apple references:

- [Creating distribution-signed code for macOS](https://developer.apple.com/documentation/xcode/creating-distribution-signed-code-for-the-mac)
- [Packaging Mac software for distribution](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution)
- [Notarizing macOS software before distribution](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
- [Customizing the notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
- [Resolving common notarization issues](https://developer.apple.com/documentation/security/resolving-common-notarization-issues)

## 6. Signing, costs and prerequisites

| Distribution stage | Requirement / cost |
|---|---|
| Development and personal Mac testing | Free Apple account available; a paid membership is not required for local development |
| Trusted public DMG distribution | Developer ID Application certificate, hardened runtime and notarization |
| Apple Developer Program | USD 99/year or local equivalent, according to the cited Apple enrollment page at review time |
| Institutional fee waiver | Eligible nonprofit, accredited education or government organizations may apply; approval required |
| Signed `.pkg` if selected later | Developer ID Installer certificate in addition to application signing |

Hopscot is a college project, so ask the institution if it has an eligible Apple Developer Program membership or fee waiver. The waiver is organization-based. An individual open-source maintainer does not automatically qualify. No need to purchase a membership just to start implementing the platform.

SignPath's Windows signing application is separate from Apple's Developer ID and notarization processes. The Mac release needs its own signing configuration and credentials. Keep certificates and notarization credentials in secure CI secrets, never in the repository.

Official references:

- [Apple Developer Program](https://developer.apple.com/programs/)
- [Enrollment and current fees](https://developer.apple.com/help/account/membership/program-enrollment/)
- [Fee waiver eligibility](https://developer.apple.com/help/account/membership/fee-waivers/)
- [Developer ID certificates](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/)

## 7. When a MacBook becomes available

### Hardware and tools

- One interactive Apple Silicon MacBook, preferably with a current supported macOS installation. An Intel Mac is useful for separate compatibility testing.
- Existing Linux and Windows test laptops, on the same trusted LAN and updated to the same Hopscot revision.
- USB-C Ethernet adapter and cable if the Mac has no Ethernet port.
- Xcode command line tools and a Rust toolchain matching the project. GitHub Actions can compile and run automated checks, but real input capture, permissions, monitor geometry and recovery need an interactive desktop.

### Initial source build

Read the repository's [AGENTS.md](../../AGENTS.md) and [setup guide](../SETUP.md) first. Check the branch, status and applicable dependency versions before changing code.

Suggested starting commands on the Mac (proposed, not executed during this review):

```sh
sw_vers
uname -m
xcode-select -p
rustc --version
cargo --version

git clone https://github.com/hopscot-app/hopscot.git
cd hopscot
git switch dev
git status --short
cargo build --locked --no-default-features --bin hopscot
cargo check --locked --manifest-path hopscot-ui/Cargo.toml
```

If command line tools are absent, `xcode-select --install` starts Apple's installer. Full Xcode may be needed for SDK or signing tasks. Resolve actual compile errors before proceeding. The current GUI has a known crossing-preview import/export mismatch on macOS.

Once that blocker and first-launch permissions are addressed, run the daemon and GUI in the same graphical user session using the development builds. Verify IPC connectivity and backend status in Diagnostics before attempting cursor crossing. Use the GUI pairing flow and record the real backend and permission errors.

## 8. Implementation phases and acceptance criteria

| Order | Deliverable | Acceptance criteria |
|---|---|---|
| 1 | Buildable Mac daemon and UI | Both architecture builds compile; native backend is selected; GUI connects over IPC |
| 2 | Permission onboarding and input | Required permissions are explained and recoverable; cursor and keyboard work Mac ↔ Linux and Mac ↔ Windows |
| 3 | Screen geometry and recovery | Measured display size, correct edge landing, custom release chord, shared Apply, safe disconnect and reconnection |
| 4 | Clipboard and file transfers | Native pasteboard and pickers; authenticated file offers; bidirectional content verification; no overwrite or partial output |
| 5 | Native desktop integration | Menu bar sends, notifications, crossing preview and overlay, login item, reliable app lifecycle |
| 6 | Distribution | Complete clean-machine DMGs, checksums, release notes, signed/notarized builds when credentials exist |
| 7 | Physical validation | Test matrix completed on actual hardware, with commit, OS and network configuration recorded |

### Hardware validation checklist

- [ ] Clean install and first launch; denied/granted/revoked permissions and backend diagnostics.
- [ ] Pair Mac → Windows, Windows → Mac, Mac → Linux, Linux → Mac, and add the third member to the existing workspace.
- [ ] Verify OS, hostname, username and actual resolution on peers.
- [ ] Cross left/right/top/bottom in both directions; drag and click, scroll normally, test multiple keyboard layouts and modifier combinations.
- [ ] Test Retina scaling, separate external monitor, vertical arrangement, monitor reconnect and lid/clamshell behavior as available.
- [ ] Apply and replicate the common arrangement from each computer; save while a member is offline; remove a member and verify trust revocation after it reconnects.
- [ ] Change recovery shortcut, test default emergency chord, release input on Wi-Fi loss and process exit; measure recovery latency and verify held keys/buttons are released.
- [ ] Test Ethernet without a router, Wi-Fi fallback, address changes, sleep/wake, lock/unlock and restored permissions.
- [ ] Verify bidirectional clipboard text, Unicode, duplicate-copy suppression and disabled sharing.
- [ ] Send disposable files and folders both directions, including menu-bar sends, multi-file selection, accept/decline, cancellation and disabled receiver. Compare actual received contents. Confirm existing files are never overwritten.
- [ ] Verify notifications in the foreground and background, menu-bar behavior, custom crossing appearance, light/dark theme and reduced motion.
- [ ] Verify login item, quit, restart, clean install, upgrade with preserved pairing and complete uninstall/reset.
- [ ] Verify final DMG signatures and notarization on a separate clean system when signing is configured.

Record dates, exact commit, macOS version, architecture, network and actual commands/results in `docs/testing/`. Keep raw logs and private machine information local. Distinguish unit/integration checks and CI builds from real macOS desktop behavior.

## 9. Decision summary

macOS is a feasible extension of Hopscot's current architecture. Much of the input-sharing implementation and nearly all of the networking and trust model can be reused. The major work is making the current GUI and native desktop integration complete, then verifying safe input recovery, display geometry, clipboard, file transfers and distribution on real Apple hardware. A paid Apple developer account can wait until trusted public release is needed. No macOS support is claimed as verified by this roadmap.
