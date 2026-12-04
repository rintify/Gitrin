<script lang="ts">
  import { tick } from 'svelte'
  import { flip } from 'svelte/animate'
  import { basename } from '../api'
  import { isContextMenuKey } from '../ui/contextMenu.svelte'
  import Icon from '../ui/Icon.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'
  import { fadeView, motionDuration, reducedMotion } from '../ui/motion'
  import { submoduleStates, type Family, type Submodule } from './api'
  import { unavailable, type Reason } from '../ui/unavailable'

  let { family, busy, select, actions }: {
    family: Family; busy: Reason
    select: (root: string, module?: Submodule) => void
    actions: (root: string, module?: Submodule) => MenuItem[]
  } = $props()

  let rail = $state<HTMLElement>()
  let menu = $state.raw<{ root: string; anchor: HTMLElement; point?: { x: number; y: number } }>()
  const rows = $derived.by(() => {
    const byRoot = new Map(family.entries.map(entry => [entry.root, entry]))
    const lastChild = new Map(family.entries.map(entry => [entry.owner, entry.root]))
    return [{ root: family.root, module: undefined, branches: [] as boolean[], last: true },
      ...family.entries.map(entry => {
        const branches: boolean[] = []
        for (let parent = byRoot.get(entry.owner); parent; parent = byRoot.get(parent.owner)) {
          branches.unshift(lastChild.get(parent.owner) !== parent.root)
        }
        return { root: entry.root, module: entry, branches, last: lastChild.get(entry.owner) === entry.root }
      })]
  })

  const current = $derived(family.current)

  $effect(() => {
    const root = current
    void tick().then(() => {
      if (root !== family.current) return
      const current = rail?.querySelector<HTMLButtonElement>('[aria-current="true"]')
      current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    })
  })

  function close(restore?: boolean) {
    if (restore) menu?.anchor.focus({ preventScroll: true })
    menu = undefined
  }

  function open(event: MouseEvent | KeyboardEvent, root: string) {
    event.preventDefault()
    if (busy) return
    menu = { root, anchor: event.currentTarget as HTMLElement,
      point: event instanceof MouseEvent ? { x: event.clientX, y: event.clientY } : undefined }
  }

  function keys(event: KeyboardEvent, root: string) {
    if (isContextMenuKey(event)) { open(event, root); return }
    const buttons = Array.from(rail?.querySelectorAll<HTMLButtonElement>('button[data-module-tab]') ?? [])
    const at = buttons.indexOf(event.currentTarget as HTMLButtonElement)
    const next = event.key === 'ArrowDown' ? at + 1 : event.key === 'ArrowUp' ? at - 1
      : event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : -1
    if (!buttons[next]) return
    event.preventDefault()
    buttons[next].focus()
  }
</script>

<nav class="module-rail" aria-label="サブモジュール" bind:this={rail} onscroll={() => close()}>
  {#each rows as { root, module, branches, last } (root)}
    {@const label = module?.name ?? basename(root)}
    {@const states = module ? submoduleStates(module) : []}
    {@const title = [label, module?.path ?? root, ...states.map(state => state.label)].join('\n')}
    <div class="module-row" animate:flip={{ duration: reducedMotion() ? 0 : motionDuration }} in:fadeView>
      {#each branches.slice(-4) as continues}
        <span class="branch-line" class:continues aria-hidden="true"></span>
      {/each}
      {#if module}<span class="branch-line elbow" class:continues={!last} aria-hidden="true"></span>{/if}
      <button data-module-tab type="button" class="module-tab quiet" class:root-tab={!module} data-tooltip={title}
        aria-label={[label, ...states.map(state => state.label)].join(' · ')}
        aria-current={root === family.current ? 'true' : undefined} aria-haspopup="menu"
        aria-expanded={menu?.root === root} {...unavailable(busy)}
        onclick={event => root === family.current ? open(event, root) : select(root, module)}
        oncontextmenu={event => open(event, root)} onkeydown={event => keys(event, root)}>
        <span class="module-name">{label}</span>
        {#each states as state (state.label)}
          <span class={'state tone-' + state.tone} aria-hidden="true"><Icon name={state.icon} size={12} /></span>
        {/each}
      </button>
    </div>
  {/each}
</nav>

{#if menu}
  {@const row = rows.find(row => row.root === menu?.root)}
  {#if row}
    <MenuPanel title={row.module?.path ?? basename(row.root)} anchor={menu.anchor} point={menu.point}
      {close} items={actions(row.root, row.module)} />
  {/if}
{/if}

<style>
  .module-rail { flex: 0 0 auto; overflow-y: auto; overflow-x: hidden; padding: 4px 4px 4px 2px;
    border-inline-start: 1px solid var(--line); max-width: 72px; scrollbar-width: thin; }
  .module-row { display: flex; justify-content: flex-end; min-height: 44px; }
  .branch-line { width: 4px; flex: 0 0 4px; position: relative; }
  .branch-line::before { content: ''; position: absolute; inset: 0 auto 0 0; width: 1px; background: var(--line); }
  .branch-line:not(.continues):not(.elbow)::before { display: none; }
  .elbow:not(.continues)::before { bottom: 50%; }
  .elbow::after { content: ''; position: absolute; top: 50%; inset-inline: 0; border-top: 1px solid var(--line); }
  .module-tab { box-sizing: border-box; width: 32px; flex: 0 0 32px; display: flex; flex-direction: column;
    justify-content: center; gap: 5px; align-items: center; padding: 8px 3px; margin-block: 2px; border-radius: 6px;
    font-size: 12px; color: var(--muted); }
  .module-tab[aria-current="true"] { background: var(--selection-strong); color: var(--text); }
  .module-tab:focus-visible .module-name { text-decoration: underline; }
  .module-name { writing-mode: vertical-rl; text-orientation: sideways; max-height: 126px; overflow: hidden;
    white-space: nowrap; text-overflow: ellipsis; }
  .root-tab .module-name { font-weight: 650; }
  .state { display: flex; }
  .tone-conflict { color: var(--color-conflict); }
</style>
