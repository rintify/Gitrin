import type { LineSelection, StageState } from '../changes/linePlan'
import type { ConflictSegment, ConflictSide } from '../api'
import { binaryHeader, historyDiffWithGaps, workingDiffWithGaps, type ContextGap, type DiffLine } from './diff.ts'

export interface DiffSection {
  staged: boolean
  patch: string
  editable: boolean
  error?: string
}

type HunkCheck = { checked: boolean | 'mixed'; state: StageState; hasStaged: boolean }
type HunkAction = HunkCheck & { indexes: number[] }
export type DiffRow =
  | { key: string; line: DiffLine; staged?: boolean; state?: StageState; hunk?: HunkCheck; adopted?: boolean }
  | { key: string; message: string; tone?: 'remove' }
  | { key: string; control: ConflictControl }

export interface ConflictControl {
  block: number
  markers: [string, string]
  choice: ConflictSide | null
  choosing: boolean
}
export interface ConflictInput { segments: ConflictSegment[]; editing: number[] }
type ContextRows = ContextGap & { lines: string[]; prefix?: string }
type Gap = ContextRows & { start: number; end: number }

export interface PatchInput {
  patch: string
  sections?: DiffSection[]
  planned?: LineSelection
  context: string | null
}
export type DiffInput = PatchInput | { conflict: ConflictInput; expanded: boolean }

export type DiffRequest =
  | { kind: 'prepare'; id: number; input: DiffInput; previous: number; top: number; visible: number }
  | { kind: 'view'; id: number; top: number; visible: number }
  | { kind: 'hunk'; id: number; key: string }

export interface DiffSlice { first: number; rows: DiffRow[] }
export interface DiffSummary {
  total: number
  selectable: boolean
  expandable: boolean
  counts: { add: number; remove: number }
}

export type DiffResponse =
  | { kind: 'ready'; id: number; summary: DiffSummary; top: number; previousTop: number; slice: DiffSlice }
  | { kind: 'view'; id: number; slice: DiffSlice }
  | { kind: 'hunk'; id: number; action: HunkAction }

function gapBefore(gaps: Gap[], value: number, field: 'at' | 'start') {
  let lo = 0
  let hi = gaps.length
  while (lo < hi) {
    const middle = (lo + hi) >>> 1
    if (gaps[middle][field] <= value) lo = middle + 1
    else hi = middle
  }
  return gaps[lo - 1]
}

function patchRows({ patch, sections, context, planned = [] }: PatchInput) {
  const contextLines = context?.split('\n') ?? []
  if (contextLines.at(-1) === '') contextLines.pop()
  const staged = sections?.find(section => section.staged)
  const unstaged = sections?.find(section => !section.staged)
  const parsed = sections
    ? workingDiffWithGaps(staged?.patch ?? '', unstaged?.patch ?? '', contextLines.length)
    : historyDiffWithGaps(patch, contextLines.length)
  const editable = new Set(sections?.filter(section => section.editable && !section.patch.includes('\nrename from '))
    .map(section => section.staged))
  const rows: DiffRow[] = []
  for (const section of sections ?? []) {
    if (section.error) {
      rows.push({ key: 'error-' + section.staged,
        message: (section.staged ? 'ステージ済みの差分' : '未ステージの差分') + 'を表示できません\n' + section.error })
    }
  }
  const errors = rows.length
  const checks = new Map<string, HunkAction>()
  const positions = new Map<string, number>()
  const counts = { add: 0, remove: 0 }
  const expanded = context !== null
  let selectable = false
  let expandable = !errors
  let changes: Extract<DiffRow, { line: DiffLine }>[] = []

  function finishHunk() {
    if (changes.length && changes.every(row => row.staged !== undefined)) {
      const state = changes.some(row => row.state === 'unstaged') ? 'unstaged'
        : changes.some(row => row.state === 'planned') ? 'planned' : 'staged'
      const targets = changes.filter(row => row.state === state)
      const checked = targets.length === changes.length ? state !== 'unstaged' : 'mixed'
      const check: HunkCheck = { checked, state, hasStaged: changes.some(row => row.state === 'staged') }
      changes[0].hunk = check
      checks.set(changes[0].key, { ...check, indexes: targets.map(row => row.line.index) })
    }
    changes = []
  }

  const plannedIndexes = planned === 'all' ? null : new Set(planned)
  for (const { key, line, staged } of parsed.rows) {
    if (line.kind === 'hunk') {
      finishHunk()
      positions.set(key, rows.length)
      if (expanded) continue
    }
    const selectableSide = staged !== undefined && editable.has(staged) ? staged : undefined
    const state: StageState | undefined = staged === undefined ? undefined : staged ? 'staged'
      : !plannedIndexes || plannedIndexes.has(line.index) ? 'planned' : 'unstaged'
    const row = { key, line, staged: selectableSide, state }
    positions.set(key, rows.length)
    rows.push(row)
    if (line.kind === 'add' || line.kind === 'remove') {
      counts[line.kind]++
      changes.push(row)
      selectable ||= row.state !== undefined
    } else if (line.kind === 'meta' && (binaryHeader.test(line.text) || /^(?:old|new|new file|deleted file) mode 160000$/.test(line.text))) {
      expandable = false
    }
    if (line.submodule) expandable = false
  }
  finishHunk()

  let headings = 0
  let cursor = 0
  const gaps: ContextRows[] = parsed.gaps.map(gap => {
    if (expanded) {
      for (; cursor < gap.at; cursor++) {
        if (parsed.rows[cursor].line.kind === 'hunk') headings++
      }
    }
    return { ...gap, at: gap.at + errors - headings, lines: contextLines }
  })
  return { rows, gaps, positions, checks, expandable, selectable, counts }
}

function* matchingLines(current: string[], incoming: string[]): Generator<[number, number]> {
  let start = 0
  while (start < Math.min(current.length, incoming.length) && current[start] === incoming[start]) {
    yield [start, start]
    start++
  }
  let aEnd = current.length
  let bEnd = incoming.length
  while (aEnd > start && bEnd > start && current[aEnd - 1] === incoming[bEnd - 1]) {
    aEnd--
    bEnd--
  }

  const height = aEnd - start + 1
  const width = bEnd - start + 1
  // Bound the work on large conflicting blocks. Their shared ends are still shown as context.
  if (height * width <= 1_000_000) {
    const scores = new Uint32Array(height * width)
    for (let a = height - 2; a >= 0; a--) {
      for (let b = width - 2; b >= 0; b--) {
        const i = a * width + b
        scores[i] = current[start + a] === incoming[start + b]
          ? 1 + scores[i + width + 1] : Math.max(scores[i + width], scores[i + 1])
      }
    }
    let a = 0, b = 0
    while (a < height - 1 && b < width - 1) {
      if (current[start + a] === incoming[start + b]) {
        yield [start + a++, start + b++]
      } else if (scores[(a + 1) * width + b] >= scores[a * width + b + 1]) a++
      else b++
    }
  }
  while (aEnd < current.length) yield [aEnd++, bEnd++]
}

function conflictRows({ conflict, expanded }: Extract<DiffInput, { conflict: ConflictInput }>) {
  const rows: DiffRow[] = []
  const gaps: ContextRows[] = []
  const editing = new Set(conflict.editing)
  const hasBlocks = conflict.segments.some(segment => segment.kind === 'block')
  const contextSize = 3
  let old = 1, next = 1, block = 0, expandable = false

  function lines(text: string) {
    return text ? text.replace(/\n$/, '').split('\n').map(line => line.replace(/\r$/, '')) : []
  }

  function append(prefix: string, values: string[], kind: 'context' | 'remove' | 'add', offset = 0, adopted = false) {
    const sign = { context: ' ', remove: '-', add: '+' }[kind]
    for (const [index, value] of values.entries()) {
      rows.push({ key: prefix + (offset + index + 1), adopted, line: {
        kind, text: sign + value, index: -1, hunk: -1,
        old: kind === 'add' ? null : old++, next: kind === 'remove' ? null : next++,
      } })
    }
  }

  for (const [index, segment] of conflict.segments.entries()) {
    if (segment.kind === 'context') {
      const prefix = 'context-' + index + '-'
      const context = lines(segment.text)
      const leading = index > 0 ? contextSize : 0
      const trailing = index + 1 < conflict.segments.length ? contextSize : 0
      const omitted = context.length - leading - trailing
      if (!hasBlocks || omitted <= 0) {
        append(prefix, context, 'context')
        continue
      }
      expandable = true
      append(prefix, context.slice(0, leading), 'context')
      if (expanded) gaps.push({ at: rows.length, source: leading + 1, old, next, length: omitted, lines: context, prefix })
      old += omitted
      next += omitted
      append(prefix, context.slice(leading + omitted), 'context', leading + omitted)
      continue
    }

    const indexInFile = block++
    const key = 'conflict-' + indexInFile
    const choosing = !segment.choice || editing.has(indexInFile)
    const markers: [string, string] = [segment.above, segment.below]
    rows.push({ key, control: { block: indexInFile, markers, choice: segment.choice, choosing } })
    if (choosing) {
      const current = lines(segment.current)
      const incoming = lines(segment.incoming)
      let before = 0
      let after = 0
      function appendChanges(a: number, b: number) {
        append(key + '-current-', current.slice(before, a), 'remove', before)
        append(key + '-incoming-', incoming.slice(after, b), 'add', after)
      }
      for (const [a, b] of matchingLines(current, incoming)) {
        appendChanges(a, b)
        append(key + '-current-', [current[a]], 'context', a)
        before = a + 1
        after = b + 1
      }
      appendChanges(current.length, incoming.length)
      continue
    }
    const before = rows.length
    for (const side of ['current', 'incoming'] as const) {
      if (segment.choice !== side && segment.choice !== 'both') continue
      const sideKey = key + '-' + side
      const values = lines(segment[side])
      append(sideKey + '-', values, 'context', 0, true)
    }
    if (rows.length === before) rows.push({ key: key + '-empty', message: 'この範囲の行を削除', tone: 'remove' })
  }

  return { rows, gaps, expandable, positions: new Map(rows.map((row, index) => [row.key, index])),
    checks: new Map<string, HunkAction>(), selectable: false, counts: { add: 0, remove: 0 } }
}

export function diffModel(input: DiffInput) {
  const source = 'conflict' in input ? conflictRows(input) : patchRows(input)
  const { rows, positions, checks, selectable, expandable, counts } = source
  let added = 0
  const gaps = source.gaps.map(gap => {
    const start = gap.at + added
    added += gap.length
    return { ...gap, start, end: start + gap.length }
  })
  const total = rows.length + added

  function anchor(index: number) {
    const gap = gapBefore(gaps, index, 'start')
    const inGap = gap && index < gap.end
    const base = Math.max(0, index - (gap ? gap.end - gap.at : 0))
    if (inGap) {
      const offset = index - gap.start
      return { key: (gap.prefix ?? 'gap-') + (gap.source + offset), base: gap.at, gapPrefix: gap.prefix,
        source: gap.source + offset, next: gap.next + offset }
    }
    const row = rows[base]
    return { key: row?.key, base, gapPrefix: undefined, source: undefined, next: row && 'line' in row ? row.line.next ?? undefined : undefined }
  }

  function indexOf(previous: ReturnType<typeof anchor>) {
    const base = previous.key ? positions.get(previous.key) : undefined
    if (base !== undefined) {
      const gap = gapBefore(gaps, base, 'at')
      return base + (gap ? gap.end - gap.at : 0)
    }
    if (previous.gapPrefix && previous.source !== undefined) {
      const source = previous.source
      const gap = gaps.find(gap => gap.prefix === previous.gapPrefix && gap.source <= source && source < gap.source + gap.length)
      if (gap) return gap.start + source - gap.source
    }
    if (previous.next !== undefined) {
      const next = previous.next
      const gap = gaps.find(gap => gap.next <= next && next < gap.next + gap.length)
      if (gap) return gap.start + next - gap.next
    }
    const gap = gapBefore(gaps, previous.base, 'at')
    return previous.base + (gap ? gap.end - gap.at : 0)
  }

  function slice(top: number, visible: number): DiffSlice {
    const first = Math.max(0, Math.min(top - 24, total))
    const end = Math.min(total, top + visible + 32)
    const window: DiffRow[] = []
    for (let index = first; index < end; index++) {
      const gap = gapBefore(gaps, index, 'start')
      if (gap && index < gap.end) {
        const offset = index - gap.start
        window.push({ key: (gap.prefix ?? 'gap-') + (gap.source + offset), line: {
          index: -1, hunk: -1, kind: 'context', old: gap.old + offset, next: gap.next + offset,
          text: ' ' + gap.lines[gap.source + offset - 1],
        } })
      } else {
        window.push(rows[index - (gap ? gap.end - gap.at : 0)])
      }
    }
    return { first, rows: window }
  }

  return { summary: { total, selectable, expandable, counts }, checks, slice, anchor, indexOf }
}
