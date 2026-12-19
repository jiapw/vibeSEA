import { useCallback, useEffect, useRef, useState } from 'react'
import type { ReactElement } from 'react'
import type { DirEntryInfo, DirListing } from '../types'
import { api } from '../lib/ipc'
import { useApp } from '../lib/context'
import { basename, collator, isArchiveName, isWithinRoot, pathSegments } from '../lib/utils'
import Icon from './Icon'

interface NodeState {
  children: DirEntryInfo[] | null
  expanded: boolean
  loading: boolean
  failed: boolean
}

interface Props {
  roots: string[]
  currentDir: string | null
  listing: DirListing | null
  width: number
  onSelectDir: (p: string) => void
  onContextMenu: (path: string, x: number, y: number) => void
  onCloseRoot: (root: string) => void
}

const EMPTY_NODE: NodeState = { children: null, expanded: false, loading: false, failed: false }

const sortDirs = (dirs: DirEntryInfo[]) => [...dirs].sort((a, b) => collator.compare(a.name, b.name))

export default function Sidebar({
  roots,
  currentDir,
  listing,
  width,
  onSelectDir,
  onContextMenu,
  onCloseRoot
}: Props) {
  const { t, settings, sep } = useApp()
  const [nodes, setNodes] = useState<Map<string, NodeState>>(new Map())
  const nodesRef = useRef(nodes)
  nodesRef.current = nodes

  const setNode = useCallback((path: string, patch: Partial<NodeState>) => {
    setNodes(prev => {
      const next = new Map(prev)
      const cur = next.get(path) ?? EMPTY_NODE
      next.set(path, { ...cur, ...patch })
      return next
    })
  }, [])

  const loadChildren = useCallback(
    (path: string) => {
      setNode(path, { loading: true, failed: false, expanded: true })
      api
        .readDir(path, true)
        .then(l => setNode(path, { children: sortDirs(l.dirs), loading: false }))
        .catch(() => setNode(path, { loading: false, failed: true, children: [] }))
    },
    [setNode]
  )

  // Load newly added roots (auto-expanded).
  const loadedRoots = useRef<Set<string>>(new Set())
  useEffect(() => {
    for (const r of roots) {
      if (!loadedRoots.current.has(r)) {
        loadedRoots.current.add(r)
        loadChildren(r)
      }
    }
    // Forget closed roots so re-opening reloads them.
    for (const known of [...loadedRoots.current]) {
      if (!roots.includes(known)) loadedRoots.current.delete(known)
    }
  }, [roots, loadChildren])

  // Keep the tree in sync with the latest grid listing (covers the watcher).
  useEffect(() => {
    if (!listing) return
    setNodes(prev => {
      const cur = prev.get(listing.path)
      if (!cur || cur.children === null) return prev
      const sorted = sortDirs(listing.dirs)
      if (
        cur.children.length === sorted.length &&
        cur.children.every((d, i) => d.path === sorted[i].path)
      ) {
        return prev
      }
      const next = new Map(prev)
      next.set(listing.path, { ...cur, children: sorted })
      return next
    })
  }, [listing])

  // Refetch loaded nodes when the hidden-folders setting flips.
  const firstHidden = useRef(true)
  useEffect(() => {
    if (firstHidden.current) {
      firstHidden.current = false
      return
    }
    const loaded: string[] = []
    nodesRef.current.forEach((n, p) => {
      if (n.children !== null) loaded.push(p)
    })
    loaded.forEach(p => loadChildren(p))
  }, [settings.showHiddenFolders, loadChildren])

  const toggle = useCallback(
    (path: string) => {
      const n = nodesRef.current.get(path)
      if (!n || n.children === null) loadChildren(path)
      else setNode(path, { expanded: !n.expanded })
    },
    [loadChildren, setNode]
  )

  // Expand the ancestor chain of the current folder in every root that
  // contains it. pathSegments walks \, / and the archive separator |, so
  // entering a folder inside an archive expands the archive node too.
  useEffect(() => {
    if (!currentDir) return
    for (const root of roots) {
      if (currentDir === root || !isWithinRoot(currentDir, root)) continue
      const chain = [root, ...pathSegments(root, currentDir).map(s => s.path)]
      for (const p of chain.slice(0, -1)) {
        const n = nodesRef.current.get(p)
        if (!n || n.children === null) loadChildren(p)
        else if (!n.expanded) setNode(p, { expanded: true })
      }
    }
  }, [currentDir, roots, loadChildren, setNode])

  const rows: ReactElement[] = []
  // Keys carry the root index: with overlapping roots (a folder root plus an
  // archive root inside it) the same path renders in two subtrees, and plain
  // path keys would collide and strand ghost rows on re-render.
  const build = (ns: number, path: string, name: string, depth: number, isRoot: boolean) => {
    const n = nodes.get(path)
    const expanded = n?.expanded ?? false
    const isLeaf = n?.children != null && n.children.length === 0
    const isCurrent = currentDir === path
    const isArc = isArchiveName(name)
    rows.push(
      <div
        key={`${ns}:${path}`}
        className={'tree-row' + (isCurrent ? ' current' : '') + (isRoot ? ' root' : '')}
        style={{ paddingLeft: 6 + depth * 14 }}
        onClick={() => onSelectDir(path)}
        onDoubleClick={() => toggle(path)}
        onContextMenu={e => {
          e.preventDefault()
          e.stopPropagation()
          onContextMenu(path, e.clientX, e.clientY)
        }}
        title={path}
      >
        <span
          className={'tree-chevron' + (expanded ? ' open' : '') + (isLeaf ? ' leaf' : '')}
          onClick={e => {
            e.stopPropagation()
            toggle(path)
          }}
        >
          {n?.loading ? <span className="tree-spin" /> : <Icon name="chevronRight" size={12} />}
        </span>
        <Icon
          name={isArc ? 'archive' : expanded && !isLeaf ? 'folderOpen' : 'folder'}
          size={15}
          className="tree-folder-ic"
        />
        <span className="tree-name">{name}</span>
        {n?.failed && <Icon name="alert" size={12} className="tree-alert" />}
        {isRoot && (
          <button
            className="tree-close"
            title={t('close')}
            onClick={e => {
              e.stopPropagation()
              onCloseRoot(path)
            }}
          >
            <Icon name="x" size={12} />
          </button>
        )}
      </div>
    )
    if (expanded && n?.children) {
      for (const d of n.children) build(ns, d.path, d.name, depth + 1, false)
    }
  }
  roots.forEach((r, i) => build(i, r, basename(r, sep), 0, true))

  return (
    <aside className="sidebar" style={{ width }}>
      <div className="sidebar-head">{t('folders')}</div>
      <div className="tree">{rows}</div>
    </aside>
  )
}
