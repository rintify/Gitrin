use crate::{
    conflict,
    git::{decode, pathname, Git, ProgressReporter, PushResult, Result},
    model::*,
    patch,
    repository::{check_path, Repository},
};
use std::{
    collections::BTreeSet,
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

    pub fn perform(
        &self,
        action: Action,
        cancel: &AtomicBool,
    ) -> Result<ActionResult> {
        self.perform_with_progress(action, cancel, None)
    }

    pub(crate) fn perform_with_progress(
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
            Action::DiscardAll { head, branch, expected_changes, directory, path } => {
                let directory = check_directory(directory.as_deref())?;
                if let Some(path) = path.as_deref() {
                    check_path(path)?;
                }
                out.outcome = self.discard_all(head, branch, &expected_changes, directory, path.as_deref())?;
            }
            Action::DiscardUnstaged { files, head, all, directory } => {
                self.discard(&files, head.as_deref(), all, true, check_directory(directory.as_deref())?)?;
            }
            Action::StageFiles { paths, staged, directory } => {
                self.update_index(&paths, staged, false, check_directory(directory.as_deref())?)?;
            }
            Action::StageAllChanges { files, head, unstage } => {
                if self.status()? != files || self.head() != head {
                    return Err("変更が更新されました\n対象を確認し直してください".into());
                }
                let mut input = Vec::new();
                let paths = files.iter()
                    .filter(|file| !unstage || file.conflict || file.staged != '.')
                    .flat_map(|file| std::iter::once(file.path.as_str()).chain(file.old_path.as_deref()));
                for path in paths {
                    check_path(path)?;
                    input.extend_from_slice(path.as_bytes());
                    input.push(0);
                }
                if !input.is_empty() {
                    let source;
                    let mut args = if unstage {
                        source = format!("--source={}", head.as_deref().ok_or("HEAD がありません")?);
                        vec!["restore", "--staged", source.as_str()]
                    } else {
                        vec!["add", "-A"]
                    };
                    args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
                    self.git.input(&args, &input)?;
                }
            }
            Action::ResetTracking { root, directory } => self.reset_tracking(&root, check_directory(directory.as_deref())?)?,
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
                let message = message(&title, &body)?;
                let mut args = vec!["commit", "--cleanup=verbatim", "-F", "-"];
                if amend {
                    args.push("--amend");
                }
                if include.is_empty() && planned_lines.is_empty() {
                    self.git.input(&args, message.as_bytes())?;
                } else {
                    self.commit_with_plan(&args, &message, &include, &planned_lines, false)?;
                }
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
            Action::Reword { oid, expected, title, body } => {
                self.idle()?;
                self.checked_tip(Some(&expected))?;
                let oid = self.oid(&oid)?;
                self.check_rewrite(std::slice::from_ref(&oid))?;
                let message = message(&title, &body)?;
                if crate::reword::rewrite(&self.git, &expected, &oid, message.as_bytes())? {
                    out.notice = Some("書き換えたコミットから元の署名を取り除きました".into());
                }
            }
            Action::Revert { oid, parent } => self.pick("revert", &oid, parent)?,
            Action::RevertThrough { oid, expected } => self.revert_through(&oid, &expected)?,
            Action::CherryPick { oid, parent } => self.pick("cherry-pick", &oid, parent)?,
            Action::Squash {
                commits,
                title,
                body,
            } => self.squash(commits, &title, &body)?,
            Action::Move {
                selection,
                create_tracking,
            } => {
                self.idle()?;
                match selection {
                    Selection::Commit { oid } => {
                        let oid = self.oid(&oid)?;
                        self.git.write(&["switch", "--detach", &oid])?;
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
                                    .write(&["switch", "--track", "-c", name, &reference])?;
                            } else {
                                return Err("ローカル追跡ブランチの作成を確認してください".into());
                            }
                        } else {
                            self.switch_local(&branch, &mut out)?;
                        }
                    }
                }
            }
            Action::Merge { source, target } => {
                let selection = self.resolve(&source)?;
                let branch = self.local_branch(&target)?;
                let worktree = self.merge_worktree(&target)?;
                let repo = Repository::open(&worktree)?;
                repo.clean()?;
                if repo.branch().as_deref() != Some(&target) {
                    repo.git.write(&["switch", "--no-guess", &branch.name])?;
                }
                out.worktree = Some(pathname(&repo.root)?.into());
                repo.git
                    .write(&["merge", "--no-edit", "--no-autostash", &selection])?;
            }
            Action::CreateBranch { name, start } => {
                self.idle()?;
                self.check_branch_name(&name)?;
                let oid = start
                    .as_ref()
                    .map(|selected| self.resolve(selected))
                    .transpose()?;
                let mut args = vec!["branch", "--", &name];
                args.extend(oid.as_deref());
                self.git.write(&args)?;
            }
            Action::RenameBranch { branch, name } => {
                let branch = self.local_branch(&branch)?;
                self.check_branch_name(&name)?;
                self.git
                    .write(&["branch", "-m", "--", &branch.name, &name])?;
            }
            Action::DeleteBranch { branch, preview } => {
                let name = branch.strip_prefix("refs/heads/").ok_or("ローカルブランチを選択してください")?;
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
            } => {
                if !Path::new(&path).is_absolute() {
                    return Err("追加先には絶対パスを指定してください".into());
                }
                self.check_branch_name(&branch)?;
                let mut args = vec!["worktree", "add"];
                if create {
                    args.extend(["-b", &branch, "--", &path]);
                } else {
                    self.local_branch(&format!("refs/heads/{branch}"))?;
                    args.extend(["--", &path, &branch]);
                }
                self.git.write(&args)?;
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
                self.git.network_with_progress(
                    &["fetch"], &["--all", "--no-auto-maintenance"], cancel, progress,
                )?;
            }
            Action::Pull { remote, reference } => {
                out.notice = self.pull_branch(&remote, &reference, cancel, progress)?;
            }
            Action::Push {
                remote,
                reference,
                publish,
            } => {
                if let PushResult::NeedsPull(error) =
                    self.push_branch(&remote, &reference, publish, cancel, progress)?
                {
                    return Err(error);
                }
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
            Action::ChooseConflict { path, version, block, side } => {
                self.choose_conflict(&path, &version, block, side)?;
            }
            Action::MarkResolved { path, expected_version } => {
                check_path(&path)?;
                if !self
                    .status()?
                    .iter()
                    .any(|file| file.path == path && file.conflict)
                {
                    return Err("競合ファイルが見つかりません".into());
                }
                if let Some(expected) = expected_version {
                    let valid = self.conflict_view(&path)?.is_some_and(|view| {
                        view.version == expected && view.segments.iter().all(|segment| {
                            !matches!(segment, conflict::Segment::Block { choice: None, .. })
                        })
                    });
                    if !valid {
                        return Err("競合の内容が変わりました\n差分を確認してから解決済みにしてください".into());
                    }
                }
                self.git.write(&["add", "--", &path])?;
            }
            Action::ConflictFile { file, head, action, expected_changes } => {
                if let Some(expected) = expected_changes {
                    if self.versioned_changes()?.1 != expected {
                        return Err("ファイルが更新されました\n変更を確認してから採用してください".into());
                    }
                }
                self.conflict_file(&file, head.as_deref(), action)?;
            }
            Action::AcceptAllConflicts { expected_changes, head, incoming, directory } => {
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
                for file in files.iter().filter(|file| file.conflict && in_directory(directory, &file.path)) {
                    let result = (|| {
                        check_path(&file.path)?;
                        self.apply_conflict_file(file, head.as_deref(), action)
                    })();
                    result.map_err(|error: String| format!("{}\n{error}", file.path))?;
                }
            }
            Action::ReopenConflict { path, head } => {
                self.reopen_conflict(&path, head.as_deref())?;
            }
            Action::Skip { ref operation, .. } | Action::Quit { ref operation } => {
                let skip = matches!(action, Action::Skip { .. });
                if self.operation() != Some(operation.as_str()) {
                    return Err("進行中の操作が切り替わりました".into());
                }
                if let Action::Skip { expected_changes: Some(ref expected), .. } = action {
                    let (files, version) = self.versioned_changes()?;
                    if &version != expected || !matches!(operation.as_str(), "cherry-pick" | "revert")
                        || files.iter().any(|file| file.conflict || file.staged != '.')
                    {
                        return Err("適用中の変更が更新されました\nChanges を確認してください".into());
                    }
                }
                let supported = matches!(operation.as_str(), "rebase" | "cherry-pick" | "revert" | "am")
                    || (!skip && operation == "merge");
                if !supported {
                    return Err("この Git 操作には使えません".into());
                }
                self.git.write(&[operation, if skip { "--skip" } else { "--quit" }])?;
            }
            action @ Action::ContinuePush { .. } => {
                return self.run_operation_with_progress(action, None, cancel, progress);
            }
            Action::Continue { .. } | Action::Abort => {
                let operation = self.operation().ok_or("進行中の Git 操作がありません")?;
                if matches!(action, Action::Abort) {
                    self.abort_operation(operation, false)?;
                } else if operation == "stash" {
                    self.finish_stash(true, false)?;
                } else if operation == "merge" {
                    self.git.write(&["-c", "core.editor=true", "commit", "--no-edit"])?;
                } else {
                    self.git.write(&[operation, "--continue"])?;
                }
            }
        }
        Ok(out)
    }

    fn conflict_file(&self, file: &FileChange, head: Option<&str>, action: ConflictFileAction) -> Result<()> {
        let path = file.path.as_str();
        check_path(path)?;
        if !file.conflict || self.head().as_deref() != head || !self.status()?.contains(file) {
            return Err("競合状態が更新されました\n対象を確認し直してください".into());
        }
        self.apply_conflict_file(file, head, action)
    }

    fn apply_conflict_file(&self, file: &FileChange, head: Option<&str>, action: ConflictFileAction) -> Result<()> {
        use ConflictFileAction::*;
        let path = file.path.as_str();
        match action {
            ResolveCurrentContents => {
                self.git.write(&["add", "--", path])?;
                if !self.git.read(&["ls-files", "--unmerged", "--", path])?.is_empty() {
                    return Err("現在の内容で競合を解決できませんでした".into());
                }
            }
            AcceptCurrent | AcceptIncoming => {
                let (stage, git_side, side) = if matches!(action, AcceptCurrent) {
                    (2, "--ours", ConflictSide::Current)
                } else {
                    (3, "--theirs", ConflictSide::Incoming)
                };
                if !file.submodule && file.conflict_stages & 6 == 6 && self.accept_remaining_conflict_blocks(path, side)? {
                    return Ok(());
                }
                if !self.restore_conflict_side(file, stage, git_side, true)? {
                    self.git.write(&["add", "--", path])?;
                }
            }
            Current => { self.restore_conflict_side(file, 2, "--ours", false)?; }
            Incoming => { self.restore_conflict_side(file, 3, "--theirs", false)?; }
            Delete => self.stage_conflict_deletion(file)?,
            Recreate => {
                check_trash_parent(&self.root.join(path))?;
                self.restore_conflict_markers(path)?;
            }
            Unstage => {
                let head = head.ok_or("HEAD がありません")?;
                self.git.write(&["restore", "--staged", &format!("--source={head}"), "--", path])?;
            }
        }
        Ok(())
    }

    // Returns true if adopting this side resolved the index entry directly.
    fn restore_conflict_side(&self, file: &FileChange, stage: u8, side: &str, preserve_work: bool) -> Result<bool> {
        if file.conflict_stages & (1 << (stage - 1)) == 0 {
            self.stage_conflict_deletion(file)?;
            return Ok(true);
        }
        let path = file.path.as_str();
        if file.submodule {
            let entries = self.git.read(&["ls-files", "--unmerged", "-z", "--", path])?;
            for record in decode(&entries).split('\0') {
                let Some((entry, entry_path)) = record.split_once('\t') else { continue };
                let mut fields = entry.split(' ');
                if let (Some("160000"), Some(oid), Some(number)) = (fields.next(), fields.next(), fields.next()) {
                    if entry_path == path && number.parse::<u8>() == Ok(stage) {
                        let cacheinfo = format!("160000,{oid},{path}");
                        self.git.write(&["update-index", "--add", "--cacheinfo", &cacheinfo])?;
                        return Ok(true);
                    }
                }
            }
        }
        if preserve_work {
            preserve_replaced_conflict(&self.root.join(path))?;
        }
        self.git.write(&["restore", "--worktree", side, "--no-recurse-submodules", "--", path])?;
        Ok(false)
    }

    fn stage_conflict_deletion(&self, file: &FileChange) -> Result<()> {
        if file.submodule {
            self.git.write(&["update-index", "--force-remove", "--", &file.path])?;
        } else {
            let target = self.root.join(&file.path);
            if discard_file_exists(fs::symlink_metadata(&target))? {
                check_trash_parent(&target)?;
                trash_files([target.as_path()])?;
            }
            self.git.write(&["add", "-A", "--", &file.path])?;
        }
        Ok(())
    }

    fn reopen_conflict(&self, path: &str, head: Option<&str>) -> Result<()> {
        check_path(path)?;
        if self.head().as_deref() != head || self.status()?.iter().any(|file| file.path == path && file.conflict) {
            return Err("競合状態が更新されました\n対象を確認し直してください".into());
        }
        // Git keeps the original conflict stages in its resolve-undo index extension.
        let records = self.resolve_undo(Some(path))?;
        let mut entries = records.split(|&byte| byte == 0).filter(|record| {
            record.iter().position(|&byte| byte == b'\t')
                .is_some_and(|tab| &record[tab + 1..] == path.as_bytes())
        }).peekable();
        let Some(first) = entries.peek() else {
            return Err("元の競合情報が見つかりません".into());
        };
        let oid = first.split(|&byte| byte == b' ').nth(1).ok_or("元の競合情報を読み込めません")?;
        let mut input = format!("0 {}\t{path}\0", "0".repeat(oid.len())).into_bytes();
        for entry in entries {
            input.extend_from_slice(entry);
            input.push(0);
        }
        self.git.input(&["update-index", "-z", "--index-info"], &input)?;
        Ok(())
    }

    pub fn conflict_text(&self, path: &str) -> Result<String> {
        check_path(path)?;
        if !self
            .status()?
            .iter()
            .any(|file| file.path == path && file.conflict)
        {
            return Err("競合ファイルが見つかりません".into());
        }
        let path = self.root.join(path);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("作業ファイルを開けません\n{error}"))?;
        if !metadata.is_file()
            || metadata.len() > 2 * 1024 * 1024
            || !path.canonicalize().is_ok_and(|p| p.starts_with(&self.root))
        {
            return Err("外部エディタで競合を解決してください".into());
        }
        let text = fs::read_to_string(path)
            .map_err(|error| format!("テキストを読み込めません\n{error}"))?;
        if text.contains('\0') {
            return Err("バイナリの競合です".into());
        }
        Ok(text)
    }

    fn abort_operation(&self, operation: &str, keep_untracked_for_trash: bool) -> Result<()> {
        if operation == "stash" {
            self.finish_stash(false, keep_untracked_for_trash)?;
        } else {
            self.git.write(&["-c", "submodule.recurse=false", operation, "--abort"])?;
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
                return Err("Stash の適用後に HEAD が変わりました\n変更を確認して、手動で解決してください".into());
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
                self.git.text(&["rev-parse", "--verify", &format!("{oid}^3")]).ok()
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

    fn switch_local(&self, branch: &Branch, out: &mut ActionResult) -> Result<()> {
        if let Some(tree) = self
            .worktrees()?
            .into_iter()
            .find(|tree| tree.branch.as_deref() == Some(&branch.reference))
        {
            out.worktree = Some(tree.path);
        } else {
            self.git.write(&["switch", "--no-guess", &branch.name])?;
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

    fn pull_branch(
        &self,
        remote: &str,
        reference: &str,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<Option<String>> {
        self.clean()?;
        self.check_remote_ref(remote, reference)?;
        let head = self.head();
        let branch = self.branch();
        // Fetch may replace a tracking ref after a remote rewrite. Its old tip
        // still protects commits that were known to be published before fetch.
        let old_remote_tips = self.git.text(&["for-each-ref", "--format=^%(objectname)", "refs/remotes"]).ok();
        self.git.network_with_progress(
            &["fetch"], &["--write-fetch-head", "--", remote, reference], cancel, progress,
        )?;
        self.clean()?;
        if self.branch() != branch || self.head() != head {
            return Err("取得中に作業ブランチが変わりました\nChanges で確認してください".into());
        }
        let fetch_head = fs::read_to_string(self.git_dir.join("FETCH_HEAD"))
            .map_err(|error| format!("取得したコミットを確認できません\n{error}"))?;
        let mut heads = fetch_head.lines().filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let oid = fields.next()?;
            (fields.next() == Some("")).then_some(oid)
        });
        let incoming = heads.next().filter(|_| heads.next().is_none())
            .ok_or("取得したコミットを一つに特定できません")?;
        let incoming = self.oid(incoming)?;

        let recursive = self.git.text(&["config", "--bool", "--get", "submodule.recurse"]).as_deref() == Ok("true");
        let can_rebase_submodules = !recursive || !self.root.join(".gitmodules").exists();
        let rebase = match (branch.as_deref(), head.as_deref(), old_remote_tips) {
            (Some(_), Some(head), Some(old_remote_tips)) =>
                can_rebase_submodules && self.can_rebase_pull(head, &incoming, &old_remote_tips).unwrap_or(false),
            _ => false,
        };
        let mut rebased = false;
        let mut fallback = false;
        if rebase {
            match self.git.write_cancellable(&[
                "-c", "rebase.updateRefs=false", "rebase", "--merge", "--no-autostash",
                "--no-fork-point", "--no-autosquash", "--no-rebase-merges", "--", &incoming,
            ], cancel) {
                Ok(_) => rebased = true,
                Err(error) => {
                    let same_rebase = self.rebase_state(self.operation()).is_some_and(|state| {
                        Some(&state.target.branch) == branch.as_ref()
                            && Some(&state.target.head) == head.as_ref()
                            && state.onto == incoming
                    });
                    if !same_rebase || !self.status()?.iter().any(|file| file.conflict) {
                        return Err(error);
                    }
                    self.git.write_cancellable(&["rebase", "--abort"], cancel)?;
                    self.clean()?;
                    if self.branch() != branch || self.head() != head {
                        return Err("リベース前の作業ブランチを確認できません\nChanges で確認してください".into());
                    }
                    fallback = true;
                }
            }
        }
        if !rebased {
            self.git.write_cancellable(&["merge", "--ff", "--no-edit", "--no-autostash", "--", &incoming], cancel)?;
        }
        if recursive && head.is_some() {
            let mode = if rebased { "--rebase" } else { "--checkout" };
            self.git.network(&["submodule", "update", "--recursive", mode], cancel)?;
        }
        Ok(if rebased {
            Some("リベースで取り込みました".into())
        } else if fallback {
            Some("リベースで競合したためマージで取り込みました".into())
        } else {
            None
        })
    }

    fn can_rebase_pull(&self, head: &str, incoming: &str, old_remote_tips: &str) -> Result<bool> {
        if self.git.text(&["rev-parse", "--is-shallow-repository"])? != "false" {
            return Ok(false);
        }
        let base = self.git.text(&["merge-base", "--all", head, incoming])?;
        if base.lines().count() != 1 || base == head || base == incoming {
            return Ok(false);
        }
        if self.git.text(&["config", "--bool", "--get", "merge.verifySignatures"]).as_deref() == Ok("true") {
            return Ok(false);
        }
        let range = format!("{incoming}..{head}");
        if !self.git.text(&["rev-list", "--merges", "--max-count=1", &range, "--"])?.is_empty() {
            return Ok(false);
        }
        let count = self.git.text(&["rev-list", "--count", &range, "--"])?;
        let private = self.git.input(
            &["rev-list", "--count", &range, "--not", "--remotes", "--tags", "--stdin"],
            old_remote_tips.as_bytes(),
        )?;
        Ok(decode(&private).trim() == count)
    }

    pub(crate) fn push_branch(
        &self,
        remote: &str,
        reference: &str,
        publish: bool,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<PushResult> {
        self.idle()?;
        self.require_tip()?;
        self.check_remote_ref(remote, reference)?;
        let branch = self.branch().ok_or("ブランチを開いてください")?;
        if self.git.text(&["config", "--bool", "--get", &format!("remote.{remote}.mirror")]).as_deref() == Ok("true") {
            return Err("mirror が設定されたリモートには Push できません".into());
        }
        let spec = format!("{branch}:{reference}");
        let mut args = vec!["--no-force", "--no-mirror"];
        if publish {
            args.push("--set-upstream");
        }
        args.extend(["--", remote, &spec]);
        self.git.push(&args, &spec, cancel, progress)
    }

    pub(crate) fn check_remote_ref(&self, remote: &str, reference: &str) -> Result<()> {
        if !self.remotes()?.iter().any(|name| name == remote) || remote.starts_with('-') {
            return Err("登録済みのリモートを選択してください".into());
        }
        let name = reference
            .strip_prefix("refs/heads/")
            .ok_or("リモートブランチを指定してください")?;
        self.check_branch_name(name)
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
        self.head()
            .ok_or_else(|| "コミットがまだありません".into())
    }

    pub(crate) fn checked_tip(&self, expected: Option<&HistoryTarget>) -> Result<String> {
        let head = self.require_tip()?;
        if let Some(expected) = expected {
            if head != expected.head || self.branch().as_deref() != Some(&expected.branch) {
                return Err("作業ブランチの履歴が変わりました\n対象のコミットを選び直してください".into());
            }
        }
        Ok(head)
    }

    pub fn check_rewrite(&self, commits: &[String]) -> Result<()> {
        if self.git.text(&["rev-parse", "--is-shallow-repository"])? == "true" {
            return Err(
                "浅いクローンでは公開範囲を確認できません\n完全な履歴を取得してください".into(),
            );
        }
        for oid in commits {
            let published = self.git.text(&[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "--contains",
                oid,
                "refs/remotes",
            ])?;
            if !published.is_empty() {
                return Err(format!("公開済みのコミットを変更できません\n{published} に含まれます\nRevert を使ってください"));
            }
        }
        Ok(())
    }

    fn squash(&self, commits: Vec<String>, title: &str, body: &str) -> Result<()> {
        self.clean()?;
        let head = self.require_tip()?;
        if commits.len() < 2 {
            return Err("連続するコミットを 2 件以上選択してください".into());
        }
        let message = message(title, body)?;
        let mut selected = commits
            .iter()
            .map(|oid| self.oid(oid))
            .collect::<Result<std::collections::HashSet<_>>>()?;
        if selected.len() < 2 {
            return Err("異なるコミットを 2 件以上選択してください".into());
        }
        let chain = self
            .git
            .text(&["rev-list", "--first-parent", "--parents", &head, "--"])?;
        let mut newest = None;
        let mut range = None;
        for line in chain.lines() {
            let mut fields = line.split_whitespace();
            let oid = fields.next().ok_or("コミット ID が見つかりません")?;
            let parent = fields.next();
            if fields.next().is_some() {
                return Err("Squash できるのは、先端までの履歴が直線の範囲です".into());
            }
            if selected.remove(oid) {
                newest.get_or_insert(oid);
                if selected.is_empty() {
                    range = newest.map(|newest| (newest, oid, parent));
                    break;
                }
            } else if newest.is_some() {
                return Err("連続するコミットを選択してください".into());
            }
        }
        let (newest, oldest, parent) =
            range.ok_or("現在のブランチ上のコミットを選択してください")?;
        // The checked range is linear. If any newer commit is reachable from
        // a remote ref, the oldest rewritten commit is also reachable.
        self.check_rewrite(&[oldest.into()])?;
        let tree = format!("{newest}^{{tree}}");
        let mut args = vec!["commit-tree", &tree, "-F", "-"];
        if let Some(parent) = parent {
            args.extend(["-p", parent]);
        }
        if self
            .git
            .text(&["config", "--bool", "--get", "commit.gpgsign"])
            .as_deref()
            == Ok("true")
        {
            args.push("-S");
        }
        let new = decode(&self.git.input(&args, message.as_bytes())?)
            .trim()
            .to_owned();
        if newest == head {
            let branch = self.branch().ok_or("作業ブランチが切り替わりました")?;
            self.git
                .write(&["update-ref", "-m", "Gitrin squash", &branch, &new, &head])?;
        } else {
            self.git.write(&[
                "rebase",
                "--no-autostash",
                "--no-rebase-merges",
                "--onto",
                &new,
                newest,
            ])?;
        }
        Ok(())
    }

    fn pick(&self, operation: &str, oid: &str, parent: Option<usize>) -> Result<()> {
        self.clean()?;
        let commit = self.commit(oid)?;
        let mut args = vec![operation, "--no-edit"];
        let mainline;
        if commit.parents.len() > 1 {
            let index = parent
                .filter(|index| *index < commit.parents.len())
                .ok_or("基準にする親を選択してください")?;
            mainline = (index + 1).to_string();
            args.extend(["-m", &mainline]);
        }
        args.push(&commit.oid);
        self.git.write(&args)?;
        Ok(())
    }

    fn revert_through(&self, oid: &str, expected: &HistoryTarget) -> Result<()> {
        self.clean()?;
        let head = self.checked_tip(Some(expected))?;
        let target = self.commit(oid)?;
        if target.oid == head
            || !self
                .git
                .text(&["rev-list", "--first-parent", &head, "--"])?
                .lines()
                .any(|oid| oid == target.oid)
        {
            return Err("現在のブランチの先頭より前にある、第一親の履歴上のコミットを選択してください".into());
        }
        let base = match target.parents.first() {
            Some(parent) => parent.clone(),
            None => decode(&self.git.input(&["mktree"], b"")?).trim().into(),
        };
        let patch = self.git.read(&[
            "diff", "--binary", "--full-index", "--no-renames", "--no-ext-diff", "--no-textconv",
            "--no-relative", "--no-color", "--ignore-submodules=none", "--submodule=short",
            "--src-prefix=a/", "--dst-prefix=b/", &head, &base, "--",
        ])?;
        if patch.is_empty() {
            return Err("この範囲に打ち消す変更がありません".into());
        }
        self.checked_tip(Some(expected))?;
        let apply = ["apply", "--index", "--whitespace=nowarn"];
        self.git.input(&apply, &patch)?;
        let message = format!(
            "Revert through \"{}\"\n\nThis reverts the changes from {} through {}.\n",
            target.title, target.oid, head
        );
        if let Err(error) = self.git.input(&["commit", "--cleanup=verbatim", "-F", "-"], message.as_bytes()) {
            let rollback = if self.head().as_deref() == Some(&head) {
                self.git.input(&["apply", "--index", "--whitespace=nowarn", "--reverse"], &patch)
            } else {
                Err("HEAD が変わりました".into())
            };
            return Err(match rollback {
                Ok(_) => error,
                Err(rollback) => format!("{error}\n打ち消しを元に戻せませんでした\nChanges で状態を確認してください\n{rollback}"),
            });
        }
        Ok(())
    }

    fn stage(
        &self,
        path: &str,
        staged: bool,
        expected: Option<&str>,
        lines: &[usize],
    ) -> Result<()> {
        let Some(expected) = expected else {
            return self.update_index(&[path.to_owned()], staged, false, None);
        };
        check_path(path)?;
        let file = self
            .status()?
            .into_iter()
            .find(|file| file.path == path)
            .ok_or("変更ファイルが見つかりません")?;
        if file.conflict {
            return Err("競合の解決操作を使ってください".into());
        }
        if file.submodule {
            return Err("サブモジュールはファイル単位で操作してください".into());
        }
        if file.old_path.is_some() && (staged || file.unstaged == 'R') {
            return Err("改名はファイル単位で操作してください".into());
        }
        let current = self.diff(&DiffSource::Working { staged }, path, None)?;
        if expected != current {
            return Err("差分が更新されました\n選び直してください".into());
        }
        let patch = patch::select(&current, path, staged, lines)?;
        self.git.input(
            &[
                "apply",
                "--cached",
                "--unidiff-zero",
                "--whitespace=nowarn",
                "-",
            ],
            patch.as_bytes(),
        )?;
        Ok(())
    }

    fn discard_all(&self, head: Option<String>, branch: Option<String>, expected: &str, directory: Option<&str>, path: Option<&str>) -> Result<OperationOutcome> {
        let operation = self.operation();
        let (mut files, version) = self.versioned_changes()?;
        if version != expected || self.head() != head || self.branch() != branch || self.operation() != operation {
            return Ok(OperationOutcome::DiscardChanged);
        }

        let selected_path = path.map(|path| path.trim_end_matches('/'));
        let selected = |file_path: &str| in_directory(directory, file_path)
            && selected_path.is_none_or(|path| file_path.trim_end_matches('/') == path);
        let old_paths: BTreeSet<_> = if path.is_some() || directory.is_some() {
            files.iter().filter(|file| selected(&file.path)).filter_map(|file| file.old_path.as_deref())
                .map(|path| path.trim_end_matches('/').to_owned()).collect()
        } else {
            BTreeSet::new()
        };
        let affected = |path: &str| selected(path) || old_paths.contains(path.trim_end_matches('/'));

        let abort = operation.filter(|_| directory.is_none() && path.is_none());
        if let Some(operation) = abort {
            self.abort_operation(operation, true).map_err(|error| {
                format!("{operation} の中止に失敗しました\n一括破棄には進みませんでした\n{error}")
            })?;
            if let Some(remaining) = self.operation() {
                return Err(format!("{remaining} が進行中です\n一括破棄には進みませんでした"));
            }
            self.clear_conflict_records();
        }

        let result = (|| {
            let mut head = head;
            if abort.is_some() {
                head = self.head();
                files = self.status()?;
            }
            let submodules: BTreeSet<_> = files.iter()
                .filter(|file| file.submodule || (file.unstaged == '?' && file.path.ends_with('/')))
                .flat_map(|file| std::iter::once(file.path.as_str()).chain(file.old_path.as_deref()))
                .map(|path| path.trim_end_matches('/'))
                .collect();
            let protected = |path: &str| {
                submodules.contains(path.trim_end_matches('/'))
                    || path.match_indices('/').any(|(index, _)| submodules.contains(&path[..index]))
            };
            let includes_module = |path: &str| {
                let prefix = format!("{path}/");
                submodules.range(prefix.as_str()..).next().is_some_and(|module| module.starts_with(&prefix))
            };
            let can_restore = |path: &str| !protected(path) && !includes_module(path);
            let in_scope = |file: &&FileChange| selected(&file.path);
            let ordinary: Vec<_> = files.iter().filter(in_scope).filter(|file| {
                can_restore(&file.path) && file.old_path.as_deref().is_none_or(can_restore)
            }).collect();
            self.discard_files(&ordinary, head.as_deref(), true, false)?;

            let restore_refs = files.iter().filter(in_scope).filter(|file| file.submodule && (file.conflict || file.staged != '.'))
                .flat_map(|file| std::iter::once(file.path.as_str()).chain(file.old_path.as_deref()))
                .collect();
            self.restore_discarded_paths(restore_refs, head.as_deref(), false, true)?;

            let remaining = self.status()?;
            let remaining = remaining.iter().filter(|file| affected(&file.path));
            let paths: BTreeSet<_> = remaining.clone()
                .filter(|file| file.submodule || protected(&file.path))
                .map(|file| file.path.trim_end_matches('/').to_owned())
                .collect();
            if remaining.into_iter().any(|file| !file.submodule && !protected(&file.path)) {
                return Err("一括破棄後に変更が残りました".into());
            }
            Ok(if paths.is_empty() {
                OperationOutcome::Completed
            } else {
                OperationOutcome::DiscardedWithSubmodules { paths: paths.into_iter().collect() }
            })
        })();

        result.map_err(|error: String| {
            let mut message = match abort {
                Some(operation) => format!("{operation} を中止しました\n一括破棄を完了できませんでした"),
                None => "一括破棄を完了できませんでした".into(),
            };
            message.push_str(&format!("\n{error}"));
            if let Ok(remaining) = self.status() {
                let paths: BTreeSet<_> = remaining.iter().map(|file| file.path.as_str())
                    .filter(|path| affected(path)).collect();
                if !paths.is_empty() {
                    message.push_str(&format!("\n残っている変更\n{}", paths.into_iter().collect::<Vec<_>>().join("\n")));
                }
            }
            message
        })
    }

    fn discard(&self, files: &[FileChange], head: Option<&str>, all: bool, worktree_only: bool, directory: Option<&str>) -> Result<()> {
        let current = self.status()?;
        let matches = if all {
            current == files
        } else {
            matches!(files, [file] if current.contains(file))
        };
        if !matches || self.head().as_deref() != head {
            return Err("変更が更新されました\n対象を確認し直してください".into());
        }
        let files = files.iter().filter(|file| {
            in_directory(directory, &file.path)
                && (file.unstaged != 'R' || file.old_path.as_deref().is_none_or(|old| in_directory(directory, old)))
        }).collect::<Vec<_>>();
        self.discard_files(&files, head, all, worktree_only)
    }

    fn discard_files(&self, files: &[&FileChange], head: Option<&str>, all: bool, worktree_only: bool) -> Result<()> {
        let untracked: BTreeSet<_> = files
            .iter()
            .filter(|file| file.unstaged == '?')
            .map(|file| file.path.as_str())
            .collect();
        let mut restore = BTreeSet::new();
        let mut trash = BTreeSet::new();
        let mut directories = BTreeSet::new();
        let mut file_exists = |path| {
            let metadata = fs::symlink_metadata(self.root.join(path));
            if all && !worktree_only {
                match &metadata {
                    Ok(info) if info.is_dir() => {
                        directories.insert(path);
                        return Ok(false);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => return Ok(false),
                    _ => {}
                }
            }
            discard_file_exists(metadata)
        };
        for file in files {
            check_path(&file.path)?;
            if worktree_only && (file.unstaged == '.' || file.conflict || file.submodule) {
                if all { continue; }
                return Err("このファイルの未ステージ変更は破棄できません".into());
            }
            if file.submodule {
                return Err("サブモジュールの変更は外部から破棄してください".into());
            }

            let path = self.root.join(&file.path);
            let exists = file_exists(file.path.as_str())?;
            if file.conflict {
                let head = head.ok_or("HEAD がありません")?;
                if exists && self.git.read(&["ls-tree", "-z", head, "--", &file.path])?.is_empty() {
                    check_trash_parent(&path)?;
                    trash.insert(path);
                }
                restore.insert(file.path.as_str());
                continue;
            }
            if file.staged == 'D' && exists && !untracked.contains(file.path.as_str()) {
                return Err(
                    "削除を Stage したパスにファイルが存在します\n先にファイルを移動してください"
                        .into(),
                );
            }

            let renamed = (!worktree_only && file.staged == 'R') || file.unstaged == 'R';
            if renamed {
                let old_path = file
                    .old_path
                    .as_deref()
                    .ok_or("改名前のパスが見つかりません")?;
                check_path(old_path)?;
                if file_exists(old_path)? && !untracked.contains(old_path)
                {
                    return Err(
                        "改名前のパスにファイルが存在します\n先にファイルを移動してください"
                            .into(),
                    );
                }
                restore.insert(old_path);
            }
            if file.unstaged != '?' {
                restore.insert(file.path.as_str());
            }
            if exists
                && (matches!(file.unstaged, '?' | 'A')
                    || (!worktree_only && matches!(file.staged, 'A' | 'C'))
                    || renamed)
            {
                check_trash_parent(&path)?;
                trash.insert(path);
            }
        }

        if !trash.is_empty() {
            trash_files(trash.iter())?;
        }
        // Git can replace an empty directory with a tracked file. Preserve any
        // remaining contents, including ignored files outside the discard list.
        let mut blocked = Vec::new();
        for path in directories {
            if restore.contains(path) && directory_has_files(&self.root.join(path))? {
                restore.remove(path);
                blocked.push(path);
            }
        }
        self.restore_discarded_paths(restore, head, worktree_only, false).map_err(|error| {
            if trash.is_empty() {
                error
            } else {
                format!("新規ファイルはゴミ箱にあります\nGit の変更を戻せませんでした\n{error}")
            }
        })?;
        if !blocked.is_empty() {
            return Err(format!("フォルダ内に残したファイルがあるため復元できませんでした\n{}", blocked.join("\n")));
        }
        Ok(())
    }

    fn restore_discarded_paths(
        &self,
        paths: BTreeSet<&str>,
        head: Option<&str>,
        worktree_only: bool,
        index_only: bool,
    ) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let source = head.map(|oid| format!("--source={oid}"));
        let mut args = if worktree_only {
            vec!["restore", "--worktree", "--no-recurse-submodules"]
        } else if let Some(source) = source.as_deref() {
            let mut args = vec!["restore", "--staged", "--no-recurse-submodules", source];
            if !index_only {
                args.push("--worktree");
            }
            args
        } else {
            vec!["rm", "-q", "--cached", "-f"]
        };
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        let input: Vec<_> = paths.into_iter().flat_map(|path| path.bytes().chain([0])).collect();
        self.git.input(&args, &input).map(|_| ())
    }

    pub(crate) fn commit_with_plan(&self, args: &[&str], message: &str, whole: &[String], partial: &[PlannedLines], require_all: bool) -> Result<Vec<String>> {
        // Git also uses index.lock as the candidate index during a partial commit.
        // Publish it only after hooks and the commit itself succeed.
        let index = self.git_dir.join("index");
        let lock = self.git_dir.join("index.lock");
        let io_error = |error| format!("コミット用インデックスを準備できませんでした\n{error}");
        fs::OpenOptions::new().write(true).create_new(true).open(&lock).map_err(io_error)?;
        let lock = tempfile::TempPath::try_from_path(lock).map_err(io_error)?;
        let candidate = Repository { git: self.git.with_index(&lock), ..self.clone() };
        match fs::copy(&index, &lock) {
            Ok(_) => (),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                candidate.git.write(&["read-tree", "--empty"])?;
            }
            Err(err) => return Err(io_error(err)),
        }
        candidate.idle()?;
        let mut paths: BTreeSet<_> = whole.iter().collect();
        for plan in partial {
            if !paths.insert(&plan.path) || plan.lines.is_empty() {
                return Err("行のステージ予定が不正です".into());
            }
            candidate.stage(&plan.path, false, Some(&plan.patch), &plan.lines)
                .map_err(|error| format!("{}\n{error}", plan.path))?;
        }
        if !whole.is_empty() {
            candidate.update_index(whole, false, true, None)?;
        }
        if require_all {
            let remaining: Vec<_> = candidate.status()?.into_iter()
                .filter(|file| file.unstaged != '.' || file.conflict)
                .map(|file| file.path).collect();
            if !remaining.is_empty() { return Ok(remaining); }
        }
        candidate.git.input(args, message.as_bytes())?;
        lock.persist(&index).map_err(|failure| {
            let error = failure.error;
            let recovery = failure.path.keep().map(|path| path.display().to_string()).unwrap_or_default();
            format!("コミットを作成しましたが、インデックスの反映に失敗しました\n{error}\n{recovery}")
        })?;
        Ok(Vec::new())
    }

    fn reset_tracking(&self, root: &str, directory: Option<&str>) -> Result<()> {
        if Path::new(root) != self.root {
            return Err("ワークツリーが切り替わりました".into());
        }
        let io_error = |error| format!("Git インデックスを更新できませんでした\n{error}");
        let index = self.git_dir.join("index");
        let lock = self.git_dir.join("index.lock");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(io_error)?;
        let lock = tempfile::TempPath::try_from_path(lock).map_err(io_error)?;
        self.idle()?;
        if self.git.text(&[
            "config",
            "--type=bool",
            "--default=false",
            "--get",
            "core.sparseCheckout",
        ])? == "true"
        {
            return Err("スパースチェックアウト中は追跡対象をリセットできません".into());
        }
        // Rebuild the selected part of a temporary index, then publish it under Git's lock.
        let temp = tempfile::tempdir_in(&self.git_dir).map_err(io_error)?;
        let fresh = temp.path().join("index");
        let env = [("GIT_INDEX_FILE", pathname(&fresh)?.to_owned())];
        if directory.is_some() && index.try_exists().map_err(io_error)? {
            fs::copy(&index, &fresh).map_err(io_error)?;
        } else {
            self.git.input_with_env(&["-c", "core.splitIndex=false", "read-tree", "--empty"], b"", &env)?;
        }
        if let Some(directory) = directory {
            self.git.input_with_env(&["-c", "core.splitIndex=false", "rm", "--cached", "-rf", "--ignore-unmatch", "--", directory], b"", &env)?;
        }
        let scope = directory.unwrap_or(".");
        if directory.is_none() || !self.git.input_with_env(
            &["ls-files", "--others", "--exclude-standard", "--directory", "--no-empty-directory", "-z", "--", scope],
            b"", &env,
        )?.is_empty() {
            self.git.input_with_env(&["-c", "core.splitIndex=false", "add", "-A", "--", scope], b"", &env)?;
        }
        fs::copy(fresh, &lock).map_err(io_error)?;
        lock.persist(index).map_err(|error| io_error(error.error))
    }

    fn update_index(&self, paths: &[String], staged: bool, allow_unchanged: bool, directory: Option<&str>) -> Result<()> {
        let requested: BTreeSet<_> = paths.iter().map(String::as_str).collect();
        let files = self.status()?;
        let mut pathspecs = BTreeSet::new();
        for file in &files {
            if !requested.contains(file.path.as_str()) || !in_directory(directory, &file.path) {
                continue;
            }
            if file.conflict {
                return Err("競合の解決操作を使ってください".into());
            }
            if (if staged { file.staged } else { file.unstaged }) == '.' {
                continue;
            }
            let old = file.old_path.as_deref().filter(|_| staged || file.unstaged == 'R');
            if old.is_some_and(|path| !in_directory(directory, path)) {
                continue;
            }
            pathspecs.extend(std::iter::once(file.path.as_str()).chain(old));
        }
        if pathspecs.is_empty() {
            return if allow_unchanged {
                Ok(())
            } else {
                Err("変更ファイルが見つかりません".into())
            };
        }
        let mut input = Vec::new();
        for path in pathspecs {
            check_path(path)?;
            input.extend_from_slice(path.as_bytes());
            input.push(0);
        }
        let mut args = if !staged {
            vec!["add", "-A"]
        } else if self.head().is_some() {
            vec!["reset", "-q", "HEAD"]
        } else {
            vec!["rm", "-q", "--cached", "-f"]
        };
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        self.git.input(&args, &input)?;
        Ok(())
    }
}

fn check_directory(directory: Option<&str>) -> Result<Option<&str>> {
    if let Some(directory) = directory {
        let path = directory.strip_suffix('/').ok_or("ディレクトリを指定してください")?;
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

fn trash_files(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<()> {
    #[cfg(target_os = "macos")]
    let result = {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::new();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete_all(paths)
    };
    #[cfg(not(target_os = "macos"))]
    let result = trash::delete_all(paths);
    result.map_err(|error| format!("ゴミ箱への移動を完了できませんでした\nゴミ箱と変更ファイル一覧を確認してください\n{error}"))
}

fn preserve_replaced_conflict(path: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    if metadata.is_symlink() {
        check_trash_parent(path)?;
        return trash_files([path]);
    }
    if metadata.is_file() {
        check_trash_parent(path)?;
        let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
        let backup = temp.path().join(path.file_name().ok_or("ファイル名が見つかりません")?);
        fs::copy(path, &backup).map_err(|error| error.to_string())?;
        trash_files([backup])?;
    }
    Ok(())
}

fn discard_file_exists(metadata: std::io::Result<fs::Metadata>) -> Result<bool> {
    match metadata {
        Ok(info) if info.is_file() || info.is_symlink() => Ok(true),
        Ok(_) => Err("通常ファイルとシンボリックリンクだけを破棄できます".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn directory_has_files(path: &Path) -> Result<bool> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", path.display()))?;
        let kind = entry.file_type().map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if !kind.is_dir() || directory_has_files(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_trash_parent(path: &Path) -> Result<()> {
    let parent = path.parent().ok_or("ファイルのフォルダが見つかりません")?;
    for ancestor in parent.ancestors() {
        let info = fs::symlink_metadata(ancestor).map_err(|error| {
            format!("フォルダを開けません\n{}\n{error}", ancestor.display())
        })?;
        if info.is_symlink() {
            return Err("リンク経由のファイルはゴミ箱に移動できません".into());
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn trash_rejects_symlink_ancestors_but_accepts_a_symlink_as_the_item() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("target/nested")).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(root.join("target"), &link).unwrap();

    assert!(check_trash_parent(&link.join("nested/file")).is_err());
    assert!(check_trash_parent(&link).is_ok());
}

fn message(title: &str, body: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() || title.contains(['\n', '\r', '\0']) || body.contains('\0') {
        return Err("コミットのタイトルを 1 行で入力してください".into());
    }
    Ok(if body.trim().is_empty() {
        format!("{title}\n")
    } else {
        format!("{title}\n\n{}\n", body.trim_end())
    })
}

pub fn init(path: &Path) -> Result<Repository> {
    let git = Git::new(path);
    git.write(&["init"])?;
    Repository::open(path)
}

pub fn clone(url: &str, path: &Path, cancel: &AtomicBool) -> Result<Repository> {
    let parent = path.parent().ok_or("Clone 先を指定してください")?;
    if url.trim().is_empty() || !path.is_absolute() {
        return Err("URL と Clone 先の絶対パスを指定してください".into());
    }
    Git::new(parent).network(&["clone", "--", url, pathname(path)?], cancel)?;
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
