<script lang="ts">
  import { shortOid, type Change, type ConflictFileAction } from '../api'
  import Icon from '../ui/Icon.svelte'
  import { unavailable, type Reason } from '../ui/unavailable'
  import { compareSubmodule, family, type Submodule, type SubmoduleCommit } from './api'

  let { root, revision, file, busy, open, inspect, choose, useCheckout }: {
    root: string; revision: number; file: Change; busy: Reason
    open: (root: string, oid?: string) => Promise<boolean>
    inspect: () => void
    choose: (action: ConflictFileAction) => Promise<boolean>
    useCheckout: (module: Submodule) => Promise<void>
  } = $props()

  let data = $state.raw<{ module: Submodule; commits: SubmoduleCommit[]; error?: string }>()
  let pending = $state(false)

  $effect(() => {
    const expected = root
    const path = file.path
    revision
    let active = true
    pending = true
    void family(expected).then(async result => {
      const module = result?.entries.find(module => module.owner === expected && module.path === path)
      if (!active || !module) return
      let commits: SubmoduleCommit[] = []
      let error: string | undefined
      if (module.head) {
        try { commits = await compareSubmodule(expected, path) }
        catch { error = '比較するコミットを子の History で確認してください' }
      }
      if (active) data = { module, commits, error }
    }).catch(() => { if (active) data = undefined }).finally(() => { if (active) pending = false })
    return () => { active = false }
  })
</script>

<section class="submodule-diff" aria-label="サブモジュールの参照" aria-busy={pending}>
  {#if data}
    {@const module = data.module}
    <div class="module-refs">
      {#if file.conflict}
        <div><span>現在側</span><code data-tooltip={module.currentSide ?? undefined}>{module.currentSide ? shortOid(module.currentSide) : file.conflictStages & 2 ? 'ファイル' : '削除'}</code></div>
        <div><span>取り込み側</span><code data-tooltip={module.incomingSide ?? undefined}>{module.incomingSide ? shortOid(module.incomingSide) : file.conflictStages & 4 ? 'ファイル' : '削除'}</code></div>
      {:else}
        {#if module.recorded}<div><span>親のコミット</span><code data-tooltip={module.recorded}>{shortOid(module.recorded)}</code></div>{/if}
        {#if module.indexed}<div><span>ステージ</span><code data-tooltip={module.indexed}>{shortOid(module.indexed)}</code></div>{/if}
      {/if}
      {#if module.head}<div><span>子の現在位置</span><code data-tooltip={module.head}>{shortOid(module.head)}</code></div>{/if}
    </div>
    <div class="button-row">
      {#if module.head}
        <button class="quiet" {...unavailable(busy)} onclick={() => open(module.root)}><Icon name="repository" size={14} />子を開く</button>
      {:else}
        <button class="quiet" {...unavailable(busy)} onclick={inspect}>取得状態を確認</button>
      {/if}
      {#if file.conflict}
        <button class="tone-conflict" {...unavailable(busy, pending && '取り込み側の状態を確認中です')} onclick={() => choose('accept_current')}>現在側を採用</button>
        <button class="tone-conflict" {...unavailable(busy, pending && '取り込み側の状態を確認中です')} onclick={() => choose('accept_incoming')}>取り込み側を採用</button>
        {#if module.head}<button class="tone-conflict" {...unavailable(busy, pending && '取り込み側の状態を確認中です')} onclick={() => useCheckout(module)}>子の現在位置を採用</button>{/if}
      {/if}
    </div>
    {#if data.commits.length}
      <ul aria-label="子のコミット変更">
        {#each data.commits as entry (entry.oid + entry.added)}
          <li><button class="quiet" {...unavailable(busy)} data-tooltip={entry.subject} onclick={() => open(module.root, entry.oid)}>
            <span class={entry.added ? 'tone-add' : 'tone-remove'} aria-label={entry.added ? '追加' : '除外'}>{entry.added ? '+' : '−'}</span>
            <code>{shortOid(entry.oid)}</code><span class="truncate">{entry.subject}</span>
          </button></li>
        {/each}
      </ul>
    {:else if data.error}<p>{data.error}</p>{/if}
  {:else if !pending}
    <button class="quiet" {...unavailable(busy)} onclick={inspect}>サブモジュールの状態を確認</button>
    {#if file.conflict}
      <button class="tone-conflict" {...unavailable(busy)} onclick={() => choose('accept_current')}>現在側を採用</button>
      <button class="tone-conflict" {...unavailable(busy)} onclick={() => choose('accept_incoming')}>取り込み側を採用</button>
    {/if}
  {/if}
</section>

<style>
  .submodule-diff { padding: 10px 13px; border-bottom: 1px solid var(--line); }
  .module-refs { display: flex; gap: 8px 16px; flex-wrap: wrap; margin-bottom: 8px; }
  .module-refs div { display: inline-flex; gap: 6px; align-items: baseline; }
  .module-refs span, p { color: var(--muted); }
  ul { margin: 6px 0 0; padding: 0; list-style: none; }
  li button { display: flex; width: 100%; gap: 8px; text-align: left; }
</style>
