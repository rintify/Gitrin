<script lang="ts">
  import { fadeView, slideView } from '../ui/motion'
  import * as api from '../api'
  import type { CopyText } from '../clipboard'
  import CopyButton from '../ui/CopyButton.svelte'
  import { askText } from '../ui/dialog'
  import WorktreeForm from './WorktreeForm.svelte'
  import { worktreeRemovalState } from './removeWorktree'
  import type { Branch, RunAction, Snapshot } from '../api'
  let { snapshot, mode, run, busy, close, copyText, openWorktree, onRemoveWorktree, onDeleteBranch }: {
    snapshot: Snapshot; mode: 'trees' | 'branches'
    copyText: CopyText
    openWorktree?: (path: string, newWindow: boolean) => Promise<boolean>
    onRemoveWorktree: (path: string) => Promise<void>
    onDeleteBranch?: (branch: Branch) => void
    run: RunAction; busy: boolean; close: () => void
  } = $props()
  const locals = $derived(snapshot.branches.filter(branch => !branch.remote))
  const occupied = $derived(new Set(snapshot.worktrees.map(tree => tree.branch)))
</script>

<div class="manage">
  {#if mode === 'trees'}
    <div class="manage-list">
      {#each snapshot.worktrees as tree (tree.path)}
        {@const removalState = worktreeRemovalState(snapshot, tree)}
        <div class="manage-row" transition:slideView>
          <div class="grow"><strong>{api.shortRef(tree.branch) || 'detached HEAD'}</strong><small class="copyable">{tree.path}</small></div>
          <button disabled={busy || tree.path === snapshot.root || tree.bare || tree.prunable}
            onclick={async () => { if (await openWorktree?.(tree.path, false)) close() }}>
            {tree.path === snapshot.root ? '現在地' : '開く'}
          </button>
          {#if removalState !== 'hidden'}
            <button class="danger" transition:fadeView disabled={busy || removalState === 'disabled'}
              onclick={() => onRemoveWorktree(tree.path)}>ワークツリーを削除</button>
          {/if}
          <CopyButton value={tree.path} label="ワークツリーのパス" {copyText} />
        </div>
      {/each}
    </div>
    <div class="create-worktree"><WorktreeForm {snapshot} {busy} {run} /></div>
  {:else}
    <div class="manage-title">
      <button class="primary tone-add" disabled={busy || !snapshot.head} onclick={async () => {
        const name = await askText('新しいブランチ名')
        if (name) await run({ kind: 'create_branch', name, start: null })
      }}>ブランチを作成</button>
    </div>
    <div class="manage-list">
      {#each locals as item (item.reference)}
        <div class="manage-row" transition:slideView>
          <div class="grow"><strong>{item.name}</strong><small>{item.upstream ? api.shortRef(item.upstream) : api.shortOid(item.oid)}</small></div>
          <button disabled={busy || occupied.has(item.reference)} onclick={async () => {
            if (await run({ kind: 'move', selection: { kind: 'branch', reference: item.reference }, create_tracking: false })) close()
          }}>{snapshot.branch === item.reference ? '現在地' : '移動'}</button>
          <button disabled={busy} onclick={async () => {
            const name = await askText('ブランチの新しい名前', item.name)
            if (name && name !== item.name) await run({ kind: 'rename_branch', branch: item.reference, name })
          }}>改名</button>
          <button class="danger" disabled={busy || occupied.has(item.reference)} onclick={() => onDeleteBranch?.(item)}>削除</button>
          {#if !item.upstream}<CopyButton value={item.oid} label="コミットID" {copyText} />{/if}
        </div>
      {/each}
      {#if !locals.length}<p class="muted" transition:slideView>最初のコミットを作成するとブランチが表示されます</p>{/if}
    </div>
  {/if}
</div>

<style>
  .manage { padding: 19px 22px; min-width: 0; width: min(640px, 85vw); }
  .manage-title { display: flex; justify-content: flex-end; align-items: start; gap: 8px; }
  .manage-list { max-height: 44vh; overflow: auto; }
  .manage-row { display: flex; align-items: center; gap: 6px; border-bottom: 1px solid var(--line); padding: 10px 0; }
  .manage-row small { display: block; color: var(--muted); overflow-wrap: anywhere; margin-top: 3px; }
  .create-worktree { margin-top: 16px; }
</style>
