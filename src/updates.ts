import { check } from '@tauri-apps/plugin-updater'
let running = false
export async function updates(busy: () => boolean, toast: (text: string) => void, manual = false) {
  if (!import.meta.env.PROD || running || busy()) return
  running = true
  try {
    const update = await check({ timeout: 15000 })
    if (!update) {
      if (manual) toast('Orbit is up to date')
      return
    }
    try {
      toast('Downloading Orbit ' + update.version)
      await update.download()
      while (busy() || document.querySelector('dialog[open]'))
        await new Promise((resolve) => setTimeout(resolve, 3000))
      toast('Installing verified update…')
      await update.install()
    } finally {
      await update.close()
    }
  } catch (e) {
    if (manual) toast('Could not update Orbit. ' + String(e))
  } finally {
    running = false
  }
}
