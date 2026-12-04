use super::worktree_files::{check_parent_directories, file_or_symlink_exists, trash_files};
use crate::{
    git::{decode, Result},
    model::{ConflictFileAction, ConflictSide, FileChange},
    repository::{check_path, nul_paths, Repository},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Worktree and index writes collected while resolving conflicts, so many files
/// are restored, staged and moved to the Trash with one Git process per kind.
#[derive(Default)]
pub(super) struct ConflictWrites {
    trash: Vec<PathBuf>,
    backups: Option<tempfile::TempDir>,
    /// Paths to restore from one side, and whether to stage each after the restore.
    restore_ours: Vec<(String, bool)>,
    restore_theirs: Vec<(String, bool)>,
    add: Vec<String>,
    add_removed: Vec<String>,
}

impl Repository {
    pub(super) fn conflict_file(
        &self,
        file: &FileChange,
        head: Option<&str>,
        action: ConflictFileAction,
    ) -> Result<()> {
        let path = file.path.as_str();
        check_path(path)?;
        if !file.conflict || self.head().as_deref() != head || !self.status_of(&[path])?.contains(file) {
            return Err("競合状態が更新されました\n対象を確認し直してください".into());
        }
        let mut writes = ConflictWrites::default();
        self.apply_conflict_file(file, head, action, &mut writes)?;
        self.flush_conflict_writes(writes)
    }

    /// Runs the collected writes. A restored side is staged only if its restore succeeded, and
    /// paths resolved another way are staged even when a restore fails, so no file is left between
    /// a changed worktree and an unchanged index without being named in the error.
    pub(super) fn flush_conflict_writes(&self, writes: ConflictWrites) -> Result<()> {
        if !writes.trash.is_empty() {
            trash_files(writes.trash.iter())?;
        }
        let pathspec = ["--pathspec-from-file=-", "--pathspec-file-nul"];
        let run = |flags: &[&str], paths: &[String]| {
            if paths.is_empty() {
                return Ok(());
            }
            let mut args = flags.to_vec();
            args.extend(pathspec);
            self.git.input(&args, &nul_paths(paths.iter().map(String::as_str))).map(drop)
        };
        let failed = |verb: &str, paths: &[String], error: String| {
            let mut listed: Vec<_> = paths.iter().take(5).map(String::as_str).collect();
            if paths.len() > listed.len() {
                listed.push("…");
            }
            format!("{} 件のファイルを{verb}できませんでした\n{}\n{error}", paths.len(), listed.join("\n"))
        };
        let mut errors = Vec::new();
        let mut add = writes.add;
        for (side, entries) in [("--ours", writes.restore_ours), ("--theirs", writes.restore_theirs)] {
            let paths: Vec<_> = entries.iter().map(|(path, _)| path.clone()).collect();
            match run(&["restore", "--worktree", side, "--no-recurse-submodules"], &paths) {
                Ok(()) => add.extend(entries.into_iter().filter(|(_, stage)| *stage).map(|(path, _)| path)),
                Err(error) => errors.push(failed("採用する側に戻", &paths, error)),
            }
        }
        if let Err(error) = run(&["add"], &add) {
            errors.push(failed("Stage", &add, error));
        }
        if let Err(error) = run(&["add", "-A"], &writes.add_removed) {
            errors.push(failed("削除として Stage", &writes.add_removed, error));
        }
        drop(writes.backups);
        if errors.is_empty() { Ok(()) } else { Err(errors.join("\n\n")) }
    }

    pub(super) fn apply_conflict_file(
        &self,
        file: &FileChange,
        head: Option<&str>,
        action: ConflictFileAction,
        writes: &mut ConflictWrites,
    ) -> Result<()> {
        use ConflictFileAction::*;
        let path = file.path.as_str();
        match action {
            ResolveCurrentContents => {
                self.git.write(&["add", "--", path])?;
                if !self
                    .git
                    .read(&["ls-files", "--unmerged", "--", path])?
                    .is_empty()
                {
                    return Err("現在の内容で競合を解決できませんでした".into());
                }
            }
            AcceptCurrent | AcceptIncoming => {
                let (stage, git_side, side) = if matches!(action, AcceptCurrent) {
                    (2, "--ours", ConflictSide::Current)
                } else {
                    (3, "--theirs", ConflictSide::Incoming)
                };
                if !file.submodule
                    && file.conflict_stages & 6 == 6
                    && self.accept_remaining_conflict_blocks(path, side, Some(&mut writes.add))?
                {
                    return Ok(());
                }
                // Adopting a side stages it once the deferred restore succeeds.
                self.restore_conflict_side(file, stage, git_side, true, writes)?;
            }
            Current => {
                self.restore_conflict_side(file, 2, "--ours", false, writes)?;
            }
            Incoming => {
                self.restore_conflict_side(file, 3, "--theirs", false, writes)?;
            }
            Delete => self.stage_conflict_deletion(file, writes)?,
            Recreate => {
                check_parent_directories(&self.root.join(path))?;
                self.restore_conflict_markers(path)?;
            }
            Unstage => {
                let head = head.ok_or("HEAD がありません")?;
                self.git.write(&[
                    "restore",
                    "--staged",
                    &format!("--source={head}"),
                    "--",
                    path,
                ])?;
            }
        }
        Ok(())
    }

    /// Restores one side of a conflict. With `adopt`, the replaced work goes to the Trash and the
    /// restored side is staged, resolving the conflict; without it only the working file changes.
    fn restore_conflict_side(
        &self,
        file: &FileChange,
        stage: u8,
        side: &str,
        adopt: bool,
        writes: &mut ConflictWrites,
    ) -> Result<()> {
        if file.conflict_stages & (1 << (stage - 1)) == 0 {
            return self.stage_conflict_deletion(file, writes);
        }
        let path = file.path.as_str();
        if file.submodule {
            let entries = self
                .git
                .read(&["ls-files", "--unmerged", "-z", "--", path])?;
            for record in decode(&entries).split('\0') {
                let Some((entry, entry_path)) = record.split_once('\t') else {
                    continue;
                };
                let mut fields = entry.split(' ');
                if let (Some("160000"), Some(oid), Some(number)) =
                    (fields.next(), fields.next(), fields.next())
                {
                    if entry_path == path && number.parse::<u8>() == Ok(stage) {
                        return self.stage_gitlink(path, oid);
                    }
                }
            }
        }
        if adopt {
            preserve_replaced_conflict(&self.root.join(path), writes)?;
        }
        let entry = (path.to_owned(), adopt);
        if side == "--ours" {
            writes.restore_ours.push(entry);
        } else {
            writes.restore_theirs.push(entry);
        }
        Ok(())
    }

    fn stage_conflict_deletion(&self, file: &FileChange, writes: &mut ConflictWrites) -> Result<()> {
        if file.submodule {
            self.git
                .write(&["update-index", "--force-remove", "--", &file.path])?;
        } else {
            let target = self.root.join(&file.path);
            if file_or_symlink_exists(fs::symlink_metadata(&target))? {
                check_parent_directories(&target)?;
                writes.trash.push(target);
            }
            writes.add_removed.push(file.path.clone());
        }
        Ok(())
    }

    pub(super) fn reopen_conflict(&self, path: &str, head: Option<&str>) -> Result<()> {
        check_path(path)?;
        if self.head().as_deref() != head
            || self
                .status_of(&[path])?
                .iter()
                .any(|file| file.path == path && file.conflict)
        {
            return Err("競合状態が更新されました\n対象を確認し直してください".into());
        }
        // Git keeps the original conflict stages in its resolve-undo index extension.
        let records = self.resolve_undo(Some(path))?;
        let mut entries = records
            .split(|&byte| byte == 0)
            .filter(|record| {
                record
                    .iter()
                    .position(|&byte| byte == b'\t')
                    .is_some_and(|tab| &record[tab + 1..] == path.as_bytes())
            })
            .peekable();
        let Some(first) = entries.peek() else {
            return Err("元の競合情報が見つかりません".into());
        };
        let oid = first
            .split(|&byte| byte == b' ')
            .nth(1)
            .ok_or("元の競合情報を読み込めません")?;
        let mut input = format!("0 {}\t{path}\0", "0".repeat(oid.len())).into_bytes();
        for entry in entries {
            input.extend_from_slice(entry);
            input.push(0);
        }
        self.git
            .input(&["update-index", "-z", "--index-info"], &input)?;
        Ok(())
    }

    pub fn conflict_text(&self, path: &str) -> Result<String> {
        check_path(path)?;
        if !self
            .status_of(&[path])?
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
}

fn preserve_replaced_conflict(path: &Path, writes: &mut ConflictWrites) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    if metadata.is_symlink() {
        check_parent_directories(path)?;
        writes.trash.push(path.to_owned());
    } else if metadata.is_file() {
        check_parent_directories(path)?;
        if writes.backups.is_none() {
            writes.backups = Some(tempfile::tempdir().map_err(|error| error.to_string())?);
        }
        // Each backup keeps its file name in its own folder so equal names do not collide.
        let folder = writes.backups.as_ref().unwrap().path().join(writes.trash.len().to_string());
        fs::create_dir(&folder).map_err(|error| error.to_string())?;
        let backup = folder.join(path.file_name().ok_or("ファイル名が見つかりません")?);
        fs::copy(path, &backup).map_err(|error| error.to_string())?;
        writes.trash.push(backup);
    }
    Ok(())
}
