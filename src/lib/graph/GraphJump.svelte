<script lang="ts">
  import { basename, shortRef } from '../api'
  import type { Branch } from '../api'
  import Dropdown from '../ui/Dropdown.svelte'
  import type { MenuItem } from '../ui/MenuPanel.svelte'
  import type { GraphTarget, GraphWorktree } from './graphTargets'

  let { branches, worktrees, root, selectedBranch, selectedWorktree, jump }: {
    branches: Branch[]; worktrees: GraphWorktree[]; root: string; selectedBranch?: string; selectedWorktree: string | null
    jump: (target: GraphTarget) => void
  } = $props()

  const branchItems = $derived.by(() => [...branches]
    .sort((a, b) => Number(a.remote) - Number(b.remote) || a.name.localeCompare(b.name))
    .map((branch): MenuItem => ({ label: branch.name, title: branch.reference,
      term: branch.remote ? 'リモートブランチ' : 'ローカルブランチ', icon: 'branch',
      checked: branch.reference === selectedBranch, searchText: branch.reference,
      action: () => jump({ kind: 'branch', reference: branch.reference }),
    })))

  const worktreeItems = $derived.by(() => [...worktrees]
    .sort((a, b) => Number(b.path === root) - Number(a.path === root) || a.path.localeCompare(b.path))
    .map((tree): MenuItem => ({ label: `${basename(tree.path)} · ${shortRef(tree.branch) || 'detached HEAD'}`,
      title: tree.path, term: tree.path, icon: 'worktree', checked: tree.path === selectedWorktree,
      action: () => jump({ kind: 'worktree', path: tree.path }),
    })))
</script>

<Dropdown icon="branch" label="ブランチ" title="ブランチの位置へ移動" items={branchItems} disabled={!branchItems.length && 'ブランチがありません'} search="ブランチを検索" />
<Dropdown icon="worktree" label="ワークツリー" title="ワークツリーの位置へ移動" items={worktreeItems} disabled={!worktreeItems.length && 'ワークツリーがありません'} search="ワークツリーを検索" />
