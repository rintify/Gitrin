import type { PullDetails, PullPage, PullPageRequest } from './github/pullRequests'
import { Channel, invoke } from '@tauri-apps/api/core'

export interface Change {
  path: string
  oldPath: string | null
  staged: string
  unstaged: string
  conflict: boolean
  conflictStages: number
  submodule: boolean
}

export interface FileDiff { path: string; oldPath: string | null; kind: string }
export interface Branch {
  name: string
  reference: string
  oid: string
  remote: boolean
  upstream: string | null
  upstreamRemote: string | null
  upstreamRef: string | null
}
export interface BranchDeletionPreview {
  tip: string
  removed: string[]
  force: boolean
  version: string
}
export interface Worktree {
  path: string
  branch: string | null
  head: string | null
  locked: boolean
  bare: boolean
  prunable: boolean
}
export interface WorktreeChanges {
  path: string
  branch: string | null
  head: string | null
  count: number
  conflicts: number
  merging: boolean
  mergeHeads: string[]
}
export interface DefaultBranchTips {
  local: string | null
  remote: string | null
  localReference?: string
  remoteReference?: string | null
}
export interface Snapshot {
  root: string
  repository: string
  branch: string | null
  head: string | null
  changes: Change[]
  changeVersion: string
  headChanges: Record<string, string>
  branches: Branch[]
  defaultBranchTips: (DefaultBranchTips & { localReference: string }) | null
  worktrees: Worktree[]
  remotes: string[]
  operation: string | null
  mergeHeads: string[]
  rebase: { target: HistoryTarget; onto: string } | null
  resolvedConflicts: string[]
  ahead: number | null
  behind: number | null
}
export interface Commit {
  oid: string
  parents: string[]
  author: string
  date: string
  title: string
  body: string
}
export type GraphLabel = Pick<Commit, 'oid' | 'author' | 'title'>
export type Selection = { kind: 'commit'; oid: string } | { kind: 'branch'; reference: string }
export type DiffSource =
  | { kind: 'working'; staged: boolean }
  | { kind: 'commit'; oid: string; parent: number }
  | { kind: 'history_range'; oldest: string; newest: string }
  | { kind: 'compare'; before: Selection; after: Selection }
export type Search = { kind: 'text' | 'path'; query: string }
export interface Draft { title: string; body: string }
export interface GithubProfile { login: string; avatar: string | null }
export interface GithubAccount { guidance?: string; available: boolean; account: GithubProfile | null }
export interface HistoryTarget { branch: string; head: string }
export interface PushAfterPull {
  target: HistoryTarget
  integration: { kind: 'merge'; heads: string[] } | { kind: 'rebase'; onto: string }
  destination: { remote: string; reference: string; publish: boolean; remote_version: string }
}
export type ConflictFileAction = 'accept_current' | 'accept_incoming'

export type ConflictSide = 'current' | 'incoming' | 'both'
export type ConflictSegment = { kind: 'context'; text: string } | {
  kind: 'block'; current: string; incoming: string; above: string; below: string; choice: ConflictSide | null
}
export interface ConflictView { version: string; segments: ConflictSegment[] }
export interface OperationPlan {
  version: string
  root: string; branch: string | null; head: string | null; changes: Change[]
  ready: boolean; include: string[]; partial: { path: string; patch: string; lines: number[] }[]; save_branch: string | null
}
export type OperationOutcome = { kind: 'completed' | 'conflicts' | 'name_branch' | 'discard_changed' }
  | { kind: 'discarded_with_submodules'; paths: string[] }
  | { kind: 'organize'; paths: string[]; reason: string; target: string | null }

export type EditBranchAction = {
  kind: 'edit_branch'
  branch: string
  name: string
  tracking?: { expected: string | null; upstream: string | null }
}

export type Action =
  | ({ kind: 'commit'; amend: boolean; include: string[]; planned_lines?: { path: string; patch: string; lines: number[] }[]; expected?: HistoryTarget } & Draft)
  | ({ kind: 'commit_new_branch'; name: string; head: string | null; branch: string | null; version: string; include: string[]; planned_lines: { path: string; patch: string; lines: number[] }[] } & Draft)
  | { kind: 'move_after_branch_commit'; name: string; head: string | null; branch: string | null }
  | { kind: 'undo'; expected: HistoryTarget }
  | ({ kind: 'reword'; oid: string; expected: HistoryTarget } & Draft)
  | { kind: 'fetch' | 'abort' }
  | { kind: 'continue'; expected_changes?: string }
  | { kind: 'continue_push'; expected_changes: string; pending: PushAfterPull; skip?: boolean }
  | { kind: 'skip'; operation: string; expected_changes?: string }
  | { kind: 'quit'; operation: string }
  | { kind: 'reset_tracking'; root: string; directory?: string }
  | { kind: 'ignore_path'; root: string; path: string }
  | { kind: 'revert' | 'cherry_pick'; oid: string; parent: number | null }
  | { kind: 'revert_through'; oid: string; expected: HistoryTarget }
  | ({ kind: 'squash'; commits: string[]; expected: HistoryTarget } & Draft)
  | { kind: 'move'; selection: Selection; create_tracking: boolean }
  | { kind: 'merge'; source: Selection; target: string; mode: MergeMode }
  | { kind: 'create_branch'; name: string; start: Selection | null }
  | EditBranchAction
  | { kind: 'delete_branch'; branch: string; preview: string }
  | { kind: 'add_worktree'; path: string; branch: string; create: boolean; source?: string; open_in_new_window?: boolean }
  | { kind: 'remove_worktree'; path: string }
  | { kind: 'discard_all'; head: string | null; branch: string | null; expected_changes: string; directory?: string; path?: string }
  | { kind: 'stage_all_changes'; files: Change[]; head: string | null; unstage: boolean }
  | { kind: 'stage_files'; paths: string[]; staged: boolean; directory?: string }
  | { kind: 'stage'; path: string; staged: boolean; patch: string | null; lines: number[] }
  | { kind: 'pull'; remote: string; reference: string }
  | { kind: 'push'; remote: string; reference: string; publish: boolean; submodule_plan?: SubmodulePushPlan }
  | { kind: 'choose_conflict'; path: string; version: string; block: number; side: ConflictSide }
  | { kind: 'resolve'; path: string; expected: string; block: number; side: 'current' | 'incoming' | 'both' }
  | { kind: 'conflict_file'; file: Change; head: string | null; action: ConflictFileAction; expected_changes?: string }
  | { kind: 'accept_all_conflicts'; head: string | null; expected_changes: string; incoming: boolean; directory?: string }
  | { kind: 'reopen_conflict'; path: string; head: string | null }

/** How a merge records the source history on the target branch. */
export type MergeMode = 'merge' | 'squash' | 'rebase'
/** A merge run locally, or a pull request opened on GitHub. */
export type MergeMethod = MergeMode | 'pull_request'

export type RunAction = (action: Action, onError?: (error: string) => void) => Promise<boolean>

export const openedWorktrees = () => invoke<string[]>('opened_worktrees')
export const recentWorktrees = () => invoke<string[]>('recent_worktrees')
export const openWorktree = (path: string, newWindow: boolean, showChanges = false) =>
  invoke<boolean>('open_worktree', { path, newWindow, showChanges })

export const snapshot = () => invoke<Snapshot | null>('snapshot')
export const history = (tip: string | null, offset: number, search: Search | null) =>
  invoke<{ commits: Commit[]; next: number | null }>('history', { tip, offset, search })
export const graphTopology = (tips: string[]) => invoke<ArrayBuffer>('graph_topology', { tips })
export const otherWorktreeChanges = (root: string) => invoke<WorktreeChanges[]>('other_worktree_changes', { root })
export const graphLabels = (oids: string[]) => invoke<GraphLabel[]>('graph_labels', { oids })
export const branchDeletionPreview = (reference: string) =>
  invoke<BranchDeletionPreview>('branch_deletion_preview', { reference })
export const unpushedCommits = (tip: string) => invoke<string[]>('unpushed_commits', { tip })
export const unpushedCount = (tip: string) => invoke<number>('unpushed_count', { tip })
export const otherUnpushedCount = (head: string | null) =>
  invoke<number>('other_unpushed_count', { head })
export const openHistorySearch = (right: number, top: number, search: Search) =>
  invoke<void>('open_history_search', { right, top, search })
export const closeHistorySearch = () => invoke<void>('close_history_search')
export const updateHistorySearch = (search: Search) => invoke<void>('update_history_search', { search })
export const githubAccount = () => invoke<GithubAccount>('github_account')
export const openWebLink = (url: string) => invoke<void>('open_web_link', { url })
export const communicationEnabled = () => invoke<boolean>('communication_enabled')
export const publishGithub = (name: string, login: string, isPrivate: boolean, expected: HistoryTarget) =>
  invoke<string>('publish_github', { name, login, private: isPrivate, expected })
export const commit = (oid: string) => invoke<Commit>('commit_info', { oid })
export const checkHistoryRewrite = (oid: string) => invoke<void>('check_history_rewrite', { oid })
export const squashCandidates = (expected: HistoryTarget) => invoke<string[]>('squash_candidates', { expected })
export const squashMessages = (expected: HistoryTarget, commits: string[]) =>
  invoke<Draft[]>('squash_messages', { expected, commits })
export const files = (source: DiffSource) => invoke<FileDiff[]>('diff_files', { source })
export const diff = (source: DiffSource, file: FileDiff) =>
  invoke<string>('diff_text', { source, path: file.path, oldPath: file.oldPath })
export const diffContext = (source: DiffSource | null, path: string, missing: boolean) =>
  invoke<string | null>('diff_context', { source, path, missing })
/** One side of a file change as raw bytes, or null when the file does not exist there. */
export const fileVersion = (source: DiffSource | null, path: string, after: boolean) =>
  invoke<ArrayBuffer | number[]>('file_version', { source, path, after }).then(data => {
    const bytes = new Uint8Array(data)
    return bytes[0] ? bytes.subarray(1) : null
  })
/** Reads either side of a change; a renamed file is read at its old path before the change. */
export const fileVersions = (source: DiffSource | null, path: string, oldPath: string | null) =>
  (after: boolean) => fileVersion(source, after ? path : oldPath ?? path, after)
export interface SubmodulePushPlan {
  root: string
  head: string
  branch: string
  reference: string
  parentDestination: string
  parentRemoteVersion: string
  entries: { path: string; remote: string; reference: string; commit: string; destination: string; remoteVersion: string }[]
}
export const planSubmodulePush = (remote: string, reference: string) =>
  invoke<SubmodulePushPlan | null>('plan_submodule_push', { remote, reference })

export const operation = (action: Action, plan?: OperationPlan, onProgress?: (percent: number) => void) => invoke<{
  outcome: OperationOutcome; saved: string | null; draft: Draft | null; worktree: string | null; notice: string | null
  push_after_pull: PushAfterPull | null
}>('operation', { action, plan, progress: onProgress && new Channel(onProgress) })
export const cancel = () => invoke<void>('cancel')
export const copyClipboard = (text: string | null) => invoke<void>('copy_clipboard', { text })
export const benchmarkReady = (milestone: 'changes' | 'graph') => invoke<void>('benchmark_ready', { milestone })
export const conflictView = (path: string) => invoke<ConflictView | null>('conflict_view', { path })
export const conflictPatch = (path: string) => invoke<string>('conflict_patch', { path })
export const pickFolder = (start: string | null) => invoke<string | null>('pick_folder', { start })
export const openWorkspace = (path: string, mode: 'open' | 'clone' | 'init', remote?: string, recursive = false) =>
  invoke<void>('open_workspace', { path, mode, remote, recursive })
export const workspaceNeedsInit = (path: string) => invoke<boolean>('workspace_needs_init', { path })
export const external = (kind: 'repo' | 'pr' | 'pull_request' | 'branch' | 'commit' | 'editor' | 'reveal', argument?: string) =>
  invoke<void>('open_external', { kind, argument })
/** Open GitHub's page for a pull request from `head` into `base` (branch references). */
export const openPullRequest = (base: string, head: string) => external('pull_request', base + '\n' + head)

export const shortRef = (reference: string | null) => reference?.replace(/^refs\/(heads|remotes)\//, '') ?? ''
export const basename = (path: string) => path.split(/[/\\]/).filter(Boolean).at(-1) ?? path
export const shortOid = (oid: string) => oid.slice(0, 8)

export const selectionLabel = (selection: Selection) =>
  selection.kind === 'branch' ? shortRef(selection.reference) : shortOid(selection.oid)

export const githubPullRequestPage = <T>(root: string, page: PullPageRequest, cursor: string | null) =>
  invoke<PullPage<T> | null>('github_pull_request_page', { root, page, cursor })

export const githubPullRequestDetails = (root: string, number: number) =>
  invoke<PullDetails | null>('github_pull_request_page', { root, page: { kind: 'details', number }, cursor: null })
