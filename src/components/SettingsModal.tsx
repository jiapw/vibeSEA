import { useCallback, useEffect, useState } from 'react'
import { api } from '../lib/ipc'
import { useApp } from '../lib/context'
import type { IntegrationStatus, LangSetting, ThemeSetting } from '../types'
import Icon from './Icon'
import LogoMark from './LogoMark'

interface Props {
  version: string
  onClearCache: () => void
  onClose: () => void
}

export default function SettingsModal({ version, onClearCache, onClose }: Props) {
  const { t, settings, updateSettings, platform, toast } = useApp()

  // Shell integration reflects registry truth, not stored settings.
  const [integ, setInteg] = useState<IntegrationStatus | null>(null)
  useEffect(() => {
    if (platform === 'macos') return
    api
      .integrationStatus()
      .then(setInteg)
      .catch(() => setInteg(null))
  }, [platform])

  const applyInteg = useCallback(
    (fn: () => Promise<void>) => {
      void fn()
        .then(() => api.integrationStatus().then(setInteg))
        .then(() => toast('info', t('assocDone')))
        .catch(() => toast('error', t('integrationFail')))
    },
    [toast, t]
  )

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        onClose()
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [onClose])

  const themeOptions: Array<{ v: ThemeSetting; label: string }> = [
    { v: 'dark', label: t('themeDark') },
    { v: 'light', label: t('themeLight') },
    { v: 'system', label: t('themeSystem') }
  ]

  return (
    <div
      className="modal-backdrop"
      onMouseDown={e => {
        if (e.target === e.currentTarget) onClose()
      }}
    >
      <div className="modal settings-modal">
        <div className="modal-head">
          <h2>{t('settings')}</h2>
          <button className="icon-btn" onClick={onClose} title={t('close')}>
            <Icon name="x" />
          </button>
        </div>
        <div className="modal-body">
          <section>
            <h3>{t('appearance')}</h3>
            <div className="field">
              <label>{t('theme')}</label>
              <div className="segmented">
                {themeOptions.map(o => (
                  <button
                    key={o.v}
                    className={settings.theme === o.v ? 'on' : ''}
                    onClick={() => updateSettings({ theme: o.v })}
                  >
                    {o.label}
                  </button>
                ))}
              </div>
            </div>
            <div className="field">
              <label>{t('language')}</label>
              <div className="select-wrap block">
                <select
                  value={settings.language}
                  onChange={e => updateSettings({ language: e.target.value as LangSetting })}
                >
                  <option value="system">{t('langSystem')}</option>
                  <option value="en">English</option>
                  <option value="zh-CN">简体中文</option>
                </select>
              </div>
            </div>
          </section>

          <section>
            <h3>{t('thumbnails')}</h3>
            <div className="field">
              <label>
                {t('thumbSize')}
                <span className="field-value">{settings.thumbnailSize}px</span>
              </label>
              <input
                type="range"
                min={80}
                max={400}
                step={4}
                value={settings.thumbnailSize}
                onChange={e => updateSettings({ thumbnailSize: Number(e.target.value) })}
              />
            </div>
            <div className="field">
              <label>{t('thumbStyle')}</label>
              <div className="segmented">
                <button
                  className={settings.thumbFit === 'contain' ? 'on' : ''}
                  onClick={() => updateSettings({ thumbFit: 'contain' })}
                >
                  {t('fitContain')}
                </button>
                <button
                  className={settings.thumbFit === 'cover' ? 'on' : ''}
                  onClick={() => updateSettings({ thumbFit: 'cover' })}
                >
                  {t('fitCover')}
                </button>
              </div>
            </div>
          </section>

          <section>
            <h3>{t('browsing')}</h3>
            <div className="field">
              <label>{t('openMode')}</label>
              <div className="segmented">
                <button
                  className={settings.openOn === 'single' ? 'on' : ''}
                  onClick={() => updateSettings({ openOn: 'single' })}
                >
                  {t('openSingle')}
                </button>
                <button
                  className={settings.openOn === 'double' ? 'on' : ''}
                  onClick={() => updateSettings({ openOn: 'double' })}
                >
                  {t('openDouble')}
                </button>
              </div>
            </div>
            <ToggleField
              label={t('showAllFiles')}
              value={settings.showAllFiles}
              onChange={v => updateSettings({ showAllFiles: v })}
            />
            <ToggleField
              label={t('showHidden')}
              value={settings.showHiddenFolders}
              onChange={v => updateSettings({ showHiddenFolders: v })}
            />
            <ToggleField
              label={t('restoreLast')}
              value={settings.restoreLastFolder}
              onChange={v => updateSettings({ restoreLastFolder: v })}
            />
            <ToggleField
              label={t('transparencyGrid')}
              value={settings.checkerboard}
              onChange={v => updateSettings({ checkerboard: v })}
            />
            <div className="field cache-field">
              <button className="btn" onClick={onClearCache}>
                {t('clearThumbCache')}
              </button>
            </div>
          </section>

          <section>
            <h3>{t('integration')}</h3>
            {platform === 'macos' ? (
              <div className="field-hint">{t('integrationMac')}</div>
            ) : (
              <>
                <ToggleField
                  label={t('assocImages')}
                  value={integ?.assocImages ?? false}
                  onChange={v => applyInteg(() => api.setFileAssoc(true, v))}
                />
                <ToggleField
                  label={t('assocVideos')}
                  value={integ?.assocVideos ?? false}
                  onChange={v => applyInteg(() => api.setFileAssoc(false, v))}
                />
                {platform === 'windows' && (
                  <>
                    <ToggleField
                      label={t('ctxMenu')}
                      value={integ?.contextMenu ?? false}
                      onChange={v => applyInteg(() => api.setContextMenu(v, t('ctxMenuLabel')))}
                    />
                    <div className="field-hint">{t('ctxMenuHint')}</div>
                  </>
                )}
              </>
            )}
          </section>

          <section>
            <h3>{t('about')}</h3>
            <div className="about-row">
              <LogoMark size={42} />
              <div>
                <div className="about-name">
                  VibeSEA <span className="about-ver">v{version}</span>
                </div>
                <div className="about-line">
                  {t('aboutLine')} · {platform}
                </div>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  )
}

function ToggleField({
  label,
  value,
  onChange
}: {
  label: string
  value: boolean
  onChange: (v: boolean) => void
}) {
  return (
    <label className="field toggle-field">
      <span>{label}</span>
      <span className={'switch' + (value ? ' on' : '')}>
        <input type="checkbox" checked={value} onChange={e => onChange(e.target.checked)} />
      </span>
    </label>
  )
}
