mod commands;
pub mod git;
pub mod images;
mod osc;
pub mod paths;
pub mod pty;
pub mod shell;
pub mod status;

use pty::Sessions;
use std::sync::Arc;
use tauri::{Manager, WebviewWindowBuilder, webview::NewWindowResponse};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};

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
    tauri::Builder::default()
        .setup(|app| {
            app.manage(Arc::new(Sessions::new(
                app.path().resource_dir()?.join("resources"),
            )));
            let window = WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_navigation(|url| {
                    matches!(
                        url.as_str(),
                        "http://tauri.localhost/" | "https://tauri.localhost/"
                    ) || (cfg!(debug_assertions) && url.as_str() == "http://localhost:14207/")
                })
                .build()?;
            window.with_webview(|view| {
                recovery(view).expect("WebView2 の復旧処理を登録できません")
            })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::pty_attach,
            commands::pty_start,
            commands::pty_input,
            commands::pty_resize,
            commands::pty_poll,
            commands::pty_ack,
            commands::pty_close,
            commands::copy_text,
            commands::paste_text
        ])
        .build(tauri::generate_context!())
        .expect("起動できません")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit)
                && let Err(e) = app.state::<Arc<Sessions>>().shutdown()
            {
                eprintln!("{e}");
            }
        });
}
