import { convert, convertible, imageFile } from './convert'
import { vaultPrompt, closeViewer, browseVault, encryptionSettings } from './vault'
import { badges, customize, dragAndDrop, entryArt, isVault, remap, tagged, tags } from './organize'
import { dismiss, loadImages, look, viewing } from './quicklook'
import { getVersion } from '@tauri-apps/api/app'
import { updates } from './updates'
import './style.css'
import './extras.css'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  esc,
  fmt,
  size,
  parent,
  leaf,
  icon,
  btn,
  shortcuts,
  folder,
  art,
  kind,
  palette,
  donut,
  mosaic,
  type Glyph,
  type Entry,
  type Places,
  type Status,
  type Result,
  type Usage,
  type Segment,
} from './ui'

const $ = <T extends HTMLElement = HTMLElement>(s: string) => document.querySelector<T>(s)!
const view = $('#view'),
  menu = $('#menu'),
  modal = $<HTMLDialogElement>('dialog')
const win = getCurrentWindow()
const read = (key: string) => localStorage.getItem(key) || ''
const save = (key: string, value: string) => localStorage.setItem(key, value)
let places: Places = { drives: [], folders: [] }
let status: Status = {
  root: '',
  indexed: 0,
  files: 0,
  folders: 0,
  bytes: 0,
  scanning: false,
  skipped: 0,
  elapsedMs: 0,
  cached: false,
  loading: true,
}
let recent: Entry[] = [],
  usage: Usage | undefined,
  homeUsage: Usage | undefined
let stars: Entry[] = JSON.parse(read('stars') || '[]'),
  pinned: Entry[] = JSON.parse(read('favorites') || '[]'),
  hidden = read('hidden') === 'yes',
  grid = read('grid') === 'yes'
document.body.classList.toggle('dark', read('theme') === 'dark')
let clipboard: { paths: string[]; cut: boolean } | null = null
type Page = 'home' | 'browse' | 'search' | 'starred' | 'tag' | 'recent' | 'storage'
type Route = { page: Page; path: string }
let route: Route = { page: 'home', path: '' },
  history = [route],
  cursor = 0,
  version = 0
let entries: Entry[] = [],
  shown: Entry[] = [],
  selected = new Set<string>(),
  anchor = -1,
  focusPath = ''
let typed = '',
  typedAt = 0,
  shellFolder = ''
const sortLabels = () => ({
  name: 'Name',
  modified: 'Date modified',
  size: 'Size',
  path: route.page === 'browse' ? 'Type' : 'Location',
})
function restoreSort() {
  const [field, order] = read('sort-' + route.page).split('/')
  sort = Object.hasOwn(sortLabels(), field) ? field : ''
  asc = order !== 'desc'
  typed = ''
}
let filter = '',
  sort = '',
  asc = true,
  mode = 'folders',
  searchTimer = 0,
  noticeTimer = 0
let lastResult: Result | undefined
const root = () => status.root || 'C:\\'
const favKey = (p: string) => p.toLowerCase().replace(/\\+$/, '')
const isSystemFav = (p: string) =>
  places.folders.some((f) => f.name !== 'Home' && favKey(f.path) === favKey(p))
const isPinned = (p: string) => pinned.some((f) => favKey(f.path) === favKey(p))
const savePinned = () => save('favorites', JSON.stringify(pinned))
function pinFolders(list: Entry[]) {
  const added: Entry[] = []
  for (const e of list) {
    if (e.dir && !isSystemFav(e.path) && !isPinned(e.path)) {
      pinned.push(e)
      added.push(e)
    }
  }
  if (added.length) {
    savePinned()
    sidebar()
    toast(
      added.length === 1
        ? 'Pinned ' + added[0].name + ' to Favorites'
        : 'Pinned ' + added.length + ' folders to Favorites',
    )
  } else if (list.some((e) => e.dir)) {
    toast('Already in Favorites')
  } else {
    toast('Drop a folder to pin to Favorites')
  }
}
function unpinFolder(path: string) {
  const next = pinned.filter((f) => favKey(f.path) !== favKey(path))
  if (next.length === pinned.length) return
  pinned = next
  savePinned()
  sidebar()
  toast('Removed from Favorites')
}
function syncPinned(from: string, to?: string) {
  const k = favKey(from)
  let changed = false
  pinned = pinned.flatMap((f) => {
    const fk = favKey(f.path)
    if (fk !== k && !fk.startsWith(k + '\\')) return [f]
    changed = true
    if (!to) return []
    const nextPath = to + f.path.slice(from.length)
    return [{ ...f, path: nextPath, name: leaf(nextPath) }]
  })
  if (changed) savePinned()
}
let itemTop: number[] = []
const active = (b: boolean) => (b ? ' active' : '')
const selectedItems = () => (!selected.size ? [] : shown.filter((e) => selected.has(e.path)))
const starred = (p: string) => stars.some((x) => x.path === p)
const isScan = (p: string) => p.toLowerCase() === root().toLowerCase()
function toast(message: unknown) {
  const t = $('#toast')
  t.textContent = String(message)
  t.hidden = false
  clearTimeout(noticeTimer)
  noticeTimer = window.setTimeout(() => (t.hidden = true), 4000)
}
function top() {
  $('#top').innerHTML =
    btn('back', 'ArrowLeft', 'Back  Alt+Left') +
    btn('forward', 'ArrowRight', 'Forward  Alt+Right') +
    btn('refresh', 'RefreshCw', 'Refresh  F5') +
    '<div class="search">' +
    icon('Search', 19) +
    '<input id="q" autocomplete="off" spellcheck="false" placeholder="Search files and folders" aria-label="Search files and folders"><kbd>Ctrl K</kbd>' +
    btn('clear', 'X', 'Clear search') +
    '<i></i>' +
    btn('syntax', 'SlidersHorizontal', 'Search filters') +
    '</div>' +
    '<div class="drag" data-tauri-drag-region></div>' +
    btn('theme', 'Moon', 'Switch theme') +
    '<div class="chrome">' +
    btn('min', 'Minus', 'Minimize') +
    btn('max', 'Square', 'Maximize or restore') +
    btn('close', 'X', 'Close') +
    '</div>'
}
top()
const q = $<HTMLInputElement>('#q')
function sidebar() {
  const { page, path } = route
  const nav = (id: Page, g: Glyph, n: string) => btn(id, g, n, 'side' + active(page === id), n)
  $('nav').innerHTML =
    nav('home', 'House', 'Home') +
    nav('starred', 'Star', 'Starred') +
    nav('recent', 'Clock3', 'Recent') +
    nav('storage', 'ChartPie', 'Storage') +
    '<div class="favs"><div class="side-head"><h4>Favorites</h4><span class="pin-hint">Drop folder to pin</span></div>' +
    places.folders
      .filter((x) => x.name !== 'Home')
      .map((f) =>
        btn(
          'browse',
          shortcuts[f.name]?.[0] || 'Folder',
          f.path,
          'side' + active(page === 'browse' && path === f.path),
          f.name,
          f.path,
        ),
      )
      .join('') +
    pinned
      .map((f) =>
        btn(
          'browse',
          'Folder',
          f.path,
          'side pinned' + active(page === 'browse' && favKey(path) === favKey(f.path)),
          f.name,
          f.path,
        ),
      )
      .join('') +
    '</div>' +
    (tags().length
      ? '<h4>Labels &amp; tags</h4>' +
        tags()
          .map((t) => btn('tag', 'Tag', t, 'side' + active(page === 'tag' && path === t), t, t))
          .join('')
      : '') +
    '<div class="side-head"><h4>Drives</h4>' +
    btn('map-drive', 'Plus', 'Map network drive', 'side-add') +
    '</div>' +
    places.drives
      .map(
        (d) =>
          '<button class="side drive' +
          active(page === 'browse' && path === d.path) +
          '" data-act="browse" data-arg="' +
          esc(d.path) +
          '" title="' +
          esc(d.name) +
          ' · ' +
          size(d.free) +
          ' free">' +
          icon('HardDrive') +
          '<div><span>' +
          esc(d.name) +
          '</span><div class="track"><i style="width:' +
          Math.round((1 - d.free / d.total) * 100) +
          '%"></i></div></div></button>',
      )
      .join('')
  updateIndex()
  $('[data-act=back]').toggleAttribute('disabled', !cursor)
  $('[data-act=forward]').toggleAttribute('disabled', cursor === history.length - 1)
  $('.search').classList.toggle('filled', !!q.value)
  $('[data-act=theme]').innerHTML = icon(document.body.classList.contains('dark') ? 'Sun' : 'Moon')
}
function updateIndex() {
  if (view.classList.contains('storage') && status.scanning && $('.empty b'))
    $('.empty b').textContent = 'Scanning ' + root() + ' · ' + fmt(status.indexed) + ' items'
  const t = status.loading
    ? 'Loading index…'
    : status.scanning
      ? 'Scanning ' + root()
      : status.error
        ? 'Scan incomplete'
        : status.root
          ? 'Index ready'
          : 'Ready to scan'
  $('#index').innerHTML =
    '<button data-act="info" class="health"><i class="' +
    (status.scanning ? 'pulse' : status.error ? 'warn' : '') +
    '"></i><div><b>' +
    esc(t) +
    '</b><span>' +
    fmt(status.indexed) +
    ' items</span></div></button>' +
    btn('settings', 'Settings', 'Settings')
  const b = $('#scan')
  if (b)
    b.innerHTML = status.scanning
      ? btn('stop', 'LoaderCircle', 'Stop scanning', 'primary', 'Stop scan')
      : btn(
          'scan',
          'ScanLine',
          'Scan ' + root(),
          'primary',
          root().length === 3 ? 'Scan drive' : 'Scan folder',
          root(),
        ) + btn('scanMenu', 'ChevronDown', 'Choose scan location', 'primary')
}
function crumbs(path: string, storage = false) {
  const parts = path.split('\\').filter(Boolean)
  return (
    '<div class="crumbs">' +
    parts
      .map((p, i) => {
        const dest = parts.slice(0, i + 1).join('\\') + (i ? '' : '\\')
        return (
          (i ? icon('ChevronRight', 14) : '') +
          '<button data-act="' +
          (storage ? 'drill' : 'browse') +
          '" data-arg="' +
          esc(dest) +
          '">' +
          esc(p) +
          '</button>'
        )
      })
      .join('') +
    '</div>'
  )
}
function legend(segments: Segment[], relative = false) {
  const total = segments.reduce((n, s) => n + s.bytes, 0) || 1
  return (
    '<div class="legend">' +
    segments
      .map(
        (p, i) =>
          '<div title="' +
          esc(p.name) +
          ' · ' +
          size(p.bytes, 2) +
          ' · ' +
          fmt(p.files) +
          ' files"><i style="background:' +
          palette[i % 10] +
          '"></i><span>' +
          esc(p.name) +
          '</span><b>' +
          (relative ? ((p.bytes / total) * 100).toFixed(1) + '%' : size(p.bytes)) +
          '</b></div>',
      )
      .join('') +
    '</div>'
  )
}
function overview() {
  const drive =
    places.drives.find((d) => root().toLowerCase().startsWith(d.path.toLowerCase())) || places.drives[0]
  if (!drive) return ''
  const used = drive.total - drive.free
  const pct = Math.round((used / drive.total) * 100)
  const data =
    homeUsage?.path === drive.path
      ? homeUsage.categories.filter((c) => c.bytes).sort((a, b) => b.bytes - a.bytes)
      : []
  const segments = data.slice(0, 4)
  if (data.length > 4) {
    const rest = data.slice(4)
    segments.push({
      name: 'Remaining',
      bytes: rest.reduce((a, x) => a + x.bytes, 0),
      files: rest.reduce((a, x) => a + x.files, 0),
    })
  }
  const parts = segments.length ? segments : [{ name: 'Used', bytes: used, files: 0 }]
  const scale = used / (parts.reduce((s, x) => s + x.bytes, 0) || 1)
  const arcs = parts
    .map((p) => ({ ...p, bytes: p.bytes * scale }))
    .concat({ name: 'Free', bytes: drive.free, files: 0 })
  return (
    '<div class="card-head"><h3>Storage overview</h3>' +
    btn('storage', 'ArrowUpRight', 'Open storage analyzer', 'subtle') +
    '</div><div class="summary">' +
    donut(arcs, pct) +
    (segments.length
      ? '<div class="mix"><small>Share of indexed sizes</small>' + legend(segments, true) + '</div>'
      : '<div class="details"><b>' +
        esc(drive.name) +
        '</b><strong>' +
        size(used, 2) +
        '</strong> used of ' +
        size(drive.total, 2) +
        '<p>' +
        size(drive.free) +
        ' free</p></div>') +
    '</div><div class="capacity">' +
    icon('HardDrive', 16) +
    '<b>' +
    esc(drive.name) +
    '</b><span>' +
    size(drive.free) +
    ' free of ' +
    size(drive.total, 2) +
    '</span></div>'
  )
}
function home() {
  const quick = places.folders
    .filter((f) => f.name !== 'Home')
    .sort((a, b) => Object.keys(shortcuts).indexOf(a.name) - Object.keys(shortcuts).indexOf(b.name))
  return (
    '<div class="heading"><h1>Home</h1><div id="scan"></div></div><section class="dashboard"><article><div class="card-head"><h3>Quick access</h3>' +
    btn('user', 'FolderOpen', 'Open user folder', 'subtle') +
    '</div><div class="quick">' +
    quick
      .map(
        (f) =>
          '<button data-act="browse" data-arg="' +
          esc(f.path) +
          '">' +
          folder(f.name) +
          '<b>' +
          esc(f.name) +
          '</b></button>',
      )
      .join('') +
    '</div></article><article id="summary">' +
    overview() +
    '</article></section>'
  )
}
function table(title: string) {
  return (
    '<div class="table-head"><h2>' +
    esc(title) +
    '</h2><div id="tools"></div></div><section id="table"><div id="cols"></div><div id="rows" tabindex="0"></div></section>'
  )
}
function tools() {
  const folderPage = route.page === 'browse'
  const type = route.page === 'search' ? route.path.match(/(?:^|\s)type:(\S+)/i)?.[1] || '' : ''
  $('#tools').innerHTML =
    (folderPage
      ? btn('mkdir', 'FolderPlus', 'New folder  Ctrl+Shift+N', 'line', 'New folder') +
        (clipboard ? btn('paste', 'ClipboardPaste', 'Paste  Ctrl+V', 'line', 'Paste') : '')
      : '') +
    btn('ordering', sort && !asc ? 'ArrowDown' : 'ArrowUp', 'Sort by', 'line', 'Sort') +
    btn(
      'filters',
      'SlidersHorizontal',
      'Filter by type',
      'line' + active(!!filter || !!type),
      filter || type || 'Filter',
    ) +
    '<div class="segment">' +
    btn('list', 'List', 'List view', active(!grid)) +
    btn('grid', 'LayoutGrid', 'Grid view', active(grid)) +
    '</div>'
}
// Highlight query words after splitting the raw name, escaping every segment.
function highlighted(name: string) {
  if (route.page !== 'search') return esc(name)
  const words = route.path
    .split(/\s+/)
    .filter((w) => w && !w.includes(':'))
    .slice(0, 10)
  if (!words.length) return esc(name)
  const pattern = new RegExp(
    '(' + words.map((w) => w.replace(/[.*+?^\x24{}()|[\]\\]/g, '\\$&')).join('|') + ')',
    'ig',
  )
  return name
    .split(pattern)
    .map((s, i) => (i % 2 ? '<mark>' + esc(s) + '</mark>' : esc(s)))
    .join('')
}
const dateFormat = new Intl.DateTimeFormat('en-US', { month: 'short', day: 'numeric', year: 'numeric' })
function renderRow(e: Entry, i: number) {
  const date = e.modified ? dateFormat.format(e.modified * 1000) : '—'
  const loc = parent(e.path)
  return (
    '<div class="row' +
    active(selected.has(e.path)) +
    '" data-i="' +
    i +
    '" title="' +
    esc(e.path) +
    '"><div class="filename">' +
    entryArt(e) +
    '<span>' +
    highlighted(e.name) +
    '</span>' +
    badges(e) +
    (starred(e.path) ? icon('Star', 13) : '') +
    '</div><span class="loc">' +
    esc(route.page === 'browse' ? kind(e) : leaf(loc)) +
    '</span><span>' +
    date +
    '</span><span>' +
    (e.dir ? '—' : size(e.size)) +
    '</span>' +
    btn('more', 'Ellipsis', 'More actions', '', '', String(i)) +
    '</div>'
  )
}
function rows() {
  const host = $('#rows')
  if (!host) return
  const cols = Math.max(1, Math.floor(host.clientWidth / 144))
  const stride = grid ? 126 : 50
  const n = grid ? cols : 1
  const grouped = sort === 'path' && route.page === 'browse' && shown.length > 0
  type Slot =
    | { type: 'head'; label: string; count: number; top: number; h: number }
    | { type: 'items'; start: number; end: number; top: number; h: number }
  const slots: Slot[] = []
  itemTop = []
  let totalHeight = Math.ceil(shown.length / n) * stride
  if (grouped) {
    let y = 0
    for (let i = 0; i < shown.length;) {
      const label = kind(shown[i])
      let j = i + 1
      while (j < shown.length && kind(shown[j]) === label) j++
      slots.push({ type: 'head', label, count: j - i, top: y, h: 38 })
      y += 38
      for (let r = i; r < j; r += n) {
        const end = Math.min(j, r + n)
        slots.push({ type: 'items', start: r, end, top: y, h: stride })
        for (let k = r; k < end; k++) itemTop[k] = y
        y += stride
      }
      i = j
    }
    totalHeight = y
  }
  let lastKey = ''
  function draw() {
    if (!shown.length) {
      host.innerHTML =
        '<div class="empty">' +
        icon('FolderSearch', 32) +
        '<b>' +
        (filter
          ? 'No ' + filter.toLowerCase() + ' here'
          : route.page === 'search'
            ? status.scanning
              ? 'Scanning the drive…'
              : 'No matches in this index'
            : route.page === 'starred'
              ? 'Star files from their right-click menu'
              : 'No items to show') +
        '</b></div>'
      return
    }
    const wrap = $('#visible')
    if (grouped) {
      const minY = Math.max(0, host.scrollTop - stride * 2)
      const maxY = host.scrollTop + host.clientHeight + stride * 3
      let lo = 0,
        hi = slots.length - 1
      while (lo < hi) {
        const mid = (lo + hi + 1) >> 1
        if (slots[mid].top <= minY) lo = mid
        else hi = mid - 1
      }
      let endSlot = lo
      while (endSlot < slots.length && slots[endSlot].top < maxY) endSlot++
      const key = lo + ':' + endSlot
      if (key === lastKey) return
      lastKey = key
      let html = ''
      for (let s = lo; s < endSlot; s++) {
        const slot = slots[s]
        if (slot.type === 'head') {
          html +=
            '<div class="type-head"><span>' +
            esc(slot.label) +
            '</span><small>' +
            fmt(slot.count) +
            '</small></div>'
        } else {
          for (let i = slot.start; i < slot.end; i++) html += renderRow(shown[i], i)
        }
      }
      wrap.style.transform = 'translateY(' + slots[lo].top + 'px)'
      wrap.innerHTML = html
      loadImages(wrap)
      return
    }
    const start = Math.max(0, Math.floor(host.scrollTop / stride) - 3) * n
    const key = String(start)
    if (key === lastKey) return
    lastKey = key
    const end = Math.min(shown.length, start + (Math.ceil(host.clientHeight / stride) + 7) * n)
    let html = ''
    for (let i = start; i < end; i++) html += renderRow(shown[i], i)
    wrap.style.transform = 'translateY(' + (start / n) * stride + 'px)'
    wrap.innerHTML = html
    loadImages(wrap)
  }
  host.classList.toggle('grid', grid)
  host.innerHTML =
    '<div style="height:' +
    totalHeight +
    'px"><div id="visible" style="--columns:' +
    cols +
    '"></div></div>'
  const onScroll = () =>
    requestAnimationFrame(() => {
      if (host.isConnected && host.querySelector('#visible') && host.onscroll === onScroll) draw()
    })
  host.onscroll = onScroll
  draw()
}
function foot() {
  if (route.page === 'storage') {
    $('footer').innerHTML =
      '<span>Logical sizes · ' +
      fmt(status.skipped) +
      ' skipped in scan</span><span class="spacer"></span><span>' +
      esc(usage?.path) +
      '</span>'
    return
  }
  const s = selectedItems()
  const r = route.page === 'search' ? lastResult : undefined
  $('footer').innerHTML =
    '<span>' +
    (r
      ? fmt(r.total) +
        (r.total === 1 ? ' match' : ' matches') +
        (r.total > entries.length ? ' · Top ' + entries.length : '') +
        ' · ' +
        r.elapsedMs +
        ' ms' +
        (r.fallback ? ' · Similar names' : '')
      : fmt(shown.length) + (shown.length === 1 ? ' item' : ' items')) +
    '</span>' +
    (s.length
      ? '<b>' + fmt(s.length) + ' selected · ' + size(s.reduce((x, y) => x + y.size, 0)) + '</b>'
      : '') +
    '<span class="spacer"></span><span>' +
    esc(
      route.page === 'browse'
        ? route.path
        : route.page === 'search'
          ? status.scanning
            ? 'Updating index · ' + root()
            : 'Index · ' + root()
          : route.page === 'starred'
            ? 'Starred'
            : 'Recently modified',
    ) +
    '</span>'
}
function renderTable(reset = true) {
  if (!$('#table')) return
  tools()
  const labels = [
    ['name', 'Name'],
    ['path', route.page === 'browse' ? 'Type' : 'Location'],
    ['modified', 'Date modified'],
    ['size', 'Size'],
  ]
  $('#cols').innerHTML = grid
    ? ''
    : labels
        .map(
          ([key, label]) =>
            '<button data-act="sort" data-arg="' +
            key +
            '">' +
            label +
            (sort === key ? icon(asc ? 'ArrowUp' : 'ArrowDown', 13) : '') +
            '</button>',
        )
        .join('')
  shown = filter ? entries.filter((x) => kind(x) === filter) : entries.slice()
  if (sort) {
    const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
    shown.sort((a, b) => {
      const val = (e: Entry) =>
        sort === 'path' ? (route.page === 'browse' ? kind(e) : parent(e.path)) : e.name
      return (
        (asc ? 1 : -1) *
          (sort === 'size' || sort === 'modified'
            ? a[sort] - b[sort]
            : collator.compare(val(a), val(b))) || collator.compare(a.name, b.name)
      )
    })
  }
  if (reset) $('#rows').scrollTop = 0
  rows()
  foot()
}

function storage(u: Usage) {
  const sub = u.path !== root()
  const source =
    mode === 'folders' ? u.children : u.largest.map((f) => ({ ...f, bytes: f.size, files: 1 }))
  const graph = mosaic(u.children)
  const rows = source
    .slice(0, 500)
    .map(
      (s) =>
        '<button class="usage-row" data-act="' +
        (s.dir ? 'drill' : 'locate') +
        '" data-arg="' +
        esc(s.path) +
        '" title="' +
        esc(s.path) +
        '">' +
        icon(s.dir ? 'Folder' : 'File', 17) +
        '<b>' +
        esc(s.name) +
        '</b><span>' +
        fmt(s.files) +
        ' ' +
        (s.files === 1 ? 'file' : 'files') +
        '</span><div class="track"><i style="width:' +
        Math.round((100 * s.bytes) / (u.totalBytes || 1)) +
        '%"></i></div><strong>' +
        size(s.bytes) +
        '</strong>' +
        icon('ChevronRight', 15) +
        '</button>',
    )
    .join('')
  return (
    '<div class="heading"><h1>Storage</h1><div id="scan"></div></div><div class="path">' +
    btn('drill', 'ArrowUp', 'Up one level', '', '', parent(u.path), !sub) +
    '<b class="clip">' +
    esc(u.path) +
    '</b>' +
    btn('browse', 'FolderOpen', 'Browse this folder', '', '', u.path) +
    '<span class="spacer"></span><span>' +
    fmt(u.files) +
    ' files · ' +
    fmt(u.folders) +
    ' folders · ' +
    size(u.totalBytes, 2) +
    '</span></div>' +
    '<div class="storage-top"><article><div class="card-head"><h3>Space by item</h3><small>Largest ' +
    Math.min(32, u.children.filter((c) => c.bytes).length) +
    '</small></div><div class="map">' +
    (graph || '<p>No data for this location</p>') +
    '</div></article><article><div class="card-head"><h3>File types</h3></div>' +
    legend(u.categories) +
    '</article></div>' +
    '<div class="table-head"><h2>' +
    (mode === 'folders' ? 'Space usage' : 'Largest files') +
    '</h2><div class="segment">' +
    btn('folders', 'Folder', 'By item', active(mode === 'folders'), 'By item') +
    btn('largest', 'File', 'Largest files', active(mode === 'largest'), 'Largest files') +
    '</div></div><div class="usage">' +
    rows +
    (source.length > 500 ? '<p>Showing the 500 largest items</p>' : '') +
    '</div>'
  )
}
function browseHead(path: string) {
  return (
    '<div class="path">' +
    btn('up', 'ArrowUp', 'Up one level  Alt+Up', '', '', '', path === parent(path)) +
    crumbs(path) +
    btn('address', 'Pencil', 'Edit address  Ctrl+L') +
    btn('starFolder', 'Star', 'Toggle star', active(starred(path))) +
    btn('analyze', 'ChartPie', 'Analyze this folder') +
    '</div>'
  )
}
function loader(text: string) {
  return '<div class="empty">' + icon('LoaderCircle', 25) + '<b>' + esc(text) + '</b></div>'
}
async function render() {
  const id = ++version
  const { page, path } = route
  selected.clear()
  anchor = -1
  lastResult = undefined
  sidebar()
  let list: Entry[] = [],
    html = ''
  view.inert = true
  const timer = window.setTimeout(() => {
    if (id === version && page !== 'search') view.innerHTML = loader('Loading…')
  }, 120)
  try {
    switch (page) {
      case 'home':
      case 'recent':
        recent = await invoke<Entry[]>('recent')
        list = recent
        html = (page === 'home' ? home() : '') + table('Recent files')
        break
      case 'tag':
        list = tagged(path)
        html = table(path)
        break
      case 'starred':
        list = stars
        html = table('Starred')
        break
      case 'browse':
        list = await invoke<Entry[]>('list', { path, hidden })
        html = browseHead(path) + table(leaf(path))
        break
      case 'search': {
        const result = await invoke<Result>('search', { query: path })
        if (id !== version) return
        lastResult = result
        list = result.entries
        html = table('Search results')
        break
      }
      case 'storage': {
        if (status.scanning && !homeUsage) {
          html =
            '<div class="heading"><h1>Storage</h1><div id="scan"></div></div>' +
            loader('Scanning ' + root() + '…')
          break
        }
        const u =
          (!path || isScan(path)) && homeUsage ? homeUsage : await invoke<Usage>('storage', { path })
        if (id !== version) return
        usage = u
        html = !u.path
          ? '<div class="heading"><h1>Storage</h1><div id="scan"></div></div>' +
            (status.scanning
              ? loader('Indexing ' + root() + '…')
              : '<div class="empty">Scan a drive to see its storage map.</div>')
          : storage(u)
        break
      }
    }
    if (id !== version) return
    view.className = page === 'search' ? 'results' : page
    view.innerHTML = html
    entries = list
    renderTable()
    updateIndex()
    foot()
    if ($('.crumbs')) $('.crumbs').scrollLeft = $('.crumbs').scrollWidth
    if (
      shellFolder &&
      shellFolder === path &&
      page === 'browse' &&
      places.folders.some((f) => f.name === 'Downloads' && f.path.toLowerCase() === path.toLowerCase())
    ) {
      const now = Date.now() / 1000
      const fresh = shown.filter(
        (f) =>
          !f.dir &&
          !/\.(crdownload|part|tmp|download)$/i.test(f.name) &&
          now - f.modified >= 0 &&
          now - f.modified < 120,
      )
      if (fresh.length === 1) focusPath = fresh[0].path
    }
    shellFolder = ''
    if (focusPath) {
      const i = shown.findIndex((e) => e.path.toLowerCase() === focusPath.toLowerCase())
      focusPath = ''
      if (i >= 0) select(i, false, false, true)
      else toast('Item not visible. Check hidden items or rescan the drive.')
    }
  } catch (e) {
    if (id === version) {
      view.innerHTML =
        '<div class="empty">' +
        icon('Info', 25) +
        '<b>' +
        esc(e) +
        '</b>' +
        btn('back', 'ArrowLeft', 'Go back', 'line', 'Go back') +
        '</div>'
      $('footer').textContent = ''
    }
  } finally {
    if (id === version) view.inert = false
    clearTimeout(timer)
  }
}
function go(page: Page, path = '', travel = false) {
  closeViewer()
  clearTimeout(searchTimer)
  if (!travel) {
    if (page === 'search' && route.page === 'search') history[cursor] = { page, path }
    else if (page !== route.page || route.path !== path) {
      history.splice(cursor + 1)
      history.push({ page, path })
      cursor++
    }
  }
  route = history[cursor]
  filter = ''
  restoreSort()
  if (page !== 'search' || q.value.trim() !== path) q.value = page === 'search' ? path : ''
  if (page !== 'search') q.blur()
  void render()
}
function travel(by: number) {
  if (history[cursor + by]) {
    cursor += by
    go(history[cursor].page, history[cursor].path, true)
  }
}
function query() {
  clearTimeout(searchTimer)
  version++
  lastResult = undefined
  $('.search').classList.toggle('filled', !!q.value)
  if (!q.value.trim()) {
    if (route.page === 'search') travel(-1)
    else if (view.inert) void render()
    return
  }
  searchTimer = window.setTimeout(() => go('search', q.value.trim()), 24)
}
q.addEventListener('input', query)
function select(i: number, ctrl = false, shift = false, scroll = false) {
  if (!shown[i]) return
  if (!ctrl) selected.clear()
  if (shift && anchor !== -1) {
    for (let j = Math.min(i, anchor); j <= Math.max(i, anchor); j++) selected.add(shown[j].path)
  } else {
    const p = shown[i].path
    if (selected.has(p)) selected.delete(p)
    else selected.add(p)
    anchor = i
  }
  if (scroll) {
    const host = $('#rows'),
      n = grid ? Math.max(1, Math.floor(host.clientWidth / 144)) : 1,
      h = grid ? 126 : 50
    const top = itemTop[i] ?? Math.floor(i / n) * h
    if (top < host.scrollTop) host.scrollTop = top
    if (top + h > host.scrollTop + host.clientHeight) host.scrollTop = top + h - host.clientHeight
  }
  paintSelection()
}
function paintSelection() {
  document
    .querySelectorAll<HTMLElement>('[data-i]')
    .forEach((el) => el.classList.toggle('active', selected.has(shown[+el.dataset.i!]?.path)))
  foot()
}
async function open(e?: Entry) {
  if (!e) return
  if (isVault(e)) {
    await vault(e)
    return
  }
  if (e.dir) go('browse', e.path)
  else await invoke('open_path', { path: e.path })
}
function toggleStar(e: Entry) {
  stars = starred(e.path) ? stars.filter((x) => x.path !== e.path) : [e, ...stars]
  save('stars', JSON.stringify(stars))
  if (route.page === 'starred') void render()
  else {
    if ($('#rows')) rows()
    $('[data-act=starFolder]')?.classList.toggle('active', starred(route.path))
  }
}
function pop(html: string, x: number, y: number) {
  menu.innerHTML = html
  menu.hidden = false
  menu.style.left = Math.max(6, Math.min(x, innerWidth - menu.offsetWidth - 8)) + 'px'
  menu.style.top = Math.max(6, Math.min(y, innerHeight - menu.offsetHeight - 8)) + 'px'
}
const option = (a: string, g: Glyph, t: string, arg = '', off = false) => btn(a, g, t, '', t, arg, off)
function context(i: number, x: number, y: number) {
  if (!shown[i]) return
  if (!selected.has(shown[i].path)) select(i)
  const one = selected.size === 1,
    f = shown[i]
  pop(
    (one
      ? option('open', 'FolderOpen', 'Open') +
        (!f.dir && !isVault(f) ? option('openWith', 'ExternalLink', 'Open with…') : '') +
        option('peek', 'Eye', 'Quick Look    Space') +
        (convertible(f) ? option('convert', 'RefreshCw', 'Convert to…') : '') +
        (imageFile(f) ? option('compress', 'Image', 'Compress image…') : '') +
        option('custom', 'Palette', f.dir ? 'Customize folder' : 'Labels and tags') +
        (f.dir
          ? option('vault', 'LockKeyhole', 'Lock folder…')
          : isVault(f)
            ? option('vault', 'Unlock', 'Open vault…') +
              option('restoreVault', 'FolderOpen', 'Restore permanently…')
            : '') +
        option('locate', 'FolderSearch', 'Open location', f.path) +
        (f.dir && !isSystemFav(f.path)
          ? option('pin', 'Pin', isPinned(f.path) ? 'Unpin from Favorites' : 'Pin to Favorites')
          : '') +
        option('star', 'Star', starred(f.path) ? 'Remove star' : 'Add to Starred') +
        '<hr>'
      : '') +
      option('zip', 'Archive', 'Compress to ZIP…') +
      option('copy', 'Copy', 'Copy') +
      option('cut', 'Scissors', 'Cut') +
      (one
        ? option('rename', 'Pencil', 'Rename') +
          option('reveal', 'ExternalLink', 'Show in Windows Explorer')
        : '') +
      '<hr>' +
      option('trash', 'Trash2', 'Move to Recycle Bin'),
    x,
    y,
  )
}
function dialog(title: string, body: string, yes = 'Done', value?: string): Promise<string | null> {
  return new Promise((resolve) => {
    modal.innerHTML =
      '<form method="dialog"><h2>' +
      esc(title) +
      '</h2>' +
      body +
      (value !== undefined ? '<input autocomplete="off" required value="' + esc(value) + '">' : '') +
      '<div class="commands">' +
      (yes === 'Done' ? '' : '<button type="button" data-act="cancel" class="line">Cancel</button>') +
      '<button class="primary" value="yes">' +
      esc(yes) +
      '</button></div></form>'
    modal.returnValue = ''
    modal.onclose = () =>
      resolve(modal.returnValue === 'yes' ? modal.querySelector('input')?.value || 'yes' : null)
    modal.showModal()
    modal.querySelector('input')?.select()
  })
}
let pendingScan = false,
  refreshPending = false
async function scan(path: string) {
  if (status.scanning || pendingScan) return
  pendingScan = true
  try {
    status = await invoke<Status>('scan', { root: path })
    updateIndex()
    if (route.page === 'storage') {
      history[cursor] = route = { page: 'storage', path: '' }
      view.innerHTML =
        '<div class="heading"><h1>Storage</h1><div id="scan"></div></div>' +
        loader('Scanning ' + esc(path) + '…')
      updateIndex()
    }
  } finally {
    pendingScan = false
  }
}
let polling = false,
  loaded = false
async function poll() {
  if (polling || pendingScan) return
  polling = true
  try {
    const next = await invoke<Status>('status')
    if (pendingScan) return
    const done =
      !next.loading && !next.scanning && (!loaded || status.scanning || next.root !== status.root)
    status = next
    updateIndex()
    if (done) {
      loaded = true
      if (!status.root) {
        await scan('C:\\')
        return
      }
      homeUsage = await invoke<Usage>('storage', { path: '' })
      if ($('#summary')) $('#summary').innerHTML = overview()
      if (route.page === 'storage' || route.page === 'search') void render()
      if (refreshPending || (status.cached && read('startup') === 'yes')) {
        refreshPending = false
        await scan(root())
      }
      if (!status.cached && !status.scanning)
        toast(
          'Scan complete · ' +
            fmt(status.indexed) +
            ' items in ' +
            (status.elapsedMs / 1000).toFixed(2) +
            ' s',
        )
    }
  } catch (e) {
    toast(e)
  } finally {
    polling = false
  }
}
async function refresh() {
  const data = await invoke<Places>('places')
  places = data
  await render()
}
let writing = 0
let vaultBusy = false
const busy = () => writing > 0 || vaultBusy
async function vault(f: Entry, restore = false) {
  if (busy() || (!f.dir && !isVault(f))) return
  const credentials = await vaultPrompt(f, restore)
  if (!credentials) return
  const { passcode, master } = credentials
  if (!f.dir && !restore) {
    await browseVault(f, passcode, toast)
    return
  }
  vaultBusy = true
  const progress = document.createElement('dialog')
  progress.innerHTML =
    '<div class="empty">' +
    icon('LoaderCircle', 24) +
    '<b>' +
    (f.dir ? 'Encrypting and verifying…' : 'Restoring and verifying…') +
    '</b><p>Keep Orbit open until this finishes.</p></div>'
  progress.oncancel = (e) => e.preventDefault()
  document.body.append(progress)
  progress.showModal()
  try {
    const output = await invoke<string>(f.dir ? 'lock_folder' : 'unlock_folder', {
      path: f.path,
      passcode,
      master,
    })
    if (f.dir) {
      remap(f.path)
      syncPinned(f.path)
      stars = stars.filter((s) => s.path !== f.path && !s.path.startsWith(f.path + '\\'))
      save('stars', JSON.stringify(stars))
      clipboard = null
      history = history.filter(
        (r) => r.page !== 'search' && !r.path.toLowerCase().startsWith(f.path.toLowerCase()),
      )
      if (!history.length) history = [{ page: 'home', path: '' }]
      cursor = history.length - 1
      route = history[cursor]
    }
    const oldRoot = root()
    if (status.scanning) status = await invoke<Status>('cancel_scan')
    homeUsage = undefined
    await invoke('invalidate_index')
    focusPath = output
    go('browse', parent(output))
    toast(f.dir ? 'Vault verified and folder locked' : 'Folder unlocked')
    await scan(oldRoot.toLowerCase().startsWith(f.path.toLowerCase()) ? parent(output) : oldRoot)
  } catch (err) {
    progress.close()
    await refresh()
    await dialog('Vault operation stopped', '<p>' + esc(err) + '</p>')
  } finally {
    vaultBusy = false
    progress.close()
    progress.remove()
  }
}
async function change(command: string, args: Record<string, unknown>, message: string) {
  writing++
  try {
    await invoke(command, args)
    if (command === 'transfer') clipboard = null
    if (command === 'recycle' || command === 'rename' || (command === 'transfer' && args.cut)) {
      const paths = command === 'rename' ? [String(args.path)] : (args.paths as string[])
      for (const p of paths) {
        const dest =
          command === 'rename'
            ? parent(p) + '\\' + String(args.name)
            : command === 'transfer'
              ? String(args.destination) + '\\' + leaf(p)
              : undefined
        remap(p, dest?.replace(/\\{2,}/g, '\\'))
        syncPinned(p, dest?.replace(/\\{2,}/g, '\\'))
      }
      stars = stars.filter((e) => !paths.some((p) => e.path === p || e.path.startsWith(p + '\\')))
      save('stars', JSON.stringify(stars))
    }
    await refresh()
    toast(message)
    const affected = [args.path, args.destination, ...((args.paths as string[]) || [])].filter(
      Boolean,
    ) as string[]
    if (affected.some((p) => p.toLowerCase().startsWith(root().toLowerCase()))) {
      if (!status.scanning) await scan(root())
      else refreshPending = true
    }
  } catch (e) {
    toast(e)
  } finally {
    writing--
  }
}

async function act(action: string, arg = '', x = 0, y = 0) {
  const { page, path } = route
  const items = selectedItems(),
    f = items[0],
    paths = items.map((e) => e.path)
  switch (action) {
    case 'peek':
      if (f) await look(f)
      break
    case 'convert':
    case 'compress':
    case 'zip': {
      if (!items.length || busy()) return
      writing++
      try {
        const result = await convert(items, action)
        if (!result) break
        focusPath = result.path
        go('browse', parent(result.path))
        const saved = result.originalBytes
          ? Math.floor(100 * (1 - result.outputBytes / result.originalBytes))
          : 0
        toast(
          'Saved ' +
            leaf(result.path) +
            ' · ' +
            size(result.outputBytes) +
            (saved > 0 ? ' · ' + saved + '% smaller' : ''),
        )
        if (result.path.toLowerCase().startsWith(root().toLowerCase())) {
          if (!status.scanning) await scan(root())
          else refreshPending = true
        }
      } finally {
        writing--
      }
      break
    }
    case 'openWith':
      if (f && !f.dir) await invoke('open_with', { path: f.path })
      break
    case 'restoreVault':
      if (f && isVault(f)) await vault(f, true)
      break
    case 'encryption':
      if (await encryptionSettings()) toast('Encryption settings saved')
      break
    case 'vault':
      if (f) await vault(f)
      break
    case 'custom':
      if (f) {
        await customize(f)
        await render()
      }
      break
    case 'update':
      await updates(busy, toast, true)
      break
    case 'tag':
      go('tag', arg)
      break
    case 'back':
      travel(-1)
      break
    case 'forward':
      travel(1)
      break
    case 'refresh':
      await refresh()
      if (page === 'search' || page === 'storage') await scan(root())
      break
    case 'min':
      await win.minimize()
      break
    case 'max':
      await win.toggleMaximize()
      break
    case 'close':
      if (busy()) toast('Finish the current file operation before closing.')
      else await win.destroy()
      break
    case 'theme':
      save('theme', document.body.classList.toggle('dark') ? 'dark' : 'light')
      sidebar()
      break
    case 'storage':
    case 'home':
    case 'recent':
    case 'starred':
    case 'browse':
      go(action, arg)
      break
    case 'drill':
      go('storage', arg)
      break
    case 'user':
      go('browse', places.folders.find((f) => f.name === 'Home')?.path || root())
      break
    case 'up':
      if (page === 'browse') go('browse', parent(path))
      break
    case 'address': {
      const address = await dialog('Go to folder', '', 'Go', page === 'browse' ? path : root())
      if (address)
        go(
          'browse',
          address
            .trim()
            .replaceAll('/', '\\')
            .replace(/^([a-z]:)$/i, '$1\\'),
        )
      break
    }
    case 'stop':
      refreshPending = false
      status = await invoke<Status>('cancel_scan')
      loaded = true
      await render()
      toast('Scan stopped')
      break
    case 'scan':
      await scan(arg || root())
      break
    case 'scanMenu':
      pop(
        '<h4>Scan location</h4>' +
          places.drives.map((d) => option('scan', 'HardDrive', d.name, d.path)).join('') +
          '<hr>' +
          option('scanFolder', 'FolderSearch', 'Choose folder…'),
        x,
        y,
      )
      break
    case 'scanFolder': {
      const input = await dialog(
        'Scan a folder',
        '<p>Enter a full folder path. This replaces the current search index.</p>',
        'Scan',
        root(),
      )
      if (input) await scan(input)
      break
    }
    case 'analyze':
      if (path.toLowerCase().startsWith(root().toLowerCase().replace(/\\$/, '') + '\\') || isScan(path))
        go('storage', path)
      else if (!status.scanning) {
        await scan(path)
        go('storage')
      } else toast('Wait for the current scan to finish')
      break
    case 'clear':
      q.value = ''
      query()
      break
    case 'syntax':
      pop(
        '<h4>Search filters</h4>' +
          [
            ['type:folder', 'Folder', 'Folders'],
            ['type:image', 'Image', 'Images'],
            ['type:video', 'Film', 'Videos'],
            ['type:document', 'FileText', 'Documents'],
            ['newer:7d', 'Clock3', 'Modified this week'],
            ['ext:pdf', 'File', 'PDF files'],
            ['size:>1gb', 'Database', 'Larger than 1 GB'],
          ]
            .map(([v, g, n]) => option('add', g as Glyph, n, v))
            .join('') +
          '<hr>' +
          option('help', 'Info', 'Search tips'),
        x,
        y,
      )
      break
    case 'add':
      if (arg.startsWith('type:')) q.value = q.value.replace(/(^|\s)type:\S+/gi, ' ')
      q.value = (q.value.trim() + ' ' + arg + ' ').trimStart()
      q.focus()
      query()
      break
    case 'help':
      await dialog(
        'Search tips',
        '<p>Searches filenames in ' +
          esc(root()) +
          '. Combine words in any order. If nothing matches, Orbit checks for similar spellings.</p><p><code>report ext:pdf,docx</code></p><p><code>type:video size:>500mb</code></p><p><code>type:folder photos</code></p><p><code>in:downloads newer:7d</code></p><p>Press Ctrl+L to enter a folder path.</p>',
      )
      break
    case 'filters': {
      const current = page === 'search' ? path.match(/(?:^|\s)type:(\S+)/i)?.[1] || '' : filter
      pop(
        [
          '',
          'Folders',
          'Documents',
          'Images',
          'Videos',
          'Audio',
          'Archives',
          'Applications',
          'Code',
          'Data',
          'Games',
          'Other',
        ]
          .map((t) =>
            option(
              'filter',
              current.toLowerCase() ===
                (page === 'search' && t === 'Folders' ? 'folder' : t.toLowerCase())
                ? 'Check'
                : 'List',
              t || 'All items',
              t,
            ),
          )
          .join(''),
        x,
        y,
      )
      break
    }
    case 'filter':
      if (page === 'search') {
        const queryText = path.replace(/(^|\s)type:\S+/gi, ' ').trim()
        const value = (
          queryText +
          ' ' +
          (arg ? 'type:' + (arg === 'Folders' ? 'folder' : arg.toLowerCase()) : '')
        ).trim()
        if (value) go('search', value)
        else travel(-1)
        break
      }
      filter = arg
      selected.clear()
      anchor = -1
      renderTable()
      break
    case 'map-drive':
      await invoke('map_drive')
      await refresh()
      break
    case 'ordering':
      pop(
        '<h4>Sort by</h4>' +
          Object.entries(sortLabels())
            .map(([key, label]) => option('sort', sort === key ? 'Check' : 'List', label, key))
            .join('') +
          '<hr>' +
          option('direction', sort && asc ? 'Check' : 'ArrowUp', 'Ascending', 'asc') +
          option('direction', sort && !asc ? 'Check' : 'ArrowDown', 'Descending', 'desc') +
          option('direction', !sort ? 'Check' : 'RefreshCw', 'Default order', 'reset'),
        x,
        y,
      )
      break
    case 'direction':
    case 'sort':
      if (action === 'direction') {
        sort = arg === 'reset' ? '' : sort || 'name'
        asc = arg !== 'desc'
      } else {
        asc = sort === arg ? !asc : arg === 'name' || arg === 'path'
        sort = arg
      }
      save('sort-' + page, sort + '/' + (asc ? 'asc' : 'desc'))
      renderTable()
      anchor = shown.findIndex((e) => selected.has(e.path))
      break
    case 'list':
    case 'grid':
      grid = action === 'grid'
      save('grid', grid ? 'yes' : 'no')
      renderTable()
      break
    case 'largest':
    case 'folders':
      mode = action
      void render()
      break
    case 'more':
      context(+arg, x, y)
      break
    case 'locate':
      focusPath = arg
      go('browse', parent(arg))
      break
    case 'open':
      await open(f)
      break
    case 'reveal':
      if (f) await invoke('reveal', { path: f.path })
      break
    case 'star':
      if (f) toggleStar(f)
      break
    case 'pin':
      if (f?.dir) {
        if (isPinned(f.path)) unpinFolder(f.path)
        else pinFolders([f])
      }
      break
    case 'unpin':
      if (arg) unpinFolder(arg)
      break
    case 'starFolder':
      toggleStar({ path, name: leaf(path), dir: true, size: 0, modified: 0 })
      break
    case 'copy':
    case 'cut':
      if (f) {
        clipboard = { paths, cut: action === 'cut' }
        toast(paths.length + ' selected · Ctrl+V to ' + (clipboard.cut ? 'move' : 'copy') + ' in Orbit')
        tools()
      }
      break
    case 'paste':
      if (clipboard && page === 'browse')
        await change('transfer', { ...clipboard, destination: path }, clipboard.cut ? 'Moved' : 'Copied')
      break
    case 'mkdir':
    case 'rename': {
      if (action === 'mkdir' ? page !== 'browse' : items.length !== 1) break
      const create = action === 'mkdir'
      const name = await dialog(
        create ? 'New folder' : 'Rename',
        '',
        'Save',
        create ? 'New folder' : f.name,
      )
      if (name && (create || name !== f.name))
        await change(
          action,
          { path: create ? path : f.path, name },
          create ? 'Folder created' : 'Renamed',
        )
      break
    }
    case 'trash':
      if (
        f &&
        (await dialog(
          'Move to Recycle Bin?',
          '<p>' + esc(items.length === 1 ? f.path : items.length + ' selected items') + '</p>',
          'Move to Recycle Bin',
        ))
      )
        await change('recycle', { paths }, 'Moved to Recycle Bin')
      break
    case 'integration': {
      const enabled = arg === 'enable'
      await invoke('set_integration', { enabled })
      toast(enabled ? 'Orbit now opens folders and drives' : 'Previous Windows settings restored')
      break
    }
    case 'settings': {
      const status = await invoke<string>('integration_status')
      const enabled = status === 'on'
      const off = status === 'off'
      await dialog(
        'Settings',
        '<p>Windows integration</p><button type="button" class="association" data-act="integration" data-arg="' +
          (off ? 'enable' : 'restore') +
          '" role="switch" aria-checked="' +
          enabled +
          '"><span>Make Orbit my default file manager</span><i></i></button>' +
          '<div class="setting-note">' +
          (off
            ? 'Open folders, drives and Win + E in Orbit for this account.'
            : enabled
              ? 'Folders, drives and Win + E open in Orbit. Turn off to restore your previous settings.'
              : 'Windows settings changed. Click to restore the previous defaults.') +
          '</div><hr>' +
          option('encryption', 'LockKeyhole', 'Passcodes & encryption…') +
          '<p>Folder view</p>' +
          option('hidden', hidden ? 'Check' : 'Square', 'Show hidden items') +
          '<p>Startup</p>' +
          option(
            'startup',
            read('startup') === 'yes' ? 'Check' : 'Square',
            'Rescan the last location on launch',
          ) +
          '<hr><p>Orbit ' +
          esc(await getVersion()) +
          '</p>' +
          option('update', 'RefreshCw', 'Check for updates') +
          option('help', 'Info', 'Search tips') +
          option('info', 'Database', 'Index details'),
      )
      break
    }
    case 'hidden':
      hidden = !hidden
      save('hidden', hidden ? 'yes' : 'no')
      modal.close()
      void render()
      break
    case 'startup':
      save('startup', read('startup') === 'yes' ? 'no' : 'yes')
      modal.close()
      break
    case 'info':
    case 'details':
      modal.close()
      await dialog(
        'Search index',
        '<p>' +
          esc(status.scanning ? 'Scanning ' : status.cached ? 'Saved snapshot of ' : 'Last scan of ') +
          esc(root()) +
          '</p><p>' +
          fmt(status.indexed) +
          ' items · ' +
          (status.elapsedMs / 1000).toFixed(2) +
          ' seconds · ' +
          fmt(status.skipped) +
          ' skipped</p><p>Junctions, symbolic links and unreadable items are skipped. File sizes are logical sizes. Shared data, compression and inaccessible folders can make totals differ from Windows.</p><p>Scan again to pick up external changes. The index is stored locally in %LOCALAPPDATA%\\Orbit.</p>',
      )
      break
    case 'cancel':
      modal.close()
      break
  }
}
const run = (a: string, arg?: string, x?: number, y?: number) => act(a, arg, x, y).catch(toast)
document.addEventListener('click', (e) => {
  const t = e.target as HTMLElement
  menu.hidden = true
  const button = t.closest<HTMLElement>('[data-act]')
  if (button) {
    const r = button.getBoundingClientRect()
    const a = button.dataset.act!
    if (button.closest('dialog') && a !== 'cancel') modal.close()
    void run(a, button.dataset.arg, r.left, r.bottom + 5)
    return
  }
  const row = t.closest<HTMLElement>('[data-i]')
  if (row) {
    select(+row.dataset.i!, e.ctrlKey, e.shiftKey)
    q.blur()
  } else if (t.closest('#rows')) {
    selected.clear()
    paintSelection()
  }
})
document.addEventListener('dblclick', (e) => {
  const t = e.target as HTMLElement
  if (t.closest('button')) return
  const row = t.closest<HTMLElement>('[data-i]')
  if (row) void open(shown[+row.dataset.i!]).catch(toast)
})
document.addEventListener('contextmenu', (e) => {
  const target = e.target as HTMLElement
  if (target.tagName === 'INPUT') return
  e.preventDefault()
  const row = target.closest<HTMLElement>('[data-i]')
  const fav = target.closest<HTMLElement>('.favs .pinned')
  if (row) context(+row.dataset.i!, e.clientX, e.clientY)
  else if (fav?.dataset.arg)
    pop(
      option('unpin', 'Pin', 'Unpin from Favorites', fav.dataset.arg) +
        option('locate', 'FolderSearch', 'Open location', fav.dataset.arg),
      e.clientX,
      e.clientY,
    )
  else if (route.page === 'browse')
    pop(
      option('mkdir', 'FolderPlus', 'New folder') +
        option('paste', 'ClipboardPaste', 'Paste', '', !clipboard) +
        option('refresh', 'RefreshCw', 'Refresh'),
      e.clientX,
      e.clientY,
    )
})
document.addEventListener('keydown', (e) => {
  if (viewing()) {
    if (e.key === ' ' || e.key === 'Escape') {
      e.preventDefault()
      dismiss()
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault()
      const i = anchor + (e.key === 'ArrowRight' ? 1 : -1)
      if (shown[i]) {
        select(i, false, false, true)
        void look(shown[i])
      }
    }
    return
  }
  if (document.querySelector('dialog[open]')) return
  const k = e.key.toLowerCase(),
    ctrl = e.ctrlKey
  if (ctrl && k === 'w') {
    e.preventDefault()
    void run('close')
    return
  }
  if (k === 'escape') {
    if (!menu.hidden) menu.hidden = true
    else if (q.value) void run('clear')
    else {
      q.blur()
      selected.clear()
      paintSelection()
    }
    return
  }
  if (ctrl && (k === 'k' || k === 'f')) {
    e.preventDefault()
    q.focus()
    q.select()
    return
  }
  if (ctrl && k === 'l') {
    e.preventDefault()
    void run('address')
    return
  }
  if (e.altKey && k.startsWith('arrow')) {
    e.preventDefault()
    void run(k === 'arrowleft' ? 'back' : k === 'arrowright' ? 'forward' : 'up')
    return
  }
  if (k === 'f5') {
    e.preventDefault()
    void run('refresh')
    return
  }
  if (e.target === q) {
    if (route.page !== 'search' || q.value.trim() !== route.path || !lastResult) return
    if (k === 'arrowdown' && shown.length) {
      q.blur()
      select(0, false, false, true)
    }
    if (k === 'enter' && route.page === 'search' && route.path === q.value.trim())
      void open(shown[0]).catch(toast)
    return
  }
  if (!$('#rows') || view.inert) return
  const step = grid ? Math.max(1, Math.floor($('#rows').clientWidth / 144)) : 1
  if (k === ' ' && selected.size) {
    e.preventDefault()
    if (!e.repeat) void run('peek')
    return
  }
  if (
    !ctrl &&
    !e.altKey &&
    !e.metaKey &&
    !e.isComposing &&
    e.key.length === 1 &&
    k !== ' ' &&
    shown.length &&
    menu.hidden
  ) {
    e.preventDefault()
    const now = performance.now()
    if (now - typedAt > 850) typed = ''
    typedAt = now
    const extend = typed !== '' && typed !== k
    typed = extend ? typed + k : k
    const jump = (prefix: string, start: number) => {
      for (let j = 0; j < shown.length; j++) {
        const i = (start + j) % shown.length
        if (shown[i].name.toLowerCase().startsWith(prefix)) {
          select(i, false, false, true)
          return true
        }
      }
      return false
    }
    if (!jump(typed, Math.max(0, anchor + (extend ? 0 : 1))) && extend) {
      typed = k
      jump(k, anchor + 1)
    }
    return
  }
  const commands: Record<string, string> = {
    f2: 'rename',
    delete: 'trash',
    enter: 'open',
    backspace: 'up',
  }
  if (ctrl && k === 'a') {
    e.preventDefault()
    selected = new Set(shown.map((x) => x.path))
    paintSelection()
    return
  }
  const action = ctrl
    ? ({ x: 'cut', c: 'copy', v: 'paste', n: e.shiftKey ? 'mkdir' : '' } as Record<string, string>)[k]
    : commands[k]
  if (k === 'enter' && e.target instanceof HTMLButtonElement && !selected.size) return
  if (action) {
    e.preventDefault()
    void run(action)
  } else if (k.startsWith('arrow')) {
    e.preventDefault()
    const change = k === 'arrowdown' ? step : k === 'arrowup' ? -step : k === 'arrowleft' ? -1 : 1
    select(
      Math.max(0, Math.min(shown.length - 1, anchor === -1 ? 0 : anchor + change)),
      false,
      e.shiftKey,
      true,
    )
  }
})
window.addEventListener('blur', () => (menu.hidden = true))
new ResizeObserver(() => {
  if ($('#rows')) rows()
}).observe(view)
window.addEventListener('mouseup', (e) => {
  if (e.button === 3 || e.button === 4) travel(e.button === 3 ? -1 : 1)
})
type Launch = { folder: string; select: string }
function launchPath(target: Launch) {
  focusPath = target.select
  shellFolder = target.select ? '' : target.folder
  return target.folder
}
async function init() {
  view.innerHTML = loader('Opening Orbit…')
  // Install the listener before draining the queue so no early shell launch is lost.
  await listen('orbit-navigate', async () => {
    const target = await invoke<Launch | null>('take_destination')
    if (target === null || vaultBusy) return
    if (viewing()) dismiss()
    if (modal.open) modal.close()
    menu.hidden = true
    go(target.folder ? 'browse' : 'home', launchPath(target))
  })
  const initial = await invoke<Launch | null>('take_destination')
  if (initial?.folder) {
    route = { page: 'browse', path: launchPath(initial) }
    history.push(route)
    cursor++
  }
  restoreSort()
  await win.onCloseRequested((e) => {
    if (busy()) {
      e.preventDefault()
      toast('Finish the current file operation before closing.')
    }
  })
  await dragAndDrop(
    (i) => shown[i],
    (i) => {
      if (!shown[i]) return []
      if (!selected.has(shown[i].path)) select(i)
      return selectedItems().map((x) => x.path)
    },
    () => (route.page === 'browse' ? route.path : ''),
    (paths, destination, cut) =>
      change('transfer', { paths, destination, cut }, cut ? 'Moved' : 'Copied'),
    toast,
    async (paths) => pinFolders(await invoke<Entry[]>('inspect_dirs', { paths })),
  )
  await Promise.all([refresh(), poll()])
  window.setTimeout(() => void updates(busy, toast), 20000)
  window.setInterval(() => void updates(busy, toast), 3600000)
  setInterval(() => {
    if (status.scanning || status.loading || !loaded) void poll()
  }, 360)
}
void init().catch(toast)
