# Flick for iPhone

Flick on the iPhone has two parts. The **Flick** app listens, talks and asks the model. **Flick Runner** does the tapping and typing. You build both yourself with Xcode and put them on your phone.

## What you need

- A Mac with Xcode 27 and an Apple Account signed in to it. A free account works, but then you have to install again every seven days.
- An iPhone with iOS 17 or newer. Phone control is built for iOS 27.
- The address and key of an OpenAI-compatible server, such as LiteLLM, with a model that can see images.

## Install

1. Connect the phone with a cable, unlock it and tap **Trust**. In Xcode, open **Window > Devices and Simulators** and wait until the phone is ready.
2. On the phone, turn on **Settings > Privacy & Security > Developer Mode**. It restarts.
3. In a terminal, from the `ios` folder:

   ```sh
   export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
   xcrun devicectl list devices
   export PHONE='your-device-identifier'
   tools/install.sh "$PHONE"
   ```

   The script downloads a library of about 215 MB, builds and signs everything, installs both apps and starts the runner.
4. If iOS won't open the app, go to **Settings > General > VPN & Device Management**, choose your developer account and trust it.
5. In Flick, open **Settings** and tap **Pair runner**. Hold the **Authorization Request** notification and tap **Allow**. This lets Flick control your phone, so only allow a request you made yourself.
6. Under **Model**, enter the `https` address of your server. `/v1` is added if you leave it out. Enter the key, tap **Save key**, then **List models**, and pick one that can see images.
7. Tap **Done**, then the sail. Allow the microphone and speech recognition.

When you install again, use the same Apple team and bundle id. You don't need to delete the old app. The bundle id is `dev.flick.remote`. If Apple says it's taken, set `ICTRL_BUNDLE_PREFIX` to your own before the first build. `DEVELOPMENT_TEAM` picks a team when you have more than one.

## Use it

Tap the sail, or say "Siri, talk to Flick", and say what you want. Keep the phone unlocked. Flick keeps listening when you switch apps.

- "Open Calculator and multiply twelve by twelve"
- "Open Notes and search for groceries"
- "Go home", "scroll down"

You can add to a task while it runs. A new command replaces it. Say "stop" or tap **Stop** to end the session. Locking the phone, a phone call and opening Flick's settings end it too.

**Auto** waits three seconds before it sends, posts, pays, deletes or signs out. To cancel, say "stop", tap **Cancel** in the app, or hold the Dynamic Island and tap **Cancel** there. **Full access** doesn't wait. Flick recognizes risky buttons by their names, so it can miss one. Watch the screen, and don't ask it to enter passwords.

To control a computer from the phone, pair them with [Flick Link](../docs/link.md).

## What is sent

Apple's speech recognition turns your voice into text on the phone, in US English. For a phone task, your request, a picture of the screen, the text on it and the last steps go to the server you set. The key and the pairing are kept in the Keychain on this device.

What you say and the task's status can show on the Lock Screen.

## When the runner is offline

**Runner offline** means Flick can't reach Flick Runner. You don't need to pair again.

- Tap **Settings > Start runner**, or open **Flick Runner** from the Home Screen.
- After the phone restarts, connect it to Xcode once so that Xcode can prepare it again.
- If the runner says the key is wrong, tap **Forget runner** and pair again. A pairing also ends after 30 days without use.

You can also start it from the Mac:

```sh
xcrun devicectl device process launch --device "$PHONE" dev.flick.remote.ictrl.uitests.xctrunner
```

### Let your computer start it

`tools/install.sh` saves the phone and runner in `~/.flick/link/runner.json`. While Flick's brain runs on that computer, it checks every 30 seconds and starts a missing runner over USB or Wi-Fi. For Wi-Fi, turn on **Connect via network** for the phone in Xcode.

If the phone is paired with the computer in Flick Link, Flick can also ask for the runner when it needs it. That works with one paired iPhone.

Delete `runner.json` to stop the checks. Run the installer with `FLICK_PHONE_KEEPER=0` to leave the file as it is.

On Windows or Linux this needs [pymobiledevice3](https://doronz88.github.io/pymobiledevice3/latest/cli/developer/) with its [tunnel](https://github.com/doronz88/pymobiledevice3/blob/master/docs/guides/ios17-tunnels.md) running, and a copy of `runner.json`. It has only been tested with simulated answers.

## The older Mac bridge

Before Flick Link there was a separate bridge between the iPhone and a Mac. It still works. The phone can start and stop a task on the Mac and see its status, and nothing else. The Mac asks its own questions, which you answer there.

1. Open Flick on the Mac.
2. From the `ios` folder, run `python3 Bridge/bridge.py` with the Mac's Wi-Fi address, and leave it running:

   ```sh
   python3 Bridge/bridge.py 192.168.1.20
   ```

3. Send `~/.flick/iphone/Flick.json` to the phone with AirDrop. The file lets its holder control your Mac, so don't share it. Never send `key.pem`.
4. In Flick on the phone, set **Control** to **Mac**, tap **Pair Mac** and choose the file. Then delete the file.

If the Mac's address changes, start the bridge with the new one and pair again. To cut off every paired phone, stop the bridge and delete `~/.flick/iphone`.

The bridge listens on port 8766 with a self-signed certificate that the phone checks, and needs the token from the file. Don't open the port to the internet. If the phone loses the connection, the bridge tries to stop the task after 12 seconds. Check the Mac and press Esc twice if you're not sure.

## For developers

Generate the project and run the tests in a simulator:

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
./generate.sh
xcodebuild -project Flick.xcodeproj -scheme Flick -destination 'platform=iOS Simulator,name=Flick iPhone' \
  -derivedDataPath .build/DerivedData -jobs 2 -parallel-testing-enabled NO test
python3 Bridge/test_bridge.py
```

Use the name of a simulator you have. Run `./generate.sh` again after you change `project.yml` or add a file. The tests use stand-ins for speech and the runner.

With `LITELLM_API_KEY` set, `tools/push_keys.sh "$PHONE"` starts a Debug build and hands it the key without writing it to a file. The key is saved for the address the build was made with. Put it in `Config/Local.xcconfig`, which git ignores, then build and install:

```
FLICK_MODEL_SERVER = models.example.com
```

Leave out `https://`, because these files read `//` as a comment. Without this line the app starts with no address, and the script stops without saving a key. Add `--sim` after a simulator's name to use one.

### Logs

Flick keeps the last 128 KiB of its log on the phone. It records steps and error codes, but not your words, screenshots or keys. Copy it with:

```sh
xcrun devicectl device copy from --device "$PHONE" --domain-type appDataContainer \
  --domain-identifier dev.flick.remote --source Documents/flick.log --destination .build/flick.log
```

A Debug build started with `--check-connections` tests the runner and the model, then writes the result to the log. It sends one generated picture to the model and never your screen.

```sh
xcrun devicectl device process launch --device "$PHONE" --terminate-existing dev.flick.remote -- --check-connections
```

A runner error `-32000` usually means the runner couldn't read the controls on the screen. Flick then works from the picture for up to 15 seconds before it tries again. For a model error 400, pick the model from **List models** so its full name is used.

Third-party code and licences are in [NOTICE](NOTICE) and [vendor/VENDORED.md](vendor/VENDORED.md).
