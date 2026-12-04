use super::in_directory;
use super::worktree_files::{check_parent_directories, file_or_symlink_exists, trash_files};
use crate::{
    git::Result,
    model::{FileChange, OperationOutcome},
    repository::{check_path, Repository},
};
use std::{collections::BTreeSet, fs, path::Path};

impl Repository {
    pub(super) fn discard_all(
        &self,
        head: Option<String>,
        branch: Option<String>,
        expected: &str,
        directory: Option<&str>,
        path: Option<&str>,
    ) -> Result<OperationOutcome> {
        let operation = self.operation();
        let (mut files, version) = self.versioned_changes()?;
        if version != expected
            || self.head() != head
            || self.branch() != branch
            || self.operation() != operation
        {
            return Ok(OperationOutcome::DiscardChanged);
        }

        let selected_path = path.map(|path| path.trim_end_matches('/'));
        let selected = |file_path: &str| {
            in_directory(directory, file_path)
                && selected_path.is_none_or(|path| file_path.trim_end_matches('/') == path)
        };
        let old_paths: BTreeSet<_> = if path.is_some() || directory.is_some() {
            files
                .iter()
                .filter(|file| selected(&file.path))
                .filter_map(|file| file.old_path.as_deref())
                .map(|path| path.trim_end_matches('/').to_owned())
                .collect()
        } else {
            BTreeSet::new()
        };
        let affected =
            |path: &str| selected(path) || old_paths.contains(path.trim_end_matches('/'));

        let abort = operation.filter(|_| directory.is_none() && path.is_none());
        if let Some(operation) = abort {
            self.abort_operation(operation, true).map_err(|error| {
                format!("{operation} の中止に失敗しました\n一括破棄には進みませんでした\n{error}")
            })?;
            if let Some(remaining) = self.operation() {
                return Err(format!(
                    "{remaining} が進行中です\n一括破棄には進みませんでした"
                ));
            }
            self.clear_conflict_records();
        }

        let result = (|| {
            let mut head = head;
            if abort.is_some() {
                head = self.head();
                files = self.status()?;
            }
            let submodules: BTreeSet<_> = files
                .iter()
                .filter(|file| file.submodule || (file.unstaged == '?' && file.path.ends_with('/')))
                .flat_map(|file| {
                    std::iter::once(file.path.as_str()).chain(file.old_path.as_deref())
                })
                .map(|path| path.trim_end_matches('/'))
                .collect();
            let protected = |path: &str| {
                submodules.contains(path.trim_end_matches('/'))
                    || path
                        .match_indices('/')
                        .any(|(index, _)| submodules.contains(&path[..index]))
            };
            let includes_module = |path: &str| {
                let prefix = format!("{path}/");
                submodules
                    .range(prefix.as_str()..)
                    .next()
                    .is_some_and(|module| module.starts_with(&prefix))
            };
            let can_restore = |path: &str| !protected(path) && !includes_module(path);
            let in_scope = |file: &&FileChange| selected(&file.path);
            let ordinary: Vec<_> = files
                .iter()
                .filter(in_scope)
                .filter(|file| {
                    can_restore(&file.path) && file.old_path.as_deref().is_none_or(can_restore)
                })
                .collect();
            self.discard_files(&ordinary, head.as_deref(), true, false)?;

            let restore_refs = files
                .iter()
                .filter(in_scope)
                .filter(|file| file.submodule && (file.conflict || file.staged != '.'))
                .flat_map(|file| {
                    std::iter::once(file.path.as_str()).chain(file.old_path.as_deref())
                })
                .collect();
            self.restore_discarded_paths(restore_refs, head.as_deref(), false, true)?;

            let remaining = self.status()?;
            let remaining = remaining.iter().filter(|file| affected(&file.path));
            let paths: BTreeSet<_> = remaining
                .clone()
                .filter(|file| file.submodule || protected(&file.path))
                .map(|file| file.path.trim_end_matches('/').to_owned())
                .collect();
            if remaining
                .into_iter()
                .any(|file| !file.submodule && !protected(&file.path))
            {
                return Err("一括破棄後に変更が残りました".into());
            }
            Ok(if paths.is_empty() {
                OperationOutcome::Completed
            } else {
                OperationOutcome::DiscardedWithSubmodules {
                    paths: paths.into_iter().collect(),
                }
            })
        })();

        result.map_err(|error: String| {
            let mut message = match abort {
                Some(operation) => {
                    format!("{operation} を中止しました\n一括破棄を完了できませんでした")
                }
                None => "一括破棄を完了できませんでした".into(),
            };
            message.push_str(&format!("\n{error}"));
            if let Ok(remaining) = self.status() {
                let paths: BTreeSet<_> = remaining
                    .iter()
                    .map(|file| file.path.as_str())
                    .filter(|path| affected(path))
                    .collect();
                if !paths.is_empty() {
                    message.push_str(&format!(
                        "\n残っている変更\n{}",
                        paths.into_iter().collect::<Vec<_>>().join("\n")
                    ));
                }
            }
            message
        })
    }

    pub(super) fn discard(
        &self,
        files: &[FileChange],
        head: Option<&str>,
        all: bool,
        worktree_only: bool,
        directory: Option<&str>,
    ) -> Result<()> {
        let current = self.status()?;
        let matches = if all {
            current == files
        } else {
            matches!(files, [file] if current.contains(file))
        };
        if !matches || self.head().as_deref() != head {
            return Err("変更が更新されました\n対象を確認し直してください".into());
        }
        let files = files
            .iter()
            .filter(|file| {
                in_directory(directory, &file.path)
                    && (file.unstaged != 'R'
                        || file
                            .old_path
                            .as_deref()
                            .is_none_or(|old| in_directory(directory, old)))
            })
            .collect::<Vec<_>>();
        self.discard_files(&files, head, all, worktree_only)
    }

    /// The given paths that exist in a commit's tree, looked up a few hundred at a time.
    fn paths_in_tree(&self, commit: &str, paths: &[&str]) -> Result<BTreeSet<String>> {
        let mut found = BTreeSet::new();
        for chunk in paths.chunks(256) {
            let mut args = vec!["ls-tree", "-z", commit, "--"];
            args.extend(chunk);
            let output = self.git.read(&args)?;
            for record in output.split(|byte| *byte == 0) {
                if let Some(tab) = record.iter().position(|byte| *byte == b'\t') {
                    found.insert(String::from_utf8_lossy(&record[tab + 1..]).into_owned());
                }
            }
        }
        Ok(found)
    }

    fn discard_files(
        &self,
        files: &[&FileChange],
        head: Option<&str>,
        all: bool,
        worktree_only: bool,
    ) -> Result<()> {
        let untracked: BTreeSet<_> = files
            .iter()
            .filter(|file| file.unstaged == '?')
            .map(|file| file.path.as_str())
            .collect();
        let conflicted: Vec<_> = files
            .iter()
            .filter(|file| file.conflict)
            .map(|file| file.path.as_str())
            .collect();
        let in_head = if conflicted.is_empty() {
            BTreeSet::new()
        } else {
            self.paths_in_tree(head.ok_or("HEAD がありません")?, &conflicted)?
        };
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
                    Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
                        return Ok(false)
                    }
                    _ => {}
                }
            }
            file_or_symlink_exists(metadata)
        };
        for file in files {
            check_path(&file.path)?;
            if worktree_only && (file.unstaged == '.' || file.conflict || file.submodule) {
                if all {
                    continue;
                }
                return Err("このファイルの未ステージ変更は破棄できません".into());
            }
            if file.submodule {
                return Err("サブモジュールの変更は外部から破棄してください".into());
            }

            let path = self.root.join(&file.path);
            let exists = file_exists(file.path.as_str())?;
            if file.conflict {
                if exists && !in_head.contains(file.path.as_str()) {
                    check_parent_directories(&path)?;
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
                if file_exists(old_path)? && !untracked.contains(old_path) {
                    return Err(
                        "改名前のパスにファイルが存在します\n先にファイルを移動してください".into(),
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
                check_parent_directories(&path)?;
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
        self.restore_discarded_paths(restore, head, worktree_only, false)
            .map_err(|error| {
                if trash.is_empty() {
                    error
                } else {
                    format!("新規ファイルはゴミ箱にあります\nGit の変更を戻せませんでした\n{error}")
                }
            })?;
        if !blocked.is_empty() {
            return Err(format!(
                "フォルダ内に残したファイルがあるため復元できませんでした\n{}",
                blocked.join("\n")
            ));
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
        let input: Vec<_> = paths
            .into_iter()
            .flat_map(|path| path.bytes().chain([0]))
            .collect();
        self.git.input(&args, &input).map(|_| ())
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
        let kind = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if !kind.is_dir() || directory_has_files(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}
