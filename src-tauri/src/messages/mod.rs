mod access;
mod desk;
mod early;
mod questions;
mod requests;

pub(crate) use access::ReviewOutcome;
pub(crate) use desk::DraftInput;
pub(crate) use questions::{Answer, Card};
pub(crate) use requests::{Event as RequestEvent, RequestInput};

pub use desk::{Place, RetainedIds, Setting};

use crate::profiling::{PROFILER, Stage};
use crate::{
    language::{AgentText, Locale, LocalizedText, fixed::desk as wording},
    pty::transport::Key,
    settings::Watcher,
    status::State,
};
use desk::{
    Caller, Desk, Kind, PageLetter, Priority, PriorityUse, Reply, Source, Stamp, Target, Tool, Wake,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{ERROR_BROKEN_PIPE, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HANDLE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::{
            IO::CancelSynchronousIo,
            Pipes::*,
            SystemInformation::{GetLocalTime, GetSystemTime},
        },
    },
    core::{GUID, HSTRING},
};

const LIMIT: usize = 64 * 1024;
const BUFFER: u32 = 256 * 1024;
const SWEEP: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_millis(10);
const EVENT: Duration = Duration::from_millis(100);
const INVALID: &str = wording::INVALID_TOOL;
const REVISE: &str = "revise_tab_message";
const SEND: &str = "send_tab_message";

fn stamp() -> Stamp {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let local = unsafe { GetLocalTime() };
    Stamp {
        millis,
        clock: format!("{:02}:{:02}", local.wHour, local.wMinute),
    }
}

#[cfg_attr(test, derive(Default))]
struct Room {
    desk: Desk,
    signals: early::Signals,
    wakes: Vec<Wake>,
    /// The link of each connected program, by its process id.
    links: BTreeMap<u32, u64>,
    pipes: BTreeMap<u64, Weak<File>>,
    on: bool,
    auto_send: bool,
    dirty: bool,
}

impl Room {
    fn new(desk: Desk) -> Self {
        Self {
            desk,
            signals: early::Signals::default(),
            wakes: Vec::new(),
            links: BTreeMap::new(),
            pipes: BTreeMap::new(),
            on: false,
            auto_send: false,
            dirty: false,
        }
    }

    fn collect(&mut self, now: Instant) {
        self.wakes
            .extend(self.desk.calls(now, |t| matches!(t, Target::Link(_))));
        self.dirty |= self.desk.take_changed();
    }

    fn wake(&mut self, target: Target, now: Instant) -> Option<Wake> {
        match target {
            // Skip the full scan for idle hooks. Only calls can authorize a wake.
            Target::Hook(id) if !self.desk.may_wake_hook(id, now) => None,
            // Unlike Codex, a hook has no later "go" check. Decide only
            // when its pipe is ready, after any interruption or manual read.
            Target::Hook(_) => self.desk.calls(now, |t| t == target).pop(),
            Target::Link(_) => self.take(target),
        }
    }

    fn take(&mut self, target: Target) -> Option<Wake> {
        let i = self.wakes.iter().position(|wake| wake.target == target)?;
        Some(self.wakes.remove(i))
    }

    fn link_pipes(&self, ids: &[u64]) -> Vec<(u64, Arc<File>)> {
        ids.iter()
            .filter_map(|&id| Some((id, self.pipes.get(&id)?.upgrade()?)))
            .collect()
    }

    fn disconnect(&mut self, target: Target, now: Instant) {
        while let Some(wake) = self.take(target) {
            self.desk.unwritten(wake.id, now);
        }
        match target {
            Target::Link(id) => {
                self.pipes.remove(&id);
                self.links.retain(|_, link| *link != id);
                self.desk.unlink(id, now);
            }
            Target::Hook(id) => self.desk.gone(id, now),
        }
    }
}

struct Service {
    requests: requests::Requests,
    room: Mutex<Room>,
    ready: Condvar,
    stopping: AtomicBool,
    messages_enabled: AtomicBool,
    reader: Mutex<Watcher>,
    places: Box<dyn Fn() -> BTreeMap<u32, Place> + Send + Sync>,
}

pub struct Messages {
    name: String,
    service: Arc<Service>,
    listener: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default, Serialize)]
pub struct Page {
    on: bool,
    list: Vec<PageLetter>,
}

impl Messages {
    pub fn start(
        dir: &Path,
        places: impl Fn() -> BTreeMap<u32, Place> + Send + Sync + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> io::Result<Arc<Self>> {
        let name = format!(
            r"\\.\pipe\tavluk-agents-{}-{:?}",
            std::process::id(),
            GUID::new().map_err(io::Error::other)?
        );
        let wide = HSTRING::from(&name);
        let pipe = instance(&wide, true)?;
        // The public id suffix is independent of both the pipe and tab credentials.
        let run = GUID::new().map_err(io::Error::other)?.to_u128() as u64;
        let service = Arc::new(Service::new(dir, places, Desk::new(run)));
        let server = service.clone();
        let listener = thread::Builder::new().spawn(move || {
            thread::scope(|scope| {
                let service = &*server;
                scope.spawn(move || service.watch(changed));
                service.listen(wide, pipe, |pipe| {
                    let _ = thread::Builder::new().spawn_scoped(scope, move || service.serve(pipe));
                });
            });
        })?;
        Ok(Arc::new(Self {
            name,
            service,
            listener: Mutex::new(Some(listener)),
        }))
    }

    pub fn stop(&self) {
        let until = Instant::now() + Duration::from_millis(950);
        self.service.stopping.store(true, Ordering::Release);
        let Some(listener) = self.listener.lock().unwrap().take() else {
            return;
        };
        // Cancellation can race the listener entering ConnectNamedPipe.
        while !listener.is_finished() && Instant::now() < until {
            self.service.ready.notify_all();
            unsafe {
                let _ = CancelSynchronousIo(HANDLE(listener.as_raw_handle()));
            }
            thread::sleep(TICK);
        }
        if listener.is_finished() {
            let _ = listener.join();
        }
    }

    pub fn page(&self) -> Value {
        serde_json::to_value(self.snapshot(&[])).expect(wording::HISTORY_SERIALIZABLE)
    }

    pub fn snapshot(&self, known: &[u64]) -> Page {
        let known = known.iter().copied().collect::<HashSet<_>>();
        let room = self.service.room.lock().unwrap();
        Page {
            on: room.on,
            list: room.desk.snapshot(&known),
        }
    }

    pub fn retained_ids(&self) -> RetainedIds {
        // Wait for any sweep that already took a snapshot of the layout.
        let _reader = self.service.reader.lock().unwrap();
        self.service.room.lock().unwrap().desk.retained_ids()
    }

    // A second save can remove the tab or move it back before the next sweep.
    // Serialize the in-memory update and its snapshot with all other sweeps.
    pub(crate) fn update_layout(
        &self,
        update: impl FnOnce() -> Result<(), LocalizedText>,
    ) -> Result<(), LocalizedText> {
        let service = &self.service;
        if service.stopped() || service.room.is_poisoned() {
            return update();
        }
        // A failed message service must not prevent saving the layout.
        let reader = service.reader.lock().ok();
        update()?;
        if let Some(mut reader) = reader
            && !service.stopped()
        {
            let _ = service.sweep_with(&mut reader);
        }
        Ok(())
    }

    pub fn open(&self, key: Key) -> Option<String> {
        let token = format!("{:032x}", GUID::new().ok()?.to_u128());
        // The user may have switched messages on just before this tab.
        self.service.sweep();
        self.service.change(|room, now| {
            if !room.on || self.service.stopped() {
                return None;
            }
            room.desk.open(key, token.clone(), now);
            room.signals.open(key);
            // The program in the tab gives its agent another text then.
            let asked = if room.auto_send { "" } else { ",asked" };
            Some(format!("{token},{}{asked}", self.name))
        })
    }

    pub(crate) fn early_messages(&self, key: &Key) -> bool {
        self.service.room.lock().unwrap().signals.active(key)
    }

    pub fn close(&self, key: Key) {
        self.service.requests.close(key);
        self.service.change(|room, now| {
            room.signals.close(&key);
            room.desk.close(&key, now);
        });
    }

    pub fn report(&self, key: Key, state: State) {
        self.service.requests.report(key, state);
        let t = unsafe { GetSystemTime() };
        let utc = [
            t.wYear,
            t.wMonth,
            t.wDay,
            t.wHour,
            t.wMinute,
            t.wSecond,
            t.wMilliseconds,
        ];
        self.service.change(|room, now| {
            let user_work = room.desk.report_at(&key, state, now, utc);
            room.signals.report(&key, state, user_work);
        });
    }

    pub fn prompt(&self, key: Key) {
        self.shell_prompt(key, false);
    }

    pub(crate) fn shell_prompt(&self, key: Key, at_prompt_start: bool) {
        self.service.requests.prompt(key, at_prompt_start);
        self.service.change(|room, now| {
            room.signals.report(&key, State::Shell, false);
            room.desk.prompt(&key, now);
        });
    }

    pub(crate) fn shell_command(&self, key: Key) {
        self.service.room.lock().unwrap().desk.shell_command(&key);
    }

    pub fn folder(&self, key: Key, folder: String) {
        self.service.room.lock().unwrap().desk.folder(&key, folder);
    }

    pub fn enter(&self, key: Key) {
        self.terminal_input(key, None, true);
    }

    pub(crate) fn terminal_input(&self, key: Key, draft: Option<DraftInput>, counted_return: bool) {
        if (draft.is_none() && !counted_return)
            || !self.service.messages_enabled.load(Ordering::Acquire)
        {
            return;
        }
        let mut room = self.service.room.lock().unwrap();
        if counted_return {
            room.desk.enter(&key);
        }
        if let Some(draft) = draft {
            room.signals.input(&key);
            if room.desk.draft_input(&key, draft) {
                room.collect(Instant::now());
                self.service.ready.notify_all();
            }
        }
    }

    pub(crate) fn start_requests(
        &self,
        layout: Arc<Mutex<crate::layout::Store>>,
        notify: impl Fn(RequestEvent) + Send + Sync + 'static,
    ) {
        let _ = self.service.requests.reviews.layout.set(layout);
        let _ = self.service.requests.notify.set(Box::new(notify));
    }

    pub(crate) fn request_address(&self, key: Key) -> Option<String> {
        if self.service.stopped() {
            return None;
        }
        self.service.requests.open(key, &self.name)
    }

    pub(crate) fn request_shell(&self, key: Key, pid: u32, wsl: bool) {
        self.service.requests.shell(key, pid, wsl);
    }

    pub(crate) fn request_input(&self, key: Key, input: RequestInput) {
        self.service.requests.input(key, input);
    }

    pub(crate) fn reviews(&self) -> Vec<Value> {
        self.service.requests.reviews.list()
    }

    pub(crate) fn decide(&self, id: &str, approve: bool) -> ReviewOutcome {
        if self.service.stopped() {
            return ReviewOutcome::Stale;
        }
        self.service.requests.reviews.decide(id, approve)
    }

    pub(crate) fn questions(&self) -> Vec<Card> {
        self.service.requests.questions.list(Instant::now())
    }

    pub(crate) fn waiting(&self, id: &str) -> bool {
        self.service.requests.questions.waiting(id, Instant::now())
    }

    pub(crate) fn reply(&self, id: &str, answer: Answer) -> &'static str {
        self.service.requests.submit(id, answer)
    }
}

impl Drop for Messages {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Service {
    fn new(
        dir: &Path,
        places: impl Fn() -> BTreeMap<u32, Place> + Send + Sync + 'static,
        desk: Desk,
    ) -> Self {
        let service = Self {
            requests: requests::Requests::new(dir),
            room: Mutex::new(Room::new(desk)),
            ready: Condvar::new(),
            stopping: AtomicBool::new(false),
            messages_enabled: AtomicBool::new(false),
            reader: Mutex::new(Watcher::reader(dir)),
            places: Box::new(places),
        };
        service.sweep();
        service
    }

    fn stopped(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    fn change<T>(&self, f: impl FnOnce(&mut Room, Instant) -> T) -> T {
        self.try_change(f).expect(wording::ROOM_POISONED)
    }

    fn try_change<T>(&self, f: impl FnOnce(&mut Room, Instant) -> T) -> Result<T, ()> {
        let mut room = self.room.lock().map_err(|_| ())?;
        let now = Instant::now();
        let result = f(&mut room, now);
        room.collect(now);
        self.ready.notify_all();
        Ok(result)
    }

    fn sweep(&self) {
        // Keep concurrent sweeps in order without holding the desk across the layout lock.
        let mut reader = self.reader.lock().unwrap();
        self.sweep_with(&mut reader).expect(wording::ROOM_POISONED);
    }

    fn sweep_with(&self, reader: &mut Watcher) -> Result<(), ()> {
        let setting = reader.messages();
        let (settings, replies, codex_questions) = reader.requests();
        self.requests.configure(settings, replies, codex_questions);
        let auto_send = reader.auto_send();
        let places = (self.places)();
        self.try_change(|room, now| {
            let on = setting != Setting::Off;
            let early = on && reader.early_messages();
            room.signals.configure(early);
            room.dirty |= room.on != on;
            room.on = on;
            room.auto_send = auto_send;
            room.desk.sweep(setting, places, now);
            self.messages_enabled.store(on, Ordering::Release);
        })
    }

    fn watch(&self, changed: impl Fn()) {
        let mut event = Instant::now();
        let mut sweep = event + SWEEP;
        while !self.stopped() {
            if Instant::now() >= sweep {
                self.sweep();
                self.requests.expire();
                sweep = Instant::now() + SWEEP;
            }
            let mut room = self.room.lock().unwrap();
            let now = Instant::now();
            if room.dirty && now >= event {
                room.dirty = false;
                drop(room);
                changed();
                event = Instant::now() + EVENT;
            } else {
                let next = if room.dirty { event.min(sweep) } else { sweep };
                drop(
                    self.ready
                        .wait_timeout(room, next.saturating_duration_since(now))
                        .unwrap(),
                );
            }
        }
    }
}

fn instance(name: &HSTRING, first: bool) -> io::Result<File> {
    let mut flags = PIPE_ACCESS_DUPLEX;
    if first {
        flags |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    unsafe {
        let pipe = CreateNamedPipeW(
            name,
            flags,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            None,
        );
        if pipe.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(pipe.0))
    }
}

fn available(pipe: &File) -> Option<usize> {
    peek(pipe).ok()
}

fn peek(pipe: &File) -> windows::core::Result<usize> {
    let mut bytes = 0;
    unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut bytes),
            None,
        )?;
    }
    Ok(bytes as usize)
}

fn closed_links(links: Vec<(u64, Arc<File>)>) -> Vec<u64> {
    links
        .into_iter()
        .filter_map(|(id, pipe)| {
            let error = peek(&pipe).err()?;
            (error.code() == ERROR_BROKEN_PIPE.to_hresult()
                || error.code() == ERROR_PIPE_NOT_CONNECTED.to_hresult())
            .then_some(id)
        })
        .collect()
}

fn client(pipe: &File) -> Option<u32> {
    let mut id = 0;
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut id) }.ok()?;
    Some(id)
}

fn write(pipe: &mut impl Write, value: Value) -> bool {
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    pipe.write_all(&bytes).is_ok()
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str, &'static str> {
    value[key].as_str().filter(|s| !s.is_empty()).ok_or(INVALID)
}

// A missing or unrecognized origin leaves the link available for manual tools.
fn codex_origin(request: &Value) -> Option<(&str, Option<bool>)> {
    let owner = request["owner"].as_str()?;
    if owner.len() > 128 || !owner.is_ascii() {
        return None;
    }
    if owner.starts_with("l:") && owner.len() > 2 {
        return Some((owner, Some(request["clear"].as_bool()?)));
    }
    let (pid, ticks) = owner.strip_prefix("w:")?.split_once(':')?;
    let pid = pid.parse::<u32>().ok()?;
    let ticks = ticks.parse::<u64>().ok()?;
    (request.get("clear").is_none() && pid != 0 && owner == format!("w:{pid}:{ticks}"))
        .then_some((owner, None))
}

impl Service {
    fn listen(&self, name: HSTRING, mut pipe: File, serve: impl Fn(File)) {
        while !self.stopped() {
            let connected = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
            // Keep the name occupied even while the previous client disconnects.
            let next = loop {
                if self.stopped() {
                    return;
                }
                if let Ok(next) = instance(&name, false) {
                    break next;
                }
                thread::sleep(TICK);
            };
            if connected.is_ok()
                || connected.is_err_and(|e| e.code() == ERROR_PIPE_CONNECTED.to_hresult())
            {
                serve(pipe);
            }
            pipe = next;
        }
    }

    fn line(&self, pipe: &mut File, receipt_deadline: Option<Instant>) -> Option<(Value, Instant)> {
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        let mut started = None;
        while !self.stopped() && bytes.len() < LIMIT {
            // The helper sends a complete receipt only after it flushes stdout.
            // Backpressure can last longer than the limit for a partial line.
            if !bytes.is_empty() && receipt_deadline.is_some_and(|until| Instant::now() >= until) {
                return None;
            }
            let count = available(pipe)?.min(buffer.len()).min(LIMIT - bytes.len());
            if count == 0 {
                let room = self.room.lock().unwrap();
                drop(self.ready.wait_timeout(room, TICK).unwrap());
                continue;
            }
            // The send time is unknown. Keep the first observation even if
            // the request arrives in parts or another link takes the foreground.
            let started = *started.get_or_insert_with(|| {
                let seen = Instant::now();
                if receipt_deadline.is_some() {
                    seen
                } else {
                    self.before_read(pipe, seen).unwrap_or(seen)
                }
            });
            let n = pipe.read(&mut buffer[..count]).ok()?;
            if n == 0 {
                break;
            }
            if let Some(end) = buffer[..n].iter().position(|&b| b == b'\n') {
                bytes.extend_from_slice(&buffer[..end]);
                return Some((serde_json::from_slice(&bytes).ok()?, started));
            }
            bytes.extend_from_slice(&buffer[..n]);
        }
        None
    }

    fn serve(&self, mut pipe: File) {
        // A link can outlive its reader and accumulate more than one wake.
        let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
        if unsafe { SetNamedPipeHandleState(HANDLE(pipe.as_raw_handle()), Some(&mode), None, None) }
            .is_err()
        {
            return;
        }
        let Some((request, started)) = self.line(&mut pipe, None) else {
            return;
        };
        self.sweep();
        if self.stopped() {
            return;
        }
        let token = request["token"].as_str().unwrap_or_default();
        if request["channel"] == "requests" {
            self.review_pipe(pipe, &request, started);
            return;
        }
        let kind = match request["op"].as_str() {
            Some("rest" | "use") => Some(Kind::Claude),
            Some("link" | "call") => match request["agent"].as_str() {
                Some("claude") => Some(Kind::Claude),
                Some("codex") => Some(Kind::Codex),
                _ => None,
            },
            _ => None,
        };
        if let Some(kind) = kind {
            self.check_links(token, kind);
        }
        if request["op"] == "link" {
            let pipe = Arc::new(pipe);
            let client = client(&pipe);
            let origin = client.and_then(|_| codex_origin(&request));
            let registration = kind.and_then(|kind| {
                self.change(|room, now| {
                    let (link, probe) = room
                        .desk
                        .register_with_client(token, kind, origin, client, now)
                        .ok()?;
                    room.links.extend(client.map(|client| (client, link)));
                    room.pipes.insert(link, Arc::downgrade(&pipe));
                    Some((link, probe))
                })
            });
            if let Some((id, true)) = registration
                && !write(&mut pipe.as_ref(), json!({"probe":id}))
            {
                self.change(|room, now| room.desk.checked(token, id, false, now));
            }
            self.follow(&pipe, registration.map(|(id, _)| Target::Link(id)));
        } else if let Err(error) = self.request(&mut pipe, token, &request, started) {
            write(&mut pipe, json!({"error":error}));
        }
    }

    // A client can close its link while follow() is asleep. Check only
    // conflicting links, outside the room lock, before deciding who owns the tab.
    fn check_links(&self, token: &str, kind: Kind) {
        let links = {
            let room = self.room.lock().unwrap();
            room.link_pipes(&room.desk.blockers(token, kind))
        };
        for id in closed_links(links) {
            self.change(|room, now| room.disconnect(Target::Link(id), now));
        }
    }

    // A Codex tool can resume after Claude has already disconnected. Only
    // advance its start past a disconnect we observe before reading the tool.
    fn before_read(&self, pipe: &File, seen: Instant) -> Option<Instant> {
        let pid = client(pipe)?;
        let (id, blockers, links) = {
            let room = self.room.lock().unwrap();
            let id = *room.links.get(&pid)?;
            let (_, blockers) = room.desk.codex_blockers(id)?;
            let links = room.link_pipes(&blockers);
            (id, blockers, links)
        };
        let closed = closed_links(links);
        if closed.is_empty() {
            return None;
        }
        self.change(|room, now| {
            let current = room.links.get(&pid) == Some(&id)
                && room
                    .desk
                    .codex_blockers(id)
                    .is_some_and(|(reset, ids)| reset <= seen && ids == blockers);
            for id in closed {
                room.disconnect(Target::Link(id), now);
            }
            (current && room.desk.codex_blockers(id)?.1.is_empty()).then_some(now)
        })
    }

    fn request(
        &self,
        pipe: &mut File,
        token: &str,
        request: &Value,
        started: Instant,
    ) -> Result<(), String> {
        let op = field(request, "op")?;
        let id = || request["id"].as_u64().ok_or(INVALID);
        let session = || field(request, "session");
        let answer = match op {
            "rest" => {
                let source = match field(request, "source")? {
                    "startup" => Source::Startup,
                    "resume" => Source::Resume,
                    "clear" => Source::Clear,
                    "stop" => Source::Stop,
                    _ => return Err(INVALID.into()),
                };
                let hook =
                    self.change(|room, now| room.desk.rest(token, session()?, source, now))?;
                self.follow(pipe, Some(Target::Hook(hook)));
                return Ok(());
            }
            "use" => {
                let tool_use_id = field(request, "tool_use_id").ok();
                let operation = match request["tool_name"].as_str() {
                    Some(SEND) => Some(PriorityUse::Send),
                    Some(REVISE) => Some(PriorityUse::Revise),
                    _ => None,
                };
                self.change(|room, now| {
                    room.desk
                        .use_tool_session(token, session()?, tool_use_id, operation, now)
                })?;
                json!({})
            }
            "checked" => {
                let id = id()?;
                let clear = request["clear"].as_bool().ok_or(INVALID)?;
                let pid = client(pipe).ok_or(INVALID)?;
                // follow() may still be sleeping after the link was closed.
                let link = self
                    .room
                    .lock()
                    .unwrap()
                    .pipes
                    .get(&id)
                    .and_then(Weak::upgrade);
                if link.is_some_and(|link| available(&link).is_some()) {
                    self.change(|room, now| {
                        if room.links.get(&pid) == Some(&id) {
                            room.desk.checked(token, id, clear, now);
                        }
                    });
                }
                json!({})
            }
            "looking" => {
                let id = id()?;
                let looking = self.change(|room, now| room.desk.looking(token, id, now));
                json!({"looking":looking})
            }
            "go" => {
                let (go, key, owner, thread) = self.change(|room, now| -> Result<_, String> {
                    let key = room.desk.key(token)?;
                    let id = id()?;
                    let thread = field(request, "thread")?;
                    let (go, owner) = room.desk.go_with_owner(token, id, thread, now)?;
                    if go {
                        room.signals.input(&key);
                    }
                    Ok((go, key, owner, thread))
                })?;
                if go {
                    self.requests.wake(key, owner.as_deref(), thread);
                }
                json!({"go":go,"locale":Locale::current()})
            }
            "woken" => {
                let ok = request["ok"].as_bool().ok_or(INVALID)?;
                self.change(|room, now| room.desk.woken(token, id()?, ok, now))?;
                json!({})
            }
            "signal" => {
                let result = self
                    .signal(pipe, token, request, started)
                    .unwrap_or_else(|| json!({}));
                json!({"result":result})
            }
            "call" => return self.call(pipe, token, request, started),
            _ => return Err(INVALID.into()),
        };
        write(pipe, answer);
        Ok(())
    }

    fn signal(&self, pipe: &File, token: &str, request: &Value, started: Instant) -> Option<Value> {
        let pid = client(pipe)?;
        let thread = request["thread"].as_str()?;
        let turn = request["turn"].as_str()?;
        let key = self.room.lock().ok()?.desk.key(token).ok()?;
        if self.requests.questions.busy(key) || self.requests.reviews.busy(key) {
            return None;
        }
        // Do not run the normal call path. A hook cannot take ownership of
        // the screen, alter the send budget or displace a waiting read.
        let priority = self
            .room
            .lock()
            .ok()?
            .signal(token, pid, thread, turn, started)?;
        PROFILER.record(Stage::Signal, 1);
        let message = match priority {
            Priority::Important => AgentText::ImportantMessage,
            Priority::Urgent => AgentText::UrgentMessage,
            Priority::Normal => return None,
        };
        Some(json!({"hookSpecificOutput":{
            "hookEventName":"PostToolUse",
            "additionalContext":message.in_locale(Locale::current())
        }}))
    }

    fn follow(&self, mut pipe: &File, target: Option<Target>) {
        while !self.stopped() && available(pipe).is_some() {
            let mut room = self.room.lock().unwrap();
            if let Some(wake) = target.and_then(|t| room.wake(t, Instant::now())) {
                drop(room);
                let hook = matches!(wake.target, Target::Hook(_));
                let mut event = json!({"wake":if hook { 0 } else { wake.id }});
                if hook {
                    event["locale"] = Locale::current().code().into();
                } else if let Some([year, month, day, hour, minute, second, millis]) = wake.since {
                    event["since"] = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z").into();
                }
                if !write(&mut pipe, event) {
                    self.change(|room, now| room.desk.unwritten(wake.id, now));
                    break;
                }
                PROFILER.record(Stage::Signal, 1);
                if hook {
                    break;
                }
            } else if let Some(Target::Hook(id)) = target
                && !room.desk.resting(id)
            {
                break;
            } else {
                drop(self.ready.wait_timeout(room, SWEEP).unwrap());
            }
        }
        if let Some(target) = target {
            self.change(|room, now| room.disconnect(target, now));
        }
    }

    fn call(
        &self,
        pipe: &mut File,
        token: &str,
        request: &Value,
        started: Instant,
    ) -> Result<(), String> {
        let client = client(pipe);
        let mut waiting = None;
        loop {
            if self.stopped() || available(pipe).is_none() {
                if let Some(id) = waiting {
                    self.change(|room, now| room.desk.cancel(id, now));
                }
                return Ok(());
            }
            let mut room = self.room.lock().unwrap();
            let now = Instant::now();
            let reply = match waiting {
                Some(id) => room.desk.poll(token, id, now),
                None => {
                    let link = client.and_then(|client| room.links.get(&client).copied());
                    let caller = caller(request, started, link)?;
                    // Even a malformed tool call can identify who is working in the tab.
                    let tool = match tool(request) {
                        Ok(tool) => tool,
                        Err(reason) if request["tool"] == REVISE => return Err(reason.into()),
                        Err(reason) => Tool::Invalid(reason),
                    };
                    let send = matches!(tool, Tool::Send { .. });
                    let trigger = if matches!(caller, Caller::Codex { .. })
                        && matches!(tool, Tool::Read { .. } | Tool::ReadFrom(_))
                    {
                        match request["read_trigger"].as_str() {
                            Some("user") => desk::ReadTrigger::User,
                            Some("queue") => desk::ReadTrigger::Queue,
                            _ => desk::ReadTrigger::Unknown,
                        }
                    } else {
                        desk::ReadTrigger::Unknown
                    };
                    let reply = room
                        .desk
                        .call_with_trigger(token, caller, tool, client, trigger, now);
                    if send && matches!(reply, Ok(Reply::Result(_))) {
                        PROFILER.record(Stage::Accepted, 1);
                    }
                    reply
                }
            };
            let pending = room.wakes.len();
            room.collect(now);
            // Two unchanged waiting reads must not wake each other.
            let changed = match reply {
                Ok(Reply::Retry) => false,
                Ok(Reply::Wait(_)) => waiting.is_none(),
                _ => true,
            };
            if changed || room.wakes.len() != pending {
                self.ready.notify_all();
            }
            match reply? {
                Reply::Retry => {}
                Reply::Wait(id) => waiting = Some(id),
                Reply::Result(result) => {
                    drop(room);
                    write(pipe, json!({"result":result}));
                    return Ok(());
                }
                Reply::Read(id, result) => {
                    drop(room);
                    let count = result["messages"].as_array().map_or(0, Vec::len) as u64;
                    let start = PROFILER.mark();
                    PROFILER.record(Stage::Read, count);
                    // Even if messages are switched off during the write, only
                    // this pipe can acknowledge the result already sent to it.
                    let got = write(pipe, json!({"result":result}))
                        && self
                            .line(pipe, Some(Instant::now() + Duration::from_secs(10)))
                            .is_some_and(|(receipt, _)| receipt == json!({"got":true}));
                    self.change(|room, now| {
                        if got {
                            room.desk.settle(id);
                            PROFILER.finish(start, Stage::Receipt, count);
                        } else {
                            room.desk.undo(id, now);
                        }
                    });
                    return Ok(());
                }
            }
            drop(self.ready.wait_timeout(room, SWEEP).unwrap());
        }
    }
}

fn caller(
    request: &Value,
    started: Instant,
    link: Option<u64>,
) -> Result<Caller<'_>, &'static str> {
    match field(request, "agent")? {
        "claude" => Ok(Caller::Claude {
            link,
            tool_use_id: field(request, "tool_use_id").ok(),
        }),
        "codex" => Ok(Caller::Codex {
            thread: field(request, "thread")?,
            started,
            link,
            user_turn: request["user_turn"].as_bool() == Some(true),
        }),
        _ => Err(INVALID),
    }
}

fn tool(request: &Value) -> Result<Tool<'_>, &'static str> {
    let args = &request["args"];
    if !args.is_object() {
        return Err(INVALID);
    }
    let priority = |value| {
        Priority::parse(value)
            .ok_or(include_str!("../../i18n/messages/invalid-priority.txt").trim())
    };
    match field(request, "tool")? {
        "list_tab_agents" => match &args["after"] {
            Value::Null => Ok(Tool::List),
            after => after.as_str().map(Tool::ListAfter).ok_or(desk::AFTER),
        },
        SEND => Ok(Tool::Send {
            to: field(args, "to")?,
            text: args["text"].as_str().ok_or(INVALID)?,
            time: stamp(),
            priority: args
                .get("priority")
                .map(priority)
                .transpose()?
                .unwrap_or_default(),
        }),
        REVISE => Ok(Tool::Revise {
            id: field(args, "id")
                .map_err(|_| include_str!("../../i18n/messages/revision-invalid-id.txt").trim())?,
            priority: priority(&args["priority"])?,
        }),
        "read_tab_messages" => {
            let wait_seconds = match args.get("wait_seconds") {
                Some(n) => n.as_u64().ok_or(wording::WAIT_RANGE)?,
                None => 0,
            };
            match &args["sent_from"] {
                Value::Null => Ok(Tool::Read { wait_seconds }),
                _ if wait_seconds != 0 => Err(wording::INVALID_WAIT_WITH_SENT_CURSOR),
                from => from.as_str().map(Tool::ReadFrom).ok_or(desk::SENT_FROM),
            }
        }
        _ => Err(INVALID),
    }
}

#[test]
fn a_hook_checks_for_work_when_its_pipe_is_ready() {
    let now = Instant::now();
    let recipient = Key {
        id: 2,
        generation: 1,
    };
    for step in 0..=6 {
        let mut room = Room::default();
        let places = [1u32, 2].map(|id| {
            (
                id,
                Place {
                    tab: id.to_string(),
                    group_id: 1,
                    group: String::new(),
                },
            )
        });
        room.desk.sweep(Setting::All, places.into(), now);
        for id in [1, 2] {
            let key = Key { id, generation: 1 };
            room.desk.open(key, id.to_string(), now);
            room.desk.link(&id.to_string(), Kind::Claude, now).unwrap();
        }
        let hook = room.desk.rest("2", "chat", Source::Stop, now).unwrap();
        let target = Target::Hook(hook);
        room.desk.report(&recipient, State::Done, now);
        let send = Tool::Send {
            to: "a2",
            text: "hello",
            time: Stamp {
                millis: 0,
                clock: String::new(),
            },
            priority: Priority::Normal,
        };
        let caller = || Caller::Claude {
            link: None,
            tool_use_id: None,
        };
        room.desk.call("1", caller(), send, now).unwrap();
        room.collect(now);
        assert!(room.desk.resting(hook));
        assert!(room.take(target).is_none());

        match step {
            0 => room.desk.report(&recipient, State::Idle, now),
            1 => room.desk.report(&recipient, State::Error, now),
            2 => room.desk.report(&recipient, State::Blocked, now),
            3 => {
                room.desk.rest("2", "next", Source::Clear, now).unwrap();
            }
            4 => room.desk.sweep(Setting::Off, BTreeMap::new(), now),
            5 => {
                let read = Tool::Read { wait_seconds: 0 };
                let Reply::Read(id, _) = room.desk.call("2", caller(), read, now).unwrap() else {
                    panic!()
                };
                room.desk.settle(id);
            }
            _ => {}
        }
        room.collect(now);
        assert_eq!(room.wake(target, now).is_some(), step == 6);
        assert!(room.wake(target, now).is_none());
    }
}

#[cfg(test)]
mod layout_saves {
    use super::*;

    mod test_data {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/strings.rs"
        ));
    }

    static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/unit-messages.json"
    )));

    // Without a watcher thread, only a save or an explicit sweep can observe the layout.
    fn without_watch(dir: &Path, layout: Arc<Mutex<BTreeMap<u32, Place>>>) -> Messages {
        std::fs::write(dir.join("tavluk.toml"), "[agents]\nmessages = 'group'").unwrap();
        let service = Arc::new(Service::new(
            dir,
            move || layout.try_lock().unwrap().clone(),
            Desk::default(),
        ));
        Messages {
            name: String::new(),
            service,
            listener: Mutex::default(),
        }
    }

    fn tabs() -> Arc<Mutex<BTreeMap<u32, Place>>> {
        Arc::new(Mutex::new(BTreeMap::from([1, 2].map(|id| {
            (
                id,
                Place {
                    tab: id.to_string(),
                    group_id: 1,
                    group: String::new(),
                },
            )
        }))))
    }

    fn after_move(close: bool, receipt: Option<bool>) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let layout = tabs();
        let messages = without_watch(dir.path(), layout.clone());
        let key = |id| Key { id, generation: 1 };
        let read = messages.service.change(|room, now| {
            for id in [1, 2] {
                room.desk.open(key(id), id.to_string(), now);
                room.desk.link(&id.to_string(), Kind::Claude, now).unwrap();
            }
            let caller = || Caller::Claude {
                link: None,
                tool_use_id: None,
            };
            let send = Tool::Send {
                to: "a2",
                text: STRINGS.get("payload.hello"),
                time: stamp(),
                priority: Priority::Normal,
            };
            room.desk.call("1", caller(), send, now).unwrap();
            receipt.map(|got| {
                let read = Tool::Read { wait_seconds: 0 };
                let Reply::Read(id, reply) = room.desk.call("2", caller(), read, now).unwrap()
                else {
                    panic!()
                };
                assert_eq!(reply["messages"][0]["text"], STRINGS.get("payload.hello"));
                (id, got)
            })
        });
        let save = |group: Option<u32>| {
            messages
                .update_layout(|| {
                    let mut layout = layout.lock().unwrap();
                    if let Some(group) = group {
                        layout.get_mut(&1).unwrap().group_id = group;
                    } else {
                        layout.remove(&1);
                    }
                    Ok(())
                })
                .unwrap();
        };
        save(Some(2));
        if close {
            messages.close(key(1));
            save(None);
        } else {
            save(Some(1));
        }
        messages.service.sweep();
        if let Some((id, got)) = read {
            messages.service.change(|room, now| {
                if got {
                    room.desk.settle(id);
                } else {
                    room.desk.undo(id, now);
                }
            });
        }
        messages.page()["list"][0]["state"].clone()
    }

    #[test]
    fn unread_mail_stays_out_of_range_after_a_move_back_or_close() {
        assert_eq!(after_move(false, None), "undelivered");
        assert_eq!(after_move(true, None), "undelivered");
    }

    #[test]
    fn only_a_cancelled_receipt_rechecks_the_last_group() {
        assert_eq!(after_move(true, Some(true)), "read");
        assert_eq!(after_move(false, Some(false)), "unread");
        assert_eq!(after_move(true, Some(false)), "undelivered");
    }

    #[test]
    fn the_next_save_starts_after_the_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let layout = tabs();
        let messages = without_watch(dir.path(), layout.clone());
        let service = &messages.service;
        let remove = || {
            messages
                .update_layout(|| {
                    assert_eq!(service.room.lock().unwrap().desk.retained_ids().group, 9);
                    layout.lock().unwrap().remove(&1);
                    Ok(())
                })
                .unwrap();
        };
        thread::scope(|scope| {
            messages
                .update_layout(|| {
                    assert!(service.room.try_lock().is_ok());
                    assert!(matches!(
                        service.reader.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ));
                    layout.lock().unwrap().get_mut(&1).unwrap().group_id = 9;
                    scope.spawn(remove);
                    Ok(())
                })
                .unwrap();
        });
        assert_eq!(messages.retained_ids().group, 9);
    }

    #[test]
    fn a_rejected_save_skips_the_sweep() {
        let dir = tempfile::tempdir().unwrap();
        let layout = tabs();
        let messages = without_watch(dir.path(), layout.clone());
        layout.lock().unwrap().get_mut(&1).unwrap().group_id = 9;
        let outdated = crate::language::Text::PageOutdated;
        let result = messages.update_layout(|| Err(outdated.into()));
        assert_eq!(result, Err(outdated.into()));
        assert_eq!(messages.retained_ids().group, 1);
    }

    #[test]
    fn a_stopped_or_poisoned_service_cannot_prevent_saving() {
        fn poison<T>(lock: &Mutex<T>) {
            let _ = std::panic::catch_unwind(|| {
                let _guard = lock.lock().unwrap();
                panic!("{}", STRINGS.get("poison_lock"));
            });
            assert!(lock.is_poisoned());
        }

        let dir = tempfile::tempdir().unwrap();
        let check = |disable: fn(&Messages)| {
            let layout = tabs();
            let messages = without_watch(dir.path(), layout.clone());
            disable(&messages);
            // The snapshot's try_lock would fail if a sweep were attempted.
            let mut saved = layout.lock().unwrap();
            messages
                .update_layout(|| {
                    saved.clear();
                    Ok(())
                })
                .unwrap();
            assert!(saved.is_empty());
        };
        check(Messages::stop);
        check(|m| poison(&m.service.reader));
        check(|m| poison(&m.service.room));
    }
}
