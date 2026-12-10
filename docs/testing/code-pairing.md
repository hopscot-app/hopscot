# Pair two Hopscot candidates with a code

Both devices need the pairing build and a running Hopscot app or daemon.
Keep each device's normal Hopscot input port. The temporary pairing listener
uses UDP 4243 on the host by default, so allow it in the host firewall if needed.

## GTK

Choose **Pair device**. On one computer, select **Show a pairing code**.
On the other, enter the displayed LAN IPv4 address, pairing port and six digits,
then click **Pair with other device**. The code expires after 60 seconds.
Close the pairing window to cancel it.

## CLI

On the host, including Windows:

```text
hopscot cli accept-pair
```

On the other computer:

```text
hopscot cli pair 192.168.1.10
```

Enter the six digits when prompted. They are hidden and stay out of shell
history. Both commands accept `--port` if you need a different pairing port.

After pairing, choose the other device's screen edge and enable it on each
computer that should send input. The saved certificates allow subsequent
connections without a code. Repeat pairing if a device replaces its certificate.
Manual fingerprint authorization is still available for older clients.
