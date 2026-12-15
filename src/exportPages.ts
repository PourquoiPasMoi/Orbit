type Sheet = { name: string; values: string[][] }
export type DocumentData = { text: string; sheets?: never } | { sheets: Sheet[]; text?: never }

export function parseForExport(data: ArrayBuffer, ext: string) {
  const worker = new Worker(new URL('./officeWorker.ts', import.meta.url), { type: 'module' })
  return new Promise<DocumentData>((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      worker.terminate()
      reject(Error('This document took too long to read.'))
    }, 30000)
    function finish() {
      clearTimeout(timeout)
      worker.terminate()
    }
    worker.onerror = () => {
      finish()
      reject(Error('Cannot read this document.'))
    }
    worker.onmessage = (e) => {
      finish()
      if (e.data.error) reject(Error(e.data.error))
      else resolve(e.data)
    }
    worker.postMessage({ data, ext, convert: true }, [data])
  })
}

function wrap(ctx: CanvasRenderingContext2D, value: string, width: number) {
  const lines: string[] = []
  for (const paragraph of value.split(/\r\n?|\n/)) {
    let line = ''
    for (const word of paragraph.split(/(\s+)/)) {
      if (ctx.measureText(line + word).width <= width) {
        line += word
        continue
      }
      if (line) lines.push(line)
      line = ''
      for (const ch of word) {
        if (ctx.measureText(line + ch).width > width) {
          lines.push(line)
          line = ''
        }
        line += ch
      }
    }
    lines.push(line)
  }
  return lines
}

export async function renderPages(
  sheets: Sheet[],
  format: string,
  word: boolean,
  progress: (s: string) => void,
) {
  const pdf = format === 'pdf'
  const pages: string[] = []
  const canvas = document.createElement('canvas')
  const ctx = canvas.getContext('2d')!
  const font = word ? '18px Georgia' : '15px Segoe UI'
  let total = 0
  for (const sheet of sheets) {
    const cols = sheet.values.reduce((max, row) => Math.max(max, row.length), 1)
    ctx.font = font
    const widths = Array.from({ length: cols }, (_, i) =>
      word
        ? 760
        : Math.min(
            310,
            Math.max(
              108,
              ...sheet.values.map((row) => Math.ceil(ctx.measureText(row[i] || '').width) + 28),
            ),
          ),
    )
    for (let first = 0; first < cols;) {
      let end = first,
        width = 0
      while (end < cols && (!pdf || width + widths[end] <= 1150)) {
        width += widths[end++]
      }
      const rows = sheet.values.map((row, index) => {
        const cells = widths.slice(first, end).map((w, i) => wrap(ctx, row[first + i] || '', w - 22))
        const height = 14 + Math.max(1, ...cells.map((lines) => lines.length)) * 23
        return { cells, height, index }
      })
      const pageHeight = word
        ? 1050
        : width > 820
          ? 770
          : Math.min(1050, Math.round(Math.max(width + 56, 460) * 1.414))
      for (let start = 0; start < rows.length;) {
        let stop = start,
          height = 88
        while (
          stop < rows.length &&
          (!pdf || height + rows[stop].height <= pageHeight || stop === start)
        ) {
          height += rows[stop++].height
        }
        const W = Math.max(width + 56, 460),
          H = Math.max(
            height,
            pdf ? (!word && rows.length < 10 ? Math.round(W * 0.707) : pageHeight) : 160,
          )
        if (W > 8000 || H > 8000 || W * H > 6000000)
          throw Error('This image is too large. Choose PDF or a smaller sheet.')
        if (pages.length >= 200) throw Error('This document exceeds the 200-page limit.')
        canvas.width = W * 2
        canvas.height = H * 2
        ctx.scale(2, 2)
        ctx.fillStyle = '#fff'
        ctx.fillRect(0, 0, W, H)
        ctx.fillStyle = '#213656'
        ctx.font = '600 18px Segoe UI'
        ctx.fillText(sheet.name, 28, 39, W - 130)
        ctx.fillStyle = '#526580'
        ctx.textAlign = 'right'
        ctx.font = '13px Segoe UI'
        ctx.fillText(pdf ? 'Page ' + (pages.length + 1) : 'Orbit', W - 28, 39)
        ctx.textAlign = 'left'
        ctx.font = font
        let y = 60
        for (const row of rows.slice(start, stop)) {
          let x = 28
          const head = !word && row.index === 0
          row.cells.forEach((lines, i) => {
            const w = widths[first + i]
            if (!word) {
              ctx.fillStyle = head ? '#244073' : row.index % 2 ? '#f3f6fb' : '#ffffff'
              ctx.fillRect(x, y, w, row.height)
              ctx.strokeStyle = '#dce3ee'
              ctx.strokeRect(x, y, w, row.height)
            }
            ctx.fillStyle = head ? '#ffffff' : '#17253d'
            lines.forEach((line, j) => ctx.fillText(line, x + 10, y + 23 + j * 23))
            x += w
          })
          y += row.height
        }
        const part = canvas.toDataURL(format === 'png' ? 'image/png' : 'image/jpeg', 0.93).split(',')[1]
        if (!part || (total += part.length) > 86 * 1024 * 1024) throw Error('Export exceeds 64 MiB.')
        pages.push(part)
        progress(sheet.name + ' · ' + pages.length + (pdf ? ' pages rendered' : ' image rendered'))
        await new Promise((resolve) => setTimeout(resolve, 0))
        start = stop
      }
      first = end
    }
  }
  canvas.width = 0
  return pages
}
export function encodeText(text: string) {
  const bytes = new TextEncoder().encode(text)
  let raw = ''
  for (let i = 0; i < bytes.length; i += 32768)
    raw += String.fromCharCode(...bytes.subarray(i, i + 32768))
  return btoa(raw)
}
