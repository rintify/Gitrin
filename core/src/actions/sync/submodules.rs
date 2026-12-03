use crate::{
    git::{decode, pathname, ProgressReporter, PushResult, Result},
    model::{SubmodulePush, SubmodulePushPlan},
    Repository,
};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::atomic::AtomicBool,
};

impl Repository {
    pub fn plan_submodule_push(
        &self,
        remote: &str,
        reference: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<SubmodulePushPlan>> {
        if !self.has_submodule_push_state() {
            return Ok(None);
        }
        self.idle()?;
        self.check_remote_ref(remote, reference)?;
        let head = self.head().ok_or("コミットがありません")?;
        let branch = self.branch().ok_or("ブランチを開いてください")?;
        let mut entries = Vec::new();
        self.collect_push_dependencies(&head, remote, reference, "", cancel, &mut entries)?;
        if entries.is_empty() {
            return Ok(None);
        }
        let (parent_destination, parent_remote_version) = push_destination(self, remote)?;
        Ok(Some(SubmodulePushPlan {
            root: pathname(&self.root)?.into(),
            head,
            branch,
            reference: reference.into(),
            parent_destination,
            parent_remote_version,
            entries,
        }))
    }

    fn has_submodule_push_state(&self) -> bool {
        self.root.join(".gitmodules").is_file()
            || self.git_dir.join("modules").is_dir()
            || self.common.join("modules").is_dir()
            || self
                .git
                .read(&["config", "--get-regexp", r"^submodule\..*\.url$"])
                .is_ok()
    }

    fn collect_push_dependencies(
        &self,
        head: &str,
        remote: &str,
        reference: &str,
        prefix: &str,
        cancel: &AtomicBool,
        entries: &mut Vec<SubmodulePush>,
    ) -> Result<()> {
        if !self.has_submodule_push_state() {
            return Ok(());
        }
        let spec = format!("{head}:{reference}");
        let result = self.git.network(
            &[
                "-c",
                "push.followTags=false",
                "push",
                "--porcelain",
                "--dry-run",
                "--no-verify",
                "--no-force",
                "--no-mirror",
                "--recurse-submodules=check",
                "--",
                remote,
                &spec,
            ],
            cancel,
        );
        let Err(error) = result else {
            return Ok(());
        };
        let Some((_, list)) = error.split_once("not be found on any remote:\n") else {
            // The parent uses the usual handling for authentication and non-fast-forward errors.
            return if prefix.is_empty() {
                Ok(())
            } else {
                Err(format!("{prefix}\n{error}"))
            };
        };
        let start = entries.len();
        let modules = self.submodules()?;
        for path in list.lines().map_while(|line| line.strip_prefix("  ")) {
            let full_path = if prefix.is_empty() {
                path.to_owned()
            } else {
                format!("{prefix}/{path}")
            };
            if !modules
                .iter()
                .any(|module| module.path == path && module.head.is_some())
            {
                return Err(format!("サブモジュールを取得してください\n{full_path}"));
            }
            let repo = self.submodule_checkout(path)?;
            let commit = self
                .required_submodule_commit(head, remote, path, &repo)
                .map_err(|error| format!("{full_path}\n{error}"))?;
            let (child_remote, child_ref) = repo
                .submodule_push_target(&commit)
                .map_err(|error| format!("{error}\n{full_path}"))?;
            let (destination, remote_version) = push_destination(&repo, &child_remote)?;
            repo.collect_push_dependencies(
                &commit,
                &child_remote,
                &child_ref,
                &full_path,
                cancel,
                entries,
            )?;
            entries.push(SubmodulePush {
                path: full_path,
                remote: child_remote,
                reference: child_ref,
                commit,
                destination,
                remote_version,
            });
        }
        if entries.len() == start {
            return Err(error);
        }
        Ok(())
    }

    fn submodule_push_target(&self, commit: &str) -> Result<(String, String)> {
        let current = self.branch();
        let remotes = self.remotes()?;
        let mut destinations = Vec::new();
        for branch in self
            .read_branch_refs(Some(commit))?
            .branches
            .into_iter()
            .filter(|branch| !branch.remote)
        {
            let (Some(remote), Some(reference)) = (branch.upstream_remote, branch.upstream_ref)
            else {
                continue;
            };
            if !remotes.contains(&remote) || !reference.starts_with("refs/heads/") {
                continue;
            }
            if current.as_ref() == Some(&branch.reference) {
                self.check_remote_ref(&remote, &reference)?;
                return Ok((remote, reference));
            }
            if !destinations.contains(&(remote.clone(), reference.clone())) {
                destinations.push((remote, reference));
            }
        }
        match destinations.len() {
            1 => {
                let (remote, reference) = destinations.pop().unwrap();
                self.check_remote_ref(&remote, &reference)?;
                Ok((remote, reference))
            }
            0 => Err("参照コミットを含む子のブランチに upstream を設定してください".into()),
            _ => Err("送信先に対応する子のブランチを選んでください".into()),
        }
    }

    fn required_submodule_commit(
        &self,
        head: &str,
        remote: &str,
        path: &str,
        child: &Repository,
    ) -> Result<String> {
        let remote_refs = format!("--remotes={remote}");
        let log = self.git.read(&[
            "log",
            "--format=",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--diff-merges=separate",
            "--full-history",
            head,
            "--not",
            &remote_refs,
            "--",
            path,
        ])?;
        let mut candidates = Vec::new();
        for record in decode(&log).split('\0') {
            let mut fields = record.trim_start_matches('\n').split(' ');
            if !fields.next().is_some_and(|mode| mode.starts_with(':'))
                || fields.next() != Some("160000")
            {
                continue;
            }
            fields.next();
            if let Some(oid) = fields
                .next()
                .filter(|oid| !candidates.iter().any(|known| known == oid))
            {
                if child
                    .git
                    .text(&[
                        "for-each-ref",
                        "--count=1",
                        "--contains",
                        oid,
                        "--format=%(refname)",
                        "refs/remotes",
                    ])?
                    .is_empty()
                {
                    candidates.push(oid.to_owned());
                }
            }
        }
        let mut candidate = None::<String>;
        for oid in candidates {
            if let Some(known) = &candidate {
                if child
                    .git
                    .read(&["merge-base", "--is-ancestor", &oid, known])
                    .is_ok()
                {
                    continue;
                }
                if child
                    .git
                    .read(&["merge-base", "--is-ancestor", known, &oid])
                    .is_err()
                {
                    return Err(
                        "親が参照する子のコミットを複数のブランチから Push してください".into(),
                    );
                }
            }
            candidate = Some(oid);
        }
        if let Some(candidate) = candidate {
            return Ok(candidate);
        }
        let tree = self.git.read(&["ls-tree", "-rz", head, "--", path])?;
        decode(&tree)
            .split('\0')
            .find_map(|entry| {
                let (metadata, entry_path) = entry.split_once('\t')?;
                (entry_path == path).then_some(metadata.strip_prefix("160000 commit ")?.to_owned())
            })
            .ok_or_else(|| "親コミットから参照先を確認できません".into())
    }

    pub(crate) fn push_approved_submodules(
        &self,
        remote: &str,
        reference: &str,
        approved: &SubmodulePushPlan,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<()> {
        if pathname(&self.root)? != approved.root
            || self.head().as_deref() != Some(&approved.head)
            || self.branch().as_deref() != Some(&approved.branch)
            || reference != approved.reference
            || push_destination(self, remote)?.1 != approved.parent_remote_version
        {
            return Err(
                "確認後に親リポジトリの送信対象が変わりました。もう一度 Push を実行してください"
                    .into(),
            );
        }
        let current = self.plan_submodule_push(remote, reference, cancel)?;
        let Some(current) = current else {
            // A previous attempt or another client may already have sent every dependency.
            return Ok(());
        };
        let mut remaining = approved.clone();
        remaining
            .entries
            .retain(|entry| current.entries.contains(entry));
        if current != remaining {
            return Err(
                "確認後にサブモジュールの送信対象が変わりました。もう一度 Push を実行してください"
                    .into(),
            );
        }
        for entry in current.entries {
            let repo = self.submodule_member(&self.root.join(&entry.path))?;
            if push_destination(&repo, &entry.remote)?.1 != entry.remote_version {
                return Err(format!(
                    "サブモジュールの送信先が変わりました\n{}",
                    entry.path
                ));
            }
            let spec = format!("{}:{}", entry.commit, entry.reference);
            let result = repo.git.push(
                &entry.remote,
                &[
                    "--no-force",
                    "--no-mirror",
                    "--recurse-submodules=check",
                    "--",
                    &entry.remote,
                    &spec,
                ],
                &spec,
                cancel,
                progress,
            );
            match result {
                Ok(PushResult::Sent) => {}
                Ok(PushResult::NeedsPull(error)) | Err(error) => {
                    return Err(format!(
                        "サブモジュール {} の Push に失敗しました\n{error}",
                        entry.path
                    ));
                }
            }
        }
        if self.head().as_deref() != Some(&approved.head)
            || self.branch().as_deref() != Some(&approved.branch)
            || push_destination(self, remote)?.1 != approved.parent_remote_version
        {
            return Err("サブモジュールの送信後に親リポジトリの送信対象が変わりました。もう一度 Push を実行してください".into());
        }
        Ok(())
    }
}

fn push_destination(repo: &Repository, remote: &str) -> Result<(String, String)> {
    let push_url = repo
        .git
        .text(&["remote", "get-url", "--push", "--all", "--", remote])?;
    if push_url.is_empty() || push_url.lines().count() != 1 {
        return Err(format!("Push の送信先を一つに特定できません\n{remote}"));
    }
    let mut hasher = DefaultHasher::new();
    push_url.hash(&mut hasher);
    let destination = if let Ok(mut url) = url::Url::parse(&push_url) {
        let _ = url.set_password(None);
        let _ = url.set_username("");
        url.set_query(None);
        url.set_fragment(None);
        url.into()
    } else {
        push_url
    };
    Ok((destination, format!("{:016x}", hasher.finish())))
}
