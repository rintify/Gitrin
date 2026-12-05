mod commits;
mod commit_new_branch;
mod conflicts;
mod discard;
mod ignore;
mod index;
mod revert_range;
mod sync;
mod worktree_files;

use self::commits::{creation_message, message};
pub(crate) use self::commits::TEMPORARY_TITLE;
use crate::{
    conflict,
    git::{decode, pathname, Git, ProgressReporter, Result},
    model::*,
    repository::{check_path, Repository},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

impl Repository {
    pub fn merge_worktree(&self, target: &str) -> Result<PathBuf> {
        let branch = self.local_branch(target)?;
        Ok(self
            .worktrees()?
            .into_iter()
            .find(|tree| tree.branch.as_deref() == Some(branch.reference.as_str()))
            .map(|tree| PathBuf::from(tree.path))
            .unwrap_or_else(|| self.root.clone()))
    }

    /// Bring `source` into the checked-out branch. Conflicts stop in the
    /// matching Git operation so Changes can continue or abort it.
    fn merge_into_head(&self, source: &str, mode: MergeMode) -> Result<()> {
        match mode {
            MergeMode::Merge => {
                self.git.write(&["merge", "--no-edit", "--no-autostash", source])?;
            }
            MergeMode::Squash => {
                self.git.write(&["merge", "--squash", "--no-autostash", source])?;
                if self.git.write(&["diff", "--cached", "--quiet"]).is_err() {
                    // SQUASH_MSG lists the combined commits as Git's default message.
                    self.git.write(&["-c", "core.editor=true", "commit", "--no-edit"])?;
                }
            }
            MergeMode::Rebase => {
                let head = self.head().ok_or("取り込み先のコミットがありません")?;
                if self.git.write(&["merge-base", "--is-ancestor", &head, source]).is_ok() {
                    self.git.write(&["merge", "--ff-only", "--no-autostash", source])?;
                    return Ok(());
                }
                let range = format!("{head}..{source}");
                let commits = self.git.text(&["rev-list", "--reverse", "--no-merges", &range])?;
                let commits: Vec<&str> = commits.lines().filter(|line| !line.is_empty()).collect();
                if commits.is_empty() {
                    return Ok(());
                }
                let mut args = vec!["-c", "core.editor=true", "cherry-pick"];
                args.extend(commits);
                self.git.write(&args)?;
            }
        }
        Ok(())
    }

    pub(crate) fn apply_action(
        &self,
        action: Action,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<ActionResult> {
        let mut out = ActionResult::default();
        match action {
            Action::Stage {
                path,
                staged,
                patch,
                lines,
            } => {
                self.stage(&path, staged, patch.as_deref(), &lines)?;
            }
            Action::Discard { file, head } => {
                self.discard(&[file], head.as_deref(), false, false, None)?;
            }
            Action::DiscardAll {
                head,
                branch,
                expected_changes,
                directory,
                path,
            } => {
                let directory = check_directory(directory.as_deref())?;
                if let Some(path) = path.as_deref() {
                    check_path(path)?;
                }
                out.outcome =
                    self.discard_all(head, branch, &expected_changes, directory, path.as_deref())?;
            }
            Action::DiscardUnstaged {
                files,
                head,
                all,
                directory,
            } => {
                self.discard(
                    &files,
                    head.as_deref(),
                    all,
                    true,
                    check_directory(directory.as_deref())?,
                )?;
            }
            Action::StageFiles {
                paths,
                staged,
                directory,
            } => {
                self.update_index(
                    &paths,
                    staged,
                    false,
                    check_directory(directory.as_deref())?,
                )?;
            }
            Action::StageAllChanges {
                files,
                head,
                unstage,
            } => {
                self.stage_all_changes(&files, head.as_deref(), unstage)?;
            }
            Action::ResetTracking { root, directory } => {
                self.reset_tracking(&root, check_directory(directory.as_deref())?)?
            }
            Action::IgnorePath { root, path } => {
                if path.ends_with('/') {
                    check_directory(Some(&path))?;
                }
                self.ignore_path(&root, &path)?
            }
            Action::Commit {
                title,
                body,
                amend,
                include,
                planned_lines,
                expected,
            } => {
                self.idle()?;
                if amend {
                    self.check_rewrite(&[self.checked_tip(expected.as_ref())?])?;
                }
                let (message, pending) = if amend {
                    (message(&title, &body)?, false)
                } else {
                    creation_message(&title, &body)?
                };
                let before = pending.then(|| (self.branch(), self.head()));
                let mut args = vec!["commit", "--cleanup=verbatim", "-F", "-"];
                if amend {
                    args.push("--amend");
                }
                if include.is_empty() && planned_lines.is_empty() {
                    self.git.input(&args, message.as_bytes())?;
                } else {
                    self.commit_with_plan(&args, &message, &include, &planned_lines, None)?;
                }
                if let Some((Some(branch), parent)) = before {
                    if self.branch().as_ref() == Some(&branch) {
                        out.pending_message = self.head()
                            .and_then(|head| self.pending_message(branch, head, parent.as_deref(), &message));
                    }
                }
            }
            Action::CommitNewBranch {
                name, head, branch, version, title, body, include, planned_lines,
            } => {
                self.idle()?;
                self.check_branch_name(&name)?;
                let (candidate, lock) = self.lock_commit_index()?;
                if self.head() != head || self.branch() != branch
                    || self.versioned_changes()?.1 != version
                {
                    return Err("コミット対象が更新されました".into());
                }
                candidate.apply_commit_plan(&include, &planned_lines)?;
                let (message, pending) = creation_message(&title, &body)?;
                let (oid, notice) = candidate.commit_new_branch(
                    &name, head.as_deref(), branch.as_deref(),
                    &message, &planned_lines,
                )?;
                self.publish_commit_index(lock)?;
                out.notice = notice;
                if pending {
                    out.pending_message = self.pending_message(format!("refs/heads/{name}"), oid, head.as_deref(), &message);
                }
            }
            Action::MoveAfterBranchCommit { name, head, branch } => {
                self.idle()?;
                if self.head() != head || self.branch() != branch {
                    return Err("現在のブランチが変わりました".into());
                }
                if !self.status()?.is_empty() {
                    return Err("未コミットの変更があるため現在のブランチにとどまりました".into());
                }
                let target = self.local_branch(&format!("refs/heads/{name}"))?;
                self.switch_local(&target, &mut out)?;
            }
            Action::Undo { expected } => {
                self.idle()?;
                let tip = self.commit(&self.checked_tip(expected.as_ref())?)?;
                self.check_rewrite(std::slice::from_ref(&tip.oid))?;
                let branch = self.branch().ok_or("ブランチを開いてください")?;
                if let Some(parent) = tip.parents.first() {
                    self.git.write(&[
                        "update-ref",
                        "-m",
                        "Gitrin undo",
                        &branch,
                        parent,
                        &tip.oid,
                    ])?;
                } else {
                    if self
                        .worktrees()?
                        .iter()
                        .filter(|tree| tree.branch.as_deref() == Some(&branch))
                        .count()
                        > 1
                    {
                        return Err("別のワークツリーでもこのブランチを使用しています".into());
                    }
                    self.git.write(&["update-ref", "-d", &branch, &tip.oid])?;
                }
                out.draft = Some(Draft {
                    title: tip.title,
                    body: tip.body,
                });
            }
            Action::Reword {
                oid,
                expected,
                title,
                body,
            } => {
                self.idle()?;
                self.checked_tip(Some(&expected))?;
                let oid = self.oid(&oid)?;
                self.check_rewrite(std::slice::from_ref(&oid))?;
                let message = message(&title, &body)?;
                if crate::reword::rewrite(&self.git, &expected, &oid, message.as_bytes(), false)?.removed_signature {
                    out.notice = Some("書き換えたコミットから元の署名を取り除きました".into());
                }
            }
            Action::Revert { oid, parent } => self.pick("revert", &oid, parent)?,
            Action::RevertThrough { oid, expected } => self.revert_through(&oid, &expected)?,
            Action::CherryPick { oid, parent } => self.pick("cherry-pick", &oid, parent)?,
            Action::Squash {
                expected,
                commits,
                title,
                body,
            } => self.squash(expected.as_ref(), &commits, &title, &body)?,
            Action::Move {
                selection,
                create_tracking,
            } => {
                self.idle()?;
                match selection {
                    Selection::Commit { oid } => {
                        let oid = self.oid(&oid)?;
                        self.git.write(&["switch", "--no-recurse-submodules", "--no-overwrite-ignore", "--detach", &oid])?;
                    }
                    Selection::Branch { reference } => {
                        let branch = self.find_branch(&reference)?;
                        if branch.remote {
                            let branches = self.branches()?;
                            let (_, name) = branch
                                .name
                                .split_once('/')
                                .ok_or("追跡先が見つかりません")?;
                            if let Some(local) = branches
                                .into_iter()
                                .find(|local| local.upstream.as_deref() == Some(reference.as_str()))
                            {
                                self.switch_local(&local, &mut out)?;
                            } else if create_tracking {
                                self.git
                                    .write(&["switch", "--no-recurse-submodules", "--no-overwrite-ignore", "--track", "-c", name, &reference])?;
                            } else {
                                return Err("ローカル追跡ブランチの作成を確認してください".into());
                            }
                        } else {
                            self.switch_local(&branch, &mut out)?;
                        }
                    }
                }
            }
            Action::Merge { source, target, mode } => {
                let selection = self.resolve(&source)?;
                let branch = self.local_branch(&target)?;
                let worktree = self.merge_worktree(&target)?;
                let repo = Repository::open(&worktree)?;
                repo.clean()?;
                if repo.branch().as_deref() != Some(&target) {
                    repo.git.write(&["switch", "--no-recurse-submodules", "--no-overwrite-ignore", "--no-guess", &branch.name])?;
                }
                repo.merge_into_head(&selection, mode)?;
            }
            Action::CreateBranch { name, start } => {
                self.idle()?;
                self.check_branch_name(&name)?;
                let mut args = vec!["branch"];
                let start_point = match start {
                    Some(Selection::Branch { reference }) => {
                        let branch = self.find_branch(&reference)?;
                        if branch.remote {
                            args.push("--track");
                            Some(reference)
                        } else {
                            Some(branch.oid)
                        }
                    }
                    Some(selection) => Some(self.resolve(&selection)?),
                    None => None,
                };
                args.extend(["--", &name]);
                args.extend(start_point.as_deref());
                self.git.write(&args)?;
            }
            Action::RenameBranch { branch, name } => {
                self.edit_branch(&branch, &name, None)?;
            }
            Action::EditBranch { branch, name, tracking } => {
                self.edit_branch(&branch, &name, tracking)?;
            }
            Action::DeleteBranch { branch, preview } => {
                let name = branch
                    .strip_prefix("refs/heads/")
                    .ok_or("ローカルブランチを選択してください")?;
                let current = self.branch_deletion_preview(&branch)?;
                if current.version != preview {
                    return Err("削除の影響が変わりました\nプレビューを開き直してください".into());
                }
                let flag = if current.force { "-D" } else { "-d" };
                self.git.write(&["branch", flag, "--", name])?;
            }
            Action::AddWorktree {
                path,
                branch,
                create,
                source,
                ..
            } => {
                self.add_worktree(&path, &branch, create, source.as_deref())?;
                out.worktree = Some(path);
            }
            Action::RemoveWorktree { path } => {
                let target = Path::new(&path);
                let same_window = target == self.root;
                if same_window
                    || !self
                        .worktrees()?
                        .into_iter()
                        .skip(1)
                        .any(|tree| Path::new(&tree.path) == target)
                {
                    return Err("別ウィンドウから追加ワークツリーを選んでください".into());
                }
                let repo = Repository::open(target)?;
                repo.clean()?;
                self.git.write(&["worktree", "remove", "--", &path])?;
            }
            Action::Fetch => {
                self.fetch_remotes(cancel, progress)?;
            }
            Action::Pull { remote, reference } => {
                out.notice = self.pull_branch(&remote, &reference, cancel, progress)?;
            }
            Action::StashSave { name } => {
                self.idle()?;
                let name = name.trim();
                if name.is_empty() || name.contains(['\n', '\r']) {
                    return Err("退避名を 1 行で入力してください".into());
                }
                let path: String = pathname(&self.root)?
                    .bytes()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                self.git.write(&[
                    "stash",
                    "push",
                    "--include-untracked",
                    "-m",
                    &format!("{name} [Gitrin:{path}]"),
                ])?;
            }
            Action::StashApply { oid } => {
                self.clean()?;
                let stash = self.find_stash(&oid)?;
                let head = self
                    .head()
                    .ok_or("Stash を適用するには最初のコミットが必要です")?;
                if let Err(error) = self.git.write(&["stash", "apply", &stash.oid]) {
                    if self.status()?.iter().any(|file| file.conflict) {
                        fs::write(
                            self.git_dir.join("gitrin-stash-apply"),
                            format!("{}\n{head}", stash.oid),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    return Err(error);
                }
            }
            Action::StashDrop { oid } => {
                let stash = self.find_stash(&oid)?;
                self.git.write(&["stash", "drop", &stash.selector])?;
            }
            Action::Resolve {
                path,
                expected,
                block,
                side,
            } => {
                let current = self.conflict_text(&path)?;
                if current != expected {
                    return Err("ファイルが変更されました\n読み直してから操作してください".into());
                }
                let result = conflict::resolve(&current, block, side)?;
                fs::write(self.root.join(path), result).map_err(|error| error.to_string())?;
            }
            Action::ChooseConflict {
                path,
                version,
                block,
                side,
            } => {
                self.choose_conflict(&path, &version, block, side)?;
            }
            Action::MarkResolved {
                path,
                expected_version,
            } => {
                check_path(&path)?;
                if !self
                    .status_of(&[&path])?
                    .iter()
                    .any(|file| file.path == path && file.conflict)
                {
                    return Err("競合ファイルが見つかりません".into());
                }
                if let Some(expected) = expected_version {
                    let valid = self.conflict_view(&path)?.is_some_and(|view| {
                        view.version == expected
                            && view.segments.iter().all(|segment| {
                                !matches!(segment, conflict::Segment::Block { choice: None, .. })
                            })
                    });
                    if !valid {
                        return Err(
                            "競合の内容が変わりました\n差分を確認してから解決済みにしてください"
                                .into(),
                        );
                    }
                }
                self.git.write(&["add", "--", &path])?;
            }
            Action::ConflictFile {
                file,
                head,
                action,
                expected_changes,
            } => {
                if let Some(expected) = expected_changes {
                    if self.versioned_changes()?.1 != expected {
                        return Err(
                            "ファイルが更新されました\n変更を確認してから採用してください".into(),
                        );
                    }
                }
                self.conflict_file(&file, head.as_deref(), action)?;
            }
            Action::AcceptAllConflicts {
                expected_changes,
                head,
                incoming,
                directory,
            } => {
                let directory = check_directory(directory.as_deref())?;
                let (files, version) = self.versioned_changes()?;
                if version != expected_changes || self.head() != head {
                    return Err("競合状態が更新されました\n対象を確認し直してください".into());
                }
                let action = if incoming {
                    ConflictFileAction::AcceptIncoming
                } else {
                    ConflictFileAction::AcceptCurrent
                };
                let mut writes = Default::default();
                for file in files
                    .iter()
                    .filter(|file| file.conflict && in_directory(directory, &file.path))
                {
                    let result = (|| {
                        check_path(&file.path)?;
                        self.apply_conflict_file(file, head.as_deref(), action, &mut writes)
                    })();
                    result.map_err(|error: String| format!("{}\n{error}", file.path))?;
                }
                self.flush_conflict_writes(writes)?;
            }
            Action::ReopenConflict { path, head } => {
                self.reopen_conflict(&path, head.as_deref())?;
            }
            Action::Skip { ref operation, .. } | Action::Quit { ref operation } => {
                let skip = matches!(action, Action::Skip { .. });
                if self.operation() != Some(operation.as_str()) {
                    return Err("進行中の操作が切り替わりました".into());
                }
                if let Action::Skip {
                    expected_changes: Some(ref expected),
                    ..
                } = action
                {
                    let (files, version) = self.versioned_changes()?;
                    if &version != expected
                        || !matches!(operation.as_str(), "cherry-pick" | "revert")
                        || files.iter().any(|file| file.conflict || file.staged != '.')
                    {
                        return Err(
                            "適用中の変更が更新されました\nChanges を確認してください".into()
                        );
                    }
                }
                let supported = matches!(
                    operation.as_str(),
                    "rebase" | "cherry-pick" | "revert" | "am"
                ) || (!skip && operation == "merge");
                if !supported {
                    return Err("この Git 操作には使えません".into());
                }
                self.git
                    .write(&[operation, if skip { "--skip" } else { "--quit" }])?;
            }
            Action::Push { .. } | Action::ContinuePush { .. } => {
                unreachable!("Push is handled by the operation coordinator");
            }
            Action::Continue { .. } | Action::Abort => {
                let operation = self.operation().ok_or("進行中の Git 操作がありません")?;
                if matches!(action, Action::Abort) {
                    self.abort_operation(operation, false)?;
                } else if operation == "stash" {
                    self.finish_stash(true, false)?;
                } else if operation == "merge" {
                    self.git
                        .write(&["-c", "core.editor=true", "commit", "--no-edit"])?;
                } else {
                    self.git.write(&[operation, "--continue"])?;
                }
            }
        }
        Ok(out)
    }

    fn abort_operation(&self, operation: &str, keep_untracked_for_trash: bool) -> Result<()> {
        if operation == "stash" {
            self.finish_stash(false, keep_untracked_for_trash)?;
        } else {
            self.git
                .write(&["-c", "submodule.recurse=false", operation, "--abort"])?;
        }
        Ok(())
    }

    fn finish_stash(&self, continuing: bool, keep_untracked_for_trash: bool) -> Result<()> {
        let marker = self.git_dir.join("gitrin-stash-apply");
        if continuing {
            if self.status()?.iter().any(|file| file.conflict) {
                return Err("すべての競合を解決してください".into());
            }
        } else {
            // apply starts from a clean tree. Remove only stash-owned untracked
            // paths whose contents still match the applied blob.
            let saved = fs::read_to_string(&marker).map_err(|e| e.to_string())?;
            let (oid, head) = saved
                .split_once('\n')
                .ok_or("退避を適用したときの HEAD を確認できません")?;
            if self.head().as_deref() != Some(head) {
                return Err(
                    "Stash の適用後に HEAD が変わりました\n変更を確認して、手動で解決してください"
                        .into(),
                );
            }
            self.git.write(&[
                "restore",
                "--source=HEAD",
                "--staged",
                "--worktree",
                "--no-recurse-submodules",
                "--",
                ".",
            ])?;
            let untracked = if keep_untracked_for_trash {
                None
            } else {
                self.git
                    .text(&["rev-parse", "--verify", &format!("{oid}^3")])
                    .ok()
            };
            if let Some(untracked) = untracked {
                for field in self
                    .git
                    .read(&["ls-tree", "-rz", &untracked])?
                    .split(|byte| *byte == 0)
                {
                    let field = decode(field);
                    let Some((metadata, path)) = field.split_once('\t') else {
                        continue;
                    };
                    check_path(path)?;
                    let file = self.root.join(path);
                    if file.is_file()
                        && !file.is_symlink()
                        && self.git.read(&["ls-files", "--", path])?.is_empty()
                        && self.git.text(&["hash-object", "--", path]).ok().as_deref()
                            == metadata.split_whitespace().last()
                        && file.canonicalize().is_ok_and(|p| p.starts_with(&self.root))
                    {
                        fs::remove_file(file).map_err(|error| error.to_string())?;
                    }
                }
            }
        }
        fs::remove_file(marker).map_err(|error| error.to_string())
    }

    fn local_branch(&self, reference: &str) -> Result<Branch> {
        let branch = self.find_branch(reference)?;
        if branch.remote {
            return Err("ローカルブランチを選択してください".into());
        }
        Ok(branch)
    }

    fn edit_branch(&self, reference: &str, name: &str, tracking: Option<BranchTrackingEdit>) -> Result<()> {
        let branch = self.local_branch(reference)?;
        let rename = name != branch.name;
        let tracking = tracking.filter(|edit| edit.upstream != branch.upstream);
        if let Some(tracking) = &tracking {
            if tracking.expected != branch.upstream {
                return Err("追跡先が変更されました\n現在の設定を確認し直してください".into());
            }
            if let Some(upstream) = &tracking.upstream {
                if upstream == reference {
                    return Err("編集中のブランチ自身は追跡先に指定できません".into());
                }
                self.find_branch(upstream)?;
            }
        }
        if rename {
            self.check_branch_name(name)?;
            self.git.write(&["branch", "-m", "--", &branch.name, name])?;
        }
        if let Some(tracking) = tracking {
            let result = match tracking.upstream.as_deref() {
                Some(upstream) => self.git.write(&["branch", "--set-upstream-to", upstream, "--", name]),
                None => self.git.write(&["branch", "--unset-upstream", "--", name]),
            };
            if let Err(error) = result {
                if rename {
                    if let Err(restore) = self.git.write(&["branch", "-m", "--", name, &branch.name]) {
                        return Err(format!("{error}\nブランチ名を元に戻せませんでした\n{restore}"));
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn switch_local(&self, branch: &Branch, out: &mut ActionResult) -> Result<()> {
        if let Some(tree) = self
            .worktrees()?
            .into_iter()
            .find(|tree| tree.branch.as_deref() == Some(&branch.reference))
        {
            out.worktree = Some(tree.path);
        } else {
            self.git.write(&["switch", "--no-recurse-submodules", "--no-overwrite-ignore", "--no-guess", &branch.name])?;
        }
        Ok(())
    }

    pub(crate) fn check_branch_name(&self, name: &str) -> Result<()> {
        if name.starts_with('-') || name == "HEAD" || name == "@" {
            return Err("有効なブランチ名を入力してください".into());
        }
        self.git
            .read(&["check-ref-format", &format!("refs/heads/{name}")])?;
        Ok(())
    }

    fn add_worktree(&self, path: &str, branch: &str, create: bool, source: Option<&str>) -> Result<()> {
        let target = Path::new(path);
        if !target.is_absolute() {
            return Err("作成先には絶対パスを指定してください".into());
        }
        match fs::read_dir(target) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err("作成先には空のフォルダか、まだ存在しないパスを指定してください".into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("作成先を確認できません\n{error}")),
        }
        self.check_branch_name(branch)?;
        let reference = format!("refs/heads/{branch}");
        if !create {
            self.local_branch(&reference)?;
            self.git.write(&["worktree", "add", "--", path, branch])?;
            return Ok(());
        }
        let start = source.map(|reference| self.find_branch(reference)).transpose()?;
        if self.git.read(&["show-ref", "--verify", "--quiet", &reference]).is_ok() {
            return Err(format!("ブランチ「{branch}」はすでにあります"));
        }
        let mut args = vec!["worktree", "add", "-b", branch];
        if let Some(start) = &start {
            args.push(if start.remote { "--track" } else { "--no-track" });
        }
        args.extend(["--", path]);
        if let Some(start) = &start {
            args.push(if start.remote { &start.reference } else { &start.oid });
        }
        self.git.write(&args).map(|_| ()).map_err(|error| {
            // Git can create the branch before checkout fails. Leave any existing ref intact.
            if self.git.read(&["show-ref", "--verify", "--quiet", &reference]).is_err() {
                return error;
            }
            if let Some(tree) = self.worktrees().ok().into_iter().flatten()
                .find(|tree| tree.branch.as_deref() == Some(reference.as_str()))
            {
                return format!("{error}\nブランチ「{branch}」は {} で使用中です", tree.path);
            }
            format!("{error}\nブランチ「{branch}」が存在します。確認後、このブランチからワークツリーを作成できます")
        })
    }

    pub(crate) fn find_stash(&self, oid: &str) -> Result<Stash> {
        self.stashes()?
            .into_iter()
            .find(|stash| stash.oid == oid)
            .ok_or_else(|| "Stash が見つかりません".into())
    }

    fn idle(&self) -> Result<()> {
        if self.operation().is_some() || self.status()?.iter().any(|file| file.conflict) {
            return Err("進行中の操作を続行または中止してください".into());
        }
        Ok(())
    }

    fn clean(&self) -> Result<()> {
        self.idle()?;
        if !self.status()?.is_empty() {
            return Err(
                "対象のワークツリーに未コミット変更があります\nコミットまたは Stash してください"
                    .into(),
            );
        }
        Ok(())
    }

    fn require_tip(&self) -> Result<String> {
        if self.branch().is_none() {
            return Err("作業ブランチを開いてください".into());
        }
        self.head().ok_or_else(|| "コミットがまだありません".into())
    }
}

fn check_directory(directory: Option<&str>) -> Result<Option<&str>> {
    if let Some(directory) = directory {
        let path = directory
            .strip_suffix('/')
            .ok_or("ディレクトリを指定してください")?;
        check_path(path)?;
        if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err("リポジトリ内のディレクトリを指定してください".into());
        }
    }
    Ok(directory)
}

fn in_directory(directory: Option<&str>, path: &str) -> bool {
    directory.is_none_or(|prefix| path.starts_with(prefix))
}

/// フォルダがどのワークツリーにも属さず、リポジトリを作成できる状態かを返す。
pub fn needs_init(path: &Path) -> Result<bool> {
    if !path.is_dir() {
        return Ok(false);
    }
    match Git::new(path).text(&["rev-parse", "--git-dir"]) {
        Ok(_) => Ok(false),
        Err(error) if error.contains("not a git repository") => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn init(path: &Path) -> Result<Repository> {
    let git = Git::new(path);
    git.write(&["init"])?;
    Repository::open(path)
}

pub fn clone(url: &str, path: &Path, cancel: &AtomicBool) -> Result<Repository> {
    clone_workspace(url, path, false, cancel)
}

pub fn clone_workspace(url: &str, path: &Path, recursive: bool, cancel: &AtomicBool) -> Result<Repository> {
    let parent = path.parent().ok_or("Clone 先を指定してください")?;
    if url.trim().is_empty() || !path.is_absolute() {
        return Err("URL と Clone 先の絶対パスを指定してください".into());
    }
    let mut args = vec!["clone"];
    if recursive {
        args.push("--recurse-submodules");
    }
    args.extend(["--", url, pathname(path)?]);
    // Git removes what an unfinished clone wrote, so an absent or empty folder can be cloned again.
    let unused = || fs::read_dir(path).map_or_else(|error| error.kind() == std::io::ErrorKind::NotFound, |mut entries| entries.next().is_none());
    Git::new(parent).network_with_retry(&args, cancel, unused)?;
    Repository::open(path)
}

pub fn github_url(remote: &str) -> Option<String> {
    let (host, path) = if let Some(path) = remote.strip_prefix("git@github.com:") {
        ("github.com".into(), path.to_string())
    } else {
        let url = url::Url::parse(remote).ok()?;
        if !matches!(url.scheme(), "https" | "http" | "ssh" | "git") {
            return None;
        }
        (
            url.host_str()?.to_string(),
            url.path().trim_start_matches('/').to_string(),
        )
    };
    if host != "github.com" {
        return None;
    }
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let (owner, repository) = path.split_once('/')?;
    if [owner, repository].iter().any(|value| {
        value.is_empty()
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    }) {
        return None;
    }
    Some(format!("https://github.com/{owner}/{repository}"))
}
