<script lang="ts">
  import type { Branch, ConflictSide } from '../api'
  import type { ConflictControl } from '../diff/diffModel'
  import Icon from '../ui/Icon.svelte'
  import { pendingUnavailable, type Reason } from '../ui/unavailable'

  let { control, branch, branches, busy, choose, edit }: {
    control: ConflictControl; branch: string; branches: Branch[]; busy: Reason
    choose: (index: number, side: ConflictSide) => void
    edit: (index: number, open: boolean) => void
  } = $props()

  function label(marker: string, fallback: string) {
    if (marker === 'HEAD' || marker === 'Updated upstream') return branch || fallback
    if (marker === 'Stashed changes') return 'Stash'
    if (/^[a-f0-9]{40,64}$/.test(marker)) {
      return branches.find(item => item.oid === marker)?.name ?? marker.slice(0, 8)
    }
    return marker || fallback
  }

  const current = $derived(label(control.markers[0], '現在側'))
  const incoming = $derived(label(control.markers[1], '取り込み側'))
  const adopted = $derived(control.choice === 'both' ? '両方' : control.choice === 'current' ? current : incoming)
</script>

{#if !control.choosing}<span class="adopted tone-add"><Icon name="check" size={14} /></span>{/if}
<strong class="truncate" role="heading" aria-level="3" data-tooltip={current + ' → ' + incoming}>
  競合 {control.block + 1}{control.choosing ? ' · ' + current + ' → ' + incoming : ' · ' + adopted + 'を採用済み'}
</strong>
{#if control.choosing}
  <button class="quiet action tone-conflict" {...pendingUnavailable(busy)} onclick={() => { if (!busy) choose(control.block, 'current') }}>取り込まない</button>
  <button class="quiet tone-conflict" {...pendingUnavailable(busy)} onclick={() => { if (!busy) choose(control.block, 'incoming') }}>取り込む</button>
  {#if control.choice}<button class="quiet" {...pendingUnavailable(busy)} onclick={() => { if (!busy) edit(control.block, false) }}>閉じる</button>{/if}
{:else}
  <button class="quiet action" {...pendingUnavailable(busy)} onclick={() => { if (!busy) edit(control.block, true) }}>選び直す</button>
{/if}

<style>
  .action { margin-left: auto; }
  .adopted { display: flex; align-items: center; }
  button { flex: none; min-height: 22px; padding: 1px 8px; }
</style>
