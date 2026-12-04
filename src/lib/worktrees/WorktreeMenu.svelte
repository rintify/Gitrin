<script lang="ts">
  import * as api from '../api'
  import type { Snapshot, Worktree } from '../api'
  import Icon from '../ui/Icon.svelte'
  import MenuPanel from '../ui/MenuPanel.svelte'
  import { reasons, unavailable } from '../ui/unavailable'

  let { snapshot, busy, onopen, report }: {
    snapshot: Snapshot; busy: boolean
    onopen: (path: string, newWindow: boolean) => Promise<boolean>
    report: (error: unknown) => void
  } = $props()
  let anchor = $state<HTMLButtonElement>()
  let open = $state(false)
  let opened = $state.raw<string[] | null>(null)
  let request = 0
  let context = $state.raw<{ tree: Worktree; point: { x: number; y: number } } | null>(null)
  const choices = $derived(snapshot.worktrees.filter(tree => tree.path !== snapshot.root && !tree.bare && !tree.prunable))
  const label = $derived(api.basename(snapshot.root))

  async function refreshOpened() {
    const token = ++request
    try {
      const paths = await api.openedWorktrees()
      if (token === request) opened = paths
    } catch (error) { if (token === request) report(error) }
  }
  function toggle() {
    if (open) close()
    else { context = null; opened = null; open = true; void refreshOpened() }
  }
  function close(restore?: boolean) {
    open = false
    context = null
    if (restore) anchor?.focus({ preventScroll: true })
  }
  function contextItems(path: string) {
    const alreadyOpen = opened?.includes(path)
    return [{
      label: alreadyOpen ? '開いているウィンドウに切り替え' : '新しいウィンドウで開く',
      icon: 'external',
      disabled: !opened && '開いているウィンドウを確認中です',
      action: () => onopen(path, !alreadyOpen),
    }]
  }
  function openContext(event: MouseEvent, tree: Worktree) {
    open = false
    opened = null
    context = { tree, point: { x: event.clientX, y: event.clientY } }
    void refreshOpened()
  }
</script>

<button class="dropdown-trigger worktree-trigger" type="button" bind:this={anchor}
  data-tooltip={'ワークツリー · ' + snapshot.root} aria-label={'ワークツリー · ' + label}
  aria-haspopup="menu" aria-expanded={open || !!context} {...unavailable(busy && reasons.busy, !choices.length && 'ほかのワークツリーがありません')}
  onclick={toggle} onkeydown={event => {
    if (event.key === 'ArrowDown' && !open) { event.preventDefault(); toggle() }
  }}>
  <Icon name="worktree" size={14} /><span class="truncate">{label}</span><Icon name="chevron" size={12} />
</button>

{#if open}
  <MenuPanel {anchor} {close} title="ワークツリーを切り替え" search="ワークツリーを検索" items={choices.map(tree => ({
    label: api.basename(tree.path) + (tree.branch ? ' · ' + api.shortRef(tree.branch) : '') + (opened?.includes(tree.path) ? ' · 別ウィンドウ' : ''),
    title: tree.path,
    searchText: tree.path,
    icon: 'worktree',
    action: () => onopen(tree.path, false),
    context: event => openContext(event, tree),
  }))} />
{:else if context}
  {@const tree = context.tree}
  <MenuPanel {anchor} {close} point={context.point} title={tree.path} items={contextItems(tree.path)} />
{/if}

<style>
  .worktree-trigger { flex: 0 1 auto; min-width: 0; max-width: 138px; }
</style>
