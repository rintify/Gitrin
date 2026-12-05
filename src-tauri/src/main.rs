#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod github;
mod github_cli;
mod history_search;
mod ide;
mod local_path;
mod network;
mod path_dialog;
mod process;
mod repository_state;
mod settings_file;
mod state;
mod submodules;

use gitrin_core::{
    git::{ProgressReporter, Result},
    model::*,
    Repository,
};
use repository_state::OpenWorktree;
use state::{AppState, WindowTarget};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, OnceLock},
    time::Instant,
};
use tauri::{
    ipc::JavaScriptChannelId,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    webview::Color,
    AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

async fn worker<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|error| error.to_string())?
}

async fn show_repository(app: &AppHandle, repo: Repository, target: WindowTarget) -> Result<String> {
    let state = app.state::<AppState>();
    let _request = state.open_requests.lock().await;
    let app = app.clone();
    worker(move || app.state::<AppState>().open(&app, repo, target)).await
}

#[tauri::command]
async fn pick_folder(window: WebviewWindow, start: Option<PathBuf>) -> Result<Option<PathBuf>> {
    path_dialog::pick(&window, "フォルダを選択", start, rfd::AsyncFileDialog::pick_folder).await
}

#[tauri::command]
async fn open_workspace(
    window: WebviewWindow,
    path: PathBuf,
    mode: String,
    remote: Option<String>,
    recursive: Option<bool>,
) -> Result<()> {
    let repository = worker(move || match mode.as_str() {
        "init" => gitrin_core::init(&path),
        "clone" => gitrin_core::clone_workspace(
            remote.as_deref().unwrap_or(""),
            &path,
            recursive.unwrap_or(false),
            &AtomicBool::new(false),
        ),
        "open" => Repository::open(&path),
        _ => Err("フォルダの開き方を指定してください".into()),
    })
    .await?;
    show_repository(
        window.app_handle(),
        repository,
        WindowTarget::OpenFrom(window.label().into()),
    )
    .await?;
    Ok(())
}

#[tauri::command]
async fn workspace_needs_init(path: PathBuf) -> Result<bool> {
    worker(move || gitrin_core::needs_init(&path)).await
}

#[tauri::command]
fn recent_worktrees(state: State<'_, AppState>) -> Vec<PathBuf> {
    state.recent_worktrees()
}

#[tauri::command]
fn opened_worktrees(window: WebviewWindow, state: State<'_, AppState>) -> Result<Vec<PathBuf>> {
    state.opened_worktrees(window.label())
}

#[tauri::command]
async fn open_worktree(
    window: WebviewWindow,
    state: State<'_, AppState>,
    path: PathBuf,
    new_window: bool,
    show_changes: bool,
) -> Result<bool> {
    let current = state.require(window.label())?;
    let common = current.common.clone();
    let target = worker(move || {
        let repo = Repository::open(&path)?;
        if repo.common != common || repo.root == current.root {
            return Err("同じリポジトリの別のワークツリーを選んでください".into());
        }
        Ok(repo)
    })
    .await?;
    let destination = if new_window {
        WindowTarget::New
    } else {
        WindowTarget::Replace(window.label().into())
    };
    let root = target.root.clone();
    let label = show_repository(window.app_handle(), target, destination).await?;
    if show_changes && label != window.label() {
        let _ = window.app_handle().emit_to(&label, "show-worktree-changes", root);
    }
    Ok(label == window.label())
}

#[tauri::command]
async fn plan_submodule_push(
    window: WebviewWindow,
    state: State<'_, AppState>,
    remote: String,
    reference: String,
) -> Result<Option<SubmodulePushPlan>> {
    let repo = state.require(window.label())?;
    worker(move || repo.plan_submodule_push(&remote, &reference, &AtomicBool::new(false))).await
}

#[tauri::command]
async fn snapshot(window: WebviewWindow, state: State<'_, AppState>) -> Result<Option<Snapshot>> {
    let Some(OpenWorktree { repo, shared }) = state.worktree(window.label()) else {
        return Ok(None);
    };
    worker(move || shared.snapshot(&repo).map(Some)).await
}

#[tauri::command]
async fn history(
    window: WebviewWindow,
    state: State<'_, AppState>,
    tip: Option<String>,
    offset: usize,
    search: Option<Search>,
) -> Result<HistoryPage> {
    let OpenWorktree { repo, shared } = state.require_worktree(window.label())?;
    worker(move || shared.history(&repo, tip, offset, search)).await
}

#[tauri::command]
async fn other_worktree_changes(
    window: WebviewWindow,
    state: State<'_, AppState>,
    root: PathBuf,
) -> Result<Vec<WorktreeChanges>> {
    let repo = state.require(window.label())?;
    if repo.root != root {
        return Ok(Vec::new());
    }
    worker(move || repo.other_worktree_changes()).await
}

#[tauri::command]
async fn graph_topology(
    window: WebviewWindow,
    state: State<'_, AppState>,
    tips: Vec<String>,
) -> Result<tauri::ipc::Response> {
    let repo = state.require(window.label())?;
    worker(move || repo.graph_topology(&tips).map(tauri::ipc::Response::new)).await
}

#[tauri::command]
async fn graph_labels(
    window: WebviewWindow,
    state: State<'_, AppState>,
    oids: Vec<String>,
) -> Result<Vec<GraphLabel>> {
    let repo = state.require(window.label())?;
    worker(move || repo.graph_labels(&oids)).await
}

#[tauri::command]
async fn branch_deletion_preview(window: WebviewWindow, reference: String) -> Result<BranchDeletionPreview> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.branch_deletion_preview(&reference)).await
}

#[tauri::command]
async fn unpushed_commits(window: WebviewWindow, tip: String) -> Result<Vec<String>> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.unpushed_commits(&tip)).await
}

#[tauri::command]
async fn unpushed_count(window: WebviewWindow, tip: String) -> Result<usize> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.unpushed_count(&tip)).await
}

#[tauri::command]
async fn other_unpushed_count(window: WebviewWindow, head: Option<String>) -> Result<usize> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.other_unpushed_count(head.as_deref())).await
}

#[tauri::command]
async fn commit_info(
    window: WebviewWindow,
    state: State<'_, AppState>,
    oid: String,
) -> Result<Commit> {
    let repo = state.require(window.label())?;
    worker(move || repo.commit(&oid)).await
}

#[tauri::command]
async fn check_history_rewrite(
    window: WebviewWindow,
    state: State<'_, AppState>,
    oid: String,
) -> Result<()> {
    let repo = state.require(window.label())?;
    worker(move || repo.check_rewrite(&[repo.oid(&oid)?])).await
}

#[tauri::command]
async fn squash_candidates(window: WebviewWindow, expected: HistoryTarget) -> Result<Vec<String>> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.squash_candidates(&expected)).await
}

#[tauri::command]
async fn squash_messages(
    window: WebviewWindow,
    expected: HistoryTarget,
    commits: Vec<String>,
) -> Result<Vec<Draft>> {
    let repo = window.state::<AppState>().require(window.label())?;
    worker(move || repo.squash_messages(&expected, &commits)).await
}

#[tauri::command]
async fn diff_files(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: DiffSource,
) -> Result<Vec<DiffFile>> {
    let repo = state.require(window.label())?;
    worker(move || repo.files(&source)).await
}

#[tauri::command]
async fn diff_text(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: DiffSource,
    path: String,
    old_path: Option<String>,
) -> Result<String> {
    let repo = state.require(window.label())?;
    worker(move || repo.diff(&source, &path, old_path.as_deref())).await
}

#[tauri::command]
async fn diff_context(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: Option<DiffSource>,
    path: String,
    missing: bool,
) -> Result<Option<String>> {
    let repo = state.require(window.label())?;
    worker(move || repo.diff_context(source.as_ref(), &path, missing)).await
}

/// The first byte tells a missing file (0) from file contents (1).
#[tauri::command]
async fn file_version(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: Option<DiffSource>,
    path: String,
    after: bool,
) -> Result<tauri::ipc::Response> {
    let repo = state.require(window.label())?;
    worker(move || {
        let bytes = repo.file_version(source.as_ref(), &path, after)?;
        Ok(tauri::ipc::Response::new(match bytes {
            Some(mut bytes) => {
                bytes.insert(0, 1);
                bytes
            }
            None => vec![0],
        }))
    })
    .await
}

#[tauri::command]
async fn conflict_view(window: WebviewWindow, state: State<'_, AppState>, path: String) -> Result<Option<gitrin_core::conflict::ConflictView>> {
    let repo = state.require(window.label())?;
    worker(move || repo.conflict_view(&path)).await
}

#[tauri::command]
async fn conflict_patch(window: WebviewWindow, state: State<'_, AppState>, path: String) -> Result<String> {
    let repo = state.require(window.label())?;
    worker(move || repo.conflict_patch(&path)).await
}

#[tauri::command]
async fn operation(
    window: WebviewWindow,
    state: State<'_, AppState>,
    action: Action,
    plan: Option<OperationPlan>,
    progress: Option<JavaScriptChannelId>,
) -> Result<ActionResult> {
    if matches!(
        action,
        Action::StashSave { .. } | Action::StashApply { .. } | Action::StashDrop { .. }
    ) {
        return Err("Stash の操作はターミナルで行ってください".into());
    }
    let progress = progress.map(|id| id.channel_on(window.as_ref().clone()));
    let OpenWorktree { repo, shared } = state.require_worktree(window.label())?;
    let app = window.app_handle().clone();
    let common = repo.common.clone();
    let updates_history = !matches!(action, Action::Stage { .. } | Action::StageFiles { .. });
    let removed_path = match &action {
        Action::RemoveWorktree { path } => Some(PathBuf::from(path)),
        _ => None,
    };
    let open_result_worktree = !matches!(action, Action::AddWorktree { open_in_new_window: Some(false), .. });
    let origin = window.label().to_string();
    let job_worktree = OpenWorktree { repo: repo.clone(), shared: shared.clone() };
    let root = repo.root.clone();
    let worker_app = app.clone();
    let result = worker(move || {
        let state = worker_app.state::<AppState>();
        let mut common_dirs = Vec::new();
        if let Action::Push { submodule_plan: Some(plan), .. } = &action {
            for entry in &plan.entries {
                common_dirs.push(repo.submodule_member(&repo.root.join(&entry.path))?.common);
            }
        }
        common_dirs.sort_unstable();
        common_dirs.dedup();
        let locks: Vec<_> = common_dirs.iter().filter(|common| **common != repo.common)
            .map(|common| state.shared_repository(common)).collect();
        let _guards = locks.iter().map(|lock| lock.mutation_guard()).collect::<Result<Vec<_>>>()?;
        let report = progress.as_ref().map(|channel| move |percent| {
            let _ = channel.send(percent);
        });
        let reporter = report.as_ref().map(|report| report as ProgressReporter<'_>);
        let result = shared.perform(&repo, action, plan, &origin, reporter);
        for common in common_dirs {
            state.updated(&worker_app, &common, true);
        }
        result
    }).await;
    state.updated(&app, &common, updates_history);
    state.updated_submodules(&app, &root);
    if let Ok(result) = &result {
        if let Some(target) = result.pending_message.clone() {
            app.state::<ai::AiState>().enqueue(&app, window.label(), job_worktree, target);
        }
        if let Some(path) = removed_path {
            let _request = state.open_requests.lock().await;
            state.close_path(&app, &path);
        }
        if let Some(path) = result.worktree.as_ref().filter(|_| open_result_worktree) {
            let path = PathBuf::from(path);
            let target = worker(move || Repository::open(&path)).await?;
            let label = show_repository(&app, target, WindowTarget::New).await?;
            if result.outcome == OperationOutcome::Conflicts {
                let _ = app.emit_to(&label, "show-conflicts", ());
            }
        }
    }
    result
}

#[tauri::command]
fn cancel(window: WebviewWindow, state: State<'_, AppState>) -> Result<()> {
    state.require_worktree(window.label())?.shared.cancel(window.label());
    Ok(())
}

#[tauri::command]
async fn open_external(
    window: WebviewWindow,
    state: State<'_, AppState>,
    kind: String,
    argument: Option<String>,
) -> Result<()> {
    let repo = state.require(window.label())?;
    worker(move || {
        if matches!(kind.as_str(), "editor" | "reveal") {
            let relative = argument.as_deref().ok_or("パスを選択してください")?;
            if kind == "reveal" {
                return local_path::reveal_in_worktree(&repo.root, relative);
            }
            let (path, directory) = local_path::editor_target(&repo.root, relative)?;
            return if directory {
                ide::open_paths(&window, &[&path])
            } else {
                ide::open_paths(&window, &[&repo.root, &path])
            };
        }
        let url = github::external_url(&repo, &kind, argument.as_deref())?;
        network::require_enabled()?;
        open::that_detached(url).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
fn open_web_link(url: String) -> Result<()> {
    network::require_enabled()?;
    let url = tauri::Url::parse(&url).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "https" | "http") || url.host().is_none() {
        return Err("HTTP または HTTPS のリンクを指定してください".into());
    }
    open::that_detached(url.as_str()).map_err(|error| error.to_string())
}

static APP_START: OnceLock<Instant> = OnceLock::new();

fn benchmark_output() -> Option<std::ffi::OsString> {
    std::env::var_os("GITRIN_BENCHMARK_FILE")
}

#[tauri::command]
fn benchmark_ready(window: WebviewWindow, milestone: &str) -> Result<()> {
    let Some(path) = benchmark_output() else {
        return Ok(());
    };
    if !matches!(milestone, "changes" | "graph") {
        return Err("測定項目が不正です".into());
    }
    let elapsed = APP_START
        .get()
        .map(|start| start.elapsed().as_millis())
        .unwrap_or_default();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let line = format!("{} {} {}\n", window.label(), milestone, elapsed);
    file.write_all(line.as_bytes())
        .map_err(|error| error.to_string())
}

struct ToolWindow {
    label: &'static str,
    title: &'static str,
    height: f64,
}

const TOOL_MENUS: &[(&str, &[ToolWindow])] = &[
    (
        "AI",
        &[
            ToolWindow {
                label: "ai-settings",
                title: "AI 設定",
                height: 330.,
            },
            ToolWindow {
                label: "ai-status",
                title: "AI 稼働状況",
                height: 290.,
            },
        ],
    ),
    (
        "IDE",
        &[ToolWindow {
            label: ide::SETTINGS_WINDOW,
            title: "IDE 設定",
            height: 290.,
        }],
    ),
];

fn tool_window(label: &str) -> Option<&'static ToolWindow> {
    TOOL_MENUS
        .iter()
        .flat_map(|(_, windows)| *windows)
        .find(|window| window.label == label)
}

fn show_tool_window(app: &AppHandle, tool: &ToolWindow) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(tool.label) {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    let builder = WebviewWindowBuilder::new(
        app,
        tool.label,
        WebviewUrl::App(format!("index.html?{}", tool.label).into()),
    )
    .title(tool.title)
    .theme(Some(Theme::Dark))
    .background_color(Color(0, 0, 0, 255))
    .inner_size(540., tool.height)
    .min_inner_size(420., 240.)
    .center();
    #[cfg(windows)]
    let builder = builder.menu(Menu::new(app)?);
    builder.build()?.set_focus()
}

fn app_menu(app: &tauri::App) -> tauri::Result<()> {
    let new = MenuItem::with_id(app, "workspace-new", "新規ウィンドウ", true, Some("CmdOrCtrl+N"))?;
    let open = MenuItem::with_id(
        app,
        "workspace-open",
        "リポジトリを開く",
        true,
        Some("CmdOrCtrl+O"),
    )?;
    let clone = MenuItem::with_id(app, "workspace-clone", "Clone", true, None::<&str>)?;
    let init = MenuItem::with_id(
        app,
        "workspace-init",
        "リポジトリを初期化",
        true,
        None::<&str>,
    )?;
    let close = PredefinedMenuItem::close_window(app, None)?;
    let file = Submenu::with_items(app, "ファイル", true, &[&new, &open, &clone, &init, &close])?;
    let remote = MenuItem::with_id(app, "repo-github", "GitHub で開く", true, None::<&str>)?;
    let pr = MenuItem::with_id(app, "repo-pr", "PR 作成ページ", true, None::<&str>)?;
    let log = MenuItem::with_id(app, "repo-log", "Git 操作ログ", true, None::<&str>)?;
    let repository = Submenu::with_items(app, "リポジトリ", true, &[&remote, &pr, &log])?;
    let menu = Menu::new(app)?;
    #[cfg(target_os = "macos")]
    {
        let quit = PredefinedMenuItem::quit(app, None)?;
        menu.append(&Submenu::with_items(app, "Gitrin", true, &[&quit])?)?;
    }
    menu.append(&file)?;
    #[cfg(target_os = "macos")]
    {
        let cut = PredefinedMenuItem::cut(app, Some("カット"))?;
        let copy = MenuItem::with_id(app, "edit-copy", "コピー", true, Some("CmdOrCtrl+C"))?;
        let paste = PredefinedMenuItem::paste(app, Some("ペースト"))?;
        let select_all = PredefinedMenuItem::select_all(app, Some("すべて選択"))?;
        menu.append(&Submenu::with_items(
            app,
            "編集",
            true,
            &[&cut, &copy, &paste, &select_all],
        )?)?;
    }
    menu.append(&repository)?;
    for &(title, windows) in TOOL_MENUS {
        let submenu = Submenu::new(app, title, true)?;
        for tool in windows {
            submenu.append(&MenuItem::with_id(app, tool.label, tool.title, true, None::<&str>)?)?;
        }
        menu.append(&submenu)?;
    }
    let communication = CheckMenuItem::with_id(
        app, network::TOGGLE_ID, "外部通信を許可", true, network::communication_enabled(), None::<&str>,
    )?;
    let communication_menu = Submenu::with_id(app, network::MENU_ID, "通信設定", true)?;
    communication_menu.append(&communication)?;
    menu.append(&communication_menu)?;
    app.set_menu(menu)?;
    Ok(())
}

fn send_menu_event(app: &AppHandle, id: &str) {
    if let Some(tool) = tool_window(id) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            let _request = state.open_requests.lock().await;
            let handle = app.clone();
            if let Err(error) = worker(move || {
                show_tool_window(&handle, tool).map_err(|error| error.to_string())
            })
            .await
            {
                eprintln!("{}を開けません: {error}", tool.title);
            }
        });
        return;
    }
    let window = app.webview_windows().into_values()
        .find(|window| window.is_focused().unwrap_or(false));
    if let Some(window) = window {
        #[cfg(target_os = "macos")]
        if id == "edit-copy"
            && (tool_window(window.label()).is_some() || history_search::owner_label(window.label()).is_some())
        {
            let _ = window.run_on_main_thread(copy_selection);
            return;
        }
        let target = history_search::owner_label(window.label()).unwrap_or(window.label());
        let _ = app.emit_to(target, "app-menu", id);
    }
}

#[cfg(target_os = "macos")]
fn copy_selection() {
    use objc2::{sel, MainThreadMarker};
    use objc2_app_kit::NSApplication;

    if let Some(main) = MainThreadMarker::new() {
        // A nil target sends the standard Copy action through AppKit's responder chain.
        unsafe {
            NSApplication::sharedApplication(main).sendAction_to_from(sel!(copy:), None, None);
        }
    }
}

#[tauri::command]
async fn copy_clipboard(window: WebviewWindow, text: Option<String>) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        use objc2_foundation::NSString;

        let (sender, mut result) = tauri::async_runtime::channel(1);
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let copied = if let Some(text) = text {
                    let pasteboard = NSPasteboard::generalPasteboard();
                    pasteboard.clearContents();
                    // AppKit exports this string as the type for plain text.
                    let plain_text = unsafe { NSPasteboardTypeString };
                    pasteboard.setString_forType(&NSString::from_str(&text), plain_text)
                } else {
                    if owner.is_focused().unwrap_or(false) {
                        copy_selection();
                    }
                    true
                };
                let _ = sender.try_send(copied);
            })
            .map_err(|error| error.to_string())?;
        return match result.recv().await {
            Some(true) => Ok(()),
            _ => Err("クリップボードに書き込めませんでした".into()),
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, text);
        Err("この環境ではブラウザーのコピー操作を使用してください".into())
    }
}

fn main() {
    gitrin_core::git::NETWORK_AUTH.set(github_cli::network_options).ok();
    APP_START.set(Instant::now()).ok();
    tauri::Builder::default()
        .manage(AppState::default())
        .manage(ai::AiState::default())
        .setup(|app| {
            network::load(app.handle());
            app_menu(app)?;
            app.state::<ai::AiState>().load(app.handle());
            let state = app.state::<AppState>();
            if benchmark_output().is_none() {
                state.load_recent(app.handle());
            }
            state.start_watcher(app.handle().clone());
            let mut folders = std::env::args_os()
                .skip(1)
                .filter_map(|value| {
                    let path = Path::new(&value);
                    path.is_dir().then(|| Repository::open(path).ok()).flatten()
                })
                .peekable();
            if folders.peek().is_none() {
                state.welcome(app.handle())?;
            }
            for repo in folders {
                state.open(app.handle(), repo, WindowTarget::New)?;
            }
            Ok(())
        })
        .on_menu_event(|app, event| {
            if event.id().as_ref() == network::TOGGLE_ID {
                network::toggle(app);
                return;
            }
            if event.id().as_ref() == "workspace-new" {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(error) = app.state::<AppState>().welcome(&app) {
                        eprintln!("新規ウィンドウを開けません: {error}");
                    }
                });
                return;
            }
            send_menu_event(app, event.id().as_ref());
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) && window.label().starts_with("work-") {
                let _ = history_search::close(window.app_handle(), window.label());
                window.state::<AppState>().remove(window.label());
            }
        })
        .invoke_handler(tauri::generate_handler![
            pick_folder,
            open_workspace,
            workspace_needs_init,
            recent_worktrees,
            opened_worktrees,
            open_worktree,
            plan_submodule_push,
            submodules::submodule_family,
            submodules::switch_submodule,
            submodules::submodule_compare,
            submodules::submodule_preview,
            submodules::submodule_updates,
            submodules::submodule_operation,
            snapshot,
            history,
            graph_topology,
            other_worktree_changes,
            graph_labels,
            branch_deletion_preview,
            history_search::open_history_search,
            history_search::close_history_search,
            history_search::update_history_search,
            github::github_account,
            network::communication_enabled,
            github::github_pull_request_page,
            github::publish_github,
            open_web_link,
            copy_clipboard,
            unpushed_commits,
            unpushed_count,
            other_unpushed_count,
            commit_info,
            check_history_rewrite,
            squash_candidates,
            squash_messages,
            diff_files,
            diff_text,
            diff_context,
            file_version,
            conflict_view,
            conflict_patch,
            operation,
            cancel,
            ai::ai_preferences,
            ai::save_ai_settings,
            ai::open_worktree_harness,
            ide::ide_preferences,
            ide::pick_ide_application,
            ide::save_ide_settings,
            ide::open_worktree_ide,
            ai::ai_jobs,
            ai::regenerate_message,
            ai::answer_ai_prompt,
            ai::forget_ai_repository,
            ai::cancel_ai_job,
            open_external,
            benchmark_ready
        ])
        .run(tauri::generate_context!())
        .expect("Gitrin の起動に失敗しました");
}
