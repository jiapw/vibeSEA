import { useApp } from '../lib/context'
import { basename } from '../lib/utils'
import Icon from './Icon'
import LogoMark from './LogoMark'

interface Props {
  big: boolean
  recents?: string[]
  onOpenFolder?: () => void
  onOpenRecent?: (p: string) => void
}

export default function EmptyState({ big, recents = [], onOpenFolder, onOpenRecent }: Props) {
  const { t, sep } = useApp()

  if (!big) {
    return (
      <div className="empty small">
        <Icon name="image" size={38} />
        <h3>{t('noImages')}</h3>
        <p>{t('noImagesHint')}</p>
      </div>
    )
  }

  return (
    <div className="empty hero">
      <LogoMark size={88} />
      <h1>VibeSEA</h1>
      <p className="hero-hint">{t('emptyHint')}</p>
      <button className="btn primary big" onClick={onOpenFolder}>
        <Icon name="folderPlus" size={16} /> {t('openFolder')}
      </button>
      {recents.length > 0 && (
        <div className="recents">
          <div className="recents-head">{t('recent')}</div>
          {recents.slice(0, 6).map(p => (
            <button key={p} className="recent-item" onClick={() => onOpenRecent?.(p)} title={p}>
              <Icon name="folder" size={14} />
              <span className="recent-name">{basename(p, sep)}</span>
              <span className="recent-path">{p}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
