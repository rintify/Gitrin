use crate::{github_cli, repository_state::OpenWorktree};
use crate::state::AppState;
use gitrin_core::{
    git::Result,
    model::HistoryTarget,
    Repository,
};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use tauri::{Manager, State, WebviewWindow};

fn account() -> Result<Value> {
    let response = match github_cli::api("user", None) {
        Ok(value) => value,
        Err(e) if e == github_cli::INSTALL || e == github_cli::LOGIN => {
            return Ok(json!({"available":e != github_cli::INSTALL,"account":null,"guidance":e}))
        }
        Err(e) => return Err(e),
    };
    let login = response["login"]
        .as_str()
        .ok_or("GitHub アカウントを読み取れません")?;
    Ok(
        json!({"available":true,"account":{"login":login,"avatar":response["avatar_url"].as_str()}}),
    )
}

#[tauri::command]
pub async fn github_account() -> Result<Value> {
    crate::worker(account).await
}

#[tauri::command]
pub async fn publish_github(
    window: WebviewWindow,
    state: State<'_, AppState>,
    name: String,
    login: String,
    private: bool,
    expected: HistoryTarget,
) -> Result<String> {
    let OpenWorktree { repo, shared } = state.require_worktree(window.label())?;
    let common = repo.common.clone();
    let label = window.label().to_owned();
    let result = crate::worker(move || {
        shared.with_mutation(|| {
            shared.with_cancel(&label, |cancel| publish(&repo, &name, &login, private, &expected, cancel))
        })
    })
    .await;
    state.updated(window.app_handle(), &common, true);
    result
}

fn publish(
    repo: &Repository,
    name: &str,
    login: &str,
    private: bool,
    expected: &HistoryTarget,
    cancel: &AtomicBool,
) -> Result<String> {
    if name.is_empty()
        || name.len() > 100
        || matches!(name, "." | "..")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    {
        return Err(
            "リポジトリ名は半角英数字、ハイフン、アンダースコア、ピリオドで入力してください".into(),
        );
    }
    let profile = account()?;
    let current = profile["account"]["login"].as_str().ok_or_else(|| {
        profile["guidance"]
            .as_str()
            .unwrap_or(github_cli::LOGIN)
            .to_owned()
    })?;
    if current != login
        || login.is_empty()
        || !login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("GitHub アカウントが変わりました\n公開先を確認してください".into());
    }
    let check_target = || -> Result<()> {
        if repo.branch().as_deref() != Some(&expected.branch)
            || repo.head().as_deref() != Some(&expected.head)
        {
            return Err("作業ブランチの履歴が変わりました\n公開する内容を確認してください".into());
        }
        if repo.operation().is_some() || repo.status()?.iter().any(|file| file.conflict) {
            return Err("進行中の Git 操作を完了してから公開してください".into());
        }
        Ok(())
    };
    check_target()?;
    let full_name = format!("{login}/{name}");
    let url = format!("https://github.com/{full_name}");
    let remote_url = format!("{url}.git");
    // A publish that created the repository but could not send the branch left only this
    // origin behind. Sending again from the same dialog finishes that publish.
    let resume = match repo.remotes()?.as_slice() {
        [] => false,
        [origin] if origin == "origin"
            && repo.git.text(&["remote", "get-url", "--all", "--", "origin"]).as_deref() == Ok(remote_url.as_str())
            && repo.git.text(&["remote", "get-url", "--push", "--all", "--", "origin"]).as_deref() == Ok(remote_url.as_str()) => true,
        _ => return Err("リモートが既に設定されています\nツールバーから Push してください".into()),
    };

    if !resume {
        github_cli::api("user/repos", Some(json!({"name":name,"private":private})))?;
        repo.git
            .write(&["remote", "add", "origin", &remote_url])
            .map_err(|error| {
                format!(
                    "GitHub に {url} を作成しました\nローカルの origin を設定できませんでした\n{error}"
                )
            })?;
    }
    let push = || -> Result<()> {
        check_target()?;
        repo.publish_branch("origin", &expected.branch, cancel)
    };
    push().map_err(|error| {
        format!("GitHub に {url} を作成し、origin を設定しました\n原因を解消した後、この画面またはツールバーの Publish から Push を再試行できます\n{error}")
    })?;
    Ok(url)
}

fn named_remote_url(repo: &Repository, remote: &str) -> Option<String> {
    let url = repo.git.text(&["remote", "get-url", "--", remote]).ok()?;
    gitrin_core::github_url(&url)
}

pub fn remote_url(repo: &Repository) -> Result<Option<String>> {
    let mut base = None;
    for remote in repo.remotes()? {
        if let Some(url) = named_remote_url(repo, &remote) {
            base = Some(url);
            if remote == "origin" {
                break;
            }
        }
    }
    Ok(base)
}

/// The GitHub repository URL and branch name a branch refers to. A local
/// branch uses its upstream, because only pushed branches exist on GitHub.
fn github_branch(repo: &Repository, reference: &str) -> Result<(String, String)> {
    let mut branch = repo.find_branch(reference)?;
    if !branch.remote {
        let upstream = branch
            .upstream
            .clone()
            .ok_or_else(|| format!("{} を Push してから選んでください", branch.name))?;
        branch = repo
            .branches()?
            .into_iter()
            .find(|item| item.remote && (item.reference == upstream || item.name == upstream))
            .ok_or_else(|| format!("{} の追跡先が見つかりません", branch.name))?;
    }
    let remotes = repo.remotes()?;
    let (remote, name) = remotes
        .iter()
        .filter_map(|remote| {
            let suffix = branch.name.strip_prefix(remote.as_str())?.strip_prefix('/')?;
            Some((remote.as_str(), suffix))
        })
        .max_by_key(|(remote, _)| remote.len())
        .ok_or("ブランチのリモートが見つかりません")?;
    let base = named_remote_url(repo, remote)
        .ok_or("このブランチのリモートは GitHub ではありません")?;
    Ok((base, name.to_owned()))
}

/// The page that opens a pull request from `head` into `base`. A head on
/// another GitHub repository (a fork) is named with its owner.
fn pull_request_url(repo: &Repository, base: &str, head: &str) -> Result<String> {
    let (base_url, base_name) = github_branch(repo, base)?;
    let (head_url, head_name) = github_branch(repo, head)?;
    let head = if head_url == base_url {
        encode_ref(&head_name, false)
    } else {
        let owner = head_url
            .trim_start_matches("https://github.com/")
            .split('/')
            .next()
            .unwrap_or_default();
        format!("{}:{}", encode_ref(owner, false), encode_ref(&head_name, false))
    };
    if head_url == base_url && head_name == base_name {
        return Err("取り込み元と取り込み先が同じブランチです".into());
    }
    Ok(format!(
        "{base_url}/compare/{}...{head}?expand=1",
        encode_ref(&base_name, false)
    ))
}

pub fn external_url(repo: &Repository, kind: &str, argument: Option<&str>) -> Result<String> {
    if kind == "branch" {
        let reference = argument.ok_or("リモートブランチを選択してください")?;
        if !repo.find_branch(reference)?.remote {
            return Err("リモートブランチを選択してください".into());
        }
        let (base, name) = github_branch(repo, reference)?;
        return Ok(format!("{base}/tree/{}", encode_ref(&name, true)));
    }
    if kind == "pull_request" {
        // The argument is the base reference and the head reference on separate lines.
        let (base, head) = argument
            .and_then(|value| value.split_once('\n'))
            .ok_or("取り込み元と取り込み先のブランチを選択してください")?;
        return pull_request_url(repo, base, head);
    }

    let base = remote_url(repo)?.ok_or("GitHub のリモートが見つかりません")?;
    match kind {
        "repo" => Ok(base),
        "commit" => {
            let oid = argument.unwrap_or("");
            gitrin_core::repository::check_oid(oid)?;
            Ok(format!("{base}/commit/{oid}"))
        }
        "pr" => {
            let name = repo.branch().ok_or("作業ブランチを開いてください")?;
            let name = name.trim_start_matches("refs/heads/");
            Ok(format!(
                "{base}/compare/{}?expand=1",
                encode_ref(name, false)
            ))
        }
        _ => Err("GitHub のリンクを選択してください".into()),
    }
}

fn encode_ref(name: &str, keep_slashes: bool) -> String {
    name.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric()
                || b"-_.".contains(&byte)
                || (keep_slashes && byte == b'/')
            {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PullRequestPage {
    Index,
    Details { number: u32 },
    Commits { number: u32 },
    Comments { number: u32 },
    Reviews { number: u32 },
    Threads { number: u32 },
    Replies { thread: String },
}

#[tauri::command]
pub async fn github_pull_request_page(
    window: WebviewWindow,
    root: String,
    page: PullRequestPage,
    cursor: Option<String>,
) -> Result<Value> {
    let repo = window.state::<AppState>().require(window.label())?;
    if repo.root != std::path::Path::new(&root) {
        return Err("リポジトリが切り替わりました".into());
    }
    crate::worker(move || pull_request_page(&repo, page, cursor)).await
}

fn pull_request_page(
    repo: &Repository,
    page: PullRequestPage,
    cursor: Option<String>,
) -> Result<Value> {
    let Some(base) = remote_url(repo)? else {
        return Ok(Value::Null);
    };
    let (owner, name) = base
        .trim_start_matches("https://github.com/")
        .split_once('/')
        .ok_or("GitHub のリモートを読み取れません")?;
    let fields = "nodes { commit { oid committedDate messageHeadline messageBody author { name user { avatarUrl(size:48) } } parents(first:100) { nodes { oid } } } } pageInfo { hasNextPage: hasPreviousPage endCursor: startCursor }";
    let message = "id author { login } body createdAt url";
    let line =
        format!("{message} commit {{ oid }} originalCommit {{ oid }} path line originalLine");
    let page_info = "pageInfo { hasNextPage endCursor }";
    let (query, path, extra) = match page {
        PullRequestPage::Index => (
            format!("query($owner:String!, $name:String!, $cursor:String) {{
                repository(owner:$owner,name:$name) {{
                    pullRequests(first:15, after:$cursor, orderBy:{{field:UPDATED_AT,direction:DESC}}) {{
                        nodes {{ number title url body author {{ login }} createdAt updatedAt state isDraft
                            headRefName headRefOid mergeCommit {{ oid }}
                            commits(last:10) {{ {fields} }}
                        }}
                        {page_info}
                    }}
                }}
            }}"),
            "/repository/pullRequests".to_owned(),
            None,
        ),
        PullRequestPage::Details { number } => (
            format!("query($owner:String!, $name:String!, $number:Int!, $cursor:String) {{
                repository(owner:$owner,name:$name) {{
                    pullRequest(number:$number) {{
                        comments(first:30, after:$cursor) {{ nodes {{ {message} }} {page_info} }}
                        reviews(first:30) {{ nodes {{ {message} submittedAt state commit {{ oid }} }} {page_info} }}
                        reviewThreads(first:30) {{ nodes {{ id isResolved comments(first:10) {{ nodes {{ {line} }} {page_info} }} }} {page_info} }}
                    }}
                }}
            }}"),
            "/repository/pullRequest".to_owned(),
            Some(("number", number.to_string())),
        ),
        PullRequestPage::Replies { thread } => (
            format!("query($thread:ID!, $cursor:String) {{
                node(id:$thread) {{ ... on PullRequestReviewThread {{
                    comments(first:50, after:$cursor) {{ nodes {{ {line} }} {page_info} }}
                }} }}
            }}"),
            "/node/comments".to_owned(),
            Some(("thread", thread)),
        ),
        page => {
            let (number, connection, fields) = match page {
                PullRequestPage::Commits { number } => (number, "commits", fields.to_owned()),
                PullRequestPage::Comments { number } => (number, "comments", format!("nodes {{ {message} }} {page_info}")),
                PullRequestPage::Reviews { number } => (number, "reviews", format!("nodes {{ {message} submittedAt state commit {{ oid }} }} {page_info}")),
                PullRequestPage::Threads { number } => (number, "reviewThreads", format!("nodes {{ id isResolved comments(first:20) {{ nodes {{ {line} }} {page_info} }} }} {page_info}")),
                _ => unreachable!(),
            };
            let pagination = if connection == "commits" { "last:50, before:$cursor" } else { "first:50, after:$cursor" };
            (
                format!("query($owner:String!, $name:String!, $number:Int!, $cursor:String) {{
                    repository(owner:$owner,name:$name) {{
                        pullRequest(number:$number) {{ {connection}({pagination}) {{ {fields} }} }}
                    }}
                }}"),
                format!("/repository/pullRequest/{connection}"),
                Some(("number", number.to_string())),
            )
        }
    };
    let mut variables = json!({"cursor":cursor});
    if !matches!(extra.as_ref(), Some(("thread", _))) {
        variables["owner"] = json!(owner);
        variables["name"] = json!(name);
    }
    if let Some((key, value)) = extra {
        variables[key] = if key == "number" {
            json!(value.parse::<u32>().map_err(|_| "PR 番号が不正です")?)
        } else {
            json!(value)
        };
    }
    let response = github_cli::api(
        "graphql",
        Some(json!({"query":query,"variables":variables})),
    )?;
    response["data"]
        .pointer(&path)
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "GitHub の PR データが見つかりません".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_branch_link_uses_the_named_remote_and_escapes_the_branch_path() {
        let dir = tempfile::tempdir().unwrap();
        let repo = gitrin_core::init(dir.path()).unwrap();
        repo.git
            .write(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "initial",
            ])
            .unwrap();
        for (remote, url) in [
            ("origin", "https://github.com/example/fork.git"),
            ("org", "https://github.com/example/other.git"),
            ("org/upstream", "git@github.com:upstream/project.git"),
            ("local", "https://example.invalid/my/repo.git"),
        ] {
            repo.git.write(&["remote", "add", remote, url]).unwrap();
        }

        let branch = "refs/remotes/org/upstream/feature/日本語#50%";
        let local = "refs/remotes/local/main";
        for reference in [branch, local] {
            repo.git.write(&["update-ref", reference, "HEAD"]).unwrap();
        }

        assert_eq!(
            external_url(&repo, "branch", Some(branch)).unwrap(),
            "https://github.com/upstream/project/tree/feature/%E6%97%A5%E6%9C%AC%E8%AA%9E%2350%25"
        );
        assert!(external_url(&repo, "branch", Some(local)).is_err());
        assert!(external_url(&repo, "branch", repo.branch().as_deref()).is_err());
    }

    #[test]
    fn pull_request_link_uses_pushed_branches_and_names_the_fork_owner() {
        let dir = tempfile::tempdir().unwrap();
        let repo = gitrin_core::init(dir.path()).unwrap();
        repo.git
            .write(&["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                "commit", "--allow-empty", "--no-gpg-sign", "-m", "initial"])
            .unwrap();
        repo.git.write(&["remote", "add", "origin", "https://github.com/example/project.git"]).unwrap();
        repo.git.write(&["remote", "add", "fork", "git@github.com:someone/project.git"]).unwrap();
        for reference in ["refs/remotes/origin/main", "refs/remotes/origin/feature/a", "refs/remotes/fork/fix"] {
            repo.git.write(&["update-ref", reference, "HEAD"]).unwrap();
        }
        repo.git.write(&["branch", "feature"]).unwrap();
        repo.git.write(&["branch", "unpushed"]).unwrap();
        repo.git.write(&["config", "branch.feature.remote", "origin"]).unwrap();
        repo.git.write(&["config", "branch.feature.merge", "refs/heads/feature/a"]).unwrap();
        let link = |base: &str, head: &str| external_url(&repo, "pull_request", Some(&format!("{base}\n{head}")));

        assert_eq!(
            link("refs/remotes/origin/main", "refs/heads/feature").unwrap(),
            "https://github.com/example/project/compare/main...feature%2Fa?expand=1"
        );
        assert_eq!(
            link("refs/remotes/origin/main", "refs/remotes/fork/fix").unwrap(),
            "https://github.com/example/project/compare/main...someone:fix?expand=1"
        );
        assert!(link("refs/remotes/origin/main", "refs/heads/unpushed").is_err());
        assert!(link("refs/remotes/origin/feature/a", "refs/heads/feature").is_err());
    }

    #[test]
    fn full_commit_id_can_link_to_github_before_the_object_is_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let repo = gitrin_core::init(dir.path()).unwrap();
        repo.git
            .write(&["remote", "add", "origin", "https://github.com/example/project.git"])
            .unwrap();
        let oid = "0123456789abcdef0123456789abcdef01234567";
        assert!(repo.oid(oid).is_err());
        assert_eq!(
            external_url(&repo, "commit", Some(oid)).unwrap(),
            format!("https://github.com/example/project/commit/{oid}")
        );
        assert!(external_url(&repo, "commit", Some("12345678")).is_err());
    }
}
