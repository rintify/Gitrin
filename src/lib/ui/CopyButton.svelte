<script lang="ts">
  import { copyTarget, type CopyText } from '../clipboard'
  import Icon from './Icon.svelte'
  import { copyCommand } from './shortcuts'

  let { value, label, copyText, showShortcut = false }: {
    value: string; label: string; copyText?: CopyText; showShortcut?: boolean
  } = $props()
  const action = $derived(label + 'をコピー')
  const target = $derived(copyTarget(value, label, copyText))
</script>

{#if value && copyText}
  <button type="button" class="copy-button quiet" data-tooltip={action + ' · ' + value}
    aria-label={action} aria-keyshortcuts={copyCommand.aria}
    data-copy-value={target['data-copy-value']} data-copy-label={target['data-copy-label']}
    onclick={() => copyText?.(value, label)}
    oncopy={target.oncopy} onkeydown={target.keydown}>
    {#if showShortcut}<kbd class="shortcut" aria-hidden="true">{copyCommand.label}</kbd>{/if}
    <Icon name="copy" size={13} />
  </button>
{/if}

<style>
  .copy-button { flex: none; justify-content: center; min-width: 24px; min-height: 24px; padding: 2px 4px; margin-inline-start: auto; color: var(--muted); }
  .copy-button:hover:not(:disabled), .copy-button:focus-visible { color: var(--text); }
</style>
