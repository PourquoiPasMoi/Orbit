import { officeType, officePreview } from './office'
import { invoke } from '@tauri-apps/api/core'
import { esc, icon, size, type Entry } from './ui'
import { promptForm } from './organize'

function password(label: string, name = 'passcode') {
  return (
    '<label>' +
    label +
    '<input name="' +
    name +
    '" type="password" required minlength="12" maxlength="1024" autocomplete="off" placeholder="At least 12 characters"></label>'
  )
}
const match = (d: FormData) =>
  d.get('passcode') === d.get('confirm') ? '' : 'The passcodes do not match.'
const minutes = () => Math.min(1440, Math.max(1, Number(localStorage.getItem('vaultIdle')) || 5))
async function setMaster(configured: boolean) {
  const result = await promptForm(
    configured ? 'Change master passcode' : 'Set master passcode',
    '<p>Keep a backup. There is no recovery. Existing vaults still require the passcode used to create them.</p>' +
      (configured ? password('Current master passcode', 'current') : '') +
      password('New master passcode') +
      password('Confirm passcode', 'confirm'),
    'Save master passcode',
    match,
  )
  if (!result) return false
  await invoke('set_master', { passcode: result.get('passcode'), current: result.get('current') || '' })
  return true
}
export async function encryptionSettings() {
  const configured = await invoke<boolean>('master_configured')
  const data = await promptForm(
    'Passcodes & encryption',
    '<p>Vaults lock when you leave. The idle timer also closes an open vault when you stop interacting with it.</p><label>Lock after inactivity (minutes)<input type="number" min="1" max="1440" required name="idle" value="' +
      minutes() +
      '"></label>' +
      '<label>Master passcode<select name="master"><option value="">' +
      (configured ? 'Configured' : 'Not configured') +
      '</option><option value="edit">' +
      (configured ? 'Change' : 'Set up') +
      ' master passcode…</option></select></label><p>Use one passcode across folders or choose a separate password for each. Changing the master passcode only affects future locks.</p>',
    'Save',
  )
  if (!data) return false
  if (data.get('master') && !(await setMaster(configured))) return false
  localStorage.setItem('vaultIdle', String(data.get('idle')))
  return true
}
export async function vaultPrompt(f: Entry, restore: boolean) {
  let master = false
  if (f.dir) {
    const configured = await invoke<boolean>('master_configured')
    const choice = await promptForm(
      'Lock folder',
      '<p>' +
        esc(f.name) +
        '</p><label>Lock using<select name="mode"><option value="master">' +
        (configured ? 'Master passcode' : 'Set up master passcode') +
        '</option><option value="custom">New password for this folder</option></select></label>',
      'Continue',
    )
    if (!choice) return null
    master = choice.get('mode') === 'master'
    if (master && !configured && !(await setMaster(false))) return null
  }
  const message = f.dir
    ? 'Orbit verifies the encrypted copy before removing originals. Back up first. The folder name remains visible. There is no recovery.'
    : restore
      ? 'Restore a normal folder and remove the encrypted vault after verification. This folder will stay unlocked.'
      : 'Browse privately without extracting files. Back or inactivity locks the vault. Enter the passcode used when locking it.'
  const data = await promptForm(
    f.dir ? 'Encrypt folder' : restore ? 'Restore permanently' : 'Open vault',
    '<p>' +
      esc(f.name) +
      '</p><p>' +
      message +
      '</p>' +
      password(master ? 'Master passcode' : f.dir ? 'New password' : 'Passcode') +
      (f.dir && !master ? password('Confirm password', 'confirm') : ''),
    f.dir ? 'Encrypt and lock' : restore ? 'Restore permanently' : 'Open vault',
    f.dir && !master ? match : undefined,
  )
  return data ? { passcode: String(data.get('passcode')), master } : null
}
type Item = { name: string; dir: boolean; size: number }
let exit: (() => void) | undefined
export function closeViewer() {
  exit?.()
}
export async function browseVault(f: Entry, passcode: string, toast: (s: unknown) => void) {
  const id = crypto.randomUUID()
  const panel = document.createElement('dialog')
  panel.className = 'quicklook vault-view'
  panel.innerHTML =
    '<header><button aria-label="Back">' +
    icon('ArrowLeft') +
    '</button>' +
    icon('LockKeyhole') +
    '<b></b><span class="spacer"></span><button class="line">Lock now</button></header><section>Verifying vault…</section><footer><span>Read only</span><span>Locks after ' +
    minutes() +
    ' min idle</span></footer>'
  document.body.append(panel)
  const body = panel.querySelector('section')!,
    title = panel.querySelector('b')!
  const [back, lock] = panel.querySelectorAll('button')
  let items: Item[] = [],
    folder = '',
    preview = false,
    generation = 0,
    timer = 0,
    deadline = 0
  let stopOffice = () => {}
  const forget = () => invoke('close_vault', { id }).catch(toast)
  function close() {
    if (!panel.open) return
    generation++
    stopOffice()
    clearTimeout(timer)
    window.removeEventListener('focus', checkDeadline)
    document.removeEventListener('visibilitychange', checkDeadline)
    window.removeEventListener('pagehide', close)
    items = []
    panel.close()
    panel.replaceChildren()
    panel.remove()
    exit = undefined
    void forget()
  }
  function expire() {
    close()
    toast('Vault locked after inactivity')
  }
  function checkDeadline() {
    if (panel.open && Date.now() >= deadline) expire()
  }
  function reset() {
    if (!panel.open) return
    if (deadline && Date.now() >= deadline) {
      expire()
      return
    }
    deadline = Date.now() + minutes() * 60000
    clearTimeout(timer)
    timer = window.setTimeout(expire, minutes() * 60000)
  }
  function list(path: string) {
    generation++
    stopOffice()
    preview = false
    folder = path
    title.textContent = path || f.name
    const rows = document.createElement('div')
    rows.className = 'vault-rows'
    const prefix = path ? path + '/' : ''
    items.forEach((item, index) => {
      if (!item.name || !item.name.startsWith(prefix)) return
      const name = item.name.slice(prefix.length)
      if (name.includes('/')) return
      const row = document.createElement('button')
      row.innerHTML =
        icon(item.dir ? 'Folder' : 'File') +
        '<span>' +
        esc(name) +
        '</span><small>' +
        (item.dir ? 'Folder' : size(item.size)) +
        '</small>'
      row.onclick = () => (item.dir ? list(item.name) : void show(index, item))
      rows.append(row)
    })
    if (!rows.childElementCount) rows.textContent = 'Empty folder'
    body.replaceChildren(rows)
  }
  async function show(index: number, item: Item) {
    const seq = ++generation
    title.textContent = item.name
    preview = true
    body.textContent = 'Loading preview…'
    try {
      if (item.size > 16777216) throw Error('Preview limit is 16 MiB.')
      if (officeType(item.name)) {
        const buffer = await invoke<ArrayBuffer>('view_document', { id, index })
        if (seq === generation) stopOffice = officePreview(body, item.name, buffer)
        return
      }
      const [type, data] = await invoke<[string, string]>('view_entry', { id, index })
      if (seq !== generation) return
      if (type === 'image') {
        const img = new Image()
        img.src = data
        body.replaceChildren(img)
      } else {
        const pre = document.createElement('pre')
        pre.textContent = data
        body.replaceChildren(pre)
      }
    } catch {
      if (seq === generation)
        body.textContent = 'No preview available. Restore permanently to open this file externally.'
    }
  }
  function up() {
    if (preview) list(folder)
    else if (folder) list(folder.split('/').slice(0, -1).join('/'))
    else close()
  }
  back.onclick = up
  lock.onclick = close
  panel.oncancel = (e) => {
    e.preventDefault()
    close()
  }
  panel.onkeydown = (e) => {
    if (e.key === 'Backspace' || (e.altKey && e.key === 'ArrowLeft')) {
      e.preventDefault()
      up()
    }
    if (e.ctrlKey && e.key === 'w') {
      e.preventDefault()
      close()
    }
  }
  panel.onmouseup = (e) => {
    if (e.button === 3) {
      e.stopPropagation()
      up()
    }
  }
  for (const event of ['pointermove', 'pointerdown', 'keydown', 'wheel'])
    panel.addEventListener(event, reset, true)
  exit = close
  title.textContent = f.name
  panel.showModal()
  reset()
  window.addEventListener('focus', checkDeadline)
  document.addEventListener('visibilitychange', checkDeadline)
  window.addEventListener('pagehide', close)
  try {
    const result = await invoke<Item[]>('view_vault', { id, path: f.path, passcode })
    if (!panel.open) {
      await forget()
      return
    }
    checkDeadline()
    if (!panel.open) return
    items = result
    list('')
  } catch (e) {
    close()
    throw e
  }
}
