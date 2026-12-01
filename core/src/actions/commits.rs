use crate::{
    git::{decode, Result},
    model::{Draft, HistoryTarget},
    repository::{check_oid, LOG_FORMAT},
    Repository,
};
use std::collections::HashSet;

pub const TEMPORARY_TITLE: &str = "変更を保存";

impl Repository {
    pub(super) fn pending_message(
        &self,
        branch: String,
        head: String,
        parent: Option<&str>,
        message: &str,
    ) -> Option<HistoryTarget> {
        let commit = self.commit(&head).ok()?;
        if commit.parents.first().map(String::as_str) != parent
            || commit.parents.len() > 1
            || self
                .git
                .text(&["show", "-s", "--format=%B", &head, "--"])
                .ok()?
                != message.trim_end_matches('\n')
        {
            return None;
        }
        Some(HistoryTarget { branch, head })
    }

    pub fn apply_generated_message(
        &self,
        branch: &str,
        oid: &str,
        draft: Draft,
    ) -> Result<std::collections::HashMap<String, String>> {
        self.idle()?;
        let branch = self.local_branch(branch)?;
        if let Some(tree) = self.worktrees()?.into_iter().find(|tree| {
            tree.branch.as_deref() == Some(&branch.reference)
                && std::path::Path::new(&tree.path) != self.root
        }) {
            Repository::open(std::path::Path::new(&tree.path))?.idle()?;
        }
        let commit = self.commit(oid)?;
        if commit.title != TEMPORARY_TITLE {
            return Ok(Default::default());
        }
        self.check_rewrite(std::slice::from_ref(&commit.oid))?;
        let body = if commit.body.trim().is_empty() {
            &draft.body
        } else {
            &commit.body
        };
        let message = message(&draft.title, body)?;
        let target = HistoryTarget {
            branch: branch.reference,
            head: branch.oid,
        };
        Ok(crate::reword::rewrite(&self.git, &target, &commit.oid, message.as_bytes(), true)?.oids)
    }

    pub(crate) fn checked_tip(&self, expected: Option<&HistoryTarget>) -> Result<String> {
        let head = self.require_tip()?;
        if let Some(expected) = expected {
            if head != expected.head || self.branch().as_deref() != Some(&expected.branch) {
                return Err(
                    "作業ブランチの履歴が変わりました\n対象のコミットを選び直してください".into(),
                );
            }
        }
        Ok(head)
    }

    fn require_full_history(&self) -> Result<()> {
        if self.git.text(&["rev-parse", "--is-shallow-repository"])? == "true" {
            return Err(
                "浅いクローンでは公開範囲を確認できません\n完全な履歴を取得してください".into(),
            );
        }
        Ok(())
    }

    pub fn check_rewrite(&self, commits: &[String]) -> Result<()> {
        self.require_full_history()?;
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

    fn squash_history(&self, head: &str) -> Result<String> {
        self.require_full_history()?;
        self.git.text(&[
            "rev-list",
            "--first-parent",
            "--parents",
            head,
            "--not",
            "--remotes",
            "--",
        ])
    }

    pub fn squash_candidates(&self, expected: &HistoryTarget) -> Result<Vec<String>> {
        self.clean()?;
        let head = self.checked_tip(Some(expected))?;
        let history = self.squash_history(&head)?;
        Ok(linear_commits(&history)
            .map(|(oid, _)| oid.to_owned())
            .collect())
    }

    pub fn squash_messages(
        &self,
        expected: &HistoryTarget,
        commits: &[String],
    ) -> Result<Vec<Draft>> {
        let head = self.checked_tip(Some(expected))?;
        let history = self.squash_history(&head)?;
        let (newest, _, _) = squash_range(&history, commits)?;
        let limit = format!("--max-count={}", commits.len());
        let log = self.git.read(&[
            "log",
            "-z",
            "--first-parent",
            &limit,
            LOG_FORMAT,
            newest,
            "--",
        ])?;
        Ok(crate::parse::commits(&log)
            .into_iter()
            .map(|commit| Draft {
                title: commit.title,
                body: commit.body,
            })
            .collect())
    }

    pub(super) fn squash(
        &self,
        expected: Option<&HistoryTarget>,
        commits: &[String],
        title: &str,
        body: &str,
    ) -> Result<()> {
        self.clean()?;
        let head = self.checked_tip(expected)?;
        let message = message(title, body)?;
        let history = self.squash_history(&head)?;
        let (newest, oldest, parent) = squash_range(&history, commits)?;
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
        let branch = self.branch().ok_or("作業ブランチが切り替わりました")?;
        if self.head().as_deref() != Some(&head)
            || expected.is_some_and(|target| target.branch != branch)
        {
            return Err(
                "作業ブランチの履歴が変わりました\n対象のコミットを選び直してください".into(),
            );
        }
        if newest == head {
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

    pub(super) fn pick(&self, operation: &str, oid: &str, parent: Option<usize>) -> Result<()> {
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
}

fn linear_commits(history: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    history.lines().map_while(|line| {
        let mut fields = line.split_whitespace();
        let oid = fields.next()?;
        let parent = fields.next();
        fields.next().is_none().then_some((oid, parent))
    })
}

fn squash_range<'a>(
    history: &'a str,
    commits: &[String],
) -> Result<(&'a str, &'a str, Option<&'a str>)> {
    let mut selected = HashSet::with_capacity(commits.len());
    for oid in commits {
        check_oid(oid)?;
        selected.insert(oid.to_ascii_lowercase());
    }
    if selected.len() != commits.len() || selected.len() < 2 {
        return Err("異なるコミットを 2 件以上選択してください".into());
    }
    let mut newest = None;
    for (oid, parent) in linear_commits(history) {
        if selected.remove(oid) {
            newest.get_or_insert(oid);
            if selected.is_empty() {
                return Ok((newest.unwrap_or(oid), oid, parent));
            }
        } else if newest.is_some() {
            return Err("連続するコミットを選択してください".into());
        }
    }
    Err("作業ブランチの公開されていない直線の履歴からコミットを選択してください".into())
}

pub(super) fn message(title: &str, body: &str) -> Result<String> {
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

pub(super) fn creation_message(title: &str, body: &str) -> Result<(String, bool)> {
    let pending = title.trim().is_empty();
    Ok((
        message(if pending { TEMPORARY_TITLE } else { title }, body)?,
        pending,
    ))
}
