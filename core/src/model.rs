use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub staged: char,
    pub unstaged: char,
    pub conflict: bool,
    #[serde(default)]
    pub conflict_stages: u8,
    pub submodule: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: char,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub reference: String,
    pub oid: String,
    pub remote: bool,
    pub upstream: Option<String>,
    pub upstream_remote: Option<String>,
    pub upstream_ref: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BranchRefs {
    pub(crate) branches: Vec<Branch>,
    pub(crate) remote_heads: std::collections::HashMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DefaultBranchTips {
    pub local: Option<String>,
    pub remote: Option<String>,
    #[serde(rename = "localReference")]
    pub local_reference: String,
    #[serde(rename = "remoteReference")]
    pub remote_reference: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub locked: bool,
    pub bare: bool,
    pub prunable: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeChanges {
    pub path: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub count: usize,
    pub conflicts: usize,
    pub merging: bool,
    pub merge_heads: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub root: String,
    pub repository: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub changes: Vec<FileChange>,
    #[serde(rename = "headChanges")]
    pub head_changes: BTreeMap<String, char>,
    #[serde(rename = "changeVersion")]
    pub change_version: String,
    pub branches: Vec<Branch>,
    #[serde(rename = "defaultBranchTips")]
    pub default_branch_tips: Option<DefaultBranchTips>,
    pub worktrees: Vec<Worktree>,
    pub remotes: Vec<String>,
    pub operation: Option<String>,
    #[serde(rename = "mergeHeads")]
    pub merge_heads: Vec<String>,
    pub rebase: Option<RebaseState>,
    #[serde(rename = "resolvedConflicts")]
    pub resolved_conflicts: Vec<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Commit {
    pub oid: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct GraphLabel {
    pub oid: String,
    pub author: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryPage {
    pub commits: Vec<Commit>,
    pub next: Option<usize>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Selection {
    Commit { oid: String },
    Branch { reference: String },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiffSource {
    Working { staged: bool },
    Commit { oid: String, parent: usize },
    HistoryRange { oldest: String, newest: String },
    Compare { before: Selection, after: Selection },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Search {
    Text { query: String },
    Path { query: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Stash {
    pub oid: String,
    pub selector: String,
    pub title: String,
    pub worktree: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Draft {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HistoryTarget {
    pub branch: String,
    pub head: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct RebaseState {
    pub target: HistoryTarget,
    pub onto: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSide {
    Current,
    Incoming,
    Both,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictFileAction {
    ResolveCurrentContents,
    AcceptCurrent,
    AcceptIncoming,
    Current,
    Incoming,
    Delete,
    Recreate,
    Unstage,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PlannedLines {
    pub path: String,
    pub patch: String,
    pub lines: Vec<usize>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BranchTrackingEdit {
    pub expected: Option<String>,
    pub upstream: Option<String>,
}

/// How a merge brings the source history into the target branch.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
    /// Record a merge commit, or fast-forward when Git does by default.
    #[default]
    Merge,
    /// Apply all source changes as one new commit on the target.
    Squash,
    /// Replay the source commits on top of the target without a merge commit.
    Rebase,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Commit {
        title: String,
        body: String,
        amend: bool,
        #[serde(default)]
        include: Vec<String>,
        #[serde(default)]
        planned_lines: Vec<PlannedLines>,
        #[serde(default)]
        expected: Option<HistoryTarget>,
    },
    CommitNewBranch {
        name: String,
        head: Option<String>,
        branch: Option<String>,
        version: String,
        title: String,
        body: String,
        include: Vec<String>,
        planned_lines: Vec<PlannedLines>,
    },
    MoveAfterBranchCommit {
        name: String,
        head: Option<String>,
        branch: Option<String>,
    },
    Undo {
        #[serde(default)]
        expected: Option<HistoryTarget>,
    },
    Reword {
        oid: String,
        expected: HistoryTarget,
        title: String,
        body: String,
    },
    Revert {
        oid: String,
        parent: Option<usize>,
    },
    RevertThrough {
        oid: String,
        expected: HistoryTarget,
    },
    CherryPick {
        oid: String,
        parent: Option<usize>,
    },
    Squash {
        #[serde(default)]
        expected: Option<HistoryTarget>,
        commits: Vec<String>,
        title: String,
        body: String,
    },
    Move {
        selection: Selection,
        create_tracking: bool,
    },
    Merge {
        source: Selection,
        target: String,
        #[serde(default)]
        mode: MergeMode,
    },
    CreateBranch {
        name: String,
        start: Option<Selection>,
    },
    RenameBranch {
        branch: String,
        name: String,
    },
    EditBranch {
        branch: String,
        name: String,
        tracking: Option<BranchTrackingEdit>,
    },
    DeleteBranch {
        branch: String,
        preview: String,
    },
    AddWorktree {
        path: String,
        branch: String,
        create: bool,
        source: Option<String>,
        open_in_new_window: Option<bool>,
    },
    RemoveWorktree {
        path: String,
    },
    Stage {
        path: String,
        staged: bool,
        patch: Option<String>,
        lines: Vec<usize>,
    },
    Discard {
        file: FileChange,
        head: Option<String>,
    },
    DiscardAll {
        head: Option<String>,
        branch: Option<String>,
        expected_changes: String,
        directory: Option<String>,
        path: Option<String>,
    },
    DiscardUnstaged {
        files: Vec<FileChange>,
        head: Option<String>,
        all: bool,
        directory: Option<String>,
    },
    StageFiles {
        paths: Vec<String>,
        staged: bool,
        directory: Option<String>,
    },
    StageAllChanges {
        files: Vec<FileChange>,
        head: Option<String>,
        unstage: bool,
    },
    ResetTracking { root: String, directory: Option<String> },
    /// A path ending with `/` is a directory.
    IgnorePath { root: String, path: String },
    Fetch,
    Pull {
        remote: String,
        reference: String,
    },
    Push {
        remote: String,
        reference: String,
        publish: bool,
        #[serde(default)]
        submodule_plan: Option<SubmodulePushPlan>,
    },
    StashSave {
        name: String,
    },
    StashApply {
        oid: String,
    },
    StashDrop {
        oid: String,
    },
    Resolve {
        path: String,
        expected: String,
        block: usize,
        side: ConflictSide,
    },
    ChooseConflict { path: String, version: String, block: usize, side: ConflictSide },
    MarkResolved {
        path: String,
        expected_version: Option<String>,
    },
    ConflictFile {
        file: FileChange,
        expected_changes: Option<String>,
        head: Option<String>,
        action: ConflictFileAction,
    },
    AcceptAllConflicts {
        expected_changes: String,
        head: Option<String>,
        incoming: bool,
        directory: Option<String>,
    },
    ReopenConflict {
        path: String,
        head: Option<String>,
    },
    Continue { expected_changes: Option<String> },
    ContinuePush { expected_changes: String, pending: PushAfterPull, #[serde(default)] skip: bool },
    Abort,
    Skip { operation: String, expected_changes: Option<String> },
    Quit { operation: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PushAfterPull {
    pub target: HistoryTarget,
    pub integration: PullConflict,
    pub destination: PushDestination,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PullConflict {
    Merge { heads: Vec<String> },
    Rebase { onto: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PushDestination {
    pub remote: String,
    pub reference: String,
    pub publish: bool,
    pub remote_version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubmodulePushPlan {
    pub root: String,
    pub head: String,
    pub branch: String,
    pub reference: String,
    pub parent_destination: String,
    pub parent_remote_version: String,
    pub entries: Vec<SubmodulePush>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubmodulePush {
    pub path: String,
    pub remote: String,
    pub reference: String,
    pub commit: String,
    pub destination: String,
    pub remote_version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OperationPlan {
    pub version: String,
    pub root: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub changes: Vec<FileChange>,
    pub include: Vec<String>,
    pub partial: Vec<PlannedLines>,
    pub ready: bool,
    pub save_branch: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OperationOutcome {
    #[default]
    Completed,
    Conflicts,
    DiscardChanged,
    DiscardedWithSubmodules { paths: Vec<String> },
    Organize { paths: Vec<String>, reason: String, target: Option<String> },
    NameBranch,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ActionResult {
    pub outcome: OperationOutcome,
    pub saved: Option<String>,
    pub draft: Option<Draft>,
    pub worktree: Option<String>,
    pub notice: Option<String>,
    pub push_after_pull: Option<PushAfterPull>,
    #[serde(skip)]
    pub pending_message: Option<HistoryTarget>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BranchDeletionPreview {
    pub tip: String,
    pub removed: Vec<String>,
    pub force: bool,
    pub version: String,
}
