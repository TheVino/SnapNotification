# SnapNotification

A fast, customizable volume, media and lock-key flyout for Windows 11. It takes the place of the Windows volume popup and keeps answering when the processor is busy. Built with Tauri v2, Rust and vanilla TypeScript.

<img src="docs/images/flyout.png" width="397" alt="Compact flyout in the Sand theme: cover, title, artist, media buttons, progress bar and volume bar">

<img src="docs/images/flyout-caps-lock.png" width="246" alt="Caps Lock flyout in the Forest theme">

<img src="docs/images/flyout-large.png" width="316" alt="Large-cover flyout in the Grape theme"> <img src="docs/images/settings.png" width="340" alt="Settings window with the themes and appearance options">

## What it does

- Volume keys change the volume at once and show the flyout. The Windows popup does not appear for them.
- Media keys go straight to the app that is playing. The flyout shows the cover, title, artist, elapsed and total time, and buttons for previous, play/pause and next.
- Click or drag the volume bar to set the volume, and the progress bar to move through the song or video (if the player allows it).
- Caps Lock and Num Lock show their new state.
- The arrow beside the volume opens a mixer: the volume and mute of each program that uses sound.
- Media in the taskbar, if you turn it on: cover, title and artist beside the Windows weather button, with an optional sound visualizer. A click opens the flyout.
- If you turn it on, the flyout also appears when a track ends and the next one starts by itself.
- Ten themes besides System: Light, Dark, Midnight, Black, Arctic, Forest, Grape, Ember, Sand and Rose.
- You choose the accent color, size, opacity, rounded corners, time on screen, compact or large-cover layout, and which flyouts appear.
- Turn on "Allow dragging the flyout" in the settings to put it in any place, separately on each monitor.
- In Portuguese (pt-BR) or English. On the first run it is Portuguese if Windows is in Portuguese, otherwise English.
- It makes no network requests, except to GitHub when you click "Check for updates" in the settings. It needs no administrator rights and never takes the focus from your game.

To open the settings, click the tray icon. Its right-click menu also has pause, which gives the keys back to Windows, and quit.

What changed in each version: [CHANGELOG.md](CHANGELOG.md).

## Download

Open the [latest release](https://github.com/TheVino/SnapNotification/releases/latest) and download one of these files:

| File | Pick it if |
|---|---|
| `SnapNotification_x.y.z_x64-setup.exe` | You want a normal install, with a Start menu entry and an uninstaller. Recommended for most people. |
| `SnapNotification_x.y.z_x64-portable.zip` | You prefer not to install anything. Unzip it to any folder and run `snapnotification.exe`. |

Both run the same program. It is tested on Windows 11. It should also run on Windows 10, with a solid background, but that is not tested. The settings window needs the WebView2 runtime, which Windows 11 already includes. The installer asks for English or Portuguese (Brazil); this does not set the language of the app.

### "Windows protected your PC"

Windows shows this blue screen for programs that have no paid code-signing certificate, and this free project has none. It does not mean a virus was found. Click "More info", then "Run anyway". It usually appears only the first time you open the file.

### Can I trust the file? (optional)

The app reads volume, media and lock keys through a Windows keyboard hook. It also listens to raw keyboard input, only to notice when Windows has removed that hook. Both see every key, so it is fair to ask what the app does with the others: it passes them on and never stores or sends them. The code is in [src-tauri/src/keys.rs](src-tauri/src/keys.rs).

The sound visualizer, off by default, listens to what the PC is playing (not to the microphone) to draw its bars. It does so only while a player is playing and the taskbar is on screen, keeps about 40 thousandths of a second in memory, and never stores or sends any of it. The code is in [src-tauri/src/taskbar/sound.rs](src-tauri/src/taskbar/sound.rs).

The release files are built by GitHub's servers from this repository, not on the author's PC. You can check this yourself:

1. **The file is exactly the one published here.** Open PowerShell in the folder where you saved it and run:

   ```powershell
   Get-FileHash .\SnapNotification_1.1.1_x64-setup.exe
   ```

   Compare the long code it prints with the line for the same file in `SHA256SUMS.txt` on the release page. Upper or lower case does not matter. If one character differs, do not run the file.

2. **GitHub built the file from this code** (for people who use the [GitHub CLI](https://cli.github.com/)):

   ```
   gh attestation verify SnapNotification_1.1.1_x64-setup.exe --repo TheVino/SnapNotification
   ```

Both checks work the same way for the `.zip`.

### Removing it

- **Installer:** use "Add or remove programs". The uninstaller also removes the "Start with Windows" entry.
- **Portable:** if you turned on "Start with Windows", turn it off first. Then choose "Quit" in the tray menu and delete the folder.

Settings are stored in `%APPDATA%\com.thevino.snapnotification`, and the settings window keeps its cache in `%LOCALAPPDATA%\com.thevino.snapnotification`. If those folders are still there afterwards, delete them.

## Known limits

- Games in exclusive fullscreen hide the flyout, because Windows allows no other window there. The volume still changes. Borderless fullscreen works.
- Volume buttons on some Bluetooth headsets are handled by Windows before any app sees them. The Windows popup may then appear together with this one.
- While a program running as administrator has the focus (Task Manager, some games), Windows does not show the keys to this app. The Windows popup then appears as well.
- Live streams, and players that do not report a length, show no progress bar. The next track is not announced for them either.
- The taskbar widget appears only on the main monitor, and needs centered icons with free space at the left. Windows has no official place for it, so a Windows update may break it until the app is updated.
- The mixer lists the programs that play on the default device.

## How it stays fast

The keyboard hook has a thread of its own that only decides whether a key is ours and passes it along. Volume and media run on a second thread, and the flyout, a native window drawn with Direct2D, on a third. The taskbar widget and the mixer have threads of their own, which exist only while they are in use. The web view exists only while the settings window is open.

Measurements and method: [docs/performance.md](docs/performance.md).

## Build from source

Requirements: Node 24, Rust (stable) and the MSVC build tools (Visual Studio Build Tools with the C++ workload).

```
npm ci
npm run tauri dev      # run in development
npm run tauri build    # NSIS installer in src-tauri/target/release/bundle/nsis/
npm test               # settings window tests (Vitest)
cargo test --manifest-path src-tauri/Cargo.toml
```

`cargo test` needs the built frontend, so run `npm run build` first.

## License

[MIT](LICENSE).
