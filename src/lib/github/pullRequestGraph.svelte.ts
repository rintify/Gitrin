import { githubPullRequestPage } from '../api'
import {
  bodyConversation, conversation, pageNodes, type PullCommit, type PullConversation, type PullGraphData,
  type PullLine, type PullMessage, type PullPage, type PullPageRequest, type PullRequest, type PullReview,
  type PullSummary, type PullThread,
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
  let supported = $state(false)

  const data = $derived.by<PullGraphData>(() => ({
    commits: requests.flatMap(pull => pull.commits.map(commit => ({
      oid: commit.oid, parents: commit.parents.nodes.flatMap(parent => parent ? [parent.oid] : []),
    }))),
    relations: requests.flatMap(pull => pull.target && pull.target !== pull.anchor
      ? [{ source: pull.anchor, target: pull.target }] : []),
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

  async function collect<T>(repository: string, token: number, page: PullPageRequest, seed?: PullPage<T>) {
    const nodes: T[] = []
    let response = seed ?? await githubPullRequestPage<T>(repository, page, null)
    while (response && generation === token) {
      nodes.push(...pageNodes(response))
      const next = response.pageInfo.endCursor
      if (!response.pageInfo.hasNextPage || !next) break
      response = await githubPullRequestPage<T>(repository, page, next)
    }
    return nodes
  }

  function clear(repository = '') {
    generation++
    root = repository
    requests = []
    conversations = new Map()
    errors = new Map()
    error = ''
    supported = false
    reading = null
    loading = false
  }

  async function load(repository: string) {
    if (root !== repository) clear(repository)
    const token = ++generation
    loading = true
    error = ''
    reading = null
    errors = new Map()
    let cursor: string | null = null
    const nextRequests: PullRequest[] = []
    try {
      do {
        const page: PullPage<PullSummary> | null = await githubPullRequestPage(repository, { kind: 'index' }, cursor)
        if (generation !== token || !page) return
        supported = true
        const pagePulls = await Promise.all(pageNodes(page).map(async summary => {
          const commits = (await collect(repository, token, { kind: 'commits', number: summary.number }, summary.commits))
            .map(node => node.commit)
          return {
            summary, commits, anchor: commits.some(commit => commit.oid === summary.headRefOid)
              ? summary.headRefOid : commits.at(-1)?.oid ?? summary.headRefOid,
            target: summary.state === 'MERGED' ? summary.mergeCommit?.oid ?? null : null,
          }
        }))
        if (generation !== token) return
        nextRequests.push(...pagePulls)
        const known = new Set(nextRequests.map(pull => pull.summary.number))
        requests = [...nextRequests, ...requests.filter(pull => !known.has(pull.summary.number))]
        cursor = page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null
      } while (cursor)
      requests = nextRequests
    } catch (failure) {
      if (generation === token) error = String(failure)
    } finally {
      if (generation === token) loading = false
    }
  }

  function hasConversation(pull: PullRequest) {
    return conversations.get(pull.summary.number)?.updated === pull.summary.updatedAt
  }

  async function read(pull: PullRequest) {
    const { number, updatedAt } = pull.summary
    if (reading !== null || hasConversation(pull) || errors.has(number)) return
    const token = generation
    const repository = root
    reading = number
    try {
      const [comments, reviews, threads] = await Promise.all([
        collect<PullMessage>(repository, token, { kind: 'comments', number }),
        collect<PullReview>(repository, token, { kind: 'reviews', number }),
        collect<PullThread>(repository, token, { kind: 'threads', number }),
      ])
      if (generation !== token) return
      const grouped = []
      for (const thread of threads) {
        if (generation !== token) return
        const replies = await collect<PullLine>(repository, token, { kind: 'replies', thread: thread.id }, thread.comments)
        grouped.push({ thread, comments: replies })
      }
      const entries = conversation(pull, comments, reviews, grouped)
      if (generation === token) conversations = new Map(conversations).set(number, { updated: updatedAt, entries })
    } catch (failure) {
      if (generation === token) errors = new Map(errors).set(number, String(failure))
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
    get supported() { return supported },
    clear, load, read, retry, hasConversation,
  }
}
