<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import * as ai from './api'
  import type { Harness, Model, Settings } from './api'
  import { reasons, unavailable } from '../ui/unavailable'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import VirtualList from '../ui/VirtualList.svelte'
  import { filterByText } from '../ui/textFilter'

  const harnessOptions = Object.entries(ai.harnessNames).map(([id, label]) => ({ value: id as Harness, label }))
  let settings = $state<Settings>()
  let models = $state.raw<Model[]>([])
  let selectable = $derived(models.filter(model => model.harness === settings?.harness))
  let efforts = $derived(selectable.find(model => model.id === settings?.model)?.efforts ?? [])
  let error = $state('')
  let lastError = $state<string | null>(null)
  let repositories = $state.raw<[string, boolean][]>([])
  let repositoryQuery = $state('')
  const shownRepositories = $derived(filterByText(repositories, repositoryQuery, ([path]) => path))
  let permissionList = $state<ReturnType<typeof VirtualList<[string, boolean]>>>()
  let saving = $state(false)

  async function close() {
    try { await getCurrentWindow().close() }
    catch (reason) { error = String(reason) }
  }

  onMount(() => {
    void ai.preferences().then(result => {
      models = result.models
      settings = result.settings
      lastError = result.last_error
      repositories = Object.entries(result.repositories)
    }).catch(reason => { error = String(reason) })
  })

  function selectModel(harness: Harness, id?: string) {
    if (!settings) return
    const model = models.find(model => model.harness === harness && (!id || model.id === id))
    if (!model) return
    settings = {
      ...settings, harness, model: model.id,
      effort: model.efforts.includes(settings.effort) ? settings.effort : model.efforts[0],
    }
  }

  async function forget(path: string) {
    if (saving) return
    saving = true
    error = ''
    try {
      await ai.forgetRepository(path)
      repositories = repositories.filter(([repository]) => repository !== path)
    } catch (reason) {
      error = String(reason)
    } finally {
      saving = false
    }
  }

  async function save() {
    if (!settings || saving) return
    saving = true
    error = ''
    try {
      await ai.saveSettings($state.snapshot(settings))
      await close()
    } catch (reason) {
      error = String(reason)
    } finally {
      saving = false
    }
  }
</script>

<svelte:window onkeydown={event => { if (event.key === 'Escape' && !event.isComposing && !saving) void close() }} />
<main aria-label="AI 設定">
  <div class="settings-content">
    {#if settings}
      <label class="toggle"><input type="checkbox" bind:checked={settings.enabled} {...unavailable(saving && reasons.saving)} />空欄コミットのメッセージを自動生成</label>
      <p class="hint">許可したリポジトリの差分、ファイル名、直近のコミットメッセージを送信します</p>
      <div class="choices">
        <div>生成用ハーネス
          <SelectMenu label="生成用ハーネス" bind:value={() => settings!.harness, value => selectModel(value)}
            options={harnessOptions} disabled={saving && reasons.saving} />
        </div>
        <div>モデル
          <SelectMenu label="モデル" bind:value={() => settings!.model, value => selectModel(settings!.harness, value)}
            options={selectable.map(model => ({ value: model.id, label: model.label }))} disabled={saving && reasons.saving} />
        </div>
        <div>エフォート
          <SelectMenu label="エフォート" bind:value={settings.effort}
            options={efforts.map(value => ({ value, label: value }))} disabled={saving && reasons.saving} />
        </div>
      </div>
      <div class="worktree-harness">ワークツリー起動用ハーネス
        <SelectMenu label="ワークツリー起動用ハーネス" bind:value={settings.worktree_harness}
          options={harnessOptions} disabled={saving && reasons.saving} />
      </div>
    {/if}
    {#if repositories.length}
      <section class="permissions" aria-label="送信の許可">
        <!-- Keep the field while it filters, even after removals bring the count down -->
        {#if repositories.length > 6 || repositoryQuery}
          <input {...textInputAttributes} type="search" bind:value={() => repositoryQuery, value => { repositoryQuery = value; permissionList?.scrollToTop() }}
            placeholder="リポジトリを検索" aria-label="リポジトリを検索" />
        {/if}
        <VirtualList bind:this={permissionList} class="permission-list" items={shownRepositories} rowHeight={32} key={([path]) => path} row={permission} />
        {#if !shownRepositories.length}<p class="hint" role="status">該当するリポジトリがありません</p>{/if}
      </section>
    {/if}
    {#if lastError}<p class="hint diagnostic">直近のエラー<br />{lastError}</p>{/if}
    {#if error}<p class="tone-remove diagnostic" role="alert">{error}</p>{/if}
    <div class="dialog-buttons">
      <button class="quiet" {...unavailable(saving && reasons.saving)} onclick={close}>キャンセル</button>
      <button class="primary" {...unavailable(!settings && '設定を読み込み中です', saving && reasons.saving)} onclick={save}>保存</button>
    </div>
  </div>
</main>

{#snippet permission([path, allowed]: [string, boolean])}
  <div class="permission">
    <span class="truncate" data-tooltip={path}>{path.replace(/[\\/]\.git$/, '')}</span>
    <small>{allowed ? '許可' : '拒否'}</small>
    <button class="quiet" {...unavailable(saving && reasons.saving)} onclick={() => forget(path)} data-tooltip="次回の生成時に確認する">解除</button>
  </div>
{/snippet}

<style>
  main { height: 100%; overflow: auto; }
  .settings-content { display: flex; flex-direction: column; gap: 14px; min-height: 100%; padding: 22px; }
  .dialog-buttons { margin-top: auto; padding-top: 8px; }
  .toggle { display: flex; align-items: center; gap: 8px; }
  .hint { margin: 0; font-size: .85em; color: var(--muted); }
  .permissions { display: grid; gap: 6px; }
  .permissions :global(.permission-list) { max-height: min(40vh, 320px); overflow: auto; overscroll-behavior: contain; }
  .permission { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 8px; align-items: center; height: 32px; }
  .permission small { color: var(--muted); }
  .choices { display: flex; flex-wrap: wrap; gap: 10px; }
  .choices > div, .worktree-harness { min-width: 0; display: grid; gap: 5px; }
  .choices > div { flex: 1; }
  .worktree-harness { align-self: start; }
  .diagnostic { white-space: pre-line; }
</style>
