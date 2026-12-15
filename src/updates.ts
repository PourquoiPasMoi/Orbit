import { check } from '@tauri-apps/plugin-updater'
import { getVersion } from '@tauri-apps/api/app'
import { icon, size, type Glyph } from './ui'

export function progressPanel() {
  const panel = document.createElement('dialog')
  panel.className = 'progress-panel'
  panel.innerHTML =
    '<div class="phase"></div><h2 role="status"></h2><p></p><progress max="1" aria-label="Progress"></progress><button class="line">Run in background</button>'
  const button = panel.querySelector('button')!
  const meter = panel.querySelector('progress')!
  document.body.append(panel)
  const show = () => {
    if (!panel.open) panel.showModal()
  }
  const remove = () => {
    panel.close()
    panel.remove()
  }
  button.onclick = () => panel.close()
  function phase(glyph: Glyph, title: string, detail: string, done = false) {
    panel.dataset.phase = glyph
    panel.querySelector('.phase')!.innerHTML = icon(glyph, 30)
    panel.querySelector('h2')!.textContent = title
    panel.querySelector('p')!.textContent = detail
    meter.hidden = done
    meter.removeAttribute('value')
    if (done) {
      button.textContent = 'Done'
      panel.onclose = remove
      if (!panel.open) remove()
    }
  }
  function progress(detail: string, fraction?: number) {
    panel.querySelector('p')!.textContent = detail
    if (fraction !== undefined) meter.value = Math.min(1, fraction)
  }
  return { panel, phase, progress, show, remove }
}
let running: ReturnType<typeof progressPanel> | undefined
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))
export async function updates(busy: () => boolean, toast: (text: string) => void, manual = false) {
  if (running) {
    if (manual) running.show()
    return
  }
  if (!import.meta.env.PROD || busy()) {
    if (manual)
      toast(
        busy()
          ? 'Finish the current file operation first.'
          : 'Update checks are available in installed builds.',
      )
    return
  }
  const ui = (running = progressPanel())
  ui.phase('RefreshCw', 'Checking for updates…', 'Looking for a newer release of Orbit.')
  if (manual) ui.show()
  try {
    const [update] = await Promise.all([check({ timeout: 15000 }), wait(manual ? 550 : 0)])
    if (!update) {
      ui.phase(
        'CircleCheck',
        'Orbit is up to date',
        'Version ' + (await getVersion()) + ' is the latest release.',
        true,
      )
      return
    }
    try {
      const version = 'Orbit ' + update.version
      if (!manual && !busy() && !document.querySelector('dialog[open]')) ui.show()
      ui.phase('Download', 'Downloading ' + version, 'Starting download…')
      let received = 0,
        total = 0
      await update.download((event) => {
        if (event.event === 'Started') total = event.data.contentLength || 0
        if (event.event === 'Progress') {
          received += event.data.chunkLength
          ui.progress(
            total
              ? size(received) +
                  ' of ' +
                  size(total) +
                  ' · ' +
                  Math.floor((received * 100) / total) +
                  '%'
              : size(received) + ' received',
            total ? received / total : undefined,
          )
        }
        if (event.event === 'Finished')
          ui.phase('LockKeyhole', 'Verifying update…', 'Checking the installer signature.')
      })
      const blocked = () =>
        busy() || Array.from(document.querySelectorAll('dialog[open]')).some((d) => d !== ui.panel)
      if (blocked()) {
        ui.phase('Clock3', 'Ready to install', 'Waiting for file operations and dialogs to finish.')
        while (blocked()) await wait(800)
      }
      if (!ui.panel.open) ui.show()
      ui.phase('RefreshCw', 'Installing ' + version, 'Orbit will close and reopen automatically.')
      await wait(600)
      while (blocked()) await wait(500)
      await update.install()
      ui.remove()
    } finally {
      await update.close()
    }
  } catch (e) {
    if (manual && !ui.panel.open) toast('Update failed. ' + String(e))
    ui.phase('Info', 'Could not update Orbit', String(e), true)
  } finally {
    running = undefined
  }
}
