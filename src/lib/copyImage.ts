import { api } from './ipc'
import { hdrRenderer, isHdr } from './hdr'
import { mimeFromPath } from './utils'

async function copyCanvas(canvas: HTMLCanvasElement): Promise<void> {
  const png = await new Promise<Blob>((resolve, reject) =>
    canvas.toBlob(b => (b ? resolve(b) : reject(new Error('encode failed'))), 'image/png')
  )
  await api.copyImagePng(new Uint8Array(await png.arrayBuffer()))
}

/**
 * Copy any displayable image to the clipboard.
 *
 * The file bytes are fetched through the backend (no CORS involved), decoded
 * by the webview (so every natively supported format works, including WebP,
 * AVIF and SVG), re-encoded as PNG and handed back to the backend which puts
 * a real bitmap on the OS clipboard.
 */
export async function copyImageToClipboard(path: string, preview?: HTMLCanvasElement | null): Promise<void> {
  if (isHdr(path)) {
    if (preview) return copyCanvas(preview)
    const canvas = document.createElement('canvas')
    hdrRenderer(canvas, await api.decodeHdr(path)).draw(0)
    return copyCanvas(canvas)
  }
  const buf = await api.readImageBytes(path)
  const blob = new Blob([buf], { type: mimeFromPath(path) })

  let source: ImageBitmap | HTMLImageElement
  let w: number
  let h: number
  let revoke: string | null = null

  try {
    const bmp = await createImageBitmap(blob)
    source = bmp
    w = bmp.width
    h = bmp.height
  } catch {
    // SVG (and some edge cases) cannot go through createImageBitmap.
    const img = new Image()
    const url = URL.createObjectURL(blob)
    revoke = url
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve()
      img.onerror = () => reject(new Error('decode failed'))
      img.src = url
    })
    source = img
    w = img.naturalWidth || 1024
    h = img.naturalHeight || 1024
  }

  try {
    const canvas = document.createElement('canvas')
    canvas.width = w
    canvas.height = h
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('canvas unavailable')
    ctx.drawImage(source, 0, 0, w, h)
    await copyCanvas(canvas)
  } finally {
    if (revoke) URL.revokeObjectURL(revoke)
    if ('close' in source && typeof source.close === 'function') source.close()
  }
}
