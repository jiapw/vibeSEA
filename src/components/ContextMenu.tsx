import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useApp } from '../lib/context'
import type { MediaKind } from '../types'
import Icon, { type IconName } from './Icon'

export interface CtxMenuState {
  path: string
  kind: MediaKind | 'dir'
  x: number
  y: number
}

export type CtxAction =
  | 'open'
  | 'enter'
  | 'reveal'
  | 'open-explorer'
  | 'open-external'
  | 'copy-path'
  | 'copy-image'
  | 'trash'

interface Props {
  state: CtxMenuState
  onClose: () => void
  onAction: (a: CtxAction, path: string) => void
}

export default function ContextMenu({ state, onClose, onAction }: Props) {
  const { t, platform } = useApp()
  const ref = useRef<HTMLDivElement | null>(null)
  const [pos, setPos] = useState({ x: state.x, y: state.y })

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const r = el.getBoundingClientRect()
    setPos({
      x: Math.max(4, Math.min(state.x, window.innerWidth - r.width - 8)),
      y: Math.max(4, Math.min(state.y, window.innerHeight - r.height - 8))
    })
  }, [state])

  useEffect(() => {
    const close = () => onClose()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        onClose()
      }
    }
    window.addEventListener('blur', close)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('blur', close)
      window.removeEventListener('keydown', onKey, true)
    }
  }, [onClose])

  const revealKey =
    platform === 'macos' ? 'revealMacos' : platform === 'windows' ? 'revealWindows' : 'revealLinux'
  const openDirKey =
    platform === 'macos' ? 'openDirMacos' : platform === 'windows' ? 'openDirWindows' : 'openDirLinux'
  const trashKey =
    platform === 'macos' ? 'trashMac' : platform === 'windows' ? 'trashWindows' : 'trashLinux'

  const isVirtual = state.path.includes('|')

  const item = (a: CtxAction, icon: IconName, label: string, danger = false) => (
    <button className={'ctx-item' + (danger ? ' danger' : '')} onClick={() => onAction(a, state.path)}>
      <Icon name={icon} size={14} />
      <span>{label}</span>
    </button>
  )

  return (
    <div
      className="ctx-backdrop"
      onMouseDown={e => {
        if (e.target === e.currentTarget) onClose()
      }}
      onContextMenu={e => {
        e.preventDefault()
        onClose()
      }}
    >
      <div ref={ref} className="ctx-menu" style={{ left: pos.x, top: pos.y }}>
        {state.kind === 'dir' ? (
          <>
            {item('enter', 'folder', t('ctxOpen'))}
            {item('open-explorer', 'folderOpen', t(openDirKey))}
            <div className="ctx-sep" />
            {item('copy-path', 'link', t('copyPath'))}
          </>
        ) : state.kind === 'other' ? (
          <>
            {!isVirtual && item('open-external', 'file', t('ctxOpen'))}
            {item('reveal', 'folderOpen', t(revealKey))}
            <div className="ctx-sep" />
            {item('copy-path', 'link', t('copyPath'))}
            {!isVirtual && (
              <>
                <div className="ctx-sep" />
                {item('trash', 'trash', t(trashKey), true)}
              </>
            )}
          </>
        ) : (
          <>
            {item('open', state.kind === 'video' ? 'play' : 'image', t('ctxOpen'))}
            {state.kind === 'video' && !isVirtual && item('open-external', 'film', t('playExternal'))}
            {item('reveal', 'folderOpen', t(revealKey))}
            <div className="ctx-sep" />
            {item('copy-path', 'link', t('copyPath'))}
            {state.kind === 'image' && item('copy-image', 'copy', t('copyImage'))}
            {!isVirtual && (
              <>
                <div className="ctx-sep" />
                {item('trash', 'trash', t(trashKey), true)}
              </>
            )}
          </>
        )}
      </div>
    </div>
  )
}
