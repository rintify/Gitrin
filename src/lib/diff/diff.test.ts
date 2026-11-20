import assert from 'node:assert/strict'
import test from 'node:test'
import { refreshLinePlan, transferPlan, withoutLines } from '../changes/linePlan.ts'
import { workingDiff } from './diff.ts'
import { fileStatus, hunkHeading, submoduleReference } from './diffDisplay.ts'
import { diffModel, type ConflictInput } from './diffModel.ts'


const changes = (staged: string, unstaged: string) =>
  workingDiff(staged, unstaged).filter(row => row.staged !== undefined)

test('moving a changed line into the index keeps its position and key', () => {
  const staged = '@@ -1,4 +1,4 @@\n first\n-old early\n+new early\n middle\n old late\n'
  const unstaged = '@@ -1,4 +1,4 @@\n first\n new early\n middle\n-old late\n+new late\n'
  const combined = '@@ -1,4 +1,4 @@\n first\n-old early\n+new early\n middle\n-old late\n+new late\n'
  const before = workingDiff(staged, unstaged)
  const after = workingDiff(combined, '')
  assert.deepEqual(before.map(row => [row.key, row.line.text]), after.map(row => [row.key, row.line.text]))
  const late = changes(staged, unstaged).at(-1)!
  assert.equal(late.staged, false)
  assert.equal(unstaged.split('\n')[late.line.index], '+new late')
  assert.equal(changes(combined, '').at(-1)?.staged, true)
})

test('changes in one edit keep their order when individual additions or deletions are staged', () => {
  const combined = '@@ -3,2 +3,2 @@\n-old 1\n-old 2\n+new 1\n+new 2\n'
  const staged = '@@ -3,2 +3,2 @@\n-old 1\n old 2\n+new 2\n'
  const unstaged = '@@ -3 +3 @@\n-old 2\n+new 1\n'
  assert.deepEqual(
    changes(staged, unstaged).map(row => [row.key, row.line.text, row.staged]),
    [['remove-3', '-old 1', true], ['remove-4', '-old 2', false], ['add-3', '+new 1', false], ['add-4', '+new 2', true]],
  )
  assert.deepEqual(changes(staged, unstaged).map(row => row.key), changes('', combined).map(row => row.key))
})

test('aligns separated hunks across insertions and deletions in the index', () => {
  const staged = '@@ -0,0 +1,2 @@\n+one\n+two\n@@ -20 +21,0 @@\n-twenty\n'
  const unstaged = '@@ -10 +9,0 @@\n-eight\n@@ -28,0 +28 @@\n+last\n'
  assert.deepEqual(changes(staged, unstaged).map(row => row.key), ['add-1', 'add-2', 'remove-8', 'remove-20', 'add-28'])
})

test('keeps both available actions when a staged addition is removed in the working tree', () => {
  const staged = '@@ -0,0 +1 @@\n+temporary\n'
  const unstaged = '@@ -1 +0,0 @@\n-temporary\n'
  assert.deepEqual(changes(staged, unstaged).map(row => [row.key, row.staged]), [
    ['remove-index-1', false], ['add-index-1', true],
  ])
})

test('expanded working diffs fill index gaps and keep the original stage actions', () => {
  const sections = [
    { staged: true, editable: true, patch: '@@ -2,0 +3 @@\n+inserted\n' },
    { staged: false, editable: true, patch: '@@ -6 +6 @@\n-six\n+SIX\n' },
  ]
  const compact = diffModel({ patch: '', sections, context: null })
  const expanded = diffModel({ patch: '', sections, context: 'one\ntwo\ninserted\nthree\nfour\nsix\nseven\n' })
  const compactRows = compact.slice(0, 12).rows
  const expandedRows = expanded.slice(0, 12).rows
  const withoutHeadings = compactRows.filter(row => !('line' in row) || row.line.kind !== 'hunk')
  assert.deepEqual(expandedRows.filter(row => !row.key.startsWith('gap-')), withoutHeadings)
  assert.deepEqual(expandedRows.flatMap(row => 'line' in row && row.line.kind === 'context'
    ? [[row.line.text, row.line.old, row.line.next]] : []),
  [[' one', 1, 1], [' two', 2, 2], [' three', 3, 4], [' four', 4, 5], [' seven', 6, 7]])
  assert.deepEqual(expanded.checks, compact.checks)
  assert.deepEqual(expanded.summary.counts, compact.summary.counts)
  const anchor = compact.anchor(compactRows.findIndex(row => row.key === 'add-3'))
  assert.equal(expanded.anchor(expanded.indexOf(anchor)).key, anchor.key)
  const heading = compact.anchor(compactRows.findIndex(row => 'line' in row && row.line.kind === 'hunk'))
  assert.equal(expanded.anchor(expanded.indexOf(heading)).key, 'add-3')
})

test('a 50,000-line historical file fills gaps without materializing the full viewport', () => {
  const context = Array.from({ length: 50_000 }, (_, index) => 'file line ' + (index + 1)).join('\n') + '\n'
  const patch = '@@ -25000 +25000 @@\n-original\n+file line 25000\n'
  const model = diffModel({ patch, context })
  assert.equal(model.summary.total, 50_001)
  const slice = model.slice(25_000, 20)
  assert.ok(slice.rows.length <= 76)
  assert.ok(slice.rows.some(row => 'line' in row && row.line.kind === 'add' && row.line.next === 25_000))
  const last = model.slice(model.summary.total - 6, 6).rows.at(-1)
  assert.ok(last && 'line' in last)
  assert.equal(last.line.text, ' file line 50000')
})

test('conflict adoption keeps the anchors of surviving lines and expanded context', () => {
  const block = { kind: 'block', current: 'current one\ncurrent two\n', incoming: 'incoming\n', above: 'HEAD', below: 'branch' } as const
  const context = { kind: 'context', text: Array.from({ length: 50_000 }, (_, i) => 'context ' + i).join('\n') + '\n' } as const
  const make = (choice: 'current' | null, expanded: boolean, editing: number[] = []) => {
    const conflict: ConflictInput = { segments: [{ ...block, choice }, context, { ...block, choice: null }], editing }
    return diffModel({ conflict, expanded })
  }
  const before = make(null, true)
  const after = make('current', true)
  const chosen = before.anchor(before.slice(0, 10).rows.findIndex(row => row.key === 'conflict-0-current-1'))
  const adoptedRow = after.slice(0, 10).rows.find(row => row.key === chosen.key)
  assert.ok(adoptedRow && 'line' in adoptedRow && adoptedRow.adopted)
  assert.equal(adoptedRow.line.text, ' current one')
  const middle = before.anchor(25_000)
  const later = before.anchor(before.summary.total - 6)
  for (const anchor of [chosen, middle, later]) assert.equal(after.anchor(after.indexOf(anchor)).key, anchor.key)
  assert.ok(after.indexOf(middle) < 25_000)
  assert.equal(after.summary.total - make('current', false).summary.total, 49_994)
  assert.ok(after.slice(25_000, 20).rows.length <= 76)
  assert.equal(make('current', true, [0]).summary.total, before.summary.total)
})

test('a conflict preview compares the current side with the incoming side', () => {
  const block = {
    kind: 'block' as const, current: 'keep\nold\nshared\nextra\nend\n',
    incoming: 'keep\nnew\nshared\nend\n', above: 'HEAD', below: 'topic', choice: null,
  }
  const model = diffModel({ conflict: { segments: [block], editing: [] }, expanded: false })
  assert.deepEqual(model.slice(0, 20).rows.flatMap(row => 'line' in row ? [row.line.text] : []),
    [' keep', '-old', '+new', ' shared', '-extra', ' end'])
})

test('a 50,000-line replacement produces bounded near-bottom slices in compact mode', () => {
  const before = Array.from({ length: 50_000 }, (_, index) => '-old ' + index).join('\n')
  const after = Array.from({ length: 50_000 }, (_, index) => '+new ' + index).join('\n')
  const patch = '@@ -1,50000 +1,50000 @@\n' + before + '\n' + after + '\n'
  const model = diffModel({ patch: '', sections: [{ patch, staged: false, editable: true }], context: null })
  assert.deepEqual(model.summary.counts, { add: 50_000, remove: 50_000 })
  const slice = model.slice(model.summary.total - 8, 8)
  assert.ok(slice.rows.length <= 32)
  const last = slice.rows.at(-1)
  assert.ok(last && 'line' in last)
  assert.equal(last.line.index, 100_000)
  assert.equal(last.line.next, 50_000)
})

test('renamed text can expand even when the patch only includes rename metadata', () => {
  const model = diffModel({ patch: 'similarity index 100%\nrename from old\nrename to new\n', context: 'a\nb' })
  assert.equal(model.summary.total, 5)
  assert.deepEqual(model.slice(0, 10).rows.slice(-2).map(row => 'line' in row && row.line.text), [' a', ' b'])
})

test('binary and submodule patches offer no expansion', () => {
  for (const patch of ['Binary files a/file and b/file differ\n', 'index a..b 160000\n@@ -1 +1 @@\n-Subproject commit ' + 'a'.repeat(40) + '\n']) {
    assert.equal(diffModel({ patch, context: null }).summary.expandable, false)
  }
})

test('rename and copy descriptions preserve the path and explain Git percentages', () => {
  assert.deepEqual(fileStatus('rename from "old/\\346\\227\\245\\346\\234\\254 \\"notes\\".md"').path, {
    name: '日本 "notes".md',
    directory: 'old/',
  })
  assert.equal(fileStatus('rename to new/notes.md').label, '移動・名前変更先')
  assert.equal(fileStatus('copy from notes.md').label, 'コピー元')
  assert.equal(fileStatus('copy to archive/notes.md').label, 'コピー先')
  assert.equal(fileStatus('similarity index 57%').detail, '57%')
  assert.equal(fileStatus('dissimilarity index 80%').label, '内容の変更率')
})

test('diff headings describe line ranges and retain the section name', () => {
  assert.deepEqual(hunkHeading('@@ -5,3 +10 @@ function run()'), {
    label: '変更前 5–7 行 → 変更後 10 行',
    section: 'function run()',
  })
  assert.equal(hunkHeading('@@ -0,0 +1,3 @@').label, '追加 1–3 行')
  assert.equal(hunkHeading('@@ -4 +3,0 @@').label, '削除 4 行')
})

test('binary payload is hidden while the next file retains its raw patch offsets', () => {
  const patch = [
    'diff --git a/image b/image',
    'GIT binary patch',
    'literal 4',
    'LcmZQzU|;|M00aO5',
    '',
    'diff --git a/notes b/notes',
    '@@ -1 +1 @@',
    '-old',
    '+new',
  ].join('\n')
  for (const sections of [undefined, [{ staged: false, patch, editable: true }]]) {
    const model = diffModel({ patch, sections, context: null })
    const lines = model.slice(0, 10).rows.flatMap(row => 'line' in row ? [row.line] : [])
    assert.deepEqual(lines.map(line => line.text), ['GIT binary patch', '@@ -1 +1 @@', '-old', '+new'])
    assert.equal(lines.at(-1)?.index, 8)
    assert.equal(model.summary.expandable, false)
  }
})

test('submodule references are formatted only for gitlinks', () => {
  const commit = 'a'.repeat(40)
  const patch = '@@ -0,0 +1 @@\n+Subproject commit ' + commit + '-dirty\n'
  const reference = (header: string) => {
    const row = diffModel({ patch: header + patch, context: null }).slice(0, 10).rows.at(-1)
    return row && 'line' in row ? row.line : undefined
  }
  assert.equal(reference('index 0000000..aaaaaaa 100644\n')?.submodule, undefined)
  const line = reference('new file mode 160000\n')!
  assert.equal(line.submodule, true)
  assert.equal(submoduleReference(line.text), '参照コミット ' + commit + '（未コミットの変更あり）')
})

test('line and hunk toggles distinguish planned, staged and excluded changes', () => {
  const sections = [{ staged: false, editable: true, patch: '@@ -0,0 +1,2 @@\n+one\n+two\n' }]
  const states = (planned: 'all' | number[]) => {
    const model = diffModel({ patch: '', context: null, sections, planned })
    return [model.slice(0, 10).rows.flatMap(row => 'state' in row && row.state ? [row.state] : []),
      [...model.checks.values()].map(action => [action.checked, action.state, action.indexes])]
  }
  assert.deepEqual(states('all'), [['planned', 'planned'], [[true, 'planned', [1, 2]]]])
  assert.deepEqual(states([2]), [['unstaged', 'planned'], [['mixed', 'unstaged', [1]]]])
  sections[0].staged = true
  assert.deepEqual(states('all'), [['staged', 'staged'], [[true, 'staged', [1, 2]]]])
})

test('moving a line into the index preserves the other exact planned lines', () => {
  const patch = '@@ -0,0 +1,3 @@\n+a\n+b\n+c\n'
  const before = [{ staged: false, editable: true, patch }]
  const after = [{ staged: true, editable: true, patch: '@@ -0,0 +1 @@\n+a\n' },
    { staged: false, editable: true, patch: '@@ -1 +1,3 @@\n a\n+b\n+c\n' }]
  const plan = withoutLines(patch, 'all', [1, 3])
  assert.deepEqual(transferPlan(plan, before, after), { patch: after[1].patch, lines: [2] })
  after[1].patch = after[1].patch.replace('+b', '+edited')
  assert.equal(transferPlan(plan, before, after), undefined)
})

test('file-only changes show the selection without exposing a line operation', () => {
  const sections = [{ staged: false, editable: false, patch: '@@ -0,0 +1 @@\n+one\n' }]
  const model = diffModel({ patch: '', sections, context: null, planned: 'all' })
  const row = model.slice(0, 10).rows.at(-1)!
  assert.ok('line' in row)
  assert.equal(row.state, 'planned')
  assert.equal(row.staged, undefined)
  assert.equal(model.checks.size, 0)
})

test('a subsequent save plans newly added lines and preserves excluded and planned lines', () => {
  const makePatch = (added: string[], base = 'aaaaaaa') =>
    'index ' + base + '..bbbbbbb 100644\n@@ -1 +1,' + (added.length + 1) + ' @@\n staged\n' + added.map(s => '+' + s + '\n').join('')
  const previous = makePatch(['excluded', 'planned', 'last'])
  const patch = makePatch(['first', 'excluded', 'second', 'planned', 'third', 'last', 'fourth'])
  const next = refreshLinePlan({ patch: previous, lines: [4] }, patch)!
  assert.deepEqual(next.lines.map(i => patch.split('\n')[i]), ['+first', '+second', '+planned', '+third', '+fourth'])
  assert.equal(refreshLinePlan(next, makePatch(['other'], 'ccccccc')), undefined)
})

test('editing an excluded replacement beside another line never promotes it to planned', () => {
  const previous = 'index aaaaaaa..bbbbbbb 100644\n@@ -1,2 +1,2 @@\n-one\n+excluded\n two\n'
  const patch = 'index aaaaaaa..ccccccc 100644\n@@ -1,2 +1,2 @@\n-one\n-two\n+excluded\n+new\n'
  const next = refreshLinePlan({ patch: previous, lines: [] }, patch)!
  assert.deepEqual(next.lines.map(i => patch.split('\n')[i]), ['-two', '+new'])
})

test('an identical addition at a different index location is a new planned line', () => {
  const previous = 'index aaaaaaa..bbbbbbb 100644\n@@ -1 +1,2 @@\n one\n+same\n'
  const patch = previous + '@@ -20 +21,2 @@\n twenty\n+same\n'
  const next = refreshLinePlan({ patch: previous, lines: [] }, patch)!
  assert.deepEqual(next.lines, [6])
})
