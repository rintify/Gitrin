<script lang="ts">
  import EnterShortcut from './EnterShortcut.svelte'
  import { dialog } from './dialog'
  import Modal from './Modal.svelte'
  import { executeShortcut } from './shortcuts'
  let value = $state('')
  $effect(() => { value = $dialog?.initial ?? '' })
  function finish(result: string | null) {
    const request = $dialog
    dialog.set(null)
    request?.resolve(result)
  }
</script>

{#if $dialog}
  {#key $dialog}
    <Modal title={$dialog.initial === undefined ? '操作を確認' : $dialog.title} icon={$dialog.initial === undefined ? 'alert' : 'commit'} onclose={() => finish(null)}
      onexecute={$dialog.executeWithShortcut ? () => finish(value) : undefined}>
      <form class="dialog-content" onsubmit={event => { event.preventDefault(); finish(value) }}>
        {#if $dialog.initial !== undefined}
          <textarea aria-label={$dialog.title} rows="3" bind:value></textarea>
        {:else}<p class="dialog-message">{$dialog.title}</p>{/if}
        <div class="dialog-buttons">
          <button type="button" class="quiet" onclick={() => finish(null)}>キャンセル</button>
          <button class="primary" class:shortcut-button={$dialog.executeWithShortcut}
            aria-keyshortcuts={$dialog.executeWithShortcut ? executeShortcut.aria : undefined}>
            <span class="shortcut-button-label">{$dialog.initial === undefined ? '実行' : '確定'}</span>
            {#if $dialog.executeWithShortcut}<EnterShortcut />{/if}
          </button>
        </div>
      </form>
    </Modal>
  {/key}
{/if}
