<script lang="ts">
  import { onDestroy } from 'svelte'
  import EnterShortcut from '../ui/EnterShortcut.svelte'
  import type { CommitDialogRequest } from '../ui/dialog'
  import { commitDialog } from '../ui/dialog'
  import { executeShortcut } from '../ui/shortcuts'
  import Modal from '../ui/Modal.svelte'

  let { request, communication }: { request: CommitDialogRequest; communication: boolean } = $props()
  let branchName = $state('')
  const missingBranch = $derived(request.newBranch && !branchName.trim())
  let title = $state('')
  let body = $state('')
  let submitting = $state(false)
  let generation = $state.raw<AbortController | null>(null)
  let generationError = $state('')
  const locked = $derived(submitting || generation !== null)
  const missingTitle = $derived(!request.allowEmptyTitle && !title.trim())

  $effect(() => {
    title = request.initial.title
    body = request.initial.body
  })

  function cancel() {
    if (submitting) return
    generation?.abort()
    request.cancel?.({ title, body })
    commitDialog.set(null)
  }

  async function submit() {
    if (missingTitle || missingBranch || locked) return
    submitting = true
    try {
      if (await request.submit({ title, body }, branchName.trim()) && $commitDialog === request) commitDialog.set(null)
    } finally {
      submitting = false
    }
  }

  onDestroy(() => generation?.abort())

  async function regenerate() {
    if (!request.regenerate || !communication || locked) return
    const controller = new AbortController()
    generation = controller
    generationError = ''
    try {
      const draft = await request.regenerate(controller.signal)
      if (draft && !controller.signal.aborted && $commitDialog === request) {
        title = draft.title
        body = draft.body
      }
    } catch (reason) {
      if (!controller.signal.aborted) generationError = String(reason)
    } finally {
      generation = null
    }
  }
</script>

<Modal title={request.title} subtitle={request.subtitle} icon="commit" onclose={cancel} onexecute={request.executeWithShortcut ? submit : undefined}>
  <form class="dialog-content" onsubmit={event => { event.preventDefault(); void submit() }}>
    {#if request.newBranch}
      <label for="commit-branch">新しいブランチ名</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="commit-branch" autofocus required disabled={submitting} bind:value={branchName} />
    {/if}
    <label for="commit-dialog-title">コミットのタイトル</label>
    <!-- svelte-ignore a11y_autofocus -->
    <input id="commit-dialog-title" autofocus={!request.newBranch} required={!request.allowEmptyTitle} disabled={locked} bind:value={title} />
    <label for="commit-dialog-body">Description（任意）</label>
    <textarea id="commit-dialog-body" rows="5" disabled={locked} bind:value={body}></textarea>
    {#if generationError}<p class="tone-remove generation-error" role="alert">{generationError}</p>{/if}
    <div class="dialog-buttons">
      {#if request.regenerate}
        <button type="button" class="quiet regenerate" disabled={locked || !communication}
          title={communication ? undefined : 'メニューバーの通信設定から通信をオンにしてください'}
          aria-busy={generation !== null} onclick={regenerate}>{generation ? '生成中…' : 'AI再生成'}</button>
      {/if}
      <button type="button" class="quiet" disabled={submitting} onclick={cancel}>キャンセル</button>
      <button type="submit" class={request.label === 'Commit' ? 'commit-action' : 'primary tone-' + request.tone}
        class:shortcut-button={request.executeWithShortcut} aria-keyshortcuts={request.executeWithShortcut ? executeShortcut.aria : undefined} disabled={locked || missingBranch || missingTitle}>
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
