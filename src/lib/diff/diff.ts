export interface DiffLine {
  index: number
  text: string
  kind: 'add' | 'remove' | 'context' | 'hunk' | 'meta' | 'no-newline' | 'binary-data'
  old: number | null
  next: number | null
  hunk: number
  submodule?: true
}

export const hunkRange = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/
export const submoduleCommit = /^([ +\-])Subproject commit ([0-9a-f]{40,64})(-dirty)?$/
export const binaryHeader = /^(?:(?:Binary files |Files ).* differ|GIT binary patch)$/

export function parseDiff(patch: string): DiffLine[] {
  const lines = patch.split('\n')
  if (lines.at(-1) === '') lines.pop()
  let old = 0
  let next = 0
  let hunk = -1
  let inHunk = false
  let binary = false
  let submodule = false
  return lines.map((text, index) => {
    if (text.startsWith('diff --git ')) {
      inHunk = false
      binary = false
      submodule = false
    }
    const header = { index, text, old: null, next: null, hunk }
    if (binary) return { ...header, kind: 'binary-data' }
    if (!inHunk && text === 'GIT binary patch') {
      binary = true
      return { ...header, kind: 'meta' }
    }
    if (!inHunk && /^(?:(?:old|new|new file|deleted file) mode|index [0-9a-f]+\.\.[0-9a-f]+) 160000$/.test(text)) {
      submodule = true
    }
    const match = hunkRange.exec(text)
    if (match) {
      inHunk = true
      old = Number(match[1])
      next = Number(match[3])
      return { ...header, kind: 'hunk', hunk: ++hunk }
    }
    if (inHunk && text === '\\ No newline at end of file') {
      return { ...header, kind: 'no-newline' }
    }
    const kind = inHunk ? ({ '+': 'add', '-': 'remove', ' ': 'context' } as const)[text[0] as '+' | '-' | ' '] ?? 'meta' : 'meta'
    return {
      index, text, hunk, kind,
      old: kind === 'remove' || kind === 'context' ? old++ : null,
      next: kind === 'add' || kind === 'context' ? next++ : null,
      ...(submodule && submoduleCommit.test(text) ? { submodule: true } : {}),
    }
  })
}

function hiddenMetadata(line: DiffLine) {
  return line.kind === 'binary-data' || (line.kind === 'meta' && /^(diff --git |index |--- |\+\+\+ |$)/.test(line.text))
}

export interface WorkingLine {
  key: string
  line: DiffLine
  staged?: boolean
}

export interface ContextGap {
  at: number
  source: number
  old: number
  next: number
  length: number
}

interface IndexedLine {
  line: DiffLine
  newline?: DiffLine
}

interface IndexPosition {
  staged?: IndexedLine
  unstaged?: IndexedLine
  removed: IndexedLine[]
  added: IndexedLine[]
}

type Offset = { position: number; delta: number }

function lineAt(position: number, offsets: Offset[]) {
  let first = 0
  let end = offsets.length
  while (first < end) {
    const middle = Math.floor((first + end) / 2)
    if (offsets[middle].position <= position) first = middle + 1
    else end = middle
  }
  return position + (offsets[first - 1]?.delta ?? 0)
}

const formatRange = (start: number, count: number) => count === 1 ? String(start) : start + ',' + count

export function workingDiff(stagedPatch: string, unstagedPatch: string): WorkingLine[] {
  return workingDiffWithGaps(stagedPatch, unstagedPatch).rows
}

export function workingDiffWithGaps(stagedPatch: string, unstagedPatch: string, contextLength = 0) {
  // Both patches address the same index. Align their unchanged lines there, and
  // keep the original patch offset for each independent Stage or Unstage action.
  const positions = new Map<number, IndexPosition>()
  const metadata = new Map<string, WorkingLine>()
  const headings = new Map<number, string>()
  function indexPatch(patch: string, staged: boolean) {
    const offsets: Offset[] = []
    let position = 0
    let previous: IndexedLine | undefined
    for (const line of parseDiff(patch)) {
      if (hiddenMetadata(line)) continue
      if (line.kind === 'hunk') {
        const [prefix, old, oldCount = '1', next, nextCount = '1'] = hunkRange.exec(line.text)!
        const before = Number(old) + Number(oldCount === '0')
        const after = Number(next) + Number(nextCount === '0')
        position = staged ? after : before
        if (!headings.get(position)) headings.set(position, line.text.slice(prefix.length))
        const oldEnd = before + Number(oldCount)
        const newEnd = after + Number(nextCount)
        offsets.push({ position: staged ? newEnd : oldEnd, delta: staged ? oldEnd - newEnd : newEnd - oldEnd })
      } else if (line.kind === 'meta') {
        metadata.set(line.text, { key: 'meta-' + line.text, line })
      } else if (line.kind === 'no-newline') {
        if (previous) previous.newline = line
      } else {
        let slot = positions.get(position)
        if (!slot) {
          slot = { removed: [], added: [] }
          positions.set(position, slot)
        }
        previous = { line }
        if (staged && line.kind === 'remove') slot.removed.push(previous)
        else if (!staged && line.kind === 'add') slot.added.push(previous)
        else {
          slot[staged ? 'staged' : 'unstaged'] = previous
          position++
        }
      }
    }
    return offsets
  }

  const before = indexPatch(stagedPatch, true)
  const after = indexPatch(unstagedPatch, false)
  const rows = [...metadata.values()]
  const gaps: ContextGap[] = []
  let hunk: WorkingLine[] = []
  let removed: WorkingLine[] = []
  let added: WorkingLine[] = []
  let start = 0
  let coveredThrough = 0
  function gap(from: number, end: number) {
    const source = Math.max(1, from)
    const length = Math.min(contextLength + 1, end) - source
    if (length > 0) gaps.push({ at: rows.length, source, length, old: lineAt(source, before), next: lineAt(source, after) })
  }
  function append(target: WorkingLine[], source: IndexedLine, key: string, old: number | null, next: number | null, staged?: boolean) {
    target.push({ key, line: { ...source.line, old, next }, staged })
    if (source.newline) target.push({ key: key + '-eof', line: source.newline })
  }
  function flushChanges() {
    for (const row of removed) hunk.push(row)
    for (const row of added) hunk.push(row)
    removed = []
    added = []
  }
  function flushHunk() {
    flushChanges()
    if (!hunk.length) return
    const old = hunk.filter(row => row.line.old !== null)
    const next = hunk.filter(row => row.line.next !== null)
    const oldStart = old[0]?.line.old ?? lineAt(start, before) - 1
    const nextStart = next[0]?.line.next ?? lineAt(start, after) - 1
    rows.push({
      key: 'hunk-' + oldStart + '-' + nextStart,
      line: { index: -1, kind: 'hunk',
        text: `@@ -${formatRange(oldStart, old.length)} +${formatRange(nextStart, next.length)} @@` + (headings.get(start) ?? ''),
        old: null, next: null, hunk: -1 },
    })
    for (const row of hunk) rows.push(row)
    hunk = []
  }

  for (const [position, slot] of [...positions].sort(([a], [b]) => a - b)) {
    if (position > coveredThrough) {
      flushHunk()
      gap(coveredThrough, position)
      start = position
    }
    coveredThrough = position + Number(Boolean(slot.staged || slot.unstaged))
    for (const source of slot.removed) append(removed, source, 'remove-' + source.line.old, source.line.old, null, true)
    for (const source of slot.added) append(added, source, 'add-' + source.line.next, null, source.line.next, false)

    const old = slot.staged ? slot.staged.line.old : lineAt(position, before)
    const next = slot.unstaged ? slot.unstaged.line.next : lineAt(position, after)
    if (slot.unstaged?.line.kind === 'remove') {
      append(removed, slot.unstaged, 'remove-' + (old ?? 'index-' + position), old, null, false)
    }
    if (slot.staged?.line.kind === 'add') {
      append(added, slot.staged, 'add-' + (next ?? 'index-' + position), null, next, true)
    }
    if (slot.staged?.line.kind !== 'add' && slot.unstaged?.line.kind !== 'remove') {
      const context = slot.staged?.newline ? slot.staged : slot.unstaged ?? slot.staged
      if (context) {
        flushChanges()
        append(hunk, context, 'context-' + old + '-' + next, old, next)
      }
    }
  }
  flushHunk()
  gap(coveredThrough, contextLength + 1)
  return { rows, gaps }
}

export function historyDiffWithGaps(patch: string, contextLength = 0) {
  const rows: WorkingLine[] = []
  const gaps: ContextGap[] = []
  let old = 1
  let next = 1
  for (const line of parseDiff(patch)) {
    if (hiddenMetadata(line)) continue
    if (line.kind === 'hunk') {
      const [, oldStart, oldCount = '1', nextStart, nextCount = '1'] = hunkRange.exec(line.text)!
      const before = Number(oldStart) + Number(oldCount === '0')
      const after = Number(nextStart) + Number(nextCount === '0')
      const length = Math.min(contextLength + 1, after) - next
      if (length > 0) gaps.push({ at: rows.length, source: next, length, old, next })
      old = before + Number(oldCount)
      next = after + Number(nextCount)
    }
    rows.push({ key: String(line.index), line })
  }
  const length = contextLength + 1 - next
  if (length > 0) gaps.push({ at: rows.length, source: next, length, old, next })
  return { rows, gaps }
}
