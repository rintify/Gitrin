<script lang="ts">
  import Icon from './Icon.svelte'
  import { pendingUnavailable, reasons, unavailable, type Reason } from './unavailable'
  let { checked, label, title = label, planned = false, disabled, pending = false, onclick }: {
    checked: boolean | 'mixed'; label: string; title?: string; planned?: boolean; disabled?: Reason; pending?: boolean; onclick: () => unknown
  } = $props()
</script>

<button type="button" class="check-button" class:planned role="checkbox" aria-checked={checked} aria-label={label} data-tooltip={title}
  {...disabled ? unavailable(disabled) : pendingUnavailable(pending && reasons.staging)} onclick={() => { if (!pending) onclick() }}>
  <span class="mark" class:shown={checked}><Icon name={checked === 'mixed' ? 'minus' : 'check'} size={12} /></span>
</button>

<style>
  .check-button {
    width: 16px; height: 16px; min-height: 16px; flex: 0 0 16px; padding: 0; justify-content: center;
    background: #080808; box-shadow: inset 0 0 0 1px #929292; border-radius: 2px;
  }
  .check-button:hover:not(:disabled) { background: #353535; }
  .mark { display: flex; opacity: 0; transition: opacity var(--view-duration) ease-out; }
  .mark.shown { opacity: 1; }
  .check-button.planned { color: #989898; }
  .check-button:not(.planned)[aria-checked="true"], .check-button:not(.planned)[aria-checked="mixed"] { background: var(--accent); color: var(--accent-ink); box-shadow: none; }
  .check-button:not(.planned)[aria-checked="true"]:hover:not(:disabled), .check-button:not(.planned)[aria-checked="mixed"]:hover:not(:disabled) { background: var(--accent-hover); }
</style>
