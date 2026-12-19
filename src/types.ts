export type SortBy = 'name' | 'mtime' | 'size' | 'ext'
export type ThumbFit = 'contain' | 'cover'
export type ThemeSetting = 'dark' | 'light' | 'system'
export type LangSetting = 'system' | 'en' | 'zh-CN'
export type Platform = 'windows' | 'macos' | 'linux'

export interface AppSettings {
  thumbnailSize: number
  thumbFit: ThumbFit
  sortBy: SortBy
  sortAsc: boolean
  theme: ThemeSetting
  language: LangSetting
  showHiddenFolders: boolean
  showAllFiles: boolean
  restoreLastFolder: boolean
  openOn: 'single' | 'double'
  lastRoot: string | null
  lastDir: string | null
  lastRoots: string[]
  recentFolders: string[]
  sidebarWidth: number
  checkerboard: boolean
  assocPrompted: boolean
}

export interface IntegrationStatus {
  assocImages: boolean
  assocVideos: boolean
  contextMenu: boolean
  supported: boolean
}

export interface DirEntryInfo {
  name: string
  path: string
  kind: 'dir' | 'archive'
}

export type MediaKind = 'image' | 'video' | 'other'

export interface MediaFileInfo {
  name: string
  path: string
  size: number
  mtimeMs: number
  ext: string
  kind: MediaKind
}

export interface DirListing {
  path: string
  dirs: DirEntryInfo[]
  media: MediaFileInfo[]
  others: MediaFileInfo[]
  needsPassword: boolean
}

export type ThumbStatus =
  | { status: 'ready'; thumb: string; width: number | null; height: number | null }
  | { status: 'original' }
  | { status: 'posterNeeded' }

export interface OpenTarget {
  roots: string[]
  dir: string
  select: string | null
}

export interface OpenResult {
  root: string
  dir: string
  select: string | null
  settings: AppSettings
}

export interface InitialState {
  settings: AppSettings
  platform: Platform
  sep: string
  version: string
  initial: OpenTarget | null
  shotFlow: string | null
  viewerMode: boolean
}
