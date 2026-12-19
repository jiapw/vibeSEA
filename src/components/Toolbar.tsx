import { useMemo } from 'react'
import { useApp } from '../lib/context'
import { basename, pathSegments } from '../lib/utils'
import type { SortBy } from '../types'
import Icon from './Icon'

interface Props {
  root: string
  currentDir: string
  loading: boolean
  onNavigate: (dir: string) => void
  onRefresh: () => void
  onOpenFolder: () => void
  onOpenSettings: () => void
}

export default function Toolbar({
  root,
  currentDir,
  loading,
  onNavigate,
  onRefresh,
  onOpenFolder,
  onOpenSettings
}: Props) {
  const { t, settings, updateSettings, sep } = useApp()

  const crumbs = useMemo(() => {
    const items = [{ name: basename(root, sep), path: root }]
    if (currentDir !== root && currentDir.startsWith(root)) {
      items.push(...pathSegments(root, currentDir))
    } else if (currentDir !== root) {
      items.push({ name: basename(currentDir, sep), path: currentDir })
    }
    return items
  }, [root, currentDir, sep])

  return (
    <div className="toolbar">
      <button className="icon-btn" title={t('openFolder')} onClick={onOpenFolder}>
        <Icon name="folderPlus" size={17} />
      </button>
      <div className="crumbs">
        {crumbs.map((c, i) => (
          <span key={c.path} className="crumb-wrap">
            {i > 0 && <span className="crumb-sep">›</span>}
            <button
              className={'crumb' + (i === crumbs.length - 1 ? ' current' : '')}
              onClick={() => onNavigate(c.path)}
              title={c.path}
            >
              {c.name}
            </button>
          </span>
        ))}
      </div>
      <div className="toolbar-right">
        <button
          className={'icon-btn' + (loading ? ' spinning' : '')}
          title={t('refresh')}
          onClick={onRefresh}
        >
          <Icon name="refresh" size={15} />
        </button>
        <div className="select-wrap">
          <select
            className="sort-select"
            title={t('sortTip')}
            value={settings.sortBy}
            onChange={e => updateSettings({ sortBy: e.target.value as SortBy })}
          >
            <option value="name">{t('sortName')}</option>
            <option value="mtime">{t('sortDate')}</option>
            <option value="size">{t('sortSize')}</option>
            <option value="ext">{t('sortType')}</option>
          </select>
        </div>
        <button
          className="icon-btn"
          title={settings.sortAsc ? t('sortAsc') : t('sortDesc')}
          onClick={() => updateSettings({ sortAsc: !settings.sortAsc })}
        >
          <Icon name={settings.sortAsc ? 'arrowUp' : 'arrowDown'} size={14} />
        </button>
        <div className="toolbar-div" />
        <div className="size-slider" title={t('thumbSize')}>
          <Icon name="image" size={12} />
          <input
            type="range"
            min={80}
            max={400}
            step={4}
            value={settings.thumbnailSize}
            onChange={e => updateSettings({ thumbnailSize: Number(e.target.value) })}
          />
          <Icon name="image" size={17} />
        </div>
        <div className="toolbar-div" />
        <button className="icon-btn" title={t('settings')} onClick={onOpenSettings}>
          <Icon name="gear" size={16} />
        </button>
      </div>
    </div>
  )
}
