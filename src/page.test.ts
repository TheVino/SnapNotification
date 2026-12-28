import { beforeEach, expect, it, vi } from 'vitest'
import { TABLES } from './i18n'
import { type Actions, type State, build } from './page'

const state = (): State => ({
  settings: {
    lang: 'pt', theme: 'system', accent: null, layout: 'compact', size: 100, opacity: 70, radius: 8,
    time_ms: 2500, show_volume: true, show_media: true, show_locks: true, show_next: false,
    unlocked: false, taskbar_media: false, taskbar_sound: false, positions: {},
  },
  autostart: false,
  paused: false,
  version: '1.1.0',
  taskbar: null,
  themes: ['light', 'dark', 'forest'].map((id) => ({
    id, background: [1, 2, 3], text: [4, 5, 6], track: [7, 8, 9], accent: null,
  })),
})

let root: HTMLElement
let actions: { [K in keyof Actions]: ReturnType<typeof vi.fn> }
let update: (s: State) => void
const get = <T extends HTMLElement = HTMLInputElement>(name: string): T => root.querySelector<T>(`[name="${name}"]`)!

beforeEach(() => {
  root = document.createElement('main')
  document.body.replaceChildren(root)
  actions = { set: vi.fn(), autostart: vi.fn(), paused: vi.fn(), resetPosition: vi.fn(), taskbarSettings: vi.fn(), checkUpdate: vi.fn(), openDownload: vi.fn() }
  update = build(root, state(), actions as unknown as Actions)
})

function slide(input: HTMLInputElement, value: string, event: string): void {
  input.value = value
  input.dispatchEvent(new Event(event, { bubbles: true }))
}

it('every setting has a labelled control', () => {
  for (const name of Object.keys(state().settings).filter((k) => k !== 'positions')) {
    const all = root.querySelectorAll<HTMLInputElement>(`[name="${name}"]`)
    expect(all.length, name).toBeGreaterThan(0)
    for (const c of all) expect(c.labels?.[0]?.textContent?.trim(), name).toBeTruthy()
  }
})

it('a slider sends everything with only its field changed, and saves on release', () => {
  slide(get('size'), '130', 'input')
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, size: 130 }, false)
  slide(get('size'), '140', 'change')
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, size: 140 }, true)
})

it('changes add up', () => {
  get('show_locks').click()
  root.querySelector<HTMLInputElement>('[name="layout"][value="large"]')!.click()
  root.querySelector<HTMLInputElement>('[name="theme"][value="forest"]')!.click()
  expect(actions.set).toHaveBeenLastCalledWith(
    { ...state().settings, show_locks: false, layout: 'large', theme: 'forest' }, true)
})

it('the visualizer needs the widget', () => {
  expect(get('taskbar_sound').disabled).toBe(true)
  get('taskbar_media').click()
  expect(get('taskbar_sound').disabled).toBe(false)
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, taskbar_media: true }, true)
})

const inTaskbar = (taskbar: State['taskbar'], on: boolean): State => {
  const s = state()
  return { ...s, taskbar, settings: { ...s.settings, taskbar_media: on } }
}

it('the Windows Widgets help appears only when it applies', () => {
  const help = (): HTMLElement => root.querySelector('#widgets-help')!
  update(inTaskbar({ widgets: true, fits: true, readable: true }, true))
  expect(help().hidden).toBe(false)
  get<HTMLButtonElement>('taskbar_settings').click()
  expect(actions.taskbarSettings).toHaveBeenCalledOnce()
  for (const s of [inTaskbar({ widgets: false, fits: true, readable: true }, true), inTaskbar({ widgets: true, fits: true, readable: true }, false), inTaskbar(null, true)]) {
    update(s)
    expect(help().hidden).toBe(true)
  }
})

it('says that Windows Widgets are off, and how to bring them back', () => {
  const off = (): HTMLElement => root.querySelector('#widgets-off')!
  update(inTaskbar({ widgets: false, fits: true, readable: true }, true))
  expect(off().hidden).toBe(false)
  off().querySelector('button')!.click()
  expect(actions.taskbarSettings).toHaveBeenCalledOnce()
  // Without room the icons may be at the left, and then nobody knows.
  for (const s of [inTaskbar({ widgets: true, fits: true, readable: true }, true), inTaskbar({ widgets: false, fits: false, readable: true }, true), inTaskbar({ widgets: false, fits: true, readable: true }, false), inTaskbar(null, true)]) {
    update(s)
    expect(off().hidden).toBe(true)
  }
})

it('says when there is no room in the taskbar', () => {
  const note = (): HTMLElement => root.querySelector('#no-room')!
  update(inTaskbar({ widgets: true, fits: false, readable: true }, true))
  expect(note().hidden).toBe(false)
  update(inTaskbar({ widgets: true, fits: true, readable: true }, true))
  expect(note().hidden).toBe(true)
})

it('says when the taskbar cannot be read, and not that it is full', () => {
  update(inTaskbar({ widgets: false, fits: false, readable: false }, true))
  expect(root.querySelector<HTMLElement>('#no-taskbar')!.hidden).toBe(false)
  expect(root.querySelector<HTMLElement>('#no-room')!.hidden).toBe(true)
  for (const s of [inTaskbar({ widgets: false, fits: false, readable: true }, true), inTaskbar({ widgets: false, fits: false, readable: false }, false), inTaskbar(null, true)]) {
    update(s)
    expect(root.querySelector<HTMLElement>('#no-taskbar')!.hidden).toBe(true)
  }
})

const updateRow = (): string => root.querySelector('#update')!.textContent!

it('looks for an update only when asked, then offers the download', async () => {
  expect(actions.checkUpdate).not.toHaveBeenCalled()
  expect(updateRow()).toContain('Versão 1.1.0')
  actions.checkUpdate.mockResolvedValue('1.2.0')
  get<HTMLButtonElement>('update').click()
  expect(get<HTMLButtonElement>('update').disabled).toBe(true)
  await vi.waitFor(() => expect(updateRow()).toContain('1.2.0'))
  expect(actions.checkUpdate).toHaveBeenCalledExactlyOnceWith('1.1.0')
  get<HTMLButtonElement>('update').click()
  expect(actions.openDownload).toHaveBeenCalledOnce()
  expect(actions.checkUpdate).toHaveBeenCalledOnce()
})

it('says when there is no update or no answer, and can ask again', async () => {
  actions.checkUpdate.mockResolvedValueOnce(null)
  get<HTMLButtonElement>('update').click()
  await vi.waitFor(() => expect(updateRow()).toContain('mais recente'))
  actions.checkUpdate.mockRejectedValueOnce(new Error('offline'))
  get<HTMLButtonElement>('update').click()
  await vi.waitFor(() => expect(updateRow()).toContain('Não foi possível'))
  update({ ...state(), settings: { ...state().settings, lang: 'en' } })
  expect(updateRow()).toContain('Could not')
  expect(actions.openDownload).not.toHaveBeenCalled()
})

it('time is shown in seconds and sent in milliseconds', () => {
  slide(get('time_ms'), '4', 'change')
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, time_ms: 4000 }, true)
})

it('picking a color turns off the automatic one, and back', () => {
  slide(get('accent_color'), '#0a141e', 'input')
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, accent: [10, 20, 30] }, false)
  expect(get('accent').checked).toBe(false)
  get('accent').click()
  expect(actions.set).toHaveBeenLastCalledWith({ ...state().settings, accent: null }, true)
})

it('switching language redraws every string', () => {
  root.querySelector<HTMLInputElement>('[name="lang"][value="en"]')!.click()
  const text = root.textContent!
  const onlyPt = Object.entries(TABLES.pt).filter(([k, v]) => TABLES.en[k as keyof typeof TABLES.en] !== v)
  for (const el of root.querySelectorAll<HTMLElement>('[data-t]'))
    expect(el.textContent).toBe(TABLES.en[el.dataset.t as keyof typeof TABLES.en])
  expect(text).toContain(TABLES.en.showLocks)
  expect(onlyPt.filter(([, v]) => v.length > 8 && text.includes(v))).toEqual([])
  expect(document.documentElement.lang).toBe('en')
})

it('a change from outside updates the controls without echoing', () => {
  const s = state()
  s.settings = { ...s.settings, size: 150, lang: 'en', theme: 'dark', accent: [255, 0, 0] }
  s.paused = true
  update(s)
  expect(get('size').value).toBe('150')
  expect(get('paused').checked).toBe(true)
  expect(get('accent_color').value).toBe('#ff0000')
  expect(root.querySelector<HTMLInputElement>('[name="theme"]:checked')!.value).toBe('dark')
  for (const f of Object.values(actions)) expect(f).not.toHaveBeenCalled()
  get('show_media').click()
  expect(actions.set).toHaveBeenLastCalledWith({ ...s.settings, show_media: false }, true)
})

it('app switches and position reset have their own actions', () => {
  get('autostart').click()
  get('paused').click()
  get<HTMLButtonElement>('reset').click()
  expect(actions.autostart).toHaveBeenCalledWith(true)
  expect(actions.paused).toHaveBeenCalledWith(true)
  expect(actions.resetPosition).toHaveBeenCalledExactlyOnceWith('pt')
  expect(actions.set).not.toHaveBeenCalled()
})

it('says when the glass effect is off, and why', () => {
  const note = (): string | undefined => root.querySelector<HTMLElement>('#glass')!.dataset.t
  expect(note()).toBe('glassOn')
  slide(get('radius'), '12', 'input')
  expect(note()).toBe('glassCorners')
  expect(root.querySelector('#glass')!.textContent).toBe(TABLES.pt.glassCorners)
  slide(get('radius'), '4', 'input')
  expect(note()).toBe('glassOn')
  slide(get('opacity'), '100', 'input')
  expect(note()).toBe('glassOpacity')
  update(state())
  expect(note()).toBe('glassOn')
  expect([...root.querySelectorAll<HTMLOptionElement>('#glass-corners option')].map((o) => o.value)).toEqual(['0', '4', '8'])
})
