# Developing Flick for iPhone

Building, testing and the parts behind the iPhone app. To install and use it, read the [iPhone guide](README.md).

**On this page:** [Build and test](#build-and-test) · [Logs](#logs) · [Let a computer start the runner](#let-a-computer-start-the-runner) · [The Mac bridge](#the-mac-bridge)

Run the commands from the `ios` folder. `$PHONE` is your phone's identifier, as in the [install steps](README.md#install).

## Build and test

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

## Logs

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

## Let a computer start the runner

`tools/install.sh` saves the phone and runner in `~/.flick/link/runner.json`. While Flick's brain runs on that computer, it checks every 30 seconds and starts a missing runner over USB or Wi-Fi. For Wi-Fi, turn on **Connect via network** for the phone in Xcode.

If the phone is paired with the computer in Flick Link, Flick can also ask for the runner when it needs it. That works with one paired iPhone.

Delete `runner.json` to stop the checks. Run the installer with `FLICK_PHONE_KEEPER=0` to leave the file as it is.

On Windows or Linux this needs [pymobiledevice3](https://doronz88.github.io/pymobiledevice3/latest/cli/developer/) with its [tunnel](https://github.com/doronz88/pymobiledevice3/blob/master/docs/guides/ios17-tunnels.md) running, and a copy of `runner.json`.

## The Mac bridge

The bridge is a separate program that connects one iPhone to a Mac. For everyday use, [Flick Link](../docs/link.md) does more. Over the bridge the phone can start and stop a task on the Mac and see its status, and nothing else. The Mac asks its own questions, which you answer there.

1. Open Flick on the Mac.
2. From the `ios` folder, run `python3 Bridge/bridge.py` with the Mac's Wi-Fi address, and leave it running:

   ```sh
   python3 Bridge/bridge.py 192.168.1.20
   ```

3. Send `~/.flick/iphone/Flick.json` to the phone with AirDrop. The file lets its holder control your Mac, so don't share it. Never send `key.pem`.
4. In Flick on the phone, set **Control** to **Mac**, tap **Pair Mac** and choose the file. Then delete the file.

If the Mac's address changes, start the bridge with the new one and pair again. To cut off every paired phone, stop the bridge and delete `~/.flick/iphone`.

The bridge listens on port 8766 with a self-signed certificate that the phone checks, and needs the token from the file. Don't open the port to the internet. If the phone loses the connection, the bridge tries to stop the task after 12 seconds. Check the Mac and press Esc twice if you're not sure.

Third-party code and licences are in [NOTICE](NOTICE) and [vendor/VENDORED.md](vendor/VENDORED.md).
