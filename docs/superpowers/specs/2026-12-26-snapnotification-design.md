# SnapNotification: design

Date: 2026-12-26
Status: approved by the owner on 2026-12-26

## Intent

The owner replaced the Windows 11 volume flyout with ModernFlyouts because they wanted customizable flyouts (position, size, themes and more) and media controls inside the flyout. Since then, when the CPU is busy (several Claude Code tasks plus a game), the volume and media keys stop responding for up to about 20 seconds; then the volume changes and the flyout appears, all at once. The sound is late too, not only the popup. With ModernFlyouts closed, the delay is gone (confirmed by the owner on 2026-12-26), and the native Windows path was fast before it was installed.

Likely cause: ModernFlyouts takes the keys with a low-level keyboard hook in a .NET process, and every key waits for that hook to answer. Under load its thread is not scheduled in time, so keys pile up and are released in a burst. (To be confirmed by reading its source; nothing is copied from it.)

SnapNotification gives the owner what ModernFlyouts gave (customizable flyouts, themes, media controls) without that delay. Daily use first, portfolio second (same standard as Weather Forecast: two languages, releases with checksums and attestation, a HyperFrames video, a page on techvino.com.br).

Success: with every CPU core busy, a volume key press changes the volume in under 30 ms and the flyout's first frame is on screen in under 100 ms (95th percentile, measured as in "Performance budget"), and the owner's real load (Claude Code tasks plus a game) shows no delay. Idle, the app uses no measurable CPU. Private memory with the settings window closed is measured and kept as low as possible (aim: under 20 MB); when memory and latency conflict, latency wins.

## Goals (v1)

1. Volume keys (up, down, mute): applied directly to the default playback device; Windows never sees them, so its own flyout never appears for them.
2. Volume changes from any other source (an app, the Windows mixer, headset buttons): shown in the same flyout.
3. Media keys (play/pause, next, previous, stop): sent straight to the current media session. The flyout shows the cover, title, artist and play state, with clickable previous, play/pause and next buttons. It also shows the progress of the track or video with elapsed and total time (owner request, 2026-12-26), redrawn once per second only while the flyout is visible; players that report no duration get no bar.
4. Caps Lock and Num Lock: the flyout shows the new state. These keys are observed, never blocked.
5. Customization, applied live: position (drag, per monitor), size, time on screen, transparency, corner rounding, which flyouts are on (volume, media, lock keys), compact or large-cover layout, accent color, and themes.
6. Themes: System, Light and Dark, plus a set of ready-made themes. The owner picks the set from image mockups before they are implemented.
7. A settings window that holds every option above, plus language, start with Windows and pause.
8. Tray icon: left click opens settings; right-click menu with settings, pause and quit.
9. Portuguese (pt-BR) and English for every string, including the installer. First run: Portuguese if Windows is in Portuguese, otherwise English.
10. Releases like Weather Forecast: installer and portable zip built by GitHub Actions, `SHA256SUMS.txt`, `actions/attest`, README and CHANGELOG.

## Non-goals (v1)

- Brightness and airplane mode (owner does not use them; desktop PC with external monitors).
- Showing the flyout over exclusive-fullscreen games. Windows does not allow any window there, its own flyout included. Volume still changes at once; only the flyout is not visible. Borderless-fullscreen games do show it.
- Hiding Windows' own flyout when it is raised by something other than our keys (for example Bluetooth headset buttons, which Windows handles before any app). Both flyouts may show in that case. Revisit after v1 if it bothers the owner.
- Microphone mute, per-app volume, device switching, more languages, user-made theme files.
- Windows 10 polish. It should run there (solid background instead of acrylic), but only Windows 11 is tested.

## Anti-goals (a failure even if it works)

- Repeating ModernFlyouts' delay. Nothing slow on the key path: no COM, WinRT, disk, allocation-heavy work, garbage-collected runtime or web view on the thread that receives keys.
- The settings web view running while the settings window is closed.
- Any looping animation or idle repaint. The flyout fades in and out once per show; nothing runs while it is hidden.
- Network access of any kind. The app makes zero network requests.
- Admin rights, a driver, a service, or changes to system files.
- Emoji anywhere (owner rule). Flyout icons come from the Windows icon font (Segoe Fluent Icons, falling back to Segoe MDL2 Assets).
- The ModernFlyouts name, logo or look, or code copied from it. Its source may be read to learn how Windows behaves.
- Machine specs (CPU model, RAM, OS build) in any published document (owner rule). Benchmarks say "one Windows 11 machine".

## Approaches considered (owner picked hybrid B)

- A. Tauri for everything, flyout drawn by WebView2. Most reuse from Weather Forecast, but WebView2 renderer processes compete for CPU under load, so the flyout could still show late.
- B. Pure Rust on the Win32 API. Fastest and lightest, but a settings window with this many options would be slow to build and plain to look at.
- **Hybrid B (chosen).** A Tauri app whose Rust side owns a native flyout (Win32 window, Direct2D) and the key path, and which opens a WebView2 settings window only on demand, closing it fully when dismissed. Same flyout speed as B; Tauri brings the installer, tray, autostart, single instance and the Weather Forecast release pipeline, and the settings page reuses Weather Forecast's custom dropdown, i18n and Vitest setup.
- C. C# with WinUI 3. Native acrylic, but reuses nothing, needs the .NET runtime, and the ModernFlyouts community reported transparency problems porting to it.

## Design

### Process and threads

- One Tauri process, single instance (`tauri-plugin-single-instance`; a second launch opens settings in the first one).
- Starts with no web view window. WebView2 must not load until settings open; the spike confirms this and measures memory with settings closed.
- Process priority: `ABOVE_NORMAL_PRIORITY_CLASS`; raised to `HIGH_PRIORITY_CLASS` only if the spike needs it.
- **Key thread** (spawned by us, not Tauri's): installs `WH_KEYBOARD_LL`, runs only a message loop, priority `THREAD_PRIORITY_TIME_CRITICAL`. Its callback decides in constant time whether to swallow the key, posts the action to the action thread, and returns.
- **Action thread**: owns Core Audio and the media session objects; applies volume and media actions; tells the flyout thread what to show.
- **Flyout thread**: owns the flyout window and its message loop; draws with Direct2D/DirectWrite. Separate from Tauri's main thread so the settings window never delays the flyout.
- Tauri's main thread: tray, settings window, commands from the settings page.
- Windows removes a low-level hook whose callback is too slow (`LowLevelHooksTimeout`). The app must notice a lost hook and reinstall it; how to detect it is settled in the spike.

### Keys

| Key | What happens |
|---|---|
| `VK_VOLUME_UP` / `VK_VOLUME_DOWN` | Swallowed. Volume ±2 (same step as Windows), clamped to 0-100. Auto-repeat while held works. |
| `VK_VOLUME_MUTE` | Swallowed. Mute toggles. |
| `VK_MEDIA_PLAY_PAUSE`, `VK_MEDIA_NEXT_TRACK`, `VK_MEDIA_PREV_TRACK`, `VK_MEDIA_STOP` | Swallowed only when a media session exists, then sent to it. With no session, passed on to Windows so players that do not use media sessions keep working. |
| `VK_CAPITAL`, `VK_NUMLOCK` | Passed on. After the key is released, the flyout shows the new state (if lock-key flyouts are on). |
| Anything else | Passed on untouched. |

Pause uninstalls the hook, so every key goes back to Windows. If the app crashes, the hook dies with it and Windows takes the keys again. Turning a flyout off in settings only stops showing it; volume and media keys are still handled.

The "swallow or pass" decision is a pure function (key, flags, pause state, session exists) covered by unit tests.

### Audio and media

- Core Audio: `IAudioEndpointVolume` on the default render device; `SetMasterVolumeLevelScalar` and `SetMute`. An `IAudioEndpointVolumeCallback` shows the flyout for changes from other sources (our own changes carry our event context GUID and are not shown twice). `IMMNotificationClient` follows default-device changes.
- Media: `Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager` (WinRT through the `windows` crate). Current session, its title, artist, play state and thumbnail (decoded with WIC into a Direct2D bitmap). Play/pause, next, previous, stop through the session's `Try...Async` calls on the action thread, from keys or flyout buttons.

### Flyout window

- Created once at start and kept hidden. Styles: `WS_POPUP`, extended `WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE`; shown with `SW_SHOWNOACTIVATE`. It never takes focus from a game or any other app, even when its buttons are clicked, and never appears in Alt+Tab.
- Look: Windows 11 acrylic through `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW)` when the theme uses it; corner rounding through `DWMWA_WINDOW_CORNER_PREFERENCE` or drawn by us when the user picks a custom radius. Windows 10 or failure: solid theme color.
- Layouts: volume (speaker icon by level or muted, bar, number); media, compact or large cover (cover, title, artist, buttons, plus the volume bar when the change was volume); lock key (icon and "Caps Lock ativado" / "Caps Lock on" and so on). Sizes follow the size setting; spacing and proportions follow Windows 11 flyouts.
- Mouse: the media buttons are clickable. Clicking the volume bar sets that volume, and dragging along it follows the pointer; clicking or dragging the progress bar moves the track there when the button is released, if the player allows it (owner request, 2026-12-26); while the pointer is over the flyout it stays visible. Dragging moves it when position is unlocked.
- Timing: fade in about 100 ms, stays for the "time on screen" setting (default 2.5 s) after the last change or after the pointer leaves, fade out about 200 ms. A new change while visible updates it in place and restarts the timer.
- Monitor: the one that holds the foreground window (where the game is). Position: stored as an anchor and offset inside that monitor's work area, so it survives resolution and monitor changes; default bottom center, above the taskbar, like Windows.
- The flyout reads all its look from one theme value (colors, accent, backdrop on/off, opacity, corner radius, size, layout). Settings changes rebuild that value and redraw; nothing else changes.

### Settings window

- A Tauri web view window, opened from the tray or a second launch, destroyed on close.
- Every goal-5 option, theme picker, language, start with Windows, pause. Changes apply at once; while the settings window is open, the real flyout stays visible as the preview, with sample media when nothing is playing.
- Reuses from Weather Forecast: the custom dropdown, the i18n table pattern and its completeness test, the System/Light/Dark handling, Vitest. Text that comes from media sessions never enters the settings page; if it ever does, it goes in through `textContent` only.
- Settings stored as JSON in the app's config folder; missing or broken file means defaults, never a crash. Rust owns the file; the page reads and writes through Tauri commands.

### Dependencies

Rust: `tauri` with the tray, autostart and single-instance plugins; `windows` (Win32, Direct2D, DirectWrite, WIC, Core Audio, DWM, WinRT media); `serde`, `serde_json`. Frontend: vanilla TypeScript and Vite, as in Weather Forecast. No other GUI framework, no async runtime beyond what Tauri brings.

### Testing

- `cargo test`: key decision function, volume step and clamping, settings load/save including broken files, position clamping to a work area, theme value from settings.
- Vitest: settings page logic and both string tables complete.
- Manual test rounds with the owner, as in Weather Forecast. No scripted mouse or keyboard input while the owner is at the PC, unless they say they are away.
- CI on every push: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`, `npm test`.

### Performance budget and how it is measured

- `benchmark/` holds a small stress program that keeps every core busy at normal priority, and the app writes a latency log in a debug build: the key event's own timestamp (`KBDLLHOOKSTRUCT.time`), hook entry, volume set, and the flyout's first `Present`.
- Targets with every core busy (95th percentile of 200 presses): key to volume < 30 ms; key to first frame < 100 ms. Idle: 0% CPU after 60 s with settings closed. Private memory with settings closed: measured, aim under 20 MB, not a release blocker. Same test with ModernFlyouts running, as the "before" number.
- Results in `docs/performance.md`, without machine specs.

### Release and documentation

- `release.yml` on a `v*` tag, copied from Weather Forecast: tauri-action draft, NSIS installer with the Portuguese/English choice, portable zip, `SHA256SUMS.txt` with LF endings, `actions/attest`, then notes and publishing as in Weather Forecast.
- README (short "what it does", download, "Windows protected your PC", how to verify the files, how to remove), CHANGELOG, `docs/performance.md`. MIT license.
- Video and site page after v1 ships, with the Weather Forecast pipeline.

## First step: a throwaway spike

Before the plan's real tasks: a minimal Tauri app with no window, the hook, volume up/down and a plain native flyout (one bar, no acrylic), plus a settings window that opens and closes. It answers:

1. Do the latency targets hold with every core busy at `ABOVE_NORMAL`, or does it need `HIGH_PRIORITY_CLASS`?
2. Under the owner's real load (Claude Code tasks plus a game), is there any delay? Task Manager is watched for what is saturated (CPU, memory/paging, disk, GPU).
3. How to detect and recover a hook that Windows removed.
4. Does swallowing the volume keys fully stop Windows' own flyout on the owner's Windows 11 build?
5. With settings closed, are the WebView2 processes gone and how much private memory is left?

If the targets fail even at high priority, fall back to no keyboard hook at all: Windows handles the keys natively (fast before ModernFlyouts), SnapNotification shows its flyout from the volume callback and hides the native one. That fallback is fragile across Windows builds, so it is only taken if the hook fails. The spike is deleted afterwards; only its findings carry over.

### Spike findings (2026-12-26)

1. Latency holds at `ABOVE_NORMAL_PRIORITY_CLASS`; `HIGH_PRIORITY_CLASS` brought no gain. 136 real key presses, including every core busy and the owner's real load: key to volume 1.4 ms at the 95th percentile (2.6 ms worst), key to composed frame 10.9 ms (31.4 ms worst). The official 200-press run is still due on the finished app.
2. The owner felt no delay under the stress program or the real load.
3. Hook loss is detectable without polling. Raw keyboard input (`RIDEV_INPUTSINK`) never reports a key the hook swallowed, and reports every other key after the hook has seen it. A raw key newer than the hook's last event means the hook is gone. Reinstalling works: with injected F24, one key was lost and the next was caught, in every run. With the physical volume keys, about three presses over 0.7 s were lost in one run and whole bursts (up to 10 s) in an earlier one; the cause is unknown. The hook was never lost on its own.
4. Swallowing the volume keys stopped Windows' own flyout. It appeared only after the hook was dropped on purpose.
5. WebView2 loads only when settings open. Its processes were gone within 8 s of closing in 4 of 5 runs; in the first run they stayed, cause unknown. Private working set with settings closed: about 10 MB, or 3.5 MB when Direct2D draws in software. Idle CPU: 0 ms over 10 s.
6. The first drawing after start is the slowest (12 to 69 ms), so the app draws one hidden frame at startup.

The no-hook fallback is not needed.

## What is reused from Weather Forecast

Source: `F:\Desktop\Script\WeatherForecast`.

- Tauri setup: tray, autostart, single instance, window-position helpers where they fit.
- Settings page building blocks: custom dropdown, i18n tables and test, theme handling, Vitest config.
- Release workflow, checksum and attestation steps, release notes flow, portable zip, NSIS language choice and uninstall cleanup of autostart.
- CI shape, README/CHANGELOG structure, performance write-up and benchmark method.
- The animation rules from its `docs/performance.md` (no loops, nothing running while hidden).
- HyperFrames video pipeline and techvino page format, after v1.

## Left to the builder

- Exact flyout sizes, spacing and colors per theme (Windows 11 proportions, AA contrast); the ready-made theme set comes from mockups the owner approves.
- Settings window layout.
- Code layout inside the crate.
- Hook-loss detection method (from the spike).
