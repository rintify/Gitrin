use super::worktree_files::{check_parent_directories, file_or_symlink_exists, trash_files};
use crate::{
    git::{decode, Result},
    model::{ConflictFileAction, ConflictSide, FileChange},
    repository::{check_path, Repository},
};
use std::{fs, path::Path};

impl Repository {
    pub(super) fn conflict_file(
        &self,
        file: &FileChange,
        head: Option<&str>,
        action: ConflictFileAction,
    ) -> Result<()> {
        let path = file.path.as_str();
        check_path(path)?;
        if !file.conflict || self.head().as_deref() != head || !self.status()?.contains(file) {
            return Err("競合状態が更新されました\n対象を確認し直してください".into());
        }
        self.apply_conflict_file(file, head, action)
    }

    pub(super) fn apply_conflict_file(
        &self,
        file: &FileChange,
        head: Option<&str>,
        action: ConflictFileAction,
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
                    && self.accept_remaining_conflict_blocks(path, side)?
                {
                    return Ok(());
                }
                if !self.restore_conflict_side(file, stage, git_side, true)? {
                    self.git.write(&["add", "--", path])?;
                }
            }
            Current => {
                self.restore_conflict_side(file, 2, "--ours", false)?;
            }
            Incoming => {
                self.restore_conflict_side(file, 3, "--theirs", false)?;
            }
            Delete => self.stage_conflict_deletion(file)?,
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

    // Returns true if adopting this side resolved the index entry directly.
    fn restore_conflict_side(
        &self,
        file: &FileChange,
        stage: u8,
        side: &str,
        preserve_work: bool,
    ) -> Result<bool> {
        if file.conflict_stages & (1 << (stage - 1)) == 0 {
            self.stage_conflict_deletion(file)?;
            return Ok(true);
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
                        let cacheinfo = format!("160000,{oid},{path}");
                        self.git
                            .write(&["update-index", "--add", "--cacheinfo", &cacheinfo])?;
                        return Ok(true);
                    }
                }
            }
        }
        if preserve_work {
            preserve_replaced_conflict(&self.root.join(path))?;
        }
        self.git.write(&[
            "restore",
            "--worktree",
            side,
            "--no-recurse-submodules",
            "--",
            path,
        ])?;
        Ok(false)
    }

    fn stage_conflict_deletion(&self, file: &FileChange) -> Result<()> {
        if file.submodule {
            self.git
                .write(&["update-index", "--force-remove", "--", &file.path])?;
        } else {
            let target = self.root.join(&file.path);
            if file_or_symlink_exists(fs::symlink_metadata(&target))? {
                check_parent_directories(&target)?;
                trash_files([target.as_path()])?;
            }
            self.git.write(&["add", "-A", "--", &file.path])?;
        }
        Ok(())
    }

    pub(super) fn reopen_conflict(&self, path: &str, head: Option<&str>) -> Result<()> {
        check_path(path)?;
        if self.head().as_deref() != head
            || self
                .status()?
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
}

fn preserve_replaced_conflict(path: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    if metadata.is_symlink() {
        check_parent_directories(path)?;
        return trash_files([path]);
    }
    if metadata.is_file() {
        check_parent_directories(path)?;
        let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
        let backup = temp
            .path()
            .join(path.file_name().ok_or("ファイル名が見つかりません")?);
        fs::copy(path, &backup).map_err(|error| error.to_string())?;
        trash_files([backup])?;
    }
    Ok(())
}
