import { type Key, type Lang, t } from './i18n'

type Rgb = [number, number, number]

/** Same shape as `Settings` in settings.rs. */
export interface Settings {
  lang: Lang
  theme: string
  accent: Rgb | null
  layout: 'compact' | 'large'
  size: number
  opacity: number
  radius: number
  time_ms: number
  show_volume: boolean
  show_media: boolean
  show_locks: boolean
  show_next: boolean
  unlocked: boolean
  taskbar_media: boolean
  taskbar_sound: boolean
  positions: Record<string, unknown>
}

export interface Theme {
  id: string
  background: Rgb
  text: Rgb
  track: Rgb
  accent: Rgb | null
}

export interface State {
  settings: Settings
  autostart: boolean
  paused: boolean
  /** Of this app, for example "1.1.0". */
  version: string
  themes: Theme[]
  /** About the widget in the taskbar. Null: off, or not known yet. */
  taskbar: { widgets: boolean; fits: boolean; readable: boolean } | null
}

export interface Actions {
  /** The number of a newer version, or null. Fails without an answer. */
  checkUpdate(current: string): Promise<string | null>
  /** Opens the download page in the browser. */
  openDownload(): void
  /** `save` is false while a slider is still moving. */
  set(settings: Settings, save: boolean): void
  autostart(on: boolean): void
  paused(on: boolean): void
  /** `lang`: for the message when it cannot be saved. */
  resetPosition(lang: Lang): void
  /** Opens the Windows page where the Widgets button is turned off. */
  taskbarSettings(): void
}

type Flag = 'show_volume' | 'show_media' | 'show_locks' | 'show_next' | 'unlocked' | 'taskbar_media' | 'taskbar_sound'
type Amount = 'size' | 'opacity' | 'radius' | 'time_ms'

const css = ([r, g, b]: Rgb): string => `rgb(${r} ${g} ${b})`
const toHex = (c: Rgb): string => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('')
const fromHex = (hex: string): Rgb => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb
/** Windows draws the glass only with these corners. Same list as `backdrop` in theme.rs. */
const GLASS_CORNERS = [0, 4, 8]
const DEFAULT_ACCENT: Rgb = [0, 120, 212]

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K, props: Partial<HTMLElementTagNameMap[K]> = {}, ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const e = Object.assign(document.createElement(tag), props)
  e.append(...children)
  return e
}

/** Text that follows the language. */
function text(key: Key, tag: 'span' | 'legend' | 'h2' | 'p' = 'span'): HTMLElement {
  const e = el(tag)
  e.dataset.t = key
  return e
}

/** Draws the page once. The returned function brings in a state changed elsewhere (tray, dragging). */
export function build(root: HTMLElement, state: State, actions: Actions): (state: State) => void {
  let settings = state.settings
  let taskbar = state.taskbar
  const syncs: ((s: State) => void)[] = []

  function change(part: Partial<Settings>, save = true): void {
    settings = { ...settings, ...part }
    actions.set(settings, save)
    showGlass()
    showTaskbar()
  }

  const glass = text('glassOn', 'p')
  glass.id = 'glass'
  glass.className = 'note'
  function showGlass(): void {
    const key = !GLASS_CORNERS.includes(settings.radius) ? 'glassCorners' : settings.opacity === 100 ? 'glassOpacity' : 'glassOn'
    glass.dataset.t = key
    glass.textContent = t(settings.lang, key)
  }

  function radios(name: 'theme' | 'layout' | 'lang', value: string, ...content: (Node | string)[]): HTMLElement {
    const input = el('input', { type: 'radio', name, value })
    input.addEventListener('change', () => {
      change({ [name]: value })
      if (name === 'lang') translate()
    })
    syncs.push((s) => (input.checked = s.settings[name] === value))
    return el('label', {}, input, ...content)
  }

  function toggle(name: string, key: Key, read: (s: State) => boolean, write: (on: boolean) => void): HTMLElement {
    const input = el('input', { type: 'checkbox', name })
    input.addEventListener('change', () => write(input.checked))
    syncs.push((s) => (input.checked = read(s)))
    return el('label', { className: 'row' }, text(key), input)
  }
  const flag = (name: Flag, key: Key): HTMLElement =>
    toggle(name, key, (s) => s.settings[name], (on) => change({ [name]: on }))

  /** `unit`: how many stored units make one shown unit. */
  function slider(name: Amount, key: Key, min: number, max: number, step: number, suffix: string, unit = 1): HTMLElement {
    const input = el('input', { type: 'range', name })
    Object.assign(input, { min: String(min), max: String(max), step: String(step) })
    const shown = el('output')
    const show = (): void => {
      shown.textContent = Number(input.value).toLocaleString(settings.lang) + suffix
      input.setAttribute('aria-valuetext', shown.textContent)
    }
    const send = (save: boolean): void => {
      change({ [name]: Number(input.value) * unit }, save)
      show()
    }
    input.addEventListener('input', () => send(false))
    input.addEventListener('change', () => send(true))
    syncs.push((s) => {
      input.value = String(s.settings[name] / unit)
      show()
    })
    return el('label', { className: 'row' }, text(key), input, shown)
  }

  /** A theme is chosen by looking at a small flyout in its colors. */
  function card(id: string, sides: Theme[]): HTMLElement {
    const swatch = el('span', { className: 'swatch' })
    swatch.setAttribute('aria-hidden', 'true')
    for (const c of sides) {
      const half = el('span', {}, el('i'))
      half.style.background = css(c.background)
      half.style.setProperty('--track', css(c.track))
      half.style.setProperty('--accent', c.accent ? css(c.accent) : 'var(--windows-accent)')
      swatch.append(half)
    }
    const label = radios('theme', id, swatch, text(`theme_${id}` as Key))
    label.className = 'card'
    return label
  }

  function accent(): HTMLElement[] {
    const color = el('input', { type: 'color', name: 'accent_color' })
    const pick = (save: boolean): void => {
      change({ accent: fromHex(color.value) }, save)
      auto.checked = false
    }
    color.addEventListener('input', () => pick(false))
    color.addEventListener('change', () => pick(true))
    const row = toggle('accent', 'accentAuto', (s) => s.settings.accent === null, (on) =>
      change({ accent: on ? null : fromHex(color.value) }))
    const auto = row.querySelector('input')!
    syncs.push((s) => (color.value = toHex(s.settings.accent ?? DEFAULT_ACCENT)))
    return [row, el('label', { className: 'row' }, text('accentColor'), color)]
  }

  function group(name: Key, className: string, ...children: Node[]): HTMLElement {
    return el('fieldset', { className }, text(name, 'legend'), ...children)
  }

  const radius = slider('radius', 'radius', 0, 24, 1, ' px')
  const radiusInput = radius.querySelector('input')!
  radiusInput.setAttribute('list', 'glass-corners')
  radiusInput.setAttribute('aria-describedby', 'glass')
  const marks = el('datalist', { id: 'glass-corners' }, ...GLASS_CORNERS.map((v) => el('option', { value: String(v) })))

  const reset = el('button', { type: 'button', name: 'reset' }, text('reset'))
  reset.addEventListener('click', () => actions.resetPosition(settings.lang))

  const sound = flag('taskbar_sound', 'taskbarSound')
  const noRoom = text('noRoom', 'p')
  noRoom.id = 'no-room'
  noRoom.className = 'row'
  const noTaskbar = text('noTaskbar', 'p')
  noTaskbar.id = 'no-taskbar'
  noTaskbar.className = 'row'

  /** A small taskbar, with or without the weather button. */
  function picture(name: Key, weather: boolean): HTMLElement {
    const widget = el('span', { className: 'widget' }, el('i'), text('sampleTitle'),
      el('span', { className: 'bars' }, ...[5, 11, 14, 8, 10].map((h) => {
        const bar = el('b')
        bar.style.height = `${h}px`
        return bar
      })))
    const icons = el('span', { className: 'icons' }, ...[1, 2, 3, 4].map(() => el('i')))
    const left = weather ? [el('span', { className: 'weather' }, el('i'), text('sampleWeather'))] : []
    const bar = el('div', { className: 'bar' }, ...left, widget, icons)
    bar.setAttribute('aria-hidden', 'true')
    return el('div', { className: 'picture' }, text(name), bar)
  }
  function taskbarButton(name: string): HTMLElement {
    const button = el('button', { type: 'button', name }, text('widgetsOpen'))
    button.addEventListener('click', () => actions.taskbarSettings())
    return button
  }
  const openTaskbar = taskbarButton('taskbar_settings')
  const how = text('widgetsHow', 'p')
  how.id = 'widgets-how'
  openTaskbar.setAttribute('aria-describedby', how.id)
  const help = el('div', { id: 'widgets-help', className: 'row' },
    text('widgetsTitle', 'p'), picture('before', true), picture('after', false), how, openTaskbar)
  const off = el('div', { id: 'widgets-off', className: 'row' }, text('widgetsOff'), taskbarButton('widgets_back'))

  function showTaskbar(): void {
    sound.querySelector('input')!.disabled = !settings.taskbar_media
    noRoom.hidden = !settings.taskbar_media || !taskbar?.readable || taskbar.fits
    noTaskbar.hidden = !settings.taskbar_media || taskbar?.readable !== false
    help.hidden = !settings.taskbar_media || !taskbar?.widgets
    off.hidden = !settings.taskbar_media || !taskbar?.fits || taskbar.widgets
  }

  let news: 'version' | 'updateNone' | 'updateFound' | 'updateFailed' = 'version'
  let found = ''
  const said = el('span')
  said.setAttribute('role', 'status')
  const ask = el('button', { type: 'button', name: 'update' })
  ask.addEventListener('click', async () => {
    if (found) return actions.openDownload()
    ask.disabled = true
    showUpdate()
    try {
      found = (await actions.checkUpdate(state.version)) ?? ''
      news = found ? 'updateFound' : 'updateNone'
    } catch {
      news = 'updateFailed'
    }
    ask.disabled = false
    showUpdate()
  })
  function showUpdate(): void {
    said.textContent = t(settings.lang, news).replace('{v}', state.version).replace('{new}', found)
    ask.textContent = t(settings.lang, ask.disabled ? 'updateChecking' : found ? 'updateOpen' : 'updateCheck')
  }

  const byId = (id: string): Theme => state.themes.find((c) => c.id === id)!
  root.replaceChildren(
    group('theme', 'cards', card('system', [byId('light'), byId('dark')]), ...state.themes.map((c) => card(c.id, [c]))),
    el('section', {}, text('look', 'h2'),
      ...accent(),
      group('layout', 'row choice', radios('layout', 'compact', text('layoutCompact')), radios('layout', 'large', text('layoutLarge'))),
      slider('size', 'size', 75, 200, 5, '%'),
      slider('opacity', 'opacity', 30, 100, 5, '%'),
      marks, radius, glass),
    el('section', {}, text('behavior', 'h2'),
      slider('time_ms', 'time', 0.5, 10, 0.5, ' s', 1000),
      flag('show_volume', 'showVolume'),
      flag('show_media', 'showMedia'),
      flag('show_locks', 'showLocks'),
      flag('show_next', 'showNext'),
      flag('unlocked', 'unlocked'),
      reset),
    el('section', {}, text('taskbar', 'h2'),
      flag('taskbar_media', 'taskbarMedia'),
      sound, noRoom, noTaskbar, help, off),
    el('section', {}, text('app', 'h2'),
      group('language', 'row choice', radios('lang', 'pt', 'Português'), radios('lang', 'en', 'English')),
      toggle('autostart', 'autostart', (s) => s.autostart, actions.autostart),
      toggle('paused', 'paused', (s) => s.paused, actions.paused),
      el('div', { id: 'update', className: 'row' }, said, ask)),
  )

  function translate(): void {
    document.documentElement.lang = settings.lang === 'pt' ? 'pt-BR' : 'en'
    for (const e of root.querySelectorAll<HTMLElement>('[data-t]')) e.textContent = t(settings.lang, e.dataset.t as Key)
    showUpdate()
  }

  function update(next: State): void {
    settings = next.settings
    taskbar = next.taskbar
    for (const sync of syncs) sync(next)
    showGlass()
    showTaskbar()
    translate()
  }
  update(state)
  return update
}
