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
pub mod notify;
mod open;
mod osc;
pub mod paths;
mod preview;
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
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager, WebviewWindowBuilder, webview::NewWindowResponse};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};

struct Desktop {
    layout: Mutex<layout::Store>,
    language: Mutex<language::Store>,
    settings: Mutex<settings::Watcher>,
    ai: ai::Service,
    toasts: Mutex<notify::Notifications>,
    notices: Mutex<serde_json::Value>,
    update: Option<update::Service>,
}

impl Desktop {
    fn new(dir: &std::path::Path, test: bool, identifier: &str, language: language::Store) -> Self {
        Self {
            settings: Mutex::new(settings::Watcher::new(dir)),
            ai: ai::Service::new(dir),
            layout: Mutex::new(layout::Store::load(dir)),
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
        id: u32,
        notice: Option<commands::Notice>,
    ) -> Result<(), String> {
        let mut toasts = self.toasts.lock().unwrap();
        let error = app.clone();
        if let Some(n) = notice {
            toasts.show(
                id,
                &n.lines,
                move |tab| window::activate(&app, tab),
                move || {
                    let _ = error.emit("notification-failed", ());
                },
            )
        } else {
            toasts.remove(id).map_err(|e| e.to_string())
        }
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
        for name in shell::SCROLL_ENV {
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
            commands::letters,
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
            commands::trust_folder,
            commands::recent_images,
            commands::open_image,
            commands::close_image,
            commands::view_image,
            commands::pick_image,
            commands::open_web,
            commands::open_folder,
            commands::write_notice,
            commands::notify_tab,
            commands::tab_selected,
            commands::acknowledge_close
        ])
        .build(context)
        .unwrap_or_else(|e| panic!("{} ({e})", Text::StartupFailed.get()))
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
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
                    app.toasts.lock().unwrap().clear();
                }
                if let Some(sessions) = app.try_state::<Arc<Sessions>>()
                    && let Err(e) = sessions.shutdown()
                {
                    eprintln!("{e}");
                }
            }
        });
}
