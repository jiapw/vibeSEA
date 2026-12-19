import { api } from './ipc'

/**
 * Cooperative-cancellation generations, mirrored into the Rust backend.
 * Bumping `nav` (folder change) obsoletes every queued thumbnail/decode of
 * the previous folder; bumping `view` (viewer open/navigate/close) obsoletes
 * stale full-size decodes. Jobs carry the generation they were started for
 * and the backend refuses/aborts them once the counter moves on.
 */
export const gens = { nav: 1, view: 1 }

function push(): void {
  void api.setGens(gens.nav, gens.view).catch(() => {})
}

/** Folder changed — everything queued for the old folder is stale. */
export function bumpNav(): void {
  gens.nav++
  gens.view++
  push()
}

/** Viewer opened / flipped to another file / closed. */
export function bumpView(): void {
  gens.view++
  push()
}
