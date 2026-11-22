use crate::{
    git::{decode, pathname, Result},
    model::{Commit, HistoryTarget},
    Repository,
};
use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

impl Repository {
    pub(super) fn revert_through(&self, oid: &str, expected: &HistoryTarget) -> Result<()> {
        self.clean()?;
        let head = self.checked_tip(Some(expected))?;
        let target = self.revert_range_start(oid, &head)?;
        let base = match target.parents.first() {
            Some(parent) => parent.clone(),
            None => decode(&self.git.input(&["mktree"], b"")?).trim().into(),
        };
        let patch = self.git.read(&[
            "diff",
            "--binary",
            "--full-index",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-color",
            "--ignore-submodules=none",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &head,
            &base,
            "--",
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
        if let Err(error) = self.git.input(
            &["commit", "--cleanup=verbatim", "-F", "-"],
            message.as_bytes(),
        ) {
            let rollback = if self.head().as_deref() == Some(&head) {
                self.git.input(
                    &["apply", "--index", "--whitespace=nowarn", "--reverse"],
                    &patch,
                )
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

    pub(crate) fn check_revert_range(&self, oid: &str, expected: &HistoryTarget) -> Result<()> {
        let head = self.checked_tip(Some(expected))?;
        self.revert_range_start(oid, &head).map(|_| ())
    }

    pub(crate) fn revert_range_after_save(
        &self,
        oid: &str,
        expected: &HistoryTarget,
        saved_head: &str,
    ) -> Result<()> {
        let saved_target = HistoryTarget {
            branch: expected.branch.clone(),
            head: saved_head.into(),
        };
        self.checked_tip(Some(&saved_target))?;
        // A commit hook can create an ignored file after the pre-save check.
        let start = self.revert_range_start(oid, &expected.head)?;

        // Revert the original net change against the new commit, using Git's
        // sequencer so any overlap with the saved work can be resolved.
        let tree = format!("{}^{{tree}}", expected.head);
        let title = format!("{} から {} までの変更", start.title, &expected.head[..8]);
        let mut args = vec!["commit-tree", &tree, "-m", &title];
        if let Some(parent) = start.parents.first() {
            args.extend(["-p", parent]);
        }
        let aggregate = self.git.text(&args)?;
        self.pick("revert", &aggregate, None)
    }

    fn revert_range_start(&self, oid: &str, head: &str) -> Result<Commit> {
        let target = self.commit(oid)?;
        if target.oid == head
            || !self
                .git
                .text(&["rev-list", "--first-parent", head, "--"])?
                .lines()
                .any(|oid| oid == target.oid)
        {
            return Err(
                "現在のブランチの先頭より前にある、第一親の履歴上のコミットを選択してください"
                    .into(),
            );
        }
        if let Some(parent) = target.parents.first() {
            self.check_revert_destinations(head, parent)?;
        }
        Ok(target)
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
                return Err(format!(
                    "範囲 Revert の復元先に無視対象のファイルがあります\n先に移動してください\n{}",
                    String::from_utf8_lossy(path)
                ));
            }
        }
        Ok(())
    }
}
