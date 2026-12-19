import { useApp } from '../lib/context'
import { api } from '../lib/ipc'
import LogoMark from './LogoMark'

/**
 * First-launch prompt: offer to register VibeSEA as the default opener for
 * images / videos / both. Answering (or dismissing) is remembered; the same
 * switches live on in Settings → System integration.
 */
export default function FirstRunModal() {
  const { t, updateSettings, toast } = useApp()

  const pick = (images: boolean, videos: boolean) => {
    updateSettings({ assocPrompted: true })
    if (!images && !videos) return
    void (async () => {
      try {
        if (images) await api.setFileAssoc(true, true)
        if (videos) await api.setFileAssoc(false, true)
        toast('info', t('assocDone'))
      } catch {
        toast('error', t('integrationFail'))
      }
    })()
  }

  return (
    <div className="modal-backdrop">
      <div className="modal firstrun-modal">
        <div className="modal-body firstrun-body">
          <LogoMark size={46} />
          <h2>{t('firstRunTitle')}</h2>
          <p>{t('firstRunBody')}</p>
          <div className="firstrun-actions">
            <button className="btn" onClick={() => pick(true, false)}>
              {t('frImages')}
            </button>
            <button className="btn" onClick={() => pick(false, true)}>
              {t('frVideos')}
            </button>
            <button className="btn primary" onClick={() => pick(true, true)}>
              {t('frBoth')}
            </button>
            <button className="btn" onClick={() => pick(false, false)}>
              {t('frLater')}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}
