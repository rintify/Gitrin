mod cli;

use crate::{repository_state::OpenWorktree, state::AppState};
use gitrin_core::{git::Result, model::HistoryTarget};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    webview::Color, AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindowBuilder,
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
        }).await {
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
        app, label, WebviewUrl::App(format!("index.html?{label}").into()),
    )
    .title(title)
    .theme(Some(Theme::Dark))
    .background_color(Color(0, 0, 0, 255))
    .inner_size(540., 290.)
    .min_inner_size(420., 240.)
    .center();
    #[cfg(windows)]
    let builder = builder.menu(tauri::menu::Menu::new(app)?);
    builder.build()?.set_focus()
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Harness {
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

#[derive(Clone, Deserialize, Serialize)]
pub struct Settings {
    enabled: bool,
    harness: Harness,
    model: String,
    effort: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            harness: Harness::Codex,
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
    Cancelling,
    Applying,
}

struct Job {
    worktree: OpenWorktree,
    target: HistoryTarget,
    settings: Settings,
    phase: Phase,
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
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    jobs: BTreeMap<u64, Job>,
    running: HashSet<PathBuf>,
    next: u64,
    last_error: Option<String>,
}

#[derive(Default)]
pub struct AiState(Mutex<Inner>);

impl AiState {
    pub fn load(&self, app: &AppHandle) {
        if let Some(settings) = settings_path(app)
            .ok()
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice::<Settings>(&data).ok())
            .filter(Settings::valid)
        {
            self.0.lock().unwrap().settings = settings;
        }
    }

    pub fn enqueue(&self, app: &AppHandle, worktree: OpenWorktree, target: HistoryTarget) {
        let common = worktree.repo.common.clone();
        let mut state = self.0.lock().unwrap();
        if !state.settings.enabled {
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
        let (id, worktree, target, settings, cancel) = {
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
            )
        };
        changed(&app);
        let result = generate_and_apply(&app, id, &worktree, &target, &settings, &cancel);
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
                if !cancel.load(Ordering::Acquire) {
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

fn generate_and_apply(
    app: &AppHandle,
    id: u64,
    worktree: &OpenWorktree,
    target: &HistoryTarget,
    settings: &Settings,
    cancel: &AtomicBool,
) -> Result<std::collections::HashMap<String, String>> {
    let repo = &worktree.repo;
    let program = cli::executable(settings.harness)
        .ok_or_else(|| format!("{} CLI が見つかりません", settings.harness.command()))?;
    repo.check_rewrite(std::slice::from_ref(&target.head))?;
    let input = repo.commit_message_input(&target.head, cancel)?;
    let draft = cli::generate(&program, settings, input, cancel)?;
    let ai = app.state::<AiState>();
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
}

#[tauri::command]
pub fn ai_preferences(state: State<'_, AiState>) -> Preferences {
    let state = state.0.lock().unwrap();
    Preferences {
        settings: state.settings.clone(),
        models: MODELS,
        last_error: state.last_error.clone(),
    }
}

#[tauri::command]
pub fn save_ai_settings(
    app: AppHandle,
    state: State<'_, AiState>,
    settings: Settings,
) -> Result<()> {
    if !settings.valid() {
        return Err("モデルとエフォートを確認してください".into());
    }
    let mut state = state.0.lock().unwrap();
    persist(&settings_path(&app)?, &settings)
        .map_err(|error| format!("AI 設定を保存できません\n{error}"))?;
    state.settings = settings;
    state.last_error = None;
    Ok(())
}

fn persist(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(file.as_file_mut(), settings)?;
    file.flush()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

#[tauri::command]
pub fn ai_jobs(state: State<'_, AiState>) -> Vec<JobView> {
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
        })
        .collect()
}

#[tauri::command]
pub fn cancel_ai_job(app: AppHandle, state: State<'_, AiState>, id: u64) {
    let mut state = state.0.lock().unwrap();
    if let Some(job) = state.jobs.get_mut(&id) {
        match job.phase {
            Phase::Queued => {
                state.jobs.remove(&id);
            }
            Phase::Running => {
                job.cancel.store(true, Ordering::Release);
                job.phase = Phase::Cancelling;
            }
            Phase::Cancelling | Phase::Applying => return,
        }
        drop(state);
        changed(&app);
    }
}
