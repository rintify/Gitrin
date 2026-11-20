use crate::{
    git::{pathname, ProgressReporter, PushResult, Result},
    model::*,
    Repository,
};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::ErrorKind,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn organize(reason: &str, paths: Vec<String>, target: Option<String>) -> ActionResult {
    ActionResult {
        outcome: OperationOutcome::Organize {
            paths,
            reason: reason.into(),
            target,
        },
        ..Default::default()
    }
}

enum Preparation {
    Ready {
        action: Action,
        saved: Option<String>,
    },
    Stop(ActionResult),
}

fn autosave_label(action: &Action) -> Option<&'static str> {
    match action {
        Action::Merge { .. } => Some("マージ"),
        Action::Move { .. } => Some("ブランチ切替"),
        Action::Revert { .. } | Action::RevertThrough { .. } => Some("Revert"),
        Action::CherryPick { .. } => Some("Cherry-pick"),
        Action::StashApply { .. } => Some("Stash 適用"),
        Action::Pull { .. } => Some("Pull"),
        _ => None,
    }
}

impl Repository {
    /// Called under the shared mutation lock, including the commit and the requested operation.
    pub fn run_operation(
        &self,
        action: Action,
        plan: Option<OperationPlan>,
        cancel: &AtomicBool,
    ) -> Result<ActionResult> {
        self.run_operation_with_progress(action, plan, cancel, None)
    }

    pub fn run_operation_with_progress(
        &self,
        action: Action,
        plan: Option<OperationPlan>,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<ActionResult> {
        match action {
            Action::Push { remote, reference, publish } => {
                return self.push_with_pull(remote, reference, publish, plan, cancel, progress);
            }
            Action::ContinuePush { expected_changes, pending, skip } => {
                return self.finish_push_pull(expected_changes, pending, skip, cancel, progress);
            }
            _ => {}
        }
        let title = autosave_label(&action);
        let can_conflict = title.is_some()
            || matches!(
                action,
                Action::Continue { .. } | Action::Skip { .. } | Action::Squash { .. }
            );
        if let Action::Move {
            selection: Selection::Branch { reference },
            ..
        } = &action
        {
            if let Some(path) = self.existing_branch_worktree(reference)? {
                return Ok(ActionResult {
                    worktree: Some(path),
                    ..Default::default()
                });
            }
        }
        let destination = if let Action::Merge { target, source } = &action {
            self.resolve(source)?;
            let path = self.merge_worktree(target)?;
            if path != self.root {
                Some(Repository::open(&path)?)
            } else {
                None
            }
        } else {
            None
        };
        let target = destination.as_ref().unwrap_or(self);
        let other = destination
            .as_ref()
            .map(|r| pathname(&r.root).map(str::to_owned))
            .transpose()?;
        let (action, saved) = if let Some(title) = title {
            let (changes, version) = target.versioned_changes()?;
            if target.operation().is_some() || changes.iter().any(|f| f.conflict) {
                return Ok(organize(
                    "進行中の操作を Changes で確認してください",
                    vec![],
                    other,
                ));
            }
            if other.is_some() {
                if !changes.is_empty() {
                    return Ok(organize("マージ先に未コミットの変更があります\n対象のワークツリーで整理してください", vec![], other));
                }
                (action, None)
            } else {
                match self.prepare_operation(action, title, changes, &version, plan)? {
                    Preparation::Stop(result) => return Ok(result),
                    Preparation::Ready { action, saved } => (action, saved),
                }
            }
        } else {
            (action, None)
        };
        let finishing = matches!(
            action,
            Action::Continue { .. } | Action::Skip { .. } | Action::Quit { .. } | Action::Abort
        );
        if matches!(action, Action::Continue { .. } | Action::Squash { .. }) {
            let changes = if let Action::Continue {
                expected_changes: Some(ref expected),
            } = action
            {
                let (files, version) = self.versioned_changes()?;
                if &version != expected {
                    return Ok(organize(
                        "確認後に変更が加わりました\nChanges で確認してから続行してください",
                        vec![],
                        None,
                    ));
                }
                files
            } else {
                self.status()?
            };
            if changes.iter().any(|f| f.conflict) {
                return Ok(organize("未解決のファイルがあります", vec![], None));
            }
            if matches!(action, Action::Continue { .. })
                && matches!(self.operation(), Some("cherry-pick" | "revert"))
                && !changes.iter().any(|file| file.staged != '.')
            {
                return Ok(organize("採用結果にコミットする変更はありません\n「変更なしでスキップ」で続行できます", vec![], None));
            }
        }
        // A failed skip can leave the same conflict in place (e.g. index.lock).
        // Only a stop on another sequencer step is a new resolution request.
        let previous_step = if matches!(action, Action::Skip { .. }) {
            Some(target.conflicting_step()?)
        } else {
            None
        };
        let result = self.perform_with_progress(action, cancel, progress);
        match result {
            Ok(result) => {
                if finishing && self.operation().is_none() {
                    self.clear_conflict_records();
                }
                Ok(ActionResult { saved, ..result })
            }
            Err(_)
                if can_conflict
                    && target.operation().is_some()
                    && target.status()?.iter().any(|f| f.conflict)
                    && match previous_step {
                        Some(previous) => previous != target.conflicting_step()?,
                        None => true,
                    } =>
            {
                Ok(ActionResult {
                    outcome: OperationOutcome::Conflicts,
                    saved,
                    worktree: other,
                    ..Default::default()
                })
            }
            Err(error) => Err(match saved {
                Some(oid) => format!(
                    "変更を {oid} に保存しました\n{} を完了できませんでした\n{error}",
                    title.unwrap_or("操作")
                ),
                None => error,
            }),
        }
    }

    fn push_with_pull(
        &self,
        remote: String,
        reference: String,
        publish: bool,
        plan: Option<OperationPlan>,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<ActionResult> {
        let mut target = HistoryTarget {
            branch: self.branch().ok_or("作業ブランチを開いてください")?,
            head: self.checked_tip(None)?,
        };
        let PushResult::NeedsPull(error) = self.push_branch(&remote, &reference, publish, cancel, progress)? else {
            return Ok(ActionResult::default());
        };
        self.checked_tip(Some(&target))?;
        let remote_version = self.push_remote_version(&remote).map_err(|reason| format!("{reason}\n{error}"))?;
        let plan = if plan.is_some() {
            plan
        } else {
            let (changes, version) = self.versioned_changes()?;
            if changes.is_empty() {
                Some(OperationPlan {
                    version,
                    root: pathname(&self.root)?.into(),
                    branch: Some(target.branch.clone()),
                    head: Some(target.head.clone()),
                    changes,
                    include: vec![],
                    partial: vec![],
                    ready: true,
                    save_branch: None,
                })
            } else {
                None
            }
        };
        let mut result = self.run_operation_with_progress(
            Action::Pull { remote: remote.clone(), reference: reference.clone() },
            plan, cancel, progress,
        )?;
        if let Some(saved) = &result.saved {
            target.head = saved.clone();
        }
        let destination = PushDestination { remote, reference, publish, remote_version };
        match result.outcome {
            OperationOutcome::Conflicts => {
                let operation = self.operation();
                let integration = match operation {
                    Some("merge") => {
                        let heads = self.merge_heads(operation);
                        (!heads.is_empty()).then_some(PullConflict::Merge { heads })
                    }
                    Some("rebase") => self.rebase_state(operation)
                        .filter(|state| state.target == target)
                        .map(|state| PullConflict::Rebase { onto: state.onto }),
                    _ => None,
                };
                result.push_after_pull = integration.map(|integration| PushAfterPull { target, integration, destination });
            }
            OperationOutcome::Completed => {
                self.push_after_pull(&target.branch, &destination, cancel, progress).map_err(|error| match &result.saved {
                    Some(saved) => format!("操作前の変更を {saved} に保存しました\n{error}"),
                    None => error,
                })?;
                result.notice = Some(match result.notice {
                    Some(notice) => format!("{notice}\nPush しました"),
                    None => "リモートの変更を取り込んで Push しました".into(),
                });
            }
            _ => {}
        }
        Ok(result)
    }

    fn finish_push_pull(
        &self,
        expected_changes: String,
        pending: PushAfterPull,
        skip: bool,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<ActionResult> {
        let operation = self.operation();
        let same_operation = match &pending.integration {
            PullConflict::Merge { heads } => {
                self.checked_tip(Some(&pending.target))?;
                !skip && !heads.is_empty() && self.merge_heads(operation) == *heads
            }
            PullConflict::Rebase { onto } => self.rebase_state(operation)
                .is_some_and(|state| state.target == pending.target && state.onto == *onto),
        };
        if !same_operation {
            return Err("取り込みの対象が変わりました\n現在の操作を確認してください".into());
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        let action = if skip {
            if self.versioned_changes()?.1 != expected_changes {
                return Ok(organize("確認後に変更が加わりました\nChanges で確認してから続行してください", vec![], None));
            }
            Action::Skip { operation: "rebase".into(), expected_changes: None }
        } else {
            Action::Continue { expected_changes: Some(expected_changes) }
        };
        let mut result = self.run_operation_with_progress(action, None, cancel, progress)?;
        if result.outcome == OperationOutcome::Completed && self.operation().is_none() {
            let head = self.checked_tip(None)?;
            match pending.integration {
                PullConflict::Merge { heads } => {
                    let parents = self.commit(&head)?.parents;
                    if parents.split_first() != Some((&pending.target.head, heads.as_slice())) {
                        return Err("マージの結果が変わりました\nHistory で確認してください".into());
                    }
                }
                PullConflict::Rebase { onto } => {
                    self.git.read(&["merge-base", "--is-ancestor", &onto, &head])?;
                }
            }
            self.push_after_pull(&pending.target.branch, &pending.destination, cancel, progress)?;
            result.notice = Some("取り込みを完了して Push しました".into());
        }
        Ok(result)
    }

    fn push_after_pull(
        &self,
        branch: &str,
        destination: &PushDestination,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<()> {
        let result = (|| {
            if self.branch().as_deref() != Some(branch) {
                return Err("作業ブランチが変わりました".into());
            }
            self.check_remote_ref(&destination.remote, &destination.reference)?;
            if self.push_remote_version(&destination.remote)? != destination.remote_version {
                return Err("送信先リモートが変わりました".into());
            }
            match self.push_branch(&destination.remote, &destination.reference, destination.publish, cancel, progress)? {
                PushResult::Sent => Ok(()),
                PushResult::NeedsPull(error) => Err(format!("取り込み後にリモートの履歴が更新されました\n{error}")),
            }
        })();
        result.map_err(|error: String| format!("取り込みは完了しました\nPush を完了できませんでした\n{error}"))
    }

    fn push_remote_version(&self, remote: &str) -> Result<String> {
        let fetch = self.git.text(&["remote", "get-url", remote])?;
        let push = self.git.text(&["remote", "get-url", "--push", "--all", remote])?;
        if fetch.is_empty() || fetch != push || push.lines().count() != 1 {
            return Err("取得先と送信先が異なるため、自動で取り込めません".into());
        }
        let mut hash = DefaultHasher::new();
        push.hash(&mut hash);
        Ok(format!("{:016x}", hash.finish()))
    }

    fn conflicting_step(&self) -> Result<Vec<u8>> {
        let mut state = self.git.read(&["ls-files", "--unmerged", "-z"])?;
        for marker in [
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge/msgnum",
            "rebase-apply/next",
        ] {
            state.push(0);
            match std::fs::read(self.git_dir.join(marker)) {
                Ok(bytes) => state.extend(bytes),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.to_string()),
            }
        }
        Ok(state)
    }

    fn existing_branch_worktree(&self, reference: &str) -> Result<Option<String>> {
        let branch = self.find_branch(reference)?;
        let local = if branch.remote {
            self.branches()?
                .into_iter()
                .find(|item| item.upstream.as_deref() == Some(reference))
        } else {
            Some(branch)
        };
        let Some(local) = local else { return Ok(None) };
        Ok(self
            .worktrees()?
            .into_iter()
            .find(|t| t.branch.as_ref() == Some(&local.reference))
            .map(|t| t.path))
    }

    fn prepare_operation(
        &self,
        mut action: Action,
        title: &str,
        changes: Vec<FileChange>,
        version: &str,
        plan: Option<OperationPlan>,
    ) -> Result<Preparation> {
        let stop = |message, paths| Ok(Preparation::Stop(organize(message, paths, None)));
        let Some(plan) = plan else {
            return stop("Changes でコミット予定を確認してください", vec![]);
        };
        if version != plan.version
            || plan.root != pathname(&self.root)?
            || self.branch() != plan.branch
            || self.head() != plan.head
            || changes != plan.changes
        {
            return stop(
                "作業状態が変わりました\nChanges を確認して操作をやり直してください",
                vec![],
            );
        }
        if changes.is_empty() {
            return Ok(Preparation::Ready {
                action,
                saved: None,
            });
        }
        if !plan.ready {
            return stop(
                "ステージ予定の確認中です\nChanges を確認してから操作をやり直してください",
                vec![],
            );
        }
        let included: HashSet<_> = plan
            .include
            .iter()
            .chain(plan.partial.iter().map(|p| &p.path))
            .collect();
        let excluded = changes
            .iter()
            .filter(|file| file.unstaged != '.' && !included.contains(&file.path))
            .map(|f| f.path.clone())
            .collect::<Vec<_>>();
        let incomplete = "コミット予定から外れた変更があります\nChanges で整理してから操作をやり直してください";
        if !excluded.is_empty() {
            return stop(incomplete, excluded);
        }
        for lines in &plan.partial {
            if self.diff(&DiffSource::Working { staged: false }, &lines.path, None)? != lines.patch
            {
                return stop(
                    "行のステージ予定が更新されました",
                    vec![lines.path.clone()],
                );
            }
        }
        match &action {
            Action::Pull { remote, reference } => self.check_remote_ref(remote, reference)?,
            Action::StashApply { oid } => {
                self.find_stash(oid)?;
            }
            Action::RevertThrough { oid, expected } => {
                self.checked_tip(Some(expected))?;
                action = Action::Revert {
                    oid: self.range_revert_commit(oid, &expected.head)?,
                    parent: None,
                };
            }
            Action::Move { selection, .. } => {
                self.resolve(selection)?;
            }
            Action::CherryPick { oid, parent } | Action::Revert { oid, parent } => {
                let commit = self.commit(oid)?;
                if commit.parents.len() > 1 && !parent.is_some_and(|p| p < commit.parents.len()) {
                    return Err("基準にする親を選択してください".into());
                }
            }
            _ => {}
        }
        // Merge can switch this worktree to its target branch as part of the operation.
        let save_branch = if matches!(action, Action::Move { .. } | Action::Merge { .. })
            && plan.branch.is_none()
        {
            let Some(name) = plan.save_branch else {
                return Ok(Preparation::Stop(ActionResult {
                    outcome: OperationOutcome::NameBranch,
                    ..Default::default()
                }));
            };
            self.check_branch_name(&name)?;
            let reference = format!("refs/heads/{name}");
            let prefix = format!("{reference}/");
            if self.branches()?.iter().any(|b| {
                b.reference == reference
                    || b.reference.starts_with(&prefix)
                    || reference
                        .strip_prefix(&b.reference)
                        .is_some_and(|tail| tail.starts_with('/'))
            }) {
                return Err("既存のブランチと重ならない保存先名を入力してください".into());
            }
            Some(name)
        } else {
            None
        };
        let message = format!("{title}前の変更を保存");
        let remaining = self.commit_with_plan(
            &["commit", "--allow-empty", "-F", "-"],
            &message,
            &plan.include,
            &plan.partial,
            true,
        )?;
        if !remaining.is_empty() {
            return stop(incomplete, remaining);
        }
        let saved = self.head().ok_or("保存したコミットを確認できません")?;
        if let Some(name) = save_branch {
            // On a rejected plan or failed hook, keep the original detached HEAD.
            // Create the branch at the saved OID before attempting the requested switch.
            self.git.write(&["switch", "-c", &name, &saved]).map_err(|error|
                format!("変更を {saved} に保存しました\n保存先ブランチ「{name}」への切替を完了できませんでした\n{error}"))?;
        }
        let saved = Some(saved);
        if !self.status()?.is_empty() {
            return Ok(Preparation::Stop(ActionResult {
                saved,
                ..organize(
                    "保存後に変更が加わりました\nChanges を確認してから操作をやり直してください",
                    vec![],
                    None,
                )
            }));
        }
        Ok(Preparation::Ready { action, saved })
    }

    // Revert the aggregate change as one Git sequencer operation. Its parent and
    // tree are fixed before autosave, so the saved work participates in a three-way merge.
    fn range_revert_commit(&self, oid: &str, head: &str) -> Result<String> {
        let target = self.commit(oid)?;
        if head == target.oid
            || !self
                .git
                .text(&["rev-list", "--first-parent", head, "--"])?
                .lines()
                .any(|s| s == target.oid)
        {
            return Err("第一親の履歴上の範囲を選び直してください".into());
        }
        let tree = format!("{head}^{{tree}}");
        let mut args = vec!["commit-tree", &tree];
        if let Some(parent) = target.parents.first() {
            self.check_revert_destinations(head, parent)?;
            args.extend(["-p", parent]);
        }
        let title = format!("{} から {} までの変更", target.title, &head[..8]);
        args.extend(["-m", &title]);
        self.git.text(&args)
    }

    // Three-way revert may overwrite an ignored file when it restores a tracked
    // path. Look only at paths this range restores and their file/dir collisions.
    fn check_revert_destinations(&self, head: &str, parent: &str) -> Result<()> {
        let restored = self.git.read(&[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=AMT",
            "-z",
            head,
            parent,
            "--",
        ])?;
        let restored = std::str::from_utf8(&restored)
            .map_err(|_| "復元先に UTF-8 で表せないファイル名があります".to_owned())?;
        let mut existing = BTreeSet::new();
        for name in restored.split_terminator('\0') {
            let path = Path::new(name);
            for ancestor in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
                match fs::symlink_metadata(self.root.join(ancestor)) {
                    Ok(meta) => {
                        if ancestor == path || !meta.is_dir() {
                            existing.insert(pathname(ancestor)?);
                        }
                        break;
                    }
                    Err(err)
                        if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    }
                    Err(err) => return Err(err.to_string()),
                }
            }
        }
        // Keep the argument list small on Windows. An existing directory
        // destination is recursively checked for ignored working files.
        if existing.is_empty() {
            return Ok(());
        }
        let ignore_case = self.git.text(&[
            "config",
            "--type=bool",
            "--default=false",
            "--get",
            "core.ignorecase",
        ])? == "true";
        let magic = if ignore_case {
            ":(icase,literal)"
        } else {
            ":(literal)"
        };
        let pathspecs: Vec<_> = existing
            .into_iter()
            .map(|p| format!("{magic}{p}"))
            .collect();
        let paths: Vec<_> = pathspecs.iter().map(String::as_str).collect();
        let mut pending = paths.as_slice();
        while !pending.is_empty() {
            let mut bytes = 0;
            let count = pending
                .iter()
                .take_while(|path| {
                    bytes += path.len() + 3;
                    bytes < 16_000
                })
                .count()
                .max(1);
            let (chunk, remaining) = pending.split_at(count);
            pending = remaining;
            let mut args = vec![
                "--no-literal-pathspecs",
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
                "--",
            ];
            args.extend_from_slice(chunk);
            let ignored = self.git.read(&args)?;
            if let Some(path) = ignored.split(|&b| b == 0).find(|p| !p.is_empty()) {
                return Err(format!("範囲 Revert の復元先に無視対象のファイルがあります\n先に移動してください\n{}", String::from_utf8_lossy(path)));
            }
        }
        Ok(())
    }
}
