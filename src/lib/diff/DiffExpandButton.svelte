<script lang="ts">
  import { fadeView } from '../ui/motion'
  import type DiffView from './DiffView.svelte'
  import Icon from '../ui/Icon.svelte'

  let { view }: { view?: ReturnType<typeof DiffView> } = $props()
  const expansion = $derived(view?.expansion())
</script>

{#if expansion}
  {@const label = expansion.expanded ? '差分だけを表示' : '全行を表示'}
  <button class="icon quiet expand" transition:fadeView type="button" aria-label={label} title={label} aria-pressed={expansion.expanded}
    aria-disabled={expansion.rendering || undefined} onclick={expansion.toggle}>
    <Icon name={expansion.expanded ? 'collapse' : 'expand'} size={16} />
  </button>
{/if}

<style>
  .expand { margin-left: auto; width: 26px; height: 26px; min-height: 26px; }
  .expand[aria-pressed="true"] { color: var(--accent-hover); }
</style>
