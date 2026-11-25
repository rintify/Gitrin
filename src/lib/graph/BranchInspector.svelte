<script lang="ts">
  import { shortOid, shortRef, type Branch, type Snapshot } from '../api'
  import type { CopyText } from '../clipboard'
  import InspectorHeader from '../ui/InspectorHeader.svelte'
  import CommitList from '../history/CommitList.svelte'
  import Icon from '../ui/Icon.svelte'

  let { branch, snapshot, visible, communication, copyText, report, onlocate, compare, move, busy }: {
    branch: Branch; snapshot: Snapshot; visible: boolean; communication: boolean; copyText: CopyText
    report: (error: unknown) => void; onlocate: (oid: string) => void
    compare: () => void; move: () => void; busy: boolean
  } = $props()
</script>

<section class="branch-overview appear" aria-label="ブランチの詳細">
  <InspectorHeader kind="branch" subject={branch.name} />
  <div class="branch-info">
    <div class="branch-status">
      <span>{branch.remote ? 'リモートブランチ' : 'ローカルブランチ'}</span>
      {#if snapshot.branch === branch.reference}<strong>現在のブランチ</strong>{/if}
    </div>
    <dl>
      <dt>先端コミット</dt><dd><code title={branch.oid}>{shortOid(branch.oid)}</code></dd>
      {#if !branch.remote}<dt>追跡先</dt><dd>{branch.upstream ? shortRef(branch.upstream) : '未設定'}</dd>{/if}
      {#each snapshot.worktrees.filter(tree => tree.branch === branch.reference) as tree (tree.path)}
        <dt>ワークツリー</dt><dd class="copyable">{tree.path}</dd>
      {/each}
    </dl>
    <div class="button-row">
      <button class="quiet" onclick={compare}><Icon name="compare" />ここから比較</button>
      <button class="quiet" disabled={busy} onclick={move}><Icon name="move" />切り替える</button>
    </div>
  </div>
  <header class="panel-title"><h2>コミット履歴</h2></header>
  <CommitList {visible} tip={branch.oid} {snapshot} {communication} {copyText} {report}
    onopen={commit => onlocate(commit.oid)} />
</section>
<style>
  .branch-overview { display: flex; flex: 1; flex-direction: column; min-height: 0; }
  .branch-overview > header h2 { flex: 1; }
  .branch-info { padding: 8px 12px; font-size: 12px; line-height: 1.65; overflow: auto; max-height: 40%; overflow-wrap: anywhere; }
  .branch-status { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
  .branch-status strong { font-size: 11px; color: var(--accent-hover); font-weight: 550; }
  dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 5px 12px; margin: 10px 0; }
  dt { color: var(--muted); }
  dd { margin: 0; }
  .button-row { padding-top: 8px; border-top: 1px solid var(--line); }
</style>
