# Flick for iPhone

Tap the sail to listen, or say “Siri, talk to Flick.” Keep the phone unlocked. Flick keeps the microphone active when you switch apps. Speak to interrupt a task or a spoken reply. Say “stop” or tap Stop to end the session. Opening Flick settings, losing access to protected data or an audio interruption also ends it. Anyone nearby can give instructions.

The default target is **iPhone**. Try “Open Calculator and multiply twelve by twelve” or “Open Notes and search for groceries.” Home and scroll down/up go straight to the paired runner without a model. Time, date and simple Maps requests still work without pairing. Select **Mac** for the optional bridge below. The Mac enforces its own safety mode.

**Auto** shows a three-second countdown for detected sends, posts, payments, deletions and sign-outs. Hold the Dynamic Island to expand it and tap Cancel, tap Cancel in the app, or say “stop”. **Full access** removes this delay. The gate uses control labels, identifiers and the model's warnings. It can miss controls, and a touch already dispatched cannot be recalled. Watch the screen, especially in unfamiliar apps. Never ask Flick to enter credentials. Screen content can mislead the model.

## Install on an iPhone

Use Xcode 27 with a signed-in Apple Account and a development certificate. The app and Live Activity target iOS 17+, with the runner workflow intended for iOS 27. Use a matching Xcode/device SDK if Xcode cannot prepare the phone.

1. Connect the phone by cable, unlock it yourself and tap Trust if prompted. Open Xcode → Window → Devices and Simulators and let device preparation finish. Under Settings → Privacy & Security → Developer Mode, enable it if needed, restart and confirm Turn On.
2. Run these from the iOS directory. Use the physical device identifier, not a simulator. The script generates the project, downloads the runner's pinned idevice release (~215 MB), builds and signs the runner, app and widget, installs both apps and starts Flick Runner.

   ```sh
   export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
   xcrun devicectl list devices
   export PHONE='your-device-identifier'
   tools/install.sh "$PHONE"
   ```

   The runner's signing helper takes the first Apple Development certificate's team from the Keychain. To override it, set DEVELOPMENT_TEAM and optionally ICTRL_BUNDLE_PREFIX before the first build. For existing builds, edit both ignored files, Config/Local.xcconfig and vendor/iCTRL/Config/Local.xcconfig. Keep FLICK_BUNDLE_ID and ICTRL_BUNDLE_PREFIX equal. The default is dev.flick.remote. Use a unique prefix if Apple reports it taken. If you only want the signed runner, run tools/build_runner.sh.
3. If iOS blocks launch, go to Settings → General → VPN & Device Management → Developer App, select your developer identity and trust it. Relaunch the runner with the command below. Allow notifications and Local Network if asked. iOS can dim the display and show an automation banner.
4. Open Flick → Settings → iPhone → Pair runner. Hold **Authorization Request** in Notification Center, verify you requested pairing for Flick, then tap Allow. This grants control of your phone. Only approve your own requests. Pairing uses loopback directly. No Mac port forwarding is required. If the runner explicitly rejects its key, use Forget runner and pair again. An offline runner keeps its pairing.
5. In Model settings, check the HTTPS base URL (default https://ai.anshullabs.com), enter a key, tap Save key, then List models and select a supported vision model. The initial model is opencode/qwen3.8-flash (opencode/gemini-4-argon also sees images). Availability depends on your proxy. A saved key is bound to its endpoint. Audio is recognized locally by Apple in US English. For phone tasks the transcript, screen image, visible text and action history go to the selected proxy and model provider. Avoid displaying sensitive content. The proxy key and runner credential are stored in device-only Keychain items.
6. Tap Done, then the sail. Allow microphone and speech recognition. If the Live Activity is missing, enable Settings → Apps → Flick → Live Activities. Heard text and task status can appear on the Lock Screen. Avoid running unattended.

With LITELLM_API_KEY already exported, `tools/push_keys.sh "$PHONE"` relaunches the **Debug** app and passes the key for the default proxy via the child environment. No key is written to a file or command argument. Check the saved indicator in Settings. Release ignores this input. For a simulator use `tools/push_keys.sh 'Flick iPhone' --sim`.

## Keeping phone control available

**Runner offline** means Flick cannot reach the local service. Keep your pairing. Try **Settings → iPhone runner → Start runner**, or tap **Flick Runner** on the Home Screen. The installed runner handles `ictrl://start` and starts its own test session while the developer disk image is mounted. Flick can open it automatically in the foreground. iOS may ask you to approve automation. Only the owner should answer device prompts.

The runner waits indefinitely between requests. Locking ends Flick’s listening session and prevents control, but does not itself clear pairing. iOS can reclaim a process under memory pressure. A reboot removes the developer disk image. Unlock the phone and let Xcode prepare it again after reboot. Keep the same signing identity and app containers. The runner saves keys in its private Application Support folder and expires them after 30 days without a successful call. Flick stores its copy in the device-only Keychain.

**One-time Mac setup.** With the unlocked phone trusted over USB, select the phone in Xcode → Window → Devices and Simulators (or [Manage Devices → Device Hub](https://developer.apple.com/documentation/Xcode/running-your-app-on-simulated-or-physical-devices)) and enable **Connect via network** if shown. Keep both devices on the same trusted Wi-Fi. Disconnect USB and check that `xcrun devicectl list devices` still shows the phone as available or connected. If not, reconnect USB and finish device preparation.

The installer records the selected device and signed bundle in `~/.flick/link/runner.json`. While the updated desktop brain runs, it checks that device every 30 seconds over USB or Wi-Fi and starts a missing runner, including after a manual stop. Remove the file to disable these checks. Use `FLICK_PHONE_KEEPER=0` when installing to leave the current configuration untouched. Running a new installation with a different physical device ID replaces the selection.

For immediate recovery from another app, turn on Flick Link and pair this iPhone in Link settings. A paired iPhone can request a check over authenticated Link (`runner/start`, empty body). The computer checks only its locally selected runner. With multiple iPhones paired, only the periodic check is available. Flick also tries an on-phone launch when in the foreground. It verifies a signed reply and retries a read once. It never replays an uncertain touch or typing request.

**Optional Windows or Linux computer.** Pair the phone with that computer for development and separately with Flick Link. Install [pymobiledevice3](https://doronz88.github.io/pymobiledevice3/latest/cli/developer/) on the desktop brain’s PATH, enable Wi-Fi pairing over USB with `pymobiledevice3 lockdown wifi-connections on`, and keep [the trusted tunnel](https://github.com/doronz88/pymobiledevice3/blob/master/docs/guides/ios17-tunnels.md) running with `pymobiledevice3 remote tunneld` (Administrator on Windows). Check `pymobiledevice3 developer dvt process-id-for-bundle-id --tunnel UDID BUNDLE` using the phone’s UDID and signed runner bundle. Copy only the installer’s runner.json to the same location in that computer’s home folder. The keeper uses DVT launch with `--no-kill-existing`. This path needs an already prepared device and has only been tested with simulated command responses.

To start manually from a Mac, substitute your prefix if changed.

```sh
xcrun devicectl device process launch --device "$PHONE" dev.flick.remote.ictrl.uitests.xctrunner
```

Free Personal Team builds expire after seven days. Reconnect and run `tools/install.sh "$PHONE"` again with the same team and identifiers to re-sign and reinstall both apps. No need to uninstall first.

## Simulator checks

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
./generate.sh
xcodebuild -project Flick.xcodeproj -scheme Flick -destination 'platform=iOS Simulator,name=Flick iPhone' \
  -derivedDataPath .build/DerivedData -jobs 2 -parallel-testing-enabled NO test
python3 Bridge/test_bridge.py
```

Substitute an installed simulator name. The UI test attaches screenshots to the test result. Regenerate after changes to project.yml or the source file list. The generator uses an installed XcodeGen or downloads the checksum-pinned 2.49.1 release into .build. See NOTICE and vendor/VENDORED.md for third-party code and licenses.

## Pair a Mac

1. Run Flick on the Mac, complete permissions and model setup, and choose the intended safety mode. Keep exactly one desktop app connected to the brain. Prefer Auto and stay near the Mac to review actions. The phone cannot approve prompts.
2. On a trusted private Wi-Fi network, run the following from this directory, replacing the address with the Mac’s Wi-Fi IPv4 address. Keep this process running. Use 127.0.0.1 for a simulator on the same Mac.

   ```sh
   python3 Bridge/bridge.py 192.168.1.20
   ```

3. In Finder use Go to Folder to open `~/.flick/iphone/`. Transfer **only Flick.json** privately to Files on your iPhone, for example using AirDrop. It grants control of your Mac. Never share it, print it, check it in or transfer key.pem. Open Flick settings, tap Pair Mac and choose the file. Delete the transfer copy and empty Recently Deleted. The phone keeps the pairing in its device-only Keychain. “Paired” means the file is saved. The first Mac task checks connectivity.
4. Grant Microphone, Speech Recognition and Local Network access when asked. The US English speech model must be available on the phone. Say “Siri, talk to Flick” or choose Flick’s Start listening shortcut for the Action button. Siri and the button open the app.
5. If the Mac address changes, restart the bridge with its new address and reimport the updated file. Forget Mac removes the local pairing. To revoke all copies, stop the bridge, remove the dedicated `~/.flick/iphone/` folder, restart and pair again. Keep the port off the public internet.

## How it works

The Mac app owns the WebSocket session, supplies screen frames and executes approved actions. The optional Python 3.9+ bridge uses its existing local Unix control socket at `~/.flick/control-8765.sock` (override with `--brain-port`). Leave the brain on loopback. The phone verifies the bridge certificate against the SHA-256 fingerprint imported from the Mac. The bridge requires a random bearer token over HTTPS on port 8766 (override with `--port`). It exposes only task submission, status and stop. It cannot change modes, approve actions, read screenshots or inject raw input through its API. The Mac's configured model provider may receive transcripts and screen content. The phone can speak the result aloud.

The phone polls every 600 ms. A replacement task waits for cancellation. The bridge tries to stop its active task after 12 seconds without an update. Stop is session-wide on the Mac, so the bridge checks task state and socket identity first. Those checks and stop are separate operations. Avoid starting another Mac task during cancellation. A network outage, bridge crash or Mac restart can prevent a confirmed stop. Check the Mac and press Esc twice if needed.

## Device checks

Verify microphone and speech permission prompts, speaker echo cancellation, interrupting a long reply, repeated requests, Siri, the Action button where available, Maps handoff, and task cancellation on Wi-Fi loss. Test with a harmless Mac task first. The simulator tests use doubles for speech and computer actions and do not control the host desktop.

## Troubleshooting a silent request

A runner error of `-32000` is a failed JSON-RPC method. It can mean the runner could not read the accessibility tree even when the screenshot worked. Flick then uses the screenshot and screen coordinates for up to 15 seconds before trying the tree again. Auto counts down before a tap or Return when the screenshot has no control labels. A stuck automation channel gets one reset before retrying a read. No provider or runner error text is displayed.

The home screen keeps the most recent result or error until the next request. With spoken replies on, Flick also reads phone task errors aloud. For a model error 400, use Settings → Model → List models and choose the full catalog ID, including its provider prefix.

Flick keeps a rolling 128 KiB log at `Documents/flick.log` in its private container. It is protected while locked and excluded from backups. It records speech boundaries, a restricted command vocabulary, routing, saved key length, pairing state, model HTTP status, parsed action types and runner RPC outcomes. Other words and free-form action arguments are masked. Screenshots, credentials, request bodies and server error text are omitted. Treat the log as private.

For a connected, unlocked development phone, set PHONE as above and run from the iOS directory.

```sh
xcrun devicectl device copy from --device "$PHONE" --domain-type appDataContainer \
  --domain-identifier dev.flick.remote --source Documents/flick.log --destination .build/flick.log
```

For a Debug-only connection check, launch with the following command. It checks the paired runner, requests the configured model catalog and sends one generated blue square to the configured model. This can incur a model charge. It neither captures the phone screen nor performs returned actions. Look for `device_info ok`, `catalog configured=true`, `model HTTP 200` and `probe colorMatch=true` in the log.

```sh
xcrun devicectl device process launch --device "$PHONE" --terminate-existing dev.flick.remote -- --check-connections
```
