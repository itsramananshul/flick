# Flick for Linux (beta)

Flick for Linux is a beta. It was tested only in virtual machines, not on real computers and not with a real microphone.

## What you need

- A 64-bit x86_64 Linux computer.
- A signed-in command-line AI, or your own OpenAI-compatible endpoint.
- For microphone input: PulseAudio or PipeWire's Pulse service, and a one-time speech model download (about 670 MB).
- For saving an endpoint key: a desktop keyring with Secret Service.

## Download and start

1. Download [Flick-linux.AppImage](https://github.com/itsramananshul/flick/releases/latest/download/Flick-linux.AppImage) and keep it in a folder where you can write files.
2. In that folder, run:

   ```sh
   chmod +x Flick-linux.AppImage
   ./Flick-linux.AppImage
   ```

If FUSE is not available, run:

```sh
./Flick-linux.AppImage --appimage-extract-and-run
```

## Connect an AI

Choose a signed-in command-line agent or your own compatible endpoint in **Settings > Agent**.

For a ChatGPT plan, [install Codex](https://developers.openai.com/codex/cli/), run `codex login` in a terminal, then select **Scan again** in Flick.

## Permissions and controls

### X11

- Flick needs desktop accessibility enabled.
- Click the strip to ask.
- Press **Ctrl+Alt+Space** to turn the microphone on or off.
- Move your mouse or type to pause Flick. Type `go on` to continue.
- Press **Esc twice** to stop.

### Wayland (GNOME and KDE)

On first setup, Wayland starts in Guide mode. Choose **Drive** in Safety to let Flick act.

1. Choose your main screen.
2. Allow remote interaction.
3. Approve the stop shortcut (**Ctrl+Alt+Period** by default).

GNOME and KDE Plasma ask you to share the screen again for each task.

- **On GNOME and KDE with Wayland, moving the mouse or typing does not pause Flick.** Use the Stop shortcut or the Stop button.
- Use the microphone button for voice input.
- On GNOME, drag the arrow to move the window, or press **Alt+Tab** to bring it back.
- If your desktop cannot grant control or bind a stop shortcut, use Guide mode or sign in to an X11 session.

## Known limits

- Beta: tested only in virtual machines. Real hardware, multi-monitor Wayland, and real microphone audio were not tested.
- On GNOME and KDE with Wayland, you can't pause Flick by moving the mouse or typing. Use the Stop shortcut or the Stop button.
- Avoid showing sensitive information, especially in custom controls that do not identify password fields.
- Finding a moment in a video and some other features of the Mac and Windows apps aren't there yet.
