<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { CopyText } from '../clipboard'
  import { selectionLabel, type Selection } from '../api'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'

  let { kind, source, target, commitTitle, picker, swap, emptyLabel, copyText }: {
    kind: 'compare' | 'merge'; source: Selection; target?: Selection | null
    copyText?: CopyText
    commitTitle?: (oid: string) => string | undefined; picker?: Snippet; swap?: () => void; emptyLabel?: string
  } = $props()
  const merging = $derived(kind === 'merge')
</script>

<div class="revision-pair" class:merging>
  {@render endpoint(source, merging ? '取り込み元' : '変更前')}
  {#if swap}
    <button class="direction quiet" data-tooltip="比較方向を反転" aria-label="比較方向を反転" onclick={swap}><Icon name="compare" size={16} /></button>
  {:else}
    <span class="direction"><Icon name="move" size={17} /></span>
  {/if}
  {@render endpoint(target, merging ? '取り込み先' : '変更後', true)}
</div>

{#snippet endpoint(selection: Selection | null | undefined, role: string, destination = false)}
  {@const value = selection ? selectionLabel(selection) : ''}
  {@const subject = selection?.kind === 'commit' ? commitTitle?.(selection.oid) : undefined}
  <div class="endpoint" class:pending={!selection} class:selectable={destination && !!picker}>
    <span class="role">{role}{#if subject}<code>{value}</code>{/if}</span>
    {#if destination && picker}
      {@render picker()}
    {:else}
    <span class="value" data-tooltip={selection?.kind === 'commit' ? [subject, selection.oid].filter(Boolean).join(' · ') : value}>
      <Icon name={selection?.kind ?? (merging ? 'branch' : 'target')} size={14} />
      <strong class="truncate">{subject || value || emptyLabel || 'グラフで選択'}</strong>
      {#if selection?.kind === 'commit'}<CopyButton value={selection.oid} label="コミットID" {copyText} />{/if}
    </span>
    {/if}
  </div>
{/snippet}

<style>
  .revision-pair { display: grid; grid-template-columns: minmax(0,1fr) auto minmax(0,1fr); align-items: center; min-width: 0; gap: 6px; }
  .endpoint { position: relative; min-width: 0; padding: 6px 10px; background: #1b1c1e; border: 1px solid #36383b; border-radius: 6px; }
  .pending { border-style: dashed; background: transparent; }
  .selectable:hover { background: #262625; border-color: var(--color-change); }
  .role { display: block; color: #aaa; font-size: 10px; line-height: 15px; }
  .role code { margin-left: 6px; color: var(--dim); font-size: 10px; }
  .value { display: flex; align-items: center; gap: 6px; min-height: 24px; }
  .value :global(svg) { flex: none; color: #aaa; }
  .value strong { flex: 1; font: 550 12px/18px var(--mono); }
  .pending strong { color: #b8b8b8; font: 12px var(--sans); }
  .direction { display: grid; place-items: center; color: #aaa; }
  .merging .direction { color: var(--color-change); }
  button.direction { width: 28px; min-height: 28px; border-radius: 5px; padding: 0; }
</style>
