import { createContext, useContext } from 'react'
import type { MsgKey } from './i18n'
import type { AppSettings, Platform } from '../types'

export interface AppCtxValue {
  t: (k: MsgKey) => string
  tf: (k: MsgKey, vars: Record<string, string | number>) => string
  locale: string
  settings: AppSettings
  updateSettings: (patch: Partial<AppSettings>) => void
  platform: Platform
  sep: string
  toast: (kind: 'info' | 'error', text: string) => void
}

export const AppCtx = createContext<AppCtxValue | null>(null)

export function useApp(): AppCtxValue {
  const v = useContext(AppCtx)
  if (!v) throw new Error('AppCtx is missing')
  return v
}
