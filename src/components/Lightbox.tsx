import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { MediaFileInfo } from '../types'
import { api, toImageUrl } from '../lib/ipc'
import { bumpView, gens } from '../lib/gens'
import { hdrRenderer, isHdr } from '../lib/hdr'
import { getThumb } from '../lib/thumbs'
import { useApp } from '../lib/context'
import { clamp, formatBytes, formatDuration, mimeFromPath } from '../lib/utils'
import Icon from './Icon'

/** Images the webview cannot render — shown via a cached JPEG rendition. */
const NEEDS_PREVIEW = new Set(['tif', 'tiff', 'heic', 'heif'])

// Native (libmpv) surface: the picture always fills the whole stage. While
// the HTML chrome is visible, holes matching the overlay controls' real DOM
// rects are cut out of the surface (SetWindowRgn) so the bars beneath show
// through — the video itself never moves or rescales, and heals to full
// bleed the moment the chrome auto-hides.
const CHROME_IDLE_MS = 2600

/** Containers/codecs the webview never plays — skip straight to libmpv. */
const WEBVIEW_HOPELESS = new Set(['rmvb', 'rm', 'avi', 'wmv', 'flv', 'mpg', 'mpeg', '3gp'])

interface Props {
  hdrCanvas: React.RefObject<HTMLCanvasElement | null>
  media: MediaFileInfo[]
  index: number
  onClose: () => void
  onNavigate: (path: string) => void
  onTrashRequest: (path: string) => void
  onCopyImage: (path: string) => void
  onReveal: (path: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
  onDims: (path: string, w: number, h: number) => void
  /** Encrypted archive entry hit without / with a bad password. */
  onPasswordNeeded?: (path: string, wrong: boolean) => void
  /** Bumped after a password is accepted — re-fetch archive blobs. */
  pwEpoch?: number
}

type View = { mode: 'fit' } | { mode: 'free'; scale: number; tx: number; ty: number }

export default function Lightbox({
  hdrCanvas,
  media,
  index,
  onClose,
  onNavigate,
  onTrashRequest,
  onCopyImage,
  onReveal,
  onContextMenu,
  onDims,
  onPasswordNeeded,
  pwEpoch = 0
}: Props) {
  const { t, settings, updateSettings, platform } = useApp()
  const file = media[index]
  const isVideo = file.kind === 'video'
  const revealKey = platform === 'macos' ? 'revealMacos' : platform === 'windows' ? 'revealWindows' : 'revealLinux'
  const trashKey = platform === 'macos' ? 'trashMac' : platform === 'windows' ? 'trashWindows' : 'trashLinux'

  const stageRef = useRef<HTMLDivElement | null>(null)
  const videoRef = useRef<HTMLVideoElement | null>(null)
  const dragRef = useRef<{ id: number; sx: number; sy: number; tx: number; ty: number } | null>(null)
  const [stage, setStage] = useState({ w: 0, h: 0 })
  const [nat, setNat] = useState<{ w: number; h: number } | null>(null)
  const [error, setError] = useState(false)
  const [rot, setRot] = useState(0)
  const [view, setView] = useState<View>({ mode: 'fit' })
  const [anim, setAnim] = useState(false)
  const [dragging, setDragging] = useState(false)

  const url = useMemo(() => toImageUrl(file.path, file.mtimeMs), [file.path, file.mtimeMs])
  const isVirtual = file.path.includes('|')
  const hdr = !isVideo && isHdr(file.path)
  const [exposure, setExposure] = useState(0)
  const drawHdr = useRef<((ev: number) => void) | null>(null)
  const needsPreview = !isVideo && NEEDS_PREVIEW.has(file.ext)
  const [previewSrc, setPreviewSrc] = useState<string | null>(null)

  // Flipping to another file (or closing) obsoletes the previous full-size
  // decode on the backend. Runs before the load effects below.
  useEffect(() => {
    bumpView()
    return () => bumpView()
  }, [file.path])

  // Images inside archives: original bytes → blob URL (keeps GIF/WebP
  // animation and full fidelity; the asset protocol cannot reach them).
  const [blobSrc, setBlobSrc] = useState<string | null>(null)
  useEffect(() => {
    setBlobSrc(null)
    if (!isVirtual || isVideo || needsPreview || hdr) return
    let dead = false
    let burl: string | null = null
    api
      .readImageBytes(file.path, gens.nav, gens.view)
      .then(buf => {
        if (dead) return
        setError(false)
        burl = URL.createObjectURL(new Blob([buf], { type: mimeFromPath(file.path) }))
        setBlobSrc(burl)
      })
      .catch(e => {
        if (dead) return
        const msg = String(e)
        if (msg.includes('password-required')) onPasswordNeeded?.(file.path, false)
        else if (msg.includes('password-wrong')) onPasswordNeeded?.(file.path, true)
        setError(true)
      })
    return () => {
      dead = true
      if (burl) URL.revokeObjectURL(burl)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path, isVirtual, isVideo, needsPreview, hdr, pwEpoch])

  // ---------- playback resume ("continue watching") ----------
  const resumeStartRef = useRef(0)
  const statusRef = useRef({ timePos: 0, duration: 0, paused: false })
  const lastSaveRef = useRef(0)

  const applyWebResume = useCallback(() => {
    const v = videoRef.current
    const r = resumeStartRef.current
    if (v && r > 10 && isFinite(v.duration) && r < v.duration * 0.95 && v.currentTime < 3) {
      v.currentTime = r
    }
  }, [])

  useEffect(() => {
    resumeStartRef.current = 0
    if (!isVideo) return
    let dead = false
    api
      .getResume(file.name)
      .then(r => {
        if (!dead && r && r > 10) {
          resumeStartRef.current = r
          applyWebResume()
        }
      })
      .catch(() => {})
    return () => {
      dead = true
    }
  }, [file.path, file.name, isVideo, applyWebResume])

  const saveResume = useCallback(
    (force = false) => {
      if (!isVideo) return
      const now = Date.now()
      if (!force && now - lastSaveRef.current < 4000) return
      lastSaveRef.current = now
      const s = statusRef.current
      if (s.duration > 0) void api.setResume(file.name, s.timePos, s.duration)
    },
    [isVideo, file.name]
  )

  // Persist the final position when leaving this file (navigate/close).
  useEffect(() => {
    if (!isVideo) return
    const name = file.name
    return () => {
      const s = statusRef.current
      if (s.duration > 0) void api.setResume(name, s.timePos, s.duration)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path])
  const [subUrl, setSubUrl] = useState<string | null>(null)
  const [nativeMode, setNativeMode] = useState(false)

  // Frosted-glass source for native playback: a heavily blurred poster
  // behind the surface holes, so the translucent bars sample "video-like"
  // content just as they do over the real <video> element.
  const [glassSrc, setGlassSrc] = useState<string | null>(null)
  useEffect(() => {
    let dead = false
    if (!nativeMode || !isVideo) {
      setGlassSrc(null)
      return
    }
    void getThumb(file, 512).then(r => {
      if (!dead) setGlassSrc(r.kind === 'thumb' ? r.src : null)
    })
    return () => {
      dead = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nativeMode, file.path, isVideo])
  const [nativeStatus, setNativeStatus] = useState({ timePos: 0, duration: 0, paused: false })
  const [seekDrag, setSeekDrag] = useState<number | null>(null)
  const [volume, setVolume] = useState(100)
  const nativeModeRef = useRef(false)
  nativeModeRef.current = nativeMode

  // ---------- chrome auto-hide (AFK) + fullscreen immersion ----------
  const [chrome, setChrome] = useState(true)
  const [isFs, setIsFs] = useState(false)
  const chromeRef = useRef(true)
  chromeRef.current = chrome
  const chromeTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const topBarRef = useRef<HTMLDivElement | null>(null)
  const nativeBarRef = useRef<HTMLDivElement | null>(null)
  const barHoverRef = useRef(false)
  const seekDragRef = useRef(false)
  seekDragRef.current = seekDrag !== null
  const armedRef = useRef(false)
  armedRef.current = isVideo || isFs

  const pokeChrome = useCallback(() => {
    setChrome(true)
    if (chromeTimer.current) clearTimeout(chromeTimer.current)
    const arm = () => {
      chromeTimer.current = setTimeout(() => {
        if (!armedRef.current) return
        if (barHoverRef.current || seekDragRef.current) {
          arm() // busy on the bar — check again later
          return
        }
        setChrome(false)
      }, CHROME_IDLE_MS)
    }
    arm()
  }, [])

  useEffect(() => {
    pokeChrome()
    const onAct = () => pokeChrome()
    window.addEventListener('mousemove', onAct)
    window.addEventListener('pointerdown', onAct)
    window.addEventListener('keydown', onAct)
    let dead = false
    let un: (() => void) | undefined
    void api.onNativeActivity(() => {
      if (!dead) pokeChrome()
    }).then(u => {
      if (dead) u()
      else un = u
    })
    const onFsChange = () => setIsFs(!!document.fullscreenElement)
    document.addEventListener('fullscreenchange', onFsChange)
    return () => {
      dead = true
      un?.()
      window.removeEventListener('mousemove', onAct)
      window.removeEventListener('pointerdown', onAct)
      window.removeEventListener('keydown', onAct)
      document.removeEventListener('fullscreenchange', onFsChange)
      if (chromeTimer.current) clearTimeout(chromeTimer.current)
    }
  }, [pokeChrome])

  // Re-show chrome when switching files or leaving auto-hide contexts.
  useEffect(() => {
    setChrome(true)
    pokeChrome()
  }, [file.path, isFs, pokeChrome])

  // Reset viewer state whenever the displayed file changes.
  useEffect(() => {
    setNat(null)
    setError(false)
    barHoverRef.current = false
    setRot(0)
    setView({ mode: 'fit' })
    setAnim(false)
    setDragging(false)
    setPreviewSrc(null)
    setNativeMode(false)
    setNativeStatus({ timePos: 0, duration: 0, paused: false })
    setSeekDrag(null)
    dragRef.current = null
    return () => {
      // Leaving this file (navigation/close/unmount): tear down any native
      // playback surface.
      if (nativeModeRef.current) void api.nativeStop().catch(() => {})
    }
  }, [file.path])

  // External subtitles for webview playback (mpv handles its own).
  useEffect(() => {
    if (!isVideo) return
    let dead = false
    let burl: string | null = null
    api
      .loadSubtitle(file.path)
      .then(vtt => {
        if (!dead && vtt) {
          burl = URL.createObjectURL(new Blob([vtt], { type: 'text/vtt' }))
          setSubUrl(burl)
        }
      })
      .catch(() => {})
    return () => {
      dead = true
      if (burl) URL.revokeObjectURL(burl)
      setSubUrl(null)
    }
  }, [file.path, isVideo])

  // TIFF/HEIC/…: decoded live in memory (no disk cache, per user preference).
  useEffect(() => {
    if (!needsPreview) return
    let dead = false
    let blobUrl: string | null = null
    api
      .decodeImageFrame(file.path, 2560, gens.nav, gens.view)
      .then(buf => {
        if (dead) return
        setError(false)
        blobUrl = URL.createObjectURL(new Blob([buf], { type: 'image/jpeg' }))
        setPreviewSrc(blobUrl)
      })
      .catch(e => {
        if (dead) return
        const msg = String(e)
        if (msg.includes('password-required')) onPasswordNeeded?.(file.path, false)
        else if (msg.includes('password-wrong')) onPasswordNeeded?.(file.path, true)
        setError(true)
      })
    return () => {
      dead = true
      if (blobUrl) URL.revokeObjectURL(blobUrl)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path, file.mtimeMs, needsPreview, pwEpoch])

  useEffect(() => {
    if (!hdr) return
    let dead = false
    const canvas = hdrCanvas.current
    if (!canvas) return
    setExposure(0)
    setError(false)
    setNat(null)
    api.decodeHdr(file.path, gens.nav, gens.view)
      .then(bytes => {
        if (dead) return
        const { width: w, height: h, draw } = hdrRenderer(canvas, bytes)
        draw(0)
        drawHdr.current = draw
        canvas.dataset.source = file.path
        setNat({ w, h })
        onDims(file.path, w, h)
      })
      .catch(e => {
        if (dead) return
        const msg = String(e)
        if (msg.includes('password-required')) onPasswordNeeded?.(file.path, false)
        else if (msg.includes('password-wrong')) onPasswordNeeded?.(file.path, true)
        setError(true)
      })
    return () => {
      dead = true
      drawHdr.current = null
      delete canvas.dataset.source
      canvas.width = canvas.height = 0
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hdr, file.path, file.mtimeMs, pwEpoch, hdrCanvas])

  useEffect(() => {
    if (!drawHdr.current) return
    const id = requestAnimationFrame(() => drawHdr.current?.(exposure))
    return () => cancelAnimationFrame(id)
  }, [exposure])

  const displaySrc = needsPreview ? previewSrc : isVirtual ? blobSrc : url

  useLayoutEffect(() => {
    const el = stageRef.current
    if (!el) return
    const ro = new ResizeObserver(() => setStage({ w: el.clientWidth, h: el.clientHeight }))
    ro.observe(el)
    setStage({ w: el.clientWidth, h: el.clientHeight })
    return () => ro.disconnect()
  }, [])

  // Dimensions in screen orientation (swapped when rotated 90/270°).
  const effDims = useMemo(() => {
    if (!nat) return null
    return rot % 180 !== 0 ? { w: nat.h, h: nat.w } : { w: nat.w, h: nat.h }
  }, [nat, rot])

  const fitScale = useMemo(() => {
    if (!effDims || stage.w === 0 || stage.h === 0) return 1
    // Images never upscale past 1:1. Videos always fill the stage
    // (aspect preserved) in windowed AND fullscreen — like any player.
    const pad = isFs || isVideo ? 0 : 48
    const s = Math.min((stage.w - pad) / effDims.w, (stage.h - pad) / effDims.h)
    return isVideo ? s : Math.min(s, 1)
  }, [effDims, stage, isFs, isVideo])

  const disp = view.mode === 'fit' ? { scale: fitScale, tx: 0, ty: 0 } : view
  const minScale = Math.max(0.01, Math.min(0.05, fitScale * 0.25))
  const maxScale = 16

  const clampPan = useCallback(
    (scale: number, tx: number, ty: number) => {
      if (!effDims) return { tx, ty }
      const w = effDims.w * scale
      const h = effDims.h * scale
      const mx = (w + stage.w) / 2 - 80
      const my = (h + stage.h) / 2 - 80
      return { tx: clamp(tx, -mx, mx), ty: clamp(ty, -my, my) }
    },
    [effDims, stage]
  )

  const zoomAt = useCallback(
    (clientX: number, clientY: number, targetScale: number, animate: boolean) => {
      const el = stageRef.current
      if (!el) return
      const rect = el.getBoundingClientRect()
      const px = clientX - rect.left - rect.width / 2
      const py = clientY - rect.top - rect.height / 2
      const s0 = disp.scale
      const s1 = clamp(targetScale, minScale, maxScale)
      const tx = px - (px - disp.tx) * (s1 / s0)
      const ty = py - (py - disp.ty) * (s1 / s0)
      const c = clampPan(s1, tx, ty)
      setAnim(animate)
      setView({ mode: 'free', scale: s1, tx: c.tx, ty: c.ty })
    },
    [disp, minScale, clampPan]
  )

  const zoomAtCenter = useCallback(
    (factor: number) => {
      const el = stageRef.current
      if (!el) return
      const rect = el.getBoundingClientRect()
      zoomAt(rect.left + rect.width / 2, rect.top + rect.height / 2, disp.scale * factor, true)
    },
    [zoomAt, disp.scale]
  )

  const doFit = useCallback(() => {
    setAnim(true)
    setView({ mode: 'fit' })
  }, [])

  const doActual = useCallback(() => {
    setAnim(true)
    setView({ mode: 'free', scale: 1, tx: 0, ty: 0 })
  }, [])

  const rotate = useCallback((delta: number) => {
    setAnim(true)
    setRot(r => (r + delta + 360) % 360)
    setView(v => (v.mode === 'free' ? { ...v, tx: 0, ty: 0 } : v))
  }, [])

  const navigate = useCallback(
    (dir: number) => {
      const n = media[index + dir]
      if (n) onNavigate(n.path)
    },
    [media, index, onNavigate]
  )

  const toggleFullscreen = useCallback(() => {
    try {
      if (document.fullscreenElement) void document.exitFullscreen()
      else void document.documentElement.requestFullscreen()
    } catch {
      /* not available on this webview */
    }
  }, [])

  // ---------- native (libmpv) playback for webview-unplayable videos ----------

  const nativeRect = useCallback(() => {
    const el = stageRef.current
    if (!el) return null
    const r = el.getBoundingClientRect()
    const dpr = window.devicePixelRatio || 1
    if (r.width < 40 || r.height < 40) return null
    return {
      x: Math.round(r.left * dpr),
      y: Math.round(r.top * dpr),
      w: Math.round(r.width * dpr),
      h: Math.round(r.height * dpr)
    }
  }, [])

  /// Cut the surface only where overlay controls actually are, measured from
  /// the live DOM — exact in every window size / fullscreen / DPI combo.
  const pushNativeClip = useCallback((chromeVisible: boolean) => {
    const stageEl = stageRef.current
    if (!stageEl) return
    if (!chromeVisible) {
      void api.nativeSetHoles([]).catch(() => {})
      return
    }
    const stageR = stageEl.getBoundingClientRect()
    const dpr = window.devicePixelRatio || 1
    const holes: Array<{ x: number; y: number; w: number; h: number; r: number }> = []
    const add = (el: HTMLElement | null, pad: number, radius: number) => {
      if (!el) return
      const r = el.getBoundingClientRect()
      if (r.width <= 0 || r.height <= 0) return
      holes.push({
        x: Math.round((r.left - stageR.left - pad) * dpr),
        y: Math.round((r.top - stageR.top - pad) * dpr),
        w: Math.round((r.width + pad * 2) * dpr),
        h: Math.round((r.height + pad * 2) * dpr),
        r: Math.round(radius * dpr)
      })
    }
    // Top bar spans the full width; give it square corners.
    add(topBarRef.current, 0, 0)
    // Control pill: a snug rounded hole.
    add(nativeBarRef.current, 4, 16)
    void api.nativeSetHoles(holes).catch(() => {})
  }, [])

  const tryNativePlay = useCallback(() => {
    const rect = nativeRect()
    if (!rect) {
      setError(true)
      return
    }
    api
      .nativePlay(file.path, rect.x, rect.y, rect.w, rect.h, resumeStartRef.current)
      .then(() => {
        setError(false)
        setNativeMode(true)
        void api.nativeSetVolume(volume).catch(() => {})
        pushNativeClip(chromeRef.current)
      })
      .catch(e => {
        api.log(`native playback failed: ${String(e)}`)
        setError(true)
      })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path, nativeRect, pushNativeClip])

  // Keep the native surface glued to the stage on resize / fullscreen
  // transitions. The clip region is absolute, so re-apply it after resizes.
  useEffect(() => {
    if (!nativeMode) return
    const rect = nativeRect()
    if (rect) void api.nativeSetRect(rect.x, rect.y, rect.w, rect.h).catch(() => {})
    pushNativeClip(chromeRef.current)
  }, [stage, nativeMode, isFs, nativeRect, pushNativeClip])

  // Chrome visibility only toggles the clipped strips — the surface rect
  // (and the picture) never changes.
  useEffect(() => {
    if (!nativeMode) return
    pushNativeClip(chrome)
  }, [chrome, nativeMode, pushNativeClip])

  // Formats the webview will never play — go straight to the native player.
  // For the rest, a watchdog catches silent stalls (e.g. Chromium demuxes an
  // MKV but cannot decode HEVC Main10 and never fires an error).
  const natRef = useRef(nat)
  natRef.current = nat
  const errorRef = useRef(error)
  errorRef.current = error
  useEffect(() => {
    if (!isVideo) return
    if (isVirtual) {
      // Playing straight out of archives isn't supported (no temp files).
      setError(true)
      return
    }
    if (WEBVIEW_HOPELESS.has(file.ext)) {
      // Fetch the resume point first so mpv can start right at it.
      void api
        .getResume(file.name)
        .then(r => {
          if (r && r > 10) resumeStartRef.current = r
        })
        .catch(() => {})
        .then(() => tryNativePlay())
      return
    }
    const t = setTimeout(() => {
      if (!nativeModeRef.current && !natRef.current && !errorRef.current) {
        api.log(`webview stall on ${file.name} — switching to native`)
        tryNativePlay()
      }
    }, 4000)
    return () => clearTimeout(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path, isVideo])

  // Poll playback status for the HTML control bar.
  useEffect(() => {
    if (!nativeMode) return
    let dead = false
    const tick = () => {
      void api
        .nativeStatus()
        .then(s => {
          if (!dead && s.active) {
            setNativeStatus({ timePos: s.timePos, duration: s.duration, paused: s.paused })
          }
        })
        .catch(() => {})
    }
    tick()
    const iv = setInterval(tick, 500)
    return () => {
      dead = true
      clearInterval(iv)
    }
  }, [nativeMode])

  // Mirror the latest status for save-on-exit + periodic persistence.
  useEffect(() => {
    statusRef.current = nativeStatus
    if (isVideo && !nativeStatus.paused && nativeStatus.duration > 0) saveResume()
  }, [nativeStatus, isVideo, saveResume])

  // Unified play/pause/seek/volume across both playback engines, so the
  // control bar (and behaviour) is identical for MP4-in-webview and
  // AVI/HEVC-in-mpv.
  const playerToggle = useCallback(() => {
    if (nativeModeRef.current) {
      setNativeStatus(s => {
        // Finished (paused at the last frame via keep-open): replay from
        // the start instead of un-pausing into nothing.
        if (s.paused && s.duration > 0 && s.timePos >= s.duration - 0.3) {
          void api.nativeSeek(0).catch(() => {})
          void api.nativePause(false).catch(() => {})
          return { ...s, timePos: 0, paused: false }
        }
        void api.nativePause(!s.paused).catch(() => {})
        return { ...s, paused: !s.paused }
      })
    } else {
      const v = videoRef.current
      if (!v) return
      if (v.paused) {
        if (v.ended || (isFinite(v.duration) && v.duration > 0 && v.currentTime >= v.duration - 0.3)) {
          v.currentTime = 0
        }
        void v.play().catch(() => {})
      } else {
        v.pause()
      }
    }
  }, [])

  const playerSeek = useCallback((position: number) => {
    if (nativeModeRef.current) {
      void api.nativeSeek(position).catch(() => {})
      setNativeStatus(s => ({ ...s, timePos: position }))
    } else {
      const v = videoRef.current
      if (v) v.currentTime = position
      setNativeStatus(s => ({ ...s, timePos: position }))
    }
  }, [])

  const playerSetVolume = useCallback((v: number) => {
    setVolume(v)
    if (nativeModeRef.current) void api.nativeSetVolume(v).catch(() => {})
    else if (videoRef.current) videoRef.current.volume = v / 100
  }, [])

  /** Instantly silence playback (used before closing). */
  const stopPlaybackNow = useCallback(() => {
    if (!isVideo) return
    if (nativeModeRef.current) void api.nativePause(true).catch(() => {})
    else videoRef.current?.pause()
  }, [isVideo])

  const closeNow = useCallback(() => {
    stopPlaybackNow()
    saveResume(true)
    onClose()
  }, [stopPlaybackNow, saveResume, onClose])

  const seekBy = useCallback(
    (delta: number) => {
      const s = statusRef.current
      const max = s.duration > 0 ? Math.max(0, s.duration - 0.5) : Number.MAX_SAFE_INTEGER
      playerSeek(clamp(s.timePos + delta, 0, max))
    },
    [playerSeek]
  )

  // Wheel zoom (images only) — native listener so preventDefault works.
  useEffect(() => {
    const el = stageRef.current
    if (!el || isVideo) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const factor = Math.exp(-e.deltaY * 0.0016)
      zoomAt(e.clientX, e.clientY, disp.scale * factor, false)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [zoomAt, disp.scale, isVideo])

  // Keyboard
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const targetIsVideo = e.target === videoRef.current
      if (hdr && e.target instanceof HTMLInputElement && e.target.type === 'range' &&
          (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) return
      if (hdr && drawHdr.current && (e.key === '[' || e.key === ']')) {
        e.preventDefault()
        setExposure(ev => clamp(Math.round(ev * 10 + (e.key === '[' ? -5 : 5)) / 10, -10, 10))
        return
      }
      if (e.altKey && e.key === 'Enter') {
        e.preventDefault()
        toggleFullscreen()
        return
      }
      switch (e.key) {
        case 'Escape':
          if (document.fullscreenElement) {
            e.preventDefault()
            void document.exitFullscreen()
            return
          }
          // Stop the sound instantly, then close.
          closeNow()
          return
        case 'ArrowLeft':
          if (isVideo) {
            e.preventDefault()
            seekBy(-10)
            return
          }
          if (targetIsVideo) return
          navigate(-1)
          return
        case 'ArrowRight':
          if (isVideo) {
            e.preventDefault()
            seekBy(10)
            return
          }
          if (targetIsVideo) return
          navigate(1)
          return
        case ' ':
          if (isVideo) {
            if (targetIsVideo) return
            e.preventDefault()
            playerToggle()
          } else {
            e.preventDefault()
            navigate(1)
          }
          return
        case '+':
        case '=':
          if (!isVideo) zoomAtCenter(1.25)
          return
        case '-':
          if (!isVideo) zoomAtCenter(1 / 1.25)
          return
        case '0':
          if (!isVideo) doFit()
          return
        case '1':
          if (!isVideo) doActual()
          return
        case 'r':
          if (!isVideo) rotate(90)
          return
        case 'R':
          if (!isVideo) rotate(-90)
          return
        case 'f':
        case 'F':
          toggleFullscreen()
          return
        case 'Delete':
          onTrashRequest(file.path)
          return
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [
    navigate,
    zoomAtCenter,
    doFit,
    doActual,
    rotate,
    toggleFullscreen,
    closeNow,
    onTrashRequest,
    file.path,
    isVideo,
    hdr,
    playerToggle,
    seekBy
  ])

  // Preload neighbouring images for instant navigation (videos are skipped —
  // spinning up decoders speculatively is not worth it).
  useEffect(() => {
    for (const di of [1, -1]) {
      const f = media[index + di]
      if (f && f.kind === 'image' && !isHdr(f.path) && !NEEDS_PREVIEW.has(f.ext) && !f.path.includes('|')) {
        const im = new Image()
        im.src = toImageUrl(f.path, f.mtimeMs)
      }
    }
  }, [media, index])

  const onPointerDown = (e: React.PointerEvent) => {
    if (isVideo || e.button !== 0) return
    e.preventDefault()
    const base = view.mode === 'fit' ? { scale: fitScale, tx: 0, ty: 0 } : view
    dragRef.current = { id: e.pointerId, sx: e.clientX, sy: e.clientY, tx: base.tx, ty: base.ty }
    if (view.mode === 'fit') setView({ mode: 'free', scale: fitScale, tx: 0, ty: 0 })
    setAnim(false)
    setDragging(true)
    e.currentTarget.setPointerCapture(e.pointerId)
  }

  const onPointerMove = (e: React.PointerEvent) => {
    const d = dragRef.current
    if (!d || e.pointerId !== d.id) return
    const c = clampPan(disp.scale, d.tx + e.clientX - d.sx, d.ty + e.clientY - d.sy)
    setView(v => (v.mode === 'free' ? { ...v, tx: c.tx, ty: c.ty } : v))
  }

  const onPointerUp = (e: React.PointerEvent) => {
    if (dragRef.current?.id === e.pointerId) {
      dragRef.current = null
      setDragging(false)
    }
  }

  const onDoubleClick = (e: React.MouseEvent) => {
    if (isVideo) return
    if (Math.abs(disp.scale - fitScale) < 0.001) zoomAt(e.clientX, e.clientY, 1, true)
    else doFit()
  }

  const zoomPct = Math.round(disp.scale * 100)
  const imageProps = {
    className: 'lb-img' + (anim && !dragging ? ' anim' : '') + (nat ? '' : ' pending'),
    style: nat ? {
      width: nat.w,
      height: nat.h,
      transform: `translate(${disp.tx}px, ${disp.ty}px) scale(${disp.scale}) rotate(${rot}deg)`
    } : undefined
  }

  return (
    <div
      className={
        'lightbox' +
        (isFs ? ' fs' : '') +
        (isVideo ? ' video' : '') +
        (nativeMode ? ' native' : '') +
        (chrome ? '' : ' chrome-hidden')
      }
      role="dialog"
      aria-modal="true"
    >
      <div
        ref={stageRef}
        className={
          'lb-stage' +
          (isVideo ? ' video' : '') +
          (!isVideo && settings.checkerboard ? ' checker' : '') +
          (dragging ? ' dragging' : '')
        }
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={onDoubleClick}
        onContextMenu={e => {
          e.preventDefault()
          onContextMenu(file.path, e.clientX, e.clientY)
        }}
      >
        {hdr && <canvas key={file.path} ref={hdrCanvas} aria-label={file.name} {...imageProps} hidden={error} />}
        {!error && !isVideo && !hdr && displaySrc && (
          <img
            key={file.path}
            src={displaySrc}
            alt=""
            draggable={false}
            {...imageProps}
            onLoad={e => {
              const im = e.currentTarget
              const w = im.naturalWidth || 1024
              const h = im.naturalHeight || 1024
              setNat({ w, h })
              onDims(file.path, w, h)
            }}
            onError={() => setError(true)}
          />
        )}
        {!error && isVideo && !nativeMode && !WEBVIEW_HOPELESS.has(file.ext) && (
          <video
            key={file.path}
            ref={videoRef}
            className={'lb-video' + (nat ? '' : ' pending')}
            src={url}
            autoPlay
            crossOrigin="anonymous"
            onLoadedMetadata={e => {
              const v = e.currentTarget
              if (v.videoWidth && v.videoHeight) {
                setNat({ w: v.videoWidth, h: v.videoHeight })
                onDims(file.path, v.videoWidth, v.videoHeight)
              }
              if (isFinite(v.duration)) {
                setNativeStatus(s => ({ ...s, duration: v.duration }))
              }
              v.volume = volume / 100
              void v.play().catch(() => {})
            }}
            onTimeUpdate={e => {
              const tp = e.currentTarget.currentTime
              setNativeStatus(s => ({ ...s, timePos: tp }))
            }}
            onDurationChange={e => {
              const d = e.currentTarget.duration
              if (isFinite(d)) setNativeStatus(s => ({ ...s, duration: d }))
            }}
            onPlay={() => setNativeStatus(s => ({ ...s, paused: false }))}
            onPause={() => setNativeStatus(s => ({ ...s, paused: true }))}
            onClick={playerToggle}
            onError={tryNativePlay}
          >
            {subUrl && <track src={subUrl} kind="subtitles" label="External" default />}
          </video>
        )}
        {!nat && !error && !nativeMode && <div className="lb-spinner" />}
        {error && (
          <div className="lb-error">
            <Icon name={isVideo ? 'film' : 'imageOff'} size={44} />
            <p>{isVideo && isVirtual ? t('archiveVideoHint') : t('decodeFail')}</p>
            {isVideo && !isVirtual && (
              <button
                className="btn primary"
                onClick={e => {
                  e.stopPropagation()
                  void api.openWithSystem(file.path).catch(() => {})
                }}
              >
                {t('playExternal')}
              </button>
            )}
          </div>
        )}
      </div>

      {nativeMode && glassSrc && (
        <img className="lb-glass" src={glassSrc} alt="" draggable={false} />
      )}

      <div className="lb-top" ref={topBarRef}>
        <div className="lb-title">
          <span className="lb-counter">
            {index + 1} / {media.length}
          </span>
          <span className="lb-name" title={file.name}>
            {file.name}
          </span>
        </div>
        <div className="lb-actions">
          {!isVideo && (
            <>
              <button className="lb-btn" title={t('zoomOut')} onClick={() => zoomAtCenter(1 / 1.25)}>
                <Icon name="zoomOut" />
              </button>
              <button className="lb-btn" title={t('zoomIn')} onClick={() => zoomAtCenter(1.25)}>
                <Icon name="zoomIn" />
              </button>
              <button
                className={'lb-btn' + (view.mode === 'fit' ? ' active' : '')}
                title={t('zoomFit')}
                onClick={doFit}
              >
                <Icon name="fit" />
              </button>
              <button
                className={
                  'lb-btn lb-100' + (view.mode === 'free' && Math.abs(disp.scale - 1) < 0.001 ? ' active' : '')
                }
                title={t('zoomActual')}
                onClick={doActual}
              >
                1:1
              </button>
              <span className="lb-div" />
              <button className="lb-btn" title={t('rotate')} onClick={() => rotate(90)}>
                <Icon name="rotate" />
              </button>
              <button
                className={'lb-btn' + (settings.checkerboard ? ' active' : '')}
                title={t('transparencyGrid')}
                onClick={() => updateSettings({ checkerboard: !settings.checkerboard })}
              >
                <Icon name="checker" />
              </button>
              <span className="lb-div" />
              <button className="lb-btn" title={t('copyImage')} onClick={() => onCopyImage(file.path)}>
                <Icon name="copy" />
              </button>
            </>
          )}
          <button className="lb-btn" title={t(revealKey)} onClick={() => onReveal(file.path)}>
            <Icon name="folderOpen" />
          </button>
          <button className="lb-btn danger" title={t(trashKey)} onClick={() => onTrashRequest(file.path)}>
            <Icon name="trash" />
          </button>
          <span className="lb-div" />
          <button className="lb-btn" title={t('fullscreen')} onClick={toggleFullscreen}>
            <Icon name="expand" />
          </button>
          <button className="lb-btn" title={t('closeViewer')} onClick={closeNow}>
            <Icon name="x" />
          </button>
        </div>
      </div>

      {index > 0 && (
        <button className="lb-nav prev" title={t('prev')} onClick={() => navigate(-1)}>
          <Icon name="chevronLeft" size={26} />
        </button>
      )}
      {index < media.length - 1 && (
        <button className="lb-nav next" title={t('next')} onClick={() => navigate(1)}>
          <Icon name="chevronRight" size={26} />
        </button>
      )}

      {!isVideo && (
        <div className={'lb-info' + (hdr && nat ? ' hdr-info' : '')}>
          {hdr && nat && (
            <div className="lb-exposure"
              onPointerEnter={() => { barHoverRef.current = true }}
              onPointerLeave={() => { barHoverRef.current = false }}
            >
              <label htmlFor="hdr-ev">{t('exposure')}</label>
              <input id="hdr-ev" type="range" min={-10} max={10} step={0.1}
                value={exposure} aria-valuetext={`${exposure.toFixed(1)} EV`}
                onChange={e => setExposure(e.currentTarget.valueAsNumber)}
                onDoubleClick={() => setExposure(0)}
              />
              <output htmlFor="hdr-ev">{exposure > 0 ? '+' : ''}{exposure.toFixed(1)} EV</output>
              <button className="lb-btn" aria-label={t('resetExposure')} title={t('resetExposure')}
                onClick={() => setExposure(0)}>
                <Icon name="refresh" size={15} />
              </button>
              <span className="lb-div" />
            </div>
          )}
          {nat && (
            <span>
              {nat.w} × {nat.h}
            </span>
          )}
          <span>{formatBytes(file.size)}</span>
          <span>{zoomPct}%</span>
        </div>
      )}
      {isVideo && !error && (
        <div
          className="lb-native-bar"
          ref={nativeBarRef}
          onMouseEnter={() => {
            barHoverRef.current = true
          }}
          onMouseLeave={() => {
            barHoverRef.current = false
          }}
        >
          <button className="lb-btn" title={t('playPause')} onClick={playerToggle}>
            <Icon name={nativeStatus.paused ? 'play' : 'pause'} size={16} />
          </button>
          <span className="lb-time">{formatDuration(seekDrag ?? nativeStatus.timePos)}</span>
          <input
            type="range"
            className="lb-seek"
            min={0}
            max={Math.max(1, nativeStatus.duration)}
            step={0.1}
            value={seekDrag ?? Math.min(nativeStatus.timePos, Math.max(1, nativeStatus.duration))}
            onChange={e => setSeekDrag(Number(e.target.value))}
            onPointerUp={() => {
              if (seekDrag !== null) {
                playerSeek(seekDrag)
                setSeekDrag(null)
              }
            }}
          />
          <span className="lb-time">{formatDuration(nativeStatus.duration)}</span>
          <span className="lb-div" />
          <Icon name="volume" size={15} className="lb-vol-ic" />
          <input
            type="range"
            className="lb-vol"
            min={0}
            max={100}
            step={1}
            value={volume}
            onChange={e => playerSetVolume(Number(e.target.value))}
          />
          <span className="lb-div" />
          <button className="lb-btn" title={t('fullscreen') + ' · Alt+Enter'} onClick={toggleFullscreen}>
            <Icon name="expand" size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
