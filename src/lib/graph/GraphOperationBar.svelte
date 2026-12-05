<script lang="ts">
  import type { Branch, MergeMethod, Selection } from '../api'
  import type { CopyText } from '../clipboard'
  import RevisionPair from '../commits/RevisionPair.svelte'
  import Dropdown from '../ui/Dropdown.svelte'
  import Icon from '../ui/Icon.svelte'
  import { reasonOf, unavailable, type Reason } from '../ui/unavailable'
  import { fadeView } from '../ui/motion'

  let { kind, method = 'merge', source, target, commitTitle, copyText, candidates = [], selectTarget, cancel, execute, busy,
    squashCount = 0, squashAvailable, squashReady = false }: {
    kind: 'merge' | 'compare' | 'squash'; method?: MergeMethod; source?: Selection; target?: Branch
    copyText: CopyText
    commitTitle?: (oid: string) => string | undefined
    candidates?: Branch[]; selectTarget?: (reference: string) => void
    cancel: () => void; execute: () => void; busy: Reason
    squashCount?: number; squashAvailable?: number; squashReady?: boolean
  } = $props()
  const merging = $derived(kind === 'merge')
  const squashing = $derived(kind === 'squash')
  const pull = $derived(merging && method === 'pull_request')
  const methods: Record<MergeMethod, { title: string; run: string }> = {
    merge: { title: 'マージ', run: 'マージを実行' },
    squash: { title: '1 つのコミットにまとめてマージ', run: 'まとめてマージ' },
    rebase: { title: 'リベースしてマージ', run: 'リベースしてマージ' },
    pull_request: { title: 'プルリクエストを作成', run: 'GitHub で作成' },
  }
  const title = $derived(merging ? methods[method].title : squashing ? 'コミットをまとめる' : '変更を比較')
  const branchKind = $derived(pull ? 'リモートブランチ' : 'ブランチ')
</script>

<section class="bar" class:editing={(merging && !pull) || squashing} transition:fadeView aria-label={title}>
  <div class="heading">
    <span class="emblem"><Icon name={pull ? 'external' : squashing ? 'merge' : kind} size={19} /></span>
    <div><h2>{title}</h2>
      <p aria-live="polite">{merging
        ? !candidates.length ? '取り込み先の候補がありません' : target ? '取り込み先を確認して実行' : `グラフか一覧から取り込み先の${branchKind}を選択`
        : squashing
        ? squashAvailable === undefined ? '候補を確認中…'
          : !squashAvailable ? 'まとめられるコミットがありません'
          : busy ? 'コミットメッセージを読み込み中…'
          : squashReady ? squashCount + ' 件を選択中'
          : squashCount + ' 件を選択中 · 連続する 2 件以上を選択'
        : 'グラフで変更後のコミットかブランチを選択'}</p>
    </div>
  </div>
  {#if kind !== 'squash' && source && commitTitle}
    <div class="route">
      <RevisionPair {kind} {source} {commitTitle} {copyText} target={target && { kind: 'branch', reference: target.reference }}
        emptyLabel={merging ? 'ブランチを選択' : 'グラフで選択'} picker={merging ? branchPicker : undefined} />
    </div>
  {/if}
  <div class="actions">
    {#if merging}
      <button class="primary" class:tone-change={!pull} {...unavailable(busy, !target && `取り込み先の${branchKind}を選んでください`)} onclick={execute}><Icon name={pull ? 'external' : 'merge'} size={15} />{methods[method].run}</button>
    {:else if squashing}
      <button class="primary tone-change" {...unavailable(busy, !squashReady && '連続する 2 件以上のコミットを選んでください')} onclick={execute}>まとめる</button>
    {/if}
    <button class="dismiss quiet" data-tooltip="キャンセル (Esc)" aria-label="キャンセル" onclick={cancel}><Icon name="close" size={16} /></button>
  </div>
</section>

{#snippet branchPicker()}
  <div class="branch-picker">
    <Dropdown icon="branch" title={pull ? '取り込み先のリモートブランチ' : '取り込み先のローカルブランチ'} label={target?.name ?? branchKind + 'を選択'}
      search="ブランチを検索" disabled={reasonOf(busy, !candidates.length && '取り込み先の候補がありません')} items={candidates.map(branch => ({ label: branch.name,
        checked: branch.reference === target?.reference, action: () => selectTarget?.(branch.reference) }))} />
  </div>
{/snippet}

<style>
  .bar { --ink: #ddd; --tint: #28292c; position: absolute; z-index: 2; bottom: 14px; right: 14px;
    display: grid; grid-template-columns: minmax(0,1fr) auto; gap: 8px; width: min(420px, calc(100% - 28px));
    padding: 11px; border: 1px solid #363638; border-radius: 8px; box-shadow: 0 6px 24px #0009;
    background: linear-gradient(110deg, #191a1d, #111214 62%); }
  .editing { --ink: var(--color-change); --tint: #322e1c; }
  .heading, .actions { display: flex; align-items: center; gap: 10px; }

  .heading h2 { margin: 0; font-size: 14px; font-weight: 650; }
  .heading p { margin: 3px 0 0; color: var(--muted); font-size: 11px; }
  .emblem { display: grid; place-items: center; width: 33px; height: 33px; color: var(--ink); background: var(--tint); border-radius: 8px; }
  .route { grid-column: 1 / -1; grid-row: 2; min-width: 0; }
  .actions { grid-column: 2; grid-row: 1; gap: 5px; }
  .actions button { border-radius: 5px; white-space: nowrap; }
  .dismiss { padding: 6px; color: var(--muted); }
  .branch-picker :global(.dropdown-trigger) { width: 100%; min-height: 20px; padding: 0; background: transparent; font: 550 12px/20px var(--mono); }
</style>
