use crate::{
    pty::{
        Attached, Sessions,
        transport::{Key, Total},
    },
    shell::Profile,
};
use std::sync::Arc;
use tauri::{State, async_runtime::spawn_blocking, ipc::Response};

type App<'a> = State<'a, Arc<Sessions>>;

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    spawn_blocking(task).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn pty_attach(app: App<'_>) -> Result<Attached, String> {
    let app = app.inner().clone();
    blocking(move || Ok(app.attach())).await
}

#[tauri::command]
pub async fn pty_start(
    app: App<'_>,
    epoch: u32,
    key: Key,
    profile: Profile,
    cols: i16,
    rows: i16,
) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || app.start_profile(epoch, key, profile, (cols, rows))).await
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
pub enum InputData {
    Text(String),
    Binary(Vec<u8>),
}

impl From<InputData> for Vec<u8> {
    fn from(data: InputData) -> Self {
        match data {
            InputData::Text(s) => s.into_bytes(),
            InputData::Binary(bytes) => bytes,
        }
    }
}

#[tauri::command]
pub async fn pty_input(
    app: App<'_>,
    epoch: u32,
    key: Key,
    data: InputData,
    reply: bool,
    remaining: Option<usize>,
) -> Result<bool, String> {
    let app = app.inner().clone();
    blocking(move || {
        app.input_chunk(
            epoch,
            key,
            data.into(),
            reply,
            remaining.unwrap_or_default(),
        )
    })
    .await
}

#[tauri::command]
pub async fn pty_resize(
    app: App<'_>,
    epoch: u32,
    key: Key,
    cols: i16,
    rows: i16,
) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || app.resize(epoch, key, cols, rows)).await
}

#[tauri::command]
pub async fn pty_poll(
    app: App<'_>,
    epoch: u32,
    last_batch: u32,
    totals: Vec<Total>,
) -> Result<Response, String> {
    let transport = app.transport.clone();
    blocking(move || {
        transport
            .poll(epoch, last_batch, &totals)
            .map(Response::new)
    })
    .await
}

#[tauri::command]
pub async fn pty_ack(app: App<'_>, epoch: u32, totals: Vec<Total>) -> Result<(), String> {
    app.transport.ack(epoch, &totals)
}

#[tauri::command]
pub async fn pty_close(app: App<'_>, epoch: u32, key: Key) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || app.close(epoch, key)).await
}

#[tauri::command]
pub async fn copy_text(text: String) -> Result<(), String> {
    blocking(move || {
        arboard::Clipboard::new()
            .and_then(|mut c| c.set_text(text))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn paste_text() -> Result<Option<String>, String> {
    blocking(
        || match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(e.to_string()),
        },
    )
    .await
}

use crate::{Desktop, layout::Layout, settings::Settings};
use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

type Data<'a> = State<'a, Arc<Desktop>>;

#[tauri::command]
pub fn acknowledge_close(
    state: State<'_, std::sync::Mutex<crate::window::Requests>>,
    id: u32,
) -> bool {
    state.lock().unwrap().acknowledge_close(id)
}

#[tauri::command]
pub fn tab_selected(app: AppHandle, id: Option<u32>) {
    crate::window::selected(&app, id);
}

#[derive(serde::Serialize)]
pub struct Startup {
    settings: Settings,
    layout: Option<Layout>,
    warning: Option<String>,
}

#[tauri::command]
pub fn desktop(data: Data<'_>) -> Startup {
    let store = data.layout.lock().unwrap();
    Startup {
        settings: data.settings.lock().unwrap().settings(),
        layout: store.current.clone(),
        warning: store.warning.clone(),
    }
}

#[tauri::command]
pub async fn save_layout(
    app: App<'_>,
    data: Data<'_>,
    window: WebviewWindow,
    epoch: u32,
    layout: Option<Layout>,
    flush: bool,
) -> Result<(), String> {
    let data = data.inner().clone();
    let transport = app.transport.clone();
    blocking(move || {
        if let Some(layout) = layout {
            let mut store = data.layout.lock().unwrap();
            transport.check(epoch)?;
            store.update(layout)?;
        }
        if flush {
            data.flush(&window)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn refresh_settings(data: Data<'_>) -> Result<Option<Settings>, String> {
    let data = data.inner().clone();
    blocking(move || data.settings.lock().unwrap().refresh()).await
}

#[tauri::command]
pub async fn open_settings(data: Data<'_>) -> Result<(), String> {
    let path = data.settings.lock().unwrap().path.clone();
    blocking(move || crate::window::open_file(&path)).await
}

#[tauri::command]
pub async fn pick_directory(app: AppHandle) -> Result<Option<String>, String> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()))
    })
    .await
}

#[tauri::command]
pub async fn validate_profile(profile: Profile) -> Result<(), String> {
    blocking(move || profile.validate()).await
}

#[tauri::command]
pub async fn distributions() -> Result<Vec<String>, String> {
    blocking(crate::shell::distributions).await
}

#[derive(serde::Deserialize)]
pub struct Notice {
    pub name: String,
    pub label: String,
}

#[tauri::command]
pub async fn notify_tab(
    app: AppHandle,
    data: Data<'_>,
    id: u32,
    notice: Option<Notice>,
) -> Result<(), String> {
    let data = data.inner().clone();
    blocking(move || data.notify(app, id, notice)).await
}
