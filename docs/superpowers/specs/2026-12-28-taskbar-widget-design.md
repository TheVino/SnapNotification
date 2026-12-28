# SnapNotification 1.1: taskbar widget, visualizer, next track and volume mixer

Date: 2026-12-28
Status: approved by the owner on 2026-12-28
Builds on: `2026-12-26-snapnotification-design.md`. Everything there still holds unless this document changes it.

## Intent

The owner saw four features in FluentFlyout and wants them in SnapNotification: a media widget in the taskbar, an audio visualizer beside it, a flyout that shows the next track when one ends, and a volume flyout that expands into a mixer. Their taskbar hides itself, so the widget must slide in and out with it. Volume and media keys must stay as fast as they are in v1.

FluentFlyout is GPL-3.0 and this project is MIT: ideas only, no code, names, images or text from it.

## Goals

1. **Taskbar widget.** Cover, title and artist inside the taskbar of the main monitor. A click opens the media flyout. Nothing is shown when no player is open.
2. **Position** (owner's rule). If the Windows Widgets button (weather) is at the left, the widget sits right beside it. If not, it sits at the left end.
3. **Visualizer.** Twelve bars that follow the sound, at the right end of the widget. They move only while the taskbar is on screen and the current player is playing.
4. **Next track.** When a track ends and the next one starts by itself, the media flyout appears with the new track for the usual time on screen.
5. **Help to turn off Windows Widgets** (approved by the owner). While the Windows button is there, the settings show a before and after picture, a button that opens the Windows taskbar settings, and one line that says what to switch off.
6. **Volume mixer.** An arrow in the volume row expands the flyout into a list of the programs that are using sound, each with its own volume bar and mute. This lifts the v1 non-goal on volume per app.
7. Settings for goals 1, 3 and 4, in Portuguese and English, applied at once. All three are off until the user turns them on, so an update never changes anyone's taskbar. The mixer needs no setting: it opens only by a click.

## Non-goals

- Taskbars of other monitors, media buttons on the widget, scrolling text, lyrics, progress on the widget.
- Left-aligned taskbar icons and vertical taskbars. The widget needs the free space between the left end and a centered Start button; where that space is missing it stays hidden, and the settings say so.
- Turning Windows Widgets off by ourselves. Windows guards that setting with its UCPD driver, and the policy that also does it needs administrator rights. The app does not work around either.
- Choosing the playback device, in the mixer or elsewhere (the owner declined it on 2026-12-27).
- Announcing the next track before it starts. Windows only tells what is playing now.

## Anti-goals

- Any delay added to the keys.
- Explorer freezing or stuttering because of the widget.
- Work while nothing can be seen: with the taskbar hidden, no drawing, no sound capture and no timer.
- Recording. Sound samples stay in memory for the length of one drawing window, about 40 ms, and are never stored or sent.

## Approaches considered

- **A. A window inside the taskbar (chosen by the owner, 2026-12-27).** It moves and hides with the taskbar for free. Its thread shares an input queue with Explorer, so it gets a thread of its own and must never block.
- B. Our own window that follows the taskbar. Better isolated, but tends to lag or flicker with a taskbar that hides itself.
- C. A widget floating at the screen edge. Visible with the taskbar hidden, but covers other windows and is not in the taskbar.

## Prototype findings (2026-12-27 and 28)

Branch `spike-taskbar`, local and throwaway.

1. The owner saw the widget beside the weather button, sliding with the taskbar without flicker.
2. The first version covered the weather button. UI Automation gives the position of `WidgetsButton` and `StartButton`. The answer usually takes about 150 ms while the taskbar slides, so it is asked from a separate short-lived thread and the last known position is used meanwhile.
3. When Explorer restarted, the widget came back 4 s later. The position query failed once right after that, so it needs another try.
4. A hidden taskbar still leaves 2 px on screen. Its position tells whether it is up.
5. Visualizer: 30 frames per second, slowest frame 2.1 ms, about 9 ms to start listening to the sound.
6. Keys with the prototype running: only 5 presses recorded, 1.4 ms at worst to the volume and 5.8 ms to the first frame. Too few to conclude anything.
7. Private working set 26.6 MB, against 15.5 MB in v1.
8. The owner ran every step of the test list on the second prototype and reported that all of them worked: the click opens the flyout, the taskbar stays up with the pointer on the widget, the bars stop with the music, and no delay in the keys, in a game included.

## Design

### Threads

- **Widget thread**, below normal priority, started when the widget is turned on and ended when it is turned off. It owns the child window in `Shell_TrayWnd`, its drawing and the sound capture. A hidden top-level window on the same thread receives settings, media news and `TaskbarCreated`, which is how it returns after Explorer restarts.
- A `SetWinEventHook` limited to the taskbar's thread tells when the taskbar goes up or down. No polling.
- The media thread hands the current state to both the flyout and the widget, keeping only the newest.

### Widget

- 300 DIPs wide with the visualizer, about 220 without, as tall as the taskbar row. Cover 32, title and artist in 12-point text with an ellipsis. Colors follow the Windows taskbar mode (light or dark) and the app's accent color. A faint background under the pointer.
- The free space is asked for each time the taskbar goes up, and again after 1 s if the question failed. Too little space: hidden.
- A click shows the media flyout even while the keys are paused or "Show media and controls" is off, because it was asked for directly.
- It never takes the focus.

### Visualizer

- WASAPI loopback of the default playback device, opened when the bars start and closed when they stop. It captures everything the PC plays, not only the player.
- Bands from 60 Hz to 12 kHz. Bars rise at once and fall smoothly. An unchanged picture is not drawn again.
- A change of playback device reopens the capture. If it cannot be opened, the widget works without bars.

### Next track

- A pure function decides: same player, playing, title or artist changed, and the previous track was within 15 s of its end. The margin covers crossfade. Skipping by key or in the player normally happens earlier than that, so it shows nothing extra.
- Without a known length (live streams), nothing is shown.

### Volume mixer

```
[som]    ━━━━━━━●━━━   62   [seta]
-----------------------------------
[icone]  Navegador   ━━━━●━━━   40
[icone]  Jogo        ━━━━━━━●   80
[icone]  Sons do sistema  ━━●   55
```

- The arrow is in the volume row, with or without media above it. A key press never expands the flyout, and each new appearance starts collapsed.
- Clicking or dragging a bar sets that program's volume; clicking its icon mutes it. The behavior is the same as the main bar.
- One row per program, even when it opens several sound sessions; the row changes all of them. System sounds have a row. Closed programs leave the list.
- Up to six rows are visible; the mouse wheel, or a click or drag on the mark at the right, moves through the rest. The flyout grows away from the screen edge it is anchored to and never leaves the work area.
- While expanded, it stays while the pointer is on it, then follows the usual time on screen.
- Sessions, names and icons are read on a thread of their own, only after the arrow is clicked, through `IAudioSessionManager2`. Nothing of the mixer runs on the key path or while it is collapsed.

### Settings

A new section, "Barra de tarefas" / "Taskbar":

- "Mostrar mídia na barra de tarefas" / "Show media in the taskbar"
- "Mostrar visualizador de som" / "Show the sound visualizer", usable only with the first one on
- A line that says when there is no room for the widget
- The Windows Widgets help, only with the widget on and the Windows button present

In "Comportamento" / "Behavior": "Mostrar quando a próxima faixa começar" / "Show when the next track starts".

The help:

```
Clima do Windows na barra
Antes    [33° Ensolarado] [capa] Música ▂▅▇      [ícones]
Depois   [capa] Música ▂▅▇                       [ícones]
[Abrir configurações da barra]
Desligue "Widgets" na tela que abrir. Isso remove o painel de widgets inteiro, não só o clima.
```

The picture is drawn with HTML and CSS, so it follows language and light or dark mode by itself. The button opens `ms-settings:taskbar`, the only address the page can ask for.

### Tests

- Unit: next-track decision, placement (beside the button, at the left, no room), frequency bands, new settings read from a v1 file.
- Unit, mixer: sessions grouped by program, rows and click areas inside the flyout and apart.
- Vitest: new settings, help shown only when it applies, both languages complete.
- With the owner: the prototype's test list again, every new option, Explorer restart, no visible change with everything off.

### Before release

- The key test of v1 with the widget and visualizer on and every core busy: at least 100 presses, same targets (30 ms and 100 ms at the 95th percentile). If it fails, the visualizer does not ship.
- Memory with the options on and off, idle processor use with the taskbar hidden, in `docs/performance.md`, without machine specs. With everything off, memory stays at the v1 level.
- README and CHANGELOG, including the sound capture in plain words. Version 1.1.0.

## Order

Widget, visualizer, next track, mixer. The mixer does not depend on the others, so if it takes longer, 1.1 can ship without it and it becomes 1.2.

## Left to the builder

Exact spacing, bar shape, wording of the notes, and how the drawing code is shared with the flyout. The prototype is rewritten, not merged.
