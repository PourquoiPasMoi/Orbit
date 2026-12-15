import { invoke } from '@tauri-apps/api/core'
import { esc, size, type Entry } from './ui'
import { promptForm } from './organize'
import { progressPanel } from './updates'
import { encodeText, parseForExport, renderPages } from './exportPages'
import { officeType } from './office'

export const imageFile = (f: Entry) => !f.dir && /\.(png|jpe?g|webp|bmp|gif|ico)$/i.test(f.name)
export const convertible = (f: Entry) => !f.dir && (imageFile(f) || officeType(f.name))
export type Output = { path: string; originalBytes: number; outputBytes: number }
const select = (label: string, key: string, options: string[][]) =>
  '<label>' +
  label +
  '<select name="' +
  key +
  '">' +
  options
    .map(([value, text]) => '<option value="' + esc(value) + '">' + esc(text) + '</option>')
    .join('') +
  '</select></label>'
const formats = (items: string[]) =>
  select(
    'Save as',
    'format',
    items.map((ext) => [ext, ext.toUpperCase()]),
  )
const info = (f: Entry) => '<p>' + esc(f.name) + ' · ' + size(f.size) + '</p>'
const note = '<p>A new file will be saved beside the original.</p>'

async function imageOptions(f: Entry, compress: boolean) {
  const current = f.name.split('.').pop()!.toLowerCase()
  const choices = compress
    ? [...new Set([...(current === 'png' ? ['png'] : []), 'jpg', 'webp', 'png'])]
    : ['jpg', 'jpeg', 'png', 'webp', 'ico', 'pdf', 'bmp', 'gif'].filter((x) => x !== current)
  const result = await promptForm(
    compress ? 'Compress image' : 'Convert image',
    info(f) +
      formats(choices) +
      select(
        'Quality for JPEG, PDF and PNG',
        'quality',
        compress
          ? [
              ['65', 'Smaller • 65%'],
              ['40', 'Smallest • 40%'],
              ['85', 'High • 85%'],
              ['100', 'Maximum • full-color PNG'],
            ]
          : [
              ['100', 'Maximum • full-color PNG'],
              ['85', 'High • 85%'],
              ['65', 'Smaller • 65%'],
            ],
      ) +
      select('Longest edge', 'dimension', [
        ['0', 'Original size'],
        ['3840', '3840 px'],
        ['1920', '1920 px'],
        ['1280', '1280 px'],
        ['800', '800 px'],
        ['256', '256 px'],
      ]) +
      '<p>Smaller PNGs use 256 colors or 64 at the smallest setting. WebP uses lossless encoding. JPEG and PDF flatten transparency onto white. Only the first frame is converted.</p>' +
      note,
    compress ? 'Compress' : 'Convert',
  )
  return result
    ? {
        path: f.path,
        format: String(result.get('format')),
        quality: Number(result.get('quality')),
        maxDim: Number(result.get('dimension')),
        suffix: compress ? '-compressed' : null,
      }
    : null
}

async function documentOptions(f: Entry, ready: () => void) {
  const data = await invoke<ArrayBuffer>('office_bytes', { path: f.path })
  const doc = await parseForExport(data, f.name.split('.').pop()!.toLowerCase())
  const word = doc.text !== undefined
  const sheets = doc.sheets ?? [{ name: f.name, values: doc.text.split(/\r?\n/).map((line) => [line]) }]
  ready()
  const result = await promptForm(
    'Convert document',
    info(f) +
      formats(word ? ['pdf', 'txt'] : ['pdf', 'png', 'jpg', 'csv']) +
      (sheets.length > 1
        ? select('Worksheet', 'sheet', [
            ['all', 'All visible sheets • PDF only'],
            ...sheets.map((s, i) => [String(i), s.name]),
          ])
        : '') +
      (word
        ? '<p>Uses document text. Layout and embedded objects are omitted.</p>'
        : '<p>Exports cell values, including hidden rows and columns in visible sheets. Charts and original styling are omitted. PDF splits large tables across pages.</p>') +
      note,
    'Convert',
    (d) =>
      d.get('sheet') === 'all' && d.get('format') !== 'pdf'
        ? 'Select one worksheet for this format.'
        : '',
  )
  if (!result) return null
  const selected = result.get('sheet')
  return {
    ext: String(result.get('format')),
    sheets: selected === 'all' ? sheets : [sheets[Number(selected)]],
    word,
    text: doc.text,
  }
}

export async function convert(items: Entry[], action: string): Promise<Output | undefined> {
  const file = items[0]
  const zip = action === 'zip'
  const picture = !zip && imageFile(file)
  if (zip) {
    const answer = await promptForm(
      'Compress to ZIP',
      '<p>' +
        esc(items.length === 1 ? file.name : items.length + ' selected items') +
        '</p><p>Includes all nested files and folders, including hidden items. The 256 MiB limit applies before compression. The archive is not encrypted.</p><p>Saved alongside ' +
        esc(file.name) +
        '.</p>',
      'Create ZIP',
    )
    if (!answer) return
  }
  const options = picture ? await imageOptions(file, action === 'compress') : null
  if (picture && !options) return
  const task = progressPanel()
  task.phase(
    'RefreshCw',
    zip ? 'Creating ZIP…' : picture ? 'Processing image…' : 'Reading document…',
    file.name,
  )
  task.show()
  try {
    if (zip) return await invoke<Output>('compress_zip', { paths: items.map((i) => i.path) })
    if (options) return await invoke<Output>('convert_image', options)
    const doc = await documentOptions(file, () => task.panel.close())
    if (!doc) return
    task.phase('RefreshCw', 'Creating ' + doc.ext.toUpperCase() + '…', file.name)
    task.show()
    let parts: string[]
    if (doc.ext === 'txt') parts = [encodeText(doc.text!)]
    else if (doc.ext === 'csv') {
      const { default: Papa } = await import('papaparse')
      parts = [encodeText('\ufeff' + Papa.unparse(doc.sheets[0].values, { escapeFormulae: true }))]
    } else parts = await renderPages(doc.sheets, doc.ext, doc.word, task.progress)
    return await invoke<Output>('save_converted', {
      sourcePath: file.path,
      stem: file.name.replace(/\.[^.]+$/, ''),
      ext: doc.ext,
      parts,
    })
  } finally {
    task.remove()
  }
}
