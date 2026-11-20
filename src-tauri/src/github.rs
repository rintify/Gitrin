use crate::github_cli;
use crate::state::AppState;
use gitrin_core::{
    git::Result,
    model::{Action, HistoryTarget},
    Repository,
};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use tauri::{Manager, State, WebviewWindow};

fn avatar_url(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|url| url.starts_with("https://avatars.githubusercontent.com/"))
}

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
        json!({"available":true,"account":{"login":login,"avatar":avatar_url(&response["avatar_url"])}}),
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
    let repo = state.require(window.label())?;
    let shared = state.shared(&repo);
    let common = repo.common.clone();
    let result = crate::worker(move || {
        shared.publish_github(|| publish(&repo, &name, &login, private, &expected))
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
    if !repo.remotes()?.is_empty() {
        return Err("リモートが既に設定されています\nツールバーから Push してください".into());
    }

    let full_name = format!("{login}/{name}");
    github_cli::api("user/repos", Some(json!({"name":name,"private":private})))?;

    let url = format!("https://github.com/{full_name}");
    let remote_url = format!("{url}.git");
    repo.git
        .write(&["remote", "add", "origin", &remote_url])
        .map_err(|error| {
            format!(
                "GitHub に {url} を作成しました\nローカルの origin を設定できませんでした\n{error}"
            )
        })?;
    let push = || -> Result<()> {
        check_target()?;
        repo.perform(
            Action::Push {
                remote: "origin".into(),
                reference: expected.branch.clone(),
                publish: true,
            },
            &AtomicBool::new(false),
        )?;
        Ok(())
    };
    push().map_err(|error| {
        format!("GitHub に {url} を作成し、origin を設定しました\n原因を解消した後、ツールバーの Publish から Push を再試行できます\n{error}")
    })?;
    Ok(url)
}

pub fn remote_url(repo: &Repository) -> Result<Option<String>> {
    let mut base = None;
    for remote in repo.remotes()? {
        if let Ok(url) = repo.git.text(&["remote", "get-url", "--", &remote]) {
            if let Some(url) = gitrin_core::github_url(&url) {
                base = Some(url);
                if remote == "origin" {
                    break;
                }
            }
        }
    }
    Ok(base)
}

#[tauri::command]
pub async fn github_avatars(window: WebviewWindow, oids: Vec<String>) -> Result<Value> {
    let repo = window.state::<AppState>().require(window.label())?;
    crate::worker(move || avatars(&repo, oids)).await
}

fn avatars(repo: &Repository, oids: Vec<String>) -> Result<Value> {
    let Some(base) = remote_url(repo)? else {
        return Ok(json!({}));
    };
    let (owner, name) = base
        .trim_start_matches("https://github.com/")
        .split_once('/')
        .ok_or("GitHub のリモートを読み取れません")?;
    let oids: Vec<_> = oids
        .iter()
        .take(40)
        .filter(|oid| oid.len() == 40 && oid.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .collect();
    if oids.is_empty() {
        return Ok(json!({}));
    }
    let mut query = format!("{{repository(owner:\"{owner}\",name:\"{name}\"){{");
    for (index, oid) in oids.iter().enumerate() {
        query.push_str(&format!("c{index}:object(expression:\"{oid}\"){{... on Commit{{author{{user{{avatarUrl(size:48)}}}}}}}}"));
    }
    query.push_str("}}");
    let response = github_cli::api("graphql", Some(json!({"query":query})))?;
    let repository = &response["data"]["repository"];
    let mut result = serde_json::Map::new();
    for (index, oid) in oids.into_iter().enumerate() {
        if let Some(avatar) =
            avatar_url(&repository[format!("c{index}")]["author"]["user"]["avatarUrl"])
        {
            result.insert(oid.clone(), json!(avatar));
        }
    }
    Ok(Value::Object(result))
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PullRequestPage {
    Index,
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
    let fields = "nodes { commit { oid committedDate messageHeadline messageBody author { name user { avatarUrl(size:48) } } parents(first:100) { nodes { oid } } } } pageInfo { hasNextPage endCursor }";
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
                            commits(first:25) {{ {fields} }}
                        }}
                        {page_info}
                    }}
                }}
            }}"),
            "/repository/pullRequests".to_owned(),
            None,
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
            (
                format!("query($owner:String!, $name:String!, $number:Int!, $cursor:String) {{
                    repository(owner:$owner,name:$name) {{
                        pullRequest(number:$number) {{ {connection}(first:50, after:$cursor) {{ {fields} }} }}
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
