use crate::language::{Locale, Text, text};
use crate::layout::Bounds;
use crate::pty::Sessions;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalRect, PhysicalSize, WebviewWindow,
    Window, WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

#[derive(Default)]
pub struct Requests {
    serial: u32,
    close: Option<u32>,
    asking: bool,
    activation: Option<u32>,
}

impl Requests {
    pub fn acknowledge_close(&mut self, id: u32) -> bool {
        if self.close != Some(id) {
            return false;
        }
        self.close = None;
        true
    }
}

pub fn on_event(window: &Window, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => api.prevent_close(),
        WindowEvent::Destroyed => {
            window.state::<Mutex<Requests>>().lock().unwrap().close = None;
            return;
        }
        _ => return,
    }
    let state = window.state::<Mutex<Requests>>();
    let mut requests = state.lock().unwrap();
    if requests.asking || requests.close.is_some() {
        return;
    }
    requests.serial += 1;
    let id = requests.serial;
    requests.close = Some(id);
    drop(requests);
    let handle = window.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(3));
        let window = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let state = window.state::<Mutex<Requests>>();
            let mut requests = state.lock().unwrap();
            // Only the native question can decide this request once it times out.
            if !requests.acknowledge_close(id) {
                return;
            }
            requests.asking = true;
            drop(requests);
            let locale = Locale::current();
            window
                .dialog()
                .message(Text::ScreenUnresponsive.in_locale(locale))
                .parent(&window)
                .buttons(MessageDialogButtons::OkCancelCustom(
                    Text::Quit.in_locale(locale).into(),
                    Text::Wait.in_locale(locale).into(),
                ))
                .show(move |exit| {
                    if exit {
                        let sessions = window.state::<Arc<Sessions>>();
                        sessions.transport.set_native_exit(true);
                        if window.destroy().is_err() {
                            sessions.transport.set_native_exit(false);
                        }
                    }
                    window.state::<Mutex<Requests>>().lock().unwrap().asking = false;
                });
        });
    });
    let _ = window.emit("request-close", id);
}

pub fn activate(app: &AppHandle, tab: u32) {
    let state = app.state::<Mutex<Requests>>();
    let mut requests = state.lock().unwrap();
    requests.serial += 1;
    let id = requests.serial;
    requests.activation = Some(id);
    drop(requests);
    let _ = app.emit("select-tab", (tab, id));
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(750));
        selected(&app, Some(id));
    });
}

pub fn selected(app: &AppHandle, id: Option<u32>) {
    let state = app.state::<Mutex<Requests>>();
    let mut requests = state.lock().unwrap();
    if requests.activation == id {
        requests.activation = None;
        drop(requests);
        show(app);
    }
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn capture(win: &WebviewWindow, previous: Option<Bounds>) -> Option<Bounds> {
    if win.is_minimized().ok()? {
        return None;
    }
    let maximized = win.is_maximized().ok()?;
    if maximized && let Some(prev) = previous {
        let monitor = win.current_monitor().ok().flatten();
        return Some(maximized_bounds(
            prev,
            monitor.as_ref().map(|m| m.work_area()),
        ));
    }
    let PhysicalPosition { x, y } = win.outer_position().ok()?;
    let PhysicalSize { width, height } = win.inner_size().ok()?;
    (width > 0 && height > 0).then_some(Bounds {
        x,
        y,
        width,
        height,
        maximized,
    })
}

fn on_monitor(b: Bounds, a: &PhysicalRect<i32, u32>) -> bool {
    let x = i64::from(b.x) - i64::from(a.position.x);
    let y = i64::from(b.y) - i64::from(a.position.y);
    x >= -16 && x + 100 <= i64::from(a.size.width) && y >= -16 && y + 48 <= i64::from(a.size.height)
}

fn maximized_bounds(mut b: Bounds, area: Option<&PhysicalRect<i32, u32>>) -> Bounds {
    b.maximized = true;
    if let Some(area) = area
        && !on_monitor(b, area)
    {
        b.x = area.position.x;
        b.y = area.position.y;
    }
    b
}

pub fn restore(win: &WebviewWindow, b: Bounds) -> tauri::Result<()> {
    let monitors = win.available_monitors()?;
    let target = monitors.iter().find(|m| on_monitor(b, m.work_area()));
    let primary = win.primary_monitor()?;
    if let Some(m) = target.or(primary.as_ref()) {
        let a = m.work_area();
        win.set_position(
            target
                .map(|_| PhysicalPosition::new(b.x, b.y))
                .unwrap_or(a.position),
        )?;
        win.set_size(PhysicalSize::new(
            b.width.min(a.size.width),
            b.height.min(a.size.height),
        ))?;
    } else {
        win.center()?;
    }
    if b.maximized {
        win.maximize()?;
    }
    Ok(())
}

#[test]
fn moving_a_maximized_window_keeps_the_normal_size_on_the_new_monitor() {
    let b = Bounds {
        x: 120,
        y: 80,
        width: 1000,
        height: 720,
        maximized: false,
    };
    let mut area = PhysicalRect {
        position: (0, 0).into(),
        size: (1920, 1080).into(),
    };
    let saved = maximized_bounds(b, Some(&area));
    assert_eq!(
        saved,
        Bounds {
            maximized: true,
            ..b
        }
    );
    area.position = (-1920, 40).into();
    assert_eq!(
        maximized_bounds(saved, Some(&area)),
        Bounds {
            x: -1920,
            y: 40,
            ..saved
        }
    );
}

pub fn open_file(path: &std::path::Path) -> Result<(), String> {
    // Only the application's fixed settings path is passed to the file association.
    if crate::open::execute(path.as_os_str()).is_ok() {
        return Ok(());
    }
    std::process::Command::new("notepad.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| text::settings_open_failed(Locale::current(), path.display(), e))
}
