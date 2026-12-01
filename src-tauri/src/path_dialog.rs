use gitrin_core::git::Result;
use rfd::{AsyncFileDialog, FileHandle};
use std::{future::Future, path::PathBuf};
use tauri::WebviewWindow;

pub async fn pick<F>(
    window: &WebviewWindow,
    title: &'static str,
    start: Option<PathBuf>,
    pick: impl FnOnce(AsyncFileDialog) -> F + Send + 'static,
) -> Result<Option<PathBuf>>
where
    F: Future<Output = Option<FileHandle>> + Send + 'static,
{
    let (sender, mut selection) = tauri::async_runtime::channel(1);
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let mut dialog = AsyncFileDialog::new().set_title(title).set_parent(&owner);
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            let picked = pick(dialog);
            tauri::async_runtime::spawn(async move {
                let _ = sender
                    .send(picked.await.map(|entry| entry.path().to_path_buf()))
                    .await;
            });
        })
        .map_err(|error| format!("選択画面を開けませんでした\n{error}"))?;
    selection
        .recv()
        .await
        .ok_or_else(|| "選択画面が終了しました".into())
}
