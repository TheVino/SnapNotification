import './settings.css'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { type Lang, t } from './i18n'
import { type State, build } from './page'
import { checkUpdate } from './update'

const alert = document.getElementById('alert')!
let frame = 0

/** Says so when the change could not be saved. */
async function saving(lang: Lang, command: string, args = {}): Promise<void> {
  try {
    await invoke(command, args)
    alert.textContent = ''
  } catch {
    alert.textContent = t(lang, 'saveFailed')
  }
}

const state = await invoke<State>('get_state')
const update = build(document.getElementById('app')!, state, {
  set(settings, save) {
    // A moving slider sends at most once per frame, and its last value always goes out.
    cancelAnimationFrame(frame)
    if (save) void saving(settings.lang, 'set_settings', { settings, save })
    else frame = requestAnimationFrame(() => void invoke('set_settings', { settings, save }))
  },
  autostart: (on) => void invoke('set_autostart', { on }),
  paused: (on) => void invoke('set_paused', { on }),
  taskbarSettings: () => void invoke('open_taskbar_settings'),
  checkUpdate,
  openDownload: () => void invoke('open_download'),
  resetPosition: (lang) => void saving(lang, 'reset_positions'),
})
await listen<State>('state-changed', (e) => update(e.payload))
document.addEventListener('contextmenu', (e) => e.preventDefault())
