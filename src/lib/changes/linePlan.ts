import { parseDiff, workingDiff } from '../diff/diff.ts'
import type { DiffSection } from '../diff/diffModel'

export type StageState = 'staged' | 'planned' | 'unstaged'
export type LineSelection = 'all' | number[]
export interface LinePlan { patch: string; lines: number[] }

export function withoutLines(patch: string, selection: LineSelection, remove: number[]): LinePlan {
  const selected = selection === 'all'
    ? parseDiff(patch).filter(line => line.kind === 'add' || line.kind === 'remove').map(line => line.index)
    : selection
  const excluded = new Set(remove)
  return { patch, lines: selected.filter(index => !excluded.has(index)) }
}

// A deliberate index edit renumbers patch offsets. Transfer intent only if the
// combined HEAD/worktree changes still match, including text and EOF markers.
export function transferPlan(plan: LinePlan, before: DiffSection[], after: DiffSection[]): LinePlan | undefined {
  const unstaged = (sections: DiffSection[]) => sections.find(section => !section.staged)?.patch
  const patch = unstaged(after)
  if (!patch || unstaged(before) !== plan.patch || after.some(section => section.error)) return
  const rows = (sections: DiffSection[]) => workingDiff(sections.find(s => s.staged)?.patch ?? '', unstaged(sections) ?? '')
    .filter(row => row.staged !== undefined || row.line.kind === 'no-newline')
  const previous = rows(before)
  const current = rows(after)
  if (previous.length !== current.length) return
  const selected = new Set(plan.lines)
  const lines: number[] = []
  for (let i = 0; i < previous.length; i++) {
    const a = previous[i]
    const b = current[i]
    if (a.key !== b.key || a.line.text !== b.line.text) return
    if (a.staged === false && b.staged === false && selected.has(a.line.index)) lines.push(b.line.index)
  }
  return { patch, lines }
}

// The index is the stable coordinate system while the worktree is edited.
// Additions at the same index boundary are ordered, including repeated text.
function editGroups(patch: string) {
  const groups = new Map<string, { index: number; text: string; start: number; end: number }[]>()
  const lines = parseDiff(patch)
  let boundary = 0
  let editStart = 0
  for (const line of lines) {
    if (line.kind === 'hunk') {
      const range = /^@@ -(\d+)(?:,(\d+))? /.exec(line.text)!
      boundary = Number(range[1]) - Number(range[2] !== '0')
      editStart = boundary
    } else if (line.kind === 'context') {
      boundary = line.old!
      editStart = boundary
    } else if (line.kind === 'add' || line.kind === 'remove') {
      if (line.old !== null) boundary = line.old
      const key = line.kind + boundary
      const group = groups.get(key) ?? []
      const eof = lines[line.index + 1]?.kind === 'no-newline'
      group.push({ index: line.index, text: line.text + (eof ? '' : '\n'), start: editStart, end: boundary })
      groups.set(key, group)
    }
  }
  return groups
}

export function refreshLinePlan(previous: LinePlan, patch: string): LinePlan | undefined {
  if (previous.patch === patch) return previous
  const base = (diff: string) => /^index ([0-9a-f]+)\.\./m.exec(diff)?.[1]
  if (!base(patch) || base(previous.patch) !== base(patch)) return
  const before = editGroups(previous.patch)
  const selected = new Set(previous.lines)
  // Adjacent replacements can move an addition to another index boundary.
  // Never classify an already excluded addition as new solely due to that move.
  const excludedSpans = new Map<string, { start: number; end: number }[]>()
  for (const [key, group] of before) {
    if (key.startsWith('add')) for (const row of group) {
      if (selected.has(row.index)) continue
      const spans = excludedSpans.get(row.text) ?? []
      if (spans.at(-1)?.end !== row.end) spans.push(row)
      excludedSpans.set(row.text, spans)
    }
  }
  function overlapsExclusion(row: { start: number; end: number; text: string }) {
    const spans = excludedSpans.get(row.text)
    if (!spans) return false
    let low = 0
    let high = spans.length
    while (low < high) {
      const mid = (low + high) >>> 1
      if (spans[mid].end < row.start) low = mid + 1
      else high = mid
    }
    return low < spans.length && spans[low].start <= row.end
  }
  const lines: number[] = []
  for (const [key, current] of editGroups(patch)) {
    const old = before.get(key) ?? []
    let first = 0
    let end = current.length
    let oldEnd = old.length
    while (first < end && first < oldEnd && current[first].text === old[first].text) {
      if (selected.has(old[first].index)) lines.push(current[first].index)
      first++
    }
    while (end > first && oldEnd > first && current[end - 1].text === old[oldEnd - 1].text) {
      oldEnd--
      end--
      if (selected.has(old[oldEnd].index)) lines.push(current[end].index)
    }
    // A pure insertion introduces new changes. Replacements with ambiguous
    // correspondence must be selected again rather than inheriting an old check.
    let cursor = first
    const inserted: number[] = []
    for (let i = first; i < end; i++) {
      if (cursor < oldEnd && old[cursor].text === current[i].text) {
        if (selected.has(old[cursor].index)) inserted.push(current[i].index)
        cursor++
      } else if (!overlapsExclusion(current[i])) {
        inserted.push(current[i].index)
      }
    }
    if (cursor === oldEnd) for (const index of inserted) lines.push(index)
  }
  return { patch, lines: lines.sort((a, b) => a - b) }
}
