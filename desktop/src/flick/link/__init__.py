"""Flick Link: pair your devices and send tasks between them.

The protocol, threat model and owner steps are in docs/link.md. A desktop
node (macOS, Windows, Linux) serves HTTPS with a pinned self-signed
certificate; phones are clients that poll an inbox on each desktop they are
paired with. Nothing here listens unless the user turned Link on.
"""

PORT = 8767
VERSION = 1
