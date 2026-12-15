import * as XLSX from '@e965/xlsx'
import Papa from 'papaparse'
import { unzipSync } from 'fflate'
import { SaxesParser } from 'saxes'

const maxText = 200000,
  rows = 500,
  cols = 50
function decode(bytes: Uint8Array) {
  if (bytes[0] === 255 && bytes[1] === 254) return new TextDecoder('utf-16le').decode(bytes)
  if (bytes[0] === 254 && bytes[1] === 255) return new TextDecoder('utf-16be').decode(bytes)
  try {
    return new TextDecoder('utf8', { fatal: true }).decode(bytes)
  } catch {
    return new TextDecoder('windows-1252').decode(bytes)
  }
}
function wordXml(xml: string) {
  const parser = new SaxesParser()
  let result = '',
    inside = false,
    skip = 0
  parser.on('doctype', () => {
    throw Error()
  })
  parser.on('opentag', (tag) => {
    const name = tag.name.split(':').pop()
    if (name === 'del' || name === 'moveFrom') skip++
    if (name === 't') inside = true
    if (!skip && result.length < maxText && (name === 'tab' || name === 'br' || name === 'cr'))
      result += name === 'tab' ? '\t' : '\n'
  })
  parser.on('text', (s) => {
    if (inside && !skip && result.length < maxText) result += s
  })
  parser.on('closetag', (tag) => {
    const name = tag.name.split(':').pop()
    if (name === 'del' || name === 'moveFrom') skip--
    if (name === 't') inside = false
    if (!skip && name === 'p' && result.length < maxText) result += '\n'
  })
  parser.write(xml).close()
  return result
}
// Word 97–2003 stores text runs in the piece table referenced by the FIB.
function oldWord(data: Uint8Array) {
  const cfb = XLSX.CFB.read(data, { type: 'array' })
  function stream(name: string) {
    const content = XLSX.CFB.find(cfb, name)?.content
    if (!content) throw Error()
    const b = new Uint8Array(content)
    return new DataView(b.buffer)
  }
  const word = stream('WordDocument'),
    flags = word.getUint16(10, true)
  if (word.getUint16(0, true) !== 0xa5ec || flags & 0x100) throw Error()
  const table = stream(flags & 512 ? '1Table' : '0Table')
  const length = word.getUint32(76, true)
  let p = word.getUint32(418, true)
  const end = p + word.getUint32(422, true)
  while (p < end && table.getUint8(p) === 1) p += 3 + table.getUint16(p + 1, true)
  if (table.getUint8(p) !== 2) throw Error()
  const count = (table.getUint32(p + 1, true) - 4) / 12
  p += 5
  if (
    !Number.isInteger(count) ||
    count < 1 ||
    count > 100000 ||
    p + 12 * count + 4 > end ||
    end > table.byteLength
  )
    throw Error()
  let out = ''
  for (let i = 0; i < count && out.length < maxText; i++) {
    const start = table.getUint32(p + i * 4, true)
    if (start >= length) break
    const n = Math.min(length, table.getUint32(p + i * 4 + 4, true)) - start
    if (n <= 0) continue
    const fc = table.getUint32(p + 4 * (count + 1) + 8 * i + 2, true)
    const compressed = !!(fc & 0x40000000)
    const offset = (fc & 0x3fffffff) / (compressed ? 2 : 1)
    const bytes = new Uint8Array(word.buffer, offset, n * (compressed ? 1 : 2))
    out += new TextDecoder(compressed ? 'windows-1252' : 'utf-16le').decode(bytes)
  }
  return out
    .replace(/\x13[^\x14\x15]*(?:\x14|\x15)/g, '')
    .replace(/\r|\v|\f/g, '\n')
    .replace(/\x07/g, '\t')
    .replace(/[\x00-\x08\x0e-\x1f]/g, '')
}
let book: XLSX.WorkBook | undefined
function grid(sheet: number) {
  if (!book) throw Error()
  const name = book.SheetNames[sheet]
  const ws = name ? book.Sheets[name] : undefined
  if (!ws) return { values: [], names: book.SheetNames, sheet, truncated: false }
  const range = XLSX.utils.decode_range(ws['!fullref'] || ws['!ref'] || 'A1')
  const end = Math.min(range.e.c, cols - 1)
  const values: string[][] = []
  for (let r = 0; r <= Math.min(range.e.r, rows - 1); r++) {
    const row: string[] = []
    for (let c = 0; c <= end; c++) {
      const cell = ws[XLSX.utils.encode_cell({ r, c })]
      row.push(cell ? String(cell.w ?? cell.v ?? '').slice(0, 512) : '')
    }
    values.push(row)
  }
  return { values, names: book.SheetNames, sheet, truncated: range.e.r >= rows || range.e.c >= cols }
}
export function parseOffice(bytes: Uint8Array, ext: string) {
  if (ext === 'csv') {
    const text = decode(bytes)
    const result = Papa.parse<string[]>(text, {
      preview: rows + 1,
      delimitersToGuess: [',', ';', '\t', '|'],
      skipEmptyLines: true,
    })
    const values = result.data
      .slice(0, rows)
      .map((row) => row.slice(0, cols).map((x) => String(x ?? '').slice(0, 512)))
    return {
      values,
      names: ['CSV'],
      sheet: 0,
      truncated: result.data.length > rows || result.data.some((r) => r.length > cols),
    }
  }
  if ((ext === 'docx' || ext === 'doc') && bytes[0] === 80 && bytes[1] === 75) {
    let total = 0,
      entries = 0
    const files = unzipSync(bytes, {
      filter: (f) => {
        if (++entries > 4096 || (total += f.originalSize) > 64000000) throw Error()
        return f.name === 'word/document.xml' && f.originalSize <= 12000000
      },
    })
    if (!files['word/document.xml']) throw Error()
    const text = wordXml(decode(files['word/document.xml']))
    return { text: text.slice(0, maxText), truncated: text.length >= maxText }
  } else if (ext === 'doc') {
    const text = oldWord(bytes)
    return { text: text.slice(0, maxText), truncated: text.length >= maxText }
  } else if (ext === 'docx') throw Error()
  book = XLSX.read(bytes, {
    type: 'array',
    sheetRows: rows + 1,
    cellFormula: false,
    cellHTML: false,
    cellStyles: false,
    bookVBA: false,
  })
  return grid(0)
}
// Conversion has independent limits. Never export a cropped preview.
export function exportTables(bytes: Uint8Array, ext: string) {
  if (ext === 'doc' || ext === 'docx') {
    const result = parseOffice(bytes, ext)
    if (!('text' in result) || !result.text || result.truncated)
      throw Error('Word text is unavailable or exceeds 200,000 characters.')
    return { text: result.text }
  }
  if (ext === 'csv') {
    const csv = Papa.parse<string[]>(decode(bytes), {
      preview: 10002,
      delimitersToGuess: [',', ';', '\t', '|'],
    })
    if (csv.errors.some((e) => e.type === 'Quotes')) throw Error('Check the quotes in this CSV.')
    if (
      csv.data.length > 10000 ||
      csv.data.some((row) => row.length > 100) ||
      csv.data.reduce((n, row) => n + row.length, 0) > 200000
    )
      throw Error('CSV is too large for this export.')
    return { sheets: [{ name: 'CSV', values: csv.data }] }
  }
  if (bytes[0] === 80 && bytes[1] === 75) {
    let size = 0,
      count = 0
    unzipSync(bytes, {
      filter: (f) => {
        if (++count > 4096 || (size += f.originalSize) > 64000000)
          throw Error('Expanded workbook exceeds the conversion limit.')
        return false
      },
    })
  }
  const wb = XLSX.read(bytes, {
    type: 'array',
    cellFormula: true,
    cellHTML: false,
    bookVBA: false,
    sheetRows: 10001,
  })
  let cells = 0
  const sheets = wb.SheetNames.flatMap((name, index) => {
    if (wb.Workbook?.Sheets?.[index]?.Hidden) return []
    const ws = wb.Sheets[name]
    if (!ws?.['!ref']) return []
    const range = XLSX.utils.decode_range(ws['!fullref'] || ws['!ref'])
    const width = range.e.c - range.s.c + 1,
      height = range.e.r - range.s.r + 1
    if (width > 100 || height > 10000 || range.e.r >= 10000 || (cells += width * height) > 200000)
      throw Error('Workbook exceeds 100 columns, 10,000 rows or 200,000 cells.')
    const values: string[][] = []
    for (let row = range.s.r; row <= range.e.r; row++) {
      const line: string[] = []
      for (let col = range.s.c; col <= range.e.c; col++) {
        const cell = ws[XLSX.utils.encode_cell({ r: row, c: col })]
        if (cell?.f && cell.v == null)
          throw Error('Calculate and save workbook formulas in Excel first.')
        line.push(String(cell?.w ?? cell?.v ?? ''))
      }
      values.push(line)
    }
    return [{ name, values }]
  })
  if (!sheets.length) throw Error('No populated visible worksheets.')
  return { sheets }
}
self.onmessage = (e) => {
  if (e.data.convert) {
    try {
      self.postMessage(exportTables(new Uint8Array(e.data.data), e.data.ext))
    } catch (error) {
      self.postMessage({ error: String(error) })
    }
    return
  }
  try {
    const { data, ext, sheet } = e.data
    self.postMessage(data ? parseOffice(new Uint8Array(data), ext) : grid(sheet))
  } catch {
    self.postMessage({
      error: 'This file is encrypted, damaged, too large or uses an unsupported format.',
    })
  }
}
