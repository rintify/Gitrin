import type { TopologyNode } from '../graph/graph.ts'

export interface PullPage<T> {
  nodes: (T | null)[]
  pageInfo: { hasNextPage: boolean; endCursor: string | null }
}

export type PullPageRequest = { kind: 'index' } |
  { kind: 'commits' | 'comments' | 'reviews' | 'threads'; number: number } |
  { kind: 'replies'; thread: string }

export interface PullCommit {
  oid: string
  committedDate: string
  messageHeadline: string
  messageBody: string
  author: { name: string | null; user: { avatarUrl: string } | null } | null
  parents: { nodes: ({ oid: string } | null)[] }
}

export interface PullSummary {
  number: number
  title: string
  url: string
  body: string
  author: { login: string } | null
  createdAt: string
  updatedAt: string
  state: 'OPEN' | 'MERGED' | 'CLOSED'
  isDraft: boolean
  headRefName: string
  headRefOid: string
  mergeCommit: { oid: string } | null
  commits: PullPage<{ commit: PullCommit }>
}

export interface PullMessage {
  id: string
  author: { login: string } | null
  body: string
  createdAt: string
  url: string
}

export interface PullReview extends PullMessage {
  submittedAt: string | null
  commit: { oid: string } | null
  state: string
}

export interface PullLine extends PullMessage {
  commit: { oid: string } | null
  originalCommit: { oid: string } | null
  path: string
  line: number | null
  originalLine: number | null
}

export interface PullThread {
  id: string
  isResolved: boolean
  comments: PullPage<PullLine>
}

export interface PullConversation {
  number: number
  oid: string | null
  kind: string
  messages: PullMessage[]
  file?: { path: string; line: number | null }
  resolved?: boolean
}

export interface PullDetails {
  comments: PullPage<PullMessage>
  reviews: PullPage<PullReview>
  reviewThreads: PullPage<PullThread>
}

export interface PullRequest {
  summary: PullSummary
  commits: PullCommit[]
  anchor: string
  target: string | null
}

export interface PullGraphData {
  commits: TopologyNode[]
  relations: PullMerge[]
  anchors: string[]
}

export interface PullMerge { source: string; target: string }

export function pageNodes<T>(page: PullPage<T>): T[] {
  return page.nodes.filter((node): node is T => node !== null)
}

export function pullState(pull: PullSummary) {
  if (pull.state === 'MERGED') return { label: 'Merged', icon: 'merge', color: '#c9a7ff' }
  if (pull.state === 'CLOSED') return { label: 'Closed', icon: 'close', color: '#ff9da8' }
  if (pull.isDraft) return { label: 'Draft', icon: 'edit', color: '#bababa' }
  return { label: 'Open', icon: 'branch', color: '#79dfa1' }
}

export function messageCommit(commits: PullCommit[], time: string) {
  const date = Date.parse(time)
  let closest: PullCommit | undefined
  let best = -Infinity
  for (const commit of commits) {
    const committed = Date.parse(commit.committedDate)
    if (committed <= date && committed >= best) {
      best = committed
      closest = commit
    }
  }
  return (closest ?? commits[0])?.oid ?? null
}

export function bodyConversation(pull: PullRequest): PullConversation[] {
  const { summary } = pull
  return summary.body.trim() ? [{
    number: summary.number, oid: messageCommit(pull.commits, summary.createdAt), kind: 'PR 本文',
    messages: [{ ...summary, id: 'body' }],
  }] : []
}

export function conversation(pull: PullRequest, comments: PullMessage[], reviews: PullReview[],
  threads: { thread: PullThread; comments: PullLine[] }[]): PullConversation[] {
  const number = pull.summary.number
  const result: PullConversation[] = [
    ...comments.map(message => ({
      number, oid: messageCommit(pull.commits, message.createdAt), kind: 'コメント', messages: [message],
    })),
    ...reviews.filter(review => review.submittedAt && review.state !== 'PENDING' && review.body.trim()).map(review => ({
      number, oid: review.commit?.oid ?? null, kind: 'レビュー', messages: [{ ...review, createdAt: review.submittedAt! }],
    })),
  ]
  for (const { thread, comments: lines } of threads) {
    const first = lines[0]
    if (!first) continue
    const line = first.originalLine ?? first.line
    result.push({
      number, oid: first.originalCommit?.oid ?? first.commit?.oid ?? null, kind: '行コメント',
      messages: lines, file: { path: first.path, line }, resolved: thread.isResolved,
    })
  }
  return result.sort((a, b) => a.messages[0].createdAt.localeCompare(b.messages[0].createdAt))
}

export function includePullCommits(local: TopologyNode[], extra: TopologyNode[]) {
  const known = new Set(local.map(commit => commit.oid))
  const missing = new Map(extra.filter(commit => !known.has(commit.oid)).map(commit => [commit.oid, commit]))
  const ordered: TopologyNode[] = []
  const seen = new Set<string>()
  for (const commit of missing.values()) {
    const pending = [{ commit, visited: false }]
    while (pending.length) {
      const step = pending.pop()!
      if (step.visited) {
        ordered.push(step.commit)
      } else if (!seen.has(step.commit.oid)) {
        seen.add(step.commit.oid)
        pending.push({ ...step, visited: true })
        for (const oid of step.commit.parents) {
          const parent = missing.get(oid)
          if (parent && !seen.has(oid)) pending.push({ commit: parent, visited: false })
        }
      }
    }
  }
  return { topology: [...ordered.reverse(), ...local], missing }
}
