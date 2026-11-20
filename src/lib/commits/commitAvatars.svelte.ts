import { SvelteMap } from 'svelte/reactivity'
import { githubAvatars, type GraphLabel } from '../api'
import { githubNoreplyAvatar } from '../github/githubAvatar'

export function createCommitAvatars() {
  const avatars = new SvelteMap<string, string | null>()
  let account: string | null = null
  let loading = $state(false)

  function load(login: string | null, commits: GraphLabel[]) {
    if (account !== login) {
      account = login
      avatars.clear()
    }
    if (!login || loading) return
    const oids = commits.filter(commit => !avatars.has(commit.oid) && !githubNoreplyAvatar(commit.author))
      .slice(0, 40).map(commit => commit.oid)
    if (!oids.length) return
    loading = true
    const cache = (matches: Record<string, string>) => {
      if (login === account) for (const oid of oids) avatars.set(oid, matches[oid] ?? null)
    }
    void githubAvatars(oids).then(cache, () => cache({})).finally(() => { loading = false })
  }

  function url(commit: GraphLabel) {
    return githubNoreplyAvatar(commit.author) ?? avatars.get(commit.oid)
  }

  return { load, url }
}
