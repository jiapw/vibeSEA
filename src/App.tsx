import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { AppSettings, DirListing, InitialState, OpenResult } from './types'
import { api } from './lib/ipc'
import { localeOf, makeT, resolveLang } from './lib/i18n'
import { AppCtx, type AppCtxValue } from './lib/context'
import { clamp, collator, dirname, isWithinRoot, sortMedia } from './lib/utils'
import { clearThumbMemo, thumbBucket } from './lib/thumbs'
import { bumpNav } from './lib/gens'
import { dragOutActive, noteDragOutDone } from './lib/dragout'
import { copyImageToClipboard } from './lib/copyImage'
import Sidebar from './components/Sidebar'
import Toolbar from './components/Toolbar'
import ImageGrid, { type GridHandle } from './components/ImageGrid'
import Lightbox from './components/Lightbox'
import SettingsModal from './components/SettingsModal'
import ConfirmDialog from './components/ConfirmDialog'
import StatusBar from './components/StatusBar'
import EmptyState from './components/EmptyState'
import Toasts, { type Toast } from './components/Toasts'
import ContextMenu, { type CtxMenuState } from './components/ContextMenu'
import FirstRunModal from './components/FirstRunModal'
import PasswordModal from './components/PasswordModal'
import Icon from './components/Icon'

interface Props {
  initial: InitialState
}

interface ConfirmState {
  title: string
  message: string
  confirmLabel: string
  danger: boolean
  onConfirm: () => void
}

let toastSeq = 1

export default function App({ initial }: Props) {
  // Launched as someone's "default program" for a media file: lightbox over
  // the containing folder, no tree panel, no workspace persistence.
  const viewerMode = initial.viewerMode
  const [settings, setSettings] = useState(initial.settings)
  const [roots, setRoots] = useState<string[]>(initial.initial?.roots ?? [])
  const [currentDir, setCurrentDir] = useState<string | null>(initial.initial?.dir ?? null)
  const [listing, setListing] = useState<DirListing | null>(null)
  const [loading, setLoading] = useState(false)
  const [selected, setSelected] = useState<string | null>(initial.initial?.select ?? null)
  const [lightboxPath, setLightboxPath] = useState<string | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [confirm, setConfirm] = useState<ConfirmState | null>(null)
  const [toasts, setToasts] = useState<Toast[]>([])
  const [dims, setDims] = useState<Record<string, { w: number; h: number }>>({})
  const [dragOver, setDragOver] = useState(false)
  const [ctxMenu, setCtxMenu] = useState<CtxMenuState | null>(null)
  const gridRef = useRef<GridHandle | null>(null)
  const hdrCanvas = useRef<HTMLCanvasElement | null>(null)
  const seqRef = useRef(0)

  // ---------- i18n ----------
  const lang = resolveLang(settings.language)
  const { t, tf } = useMemo(() => makeT(lang), [lang])
  const locale = localeOf(lang)

  // ---------- theme ----------
  useEffect(() => {
    const apply = () => {
      const resolved =
        settings.theme === 'system'
          ? window.matchMedia('(prefers-color-scheme: dark)').matches
            ? 'dark'
            : 'light'
          : settings.theme
      document.documentElement.dataset.theme = resolved
    }
    apply()
    void api.setWindowTheme(settings.theme).catch(() => {})
    if (settings.theme === 'system') {
      const mq = window.matchMedia('(prefers-color-scheme: dark)')
      mq.addEventListener('change', apply)
      return () => mq.removeEventListener('change', apply)
    }
  }, [settings.theme])

  // ---------- settings: apply immediately, persist debounced ----------
  const pendingPatch = useRef<Partial<AppSettings>>({})
  const patchTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const updateSettings = useCallback((patch: Partial<AppSettings>) => {
    setSettings(prev => ({ ...prev, ...patch }))
    pendingPatch.current = { ...pendingPatch.current, ...patch }
    if (patchTimer.current) clearTimeout(patchTimer.current)
    patchTimer.current = setTimeout(() => {
      const p = pendingPatch.current
      pendingPatch.current = {}
      patchTimer.current = null
      api.updateSettings(p).catch(() => {})
    }, 250)
  }, [])

  const toast = useCallback((kind: 'info' | 'error', text: string) => {
    const id = toastSeq++
    setToasts(prev => [...prev.slice(-2), { id, kind, text }])
    setTimeout(() => setToasts(prev => prev.filter(x => x.id !== id)), 4200)
  }, [])

  // ---------- directory loading ----------
  // Encrypted-archive password prompt (path = the real archive file).
  const [pwAsk, setPwAsk] = useState<{ path: string; wrong: boolean } | null>(null)
  const [pwEpoch, setPwEpoch] = useState(0)

  const loadDir = useCallback(
    async (dir: string, silent: boolean) => {
      const seq = ++seqRef.current
      if (!silent) setLoading(true)
      try {
        const l = await api.readDir(dir)
        if (seq !== seqRef.current) return
        setListing(l)
        if (l.needsPassword) setPwAsk({ path: dir.split('|')[0], wrong: false })
      } catch (e) {
        if (seq !== seqRef.current) return
        setListing({ path: dir, dirs: [], media: [], others: [], needsPassword: false })
        const msg = String(e)
        if (msg.includes('password-required')) {
          setPwAsk({ path: dir.split('|')[0], wrong: false })
        } else if (msg.includes('password-wrong')) {
          setPwAsk({ path: dir.split('|')[0], wrong: true })
        } else {
          toast('error', t('readFail'))
        }
      } finally {
        if (seq === seqRef.current) setLoading(false)
      }
    },
    [t, toast]
  )

  // Latest-value refs for stable event subscriptions.
  const currentDirRef = useRef(currentDir)
  currentDirRef.current = currentDir
  const loadDirRef = useRef(loadDir)
  loadDirRef.current = loadDir
  const selectedRef = useRef(selected)
  selectedRef.current = selected
  const lightboxRef = useRef(lightboxPath)
  lightboxRef.current = lightboxPath

  useEffect(() => {
    if (!currentDir) return
    // Obsolete every queued decode of the previous folder before loading.
    bumpNav()
    setDims({})
    setLightboxPath(null)
    setSelected(prev => (prev && dirname(prev, initial.sep) === currentDir ? prev : null))
    void loadDirRef.current(currentDir, false)
    api.watchDir(currentDir).catch(() => {})
    if (!viewerMode) updateSettings({ lastDir: currentDir })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentDir])

  // Persist the workspace root list.
  const firstRootsPersist = useRef(true)
  useEffect(() => {
    if (firstRootsPersist.current) {
      firstRootsPersist.current = false
      return
    }
    if (!viewerMode) updateSettings({ lastRoots: roots })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [roots])

  /** The workspace root containing the current folder. */
  const activeRoot = useMemo(() => {
    if (!currentDir) return roots[0] ?? null
    return roots.find(r => isWithinRoot(currentDir, r)) ?? roots[0] ?? null
  }, [roots, currentDir])

  const sortedMedia = useMemo(
    () => (listing ? sortMedia(listing.media, settings.sortBy, settings.sortAsc) : []),
    [listing, settings.sortBy, settings.sortAsc]
  )

  const sortedDirs = useMemo(
    () => (listing ? [...listing.dirs].sort((a, b) => collator.compare(a.name, b.name)) : []),
    [listing]
  )
  const sortedOthers = useMemo(
    () =>
      listing && settings.showAllFiles
        ? sortMedia(listing.others ?? [], settings.sortBy, settings.sortAsc)
        : [],
    [listing, settings.showAllFiles, settings.sortBy, settings.sortAsc]
  )
  const othersRef = useRef(sortedOthers)
  othersRef.current = sortedOthers
  const sortedRef = useRef(sortedMedia)
  sortedRef.current = sortedMedia

  const mediaCounts = useMemo(() => {
    let images = 0
    let videos = 0
    for (const m of sortedMedia) {
      if (m.kind === 'video') videos++
      else images++
    }
    return { images, videos }
  }, [sortedMedia])

  const lightboxIndex = useMemo(
    () => (lightboxPath ? sortedMedia.findIndex(i => i.path === lightboxPath) : -1),
    [lightboxPath, sortedMedia]
  )
  useEffect(() => {
    if (lightboxPath && lightboxIndex === -1) setLightboxPath(null)
  }, [lightboxIndex, lightboxPath])

  // ---------- open flows ----------
  const applyOpenResult = useCallback((r: OpenResult) => {
    setSettings({ ...r.settings, ...pendingPatch.current })
    setRoots(prev => (prev.includes(r.root) ? prev : [...prev, r.root]))
    setCurrentDir(r.dir)
    if (r.select) setSelected(r.select)
  }, [])

  const closeRoot = useCallback(
    (root: string) => {
      setRoots(prev => {
        const next = prev.filter(r => r !== root)
        setCurrentDir(cur => {
          if (cur && isWithinRoot(cur, root)) {
            const fallback = next[0] ?? null
            if (!fallback) {
              setListing(null)
              setSelected(null)
              setLightboxPath(null)
            }
            return fallback
          }
          return cur
        })
        return next
      })
    },
    []
  )

  const submitPassword = useCallback(
    async (pw: string) => {
      const target = pwAsk?.path
      if (!target) return
      try {
        await api.setArchivePassword(target, pw)
        const ok = await api.verifyArchivePassword(target)
        if (!ok) {
          setPwAsk({ path: target, wrong: true })
          return
        }
        setPwAsk(null)
        clearThumbMemo()
        setPwEpoch(n => n + 1)
        if (currentDirRef.current) void loadDirRef.current(currentDirRef.current, false)
      } catch {
        toast('error', t('readFail'))
      }
    },
    [pwAsk, toast, t]
  )

  const doOpenFolder = useCallback(async () => {
    try {
      const r = await api.selectFolder()
      if (r) applyOpenResult(r)
    } catch {
      toast('error', t('openFailed'))
    }
  }, [applyOpenResult, toast, t])
  const doOpenFolderRef = useRef(doOpenFolder)
  doOpenFolderRef.current = doOpenFolder

  const openPath = useCallback(
    async (p: string) => {
      try {
        const r = await api.openPath(p)
        if (r) applyOpenResult(r)
        else toast('error', t('openFailed'))
      } catch {
        toast('error', t('openFailed'))
      }
    },
    [applyOpenResult, toast, t]
  )
  const openPathRef = useRef(openPath)
  openPathRef.current = openPath

  // ---------- backend events ----------
  useEffect(() => {
    let dead = false
    const unsubs: Array<() => void> = []
    void api
      .onDirChanged(p => {
        if (p === currentDirRef.current) void loadDirRef.current(p, true)
      })
      .then(u => (dead ? u() : unsubs.push(u)))
    void api
      .onCommand(cmd => {
        if (cmd.type === 'open-folder') void doOpenFolderRef.current()
        else if (cmd.type === 'open-settings') setSettingsOpen(true)
      })
      .then(u => (dead ? u() : unsubs.push(u)))
    return () => {
      dead = true
      unsubs.forEach(u => u())
    }
  }, [])

  // ---------- native drag & drop ----------
  useEffect(() => {
    let dead = false
    let un: (() => void) | undefined
    void getCurrentWebview()
      .onDragDropEvent(ev => {
        if (dead) return
        const p = ev.payload
        if (p.type === 'enter' || p.type === 'over') setDragOver(true)
        else if (p.type === 'leave') setDragOver(false)
        else if (p.type === 'drop') {
          setDragOver(false)
          // Ignore our own drag-out landing back on the window.
          if (dragOutActive()) return
          if (p.paths.length > 0) void openPathRef.current(p.paths[0])
        }
      })
      .then(u => {
        if (dead) u()
        else un = u
      })
    return () => {
      dead = true
      un?.()
    }
  }, [])

  // OS drag-out completion (clears the click-suppression guard).
  useEffect(() => {
    let dead = false
    let un: (() => void) | undefined
    void api.onDragOutDone(() => noteDragOutDone()).then(u => {
      if (dead) u()
      else un = u
    })
    return () => {
      dead = true
      un?.()
    }
  }, [])

  // Suppress the webview's default context menu everywhere (Save as, Print,
  // …). Component-level handlers open our own menus where appropriate.
  useEffect(() => {
    const onCtx = (e: MouseEvent) => e.preventDefault()
    window.addEventListener('contextmenu', onCtx)
    return () => window.removeEventListener('contextmenu', onCtx)
  }, [])

  // Viewer mode: once the implicit folder listing is in, open the lightbox
  // on the launched file.
  const viewerOpened = useRef(false)
  useEffect(() => {
    if (!viewerMode || viewerOpened.current) return
    const target = initial.initial?.select
    if (!target) return
    if (!sortedMedia.some(m => m.path === target)) return
    viewerOpened.current = true
    setLightboxPath(target)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewerMode, sortedMedia])

  const settingsOpenRef = useRef(settingsOpen)
  settingsOpenRef.current = settingsOpen

  // ---------- global shortcuts ----------
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey
      if (mod && e.key.toLowerCase() === 'o') {
        e.preventDefault()
        void doOpenFolderRef.current()
      } else if (mod && e.key === ',') {
        e.preventDefault()
        setSettingsOpen(true)
      } else if (e.key === 'F5' || (mod && e.key.toLowerCase() === 'r')) {
        e.preventDefault()
        if (currentDirRef.current) void loadDirRef.current(currentDirRef.current, false)
      } else if (
        e.key === 'Escape' &&
        viewerMode &&
        lightboxRef.current === null &&
        !settingsOpenRef.current
      ) {
        // A viewer window behaves like a classic image viewer: Esc quits.
        void getCurrentWindow().close()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // ---------- actions ----------
  const requestTrash = useCallback(
    (path: string) => {
      const name = path.split(initial.sep).pop() ?? path
      const trashLabel = t(
        initial.platform === 'macos' ? 'trashMac' : initial.platform === 'windows' ? 'trashWindows' : 'trashLinux'
      )
      setConfirm({
        title: t('trashTitle'),
        message: tf('trashMsg', { name }),
        confirmLabel: trashLabel,
        danger: true,
        onConfirm: () => {
          setConfirm(null)
          void (async () => {
            try {
              await api.trashFile(path)
              if (lightboxRef.current === path) {
                const list = sortedRef.current
                const idx = list.findIndex(i => i.path === path)
                const next = list[idx + 1]?.path ?? list[idx - 1]?.path ?? null
                setLightboxPath(next)
              }
              if (selectedRef.current === path) setSelected(null)
              setListing(prev =>
                prev ? { ...prev, media: prev.media.filter(f => f.path !== path) } : prev
              )
              toast('info', tf('trashOk', { name }))
            } catch {
              toast('error', tf('trashFail', { name }))
            }
          })()
        }
      })
    },
    [t, tf, toast, initial.sep, initial.platform]
  )

  const doCopyImage = useCallback(
    async (path: string) => {
      try {
        const canvas = hdrCanvas.current
        await copyImageToClipboard(path, canvas?.dataset.source === path ? canvas : null)
        toast('info', t('copyOk'))
      } catch {
        toast('error', t('copyFail'))
      }
    },
    [t, toast]
  )

  const openCtxMenu = useCallback((path: string, x: number, y: number) => {
    setSelected(path)
    const kind =
      sortedRef.current.find(m => m.path === path)?.kind ??
      othersRef.current.find(m => m.path === path)?.kind ??
      'image'
    setCtxMenu({ path, kind, x, y })
  }, [])

  const openDirCtxMenu = useCallback((path: string, x: number, y: number) => {
    setCtxMenu({ path, kind: 'dir', x, y })
  }, [])

  // Guards single-click navigation against the second click of an
  // accidental double-click landing in the freshly rendered folder.
  const lastNavRef = useRef(0)
  const enterDir = useCallback((p: string) => {
    const now = performance.now()
    if (now - lastNavRef.current < 350) return
    lastNavRef.current = now
    setCurrentDir(p)
  }, [])

  const onDims = useCallback((p: string, w: number, h: number) => {
    setDims(prev => (prev[p] ? prev : { ...prev, [p]: { w, h } }))
  }, [])

  const doClearThumbCache = useCallback(async () => {
    try {
      await api.clearThumbCache()
      toast('info', t('cacheCleared'))
    } catch {
      toast('error', t('readFail'))
    }
  }, [toast, t])

  // ---------- screenshot flow (dev/testing only, via VIBESEA_SHOT_FLOW) ----------
  const dirsRef = useRef(sortedDirs)
  dirsRef.current = sortedDirs

  const shotRan = useRef(false)
  useEffect(() => {
    if (!initial.shotFlow || shotRan.current) return
    // droptest=<path>[;;<path>...] — replay OS file-drops through the same
    // openPath flow the drag&drop handler uses. Works with empty grids.
    if (initial.shotFlow.startsWith('droptest=')) {
      shotRan.current = true
      const targets = initial.shotFlow.slice('droptest='.length).split(';;').filter(Boolean)
      targets.forEach((p, i) => {
        setTimeout(() => void openPathRef.current(p), 3000 + i * 2500)
      })
      return
    }
    if (sortedMedia.length === 0) return
    shotRan.current = true
    const flow = initial.shotFlow
    setSelected(sortedMedia[0].path)
    if (flow.includes('dirmenu')) {
      setTimeout(() => {
        const d = dirsRef.current[0]
        if (d) openDirCtxMenu(d.path, 320, 190)
      }, 3000)
    }
    if (flow.includes('lightbox2')) {
      setTimeout(() => setLightboxPath(sortedRef.current[1]?.path ?? null), 3500)
    } else if (flow.includes('lightbox')) {
      setTimeout(() => setLightboxPath(sortedRef.current[0]?.path ?? null), 3500)
    }
    if (flow.includes('settings')) {
      setTimeout(() => {
        setLightboxPath(null)
        setSettingsOpen(true)
      }, 6000)
    }
  }, [sortedMedia, initial.shotFlow])

  // ---------- context value ----------
  const ctxValue: AppCtxValue = useMemo(
    () => ({
      t,
      tf,
      locale,
      settings,
      updateSettings,
      platform: initial.platform,
      sep: initial.sep,
      toast
    }),
    [t, tf, locale, settings, updateSettings, initial.platform, initial.sep, toast]
  )

  const selectedInfo = selected ? (sortedMedia.find(i => i.path === selected) ?? null) : null
  const bucket = thumbBucket(settings.thumbnailSize)

  // First-launch default-app prompt (regular windows only, never the viewer).
  const showFirstRun =
    initial.platform === 'windows' && !viewerMode && !settings.assocPrompted

  // ---------- render ----------
  if (roots.length === 0) {
    return (
      <AppCtx.Provider value={ctxValue}>
        <div className="app-shell">
          <div className="hero-wrap">
            <EmptyState
              big
              recents={settings.recentFolders}
              onOpenFolder={() => void doOpenFolder()}
              onOpenRecent={p => void openPath(p)}
            />
          </div>
          {dragOver && <DropVeil text={t('dropHint')} />}
          {showFirstRun && <FirstRunModal />}
          <Toasts items={toasts} />
        </div>
      </AppCtx.Provider>
    )
  }

  return (
    <AppCtx.Provider value={ctxValue}>
      <div className="app-shell">
        <Toolbar
          root={activeRoot ?? roots[0]}
          currentDir={currentDir ?? activeRoot ?? roots[0]}
          loading={loading}
          onNavigate={setCurrentDir}
          onRefresh={() => currentDir && void loadDir(currentDir, false)}
          onOpenFolder={() => void doOpenFolder()}
          onOpenSettings={() => setSettingsOpen(true)}
        />
        <div className="app-main">
          {!viewerMode && (
            <>
              <Sidebar
                roots={roots}
                currentDir={currentDir}
                listing={listing}
                width={settings.sidebarWidth}
                onSelectDir={setCurrentDir}
                onContextMenu={openDirCtxMenu}
                onCloseRoot={closeRoot}
              />
              <div
                className="sidebar-resizer"
                onPointerDown={e => {
                  e.preventDefault()
                  const startX = e.clientX
                  const startW = settings.sidebarWidth
                  const move = (ev: PointerEvent) =>
                    updateSettings({
                      sidebarWidth: clamp(Math.round(startW + ev.clientX - startX), 176, 480)
                    })
                  const up = () => {
                    window.removeEventListener('pointermove', move)
                    window.removeEventListener('pointerup', up)
                  }
                  window.addEventListener('pointermove', move)
                  window.addEventListener('pointerup', up)
                }}
              />
            </>
          )}
          <div className="content">
            {listing && sortedMedia.length === 0 && sortedDirs.length === 0 && !loading ? (
              <EmptyState big={false} />
            ) : (
              <ImageGrid
                ref={gridRef}
                dirs={sortedDirs}
                media={sortedMedia}
                others={sortedOthers}
                folderKey={`${currentDir ?? ''}::${pwEpoch}`}
                size={settings.thumbnailSize}
                bucket={bucket}
                fit={settings.thumbFit}
                selected={selected}
                keysDisabled={lightboxIndex >= 0 || settingsOpen || confirm !== null || pwAsk !== null}
                openOn={settings.openOn}
                onSelect={setSelected}
                onOpen={p => setLightboxPath(p)}
                onEnterDir={enterDir}
                onContextMenu={openCtxMenu}
                onDirContextMenu={openDirCtxMenu}
                onDims={onDims}
                onTrashRequest={requestTrash}
                onSizeDelta={d =>
                  updateSettings({ thumbnailSize: clamp(settings.thumbnailSize + d, 80, 400) })
                }
                onOpenOther={p => {
                  if (p.includes('|')) toast('info', t('archiveOtherHint'))
                  else void api.openWithSystem(p).catch(() => toast('error', t('openFailed')))
                }}
              />
            )}
          </div>
        </div>
        <StatusBar
          imageCount={mediaCounts.images}
          videoCount={mediaCounts.videos}
          folderCount={listing?.dirs.length ?? 0}
          fileCount={sortedOthers.length}
          loading={loading}
          selected={selectedInfo}
          dims={selectedInfo ? (dims[selectedInfo.path] ?? null) : null}
        />

        {lightboxIndex >= 0 && (
          <Lightbox
            hdrCanvas={hdrCanvas}
            media={sortedMedia}
            index={lightboxIndex}
            onClose={() => {
              setLightboxPath(null)
              gridRef.current?.focus()
            }}
            onNavigate={p => {
              setLightboxPath(p)
              setSelected(p)
            }}
            onTrashRequest={requestTrash}
            onCopyImage={p => void doCopyImage(p)}
            onReveal={p => void api.revealInFolder(p).catch(() => {})}
            onContextMenu={openCtxMenu}
            onDims={onDims}
            onPasswordNeeded={(p, wrong) => setPwAsk({ path: p.split('|')[0], wrong })}
            pwEpoch={pwEpoch}
          />
        )}

        {settingsOpen && (
          <SettingsModal
            version={initial.version}
            onClearCache={() => void doClearThumbCache()}
            onClose={() => setSettingsOpen(false)}
          />
        )}
        {confirm && <ConfirmDialog {...confirm} onCancel={() => setConfirm(null)} />}
        {ctxMenu && (
          <ContextMenu
            state={ctxMenu}
            onClose={() => setCtxMenu(null)}
            onAction={(action, path) => {
              setCtxMenu(null)
              if (action === 'open') setLightboxPath(path)
              else if (action === 'enter') enterDir(path)
              else if (action === 'open-explorer') void api.openInExplorer(path).catch(() => {})
              else if (action === 'open-external') void api.openWithSystem(path).catch(() => {})
              else if (action === 'reveal') void api.revealInFolder(path).catch(() => {})
              else if (action === 'copy-path')
                void api
                  .copyText(path)
                  .then(() => toast('info', t('pathCopied')))
                  .catch(() => {})
              else if (action === 'copy-image') void doCopyImage(path)
              else if (action === 'trash') requestTrash(path)
            }}
          />
        )}
        {dragOver && <DropVeil text={t('dropHint')} />}
        {pwAsk && (
          <PasswordModal
            path={pwAsk.path}
            wrong={pwAsk.wrong}
            onSubmit={p => void submitPassword(p)}
            onCancel={() => setPwAsk(null)}
          />
        )}
        {showFirstRun && <FirstRunModal />}
        <Toasts items={toasts} />
      </div>
    </AppCtx.Provider>
  )
}

function DropVeil({ text }: { text: string }) {
  return (
    <div className="drop-veil">
      <div className="drop-box">
        <Icon name="folderPlus" size={28} />
        <span>{text}</span>
      </div>
    </div>
  )
}
