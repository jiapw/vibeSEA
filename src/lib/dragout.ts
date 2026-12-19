import { api } from './ipc'

/**
 * OS drag-out: dragging a grid tile past a small threshold starts a native
 * file drag (Explorer drop = copy). While a drag-out is running we must
 * 1) suppress the synthetic click that may follow it (it would open the
 *    file/folder), and
 * 2) ignore our own window's drop events (dropping onto VibeSEA itself
 *    would otherwise "open" the dragged file as a workspace target).
 */
let active = false
let lastEnd = 0

export function dragOutActive(): boolean {
  return active
}

/** True right after a drag ended — used to swallow the trailing click. */
export function dragOutJustEnded(): boolean {
  return active || Date.now() - lastEnd < 400
}

export function noteDragOutDone(): void {
  active = false
  lastEnd = Date.now()
}

/**
 * Call from a tile's mousedown. Watches the pointer; once it travels more
 * than 7px with the button held, hands the file to the OS drag loop.
 */
export function armDragOut(e: React.MouseEvent, path: string): void {
  if (e.button !== 0) return
  if (path.includes('|')) return // entries inside archives have no real file
  const sx = e.clientX
  const sy = e.clientY
  const move = (ev: MouseEvent) => {
    if (Math.abs(ev.clientX - sx) + Math.abs(ev.clientY - sy) <= 7) return
    cleanup()
    active = true
    void api
      .startFileDrag([path])
      .catch(() => {})
      .finally(() => {
        // The backend also emits dragout-done; this is the safety net.
        setTimeout(noteDragOutDone, 100)
      })
  }
  const up = () => cleanup()
  const cleanup = () => {
    window.removeEventListener('mousemove', move)
    window.removeEventListener('mouseup', up)
  }
  window.addEventListener('mousemove', move)
  window.addEventListener('mouseup', up)
}
