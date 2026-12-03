<script lang="ts">
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { executeShortcut } from './shortcuts'
  import { overlayMotionDuration, scaleOverlay } from './motion'
  let { title, subtitle, icon, wide = false, onclose, onexecute, children }: {
    title: string; subtitle?: string; icon?: string; wide?: boolean; onclose: () => void; onexecute?: () => void; children: Snippet
  } = $props()
  let dialog: HTMLDialogElement
  $effect(() => { dialog.showModal(); return () => dialog.close() })
</script>

<dialog class="modal" class:wide bind:this={dialog} aria-label={title}
  style:--overlay-duration={overlayMotionDuration + 'ms'}
  transition:scaleOverlay|global
  onintrostart={() => { dialog.inert = false; dialog.classList.remove('closing') }}
  onoutrostart={() => { dialog.inert = true; dialog.classList.add('closing') }}
  oncancel={event => { event.preventDefault(); if (!dialog.inert) onclose() }}
  onkeydown={event => {
    if (!onexecute || dialog.inert || event.defaultPrevented || !executeShortcut.matches(event)) return
    event.preventDefault()
    if (!event.repeat) onexecute()
  }}
  onclick={event => {
    if (event.target !== dialog) return
    const bounds = dialog.getBoundingClientRect()
    if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) onclose()
  }}>
  <header class="modal-header">
    {#if icon}<span class="modal-icon"><Icon name={icon} size={20} /></span>{/if}
    <div class="grow"><h2>{title}</h2>{#if subtitle}<p>{subtitle}</p>{/if}</div>
    <button class="icon quiet" aria-label="閉じる" onclick={onclose}><Icon name="close" /></button>
  </header>
  {@render children()}
</dialog>
