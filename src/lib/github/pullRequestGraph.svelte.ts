import { githubPullRequestDetails, githubPullRequestPage } from '../api'
import {
  bodyConversation, conversation, pageNodes, type PullCommit, type PullConversation, type PullGraphData,
  type PullLine, type PullPage, type PullPageRequest, type PullRequest,
  type PullSummary,
} from './pullRequests'

export function createPullRequestGraph() {
  let generation = 0
  let root = ''
  let requests = $state.raw<PullRequest[]>([])
  let conversations = $state.raw(new Map<number, { updated: string; entries: PullConversation[] }>())
  let loading = $state(false)
  let reading = $state<number | null>(null)
  let errors = $state.raw(new Map<number, string>())
  let error = $state('')
  let loaded = $state(false)
  let nextCursor = $state<string | null>(null)

  const data = $derived.by<PullGraphData>(() => ({
    commits: requests.flatMap(pull => pull.commits.map(commit => ({
      oid: commit.oid, parents: commit.parents.nodes.flatMap(parent => parent ? [parent.oid] : []),
    }))),
    relations: requests.flatMap(pull => pull.target && pull.target !== pull.anchor
      ? [{ source: pull.anchor, target: pull.target }] : []),
    anchors: requests.flatMap(pull => pull.target ? [pull.anchor, pull.target] : [pull.anchor]),
  }))
  const labels = $derived(new Map(requests.flatMap(pull => pull.commits.map(commit => [commit.oid, commit] as const))))
  const entries = $derived(requests.flatMap(pull => {
    const loaded = conversations.get(pull.summary.number)
    return [...bodyConversation(pull), ...(loaded?.entries ?? [])]
  }))
  const envelopes = $derived.by(() => {
    const result = new Map<string, PullConversation[]>()
    for (const entry of entries) {
      if (!entry.oid) continue
      const items = result.get(entry.oid) ?? []
      items.push(entry)
      result.set(entry.oid, items)
    }
    return result
  })

  async function collect<T>(repository: string, token: number, page: PullPageRequest, seed: PullPage<T>, active: () => boolean) {
    const pages: T[][] = []
    const seen = new Set<string>()
    let response: PullPage<T> | null = seed
    while (response && generation === token && active()) {
      pages.push(pageNodes(response))
      const next: string | null = response.pageInfo.endCursor
      if (!response.pageInfo.hasNextPage || !next || seen.has(next)) break
      seen.add(next)
      response = await githubPullRequestPage<T>(repository, page, next)
    }
    if (page.kind === 'commits') pages.reverse()
    return pages.flat()
  }

  function clear(repository = '') {
    generation++
    root = repository
    requests = []
    conversations = new Map()
    errors = new Map()
    error = ''
    loaded = false
    nextCursor = null
    reading = null
    loading = false
  }

  function toPull(summary: PullSummary, commits: PullCommit[]): PullRequest {
    return {
      summary, commits, anchor: commits.some(commit => commit.oid === summary.headRefOid)
        ? summary.headRefOid : commits.at(-1)?.oid ?? summary.headRefOid,
      target: summary.state === 'MERGED' ? summary.mergeCommit?.oid ?? null : null,
    }
  }

  async function load(repository: string, more = false) {
    if (root !== repository) clear(repository)
    if (loading || reading !== null || (more && !nextCursor)) return
    const token = ++generation
    const cursor = more ? nextCursor : null
    loading = true
    error = ''
    try {
      const page = await githubPullRequestPage<PullSummary>(repository, { kind: 'index' }, cursor)
      if (generation !== token) return
      if (!page) throw new Error('GitHub のリモートが見つかりません')
      const previous = new Map(requests.map(pull => [pull.summary.number, pull]))
      const pagePulls = pageNodes(page).map(summary => {
        const prior = previous.get(summary.number)
        return prior?.summary.updatedAt === summary.updatedAt
          ? prior : toPull(summary, pageNodes(summary.commits).map(node => node.commit))
      })
      if (more) {
        for (const pull of pagePulls) previous.set(pull.summary.number, pull)
        requests = [...previous.values()]
      } else {
        requests = pagePulls
        const retained = new Set(requests.map(pull => pull.summary.number))
        conversations = new Map([...conversations].filter(([number]) => retained.has(number)))
        errors = new Map()
      }
      loaded = true
      nextCursor = page.pageInfo.hasNextPage && page.pageInfo.endCursor !== cursor ? page.pageInfo.endCursor : null
    } catch (failure) {
      if (generation === token) error = String(failure)
    } finally {
      if (generation === token) loading = false
    }
  }

  function hasConversation(pull: PullRequest) {
    return conversations.get(pull.summary.number)?.updated === pull.summary.updatedAt
  }

  async function read(pull: PullRequest, active: () => boolean) {
    const { number, updatedAt } = pull.summary
    if (loading || reading !== null || hasConversation(pull) || errors.has(number)) return
    const token = generation
    const repository = root
    reading = number
    try {
      const details = await githubPullRequestDetails(repository, number)
      if (generation !== token || !active()) return
      if (!details) throw new Error('GitHub のリモートが見つかりません')
      const commits = await collect(repository, token, { kind: 'commits', number }, pull.summary.commits, active)
      const complete = toPull(pull.summary, commits.map(node => node.commit))
      const comments = await collect(repository, token, { kind: 'comments', number }, details.comments, active)
      const reviews = await collect(repository, token, { kind: 'reviews', number }, details.reviews, active)
      const threads = await collect(repository, token, { kind: 'threads', number }, details.reviewThreads, active)
      if (generation !== token || !active()) return
      const grouped = []
      for (const thread of threads) {
        if (generation !== token || !active()) return
        const replies = await collect(repository, token, { kind: 'replies', thread: thread.id }, thread.comments, active)
        grouped.push({ thread, comments: replies })
      }
      if (generation !== token || !active()) return
      requests = requests.map(item => item.summary.number === number ? complete : item)
      const entries = conversation(complete, comments, reviews, grouped)
      if (generation === token) conversations = new Map(conversations).set(number, { updated: updatedAt, entries })
    } catch (failure) {
      if (generation === token && active()) errors = new Map(errors).set(number, String(failure))
    } finally {
      if (generation === token) reading = null
    }
  }

  function retry(number: number) {
    const next = new Map(errors)
    next.delete(number)
    errors = next
  }

  return {
    get requests() { return requests },
    get data() { return data },
    get labels() { return labels },
    get entries() { return entries },
    get envelopes() { return envelopes },
    get loading() { return loading },
    get reading() { return reading },
    get error() { return error },
    get errors() { return errors },
    get loaded() { return loaded },
    get hasMore() { return nextCursor !== null },
    clear, load, read, retry, hasConversation,
  }
}
