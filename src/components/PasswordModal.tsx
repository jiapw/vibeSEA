import { useEffect, useRef, useState } from 'react'
import { useApp } from '../lib/context'
import { basename } from '../lib/utils'
import Icon from './Icon'

interface Props {
  /** Real archive file path (no virtual suffix). */
  path: string
  wrong: boolean
  onSubmit: (password: string) => void
  onCancel: () => void
}

/** Password prompt for encrypted archives. */
export default function PasswordModal({ path, wrong, onSubmit, onCancel }: Props) {
  const { t, tf, sep } = useApp()
  const [value, setValue] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    inputRef.current?.focus()
  }, [])
  useEffect(() => {
    if (wrong) inputRef.current?.select()
  }, [wrong])

  const submit = () => {
    if (value.length > 0) onSubmit(value)
  }

  return (
    <div
      className="modal-backdrop"
      onMouseDown={e => {
        if (e.target === e.currentTarget) onCancel()
      }}
    >
      <div className="modal pw-modal">
        <div className="modal-body pw-body">
          <div className="pw-ic">
            <Icon name="archive" size={30} />
          </div>
          <h2>{t('pwTitle')}</h2>
          <p className="pw-name">{tf('pwPrompt', { name: basename(path, sep) })}</p>
          <input
            ref={inputRef}
            type="password"
            className="pw-input"
            value={value}
            placeholder={t('pwPlaceholder')}
            onChange={e => setValue(e.target.value)}
            onKeyDown={e => {
              e.stopPropagation()
              if (e.key === 'Enter') submit()
              else if (e.key === 'Escape') onCancel()
            }}
          />
          {wrong && <div className="pw-wrong">{t('pwWrong')}</div>}
          <div className="pw-hint">{t('pwRemember')}</div>
          <div className="pw-actions">
            <button className="btn" onClick={onCancel}>
              {t('cancel')}
            </button>
            <button className="btn primary" disabled={value.length === 0} onClick={submit}>
              {t('pwOk')}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}
