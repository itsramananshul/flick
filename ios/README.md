# Flick for iPhone

Say what you want, and Flick taps and types on your iPhone for you.

**On this page:** [What you need](#what-you-need) · [Install](#install) · [Use it](#use-it) · [What is sent](#what-is-sent) · [When the runner is offline](#when-the-runner-is-offline)

<p align="center"><img src="../docs/screenshots/ios/home.webp" width="260" alt="Flick on an iPhone, turned off, with a round button to turn it on"></p>

Flick on the iPhone has two parts. The **Flick** app listens, talks and asks the model. **Flick Runner** does the tapping and typing. You build both with Xcode and put them on your phone.

## What you need

- A Mac with Xcode 27 and an Apple Account signed in to it. With a free account, install again every seven days.
- An iPhone with iOS 27.
- The address and key of an OpenAI-compatible service, such as OpenRouter or LiteLLM, with a model that can see images.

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

Your computer can also start the runner by itself whenever it's missing. That and everything else for building and testing is in [Developing Flick for iPhone](DEVELOPMENT.md).
