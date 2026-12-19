import { useApp } from '../lib/context'
import { formatBytes, formatDate } from '../lib/utils'
import type { MediaFileInfo } from '../types'

interface Props {
  imageCount: number
  videoCount: number
  folderCount: number
  fileCount: number
  loading: boolean
  selected: MediaFileInfo | null
  dims: { w: number; h: number } | null
}

export default function StatusBar({
  imageCount,
  videoCount,
  folderCount,
  fileCount,
  loading,
  selected,
  dims
}: Props) {
  const { t, tf, locale } = useApp()
  return (
    <div className="statusbar">
      <div className="status-left">
        {loading ? (
          <span>{t('loading')}</span>
        ) : (
          <span>
            {tf('imagesN', { n: imageCount })}
            {videoCount > 0 && <> · {tf('videosN', { n: videoCount })}</>} ·{' '}
            {tf('foldersN', { n: folderCount })}
            {fileCount > 0 && <> · {tf('filesN', { n: fileCount })}</>}
          </span>
        )}
      </div>
      <div className="status-right">
        {selected && (
          <span className="status-sel" title={selected.path}>
            <span className="status-name">{selected.name}</span>
            {dims && (
              <>
                {' · '}
                {dims.w}×{dims.h}
              </>
            )}
            {' · '}
            {formatBytes(selected.size)}
            {' · '}
            {formatDate(selected.mtimeMs, locale)}
          </span>
        )}
      </div>
    </div>
  )
}
