mod editor;

use crate::{
    path_dialog, repository_state::resolve_worktree, settings_file::save_json, state::AppState,
};
use editor::{Editor, EDITORS};
use gitrin_core::git::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tauri::{Manager, State, WebviewWindow};

pub const SETTINGS_WINDOW: &str = "ide-settings";

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Selection {
    Preset(Editor),
    Application { application: PathBuf },
}

#[derive(Default, Deserialize, Serialize)]
struct Settings {
    editor: Option<Selection>,
}

impl Settings {
    fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(data) => serde_json::from_slice(&data).map_err(|error| error.to_string()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
        .map_err(|error| format!("IDE 設定を読み込めませんでした\n{error}"))
    }
}

#[derive(Serialize)]
pub struct Preferences {
    editor: Option<Selection>,
    editors: Vec<EditorOption>,
}

#[derive(Serialize)]
struct EditorOption {
    value: Editor,
    label: &'static str,
}

fn settings_path(window: &WebviewWindow) -> Result<PathBuf> {
    window
        .path()
        .app_config_dir()
        .map(|dir| dir.join("ide.json"))
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn ide_preferences(window: WebviewWindow) -> Result<Preferences> {
    let path = settings_path(&window)?;
    crate::worker(move || {
        Ok(Preferences {
            editor: Settings::load(&path)?.editor,
            editors: EDITORS
                .iter()
                .map(|&editor| EditorOption {
                    value: editor,
                    label: editor.label(),
                })
                .collect(),
        })
    })
    .await
}

#[tauri::command]
pub async fn pick_ide_application(window: WebviewWindow) -> Result<Option<PathBuf>> {
    if window.label() != SETTINGS_WINDOW {
        return Err("IDE 設定ウィンドウからアプリを選んでください".into());
    }
    let start = cfg!(target_os = "macos").then(|| PathBuf::from("/Applications"));
    let application = path_dialog::pick(&window, "IDE アプリを選択", start, |mut dialog| {
        if let Some(extension) = editor::APPLICATION_EXTENSION {
            dialog = dialog.add_filter("アプリケーション", &[extension]);
        }
        dialog.pick_file()
    })
    .await?;
    crate::worker(move || {
        if let Some(path) = &application {
            editor::validate_application(path)?;
        }
        Ok(application)
    })
    .await
}

#[tauri::command]
pub async fn save_ide_settings(window: WebviewWindow, editor: Option<Selection>) -> Result<()> {
    if window.label() != SETTINGS_WINDOW {
        return Err("IDE 設定ウィンドウから保存してください".into());
    }
    let path = settings_path(&window)?;
    crate::worker(move || {
        if let Some(Selection::Application { application }) = &editor {
            editor::validate_application(application)?;
        }
        save_json(&path, &Settings { editor })
            .map_err(|error| format!("IDE 設定を保存できませんでした\n{error}"))
    })
    .await
}

#[tauri::command]
pub async fn open_worktree_ide(
    window: WebviewWindow,
    state: State<'_, AppState>,
    path: PathBuf,
) -> Result<()> {
    let current = state.require(window.label())?;
    let settings = settings_path(&window)?;
    crate::worker(move || {
        let target = resolve_worktree(&current, &path)?;
        match Settings::load(&settings)?.editor {
            Some(Selection::Application { application }) => {
                editor::open_application(&target.root, &application)
            }
            Some(Selection::Preset(editor)) => editor::open(&target.root, Some(editor)),
            None => editor::open(&target.root, None),
        }
    })
    .await
}

pub fn open_folder_in_editor(path: &Path) -> Result<()> {
    editor::open(path, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_presets_and_application_paths_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("ide.json");
        assert!(Settings::load(&settings).unwrap().editor.is_none());
        fs::write(&settings, br#"{"editor":"vscode"}"#).unwrap();
        assert!(matches!(
            Settings::load(&settings).unwrap().editor,
            Some(Selection::Preset(Editor::Vscode))
        ));

        let application = dir.path().join("Editor Pro 日本語.app");
        save_json(
            &settings,
            &Settings {
                editor: Some(Selection::Application {
                    application: application.clone(),
                }),
            },
        )
        .unwrap();
        assert!(matches!(
            Settings::load(&settings).unwrap().editor,
            Some(Selection::Application { application: saved }) if saved == application
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn application_validation_rejects_a_missing_or_incomplete_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let application = dir.path().join("Editor Pro 日本語.app");
        assert!(editor::validate_application(&application).is_err());
        fs::create_dir_all(application.join("Contents")).unwrap();
        assert!(editor::validate_application(&application).is_err());
        fs::write(application.join("Contents/Info.plist"), b"").unwrap();
        assert!(editor::validate_application(&application).is_ok());
    }
}
