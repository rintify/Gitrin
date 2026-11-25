const host = 'https://avatars.githubusercontent.com'
const size = '?s=48&v=4'

export function githubAuthorAvatar(author: string): string | undefined {
  const match = /<(?:(\d+)\+)?([a-z\d-]{1,39})(?:\[bot\])?@users\.noreply\.github\.com>$/i.exec(author)
  if (!match) return
  const [, id, login] = match
  return host + '/' + (id ? 'u/' + id : login.toLowerCase()) + size
}

export function githubProfileAvatar(url?: string | null): string | undefined {
  if (!url) return
  const match = /^https:\/\/avatars\.githubusercontent\.com\/(u\/\d+)(?:\?[^#]*)?$/.exec(url)
  if (match) return host + '/' + match[1] + size
}
