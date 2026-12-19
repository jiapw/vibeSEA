import { convertFileSrc } from '@tauri-apps/api/core'
import { api } from './ipc'
import { gens } from './gens'
import { mimeFromPath } from './utils'
import type { MediaFileInfo } from '../types'

/**
 * Grid thumbnail resolution.
 *
 * Images: the Rust backend decodes + downscales in parallel worker threads
 * and caches to disk; we get back a tiny cached file served through the
 * asset protocol. SVG/AVIF fall back to the original file (webview decodes
 * those natively and they are typically small).
 *
 * Videos: the first playable frame is captured here in the webview with a
 * hidden <video> + canvas (so exactly the formats that can play get posters),
 * then stored into the same disk cache — one-time cost per video.
 */

export type ThumbOutcome =
  | { kind: 'thumb'; src: string; width?: number; height?: number }
  | { kind: 'original' }
  | { kind: 'none' }

/** Formats decoded live in memory — never written to the disk cache. */
export const NOCACHE_IMAGE_EXTS = new Set(['tif', 'tiff', 'heic', 'heif'])

const memo = new Map<string, Promise<ThumbOutcome>>()

/** Forget every cached outcome — used after an archive password is entered
 *  so previously-failed encrypted entries get re-fetched. */
export function clearThumbMemo(): void {
  memo.clear()
}

export function thumbBucket(displaySize: number): number {
  return displaySize * (window.devicePixelRatio || 1) > 256 ? 512 : 256
}

export function getThumb(file: MediaFileInfo, bucket: number): Promise<ThumbOutcome> {
  const key = `${file.path}|${file.mtimeMs}|${bucket}`
  let p = memo.get(key)
  if (!p) {
    p = load(file, bucket, key)
    memo.set(key, p)
  }
  return p
}

async function load(file: MediaFileInfo, bucket: number, key: string): Promise<ThumbOutcome> {
  try {
    // Videos inside archives: listed, but no poster (no temp extraction).
    if (file.kind === 'video' && file.path.includes('|')) {
      return { kind: 'none' }
    }
    if (file.kind === 'image' && NOCACHE_IMAGE_EXTS.has(file.ext)) {
      const buf = await api.decodeImageFrame(file.path, bucket, gens.nav)
      const url = URL.createObjectURL(new Blob([buf], { type: 'image/jpeg' }))
      return { kind: 'thumb', src: url }
    }
    const r = await api.ensureThumbnail(file.path, file.mtimeMs, bucket, gens.nav)
    if (r.status === 'ready') {
      return {
        kind: 'thumb',
        src: convertFileSrc(r.thumb),
        width: r.width ?? undefined,
        height: r.height ?? undefined
      }
    }
    if (r.status === 'original') return { kind: 'original' }
    const poster = await queuePoster(file, bucket)
    return poster ? { kind: 'thumb', src: convertFileSrc(poster) } : { kind: 'none' }
  } catch (e) {
    // Cancelled jobs (user navigated away) must not stick as failures —
    // drop the memo entry so a return visit fetches fresh.
    if (String(e).includes('cancelled')) {
      memo.delete(key)
      return { kind: 'none' }
    }
    return file.kind === 'image' ? { kind: 'original' } : { kind: 'none' }
  }
}

// Posters are captured strictly one at a time: each capture spins up a
// demuxer/decoder in the webview, so parallelism here would thrash memory.
let chain: Promise<void> = Promise.resolve()

function queuePoster(file: MediaFileInfo, bucket: number): Promise<string | null> {
  return new Promise<string | null>(resolve => {
    chain = chain.then(async () => {
      resolve(await capturePoster(file, bucket).catch(() => null))
    })
  })
}

// Beyond this size we skip poster capture instead of pulling the whole file
// into memory (the grid then shows a generic video tile).
const MAX_POSTER_SOURCE = 300 * 1024 * 1024

async function capturePoster(file: MediaFileInfo, bucket: number): Promise<string | null> {
  if (file.size > MAX_POSTER_SOURCE) {
    api.log(`poster skip (too large): ${file.name}`)
    return null
  }
  // The file is loaded through a same-origin blob URL: unlike the asset
  // protocol this keeps the canvas untainted, so pixels can be read back.
  const buf = await api.readImageBytes(file.path)
  const blobUrl = URL.createObjectURL(new Blob([buf], { type: mimeFromPath(file.path) }))
  try {
    return await captureFromUrl(blobUrl, file, bucket)
  } finally {
    URL.revokeObjectURL(blobUrl)
  }
}

function captureFromUrl(srcUrl: string, file: MediaFileInfo, bucket: number): Promise<string | null> {
  return new Promise(resolve => {
    const video = document.createElement('video')
    video.muted = true
    video.preload = 'auto'
    // Detached <video> elements do not reliably decode/present frames in
    // every webview — keep it in the DOM, invisible.
    video.style.cssText =
      'position:fixed;left:-9999px;top:0;width:2px;height:2px;opacity:0;pointer-events:none'
    document.body.appendChild(video)

    let done = false
    const finish = (value: string | null, why?: string) => {
      if (done) return
      done = true
      clearTimeout(timer)
      video.removeAttribute('src')
      video.load()
      video.remove()
      if (why && why !== 'saved') api.log(`poster ${file.name}: ${why}`)
      resolve(value)
    }
    const timer = setTimeout(() => finish(null, 'timeout'), 12_000)

    video.onerror = () => finish(null, `video error ${video.error?.code ?? '?'}`)
    video.onloadedmetadata = () => {
      const dur = isFinite(video.duration) ? video.duration : 0
      try {
        video.currentTime = Math.min(1, Math.max(0.05, dur * 0.1))
      } catch {
        finish(null, 'seek threw')
      }
    }
    video.onseeked = () => {
      let fired = false
      const go = () => {
        if (fired || done) return
        fired = true
        void draw()
      }
      const draw = async () => {
        try {
          const vw = video.videoWidth
          const vh = video.videoHeight
          if (!vw || !vh) return finish(null, 'no dimensions')
          const scale = Math.min(1, bucket / Math.max(vw, vh))
          const w = Math.max(1, Math.round(vw * scale))
          const h = Math.max(1, Math.round(vh * scale))
          const canvas = document.createElement('canvas')
          canvas.width = w
          canvas.height = h
          const ctx = canvas.getContext('2d')
          if (!ctx) return finish(null, 'no canvas ctx')
          ctx.drawImage(video, 0, 0, w, h)
          const blob: Blob | null = await new Promise(r => canvas.toBlob(r, 'image/jpeg', 0.82))
          if (!blob) return finish(null, 'toBlob null (tainted?)')
          const path = await api.saveVideoPoster(
            file.path,
            file.mtimeMs,
            bucket,
            new Uint8Array(await blob.arrayBuffer())
          )
          finish(path, 'saved')
        } catch (e) {
          finish(null, `draw/save failed: ${String(e)}`)
        }
      }
      const v = video as HTMLVideoElement & {
        requestVideoFrameCallback?: (cb: () => void) => void
      }
      if (typeof v.requestVideoFrameCallback === 'function') v.requestVideoFrameCallback(go)
      setTimeout(go, 250)
    }

    video.src = srcUrl
  })
}
