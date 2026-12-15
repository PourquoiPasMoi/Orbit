type Result = {
  error?: string
  text?: string
  truncated: boolean
  names: string[]
  sheet: number
  values: string[][]
}
export const officeType = (name: string) => /\.(docx?|xlsx?|csv)$/i.test(name)
export function officePreview(host: HTMLElement, name: string, data: ArrayBuffer) {
  const worker = new Worker(new URL('./officeWorker.ts', import.meta.url), { type: 'module' })
  let timer = 0
  const stop = () => {
    clearTimeout(timer)
    worker.terminate()
  }
  const error = (message: string) => {
    stop()
    host.textContent = message
  }
  function send(message: object, transfer: Transferable[] = []) {
    clearTimeout(timer)
    timer = window.setTimeout(
      () => error('Preview stopped because this file took too long to read.'),
      12000,
    )
    worker.postMessage(message, transfer)
  }
  worker.onerror = () => error('Unable to load this preview.')
  worker.onmessage = ({ data: r }: MessageEvent<Result>) => {
    clearTimeout(timer)
    if (r.error) {
      error(r.error)
      return
    }
    const frame = document.createElement('div')
    frame.className = 'office'
    const bar = document.createElement('div')
    bar.className = 'office-bar'
    const scroll = document.createElement('div')
    scroll.className = 'office-scroll'
    frame.append(scroll, bar)
    if (r.text !== undefined) {
      const paper = document.createElement('article')
      paper.textContent = r.text.trim() || 'No readable text in this document.'
      scroll.append(paper)
      bar.textContent = r.truncated ? 'Text preview · First 200,000 characters' : 'Text preview'
      stop()
    } else {
      const table = document.createElement('table')
      const width = Math.max(1, ...r.values.map((row) => row.length))
      function cell(row: HTMLTableRowElement, value: string, header = false) {
        const el = document.createElement(header ? 'th' : 'td')
        el.textContent = value
        if (!header && value) el.title = value
        row.append(el)
      }
      const colName = (c: number) =>
        (c >= 26 ? String.fromCharCode(64 + Math.floor(c / 26)) : '') +
        String.fromCharCode(65 + (c % 26))
      const head = table.createTHead().insertRow()
      cell(head, '', true)
      for (let c = 0; c < width; c++) cell(head, colName(c), true)
      const body = table.createTBody()
      r.values.forEach((values, i) => {
        const row = body.insertRow()
        cell(row, String(i + 1), true)
        for (let c = 0; c < width; c++) cell(row, values[c] || '')
      })
      scroll.append(table)
      r.names.forEach((name, i) => {
        const tab = document.createElement('button')
        tab.textContent = name
        tab.setAttribute('aria-pressed', String(i === r.sheet))
        tab.onclick = () => send({ sheet: i })
        bar.append(tab)
      })
      const limit = document.createElement('small')
      limit.textContent = r.truncated ? 'Partial preview · 500 rows × 50 columns max' : 'Read only'
      bar.append(limit)
      if (r.names.length <= 1) stop()
    }
    host.replaceChildren(frame)
    bar
      .querySelector<HTMLElement>('[aria-pressed=true]')
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }
  send({ data, ext: name.split('.').pop()!.toLowerCase() }, [data])
  return stop
}
