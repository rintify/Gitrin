use crate::{
    git::{decode, Result},
    model::{Draft, HistoryTarget},
    Repository,
};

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

    pub(super) fn squash(&self, commits: Vec<String>, title: &str, body: &str) -> Result<()> {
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
