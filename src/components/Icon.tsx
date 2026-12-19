import type { ReactElement } from 'react'

export type IconName =
  | 'chevronRight'
  | 'chevronLeft'
  | 'file'
  | 'folder'
  | 'folderOpen'
  | 'folderPlus'
  | 'image'
  | 'imageOff'
  | 'refresh'
  | 'gear'
  | 'arrowUp'
  | 'arrowDown'
  | 'x'
  | 'zoomIn'
  | 'zoomOut'
  | 'fit'
  | 'expand'
  | 'rotate'
  | 'checker'
  | 'trash'
  | 'copy'
  | 'link'
  | 'alert'
  | 'play'
  | 'pause'
  | 'volume'
  | 'film'
  | 'archive'

const PATHS: Record<IconName, ReactElement> = {
  chevronRight: <path d="m9 6 6 6-6 6" />,
  file: (
    <>
      <path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5L14.5 2z" />
      <path d="M14 2v6h6" />
    </>
  ),
  chevronLeft: <path d="m15 6-6 6 6 6" />,
  folder: (
    <path d="M3 6.8A1.8 1.8 0 0 1 4.8 5h3.6c.5 0 1 .2 1.4.6l1.4 1.4h8A1.8 1.8 0 0 1 21 8.8v9.4a1.8 1.8 0 0 1-1.8 1.8H4.8A1.8 1.8 0 0 1 3 18.2Z" />
  ),
  folderOpen: (
    <>
      <path d="M3 18V6.8A1.8 1.8 0 0 1 4.8 5h3.6c.5 0 1 .2 1.4.6l1.4 1.4h6A1.8 1.8 0 0 1 19 8.8v1.8" />
      <path d="M3 18l2.2-6.2a1.8 1.8 0 0 1 1.7-1.2H21l-2.3 6.6a1.8 1.8 0 0 1-1.7 1.2H3.4A1.4 1.4 0 0 1 3 18Z" />
    </>
  ),
  folderPlus: (
    <>
      <path d="M3 6.8A1.8 1.8 0 0 1 4.8 5h3.6c.5 0 1 .2 1.4.6l1.4 1.4h8A1.8 1.8 0 0 1 21 8.8v9.4a1.8 1.8 0 0 1-1.8 1.8H4.8A1.8 1.8 0 0 1 3 18.2Z" />
      <path d="M12 11.5v5M9.5 14h5" />
    </>
  ),
  image: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <circle cx="8.8" cy="10" r="1.6" />
      <path d="m21 15.5-4.4-4.4a1.6 1.6 0 0 0-2.2 0L7 18.5" />
    </>
  ),
  imageOff: (
    <>
      <path d="m3 3 18 18" />
      <path d="M9.5 5H19a2 2 0 0 1 2 2v9.5" />
      <path d="M20.4 19.4a2 2 0 0 1-1.4.6H5a2 2 0 0 1-2-2V7c0-.6.2-1.1.6-1.4" />
    </>
  ),
  refresh: (
    <>
      <path d="M21 12a9 9 0 1 1-9-9c2.5 0 4.8 1 6.4 2.6L21 8" />
      <path d="M21 3v5h-5" />
    </>
  ),
  gear: (
    <>
      <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  arrowUp: (
    <>
      <path d="M12 19V5" />
      <path d="m5 12 7-7 7 7" />
    </>
  ),
  arrowDown: (
    <>
      <path d="M12 5v14" />
      <path d="m19 12-7 7-7-7" />
    </>
  ),
  x: <path d="M18 6 6 18M6 6l12 12" />,
  zoomIn: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="m20.5 20.5-4.6-4.6M11 8.2v5.6M8.2 11h5.6" />
    </>
  ),
  zoomOut: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="m20.5 20.5-4.6-4.6M8.2 11h5.6" />
    </>
  ),
  fit: (
    <>
      <path d="M8.5 3.5H5A1.5 1.5 0 0 0 3.5 5v3.5M15.5 3.5H19A1.5 1.5 0 0 1 20.5 5v3.5M8.5 20.5H5A1.5 1.5 0 0 1 3.5 19v-3.5M15.5 20.5H19a1.5 1.5 0 0 0 1.5-1.5v-3.5" />
      <rect x="8.5" y="9.5" width="7" height="5" rx="1" />
    </>
  ),
  expand: (
    <path d="M8.5 3.5H5A1.5 1.5 0 0 0 3.5 5v3.5M15.5 3.5H19A1.5 1.5 0 0 1 20.5 5v3.5M8.5 20.5H5A1.5 1.5 0 0 1 3.5 19v-3.5M15.5 20.5H19a1.5 1.5 0 0 0 1.5-1.5v-3.5" />
  ),
  rotate: (
    <>
      <path d="M3 12a9 9 0 1 1 2.6 6.4" />
      <path d="M3 21v-5h5" />
    </>
  ),
  checker: (
    <>
      <rect x="4" y="4" width="7" height="7" rx="1" />
      <rect x="13" y="13" width="7" height="7" rx="1" />
      <rect x="13" y="4" width="7" height="7" rx="1" opacity="0.35" />
      <rect x="4" y="13" width="7" height="7" rx="1" opacity="0.35" />
    </>
  ),
  trash: (
    <>
      <path d="M4 7h16" />
      <path d="M9.5 7V5.5A1.5 1.5 0 0 1 11 4h2a1.5 1.5 0 0 1 1.5 1.5V7" />
      <path d="M6 7l.8 11.2a2 2 0 0 0 2 1.8h6.4a2 2 0 0 0 2-1.8L18 7" />
      <path d="M10 11v5M14 11v5" />
    </>
  ),
  copy: (
    <>
      <rect x="9" y="9" width="11" height="11" rx="2" />
      <path d="M5.5 14.5H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7.5a2 2 0 0 1 2 2v.5" />
    </>
  ),
  link: (
    <>
      <path d="M10 13.5a4 4 0 0 0 6 .4l2.5-2.5a4 4 0 1 0-5.7-5.7L11.5 7" />
      <path d="M14 10.5a4 4 0 0 0-6-.4L5.5 12.6a4 4 0 1 0 5.7 5.7l1.3-1.3" />
    </>
  ),
  alert: (
    <>
      <path d="M12 3.5 2.5 20h19Z" />
      <path d="M12 10v4M12 17.2v.3" />
    </>
  ),
  play: <path d="M8 5.5v13l11-6.5Z" fill="currentColor" stroke="none" />,
  pause: (
    <>
      <rect x="7" y="5.5" width="3.4" height="13" rx="1" fill="currentColor" stroke="none" />
      <rect x="13.6" y="5.5" width="3.4" height="13" rx="1" fill="currentColor" stroke="none" />
    </>
  ),
  volume: (
    <>
      <path d="M4 9.5v5h3.2L12 18.5v-13L7.2 9.5Z" />
      <path d="M15.5 9a4.2 4.2 0 0 1 0 6M18 6.8a7.6 7.6 0 0 1 0 10.4" />
    </>
  ),
  film: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.5" />
      <path d="M7.5 4.5v15M16.5 4.5v15M3.5 9.5h4M3.5 14.5h4M16.5 9.5h4M16.5 14.5h4" />
    </>
  ),
  archive: (
    <>
      <rect x="3.5" y="7.5" width="17" height="12" rx="2" />
      <path d="M3.5 7.5 5.4 4.5h13.2l1.9 3" />
      <path d="M10 11h4" />
    </>
  )
}

interface Props {
  name: IconName
  size?: number
  className?: string
}

export default function Icon({ name, size = 16, className }: Props) {
  return (
    <svg
      className={className}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {PATHS[name]}
    </svg>
  )
}
