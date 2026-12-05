import assert from 'node:assert/strict'
import test from 'node:test'
import { branchNodeKey, changesNodeKey, checkoutNodeKey, graphColor, graphNodeHasKey, graphNodeKey, layoutGraph, layoutWorkspaceGraph, mergeArrowHalfHeight, parseTopology, type GraphBranch, type GraphStroke, type TopologyNode } from './graph.ts'
import { graphTransition } from './graphMotion.ts'
import { graphOrigin, lanePitch, revealOffset, rowPitch, zoomCamera } from './graphViewport.ts'
import { parseDiff } from '../diff/diff.ts'

const commit = (oid: string, ...parents: string[]): TopologyNode => ({ oid, parents })
const all = { left: 0, top: 0, right: 2000, bottom: 2000 }
const branch = (name: string, oid: string, remote = false): GraphBranch =>
  ({ name, oid, remote, reference: (remote ? 'refs/remotes/' : 'refs/heads/') + name })

const changesAt = (head: string | null, mergeHeads: string[] = [], reference: string | null = null, path = '/repo') =>
  ({ path, branch: reference, head, mergeHeads })

const linearHistory = (length: number, prefix = 'c') =>
  Array.from({ length }, (_, index) => commit(prefix + index, ...(index + 1 < length ? [prefix + (index + 1)] : [])))
const folding = { pinned: new Set<string>() }

test('a straight stretch folds starting at 12 commits and expands from the marker', () => {
  const short = layoutWorkspaceGraph(linearHistory(11), [], null, [], [], undefined, undefined, undefined, folding)
  assert.equal(short.view(all).nodes.length, 11)
  const graph = layoutWorkspaceGraph(linearHistory(12), [], null, [], [branch('main', 'c0')],
    undefined, undefined, undefined, folding)
  const closed = graph.view(all)
  const marker = closed.nodes.find(node => node.fold)!
  assert.deepEqual(marker.fold, { id: 'c4', count: 4 })
  assert.deepEqual(closed.nodes.flatMap(node => node.oid ?? []), ['c0', 'c1', 'c2', 'c3', 'c8', 'c9', 'c10', 'c11'])
  assert.equal(graph.locate('c8')!.y - marker.y, rowPitch)
  assert.ok(closed.strokes.some(stroke => stroke.x1 === marker.x && stroke.y1 < marker.y && stroke.y2 > marker.y))

  const found = graph.reveal('c6')
  assert.equal(found.expanded, true)
  assert.deepEqual(found.point, graph.locate('c6'))
  const open = graph.view(all)
  assert.equal(open.nodes.filter(node => node.oid).length, 12)
  assert.equal(graph.locate('c8')!.y - marker.y, 4 * rowPitch)
  const tween = graphTransition(closed, open)!
  const opening = tween(open, .5).nodes.find(node => node.oid === 'c6')!
  assert.ok(opening.y > marker.y && opening.y < found.point!.y)
  assert.equal(opening.opacity, .5)

  const clipped = { ...open, nodes: open.nodes.filter(node => node.y <= marker.y + rowPitch) }
  const pushed = graphTransition(closed, clipped, new Map([['c8', graph.locate('c8')!.y]]))!(clipped, .5)
  const leaving = pushed.nodes.find(node => node.oid === 'c8')!
  assert.equal(leaving.y, marker.y + 2.5 * rowPitch)
  assert.equal(leaving.opacity, 1)

  const last = graph.locate('c11')!.y
  assert.equal(graph.closeFolds(['c4'], last), -3 * rowPitch)
  assert.equal(graph.locate('c11')!.y, last - 3 * rowPitch)
  assert.deepEqual(graph.view(all), closed)
})

test('folding a parallel history spaces the visible commits on the remaining grid rows', () => {
  const history = (prefix: string, count: number) => Array.from({ length: count }, (_, i) =>
    commit(prefix + i, i + 1 === count ? 'base' : prefix + (i + 1)))
  const rows = [commit('top', 'long0', 'short0'), ...history('long', 48), ...history('short', 6), commit('base')]
  const tips = { local: 'short0', remote: null }
  const graph = layoutWorkspaceGraph(rows, [], tips, [], [], undefined, undefined, undefined, folding)
  const full = layoutGraph(rows, [], tips)
  const positions = () => Array.from({ length: 6 }, (_, i) => graph.locate('short' + i)!.y)
  const closed = positions()
  const gaps = closed.slice(1).map((y, i) => y - closed[i])
  assert.ok(Math.max(...gaps) - Math.min(...gaps) <= rowPitch)
  for (const [i, y] of closed.entries()) {
    assert.equal((y - graphOrigin.y) % rowPitch, 0)
    assert.ok(graph.view({ ...all, top: y, bottom: y }).nodes.some(node => node.oid === 'short' + i))
  }
  const marker = graph.view(all).nodes.find(node => node.fold)!.fold!
  assert.ok(graph.openFold(marker.id))
  assert.deepEqual(positions(), closed.map((_, i) => full.locate('short' + i)!.y))
  graph.closeFolds([marker.id], 0)
  assert.deepEqual(positions(), closed)
})

test('published and local stretches are counted independently along the same rail', () => {
  const mixed = layoutWorkspaceGraph(linearHistory(22), ['c11'], null, [], [], undefined, undefined, undefined, folding)
  assert.equal(mixed.view(all).nodes.filter(node => node.fold).length, 0)
  const graph = layoutWorkspaceGraph(linearHistory(24), ['c12'], null, [], [], undefined, undefined, undefined, folding)
  assert.deepEqual(graph.view(all).nodes.flatMap(node => node.fold ? [[node.fold.id, node.remote]] : []),
    [['c4', false], ['c16', true]])
  assert.ok(graph.openFold('c4'))
  assert.deepEqual(graph.view(all).nodes.flatMap(node => node.fold?.id ?? []), ['c16'])
})

test('forks, merges and other lanes stay visible when a straight stretch folds', () => {
  const rows = linearHistory(28)
  rows[10] = commit('c10', 'c11', 'side')
  rows.splice(12, 0, commit('side', 'c16'))
  const baseline = layoutGraph(rows, [])
  const graph = layoutWorkspaceGraph(rows, [], null, [], [], undefined, undefined, undefined, folding)
  assert.deepEqual(graph.view(all).nodes.flatMap(node => node.fold?.id ?? []), [])
  assert.deepEqual(graph.view(all), baseline.view(all))

  const history = linearHistory(16).concat(linearHistory(11, 'other-c'))
  const unfolded = layoutGraph(history, [])
  const parallel = layoutWorkspaceGraph(history, [], null, [], [], undefined, undefined, undefined, folding)
  const visible = parallel.view(all).nodes
  assert.deepEqual(visible.flatMap(node => node.fold ?? []), [{ id: 'c4', count: 2 }])
  assert.deepEqual(visible.flatMap(node => node.oid?.startsWith('c') ? [node.oid] : []),
    ['c0', 'c1', 'c2', 'c3', 'c4', 'c5', 'c6', 'c7', 'c8', 'c9', 'c12', 'c13', 'c14', 'c15'])
  assert.equal(parallel.reveal('c4').expanded, false)
  assert.equal(unfolded.locate('c15')!.y - parallel.locate('c15')!.y, rowPitch)
  for (let index = 1; index < 11; index++) {
    assert.equal(parallel.locate('other-c' + index)!.y - parallel.locate('other-c' + (index - 1))!.y, rowPitch)
  }
})

test('a stretch stays visible if other nodes occupy every row it could free', () => {
  const history = linearHistory(12).concat(linearHistory(11, 'other-c'))
  const unfolded = layoutGraph(history, [])
  const graph = layoutWorkspaceGraph(history, [], null, [], [], undefined, undefined, undefined, folding)
  assert.deepEqual(graph.view(all), unfolded.view(all))
})

test('parallel folds free shared rows together and restore them when either fold opens', () => {
  const history = linearHistory(20).concat(linearHistory(20, 'other-c'))
  const options = { pinned: new Set(['other-c3', 'other-c16']) }
  const unfolded = layoutGraph(history, [])
  const graph = layoutWorkspaceGraph(history, [], null, [], [], undefined, undefined, undefined, options)
  const closed = graph.view(all)
  const markers = closed.nodes.filter(node => node.fold)
  assert.deepEqual(markers.map(node => node.fold), [{ id: 'c4', count: 6 }, { id: 'other-c7', count: 6 }])
  assert.equal(markers[0].y, unfolded.locate('c7')!.y)
  assert.equal(unfolded.locate('c19')!.y - graph.locate('c19')!.y, 5 * rowPitch)
  assert.ok(closed.nodes.some(node => node.oid === 'c13'))

  assert.equal(graph.reveal('c10').expanded, true)
  const open = graph.view(all)
  assert.equal(open.nodes.length, 40)
  assert.deepEqual(open.strokes, unfolded.view(all).strokes)
  const half = graphTransition(closed, open)!(open, .5)
  const expanding = half.nodes.find(node => node.oid === 'c10')!
  assert.equal(expanding.y, (markers[0].y + unfolded.locate('c10')!.y) / 2)
  assert.equal(expanding.opacity, .5)
  const anchor = graph.locate('c19')!.y
  assert.equal(graph.closeFolds(['c4'], anchor), -5 * rowPitch)
  assert.deepEqual(graph.view(all), closed)
})

test('a fold can skip tens of thousands of commits and reveal a deep viewport', () => {
  const graph = layoutWorkspaceGraph(linearHistory(30_000), [], null, [], [], undefined, undefined, undefined, folding)
  assert.equal(graph.view(all).nodes.length, 9)
  const marker = graph.view(all).nodes.find(node => node.fold)!
  assert.equal(marker.fold?.count, 29_992)
  const point = graph.reveal('c25000').point!
  const view = graph.view({ ...all, top: point.y - rowPitch, bottom: point.y + rowPitch })
  assert.deepEqual(view.nodes.map(node => node.oid), ['c24999', 'c25000', 'c25001'])
  assert.equal(view.strokes.length, 1)
})

test('a deletion preview reveals affected commits and keeps earlier folds compact', () => {
  const refs = [branch('main', 'c0')]
  const rows = linearHistory(24)
  const removed = new Set(['c17'])
  const graph = layoutWorkspaceGraph(rows, ['c12'], null, [], refs, undefined, undefined, undefined, folding)
  const preview = layoutWorkspaceGraph(rows, ['c12'], null, [], refs, removed, undefined, refs[0].reference,
    { ...folding, shownForDeletion: removed })
  assert.deepEqual(preview.view(all).nodes.flatMap(node => node.fold?.id ?? []), ['c4'])
  assert.ok(preview.view(all).nodes.some(node => node.oid === 'c17'))
  const later = preview.locate('c23')!.y
  assert.equal(graph.projectY(preview.unprojectY(later)), graph.locate('c23')!.y)
  assert.ok(preview.deletionBounds(branchNodeKey(refs[0].reference))!.bottom >= preview.locate('c17')!.y)
})

test('branch refs at the same commit have their own nodes and removal previews', () => {
  const rows = parseTopology('newer shared\nshared root\nroot\n')
  const branches = [branch('main', 'shared'), branch('topic', 'shared'), branch('origin/main', 'shared', true)]
  const layout = (removedReference?: string) => layoutWorkspaceGraph(rows, ['shared'], null, [], branches,
    undefined, undefined, removedReference)
  const graph = layout()
  const shared = graph.locate('shared')!
  const tips = branches.map(ref => graph.locate(branchNodeKey(ref.reference))!)
  assert.equal(new Set(tips.map(node => node.x + ',' + node.y)).size, branches.length)
  const { nodes, strokes } = graph.view(all)
  for (const tip of tips) {
    assert.ok(nodes.includes(tip))
    assert.ok(tip.y < shared.y)
    assert.ok(strokes.some(stroke => !stroke.dashed && stroke.x1 === tip.x && stroke.y1 === tip.y))
  }
  assert.equal(tips[2].remote, true)
  const ref = branches[1].reference
  const key = branchNodeKey(ref)
  const preview = layout(ref)
  assert.deepEqual(preview.deletionBounds(key)?.tip, { x: tips[1].x, y: tips[1].y })
  const removing = preview.view(all).strokes.filter(stroke => stroke.removing)
  assert.ok(removing.some(stroke => stroke.x1 === tips[1].x && stroke.y1 === tips[1].y))
  assert.ok(!removing.some(stroke => stroke.x1 === tips[0].x && stroke.y1 === tips[0].y))
})

test('Changes follows the checked out ref across same-commit switches and detach', () => {
  const rows = parseTopology('head root\nside root\nroot\n')
  const branches = [branch('main', 'head'), branch('topic', 'head')]
  const refs = new Map(branches.map(ref => [ref.reference, ref]))
  for (const reference of [branches[0].reference, branches[1].reference, null]) {
    const graph = layoutWorkspaceGraph(rows, [], null, [changesAt('head', ['side'], reference)], branches)
    const key = checkoutNodeKey(reference, 'head', refs)!
    assert.equal(key, reference ? branchNodeKey(reference) : 'head')
    const tip = graph.locate(key)!
    const { nodes, strokes } = graph.view(all)
    const changes = nodes.find(node => graphNodeKey(node) === changesNodeKey('/repo'))!
    assert.ok(strokes.some(stroke => stroke.dashed && (reference
      ? stroke.x2 === tip.x && stroke.y2 === tip.y
      : stroke.id.startsWith('leg:head:'))))
    assert.ok(strokes.some(stroke => stroke.dashed && stroke.arrow && stroke.y2 === changes.y))
  }
})

test('origin and its synchronized tracking branches share one node and keep their ref keys', () => {
  const rows = parseTopology('ahead shared\nshared root\nroot\n')
  const origin = branch('origin/main', 'shared', true)
  const main = { ...branch('main', 'shared'), upstream: origin.reference }
  const local = { ...branch('release', 'shared'), upstream: origin.reference }
  const ahead = { ...branch('next', 'ahead'), upstream: origin.reference }
  const unrelated = branch('topic', 'shared')
  const defaultTips = { local: main.oid, remote: origin.oid, localReference: main.reference, remoteReference: origin.reference }
  const changes = [changesAt('shared', [], local.reference)]
  const refs = [local, origin, ahead, unrelated, main]
  const graph = layoutWorkspaceGraph(rows, [origin.oid], defaultTips, changes, refs)
  const key = branchNodeKey(main.reference)
  const tip = graph.locate(key)!
  const { nodes, strokes } = graph.view(all)
  assert.equal(tip.x, graphOrigin.x)
  assert.equal(tip.remote, true)
  assert.equal(graphNodeKey(tip), key)
  assert.equal(nodes.filter(node => node.branch).length, 3)
  for (const ref of [local, origin]) {
    assert.equal(graph.locate(branchNodeKey(ref.reference)), tip)
    assert.ok(graphNodeHasKey(tip, branchNodeKey(ref.reference)))
  }
  for (const ref of [ahead, unrelated]) {
    assert.notEqual(graph.locate(branchNodeKey(ref.reference)), tip)
  }
  assert.ok(strokes.some(stroke => stroke.dashed && stroke.x2 === tip.x && stroke.y2 === tip.y))

  const preview = layoutWorkspaceGraph(rows, [origin.oid], defaultTips, changes, refs,
    undefined, undefined, main.reference)
  assert.deepEqual(preview.deletionBounds(key)?.tip, { x: tip.x, y: tip.y })
  assert.ok(!preview.view(all).strokes.some(stroke => stroke.removing))
})

test('only the unshared fork without commits or Changes is dimmed', () => {
  const rows = parseTopology('committed shared\nshared root\nroot\n')
  const main = branch('main', 'shared')
  const empty = branch('empty', 'shared')
  const topic = branch('topic', 'committed')
  const branches = [main, empty, topic]
  const defaultTips = { local: 'shared', remote: null, localReference: main.reference }

  for (const changes of [[], [changesAt('shared', [], empty.reference)]]) {
    const graph = layoutWorkspaceGraph(rows, [], defaultTips, changes, branches)
    const key = branchNodeKey(empty.reference)
    const tip = graph.locate(key)!
    const { strokes } = graph.view(all)
    const dimmed = changes.length === 0
    assert.equal(tip.dimmed, dimmed)
    assert.equal(graph.locate(branchNodeKey(main.reference))!.x, graph.locate('shared')!.x)
    assert.equal(graph.locate(branchNodeKey(topic.reference))!.dimmed, false)
    const branchLeg = strokes.filter(stroke => stroke.id.startsWith('leg:shared:' + key))
    assert.ok(branchLeg.some(stroke => stroke.controls))
    assert.ok(branchLeg.every(stroke => stroke.dimmed === dimmed))
    assert.ok(strokes.some(stroke => stroke.x1 === tip.x && stroke.y1 === tip.y && stroke.dimmed === dimmed))
    assert.ok(strokes.some(stroke => stroke.y1 === stroke.y2 && stroke.dimmed === dimmed))
    for (const stroke of strokes.filter(stroke => stroke.id.startsWith('leg:shared:committed'))) {
      assert.ok(!stroke.dimmed)
    }
  }
})

test('a merged branch previews its next commit on the same rail with a dimmed extension', () => {
  const rows = parseTopology('newer merge\nmerge main side\nmain root\nside root\nroot\n')
  const defaults = { local: 'newer', remote: null }
  const [idleView, , committedView] = (['idle', 'changes', 'commit'] as const).map(state => {
    const oid = state === 'commit' ? 'next' : 'side'
    const ref = branch('origin/topic', oid, true)
    const key = branchNodeKey(ref.reference)
    const topology = state === 'commit' ? [commit('next', 'side'), ...rows] : rows
    const changes = state === 'changes' ? [changesAt(oid, [], ref.reference)] : []
    const graph = layoutWorkspaceGraph(topology, [oid], defaults, changes, [ref])
    const tip = graph.locate(key)!
    const side = graph.locate('side')!
    const continuation = graph.locate(oid)!
    const view = graph.view(all)
    const { strokes } = view
    const idle = state === 'idle'
    assert.equal(tip.x, side.x)
    assert.equal(continuation.x, side.x)
    assert.equal(tip.color, side.color)
    assert.equal(tip.dimmed, idle)
    assert.ok(tip.y < graph.locate('merge')!.y)
    const arrival = strokes.filter(stroke => stroke.id.startsWith('merge:side:merge:'))
    assert.ok(arrival.some(stroke => stroke.arrow))
    assert.ok(arrival.every(stroke => stroke.dimmed === !idle))
    const rail = strokes.filter(stroke => stroke.x1 === side.x && stroke.x2 === side.x)
    assert.ok(rail.some(stroke => stroke.y1 === tip.y && stroke.dimmed === idle))
    assert.ok(rail.some(stroke => stroke.y1 <= side.y && side.y <= stroke.y2 && !stroke.dimmed))
    if (state === 'changes') assert.ok(rail.some(stroke => stroke.dashed && stroke.y2 === tip.y))
    if (idle) {
      const preview = layoutWorkspaceGraph(rows, [oid], defaults, [], [ref], undefined, undefined, ref.reference)
      const highlighted = preview.view(all).strokes.filter(stroke => stroke.removing)
      assert.ok(highlighted.some(stroke => stroke.y1 === tip.y && stroke.dimmed))
      assert.ok(highlighted.every(stroke => stroke.y2 < side.y))
    }
    return view
  })
  const animate = graphTransition(idleView, committedView)!
  const mergeShaft = (view: ReturnType<typeof animate>) => view.strokes.find(stroke => stroke.id === 'merge:side:merge:shaft')!
  assert.ok(Math.abs(mergeShaft(animate(committedView, .5)).dimmedMix! - .5) < 1e-9)
  assert.equal(mergeShaft(animate(committedView, 1)).dimmed, true)
})

test('dirty worktrees sharing a commit have independent Changes nodes and edges', () => {
  const rows = parseTopology('head root\nside root\nroot\n')
  const branches = [branch('main', 'head'), branch('topic', 'head'), branch('clean', 'head')]
  const changes = [
    changesAt('head', [], branches[0].reference),
    changesAt('head', [], branches[1].reference, '/topic'),
    changesAt('head', ['side'], null, '/detached'),
    changesAt('head', [], null, '/second-detached'),
  ]
  const graph = layoutWorkspaceGraph(rows, [], { local: 'head', remote: null, localReference: branches[0].reference },
    changes, branches)
  const { nodes, strokes } = graph.view(all)
  const worktrees = changes.map(({ path }) => graph.locate(changesNodeKey(path))!)
  assert.deepEqual(worktrees.map(node => node.changesPath), changes.map(change => change.path))
  assert.equal(new Set(worktrees.map(node => node.x + ',' + node.y)).size, changes.length)
  assert.equal(nodes.filter(node => node.changesPath !== undefined).length, changes.length)
  for (const [index, ref] of branches.slice(0, 2).entries()) {
    const tip = graph.locate(branchNodeKey(ref.reference))!
    assert.equal(tip.dimmed, false)
    assert.ok(strokes.some(edge => edge.dashed && edge.x1 === worktrees[index].x && edge.y1 === worktrees[index].y
      && edge.x2 === tip.x && edge.y2 === tip.y))
  }
  assert.equal(graph.locate(branchNodeKey(branches[2].reference))!.dimmed, true)
  assert.ok(strokes.some(edge => edge.dashed && edge.arrow && edge.y2 === worktrees[2].y))
  for (const worktree of worktrees.slice(2)) {
    assert.ok(strokes.some(edge => edge.dashed && edge.id.startsWith('leg:head:' + graphNodeKey(worktree) + ':')))
  }
})

test('moving a ref keeps a single animated branch node', () => {
  const rows = parseTopology('main root\nside root\nroot\n')
  function view(oid: string) {
    const refs = [branch('main', 'main'), branch('topic', oid)]
    return layoutWorkspaceGraph(rows, [], null, [], refs).view(all)
  }
  const [before, after] = [view('root'), view('side')]
  const key = branchNodeKey('refs/heads/topic')
  const position = (nodes: typeof before.nodes) => nodes.find(node => graphNodeKey(node) === key)!
  const midway = graphTransition(before, after)!(after, .5)
  assert.equal(midway.nodes.filter(node => graphNodeKey(node) === key).length, 1)
  assert.equal(position(midway.nodes).x, (position(before.nodes).x + position(after.nodes).x) / 2)
  assert.equal(position(midway.nodes).y, (position(before.nodes).y + position(after.nodes).y) / 2)
})

test('deletion highlights only the unshared part of a fork', () => {
  const rows = [commit('main', 'root'), commit('near', 'root'), commit('right', 'root'), commit('root')]
  const graph = layoutGraph(rows, [], null, new Set(['right']))
  const near = graph.locate('near')!
  const far = graph.locate('right')!
  const { strokes } = graph.view(all)
  const fork = strokes.filter(stroke => !stroke.controls && stroke.y1 === stroke.y2)
  assert.equal(fork.length, 2)
  assert.deepEqual(fork.map(stroke => !!stroke.removing), [false, true])
  assert.equal(fork[0].x2, fork[1].x1)
  assert.ok(fork[0].x2 < near.x)
  assert.ok(strokes.some(stroke => stroke.removing && stroke.x1 === far.x && stroke.y1 === far.y))
})

test('deletion highlights the merge arrow and stops the rails at the surviving parents', () => {
  const rows = [commit('merge', 'main', 'side'), commit('main', 'root'), commit('side', 'root'), commit('root')]
  const graph = layoutGraph(rows, [], null, new Set(['merge']))
  const { strokes } = graph.view(all)
  assert.ok(strokes.some(stroke => stroke.arrow && stroke.removing))
  for (const oid of ['main', 'side']) {
    const parent = graph.locate(oid)!
    const rail = strokes.filter(stroke => stroke.x1 === parent.x && stroke.x2 === parent.x)
    assert.ok(rail.some(stroke => stroke.removing && stroke.y2 === parent.y))
    assert.ok(rail.some(stroke => !stroke.removing && stroke.y1 === parent.y))
  }
  assert.equal(graph.deletionBounds('merge')?.right, graph.locate('side')?.x)
})

function strokeGeometry(strokes: GraphStroke[]) {
  const geometry: Omit<GraphStroke, 'id'>[] = []
  for (const { dashed: _, id: _id, ...stroke } of strokes) {
    const previous = geometry.at(-1)
    if (previous && stroke.color === previous.color && !stroke.controls && !previous.controls
      && stroke.arrow === undefined && previous.arrow === undefined
      && stroke.x1 === previous.x2 && stroke.y1 === previous.y2
      && (stroke.x1 === stroke.x2 ? previous.x1 === previous.x2 : stroke.y1 === stroke.y2 && previous.y1 === previous.y2)) {
      previous.x2 = stroke.x2
      previous.y2 = stroke.y2
    } else {
      geometry.push(stroke)
    }
  }
  return geometry
}

test('a merge moves shared nodes and rails before drawing its curve and arrow', () => {
  const rows = parseTopology('main root\nside root\nroot\n')
  const before = layoutGraph(rows, []).view(all)
  const after = layoutGraph([commit('merge', 'main', 'side'), ...rows], []).view(all)
  const sample = graphTransition(before, after)!
  const midway = sample(after, .21)
  const y = (nodes: typeof before.nodes) => nodes.find(node => node.oid === 'main')!.y
  assert.ok(y(before.nodes) < y(midway.nodes) && y(midway.nodes) < y(after.nodes))
  const side = midway.nodes.find(node => node.oid === 'side')!
  assert.ok(midway.strokes.some(stroke => stroke.x1 === side.x && stroke.x2 === side.x && stroke.y1 === side.y))
  assert.equal(midway.strokes.find(stroke => stroke.arrow)!.drawn, 0)
  const bend = sample(after, .568).strokes.find(stroke => stroke.id === 'merge:side:merge')!
  assert.ok(bend.drawn! > 0 && bend.drawn! < 1)
  const drawing = sample(after, .8)
  const arrow = drawing.strokes.find(stroke => stroke.arrow)!
  assert.ok(arrow.drawn! > 0 && arrow.drawn! < 1)
  // A newer layout starts with the exact length already on screen.
  const interrupted = graphTransition(drawing, before)!(before, 0)
  assert.equal(interrupted.strokes.find(stroke => stroke.arrow)?.drawn, arrow.drawn)
  assert.equal(interrupted.nodes.find(node => node.oid === 'merge')?.leaving, true)
  assert.equal(sample(after, 1), after)
  assert.equal(graphTransition(after, structuredClone(after)), undefined)
})

test('a continuous rail reaches each added node in order and retracts in reverse', () => {
  const before = layoutGraph(parseTopology('main root\nroot'), []).view(all)
  const after = layoutGraph(parseTopology('n3 n2\nn2 n1\nn1 main\nmain root\nroot'), []).view(all)
  const grow = graphTransition(before, after)!
  const retract = graphTransition(after, before)!
  const tips: number[] = []
  const newNodes = ['n1', 'n2', 'n3']
  const firstVisible = new Map<string, number>()
  for (let i = 1; i < 100; i++) {
    const progress = i / 100
    const frame = grow(after, progress)
    const reversed = retract(before, 1 - progress)
    if (progress >= .42) {
      const tip = Math.min(...frame.strokes.map(stroke => stroke.y1))
      tips.push(tip)
      assert.ok(Math.abs(tip - Math.min(...reversed.strokes.map(stroke => stroke.y1))) < 1e-8)
      for (const oid of newNodes) {
        const node = frame.nodes.find(node => node.oid === oid)!
        const leaving = reversed.nodes.find(node => node.oid === oid)
        assert.equal(node.scale, node.opacity)
        assert.ok(Math.abs(node.scale! - (leaving?.scale ?? 0)) < 1e-8)
        if (node.scale! > 0) {
          assert.ok(tip <= node.y)
          if (!firstVisible.has(oid)) firstVisible.set(oid, i)
        }
      }
    }
  }
  assert.deepEqual([...firstVisible.keys()], newNodes)
  assert.ok(tips.every((tip, i) => i === 0 || tip <= tips[i - 1]))
  assert.ok(new Set(tips).size > 20)
})

test('a new sibling grows from the end of the existing shared fork', () => {
  const before = layoutGraph(parseTopology('main root\nnear root\nroot'), []).view(all)
  const after = layoutGraph(parseTopology('main root\nnear root\nright root\nroot'), []).view(all)
  const sample = graphTransition(before, after)!
  const retract = graphTransition(after, before)!
  const oldRail = before.strokes.find(stroke => stroke.id.startsWith('fork:') && !stroke.controls)!
  const last = after.strokes.find(stroke => stroke.id === oldRail.id)!
  const fork = sample(after, .35).strokes.find(stroke => stroke.id === oldRail.id)!
  assert.equal(fork.x1, oldRail.x1)
  assert.ok(fork.x2 > oldRail.x2 && fork.x2 < last.x2)
  const leaving = retract(before, .65).strokes.find(stroke => stroke.id === oldRail.id)!
  assert.ok(Math.abs(fork.x2 - leaving.x2) < 1e-8)
  assert.equal(sample(after, .35).strokes.find(stroke => stroke.id === 'leg:root:right:0')?.drawn, 0)
  assert.equal(sample(after, .35).nodes.find(node => node.oid === 'right')?.scale, 0)
  assert.ok(sample(after, .9).nodes.find(node => node.oid === 'right')!.scale! > 0)
})

test('the worktree uses the same vertices and edges as a new merge commit', () => {
  const rows = parseTopology('head root\nside root\nroot\n')
  const before = layoutWorkspaceGraph(rows, [], null, [changesAt('head', ['side'])])
  const after = layoutGraph([commit('merge', 'head', 'side'), ...rows], [])
  const expected = after.view(all)
  const preview = before.view(all)
  assert.deepEqual(preview.nodes, expected.nodes.map(node => node.oid === 'merge' ? { ...node, oid: null, changesPath: '/repo' } : node))
  assert.deepEqual(strokeGeometry(preview.strokes), strokeGeometry(expected.strokes))
  assert.ok(expected.strokes.some(stroke => stroke.arrow))
  assert.ok(preview.strokes.some(stroke => stroke.arrow && stroke.dashed))
  assert.ok(expected.strokes.every(stroke => !stroke.dashed))
  assert.equal(before.locate(changesNodeKey('/repo'))?.oid, null)
})

test('the worktree forks from a detached HEAD below the current branch tip', () => {
  const graph = layoutWorkspaceGraph(parseTopology('tip head\nhead root\nroot\n'), [], null, [changesAt('head')])
  const worktree = graph.view(all).nodes.find(node => node.oid === null)!
  const head = graph.locate('head')!
  assert.notEqual(worktree.x, head.x)
  assert.ok(worktree.y < head.y)
  assert.ok(graph.view(all).strokes.some(stroke => stroke.color === worktree.color && stroke.fromColor === head.color && stroke.dashed))
})

test('Changes does not sit on an existing merge connector', () => {
  const rows = parseTopology('topic merge\nmerge side head\nside older\nolder root\nhead root\nroot\n')
  const graph = layoutWorkspaceGraph(rows, ['topic'], null, [changesAt('head')])
  const { nodes, strokes } = graph.view(all)
  const worktree = nodes.find(node => node.oid === null)!
  const head = graph.locate('head')!
  const merge = graph.locate('merge')!
  assert.notEqual(worktree.x, head.x)
  const arrival = strokes.find(stroke => stroke.id.startsWith('merge:') && stroke.controls && stroke.y2 === merge.y)!
  assert.equal(arrival.x1, head.x)
  assert.ok(strokes.some(stroke => stroke.arrow && !stroke.dashed && stroke.y2 === merge.y && stroke.x1 === arrival.x2))
  assert.ok(strokes.some(stroke => stroke.dashed && stroke.x2 === worktree.x))
})

test('old merges below the worktree do not force it off the HEAD rail', () => {
  const rows = parseTopology('topic merge\nhead older\nmerge side older\nside root\nolder root\nroot\n')
  const graph = layoutWorkspaceGraph(rows, [], null, [changesAt('head')])
  const worktree = graph.view(all).nodes.find(node => node.oid === null)!
  const head = graph.locate('head')!
  assert.equal(worktree.x, head.x)
  assert.equal(worktree.color, head.color)
})

test('only the edge from HEAD to Changes is dashed on a continuous rail', () => {
  const graph = layoutWorkspaceGraph(parseTopology('head root\nroot\n'), [], null, [changesAt('head')])
  const { nodes, strokes } = graph.view(all)
  const worktree = nodes.find(node => node.oid === null)!
  const head = graph.locate('head')!
  assert.deepEqual(strokes.map(stroke => [stroke.y1, stroke.y2, !!stroke.dashed]), [
    [worktree.y, head.y, true],
    [head.y, graph.locate('root')!.y, false],
  ])
})

test('published commits and their rails use the same track color as local history', () => {
  const rows = parseTopology('remote ahead\nahead shared\nlocal shared\nshared root\nroot\n')
  const graph = layoutGraph(rows, ['remote'])
  const remote = graph.locate('remote')!
  assert.ok(remote.remote && graph.locate('ahead')!.remote && graph.locate('shared')!.remote)
  assert.equal(graph.locate('local')!.remote, false)
  const rail = graph.view(all).strokes.find(stroke => stroke.x1 === remote.x
    && stroke.x2 === remote.x && stroke.y1 === remote.y)!
  assert.ok(rail.y2 > graph.locate('ahead')!.y)
  assert.equal(rail.color, remote.color)
  assert.match(graphColor(remote.color), /^hsl\(/)
})

test('remote and pending merge arrows both use their source track colors', () => {
  const rows = parseTopology('remote base side\nhead base\nside base\nbase root\nroot\n')
  const graph = layoutWorkspaceGraph(rows, ['remote'], null, [changesAt('head', ['remote'])])
  const { nodes, strokes } = graph.view(all)
  const remote = graph.locate('remote')!
  const side = graph.locate('side')!
  const worktree = nodes.find(node => node.oid === null)!
  assert.ok(remote.remote && side.remote)
  assert.ok(strokes.some(stroke => stroke.arrow && stroke.y2 === remote.y && stroke.color === side.color))
  assert.ok(strokes.some(stroke => stroke.arrow && stroke.y2 === worktree.y && stroke.dashed
    && stroke.color === remote.color))
})

test('the worktree is the first vertex when the repository has no commits', () => {
  const { nodes, strokes } = layoutWorkspaceGraph([], [], null, [changesAt(null)]).view(all)
  assert.equal(nodes.length, 1)
  assert.equal(nodes[0].oid, null)
  assert.equal(nodes[0].parents, 0)
  assert.equal(strokes.length, 0)
})

test('sibling branches peel upward from their shared edge and blend into their own colors', () => {
  const rows = [commit('head', 'main'), commit('main', 'root'),
    commit('side3', 'root'), commit('side2', 'root'), commit('side1', 'root'), commit('root')]
  const graph = layoutGraph(rows, ['side2'])
  const head = graph.locate('head')!
  const main = graph.locate('main')!
  const root = graph.locate('root')!
  const side1 = graph.locate('side1')!
  const side2 = graph.locate('side2')!
  const side3 = graph.locate('side3')!
  assert.equal(head.x, main.x)
  assert.equal(main.x, root.x)
  assert.equal(main.y, side1.y)
  assert.equal(main.y, side2.y)
  assert.ok(head.y < side1.y)
  assert.deepEqual([head.remote, main.remote, root.remote, side1.remote, side2.remote], [false, false, true, false, true])
  const { strokes } = graph.view(all)
  const splits = [side1, side2, side3].map(node => strokes.find(stroke => stroke.color === node.color && stroke.fromColor !== undefined)!)
  const bars = strokes.filter(stroke => stroke.y1 === stroke.y2)
  assert.equal(bars.length, 1)
  const [bar] = bars
  assert.equal(bar.color, root.color)
  for (const [index, split] of splits.entries()) {
    assert.equal(split.fromColor, root.color)
    assert.equal(split.y1, bar.y1)
    assert.equal(split.controls![0].y, bar.y1)
    assert.equal(split.x2, [side1, side2, side3][index].x)
    assert.ok(split.x1 >= bar.x1 && split.x1 <= bar.x2)
  }
  for (const { y1, y2, controls } of strokes.filter(stroke => stroke.controls)) {
    const [a, b] = controls!
    assert.ok(y1 >= a.y && a.y >= b.y && b.y >= y2 && y1 > y2)
  }
  assert.equal(new Set([head, side1, side2].map(node => graphColor(node.color))).size, 3)
})

test('sibling branches leave a merged commit at the height of its merge connector when the row is clear', () => {
  const rows = parseTopology('newer merge\nmerge main side\nmain root\nside root\nroot\n')
  const refs = [branch('origin/topic', 'side', true), branch('k', 'side'), branch('h', 'side')]
  const graph = layoutWorkspaceGraph(rows, ['side'], { local: 'newer', remote: null }, [], refs)
  const { strokes } = graph.view(all)
  const side = graph.locate('side')!
  const merge = graph.locate('merge')!
  const mergeCurve = strokes.find(stroke => stroke.id === 'merge:side:merge')!
  const forkCurves = strokes.filter(stroke => stroke.id.startsWith('fork:side:') && stroke.controls)
  assert.equal(forkCurves.length, 1)
  // Both connectors bend away from the same point on the rail and run at the merge height.
  assert.equal(forkCurves[0].y1, mergeCurve.y1)
  assert.equal(forkCurves[0].y2, merge.y)
  assert.equal(Math.sign(forkCurves[0].x2 - side.x), -Math.sign(mergeCurve.x2 - side.x))
  const heads = refs.map(ref => graph.locate(branchNodeKey(ref.reference))!).filter(node => node.x !== side.x)
  assert.equal(heads.length, 2)
  for (const head of heads) assert.ok(head.y < merge.y)
  // The original columns are kept.
  const stacked = layoutWorkspaceGraph(rows, ['side'], { local: 'newer', remote: null }, [], refs.slice(0, 1))
  assert.equal(stacked.locate('side')!.x, side.x)
})

test('a fork at merge height never runs through a node in random histories', () => {
  let seed = 7
  const random = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648
  let aligned = 0
  for (let trial = 0; trial < 150; trial++) {
    const size = 6 + Math.floor(random() * 20)
    const history: TopologyNode[] = []
    for (let index = size - 1; index >= 0; index--) {
      const older = size - 1 - index
      const parents: string[] = []
      if (older > 0) parents.push('c' + (index + 1 + Math.floor(random() * Math.min(3, older))))
      const second = 'c' + (index + 1 + Math.floor(random() * older))
      if (older > 2 && random() < .3 && !parents.includes(second)) parents.push(second)
      history.unshift(commit('c' + index, ...parents))
    }
    const refs = Array.from({ length: 6 }, (_, index) => branch('b' + index, 'c' + Math.floor(random() * size)))
    const { nodes, strokes } = layoutWorkspaceGraph(history, [], { local: 'c0', remote: null }, [], refs)
      .view({ left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 })
    assert.equal(new Set(nodes.map(node => node.x + ',' + node.y)).size, nodes.length)
    const mergeHeights = new Set(strokes.filter(stroke => stroke.id.startsWith('merge:') && stroke.controls).map(stroke => stroke.y2))
    for (const run of strokes.filter(stroke => stroke.id.startsWith('fork:') && !stroke.controls)) {
      if (mergeHeights.has(run.y1)) aligned++
      const left = Math.min(run.x1, run.x2)
      const right = Math.max(run.x1, run.x2)
      assert.ok(!nodes.some(node => Math.abs(node.y - run.y1) < 15 && node.x > left + 1 && node.x < right - 1))
    }
  }
  assert.ok(aligned > 0)
})

test('a fork stays visibly distinct when the track palette cycles back to its parent hue', () => {
  const sides = Array.from({ length: 34 }, (_, index) => commit(`side-${String(index + 1).padStart(2, '0')}`, 'root'))
  const graph = layoutGraph([commit('main', 'root'), ...sides, commit('root')],
    [], { local: 'main', remote: null })
  const root = graph.locate('root')!
  const side = graph.locate('side-34')!
  const hue = (color: number) => Number(graphColor(color).split(' ')[0].slice(4))
  const difference = Math.abs(hue(root.color) - hue(side.color))
  assert.ok(Math.min(difference, 360 - difference) >= 45)
  const strokes = graph.view({ ...all, right: graph.size.x }).strokes
  assert.ok(strokes.some(stroke => stroke.fromColor === root.color && stroke.color === side.color && stroke.x2 === side.x))
})

test('secondary parents join a horizontal arrow on the right side of the merge node', () => {
  const rows = parseTopology('head main side1 side2\nside2 root\nside1 root\nmain root\nroot\n')
  const graph = layoutGraph(rows, ['main', 'side1'])
  const target = graph.locate('head')!
  const { strokes } = graph.view(all)
  const arrows = strokes.filter(stroke => stroke.arrow)
  assert.equal(arrows.length, 1)
  assert.equal(arrows[0].y1, target.y)
  assert.equal(arrows[0].y2, target.y)
  assert.equal(arrows[0].x2, target.x + 10)
  assert.ok(arrows[0].x1 > arrows[0].x2)
  const bars = strokes.filter(stroke => !stroke.arrow && stroke.y1 === stroke.y2).sort((a, b) => a.y1 - b.y1)
  for (const [index, bar] of bars.slice(1).entries()) {
    assert.ok(bar.y1 - bars[index].y1 >= 42)
  }
  assert.equal(arrows[0].dimmed, false)
  assert.ok(strokes.every(stroke => stroke.controls || stroke.x1 === stroke.x2 || stroke.y1 === stroke.y2))
  assert.equal(graph.locate('side2')!.remote, false)
  assert.equal(target.remote, false)
  assert.ok(graph.locate('root')!.remote)
})

test('successive merges from main keep both first-parent histories straight', () => {
  const rows = parseTopology('tip m2\nm2 m1\nm1 base\nside-end second\nsecond first m1\nfirst side base\nside root\nbase root\nroot\n')
  const graph = layoutGraph(rows, [], { local: 'tip', remote: null })
  const node = (oid: string) => graph.locate(oid)!
  for (const oid of ['tip', 'm2', 'm1', 'base', 'root']) assert.equal(node(oid).x, graphOrigin.x)
  for (const oid of ['side-end', 'second', 'first']) assert.equal(node(oid).x, node('side').x)
  for (const [source, merge, next] of [['base', 'first', 'm1'], ['m1', 'second', 'm2']]) {
    assert.ok(node(next).y < node(merge).y && node(merge).y < node(source).y)
  }
})

test('parallel histories stay aligned to the grid and a lone commit centers below a crossing arrow', () => {
  const chain = (length: number, prefix: string, parent: string) => {
    const commits = linearHistory(length, prefix)
    commits.at(-1)!.parents = [parent]
    return commits
  }
  const rows = [
    ...chain(7, 'a', 'am'), ...chain(7, 'b', 'bm'), ...chain(10, 'c', 'root'),
    ...chain(8, 'main', 'source'),
    ...parseTopology('am abase source\nbm bbase source\nabase root\nbbase root\nsource root\nroot'),
  ]
  const graph = layoutGraph(rows, [], { local: 'main0', remote: null })
  const point = (oid: string) => graph.locate(oid)!
  const gap = (upper: string, lower: string) => point(lower).y - point(upper).y
  const arrows = graph.view(all).strokes.filter(stroke => stroke.arrow)
  assert.equal(arrows.length, 2)
  assert.equal(gap('am', 'bm'), 60)
  assert.equal(gap('a5', 'a6'), rowPitch)
  assert.equal(gap('a6', 'am'), rowPitch)
  for (let index = 0; index < 7; index++) {
    assert.equal(point('a' + index).y, point('b' + index).y)
  }

  const before = point('c7')
  const centered = point('c8')
  const older = point('c9')
  for (const arrow of arrows) {
    assert.ok(arrow.x1 < before.x && before.x < arrow.x2)
    assert.ok(before.y + 14 < arrow.y1 && arrow.y1 < centered.y - 14)
  }
  const lastArrow = Math.max(...arrows.map(arrow => arrow.y1))
  assert.equal(centered.y, (lastArrow + mergeArrowHalfHeight + older.y) / 2)
})

test('later work on a merged side branch forks at the merged parent in both graph views', () => {
  const rows = parseTopology('main da\nhead da\nda aa\naa merge\nmerge af pr91\nL D\nD pr91\npr91 root\naf root\nroot\n')
  const layout = (removed?: Set<string>) =>
    layoutGraph(rows, ['main'], { local: null, remote: 'main' }, removed)
  const normal = layout()
  const preview = layout(new Set(['L', 'D']))
  assert.deepEqual(preview.view(all).nodes, normal.view(all).nodes)
  for (const graph of [normal, preview]) {
    const source = graph.locate('pr91')!
    const next = graph.locate('D')!
    const merge = graph.locate('merge')!
    assert.notEqual(next.x, source.x)
    assert.equal(graph.locate('L')!.x, next.x)
    const { strokes } = graph.view(all)
    const fork = strokes.find(stroke => stroke.id.startsWith('fork:pr91:') && stroke.controls && stroke.x1 === source.x
      && stroke.y1 < source.y && stroke.y1 > next.y)!
    assert.ok(fork)
    assert.equal(!!fork.removing, graph === preview)
    const arrival = strokes.find(stroke => stroke.controls && stroke.x1 === source.x && stroke.y2 === merge.y)!
    assert.ok(arrival && !arrival.removing)
    assert.ok(strokes.some(stroke => stroke.arrow && !stroke.removing && stroke.y2 === merge.y
      && stroke.x1 === arrival.x2))
  }
})

test('crossing reduction keeps the default remote in the leftmost lane through nested merges', () => {
  const rows = parseTopology('3 0 2\n2 1 0\n1 0\n0\n')
  const remote = branch('origin/main', '1', true)
  const tips = { local: null, remote: remote.oid, remoteReference: remote.reference }
  const graph = layoutWorkspaceGraph(rows, [remote.oid], tips, [], [remote])
  for (const key of [branchNodeKey(remote.reference), remote.oid]) {
    assert.equal(graph.locate(key)?.x, graphOrigin.x)
  }
})

test('a short sibling branch reuses the first side lane after crossing reduction', () => {
  const rows = parseTopology('6 2\n5 2\n4 1\n3 0 1\n2 1\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '6', local: null })
  assert.equal(graph.locate('6')?.x, graphOrigin.x)
  assert.equal(graph.locate('5')?.x, graphOrigin.x + lanePitch)
})

test('a branch can pass an occupied middle column to use a free inner lane', () => {
  const rows = parseTopology('7 1 2\n6 2 4\n5 0\n4 2\n3 2 1\n2 1\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '7', local: null })
  assert.equal(graph.locate('7')?.x, graphOrigin.x)
  assert.equal(graph.locate('5')?.x, graphOrigin.x + lanePitch)
})

test('a whole first-parent segment fits in the lane freed just above its first commit', () => {
  const rows = parseTopology('5 3\n4 3\n3 2 1\n2 1\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '5', local: null })
  const lane = graphOrigin.x + lanePitch
  for (const oid of ['4', '1', '0']) assert.equal(graph.locate(oid)?.x, lane)
  const top = graph.locate('1')!.y
  const bottom = graph.locate('0')!.y
  assert.ok(graph.view(all).strokes.some(stroke => stroke.x1 === lane && stroke.x2 === lane
    && stroke.y1 <= top && stroke.y2 >= bottom))
})

test('a leftward fork uses the available lane immediately left of its source', () => {
  const rows = parseTopology('5 1 3\n4 0\n3 1 0\n2 1\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '5', local: null })
  const source = graph.locate('0')!
  const child = graph.locate('4')!
  assert.equal(graph.locate('5')?.x, graphOrigin.x)
  assert.equal(source.x - child.x, lanePitch)
  const leg = graph.view(all).strokes.find(stroke => stroke.id.startsWith('leg:0:4:') && stroke.controls)
  assert.equal(leg?.x2, child.x)
})

test('a free lane shortens both connections when crossings are tied', () => {
  const rows = parseTopology('8 0 1\n7 2 5\n6 1\n5 0\n4 1\n3 2 0\n2 1\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '8', local: null })
  const merge = graph.locate('7')!
  assert.equal(merge.x - graph.locate('2')!.x, lanePitch)
  assert.equal(graph.locate('5')!.x - merge.x, lanePitch)
})

test('nested merge layout accepts a dimmed crossing and avoids full-opacity crossings', () => {
  const rows = parseTopology('8 3 5\n7 4 6\n6 4\n5 3 4\n4 3\n3 1\n2 1 0\n1 0\n0\n')
  const graph = layoutGraph(rows, [], { remote: '8', local: null })
  const { strokes } = graph.view(all)
  const rails = strokes.filter(edge => edge.x1 === edge.x2)
  const crossingBars = strokes.filter(bar => bar.y1 === bar.y2
    && rails.some(rail => rail.y1 < bar.y1 && bar.y1 < rail.y2
      && Math.min(bar.x1, bar.x2) < rail.x1 && rail.x1 < Math.max(bar.x1, bar.x2)))
  assert.deepEqual(crossingBars.map(bar => [bar.id, bar.dimmed]), [['merge:4:5:shaft', true]])
})

test('origin wins a lane tie but stays outside a merge it would cross', () => {
  function layout(history: string, tip: string, refs: GraphBranch[] = []) {
    const remote = branch('origin/topic', tip, true)
    return layoutWorkspaceGraph(parseTopology(history), [tip], { local: 'main', remote: null }, [], [remote, ...refs])
  }
  const siblings = layout('main base\na root\nz root\nbase root\nroot\n', 'z')
  assert.ok(siblings.locate('z')!.x < siblings.locate('a')!.x)
  const merge = layout('main aa\naa merge\nmerge af source\nL D\nD source\nsource root\naf root\nroot\n',
    'L', [branch('origin/release', 'source', true)])
  assert.ok(merge.locate('merge')!.x < merge.locate('source')!.x)
  assert.ok(merge.locate('source')!.x < merge.locate('D')!.x)
})

test('a merge from an older ancestor uses just the two commit columns', () => {
  const rows = parseTopology('head main older\nmain older\nolder root\nroot\n')
  const graph = layoutGraph(rows, [])
  const source = graph.locate('older')!
  const target = graph.locate('head')!
  const { strokes } = graph.view(all)
  const main = graph.locate('main')!
  assert.equal(main.x, target.x)
  assert.notEqual(main.x, source.x)
  const split = strokes.find(stroke => stroke.controls && stroke.x1 === source.x
    && stroke.y1 > main.y && stroke.y1 < source.y)!
  assert.ok(split)
  const bend = strokes.find(stroke => stroke.controls && stroke.y2 === target.y)!
  assert.equal(bend.x1, source.x)
  assert.ok(strokes.every(stroke => [stroke.x1, stroke.x2].every(x =>
    x >= Math.min(source.x, main.x) && x <= Math.max(source.x, main.x))))
  assert.ok(strokes.some(stroke => stroke.arrow && stroke.x1 === bend.x2 && stroke.y1 === target.y
    && Math.abs(stroke.x2 - target.x) === 10))
  const slice = graph.view({ ...all, top: split.y1 - 2, bottom: split.y1 - 1 })
  assert.ok(slice.strokes.includes(split))
})

test('merges from the same internal parent reach their targets without crossing unrelated nodes', () => {
  const rows = parseTopology('a m source\nb n source\nm base\nn base\nsidetip mid\nmid source\nsource base\nbase\n')
  const graph = layoutGraph(rows, [])
  const { strokes, nodes } = graph.view(all)
  const arrows = strokes.filter(stroke => stroke.arrow)
  assert.equal(arrows.length, 2)
  const targets = ['a', 'b'].map(oid => graph.locate(oid)!)
  assert.ok(Math.abs(targets[0].y - targets[1].y) >= 60)
  for (const target of targets) {
    const arrow = arrows.find(stroke => stroke.y2 === target.y)!
    const bend = strokes.find(stroke => stroke.controls && stroke.x2 === arrow.x1 && stroke.y2 === arrow.y1)!
    assert.equal(Math.abs(arrow.x2 - target.x), 10)
    assert.ok(nodes.every(node => node.y !== target.y || node === target
      || node.x < Math.min(bend.x1, target.x) || node.x > Math.max(bend.x1, target.x)))
    const source = graph.locate('source')!
    assert.equal(bend.x1, source.x)
    assert.ok(nodes.every(node => node.x !== source.x || node.y < target.y || node.y >= source.y))
  }
})

test('moving HEAD back keeps newer commits on the same graph line', () => {
  const rows = parseTopology('side middle\nnewest middle\nmiddle root\nroot\n')
  const before = layoutWorkspaceGraph(rows, [], null, [changesAt('newest')])
  const after = layoutWorkspaceGraph(rows, [], null, [changesAt('middle')])
  assert.equal(after.locate('newest')!.x, after.locate('middle')!.x)
  assert.equal(after.locate('newest')!.x, before.locate('newest')!.x)
  assert.ok(after.locate('newest')!.y < after.locate('middle')!.y)
  assert.ok(after.view(all).nodes.some(node => node.oid === 'side'))
})

test('the same history keeps its geometry when remote tips and rev-list order change', () => {
  const rows = parseTopology('dev fire\nfire fix\nfix merge\nmerge side base\nmain base\nside root\nbase root\nroot\n')
  const reordered = parseTopology('main base\ndev fire\nfire fix\nfix merge\nmerge side base\nbase root\nside root\nroot\n')
  const defaultTips = { local: null, remote: 'main' }
  const before = layoutGraph(rows, ['main'], defaultTips)
  const after = layoutGraph(reordered, ['main', 'dev'], defaultTips)
  const positions = (graph: ReturnType<typeof layoutGraph>) =>
    graph.view(all).nodes.map(({ oid, x, y, color }) => ({ oid, x, y, color }))
  assert.deepEqual(positions(after), positions(before))
  assert.equal(after.locate('main')!.x, graphOrigin.x)
  assert.equal(after.locate('dev')!.x, after.locate('fire')!.x)
  assert.ok(after.locate('fire')!.x > graphOrigin.x)
  assert.equal(before.locate('dev')!.remote, false)
  assert.ok(after.locate('dev')!.remote)
})

test('local and remote default tips stay together on the left when the local default is ahead', () => {
  const rows = parseTopology('feature local\nlocal remote\nremote root\nroot\n')
  const graph = layoutGraph(rows, ['remote'], { local: 'local', remote: 'remote' })
  for (const oid of ['local', 'remote', 'root']) assert.equal(graph.locate(oid)?.x, graphOrigin.x)
  assert.ok(graph.locate('feature')!.x > graphOrigin.x)
})

test('the remote default stays on the left when the local default diverges', () => {
  const rows = parseTopology('feature local\nlocal root\nremote root\nroot\n')
  const graph = layoutGraph(rows, ['remote'], { local: 'local', remote: 'remote' })
  assert.equal(graph.locate('remote')?.x, graphOrigin.x)
  assert.ok(graph.locate('local')!.x > graphOrigin.x)
})

test('the remote default arrow stays on the left when other refs share its tip or local work advances', () => {
  const remote = branch('canonical/release/stable', 'published', true)
  const alias = branch('archive/release/stable', 'published', true)
  const initial = parseTopology('published root\nroot\n')
  const ahead = [commit('local', 'published'), ...initial]
  for (const [head, rows] of [['published', initial], ['local', ahead]] as const) {
    const local = branch('release/stable', head)
    const tips = { local: head, remote: remote.oid, localReference: local.reference, remoteReference: remote.reference }
    const graph = layoutWorkspaceGraph(rows, [remote.oid], tips, [changesAt(head, [], local.reference)],
      [alias, local, remote])
    for (const key of [branchNodeKey(remote.reference), remote.oid, 'root']) {
      assert.equal(graph.locate(key)?.x, graphOrigin.x)
    }
    for (const key of [branchNodeKey(alias.reference), branchNodeKey(local.reference), changesNodeKey('/repo')]) {
      assert.ok(graph.locate(key)!.x > graphOrigin.x)
    }
    const remoteNode = graph.locate(branchNodeKey(remote.reference))!
    assert.ok(graph.view(all).strokes.some(stroke => !stroke.dashed && stroke.x1 === remoteNode.x
      && stroke.x2 === remoteNode.x && stroke.y1 === remoteNode.y && stroke.y2 === graph.locate('root')!.y))
  }
})

test('diff line selection uses original indexes and preserves old/new line numbers', () => {
  const rows = parseDiff('--- a/file\n+++ b/file\n@@ -3 +3,2 @@\n-old\n+new\n+extra\n')
  assert.deepEqual(rows.slice(3).map(row => [row.index, row.old, row.next]), [[3, 3, null], [4, null, 3], [5, null, 4]])
})

test('zoom keeps the touched graph location under the pinch midpoint', () => {
  const from = { x: 50, y: 40 }
  const to = { x: 80, y: 60 }
  const camera = { x: 10, y: -20, scale: 1 }
  const next = zoomCamera(camera, from, to, 2)
  assert.deepEqual(next, { x: 0, y: -60, scale: 2 })
  assert.equal(zoomCamera(next, from, to, 10).scale, 2.4)
  assert.equal(zoomCamera(next, from, to, .01).scale, .22)
})

test('a deep graph viewport returns only nearby nodes and keeps its continuous track', () => {
  const rows = Array.from({ length: 100_000 }, (_, index) =>
    index === 99_999 ? commit(String(index)) : commit(String(index), String(index + 1)))
  const graph = layoutGraph(rows, ['50000'])
  const center = graph.locate('50000')!
  const { nodes, strokes } = graph.view({ left: 0, right: 500, top: center.y - 250, bottom: center.y + 250 })
  assert.ok(nodes.some(node => node.oid === center.oid && node.remote))
  assert.ok(nodes.length <= Math.ceil(500 / rowPitch) + 1)
  assert.equal(strokes.length, 1)
  assert.equal(strokes[0].x1, center.x)
  assert.equal(strokes[0].y2, graph.locate('99999')!.y)
})

test('revealing a graph item preserves its position when it fits', () => {
  assert.equal(revealOffset(200, 120, 16, 984), 0)
  assert.equal(revealOffset(8, 120, 16, 984), 8)
  assert.equal(revealOffset(900, 120, 16, 984), -36)
  assert.equal(revealOffset(16, 300, 16, 234), 0)
})
