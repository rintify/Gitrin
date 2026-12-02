use crate::{
    git::{decode, ProgressReporter, PushResult, Result},
    Repository,
};
use std::{collections::BTreeSet, fs, sync::atomic::AtomicBool};

impl Repository {
    pub(super) fn fetch_remotes(
        &self,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<()> {
        let mut args = vec!["--all", "--no-auto-maintenance"];
        if self.can_default_to_prune() {
            args.extend(["--prune", "--no-recurse-submodules"]);
        }
        self.git.network_with_progress(&["fetch"], &args, cancel, progress)?;
        Ok(())
    }

    fn can_default_to_prune(&self) -> bool {
        // Recursive fetches can pass --prune into submodule repositories.
        if self.root.join(".gitmodules").exists()
            || self.common.join("modules").exists()
            || self.git_dir.join("modules").exists()
        {
            return false;
        }
        // Git prunes the destinations of fetch refspecs. Only add pruning when
        // those destinations are separate remote-tracking namespaces and the
        // repository has no explicit pruning settings.
        let Ok(config) = self.git.read(&[
            "config",
            "--null",
            "--get-regexp",
            r"^(fetch\.(prune|prunetags)|remote\..*\.(fetch|prune|prunetags)|submodule\..*\.url)$",
        ]) else {
            return false;
        };
        let config = decode(&config);
        let mut remotes = BTreeSet::new();
        for entry in config.split_terminator('\0') {
            let Some((key, refspec)) = entry.split_once('\n') else {
                return false;
            };
            let Some(remote) = key.strip_prefix("remote.").and_then(|key| key.strip_suffix(".fetch"))
            else {
                return false;
            };
            remotes.insert(remote);
            if refspec.starts_with('^') {
                continue;
            }
            let Some((source, destination)) = refspec.trim_start_matches('+').split_once(':') else {
                return false;
            };
            if !source.starts_with("refs/heads/")
                || !destination.starts_with(&format!("refs/remotes/{remote}/"))
            {
                return false;
            }
        }
        !remotes.iter().any(|remote| {
            remote.match_indices('/').any(|(index, _)| remotes.contains(&remote[..index]))
        })
    }

    pub(super) fn pull_branch(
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
        let old_remote_tips = self
            .git
            .text(&["for-each-ref", "--format=^%(objectname)", "refs/remotes"])
            .ok();
        self.git.network_with_progress(
            &["fetch"],
            &["--write-fetch-head", "--", remote, reference],
            cancel,
            progress,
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
        let incoming = heads
            .next()
            .filter(|_| heads.next().is_none())
            .ok_or("取得したコミットを一つに特定できません")?;
        let incoming = self.oid(incoming)?;

        let recursive = self
            .git
            .text(&["config", "--bool", "--get", "submodule.recurse"])
            .as_deref()
            == Ok("true");
        let can_rebase_submodules = !recursive || !self.root.join(".gitmodules").exists();
        let rebase = match (branch.as_deref(), head.as_deref(), old_remote_tips) {
            (Some(_), Some(head), Some(old_remote_tips)) => {
                can_rebase_submodules
                    && self
                        .can_rebase_pull(head, &incoming, &old_remote_tips)
                        .unwrap_or(false)
            }
            _ => false,
        };
        let mut rebased = false;
        let mut fallback = false;
        if rebase {
            match self.git.write_cancellable(
                &[
                    "-c",
                    "rebase.updateRefs=false",
                    "rebase",
                    "--merge",
                    "--no-autostash",
                    "--no-fork-point",
                    "--no-autosquash",
                    "--no-rebase-merges",
                    "--",
                    &incoming,
                ],
                cancel,
            ) {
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
                        return Err(
                            "リベース前の作業ブランチを確認できません\nChanges で確認してください"
                                .into(),
                        );
                    }
                    fallback = true;
                }
            }
        }
        if !rebased {
            self.git.write_cancellable(
                &[
                    "merge",
                    "--ff",
                    "--no-edit",
                    "--no-autostash",
                    "--",
                    &incoming,
                ],
                cancel,
            )?;
        }
        if recursive && head.is_some() {
            let mode = if rebased { "--rebase" } else { "--checkout" };
            self.git
                .network(&["submodule", "update", "--recursive", mode], cancel)?;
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
        if self
            .git
            .text(&["config", "--bool", "--get", "merge.verifySignatures"])
            .as_deref()
            == Ok("true")
        {
            return Ok(false);
        }
        let range = format!("{incoming}..{head}");
        if !self
            .git
            .text(&["rev-list", "--merges", "--max-count=1", &range, "--"])?
            .is_empty()
        {
            return Ok(false);
        }
        let count = self.git.text(&["rev-list", "--count", &range, "--"])?;
        let private = self.git.input(
            &[
                "rev-list",
                "--count",
                &range,
                "--not",
                "--remotes",
                "--tags",
                "--stdin",
            ],
            old_remote_tips.as_bytes(),
        )?;
        Ok(decode(&private).trim() == count)
    }

    /// Send a newly published branch and set its upstream without integrating remote history.
    pub fn publish_branch(&self, remote: &str, reference: &str, cancel: &AtomicBool) -> Result<()> {
        match self.push_branch(remote, reference, true, cancel, None)? {
            PushResult::Sent => Ok(()),
            PushResult::NeedsPull(error) => Err(error),
        }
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
        if self
            .git
            .text(&[
                "config",
                "--bool",
                "--get",
                &format!("remote.{remote}.mirror"),
            ])
            .as_deref()
            == Ok("true")
        {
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
}
