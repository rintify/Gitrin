use crate::{
    state::{AppState, WindowTarget},
    worker,
};
use gitrin_core::{
    git::Result,
    model::ActionResult,
    submodules::{SubmoduleAction, SubmoduleCommit, SubmoduleFamily, SubmoduleUpdate},
    Repository,
};
use std::path::{Path, PathBuf};
use tauri::{Manager, WebviewWindow};

fn family_member(current: &Repository, target: &Path) -> Result<Repository> {
    if current.root == target {
        return Ok(current.clone());
    }
    let chain = current.superproject_chain()?;
    chain[0].submodule_member(target)
}

#[tauri::command]
pub async fn submodule_family(
    window: WebviewWindow,
    expected: PathBuf,
) -> Result<Option<SubmoduleFamily>> {
    let repo = window.state::<AppState>().require(window.label())?;
    if repo.root != expected {
        return Ok(None);
    }
    let family = worker(move || repo.submodule_family()).await?;
    window.state::<AppState>().watch_family(
        window.label(),
        &expected,
        (!family.entries.is_empty()).then(|| PathBuf::from(&family.root)),
    );
    Ok(Some(family))
}

#[tauri::command]
pub async fn switch_submodule(
    window: WebviewWindow,
    path: PathBuf,
    expected: PathBuf,
) -> Result<()> {
    let state = window.state::<AppState>();
    let _request = state.open_requests.lock().await;
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    worker(move || {
        let state = app.state::<AppState>();
        let current = state.require(&label)?;
        if current.root != expected {
            return Err("切替元のリポジトリが変わりました".into());
        }
        if current.root != path {
            let target = family_member(&current, &path)?;
            state.open(&app, target, WindowTarget::Family(label))?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn submodule_compare(
    window: WebviewWindow,
    expected: PathBuf,
    path: String,
) -> Result<Vec<SubmoduleCommit>> {
    let repo = window.state::<AppState>().require(window.label())?;
    if repo.root != expected {
        return Ok(Vec::new());
    }
    worker(move || repo.submodule_comparison(&path)).await
}

#[tauri::command]
pub async fn submodule_preview(
    window: WebviewWindow,
    owner: PathBuf,
    path: String,
) -> Result<SubmoduleUpdate> {
    let current = window.state::<AppState>().require(window.label())?;
    worker(move || {
        let parent = family_member(&current, &owner)?;
        let module = parent.submodule(&path)?;
        let plan = parent.submodule_checkout(&path)?.default_checkout_plan()?;
        Ok(SubmoduleUpdate { module, plan })
    })
    .await
}

#[tauri::command]
pub async fn submodule_updates(
    window: WebviewWindow,
    expected: PathBuf,
    before: String,
) -> Result<Vec<SubmoduleUpdate>> {
    let repo = window.state::<AppState>().require(window.label())?;
    if repo.root != expected {
        return Ok(Vec::new());
    }
    worker(move || repo.submodule_updates(&before)).await
}

#[tauri::command]
pub async fn submodule_operation(
    window: WebviewWindow,
    owner: PathBuf,
    action: SubmoduleAction,
) -> Result<ActionResult> {
    let state = window.state::<AppState>();
    let removing = matches!(
        action,
        SubmoduleAction::Remove { .. } | SubmoduleAction::Deinitialize { .. }
    );
    let aligning = matches!(action, SubmoduleAction::Align { .. });
    let _request = if removing || aligning {
        Some(state.open_requests.lock().await)
    } else {
        None
    };
    let current = state.require_worktree(window.label())?;
    let origin = window.label().to_owned();
    let app = window.app_handle().clone();
    worker(move || {
        let state = app.state::<AppState>();
        let parent = family_member(&current.repo, &owner)?;
        let module = match &action {
            SubmoduleAction::Add { .. } => None,
            SubmoduleAction::Initialize { module }
            | SubmoduleAction::Align { module, .. }
            | SubmoduleAction::Remove { module }
            | SubmoduleAction::Deinitialize { module }
            | SubmoduleAction::SyncUrl { module }
            | SubmoduleAction::UseCheckout { module } => Some(module),
        };
        let mut repositories = vec![parent.clone()];
        if let Some(module) = module.filter(|module| module.head.is_some()) {
            repositories.push(parent.submodule_checkout(&module.path)?);
        }
        if let SubmoduleAction::Add { path, existing: true, .. } = &action {
            repositories.push(parent.submodule_checkout(path)?);
        }
        if removing {
            if let Some(module) = module {
                let path = parent.root.join(&module.path);
                if state.has_open_checkout(&path) {
                    return Err(
                        "対象の子リポジトリを開いているウィンドウを先に切り替えてください".into(),
                    );
                }
                let mut index = 1;
                while index < repositories.len() {
                    let repo = &repositories[index];
                    let children = repo
                        .submodules()?
                        .into_iter()
                        .filter(|m| m.head.is_some())
                        .map(|m| repo.submodule_checkout(&m.path))
                        .collect::<Result<Vec<_>>>()?;
                    repositories.extend(children);
                    index += 1;
                }
            }
        }
        let mut dirs: Vec<_> = repositories
            .iter()
            .map(|repo| repo.common.as_path())
            .collect();
        dirs.sort_unstable();
        dirs.dedup();
        let locks: Vec<_> = dirs
            .into_iter()
            .map(|common| state.shared_repository(common))
            .collect();
        let result = current.shared.with_cancel(&origin, |cancel| {
            let _guards = locks
                .iter()
                .map(|lock| lock.mutation_guard())
                .collect::<Result<Vec<_>>>()?;
            if let (SubmoduleAction::Align { module, .. }, Some(child)) = (&action, repositories.get(1)) {
                if module.head != module.indexed {
                    if state.has_other_window(&child.root, &origin) && !child.checkout_changes()?.is_empty() {
                        return Err("別のウィンドウで子の Changes を確認してコミットしてから、もう一度実行してください".into());
                    }
                }
            }
            parent.run_submodule_action(action, cancel)
        });
        for repo in repositories {
            state.updated(&app, &repo.common, true);
        }
        state.updated_submodules(&app, &parent.root);
        result
    })
    .await
}
