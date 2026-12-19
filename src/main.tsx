import React from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import { api } from './lib/ipc'
import './styles/global.css'

api
  .getInitialState()
  .then(initial => {
    createRoot(document.getElementById('root')!).render(
      <React.StrictMode>
        <App initial={initial} />
      </React.StrictMode>
    )
  })
  .catch(e => {
    const pre = document.createElement('pre')
    pre.style.cssText = 'color:#f66;padding:2rem;font-family:monospace;white-space:pre-wrap'
    pre.textContent = 'VibeSEA failed to start: ' + String(e)
    document.body.appendChild(pre)
  })
