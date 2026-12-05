use crate::{
    git::{decode, pathname, Git, Result},
    model::*,
    parse,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

mod commit_message;
pub use commit_message::CommitMessageInput;

pub const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an <%ae>%x00%aI%x00%s%x00%b";
const DIFF_FLAGS: &[&str] = &[
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--submodule=short",
    "-M",
];

#[derive(Clone, Debug)]
pub struct Repository {
    pub root: PathBuf,
    pub common: PathBuf,
    pub git_dir: PathBuf,
    pub git: Git,
}

impl Repository {
    pub fn open(path: &Path) -> Result<Self> {
        let git = Git::new(path);
        // One process answers all three; paths containing line breaks use the separate queries below.
        let combined = git.text(&[
            "rev-parse",
            "--show-toplevel",
            "--path-format=absolute",
            "--git-common-dir",
            "--absolute-git-dir",
        ])?;
        if let [root, common, git_dir] = combined.lines().collect::<Vec<_>>()[..] {
            let root = canonical(Path::new(root))?;
            return Ok(Self {
                git: Git::new(&root),
                root,
                common: canonical(Path::new(common))?,
                git_dir: canonical(Path::new(git_dir))?,
            });
        }
        let root = canonical(Path::new(&git.text(&["rev-parse", "--show-toplevel"])?))?;
        let git = Git::new(&root);
        let common = canonical(Path::new(&git.text(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ])?))?;
        let git_dir = canonical(Path::new(&git.text(&["rev-parse", "--absolute-git-dir"])?))?;
        Ok(Self {
            root,
            common,
            git_dir,
            git,
        })
    }

    pub fn status(&self) -> Result<Vec<FileChange>> {
        Ok(parse::changes(&self.status_bytes()?))
    }

    pub fn checkout_changes(&self) -> Result<Vec<FileChange>> {
        Ok(self.status()?.into_iter().filter_map(|mut file| {
            if file.submodule && !file.conflict && file.unstaged == 'M' {
                file.unstaged = '.';
                return (file.staged != '.').then_some(file);
            }
            Some(file)
        }).collect())
    }

    /// Status limited to the given paths, so checking one file does not scan the whole worktree.
    pub(crate) fn status_of(&self, paths: &[&str]) -> Result<Vec<FileChange>> {
        let mut args = vec!["status", "--porcelain=v2", "-z", "--untracked-files=all", "--"];
        args.extend(paths);
        Ok(parse::changes(&self.git.read(&args)?))
    }

    fn status_bytes(&self) -> Result<Vec<u8>> {
        self.git.read(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
        ])
    }

    pub fn versioned_changes(&self) -> Result<(Vec<FileChange>, String)> {
        let raw = self.status_bytes()?;
        let changes = parse::changes(&raw);
        let mut hash = DefaultHasher::new();
        self.root.hash(&mut hash);
        raw.hash(&mut hash); // Stage object IDs and modes are in porcelain v2.
        if let Some((marker, operation)) = self.operation_marker() {
            let step = match marker {
                "rebase-merge" => "rebase-merge/msgnum",
                "rebase-apply" | "rebase-apply/applying" => "rebase-apply/next",
                other => other,
            };
            operation.hash(&mut hash);
            fs::read(self.git_dir.join(step)).ok().hash(&mut hash);
        }
        for file in &changes {
            let metadata = fs::symlink_metadata(self.root.join(&file.path)).ok();
            metadata.as_ref().map(|m| (m.len(), m.modified().ok())).hash(&mut hash);
            #[cfg(unix)]
            if let Some(m) = metadata {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()).hash(&mut hash);
            }
        }
        Ok((changes, format!("{:016x}", hash.finish())))
    }

    pub fn head(&self) -> Option<String> {
        self.git.text(&["rev-parse", "--verify", "HEAD"]).ok()
    }

    pub fn branch(&self) -> Option<String> {
        self.git.text(&["symbolic-ref", "--quiet", "HEAD"]).ok()
    }

    pub fn branches(&self) -> Result<Vec<Branch>> {
        Ok(self.branch_refs()?.branches)
    }

    pub fn branch_refs(&self) -> Result<BranchRefs> {
        self.read_branch_refs(None)
    }

    pub(crate) fn read_branch_refs(&self, contains: Option<&str>) -> Result<BranchRefs> {
        let mut args = vec!["for-each-ref", "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(symref)"];
        if let Some(commit) = contains {
            args.extend(["--contains", commit]);
        }
        args.extend(["refs/heads", "refs/remotes"]);
        Ok(parse::branch_refs(&self.git.text(&args)?))
    }

    fn default_branch_tips(&self, refs: &BranchRefs, remotes: &[String]) -> Option<DefaultBranchTips> {
        let branch = |reference: &str| refs.branches.iter().find(|branch| branch.reference == reference);
        let tips = |name: &str, remote: Option<&Branch>| {
            let local_reference = format!("refs/heads/{name}");
            DefaultBranchTips {
                local: branch(&local_reference).map(|local| local.oid.clone()),
                remote: remote.map(|remote| remote.oid.clone()),
                local_reference,
                remote_reference: remote.map(|remote| remote.reference.clone()),
            }
        };
        let remote_prefixes: Vec<_> = remotes
            .iter()
            .filter(|name| *name == "origin")
            .chain(remotes.iter().filter(|name| *name != "origin"))
            .map(|name| format!("refs/remotes/{name}/"))
            .collect();
        for prefix in &remote_prefixes {
            let Some(reference) = refs.remote_heads.get(&format!("{prefix}HEAD")) else {
                continue;
            };
            let Some(name) = reference.strip_prefix(prefix) else {
                continue;
            };
            if let Some(remote) = branch(reference) {
                return Some(tips(name, Some(remote)));
            }
        }

        if refs.branches.is_empty() {
            return None;
        }
        // Without a remote HEAD, try the conventional names on the remotes before using a local tip.
        let configured = self.git.text(&["config", "--get", "init.defaultBranch"]).ok();
        let names = configured.as_deref().into_iter().chain(["main", "master"]);
        for name in names.clone() {
            if let Some(remote) = remote_prefixes
                .iter()
                .find_map(|prefix| branch(&format!("{prefix}{name}")))
            {
                return Some(tips(name, Some(remote)));
            }
        }
        for name in names {
            let candidate = tips(name, None);
            if candidate.local.is_some() {
                return Some(candidate);
            }
        }
        if let [branch] = refs.branches.as_slice() {
            if !branch.remote {
                return Some(DefaultBranchTips {
                    local: Some(branch.oid.clone()),
                    remote: None,
                    local_reference: branch.reference.clone(),
                    remote_reference: None,
                });
            }
        }
        None
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        Ok(parse::worktrees(&self.git.read(&[
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])?))
    }

    pub fn other_worktree_changes(&self) -> Result<Vec<WorktreeChanges>> {
        let trees: Vec<_> = self.worktrees()?.into_iter().filter(|tree| {
            Path::new(&tree.path) != self.root && !tree.bare && !tree.prunable
        }).collect();
        // Each worktree is scanned independently, so run them at the same time, a few at once.
        let summaries = std::sync::Mutex::new(Vec::new());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = trees.len().min(4);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(tree) = trees.get(index) else { break };
                    if let Some(summary) = self.worktree_changes(tree) {
                        summaries.lock().unwrap().push((index, summary));
                    }
                });
            }
        });
        let mut summaries = summaries.into_inner().unwrap();
        summaries.sort_unstable_by_key(|(index, _)| *index);
        Ok(summaries.into_iter().map(|(_, summary)| summary).collect())
    }

    fn worktree_changes(&self, tree: &Worktree) -> Option<WorktreeChanges> {
        let path = Path::new(&tree.path);
        let repo = Self::open(path).ok()?;
        if repo.root == self.root || repo.root != path || repo.common != self.common {
            return None;
        }
        let changes = repo.status().ok()?;
        let operation = repo.operation();
        let merging = operation == Some("merge");
        if changes.is_empty() && !merging {
            return None;
        }
        Some(WorktreeChanges {
            path: tree.path.clone(),
            branch: tree.branch.clone(),
            head: tree.head.clone(),
            count: changes.len(),
            conflicts: changes.iter().filter(|file| file.conflict).count(),
            merging,
            merge_heads: repo.merge_heads(operation),
        })
    }

    pub fn remotes(&self) -> Result<Vec<String>> {
        Ok(self
            .git
            .text(&["remote"])?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn operation(&self) -> Option<&'static str> {
        self.operation_marker().map(|(_, name)| name)
    }

    pub(crate) fn operation_marker(&self) -> Option<(&'static str, &'static str)> {
        [
            ("rebase-apply/applying", "am"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("gitrin-stash-apply", "stash"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ]
        .into_iter()
        .find(|(path, _)| self.git_dir.join(path).exists())
    }

    pub(crate) fn resolve_undo(&self, path: Option<&str>) -> Result<Vec<u8>> {
        let mut args = vec!["ls-files", "--resolve-undo", "-z", "--"];
        args.extend(path);
        self.git.read(&args)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.snapshot_with_branch_refs(self.branch_refs()?)
    }

    pub fn snapshot_with_branch_refs(&self, refs: BranchRefs) -> Result<Snapshot> {
        let (left, right) = self
            .git
            .text(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])
            .ok()
            .and_then(|text| {
                let (left, right) = text.split_once('\t')?;
                Some((left.parse().ok(), right.parse().ok()))
            })
            .unwrap_or_default();
        let remotes = self.remotes()?;
        let default_branch_tips = self.default_branch_tips(&refs, &remotes);
        let operation = self.operation();
        let (changes, change_version) = self.versioned_changes()?;
        let head = self.head();
        let head_changes = self.cached_head_changes(head.as_deref(), &changes, &change_version)?;
        let resolved_conflicts = if operation.is_some() || changes.iter().any(|file| file.conflict) {
            let unresolved: BTreeSet<_> = changes.iter()
                .filter(|file| file.conflict)
                .map(|file| file.path.as_str())
                .collect();
            decode(&self.resolve_undo(None)?)
                .split('\0')
                .filter_map(|record| record.split_once('\t').map(|(_, path)| path))
                .filter(|path| !unresolved.contains(path))
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
                .into_iter().collect()
        } else {
            Vec::new()
        };
        let merge_heads = self.merge_heads(operation);
        Ok(Snapshot {
            root: pathname(&self.root)?.into(),
            repository: pathname(&self.common)?.into(),
            branch: self.branch(),
            head,
            changes,
            head_changes,
            change_version,
            branches: refs.branches,
            default_branch_tips,
            worktrees: self.worktrees()?,
            remotes,
            operation: operation.map(str::to_owned),
            merge_heads,
            rebase: self.rebase_state(operation),
            resolved_conflicts,
            ahead: left,
            behind: right,
        })
    }

    /// Refreshes after unrelated file events see the same status, so reuse the HEAD comparison,
    /// which can copy the index and run rename detection over every untracked file.
    fn cached_head_changes(
        &self,
        head: Option<&str>,
        changes: &[FileChange],
        change_version: &str,
    ) -> Result<BTreeMap<String, char>> {
        type Entry = ((PathBuf, Option<String>, String), BTreeMap<String, char>);
        static CACHE: std::sync::Mutex<Vec<Entry>> = std::sync::Mutex::new(Vec::new());
        let key = (self.root.clone(), head.map(str::to_owned), change_version.to_owned());
        if !self.git.uses_custom_index() {
            let mut cache = CACHE.lock().unwrap();
            if let Some(position) = cache.iter().position(|(cached, _)| *cached == key) {
                let entry = cache.remove(position);
                let result = entry.1.clone();
                cache.push(entry);
                return Ok(result);
            }
        } else {
            return self.head_changes(head, changes);
        }
        let result = self.head_changes(head, changes)?;
        let mut cache = CACHE.lock().unwrap();
        cache.retain(|(cached, _)| cached.0 != key.0);
        cache.push((key, result.clone()));
        if cache.len() > 16 {
            cache.remove(0);
        }
        Ok(result)
    }

    fn head_changes(
        &self,
        head: Option<&str>,
        changes: &[FileChange],
    ) -> Result<BTreeMap<String, char>> {
        let Some(head) = head else {
            return Ok(changes.iter().filter(|file| file.unstaged != 'D')
                .map(|file| (file.path.clone(), 'A')).collect());
        };
        if changes.is_empty() {
            return Ok(BTreeMap::new());
        }

        let diff = |git: &Git| {
            git.read(&["diff", "--name-status", "-z", "--no-relative", "-M", head, "--"])
                .map(|output| parse::diff_files(&output))
        };
        let mut files = diff(&self.git)?;
        let untracked = changes.iter().filter(|file| file.unstaged == '?');
        let removed_from_index: BTreeSet<_> = changes.iter().filter_map(|file| match file.staged {
            'D' => Some(file.path.as_str()),
            'R' => file.old_path.as_deref(),
            _ => None,
        }).collect();
        let recreated: BTreeSet<_> = removed_from_index.into_iter()
            .filter(|path| self.root.join(path).symlink_metadata().is_ok())
            .collect();
        let rename_candidates = files.iter().any(|file| matches!(file.kind, 'D' | 'R'));
        let new_paths = untracked.clone().map(|file| file.path.as_str())
            .filter(|path| rename_candidates && !path.ends_with('/')
                && !recreated.contains(path) && check_path(path).is_ok());
        let new_paths = nul_paths(new_paths);

        // Let Git see untracked rename destinations and paths recreated after an indexed removal.
        // The real index and worktree are never changed by this comparison.
        if !recreated.is_empty() || !new_paths.is_empty() {
            let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
            let index = temp.path().join("index");
            match fs::copy(self.git_dir.join("index"), &index) {
                Ok(_) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.to_string()),
            }
            let git = self.git.with_index(&index);
            let pathspec = ["--pathspec-from-file=-", "--pathspec-file-nul"];
            if !recreated.is_empty() {
                let mut args = vec!["-c", "core.splitIndex=false", "reset", "--quiet", head];
                args.extend(pathspec);
                git.input(&args, &nul_paths(recreated.iter().copied()))?;
            }
            if !new_paths.is_empty() {
                let mut args = vec!["-c", "core.splitIndex=false", "add", "--intent-to-add"];
                args.extend(pathspec);
                git.input(&args, &new_paths)?;
            }
            files = diff(&git)?;
        }

        let mut result = BTreeMap::new();
        for file in files {
            if file.kind == 'R' {
                if let Some(old_path) = file.old_path {
                    result.insert(old_path, 'R');
                }
            }
            result.insert(file.path, file.kind);
        }
        for file in untracked.filter(|file| !recreated.contains(file.path.as_str())) {
            result.entry(file.path.clone()).or_insert('A');
        }
        Ok(result)
    }

    pub fn oid(&self, oid: &str) -> Result<String> {
        check_oid(oid)?;
        self.git.text(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{oid}^{{commit}}"),
        ])
    }

    pub fn resolve(&self, selection: &Selection) -> Result<String> {
        match selection {
            Selection::Commit { oid } => self.oid(oid),
            Selection::Branch { reference } => Ok(self.find_branch(reference)?.oid),
        }
    }

    pub fn find_branch(&self, reference: &str) -> Result<Branch> {
        self.branches()?
            .into_iter()
            .find(|branch| branch.reference == reference)
            .ok_or_else(|| "ブランチが移動または削除されました".into())
    }

    pub fn commit(&self, oid: &str) -> Result<Commit> {
        let oid = self.oid(oid)?;
        parse::commits(
            &self
                .git
                .read(&["log", "-z", "-1", LOG_FORMAT, &oid, "--"])?,
        )
        .into_iter()
        .next()
        .ok_or_else(|| "コミットが見つかりません".into())
    }

    pub fn graph_topology(&self, tips: &[String]) -> Result<Vec<u8>> {
        for tip in tips {
            check_oid(tip)?;
        }
        if tips.is_empty() {
            return Ok(Vec::new());
        }
        let mut roots = tips.to_vec();
        roots.sort_unstable();
        roots.dedup();
        self.git.graph_topology(&roots)
    }

    pub fn branch_deletion_preview(&self, reference: &str) -> Result<BranchDeletionPreview> {
        let branches = self.branches()?;
        let branch = branches
            .iter()
            .find(|branch| branch.reference == reference && !branch.remote)
            .ok_or("ローカルブランチが見つかりません")?;
        if self.worktrees()?.iter().any(|tree| tree.branch.as_deref() == Some(reference)) {
            return Err("ワークツリーで使用中のブランチは削除できません".into());
        }

        let head = self.head();
        let upstream = branch.upstream.as_ref().and_then(|upstream| {
            let commit = format!("{upstream}^{{commit}}");
            self.git.text(&["rev-parse", "--verify", "--quiet", &commit]).ok()
        });
        let baseline = upstream.as_deref().or(head.as_deref());
        let force = if let Some(base) = baseline {
            self.git.text(&["branch", "--merged", base, "--format=%(refname)", "--", &branch.name])? != reference
        } else {
            true
        };

        // Use the same roots as Graph, while excluding only the branch being removed.
        let retained: BTreeSet<_> = branches.iter()
            .filter(|other| other.reference != reference)
            .map(|other| other.oid.clone())
            .chain(head)
            .chain(self.merge_heads(self.operation()))
            .collect();
        let mut removed = Vec::new();
        if !retained.contains(&branch.oid) {
            let roots = std::iter::once(branch.oid.clone())
                .chain(retained.into_iter().map(|oid| format!("^{oid}")))
                .collect::<Vec<_>>();
            let bytes = self.git.graph_topology(&roots)?;
            removed.extend(decode(&bytes).lines()
                .filter_map(|line| line.split_ascii_whitespace().next())
                .map(str::to_owned));
            removed.sort_unstable();
        }
        let mut version = DefaultHasher::new();
        (&self.root, reference, &branch.oid, &removed, force).hash(&mut version);
        Ok(BranchDeletionPreview {
            tip: branch.oid.clone(),
            removed,
            force,
            version: format!("{:016x}", version.finish()),
        })
    }

    pub(crate) fn merge_heads(&self, operation: Option<&str>) -> Vec<String> {
        if operation != Some("merge") {
            return Vec::new();
        }
        std::fs::read_to_string(self.git_dir.join("MERGE_HEAD"))
            .unwrap_or_default()
            .lines()
            .filter(|oid| check_oid(oid).is_ok())
            .map(str::to_owned)
            .collect()
    }

    pub(crate) fn rebase_state(&self, operation: Option<&str>) -> Option<RebaseState> {
        if operation != Some("rebase") {
            return None;
        }
        let dir = self.git_dir.join("rebase-merge");
        let read = |name| fs::read_to_string(dir.join(name)).ok().map(|value| value.trim_end().to_owned());
        let branch = read("head-name")?;
        let head = read("orig-head")?;
        let onto = read("onto")?;
        if !branch.starts_with("refs/heads/") || check_oid(&head).is_err() || check_oid(&onto).is_err() {
            return None;
        }
        Some(RebaseState { target: HistoryTarget { branch, head }, onto })
    }

    pub fn graph_labels(&self, oids: &[String]) -> Result<Vec<GraphLabel>> {
        if oids.is_empty() {
            return Ok(Vec::new());
        }
        if oids.len() > 180 {
            return Err("グラフの表示範囲が大きすぎます".into());
        }
        for oid in oids {
            check_oid(oid)?;
        }
        let mut args = vec![
            "log", "-z", "--no-walk=unsorted", "--format=%H%x00%an <%ae>%x00%s",
        ];
        args.extend(oids.iter().map(String::as_str));
        args.push("--");
        let output = self.git.read(&args)?;
        let fields: Vec<_> = output.split(|byte| *byte == 0).collect();
        Ok(fields
            .as_chunks::<3>()
            .0
            .iter()
            .map(|row| GraphLabel {
                oid: decode(row[0]),
                author: decode(row[1]),
                title: decode(row[2]),
            })
            .collect())
    }

    pub fn unpushed_commits(&self, tip: &str) -> Result<Vec<String>> {
        let tip = self.oid(tip)?;
        Ok(self
            .git
            .text(&["rev-list", &tip, "--not", "--remotes", "--"])?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn unpushed_count(&self, tip: &str) -> Result<usize> {
        let tip = self.oid(tip)?;
        self.count_unpushed(&[&tip], None)
    }

    pub fn other_unpushed_count(&self, head: Option<&str>) -> Result<usize> {
        if let Some(head) = head {
            check_oid(head)?;
        }
        self.count_unpushed(&["--branches"], head)
    }

    fn count_unpushed(&self, tips: &[&str], exclude: Option<&str>) -> Result<usize> {
        let mut args = vec!["rev-list", "--count"];
        args.extend_from_slice(tips);
        args.extend(["--not", "--remotes"]);
        args.extend(exclude);
        args.push("--");
        self.git
            .text(&args)?
            .parse()
            .map_err(|_| "未 Push のコミット数を取得できません".into())
    }

    pub fn history(
        &self,
        tip: Option<&str>,
        offset: usize,
        count: usize,
        search: Option<&Search>,
    ) -> Result<HistoryPage> {
        let tip = tip.map(|tip| self.oid(tip)).transpose()?;
        let count = count.clamp(1, 300);
        let limit = format!("--max-count={}", count + 1);
        let skip = format!("--skip={offset}");
        let mut args = vec!["log", "-z", "--topo-order", LOG_FORMAT, &limit, &skip];
        let detached;
        if let Some(tip) = &tip {
            args.push(tip);
        } else {
            args.extend(["--branches", "--remotes"]);
            detached = self.head().filter(|_| self.branch().is_none());
            if let Some(oid) = &detached {
                args.push(oid);
            }
            if detached.is_none() && self.head().is_none() && self.branches()?.is_empty() {
                return Ok(HistoryPage {
                    commits: vec![],
                    next: None,
                });
            }
        }
        let results = match search {
            Some(Search::Text { query }) if !query.trim().is_empty() => {
                // Scan in topological order so all fields share one result order.
                return self.search_text(&args, query, count, offset);
            }
            Some(Search::Path { query }) if !query.is_empty() => {
                check_path(query)?;
                args.extend(["--full-history", "--", query]);
                self.git.read(&args)?
            }
            _ => {
                args.push("--");
                self.git.read(&args)?
            }
        };
        Ok(page(parse::commits(&results), count, offset))
    }

    fn search_text(
        &self,
        args: &[&str],
        query: &str,
        count: usize,
        offset: usize,
    ) -> Result<HistoryPage> {
        let query = query.to_lowercase();
        let mut matches = Vec::new();
        let mut skipped = 0;
        let mut scan = args.to_vec();
        scan.drain(4..6);
        scan.push("--");
        self.git.scan_records(&scan, |record| {
            if let Some(commit) = parse::commits(record).pop() {
                if [&commit.title, &commit.body, &commit.author, &commit.oid]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&query))
                {
                    if skipped < offset {
                        skipped += 1;
                    } else {
                        matches.push(commit);
                    }
                }
            }
            matches.len() <= count
        })?;
        Ok(page(matches, count, offset))
    }

    pub fn files(&self, source: &DiffSource) -> Result<Vec<DiffFile>> {
        let ends = self.endpoints(source)?;
        let mut args = vec!["diff", "--name-status", "-z", "-M"];
        args.extend(ends.iter().map(String::as_str));
        args.push("--");
        Ok(parse::diff_files(&self.git.read(&args)?))
    }

    pub fn diff(&self, source: &DiffSource, path: &str, old_path: Option<&str>) -> Result<String> {
        check_path(path)?;
        if let Some(old) = old_path {
            check_path(old)?;
        }
        let untracked = matches!(source, DiffSource::Working { staged: false })
            && self
                .status_of(&[path])?
                .iter()
                .any(|file| file.path == path && file.unstaged == '?');
        let ends = self.endpoints(source)?;
        let mut args = vec!["diff"];
        args.extend(DIFF_FLAGS);
        if untracked {
            args.extend(["--no-index", "--", "/dev/null", path]);
        } else {
            args.extend(ends.iter().map(String::as_str));
            args.extend(["--", path]);
            if let Some(old) = old_path {
                args.push(old);
            }
        }
        let bytes = self.git.diff(&args, untracked)?;
        std::str::from_utf8(&bytes).map(str::to_owned).or_else(|_| {
            if matches!(source, DiffSource::Working { .. }) {
                Err("UTF-8 以外の差分です\nファイル単位で操作できます".into())
            } else {
                Ok(decode(&bytes))
            }
        })
    }

    /// The raw bytes of one side of a file change, for previewing media files.
    /// Without a source, the change runs from HEAD to the working tree.
    /// `None` means the file does not exist on that side.
    pub fn file_version(
        &self,
        source: Option<&DiffSource>,
        path: &str,
        after: bool,
    ) -> Result<Option<Vec<u8>>> {
        check_path(path)?;
        // Working sides run HEAD -> index -> working tree; staged and unstaged
        // changes each cover one step, and no source covers both.
        let (before_index, after_index) = match source {
            None => (false, false),
            Some(DiffSource::Working { staged }) => (!staged, *staged),
            Some(source) => {
                let revision = self.endpoints(source)?.swap_remove(usize::from(after));
                return self.blob(&format!("{revision}:{path}"));
            }
        };
        let revision = match (after, before_index, after_index) {
            (true, _, false) => return self.work_file(path),
            (false, false, _) => "HEAD",
            // An empty revision names the index entry, as in `:path`.
            _ => "",
        };
        self.blob(&format!("{revision}:{path}"))
    }

    fn blob(&self, object: &str) -> Result<Option<Vec<u8>>> {
        if object.contains(['\n', '\r']) {
            return Err("改行を含むパスのファイルは表示できません".into());
        }
        let header = self
            .git
            .read_input(&["cat-file", "--batch-check"], format!("{object}\n").as_bytes())?;
        let header = decode(&header);
        let mut fields = header.trim_end().rsplitn(3, ' ');
        let (Some(size), Some(kind), Some(oid)) = (fields.next(), fields.next(), fields.next()) else {
            return Ok(None);
        };
        if kind != "blob" {
            return Ok(None);
        }
        check_preview_size(size.parse().unwrap_or(u64::MAX))?;
        self.git.read(&["cat-file", "blob", oid]).map(Some)
    }

    fn work_file(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let file = self.root.join(path);
        let Ok(metadata) = fs::symlink_metadata(&file) else {
            return Ok(None);
        };
        if !metadata.is_file() {
            return Ok(None);
        }
        check_preview_size(metadata.len())?;
        fs::read(&file).map(Some).map_err(|error| error.to_string())
    }

    pub fn conflict_patch(&self, path: &str) -> Result<String> {
        check_path(path)?;
        let mut args = vec!["diff"];
        args.extend(DIFF_FLAGS);
        let entries = self.git.read(&["ls-files", "-u", "-z", "--", path])?;
        let mut sides = [None; 2];
        for entry in entries.split(|&byte| byte == 0) {
            let Some((header, _)) = std::str::from_utf8(entry).ok().and_then(|entry| entry.split_once('\t')) else {
                continue;
            };
            let mut fields = header.split_whitespace();
            let (Some(mode), Some(oid), Some(stage)) = (fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            match stage {
                "2" => sides[0] = Some((mode, oid)),
                "3" => sides[1] = Some((mode, oid)),
                _ => (),
            }
        }
        let bytes = match sides {
            [Some((before_mode, before)), Some((after_mode, after))]
                if before_mode != "160000" && after_mode != "160000" =>
            {
                args.extend([before, after, "--"]);
                self.git.read(&args)?
            }
            [Some((mode, oid)), None] | [None, Some((mode, oid))] => {
                let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
                let git = self.git.with_index(&temp.path().join("index"));
                let entry = format!("{mode} {oid}\t{path}\0");
                git.input(
                    &["-c", "core.splitIndex=false", "update-index", "-z", "--index-info"],
                    entry.as_bytes(),
                )?;
                let tree = self.git.input(&["hash-object", "-t", "tree", "--stdin"], b"")?;
                let tree = decode(&tree);
                args.extend(["--cached", tree.trim()]);
                if sides[1].is_none() {
                    args.push("-R");
                }
                args.extend(["--", path]);
                git.read(&args)?
            }
            _ => {
                args.extend(["--base", "--", path]);
                self.git.read(&args)?
            }
        };
        let patch = std::str::from_utf8(&bytes)
            .map_err(|_| "UTF-8 以外の差分です\nファイル単位で操作できます")?;
        // --base prefixes a regular patch with an unmerged-path notice.
        let patch = if let Some(unmerged) = patch.strip_prefix("* Unmerged path ") {
            unmerged.strip_prefix(path).and_then(|rest| rest.strip_prefix('\n'))
                .or_else(|| unmerged.split_once('\n').map(|(_, patch)| patch))
                .unwrap_or_default()
        } else {
            patch
        };
        Ok(patch.into())
    }

    /// The Git-side text used to fill gaps between the displayed patch hunks.
    /// In Changes, both patches use the index as their common coordinate space.
    pub fn diff_context(
        &self,
        source: Option<&DiffSource>,
        path: &str,
        missing: bool,
    ) -> Result<Option<String>> {
        check_path(path)?;
        if missing {
            return Ok(Some(String::new()));
        }
        let object = match source {
            Some(DiffSource::Working { .. }) | None => format!(":0:{path}"),
            Some(source) => {
                let ends = self.endpoints(source)?;
                format!("{}:{path}", ends[1])
            }
        };
        let kind = self.git.text(&["cat-file", "-t", &object])?;
        if kind != "blob" {
            return Ok(None);
        }
        let bytes = self.git.read(&["cat-file", "blob", &object])?;
        if bytes.contains(&0) {
            return Ok(None);
        }
        if matches!(source, None | Some(DiffSource::Working { .. })) {
            Ok(String::from_utf8(bytes).ok())
        } else {
            Ok(Some(decode(&bytes)))
        }
    }

    fn endpoints(&self, source: &DiffSource) -> Result<Vec<String>> {
        match source {
            DiffSource::Working { staged } => Ok(if *staged {
                vec!["--cached".into()]
            } else {
                vec![]
            }),
            DiffSource::Compare { before, after } => {
                Ok(vec![self.resolve(before)?, self.resolve(after)?])
            }
            DiffSource::Commit { oid, parent } => {
                let commit = self.commit(oid)?;
                let base = self.commit_base(&commit, *parent)?;
                Ok(vec![base, commit.oid])
            }
            DiffSource::HistoryRange { oldest, newest } => {
                let oldest = self.commit(oldest)?;
                Ok(vec![self.commit_base(&oldest, 0)?, self.oid(newest)?])
            }
        }
    }

    fn commit_base(&self, commit: &Commit, parent: usize) -> Result<String> {
        if commit.parents.is_empty() {
            let empty_tree = self
                .git
                .input(&["hash-object", "-t", "tree", "--stdin"], b"")?;
            Ok(decode(&empty_tree).trim().into())
        } else {
            commit
                .parents
                .get(parent)
                .cloned()
                .ok_or_else(|| "比較対象の親コミットが見つかりません".into())
        }
    }

    pub fn stashes(&self) -> Result<Vec<Stash>> {
        let output = self
            .git
            .text(&["stash", "list", "--format=%H%x00%gd%x00%gs"])?;
        Ok(output
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(3, '\0');
                let oid = fields.next()?.into();
                let selector = fields.next()?.into();
                let subject = fields.next()?;
                let (title, worktree) = subject
                    .rsplit_once(" [Gitrin:")
                    .and_then(|(title, path)| {
                        let path = path.strip_suffix(']')?;
                        let bytes = (0..path.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(path.get(i..i + 2)?, 16).ok())
                            .collect::<Option<Vec<_>>>()?;
                        Some((title, String::from_utf8(bytes).ok()))
                    })
                    .unwrap_or((subject, None));
                Some(Stash {
                    oid,
                    selector,
                    title: title.into(),
                    worktree,
                })
            })
            .collect())
    }
}

pub(crate) fn nul_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    paths.into_iter().flat_map(|path| path.bytes().chain([0])).collect()
}

pub fn canonical(path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("フォルダを開けません\n{}\n{error}", path.display()))?;
    #[cfg(windows)]
    {
        let name = pathname(&path)?;
        if let Some(unc) = name.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{unc}")));
        }
        if let Some(drive) = name.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(drive));
        }
    }
    Ok(path)
}

/// Larger media files are not loaded into the WebView for a preview.
pub const PREVIEW_LIMIT: u64 = 256 * 1024 * 1024;

fn check_preview_size(size: u64) -> Result<()> {
    if size > PREVIEW_LIMIT {
        return Err(format!("{} MB を超えるファイルはプレビューできません", PREVIEW_LIMIT >> 20));
    }
    Ok(())
}

pub fn check_path(path: &str) -> Result<()> {
    use std::path::Component;
    if path.is_empty()
        || path.contains(['\0', '\u{fffd}'])
        || Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("リポジトリ内のパスを指定してください".into());
    }
    Ok(())
}

pub fn check_oid(oid: &str) -> Result<()> {
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("完全なコミット ID が必要です".into());
    }
    Ok(())
}

fn page(mut commits: Vec<Commit>, count: usize, offset: usize) -> HistoryPage {
    let next = (commits.len() > count).then_some(offset + count);
    commits.truncate(count);
    HistoryPage { commits, next }
}
