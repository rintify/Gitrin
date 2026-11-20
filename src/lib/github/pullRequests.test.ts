import assert from 'node:assert/strict'
import test from 'node:test'
import { layoutGraph, parseTopology } from '../graph/graph.ts'
import {
  bodyConversation, conversation, includePullCommits,
  type PullCommit, type PullMessage, type PullRequest, type PullSummary,
} from './pullRequests.ts'

function commit(oid: string, hour: string): PullCommit {
  return { oid, committedDate: '2026-11-01T' + hour + ':00:00Z', messageHeadline: oid,
    messageBody: '', author: null, parents: { nodes: [] } }
}

function message(id: string, hour: string): PullMessage {
  return { id, createdAt: '2026-11-01T' + hour + ':30:00Z', author: null, url: '', body: id }
}

const summary: PullSummary = {
  ...message('body', '00'), number: 42, title: 'Feature', updatedAt: '', state: 'MERGED', isDraft: false,
  headRefName: 'feature', headRefOid: 'C', mergeCommit: { oid: 'squash' },
  commits: { nodes: [], pageInfo: { hasNextPage: false, endCursor: null } },
}
const pull: PullRequest = { summary, commits: [commit('A', '01'), commit('B', '02'), commit('C', '03')], anchor: 'C', target: 'squash' }

test('a pruned squash branch uses the normal merge layout with a double arrowhead', () => {
  const local = parseTopology('squash base\nbase\n')
  const imported = parseTopology('B A\nbase\nA base\nC B\n')
  const combined = includePullCommits(local, imported)
  assert.equal(combined.topology.length, 5)
  assert.deepEqual([...combined.missing.keys()].sort(), ['A', 'B', 'C'])
  assert.deepEqual(combined.topology.find(commit => commit.oid === 'squash')?.parents, ['base'])
  const tips = { local: 'squash', remote: null }
  const relations = [{ source: 'C', target: 'squash' }]
  const graph = layoutGraph(combined.topology, ['squash'], [], 'squash', tips, undefined, relations)
  const normalTopology = parseTopology('squash base C\nC B\nB A\nA base\nbase\n')
  const normal = layoutGraph(normalTopology, ['squash'], [], 'squash', tips, undefined, relations)
  const bounds = { left: 0, top: 0, right: graph.size.x, bottom: graph.size.y }
  const view = graph.view(bounds)
  const normalView = normal.view(bounds)
  assert.deepEqual(graph.size, normal.size)
  assert.deepEqual(view.strokes.map(({ doubleArrow, ...stroke }) => stroke), normalView.strokes)
  const arrows = view.strokes.filter(stroke => stroke.arrow)
  assert.equal(arrows.length, 1)
  assert.equal(arrows[0].doubleArrow, true)
  assert.equal(arrows[0].dashed, false)
  assert.ok(normalView.strokes.every(stroke => !stroke.doubleArrow))
  assert.deepEqual(view.nodes.map(({ oid, x, y }) => ({ oid, x, y })),
    normalView.nodes.map(({ oid, x, y }) => ({ oid, x, y })))
  assert.equal(graph.locate('squash')?.parents, 1)
  assert.equal(normal.locate('squash')?.parents, 2)
})

test('a PR relation to a descendant cannot create a cycle or change a Git edge', () => {
  const topology = parseTopology('later target\ntarget base\nbase\n')
  const graph = layoutGraph(topology, ['later'], [], 'later', null, undefined,
    [{ source: 'later', target: 'target' }])
  const normal = layoutGraph(topology, ['later'], [], 'later')
  const bounds = { left: 0, top: 0, right: normal.size.x, bottom: normal.size.y }
  assert.deepEqual(graph.view(bounds), normal.view(bounds))
})

test('PR conversation uses commit time for comments and review targets for reviews and threads', () => {
  const comment = message('between B and C', '02')
  const review = { ...message('review', '03'), submittedAt: message('review', '03').createdAt, commit: { oid: 'old' }, state: 'COMMENTED' }
  const first = { ...message('line comment', '03'), commit: { oid: 'C' }, originalCommit: { oid: 'A' },
    path: 'src/app.ts', line: 3, originalLine: 2 }
  const reply = { ...first, ...message('reply', '04') }
  const thread = { id: 'thread', isResolved: true, comments: { nodes: [first, reply], pageInfo: { hasNextPage: false, endCursor: null } } }
  assert.equal(bodyConversation(pull)[0].oid, 'A')
  const entries = conversation(pull, [comment], [review], [{ thread, comments: [first, reply] }])
  assert.deepEqual(entries.map(entry => [entry.number, entry.oid]), [[42, 'B'], [42, 'old'], [42, 'A']])
  assert.deepEqual(entries[2].messages.map(entry => entry.id), ['line comment', 'reply'])
  assert.equal(entries[2].file, 'src/app.ts:2')
  assert.equal(entries[2].resolved, true)
  const anotherPull = { ...pull, summary: { ...summary, number: 43 } }
  assert.equal(conversation(anotherPull, [comment], [], [])[0].number, 43)
})
