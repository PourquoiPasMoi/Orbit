import {
  LockKeyhole,
  Unlock,
  Eye,
  Palette,
  Tag,
  House,
  Star,
  Clock3,
  HardDrive,
  ChartPie,
  Monitor,
  Download,
  Folder,
  FileText,
  Image,
  Music,
  Film,
  Pin,
  Plus,
  Settings2,
  Settings,
  CircleCheck,
  ChevronRight,
  ChevronDown,
  ArrowRight,
  ArrowLeft,
  ArrowUp,
  ArrowDown,
  RefreshCw,
  Minus,
  Square,
  X,
  Search,
  ScanLine,
  SlidersHorizontal,
  List,
  LayoutGrid,
  Ellipsis,
  FolderPlus,
  Copy,
  Scissors,
  ClipboardPaste,
  Trash2,
  Pencil,
  FolderOpen,
  Info,
  Check,
  PanelLeft,
  Boxes,
  Database,
  LoaderCircle,
  ExternalLink,
  Sun,
  Moon,
  Archive,
  FileCode2,
  File,
  UserRound,
  ArrowUpRight,
  FolderSearch,
  CopyPlus,
  type IconNode,
} from 'lucide'
export const icons = {
  LockKeyhole,
  Unlock,
  Eye,
  Palette,
  Tag,
  House,
  Star,
  Clock3,
  HardDrive,
  ChartPie,
  Monitor,
  Download,
  Folder,
  FileText,
  Image,
  Music,
  Film,
  Pin,
  Plus,
  Settings2,
  Settings,
  CircleCheck,
  ChevronRight,
  ChevronDown,
  ArrowRight,
  ArrowLeft,
  ArrowUp,
  ArrowDown,
  RefreshCw,
  Minus,
  Square,
  X,
  Search,
  ScanLine,
  SlidersHorizontal,
  List,
  LayoutGrid,
  Ellipsis,
  FolderPlus,
  Copy,
  Scissors,
  ClipboardPaste,
  Trash2,
  Pencil,
  FolderOpen,
  Info,
  Check,
  PanelLeft,
  Boxes,
  Database,
  LoaderCircle,
  ExternalLink,
  Sun,
  Moon,
  Archive,
  FileCode2,
  File,
  UserRound,
  ArrowUpRight,
  FolderSearch,
  CopyPlus,
}
export type Glyph = keyof typeof icons
export type Entry = { name: string; path: string; dir: boolean; size: number; modified: number }
export type Drive = { name: string; path: string; total: number; free: number }
export type Places = { drives: Drive[]; folders: Entry[] }
export type Status = {
  root: string
  scanning: boolean
  indexed: number
  files: number
  folders: number
  bytes: number
  skipped: number
  elapsedMs: number
  cached: boolean
  loading: boolean
  error?: string
}
export type Result = { entries: Entry[]; total: number; elapsedMs: number; fallback: boolean }
export type Segment = { name: string; bytes: number; files: number }
export type Child = Segment & { path: string; dir: boolean }
export type Usage = {
  path: string
  totalBytes: number
  files: number
  folders: number
  categories: Segment[]
  children: Child[]
  largest: Entry[]
}

export const esc = (s: unknown) =>
  String(s ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;')
export const fmt = (n: number) => n.toLocaleString('en-US')
export function size(value: number, digits = 1) {
  if (!value) return '0 B'
  const unit = Math.min(Math.floor(Math.log(value) / Math.log(1024)), 5)
  return (
    +(value / 1024 ** unit).toFixed(unit ? digits : 0) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB', 'PB'][unit]
  )
}
export const parent = (s: string) => s.slice(0, Math.max(3, s.replace(/\\$/, '').lastIndexOf('\\')))
export const leaf = (s: string) => s.split('\\').pop() || s
export function icon(name: Glyph, n = 18) {
  const nodes: IconNode = icons[name] || File
  return (
    '<svg aria-hidden="true" class="ico ' +
    name +
    '" width="' +
    n +
    '" height="' +
    n +
    '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' +
    nodes
      .map(
        ([tag, a]) =>
          '<' +
          tag +
          ' ' +
          Object.entries(a)
            .map(([k, v]) => k + '="' + v + '"')
            .join(' ') +
          '/>',
      )
      .join('') +
    '</svg>'
  )
}
export function btn(
  action: string,
  glyph: Glyph,
  title: string,
  cls = '',
  label = '',
  arg = '',
  disabled = false,
) {
  return (
    '<button data-act="' +
    action +
    '" data-arg="' +
    esc(arg) +
    '" aria-label="' +
    esc(title) +
    '" title="' +
    esc(title) +
    '" class="' +
    cls +
    '" ' +
    (disabled ? 'disabled' : '') +
    '>' +
    icon(glyph) +
    (label ? '<span>' + esc(label) + '</span>' : '') +
    '</button>'
  )
}
export const shortcuts: Record<string, [Glyph, string]> = {
  Desktop: ['Monitor', '#408bfa'],
  Downloads: ['Download', '#20b7a5'],
  Documents: ['FileText', '#8971ed'],
  Pictures: ['Image', '#ff9860'],
  Music: ['Music', '#f071a1'],
  Videos: ['Film', '#559fea'],
  Home: ['UserRound', '#5287fa'],
}
export function folder(name: string, mini = false) {
  const [sym, color] = shortcuts[name] || ['Folder', '#519cfb']
  return (
    '<div class="folder-art ' +
    (mini ? 'mini' : '') +
    '" style="--tone:' +
    color +
    '"><i></i><b></b><div>' +
    (mini ? '' : icon(sym, 22)) +
    '</div></div>'
  )
}
export function kind(f: Entry) {
  const e = f.name.includes('.') ? f.name.toLowerCase().split('.').pop()! : ''
  if (f.dir) return 'Folders'
  if (/^(png|jpg|jpeg|svg|bmp|gif|webp|heic|tif|tiff|avif|ico|raw)$/.test(e)) return 'Images'
  if (/^(mp4|webm|mkv|avi|mov|wmv|m4v)$/.test(e)) return 'Videos'
  if (/^(wav|mp3|aac|flac|ogg|m4a|wma)$/.test(e)) return 'Audio'
  if (/^(docx?|rtf|pdf|txt|xlsx?|csv|pptx?|md|odt)$/.test(e)) return 'Documents'
  if (/^(zip|rar|tar|gz|7z|bz2|xz|iso)$/.test(e)) return 'Archives'
  if (/^(exe|dll|msi|msix|sys)$/.test(e)) return 'Applications'
  if (/^(rs|js|ts|tsx|jsx|py|html|css|json|toml|yaml|yml|c|cpp|h|go|java)$/.test(e)) return 'Code'
  if (/^(vpk|pak|ucas|utoc|uasset|upk|bsa|ba2|rpf|wad|pck)$/.test(e)) return 'Games'
  if (/^(bin|dat|vhd|vhdx|vmdk|img|db|sqlite|sqlite3|bak|mdf|gguf|safetensors|parquet|dmp)$/.test(e))
    return 'Data'
  return 'Other'
}
const styles: Record<string, [Glyph, string]> = {
  Images: ['Image', '#9263ee'],
  Videos: ['Film', '#ed6890'],
  Audio: ['Music', '#ef8269'],
  Documents: ['FileText', '#4286e9'],
  Archives: ['Archive', '#da9737'],
  Applications: ['Boxes', '#4d7fea'],
  Games: ['Boxes', '#9163de'],
  Code: ['FileCode2', '#65769a'],
  Data: ['Database', '#39aab4'],
  Other: ['File', '#8793aa'],
}
export function art(f: Entry) {
  if (f.dir) return folder('', true)
  const ext = f.name.includes('.') ? f.name.split('.').pop()!.toUpperCase() : ''
  let [sym, color] = styles[kind(f)]
  if (ext === 'PDF') color = '#f0525a'
  if (/^(XLSX?|CSV)$/.test(ext)) color = '#1ba67a'
  if (/^(EXE|MSI)$/.test(ext)) {
    sym = 'Boxes'
    color = '#4d7fea'
  }
  if (/^(JS|TS|HTML|JSON|CSS|RS|PY)$/.test(ext)) {
    sym = 'FileCode2'
    color = '#65769a'
  }
  return (
    '<div class="doc-art" style="--tone:' +
    color +
    '">' +
    (ext && kind(f) === 'Documents' ? '<b>' + esc(ext.slice(0, 4)) + '</b>' : icon(sym, 15)) +
    '</div>'
  )
}

export const palette = [
  '#417bfa',
  '#9268f5',
  '#20beaa',
  '#ffab55',
  '#f36f93',
  '#80baee',
  '#9cabc2',
  '#776ed5',
  '#3db5db',
  '#ffc267',
]
export function donut(parts: Segment[], percent: number) {
  const total = parts.reduce((s, p) => s + p.bytes, 0) || 1
  let off = 0
  const arcs = parts
    .map((p, i) => {
      const length = (p.bytes * 100) / total
      const s =
        '<circle cx="60" cy="60" r="50" pathLength="100" stroke="' +
        (p.name === 'Free' ? 'var(--track)' : palette[i % 10]) +
        '" stroke-dasharray="' +
        Math.max(0, length - 0.65) +
        ' 100" stroke-dashoffset="' +
        -off +
        '"/>'
      off += length
      return s
    })
    .join('')
  return (
    '<div class="ring"><svg viewBox="0 0 120 120" fill="none" stroke-width="15"><circle cx="60" cy="60" r="50" stroke="var(--track)"/>' +
    arcs +
    '</svg><div><strong>' +
    percent +
    '<small>%</small></strong><span>Used</span></div></div>'
  )
}
export function mosaic(children: Child[]) {
  const nodes = children
    .filter((x) => x.bytes > 0)
    .slice(0, 32)
    .map((x, i) => ({ ...x, i }))
  function split(xs: typeof nodes, w: number, h: number): string {
    const sum = xs.reduce((s, p) => s + p.bytes, 0)
    if (!sum) return ''
    if (xs.length === 1) {
      const x = xs[0]
      return (
        '<button class="block" style="background:' +
        palette[x.i % 10] +
        '" data-act="' +
        (x.dir ? 'drill' : 'locate') +
        '" data-arg="' +
        esc(x.path) +
        '" title="' +
        esc(x.path) +
        ' · ' +
        size(x.bytes) +
        '"><b>' +
        esc(x.name) +
        '</b><span>' +
        size(x.bytes) +
        '</span></button>'
      )
    }
    let left = 0,
      k = 0
    while (k < xs.length - 1 && left < sum / 2) left += xs[k++].bytes
    const ratio = left / sum,
      horizontal = w >= h
    const unit = horizontal ? 'width' : 'height'
    return (
      '<div class="split" style="flex-direction:' +
      (horizontal ? 'row' : 'column') +
      '">' +
      [ratio, 1 - ratio]
        .map(
          (p, i) =>
            '<div style="' +
            unit +
            ':' +
            p * 100 +
            '%">' +
            split(i ? xs.slice(k) : xs.slice(0, k), horizontal ? w * p : w, horizontal ? h : h * p) +
            '</div>',
        )
        .join('') +
      '</div>'
    )
  }
  return split(nodes, 800, 280)
}
