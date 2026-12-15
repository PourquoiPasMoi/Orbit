import { officeType, officePreview } from './office'
import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import { art, esc, icon, size, type Entry } from './ui'
type Preview = {
  kind: string
  data: string | null
  entries: { name: string; size: number; is_dir: boolean }[]
  truncated: boolean
}
let inflight = 0
const queue = new Map<HTMLImageElement, string>()
function pump() {
  for (const [img, path] of queue) {
    if (inflight >= 3) break
    queue.delete(img)
    if (!img.isConnected) continue
    inflight++
    invoke<string>('thumbnail', { path })
      .then((uri) => {
        if (!img.isConnected) return
        img.src = uri
        img.parentElement?.classList.add('ready')
      })
      .catch(() => {})
      .finally(() => {
        inflight--
        pump()
      })
  }
}
export function loadImages(host: HTMLElement) {
  for (const img of host.querySelectorAll<HTMLImageElement>('img[data-thumb]'))
    queue.set(img, img.dataset.thumb!)
  pump()
}
const panel = document.createElement('dialog')
panel.className = 'quicklook'
document.body.append(panel)
let generation = 0
let dispose = () => {}
panel.onclose = () => {
  generation++
  dispose()
  panel.replaceChildren()
}
export const viewing = () => panel.open
export const dismiss = () => panel.close()
export async function look(file: Entry) {
  const g = ++generation
  dispose()
  dispose = () => {}
  panel.innerHTML =
    '<header><b>' +
    esc(file.name) +
    '</b><span class="spacer"></span><button aria-label="Close preview">' +
    icon('X') +
    '</button></header><section></section><footer><span>' +
    esc(file.path) +
    '</span><b>' +
    (file.dir ? 'Folder' : size(file.size)) +
    '</b></footer>'
  panel.querySelector('button')!.onclick = dismiss
  if (!panel.open) panel.showModal()
  const body = panel.querySelector('section')!
  body.innerHTML = icon('LoaderCircle', 26)
  const ext = file.dir ? '' : file.name.toLowerCase().split('.').pop()!
  try {
    if (!file.dir && officeType(file.name)) {
      const data = await invoke<ArrayBuffer>('office_bytes', { path: file.path })
      if (g === generation) dispose = officePreview(body, file.name, data)
      return
    }
    if (/^(mp4|mov|m4v|webm|mp3|m4a|ogg|wav|flac|aac|pdf)$/.test(ext)) {
      await invoke('allow_media', { path: file.path })
      if (g !== generation) return
      const src = convertFileSrc(file.path)
      if (ext === 'pdf') {
        const [pdf, worker] = await Promise.all([
          import('pdfjs-dist'),
          import('pdfjs-dist/build/pdf.worker.min.mjs?url'),
        ])
        if (g !== generation) return
        pdf.GlobalWorkerOptions.workerSrc = worker.default
        const task = pdf.getDocument({
          url: src,
          stopAtErrors: true,
          disableFontFace: true,
          maxImageSize: 16000000,
        })
        dispose = () => {
          void task.destroy()
        }
        const doc = await task.promise
        if (g !== generation) return
        body.innerHTML =
          '<div class="pages"><canvas></canvas><div><button aria-label="Previous page">' +
          icon('ArrowLeft') +
          '</button><span></span><button aria-label="Next page">' +
          icon('ArrowRight') +
          '</button></div></div>'
        const [prev, next] = body.querySelectorAll('button')
        let pageNo = 1
        async function page(n: number) {
          pageNo = n
          prev.disabled = next.disabled = true
          const p = await doc.getPage(n)
          if (g !== generation) return
          const v = p.getViewport({ scale: 1 })
          const viewport = p.getViewport({ scale: Math.min(1800 / v.width, 1800 / v.height) })
          const canvas = body.querySelector('canvas')!
          canvas.width = viewport.width
          canvas.height = viewport.height
          await p.render({ canvas, viewport }).promise
          body.querySelector('span')!.textContent = n + ' / ' + doc.numPages
          prev.disabled = n <= 1
          next.disabled = n >= doc.numPages
        }
        prev.onclick = () => void page(pageNo - 1).catch(() => {})
        next.onclick = () => void page(pageNo + 1).catch(() => {})
        await page(1)
      } else {
        const media = document.createElement(/^(mp4|mov|m4v|webm)$/.test(ext) ? 'video' : 'audio')
        media.controls = true
        media.src = src
        media.preload = 'metadata'
        media.onerror = () => (body.textContent = 'This media format cannot be played here.')
        dispose = () => {
          media.onerror = null
          media.pause()
          media.removeAttribute('src')
          media.load()
        }
        body.replaceChildren(media)
      }
      return
    }
    const value = await invoke<Preview>('preview', { path: file.path })
    if (g !== generation) return
    switch (value.kind) {
      case 'folder':
        body.innerHTML =
          '<div class="peek-list">' +
          (value.entries
            .map(
              (x) =>
                '<div>' +
                icon(x.is_dir ? 'Folder' : 'File', 18) +
                '<b>' +
                esc(x.name) +
                '</b><span>' +
                (x.is_dir ? 'Folder' : size(x.size)) +
                '</span></div>',
            )
            .join('') || '<p>This folder is empty.</p>') +
          (value.truncated ? '<p>Showing the first 128 entries</p>' : '') +
          '</div>'
        break
      case 'image': {
        const img = new Image()
        img.alt = file.name
        img.src = value.data!
        body.replaceChildren(img)
        break
      }
      case 'text': {
        const pre = document.createElement('pre')
        pre.textContent = (value.data || '') + (value.truncated ? '\n… Preview truncated' : '')
        body.replaceChildren(pre)
        break
      }
      default:
        body.innerHTML =
          '<div class="empty">' +
          art(file) +
          '<b>' +
          esc(file.name) +
          '</b><span>' +
          size(file.size) +
          ' · ' +
          new Date(file.modified * 1000).toLocaleString() +
          '</span><p>Content preview unavailable</p></div>'
    }
  } catch (e) {
    if (g === generation) body.textContent = 'Preview unavailable. ' + String(e)
  }
}
