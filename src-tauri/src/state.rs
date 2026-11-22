use crate::repository_state::{OpenWorktree, SharedRepositories};
use gitrin_core::{git::Result, Repository};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
use tauri::{webview::Color, AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindowBuilder};

#[derive(Default)]
pub struct AppState {
    pub open_requests: tauri::async_runtime::Mutex<()>,
    windows: Mutex<HashMap<String, OpenWorktree>>,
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
        let origin = match &target {
            WindowTarget::OpenFrom(label) | WindowTarget::Replace(label) => Some(label.as_str()),
            WindowTarget::New => None,
        };
        let source = origin
            .map(|label| {
                app.get_webview_window(label)
                    .ok_or("元のウィンドウが閉じられました")
            })
            .transpose()?;
        let mut windows = self.windows.lock().unwrap();
        if let Some(label) = windows
            .iter()
            .find_map(|(label, old)| (old.repo.root == repo.root).then(|| label.clone()))
        {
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
            matches!(target, WindowTarget::Replace(_)) || !windows.contains_key(*label)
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
        if let Some(repo) = repo {
            self.unwatch_repository(&repo.repo);
        }
    }

    fn unwatch_repository(&self, repo: &Repository) {
        let windows = self.windows.lock().unwrap();
        if !windows.values().any(|open| open.repo.root == repo.root) {
            self.watch(&repo.root, false);
        }
        if !windows.values().any(|open| open.repo.common == repo.common) {
            self.watch(&repo.common, false);
        } else if repo.common.starts_with(&repo.root) {
            self.watch(&repo.common, true);
        }
    }

    pub fn close_path(&self, app: &AppHandle, path: &Path) {
        let label = self
            .windows
            .lock()
            .unwrap()
            .iter()
            .find_map(|(label, worktree)| (worktree.repo.root == path).then(|| label.clone()));
        if let Some(window) = label.and_then(|label| app.get_webview_window(&label)) {
            let _ = window.close();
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
            let mut shared_updates = HashMap::new();
            for path in event.paths {
                for (label, worktree) in &repos {
                    let repo = &worktree.repo;
                    if let Ok(relative) = path.strip_prefix(&repo.common) {
                        let head = relative.starts_with("refs")
                            || relative == Path::new("packed-refs")
                            || relative.starts_with("reftable")
                            || relative == Path::new("config");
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
                            let _ =
                                app.emit_to(label, "repo-updated", relative == Path::new("HEAD"));
                        }
                    } else if path.starts_with(&repo.root) {
                        let _ = app.emit_to(label, "repo-updated", false);
                    }
                }
            }
            for (common, history) in shared_updates {
                state.updated(&app, &common, history);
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
