<script lang="ts">
  import { external } from '../api'
  import Icon from '../ui/Icon.svelte'

  let { kind, value, communication, report }: {
    kind: 'branch' | 'commit'; value: string; communication: boolean; report: (error: unknown) => void
  } = $props()
</script>

<button type="button" class="github-link quiet" disabled={!communication}
  data-tooltip={communication ? 'GitHub で開く' : '外部通信が無効です'}
  onclick={() => external(kind, value).catch(report)}>
  <Icon name="external" size={13} />GitHub で開く
</button>

<style>
  .github-link { flex: none; gap: 4px; min-height: 24px; padding: 0 5px; font-size: 11px; white-space: nowrap; }
</style>
