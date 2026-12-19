# Flick Link

Pair your devices, so you can speak to one and have the work done on another.

**On this page:** [Set it up](#set-it-up) · [Use it](#2-use-it) · [Remove a device](#3-remove-a-device) · [Away from home](#away-from-home-with-tailscale) · [How it works](#how-it-works), for developers

Say "Open Chrome on my Mac" to your phone, or "Open Notes on the iPhone" to your Mac.

<p align="center"><img src="screenshots/link/mac-settings-link-devices.png" width="640" alt="The Link page in Flick's settings on a Mac, with a PC and two phones paired"></p>

## Set it up

### 1. Pair on the same Wi-Fi

Put the devices on the same Wi-Fi, not a guest network. Guest networks often keep devices apart.

**Start on the Mac.** Open **Settings > Link**, turn it on and click **Pair new device**. Flick shows a QR code, a pairing code and the Mac's address. If macOS asks, allow incoming connections.

**Add an iPhone.** In Flick, open **Settings > Link > Pair with a computer** and allow access to the local network. Pick the Mac under **Nearby**, scan the QR code with the Camera app, or type the address. Then type the code.

**Add an Android phone.** In Flick, open **Settings > Link > Pair with a computer** and do the same.

**Add a Windows PC.** In Flick, open **Settings > Link** and turn it on. Under **Join another computer**, click **Find computers on this Wi-Fi** and pick the Mac, or type its address. Then type the code and click **Join**. If Windows Firewall asks, allow Flick on **private** networks. The Mac and the PC are now paired both ways.

**No Mac?** Start on the Windows PC instead. Its Link page has the same **Pair new device** button, with the QR code, the pairing code and the PC's address.

Each invitation pairs one device. Open a new one for the next. Pair your phones with the PC too if you want to reach it while the Mac is off.

<details>
<summary><b>All the commands</b></summary>
<br>

The Link page does all of this for you. To use the commands on Windows, open a terminal in the folder Flick is in while it runs, and type `brain\python\python.exe -m flick.link …`. On a Mac, type `.venv/bin/python -m flick.link …` in `desktop/`.

| Command | What it does |
|---|---|
| `on` | Lets your other devices reach this computer |
| `nearby` | Lists devices on the network, with their addresses |
| `invite` | Opens an invitation |
| `join <address> <code>` | Accepts one |
| `status` | Lists paired devices |
| `default <id>` or `default local` | Sets where requests go that don't name a device |
| `remove <id>` | Forgets a device |

</details>

### 2. Use it

- Name the device: "Open Chrome on my Mac", "Open Notes on the iPhone", "Open Notepad on Windows".
- Requests that don't name a device go to the **default device**. Choose it on the Link page, or keep the device you speak to.
- Say "stop" on any device to stop it.
- A phone takes requests only while Flick is on there.

### 3. Remove a device

Open **Settings > Link > Paired devices**, choose the device and press **Remove**. If one of the two is offline, remove it on both.

### Away from home, with Tailscale

Link works on any private address the devices can reach. Install [Tailscale](https://tailscale.com/download) on each device, sign in with the same account and turn on MagicDNS in its admin console. Then pair with the device's `100.x.y.z` address or its MagicDNS name (`macbook.<tailnet>.ts.net`). A device that's already paired can be paired again to add that address.

## How it works

This part is for developers: the protocol and what it protects against. The code is in `desktop/src/flick/link/` (shared by the Mac and Windows apps), `android/app/src/main/java/dev/flick/android/link/` and `ios/Flick/Link*.swift`.

### Nodes

Every device is a node. A node takes voice or text and runs tasks.

| Node | Runs tasks with | Role on the link |
|---|---|---|
| Mac | the brain (`desktop/src/flick`) and the Mac app | **desktop**: serves the link (HTTPS) |
| Windows | the same brain and the Windows app | **desktop**: serves the link (HTTPS) |
| Android | the on-phone agent loop (`FlickOverlayService`) | **phone**: client only |
| iPhone | the on-phone agent loop (`Assistant`, Flick Runner) | **phone**: client only |

Phones never listen on a port. A phone keeps a long poll open to each desktop it
is paired with (its *inbox* there) while Flick is on. A desktop delivers tasks,
stops and confirmation answers for that phone through the inbox, and the phone
reports progress back. Phone-to-phone tasks go through a desktop both phones are
paired with. A desktop relays only to phones in its own roster, and never
forwards a relayed request again (one hop).

Every node has:

- `id`: 32 random hex characters, made once.
- `name`: shown to the user, from the device name; editable.
- `kind`: `mac`, `windows`, `linux`, `android` or `iphone`.
- Desktops also have a TLS key pair (ECDSA P-256, self-signed certificate). Its
  **pin** is the lowercase hex SHA-256 of the certificate's DER bytes.

### Transport

- HTTPS on TCP port **8767** (the brain uses 8765, the older iPhone bridge 8766).
  TLS 1.2 or newer. Every request is `POST /v1/link/<op>` with a JSON body of at
  most 64 KiB, one request per connection.
- The client checks the server certificate against the pin it stored at pairing
  **before** it sends anything. Hostnames and certificate authorities are not
  used.
- After pairing, every request carries `Authorization: Bearer <token>` and
  `X-Flick-Node: <sender id>`. Each pair of nodes has its own tokens, one per
  direction. Desktops store only the SHA-256 of tokens they accept.
- The server drops connections from addresses outside loopback, the private
  ranges (10/8, 172.16/12, 192.168/16), Tailscale's 100.64/10, link-local
  (169.254/16, fe80::/10) and unique-local IPv6 (fc00::/7, which holds
  Tailscale's fd7a:115c:a1e0::/48). It never answers the public internet, even
  when a port is forwarded by mistake.
- The link server runs only while Link is turned on in Settings. It starts with
  the brain and stops with it.

Errors: 400 bad request, 401 unknown node or token, 403 address not allowed,
404 unknown operation or target, 409 busy, offline or conflict, 429 too many
pairing attempts.

### Discovery on the local network

Same Wi-Fi or LAN is the main path. A desktop with Link on advertises itself
with Bonjour (mDNS/DNS-SD) as `_flick-link._tcp`:

```
PTR  _flick-link._tcp.local       -> <name> <id4>._flick-link._tcp.local
SRV  <instance>                   -> flick-<id8>.local:8767
TXT  <instance>                   -> v=1 id=<node id> k=<kind> n=<name> p=<port>
A    flick-<id8>.local            -> its private IPv4 addresses
```

- Mac and Windows: the brain answers and browses with a small built-in
  responder (`desktop/src/flick/link/mdns.py`, no extra dependency) on UDP 5353.
  It uses its own host name, so it never clashes with the computer's own.
- iPhone: `NWBrowser` (Network.framework). The app declares
  `NSLocalNetworkUsageDescription` and `NSBonjourServices = _flick-link._tcp`;
  iOS asks for Local Network access once.
- Android: `NsdManager`.

Settings lists the Flick desktops found nearby; choosing one fills in its
address. A paired node whose address changed (DHCP) is found again by its node
id. Discovery is only a hint: anyone on the network can advertise, so pairing
still needs the code and every later connection still checks the pinned
certificate. Typing an IP address or host name works whenever discovery does
not (guest Wi-Fi with client isolation, VPNs, multicast blocked).

### Pairing

A desktop (the *inviter*) shows an invitation: its addresses, its port, and a
pairing code of 16 characters in Crockford base32 (80 random bits), grouped as
`ABCD-EFGH-JKMN-PQRS`. The invitation lasts 10 minutes, is used once and closes
after 5 wrong attempts. The same data is shown as a QR code holding
`flick://link/pair?h=<host>&p=<port>&c=<code>&f=<pin>&n=<name>`; the phone's
camera opens it in Flick, which asks before pairing. Without the QR code, type
the address and the code.

The new device (the *joiner*) connects to the inviter and records the
certificate pin it sees (`pin`). With `K = SHA-256("flick-link v1 code\n" + code)`
(code uppercased, without dashes or spaces):

1. `pair`: joiner sends `{v: 1, nonce, proof, node: {id, name, kind}}`, where
   `nonce` is 32 random hex characters and
   `proof = HMAC-SHA256(K, "joiner\n" + pin + "\n" + nonce)`.
   The inviter computes the proof with its own pin. A man in the middle
   presents a different certificate, so its relayed proof fails and counts as a
   wrong attempt. On success the inviter makes a token `T` (64 hex) for the
   joiner and answers `{node, token: T, confirm}`, where
   `confirm = HMAC-SHA256(K, "inviter\n" + pin + "\n" + nonce + "\n" + T)`.
2. The joiner checks `confirm` (only the inviter knows `K`) and, when a QR code
   gave a pin, that the pins match. Then `pair/finish` with the bearer token
   `T`: `{endpoint, token}`. A desktop joiner sends its own `endpoint`
   (`{hosts, port, pin}`) and a fresh token `T2` the inviter uses to call it, so
   two desktops are paired both ways at once. A phone sends `null` for both.
3. The inviter stores the joiner and closes the invitation. A pairing never
   finished is dropped after 2 minutes.

The code has 80 bits so the proof cannot be brute-forced offline in the
invitation's lifetime; no short PIN is used.

Where secrets live:

| Node | Tokens and private key |
|---|---|
| Mac | Keychain, generic passwords, service `dev.flick.link` |
| Windows | DPAPI (current user) blobs under `%USERPROFILE%\.flick\link\secrets\` |
| Android | AES-GCM with a non-exportable Android Keystore key, in private app storage |
| iPhone | Keychain, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` |
| Linux | files with mode 0600 in `~/.flick/link/secrets/` |

`~/.flick/link/state.json` holds only public data: ids, names, kinds, endpoints,
pins, token hashes, the default target.

**Revoke** removes the device's record and secrets, so its token stops working at
once, and tells the other side (`unpair`) when it is reachable. Revoke on both
sides if one is offline.

### Operations

| Op | Who calls | Body | Answer |
|---|---|---|---|
| `hello` | any | `{}` | `{node, busy, peers: [{id, name, kind, online}]}` (peers: phones in this desktop's roster) |
| `run` | any | `{id, text, target?}` | `{state}` |
| `status` | the task's origin | `{id}` | `{state, notes, confirm, message}` |
| `stop` | any | `{id}` or `{all: true}` | `{state}` |
| `confirm` | the task's origin | `{id, confirm_id, approved}` | `{ok}` |
| `inbox` | phones | `{wait}` (≤ 25 s) | `{tasks: [{id, text, origin}], stops: [id or "*"], confirms: [{id, confirm_id, approved}]}` |
| `report` | phones | `{id, state, notes, confirm, message}` | `{ok}` |
| `runner/start` | a paired iPhone | `{}` | `{ok}`. Asks the desktop to start this phone's Flick Runner if it isn't running. 409 when more than one iPhone is paired |
| `unpair` | any | `{}` | `{ok}` |

- `id` is a UUID chosen by the sender. Sending `run` again with the same id
  returns its current state.
- `state` is `active`, `done`, `stopped` or `failed`. `notes` are the newest
  progress lines (at most 20 of 500 characters). `confirm` is
  `{id, summary}` while the runner waits for an answer, else `null`. `message`
  is the result to speak.
- `target` defaults to the server. A phone id in the server's roster puts the
  task in that phone's inbox.
- Text is at most 2000 characters. A node runs one link task at a time; another
  gets 409 busy. A finished task is kept 10 minutes for its origin to read.
- A desktop runs a received task through its brain as an MCP-style task (not the
  user's), in the mode set on that desktop, with that desktop's safety gate.
  The link never changes modes, approves anything by itself, reads screenshots
  or sends raw input.

### Routing

The device you speak to decides where a task runs:

1. A leading or trailing device phrase picks the node: "on my Mac, open
   Chrome", "open Notes on the iPhone", "on Windows, …", "on my phone, …",
   "on the Android, …", or a node's own name ("on Studio, …"). The phrase is
   removed from the task.
   - `mac`/`macbook`, `windows`/`pc`, `iphone`, `android`/`pixel`/`galaxy`
     match those kinds.
   - "my phone" or "the phone" means this device when you speak to a phone;
     otherwise the only paired phone, else the phone seen most recently.
   - Naming the device you speak to runs locally.
2. Otherwise the task goes to the **default target** chosen in Settings, shown
   as a chip in the strip (desktops) or on the home screen (phones). The default
   default is this device.
3. A target that is not paired, or is offline, is said out loud; nothing runs
   elsewhere instead.

While a remote task runs, the device you spoke to shows "On <device>: …"
progress, asks its confirmations (Auto mode) in its own confirmation UI, speaks
the result and offers Stop. The runner shows its own confirmation too; the first
answer counts, and none within 60 seconds is a no.

**Stop.** Stop on the device you spoke to stops the remote task. Stop on the
device that runs it ends it there, and the origin says it stopped. Saying "stop"
on any other device sends `stop {all: true}` to every paired desktop, which
stops the link tasks it runs and passes the stop to the phones in its inbox (one
hop, never sent on again).

### Threat model

Protected:

- **Other people on the same network or tailnet.** Without a token they get 401.
  Pairing needs the 80-bit code shown on your screen, used once within 10
  minutes. A man in the middle cannot pass the pin-bound proof.
- **The public internet.** The server answers only private, Tailscale and
  loopback addresses. The client connects only to stored or discovered
  private addresses.
- **Fake Bonjour adverts.** A discovered address is a hint. A wrong device
  cannot pass the code proof, and a paired device's pin must match.
- **A stolen `state.json`.** It holds token hashes and pins, not tokens or keys.
- **A lost or sold device.** Revoke it on the others; its tokens stop working.
- **Replay and spoofing.** TLS with a pinned certificate gives confidentiality
  and server identity; the bearer token identifies the client per node pair.

Not protected:

- **Anyone who can use an unlocked, paired device** can run tasks on your other
  devices, as they could on that device itself. Speaking to Flick is a command.
- **Anyone who sees the pairing code** while it is on screen can pair within 10
  minutes. Close the invitation if someone else saw it.
- **A compromised paired device.** It holds tokens for its peers. Revoke it.
- **Malware running as you** on a desktop can read the Keychain/DPAPI secrets
  for the brain's process, as it can drive the computer directly.
- **What the runner's model sees.** The receiving device's model provider gets
  the task text and its screen, as for a local task. Its safety mode applies.

Rules the code keeps: no shared global secret, no hardcoded device or account,
nothing logged that holds a token, code or task text, and refusal rather than a
fallback when a target is unknown or unreachable.
