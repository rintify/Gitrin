use crate::repository_state::{OpenWorktree, SharedRepositories, SharedRepository};
use gitrin_core::{git::Result, Repository};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tauri::{webview::Color, AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindowBuilder};

#[derive(Default)]
pub struct AppState {
    pub open_requests: tauri::async_runtime::Mutex<()>,
    windows: Mutex<HashMap<String, OpenWorktree>>,
    families: Mutex<HashMap<String, PathBuf>>,
    recent: Mutex<Vec<PathBuf>>,
    shared: SharedRepositories,
    next: AtomicU64,
    watcher: Mutex<Option<RecommendedWatcher>>,
}

const RECENT_LIMIT: usize = 12;

pub enum WindowTarget {
    New,
    OpenFrom(String),
    Replace(String),
    Family(String),
}

impl AppState {
    pub fn worktree(&self, label: &str) -> Option<OpenWorktree> {
        self.windows.lock().unwrap().get(label).cloned()
    }

    pub fn require_worktree(&self, label: &str) -> Result<OpenWorktree> {
        self.worktree(label)
            .ok_or_else(|| "リポジトリを開いてください".into())
    }

    pub fn require(&self, label: &str) -> Result<Repository> {
        self.require_worktree(label).map(|worktree| worktree.repo)
    }

    pub fn welcome(&self, app: &AppHandle) -> Result<()> {
        self.build(app, &self.label(), "Gitrin")
    }

    pub fn load_recent(&self, app: &AppHandle) {
        let Some(mut paths) = recent_path(app)
            .ok()
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice::<Vec<PathBuf>>(&data).ok())
        else {
            return;
        };
        paths.truncate(RECENT_LIMIT);
        *self.recent.lock().unwrap() = paths;
    }

    pub fn recent_worktrees(&self) -> Vec<PathBuf> {
        self.recent.lock().unwrap().clone()
    }

    fn remember(&self, app: &AppHandle, root: &Path) {
        if crate::benchmark_output().is_some() {
            return;
        }
        let mut recent = self.recent.lock().unwrap();
        if recent.first().is_some_and(|path| path == root) {
            return;
        }
        recent.retain(|path| path != root);
        recent.insert(0, root.to_owned());
        recent.truncate(RECENT_LIMIT);
        if let Err(error) = save_recent(app, &recent) {
            eprintln!("最近開いたワークツリーを保存できません: {error}");
        }
    }

    // After startup, callers serialize requests through open_requests.
    pub fn open(
        &self,
        app: &AppHandle,
        repo: Repository,
        target: WindowTarget,
    ) -> Result<String> {
        if !repo.root.join(".git").exists() || !repo.git_dir.is_dir() {
            return Err("リポジトリの作業フォルダが変更されました".into());
        }
        let origin = match &target {
            WindowTarget::OpenFrom(label) | WindowTarget::Replace(label) | WindowTarget::Family(label) => Some(label.as_str()),
            WindowTarget::New => None,
        };
        let source = origin
            .map(|label| {
                app.get_webview_window(label)
                    .ok_or("元のウィンドウが閉じられました")
            })
            .transpose()?;
        let mut windows = self.windows.lock().unwrap();
        let family = matches!(target, WindowTarget::Family(_));
        if let Some(label) = windows.iter().find_map(|(label, old)| {
            (old.repo.root == repo.root && (!family || Some(label.as_str()) == origin)).then(|| label.clone())
        }) {
            drop(windows);
            let window = app
                .get_webview_window(&label)
                .ok_or("対象のウィンドウが閉じられました")?;
            window.unminimize().map_err(|error| error.to_string())?;
            window.show().map_err(|error| error.to_string())?;
            window.set_focus().map_err(|error| error.to_string())?;
            if let Some(source) = source.filter(|source| source.label() != label) {
                source.close().map_err(|error| error.to_string())?;
            }
            self.remember(app, &repo.root);
            return Ok(label);
        }
        let reuse = origin.filter(|label| {
            matches!(target, WindowTarget::Replace(_) | WindowTarget::Family(_)) || !windows.contains_key(*label)
        });
        let label = reuse.map(str::to_owned).unwrap_or_else(|| self.label());
        let common_open = windows.values().any(|open| open.repo.common == repo.common);
        let shared = self.shared.acquire(&repo.common);
        let previous = windows.insert(
            label.clone(),
            OpenWorktree { repo: repo.clone(), shared: shared.clone() },
        );
        drop(windows);
        if !common_open {
            shared.invalidate();
        }
        if let Some(previous) = previous {
            self.unwatch_repository(&previous.repo);
        }
        self.watch(&repo.root, true);
        if !common_open && !repo.common.starts_with(&repo.root) {
            self.watch(&repo.common, true);
        }
        let name = repo
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = format!("{name} · Gitrin");
        if reuse.is_some() {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.set_title(&title);
            }
            let _ = app.emit_to(&label, "repo-opened", ());
        } else if let Err(error) = self.build(app, &label, &title) {
            self.remove(&label);
            return Err(error);
        }
        self.remember(app, &repo.root);
        Ok(label)
    }

    fn label(&self) -> String {
        format!("work-{}", self.next.fetch_add(1, Ordering::Relaxed))
    }

    fn build(&self, app: &AppHandle, label: &str, title: &str) -> Result<()> {
        let path = if crate::benchmark_output().is_some() {
            if std::env::var_os("GITRIN_BENCHMARK_GRAPH").is_some() {
                "index.html?benchmark=graph"
            } else {
                "index.html?benchmark=changes"
            }
        } else {
            "index.html"
        };
        let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App(path.into()))
            .title(title)
            .theme(Some(Theme::Dark))
            .background_color(Color(0, 0, 0, 255));
        #[cfg(target_os = "macos")]
        let window = window
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(12., 16.));
        window
            .inner_size(1240., 820.)
            .min_inner_size(760., 530.)
            .build()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub fn opened_worktrees(&self, label: &str) -> Result<Vec<PathBuf>> {
        let windows = self.windows.lock().unwrap();
        let current = &windows.get(label).ok_or("リポジトリを開いてください")?.repo;
        Ok(windows
            .values()
            .filter(|worktree| worktree.repo.common == current.common)
            .map(|worktree| worktree.repo.root.clone())
            .collect())
    }

    pub fn remove(&self, label: &str) {
        let repo = self.windows.lock().unwrap().remove(label);
        let family = self.families.lock().unwrap().remove(label);
        if let Some(repo) = repo {
            self.unwatch_repository(&repo.repo);
        }
        if let Some(root) = family {
            self.unwatch_family(&root);
        }
    }

    fn unwatch_repository(&self, repo: &Repository) {
        let windows = self.windows.lock().unwrap();
        let families = self.families.lock().unwrap();
        if !windows.values().any(|open| open.repo.root == repo.root)
            && !families.values().any(|root| root == &repo.root)
        {
            self.watch(&repo.root, false);
        }
        if !windows.values().any(|open| open.repo.common == repo.common)
            && !families.values().any(|root| root == &repo.common)
        {
            self.watch(&repo.common, false);
        } else if repo.common.starts_with(&repo.root) {
            self.watch(&repo.common, true);
        }
    }

    pub fn close_path(&self, app: &AppHandle, path: &Path) {
        let labels: Vec<_> = self
            .windows
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, worktree)| worktree.repo.root == path)
            .map(|(label, _)| label.clone())
            .collect();
        for label in labels {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.close();
            }
        }
    }

    pub fn shared_repository(&self, common: &Path) -> Arc<SharedRepository> {
        self.shared.acquire(common)
    }

    pub fn has_open_checkout(&self, path: &Path) -> bool {
        self.windows.lock().unwrap().values().any(|workspace| workspace.repo.root.starts_with(path))
    }

    pub fn has_other_window(&self, root: &Path, origin: &str) -> bool {
        self.windows.lock().unwrap().iter().any(|(label, workspace)| {
            label != origin && workspace.repo.root == root
        })
    }

    pub fn watch_family(&self, label: &str, expected: &Path, root: Option<PathBuf>) {
        let windows = self.windows.lock().unwrap();
        if !windows.get(label).is_some_and(|worktree| worktree.repo.root == expected) {
            return;
        }
        let mut families = self.families.lock().unwrap();
        if families.get(label) == root.as_ref() {
            return;
        }
        let previous = if let Some(root) = root {
            self.watch(&root, true);
            families.insert(label.into(), root)
        } else {
            families.remove(label)
        };
        drop(families);
        drop(windows);
        if let Some(previous) = previous {
            self.unwatch_family(&previous);
        }
    }

    fn unwatch_family(&self, path: &Path) {
        let windows = self.windows.lock().unwrap();
        let families = self.families.lock().unwrap();
        if !windows.values().any(|workspace| workspace.repo.root == path || workspace.repo.common == path)
            && !families.values().any(|root| root == path)
        {
            self.watch(path, false);
        }
    }

    pub fn updated_submodules(&self, app: &AppHandle, root: &Path) {
        let windows = self.windows.lock().unwrap();
        let families = self.families.lock().unwrap();
        for (label, workspace) in windows.iter() {
            if root.starts_with(&workspace.repo.root) || workspace.repo.root.starts_with(root)
                || families.get(label).is_some_and(|family| root.starts_with(family))
            {
                let _ = app.emit_to(label, "submodules-updated", ());
            }
        }
    }

    pub fn updated(&self, app: &AppHandle, common: &Path, history: bool) {
        if history {
            if let Some(shared) = self.shared.get(common) {
                shared.invalidate();
            }
        }
        for (label, worktree) in self.windows.lock().unwrap().iter() {
            if worktree.repo.common == common {
                let _ = app.emit_to(label, "repo-updated", history);
            }
        }
    }

    pub fn start_watcher(&self, app: AppHandle) {
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else {
                return;
            };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let state = app.state::<Self>();
            let repos = state.windows.lock().unwrap().clone();
            let families = state.families.lock().unwrap().clone();
            let mut shared_updates = HashMap::new();
            let mut family_updates = HashSet::new();
            // One event can carry thousands of paths; notify each window once per event.
            let mut window_updates = HashMap::<&String, bool>::new();
            // Index, merge and rebase files of other worktrees live under `worktrees/`.
            let mut worktree_updates = HashSet::new();
            for path in event.paths {
                for (label, root) in &families {
                    if path.strip_prefix(root).is_ok_and(|relative| {
                        !relative.starts_with(".git/objects") && !relative.starts_with(".git/logs")
                    }) && repos.get(label).is_some_and(|repo| !path.starts_with(&repo.repo.root))
                    {
                        family_updates.insert(label);
                    }
                }
                for (label, worktree) in &repos {
                    let repo = &worktree.repo;
                    if let Ok(relative) = path.strip_prefix(&repo.common) {
                        let head = relative.starts_with("refs")
                            || relative == Path::new("packed-refs")
                            || relative.starts_with("reftable")
                            || relative == Path::new("config");
                        if relative.starts_with("worktrees") {
                            worktree_updates.insert(label);
                        }
                        if head
                            || relative.starts_with("worktrees")
                            || relative.starts_with("config")
                        {
                            shared_updates
                                .entry(repo.common.clone())
                                .and_modify(|value| *value |= head)
                                .or_insert(head);
                        } else if !relative.starts_with("objects")
                            && !relative.starts_with("logs")
                            && path.starts_with(&repo.git_dir)
                        {
                            *window_updates.entry(label).or_default() |= relative == Path::new("HEAD");
                        }
                    } else if path.starts_with(&repo.root) {
                        window_updates.entry(label).or_default();
                    }
                }
            }
            for label in worktree_updates {
                let _ = app.emit_to(label.as_str(), "worktrees-updated", ());
            }
            for (label, history) in window_updates {
                let _ = app.emit_to(label.as_str(), "repo-updated", history);
            }
            for (common, history) in shared_updates {
                state.updated(&app, &common, history);
            }
            for label in family_updates {
                let _ = app.emit_to(label, "submodules-updated", ());
            }
        });
        if let Ok(watcher) = watcher {
            *self.watcher.lock().unwrap() = Some(watcher);
        }
    }

    fn watch(&self, path: &Path, enabled: bool) {
        if let Some(watcher) = self.watcher.lock().unwrap().as_mut() {
            if enabled {
                let _ = watcher.watch(path, RecursiveMode::Recursive);
            } else {
                let _ = watcher.unwatch(path);
            }
        }
    }
}

fn recent_path(app: &AppHandle) -> Result<PathBuf> {
    app.path().app_data_dir()
        .map(|dir| dir.join("recent-worktrees.json"))
        .map_err(|error| error.to_string())
}

fn save_recent(app: &AppHandle, paths: &[PathBuf]) -> Result<()> {
    let path = recent_path(app)?;
    let dir = path.parent().ok_or("履歴の保存先がありません")?;
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let data = serde_json::to_vec(paths).map_err(|error| error.to_string())?;
    let temp = dir.join(format!("recent-worktrees-{}.tmp", std::process::id()));
    fs::write(&temp, data).map_err(|error| error.to_string())?;
    fs::rename(&temp, &path).map_err(|error| error.to_string())
}
