<script lang="ts">
  import type { Snippet } from 'svelte'
  import { fadeView } from './motion'

  let { pending, label = '読み込み中', inline = false, children }: {
    pending: boolean; label?: string; inline?: boolean; children?: Snippet
  } = $props()
  let visible = $state(false)

  $effect(() => {
    visible = false
    if (!pending) return
    const timer = setTimeout(() => { visible = true }, 300)
    return () => clearTimeout(timer)
  })
</script>

{#if children}
  {#if pending && visible}{@render children()}{/if}
{:else if inline}
  <span class="spinner-slot">
    {#if pending && visible}<span class="spinner" transition:fadeView role="status" aria-label={label}></span>{/if}
  </span>
{:else if pending && visible}
  <div class="spinner-overlay" transition:fadeView role="status" aria-label={label}><span class="spinner"></span></div>
{/if}

<style>
  .spinner-overlay { position: absolute; inset: 0; z-index: 1; display: grid; place-items: center; pointer-events: none; }
  .spinner-overlay .spinner { width: 16px; height: 16px; }
  .spinner-slot { display: inline-grid; place-items: center; flex: 0 0 16px; width: 16px; height: 16px; }
</style>
