<script lang="ts">
  import EnterShortcut from '../ui/EnterShortcut.svelte'
  import type { CommitDialogRequest } from '../ui/dialog'
  import { commitDialog } from '../ui/dialog'
  import { executeShortcut } from '../ui/shortcuts'
  import Modal from '../ui/Modal.svelte'

  let { request }: { request: CommitDialogRequest } = $props()
  let title = $state('')
  let body = $state('')
  let submitting = $state(false)

  $effect(() => {
    title = request.initial.title
    body = request.initial.body
  })

  function cancel() {
    if (submitting) return
    request.cancel?.({ title, body })
    commitDialog.set(null)
  }

  async function submit() {
    if (!title.trim() || submitting) return
    submitting = true
    try {
      if (await request.submit({ title, body })) commitDialog.set(null)
    } finally {
      submitting = false
    }
  }
</script>

<Modal title={request.title} subtitle={request.subtitle} icon="commit" onclose={cancel} onexecute={request.executeWithShortcut ? submit : undefined}>
  <form class="dialog-content" onsubmit={event => { event.preventDefault(); void submit() }}>
    <label for="commit-dialog-title">コミットのタイトル</label>
    <!-- svelte-ignore a11y_autofocus -->
    <input id="commit-dialog-title" autofocus required disabled={submitting} bind:value={title} />
    <label for="commit-dialog-body">Description（任意）</label>
    <textarea id="commit-dialog-body" rows="5" disabled={submitting} bind:value={body}></textarea>
    <div class="dialog-buttons">
      <button type="button" class="quiet" disabled={submitting} onclick={cancel}>キャンセル</button>
      <button type="submit" class={request.label === 'Commit' ? 'commit-action' : 'primary tone-' + request.tone}
        class:shortcut-button={request.executeWithShortcut} aria-keyshortcuts={request.executeWithShortcut ? executeShortcut.aria : undefined} disabled={submitting || !title.trim()}>
        <span class="shortcut-button-label">{request.label}</span>
        {#if request.executeWithShortcut}<EnterShortcut />{/if}
      </button>
    </div>
  </form>
</Modal>
