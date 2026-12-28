# SnapNotification 1.1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A media widget and sound visualizer inside the taskbar, a flyout when the next track starts by itself, and a volume mixer in the flyout, with the keys as fast as in v1.

**Architecture:** The widget lives in a new `taskbar` module with a thread of its own, which exists only while the option is on. The mixer has its own thread too, alive only while the flyout is expanded. Both talk to the rest by messages, as the v1 threads do; the key path does not change.

**Tech Stack:** Rust 2024, Tauri 2.13, `windows` 0.62 (Direct2D, UI Automation, WASAPI), vanilla TypeScript, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-28-taskbar-widget-design.md` (read "Prototype findings" too). It builds on `2026-12-26-snapnotification-design.md`.

## Global Constraints

- No emoji anywhere: UI, icons, docs, commits. No machine specs in any document.
- Every string exists in pt-BR and English.
- Zero network requests. No admin rights, driver or service. Sound samples are never stored or sent.
- `keys.rs` does not change. Nothing new runs on the key thread; the action thread only gets non-blocking calls.
- The three new settings are off by default. With all of them off: no new thread, window or timer.
- With the taskbar hidden: no drawing, no sound capture, no timer.
- No new Rust or npm dependency. New `windows` features only: `Win32_UI_Accessibility`, `Win32_UI_Shell`, `Win32_Storage_FileSystem`.
- Widget thread: `THREAD_PRIORITY_BELOW_NORMAL`. It never calls UI Automation itself and never waits for Explorer.
- No code, name, image or text from FluentFlyout or ModernFlyouts. The prototype (branch `spike-taskbar`) is ours: read it, rewrite it, do not merge it.
- No scripted mouse or keyboard input. Real input is the owner's.
- Work on branch `v1.1`. No push, tag, release or install without asking.
- Rust gate for every task: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, all with `--manifest-path src-tauri/Cargo.toml`. Page gate: `npm test`, `npm run build`.

## Review Focus

1. Explorer restarts, or is slow to answer: the widget comes back by itself, and neither the flyout nor the keys wait for it (Task 3).
2. The Windows Widgets button appears, disappears or changes width, or open programs fill the space: the widget moves or hides the next time the taskbar goes up, and never covers a button (Task 3).
3. The player closes, or gives no title, no cover or a very long title: the widget hides, or shows a stand-in and an ellipsis (Task 3).
4. The playback device changes, vanishes or refuses to be opened, with the visualizer or the mixer on screen: the bars rest and the list empties, nothing crashes, and both follow the new device (Tasks 4, 6).
5. A program closes while its bar is being dragged, or more than six programs use sound: no wrong program changes, and every row can be reached (Tasks 6, 7).

## File Structure

```
src-tauri/src/
  canvas.rs          NEW  from flyout/draw.rs: Gpu, Fonts, Painter basics (text, round, bar, cover)
  taskbar/mod.rs     NEW  widget thread, window inside the taskbar, mouse, timing
  taskbar/draw.rs    NEW  the widget's picture
  taskbar/room.rs    NEW  where the widget goes: UI Automation query, pure placement
  taskbar/sound.rs   NEW  loopback capture, frequency bands
  mixer.rs           NEW  volume per program: thread, grouping
  settings.rs        three new fields
  media.rs           says when the next track started by itself
  flyout/*           new Show kinds, expanded volume row
  lib.rs             page state, open_taskbar_settings, starting and stopping the widget
src/                 Taskbar section, before and after picture
```

---

### Task 1: Settings

**Files:** Modify `src-tauri/src/settings.rs`, `src/page.ts`, `src/i18n.ts`, `src/page.test.ts`

**Interfaces:**
- Produces: `Settings { show_next: bool, taskbar_media: bool, taskbar_sound: bool, .. }`, all `false` by default; the same names in the page's `Settings` and `Flag`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_file_from_v1_keeps_its_values_and_gets_the_new_options_off() {
    let s = pt(r#"{"theme":"forest","size":130}"#);
    assert_eq!((s.theme.as_str(), s.size), ("forest", 130));
    assert_eq!((s.show_next, s.taskbar_media, s.taskbar_sound), (false, false, false));
}
```

```ts
it('the visualizer needs the widget', () => {
  expect(get('taskbar_sound').disabled).toBe(true)
  get('taskbar_media').click()
  expect(get('taskbar_sound').disabled).toBe(false)
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, taskbar_media: true }, true)
})
```

Add the three fields to `state()` in `page.test.ts`; the existing "every setting has a labelled control" then covers them.

- [ ] **Step 2: Run both suites.** Expected: the Rust test does not compile (no field); the page tests fail on missing controls.
- [ ] **Step 3: Implement.** New section "Taskbar" between Behavior and App, and `show_next` in Behavior after `show_locks`. Strings:

| Key | pt | en |
|---|---|---|
| `showNext` | Mostrar quando a próxima faixa começar | Show when the next track starts |
| `taskbar` | Barra de tarefas | Taskbar |
| `taskbarMedia` | Mostrar mídia na barra de tarefas | Show media in the taskbar |
| `taskbarSound` | Mostrar visualizador de som | Show the sound visualizer |

- [ ] **Step 4: Run the gates.** Expected: all pass.
- [ ] **Step 5: Commit** `feat: settings for the taskbar widget, visualizer and next track`

---

### Task 2: Shared drawing

**Files:** Create `src-tauri/src/canvas.rs`; Modify `src-tauri/src/flyout/draw.rs`, `src-tauri/src/flyout/mod.rs`, `src-tauri/src/lib.rs`

**Interfaces:**
- Produces: `canvas::{Gpu, Fonts, Painter, faint}`; `Gpu::new(hwnd: HWND, size: (u32, u32)) -> Result<Gpu>`;
  `Gpu::frame(&mut self, size: (u32, u32), scale: f32, cover: Option<&Arc<Cover>>, paint: impl FnOnce(&ID2D1DeviceContext, Option<&ID2D1Bitmap1>) -> Result<()>) -> Result<()>`;
  `Painter { dc, fonts, theme }` with `text`, `round`, `bar`, `cover` as `pub`.

A move, not a change: no behavior differs, so no new test.

- [ ] **Step 1:** Move `Gpu`, `Fonts`, `upload`, `faint` and the four basic `Painter` methods. `Gpu::draw` becomes `Gpu::frame`; the flyout passes its `View` painting as the closure.
- [ ] **Step 2: Run the Rust gate.** Expected: same number of tests as before, all pass.
- [ ] **Step 3: Look.** `cargo test --lib look -- --ignored` shows volume, lock and media flyouts for a few seconds. Ask the owner before running it (it puts the flyout on screen). Expected: as in v1.
- [ ] **Step 4: Commit** `refactor: drawing basics shared outside the flyout`

---

### Task 3: The widget

**Files:** Create `src-tauri/src/taskbar/{mod.rs,draw.rs,room.rs}`; Modify `Cargo.toml` (`Win32_UI_Accessibility`), `media.rs` (`publish`), `flyout/{mod.rs,slot.rs}`, `lib.rs`

**Interfaces:**
- Consumes: `canvas::*`, `Settings.taskbar_media`.
- Produces:
  - `taskbar::apply(settings: &Settings)`: starts, restyles or ends the widget; never blocks the caller. A newly started thread first joins the previous one, so fast toggling never leaves two.
  - `taskbar::media(state: Option<MediaState>)`: from any thread; kept even while the widget is off.
  - `taskbar::Status { widgets: bool, fits: bool }` and `taskbar::status() -> Option<Status>` (`None`: off, or Windows has not answered yet); `taskbar::on_status(f: Box<dyn Fn() + Send + Sync>)`, called when it changes.
  - `room::spot(widgets: Option<(i32, i32)>, start: i32, width: i32, gap: i32) -> Option<i32>`: left edge in taskbar pixels. `widgets` is left and right of the Windows button.
  - `Show::MediaAsked`: brings up the media flyout whatever the settings say.

- [ ] **Step 1: Write the failing tests** in `room.rs` and `flyout/mod.rs`

```rust
#[test]
fn beside_the_windows_button_or_at_the_left() {
    assert_eq!(spot(Some((6, 158)), 882, 300, 8), Some(166));
    assert_eq!(spot(None, 882, 300, 8), Some(8));
}
#[test]
fn never_over_a_button() {
    assert_eq!(spot(Some((6, 158)), 466, 300, 8), None);
    assert_eq!(spot(Some((6, 158)), 474, 300, 8), Some(166)); // the gap on both sides, exactly
    assert_eq!(spot(None, 0, 300, 8), None); // icons at the left
}
#[test]
fn a_windows_button_on_the_other_side_is_not_in_the_way() {
    assert_eq!(spot(Some((2000, 2150)), 882, 300, 8), Some(8));
}
```

For the flyout, move the rule in `wanted` to a pure `fn wanted(show: &Show, s: &Settings, paused: bool, has_media: bool) -> bool` and test it:

```rust
#[test]
fn a_click_on_the_widget_always_opens_the_media() {
    let off = Settings { show_media: false, ..Settings::default() };
    assert!(wanted(&Show::MediaAsked, &off, true, true));
    assert!(!wanted(&Show::MediaAsked, &off, false, false)); // nothing to show
    assert!(!wanted(&Show::Media, &off, false, true));
    assert!(!wanted(&Show::Volume(Default::default()), &Settings::default(), true, true));
}
```

- [ ] **Step 2: Run them.** Expected: do not compile (`spot`, `wanted` and `MediaAsked` do not exist).
- [ ] **Step 3: Implement `room.rs`.** The query uses UI Automation on the taskbar's `Windows.UI.Composition.DesktopWindowContentBridge` child: `AutomationId` `StartButton` (required) and `WidgetsButton` (optional). It runs on a short-lived thread and posts the answer; on error it asks once more after 1 s. The last answer stays in use meanwhile.
- [ ] **Step 4: Implement `mod.rs` and `draw.rs`.**
  - `WS_CHILD | WS_CLIPSIBLINGS` in `Shell_TrayWnd`, `WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE`, `MA_NOACTIVATE`, per-monitor DPI v2. A hidden top-level window on the same thread gets media, settings and `TaskbarCreated`.
  - `SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE)` limited to the taskbar's process and thread. Up means more than 8 px inside the monitor. Going up: draw, then ask for the room. Going down: stop everything.
  - 220 DIPs wide, 48 tall; cover 32 at (8, 8); title and artist at x 48, 12-point, ellipsis; stand-ins `label("media")` and the music icon. Text colors by `windows_dark()`, accent from the settings. Faint background under the pointer. Hidden with no media or no spot.
  - Click: `flyout::show(Show::MediaAsked)`. The flyout turns it into `current = Show::Media`, and the `Show::Media` view no longer filters by `show_media` (`wanted` already decided). With `show_media` off, a visible volume flyout is replaced instead of kept.
- [ ] **Step 5: Wire.** `media.rs::publish` calls `taskbar::media`. `lib.rs` calls `taskbar::apply` at startup and in `set_settings`. The device context, fonts and window are dropped on their own thread.
- [ ] **Step 6: Run the Rust gate.** Expected: all pass.
- [ ] **Step 7: Check with the owner** (dev build, installed app closed): slides with the taskbar; beside the weather button; at the left with Widgets off; click opens the flyout, also with keys paused and "Show media" off; player closed; a long title; option off and on quickly ten times leaves one widget or none; Explorer restart.
- [ ] **Step 8: Commit** `feat: media widget in the taskbar`

---

### Task 4: The visualizer

**Files:** Create `src-tauri/src/taskbar/sound.rs`; Modify `taskbar/{mod.rs,draw.rs}`, `action.rs` (`WM_DEVICE_CHANGED`)

**Interfaces:**
- Produces: `sound::BANDS: usize = 12`; `sound::bands(samples: &[f32], rate: f32) -> [f32; BANDS]` (0 to 1, low notes first); `sound::fall(old: [f32; BANDS], new: [f32; BANDS]) -> [f32; BANDS]`; `Sound::open() -> Result<Sound>`; `Sound::read(&mut self) -> Result<Option<[f32; BANDS]>>` (`None` is silence); `taskbar::device_changed()`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_tone_lights_its_own_band() {
    for (hz, band) in [(75.0, 0), (1000.0, 6), (10_000.0, 11)] {
        let tone: Vec<f32> = (0..2048)
            .map(|i| 0.3 * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin())
            .collect();
        let b = bands(&tone, 48_000.0);
        let loudest = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
        assert_eq!(loudest, band, "{hz} Hz: {b:?}");
    }
}
#[test]
fn silence_is_flat_and_bars_come_to_rest() {
    assert_eq!(bands(&[0.0; 2048], 48_000.0), [0.0; BANDS]);
    let mut levels = fall([0.0; BANDS], [1.0; BANDS]);
    assert_eq!(levels, [1.0; BANDS]); // up at once
    for _ in 0..30 {
        levels = fall(levels, [0.0; BANDS]);
    }
    assert_eq!(levels, [0.0; BANDS]); // so drawing stops
}
```

- [ ] **Step 2: Run them.** Expected: do not compile.
- [ ] **Step 3: Implement.** Loopback on the default `eRender`/`eMultimedia` device, shared mode, 200 ms buffer, 32-bit float only (anything else: no bars). 2048 samples, Hann window, radix-2 FFT written here; 12 bands spaced evenly in pitch from 60 Hz to 12 kHz, edges rounded to the nearest bin; -60 to -10 dB becomes 0 to 1, plus 1.5 dB per band; `fall` keeps the larger of new and 0.8 times old, and below 0.02 is 0. Start from the prototype's functions.
- [ ] **Step 4: Wire.** A 30 ms timer runs only while the taskbar is up, the player is playing and `taskbar_sound` is on. The capture opens and closes with it. Equal levels draw nothing. The widget is 300 DIPs wide with it (bars from x 222, 3 wide, 6 apart, 3 to 28 tall). `device_changed` or a read error drops the capture; it is opened again at most once per second.
- [ ] **Step 5: Run the Rust gate.** Expected: all pass.
- [ ] **Step 6: Check with the owner:** bars follow the music; rest on pause; changing the playback device while playing.
- [ ] **Step 7: Commit** `feat: sound visualizer in the taskbar widget`

---

### Task 5: Next track

**Files:** Modify `src-tauri/src/media.rs`, `flyout/{mod.rs,slot.rs}`

**Interfaces:**
- Consumes: the pure `wanted` from Task 3, `Settings.show_next`.
- Produces: `Show::NextTrack`; in `media.rs`, `struct Turn` with `fn before_update(&mut self, old: &MediaState, now: Instant)`, `fn new_text(&mut self, had_title: bool, now: Instant)`, `fn due(&mut self, playing: bool, now: Instant) -> bool`.

Players often report the new length before the new title, so the end of the old track is remembered when its timeline is replaced, for 15 s. A new title within that time is due as soon as the player is playing, within another 15 s, once.

- [ ] **Step 1: Write the failing tests.** `at(position, now)` builds a playing `MediaState` of 200 s.

```rust
#[test]
fn a_track_that_ended_announces_the_next_one_once() {
    let (mut t, now) = (Turn::default(), Instant::now());
    t.before_update(&at(190, now), now); // within 15 s of the end
    t.new_text(true, now + SECOND);
    assert!(!t.due(false, now + SECOND)); // still loading
    assert!(t.due(true, now + 2 * SECOND));
    assert!(!t.due(true, now + 3 * SECOND));
}
#[test]
fn skipping_in_the_middle_announces_nothing() {
    let (mut t, now) = (Turn::default(), Instant::now());
    t.before_update(&at(60, now), now);
    t.new_text(true, now + SECOND);
    assert!(!t.due(true, now + SECOND));
}
#[test]
fn an_old_ending_a_first_track_or_no_length_announce_nothing() {
    let now = Instant::now();
    let mut t = Turn::default();
    t.before_update(&at(190, now), now);
    t.new_text(true, now + 20 * SECOND);
    assert!(!t.due(true, now + 20 * SECOND));
    let mut t = Turn::default();
    t.before_update(&at(190, now), now);
    t.new_text(false, now);
    assert!(!t.due(true, now));
    let mut t = Turn::default();
    t.before_update(&MediaState { playing: true, ..Default::default() }, now);
    t.new_text(true, now);
    assert!(!t.due(true, now));
}
```

And in `flyout/mod.rs`: `wanted(&Show::NextTrack, ..)` is true only with `show_next` on, keys not paused and media present; `show_media` does not matter.

- [ ] **Step 2: Run them.** Expected: do not compile.
- [ ] **Step 3: Implement.** Call `before_update` before `state.timeline` is replaced, and once more before a changed title is stored. `follow_session` resets `Turn` (another player). After `publish`, `due` sends `Show::NextTrack`, which the flyout treats like `Show::Media`.
- [ ] **Step 4: Run the Rust gate.** Expected: all pass.
- [ ] **Step 5: Check with the owner,** in a music player and in a browser video: a track that ends by itself shows the flyout with the new title; skipping in the middle shows nothing extra; option off shows nothing.
- [ ] **Step 6: Commit** `feat: flyout when the next track starts by itself`

---

### Task 6: Volume per program

**Files:** Create `src-tauri/src/mixer.rs`; Modify `Cargo.toml` (`Win32_UI_Shell`, `Win32_Storage_FileSystem`), `flyout/slot.rs`, `media.rs` (share the WIC conversion), `labels.rs`

**Interfaces:**
- Produces:
  - `struct AppVolume { id: String, name: String, percent: u8, muted: bool, icon: Option<Arc<Cover>> }`; `id` is the program's path, or `"system"`.
  - `mixer::open()`, `mixer::close()`, `mixer::set(id: &str, percent: u8)`, `mixer::toggle_mute(id: &str)`: from any thread, never blocking. The thread exists between `open` and `close`.
  - `Show::MixerInfo(Vec<AppVolume>)`: never brings up the flyout.
  - `mixer::group(sessions: Vec<Session>, system_name: &str) -> Vec<AppVolume>`, pure, with `Session { id: String, name: String, percent: u8, muted: bool }`. `icon` is filled in afterwards.
  - Label `system_sounds`: "Sons do sistema" / "System sounds".

- [ ] **Step 1: Write the failing tests.** `s(id, percent, muted)` builds a `Session` whose name is its id.

```rust
#[test]
fn one_row_per_program_and_system_sounds_last() {
    let rows = group(vec![s("system", 50, false), s("b", 40, true), s("a", 10, false), s("b", 80, false)], "Sistema");
    let short: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.percent, r.muted)).collect();
    // The loudest session speaks for the program; muted only when all of them are.
    assert_eq!(short, [("a", 10, false), ("b", 80, false), ("Sistema", 50, false)]);
}
#[test]
fn no_sessions_no_rows() {
    assert!(group(vec![], "Sistema").is_empty());
}
```

- [ ] **Step 2: Run them.** Expected: do not compile.
- [ ] **Step 3: Implement.** `IAudioSessionManager2` of the current default device, enumerated on `open`, then once per second and after each command, until `close`; sent only when something changed. Expired sessions are left out. `set` and `toggle_mute` apply to every session of that `id` through `ISimpleAudioVolume`; `set` above zero also unmutes, as in `audio.rs`. An `id` that is gone does nothing. No device: an empty list. Path by `QueryFullProcessImageNameW`, name by the file's `FileDescription` or else its file name, icon by `SHGetFileInfoW` and WIC; names and icons are read once per path.
- [ ] **Step 4: Run the Rust gate,** plus one ignored test, `real_sessions`, that prints how many rows the PC has now without their names. Expected: all pass; at least one row while something plays.
- [ ] **Step 5: Commit** `feat: read and set the volume of each program`

---

### Task 7: The mixer in the flyout

**Files:** Modify `src-tauri/src/flyout/{mod.rs,draw.rs,layout.rs}`

**Interfaces:**
- Consumes: everything Task 6 produces.
- Produces: `Target::{Expand, AppVolume(usize), AppMute(usize)}` (index in the whole list, not the visible rows); `layout::MIXER_ROWS: usize = 6`; `layout::mixer(top: f32, width: f32, count: usize, first: usize) -> Vec<(Target, Area)>`; `layout::scroll(first: usize, count: usize, lines: i32) -> usize`; `View::{Volume, Media}` gain `mixer: Option<Mixer>` with `struct Mixer<'a> { apps: &'a [AppVolume], first: usize }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn six_rows_at_a_time_and_every_program_can_be_reached() {
    let shown = |first| mixer(48.0, 280.0, 9, first).iter()
        .filter_map(|(t, _)| if let Target::AppVolume(n) = t { Some(*n) } else { None }).collect::<Vec<_>>();
    assert_eq!(shown(0), [0, 1, 2, 3, 4, 5]);
    assert_eq!(shown(3), [3, 4, 5, 6, 7, 8]);
    assert_eq!(scroll(0, 9, -3), 0);
    assert_eq!(scroll(2, 9, 5), 3); // the last page is full
    assert_eq!(scroll(3, 4, 0), 0); // programs closed meanwhile
}
```

Extend `click_areas_stay_inside_the_flyout_and_apart` with views expanded with 0, 1 and 9 programs, and `only_what_works_can_be_clicked` with `Target::Expand` wherever there is a volume row.

- [ ] **Step 2: Run them.** Expected: do not compile.
- [ ] **Step 3: Implement layout and drawing.** The volume bar gives up 28 DIPs at the right for the arrow (`\u{E70D}` collapsed, `\u{E70E}` expanded). Rows of 40 DIPs below the volume row, after a 1 DIP line: icon 20, name in 12-point with ellipsis (90 wide), bar, percent. A muted program is dimmed. With an empty list, one line: "Nenhum programa com som" / "No program is using sound" (`labels.rs`, key `no_apps`).
- [ ] **Step 4: Implement behavior** in `flyout/mod.rs`.
  - A click on the arrow expands or collapses: `mixer::open()` or `close()`. Hiding, or a lock-key flyout, collapses too. Volume keys leave it as it is.
  - After the size changes, the target under the pointer is found again from the real pointer position.
  - Dragging a program's bar remembers its `id`, not its row, and new lists wait until the button is let go. Clicking its icon calls `toggle_mute`.
  - `WM_MOUSEWHEEL` over the expanded flyout moves one row per notch.
- [ ] **Step 5: Run the Rust gate.** Expected: all pass.
- [ ] **Step 6: Check with the owner:** expand with and without media, compact and large; drag and mute a program and compare with the Windows mixer; close a program with the list open; close one while dragging it; more than six programs; at the top and bottom of the screen, and at size 200%; volume keys while expanded; it hides after the pointer leaves.
- [ ] **Step 7: Commit** `feat: volume mixer in the flyout`

---

### Task 8: Help to turn off Windows Widgets

**Files:** Modify `src-tauri/src/lib.rs`, `src/{page.ts,settings.ts,settings.css,i18n.ts,page.test.ts}`

**Interfaces:**
- Consumes: `taskbar::status()`, `taskbar::on_status`.
- Produces: `PageState.taskbar: Option<Status>` (page: `taskbar: { widgets: boolean; fits: boolean } | null`); command `open_taskbar_settings()`, without arguments; page action `taskbarSettings(): void`.

- [ ] **Step 1: Write the failing tests.** `with_(taskbar, on)` is `state()` with that `taskbar` and `taskbar_media: on`.

```ts
it('the Windows Widgets help appears only when it applies', () => {
  const help = (): HTMLElement => root.querySelector('#widgets-help')!
  update(with_({ widgets: true, fits: true }, true))
  expect(help().hidden).toBe(false)
  get<HTMLButtonElement>('taskbar_settings').click()
  expect(actions.taskbarSettings).toHaveBeenCalledOnce()
  for (const s of [with_({ widgets: false, fits: true }, true), with_({ widgets: true, fits: true }, false), with_(null, true)]) {
    update(s)
    expect(help().hidden).toBe(true)
  }
})
it('says when there is no room', () => {
  const note = (): HTMLElement => root.querySelector('#no-room')!
  update(with_({ widgets: true, fits: false }, true))
  expect(note().hidden).toBe(false)
  update(with_({ widgets: true, fits: true }, true))
  expect(note().hidden).toBe(true)
})
```

- [ ] **Step 2: Run them.** Expected: fail, no `#widgets-help`.
- [ ] **Step 3: Implement.** `on_status` calls `tell_page`. The command runs `ShellExecuteW` on the constant `ms-settings:taskbar`. The picture is two small taskbars in HTML and CSS, `aria-hidden`, following light and dark mode. Strings:

| Key | pt | en |
|---|---|---|
| `widgetsTitle` | Clima do Windows na barra | Windows weather in the taskbar |
| `before` / `after` | Antes / Depois | Before / After |
| `sampleWeather` | Ensolarado | Sunny |
| `widgetsOpen` | Abrir configurações da barra | Open the taskbar settings |
| `widgetsHow` | Desligue "Widgets" na tela que abrir. Isso remove o painel de widgets inteiro, não só o clima. | Turn off "Widgets" on the screen that opens. This removes the whole widgets panel, not only the weather. |
| `noRoom` | Sem espaço na barra: o widget precisa de ícones centralizados e de um trecho livre à esquerda. | No room in the taskbar: the widget needs centered icons and free space at the left. |

- [ ] **Step 4: Run both gates.** Expected: all pass.
- [ ] **Step 5: Check with the owner:** in both languages, light and dark; the button opens the right Windows page; turning Widgets off moves our widget to the left the next time the taskbar goes up, and the help disappears.
- [ ] **Step 6: Commit** `feat: help to turn off Windows Widgets`

---

### Task 9: Measurements, documents, version

**Files:** Modify `docs/performance.md`, `README.md`, `CHANGELOG.md`, `package.json`, `package-lock.json`, `src-tauri/{Cargo.toml,Cargo.lock,tauri.conf.json}`

- [ ] **Step 1: Keys, with the owner.** Release build with `latency-log`, widget and visualizer on, taskbar up and music playing for part of it, `benchmark/stress.rs` running: at least 100 real presses, then `benchmark/summary.py`. Pass: 95th percentile under 30 ms to the volume and under 100 ms to the first frame. If it fails, find the cause; if the visualizer is the cause and cannot be fixed, it does not ship.
- [ ] **Step 2: Memory and processor,** private working set and 60 s of processor time, settings closed: all options off; widget and visualizer on with the taskbar hidden. Pass: options off within 1 MB of 1.0.1 measured the same day; taskbar hidden under 0.5% of one core.
- [ ] **Step 3: Write** both into `docs/performance.md`, without machine specs. README: the new features, the three options that start off, the sound capture in plain words (what the PC is playing is listened to only while the bars move, and is never stored or sent), and the limits (main monitor, centered icons). CHANGELOG `## 1.1.0`. Version 1.1.0 in all five files.
- [ ] **Step 4: Run every gate,** then `npx tauri build`. Expected: all pass and an installer named `SnapNotification_1.1.0_x64-setup.exe`.
- [ ] **Step 5: Commit** `docs: 1.1.0`
- [ ] **Step 6: Final review** of the whole branch, fixes, and the owner's full test on the installed build. Then ask before merging, pushing and tagging.
