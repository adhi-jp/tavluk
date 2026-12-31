use crate::language::Text;
use crate::profiling::{self, PROFILER, Stage};
use crate::{
    pty::{
        Attached, Sessions,
        transport::{Key, Total},
    },
    shell::Profile,
};
use std::sync::Arc;
use tauri::{
    State,
    async_runtime::spawn_blocking,
    ipc::{InvokeError, Response},
};

use crate::preview::{Checked, Choice, Location, Preview, Projects};
type App<'a> = State<'a, Arc<Sessions>>;
type ProjectState<'a> = State<'a, Arc<Projects>>;

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    spawn_blocking(task).await.map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    #[serde(flatten)]
    attached: Attached,
    toast_owners: Vec<crate::notify::AttachedToastOwner>,
}

#[tauri::command]
pub async fn pty_attach(
    app: App<'_>,
    projects: ProjectState<'_>,
    data: Data<'_>,
) -> Result<Attachment, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    let data = data.inner().clone();
    blocking(move || {
        let attached = app.attach();
        app.transport.set_profiling(attached.epoch, false)?;
        if let Some(images) = projects.images.get() {
            images.clear();
        }
        // Snapshot after advancing the epoch and releasing the transport lock.
        let toasts = data.toasts.lock().unwrap();
        app.transport.check(attached.epoch)?;
        Ok(Attachment {
            attached,
            toast_owners: toasts.owners(),
        })
    })
    .await
}

#[tauri::command]
pub async fn pty_start(
    app: App<'_>,
    data: Data<'_>,
    epoch: u32,
    key: Key,
    profile: Profile,
    cols: i16,
    rows: i16,
) -> Result<Option<String>, String> {
    let app = app.inner().clone();
    let data = data.inner().clone();
    blocking(move || {
        let settings = data.settings.lock().unwrap().settings();
        app.start_profile(epoch, key, profile, (cols, rows), &settings)
    })
    .await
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

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InputOptions {
    serial: Option<u64>,
    remaining: usize,
    bracketed_paste: bool,
    explicit_enter: bool,
}

#[tauri::command]
pub async fn pty_input(
    app: App<'_>,
    epoch: u32,
    key: Key,
    data: InputData,
    reply: bool,
    options: Option<InputOptions>,
) -> Result<bool, String> {
    let app = app.inner().clone();
    let options = options.unwrap_or_default();
    let user_text = !reply && matches!(&data, InputData::Text(_));
    blocking(move || {
        app.input_chunk(
            epoch,
            key,
            data.into(),
            reply,
            options.remaining,
            (
                user_text && options.bracketed_paste,
                user_text && options.explicit_enter,
                options.serial,
            ),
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
    resume_exit_sequence: Option<u32>,
) -> Result<Response, InvokeError> {
    let transport = app.transport.clone();
    spawn_blocking(move || {
        if let Some(sequence) = resume_exit_sequence {
            transport.set_page_exit(epoch, sequence, false);
        }
        transport
            .poll_text(epoch, last_batch, &totals)
            .map(Response::new)
    })
    .await
    .map_err(InvokeError::from_error)?
    .map_err(LocalizedText::from)
    .map_err(Into::into)
}

#[tauri::command]
pub async fn pty_ack(app: App<'_>, epoch: u32, totals: Vec<Total>) -> Result<(), String> {
    app.transport.ack(epoch, &totals)
}

#[tauri::command]
pub async fn pty_background(app: App<'_>, epoch: u32, keys: Vec<Key>) -> Result<Vec<u32>, String> {
    let app = app.inner().clone();
    blocking(move || {
        Ok(keys
            .into_iter()
            .filter(|&key| app.has_work(epoch, key).unwrap_or(true))
            .map(|key| key.id)
            .collect())
    })
    .await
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

use crate::{
    Desktop,
    fonts::Font,
    language::{Language, Locale, LocalizedText, Preference},
    layout::Layout,
    messages::{Messages, Page, RetainedIds, ReviewOutcome},
    settings::{Settings, Watcher},
    settings_edit::{Change, Form, Outcome},
};
use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

type Data<'a> = State<'a, Arc<Desktop>>;
type MessageState<'a> = State<'a, Option<Arc<Messages>>>;

#[tauri::command]
pub(crate) fn live_questions(messages: MessageState<'_>) -> Vec<crate::messages::Card> {
    messages
        .inner()
        .as_ref()
        .map(|m| m.questions())
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) fn reply_question(
    messages: MessageState<'_>,
    id: String,
    answer: crate::messages::Answer,
) -> &'static str {
    messages
        .inner()
        .as_ref()
        .map_or("stale", |m| m.reply(&id, answer))
}

#[tauri::command]
pub(crate) fn agent_reviews(messages: MessageState<'_>) -> Vec<serde_json::Value> {
    messages
        .inner()
        .as_ref()
        .map(|m| m.reviews())
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) async fn review_agent_request(
    messages: MessageState<'_>,
    id: String,
    approve: bool,
) -> Result<ReviewOutcome, String> {
    let Some(service) = messages.inner().clone() else {
        return Ok(ReviewOutcome::Stale);
    };
    let outcome = spawn_blocking(move || service.decide(&id, approve))
        .await
        .unwrap_or(ReviewOutcome::Unknown);
    Ok(outcome)
}

#[tauri::command]
pub fn acknowledge_close(
    state: State<'_, std::sync::Mutex<crate::window::Requests>>,
    id: u32,
) -> bool {
    state.lock().unwrap().acknowledge_close(id)
}

#[tauri::command]
pub fn set_exit_accepted(app: App<'_>, epoch: u32, sequence: u32, accepted: bool) {
    app.transport.set_page_exit(epoch, sequence, accepted);
}

#[tauri::command]
pub fn tab_selected(app: AppHandle, id: Option<u32>) {
    crate::window::selected(&app, id);
}

#[derive(serde::Serialize)]
pub struct Startup {
    settings: Settings,
    language: Language,
    update: Option<crate::update::Card>,
    layout: Option<Layout>,
    warning: Option<LocalizedText>,
    #[serde(flatten)]
    history: crate::notice_history::History,
    retained: RetainedIds,
}

#[tauri::command]
pub fn desktop(data: Data<'_>, projects: ProjectState<'_>, messages: MessageState<'_>) -> Startup {
    let (layout, language, warning) = {
        let store = data.layout.lock().unwrap();
        let language = data.language.lock().unwrap();
        let warnings = [&language.warning, &store.warning, &projects.folders.warning]
            .into_iter()
            .flatten();
        let warning = warnings.clone().next().map(|_| {
            LocalizedText::new(|locale| {
                warnings
                    .clone()
                    .map(|warning| warning.in_locale(locale))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        });
        (store.current.clone(), language.current, warning)
    };
    let mut retained = messages
        .as_ref()
        .map(|messages| messages.retained_ids())
        .unwrap_or_default();
    let history = data.notices.lock().unwrap().clone();
    retained.tab = retained.tab.max(history.retained_tab);
    Startup {
        language,
        settings: data.settings.lock().unwrap().settings(),
        update: data.update.as_ref().and_then(|service| service.card()),
        layout,
        warning,
        history,
        retained,
    }
}

#[tauri::command]
pub async fn set_language(data: Data<'_>, preference: Preference) -> Result<Language, InvokeError> {
    let data = data.inner().clone();
    spawn_blocking(move || {
        let mut store = data.language.lock().unwrap();
        let language = store.save(preference, Locale::system())?;
        language.locale.apply();
        Ok::<_, LocalizedText>(language)
    })
    .await
    .map_err(InvokeError::from_error)?
    .map_err(Into::into)
}

#[tauri::command]
pub async fn restart_to_update(app: AppHandle, data: Data<'_>) -> Result<(), String> {
    let data = data.inner().clone();
    spawn_blocking(move || crate::update::restart(&app, &data))
        .await
        .map_err(|_| Text::RestartUpdateFailed.get())?
}

#[tauri::command]
pub fn letters(messages: MessageState<'_>, known: Option<Vec<u64>>) -> Page {
    messages
        .as_ref()
        .map(|messages| messages.snapshot(known.as_deref().unwrap_or_default()))
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) fn pending_questions(
    data: Data<'_>,
    after: u64,
) -> Vec<crate::notice_history::Question> {
    data.notices.lock().unwrap().after(after)
}

#[tauri::command]
pub fn keep_notices(
    app: App<'_>,
    data: Data<'_>,
    epoch: u32,
    list: serde_json::Value,
    through: u64,
) -> Result<(), String> {
    let mut notices = data.notices.lock().unwrap();
    app.transport.check(epoch)?;
    notices.keep(list, through);
    Ok(())
}

#[tauri::command]
pub async fn save_layout(
    app: App<'_>,
    data: Data<'_>,
    messages: MessageState<'_>,
    window: WebviewWindow,
    epoch: u32,
    layout: Option<Layout>,
    flush: bool,
) -> Result<Vec<crate::layout::IconChange>, InvokeError> {
    let data = data.inner().clone();
    let transport = app.transport.clone();
    let messages = messages.inner().clone();
    spawn_blocking(move || {
        if let Some(layout) = layout {
            let update = || {
                let mut store = data.layout.lock().unwrap();
                transport.check_epoch(epoch)?;
                store.update_text(layout).map_err(LocalizedText::from)
            };
            if let Some(messages) = messages {
                messages.update_layout(update)?;
            } else {
                update()?;
            }
        }
        if flush {
            data.flush(&window)?;
        }
        Ok::<_, LocalizedText>(data.layout.lock().unwrap().pending_icons.clone())
    })
    .await
    .map_err(InvokeError::from_error)?
    .map_err(Into::into)
}

/// Applies settings changes to running services.
fn with_settings<T>(data: &Desktop, task: impl FnOnce(&mut Watcher) -> T) -> T {
    let mut toasts = data.toasts.lock().unwrap();
    let mut watcher = data.settings.lock().unwrap();
    let was_enabled = watcher.auto_update();
    let before = crate::QuestionPolicy::from(watcher.current());
    let result = task(&mut watcher);
    let after = crate::QuestionPolicy::from(watcher.current());
    let resume = !was_enabled && watcher.auto_update();
    drop(watcher);
    if before.withdraws(after) {
        toasts.remove_questions();
    }
    drop(toasts);
    if resume && let Some(service) = &data.update {
        service.resume_checks();
    }
    result
}

#[tauri::command]
pub async fn refresh_settings(data: Data<'_>) -> Result<Option<Settings>, InvokeError> {
    let data = data.inner().clone();
    spawn_blocking(move || with_settings(&data, Watcher::refresh))
        .await
        .map_err(InvokeError::from_error)?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn settings_form(data: Data<'_>) -> Result<Form, String> {
    let data = data.inner().clone();
    blocking(move || Ok(data.settings.lock().unwrap().form(&data.ai))).await
}

#[tauri::command]
pub async fn save_settings(data: Data<'_>, change: Change) -> Result<Outcome, String> {
    let data = data.inner().clone();
    blocking(move || with_settings(&data, |watcher| watcher.save(&data.ai, &change))).await
}

#[tauri::command]
pub async fn installed_fonts() -> Result<Vec<Font>, String> {
    blocking(|| crate::fonts::installed_fonts().map_err(|e| e.message())).await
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
            .set_title(Text::PickFolder.get())
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()))
    })
    .await
}

#[tauri::command]
pub async fn validate_profile(
    projects: ProjectState<'_>,
    profile: Profile,
    inherited: Option<String>,
) -> Result<String, String> {
    let projects = projects.inner().clone();
    blocking(move || {
        if let Some(dir) = inherited {
            let files = if profile.shell.starts_with("wsl") {
                projects.files()
            } else {
                &crate::paths::LocalFiles::new(vec![])
            };
            return profile.repeat_directory(files, &dir);
        }
        profile.validate()
    })
    .await
}

#[tauri::command]
pub async fn check_folder(
    projects: ProjectState<'_>,
    profile: Profile,
    reported: bool,
) -> Result<Checked, String> {
    let projects = projects.inner().clone();
    blocking(move || projects.check(profile, reported)).await
}

#[tauri::command]
pub async fn remember_folder(
    projects: ProjectState<'_>,
    shell: String,
    directory: String,
    decision: Option<Choice>,
) -> Result<(), String> {
    let projects = projects.inner().clone();
    blocking(move || projects.remember(Profile { shell, directory }, decision)).await
}

#[tauri::command]
pub async fn recent_folders(projects: ProjectState<'_>) -> Result<Vec<Profile>, String> {
    let folders = projects.folders.clone();
    blocking(move || Ok(folders.recent())).await
}

#[tauri::command]
pub async fn distributions() -> Result<Vec<String>, String> {
    blocking(crate::shell::distributions).await
}

#[tauri::command]
pub async fn git_status(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
) -> Result<crate::git::Report, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.status(&app, location)).await
}

#[tauri::command]
pub async fn repository_file(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
    path: String,
) -> Result<crate::git::FileReport, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.repository_file(&app, location, &path)).await
}

#[tauri::command]
pub async fn git_commit(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
    token: String,
) -> Result<crate::git::CommitReport, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || Ok(projects.commit(&app, location, &token))).await
}

#[tauri::command]
pub async fn trust_folder(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
    root: String,
    trusted: bool,
) -> Result<(), String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.trust(&app, location, root, trusted)).await
}

#[tauri::command]
pub async fn recent_images(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
) -> Result<crate::images::Recent, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.recent(&app, location)).await
}

#[tauri::command]
pub async fn open_image(
    handle: AppHandle,
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
    candidates: Vec<String>,
) -> Result<Preview, String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.open(handle, &app, location, candidates)).await
}

#[tauri::command]
pub async fn close_image(projects: ProjectState<'_>, id: String) -> Result<(), String> {
    let projects = projects.inner().clone();
    blocking(move || {
        if let Some(images) = projects.images.get() {
            images.close(&id);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn view_image(projects: ProjectState<'_>, id: String) -> Result<(), String> {
    let projects = projects.inner().clone();
    blocking(move || {
        let path = projects
            .images
            .get()
            .and_then(|images| images.viewer_path(&id).ok())
            .ok_or(Text::ReopenImage.get())?;
        crate::open::viewer(&path)
    })
    .await
}

#[tauri::command]
pub async fn pick_image(app: AppHandle) -> Result<Option<String>, String> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .set_title(Text::PickImage.get())
            .add_filter(Text::Images.get(), &["png", "jpg", "jpeg", "webp", "gif"])
            .blocking_pick_file()
            .and_then(|file| file.into_path().ok())
            .and_then(|path| path.into_os_string().into_string().ok()))
    })
    .await
}

#[tauri::command]
pub async fn open_folder(
    app: App<'_>,
    projects: ProjectState<'_>,
    location: Location,
) -> Result<(), String> {
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    blocking(move || projects.explore(&app, location)).await
}

#[tauri::command]
pub async fn open_link(
    app: App<'_>,
    projects: ProjectState<'_>,
    data: Data<'_>,
    location: Location,
    kind: String,
    candidates: Vec<String>,
    expected: Vec<String>,
) -> Result<(), String> {
    use crate::open::{Launch, link_extension, link_rule};
    let app = app.inner().clone();
    let projects = projects.inner().clone();
    let data = data.inner().clone();
    blocking(move || {
        let extension = link_extension(candidates.first().ok_or(Text::OpenRetry.get())?);
        let approved = link_rule(
            data.settings.lock().unwrap().current(),
            &kind,
            &extension,
            &expected,
        )?
        .to_owned();
        let target = projects.link_target(&app, location, &kind, candidates)?;
        // A fallback candidate or a symlink can have a different extension.
        // Recheck both spellings and the active settings after any slow I/O.
        let actual = link_extension(target.to_str().ok_or(Text::OpenRetry.get())?);
        let launch = Launch::prepare(&approved, target)?;
        {
            let settings = data.settings.lock().unwrap();
            link_rule(settings.current(), &kind, &extension, &expected)?;
            if actual != extension {
                link_rule(settings.current(), &kind, &actual, &expected)?;
            }
        }
        launch.start()
    })
    .await
}

#[tauri::command]
pub async fn open_web(data: Data<'_>, url: String) -> Result<(), String> {
    let data = data.inner().clone();
    blocking(move || {
        crate::open::link_rule(
            data.settings.lock().unwrap().current(),
            "web",
            "",
            &["windows".into()],
        )?;
        crate::open::browser(&url)
    })
    .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub lines: Vec<String>,
    pub owner: crate::notify::ToastOwner,
    pub exit_sequence: u32,
    pub resume_exit_sequence: Option<u32>,
    #[serde(default)]
    pub agent_text: bool,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum NoticeReply {
    Route(Option<&'static str>),
    Resync {
        route: Option<&'static str>,
        resumed: bool,
    },
}

#[tauri::command]
pub async fn write_notice(data: Data<'_>, answer: String) -> Result<Option<String>, String> {
    let data = data.inner().clone();
    blocking(move || {
        let current = || data.settings.lock().unwrap().settings();
        data.ai.write(&current(), &answer, current)
    })
    .await
}

#[tauri::command]
pub async fn notify_tab(
    app: AppHandle,
    sessions: App<'_>,
    data: Data<'_>,
    epoch: u32,
    id: u32,
    group: crate::notify::ToastGroup,
    notice: Option<Notice>,
) -> Result<NoticeReply, String> {
    let data = data.inner().clone();
    let transport = sessions.transport.clone();
    let start = PROFILER.mark();
    let result = blocking(move || {
        let resumed = notice.as_ref().and_then(|n| {
            n.resume_exit_sequence.map(|sequence| {
                sequence == n.exit_sequence && transport.set_page_exit(epoch, sequence, false)
            })
        });
        let route = data.notify(app, &transport, epoch, id, group, notice)?;
        Ok(
            resumed.map_or(NoticeReply::Route(route), |resumed| NoticeReply::Resync {
                route,
                resumed,
            }),
        )
    })
    .await;
    PROFILER.finish(
        start,
        Stage::Windows,
        matches!(
            &result,
            Ok(NoticeReply::Route(None) | NoticeReply::Resync { route: None, .. })
        ) as u64,
    );
    result
}

#[tauri::command]
pub fn set_profiling(app: App<'_>, epoch: u32, enabled: bool) -> Result<u32, String> {
    app.transport.set_profiling(epoch, enabled)
}

#[tauri::command]
pub async fn save_profile(
    app: AppHandle,
    session: u32,
    page: profiling::Page,
) -> Result<bool, String> {
    blocking(move || {
        let snapshot = PROFILER
            .snapshot(session, page)
            .ok_or(Text::ProfileExpired.get())?;
        let path = app
            .dialog()
            .file()
            .set_title(Text::SaveProfile.get())
            .set_file_name("tavluk-timings.json")
            .add_filter("JSON", &["json"])
            .blocking_save_file();
        let Some(path) = path else { return Ok(false) };
        if !PROFILER.current(session) {
            return Err(Text::ProfileExpired.get().into());
        }
        let path = path
            .into_path()
            .map_err(|_| Text::ProfileSaveFailed.get())?;
        snapshot
            .write(&path)
            .map_err(|_| Text::ProfileSaveFailed.get())?;
        Ok(true)
    })
    .await
}
