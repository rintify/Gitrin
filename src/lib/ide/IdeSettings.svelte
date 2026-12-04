<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { basename } from '../api'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import { pickApplication, preferences, saveSettings } from './api'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'

  const applicationChoice = 'application'
  let editor = $state('')
  let application = $state('')
  let presets = $state.raw<{ value: string; label: string }[]>([])
  const options = $derived(application
    ? [...presets, { value: applicationChoice, label: basename(application).replace(/\.(app|exe)$/i, '') }]
    : presets)
  let error = $state('')
  let saving = $state(false)
  let choosing = $state(false)
  const busy = $derived(reasonOf(saving && reasons.saving, choosing && 'アプリを選択中です'))

  onMount(() => {
    void preferences().then(result => {
      if (result.editor && typeof result.editor === 'object') {
        application = result.editor.application
        editor = applicationChoice
      } else {
        editor = result.editor ?? ''
      }
      presets = [{ value: '', label: '自動' }, ...result.editors]
    }).catch(reason => { error = String(reason) })
  })

  async function chooseApplication() {
    if (busy) return
    choosing = true
    error = ''
    try {
      const picked = await pickApplication()
      if (picked) {
        application = picked
        editor = applicationChoice
      }
    } catch (reason) {
      error = String(reason)
    } finally {
      choosing = false
    }
  }

  async function close() {
    try { await getCurrentWindow().close() }
    catch (reason) { error = String(reason) }
  }

  async function save() {
    if (busy || !presets.length) return
    saving = true
    error = ''
    try {
      await saveSettings(editor === applicationChoice ? { application } : editor || null)
      await close()
    } catch (reason) {
      error = String(reason)
    } finally {
      saving = false
    }
  }
</script>

<svelte:window onkeydown={event => { if (event.key === 'Escape' && !event.isComposing && !busy) void close() }} />
<main aria-label="IDE 設定">
  <div class="settings-content">
    <div class="choice">
      <span>ファイルやワークツリーを開く IDE</span>
      {#if presets.length}
        <div class="choice-controls">
          <SelectMenu label="ファイルやワークツリーを開く IDE" bind:value={editor} {options} disabled={busy} />
          <button class="quiet choose" {...unavailable(busy)} onclick={chooseApplication}>アプリを選択…</button>
        </div>
        {#if editor === applicationChoice}
          <div class="application-path truncate" data-tooltip={application}>{application}</div>
        {/if}
      {/if}
    </div>
    {#if error}<p class="tone-remove" role="alert">{error}</p>{/if}
    <div class="dialog-buttons">
      <button class="quiet" {...unavailable(busy)} onclick={close}>キャンセル</button>
      <button class="primary" {...unavailable(!presets.length && 'IDE の候補を読み込み中です', busy)} onclick={save}>保存</button>
    </div>
  </div>
</main>

<style>
  main { height: 100%; overflow: auto; }
  .settings-content { display: flex; flex-direction: column; gap: 14px; min-height: 100%; padding: 22px; }
  .choice { display: grid; gap: 5px; }
  .choice-controls { display: flex; gap: 8px; align-items: center; }
  .choice-controls :global(.dropdown-trigger) { min-width: 0; }
  .choose { flex: none; }
  .application-path { color: var(--muted); font-size: .85em; }
  .dialog-buttons { margin-top: auto; padding-top: 8px; }
  p { margin: 0; white-space: pre-line; }
</style>
