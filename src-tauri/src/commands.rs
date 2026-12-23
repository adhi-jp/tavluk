use crate::{
    pty::{
        Attached, Sessions,
        transport::{Key, Total},
    },
    shell::Shell,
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
    shell: Shell,
    cols: i16,
    rows: i16,
) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || app.start(epoch, key, shell, cols, rows)).await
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
