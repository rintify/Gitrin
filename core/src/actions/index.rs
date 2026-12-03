use super::in_directory;
use crate::{
    git::{pathname, Result},
    model::{DiffSource, FileChange, PlannedLines},
    patch,
    repository::{check_path, Repository},
};
use std::{collections::BTreeSet, fs, path::Path};

impl Repository {
    pub(super) fn stage_all_changes(
        &self,
        files: &[FileChange],
        head: Option<&str>,
        unstage: bool,
    ) -> Result<()> {
        if self.status()? != files || self.head().as_deref() != head {
            return Err("変更が更新されました\n対象を確認し直してください".into());
        }
        let paths = files
            .iter()
            .filter(|file| file.conflict || has_index_change(file, unstage))
            .flat_map(|file| {
                std::iter::once(file.path.as_str()).chain(old_path_for_index_update(file, unstage))
            });
        let input = checked_pathspecs(paths)?;
        if input.is_empty() {
            return Ok(());
        }
        let source;
        let mut args = if unstage {
            source = format!("--source={}", head.ok_or("HEAD がありません")?);
            vec!["restore", "--staged", source.as_str()]
        } else {
            vec!["add", "-A"]
        };
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        self.git.input(&args, &input)?;
        Ok(())
    }

    pub(super) fn stage(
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

    pub(crate) fn commit_with_plan(
        &self,
        args: &[&str],
        message: &str,
        whole: &[String],
        partial: &[PlannedLines],
        remaining_changes: Option<fn(&Repository) -> Result<Vec<FileChange>>>,
    ) -> Result<Vec<String>> {
        let (candidate, lock) = self.lock_commit_index()?;
        candidate.idle()?;
        candidate.apply_commit_plan(whole, partial)?;
        if let Some(remaining_changes) = remaining_changes {
            let remaining: Vec<_> = remaining_changes(&candidate)?.into_iter()
                .filter(|file| file.unstaged != '.' || file.conflict)
                .map(|file| file.path)
                .collect();
            if !remaining.is_empty() {
                return Ok(remaining);
            }
        }
        candidate.git.input(args, message.as_bytes())?;
        self.publish_commit_index(lock)?;
        Ok(Vec::new())
    }

    pub(super) fn publish_commit_index(&self, lock: tempfile::TempPath) -> Result<()> {
        lock.persist(self.git_dir.join("index")).map_err(|failure| {
            let error = failure.error;
            let recovery = failure
                .path
                .keep()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            format!(
                "コミットを作成しましたが、インデックスの反映に失敗しました\n{error}\n{recovery}"
            )
        })
    }

    pub(super) fn lock_commit_index(&self) -> Result<(Repository, tempfile::TempPath)> {
        // Git also uses index.lock as the candidate index during a partial commit.
        // Publish it only after hooks and the commit itself succeed.
        let index = self.git_dir.join("index");
        let lock = self.git_dir.join("index.lock");
        let io_error = |error| format!("コミット用インデックスを準備できませんでした\n{error}");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(io_error)?;
        let lock = tempfile::TempPath::try_from_path(lock).map_err(io_error)?;
        let candidate = Repository {
            git: self.git.with_index(&lock),
            ..self.clone()
        };
        match fs::copy(&index, &lock) {
            Ok(_) => (),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                candidate.git.write(&["read-tree", "--empty"])?;
            }
            Err(err) => return Err(io_error(err)),
        }
        Ok((candidate, lock))
    }

    pub(super) fn apply_commit_plan(&self, whole: &[String], partial: &[PlannedLines]) -> Result<()> {
        let mut paths: BTreeSet<_> = whole.iter().collect();
        for plan in partial {
            if !paths.insert(&plan.path) || plan.lines.is_empty() {
                return Err("行のステージ予定が不正です".into());
            }
            self.stage(&plan.path, false, Some(&plan.patch), &plan.lines)
                .map_err(|error| format!("{}\n{error}", plan.path))?;
        }
        if !whole.is_empty() {
            self.update_index(whole, false, true, None)?;
        }
        Ok(())
    }

    pub(super) fn reset_tracking(&self, root: &str, directory: Option<&str>) -> Result<()> {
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
            self.git.input_with_env(
                &["-c", "core.splitIndex=false", "read-tree", "--empty"],
                b"",
                &env,
            )?;
        }
        if let Some(directory) = directory {
            self.git.input_with_env(
                &[
                    "-c",
                    "core.splitIndex=false",
                    "rm",
                    "--cached",
                    "-rf",
                    "--ignore-unmatch",
                    "--",
                    directory,
                ],
                b"",
                &env,
            )?;
        }
        let scope = directory.unwrap_or(".");
        if directory.is_none()
            || !self
                .git
                .input_with_env(
                    &[
                        "ls-files",
                        "--others",
                        "--exclude-standard",
                        "--directory",
                        "--no-empty-directory",
                        "-z",
                        "--",
                        scope,
                    ],
                    b"",
                    &env,
                )?
                .is_empty()
        {
            self.git.input_with_env(
                &["-c", "core.splitIndex=false", "add", "-A", "--", scope],
                b"",
                &env,
            )?;
        }
        fs::copy(fresh, &lock).map_err(io_error)?;
        lock.persist(index).map_err(|error| io_error(error.error))
    }

    pub(super) fn update_index(
        &self,
        paths: &[String],
        staged: bool,
        allow_unchanged: bool,
        directory: Option<&str>,
    ) -> Result<()> {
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
            if !has_index_change(file, staged) {
                continue;
            }
            let old = old_path_for_index_update(file, staged);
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
        let input = checked_pathspecs(pathspecs)?;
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

fn has_index_change(file: &FileChange, unstage: bool) -> bool {
    let status = if unstage { file.staged } else { file.unstaged };
    status != '.'
}

fn old_path_for_index_update(file: &FileChange, unstage: bool) -> Option<&str> {
    // A staged rename has already removed its source from the index.
    file.old_path
        .as_deref()
        .filter(|_| unstage || file.unstaged == 'R')
}

fn checked_pathspecs<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    for path in paths {
        check_path(path)?;
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    Ok(input)
}
