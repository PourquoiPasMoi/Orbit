import { esc, art, icon, kind, leaf, parent, type Entry } from './ui'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebview } from '@tauri-apps/api/webview'

type Decoration = { entry: Entry; label: string; tags: string[]; color: string }
const overrides: Record<string, Decoration> = JSON.parse(localStorage.getItem('organize') || '{}')
const key = (path: string) => path.toLowerCase()
const persist = () => localStorage.setItem('organize', JSON.stringify(overrides))
const colors = [
  '',
  '#3582fb',
  '#845ced',
  '#e5559b',
  '#f15b58',
  '#fb983a',
  '#dbb534',
  '#17b690',
  '#3cb3d9',
  '#8797ad',
]
export const isVault = (f: Entry) => !f.dir && f.name.toLowerCase().endsWith('.orbitvault')
export function entryArt(f: Entry) {
  if (isVault(f)) return '<div class="vault-art">' + icon('LockKeyhole', 16) + '</div>'
  if (f.dir) {
    const color = overrides[key(f.path)]?.color
    return color && colors.includes(color) ? art(f).replace('--tone:#519cfb', '--tone:' + color) : art(f)
  }
  return kind(f) === 'Images' || /\.exe$/i.test(f.name)
    ? '<div class="thumb">' +
        art(f) +
        '<img draggable="false" data-thumb="' +
        esc(f.path) +
        '" alt=""></div>'
    : art(f)
}
export function badges(f: Entry) {
  const d = overrides[key(f.path)]
  if (!d) return ''
  const display = [d.label, ...d.tags.map((t) => '#' + t)].filter(Boolean).join(' · ')
  return display ? '<small class="badge" title="' + esc(display) + '">' + esc(display) + '</small>' : ''
}
export function tags() {
  return [
    ...new Set(
      Object.values(overrides)
        .flatMap((d) => [...d.tags, d.label])
        .filter(Boolean),
    ),
  ].sort()
}
export function tagged(tag: string) {
  return Object.values(overrides)
    .filter((d) => d.label === tag || d.tags.includes(tag))
    .map((d) => d.entry)
}
export function remap(from: string, to?: string) {
  for (const [id, d] of Object.entries(overrides)) {
    if (id !== key(from) && !id.startsWith(key(from) + '\\')) continue
    delete overrides[id]
    if (to) {
      d.entry.path = to + d.entry.path.slice(from.length)
      d.entry.name = leaf(d.entry.path)
      overrides[key(d.entry.path)] = d
    }
  }
  persist()
}
export function promptForm(
  title: string,
  body: string,
  submit: string,
  validate?: (data: FormData) => string,
): Promise<FormData | null> {
  const modal = document.createElement('dialog')
  modal.className = 'editor'
  document.body.append(modal)
  modal.innerHTML =
    '<form><h2>' +
    esc(title) +
    '</h2>' +
    body +
    '<div role="alert"></div><div class="commands"><button type="button" class="line">Cancel</button><button class="primary">' +
    esc(submit) +
    '</button></div></form>'
  const form = modal.querySelector('form')!
  return new Promise((resolve) => {
    let result: FormData | null = null
    form.querySelector('button')!.onclick = () => modal.close()
    form.onsubmit = (e) => {
      e.preventDefault()
      const data = new FormData(form)
      const error = validate?.(data)
      if (error) {
        form.querySelector('[role=alert]')!.textContent = error
        return
      }
      result = data
      modal.close()
    }
    modal.onclose = () => {
      form.reset()
      modal.remove()
      resolve(result)
    }
    modal.showModal()
  })
}
export async function customize(f: Entry) {
  const d = overrides[key(f.path)]
  const swatches = colors
    .map(
      (color, i) =>
        '<label title="' +
        (color || 'Default') +
        '"><input type="radio" name="color" value="' +
        color +
        '" ' +
        ((d?.color || '') === color ? 'checked' : '') +
        '><i style="--swatch:' +
        (color || 'transparent') +
        '">' +
        (i ? '' : '×') +
        '</i></label>',
    )
    .join('')
  const data = await promptForm(
    f.dir ? 'Customize folder' : 'Labels and tags',
    '<p>' +
      esc(f.name) +
      '</p>' +
      (f.dir ? '<fieldset><legend>Folder color</legend>' + swatches + '</fieldset>' : '') +
      '<label>Label<input name="label" maxlength="40" autocomplete="off" placeholder="e.g. In progress" value="' +
      esc(d?.label) +
      '"></label><label>Tags, separated by commas<input name="tags" maxlength="200" placeholder="e.g. work, ideas" value="' +
      esc(d?.tags.join(', ')) +
      '"></label>',
    'Save',
  )
  if (!data) return
  const label = String(data.get('label')).trim()
  const tags = [
    ...new Set(
      String(data.get('tags'))
        .split(',')
        .map((x) => x.trim().replace(/^#/, ''))
        .filter(Boolean),
    ),
  ]
  const color = String(data.get('color') || '')
  if (label || tags.length || color) overrides[key(f.path)] = { entry: f, label, tags, color }
  else delete overrides[key(f.path)]
  persist()
}
export async function dragAndDrop(
  get: (i: number) => Entry | undefined,
  sources: (i: number) => string[],
  current: () => string,
  transfer: (paths: string[], destination: string, cut: boolean) => Promise<void>,
  toast: (s: unknown) => void,
  pin?: (paths: string[]) => Promise<void>,
) {
  let start: { x: number; y: number; index: number } | undefined
  let hover: HTMLElement | null = null
  const clearDrag = () => document.body.classList.remove('dragging')
  window.addEventListener('pointerdown', (e) => {
    const t = e.target as HTMLElement
    const r = t.closest<HTMLElement>('[data-i]')
    start =
      e.button === 0 && r && !t.closest('button')
        ? { x: e.clientX, y: e.clientY, index: +r.dataset.i! }
        : undefined
  })
  window.addEventListener('pointerup', () => (start = undefined))
  window.addEventListener('pointermove', (e) => {
    if (!start || e.buttons !== 1 || Math.hypot(start.x - e.clientX, start.y - e.clientY) < 6) return
    const paths = sources(start.index)
    start = undefined
    if (paths.length) invoke('start_drag', { paths }).catch(toast)
  })
  await getCurrentWebview().onDragDropEvent(({ payload }) => {
    hover?.classList.remove('drop-target')
    hover = null
    if (payload.type === 'leave' || document.querySelector('dialog[open]')) {
      clearDrag()
      return
    }
    if (payload.type === 'drop') clearDrag()
    else document.body.classList.add('dragging')
    const el = document.elementFromPoint(
      payload.position.x / devicePixelRatio,
      payload.position.y / devicePixelRatio,
    )
    const link = el?.closest<HTMLElement>('[data-act="browse"]')
    const favs = !link ? el?.closest<HTMLElement>('.favs') : null
    if (favs && pin) {
      if (payload.type !== 'drop') {
        hover = favs
        hover.classList.add('drop-target')
        return
      }
      if (payload.paths.length) void pin(payload.paths).catch(toast)
      return
    }
    const row = el?.closest<HTMLElement>('[data-i]')
    const folder = row && get(+row.dataset.i!)
    const destination =
      link?.dataset.arg || (folder?.dir ? folder.path : el?.closest('#view') ? current() : '')
    if (!destination) return
    if (payload.type !== 'drop') {
      hover = link || (folder?.dir ? row : document.getElementById('rows')) || null
      hover?.classList.add('drop-target')
      return
    }
    const paths = payload.paths
    if (!paths.length || paths.every((p) => key(parent(p)) === key(destination))) return
    void promptForm(
      'Drop ' + paths.length + (paths.length === 1 ? ' item' : ' items'),
      '<p>Destination</p><p>' +
        esc(destination) +
        '</p><label>Action<select name="mode"><option value="copy">Copy here</option><option value="move">Move here</option></select></label>',
      'Continue',
    )
      .then((data) => {
        if (data) return transfer(paths, destination, data.get('mode') === 'move')
      })
      .catch(toast)
  })
}
