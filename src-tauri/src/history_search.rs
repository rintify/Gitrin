use gitrin_core::{git::Result, model::Search};
use tauri::{
    webview::Color, AppHandle, Emitter, LogicalPosition, Manager, Theme, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

const PREFIX: &str = "history-search-";
const WIDTH: f64 = 375.;
const HEIGHT: f64 = 149.;

pub fn owner_label(label: &str) -> Option<&str> {
    label.strip_prefix(PREFIX)
}

pub fn close(app: &AppHandle, owner: &str) -> tauri::Result<()> {
    if let Some(search) = app.get_webview_window(&format!("{PREFIX}{owner}")) {
        search.destroy()?;
    }
    Ok(())
}

#[tauri::command]
pub async fn open_history_search(
    window: WebviewWindow,
    right: f64,
    top: f64,
    search: Search,
) -> Result<()> {
    window.state::<crate::AppState>().require(window.label())?;
    let app = window.app_handle().clone();
    let state = app.state::<crate::AppState>();
    let _request = state.open_requests.lock().await;
    crate::worker(move || open(&window, right, top, search).map_err(|error| error.to_string()))
        .await
}

fn open(owner: &WebviewWindow, right: f64, top: f64, search: Search) -> tauri::Result<()> {
    let app = owner.app_handle();
    let label = format!("{PREFIX}{}", owner.label());
    if let Some(window) = app.get_webview_window(&label) {
        return window.set_focus();
    }

    let position = search_position(owner, right, top)?;
    let initial = serde_json::to_string(&search)?;
    let builder = WebviewWindowBuilder::new(
        app,
        label,
        WebviewUrl::App("index.html?history-search".into()),
    )
    .title("コミットを検索")
    .parent(owner)?
    .theme(Some(Theme::Dark))
    .background_color(Color(0, 0, 0, 255))
    .inner_size(WIDTH, HEIGHT)
    .position(position.x, position.y)
    .resizable(false)
    .minimizable(false)
    .maximizable(false)
    .skip_taskbar(true)
    .visible(false)
    .initialization_script(format!("window.__GITRIN_HISTORY_SEARCH__ = {initial};"));
    #[cfg(windows)]
    let builder = builder.menu(tauri::menu::Menu::new(app)?);
    let window = builder.build()?;
    let placed = (|| {
        if app.get_webview_window(owner.label()).is_none() {
            return window.destroy();
        }
        window.show()?;
        window.set_focus()
    })();
    if placed.is_err() {
        let _ = window.destroy();
    }
    placed
}

#[cfg(target_os = "macos")]
fn search_position(owner: &WebviewWindow, right: f64, top: f64) -> tauri::Result<LogicalPosition<f64>> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let scale = owner.scale_factor()?;
    let origin = owner.inner_position()?.to_logical::<f64>(scale);
    let outer = owner.outer_position()?.to_logical::<f64>(scale);
    let preferred = LogicalPosition::new(origin.x + right + 8., origin.y + top);
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let window = owner.clone();
    owner.run_on_main_thread(move || {
        let position = (|| {
            let main = MainThreadMarker::new()?;
            let pointer = window.ns_window().ok()?;
            let window = unsafe { pointer.cast::<NSWindow>().as_ref()? };
            let screen = window.screen()?.visibleFrame();
            let owner_frame = window.frame();
            let desktop_top = outer.y + owner_frame.origin.y + owner_frame.size.height;
            let content = NSRect::new(NSPoint::new(0., 0.), NSSize::new(WIDTH, HEIGHT));
            let frame = NSWindow::frameRectForContentRect_styleMask(
                content,
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                main,
            );
            let min_y = desktop_top - screen.origin.y - screen.size.height;
            let max_x = screen.origin.x + (screen.size.width - frame.size.width).max(0.);
            let max_y = min_y + (screen.size.height - frame.size.height).max(0.);
            // Tao's macOS builder passes the position of the content rectangle to AppKit.
            let title_inset = frame.origin.y + frame.size.height - HEIGHT;
            Some(LogicalPosition::new(
                preferred.x.clamp(screen.origin.x, max_x) - frame.origin.x,
                preferred.y.clamp(min_y, max_y) + title_inset,
            ))
        })();
        let _ = send.send(position.unwrap_or(preferred));
    })?;
    Ok(receive.recv().unwrap_or(preferred))
}

#[cfg(not(target_os = "macos"))]
fn search_position(owner: &WebviewWindow, right: f64, top: f64) -> tauri::Result<LogicalPosition<f64>> {
    let scale = owner.scale_factor()?;
    let origin = owner.inner_position()?.to_logical::<f64>(scale);
    let mut position = LogicalPosition::new(origin.x + right + 8., origin.y + top);
    if let Some(monitor) = owner.current_monitor()? {
        let area = monitor.work_area();
        let min = area.position.to_logical::<f64>(scale);
        let size = area.size.to_logical::<f64>(scale);
        let outer = owner.outer_size()?.to_logical::<f64>(scale);
        let inner = owner.inner_size()?.to_logical::<f64>(scale);
        let max_x = min.x + (size.width - WIDTH - (outer.width - inner.width)).max(0.);
        let max_y = min.y + (size.height - HEIGHT - (outer.height - inner.height)).max(0.);
        position.x = position.x.clamp(min.x, max_x);
        position.y = position.y.clamp(min.y, max_y);
    }
    Ok(position)
}

#[tauri::command]
pub async fn close_history_search(window: WebviewWindow) -> Result<()> {
    let app = window.app_handle();
    let state = app.state::<crate::AppState>();
    let _request = state.open_requests.lock().await;
    let owner = owner_label(window.label()).unwrap_or(window.label());
    close(app, owner).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn update_history_search(window: WebviewWindow, search: Search) -> Result<()> {
    let owner = owner_label(window.label()).ok_or("検索ウィンドウを開いてください")?;
    window
        .app_handle()
        .emit_to(owner, "history-search-updated", search)
        .map_err(|error| error.to_string())
}
