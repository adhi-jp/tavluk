use std::{env, process::ExitCode, sync::mpsc, thread, time::Duration};
use tavluk_lib::language::{self, Locale, NotifyText};
use windows::{Win32::System::Pipes::CallNamedPipeW, core::HSTRING};

const TIMEOUT: Duration = Duration::from_secs(5);

fn call(pipe: String, request: String) -> Option<String> {
    let mut answer = [0u8; 512];
    let mut count = 0;
    // Both buffers live through the synchronous transaction.
    let sent = unsafe {
        CallNamedPipeW(
            &HSTRING::from(pipe),
            Some(request.as_ptr().cast()),
            request.len() as u32,
            Some(answer.as_mut_ptr().cast()),
            answer.len() as u32,
            &mut count,
            TIMEOUT.as_millis() as u32,
        )
    };
    if !sent.as_bool() {
        return None;
    }
    String::from_utf8(answer[..count as usize].to_vec()).ok()
}

fn run(locale: Locale) -> Result<(), String> {
    let mut args = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .peekable();
    let mut title = String::new();
    while let Some(arg) = args.peek() {
        match arg.as_str() {
            "--help" => {
                println!("{}", NotifyText::Usage.in_locale(locale));
                return Ok(());
            }
            "--title" => {
                args.next();
                title = args
                    .next()
                    .ok_or(NotifyText::TitleAndMessage.in_locale(locale))?;
            }
            "--" => {
                args.next();
                break;
            }
            _ => break,
        }
    }
    let text = args.collect::<Vec<_>>().join(" ");
    send(&title, &text, false, locale)
}

fn claude_stop(locale: Locale) {
    let Ok(input) = std::io::read_to_string(std::io::stdin()) else {
        return;
    };
    if env::var("CLAUDE_CODE_ENTRYPOINT").is_ok_and(|entry| entry.starts_with("sdk")) {
        return;
    }
    if let Ok(stop) = serde_json::from_str::<serde_json::Value>(&input)
        && let Some(answer) = stop["last_assistant_message"].as_str()
    {
        // Count CRLF once. JSON would otherwise expand some controls to six bytes.
        let text: String = answer
            .replace("\r\n", "\n")
            .chars()
            .take(4001)
            .map(|c| match c {
                '\r' | '\n' => '\n',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let _ = send("", &text, true, locale);
    }
}

fn send(title: &str, text: &str, answer: bool, locale: Locale) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(NotifyText::Empty.in_locale(locale).into());
    }
    let tab = NotifyText::UseTab.in_locale(locale);
    let address = env::var("TAVLUK_NOTIFY").map_err(|_| tab)?;
    let mut fields = address.splitn(3, ',');
    let id: u32 = fields.next().ok_or(tab)?.parse().map_err(|_| tab)?;
    let generation: u32 = fields.next().ok_or(tab)?.parse().map_err(|_| tab)?;
    let pipe = fields
        .next()
        .filter(|p| p.starts_with(r"\\.\pipe\tavluk-"))
        .ok_or(tab)?
        .to_owned();
    let mut request = serde_json::json!({
        "id": id, "generation": generation, "title": title, "text": text
    });
    if answer {
        request["answer"] = true.into();
    }
    let request = request.to_string();
    if request.len() > 16 * 1024 {
        return Err(NotifyText::TooLong.in_locale(locale).into());
    }
    // CallNamedPipe's timeout covers only the wait for a free instance.
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(call(pipe, request));
    });
    match receive.recv_timeout(TIMEOUT).ok().flatten() {
        Some(answer) if answer == "ok" => Ok(()),
        Some(answer) if !answer.is_empty() => Err(answer),
        _ => Err(NotifyText::Retry.in_locale(locale).into()),
    }
}

fn main() -> ExitCode {
    let locale = env::var(language::ENV)
        .ok()
        .as_deref()
        .and_then(Locale::from_code)
        .unwrap_or_else(Locale::system);
    if env::args_os().skip(1).eq(["--claude-stop"]) {
        claude_stop(locale);
        return ExitCode::SUCCESS;
    }
    match run(locale) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
