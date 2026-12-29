# Changelog

## 1.1.1

- Volume mixer: programs made with WebView2 have their own row, with their own name, icon, volume and mute. Before, they were all joined under "Microsoft Edge WebView2".
- Volume mixer: programs from the Microsoft Store, such as WhatsApp, show their own name and icon instead of a generic one.

## 1.1.0

- New: volume mixer. The arrow beside the volume shows each program that uses sound, with its own volume and mute.
- New: media in the taskbar, with an optional sound visualizer. Off by default, under "Taskbar" in the settings. It sits beside the Windows weather button, and the settings show how to turn that button off.
- New: the flyout can appear when the next track starts by itself. Off by default.
- New: "Check for updates" in the settings. It asks GitHub only when clicked, and opens the download page if there is a newer version.
- The volume no longer jumps when a player opens or closes while its bar is being dragged.

## 1.0.1

- Holding mute, play/pause, next, previous or stop counts as one press. Holding a volume key still repeats.
- The media keys recover by themselves if the Windows media service restarts or is late at logon.
- Caps Lock and Num Lock show the flyout only when their state changes, for keys remapped by another program.
- Minimizing the settings window hides the preview.
- The preview's sample text follows the language at once.
- The flyout moves at once when the resolution or the taskbar changes.
- A warning appears if "Back to the default position" cannot be saved.
- "Start with Windows" is always for the current user only, so the uninstaller can always remove it.

## 1.0.0

First release.

- Flyout for volume, media, Caps Lock and Num Lock, in place of the Windows volume popup.
- Media controls with cover, title, artist and progress. The volume and progress bars can be clicked and dragged.
- Ten themes besides System, with accent color, size, opacity, corners, layout and time on screen to choose.
- Position by dragging, saved for each monitor.
- Portuguese (pt-BR) and English, in the app and in the installer.

Known limits:

- Games in exclusive fullscreen hide the flyout.
- The Windows popup may also appear with volume buttons on some Bluetooth headsets, and while a program running as administrator has the focus.
