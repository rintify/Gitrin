<script lang="ts">
  import { shortOid, shortRef, type Branch, type Snapshot } from '../api'
  import type { CopyText } from '../clipboard'
  import CopyButton from '../ui/CopyButton.svelte'
  import GitHubLink from '../github/GitHubLink.svelte'
  import InspectorHeader from '../ui/InspectorHeader.svelte'
  import CommitList from '../history/CommitList.svelte'

  let { branch, snapshot, visible, communication, copyText, report, onlocate }: {
    branch: Branch; snapshot: Snapshot; visible: boolean; communication: boolean; copyText: CopyText
    report: (error: unknown) => void; onlocate: (oid: string) => void
  } = $props()
</script>

<section class="branch-overview appear" aria-label="ブランチの詳細">
  <InspectorHeader kind="branch" subject={branch.name}>
    {#snippet action()}
      {#if branch.remote && snapshot.remotes.length}
        <GitHubLink kind="branch" value={branch.reference} {communication} {report} />
      {/if}
    {/snippet}
  </InspectorHeader>
  <div class="branch-info">
    <div class="branch-status">
      <span>{branch.remote ? 'リモートブランチ' : 'ローカルブランチ'}</span>
      {#if snapshot.branch === branch.reference}<strong>現在のブランチ</strong>{/if}
    </div>
    <dl>
      <dt>先端コミット</dt>
      <dd class="copy-value">
        <code class="copyable" data-tooltip={branch.oid}>{shortOid(branch.oid)}</code>
        <CopyButton value={branch.oid} label="コミットID" {copyText} />
      </dd>
      {#if !branch.remote}<dt>追跡先</dt><dd>{branch.upstream ? shortRef(branch.upstream) : '未設定'}</dd>{/if}
      {#each snapshot.worktrees.filter(tree => tree.branch === branch.reference) as tree (tree.path)}
        <dt>ワークツリー</dt>
        <dd class="copy-value">
          <span class="copyable" data-tooltip={tree.path}>{tree.path}</span>
          <CopyButton value={tree.path} label="ワークツリーのパス" {copyText} />
        </dd>
      {/each}
    </dl>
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
</style>
