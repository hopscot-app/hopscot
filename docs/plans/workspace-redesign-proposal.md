# Hopscot Workspace redesign

Status **Design review**. The in-app preview uses sample computers and local demo controls. Production scope covers the combined Workspace surface after approval.

## Purpose

When opening Hopscot, a user should be able to recognize their computers, see where the cursor can cross, and change what is shared from one page. The arrangement is the primary workspace. The inspector shows settings for the selected computer.

| Before | Proposed | Why |
| --- | --- | --- |
| Workspace and Devices split placement from per-device actions. | Keep one Workspace destination with a display canvas, a right inspector, and a compact paired-computer list. | A single selection connects the physical arrangement to the settings it affects. |
| An IP entered for pairing can become the headline on a tile or device row. | Show the local nickname first, then the computer name when a nickname is absent. Show IP and port as secondary text under the name and retain the full details in the inspector. | Computer identity stays recognizable when the address changes. |
| The current 1080p tile is capped at 144 × 81 pt even on a wide canvas. | Target 288 × 162 pt at 1440 window width and about 270 × 152 pt at the 1200 minimum for the common two-screen case. | The canvas has enough room for legible names and precise drag targets. |
| Workspace sits below the sidebar wordmark due to separate top offsets. | Use one header alignment guide. Align the wordmark and title optically, and reserve the upper-right space for window controls. | Sidebar and content begin on the same row. |
| Status, arrangement controls and device management compete in stacked panels. | Keep app-wide pause/resume in the header, placement controls at the canvas, and device-specific sharing in the inspector. | The scope of each control is clear from its location. |

## Composition

- **Header.** Align the 27 pt Workspace heading to the wordmark. Use one 14 pt description beneath it. Keep one text-and-color sharing indicator and one pause/resume action on the right. Pairing retains its single primary entry in the sidebar.
- **Main row.** Place the canvas and inspector on the same top edge with a 20 pt gutter. Use a 260–316 pt inspector and give the remaining width to the canvas. Use the existing 16 pt surface radius, Inter typography, the Hopscot mark, and the current light palette. Keep 18 pt inset spacing for panels and 6–8 pt between related controls.
- **Canvas.** Fit the occupied edges and proportional tile bounds inside the drawable area. For common two-screen layouts, aim for roughly double the current width and height. When the geometry is dense, scale all tiles uniformly and preserve hit targets and accessible labels. Anchor the crosshair at the center of the local computer. Give the canvas its own camera with cursor-centered zoom, background panning, and a fixed zoom toolbar with Reset view. An outline and the inspector's name identify the selected peer without relying on color.
- **Inspector.** Start with the computer name, reachability and Rename. Follow with keyboard and mouse sharing, clipboard consent status, and Send files. Keep hostname, address, port and display resolution visible in a compact Connection details group.
- **Paired computers.** Use compact rows below the canvas for direct selection, including offline devices. On narrow available content widths, place the inspector below the canvas. The device selector, inspector and canvas share the same selected peer.

## Names and device identity

Use this display order in the canvas, device rows, inspector, file-transfer labels and relevant notifications:

1. A nonempty local nickname.
2. A known computer name. For this device, use the operating-system name. For a peer, use a known non-IP hostname or a peer name already available to the app.
3. A neutral label such as Paired computer when the only known identifier is an IP. Keep the endpoint available in Connection details so users can distinguish peers and assign nicknames.

Rename edits a separate display field. It preserves the hostname, address, certificate, active status, and pairing. Clearing a nickname returns to the computer name. A peer paired by IP may lack a known computer name today. Automatically discovering or exchanging that name would be a separate protocol or discovery decision. Long names truncate on tiles and remain available in the inspector and accessible name.

## Interaction and state contract

- Selecting a tile or row updates the inspector immediately. Keyboard focus and the selected state are visible. Inspector folds and transient notices do not move the canvas.
- During drag, the tile follows the grab offset directly. A snap preview shows the target edge and signed alignment. On release, stage a draft using the existing placement model. Keep Apply and Revert at the canvas. Camera gestures change only the view. Reset view fits the current layout without changing it. Arrow keys and explicit edge/alignment controls offer the same result.
- Retain the existing behavior for unsaved, applying, confirmed, conflicting, and failed changes. On daemon rejection or timeout, keep the draft and report what happened next to Apply. In an occupied-edge conflict, identify the occupying computer by name and leave the committed layout intact.
- Distinguish peer reachability, local sharing enabled, sharing paused, and clipboard waiting for consent. Keep established state visible when offline and disable actions that require the daemon. With no peers, make the canvas an onboarding state with Pair device.
- Use immediate feedback for selection and keyboard actions. If a snap needs settling, use a short, interruptible settle with no overshoot. Reduced motion retains the outline and snap guide with no positional settle.
- Route tray Send files to the selected computer's transfer controls in Workspace. Preserve the legacy Devices entry point as an alias for the paired-computer section during migration. Keep Pair, Settings and Diagnostics as their existing destinations.

## Review and acceptance

The current preview demonstrates the visual hierarchy, two-monitor composition, interactive camera, drag and snap drafts, and sample inspector. It deliberately uses illustrative data. The real layout editor, device service, clipboard and file-transfer flows still require the design approval and an implementation pass.

Review at 1440 × 900 and the 1200 × 840 minimum. Check one peer and a dense layout, long and duplicate names, nickname removal, an offline selected peer, a pending or rejected layout, and keyboard navigation. Verify the tray route and state synchronization against the daemon during implementation.

## Updated design for four computers

Reset View centers the local computer. The default view fits the occupied edges symmetrically around it. The four-computer example uses roughly 168 × 95 pt for a 1080p display before the camera fits the scene. Tile size reflects each configured resolution. Cards retain the computer name, endpoint, resolution, number and reachability indicator. Zoom, pan and reset affect the camera. Drag, keyboard arrows and the placement controls stage a layout change separately.

| Existing function | Proposed home and preview coverage |
| --- | --- |
| Global pause/resume, service and peer status | Header pause and status, plus reachability and sharing state on each computer. Production still needs partial readiness, pending pause and occupied-edge resume messaging. |
| Arrangement drafting, snapping, keyboard movement, edge and alignment, center/reset | Canvas with inline edge and alignment controls, signed percentage, center action and Apply/Revert. Occupied edges block Apply. Preserve production IPC confirmation, pending state, stale-draft detection and timeouts. |
| Resolution choice and multi-monitor preview | Below the canvas and in its header. The local secondary-display drawing is illustrative. |
| Device choice, sharing, paired/offline devices | Canvas or compact paired-computer selector, contextual inspector, sharing toggle. |
| Nickname, hostname, multiple IP addresses, port, Save and Remove | Edit Device window with validation and removal confirmation. A blank nickname uses the known computer name. |
| Clipboard consent, fingerprint, pause and offline behavior | Inspector opt-in and status. Expand Clipboard details for pairing identity, other-side consent and the 64 KiB plain-text limit. Production retains the unsupported/error states and daemon authorization checks. |
| Receiving, destination, recipient, choose files/folders, drop, manual paths, staging | Transfer workbench. KDE native pickers, path input, removable staging rows, receiver toggle and a recipient picker. The production source in this checkout already stages drops and manual paths. The native pickers are added in the preview. |
| Accept, decline, cancel, progress and recent transfers | Workbench activity column reuses the existing transfer row. The header exposes the incoming count. Preserve incoming notifications and the tray route in production. |
| Pairing and manual add | Keep the existing Pair device flow and manual hostname/IP entry. The preview shows the sidebar entry and leaves real pairing in the current app. |
