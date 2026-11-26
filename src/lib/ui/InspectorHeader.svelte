<script lang="ts">
  import Icon from './Icon.svelte'

  let { kind = 'commit', subject }: {
    kind?: 'commit' | 'branch' | 'compare' | 'worktree'; subject: string
  } = $props()
</script>

<header class="inspector-bar">
  <Icon name={kind} size={14} />
  <strong class="truncate" title={subject}>{subject}</strong>
</header>

<style>
  .inspector-bar { display: flex; align-items: center; flex: 0 0 32px; height: 32px; box-sizing: border-box; gap: 8px; padding: 0 8px; border-bottom: 1px solid var(--line); }
  .inspector-bar strong { flex: 1; min-width: 0; font-size: 12px; font-weight: 550; }
</style>
