use crate::{
    language::{Locale, NotifyText},
    message::Message,
    pty::{Sessions, transport::Key},
};
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::Weak,
    thread,
};
use windows::{
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, HANDLE},
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
        },
        System::Pipes::*,
    },
    core::{GUID, HSTRING},
};

const LIMIT: usize = 16 * 1024;

#[derive(Deserialize)]
struct Request {
    #[serde(flatten)]
    key: Key,
    title: String,
    text: String,
    #[serde(default)]
    answer: bool,
}

fn instance(name: &HSTRING, first: bool) -> Option<File> {
    let mut flags = PIPE_ACCESS_DUPLEX;
    if first {
        flags |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // Default security, with a single owner for each server handle.
    unsafe {
        let pipe = CreateNamedPipeW(
            name,
            flags,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            512,
            LIMIT as u32,
            0,
            None,
        );
        (!pipe.is_invalid()).then(|| File::from_raw_handle(pipe.0))
    }
}

fn receive(pipe: &mut File, app: &Weak<Sessions>) -> Result<(), NotifyText> {
    let mut bytes = [0; LIMIT];
    let count = pipe.read(&mut bytes).map_err(|e| {
        if e.raw_os_error() == Some(ERROR_MORE_DATA.0 as i32) {
            NotifyText::TooLong
        } else {
            NotifyText::Resend
        }
    })?;
    let request: Request =
        serde_json::from_slice(&bytes[..count]).map_err(|_| NotifyText::Invalid)?;
    let message = if request.answer {
        Message::answer(&request.text)
    } else {
        Message::new(&request.title, &request.text)
    }
    .ok_or(NotifyText::Empty)?;
    if app
        .upgrade()
        .is_some_and(|app| app.deliver(request.key, message))
    {
        Ok(())
    } else {
        Err(NotifyText::ClosedTab)
    }
}

fn serve(mut pipe: File, app: Weak<Sessions>) {
    let answer = receive(&mut pipe, &app)
        .err()
        .map_or("ok", |text| text.in_locale(Locale::current()));
    if pipe.write_all(answer.as_bytes()).is_ok() {
        // Wait for this client to read the reply only on its detached thread.
        unsafe {
            let _ = FlushFileBuffers(HANDLE(pipe.as_raw_handle()));
        }
    }
}

pub fn start(app: Weak<Sessions>) -> Option<String> {
    let name = format!(
        r"\\.\pipe\tavluk-{}-{:?}",
        std::process::id(),
        GUID::new().ok()?
    );
    let wide = HSTRING::from(&name);
    let mut pipe = instance(&wide, true)?;
    thread::Builder::new()
        .spawn(move || {
            loop {
                // A client may already have connected between creation and this call.
                let connected = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
                let Some(next) = instance(&wide, false) else {
                    break;
                };
                if connected.is_ok()
                    || connected.is_err_and(|e| e.code() == ERROR_PIPE_CONNECTED.to_hresult())
                {
                    let app = app.clone();
                    let _ = thread::Builder::new().spawn(move || serve(pipe, app));
                }
                pipe = next;
            }
        })
        .ok()?;
    Some(name)
}
