export function githubNoreplyAvatar(author: string): string | undefined {
  const address = /<(?:(\d+)\+)?([a-z\d-]+)(?:\[bot\])?@users\.noreply\.github\.com>$/i.exec(author)
  if (!address) return
  const [, id, login] = address
  const key = id ? 'u/' + id : login.toLowerCase()
  return 'https://avatars.githubusercontent.com/' + key + '?s=48&v=4'
}
