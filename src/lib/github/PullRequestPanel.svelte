<script lang="ts">
  import { slideView } from '../ui/motion'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'
  import GitHubLink from './GitHubLink.svelte'
  import InspectorHeader from '../ui/InspectorHeader.svelte'
  import CommitMarkdown from '../commits/CommitMarkdown.svelte'
  import type { CopyText } from '../clipboard'
  import { openWebLink } from '../api'
  import { pullState, type PullCommit, type PullConversation, type PullRequest } from './pullRequests'

  let { pull, commit, oid, entries, loading, error, retry, showPull, seek, report, copyText, githubCommunication }: {
    copyText: CopyText
    githubCommunication?: boolean
    pull?: PullRequest
    commit?: PullCommit
    oid?: string
    entries: PullConversation[]
    loading: boolean
    error?: string
    retry: () => void
    showPull: (number: number) => void
    seek: (oid: string) => void
    report: (error: unknown) => void
  } = $props()
  let summary = $derived(pull?.summary)
  let status = $derived(summary ? pullState(summary) : null)
  const date = (value: string) => new Date(value).toLocaleString('ja-JP', { dateStyle: 'medium', timeStyle: 'short' })

  // Long conversations render in steps as the reader nears the end, instead of every message at once.
  const step = 30
  let limit = $state(step)
  let body = $state<HTMLDivElement>()
  let sentinel = $state<HTMLDivElement>()
  // Entries from this index on were added by scrolling, so they appear at full height at once.
  // A sliding intro would start them collapsed and keep the end in view, loading every step.
  let pagedFrom = Infinity
  const shownEntries = $derived(entries.slice(0, limit))
  // A primitive changes only when another PR or commit is shown, not when the same PR is refreshed.
  const shownTarget = $derived(pull?.summary.number ?? oid ?? commit?.oid)
  $effect(() => {
    void shownTarget
    limit = step
    pagedFrom = Infinity
  })
  $effect(() => {
    const target = sentinel
    // A new observer reports at once, so loading continues while the end is still near.
    void limit
    if (!target || !body) return
    const observer = new IntersectionObserver(found => {
      if (!found.some(entry => entry.isIntersecting)) return
      pagedFrom = Math.min(pagedFrom, limit)
      limit += step
    }, { root: body, rootMargin: '600px 0px' })
    observer.observe(target)
    return () => observer.disconnect()
  })
  const entryIntro = (node: Element, index: number) => index >= pagedFrom ? { duration: 0 } : slideView(node)
</script>

<aside aria-label={summary ? 'PR の会話' : commit ? 'コミットの詳細' : 'コミットの会話'}>
  {#if commit && !summary}
    <InspectorHeader subject={commit.messageHeadline || 'メッセージなし'}>
      {#snippet action()}
        {#if githubCommunication !== undefined}
          <GitHubLink kind="commit" value={commit.oid} communication={githubCommunication} {report} />
        {/if}
      {/snippet}
    </InspectorHeader>
  {:else}
  <header>
    <span>{summary ? 'PR #' + summary.number : 'コミットの会話'}</span>
    {#if summary}<CopyButton value={String(summary.number)} label="PR番号" {copyText} />
    {:else if oid && githubCommunication !== undefined}
      <GitHubLink kind="commit" value={oid} communication={githubCommunication} {report} />
    {/if}
  </header>
  {/if}
  <div class="panel-body loading-region" aria-busy={loading} bind:this={body}>
    <LoadingSpinner pending={loading} label="会話を読み込み中" />
    {#if summary && status && pull}
      <div class="status" style:color={status.color}><Icon name={status.icon} />{status.label}</div>
      <h2>{summary.title}</h2>
      <p class="meta"><Icon name="branch" size={12} />{summary.headRefName}</p>
      <p class="meta">{summary.author?.login ?? '不明'} · {date(summary.createdAt)}</p>
      <nav aria-label="PR の位置">
        <button class="quiet" onclick={() => seek(pull!.anchor)}>元の枝</button>
        {#if pull.target}<button class="quiet" onclick={() => seek(pull!.target!)}>取り込み先</button>{/if}
        <button class="quiet" onclick={() => openWebLink(summary!.url).catch(report)}><Icon name="external" size={13} />GitHub</button>
      </nav>
    {:else if commit}
      <h2>{commit.messageHeadline}</h2>
      <p class="meta">{commit.author?.name ?? '不明'} · {date(commit.committedDate)}</p>
      {@render copyValue(commit.oid, 'コミットID')}
      {#if commit.messageBody}<CommitMarkdown body={commit.messageBody} />{/if}
    {:else if oid}
      {@render copyValue(oid, 'コミットID')}
    {/if}

    {#each shownEntries as entry, index (entry.number + '/' + entry.messages[0].id)}
      <section transition:entryIntro={index}>
        <div class="entry-heading">
          {#if !summary}<button class="quiet" onclick={() => showPull(entry.number)}>PR #{entry.number}</button>{/if}
          <strong>{entry.kind}</strong>
          {#if entry.resolved !== undefined}<span>{entry.resolved ? '解決済み' : '未解決'}</span>{/if}
        </div>
        {#if entry.file}{@render copyValue(entry.file.path, '相対パス', entry.file.path + (entry.file.line === null ? '' : ':' + entry.file.line))}{/if}
        {#if summary && entry.oid}{@render copyValue(entry.oid, 'コミットID')}{/if}
        {#each entry.messages as message (message.id)}
          <article transition:slideView>
            <div class="byline">
              <strong>{message.author?.login ?? '不明'}</strong>
              <time datetime={message.createdAt}>{date(message.createdAt)}</time>
              <button class="icon quiet" aria-label="この投稿を GitHub で開く" onclick={() => openWebLink(message.url).catch(report)}><Icon name="external" size={12} /></button>
            </div>
            <CommitMarkdown body={message.body} />
          </article>
        {/each}
      </section>
    {/each}
    {#if entries.length > limit}<div class="more" bind:this={sentinel} role="status">残り {entries.length - limit} 件を読み込み中</div>{/if}
    {#if error}<div transition:slideView><p role="status">{error}</p><button class="quiet" onclick={retry}>会話を再取得</button></div>{/if}
    {#if summary && !entries.length && !loading && !error}<p class="meta" transition:slideView>会話はまだありません</p>{/if}
  </div>
</aside>

{#snippet copyValue(value: string, label: string, display = value)}
  <p class="sha copy-value"><span class="copyable">{display}</span><CopyButton {value} {label} {copyText} /></p>
{/snippet}

<style>
  aside { display: flex; flex-direction: column; height: 100%; }
  header { display: flex; align-items: center; justify-content: space-between; font-weight: 650; padding: 6px 12px; border-bottom: 1px solid var(--line); }
  .panel-body { flex: 1; padding: 14px; overflow: auto; overflow-wrap: anywhere; }
  .status, .meta, nav, .byline, .entry-heading { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  h2 { font-size: 16px; margin: 8px 0; }
  .status, .meta, .sha, .entry-heading, .byline { font-size: 12px; }
  .meta, .sha, time, .entry-heading span { color: var(--muted, #aaa); }
  .sha { font-family: var(--mono); }
  section { margin-top: 15px; border: 1px solid var(--line); border-radius: 4px; padding: 10px;
    content-visibility: auto; contain-intrinsic-size: auto 160px; }
  .more { margin-top: 15px; font-size: 12px; color: var(--muted, #aaa); }
  .byline { margin: 7px 0; }
  article + article { border-top: 1px solid var(--line); margin-top: 10px; }
</style>
