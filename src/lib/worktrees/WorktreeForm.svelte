<script lang="ts">
  import * as api from '../api'
  import type { Branch, RunAction, Snapshot } from '../api'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import { fadeView } from '../ui/motion'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'

  let { snapshot, source, busy, run, oncreated }: {
    snapshot: Snapshot; source?: Branch; busy: boolean; run: RunAction; oncreated?: (reference: string) => void
  } = $props()

  let existing = $state('')
  let name = $state('')
  let parentFolder = $state('')
  let folderName = $state<string>()
  let newBranch = $state(false)
  let picking = $state(false)
  let submitting = $state(false)
  let error = $state('')
  const occupied = $derived(new Set(snapshot.worktrees.map(tree => tree.branch)))
  const sourceExists = $derived(!source || snapshot.branches.some(branch => branch.reference === source?.reference))
  const create = $derived(source ? source.remote || occupied.has(source.reference) : newBranch)
  const branch = $derived(create ? name.trim() : source?.name ?? existing)
  const worktreeName = $derived(folderName ?? (api.basename(branch || source?.name || '') || 'worktree'))
  const validName = $derived(!!worktreeName.trim() && worktreeName !== '.' && worktreeName !== '..' && !/[\\/]/.test(worktreeName))
  const separator = $derived(parentFolder.startsWith('/') ? '/' : '\\')
  const path = $derived(parentFolder && validName
    ? parentFolder + ((separator === '/' ? /\/$/ : /[\\/]$/).test(parentFolder) ? '' : separator) + worktreeName
    : '')
  const working = $derived(reasonOf(submitting && reasons.working, busy && reasons.busy))
  const submitBlocked = $derived(reasonOf(working, picking && reasons.picking, !sourceExists && '起点のブランチが見つかりません',
    !branch && (create ? reasons.required('新しいブランチ名') : 'ブランチを選んでください'),
    !validName && 'ワークツリー名にはフォルダ名を1つ入力してください', !parentFolder && reasons.required('親フォルダ')))
  const canSubmit = $derived(!submitBlocked)

  async function browse() {
    if (picking || working) return
    picking = true
    try {
      const picked = await api.pickFolder(snapshot.root)
      if (picked) { parentFolder = picked; error = '' }
    } catch (failure) { error = String(failure) }
    finally { picking = false }
  }

  async function submit() {
    if (!canSubmit) return
    const reference = `refs/heads/${branch}`
    submitting = true
    error = ''
    try {
      const added = await run({ kind: 'add_worktree', path, branch, create,
        source: create ? source?.reference : undefined, open_in_new_window: source ? false : undefined,
      }, message => error = message)
      if (added) {
        parentFolder = ''; folderName = undefined; name = ''; existing = ''
        oncreated?.(reference)
      } else if (!error) error = 'ワークツリーを作成できませんでした'
    } finally { submitting = false }
  }
</script>

<form class="stack" onsubmit={event => { event.preventDefault(); void submit() }}>
  {#if source}
    <div class="source"><strong>{source.name}</strong>
      {#if source.remote}<small>このリモートブランチを追跡するローカルブランチを作成</small>
      {:else if create}<small>使用中のブランチから新しいブランチを作成</small>{/if}
    </div>
  {:else}
    <h3>ワークツリーを作成</h3>
    <label><input type="checkbox" bind:checked={newBranch} {...unavailable(working)} /> 新しいブランチを作成</label>
  {/if}
  <div class="branch-fields">
    {#if create}
      <div class="branch-field" transition:fadeView><input {...textInputAttributes} placeholder="新しいブランチ名" aria-label="新しいブランチ名" bind:value={name} {...unavailable(working)} /></div>
    {:else if !source}
      <div class="branch-field" transition:fadeView><SelectMenu label="ブランチ" bind:value={existing} disabled={working} search="ブランチを検索" options={[
        { value: '', label: 'ブランチを選択' },
        ...snapshot.branches.filter(item => !item.remote).map(item => ({ value: item.name, label: item.name, disabled: occupied.has(item.reference) && 'ほかのワークツリーでチェックアウト中です' })),
      ]} /></div>
    {/if}
  </div>
  <label class="field">ワークツリー名
    <input {...textInputAttributes} value={worktreeName} oninput={event => folderName = event.currentTarget.value} {...unavailable(working)}
      aria-invalid={!validName} aria-describedby={!validName ? 'worktree-name-error' : undefined} />
  </label>
  {#if !validName}<small id="worktree-name-error" class="muted">フォルダ名を1つ入力してください</small>{/if}
  <label class="field">親フォルダ
    <input {...textInputAttributes} placeholder="親フォルダの絶対パス" bind:value={parentFolder} {...unavailable(working)} />
  </label>
  <div class="button-row">
    <button type="button" {...unavailable(working, picking && reasons.picking)} onclick={browse}>親フォルダを選択</button>
    <button class="primary tone-add" {...unavailable(submitBlocked)}>作成</button>
  </div>
  {#if !sourceExists || error}
    <p role="alert" class="error" transition:fadeView>{sourceExists ? error : '起点のブランチが見つかりません'}</p>
  {/if}
</form>

<style>
  .stack { display: grid; gap: 7px; }
  .field { display: grid; gap: 4px; }
  .branch-fields { display: grid; }
  .branch-fields:empty { display: none; }
  .branch-field { grid-area: 1 / 1; display: grid; }
  .source { display: grid; gap: 3px; margin-bottom: 4px; overflow-wrap: anywhere; }
  .source small { color: var(--muted); }
  h3 { font-size: 13px; margin: 0; }
  .error { color: var(--danger, #ff8d93); margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
