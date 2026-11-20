export const fileTreeIndent = 10

type File<T> = { kind: 'file'; path: string; file: T }
type Directory<T> = {
  kind: 'directory'
  path: string
  fileCount: number
  children: (File<T> | Directory<T>)[]
}
type Row<T> = (File<T> | { kind: 'directory'; path: string }) & { label: string; parentPath: string; depth: number }

export function buildFileTree<T>(files: readonly T[], pathFor: (file: T) => string) {
  const root: Directory<T> = { kind: 'directory', path: '', fileCount: 0, children: [] }
  const directories = new Map([['', root]])
  for (const file of files) {
    const path = pathFor(file)
    let parent = root
    for (let slash = path.indexOf('/'); slash !== -1; slash = path.indexOf('/', slash + 1)) {
      const prefix = path.slice(0, slash + 1)
      let directory = directories.get(prefix)
      if (!directory) {
        directory = { kind: 'directory', path: prefix, fileCount: 0, children: [] }
        directories.set(prefix, directory)
        parent.children.push(directory)
      }
      directory.fileCount++
      parent = directory
    }
    parent.children.push({ kind: 'file', path, file })
  }
  return root
}

export function fileTreeRows<T>(root: Directory<T>, width: number): Row<T>[] {
  const maxDepth = Math.floor(width * 0.382 / fileTreeIndent)
  const rows: Row<T>[] = []
  function visit(directory: Directory<T>, parentPath: string, depth: number) {
    for (const node of directory.children) {
      if (node.kind === 'file') {
        rows.push({ ...node, label: node.path.slice(parentPath.length), parentPath, depth })
      } else if (node.fileCount > 1 && depth < maxDepth) {
        let end = node
        while (end.children.length === 1 && end.children[0].kind === 'directory') {
          end = end.children[0]
        }
        rows.push({ kind: 'directory', path: end.path, label: end.path.slice(parentPath.length, -1), parentPath, depth })
        visit(end, end.path, depth + 1)
      } else {
        visit(node, parentPath, depth)
      }
    }
  }
  visit(root, '', 0)
  return rows
}

export function fileTreeLayout<T>(rows: Row<T>[], keyFor: (file: T) => string) {
  let height = 0
  const files = new Map<string, { top: number; bottom: number }>()
  const positioned = rows.map(row => {
    const top = height
    height += row.kind === 'directory' ? 24 : 28
    const entry = { row, top, bottom: height, key: row.kind === 'file' ? 'file:' + keyFor(row.file) : 'directory:' + row.path }
    if (row.kind === 'file') files.set(entry.key, entry)
    return entry
  })
  return { rows: positioned, height, files }
}

export function visibleFileTreeRows<T>(layout: ReturnType<typeof fileTreeLayout<T>>, top: number, height: number) {
  const overscan = 160
  const start = Math.max(0, top - overscan)
  const end = top + height + overscan
  const { rows } = layout
  let first = 0
  let after = rows.length
  while (first < after) {
    const middle = (first + after) >>> 1
    if (rows[middle].bottom <= start) first = middle + 1
    else after = middle
  }
  let last = first
  while (last < rows.length && rows[last].top < end) last++
  return rows.slice(first, last)
}
