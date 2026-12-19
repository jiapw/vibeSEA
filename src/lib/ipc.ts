import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  AppSettings,
  DirListing,
  InitialState,
  IntegrationStatus,
  OpenResult,
  ThumbStatus
} from '../types'

export const api = {
  getInitialState: () => invoke<InitialState>('get_initial_state'),

  selectFolder: () => invoke<OpenResult | null>('select_folder'),

  /** Open a folder, or an image file (opens its parent and pre-selects it). */
  openPath: (path: string) => invoke<OpenResult | null>('open_path', { path }),

  readDir: (path: string, dirsOnly = false) =>
    invoke<DirListing>('read_dir', { path, dirsOnly }),

  updateSettings: (patch: Partial<AppSettings>) =>
    invoke<AppSettings>('update_settings', { patch }),

  watchDir: (path: string) => invoke<void>('watch_dir', { path }),

  revealInFolder: (path: string) => invoke<void>('reveal_in_folder', { path }),

  openInExplorer: (path: string) => invoke<void>('open_in_explorer', { path }),

  trashFile: (path: string) => invoke<void>('trash_file', { path }),

  readImageBytes: (path: string, genNav?: number, genView?: number) =>
    invoke<ArrayBuffer>('read_image_bytes', { path, genNav, genView }),

  copyText: (text: string) => invoke<void>('copy_text', { text }),

  copyImagePng: (bytes: Uint8Array) => invoke<void>('copy_image_png', bytes),

  setWindowTheme: (theme: string) => invoke<void>('set_window_theme', { theme }),

  ensureThumbnail: (path: string, mtimeMs: number, bucket: number, gen?: number) =>
    invoke<ThumbStatus>('ensure_thumbnail', { path, mtimeMs, bucket, gen }),

  /** In-memory decode of TIFF/HEIC/… (no disk cache) — returns JPEG bytes. */
  decodeImageFrame: (path: string, maxEdge: number, genNav?: number, genView?: number) =>
    invoke<ArrayBuffer>('decode_image_frame', { path, maxEdge, genNav, genView }),

  decodeHdr: (path: string, genNav?: number, genView?: number) =>
    invoke<ArrayBuffer>('decode_hdr', { path, genNav, genView }),

  openWithSystem: (path: string) => invoke<void>('open_with_system', { path }),

  /** WebVTT text for a matching external subtitle file, if any. */
  loadSubtitle: (path: string) => invoke<string | null>('load_subtitle', { path }),

  nativePlay: (path: string, x: number, y: number, w: number, h: number, startAt = 0) =>
    invoke<void>('native_play', { path, x, y, w, h, startAt }),

  /** Saved playback position ("continue watching"), keyed by file name. */
  getResume: (name: string) => invoke<number | null>('get_resume', { name }),
  setResume: (name: string, position: number, duration: number) =>
    invoke<void>('set_resume', { name, position, duration }).catch(() => {}),
  nativeStop: () => invoke<void>('native_stop'),
  nativeSetRect: (x: number, y: number, w: number, h: number) =>
    invoke<void>('native_set_rect', { x, y, w, h }),
  nativeSetHoles: (holes: Array<{ x: number; y: number; w: number; h: number; r: number }>) =>
    invoke<void>('native_set_holes', { holes }),
  nativePause: (paused: boolean) => invoke<void>('native_pause', { paused }),
  nativeSeek: (position: number) => invoke<void>('native_seek', { position }),
  nativeSetVolume: (volume: number) => invoke<void>('native_set_volume', { volume }),
  nativeStatus: () =>
    invoke<{ timePos: number; duration: number; paused: boolean; active: boolean }>('native_status'),

  saveVideoPoster: (path: string, mtimeMs: number, bucket: number, bytes: Uint8Array) =>
    invoke<string>('save_video_poster', bytes, {
      headers: {
        'x-vibesea-path': encodeURIComponent(path),
        'x-vibesea-mtime': String(mtimeMs),
        'x-vibesea-bucket': String(bucket)
      }
    }),

  clearThumbCache: () => invoke<void>('clear_thumbnail_cache'),

  /** Fire-and-forget diagnostic line into <cache>/debug.log. */
  log: (message: string) => {
    void invoke('frontend_log', { message }).catch(() => {})
  },

  setGens: (nav: number, view: number) => invoke<void>('set_gens', { nav, view }),

  /** Start an OS drag with the given files (Explorer drop = copy). */
  startFileDrag: (paths: string[]) => invoke<void>('start_file_drag', { paths }),

  setArchivePassword: (path: string, password: string) =>
    invoke<void>('set_archive_password', { path, password }),
  verifyArchivePassword: (path: string) =>
    invoke<boolean>('verify_archive_password', { path }),

  integrationStatus: () => invoke<IntegrationStatus>('integration_status'),
  setFileAssoc: (images: boolean, on: boolean) =>
    invoke<void>('set_file_assoc', { images, on }),
  setContextMenu: (on: boolean, label: string) =>
    invoke<void>('set_context_menu', { on, label }),

  onDirChanged: (cb: (path: string) => void): Promise<UnlistenFn> =>
    listen<string>('dir-changed', e => cb(e.payload)),

  onDragOutDone: (cb: () => void): Promise<UnlistenFn> =>
    listen('dragout-done', () => cb()),

  onCommand: (cb: (cmd: { type: string }) => void): Promise<UnlistenFn> =>
    listen<{ type: string }>('command', e => cb(e.payload)),

  /** Mouse activity on the native video surface (drives chrome auto-hide). */
  onNativeActivity: (cb: () => void): Promise<UnlistenFn> =>
    listen('native-activity', () => cb())
}

/**
 * URL the webview can load for a local image, served through Tauri's asset
 * protocol (scoped to folders the user has opened). The mtime is appended so
 * edited files bust the webview cache.
 */
export function toImageUrl(path: string, mtimeMs?: number): string {
  const u = convertFileSrc(path)
  if (!mtimeMs) return u
  return u + (u.includes('?') ? '&' : '?') + 'v=' + mtimeMs
}
