<script lang="ts">
  import { external } from '../api'
  import Icon from '../ui/Icon.svelte'
  import { reasons, unavailable } from '../ui/unavailable'

  let { kind, value, communication, report }: {
    kind: 'branch' | 'commit'; value: string; communication: boolean; report: (error: unknown) => void
  } = $props()
</script>

<button type="button" class="github-link quiet" {...unavailable(!communication && reasons.offline)}
  onclick={() => external(kind, value).catch(report)}>
  <Icon name="external" size={13} />GitHub で開く
</button>

<style>
  .github-link { flex: none; gap: 4px; min-height: 24px; padding: 0 5px; font-size: 11px; white-space: nowrap; }
</style>
