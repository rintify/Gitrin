<script lang="ts">
  import Icon from '../ui/Icon.svelte'

  let { kind }: { kind: string } = $props()
  const statuses: Record<string, { icon: string; tone: string; label: string }> = {
    '?': { icon: 'plus', tone: 'tone-add', label: '未追跡' },
    A: { icon: 'plus', tone: 'tone-add', label: '追加' },
    D: { icon: 'minus', tone: 'tone-remove', label: '削除' },
    M: { icon: 'dot', tone: 'tone-change', label: '変更' },
    R: { icon: 'move', tone: 'move', label: '移動・名前変更' },
    C: { icon: 'copy', tone: 'tone-add', label: 'コピー' },
    T: { icon: 'settings', tone: 'tone-change', label: 'ファイル種別の変更' },
    '!': { icon: 'merge', tone: 'conflicted', label: '競合' },
    resolved: { icon: 'check', tone: 'resolved', label: '競合を解決済み' },
  }
  const status = $derived(Object.hasOwn(statuses, kind) ? statuses[kind] : { icon: 'file', tone: 'tone-change', label: kind })
</script>

<span class="file-status {status.tone}" role="img" aria-label={status.label} data-tooltip={status.label}>
  {#if status.icon === 'dot'}
    <span class="dot"></span>
  {:else}
    <Icon name={status.icon} size={13} />
  {/if}
</span>

<style>
  .file-status {
    display: grid; place-items: center; flex: none; width: 16px; height: 16px;
    border: 1px solid currentColor; border-radius: 3px;
    transition: color var(--view-duration), border-color var(--view-duration);
  }
  .file-status.conflicted { border-color: transparent; color: var(--color-conflict); }
  .file-status.resolved { color: var(--accent); }
  .file-status :global(svg) { stroke-width: 2.6; }
  .dot { width: 5px; height: 5px; border-radius: 50%; background: currentColor; }
  .move { color: var(--accent); }
</style>
