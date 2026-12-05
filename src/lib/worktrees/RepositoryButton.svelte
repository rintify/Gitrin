<script lang="ts">
  import * as api from '../api'
  import Icon from '../ui/Icon.svelte'
  import MenuPanel from '../ui/MenuPanel.svelte'
  import { reasonOf, unavailable, type Reason } from '../ui/unavailable'

  // The header's repository button: clicking opens the workspace dialog, and
  // resting the pointer on it lists the recently opened worktrees to jump to.
  let { root, current, disabled, onclick, onopen, report }: {
    /** The repository's main worktree, named on the button. */
    root: string
    /** The worktree shown in this window, left out of the list. */
    current: string
    disabled: Reason
    onclick: () => void
    onopen: (path: string) => void
    report: (error: unknown) => void
  } = $props()
  const name = $derived(api.basename(root))
  let anchor = $state<HTMLButtonElement>()
  let open = $state(false)
  let recent = $state.raw<string[]>([])
  let request = 0
  let timer = 0
  // Shorter than the tooltip delay, so the clipped-name tooltip never covers the menu.
  const openDelay = 150
  // Only long enough for the pointer to cross the gap between the button and the menu.
  const closeDelay = 100
  const choices = $derived(recent.filter(path => path !== current))
  let pending = false

  async function load() {
    const token = ++request
    try {
      const paths = await api.recentWorktrees()
      if (token === request) recent = paths
    } catch (error) { if (token === request) report(error) }
  }
  function enter() {
    clearTimeout(timer)
    if (open) return
    pending = true
    const loaded = load()
    timer = window.setTimeout(async () => {
      await loaded
      if (pending) open = choices.length > 0
      pending = false
    }, openDelay)
  }
  // Leaving the button or the menu closes it unless the pointer reaches the other one in time.
  function leave() {
    clearTimeout(timer)
    pending = false
    if (open) timer = window.setTimeout(() => { open = false }, closeDelay)
  }
  function stay() {
    clearTimeout(timer)
  }
  function close(restore?: boolean) {
    clearTimeout(timer)
    pending = false
    open = false
    if (restore) anchor?.focus({ preventScroll: true })
  }
  function click() {
    close()
    onclick()
  }
  $effect(() => () => clearTimeout(timer))
</script>

<svelte:window onblur={() => close()} />

<button type="button" class="header-value quiet" bind:this={anchor} data-tooltip={open ? undefined : root}
  aria-label={name + ' · リポジトリを開く'} aria-haspopup="dialog" {...unavailable(disabled)}
  onpointerenter={enter} onpointerleave={leave} onclick={click}>
  <Icon name="repository" size={14} /><span class="truncate">{name}</span>
</button>

{#if open}
  <MenuPanel {anchor} {close} autofocus={false} hover={stay} {leave} title="最近開いたワークツリー" search={choices.length > 30 ? 'ワークツリーを検索' : undefined}
    items={choices.map(path => ({
      label: api.basename(path),
      term: path,
      title: path,
      searchText: path,
      icon: 'worktree',
      disabled: reasonOf(disabled),
      action: () => onopen(path),
    }))} />
{/if}
