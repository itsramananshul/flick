# Flick for Android

Say what you want, and Flick taps, types and scrolls on your phone for you.

**On this page:** [What you need](#what-you-need) · [Install](#install) · [Set it up](#set-it-up) · [Use it](#use-it) · [What is sent](#what-is-sent) · [Build it yourself](#build-it-yourself)

<p align="center"><img src="../docs/screenshots/android/home.webp" width="260" alt="Flick on an Android phone, turned off, with a round button to turn it on"></p>

## What you need

- A phone with Android 11 or newer.
- The address and key of an OpenAI-compatible service, such as OpenRouter or LiteLLM, with a model that can see images.

## Install

1. On your phone, download [Flick for Android](https://github.com/itsramananshul/flick/releases/latest/download/Flick-android.apk) and open the file.
2. If Android asks, tap **Settings**, turn on **Allow from this source**, go back and tap **Install**.
3. Open Flick.

## Set it up

Flick asks for these one at a time:

| Permission | What it's for |
|---|---|
| **Float over your apps** | Shows Flick's strip and cursor on top of the app you're in |
| **Microphone** | Hears you while Flick is on |
| **Let Flick tap for you** | Taps, types and scrolls. This is Android's accessibility service |
| **Notifications** (optional) | Keeps a stop button in the notification shade |

If a switch is greyed out, or Android says "App was denied access", tap the switch once anyway. Then open **Settings > Apps > Flick**, tap **⋮**, choose **Allow restricted settings** and try again.

Next, enter the **Endpoint** (the address of your service, starting with `https`), the **API key** and the name of the **Model**. Then choose **Auto**, which asks before it deletes, buys, sends or signs out, or **Full access**, which doesn't ask. You can change all of this later in Flick's settings.

## Use it

1. Open Flick, tap the round button to turn it on, and allow screen sharing.
2. Say what you want, in any app: "Open Maps and find a bakery near me".
3. Say "stop" to end a task.

If you'd rather hold a button while you speak, choose **Push to talk** in the settings and hold the strip. Tap the strip to type.

To use your phone and your computer together, pair them with [Flick Link](../docs/link.md#set-it-up).

## What is sent

While a task runs, your request, a picture of the screen and the text on it go to the service you set. Password fields are skipped, and Flick never types in one.

## Build it yourself

You need JDK 21 and the Android SDK.

```sh
cd android
./gradlew --no-daemon assembleDebug
adb install app/build/outputs/apk/debug/app-debug.apk
```

[How the Android app works](ARCHITECTURE.md) describes the code.
