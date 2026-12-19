import type { MediaFileInfo, SortBy } from '../types'

/** Natural ("2" before "10") case-insensitive comparison for file names. */
export const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })

export function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v))
}

export function basename(p: string, sep: string): string {
  const parts = p.split(/[\\/|]/).filter(Boolean)
  void sep
  return parts.length > 0 ? parts[parts.length - 1] : p
}

/** Entry inside an archive (virtual path "C:\a.zip|inner/x.jpg"). */
export function isVirtualPath(p: string): boolean {
  return p.includes('|')
}

export function isArchiveName(name: string): boolean {
  const n = name.toLowerCase()
  if (n.endsWith('.tar.gz') || n.endsWith('.tar.xz') || n.endsWith('.tar.bz2')) return true
  return /\.(zip|rar|7z|tar|tgz|txz|tbz2|cbz|cbr|cb7)$/.test(n)
}

/**
 * Breadcrumb segments between `root` and `dir`, robust across real path
 * separators, archive `|` boundaries and `/` inner paths.
 */
export function pathSegments(root: string, dir: string): Array<{ name: string; path: string }> {
  const out: Array<{ name: string; path: string }> = []
  if (!dir.startsWith(root) || dir === root) return out
  let start = root.length
  for (let i = root.length; i <= dir.length; i++) {
    const c = dir[i]
    if (i === dir.length || c === '\\' || c === '/' || c === '|') {
      if (i > start) out.push({ name: dir.slice(start, i), path: dir.slice(0, i) })
      start = i + 1
    }
  }
  return out
}

/** True when `p` equals `root` or sits below it (handles \, / and the
 *  archive separator `|` at the boundary — plain startsWith would let
 *  `F:\ab` match root `F:\a`). */
export function isWithinRoot(p: string, root: string): boolean {
  if (p === root) return true
  if (!p.startsWith(root)) return false
  const last = root[root.length - 1]
  if (last === '\\' || last === '/') return true
  const c = p[root.length]
  return c === '\\' || c === '/' || c === '|'
}

export function dirname(p: string, sep: string): string {
  const i = p.lastIndexOf(sep)
  return i > 0 ? p.slice(0, i) : p
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = n
  let u = -1
  do {
    v /= 1024
    u++
  } while (v >= 1024 && u < units.length - 1)
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[u]}`
}

const dateFmtCache = new Map<string, Intl.DateTimeFormat>()
export function formatDate(ms: number, locale: string): string {
  let fmt = dateFmtCache.get(locale)
  if (!fmt) {
    fmt = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' })
    dateFmtCache.set(locale, fmt)
  }
  return fmt.format(new Date(ms))
}

export function formatDuration(sec: number): string {
  if (!isFinite(sec) || sec < 0) return ''
  const t = Math.round(sec)
  const h = Math.floor(t / 3600)
  const m = Math.floor((t % 3600) / 60)
  const s = t % 60
  return h > 0
    ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
    : `${m}:${String(s).padStart(2, '0')}`
}

export function sortMedia(media: MediaFileInfo[], sortBy: SortBy, asc: boolean): MediaFileInfo[] {
  const dir = asc ? 1 : -1
  const arr = [...media]
  arr.sort((a, b) => {
    let c = 0
    switch (sortBy) {
      case 'mtime':
        c = a.mtimeMs - b.mtimeMs
        break
      case 'size':
        c = a.size - b.size
        break
      case 'ext':
        c = collator.compare(a.ext, b.ext)
        break
      case 'name':
        break
    }
    if (c === 0) c = collator.compare(a.name, b.name)
    return c * dir
  })
  return arr
}

export function mimeFromPath(path: string): string {
  const ext = path.slice(path.lastIndexOf('.') + 1).toLowerCase()
  switch (ext) {
    case 'jpg':
    case 'jpeg':
    case 'jfif':
    case 'pjpeg':
    case 'pjp':
      return 'image/jpeg'
    case 'png':
      return 'image/png'
    case 'apng':
      return 'image/apng'
    case 'gif':
      return 'image/gif'
    case 'webp':
      return 'image/webp'
    case 'avif':
      return 'image/avif'
    case 'bmp':
      return 'image/bmp'
    case 'ico':
      return 'image/x-icon'
    case 'svg':
      return 'image/svg+xml'
    case 'tif':
    case 'tiff':
      return 'image/tiff'
    case 'heic':
    case 'heif':
      return 'image/heic'
    case 'mp4':
    case 'm4v':
    case 'mov':
      return 'video/mp4'
    case 'webm':
      return 'video/webm'
    case 'ogv':
      return 'video/ogg'
    case 'mkv':
      return 'video/x-matroska'
    case 'avi':
      return 'video/x-msvideo'
    case 'wmv':
      return 'video/x-ms-wmv'
    case 'flv':
      return 'video/x-flv'
    case 'mpg':
    case 'mpeg':
      return 'video/mpeg'
    case '3gp':
      return 'video/3gpp'
    case 'rm':
    case 'rmvb':
      return 'application/vnd.rn-realmedia'
    default:
      return 'application/octet-stream'
  }
}
