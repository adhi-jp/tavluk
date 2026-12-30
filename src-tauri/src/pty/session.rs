use super::{
    conpty::Console,
    process::Child,
    transport::{Key, Screen, Transport},
};
use crate::language::{Locale, Text, text};
use crate::{
    message::Message,
    messages::{DraftInput, Messages, RequestInput},
    osc::{Event, Scanner},
    settings::Settings,
    shell::{Launch, Profile, Shell},
    status::{Details, REPLY},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::{IO::CancelSynchronousIo, Threading::WaitForSingleObject},
};

const INPUT_LIMIT: usize = 1024 * 1024;
const READ_SIZE: usize = 64 * 1024;
const GRACE: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(10);

// Moving over the terminal on the way to a reply card must not revoke it.
// Recognize only complete passive xterm reports. A click or any other input
// in the same chunk can still cancel an outstanding decision.
fn passive_reports(bytes: &[u8]) -> bool {
    terminal_reports(bytes, false)
}

fn terminal_reports(mut bytes: &[u8], include_selection: bool) -> bool {
    while !bytes.is_empty() {
        if let Some(rest) = bytes
            .strip_prefix(b"\x1b[I")
            .or_else(|| bytes.strip_prefix(b"\x1b[O"))
        {
            bytes = rest;
            continue;
        }
        let Some(mouse) = bytes.strip_prefix(b"\x1b[<") else {
            return false;
        };
        let Some(end) = mouse
            .iter()
            .position(|&b| b == b'M' || (include_selection && b == b'm'))
        else {
            return false;
        };
        let (report, rest) = (&mouse[..end], &mouse[end + 1..]);
        let mut fields = report.split(|&b| b == b';');
        let mut number = || {
            let digits = fields.next()?;
            if digits.is_empty() || digits.len() > 6 || !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            std::str::from_utf8(digits).ok()?.parse::<u32>().ok()
        };
        let (Some(code), Some(x), Some(y)) = (number(), number(), number()) else {
            return false;
        };
        // Ignore the Shift, Meta and Ctrl modifier bits. Drag, button
        // presses and button-up reports are intentionally not passive.
        let valid_code = if include_selection {
            u8::try_from(code).is_ok()
        } else {
            matches!(code & !28, 35 | 64 | 65)
        };
        if !valid_code || x == 0 || y == 0 || fields.next().is_some() {
            return false;
        }
        bytes = rest;
    }
    true
}

fn request_key(data: &[u8], bracketed_paste: bool) -> RequestInput {
    if bracketed_paste {
        return RequestInput::Paste;
    }
    match data {
        // Arrow keys and bracketed pastes also start with ESC.
        b"\x1b" | b"\x03" => RequestInput::Interrupt,
        _ if data.contains(&b'\t') => RequestInput::MayQueue,
        _ if data.iter().any(|b| matches!(b, 3 | 4 | 27 | b'/')) => RequestInput::MaySwitch,
        _ => RequestInput::Key,
    }
}

fn draft_input(
    data: &[u8],
    reply: bool,
    within_paste: bool,
    explicit_enter: bool,
    accepted: bool,
) -> Option<DraftInput> {
    if reply || data.is_empty() || (!within_paste && terminal_reports(data, true)) {
        return None;
    }
    if explicit_enter
        && !within_paste
        && let Some(prefix) = data.strip_suffix(b"\r")
        && prefix.iter().all(|&b| b >= 0x20 && b != 0x7f)
    {
        return Some(match (accepted, prefix.is_empty()) {
            (true, true) => DraftInput::AcceptedEnter,
            (true, false) => DraftInput::AcceptedEditEnter,
            (false, true) => DraftInput::Enter,
            (false, false) => DraftInput::Edit,
        });
    }
    Some(DraftInput::Edit)
}

fn submitted_input(bytes: &[u8], bracketed_paste: bool) -> Option<(RequestInput, bool)> {
    let newline = bytes.iter().position(|&b| matches!(b, b'\r' | b'\n'));
    let has_return = newline.is_some_and(|i| bytes[i..].contains(&b'\r'));
    let input = if bracketed_paste && (newline.is_some() || bytes.contains(&b'\t')) {
        RequestInput::BracketedPaste
    } else {
        let newline = newline?;
        if !has_return {
            if bytes[newline + 1..].contains(&b'\n') {
                RequestInput::RepeatedLineFeed
            } else {
                RequestInput::LineFeed
            }
        } else if newline + 1 == bytes.len() {
            RequestInput::Enter
        } else {
            RequestInput::NonFinalEnter
        }
    };
    Some((input, has_return))
}

#[derive(Default)]
struct Pending {
    bytes: usize,
    remaining: usize,
    deferred: VecDeque<Vec<u8>>,
    queue: VecDeque<Vec<u8>>,
    stopped: bool,
}

#[derive(Default)]
struct Input {
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl Input {
    fn push(&self, bytes: Vec<u8>, reply: bool) -> Result<bool, String> {
        self.chunk(bytes, reply, 0, false, false, |_, _| {})
    }

    fn chunk(
        &self,
        bytes: Vec<u8>,
        reply: bool,
        remaining: usize,
        bracketed_paste: bool,
        explicit_enter: bool,
        observe: impl FnOnce(Option<DraftInput>, Option<(RequestInput, bool)>),
    ) -> Result<bool, String> {
        let mut pending = self.pending.lock().unwrap();
        if pending.stopped {
            if !reply {
                observe(None, None);
            }
            return Err(Text::TerminalExited.get().into());
        }
        // The page holds the unsent tail of a paste. Reserve its position before
        // accepting native replies so they can never land inside the paste.
        let total = pending.bytes + bytes.len();
        // Reserve one support reply beyond the normal limit. It must precede
        // xterm's replies, but must never split a paste or block its tail.
        if reply
            && total.saturating_add(pending.remaining) > INPUT_LIMIT
            && (bytes != REPLY
                || total > INPUT_LIMIT + REPLY.len()
                || (pending.remaining > 0 && !pending.deferred.is_empty()))
        {
            return Ok(true);
        }
        let accepted = reply
            || total <= INPUT_LIMIT
            || (pending.remaining > 0
                && pending.deferred.front().is_some_and(|b| b == REPLY)
                && total <= INPUT_LIMIT + REPLY.len());
        if !reply {
            let within_paste = bracketed_paste || remaining > 0 || pending.remaining > 0;
            let draft = draft_input(&bytes, reply, within_paste, explicit_enter, accepted);
            let submitted = accepted
                .then(|| submitted_input(&bytes, bracketed_paste))
                .flatten();
            // Decide before the writer can see these bytes, including keys
            // the page must send again after the queue has drained.
            observe(draft, submitted);
        }
        if !accepted {
            return Ok(false);
        }
        pending.bytes = total;
        if reply && pending.remaining > 0 {
            pending.deferred.push_back(bytes);
        } else {
            pending.queue.push_back(bytes);
            pending.remaining = remaining;
            if remaining == 0 {
                pending.flush_replies();
            }
            self.ready.notify_one();
        }
        Ok(true)
    }

    fn run(&self, mut file: File) {
        loop {
            let mut pending = self.pending.lock().unwrap();
            while !pending.stopped && pending.queue.is_empty() {
                pending = self.ready.wait(pending).unwrap();
            }
            if pending.stopped {
                return;
            }
            let data = pending.queue.pop_front().unwrap();
            drop(pending);
            if file.write_all(&data).is_err() {
                self.stop();
                return;
            }
            self.pending.lock().unwrap().bytes -= data.len();
        }
    }

    fn stop(&self) {
        let mut pending = self.pending.lock().unwrap();
        pending.stopped = true;
        pending.queue.clear();
        pending.deferred.clear();
        self.ready.notify_all();
    }
}

impl Pending {
    fn flush_replies(&mut self) {
        self.remaining = 0;
        self.queue.append(&mut self.deferred);
    }
}

struct Mailbox {
    key: Key,
    service: Arc<Messages>,
}

impl Drop for Mailbox {
    fn drop(&mut self) {
        self.service.close(self.key);
    }
}

struct Control {
    key: Key,
    console: Mutex<Option<Console>>,
    input: Input,
    scanner: Mutex<Scanner>,
    mailbox: Mutex<Option<Mailbox>>,
    transport: Arc<Transport>,
    closing: AtomicBool,
}

fn cancel<T>(thread: &JoinHandle<T>) {
    // The JoinHandle keeps this exact worker's thread handle alive.
    unsafe {
        let _ = CancelSynchronousIo(HANDLE(thread.as_raw_handle()));
    }
}

impl Control {
    fn read(&self, mut file: File) -> Option<Details> {
        let mut buffer = vec![0; READ_SIZE];
        while let Ok(n) = file.read(&mut buffer) {
            if n == 0 {
                break;
            }
            if self.closing.load(Ordering::Acquire) {
                continue;
            }
            let mut events = vec![];
            let mailbox = self.mailbox.lock().unwrap();
            let messages = mailbox.as_ref().map(|m| &m.service);
            self.scanner.lock().unwrap().feed(
                &buffer[..n],
                || {
                    let _ = self.input.push(REPLY.to_vec(), true);
                },
                |state| {
                    if let Some(messages) = messages {
                        messages.report(self.key, state);
                    }
                },
                |offset, e| {
                    if let Some(messages) = messages {
                        match &e {
                            Event::Prompt(mark @ ('A' | 'D')) => {
                                messages.shell_prompt(self.key, *mark == 'A');
                            }
                            Event::Prompt('C') => messages.shell_command(self.key),
                            Event::Cwd(folder) => messages.folder(self.key, folder.clone()),
                            _ => {}
                        }
                    }
                    events.push((offset, e));
                },
            );
            drop(mailbox);
            self.transport.publish(self.key, &buffer[..n], events);
        }
        self.mailbox.lock().unwrap().take();
        self.scanner.lock().unwrap().exit()
    }

    fn close(&self) {
        self.input.stop();
        self.closing.store(true, Ordering::Release);
        self.mailbox.lock().unwrap().take();
        self.transport.discard(self.key);
    }

    fn close_console(&self) {
        let console = self.console.lock().unwrap().take();
        drop(console);
    }

    fn run(self: Arc<Self>, child: Arc<Child>, reader: File, writer: File) -> Result<(), String> {
        let output = self.clone();
        let read = thread::spawn(move || output.read(reader));
        let input = self.clone();
        let write = thread::spawn(move || input.input.run(writer));
        let exited = |ms| {
            // The supervisor owns the process handle throughout the wait.
            unsafe { WaitForSingleObject(HANDLE(child.root.as_raw_handle()), ms) == WAIT_OBJECT_0 }
        };
        let closing = || self.closing.load(Ordering::Acquire);
        while !closing() && !exited(TICK.as_millis() as u32) {}
        let mut deadline = Instant::now() + GRACE;
        let mut closed = false;
        loop {
            if closing() && !closed {
                cancel(&write);
                let start = Instant::now();
                child.hide_error_boxes();
                // The programs keep the whole time for their own clean-up.
                deadline += start.elapsed();
                self.close_console();
                closed = true;
            }
            if (exited(0) && read.is_finished()) || Instant::now() >= deadline {
                break;
            }
            thread::sleep(TICK);
        }
        let cleanup = child
            .finish_job()
            .map_err(|e| text::terminal_process_close(Locale::current(), e));
        self.input.stop();
        self.close_console();
        // Cancellation can race the worker entering WriteFile. Repeat until it returns.
        while !write.is_finished() {
            cancel(&write);
            thread::sleep(TICK);
        }
        write.join().map_err(|_| Text::TerminalWriteFailed.get())?;
        // A normal exit can still be waiting for the page to acknowledge the tail.
        while !read.is_finished() {
            if closing() && Instant::now() >= deadline {
                cancel(&read);
            }
            thread::sleep(TICK);
        }
        let state = read.join().map_err(|_| Text::TerminalReadFailed.get())?;
        let mut code = 0;
        // The root handle remains ours until the supervisor returns.
        unsafe {
            let _ = windows::Win32::System::Threading::GetExitCodeProcess(
                HANDLE(child.root.as_raw_handle()),
                &mut code,
            );
        }
        self.transport.exit(self.key, state, code);
        cleanup
    }
}

struct Session {
    shell: Shell,
    distro: Option<String>,
    last_input: Option<(u32, u64)>,
    control: Arc<Control>,
    child: Weak<Child>,
    worker: JoinHandle<Result<(), String>>,
}

impl Session {
    fn join(self) -> Result<(), String> {
        self.worker
            .join()
            .map_err(|_| Text::TerminalCloseFailed.get())?
    }
}

pub(crate) fn bind_distribution(
    profile: &mut Profile,
    default: impl FnOnce() -> Option<String>,
) -> Option<String> {
    // Bind the default at launch so a later change cannot redirect this tab.
    if profile.shell == "wsl"
        && let Some(name) = default()
    {
        profile.shell = format!("wsl:{name}");
    }
    profile.shell.strip_prefix("wsl:").map(str::to_owned)
}

#[derive(Default)]
struct Registry {
    sessions: BTreeMap<u32, Session>,
    closing: usize,
    shutdown: bool,
}

#[derive(Serialize)]
pub struct Attached {
    pub epoch: u32,
    pub sessions: Vec<Existing>,
}

#[derive(Serialize)]
pub struct Existing {
    pub key: Key,
    pub shell: Shell,
    pub distro: Option<String>,
    #[serde(flatten)]
    pub screen: Screen,
}

pub struct Sessions {
    resources: PathBuf,
    inbox: Option<(String, PathBuf)>,
    messages: Option<Arc<Messages>>,
    pub transport: Arc<Transport>,
    registry: Mutex<Registry>,
    finished: Condvar,
}

impl Sessions {
    pub fn new(resources: PathBuf) -> Self {
        Self {
            resources,
            inbox: None,
            messages: None,
            transport: Arc::default(),
            registry: Mutex::default(),
            finished: Condvar::new(),
        }
    }

    pub fn with_messages(mut self, messages: Arc<Messages>) -> Self {
        self.messages = Some(messages);
        self
    }

    pub fn with_notifications(mut self, bin: PathBuf) -> Arc<Self> {
        Arc::new_cyclic(|app| {
            self.inbox = crate::inbox::start(app.clone()).map(|name| (name, bin));
            self
        })
    }

    pub fn notification_env(&self, key: Key) -> Option<(String, &Path)> {
        let (pipe, bin) = self.inbox.as_ref()?;
        Some((format!("{},{},{}", key.id, key.generation, pipe), bin))
    }

    pub(crate) fn deliver(&self, key: Key, message: Message) -> bool {
        // A newly spawned shell can send before register has added its lane.
        let registry = self.registry.lock().unwrap();
        registry
            .sessions
            .get(&key.id)
            .is_some_and(|s| s.control.key == key)
            && self.transport.event(key, Event::Notice(message))
    }

    pub fn attach(&self) -> Attached {
        let registry = self.registry.lock().unwrap();
        let (epoch, mut screens) = self.transport.attach();
        for session in registry.sessions.values() {
            let input = &session.control.input;
            input.pending.lock().unwrap().flush_replies();
            input.ready.notify_one();
        }
        let sessions = registry
            .sessions
            .values()
            .map(|s| Existing {
                key: s.control.key,
                shell: s.shell,
                distro: s.distro.clone(),
                screen: screens.remove(&s.control.key.id).unwrap(),
            })
            .collect();
        Attached { epoch, sessions }
    }

    pub fn start_profile(
        &self,
        epoch: u32,
        key: Key,
        mut profile: Profile,
        size: (i16, i16),
        settings: &Settings,
    ) -> Result<Option<String>, String> {
        let distro = bind_distribution(&mut profile, crate::shell::default_distribution);
        let (shell, mut launch) = profile.launch(&self.resources, key.id)?;
        launch.agent_options(
            shell,
            settings.claude_scroll_speed,
            settings.codex_scroll_speed,
            settings.codex_link_paths,
            std::env::var_os(crate::shell::CLAUDE_SCROLL_SPEED),
        );
        self.register(
            epoch,
            key,
            (shell, distro.clone()),
            size,
            launch,
            settings.agent_text,
        )?;
        Ok(distro)
    }

    pub(crate) fn environment(
        &self,
        epoch: u32,
        key: Key,
        require_running: bool,
    ) -> Result<crate::paths::Environment, String> {
        use crate::paths::Environment;
        let registry = self.registry.lock().unwrap();
        self.control(&registry, epoch, key)?;
        let session = &registry.sessions[&key.id];
        if require_running && session.worker.is_finished() {
            return Err(Text::TerminalExited.get().into());
        }
        match session.shell {
            Shell::Wsl => session
                .distro
                .clone()
                .map(Environment::Wsl)
                .ok_or_else(|| Text::NeedWslDistribution.get().into()),
            _ => Ok(Environment::Windows),
        }
    }

    pub fn launch(
        &self,
        epoch: u32,
        key: Key,
        shell: Shell,
        size: (i16, i16),
        launch: Launch,
    ) -> Result<(), String> {
        self.register(epoch, key, (shell, None), size, launch, true)
    }

    fn register(
        &self,
        epoch: u32,
        key: Key,
        (shell, distro): (Shell, Option<String>),
        size: (i16, i16),
        mut launch: Launch,
        agent_text: bool,
    ) -> Result<(), String> {
        let mut registry = self.registry.lock().unwrap();
        self.transport.check(epoch)?;
        if registry.shutdown || registry.sessions.contains_key(&key.id) || key.generation != epoch {
            return Err(Text::TerminalStartFailed.get().into());
        }
        let (console, reader, writer) = Console::open(&self.resources, size.0, size.1)?;
        let mut mailbox = None;
        if let Some((address, bin)) = self.notification_env(key) {
            let mut access = crate::shell::AgentAccess::default();
            if let Some(service) = &self.messages {
                access.messages = service.open(key);
                access.early_messages = access.messages.is_some() && service.early_messages(&key);
                access.requests = service.request_address(key);
                if access.messages.is_some() || access.requests.is_some() {
                    mailbox = Some(Mailbox {
                        key,
                        service: service.clone(),
                    });
                }
            }
            launch.notifications(
                shell,
                address,
                bin,
                agent_text,
                access,
                std::env::var_os("CLAUDE_CODE_PLUGIN_DIRS"),
            );
        }
        let child =
            Child::spawn(&launch, console.handle).map_err(|e| format!("CreateProcessW: {e}"))?;
        if let Some(mailbox) = &mailbox {
            mailbox
                .service
                .request_shell(key, child.shell_id(), matches!(shell, Shell::Wsl));
        }
        if let Err(e) = console.release() {
            drop(mailbox);
            drop(registry);
            drop(console);
            let _ = child.finish_job();
            return Err(e);
        }
        let control = Arc::new(Control {
            key,
            console: Mutex::new(Some(console)),
            input: Input::default(),
            scanner: Mutex::default(),
            mailbox: Mutex::new(mailbox),
            transport: self.transport.clone(),
            closing: AtomicBool::new(false),
        });
        self.transport.add(key);
        let supervisor = control.clone();
        let child = Arc::new(child);
        let process = Arc::downgrade(&child);
        let worker = thread::spawn(move || supervisor.run(child, reader, writer));
        registry.sessions.insert(
            key.id,
            Session {
                shell,
                distro,
                last_input: None,
                control,
                child: process,
                worker,
            },
        );
        Ok(())
    }

    fn control(&self, registry: &Registry, epoch: u32, key: Key) -> Result<Arc<Control>, String> {
        self.transport.check(epoch)?;
        registry
            .sessions
            .get(&key.id)
            .filter(|s| s.control.key == key)
            .map(|s| s.control.clone())
            .ok_or_else(|| Text::TerminalMissing.get().into())
    }

    pub fn input(&self, epoch: u32, key: Key, data: Vec<u8>, reply: bool) -> Result<bool, String> {
        self.input_chunk(epoch, key, data, reply, 0, (false, false, None))
    }

    pub fn input_chunk(
        &self,
        epoch: u32,
        key: Key,
        data: Vec<u8>,
        reply: bool,
        remaining: usize,
        flags: (bool, bool, Option<u64>),
    ) -> Result<bool, String> {
        let mut registry = self.registry.lock().unwrap();
        let control = self.control(&registry, epoch, key)?;
        let (bracketed_paste, explicit_enter, serial) = flags;
        // Each tab sends one input at a time. A transport retry carries the
        // original serial, even if the writer has already drained the bytes.
        let last = &mut registry.sessions.get_mut(&key.id).unwrap().last_input;
        if let (Some(serial), Some((page, accepted))) = (serial, *last)
            && page == epoch
            && serial <= accepted
        {
            return Ok(true);
        }
        let request = (!reply && !data.is_empty() && !passive_reports(&data))
            .then(|| request_key(&data, bracketed_paste));
        let accepted = control.input.chunk(
            data,
            reply,
            remaining,
            bracketed_paste,
            explicit_enter,
            |draft, submitted| {
                if let Some(messages) = &self.messages {
                    let counted_return = submitted.is_some_and(|(_, cr)| cr);
                    if draft.is_some() || counted_return {
                        messages.terminal_input(key, draft, counted_return);
                    }
                    // Reject approvals conservatively even if a switch is
                    // going to be retried.
                    if let Some(kind) = request {
                        messages.request_input(key, kind);
                    }
                    if let Some((kind, _)) = submitted {
                        messages.request_input(key, kind);
                    }
                }
            },
        )?;
        if accepted && let Some(serial) = serial {
            *last = Some((epoch, serial));
        }
        Ok(accepted)
    }

    pub fn resize(&self, epoch: u32, key: Key, cols: i16, rows: i16) -> Result<(), String> {
        let control = self.control(&self.registry.lock().unwrap(), epoch, key)?;
        if let Some(console) = control.console.lock().unwrap().as_ref() {
            console.resize(cols, rows)?;
        }
        Ok(())
    }

    pub fn has_work(&self, epoch: u32, key: Key) -> Result<bool, String> {
        let registry = self.registry.lock().unwrap();
        let control = self.control(&registry, epoch, key)?;
        let session = &registry.sessions[&key.id];
        if matches!(session.shell, Shell::Wsl) {
            return Ok(control.scanner.lock().unwrap().jobs);
        }
        let child = session.child.upgrade();
        drop(registry);
        match child {
            Some(child) => child.has_work().map_err(|e| e.to_string()),
            None => Ok(false),
        }
    }

    pub fn close(&self, epoch: u32, key: Key) -> Result<(), String> {
        let session = {
            let mut registry = self.registry.lock().unwrap();
            self.transport.check(epoch)?;
            let Some(session) = registry.sessions.get(&key.id) else {
                // The start may have failed or a previous close may have lost its reply.
                return Ok(());
            };
            if session.control.key != key {
                return Err(Text::TerminalMissing.get().into());
            }
            session.control.close();
            registry.closing += 1;
            registry.sessions.remove(&key.id).unwrap()
        };
        let result = session.join();
        self.registry.lock().unwrap().closing -= 1;
        self.finished.notify_all();
        result
    }

    pub fn shutdown(&self) -> Result<(), String> {
        let sessions = {
            let mut registry = self.registry.lock().unwrap();
            registry.shutdown = true;
            self.transport.detach();
            std::mem::take(&mut registry.sessions)
        };
        for session in sessions.values() {
            session.control.close();
        }
        let mut result = Ok(());
        for session in sessions.into_values() {
            result = result.and(session.join());
        }
        let registry = self.registry.lock().unwrap();
        drop(
            self.finished
                .wait_while(registry, |r| r.closing != 0)
                .unwrap(),
        );
        result
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Environment;

    fn running_wsl() -> (Sessions, u32, Key, std::sync::mpsc::Sender<()>) {
        let app = Sessions::new(PathBuf::new());
        let epoch = app.attach().epoch;
        let key = Key {
            id: 1,
            generation: epoch,
        };
        let mut profile = Profile {
            shell: "wsl".into(),
            directory: "~".into(),
        };
        let distro = bind_distribution(&mut profile, || Some("First".into()));
        assert_eq!(profile.shell, "wsl:First");
        let (shell, launch) = profile.launch(&app.resources, key.id).unwrap();
        assert!(launch.command.contains(" -d First "));
        let (finish, wait) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let _ = wait.recv_timeout(Duration::from_secs(5));
            Ok(())
        });
        let control = Arc::new(Control {
            key,
            console: Mutex::new(None),
            input: Input::default(),
            scanner: Mutex::default(),
            mailbox: Mutex::default(),
            transport: app.transport.clone(),
            closing: AtomicBool::new(false),
        });
        app.transport.add(key);
        control.scanner.lock().unwrap().feed(
            b"\x1b]133;A;jobs=1\x07",
            || panic!(),
            |_| {},
            |_, _| {},
        );
        app.registry.lock().unwrap().sessions.insert(
            key.id,
            Session {
                shell,
                distro,
                last_input: None,
                control,
                child: Weak::new(),
                worker,
            },
        );
        (app, epoch, key, finish)
    }

    #[test]
    fn replayed_input_is_accepted_once_per_session_and_page() {
        let (app, epoch, key, finish) = running_wsl();
        let control = app
            .control(&app.registry.lock().unwrap(), epoch, key)
            .unwrap();
        let send = |epoch, key, serial, bytes: &[u8], remaining| {
            app.input_chunk(
                epoch,
                key,
                bytes.to_vec(),
                false,
                remaining,
                (false, false, Some(serial)),
            )
        };
        let drain = || {
            let mut pending = control.input.pending.lock().unwrap();
            pending.bytes = 0;
            pending.queue.drain(..).flatten().collect::<Vec<_>>()
        };
        for serial in [1, 1, 2, 2] {
            assert!(send(epoch, key, serial, b"x", 0).unwrap());
        }
        let full = vec![0; INPUT_LIMIT];
        assert!(!send(epoch, key, 3, &full, 0).unwrap());
        assert_eq!(drain(), b"xx");
        assert!(send(epoch, key, 3, &full, 0).unwrap());
        assert!(send(epoch, key, 3, &full, 0).unwrap());
        assert_eq!(drain().len(), INPUT_LIMIT);
        for (serial, part, remaining) in [(4, b"a", 1), (5, b"b", 0)] {
            for _ in 0..2 {
                assert!(send(epoch, key, serial, part, remaining).unwrap());
            }
        }
        let next = app.attach().epoch;
        assert!(send(epoch, key, 5, b"b", 0).is_err());
        let stale = Key {
            generation: key.generation + 1,
            ..key
        };
        assert!(send(next, stale, 1, b"x", 0).is_err());
        assert!(send(next, key, 1, b"x", 0).unwrap());
        assert_eq!(drain(), b"abx");
        assert!(send(next, key, 1, b"x", 0).unwrap());
        assert!(drain().is_empty());
        finish.send(()).unwrap();
        app.close(next, key).unwrap();
    }

    #[test]
    fn wsl_jobs_survive_reload_and_the_distribution_survives_exit_for_images_only() {
        let (app, epoch, key, finish) = running_wsl();
        assert!(app.has_work(epoch, key).unwrap());
        let attached = app.attach();
        assert_eq!(attached.sessions[0].distro.as_deref(), Some("First"));
        let epoch = attached.epoch;
        assert!(app.has_work(epoch, key).unwrap());
        let expected = Environment::Wsl("First".into());
        assert_eq!(app.environment(epoch, key, true).unwrap(), expected);
        assert_eq!(app.environment(epoch, key, false).unwrap(), expected);
        finish.send(()).unwrap();
        while !app.registry.lock().unwrap().sessions[&key.id]
            .worker
            .is_finished()
        {
            thread::yield_now();
        }
        assert!(app.environment(epoch, key, true).is_err());
        assert_eq!(app.environment(epoch, key, false).unwrap(), expected);
        app.close(epoch, key).unwrap();
        assert!(app.environment(epoch, key, false).is_err());
    }

    #[test]
    fn named_and_windows_sessions_do_not_query_the_default() {
        for (shell, expected) in [("wsl:Named", Some("Named")), ("powershell", None)] {
            let mut profile = Profile {
                shell: shell.into(),
                directory: "~".into(),
            };
            assert_eq!(
                bind_distribution(&mut profile, || panic!()).as_deref(),
                expected
            );
        }
    }

    #[test]
    fn closing_an_absent_session_is_safe_only_in_the_current_epoch() {
        let app = Sessions::new(PathBuf::new());
        let epoch = app.attach().epoch;
        let key = Key {
            id: 1,
            generation: epoch,
        };
        app.close(epoch, key).unwrap();
        app.attach();
        assert!(app.close(epoch, key).is_err());
    }

    #[test]
    fn focus_hover_and_wheels_do_not_cancel_a_pending_reply_but_mixed_input_does() {
        for input in [
            b"\x1b[O\x1b[I".as_slice(),
            b"\x1b[<35;12;12M",
            b"\x1b[<64;11;4M\x1b[<65;2;3M",
            b"\x1b[<51;1;2M",
        ] {
            assert!(passive_reports(input));
            assert!(!passive_reports(&[input, b"\x1b"].concat()));
            assert!(!passive_reports(&[b"\r".as_slice(), input].concat()));
        }
        for input in [
            b"\x1b[<0;12;3M".as_slice(),
            b"\x1b[<32;1;1M",
            b"\x1b[<32;1;1m",
            b"\x1b[<35;1;1",
            b"\x1b[<35;0;1M",
            b"\x1b[<35;1;1;3M",
            b"\x1b[200~/new",
            b"\x1b[A",
        ] {
            assert!(!passive_reports(input));
        }
    }

    #[test]
    fn codex_draft_only_an_explicit_final_return_can_submit() {
        use crate::messages::DraftInput::{AcceptedEditEnter, AcceptedEnter, Edit, Enter};

        assert_eq!(draft_input(b"\r", false, false, true, false), Some(Enter));
        assert_eq!(
            draft_input(b"\r", false, false, true, true),
            Some(AcceptedEnter)
        );
        assert_eq!(
            draft_input(b"xy\r", false, false, true, true),
            Some(AcceptedEditEnter)
        );
        assert_eq!(
            draft_input(b"\xc3\xa9\r", false, false, true, true),
            Some(AcceptedEditEnter)
        );
        assert_eq!(draft_input(b"xy\r", false, false, true, false), Some(Edit));
        assert_eq!(draft_input(b"\r", false, false, false, true), Some(Edit));
        for data in [
            b"x".as_slice(),
            b"\r\r",
            b"x\ry",
            b"x\ry\r",
            b"x\x7f\r",
            b"x\0\r",
            b"\t\r",
            b"\n\r",
            b"\x1b\r",
            b"\x1b[13;2u",
            b"\x1b[200~\r\x1b[201~",
            b"\t",
            b"\n",
            b"\x1b",
            b"\x1b[D",
        ] {
            assert_eq!(draft_input(data, false, false, true, true), Some(Edit));
        }
        assert_eq!(draft_input(b"\r", false, true, true, true), Some(Edit));
    }

    #[test]
    fn codex_draft_ignores_only_complete_passive_input() {
        use crate::messages::DraftInput::Edit;

        for data in [
            b"".as_slice(),
            b"\x1b[I\x1b[O",
            b"\x1b[<64;11;4M\x1b[<65;2;3M",
            b"\x1b[<0;12;3M\x1b[<0;12;3m",
            b"\x1b[<32;2;3M\x1b[<35;2;3M",
        ] {
            assert_eq!(draft_input(data, false, false, false, true), None);
        }
        assert_eq!(draft_input(b"\r", true, false, true, true), None);
        assert_eq!(draft_input(REPLY, true, false, false, true), None);
        for data in [
            b"\x1b[<0;12;3".as_slice(),
            b"\x1b[<0;12;3Mx",
            b"\x1b[I\r",
            b"\x1b[<0;12;0M",
            b"\x1b[<0;12;3;2m",
        ] {
            assert_eq!(draft_input(data, false, false, false, true), Some(Edit));
        }
        assert!(!passive_reports(b"\x1b[<0;12;3M\x1b[<0;12;3m"));
    }

    #[test]
    fn codex_draft_input_is_observed_before_the_queue_can_accept_it() {
        use crate::messages::DraftInput::{AcceptedEnter, Edit, Enter};

        let input = Input::default();
        assert!(input.push(vec![b'x'; INPUT_LIMIT], false).unwrap());
        let send = |data: &[u8], remaining, explicit_enter, draft, accepted| {
            assert_eq!(
                input
                    .chunk(
                        data.to_vec(),
                        false,
                        remaining,
                        false,
                        explicit_enter,
                        |observed, _| assert_eq!(observed, Some(draft)),
                    )
                    .unwrap(),
                accepted
            );
        };
        send(b"x", 0, false, Edit, false);
        send(b"\r", 0, true, Enter, false);
        send(b"x\r", 0, true, Edit, false);
        {
            let mut pending = input.pending.lock().unwrap();
            let drained = pending.queue.pop_front().unwrap();
            pending.bytes -= drained.len();
        }
        send(b"x\r", 1, true, Edit, true);
        send(b"\r", 0, true, Edit, true);
        send(b"\r", 0, true, AcceptedEnter, true);
    }

    #[test]
    fn codex_draft_stopped_writer_observes_only_request_cancellation() {
        let input = Input::default();
        input.stop();
        let mut observed = 0;
        assert!(
            input
                .chunk(b"x\r".to_vec(), false, 0, false, true, |draft, submit| {
                    assert!(draft.is_none());
                    assert!(submit.is_none());
                    observed += 1;
                })
                .is_err()
        );
        assert_eq!(observed, 1);
        assert!(
            input
                .chunk(b"\r".to_vec(), true, 0, false, false, |_, _| panic!())
                .is_err()
        );
    }

    #[test]
    fn only_a_dedicated_cancel_key_is_an_interrupt() {
        for data in [b"\x1b", b"\x03"] {
            assert!(request_key(data, false) == RequestInput::Interrupt);
        }
        for data in [b"\x1b[A".as_slice(), b"\x1b[200~", b"/resume", b"\x04"] {
            assert!(request_key(data, false) == RequestInput::MaySwitch);
        }
        assert!(request_key(b"\r", false) == RequestInput::Key);
    }

    #[test]
    fn tab_bytes_can_queue_a_prompt_even_in_mixed_input() {
        for data in [b"\t".as_slice(), b"abc\t", b"\x1b\t", b"\t\r"] {
            assert!(request_key(data, false) == RequestInput::MayQueue);
            assert!(request_key(data, true) == RequestInput::Paste);
        }
    }

    #[test]
    fn all_confirmed_paste_chunks_use_the_same_request_input() {
        for data in [
            b"\x1b[200~\r".as_slice(),
            b"x",
            b"x",
            b"\t/",
            b"\x03",
            b"\r\x1b[201~",
        ] {
            assert!(request_key(data, true) == RequestInput::Paste);
        }
        assert!(request_key(b"x", false) == RequestInput::Key);
        assert!(request_key(b"\t/", false) == RequestInput::MayQueue);
        assert!(request_key(b"/", false) == RequestInput::MaySwitch);
    }

    #[test]
    fn enter_is_counted_only_in_accepted_user_input() {
        let input = Input::default();
        let mut enters = Vec::new();
        let mut send = |bytes, reply| {
            input
                .chunk(bytes, reply, 0, false, false, |_, submit| {
                    enters.extend(submit)
                })
                .unwrap()
        };
        let multiline: String = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/unit-session/multi_line_user_input.json"
        )))
        .unwrap();
        assert!(send(multiline.into_bytes(), false));
        assert!(send(vec![b'x', b'\r', b'y', b'\r'], false));
        assert!(send(vec![b'x', b'\r'], false));
        assert!(send(b"\r\r".to_vec(), true));
        assert!(send(b"\n".to_vec(), false));
        assert!(!send(vec![b'\r'; INPUT_LIMIT], false));
        assert!(matches!(
            enters.as_slice(),
            [
                (RequestInput::NonFinalEnter, true),
                (RequestInput::NonFinalEnter, true),
                (RequestInput::Enter, true),
                (RequestInput::LineFeed, false),
            ]
        ));
    }

    #[test]
    fn accepted_input_preserves_line_feeds_for_submission_tracking() {
        let input = Input::default();
        let mut submits = Vec::new();
        for data in [b"\n".as_slice(), b"x/\t\n", b"x\ny\n", b"x/\t\n\r"] {
            assert!(
                input
                    .chunk(data.to_vec(), false, 0, false, false, |_, submit| submits
                        .extend(submit))
                    .unwrap()
            );
        }
        assert!(matches!(
            submits.as_slice(),
            [
                (RequestInput::LineFeed, false),
                (RequestInput::LineFeed, false),
                (RequestInput::RepeatedLineFeed, false),
                (RequestInput::NonFinalEnter, true),
            ]
        ));
    }

    #[test]
    fn framed_paste_chunks_do_not_submit_requests_but_still_count_returns() {
        let input = Input::default();
        let mut submits = Vec::new();
        let mut send = |bytes: &[u8], reply, remaining, paste| {
            input
                .chunk(
                    bytes.to_vec(),
                    reply,
                    remaining,
                    paste,
                    false,
                    |_, submit| submits.extend(submit),
                )
                .unwrap()
        };
        assert!(send(b"\x1b[200~\r", false, 8, true));
        assert!(send(b"\t", false, 7, true));
        assert!(send(b"\r\x1b[201~", false, 0, true));
        assert!(send(b"\x1b[200~\r\t\x1b[201~", true, 0, true));
        assert!(send(b"\x1b[200~\r\t\x1b[201~", false, 0, false));
        assert!(matches!(
            submits.as_slice(),
            [
                (RequestInput::BracketedPaste, true),
                (RequestInput::BracketedPaste, false),
                (RequestInput::BracketedPaste, true),
                (RequestInput::NonFinalEnter, true),
            ]
        ));
    }

    #[test]
    fn status_support_precedes_page_replies_even_during_a_large_paste() {
        let input = Input::default();
        let tail = 64 * 1024;
        assert!(
            input
                .chunk(
                    vec![1; INPUT_LIMIT - tail],
                    false,
                    tail,
                    false,
                    false,
                    |_, _| {}
                )
                .unwrap()
        );
        assert!(input.push(REPLY.to_vec(), true).unwrap());
        assert!(
            input
                .chunk(vec![2; tail], false, 0, false, false, |_, _| {})
                .unwrap()
        );
        // The writer has now drained the first chunk.
        let mut pending = input.pending.lock().unwrap();
        let sent = pending.queue.pop_front().unwrap();
        pending.bytes -= sent.len();
        drop(pending);
        assert!(input.push(vec![3], true).unwrap());
        assert_eq!(
            input.pending.lock().unwrap().queue,
            [vec![2; tail], REPLY.to_vec(), vec![3]]
        );
    }

    #[test]
    fn replies_follow_the_entire_paste_and_share_its_limit() {
        let input = Input::default();
        assert!(
            input
                .chunk(vec![1], false, INPUT_LIMIT, false, false, |_, submit| {
                    assert!(submit.is_none())
                })
                .unwrap()
        );
        assert!(input.push(vec![2], true).unwrap());
        assert!(
            input
                .chunk(vec![3], false, 1, false, false, |_, submit| {
                    assert!(submit.is_none())
                })
                .unwrap()
        );
        assert!(input.push(vec![4], true).unwrap());
        assert!(
            input
                .chunk(vec![5], false, 0, false, false, |_, submit| {
                    assert!(submit.is_none())
                })
                .unwrap()
        );
        assert_eq!(
            input.pending.lock().unwrap().queue,
            [vec![1], vec![3], vec![5], vec![4]]
        );
    }
    #[test]
    fn full_input_refuses_typing_and_drops_excess_replies() {
        let input = Input::default();
        assert!(input.push(vec![1; INPUT_LIMIT - 1], false).unwrap());
        assert!(input.push(vec![2], true).unwrap());
        assert!(!input.push(vec![3], false).unwrap());
        assert!(input.push(vec![4], true).unwrap());
        assert_eq!(input.pending.lock().unwrap().queue.len(), 2);
        input.stop();
        assert!(input.push(vec![5], false).is_err());
    }
}
