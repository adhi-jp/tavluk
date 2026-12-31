#[path = "../holders.rs"]
mod holders;
#[path = "tavluk-agent/question.rs"]
mod question;
#[path = "tavluk-agent/requests.rs"]
mod review;

use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{self, Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tavluk_lib::language::{AgentText, Locale, fixed::bridge as wording};
use windows::Win32::{
    Foundation::{ERROR_PIPE_BUSY, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE},
    System::{
        Diagnostics::ToolHelp::*,
        IO::CancelSynchronousIo,
        RestartManager::{RM_PROCESS_INFO, RM_UNIQUE_PROCESS},
        Threading::*,
    },
};

// A running agent can outlive a language change in the sidebar.
fn notice(text: AgentText, reply: &Value) -> &'static str {
    let locale = reply["locale"]
        .as_str()
        .and_then(Locale::from_code)
        .unwrap_or_else(Locale::from_tab);
    text.in_locale(locale)
}

// At first Codex shows its model no more than one line of 250 characters.
const AUTO: &str = wording::AUTOMATIC_EXCHANGE;
const ASKED: &str = wording::EXCHANGE_ON_REQUEST;
const INSTRUCTIONS: &str = wording::EXCHANGE_INSTRUCTIONS;
const OFF: &str = wording::MESSAGES_DISABLED;
const MAIN_ONLY: &str = wording::MAIN_CONVERSATION_ONLY;
const UNREACHABLE: &str = wording::HOST_UNREACHABLE;
const UNCONFIRMED: &str = wording::REQUEST_UNCONFIRMED;
const TIMEOUT: Duration = Duration::from_secs(5);
const SEND: &str = "send_tab_message";
const REVISE: &str = "revise_tab_message";
const CHECK: &str = "check_tab_delivery";
const CLAUDE_TOOL_PREFIX: &str = "mcp__plugin_tavluk-messages_tavluk__";
static QUEUE: Mutex<Option<Child>> = Mutex::new(None);

fn end(code: u32) -> ! {
    let mut queue = QUEUE.lock().unwrap();
    if let Some(child) = queue.as_mut() {
        let _ = child.kill();
    }
    // Another thread may hold a standard stream lock indefinitely.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    process::exit(code as i32)
}

fn cancel(worker: JoinHandle<()>) {
    // A pending read can start just after a cancellation, even between two parts of a line.
    while !worker.is_finished() {
        unsafe {
            let _ = CancelSynchronousIo(HANDLE(worker.as_raw_handle()));
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = worker.join();
}

fn line(reader: &mut impl BufRead) -> io::Result<Value> {
    let mut bytes = Vec::new();
    // Propagate interrupted reads instead of retrying a cancelled operation.
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(n) = chunk.iter().position(|&b| b == b'\n') {
            bytes.extend_from_slice(&chunk[..n]);
            reader.consume(n + 1);
            return Ok(serde_json::from_slice(&bytes)?);
        }
        let n = chunk.len();
        bytes.extend_from_slice(chunk);
        reader.consume(n);
    }
}

fn asked() -> bool {
    env::var("TAVLUK_MESSAGES").is_ok_and(|address| address.ends_with(",asked"))
}

fn connect(request: Value) -> Result<BufReader<File>, &'static str> {
    connect_unless_cancelled(request, UNREACHABLE, || false)
}

fn connect_unless_cancelled(
    mut request: Value,
    interrupted: &'static str,
    cancelled: impl FnMut() -> bool,
) -> Result<BufReader<File>, &'static str> {
    let review = request["channel"] == "requests";
    let address = env::var(if review {
        "TAVLUK_REQUESTS"
    } else {
        "TAVLUK_MESSAGES"
    })
    .map_err(|_| UNREACHABLE)?;
    let address = if review {
        address.rsplit_once(',').ok_or(UNREACHABLE)?.0
    } else {
        address.strip_suffix(",asked").unwrap_or(&address)
    };
    let (token, name) = address.split_once(',').ok_or(UNREACHABLE)?;
    if token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || !name.starts_with(r"\\.\pipe\tavluk-agents-")
    {
        return Err(UNREACHABLE);
    }
    request["token"] = token.into();
    let bytes = format!("{request}\n");
    // The desk cannot see who called if the request exceeds its line limit.
    if bytes.len() > 64 * 1024 {
        return Err(wording::OVERSIZED_REQUEST);
    }
    send_request(name, bytes.as_bytes(), interrupted, cancelled)
}

fn send_request(
    name: &str,
    bytes: &[u8],
    interrupted: &'static str,
    mut cancelled: impl FnMut() -> bool,
) -> Result<BufReader<File>, &'static str> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        if cancelled() {
            return Err(UNREACHABLE);
        }
        match File::options().read(true).write(true).open(name) {
            Ok(mut pipe) => {
                if cancelled() {
                    return Err(UNREACHABLE);
                }
                pipe.write_all(bytes).map_err(|_| interrupted)?;
                return Ok(BufReader::new(pipe));
            }
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return Err(UNREACHABLE),
        }
    }
}

fn exchange(request: Value) -> Option<Value> {
    exchange_until(request, Instant::now() + TIMEOUT, || false)
}

fn exchange_until(
    request: Value,
    until: Instant,
    interrupted: impl FnMut() -> bool,
) -> Option<Value> {
    reply_until(until, interrupted, move || {
        line(&mut connect(request).ok()?).ok()
    })
}

fn reply_until(
    until: Instant,
    mut interrupted: impl FnMut() -> bool,
    read: impl FnOnce() -> Option<Value> + Send + 'static,
) -> Option<Value> {
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = send.send(read());
    });
    loop {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() || interrupted() {
            cancel(worker);
            return None;
        }
        match receive.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok(reply) => return reply,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn looking(id: u64, until: Instant, interrupted: impl FnMut() -> bool) -> bool {
    let request = json!({"op":"looking","id":id});
    exchange_until(request, until.min(Instant::now() + TIMEOUT), interrupted)
        == Some(json!({"looking":true}))
}

fn go(id: u64, thread: &str) -> Option<&'static str> {
    let reply = exchange(json!({"op":"go","id":id,"thread":thread}))?;
    (reply["go"] == true).then(|| notice(AgentText::CodexQueueNotice, &reply))
}

fn woken(id: u64, ok: bool) -> bool {
    exchange(json!({"op":"woken","id":id,"ok":ok})) == Some(json!({}))
}

fn parent_pid() -> Option<u32> {
    unsafe {
        let snapshot =
            OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?.0);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let handle = HANDLE(snapshot.as_raw_handle());
        Process32FirstW(handle, &mut entry).ok()?;
        while entry.th32ProcessID != process::id() {
            Process32NextW(handle, &mut entry).ok()?;
        }
        Some(entry.th32ParentProcessID)
    }
}

fn created(handle: HANDLE) -> Option<FILETIME> {
    let mut start = FILETIME::default();
    unsafe {
        GetProcessTimes(
            handle,
            &mut start,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
        .ok()?;
    }
    Some(start)
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn parent_identity(pid: u32, start: FILETIME, ours: FILETIME) -> Option<RM_UNIQUE_PROCESS> {
    // The original parent may already have exited and its PID been reused.
    (ticks(start) <= ticks(ours)).then_some(RM_UNIQUE_PROCESS {
        dwProcessId: pid,
        ProcessStartTime: start,
    })
}

fn alive(process: &impl AsRawHandle) -> bool {
    unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) == WAIT_TIMEOUT }
}

struct Codex {
    process: RM_UNIQUE_PROCESS,
    handle: OwnedHandle,
    exe: PathBuf,
}

fn parent() -> Option<Codex> {
    let pid = parent_pid()?;
    let handle = unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
        .ok()?;
        OwnedHandle::from_raw_handle(h.0)
    };
    let start = created(HANDLE(handle.as_raw_handle()))?;
    let ours = created(unsafe { GetCurrentProcess() })?;
    let process = parent_identity(pid, start, ours)?;
    // image() opens the PID separately. The original must still be alive.
    let exe = holders::image(pid)?;
    alive(&handle).then_some(Codex {
        process,
        handle,
        exe,
    })
}

fn is_holder(parent: RM_UNIQUE_PROCESS, users: &[RM_PROCESS_INFO]) -> io::Result<bool> {
    let mut found = false;
    for user in users {
        if user.Process.dwProcessId == parent.dwProcessId {
            if ticks(user.Process.ProcessStartTime) != ticks(parent.ProcessStartTime) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            found = true;
        }
    }
    Ok(found)
}

fn rollouts(dir: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            rollouts(&entry.path(), paths)?;
        } else if kind.is_file()
            && let Some(name) = entry.file_name().to_str()
            && name.starts_with("rollout-")
            && name.ends_with(".jsonl")
        {
            paths.push(entry.path());
        }
    }
    Ok(())
}

/// A conversation is the main one if it names itself as its session. Subagents name another.
fn add_main<T>(
    meta: &Value,
    main: &mut Option<T>,
    candidate: impl FnOnce(&str) -> T,
) -> io::Result<()> {
    let field = |key: &str| {
        meta["payload"][key]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(io::ErrorKind::InvalidData)
    };
    let id = field("id")?;
    if id == field("session_id")? && main.replace(candidate(id)).is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

fn held(
    parent: RM_UNIQUE_PROCESS,
    files: &[PathBuf],
    open: &mut HashSet<PathBuf>,
    main: &mut Option<(String, File)>,
) -> io::Result<()> {
    if files.is_empty() || !is_holder(parent, &holders::users(files)?)? {
        return Ok(());
    }
    // Restart Manager reports holders of the set, without identifying the individual files.
    if files.len() > 1 {
        let before = open.len();
        let (left, right) = files.split_at(files.len() / 2);
        held(parent, left, open, main)?;
        held(parent, right, open, main)?;
        // A file disappeared between queries. We cannot rule out a subagent.
        if open.len() == before {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        return Ok(());
    }
    open.insert(files[0].clone());
    let file = File::options()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(&files[0])?;
    let meta = line(&mut BufReader::new(&file))?;
    add_main(&meta, main, |id| (id.to_owned(), file))
}

fn main_of_lines() -> io::Result<String> {
    let mut main = None;
    for line in io::stdin().lines() {
        add_main(&serde_json::from_str(&line?)?, &mut main, str::to_owned)?;
    }
    Ok(main.unwrap_or_default())
}

// A fixed UTC format lets us compare the bytes directly.
fn utc(bytes: &[u8]) -> Option<&[u8; 24]> {
    let t: &[u8; 24] = bytes.try_into().ok()?;
    for (&b, &pattern) in t.iter().zip(b"0000-00-00T00:00:00.000Z") {
        if !(b == pattern || (pattern == b'0' && b.is_ascii_digit())) {
            return None;
        }
    }
    let pair = |i: usize| u16::from(t[i] - b'0') * 10 + u16::from(t[i + 1] - b'0');
    let year = pair(0) * 100 + pair(2);
    let days = match pair(5) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap =
                year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
            28 + u16::from(leap)
        }
        _ => return None,
    };
    (year > 0 && (1..=days).contains(&pair(8)) && pair(11) < 24 && pair(14) < 60 && pair(17) < 60)
        .then_some(t)
}

fn recent(file: &mut (impl Read + Seek), since: &Value) -> io::Result<()> {
    let retry = io::ErrorKind::WouldBlock;
    let since = since
        .as_str()
        .and_then(|s| utc(s.as_bytes()))
        .ok_or(retry)?;
    let len = file.seek(SeekFrom::End(0))?;
    for limit in [8192, 1024 * 1024] {
        let start = len.saturating_sub(limit);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = vec![0; (len - start) as usize];
        file.read_exact(&mut tail)?;
        // Ignore an unfinished write. Require the beginning of the last
        // complete line and inspect only its timestamp, never its contents.
        let mut lines = tail.rsplit(|&b| b == b'\n');
        if let Some(last) = lines.nth(1)
            && (start == 0 || lines.next().is_some())
        {
            let field = last.strip_prefix(br#"{"timestamp":""#).ok_or(retry)?;
            let time = field.get(..24).and_then(utc).ok_or(retry)?;
            if time >= since && field[24..].starts_with(b"\",") {
                return Ok(());
            }
            break;
        }
        if start == 0 {
            break;
        }
    }
    Err(retry.into())
}

fn conversation(
    parent: RM_UNIQUE_PROCESS,
    open: &mut HashSet<PathBuf>,
    initial: bool,
    since: Option<&Value>,
) -> io::Result<Option<String>> {
    let home = env::var_os("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex")))
        .ok_or(io::ErrorKind::NotFound)?;
    let sessions = home.join("sessions");
    if initial {
        if !home.is_absolute() {
            return Err(io::ErrorKind::NotFound.into());
        }
        // A new home can lack sessions. A failed scan inside it is not empty.
        if let Err(error) = fs::symlink_metadata(&sessions) {
            if error.kind() == io::ErrorKind::NotFound && home.is_dir() {
                return Ok(None);
            }
            return Err(error);
        }
    }
    let mut files = Vec::new();
    rollouts(&sessions, &mut files)?;
    // Group the last open files so Restart Manager can usually rule out
    // the rest in one query. Check both groups again for a single main.
    let previous: Vec<_> = files.extract_if(.., |path| open.contains(path)).collect();
    open.clear();
    let mut main = None;
    let first = held(parent, &previous, open, &mut main);
    let rest = held(parent, &files, open, &mut main);
    first.and(rest)?;
    let Some((id, mut file)) = main else {
        return Ok(None);
    };
    // A moved or deleted rollout can leave only an older main visible.
    // Time can veto that candidate, never choose among several.
    if let Some(since) = since {
        recent(&mut file, since)?;
    }
    Ok(Some(id))
}

fn probe(codex: &Codex, id: u64) {
    let mut open = HashSet::new();
    let clear = codex
        .exe
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("codex.exe"))
        && alive(&codex.handle)
        && conversation(codex.process, &mut open, true, None)
            .is_ok_and(|main| matches!((open.len(), main), (0, None) | (1, Some(_))))
        && alive(&codex.handle);
    let _ = exchange(json!({"op":"checked","id":id,"clear":clear}));
}

fn queue(codex: &Codex, thread: &str, notice: &str) -> bool {
    let mut command = Command::new(&codex.exe);
    command
        .args(["queue", "--thread", thread, "--message", notice])
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut running = QUEUE.lock().unwrap();
    // The parent could have exited while we waited for permission.
    if !alive(&codex.handle) {
        return false;
    }
    let Ok(child) = command.spawn() else {
        return false;
    };
    let handle = HANDLE(child.as_raw_handle());
    *running = Some(child);
    drop(running);
    // Only this worker takes the child out. Shutdown can still kill it while we wait.
    let done = unsafe { WaitForSingleObject(handle, 10_000) == WAIT_OBJECT_0 };
    let mut running = QUEUE.lock().unwrap();
    let mut child = running.take().unwrap();
    if !done {
        let _ = child.kill();
    }
    drop(running);
    let _ = child.wait();
    // Once started, queue may have handed over the turn even if it fails.
    true
}

fn wakes(receive: mpsc::Receiver<(u64, Option<Value>)>, codex: Option<Arc<Codex>>) {
    let mut open = HashSet::new();
    while let Ok((mut id, mut since)) = receive.recv() {
        let Some(codex) = &codex else {
            woken(id, false);
            continue;
        };
        let mut until = Instant::now() + Duration::from_secs(60);
        loop {
            if !alive(&codex.handle) {
                woken(id, false);
                break;
            }
            let found = conversation(codex.process, &mut open, false, since.as_ref());
            let remaining = until.saturating_duration_since(Instant::now());
            let wait = if found.is_err() && alive(&codex.handle) {
                remaining.min(TIMEOUT)
            } else {
                Duration::ZERO
            };
            let mut next = receive.recv_timeout(wait);
            let retry = found.is_err()
                && next == Err(mpsc::RecvTimeoutError::Timeout)
                && Instant::now() < until
                && alive(&codex.handle)
                && looking(id, until, || {
                    next = receive.recv_timeout(Duration::ZERO);
                    next != Err(mpsc::RecvTimeoutError::Timeout)
                });
            // A newer wake can arrive together with the reply.
            if next == Err(mpsc::RecvTimeoutError::Timeout) {
                next = receive.recv_timeout(Duration::ZERO);
            }
            match next {
                Ok(next) => {
                    (id, since) = next;
                    until = Instant::now() + Duration::from_secs(60);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if retry && Instant::now() < until {
                continue;
            }
            let ok = found.ok().flatten().is_some_and(|thread| {
                alive(&codex.handle)
                    && go(id, &thread).is_some_and(|notice| queue(codex, &thread, notice))
            });
            woken(id, ok);
            break;
        }
    }
}

fn tools() -> Value {
    let timing = wording::DELIVERY_ESTIMATE;
    let priority = json!({
        "type": "string",
        "enum": ["normal", "important", "urgent"],
        "description": include_str!("../../i18n/messages/priority.txt").trim(),
    });
    let mut send_priority = priority.clone();
    send_priority["default"] = "normal".into();
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name, "description": description,
            "inputSchema": {"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations": {"readOnlyHint":name == "list_tab_agents","destructiveHint":false,"openWorldHint":false}
        })
    };
    json!([
        tool(
            "list_tab_agents",
            &wording::list_description(timing),
            json!({"after":{
                "type":["string","null"],"pattern":"^a[1-9][0-9]{0,19}-[0-9a-f]{16}$",
                "description":wording::LIST_CURSOR_DESCRIPTION
            }}),
            &[]
        ),
        tool(
            SEND,
            &wording::send_description(timing),
            json!({
                "to":{"type":"string","description":wording::RECIPIENT_DESCRIPTION},
                "text":{"type":"string","description":wording::MESSAGE_TEXT_DESCRIPTION},
                "priority": send_priority,
            }),
            &["to", "text"]
        ),
        tool(
            REVISE,
            include_str!("../../i18n/messages/revise-tool.txt").trim(),
            json!({
                "id": {
                    "type":"string","pattern":"^m[1-9][0-9]{0,19}-[0-9a-f]{16}$",
                    "description":include_str!("../../i18n/messages/revision-id.txt").trim(),
                },
                "priority": priority,
            }),
            &["id", "priority"]
        ),
        tool(
            "read_tab_messages",
            wording::READ_DESCRIPTION,
            json!({
                "wait_seconds":{"type":"integer","minimum":0,"maximum":100,"description":wording::WAIT_SECONDS_DESCRIPTION},
                "sent_from":{
                    "type":["string","null"],"pattern":"^m[1-9][0-9]{0,19}-[0-9a-f]{16}$",
                    "description":wording::SENT_CURSOR_DESCRIPTION
                }
            }),
            &[]
        )
    ])
}

fn output(mut out: io::StdoutLock<'_>, reply: Value, cancelled: Option<&AtomicBool>) {
    // A cancellation can arrive while waiting for stdout. MCP 2025 requires
    // unique request IDs per session. Even on reuse, finish any line we start.
    if cancelled.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return;
    }
    if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
        end(0);
    }
}

fn answer(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn tool_result(result: Result<String, &str>) -> Value {
    let error = result.is_err();
    let text = result.unwrap_or_else(str::to_owned);
    json!({"content":[{"type":"text","text":text}],"isError":error})
}

struct Call {
    cancelled: Arc<AtomicBool>,
    phase: Phase,
}

enum Phase {
    Reading(JoinHandle<()>),
    Writing(Option<File>),
}

type Calls = Arc<Mutex<HashMap<Value, Call>>>;

fn cancel_call(calls: &Calls, id: &Value) {
    let mut pending = calls.lock().unwrap();
    let Some(call) = pending.remove(id) else {
        return;
    };
    call.cancelled.store(true, Ordering::Release);
    drop(pending);
    // Writing drops the receipt pipe here without waiting for stdout.
    if let Phase::Reading(worker) = call.phase {
        cancel(worker);
    }
}

fn finish_call(calls: &Calls, id: &Value, owner: &Arc<AtomicBool>) -> Option<Phase> {
    let mut pending = calls.lock().unwrap();
    if !Arc::ptr_eq(&pending.get(id)?.cancelled, owner) {
        return None;
    }
    Some(pending.remove(id)?.phase)
}

// Called only with stdout reserved. Leave the original pipe with the call so
// cancellation during the wait for stdout still releases it immediately.
fn collect_review(calls: &Calls, id: &Value, owner: &Arc<AtomicBool>) -> Option<Value> {
    let mut pipe = {
        let pending = calls.lock().unwrap();
        let call = pending.get(id)?;
        if !Arc::ptr_eq(&call.cancelled, owner) {
            return None;
        }
        let Phase::Writing(Some(pipe)) = &call.phase else {
            return None;
        };
        pipe.try_clone().ok()?
    };
    // The host has already completed the review. Bound just the final handoff.
    reply_until(
        Instant::now() + Duration::from_secs(1),
        || owner.load(Ordering::Acquire) || review::hooks_only(),
        move || {
            pipe.write_all(b"{\"ready\":true}\n").ok()?;
            line(&mut BufReader::new(pipe)).ok()
        },
    )
}

fn tool_use_id(request: &mut Value, id: &Value) {
    if let Some(id) = id.as_str().filter(|id| !id.is_empty()) {
        request["tool_use_id"] = id.into();
    }
}

fn tool_request(agent: &str, params: &Value) -> Result<Value, &'static str> {
    if params["name"] == review::CONFIRM_TURN {
        return Ok(json!({"op":"skip"}));
    }
    if params["name"] == CHECK {
        // A hook is a separate operation, not an agent tool. In particular,
        // checking an empty inbox must not look like a manual message read.
        return Ok(delivery_check(agent, params).unwrap_or_else(|| json!({"op":"skip"})));
    }
    let mut request = json!({
        "op":"call","agent":agent,"tool":params["name"],
        "args":params.get("arguments").cloned().unwrap_or_else(|| json!({}))
    });
    if agent == "codex" {
        let meta = &params["_meta"];
        if meta["threadId"].as_str().is_none_or(str::is_empty)
            || meta["threadId"] != meta["sessionId"]
        {
            return Err(MAIN_ONLY);
        }
        request["thread"] = meta["threadId"].clone();
        let turn = &meta["x-codex-turn-metadata"];
        if turn.is_object()
            && turn["thread_id"] == meta["threadId"]
            && turn["session_id"] == meta["sessionId"]
        {
            if turn["turn_trigger"] == "user" {
                request["user_turn"] = true.into();
            }
            if params["name"] == "read_tab_messages"
                && turn["turn_id"].as_str().is_some_and(|id| !id.is_empty())
                && let Some(trigger @ ("user" | "queue")) = turn["turn_trigger"].as_str()
            {
                request["read_trigger"] = trigger.into();
            }
        }
    } else if agent == "none" {
        return Err(MAIN_ONLY);
    } else {
        tool_use_id(&mut request, &params["_meta"]["claudecode/toolUseId"]);
    }

    Ok(request)
}

fn delivery_check(agent: &str, params: &Value) -> Option<Value> {
    let meta = &params["_meta"];
    let args = &params["arguments"];
    let thread = question::session_id(&meta["threadId"])?;
    let turn = question::session_id(&args["turn"])?;
    // Codex adds the owning thread ID to a hook. A subagent inherits the
    // parent's session_id in its event but runs in a different thread.
    if agent != "codex"
        || args.as_object()?.len() != 3
        || args["session"] != thread
        || meta.get("sessionId").is_some_and(|v| v != thread)
        || meta.get("callId").is_some()
        || meta.get("x-codex-turn-metadata").is_some()
    {
        return None;
    }
    let name = args["name"].as_str()?;
    let eligible = match name {
        "Bash" | "Edit" | "Write" | "exec_command" | "shell_command" | "apply_patch" => true,
        _ => name
            .strip_prefix("mcp__")?
            .split_once("__")
            .is_some_and(|(server, tool)| {
                !matches!(server, "tavluk" | "tavluk_requests" | "")
                    && !tool.is_empty()
                    && name.len() <= 256
            }),
    };
    eligible.then(|| json!({"op":"signal","thread":thread,"turn":turn}))
}

fn call(calls: &Calls, id: Value, request: Result<Value, &'static str>) {
    let tool = request.as_ref().ok().and_then(|r| r["tool"].as_str());
    let read = tool == Some("read_tab_messages");
    let sensitive = matches!(tool, Some("ask_tavluk" | "read_tavluk_settings"))
        && request.as_ref().is_ok_and(|r| r["agent"] == "codex");
    let on_demotion = tool.filter(|_| sensitive).map(review::hooks_only_refusal);
    let confirm_turn = request.as_ref().is_ok_and(|r| r["op"] == "confirm_turn");
    let interrupted = match tool {
        Some("ask_tavluk") => review::NO_ANSWER.trim(),
        Some("change_tavluk_setting" | "create_tavluk_profile") => {
            include_str!("../../i18n/requests/unconfirmed.txt").trim()
        }
        Some(_) if request.as_ref().is_ok_and(|r| r["channel"] == "requests") => {
            review::REFUSED.trim()
        }
        Some(SEND) => UNCONFIRMED,
        Some(REVISE) => include_str!("../../i18n/messages/revision-unconfirmed.txt").trim(),
        Some("read_tab_messages") => wording::READ_UNCONFIRMED,
        Some("list_tab_agents") => wording::LIST_UNCONFIRMED,
        _ => UNREACHABLE,
    };
    cancel_call(calls, &id);
    let mut pending = calls.lock().unwrap();
    let calls = calls.clone();
    let key = id.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let owner = cancelled.clone();
    let worker = thread::spawn(move || {
        let mut pipe = None;
        // Local refusals skip the pipe but can still be cancelled before output.
        let no_signal = request.as_ref().is_ok_and(|r| r["op"] == "skip");
        let mut reply = if no_signal {
            Ok(json!({"result":{}}))
        } else {
            request
                .and_then(|request| {
                    connect_unless_cancelled(request, interrupted, || owner.load(Ordering::Acquire))
                })
                .and_then(|mut reader| {
                    let reply = line(&mut reader).map_err(|_| interrupted)?;
                    pipe = Some(reader.into_inner());
                    Ok(reply)
                })
        };
        {
            let mut pending = calls.lock().unwrap();
            let Some(call) = pending.get_mut(&id) else {
                return;
            };
            if !Arc::ptr_eq(&call.cancelled, &owner) {
                return;
            }
            call.phase = Phase::Writing(pipe);
        }
        let out = io::stdout().lock();
        if sensitive && reply.as_ref().is_ok_and(|v| v["pending"] == true) {
            reply = collect_review(&calls, &id, &owner).ok_or(interrupted);
        }
        let mut result = if confirm_turn {
            // The hook only records the turn. Its result must be inert even
            // if the host is unavailable or sends a different response.
            Ok("{}".to_owned())
        } else {
            match &reply {
                Err(reason) => Err(*reason),
                Ok(reply) => match reply["error"].as_str() {
                    Some("off") => Err(OFF),
                    Some("refused") => Err(review::REFUSED.trim()),
                    Some(reason) => Err(reason),
                    None => Ok(reply["result"].to_string()),
                },
            }
        };
        // Match Desk's byte budget for the text before MCP escapes it.
        let oversized = read && result.as_ref().is_ok_and(|text| text.len() > 44 * 1024);
        if oversized {
            result = Err(wording::OVERSIZED_REPLY);
        }
        if let Some(reason) = on_demotion
            && review::hooks_only()
        {
            result = Err(reason);
        }
        let acknowledge = !oversized && (!sensitive || result.is_ok());
        output(out, answer(&id, tool_result(result)), Some(&owner));
        if let Some(Phase::Writing(Some(mut pipe))) = finish_call(&calls, &id, &owner)
            && acknowledge
        {
            let _ = pipe.write_all(b"{\"got\":true}\n");
        }
    });
    pending.insert(
        key,
        Call {
            cancelled,
            phase: Phase::Reading(worker),
        },
    );
}

enum Control {
    Initialize(&'static str),
    Ping,
    Tools,
    Unknown,
}

type QueuedControl = (Value, Control, Option<Arc<AtomicBool>>);

fn controls(agent: &str, review: bool, calls: Calls, input: mpsc::Receiver<QueuedControl>) {
    for (id, control, owner) in input {
        // Demotion may arrive while a previous reply is blocking stdout.
        let out = io::stdout().lock();
        if owner
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            continue;
        }
        let reply = match control {
            Control::Initialize(version) => {
                let mut result = json!({
                    "protocolVersion":version,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"tavluk","version":env!("CARGO_PKG_VERSION")}
                });
                if review {
                    result["serverInfo"]["name"] = "tavluk_requests".into();
                    result["instructions"] = review::instructions(agent).into();
                } else if agent != "none" {
                    let exchange = AgentText::Exchange.in_locale(Locale::from_tab());
                    let when = if asked() { ASKED } else { AUTO };
                    let boundary = include_str!("../../i18n/messages/check-at-boundary.txt").trim();
                    result["instructions"] =
                        format!("{exchange} {when}\n{INSTRUCTIONS}\n{boundary}").into();
                }
                answer(&id, result)
            }
            Control::Ping => answer(&id, json!({})),
            Control::Tools => {
                let tools = if review {
                    review::tools(agent)
                } else if agent == "none" {
                    json!([])
                } else {
                    tools()
                };
                answer(&id, json!({"tools":tools}))
            }
            Control::Unknown => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":wording::METHOD_NOT_FOUND}})
            }
        };
        output(out, reply, owner.as_deref());
        if let Some(owner) = owner {
            let _ = finish_call(&calls, &id, &owner);
        }
    }
}

fn requests(agent: &'static str, review: bool, input: mpsc::Receiver<String>) {
    let calls = Calls::default();
    // Keep control replies in order without tying cancellation to stdout.
    let (send, receive) = mpsc::channel();
    let pending = calls.clone();
    thread::spawn(move || controls(agent, review, pending, receive));
    for input in input {
        let Ok(request) = serde_json::from_str::<Value>(&input) else {
            continue;
        };
        let params = &request["params"];
        let method = request["method"].as_str().unwrap_or_default();
        let Some(id) = request.get("id") else {
            if method == "notifications/cancelled" {
                cancel_call(&calls, &params["requestId"]);
            }
            continue;
        };
        let control = match method {
            "initialize" => Control::Initialize(match params["protocolVersion"].as_str() {
                Some("2025-06-18") => "2025-06-18",
                _ => "2025-11-25",
            }),
            "ping" => Control::Ping,
            "tools/list" => Control::Tools,
            "tools/call" => {
                let request = if review {
                    review::tool_request(agent, params)
                } else {
                    tool_request(agent, params)
                };
                call(&calls, id.clone(), request);
                continue;
            }
            _ => Control::Unknown,
        };
        let owner = if matches!(control, Control::Initialize(_)) {
            None
        } else {
            cancel_call(&calls, id);
            let cancelled = Arc::new(AtomicBool::new(false));
            calls.lock().unwrap().insert(
                id.clone(),
                Call {
                    cancelled: cancelled.clone(),
                    phase: Phase::Writing(None),
                },
            );
            Some(cancelled)
        };
        if send.send((id.clone(), control, owner)).is_err() {
            end(0);
        }
    }
}

fn accept_stdin(agent: &'static str, review: bool) {
    let (input, lines) = mpsc::channel();
    thread::spawn(move || requests(agent, review, lines));
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if input.send(line).is_err() {
                break;
            }
        }
        end(0)
    });
}

fn mcp(mode: &str, sdk: bool, linux: Option<(&str, bool)>) -> ! {
    let agent = match mode {
        _ if sdk => "none",
        "claude" => "claude",
        "codex" | "codex-wsl" => "codex",
        _ => end(1),
    };
    let mut request = json!({"op":"link","agent":agent});
    let mut native = None;
    if agent == "codex" && mode == "codex" {
        native = parent().map(Arc::new);
        if let Some(codex) = &native {
            let process = codex.process;
            request["owner"] = format!(
                "w:{}:{}",
                process.dwProcessId,
                ticks(process.ProcessStartTime)
            )
            .into();
        }
    } else if agent == "codex"
        && let Some((owner, clear)) = linux
    {
        request["owner"] = format!("l:{owner}").into();
        request["clear"] = clear.into();
    }
    let Ok(mut link) = connect(request) else {
        end(1)
    };
    accept_stdin(agent, false);
    let (send, receive) = mpsc::channel();
    let mut unchecked = native.clone();
    if agent == "codex" {
        if mode == "codex-wsl" {
            thread::spawn(move || {
                for (id, _) in receive {
                    let _ = writeln!(io::stderr(), "wake {id}");
                }
            });
        } else {
            thread::spawn(move || wakes(receive, native));
        }
    }
    while let Ok(event) = line(&mut link) {
        if let Some(id) = event["probe"].as_u64()
            && let Some(codex) = unchecked.take()
        {
            // A slow Restart Manager query must not stall MCP or the wake pipe.
            thread::spawn(move || probe(&codex, id));
        }
        if agent == "codex"
            && let Some(id) = event["wake"].as_u64()
        {
            let _ = send.send((id, event.get("since").cloned()));
        }
    }
    end(0)
}

fn permission(decision: &str, text: AgentText) {
    let reason = text.in_locale(Locale::from_tab());
    let reply = json!({"hookSpecificOutput":{
        "hookEventName":"PreToolUse","permissionDecision":decision,"permissionDecisionReason":reason
    }});
    let _ = writeln!(io::stdout(), "{reply}");
}

fn read_event() -> Option<Value> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut input =
            serde_json::Deserializer::from_reader(io::stdin().lock()).into_iter::<Value>();
        if let Some(Ok(event)) = input.next() {
            let _ = send.send(event);
        }
    });
    receive.recv_timeout(Duration::from_secs(2)).ok()
}

fn hook(mode: &str) {
    let Some(event) = read_event() else { return };
    if mode == "use" && event.get("agent_id").is_some() {
        permission("deny", AgentText::MainOnly);
        return;
    }
    let Some(session) = event["session_id"].as_str().filter(|s| !s.is_empty()) else {
        return;
    };
    if mode == "use" {
        let mut request = json!({"op":"use","session":session});
        tool_use_id(&mut request, &event["tool_use_id"]);
        if let Some(name @ (SEND | REVISE)) = event["tool_name"]
            .as_str()
            .and_then(|name| name.strip_prefix(CLAUDE_TOOL_PREFIX))
        {
            request["tool_name"] = name.into();
        }
        if let Ok(mut pipe) = connect(request)
            && let Ok(reply) = line(&mut pipe)
        {
            if reply == json!({}) {
                permission("allow", AgentText::Confirmed);
            } else if reply == json!({"error":"off"}) {
                permission("deny", AgentText::Disabled);
            }
        }
        return;
    }
    let source = match (event["hook_event_name"].as_str(), event["source"].as_str()) {
        (Some("Stop"), _) => "stop",
        (_, Some(source @ ("startup" | "resume" | "clear"))) => source,
        _ => return,
    };
    if let Ok(mut pipe) = connect(json!({"op":"rest","session":session,"source":source}))
        && let Ok(reply) = line(&mut pipe)
        && reply["wake"] == 0
    {
        let _ = writeln!(io::stderr(), "{}", notice(AgentText::Notice, &reply));
        end(2);
    }
}

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let args: Vec<_> = args
        .iter()
        .map(|a| a.to_str().unwrap_or_default())
        .collect();
    let sdk = env::var("CLAUDE_CODE_ENTRYPOINT").is_ok_and(|entry| entry.starts_with("sdk"));
    match args.as_slice() {
        ["requests-wsl", mode, owner] if !sdk => review::serve(mode, Some(owner)),
        ["hook-wsl", mode, owner] if !sdk && review::is_hook(mode) => {
            review::hook(mode, Some(owner))
        }
        ["requests", mode] if !sdk => review::serve(mode, None),
        [mode] if !sdk && review::is_hook(mode) => review::hook(mode, None),
        ["mcp", mode] => mcp(mode, sdk, None),
        ["mcp", "codex-wsl", owner, clear @ ("0" | "1")]
            if !owner.is_empty() && owner.len() <= 126 && owner.is_ascii() =>
        {
            mcp("codex-wsl", sdk, Some((owner, *clear == "1")))
        }
        [mode @ ("rest" | "use")] => {
            if !sdk {
                if *mode == "use" {
                    thread::spawn(|| {
                        thread::sleep(TIMEOUT);
                        end(0);
                    });
                }
                hook(mode);
            }
            end(0)
        }
        ["main"] => match main_of_lines() {
            Ok(id) => println!("{id}"),
            Err(_) => end(1),
        },
        ["looking", id]
            if id
                .parse()
                .is_ok_and(|id| looking(id, Instant::now() + TIMEOUT, || false)) => {}
        ["go", id, thread] => match id.parse().ok().and_then(|id| go(id, thread)) {
            Some(notice) => println!("{notice}"),
            None => end(1),
        },
        ["woken", id, ok @ ("0" | "1")] if id.parse().is_ok_and(|id| woken(id, *ok == "1")) => {}
        _ => end(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod test_data {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/strings.rs"
        ));
    }

    static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/unit-agent.json"
    )));

    #[test]
    fn a_hook_is_not_advertised_or_converted_into_a_message_read() {
        let thread = "01940984-0234-7456-8abc-000000000001";
        let turn = "01940984-0234-7456-8abc-000000000002";
        let base = json!({
            "name":CHECK, "_meta":{"threadId":thread},
            "arguments":{"session":thread,"turn":turn,"name":"mcp__workbench__finish"}
        });
        assert!(
            !tools()
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == CHECK)
        );
        let request = |agent, value: &Value| tool_request(agent, value).unwrap();
        let signal = json!({"op":"signal","thread":thread,"turn":turn});
        let skip = json!({"op":"skip"});
        assert_eq!(request("codex", &base), signal);
        assert_eq!(request("claude", &base), skip);
        assert_eq!(request("none", &base), skip);
        for name in [
            "Bash",
            "Edit",
            "Write",
            "exec_command",
            "shell_command",
            "apply_patch",
        ] {
            let mut args = base.clone();
            args["arguments"]["name"] = name.into();
            assert_eq!(request("codex", &args), signal);
        }
        for name in [
            "mcp__tavluk__read_tab_messages",
            "mcp__tavluk_requests__ask_tavluk",
            "mcp__tavluk__check_tab_delivery",
            "mcp__foo__",
            "mcp____foo",
            "request_user_input",
            "",
        ] {
            let mut args = base.clone();
            args["arguments"]["name"] = name.into();
            assert_eq!(request("codex", &args), skip);
        }
        for (key, value) in [
            ("threadId", json!(turn)),
            ("threadId", Value::Null),
            ("sessionId", json!(turn)),
            ("callId", json!("123")),
            ("x-codex-turn-metadata", json!({})),
        ] {
            let mut args = base.clone();
            args["_meta"][key] = value;
            assert_eq!(request("codex", &args), skip);
        }
        for (key, value) in [
            ("session", json!(turn)),
            ("extra", json!(0)),
            ("turn", Value::Null),
            ("turn", json!("not-uuid")),
            ("turn", json!("01940984-0234-7456-8abc-00000000000g")),
        ] {
            let mut args = base.clone();
            args["arguments"][key] = value;
            assert_eq!(request("codex", &args), skip);
        }
    }

    #[test]
    fn codex_rollout_accepts_only_fixed_width_utc_timestamps() {
        for valid in ["2000-02-29T00:00:00.000Z", "2026-12-31T23:59:59.999Z"] {
            assert!(utc(valid.as_bytes()).is_some());
        }
        for invalid in [
            "1900-02-29T00:00:00.000Z",
            "2026-04-31T00:00:00.000Z",
            "2026-13-01T00:00:00.000Z",
            "2026-12-00T00:00:00.000Z",
            "2026-12-26T24:00:00.000Z",
            "2026-12-26T00:60:00.000Z",
            "2026-12-26T00:00:60.000Z",
            "2026-12-26 00:00:00.000Z",
            "2026-12-26T00:00:00.00xZ",
            "2026-12-26T00:00:00.00Z",
            "2026-12-26T00:00:00.000+00:00",
        ] {
            assert!(utc(invalid.as_bytes()).is_none(), "{invalid}");
        }
    }

    #[test]
    fn codex_rollout_requires_the_last_complete_line_within_the_tail_limit() {
        let since = json!("2026-12-26T10:52:03.810Z");
        let line =
            |ms| format!("{{\"timestamp\":\"2026-12-26T10:52:03.{ms}Z\",\"type\":\"event\"}}");
        let at = line(810);
        let old = line(809);
        let new = line(811);
        let check = |s: &str, since: &Value| recent(&mut io::Cursor::new(s.as_bytes()), since);
        check(&format!("{at}\n{old}"), &since).unwrap();
        check(&format!("{old}\n{new}\r\n"), &since).unwrap();
        check(&format!("meta\n{at}{}\n", " ".repeat(196_330)), &since).unwrap();
        for missing in [
            String::new(),
            at.clone(),
            format!("{old}\n{new}"),
            format!("{at}\n{old}\n"),
            format!("{at}\n{{}}\n"),
            format!(" {at}\n"),
            format!("{at}{}\n", " ".repeat(1024 * 1024)),
        ] {
            assert_eq!(
                check(&missing, &since).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
        for invalid in [Value::Null, json!(17), json!("2026-01-01")] {
            assert!(check(&format!("{at}\n"), &invalid).is_err());
        }
    }

    #[test]
    fn codex_cancel_after_open_sends_no_bytes() {
        use windows::{
            Win32::{Storage::FileSystem::PIPE_ACCESS_DUPLEX, System::Pipes::*},
            core::{GUID, HSTRING},
        };

        let name = format!(r"\\.\pipe\tavluk-agents-{:?}", GUID::new().unwrap());
        let handle = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name.as_str()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS | PIPE_NOWAIT,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        assert!(!handle.is_invalid());
        let mut pipe = unsafe { File::from_raw_handle(handle.0) };
        let mut checks = 0;
        let result = send_request(&name, b"{}\n", UNREACHABLE, || {
            checks += 1;
            if checks == 1 {
                return false;
            }
            let mut client = 0;
            unsafe { GetNamedPipeClientProcessId(handle, &mut client) }.unwrap();
            assert_eq!(client, process::id());
            true
        });
        assert!(result.is_err());
        assert_eq!(checks, 2);
        match pipe.read(&mut [0]) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {}
            n => assert_eq!(n.unwrap(), 0),
        }
    }

    fn time(high: u32, low: u32) -> FILETIME {
        FILETIME {
            dwHighDateTime: high,
            dwLowDateTime: low,
        }
    }

    #[test]
    fn parent_can_start_before_or_at_the_same_time_as_the_helper() {
        let ours = time(2, 0);
        assert!(parent_identity(7, time(1, u32::MAX), ours).is_some());
        assert!(parent_identity(7, ours, ours).is_some());
        assert!(parent_identity(7, time(2, 1), ours).is_none());
    }

    #[test]
    fn restart_manager_must_agree_on_the_entire_creation_time() {
        let parent = parent_identity(7, time(2, 3), time(2, 4)).unwrap();
        let holder = |pid, start| RM_PROCESS_INFO {
            Process: RM_UNIQUE_PROCESS {
                dwProcessId: pid,
                ProcessStartTime: start,
            },
            ..Default::default()
        };
        let same = holder(7, time(2, 3));
        assert!(!is_holder(parent, &[holder(8, time(1, 1))]).unwrap());
        assert!(is_holder(parent, &[same]).unwrap());
        for start in [time(1, 3), time(2, 4)] {
            assert!(is_holder(parent, &[same, holder(7, start)]).is_err());
        }
    }

    #[test]
    fn a_process_handle_is_still_valid_after_exit_but_no_longer_alive() {
        let exe = env::current_exe().unwrap();
        let mut child = Command::new(&exe)
            .arg("--list")
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(child.wait().unwrap().success());
        let codex = Codex {
            process: RM_UNIQUE_PROCESS {
                dwProcessId: child.id(),
                ProcessStartTime: created(HANDLE(child.as_raw_handle())).unwrap(),
            },
            handle: child.into(),
            exe,
        };
        // If spawned, the test harness rejects --thread before running tests.
        assert!(!queue(&codex, "test", STRINGS.get("queue.message")));
    }
}
