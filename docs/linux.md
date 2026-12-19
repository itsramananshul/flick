# Flick for Linux (beta)

The download comes shortly. The steps below work once it is there.

Download one AppImage for a 64-bit Intel or AMD computer (x86_64). You can type your first request without setting up a microphone.

This is a beta. So far it has been tested in virtual machines, not on real computers or with a real microphone. If something doesn't work, [tell us](https://github.com/itsramananshul/flick/issues).

## Download and start

1. Download [Flick-linux.AppImage](https://github.com/itsramananshul/flick/releases/latest/download/Flick-linux.AppImage). Keep it in a folder you can write to.
2. Open a terminal in that folder. Run these commands to make the file executable and start Flick.

   ```sh
   chmod +x Flick-linux.AppImage
   ./Flick-linux.AppImage
   ```

If you get an error about FUSE, start Flick this way instead.

```sh
./Flick-linux.AppImage --appimage-extract-and-run
```

## Set up Flick

1. **Agent.** Choose a command-line AI you've signed in to. For a ChatGPT plan, [install Codex](https://developers.openai.com/codex/cli/), run `codex login`, then click **Scan again**. You can also enter an OpenAI-compatible server address and a model that accepts images. Flick needs a desktop keyring with Secret Service to save a key.
2. **Safety.** Choose **Guide** to have Flick point things out or **Drive** to let it click and type. Leave **Full access** off if you want Flick to ask before risky steps.
3. **Voice.** To speak, choose your microphone and click **Download speech model**. The download is about 670 MB. You need PulseAudio or PipeWire with PulseAudio support. You can also skip this step.

Click the strip and type a request, such as **Open Calculator**. Press Enter. To change your choices later, open **Settings**.

## X11

Turn on desktop accessibility so Flick can read the controls in the active app. Press **Ctrl+Alt+Space** to switch the microphone on or off.

Move the mouse or type in another app to pause. Type **go on** in Flick to resume. Press **Esc twice** to stop.

## Wayland on GNOME and KDE

If you first set up Flick on Wayland, it starts in **Guide**. To let it click and type, choose **Drive** in **Settings > Safety**. When your desktop asks, share your primary screen, allow remote control and approve a stop shortcut. Flick requests **Ctrl+Alt+Period**. Use the shortcut your desktop confirms.

**Moving the mouse or typing doesn't pause Flick on GNOME or KDE with Wayland.** Click **Stop** or use the approved shortcut. If you can't grant control or register a shortcut, stay in Guide or sign in to an X11 session.

- Expect to share your screen again for each task.
- Click the microphone on the strip to speak.
- On GNOME, drag the arrow to move Flick's window. If a confirmation is behind another window, use **Alt+Tab** to bring Flick back. After approving, check that the intended field has focus before continuing.

## Playback and updates

Flick can play or pause media in players that support the Linux media controls (MPRIS). On X11, bring the player you want to the front. On Wayland, Flick may be unable to choose between several players.

Open **Settings > Updates** and click **Check for updates**. If an update is available, click **Download and install**, then quit and reopen Flick.

## What the AI sees

Screen images go to the AI you choose. On X11 you can turn off **Include accessible controls from the active app** in **Settings > Privacy**. On Wayland these controls are unavailable. Keep passwords and other private details off screen. Flick can't hide a field it can't identify.
