use crate::{
    git::{decode, pathname, Result},
    model::{DiffSource, PlannedLines},
    Repository,
};
use std::fs;

impl Repository {
    // The candidate index contains exactly the normal Commit selection. A private
    // HEAD lets git commit run hooks and signing without advancing the user's ref.
    pub(super) fn commit_new_branch(
        &self,
        name: &str,
        head: Option<&str>,
        branch: Option<&str>,
        message: &str,
        plans: &[PlannedLines],
    ) -> Result<(String, Option<String>)> {
        let reference = format!("refs/heads/{name}");
        if Some(reference.as_str()) == branch
            || self.git.read(&["show-ref", "--verify", &reference]).is_ok()
        {
            return Err("同名のブランチがあります".into());
        }
        let io = |e: std::io::Error| e.to_string();
        let private = tempfile::tempdir_in(&self.git_dir).map_err(io)?;
        let config = self.git_dir.join("config.worktree");
        if config.try_exists().map_err(io)? {
            fs::copy(config, private.path().join("config.worktree")).map_err(io)?;
        }
        fs::write(private.path().join("commondir"), pathname(&self.common)?).map_err(io)?;
        fs::write(
            private.path().join("HEAD"),
            format!("{}\n", head.unwrap_or("ref: refs/worktree/initial")),
        )
        .map_err(io)?;
        let env = [
            ("GIT_DIR", pathname(private.path())?.to_owned()),
            ("GIT_WORK_TREE", pathname(&self.root)?.to_owned()),
        ];
        let planned_tree = self.git.text(&["write-tree"])?;
        self.git.input_with_env(
            &["commit", "--cleanup=verbatim", "-F", "-"],
            message.as_bytes(),
            &env,
        )?;
        let oid = decode(&self.git.input_with_env(&["rev-parse", "HEAD"], b"", &env)?)
            .trim()
            .to_owned();
        let dirty = self
            .status()?
            .iter()
            .any(|f| f.unstaged != '.' || f.conflict);
        let base = match head {
            Some(oid) => oid.to_owned(),
            None => decode(&self.git.input(&["mktree"], b"")?).trim().to_owned(),
        };
        let mut from = oid.clone();
        let mut to = base.clone();
        if dirty
            && self
                .git
                .read(&[
                    "read-tree",
                    "--recurse-submodules",
                    "-n",
                    "-m",
                    "-u",
                    &from,
                    &to,
                ])
                .is_err()
        {
            // Both selections may touch one file. Rebase only the uncommitted
            // delta onto the original tree in a disposable index first.
            self.git.write(&["add", "-u"])?;
            from = self.git.text(&["write-tree"])?;
            let residual = self.git.with_index(&private.path().join("residual"));
            residual.write(&["read-tree", &base])?;
            let committed_tree = self.git.text(&["rev-parse", &format!("{oid}^{{tree}}")])?;
            let mut patch_source = from.clone();
            if !plans.is_empty() && committed_tree == planned_tree {
                let filtered = self.git.with_index(&private.path().join("filtered"));
                filtered.write(&["read-tree", &from])?;
                let remaining = Repository {
                    git: residual.clone(),
                    ..self.clone()
                };
                for plan in plans {
                    // When the original line selection applies directly to HEAD,
                    // retain its complement, even for adjacent lines or a new file.
                    let diff =
                        remaining.diff(&DiffSource::Working { staged: false }, &plan.path, None)?;
                    if diff == plan.patch {
                        let selected: std::collections::HashSet<_> =
                            plan.lines.iter().copied().collect();
                        let lines: Vec<_> = diff
                            .lines()
                            .enumerate()
                            .skip_while(|(_, line)| !line.starts_with("@@ "))
                            .filter(|(i, line)| {
                                line.starts_with(['+', '-']) && !selected.contains(i)
                            })
                            .map(|(i, _)| i)
                            .collect();
                        if !lines.is_empty() {
                            remaining.stage(&plan.path, false, Some(&diff), &lines)?;
                        }
                        filtered
                            .write(&["restore", "--staged", "--source", &oid, "--", &plan.path])?;
                    }
                }
                patch_source = filtered.text(&["write-tree"])?;
            }
            let patch = self.git.read(&[
                "diff",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                &oid,
                &patch_source,
                "--",
            ])?;
            if !patch.is_empty() {
                residual
                    .input(
                        &["apply", "--cached", "--3way", "--whitespace=nowarn"],
                        &patch,
                    )
                    .map_err(|e| format!("残りの変更を元の HEAD に戻せません\n{e}"))?;
            }
            to = residual.text(&["write-tree"])?;
            self.git.read(&[
                "read-tree",
                "--recurse-submodules",
                "-n",
                "-m",
                "-u",
                &from,
                &to,
            ])?;
        }
        if self.head().as_deref() != head || self.branch().as_deref() != branch {
            return Err("コミット先が変わりました".into());
        }
        self.git.write(&["branch", "--no-track", name, &oid])?;
        if let Err(error) =
            self.git
                .write(&["read-tree", "--recurse-submodules", "-m", "-u", &from, &to])
        {
            self.git.write(&["update-ref", "-d", &reference, &oid])?;
            return Err(error);
        }
        if dirty {
            if to != base {
                self.git.write(&["read-tree", &base])?;
            }
            let current = branch
                .and_then(|r| r.strip_prefix("refs/heads/"))
                .unwrap_or("detached HEAD");
            Ok((
                oid,
                Some(format!(
                "「{name}」にコミットしました\n残りの変更は {current} の Changes で編集できます"
            )),
            ))
        } else {
            Ok((oid, None))
        }
    }
}
