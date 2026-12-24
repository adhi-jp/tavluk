use std::{env, process::ExitCode, sync::mpsc, thread, time::Duration};
use windows::{Win32::System::Pipes::CallNamedPipeW, core::HSTRING};

const TAB: &str = "Tavluk のタブ内で実行してください。";
const EMPTY: &str = "本文を指定してください。";
const RETRY: &str = "Tavluk の起動を確認して、もう一度実行してください。";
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

fn run() -> Result<(), String> {
    let mut args = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .peekable();
    let mut title = String::new();
    while let Some(arg) = args.peek() {
        match arg.as_str() {
            "--help" => {
                println!("使い方：tavluk-notify.exe [--title タイトル] [--] 本文...");
                return Ok(());
            }
            "--title" => {
                args.next();
                title = args.next().ok_or("タイトルと本文を指定してください。")?;
            }
            "--" => {
                args.next();
                break;
            }
            _ => break,
        }
    }
    let text = args.collect::<Vec<_>>().join(" ");
    send(&title, &text, false)
}

fn claude_stop() {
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
        let _ = send("", &text, true);
    }
}

fn send(title: &str, text: &str, answer: bool) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(EMPTY.into());
    }
    let address = env::var("TAVLUK_NOTIFY").map_err(|_| TAB)?;
    let mut fields = address.splitn(3, ',');
    let id: u32 = fields.next().ok_or(TAB)?.parse().map_err(|_| TAB)?;
    let generation: u32 = fields.next().ok_or(TAB)?.parse().map_err(|_| TAB)?;
    let pipe = fields
        .next()
        .filter(|p| p.starts_with(r"\\.\pipe\tavluk-"))
        .ok_or(TAB)?
        .to_owned();
    let mut request = serde_json::json!({
        "id": id, "generation": generation, "title": title, "text": text
    });
    if answer {
        request["answer"] = true.into();
    }
    let request = request.to_string();
    if request.len() > 16 * 1024 {
        return Err("通知を短くしてください。".into());
    }
    // CallNamedPipe's timeout covers only the wait for a free instance.
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(call(pipe, request));
    });
    match receive.recv_timeout(TIMEOUT).ok().flatten() {
        Some(answer) if answer == "ok" => Ok(()),
        Some(answer) if !answer.is_empty() => Err(answer),
        _ => Err(RETRY.into()),
    }
}

fn main() -> ExitCode {
    if env::args_os().skip(1).eq(["--claude-stop"]) {
        claude_stop();
        return ExitCode::SUCCESS;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
