# SnapNotification v1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Windows volume, media and lock-key flyout that answers at once under full CPU load, with live customization and a release pipeline.

**Architecture:** One Tauri process. Three native threads (keys, actions, flyout) pass window and thread messages to each other; the flyout is a Win32 window drawn with Direct2D. WebView2 exists only while the settings window is open.

**Tech Stack:** Rust 2024, Tauri 2.13, `windows` 0.62, vanilla TypeScript, Vite, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-26-snapnotification-design.md` (read "Spike findings" too)

## Global Constraints

- No emoji anywhere: UI, icons, docs, commits. No machine specs in any document.
- Every string exists in pt-BR and English.
- The app makes zero network requests. No admin rights, driver or service.
- Key thread: no COM, WinRT, disk, locks or heap allocation in the hook callback.
- No looping animation; no timer runs while the flyout is hidden.
- Dependencies: `tauri` (feature `tray-icon`), `tauri-plugin-autostart`, `tauri-plugin-single-instance`, `windows`, `serde`, `serde_json`. Nothing else in Rust. Frontend: the Weather Forecast dev dependencies and `@tauri-apps/api`.
- Process priority `ABOVE_NORMAL_PRIORITY_CLASS`; key thread `THREAD_PRIORITY_TIME_CRITICAL`; action and flyout threads `THREAD_PRIORITY_HIGHEST`.
- Injected keyboard or mouse input only with the owner's explicit permission for that run. Real-key checks are done by the owner.
- No push, tag, release or system install without asking. Work on branch `v1`.
- Never copy code, name or look from ModernFlyouts.
- Rust gate for every task: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, all with `--manifest-path src-tauri/Cargo.toml`.

## Review Focus

1. The output device changes, disappears or does not exist: keys keep working on the new device; with none, volume keys pass to Windows and nothing crashes (Tasks 2, 3).
2. The media session ends between key-down and key-up: the key-up follows the decision made for its key-down (Task 2).
3. A volume key is held down: the flyout draws only the latest value and never falls behind (Task 4).
4. The saved position belongs to a monitor, resolution or scale that no longer exists: the flyout stays fully inside a work area (Task 4).
5. A track has a very long title, no title or no cover: text is cut with an ellipsis, a placeholder icon stands in, the layout does not move (Task 5).

## File Structure

```
src-tauri/src/
  main.rs, lib.rs   entry; Tauri setup, tray, commands
  settings.rs       Settings struct, load/save, sanitizing
  labels.rs         native strings (tray, flyout), pt/en
  keys.rs           pure key decision; hook thread and recovery
  action.rs         action thread: message loop, dispatch
  audio.rs          Core Audio: volume, mute, device changes
  media.rs          media session: state, cover, commands
  flyout/mod.rs     flyout thread, window, timing, mouse
  flyout/draw.rs    Direct2D drawing of each layout
  flyout/place.rs   pure position and size math
  theme.rs          Theme value from Settings; ready-made themes
settings.html, src/ settings page (i18n.ts, settings.ts, settings.css)
benchmark/          stress program, latency summary
```

---

### Task 1: Project skeleton, settings file, CI

**Files:**
- Create: `package.json`, `tsconfig.json`, `vite.config.ts` (single input `settings.html`), `vitest.config.ts`, `settings.html`, `src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json}`, `src-tauri/src/{main.rs,lib.rs,settings.rs}`, `.github/workflows/ci.yml`, `LICENSE`
- Copy the shape from Weather Forecast. Identifier `com.thevino.snapnotification`, product name `SnapNotification`, `app.windows: []`, CSP `default-src 'self'; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`.

**Interfaces:**
- Produces:
  - `struct Settings { lang: Lang, theme: String, accent: Option<[u8; 3]>, layout: Layout, size: u16, opacity: u8, radius: u8, time_ms: u32, show_volume: bool, show_media: bool, show_locks: bool, unlocked: bool, positions: BTreeMap<String, Place> }`, `Clone + Serialize + Deserialize + PartialEq`, `#[serde(default)]`
  - `enum Lang { Pt, En }`, `enum Layout { Compact, Large }`, `struct Place { anchor: Anchor, dx: i32, dy: i32 }`, `enum Anchor` with nine values, `TopLeft` to `BottomRight`
  - `fn parse(json: &str, system_lang: Lang) -> Settings`, `fn load(path: &Path) -> Settings`, `fn save(path: &Path, s: &Settings) -> io::Result<()>`
- Defaults: theme `"system"`, accent `None` (Windows accent), `Compact`, size 100, opacity 100, radius 8, time 2500, all three flyouts on, locked, no positions. Ranges: size 75-200, opacity 30-100, radius 0-24, time 500-10000.

- [ ] **Step 1: Write failing tests in `settings.rs`:** `parse("")` and `parse("{broken")` equal the defaults; `parse(r#"{"size":9999,"opacity":0}"#)` gives size 200 and opacity 30; an unknown field is ignored; one field of the wrong type loses only that field; `system_lang` is used only when `lang` is absent; save then load round-trips.
- [ ] **Step 2: Run `cargo test`.** Expected: fails to compile, `parse` missing.
- [ ] **Step 3: Implement.** Merge field by field from `serde_json::Value`, so one bad field does not reset the others. Save to a temporary file, then rename over the old one. System language comes from `GetUserDefaultUILanguage` (primary language 0x16 is Portuguese).
- [ ] **Step 4: Tauri start with no window.** Prevent exit when the last window closes (`RunEvent::ExitRequested` with `code: None`).
- [ ] **Step 5: CI:** Weather Forecast's `ci.yml` plus the `cargo fmt` and `cargo clippy` lines from Global Constraints.
- [ ] **Step 6: Run the Rust gate and `npm run build`.** Expected: all pass. Commit `feat: project skeleton and settings file`.

### Task 2: Keys and hook recovery

**Files:** Create `src-tauri/src/keys.rs`.

**Interfaces:**
- Produces:
  - `enum Action { VolumeUp, VolumeDown, Mute, PlayPause, Next, Prev, Stop, CapsLock, NumLock }`, `#[repr(u8)]`
  - `struct Flags { audio: bool, session: bool }`
  - `struct Decision { swallow: bool, action: Option<Action> }`
  - `fn decide(vk: u16, down: bool, down_was_swallowed: bool, flags: Flags) -> Decision`
  - `fn hook_lost(raw_time: u32, last_hook_time: u32) -> bool`
  - `fn start(action_tid: u32)`, `fn set_paused(bool)`, statics `HAS_AUDIO` and `HAS_SESSION: AtomicBool`
  - `const WM_ACTION: u32 = WM_APP + 1`: `wparam` = action in the low 8 bits, event-to-hook delay in ms in the high 32; `lparam` = QPC at hook entry

- [ ] **Step 1: Write failing tests:**
  - Volume and mute down are swallowed with an action when `audio` is true, and passed with none when false.
  - Media keys are swallowed only when `session` is true.
  - Any key-up has no volume or media action, and `swallow == down_was_swallowed` whatever the flags are now.
  - Caps Lock and Num Lock are never swallowed; the action is on key-up only.
  - `VK_A` gives no swallow and no action.
  - `hook_lost`: raw 1000 with hook 1000 is false; raw 1000 with hook 1050 is false; raw 1200 with hook 1000 is true; hook 4294967290 with raw 10 is false (tick wraparound).
- [ ] **Step 2: Run, see them fail. Step 3: Implement the pure functions** (`hook_lost`: signed wrapping difference over 100 ms). Run, see them pass.
- [ ] **Step 4: Implement the key thread.** Port the spike's `key_thread` without its logging: hook, message loop, raw keyboard sink (usage page 1, usage 6). Keep which of the seven keys were swallowed in one atomic bit mask. Pause is a thread message that uninstalls the hook and the raw sink; resume installs both.
- [ ] **Step 5: Recovery:** on `hook_lost`, reinstall. Any typed key triggers it, so a lost hook is normally repaired before a volume key is needed.
- [ ] **Step 6: Debug-only tray item "Drop hook"**, compiled out of release builds, for the owner's check in Task 3.
- [ ] **Step 7: Rust gate, commit** `feat: key decisions, hook thread and recovery`.

### Task 3: Volume

**Files:** Create `src-tauri/src/{action.rs,audio.rs}`. Modify `lib.rs`.

**Interfaces:**
- Consumes: `WM_ACTION`, `Action`, `HAS_AUDIO`.
- Produces:
  - `struct VolumeState { percent: u8, muted: bool }`
  - `fn step(current: f32, up: bool) -> f32`
  - `fn action::start() -> u32` (thread id, returned once its queue exists)
  - `enum Show { Volume(VolumeState), Media(MediaState), Lock { caps: bool, on: bool } }`, handed over through `flyout::show(Show, Option<Trace>)`; until Task 4 a stub
  - `struct Trace { event_delay_ms: u32, hook: i64, set: i64 }`

- [ ] **Step 1: Failing tests for `step`:** 0.50 up is 0.52; 0.99 up is 1.0; 0.01 down is 0.0; 0.333 up is 0.35; fifty ups from 0.0 give exactly 1.0.
- [ ] **Step 2: Implement `step`** (round to a whole percent, then clamp). Run, see them pass.
- [ ] **Step 3: Implement `audio.rs`:** volume and mute with our own event-context GUID. Volume up while muted also unmutes; volume down does not. The change callback ignores our GUID and posts to the action thread. `IMMNotificationClient` posts "device changed"; the action thread then reopens the endpoint and sets `HAS_AUDIO`.
- [ ] **Step 4: Errors:** a failed Core Audio call reopens the endpoint and retries once, then sets `HAS_AUDIO` to false. The thread never exits.
- [ ] **Step 5: Lock keys:** read the state with `GetKeyState` on the action thread after the key-up message, and send `Show::Lock`.
- [ ] **Step 6: Owner check:** keys change the volume with no Windows flyout; switching the output device keeps them working; "Drop hook" in the tray, then type a letter, then press volume: it is caught. Record how many volume presses are lost when no letter is typed first. If more than one, use superpowers:systematic-debugging before Task 4.
- [ ] **Step 7: Rust gate, commit** `feat: volume control on the default device`.

### Task 4: Flyout window, volume and lock layouts

**Files:** Create `src-tauri/src/{theme.rs,labels.rs,flyout/mod.rs,flyout/draw.rs,flyout/place.rs}`.

**Interfaces:**
- Consumes: `Settings`, `Show`, `Trace`.
- Produces:
  - `struct Theme { background: [u8; 4], text: [u8; 4], text_dim: [u8; 4], track: [u8; 4], accent: [u8; 4], backdrop: bool, opacity: u8, radius: u8, size: u16, layout: Layout }`
  - `fn Theme::from_settings(s: &Settings, windows_dark: bool, windows_accent: [u8; 3]) -> Theme`
  - `fn place(work: Rect, size: (i32, i32), p: &Place) -> (i32, i32)`, `fn to_place(work: Rect, size: (i32, i32), pos: (i32, i32)) -> Place`, `struct Rect { l: i32, t: i32, r: i32, b: i32 }`
  - `fn flyout::start(Settings)`, `fn flyout::show(Show, Option<Trace>)`, `fn flyout::apply(Settings)`, `fn flyout::set_preview(bool)`
  - `fn label(lang: Lang, key: &str) -> &'static str`

- [ ] **Step 1: Failing tests:** `place` with the default (`BottomCenter`, 0, -12) is centered and 12 px above the work area's bottom; an offset of 5000 is clamped fully inside; it works with a negative-x monitor; `to_place` then `place` round-trips; the anchor chosen is the nearest of the nine. `Theme::from_settings`: `"system"` follows `windows_dark`; an unknown theme id equals `"system"`; an accent setting beats the Windows accent; text on background is at least 4.5:1 in Light and Dark. Every label key has both languages.
- [ ] **Step 2: Run, see them fail. Step 3: Implement the pure parts.** Run, see them pass.
- [ ] **Step 4: Window** with the spec's styles, per-monitor DPI, on the foreground window's monitor. Draw through a premultiplied-alpha DirectComposition swap chain so the acrylic shows behind it. First confirm on screen that the backdrop works on this popup window and with the fade; if whole-window fading breaks it, fade only the content. If the backdrop call fails, use the solid theme color.
- [ ] **Step 5: Drawing:** volume (speaker icon in four levels or muted, bar, number) and lock layouts, icons from Segoe Fluent Icons, falling back to Segoe MDL2 Assets. Draw one hidden frame at startup. Rebuild device resources when the device is lost.
- [ ] **Step 6: Coalescing:** `show` stores the latest state per kind in one slot and posts a single wake message if none is pending. Unit-test the slot: 100 stores before one take yield only the last value and one wake.
- [ ] **Step 7: Timing:** fade in 100 ms, stay `time_ms`, fade out 200 ms; a new change during fade-out returns to full opacity. No timer remains after hiding.
- [ ] **Step 8: Owner check:** looks right on each monitor, never takes focus from a borderless game, absent from Alt+Tab, Caps and Num Lock right.
- [ ] **Step 9: Rust gate, commit** `feat: native flyout for volume and lock keys`.

### Task 5: Media

**Files:** Create `src-tauri/src/media.rs`. Modify `action.rs`, `flyout/mod.rs`, `flyout/draw.rs`.

**Interfaces:**
- Consumes: `Action`, `HAS_SESSION`, `flyout::show`.
- Produces: `struct MediaState { title: String, artist: String, playing: bool, can_prev: bool, can_next: bool, cover: Option<Arc<[u8]>> }`; `fn hit(layout: Layout, size: (i32, i32), at: (i32, i32)) -> Option<Action>`

- [ ] **Step 1: Failing tests for `hit`:** the center of each of the three buttons returns its action in both layouts and at 75, 100 and 200 size; the cover and the gaps between buttons return `None`.
- [ ] **Step 2: Implement `hit`** from the same layout rectangles `draw.rs` uses. Run, see them pass.
- [ ] **Step 3: Session tracking** on the action thread: manager, current session, and change events posted back to that thread. No blocking wait on a WinRT call in the message loop: completion handlers post the result, so a stuck player cannot delay a volume key.
- [ ] **Step 4: Media flyout** shows on a media key, and when the track changes by itself only if the flyout is already visible. A volume change with a session shows media plus the volume bar when `show_media` is on.
- [ ] **Step 5: Drawing:** compact and large layouts. Title and artist on one line each with an ellipsis; an empty title falls back to the label "Mídia" / "Media"; no cover or a decoding failure shows a music-note icon in the same square.
- [ ] **Step 6: Mouse:** `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE`; clicks use `hit`; the pointer over the flyout holds it open.
- [ ] **Step 7: Owner check** with a browser video and a music app: keys, buttons, very long title, closing the player, and media keys with no player open.
- [ ] **Step 8: Rust gate, commit** `feat: media flyout and controls`.

### Task 6: Ready-made themes (owner gate)

**Files:** Modify `theme.rs`. Mockups in the scratchpad, not in the repo.

- [ ] **Step 1: Render image mockups** of eight candidate themes, each with the volume, compact and large layouts, over a light and a dark wallpaper.
- [ ] **Step 2: Stop. The owner picks the set.** Do not implement before the answer.
- [ ] **Step 3: Add the picked themes** as `const THEMES: &[(&str, ThemeColors)]`. Test: ids are unique and every theme's text contrast is at least 4.5:1.
- [ ] **Step 4: Rust gate, commit** `feat: ready-made themes`.

### Task 7: Tray, language, autostart, pause

**Files:** Modify `lib.rs`, `labels.rs`.

**Interfaces:**
- Produces Tauri commands: `get_state() -> { settings, autostart, paused, themes }`, `set_settings(settings) -> Settings` (returns the sanitized value), `set_autostart(on) -> bool` (the real state), `set_paused(on)`; event `state-changed` with the same payload as `get_state`; `fn open_settings(&AppHandle)`

- [ ] **Step 1: Tray:** left click opens settings; right-click menu: Settings, Pause (check), Quit. Text follows the language at once.
- [ ] **Step 2: Single instance** registered first; a second launch calls `open_settings`. Create the window off the menu handler, as in Weather Forecast's `show_settings`.
- [ ] **Step 3: Commands.** `set_settings` sanitizes, saves and calls `flyout::apply`. A failed save keeps the change in memory and is returned as an error. Pause is not saved: the app always starts active.
- [ ] **Step 4: Test:** a `Settings` with out-of-range values passed through the sanitizing used by `set_settings` comes back in range.
- [ ] **Step 5: Check** that after closing settings no WebView2 child process remains after 15 s, five times in a row, the first with a fresh profile. The spike saw one failure; if it repeats, use superpowers:systematic-debugging.
- [ ] **Step 6: Rust gate, commit** `feat: tray, single instance, autostart and pause`.

### Task 8: Settings window

**Files:** Create `src/{i18n.ts,i18n.test.ts,settings.ts,settings.test.ts,settings.css,theme.ts}`. Modify `settings.html`.

**Interfaces:**
- Consumes: the Task 7 commands and event.
- Produces: `fn render(root: HTMLElement, state: State, send: (s: Settings) => void): void`

- [ ] **Step 1: Failing Vitest tests:** both string tables have the same keys and no empty value; every `Settings` field except `positions` has a control with a label; moving a slider sends the whole settings with only that field changed; switching language redraws every string; a value from `state-changed` updates the control without sending it back.
- [ ] **Step 2: Implement** with native inputs: radio groups for language and layout, theme cards, range sliders for size, time, opacity and radius, a color input plus "use Windows accent", checkboxes for the rest, and a "Reset position" button. Use the frontend-design skill. Slider changes are sent at most once per animation frame.
- [ ] **Step 3: Preview:** while the window is open, `flyout::set_preview(true)` keeps the flyout visible, with sample media when nothing plays; closing by any route turns it off.
- [ ] **Step 4: Owner check:** each option changes the flyout live; keyboard-only use works; both languages and both color schemes.
- [ ] **Step 5: `npm test`, `npm run build`, Rust gate, commit** `feat: settings window`.

### Task 9: Dragging

**Files:** Modify `flyout/mod.rs`, `settings.rs`.

- [ ] **Step 1: Failing test:** `fn monitor_place(s: &Settings, monitor: &str) -> Place` returns the default for a monitor with no saved position.
- [ ] **Step 2: Implement dragging** when `unlocked`: capture the mouse, move the window, and on release store `to_place` under the monitor's device path. A press on a media button never starts a drag; the click fires on release only if the pointer moved less than 4 px.
- [ ] **Step 3: Owner check:** a different position on each monitor survives a restart; after a resolution change the flyout is still fully visible.
- [ ] **Step 4: Rust gate, commit** `feat: drag the flyout, position per monitor`.

### Task 10: Latency proof

**Files:** Create `benchmark/stress.rs` (from the spike, as a Cargo example), `benchmark/summary.py`, `docs/performance.md`. Modify `flyout/mod.rs`.

- [ ] **Step 1: Trace log** behind the `latency-log` Cargo feature, so it can also measure a release build. One line per volume key: event delay, hook to volume set, hook to present. Written when the flyout hides. Never records which other keys were pressed.
- [ ] **Step 2: `summary.py`** prints the count, median, 95th percentile and maximum, and exits 1 if key to volume is 30 ms or more, or key to first frame is 100 ms or more, at the 95th percentile. Check it with one passing and one failing sample.
- [ ] **Step 3: Owner run:** 200 presses with every core busy, then the same feel test with ModernFlyouts running for the "before" number. Then 60 s idle: 0% CPU; record private memory.
- [ ] **Step 4: Write `docs/performance.md`** ("one Windows 11 machine"). Commit `docs: latency measurements`.

### Task 11: Release files and docs

**Files:** Create `.github/workflows/release.yml`, `src-tauri/windows/hooks.nsh`, `src-tauri/icons/*`, `README.md`, `CHANGELOG.md`.

- [ ] **Step 1: Icon:** show the owner two or three options, then generate the set with `npm run tauri icon`.
- [ ] **Step 2: Copy `release.yml` and `hooks.nsh`** from Weather Forecast; replace names and paths. NSIS languages `English` and `PortugueseBR` with the selector on.
- [ ] **Step 3: README and CHANGELOG** with the spec's sections, plus the known limits: exclusive fullscreen, and two flyouts for Bluetooth headset buttons.
- [ ] **Step 4: Local `npm run tauri build`.** Expected: installer and exe exist. The owner installs, checks both installer languages, then uninstalls: no autostart entry remains.
- [ ] **Step 5: Full gate, commit** `docs: release files`. Then superpowers:finishing-a-development-branch. Pushing and tagging `v1.0.0` need the owner's go-ahead.
