import './settings.css'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { t } from './i18n'
import { type Settings, type State, build } from './page'

const alert = document.getElementById('alert')!
let frame = 0

async function send(settings: Settings, save: boolean): Promise<void> {
  try {
    await invoke('set_settings', { settings, save })
    if (save) alert.textContent = ''
  } catch {
    alert.textContent = t(settings.lang, 'saveFailed')
  }
}

const state = await invoke<State>('get_state')
const update = build(document.getElementById('app')!, state, {
  set(settings, save) {
    // A moving slider sends at most once per frame, and its last value always goes out.
    cancelAnimationFrame(frame)
    if (save) void send(settings, true)
    else frame = requestAnimationFrame(() => void send(settings, false))
  },
  autostart: (on) => void invoke('set_autostart', { on }),
  paused: (on) => void invoke('set_paused', { on }),
  resetPosition: () => void invoke('reset_positions'),
})
await listen<State>('state-changed', (e) => update(e.payload))
document.addEventListener('contextmenu', (e) => e.preventDefault())
