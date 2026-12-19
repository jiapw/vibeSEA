import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState
} from 'react'
import type { ReactElement } from 'react'
import type { DirEntryInfo, MediaFileInfo, ThumbFit } from '../types'
import { toImageUrl } from '../lib/ipc'
import { getThumb, type ThumbOutcome } from '../lib/thumbs'
import { armDragOut, dragOutJustEnded } from '../lib/dragout'
import Icon from './Icon'

export interface GridHandle {
  focus(): void
}

interface Props {
  dirs: DirEntryInfo[]
  media: MediaFileInfo[]
  /** Non-media files, rendered after archives ("show all files"). */
  others: MediaFileInfo[]
  folderKey: string
  size: number
  bucket: number
  fit: ThumbFit
  selected: string | null
  keysDisabled: boolean
  openOn: 'single' | 'double'
  onSelect: (path: string | null) => void
  onOpen: (path: string) => void
  onEnterDir: (path: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
  onDirContextMenu: (path: string, x: number, y: number) => void
  onDims: (path: string, w: number, h: number) => void
  onTrashRequest: (path: string) => void
  onSizeDelta: (d: number) => void
  onOpenOther: (path: string) => void
}

const PADDING = 14
const GAP = 6

const ImageGrid = forwardRef<GridHandle, Props>(function ImageGrid(props, ref) {
  const {
    dirs,
    media,
    others,
    folderKey,
    size,
    bucket,
    fit,
    selected,
    keysDisabled,
    openOn,
    onSelect,
    onOpen,
    onEnterDir,
    onContextMenu,
    onDirContextMenu,
    onDims,
    onTrashRequest,
    onSizeDelta,
    onOpenOther
  } = props

  // Grid order: real directories → images/videos → archives → other files.
  const realDirs = useMemo(() => dirs.filter(d => d.kind !== 'archive'), [dirs])
  const archives = useMemo(() => dirs.filter(d => d.kind === 'archive'), [dirs])

  const scrollerRef = useRef<HTMLDivElement | null>(null)
  const rafRef = useRef(0)
  const [viewport, setViewport] = useState({ w: 0, h: 0 })
  const [scrollTop, setScrollTop] = useState(0)

  useImperativeHandle(ref, () => ({ focus: () => scrollerRef.current?.focus() }), [])

  useLayoutEffect(() => {
    const el = scrollerRef.current
    if (!el) return
    const ro = new ResizeObserver(() => setViewport({ w: el.clientWidth, h: el.clientHeight }))
    ro.observe(el)
    setViewport({ w: el.clientWidth, h: el.clientHeight })
    return () => ro.disconnect()
  }, [])

  useEffect(() => {
    const el = scrollerRef.current
    if (el) el.scrollTop = 0
    setScrollTop(0)
  }, [folderKey])

  const onScroll = useCallback(() => {
    const el = scrollerRef.current
    if (!el) return
    cancelAnimationFrame(rafRef.current)
    rafRef.current = requestAnimationFrame(() => setScrollTop(el.scrollTop))
  }, [])

  // Ctrl/Cmd + wheel resizes thumbnails. Native listener: React's synthetic
  // wheel handlers are passive and cannot preventDefault.
  const onSizeDeltaRef = useRef(onSizeDelta)
  onSizeDeltaRef.current = onSizeDelta
  useEffect(() => {
    const el = scrollerRef.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      onSizeDeltaRef.current(e.deltaY < 0 ? 12 : -12)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [])

  const total = realDirs.length + media.length + archives.length + others.length
  const cols = Math.max(1, Math.floor((viewport.w - PADDING * 2 + GAP) / (size + GAP)))
  const colW = Math.max(60, Math.floor((viewport.w - PADDING * 2 - (cols - 1) * GAP) / cols))
  const rowH = size + GAP
  const rows = Math.ceil(total / cols)
  const totalH = rows > 0 ? PADDING * 2 + rows * rowH - GAP : 0

  const firstRow = Math.max(0, Math.floor((scrollTop - PADDING) / rowH) - 2)
  const lastRow = Math.min(Math.max(0, rows - 1), Math.ceil((scrollTop + viewport.h - PADDING) / rowH) + 1)

  const selectedIndex = useMemo(
    () => (selected ? media.findIndex(i => i.path === selected) : -1),
    [media, selected]
  )

  const scrollIndexIntoView = useCallback(
    (mediaIdx: number) => {
      const el = scrollerRef.current
      if (!el || cols <= 0) return
      const row = Math.floor((mediaIdx + realDirs.length) / cols)
      const top = PADDING + row * rowH
      const bottom = top + rowH
      if (top < el.scrollTop) el.scrollTop = Math.max(0, top - PADDING)
      else if (bottom > el.scrollTop + el.clientHeight) el.scrollTop = bottom - el.clientHeight + PADDING
    },
    [cols, rowH, realDirs.length]
  )

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (keysDisabled || media.length === 0) return
    if (e.ctrlKey || e.metaKey || e.altKey) return
    const cur = selectedIndex
    const visRows = Math.max(1, Math.floor(viewport.h / rowH))
    let next = -1
    switch (e.key) {
      case 'ArrowRight':
        next = cur < 0 ? 0 : Math.min(cur + 1, media.length - 1)
        break
      case 'ArrowLeft':
        next = cur < 0 ? 0 : Math.max(cur - 1, 0)
        break
      case 'ArrowDown':
        next = cur < 0 ? 0 : Math.min(cur + cols, media.length - 1)
        break
      case 'ArrowUp':
        next = cur < 0 ? 0 : Math.max(cur - cols, 0)
        break
      case 'Home':
        next = 0
        break
      case 'End':
        next = media.length - 1
        break
      case 'PageDown':
        next = cur < 0 ? 0 : Math.min(cur + cols * visRows, media.length - 1)
        break
      case 'PageUp':
        next = cur < 0 ? 0 : Math.max(cur - cols * visRows, 0)
        break
      case 'Enter':
        if (cur >= 0) {
          e.preventDefault()
          onOpen(media[cur].path)
        }
        return
      case 'Delete':
        if (cur >= 0) {
          e.preventDefault()
          onTrashRequest(media[cur].path)
        }
        return
      case 'Escape':
        onSelect(null)
        return
      default:
        return
    }
    e.preventDefault()
    if (next >= 0) {
      onSelect(media[next].path)
      scrollIndexIntoView(next)
    }
  }

  const cells: ReactElement[] = []
  if (total > 0 && viewport.w > 0) {
    for (let r = firstRow; r <= lastRow; r++) {
      for (let c = 0; c < cols; c++) {
        const i = r * cols + c
        if (i >= total) break
        const top = PADDING + r * rowH
        const left = PADDING + c * (colW + GAP)
        const archiveStart = realDirs.length + media.length
        const otherStart = archiveStart + archives.length
        if (i < realDirs.length) {
          const d = realDirs[i]
          cells.push(
            <FolderCell
              key={d.path}
              dir={d}
              top={top}
              left={left}
              width={colW}
              height={size}
              openOn={openOn}
              onEnter={onEnterDir}
              onContextMenu={onDirContextMenu}
            />
          )
        } else if (i < archiveStart) {
          const f = media[i - realDirs.length]
          cells.push(
            <Cell
              key={`${folderKey}::${f.path}`}
              file={f}
              top={top}
              left={left}
              width={colW}
              height={size}
              bucket={bucket}
              fit={fit}
              selected={f.path === selected}
              openOn={openOn}
              onSelect={onSelect}
              onOpen={onOpen}
              onContextMenu={onContextMenu}
              onDims={onDims}
            />
          )
        } else if (i < otherStart) {
          const d = archives[i - archiveStart]
          cells.push(
            <FolderCell
              key={d.path}
              dir={d}
              top={top}
              left={left}
              width={colW}
              height={size}
              openOn={openOn}
              onEnter={onEnterDir}
              onContextMenu={onDirContextMenu}
            />
          )
        } else {
          const f = others[i - otherStart]
          cells.push(
            <FileCell
              key={f.path}
              file={f}
              top={top}
              left={left}
              width={colW}
              height={size}
              openOn={openOn}
              onOpen={onOpenOther}
              onContextMenu={onContextMenu}
            />
          )
        }
      }
    }
  }

  return (
    <div
      ref={scrollerRef}
      className={'grid-scroller' + (openOn === 'single' ? ' open-single' : '')}
      tabIndex={0}
      onScroll={onScroll}
      onKeyDown={onKeyDown}
      onMouseDown={e => {
        const t = e.target as HTMLElement
        if (t === e.currentTarget || t.classList.contains('grid-canvas')) onSelect(null)
      }}
    >
      <div className="grid-canvas" style={{ height: totalH }}>
        {cells}
      </div>
    </div>
  )
})

export default ImageGrid

interface CellProps {
  file: MediaFileInfo
  top: number
  left: number
  width: number
  height: number
  bucket: number
  fit: ThumbFit
  selected: boolean
  openOn: 'single' | 'double'
  onSelect: (path: string) => void
  onOpen: (path: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
  onDims: (path: string, w: number, h: number) => void
}

const Cell = memo(function Cell({
  file,
  top,
  left,
  width,
  height,
  bucket,
  fit,
  selected,
  openOn,
  onSelect,
  onOpen,
  onContextMenu,
  onDims
}: CellProps) {
  const [outcome, setOutcome] = useState<ThumbOutcome | null>(null)
  const [loaded, setLoaded] = useState(false)
  const [broken, setBroken] = useState(false)

  useEffect(() => {
    let dead = false
    setOutcome(null)
    setLoaded(false)
    setBroken(false)
    void getThumb(file, bucket).then(r => {
      if (dead) return
      setOutcome(r)
      if (r.kind === 'thumb' && r.width && r.height) onDims(file.path, r.width, r.height)
    })
    return () => {
      dead = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file.path, file.mtimeMs, file.kind, bucket])

  const src =
    outcome?.kind === 'thumb'
      ? outcome.src
      : outcome?.kind === 'original'
        ? toImageUrl(file.path, file.mtimeMs)
        : null

  const showPlaceholder = broken || outcome?.kind === 'none'

  return (
    <div
      className={'cell' + (selected ? ' selected' : '')}
      style={{ transform: `translate(${left}px, ${top}px)`, width }}
      onMouseDown={e => {
        if (e.button === 0) {
          onSelect(file.path)
          armDragOut(e, file.path)
        }
      }}
      onClick={e => {
        if (openOn === 'single' && e.button === 0 && !dragOutJustEnded()) onOpen(file.path)
      }}
      onDoubleClick={() => {
        if (openOn === 'double' && !dragOutJustEnded()) onOpen(file.path)
      }}
      onContextMenu={e => {
        e.preventDefault()
        e.stopPropagation()
        onContextMenu(file.path, e.clientX, e.clientY)
      }}
    >
      <div className={'thumb ' + fit} style={{ height }}>
        {showPlaceholder ? (
          <div className="thumb-broken">
            <Icon name={file.kind === 'video' ? 'film' : 'imageOff'} size={26} />
          </div>
        ) : src ? (
          <img
            src={src}
            loading="lazy"
            decoding="async"
            draggable={false}
            alt=""
            className={loaded ? 'loaded' : ''}
            onLoad={e => {
              setLoaded(true)
              if (outcome?.kind === 'original') {
                const im = e.currentTarget
                onDims(file.path, im.naturalWidth, im.naturalHeight)
              }
            }}
            onError={() => setBroken(true)}
          />
        ) : null}
        {file.kind === 'video' && !showPlaceholder && (
          <span className="play-badge">
            <Icon name="play" size={13} />
          </span>
        )}
        <span className="ext-badge">{file.ext.toUpperCase()}</span>
        <div className="tile-name">{file.name}</div>
      </div>
    </div>
  )
})

/** Non-media file: generic document tile, opens with the system default. */
const FileCell = memo(function FileCell({
  file,
  top,
  left,
  width,
  height,
  openOn,
  onOpen,
  onContextMenu
}: {
  file: MediaFileInfo
  top: number
  left: number
  width: number
  height: number
  openOn: 'single' | 'double'
  onOpen: (path: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
}) {
  return (
    <div
      className="cell file-cell"
      style={{ transform: `translate(${left}px, ${top}px)`, width }}
      onMouseDown={e => armDragOut(e, file.path)}
      onClick={() => {
        if (openOn === 'single' && !dragOutJustEnded()) onOpen(file.path)
      }}
      onDoubleClick={() => {
        if (openOn === 'double' && !dragOutJustEnded()) onOpen(file.path)
      }}
      onContextMenu={e => {
        e.preventDefault()
        e.stopPropagation()
        onContextMenu(file.path, e.clientX, e.clientY)
      }}
    >
      <div className="thumb folder file-tile" style={{ height }}>
        <Icon name="file" size={Math.round(Math.min(56, Math.max(26, height * 0.26)))} />
        {file.ext && <span className="ext-badge">{file.ext.toUpperCase()}</span>}
        <div className="tile-name">{file.name}</div>
      </div>
    </div>
  )
})

const FolderCell = memo(function FolderCell({
  dir,
  top,
  left,
  width,
  height,
  openOn,
  onEnter,
  onContextMenu
}: {
  dir: DirEntryInfo
  top: number
  left: number
  width: number
  height: number
  openOn: 'single' | 'double'
  onEnter: (path: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
}) {
  return (
    <div
      className="cell folder-cell"
      style={{ transform: `translate(${left}px, ${top}px)`, width }}
      onMouseDown={e => armDragOut(e, dir.path)}
      onClick={() => {
        if (openOn === 'single' && !dragOutJustEnded()) onEnter(dir.path)
      }}
      onDoubleClick={() => {
        if (openOn === 'double' && !dragOutJustEnded()) onEnter(dir.path)
      }}
      onContextMenu={e => {
        e.preventDefault()
        e.stopPropagation()
        onContextMenu(dir.path, e.clientX, e.clientY)
      }}
    >
      <div className="thumb folder" style={{ height }}>
        <Icon
          name={dir.kind === 'archive' ? 'archive' : 'folder'}
          size={Math.round(Math.min(64, Math.max(28, height * 0.3)))}
        />
        <div className="tile-name">{dir.name}</div>
      </div>
    </div>
  )
})
