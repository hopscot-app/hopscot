# General Software Architecture

## Events

Each instance of Hopscot can emit and receive events, where
an event is either a mouse or keyboard event for now.

## Desktop input settings

The first successful code pairing enables keyboard and mouse sharing for the
new device. On Linux and Windows it also selects that device for clipboard
sync and starts receiving files into the existing Downloads folder. Incoming
files still require Accept for each offer. File receiving applies to the
running daemon session and can be switched off from File transfers.

Settings shows the daemon's configured release shortcut and offers capture and
emulation retries when the corresponding input backend is disabled. The Devices
page previews crossing animation edits locally. Apply saves both profiles to
`crossing_effects` in the daemon config and updates the active animation without
a restart. Shared profiles still follow the existing paired ownership and mutual
approval rules.

Apply port in Settings binds the new input port and saves it in the daemon
configuration. A failed bind leaves the previous port and receiving state in
place. After a successful port change, enable receiving again on the File
transfers page. Paired computers must use the new port for this device.

The File transfers page keeps staged files when switching between Send and
Receive. The desktop app shows incoming offers in a modal. Dismissing it
leaves the offers available on the Receive tab. The daemon supplies receiving
status, recent transfers, and paths to completed local files. This display
metadata stays on the local GUI connection.

The system tray's Send to menu offers a file picker for multiple files or
a folder picker for one folder. Selecting the items starts a transfer to
one code-paired computer. Incoming offers and transfer outcomes appear in
Hopscot or the desktop notification area.

Updated peers exchange OS, computer name, and username over the authenticated
pairing connection after confirming the one-time code. Devices shows these
details and uses the reported OS icon. An older peer can still pair, with its
name and platform details falling back to those already known locally.

The general Architecture is shown in the following flow chart:
```mermaid
graph TD
    A[Wayland Backend] -->|WaylandEvent| D{Input}
    B[X11 Backend] -->|X11Event| D{Input}
    C[Windows Backend] -->|WindowsEvent| D{Input}
    D -->|Abstract Event| E[Emitter]
    E -->|Udp Event| F[Receiver]
    F -->|Abstract Event| G{Dispatcher}
    G -->|Wayland Event| H[Wayland Backend]
    G -->|X11 Event| I[X11 Backend]
    G -->|Windows Event| J[Windows Backend]
```

### Input
The input component is responsible for translating inputs from a given backend
to a standardized format and passing them to the event emitter.

### Emitter
The event emitter serializes events and sends them over the network
to the correct client.

### Receiver
The receiver receives events over the network and deserializes them into
the standardized event format.

### Dispatcher
The dispatcher component takes events from the event receiver and passes them
to the correct backend corresponding to the type of client.


## Requests

// TODO this currently works differently

Aside from events, requests can be sent via a simple protocol.
For this, a simple tcp server is listening on the same port as the udp
event receiver and accepts requests for connecting to a device or to
request the keymap of a device.

```mermaid
sequenceDiagram
    Alice->>+Bob: Request Connection (secret)
    Bob-->>-Alice: Ack (Keyboard Layout)
```

## Problems
The general Idea is to have a bidirectional connection by default, meaning
any connected device can not only receive events but also send events back.

This way when connecting e.g. a PC to a Laptop, either device can be used
to control the other.

It needs to be ensured, that whenever a device is controlled the controlled
device does not transmit the events back to the original sender.
Otherwise events are multiplied and either one of the instances crashes.

To keep the implementation of input backends simple this needs to be handled
on the server level.

## Device State - Active and Inactive
To solve this problem, each device can be in exactly two states:

Either events are sent or received.

This ensures that
- a) Events can never result in a feedback loop.
- b) As soon as a virtual input enters another client, Hopscot will stop receiving events,
which ensures clients can only be controlled directly and not indirectly through other clients.

