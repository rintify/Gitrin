<script lang="ts">
  import { basename } from '../api'
  import Icon from '../ui/Icon.svelte'
  import { unavailable, type Reason } from '../ui/unavailable'

  let { paths, disabled, onopen }: {
    paths: string[]
    disabled: Reason
    onopen: (path: string) => void
  } = $props()
</script>

<ul class="recent-list">
  {#each paths as path (path)}
    <li>
      <button type="button" class="recent-worktree" data-tooltip={path} {...unavailable(disabled)} onclick={() => onopen(path)}>
        <Icon name="worktree" size={18} />
        <span class="recent-path"><strong class="truncate">{basename(path)}</strong><small class="truncate">{path}</small></span>
        <Icon name="right" size={14} />
      </button>
    </li>
  {/each}
</ul>

<style>
  .recent-list { list-style: none; overflow: auto; max-height: var(--recent-list-max-height, none); margin: 0; padding: 0; display: grid; gap: 4px; }
  .recent-worktree { width: 100%; min-height: 51px; background: var(--surface); padding: 8px 12px; text-align: left; gap: 11px; }
  .recent-worktree > :global(svg) { color: var(--accent); }
  .recent-path { flex: 1; min-width: 0; display: grid; gap: 3px; }
  .recent-path small { color: var(--muted); font: 11px var(--mono); }
</style>
