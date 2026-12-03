use gitrin_core::{
    git::{ProgressReporter, Result},
    model::{Action, ActionResult, BranchRefs, HistoryPage, OperationPlan, Search, Snapshot},
    repository::canonical,
    Repository,
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, Weak,
    },
    time::{Duration, Instant},
};

pub fn resolve_worktree(current: &Repository, path: &Path) -> Result<Repository> {
    let invalid = "グラフでワークツリーを選び直してください";
    if !current.worktrees()?.iter().any(|tree| {
        Path::new(&tree.path) == path && !tree.bare && !tree.prunable
    }) {
        return Err(invalid.into());
    }
    let target = Repository::open(path)?;
    if target.common != current.common || target.root != canonical(path)? {
        return Err(invalid.into());
    }
    Ok(target)
}

#[derive(Clone)]
pub struct OpenWorktree {
    pub repo: Repository,
    pub shared: Arc<SharedRepository>,
}

#[derive(Default)]
pub struct SharedRepositories {
    by_common_dir: Mutex<HashMap<PathBuf, Weak<SharedRepository>>>,
}

impl SharedRepositories {
    pub fn acquire(&self, common: &Path) -> Arc<SharedRepository> {
        let mut entries = self.by_common_dir.lock().unwrap();
        // Windows and in-flight workers own the state. Reopening a worktree
        // while an old worker is still running must reuse its mutation lock.
        entries.retain(|_, state| state.strong_count() != 0);
        let entry = entries.entry(common.to_owned()).or_default();
        if let Some(state) = entry.upgrade() {
            return state;
        }
        let state = Arc::new(SharedRepository::default());
        *entry = Arc::downgrade(&state);
        state
    }

    pub fn get(&self, common: &Path) -> Option<Arc<SharedRepository>> {
        self.by_common_dir.lock().unwrap().get(common)?.upgrade()
    }
}

type PageKey = (Option<String>, Option<String>, usize);
type HistoryCache = Mutex<VecDeque<(PageKey, HistoryPage)>>;

#[derive(Default)]
pub struct SharedRepository {
    mutation: Mutex<()>,
    network: Mutex<Option<(String, Arc<AtomicBool>)>>,
    history: HistoryCache,
    branch_refs: Mutex<Option<(Instant, BranchRefs)>>,
    generation: AtomicU64,
}

impl SharedRepository {
    pub fn snapshot(&self, repo: &Repository) -> Result<Snapshot> {
        if repo.git_dir.join("config.worktree").exists() {
            return repo.snapshot();
        }
        let mut cache = self.branch_refs.lock().unwrap();
        let refs = match cache.as_ref() {
            Some((time, refs)) if time.elapsed() < Duration::from_secs(1) => refs.clone(),
            _ => {
                let refs = repo.branch_refs()?;
                *cache = Some((Instant::now(), refs.clone()));
                refs
            }
        };
        drop(cache);
        repo.snapshot_with_branch_refs(refs)
    }

    pub fn history(
        &self,
        repo: &Repository,
        tip: Option<String>,
        offset: usize,
        search: Option<Search>,
    ) -> Result<HistoryPage> {
        if search.is_some() {
            return repo.history(tip.as_deref(), offset, 180, search.as_ref());
        }
        let graph_head = if tip.is_none() && repo.branch().is_none() {
            repo.head()
        } else {
            None
        };
        let key = (tip, graph_head, offset);
        if let Some(page) = self
            .history
            .lock()
            .unwrap()
            .iter()
            .find(|(entry, _)| entry == &key)
            .map(|(_, page)| page.clone())
        {
            return Ok(page);
        }
        let generation = self.generation.load(Ordering::Relaxed);
        let page = repo.history(key.0.as_deref(), offset, 180, None)?;
        if offset <= 180 * 32 {
            let mut history = self.history.lock().unwrap();
            if self.generation.load(Ordering::Relaxed) == generation {
                history.push_front((key, page.clone()));
                history.truncate(10);
            }
        }
        Ok(page)
    }

    pub fn perform(
        &self,
        repo: &Repository,
        action: Action,
        plan: Option<OperationPlan>,
        origin: &str,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<ActionResult> {
        self.with_mutation(|| {
            let network = matches!(
                action,
                Action::Fetch
                    | Action::Pull { .. }
                    | Action::Push { .. }
                    | Action::ContinuePush { .. }
            );
            let run = |cancel: &AtomicBool| repo.run_operation_with_progress(action, plan, cancel, progress);
            if network { self.with_cancel(origin, run) } else { run(&AtomicBool::new(false)) }
        })
    }

    pub fn with_cancel<T>(&self, origin: &str, operation: impl FnOnce(&AtomicBool) -> Result<T>) -> Result<T> {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut network = self.network.lock().unwrap();
            if network.is_some() { return Err("同じリポジトリで別の通信操作が進行中です".into()); }
            *network = Some((origin.into(), cancel.clone()));
        }
        let result = operation(&cancel);
        *self.network.lock().unwrap() = None;
        result
    }

    pub fn mutation_guard(&self) -> Result<MutexGuard<'_, ()>> {
        self.mutation.try_lock().map_err(|_| "同じリポジトリで別の操作が進行中です".into())
    }

    pub fn with_mutation<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let _lock = self.mutation_guard()?;
        operation()
    }

    pub fn cancel(&self, label: &str) {
        if let Some((owner, flag)) = self.network.lock().unwrap().as_ref() {
            if owner == label {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.history.lock().unwrap().clear();
        *self.branch_refs.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_while_an_old_worker_is_active_reuses_the_mutation_lock() {
        let registry = SharedRepositories::default();
        let common = Path::new("repo/.git");
        let original_window = registry.acquire(common);
        let worker = Arc::clone(&original_window);
        let running = worker.mutation.lock().unwrap();

        drop(original_window);
        let reopened_window = registry.acquire(common);
        assert!(Arc::ptr_eq(&worker, &reopened_window));
        assert!(reopened_window.mutation.try_lock().is_err());
        let other_repository = registry.acquire(Path::new("other/.git"));
        assert!(other_repository.mutation.try_lock().is_ok());

        drop(running);
        assert!(reopened_window.mutation.try_lock().is_ok());
        drop(worker);
        drop(reopened_window);
        assert!(registry.get(common).is_none());
    }
}
