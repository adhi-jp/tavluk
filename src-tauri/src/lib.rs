use language::Text;
pub mod ai;
mod commands;
mod files;
pub mod folders;
pub mod fonts;
pub mod git;
mod holders;
pub mod images;
mod inbox;
pub mod language;
pub mod layout;
mod message;
pub mod messages;
mod notice_history;
pub mod notify;
mod open;
mod osc;
pub mod paths;
mod preview;
mod profiling;
pub mod pty;
pub mod settings;
pub mod settings_edit;
pub mod shell;
pub mod status;
pub mod update;
mod window;

use pty::Sessions;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, WebviewWindowBuilder, webview::NewWindowResponse};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};

struct Desktop {
    layout: Arc<Mutex<layout::Store>>,
    language: Mutex<language::Store>,
    settings: Mutex<settings::Watcher>,
    ai: ai::Service,
    toasts: Mutex<notify::Notifications>,
    notices: Mutex<notice_history::History>,
    update: Option<update::Service>,
}

type PublicationLocks<'a, T, S> = (Option<MutexGuard<'a, T>>, MutexGuard<'a, S>);
type PublicationResult<'a, T, S, F> = Result<Option<(F, PublicationLocks<'a, T, S>)>, String>;

enum PublicationAttempt<'a, T, S> {
    Locked(PublicationLocks<'a, T, S>),
    PublisherBusy(&'a Mutex<T>),
    SettingsBusy(&'a Mutex<S>),
}

fn try_publication_locks<'a, T, S>(
    publisher: Option<&'a Mutex<T>>,
    settings: &'a Mutex<S>,
) -> Result<PublicationAttempt<'a, T, S>, String> {
    let publisher = if let Some(publisher) = publisher {
        match publisher.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::WouldBlock) => {
                return Ok(PublicationAttempt::PublisherBusy(publisher));
            }
            Err(TryLockError::Poisoned(error)) => return Err(error.to_string()),
        }
    } else {
        None
    };
    match settings.try_lock() {
        Ok(settings) => Ok(PublicationAttempt::Locked((publisher, settings))),
        Err(TryLockError::WouldBlock) => Ok(PublicationAttempt::SettingsBusy(settings)),
        Err(TryLockError::Poisoned(error)) => Err(error.to_string()),
    }
}

fn publisher_after_focus<'a, T, S, F>(
    publisher: Option<&'a Mutex<T>>,
    settings: &'a Mutex<S>,
    may_publish: impl Fn() -> bool,
    focus: impl FnMut() -> F,
) -> PublicationResult<'a, T, S, F> {
    lock_after_focus(may_publish, focus, || {
        // On contention try_publication_locks has already released any guard.
        match try_publication_locks(publisher, settings)? {
            PublicationAttempt::Locked(locks) => return Ok(Some(locks)),
            PublicationAttempt::PublisherBusy(publisher) => {
                drop(publisher.lock().map_err(|e| e.to_string())?)
            }
            PublicationAttempt::SettingsBusy(settings) => {
                drop(settings.lock().map_err(|e| e.to_string())?)
            }
        }
        Ok(None)
    })
}

fn lock_after_focus<F, G>(
    may_publish: impl Fn() -> bool,
    mut focus: impl FnMut() -> F,
    mut acquire: impl FnMut() -> Result<Option<G>, String>,
) -> Result<Option<(F, G)>, String> {
    while may_publish() {
        // The native focus query can wait for the main thread, which takes the
        // publisher lock at exit. Waiting for either lock invalidates this sample.
        let focused = focus();
        if let Some(guards) = acquire()? {
            return Ok(may_publish().then_some((focused, guards)));
        }
    }
    Ok(None)
}

impl Desktop {
    fn new(dir: &std::path::Path, test: bool, identifier: &str, language: language::Store) -> Self {
        Self {
            settings: Mutex::new(settings::Watcher::new(dir)),
            ai: ai::Service::new(dir),
            layout: Arc::new(Mutex::new(layout::Store::load(dir))),
            language: Mutex::new(language),
            toasts: Mutex::new(notify::Notifications::new(dir, test, identifier)),
            notices: Mutex::default(),
            update: None,
        }
    }

    fn places(&self) -> std::collections::BTreeMap<u32, messages::Place> {
        let store = self.layout.lock().unwrap();
        let mut places = std::collections::BTreeMap::new();
        if let Some(layout) = &store.current {
            for group in &layout.groups {
                for tab in &group.tabs {
                    places.insert(
                        tab.id,
                        messages::Place {
                            tab: tab.name.clone(),
                            group_id: group.id,
                            group: group.name.clone(),
                        },
                    );
                }
            }
        }
        places
    }

    fn flush(&self, win: &tauri::WebviewWindow) -> Result<(), language::LocalizedText> {
        let previous = self
            .layout
            .lock()
            .unwrap()
            .current
            .as_ref()
            .and_then(|l| l.window);
        let bounds = window::capture(win, previous);
        self.layout.lock().unwrap().flush_localized(bounds)
    }

    fn notify(
        &self,
        app: tauri::AppHandle,
        transport: &Arc<pty::transport::Transport>,
        epoch: u32,
        id: u32,
        group: notify::ToastGroup,
        notice: Option<commands::Notice>,
    ) -> Result<Option<&'static str>, String> {
        if let Some(n) = notice {
            let sequence = n.exit_sequence;
            let Some(ticket) = transport.page_notice_ticket(epoch, sequence) else {
                return Ok(Some("suppressed"));
            };
            let may_publish = || transport.page_notice_ticket(epoch, sequence) == Some(ticket);
            let attempt =
                publisher_after_focus(Some(&self.toasts), &self.settings, may_publish, || {
                    window_focused(&app)
                });
            let (focused, mut toasts, watcher) = match attempt {
                Ok(Some((focused, (Some(toasts), watcher)))) => (focused, toasts, watcher),
                _ if !may_publish() => return Ok(Some("suppressed")),
                Ok(_) => return Ok(Some("suppressed")),
                Err(error) => return Err(error),
            };
            let settings = watcher.current();
            if !settings.enabled || !may_publish() {
                return Ok(Some("suppressed"));
            }
            if n.agent_text && !settings.agent_text {
                return Ok(Some("content-hidden"));
            }
            if focused.unwrap_or(false) {
                return Ok(Some("foreground"));
            }
            let error = app.clone();
            let gate = transport.clone();
            let outcome = toasts.show(
                id,
                &n.lines,
                Some(n.owner),
                move |tab| window::activate(&app, tab),
                move || {
                    if gate.page_notice_ticket(epoch, sequence) == Some(ticket) {
                        let _ = error.emit("notification-failed", ());
                    }
                },
                may_publish,
            );
            return Ok(match outcome {
                Ok(true) => None,
                Ok(false) => Some("suppressed"),
                Err(_) if !may_publish() => Some("suppressed"),
                // The publisher changes its active entry only after Show succeeds.
                Err(_) => Some("failed"),
            });
        }
        let mut toasts = self.toasts.lock().unwrap_or_else(|e| e.into_inner());
        transport.check(epoch)?;
        toasts.remove(id, group).map_err(|e| e.to_string())?;
        Ok(None)
    }
}

#[derive(Clone, serde::Serialize)]
struct QuestionReceived {
    sequence: u64,
    tab: u32,
    sound: bool,
}

#[derive(Clone, Copy)]
struct QuestionPolicy {
    enabled: bool,
    agent_text: bool,
    sound: bool,
}

impl From<&settings::Settings> for QuestionPolicy {
    fn from(settings: &settings::Settings) -> Self {
        Self {
            enabled: settings.enabled,
            agent_text: settings.agent_text,
            sound: settings.sounds.question,
        }
    }
}

impl QuestionPolicy {
    fn restrict(self, current: Self) -> Self {
        Self {
            enabled: self.enabled && current.enabled,
            agent_text: self.agent_text && current.agent_text,
            sound: self.sound && current.sound,
        }
    }

    fn opens_automatically(self) -> bool {
        self.enabled && self.agent_text
    }

    fn withdraws(self, next: Self) -> bool {
        self.enabled && !next.enabled || self.agent_text && !next.agent_text
    }
}

fn window_focused(app: &tauri::AppHandle) -> Option<bool> {
    app.get_webview_window("main")?.is_focused().ok()
}

fn question_failed(app: &tauri::AppHandle, id: &str, delivered: QuestionPolicy, ticket: u64) {
    let sessions = app.state::<Arc<Sessions>>();
    let desktop = app.state::<Arc<Desktop>>();
    let Ok(watcher) = desktop.settings.lock() else {
        return;
    };
    let policy = delivered.restrict(QuestionPolicy::from(watcher.current()));
    let messages = app.state::<Option<Arc<messages::Messages>>>();
    if policy.enabled
        && messages
            .inner()
            .as_ref()
            .is_some_and(|service| service.waiting(id))
        && sessions.transport.can_publish_notice(ticket)
    {
        let _ = app.emit("notification-failed", ());
        if policy.opens_automatically() {
            let _ = app.emit("open-question", id);
        }
    }
}

fn request_event(app: &tauri::AppHandle, event: messages::RequestEvent) {
    use messages::{Answer, RequestEvent};
    use notify::QuestionAction;
    if let RequestEvent::Ambiguous(key) = event {
        let _ = app.emit("ambiguous-requests", (key.id, key.generation));
        return;
    }
    if matches!(event, RequestEvent::Reviews) {
        let _ = app.emit("agent-reviews", ());
        return;
    }
    let desktop = app.state::<Arc<Desktop>>();
    let RequestEvent::Ask(card) = event else {
        let _ = app.emit("live-questions", ());
        if let RequestEvent::Withdraw(id) = event {
            let _ = desktop
                .toasts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove_question(&id);
        }
        return;
    };
    let sessions = app.state::<Arc<Sessions>>();
    let transport = &sessions.transport;
    let ticket = transport.notice_ticket();
    let until = Instant::now() + Duration::from_millis(card.remaining_ms);
    let admitted = desktop
        .settings
        .lock()
        .map(|watcher| QuestionPolicy::from(watcher.current()))
        .unwrap_or(QuestionPolicy {
            enabled: false,
            agent_text: false,
            sound: false,
        });
    let may_publish = || ticket.is_some_and(|ticket| transport.can_publish_notice(ticket));
    let focused_at_receipt = may_publish() && window_focused(app).unwrap_or(false);
    let name = desktop
        .layout
        .lock()
        .unwrap()
        .current
        .as_ref()
        .and_then(|layout| {
            layout
                .groups
                .iter()
                .flat_map(|g| &g.tabs)
                .find(|t| t.id == card.tab)
        })
        .map(|tab| tab.name.clone());
    // Record before either surface can answer or dismiss this request.
    let sequence = desktop
        .notices
        .lock()
        .unwrap()
        .record(&card, name, admitted.agent_text);

    // A question admitted in the foreground stays in the app even on blur.
    let publication = publisher_after_focus(
        (!focused_at_receipt).then_some(&desktop.toasts),
        &desktop.settings,
        || admitted.enabled && may_publish(),
        || window_focused(app),
    );
    let publisher_failed = publication.is_err();
    let (foreground, toasts, watcher) = match publication {
        Ok(Some((foreground, (toasts, watcher)))) => {
            (foreground.unwrap_or(false), toasts, Some(watcher))
        }
        _ => (false, None, None),
    };
    let policy = watcher.as_ref().map_or(admitted, |watcher| {
        admitted.restrict(QuestionPolicy::from(watcher.current()))
    });
    let _ = app.emit(
        "live-questions",
        QuestionReceived {
            sequence,
            tab: card.tab,
            sound: foreground && policy.enabled && policy.sound && may_publish(),
        },
    );
    let service = app.state::<Option<Arc<messages::Messages>>>();
    let Some(service) = service.inner().as_ref() else {
        return;
    };
    if !service.waiting(&card.id) || Instant::now() >= until {
        return;
    }
    if foreground {
        if policy.opens_automatically() && may_publish() {
            let _ = app.emit("open-question", &card.id);
        }
        return;
    }
    let Some(ticket) = ticket else { return };
    if publisher_failed {
        drop(watcher);
        question_failed(app, &card.id, policy, ticket);
        return;
    }
    let Some(mut toasts) = toasts.filter(|_| policy.enabled) else {
        return;
    };
    let show = app.clone();
    let fail = app.clone();
    let id = card.id.clone();
    let failed = id.clone();
    let weak = Arc::downgrade(service);
    let result = toasts.show_question(
        &card,
        policy.agent_text,
        until,
        move |input| {
            let Some(service) = weak.upgrade() else {
                return;
            };
            if !service.waiting(&id) {
                return;
            }
            let answer = match input {
                QuestionAction::Open => None,
                QuestionAction::Choice(index) => Some(Answer::Choice { index }),
                QuestionAction::Text(text) => Some(Answer::Text { text }),
            };
            if answer.is_none_or(|answer| service.reply(&id, answer) != "accepted")
                && service.waiting(&id)
            {
                window::show(&show);
                let _ = show.emit("show-question", &id);
            }
        },
        move || {
            // Windows can report failure while the publisher owns both locks.
            let fail = fail.clone();
            let failed = failed.clone();
            tauri::async_runtime::spawn_blocking(move || {
                question_failed(&fail, &failed, policy, ticket)
            });
        },
        may_publish,
    );
    drop(watcher);
    drop(toasts);
    if result.is_err() {
        question_failed(app, &card.id, policy, ticket);
    }
}

fn recovery(view: tauri::webview::PlatformWebview) -> windows::core::Result<()> {
    // with_webview invokes this on the controller's apartment.
    let browser = unsafe { view.controller().CoreWebView2()? };
    let handler = ProcessFailedEventHandler::create(Box::new(|browser, args| {
        if let (Some(browser), Some(args)) = (browser, args) {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // The event owns both interfaces for the duration of this callback.
            unsafe {
                args.ProcessFailedKind(&mut kind)?;
            }
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                // Reload the same local document on the original WebView.
                unsafe {
                    browser.Reload()?;
                }
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // The webview retains the handler for its own lifetime.
    unsafe { browser.add_ProcessFailed(&handler, &mut token) }
}

pub fn run() {
    // A nested Tavluk must never fall back to its parent's tab if the pipe fails.
    // On Windows these changes affect only this process and its future children.
    unsafe {
        std::env::remove_var("TAVLUK_NOTIFY");
        std::env::remove_var("TAVLUK_BIN");
        std::env::remove_var("TAVLUK_AGENT_TEXT");
        std::env::remove_var("TAVLUK_MESSAGES");
        std::env::remove_var("TAVLUK_REQUESTS");
        std::env::remove_var("TAVLUK_EARLY_MESSAGES");
        for name in shell::AGENT_ENV {
            std::env::remove_var(name);
        }
        std::env::remove_var(language::ENV);
    }
    let system = language::Locale::system();
    system.apply();
    let data = std::env::var_os("TAVLUK_DATA_DIR").map(PathBuf::from);
    let context = tauri::generate_context!();
    let updates = data.is_none() && update::configured(context.config());
    let mut builder = tauri::Builder::default();
    if data.is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::show(app)
        }));
    }
    if updates {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("tavluk-image", |ctx, request, responder| {
            let projects = ctx
                .app_handle()
                .state::<Arc<preview::Projects>>()
                .inner()
                .clone();
            tauri::async_runtime::spawn_blocking(move || {
                let id = request.uri().path().strip_prefix('/').unwrap_or("");
                let response = match projects.images.get() {
                    Some(images) => images.response(id),
                    None => tauri::http::Response::builder()
                        .status(404)
                        .body(Vec::new())
                        .unwrap(),
                };
                responder.respond(response);
            });
        })
        .manage(Mutex::new(window::Requests::default()))
        .on_window_event(window::on_event)
        .setup(move |app| {
            let dir = match &data {
                Some(path) => path.clone(),
                None => app.path().app_data_dir()?,
            };
            let language = language::Store::load(&dir, system);
            language.current.locale.apply();
            app.manage(Arc::new(preview::Projects::new(folders::Store::load(&dir))));
            let mut desktop =
                Desktop::new(&dir, data.is_some(), &app.config().identifier, language);
            if updates {
                let auto = desktop.settings.lock().unwrap().settings().auto_update;
                desktop.update = update::Service::start(app.handle(), auto);
            }
            let bounds = desktop
                .layout
                .lock()
                .unwrap()
                .current
                .as_ref()
                .and_then(|l| l.window);
            let desktop = Arc::new(desktop);
            app.manage(desktop.clone());
            let handle = app.handle().clone();
            let layout = desktop.layout.clone();
            let messages = messages::Messages::start(
                &dir,
                move || desktop.places(),
                move || {
                    let _ = handle.emit("letters", ());
                },
            )
            .ok();
            let mut sessions = Sessions::new(app.path().resource_dir()?.join("resources"));
            if let Some(messages) = &messages {
                let handle = app.handle().clone();
                messages.start_requests(layout, move |event| request_event(&handle, event));
                sessions = sessions.with_messages(messages.clone());
            }
            app.manage(messages);
            let mut bin = std::env::current_exe()?;
            bin.pop();
            app.manage(sessions.with_notifications(bin));
            let mut builder = WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                .visible(false);
            if data.is_some() {
                builder = builder.data_directory(dir.join("webview"));
            }
            let window = builder
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_navigation(|url| {
                    matches!(
                        url.as_str(),
                        "http://tauri.localhost/" | "https://tauri.localhost/"
                    ) || (cfg!(debug_assertions) && url.as_str() == "http://localhost:14207/")
                })
                .build()?;
            if let Some(bounds) = bounds {
                window::restore(&window, bounds)?;
            }
            window.show()?;
            window.with_webview(|view| {
                recovery(view).unwrap_or_else(|e| panic!("{} ({e})", Text::WebviewRecovery.get()))
            })?;
            update::check_loop(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::pty_attach,
            commands::set_profiling,
            commands::save_profile,
            commands::pty_start,
            commands::pty_input,
            commands::pty_resize,
            commands::pty_poll,
            commands::pty_ack,
            commands::pty_background,
            commands::pty_close,
            commands::copy_text,
            commands::paste_text,
            commands::desktop,
            commands::set_language,
            commands::restart_to_update,
            commands::save_layout,
            commands::keep_notices,
            commands::pending_questions,
            commands::letters,
            commands::live_questions,
            commands::reply_question,
            commands::agent_reviews,
            commands::review_agent_request,
            commands::refresh_settings,
            commands::settings_form,
            commands::save_settings,
            commands::installed_fonts,
            commands::open_settings,
            commands::pick_directory,
            commands::validate_profile,
            commands::check_folder,
            commands::remember_folder,
            commands::recent_folders,
            commands::distributions,
            commands::git_status,
            commands::git_commit,
            commands::repository_file,
            commands::trust_folder,
            commands::recent_images,
            commands::open_image,
            commands::close_image,
            commands::view_image,
            commands::pick_image,
            commands::open_web,
            commands::open_link,
            commands::open_folder,
            commands::write_notice,
            commands::notify_tab,
            commands::tab_selected,
            commands::acknowledge_close,
            commands::set_exit_accepted
        ])
        .build(context)
        .unwrap_or_else(|e| panic!("{} ({e})", Text::StartupFailed.get()))
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(sessions) = app.try_state::<Arc<Sessions>>() {
                    sessions.transport.set_native_exit(true);
                }
                if let Some(messages) = app.try_state::<Option<Arc<messages::Messages>>>()
                    && let Some(messages) = messages.inner()
                {
                    messages.stop();
                }
                shell::stop_probes();
                if let Some(app) = app.try_state::<Arc<Desktop>>() {
                    if let Err(e) = app.layout.lock().unwrap().flush(None) {
                        eprintln!("{e}");
                    }
                    app.toasts.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
                if let Some(sessions) = app.try_state::<Arc<Sessions>>()
                    && let Err(e) = sessions.shutdown()
                {
                    eprintln!("{e}");
                }
            }
        });
}

#[cfg(test)]
mod question_policy_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn notification_focus_is_read_without_the_publisher_lock() {
        let publisher = Mutex::new(());
        let settings = Mutex::new(());
        let (focused, _guards) = publisher_after_focus(
            Some(&publisher),
            &settings,
            || true,
            || {
                assert!(publisher.try_lock().is_ok());
                assert!(settings.try_lock().is_ok());
                true
            },
        )
        .unwrap()
        .unwrap();
        assert!(focused);
    }

    #[test]
    fn notification_focus_is_measured_again_after_publisher_contention() {
        for settings_busy in [false, true] {
            let publisher = Mutex::new(());
            let settings = Mutex::new(());
            let mut held = Some(if settings_busy {
                settings.lock().unwrap()
            } else {
                publisher.lock().unwrap()
            });
            let samples = Cell::new(0);
            let (focused, _guards) = lock_after_focus(
                || true,
                || {
                    samples.set(samples.get() + 1);
                    samples.get() > 1
                },
                || match try_publication_locks(Some(&publisher), &settings)? {
                    PublicationAttempt::Locked(guards) => Ok(Some(guards)),
                    attempt => {
                        assert!(held.is_some());
                        if settings_busy {
                            assert!(matches!(attempt, PublicationAttempt::SettingsBusy(_)));
                            assert!(publisher.try_lock().is_ok());
                        } else {
                            assert!(matches!(attempt, PublicationAttempt::PublisherBusy(_)));
                            assert!(settings.try_lock().is_ok());
                        }
                        drop(held.take());
                        Ok(None)
                    }
                },
            )
            .unwrap()
            .unwrap();
            assert!(focused);
            assert_eq!(samples.get(), 2);
        }
    }

    #[test]
    fn notification_focus_result_is_discarded_when_exit_or_attach_precedes_the_lock() {
        for attach in [false, true] {
            let transport = pty::transport::Transport::default();
            let (epoch, _) = transport.attach();
            let ticket = transport.notice_ticket().unwrap();
            let publisher = Mutex::new(());
            let settings = Mutex::new(());
            let may_publish = || transport.page_notice_ticket(epoch, 0) == Some(ticket);
            let result = publisher_after_focus(Some(&publisher), &settings, may_publish, || {
                if attach {
                    let _ = transport.attach();
                } else {
                    transport.set_native_exit(true);
                }
                false
            });
            assert!(result.unwrap().is_none());
            assert!(!transport.can_publish_notice(ticket));
        }
    }

    #[test]
    fn notification_wait_for_settings_stops_when_the_ticket_expires() {
        let transport = pty::transport::Transport::default();
        let ticket = transport.notice_ticket().unwrap();
        let publisher = Mutex::new(());
        let settings = Mutex::new(());
        let mut held = Some(settings.lock().unwrap());
        let samples = Cell::new(0);
        let result = lock_after_focus(
            || transport.can_publish_notice(ticket),
            || samples.set(samples.get() + 1),
            || {
                assert!(matches!(
                    try_publication_locks(Some(&publisher), &settings)?,
                    PublicationAttempt::SettingsBusy(_)
                ));
                assert!(publisher.try_lock().is_ok());
                transport.set_native_exit(true);
                drop(held.take());
                Ok::<Option<()>, String>(None)
            },
        );
        assert!(result.unwrap().is_none());
        assert_eq!(samples.get(), 1);
    }

    #[test]
    fn poisoned_notification_publisher_returns_an_error_without_retrying() {
        for settings_poisoned in [false, true] {
            let publisher = Mutex::new(());
            let settings = Mutex::new(());
            let poisoned = if settings_poisoned {
                &settings
            } else {
                &publisher
            };
            let _ = std::panic::catch_unwind(|| {
                let _guard = poisoned.lock().unwrap();
                panic!();
            });
            let samples = Cell::new(0);
            let result = publisher_after_focus(
                Some(&publisher),
                &settings,
                || true,
                || samples.set(samples.get() + 1),
            );
            assert!(result.is_err());
            assert_eq!(samples.get(), 1);
        }
    }

    #[test]
    fn asking_uses_the_stricter_settings_at_admission_and_delivery() {
        let full = QuestionPolicy::from(&settings::Settings::default());
        let hidden = QuestionPolicy {
            agent_text: false,
            ..full
        };
        let silent = QuestionPolicy {
            enabled: false,
            ..full
        };

        assert!(full.restrict(full).opens_automatically());
        for (admitted, current) in [(full, hidden), (hidden, full)] {
            let display = admitted.restrict(current);
            assert!(display.enabled);
            assert!(!display.agent_text);
            assert!(!display.opens_automatically());
        }
        for (admitted, current) in [(full, silent), (silent, full)] {
            let display = admitted.restrict(current);
            assert!(!display.enabled);
            assert!(display.agent_text);
            assert!(!display.opens_automatically());
        }
        assert!(full.withdraws(hidden));
        assert!(full.withdraws(silent));
        assert!(!hidden.withdraws(full));
        assert!(!silent.withdraws(full));
    }
}
