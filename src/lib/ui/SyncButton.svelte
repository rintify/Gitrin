<script lang="ts">
  import { fadeView } from './motion'
  import Icon from './Icon.svelte'

  let { kind, label, count = 0, title, disabled, progress, onclick }: {
    kind: 'fetch' | 'pull' | 'push'
    label: string
    count?: number
    title?: string
    disabled: boolean
    progress?: number | null
    onclick: () => void
  } = $props()
</script>

{#if kind !== 'fetch' && progress !== undefined}
  <span class="sync-progress" class:tone-remove={kind === 'pull'} role="progressbar"
    aria-label={label + ' 中'} aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress ?? undefined}
    title={label + ' 中' + (progress === null ? '' : ' · ' + progress + '%')} in:fadeView>
    {#if progress === null}
      <span class="spinner"></span>
    {:else}
      <svg viewBox="0 0 32 32" aria-hidden="true">
        <circle class="track" cx="16" cy="16" r="15" />
        <circle class="sector" cx="16" cy="16" r="7.5" pathLength="100"
          stroke-dasharray="100 100" stroke-dashoffset={100 - progress} transform="rotate(-90 16 16)" />
      </svg>
    {/if}
  </span>
{:else}
  <button type="button" class:quiet={kind === 'fetch'} class:primary={kind !== 'fetch'} class:tone-remove={kind === 'pull'}
    class:fetching={kind === 'fetch' && progress !== undefined} class:waiting={progress === null} aria-busy={progress !== undefined}
    style:--progress={(progress ?? 0) / 100} {title} {disabled} {onclick}>
    <Icon name={kind} size={14} />{label}
    {#if count > 0}
      <span class="count-badge" aria-label={count + (kind === 'pull' ? ' 件の取り込み対象コミット' : ' 件の送信対象コミット')}>{count > 999 ? '999+' : count}</span>
    {/if}
  </button>
{/if}

<style>
  button { position: relative; isolation: isolate; overflow: hidden; }
  button[aria-busy='true'] { opacity: 1; }
  .fetching > :global(svg) { animation: spin .45s linear infinite reverse; }
  .primary {
    min-height: var(--sync-height); min-width: 110px; justify-content: center;
    padding-inline: 16px; border-radius: 24px; box-shadow: 0 5px 16px #0009;
  }
  .sync-progress {
    width: var(--sync-height); height: var(--sync-height); display: grid; place-items: center;
    color: var(--accent); background: var(--surface); border-radius: 50%; box-shadow: 0 5px 16px #0009;
  }
  .sync-progress.tone-remove { color: var(--color-remove); }
  .sync-progress .spinner { width: 30px; height: 30px; border-width: 2px; border-top-color: currentColor; }
  .sync-progress svg { width: 32px; height: 32px; }
  .track { fill: var(--surface); stroke: currentColor; }
  .sector { fill: none; stroke: currentColor; stroke-width: 15; transition: stroke-dashoffset .18s ease-out; }
  .count-badge {
    min-width: 20px; padding: 2px 5px; border-radius: 10px; background: #0003;
    font-size: 11px; font-variant-numeric: tabular-nums; text-align: center;
  }
  button::before, button::after {
    content: ''; position: absolute; inset: 0; z-index: -1; pointer-events: none; opacity: 0;
  }
  button::before {
    background: var(--selection-strong); transform: scaleX(var(--progress)); transform-origin: left;
    transition: transform .18s ease-out, opacity .16s ease;
  }
  button[aria-busy='true']:not(.waiting)::before { opacity: 1; }
  button::after {
    background: linear-gradient(90deg, transparent, var(--selection-strong), transparent);
    transition: opacity .16s ease;
  }
  button.waiting::after { opacity: 1; animation: sync-wait 1.25s linear infinite; }
  @keyframes sync-wait {
    from { transform: translateX(-65%); }
    to { transform: translateX(65%); }
  }
</style>
