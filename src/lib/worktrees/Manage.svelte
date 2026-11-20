<script lang="ts">
  import { fadeView, slideView } from '../ui/motion'
  import * as api from '../api'
  import { askConfirm, askText } from '../ui/dialog'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import type { Action, Branch, Snapshot, Stash } from '../api'
  let { snapshot, mode, run, report, busy, close, openWorktree, onDeleteBranch }: {
    snapshot: Snapshot; mode: 'trees' | 'branches' | 'stash'
    openWorktree?: (path: string, newWindow: boolean) => Promise<boolean>
    onDeleteBranch?: (branch: Branch) => void
    run: (action: Action) => Promise<boolean>; report: (error: unknown) => void; busy: boolean; close: () => void
  } = $props()
  let stash = $state.raw<Stash[] | null>(null)
  let stashLoading = $state(false)
  let stashRequest = 0
  let branch = $state('')
  let path = $state('')
  let create = $state(false)
  let picking = $state(false)
  const locals = $derived(snapshot.branches.filter(branch => !branch.remote))
  const occupied = $derived(new Set(snapshot.worktrees.map(tree => tree.branch)))
  async function refreshStash() {
    const token = ++stashRequest
    stashLoading = true
    try {
      const items = await api.stashList()
      if (token === stashRequest) stash = items
    } catch (error) {
      if (token === stashRequest) report(error)
    } finally {
      if (token === stashRequest) stashLoading = false
    }
  }
  $effect(() => {
    if (mode !== 'stash') return
    void refreshStash()
    return () => { stashRequest++ }
  })
  async function browseWorktree() {
    if (picking) return
    picking = true
    try {
      const picked = await api.pickFolder(snapshot.root)
      if (picked) path = picked
    } catch (error) { report(error) }
    finally { picking = false }
  }
  async function add() {
    if (!branch || !path) return
    if (await run({ kind: 'add_worktree', path, branch, create })) { path = ''; branch = '' }
  }
</script>

<div class="manage">
  {#if mode === 'trees'}
    <div class="manage-list">
      {#each snapshot.worktrees as tree, index (tree.path)}
        <div class="manage-row" transition:slideView>
          <div class="grow"><strong>{api.shortRef(tree.branch) || 'detached HEAD'}</strong><small>{tree.path}</small></div>
          <button disabled={busy || tree.path === snapshot.root || tree.bare || tree.prunable}
            onclick={async () => { if (await openWorktree?.(tree.path, false)) close() }}>
            {tree.path === snapshot.root ? '現在地' : '開く'}
          </button>
          {#if index && tree.path !== snapshot.root}
            <button class="danger" transition:fadeView disabled={busy || tree.locked || tree.prunable} onclick={async () => {
              if (await askConfirm(tree.path + ' を削除しますか？')) await run({ kind: 'remove_worktree', path: tree.path })
            }}>削除</button>
          {/if}
        </div>
      {/each}
    </div>
    <form class="stack" onsubmit={event => { event.preventDefault(); void add() }}>
      <h3>ワークツリーを追加</h3>
      <label><input type="checkbox" bind:checked={create} onchange={() => branch = ''} /> 新しいブランチを作成</label>
      <div class="branch-fields">
      {#if create}<div class="branch-field" transition:fadeView><input placeholder="新しいブランチ名" aria-label="新しいブランチ名" bind:value={branch} /></div>
      {:else}<div class="branch-field" transition:fadeView><SelectMenu label="ブランチ" bind:value={branch} options={[
        { value: '', label: 'ブランチを選択' },
        ...locals.map(item => ({ value: item.name, label: item.name, disabled: occupied.has(item.reference) })),
      ]} /></div>{/if}
      </div>
      <div class="button-row">
        <input class="grow" aria-label="追加先の絶対パス" placeholder="追加先の絶対パス" bind:value={path} />
        <button type="button" disabled={busy || picking} onclick={browseWorktree}>参照</button>
        <button class="primary tone-add" disabled={busy || !path || !branch}>追加</button>
      </div>
    </form>
  {:else if mode === 'branches'}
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
        </div>
      {/each}
      {#if !locals.length}<p class="muted" transition:slideView>最初のコミットを作成するとブランチが表示されます</p>{/if}
    </div>
  {:else}
    <div class="manage-title">
      <button class="primary tone-add" disabled={busy || !snapshot.changes.length || !!snapshot.operation} onclick={async () => {
        const name = await askText('退避名\n未追跡ファイルも退避します')
        if (name && await run({ kind: 'stash_save', name })) await refreshStash()
      }}>現在の変更を退避</button>
    </div>
    <div class="manage-list loading-region" aria-busy={stashLoading}>
      <LoadingSpinner pending={stashLoading} label="退避した変更を読み込み中" />
      {#each stash ?? [] as item (item.selector + item.oid)}
        <div class="manage-row" transition:slideView>
          <div class="grow"><strong>{item.title}</strong><small>{item.worktree ?? item.selector}</small></div>
          <button disabled={busy} onclick={async () => {
            if (await askConfirm(api.shortRef(snapshot.branch) + ' · ' + snapshot.root + ' に適用しますか？')) {
              await run({ kind: 'stash_apply', oid: item.oid })
              close()
            }
          }}>適用</button>
          <button class="danger" disabled={busy} onclick={async () => {
            if (await askConfirm(item.title + ' を削除しますか？') && await run({ kind: 'stash_drop', oid: item.oid })) await refreshStash()
          }}>削除</button>
        </div>
      {/each}
      {#if stash && !stash.length}<p class="muted" transition:slideView>退避した変更はありません</p>{/if}
    </div>
  {/if}
</div>

<style>
  .manage { padding: 19px 22px; min-width: 0; width: min(640px, 85vw); }
  h3 { font-size: 13px; margin: 0; }
  .manage-title { display: flex; justify-content: flex-end; align-items: start; gap: 8px; }
  .manage-list { max-height: 44vh; overflow: auto; }
  .manage-row { display: flex; align-items: center; gap: 6px; border-bottom: 1px solid var(--line); padding: 10px 0; }
  .manage-row small { display: block; color: var(--muted); overflow-wrap: anywhere; margin-top: 3px; }
  .branch-fields { display: grid; }
  .branch-field { grid-area: 1 / 1; display: grid; }
  .manage-list[aria-busy="true"] { min-height: 42px; }
  .stack { display: grid; gap: 7px; margin-top: 16px; }
</style>
