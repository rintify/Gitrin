mod cli;
mod secrets;

use crate::{repository_state::OpenWorktree, settings_file::save_json, state::AppState};
use gitrin_core::{
    git::{network_active, network_ticket, Result},
    model::HistoryTarget,
    repository::canonical,
    Repository,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use tauri::{
    webview::Color, AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

pub const MENU_ITEMS: [(&str, &str); 2] =
    [("ai-settings", "AI 設定"), ("ai-status", "AI 稼働状況")];

pub fn is_window(label: &str) -> bool {
    MENU_ITEMS.iter().any(|(id, _)| *id == label)
}

pub fn open_window(app: &AppHandle, id: &str) -> bool {
    let Some(&(label, title)) = MENU_ITEMS.iter().find(|(key, _)| *key == id) else {
        return false;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _request = state.open_requests.lock().await;
        let handle = app.clone();
        if let Err(error) = crate::worker(move || {
            show_window(&handle, label, title).map_err(|error| error.to_string())
        })
        .await
        {
            eprintln!("{title}を開けません: {error}");
        }
    });
    true
}

fn show_window(app: &AppHandle, label: &str, title: &str) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(label) {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    let builder = WebviewWindowBuilder::new(
        app,
        label,
        WebviewUrl::App(format!("index.html?{label}").into()),
    )
    .title(title)
    .theme(Some(Theme::Dark))
    .background_color(Color(0, 0, 0, 255))
    .inner_size(540., if label == "ai-settings" { 330. } else { 290. })
    .min_inner_size(420., 240.)
    .center();
    #[cfg(windows)]
    let builder = builder.menu(tauri::menu::Menu::new(app)?);
    builder.build()?.set_focus()
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Harness {
    #[default]
    Codex,
    Claude,
}

impl Harness {
    fn command(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }
}

#[tauri::command]
pub async fn open_worktree_harness(
    window: WebviewWindow,
    state: State<'_, AppState>,
    ai: State<'_, AiState>,
    path: PathBuf,
) -> Result<()> {
    let current = state.require(window.label())?;
    let harness = ai.0.lock().unwrap().settings.worktree_harness;
    crate::worker(move || {
        if !current.worktrees()?.iter().any(|tree| {
            Path::new(&tree.path) == path && !tree.bare && !tree.prunable
        }) {
            return Err("グラフでワークツリーを選び直してください".into());
        }
        let target = Repository::open(&path)?;
        if target.common != current.common || target.root != canonical(&path)? {
            return Err("グラフでワークツリーを選び直してください".into());
        }
        cli::open_interactive(harness, &target.root)
    })
    .await
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Settings {
    enabled: bool,
    harness: Harness,
    #[serde(default)]
    worktree_harness: Harness,
    model: String,
    effort: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            harness: Harness::Codex,
            worktree_harness: Harness::default(),
            model: "gpt-6-luna".into(),
            effort: "low".into(),
        }
    }
}

#[derive(Serialize)]
struct Model {
    id: &'static str,
    label: &'static str,
    harness: Harness,
    efforts: &'static [&'static str],
}

const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const CODEX_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];
const MODELS: &[Model] = &[
    Model {
        id: "gpt-6-luna",
        label: "GPT-6 Luna",
        harness: Harness::Codex,
        efforts: EFFORTS,
    },
    Model {
        id: "gpt-6.2-sol",
        label: "GPT-6.2 Sol",
        harness: Harness::Codex,
        efforts: CODEX_EFFORTS,
    },
    Model {
        id: "gpt-6.1-terra",
        label: "GPT-6.1 Terra",
        harness: Harness::Codex,
        efforts: CODEX_EFFORTS,
    },
    Model {
        id: "gpt-6.2-astra",
        label: "GPT-6.2 Astra",
        harness: Harness::Codex,
        efforts: CODEX_EFFORTS,
    },
    Model {
        id: "haiku",
        label: "Haiku",
        harness: Harness::Claude,
        efforts: EFFORTS,
    },
    Model {
        id: "sonnet",
        label: "Sonnet",
        harness: Harness::Claude,
        efforts: EFFORTS,
    },
    Model {
        id: "opus",
        label: "Opus",
        harness: Harness::Claude,
        efforts: EFFORTS,
    },
];

impl Settings {
    fn valid(&self) -> bool {
        MODELS.iter().any(|model| {
            model.harness == self.harness
                && model.id == self.model
                && model.efforts.contains(&self.effort.as_str())
        })
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Queued,
    Running,
    Confirming,
    Cancelling,
    Applying,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    Repository,
    Secrets,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny,
    Skip,
}

#[derive(Clone, Serialize)]
struct Prompt {
    kind: PromptKind,
    findings: Vec<secrets::Finding>,
}

#[derive(Clone, Deserialize, Serialize)]
struct RepositoryPermission {
    allowed: bool,
    created: Option<SystemTime>,
}

fn repository_created(common: &Path) -> Option<SystemTime> {
    fs::metadata(common)
        .and_then(|metadata| metadata.created())
        .ok()
}

#[derive(Deserialize, Serialize)]
struct StoredSettings {
    #[serde(flatten)]
    settings: Settings,
    #[serde(default)]
    repositories: BTreeMap<PathBuf, RepositoryPermission>,
}

struct Job {
    worktree: OpenWorktree,
    target: HistoryTarget,
    settings: Settings,
    phase: Phase,
    owner: String,
    ticket: u64,
    prompt: Option<Prompt>,
    answer: Option<Decision>,
    cancel: Arc<AtomicBool>,
}

#[derive(Serialize)]
pub struct JobView {
    id: u64,
    root: String,
    branch: String,
    oid: String,
    harness: Harness,
    model: String,
    phase: Phase,
    prompt: Option<Prompt>,
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    repositories: BTreeMap<PathBuf, RepositoryPermission>,
    jobs: BTreeMap<u64, Job>,
    running: HashSet<PathBuf>,
    next: u64,
    last_error: Option<String>,
}

#[derive(Default)]
pub struct AiState(Mutex<Inner>, Condvar);

impl AiState {
    pub fn load(&self, app: &AppHandle) {
        if let Some(stored) = settings_path(app)
            .ok()
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice::<StoredSettings>(&data).ok())
            .filter(|stored| stored.settings.valid())
        {
            let mut state = self.0.lock().unwrap();
            state.settings = stored.settings;
            state.repositories = stored.repositories;
        }
    }

    pub fn enqueue(
        &self,
        app: &AppHandle,
        owner: &str,
        worktree: OpenWorktree,
        target: HistoryTarget,
    ) {
        let Ok(ticket) = network_ticket() else { return };
        let common = worktree.repo.common.clone();
        let mut state = self.0.lock().unwrap();
        let denied = state.repositories.get(&common).is_some_and(|permission| {
            !permission.allowed && permission.created == repository_created(&common)
        });
        if !state.settings.enabled || denied {
            return;
        }
        let start = state.running.insert(common.clone());
        let id = state.next;
        state.next += 1;
        let settings = state.settings.clone();
        state.jobs.insert(
            id,
            Job {
                worktree,
                target,
                settings,
                phase: Phase::Queued,
                owner: owner.to_owned(),
                ticket,
                prompt: None,
                answer: None,
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        drop(state);
        changed(app);
        if start {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || run_queue(app, common));
        }
    }
}

fn run_queue(app: AppHandle, common: PathBuf) {
    let ai = app.state::<AiState>();
    loop {
        let (id, worktree, target, settings, cancel, ticket) = {
            let mut state = ai.0.lock().unwrap();
            let Some((id, job)) = state
                .jobs
                .iter_mut()
                .find(|(_, job)| job.worktree.repo.common == common)
            else {
                state.running.remove(&common);
                return;
            };
            job.phase = Phase::Running;
            (
                *id,
                job.worktree.clone(),
                job.target.clone(),
                job.settings.clone(),
                job.cancel.clone(),
                job.ticket,
            )
        };
        changed(&app);
        let result = generate_and_apply(&app, id, &worktree, &target, &settings, &cancel, ticket);
        let mut state = ai.0.lock().unwrap();
        state.jobs.remove(&id);
        let updated = match result {
            Ok(oids) => {
                for job in state.jobs.values_mut().filter(|job| {
                    job.worktree.repo.common == common && job.target.branch == target.branch
                }) {
                    if let Some(new) = oids.get(&job.target.head) {
                        job.target.head.clone_from(new);
                    }
                }
                !oids.is_empty()
            }
            Err(error) => {
                if network_active(ticket) && !cancel.load(Ordering::Acquire) {
                    state.last_error = Some(error);
                }
                false
            }
        };
        drop(state);
        if updated {
            app.state::<AppState>().updated(&app, &common, true);
        }
        changed(&app);
    }
}

fn confirm(app: &AppHandle, id: u64, prompt: Prompt) -> Decision {
    let ai = app.state::<AiState>();
    let mut state = ai.0.lock().unwrap();
    let job = state.jobs.get_mut(&id).unwrap();
    job.phase = Phase::Confirming;
    job.prompt = Some(prompt);
    drop(state);
    changed(app);

    state = ai.0.lock().unwrap();
    loop {
        let enabled = state.settings.enabled;
        let job = state.jobs.get_mut(&id).unwrap();
        if !enabled
            || job.cancel.load(Ordering::Acquire)
            || !network_active(job.ticket)
            || app.get_webview_window(&job.owner).is_none()
        {
            return Decision::Skip;
        }
        if let Some(answer) = job.answer.take() {
            job.prompt = None;
            job.phase = Phase::Running;
            drop(state);
            changed(app);
            return answer;
        }
        (state, _) =
            ai.1.wait_timeout(state, Duration::from_millis(250))
                .unwrap();
    }
}

fn repository_allowed(app: &AppHandle, id: u64, common: &Path) -> Result<bool> {
    let ai = app.state::<AiState>();
    let created = repository_created(common);
    if let Some(permission) = ai.0.lock().unwrap().repositories.get(common) {
        if permission.created == created {
            return Ok(permission.allowed);
        }
    }
    let decision = confirm(
        app,
        id,
        Prompt {
            kind: PromptKind::Repository,
            findings: Vec::new(),
        },
    );
    if matches!(decision, Decision::Skip) {
        return Ok(false);
    }
    let allowed = matches!(decision, Decision::Allow);
    let mut state = ai.0.lock().unwrap();
    let mut repositories = state.repositories.clone();
    repositories.insert(common.to_owned(), RepositoryPermission { allowed, created });
    persist(app, &state.settings, &repositories)?;
    state.repositories = repositories;
    Ok(allowed)
}

fn generate_and_apply(
    app: &AppHandle,
    id: u64,
    worktree: &OpenWorktree,
    target: &HistoryTarget,
    settings: &Settings,
    cancel: &AtomicBool,
    ticket: u64,
) -> Result<std::collections::HashMap<String, String>> {
    let repo = &worktree.repo;
    if !network_active(ticket) || !repository_allowed(app, id, &repo.common)? {
        return Ok(Default::default());
    }
    let program = cli::executable(settings.harness)?;
    repo.check_rewrite(std::slice::from_ref(&target.head))?;
    let input = repo.commit_message_input(&target.head, cancel)?;
    let findings = secrets::detect(&input);
    if !findings.is_empty()
        && !matches!(
            confirm(
                app,
                id,
                Prompt {
                    kind: PromptKind::Secrets,
                    findings
                }
            ),
            Decision::Allow
        )
    {
        return Ok(Default::default());
    }
    let ai = app.state::<AiState>();
    if !ai.0.lock().unwrap().settings.enabled {
        return Ok(Default::default());
    }
    let draft = cli::generate(&program, settings, input, cancel, ticket)?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(Default::default());
        }
        let mut acquired = false;
        let result = worktree.shared.with_mutation(|| {
            acquired = true;
            let mut state = ai.0.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return Ok(Default::default());
            }
            state.jobs.get_mut(&id).unwrap().phase = Phase::Applying;
            drop(state);
            changed(app);
            repo.apply_generated_message(&target.branch, &target.head, draft.clone())
        });
        if acquired || started.elapsed() >= Duration::from_secs(120) {
            return result;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn settings_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|err| err.to_string())?
        .join("ai.json"))
}

fn changed(app: &AppHandle) {
    let _ = app.emit("ai-changed", ());
}

#[derive(Serialize)]
pub struct Preferences {
    settings: Settings,
    models: &'static [Model],
    last_error: Option<String>,
    repositories: BTreeMap<PathBuf, bool>,
}

#[tauri::command]
pub fn ai_preferences(state: State<'_, AiState>) -> Preferences {
    let state = state.0.lock().unwrap();
    Preferences {
        settings: state.settings.clone(),
        models: MODELS,
        last_error: state.last_error.clone(),
        repositories: state
            .repositories
            .iter()
            .map(|(path, permission)| (path.clone(), permission.allowed))
            .collect(),
    }
}

#[tauri::command]
pub fn save_ai_settings(
    window: WebviewWindow,
    state: State<'_, AiState>,
    settings: Settings,
) -> Result<()> {
    if window.label() != "ai-settings" || !settings.valid() {
        return Err("モデルとエフォートを確認してください".into());
    }
    let mut state = state.0.lock().unwrap();
    persist(window.app_handle(), &settings, &state.repositories)?;
    state.settings = settings;
    state.last_error = None;
    Ok(())
}

fn persist(
    app: &AppHandle,
    settings: &Settings,
    repositories: &BTreeMap<PathBuf, RepositoryPermission>,
) -> Result<()> {
    let stored = StoredSettings {
        settings: settings.clone(),
        repositories: repositories.clone(),
    };
    save_json(&settings_path(app)?, &stored)
        .map_err(|error| format!("AI 設定を保存できません\n{error}"))
}

#[tauri::command]
pub fn forget_ai_repository(
    window: WebviewWindow,
    state: State<'_, AiState>,
    common: PathBuf,
) -> Result<()> {
    if window.label() != "ai-settings" {
        return Err("AI 設定から変更してください".into());
    }
    let mut state = state.0.lock().unwrap();
    let mut repositories = state.repositories.clone();
    repositories.remove(&common);
    persist(window.app_handle(), &state.settings, &repositories)?;
    state.repositories = repositories;
    Ok(())
}

#[tauri::command]
pub fn answer_ai_prompt(
    window: WebviewWindow,
    state: State<'_, AiState>,
    id: u64,
    kind: PromptKind,
    decision: Decision,
) -> Result<()> {
    let mut inner = state.0.lock().unwrap();
    let job = inner
        .jobs
        .get_mut(&id)
        .filter(|job| {
            job.owner == window.label()
                && job.phase == Phase::Confirming
                && network_active(job.ticket)
                && job.answer.is_none()
                && job
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.kind == kind)
        })
        .ok_or("この AI の確認は終了しました")?;
    job.answer = Some(decision);
    state.1.notify_all();
    Ok(())
}

#[tauri::command]
pub fn ai_jobs(window: WebviewWindow, state: State<'_, AiState>) -> Vec<JobView> {
    state
        .0
        .lock()
        .unwrap()
        .jobs
        .iter()
        .map(|(id, job)| JobView {
            id: *id,
            root: job.worktree.repo.root.to_string_lossy().into(),
            branch: job.target.branch.clone(),
            oid: job.target.head.clone(),
            harness: job.settings.harness,
            model: job.settings.model.clone(),
            phase: job.phase,
            prompt: job.prompt.clone().filter(|_| job.owner == window.label()),
        })
        .collect()
}

#[tauri::command]
pub fn cancel_ai_job(app: AppHandle, ai: State<'_, AiState>, id: u64) {
    let mut state = ai.0.lock().unwrap();
    if let Some(job) = state.jobs.get_mut(&id) {
        match job.phase {
            Phase::Queued => {
                state.jobs.remove(&id);
            }
            Phase::Running | Phase::Confirming => {
                job.cancel.store(true, Ordering::Release);
                job.phase = Phase::Cancelling;
                job.prompt = None;
                ai.1.notify_all();
            }
            Phase::Cancelling | Phase::Applying => return,
        }
        drop(state);
        changed(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_ai_settings_load_and_repository_decisions_round_trip() {
        let mut stored: StoredSettings = serde_json::from_str(
            r#"{"enabled":true,"harness":"codex","model":"gpt-6-luna","effort":"low"}"#,
        )
        .unwrap();
        assert!(stored.settings.enabled && stored.settings.valid());
        assert_eq!(stored.settings.worktree_harness, Harness::Codex);
        assert!(stored.repositories.is_empty());

        stored.settings.worktree_harness = Harness::Claude;
        let dir = tempfile::tempdir().unwrap();
        stored.repositories.insert(
            dir.path().to_owned(),
            RepositoryPermission {
                allowed: true,
                created: repository_created(dir.path()),
            },
        );
        let file = dir.path().join("ai.json");
        save_json(&file, &stored).unwrap();
        let saved: StoredSettings = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert!(saved.settings.valid());
        assert_eq!(saved.settings.harness, Harness::Codex);
        assert_eq!(saved.settings.worktree_harness, Harness::Claude);
        let permission = &saved.repositories[dir.path()];
        assert!(permission.allowed);
        assert_eq!(permission.created, repository_created(dir.path()));
    }
}
