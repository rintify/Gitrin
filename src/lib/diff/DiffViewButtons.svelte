<script lang="ts">
  import { fadeView } from '../ui/motion'
  import type DiffView from './DiffView.svelte'
  import Icon from '../ui/Icon.svelte'
  import { pendingUnavailable } from '../ui/unavailable'

  let { view }: { view?: ReturnType<typeof DiffView> } = $props()
  const expansion = $derived(view?.expansion())
  const wrapping = $derived(view?.wrapping())
</script>

{#if wrapping || expansion}
  <div class="diff-view-buttons" transition:fadeView>
    {#if wrapping}
      <button class="icon quiet" type="button" aria-label="行の折り返し" aria-pressed={wrapping.wrapped}
        data-tooltip={wrapping.wrapped ? '折り返しを解除' : '行を折り返す'} onclick={wrapping.toggle}>
        <Icon name="wrapText" size={16} />
      </button>
    {/if}
    {#if expansion}
      {@const label = expansion.expanded ? '差分だけを表示' : '全行を表示'}
      <button class="icon quiet" type="button" aria-label={label} data-tooltip={label} aria-pressed={expansion.expanded}
        {...pendingUnavailable(expansion.rendering && '差分を表示中です')} onclick={expansion.toggle}>
        <Icon name={expansion.expanded ? 'collapse' : 'expand'} size={16} />
      </button>
    {/if}
  </div>
{/if}

<style>
  .diff-view-buttons { display: flex; flex: none; gap: 2px; margin-left: auto; }
  .diff-view-buttons button { width: 26px; height: 26px; min-height: 26px; }
  .diff-view-buttons button[aria-pressed="true"] { color: var(--accent-hover); }
</style>
