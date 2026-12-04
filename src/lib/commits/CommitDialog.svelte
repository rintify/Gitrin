<script lang="ts">
  import { untrack } from 'svelte'
  import { get } from 'svelte/store'
  import { clearRegeneration, messageRegenerations, regenerationKey, startRegeneration } from '../ai/messageRegeneration'
  import EnterShortcut from '../ui/EnterShortcut.svelte'
  import type { CommitDialogRequest } from '../ui/dialog'
  import { commitDialog } from '../ui/dialog'
  import { executeShortcut } from '../ui/shortcuts'
  import Modal from '../ui/Modal.svelte'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'

  let { request: dialogRequest, communication }: { request: CommitDialogRequest; communication: boolean } = $props()
  const request = untrack(() => dialogRequest)
  let branchName = $state('')
  const missingBranch = $derived(request.newBranch && !branchName.trim())
  let title = $state('')
  let body = $state('')
  let submitting = $state(false)
  const target = request.regenerationTarget
  const generation = $derived(target && $messageRegenerations.get(regenerationKey(target)))
  const generatedDraft = $derived(generation?.draft)
  const generating = $derived(generation?.pending ?? false)
  const locked = $derived(reasonOf(submitting && 'コミット中です', generating && 'AI がメッセージを生成中です'))
  const missingTitle = $derived(!request.allowEmptyTitle && !title.trim())

  $effect(() => {
    if ($commitDialog !== request) return
    const draft = generatedDraft ?? request.initial
    title = draft.title
    body = draft.body
  })

  function close() {
    if (get(commitDialog) === request) commitDialog.set(null)
  }

  function cancel() {
    if (submitting) return
    request.cancel?.({ title, body })
    close()
  }

  async function submit() {
    if (missingTitle || missingBranch || locked) return
    submitting = true
    try {
      if (await request.submit({ title, body }, branchName.trim())) {
        close()
        if (target) clearRegeneration(target)
      }
    } finally {
      submitting = false
    }
  }

  function regenerate() {
    if (target && communication && !locked) void startRegeneration(target, close)
  }
</script>

<Modal title={request.title} subtitle={request.subtitle} icon="commit" onclose={cancel} onexecute={request.executeWithShortcut ? submit : undefined}>
  <form class="dialog-content" onsubmit={event => { event.preventDefault(); void submit() }}>
    {#if request.newBranch}
      <label for="commit-branch">新しいブランチ名</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input {...textInputAttributes} id="commit-branch" autofocus required {...unavailable(submitting && 'コミット中です')} bind:value={branchName} />
    {/if}
    <label for="commit-dialog-title">コミットのタイトル</label>
    <!-- svelte-ignore a11y_autofocus -->
    <input {...textInputAttributes} id="commit-dialog-title" autofocus={!request.newBranch} required={!request.allowEmptyTitle} {...unavailable(locked)} bind:value={title} />
    <label for="commit-dialog-body">Description（任意）</label>
    <textarea {...textInputAttributes} id="commit-dialog-body" rows="5" {...unavailable(locked)} bind:value={body}></textarea>
    {#if generation?.error}<p class="tone-remove generation-error" role="alert">{generation.error}</p>{/if}
    <div class="dialog-buttons">
      {#if target}
        <button type="button" class="quiet regenerate" {...unavailable(locked, !communication && reasons.offline)}
          aria-busy={generating} onclick={regenerate}>{generating ? '生成中…' : 'AI再生成'}</button>
      {/if}
      <button type="button" class="quiet" {...unavailable(submitting && 'コミット中です')} onclick={cancel}>{generating ? '閉じる' : 'キャンセル'}</button>
      <button type="submit" class={request.label === 'Commit' ? 'commit-action' : 'primary tone-' + request.tone}
        class:shortcut-button={request.executeWithShortcut} aria-keyshortcuts={request.executeWithShortcut ? executeShortcut.aria : undefined} {...unavailable(locked, missingBranch && reasons.required('ブランチ名'), missingTitle && reasons.required('タイトル'))}>
        <span class="shortcut-button-label">{request.label}</span>
        {#if request.executeWithShortcut}<EnterShortcut />{/if}
      </button>
    </div>
  </form>
</Modal>

<style>
  .regenerate { margin-inline-end: auto; }
  .generation-error { margin: 0; white-space: pre-wrap; }
</style>
