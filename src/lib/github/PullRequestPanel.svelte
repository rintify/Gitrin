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
  <div class="panel-body loading-region" aria-busy={loading}>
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

    {#each entries as entry (entry.number + '/' + entry.messages[0].id)}
      <section transition:slideView>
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
  section { margin-top: 15px; border: 1px solid var(--line); border-radius: 4px; padding: 10px; }
  .byline { margin: 7px 0; }
  article + article { border-top: 1px solid var(--line); margin-top: 10px; }
</style>
