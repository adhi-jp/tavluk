#![cfg(windows)]

#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/messages.json"));

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tavluk_lib::{
    language::{AgentText, Locale},
    messages::{Messages, Place},
    pty::{Sessions, transport::Key},
    settings::Watcher,
    shell::{Launch, Shell},
    status::State,
    update,
};
use windows::{
    Win32::{
        Foundation::{ERROR_PIPE_BUSY, HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::{Console::*, Pipes::*, Threading::WaitForSingleObject},
    },
    core::HSTRING,
};

const AGENT: &str = env!("CARGO_BIN_EXE_tavluk-agent");
const TIMEOUT: Duration = Duration::from_secs(16);
const SECOND: Duration = Duration::from_secs(1);
const LIST: &str = "list_tab_agents";
const SEND: &str = "send_tab_message";
const READ: &str = "read_tab_messages";
const REVISE: &str = "revise_tab_message";

#[track_caller]
fn until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < TIMEOUT, "timeout");
        thread::sleep(Duration::from_millis(10));
    }
}

fn key(id: u32) -> Key {
    Key { id, generation: 1 }
}

struct Tabs {
    service: Arc<Messages>,
    places: Arc<Mutex<BTreeMap<u32, Place>>>,
    events: mpsc::Receiver<Instant>,
    dir: tempfile::TempDir,
}

impl Tabs {
    fn new() -> Self {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        fs::write(dir.path().join("tavluk.toml"), "[agents]\nmessages = 'all'").unwrap();
        let places = Arc::new(Mutex::new(
            (1..=6)
                .map(|id| {
                    (
                        id,
                        Place {
                            tab: format!("tab{id}"),
                            group_id: 1,
                            group: STRINGS.get("layout.team").into(),
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        ));
        let layout = places.clone();
        let (send, events) = mpsc::channel();
        let service = Messages::start(
            dir.path(),
            move || layout.lock().unwrap().clone(),
            move || {
                let _ = send.send(Instant::now());
            },
        )
        .unwrap();
        Self {
            service,
            places,
            events,
            dir,
        }
    }

    fn open(&self, id: u32) -> String {
        self.service.open(key(id)).unwrap()
    }

    fn set(&self, text: impl AsRef<[u8]>) {
        let tmp = self.dir.path().join("next.toml");
        fs::write(&tmp, text).unwrap();
        fs::rename(tmp, self.dir.path().join("tavluk.toml")).unwrap();
    }

    fn event(&self) -> Instant {
        self.events.recv_timeout(TIMEOUT).unwrap()
    }

    fn install(&self) -> PathBuf {
        let dir = self.dir.path().join("bin");
        fs::create_dir(&dir).unwrap();
        fs::copy(AGENT, dir.join("tavluk-agent.exe")).unwrap();
        dir
    }
}

fn connect(address: &str) -> File {
    let (_, name) = address.split_once(',').unwrap();
    let start = Instant::now();
    loop {
        match File::options().read(true).write(true).open(name) {
            Ok(pipe) => return pipe,
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32)
                    && start.elapsed() < TIMEOUT =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("{e}"),
        }
    }
}

fn request(address: &str, mut data: Value) -> File {
    let mut pipe = connect(address);
    data["token"] = address.split_once(',').unwrap().0.into();
    writeln!(pipe, "{data}").unwrap();
    pipe
}

fn available(pipe: &impl AsRawHandle) -> Option<usize> {
    let mut bytes = 0;
    unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut bytes),
            None,
        )
        .ok()?;
    }
    Some(bytes as usize)
}

fn line(pipe: &mut File) -> Value {
    let mut bytes = vec![];
    until(|| {
        let n = available(pipe).unwrap_or_else(|| panic!("{}", STRINGS.get("reply_missing")));
        if n > 0 {
            let start = bytes.len();
            bytes.resize(start + n, 0);
            pipe.read_exact(&mut bytes[start..]).unwrap();
        }
        bytes.ends_with(b"\n")
    });
    serde_json::from_slice(&bytes).unwrap()
}

fn tool(address: &str, name: &str, args: Value) -> File {
    request(
        address,
        json!({"op":"call","agent":"claude","tool":name,"args":args}),
    )
}

fn link(address: &str) -> File {
    request(address, json!({"op":"link","agent":"claude"}))
}

fn call(address: &str, name: &str, args: Value) -> Value {
    let mut pipe = tool(address, name, args);
    let reply = line(&mut pipe);
    assert!(reply.get("result").is_some(), "{reply}");
    if name == READ {
        pipe.write_all(b"{\"got\":true}\n").unwrap();
        until(|| available(&pipe).is_none());
    }
    reply["result"].clone()
}

fn agents(address: &str) -> Value {
    call(address, LIST, json!({}))["agents"].clone()
}

#[track_caller]
fn other(address: &str, arrives: &str) -> Value {
    let mut agent = Value::Null;
    until(|| {
        agent = agents(address)[0].clone();
        agent["arrives"] == arrives
    });
    agent
}

fn send(address: &str, to: &Value, text: &str) -> Value {
    call(address, SEND, json!({"to":to, "text":text}))
}

fn run_id(id: &Value) -> &str {
    let (_, run) = id.as_str().unwrap().split_once('-').unwrap();
    assert_eq!(run.len(), 16);
    assert!(
        run.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    run
}

fn lines(stream: impl Read + Send + 'static) -> impl Fn() -> String {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    move || receive.recv_timeout(TIMEOUT).unwrap()
}

struct Client(Child);

impl Client {
    fn start(command: &mut Command) -> Self {
        Self(
            command
                .env_remove("CLAUDE_CODE_ENTRYPOINT")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    fn agent(exe: &Path, address: &str, mode: &str) -> Self {
        Self::start(
            Command::new(exe)
                .args(mode.split_whitespace())
                .env("TAVLUK_MESSAGES", address),
        )
    }

    fn new(address: &str, mode: &str) -> Self {
        Self::agent(Path::new(AGENT), address, mode)
    }

    fn send(&mut self, input: Value) {
        writeln!(self.0.stdin.as_mut().unwrap(), "{input}").unwrap();
    }

    fn replies(&mut self) -> impl Fn(u64) -> Value + use<> {
        let read = lines(self.0.stdout.take().unwrap());
        move |id| {
            let reply: Value = serde_json::from_str(&read()).unwrap();
            assert_eq!(reply["id"], id);
            reply["result"].clone()
        }
    }

    fn mcp(address: &str, mode: &str) -> (Self, impl Fn(u64) -> Value) {
        let mut client = Self::new(address, mode);
        let reply = client.replies();
        client.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
        assert_eq!(reply(0)["serverInfo"]["name"], "tavluk");
        client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        (client, move |id| {
            let result = reply(id);
            assert_eq!(result["isError"], false, "{result}");
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
        })
    }

    fn call(&mut self, id: impl Into<Value>, name: &str, args: Value) {
        self.send(
            json!({"jsonrpc":"2.0","id":id.into(),"method":"tools/call","params":{
                "name":name,"arguments":args,"_meta":{"threadId":"main","sessionId":"main"}
            }}),
        );
    }

    fn exit(&mut self, code: i32, time: Duration) {
        unsafe {
            assert_eq!(
                WaitForSingleObject(HANDLE(self.0.as_raw_handle()), time.as_millis() as u32),
                WAIT_OBJECT_0
            );
        }
        assert_eq!(self.0.wait().unwrap().code(), Some(code));
    }

    fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn priority_and_revision_use_the_same_letter_through_pipe_and_history() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let _b = link(&b);
    agents(&b);
    let to = agents(&a)[0]["to"].clone();
    let old_client = send(&a, &to, STRINGS.get("payload.ordinary"));
    assert_eq!(old_client["priority"], "normal");

    let mut agent = Client::new(&a, "mcp claude");
    let replies = agent.replies();
    agent.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
    assert_eq!(replies(1)["serverInfo"]["name"], "tavluk");

    let use_tool = |name, session, id| {
        let mut hook = Client::new(&a, "use");
        hook.send(json!({
            "tool_name":format!("mcp__plugin_tavluk-messages_tavluk__{name}"),
            "session_id":session, "tool_use_id":id
        }));
        hook.exit(0, TIMEOUT);
    };

    let mut n = 1;
    let mut invoke = |name, args, tool_use_id| {
        n += 1;
        agent.send(json!({
            "jsonrpc":"2.0","id":n,"method":"tools/call","params":{
                "name":name,"arguments":args,"_meta":{"claudecode/toolUseId":tool_use_id}
            }
        }));
        let reply = replies(n);
        let body = reply["content"][0]["text"].as_str().unwrap();
        if reply["isError"] == true {
            json!({"error":body})
        } else {
            json!({"result":serde_json::from_str::<Value>(body).unwrap()})
        }
    };

    let bad = invoke(
        SEND,
        json!({"to":to, "text":STRINGS.get("payload.invalid"), "priority":"high"}),
        "invalid",
    );
    assert_eq!(bad["error"], STRINGS.get("errors.invalidPriority"));

    let invalid_revision_id = invoke(
        REVISE,
        json!({"id":"m2", "priority":"important"}),
        "invalid-id",
    );
    assert_eq!(
        invalid_revision_id["error"],
        STRINGS.get("errors.invalidRevisionId")
    );

    use_tool(SEND, "original", "send");
    let sent = invoke(
        SEND,
        json!({"to":to, "text":STRINGS.get("payload.important"), "priority":"important"}),
        "send",
    );
    assert_eq!(sent["result"]["priority"], "important");
    let id = sent["result"]["id"].clone();
    let bad_priority = invoke(REVISE, json!({"id":id,"priority":"high"}), "bad-priority");
    assert_eq!(bad_priority["error"], STRINGS.get("errors.invalidPriority"));
    let mut revise =
        |priority, tool_use_id| invoke(REVISE, json!({"id":id,"priority":priority}), tool_use_id);

    use_tool(REVISE, "original", "urgent");
    assert_eq!(
        revise("urgent", "urgent")["result"],
        json!({"id":id, "priority":"urgent"})
    );
    let snapshot = serde_json::to_value(tabs.service.snapshot(&[2])).unwrap();
    let row = &snapshot["list"][0];
    assert_eq!(row["id"], 2);
    assert_eq!(row["state"], "unread");
    assert_eq!(row["priority"], "urgent");
    assert!(row.get("text").is_none());

    use_tool(REVISE, "original", "same-priority");
    assert_eq!(
        revise("urgent", "same-priority")["error"],
        STRINGS.get("errors.revisionAlreadyApplied")
    );
    assert!(revise("normal", "unregistered")["error"].is_string());
    use_tool(REVISE, "another", "other");
    assert!(revise("normal", "other")["error"].is_string());
    use_tool(LIST, "another", "switched");
    use_tool(REVISE, "original", "wrong-conversation");
    assert!(revise("normal", "wrong-conversation")["error"].is_string());
    use_tool(LIST, "original", "returned");
    use_tool(REVISE, "original", "duplicate");
    use_tool(REVISE, "original", "duplicate");
    assert!(revise("normal", "duplicate")["error"].is_string());

    let mut in_flight = tool(&b, READ, json!({}));
    let incoming = line(&mut in_flight);
    assert_eq!(incoming["result"]["messages"][1]["priority"], "urgent");
    use_tool(REVISE, "original", "in-flight");
    assert!(revise("normal", "in-flight")["error"].is_string());
    drop(in_flight);
    until(|| tabs.service.page()["list"][0]["state"] == "unread");

    use_tool(REVISE, "original", "downgrade");
    assert_eq!(
        revise("normal", "downgrade")["result"],
        json!({"id":id, "priority":"normal"})
    );
    let messages = call(&b, READ, json!({}));
    assert_eq!(messages["messages"][1]["id"], id);
    assert_eq!(messages["messages"][1]["priority"], "normal");
    use_tool(REVISE, "original", "settled");
    assert!(revise("important", "settled")["error"].is_string());

    let reply = send(&b, &id, STRINGS.get("payload.reply"));
    assert_eq!(reply["priority"], "normal");
    let page = tabs.service.page();
    assert_eq!(page["list"][0]["answers"], 2);
    assert_eq!(page["list"][1]["text"], STRINGS.get("payload.important"));
    assert_eq!(page["list"][1]["state"], "read");
    assert_eq!(page["list"].as_array().unwrap().len(), 3);
}

#[test]
fn service_ids_do_not_route_old_messages_or_cursors_to_the_next_run() {
    fn start() -> (Tabs, String, String, Value, Value) {
        let tabs = Tabs::new();
        let a = tabs.open(1);
        let b = tabs.open(2);
        agents(&a);
        agents(&b);
        let to = agents(&a)[0]["to"].clone();
        let question = send(&a, &to, STRINGS.get("payload.question"))["id"].clone();
        assert_eq!(to, format!("a2-{}", run_id(&question)));
        assert_eq!(question, format!("m1-{}", run_id(&to)));
        assert_eq!(call(&b, READ, json!({}))["messages"][0]["id"], question);
        (tabs, a, b, to, question)
    }

    let (old, _, _, old_to, old_question) = start();
    drop(old);
    let (tabs, a, b, to, question) = start();
    assert_ne!(run_id(&old_to), run_id(&to));
    for (address, id) in [(old_to, old_question), (json!("a2"), json!("m1"))] {
        for (tab, name, args, hint) in [
            (
                &a,
                SEND,
                json!({"to":address,"text":STRINGS.get("payload.wrong")}),
                "list_tab_agents",
            ),
            (
                &b,
                SEND,
                json!({"to":id,"text":STRINGS.get("payload.wrong")}),
                STRINGS.get("errors.noSubstitution"),
            ),
            (
                &a,
                LIST,
                json!({"after":address}),
                STRINGS.get("errors.startOver"),
            ),
            (
                &b,
                READ,
                json!({"sent_from":id}),
                STRINGS.get("errors.startOver"),
            ),
        ] {
            let reply = line(&mut tool(tab, name, args));
            assert!(reply["error"].as_str().unwrap().contains(hint), "{reply}");
        }
    }
    assert_eq!(tabs.service.page()["list"].as_array().unwrap().len(), 1);
    let answer = send(&b, &question, STRINGS.get("payload.reply"));
    assert_eq!(answer["id"], format!("m2-{}", run_id(&to)));
    let read = call(&a, READ, json!({}));
    assert_eq!(read["messages"][0]["answers"], question);
}

#[test]
fn list_budget_accepts_only_canonical_addresses_after_the_first_page() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    agents(&a);
    agents(&tabs.open(2));
    agents(&tabs.open(3));
    let first = call(&a, LIST, json!({}));
    assert_eq!(first["agents"].as_array().unwrap().len(), 2);
    let run = run_id(&first["agents"][0]["to"]);
    assert_eq!(call(&a, LIST, json!({"after":null})), first);
    assert_eq!(
        call(&a, LIST, json!({"after":format!("a2-{run}")}))["agents"],
        json!([first["agents"][1]])
    );
    assert_eq!(
        call(
            &a,
            LIST,
            json!({"after":format!("a18446744073709551615-{run}")})
        )["agents"],
        json!([])
    );
    for after in [
        json!(""),
        json!(format!("a-{run}")),
        json!(format!("a0-{run}")),
        json!(format!("a01-{run}")),
        json!(format!("a+1-{run}")),
        json!(format!("a-1-{run}")),
        json!(format!("a1 -{run}")),
        json!(format!("m1-{run}")),
        json!(format!("a18446744073709551616-{run}")),
        json!(1),
        json!(false),
    ] {
        let reply = line(&mut tool(&a, LIST, json!({"after":after})));
        assert!(
            reply["error"].as_str().unwrap().contains("after"),
            "{after}"
        );
    }
}

#[test]
fn sent_page_reaches_the_last_unread_message_past_a_gap() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    agents(&a);
    for id in 2..=4 {
        tabs.places.lock().unwrap().get_mut(&id).unwrap().tab =
            STRINGS.get("layout.longTabCharacter").repeat(100);
        agents(&tabs.open(id));
        let to = agents(&a)[id as usize - 2]["to"].clone();
        assert_eq!(to, format!("a{id}-{}", run_id(&to)));
        for _ in 0..2 {
            tabs.service.enter(key(1));
            for _ in 0..10 {
                send(&a, &to, STRINGS.get("payload.waiting"));
            }
        }
    }
    // Acknowledge the first notices so all 60 become reminders.
    let first = call(&a, READ, json!({}));
    assert!(first["sent_more"].as_u64().unwrap() > 0);
    assert!(first.get("sent_next").is_none());
    let second = call(&a, READ, json!({}));
    assert_eq!(second["sent_more"].as_u64().unwrap_or(0), 0);

    let active = tabs.open(5);
    agents(&active);
    tabs.service.report(key(5), State::Working);
    tabs.service.enter(key(1));
    let to = agents(&a)[3]["to"].clone();
    let run = run_id(&to);
    assert_eq!(to, format!("a5-{run}"));
    send(&a, &to, STRINGS.get("payload.alreadyRead"));
    assert_eq!(
        call(&active, READ, json!({}))["messages"][0]["id"],
        format!("m61-{run}")
    );
    assert_eq!(
        send(&a, &to, STRINGS.get("payload.last"))["arrives"],
        "after_turn"
    );

    let page = call(&a, READ, json!({}));
    assert_eq!(call(&a, READ, json!({"sent_from":null})), page);
    let head = page["sent"].as_array().unwrap();
    assert!((1..60).contains(&head.len()));
    assert_eq!(page["sent_next"], format!("m{}-{run}", head.len() + 1));
    assert_eq!(page["sent_omitted"], 61 - head.len());
    let tail = call(
        &a,
        READ,
        json!({"sent_from":page["sent_next"],"wait_seconds":0}),
    );
    assert!(tail.get("sent_next").is_none());
    assert_eq!(tail["sent_omitted"].as_u64().unwrap_or(0), 0);
    let rest = tail["sent"].as_array().unwrap();
    assert_eq!(head.len() + rest.len(), 61);
    for (row, id) in head.iter().chain(rest).zip((1..=60).chain([62])) {
        assert_eq!(row["id"], format!("m{id}-{run}"));
    }
    assert_eq!(
        call(&a, READ, json!({"sent_from":format!("m61-{run}")}))["sent"],
        json!([rest.last().unwrap()])
    );
}

#[test]
fn sent_page_accepts_only_canonical_message_ids_and_no_wait() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    agents(&a);
    let others = agents(&tabs.open(2));
    let run = run_id(&others[0]["to"]);
    let empty = call(
        &a,
        READ,
        json!({"sent_from":format!("m18446744073709551615-{run}")}),
    );
    assert_eq!(empty["sent"], json!([]));
    assert!(empty.get("sent_next").is_none());
    for from in [
        json!(""),
        json!(format!("m-{run}")),
        json!(format!("m0-{run}")),
        json!(format!("m01-{run}")),
        json!(format!("m+1-{run}")),
        json!(format!("m-1-{run}")),
        json!(format!(" m1-{run}")),
        json!(format!("m1 -{run}")),
        json!(format!("a1-{run}")),
        json!(format!("m18446744073709551616-{run}")),
        json!(1),
        json!(false),
    ] {
        let reply = line(&mut tool(&a, READ, json!({"sent_from":from})));
        assert!(
            reply["error"].as_str().unwrap().contains("sent_from"),
            "{from}"
        );
    }
    let reply = line(&mut tool(
        &a,
        READ,
        json!({"sent_from":format!("m1-{run}"),"wait_seconds":1}),
    ));
    let error = reply["error"].as_str().unwrap();
    assert!(error.contains("wait_seconds"));
    assert!(error.contains(STRINGS.get("errors.waitWithSentFrom")));
}

#[test]
fn a_question_a_waiting_read_and_an_answer_through_both_servers() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let (mut claude, first) = Client::mcp(&a, "mcp claude");
    let (mut codex, second) = Client::mcp(&b, "mcp codex-wsl main 1");
    let wake = lines(codex.0.stderr.take().unwrap());
    tabs.service.folder(key(2), "/work".into());
    tabs.service.report(key(1), State::Working);
    tabs.service.report(key(2), State::Working);
    let mut hook = Client::new(&a, "use");
    hook.send(json!({"session_id":"chat"}));
    hook.exit(0, TIMEOUT);
    let peer = other(&a, "after_turn");
    claude.call(1, LIST, json!({}));
    assert_eq!(
        first(1)["agents"],
        json!([{
            "to":peer["to"],"tab":"tab2","group":STRINGS.get("layout.team"),"folder":"/work","agent":"Codex",
            "state":"working","arrives":"after_turn"
        }])
    );
    codex.call(1, READ, json!({"wait_seconds":100}));
    other(&a, "now");
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    claude.call(
        2,
        SEND,
        json!({"to":peer["to"], "text":STRINGS.get("payload.japaneseQuestion")}),
    );
    let question = first(2);
    assert_eq!(question["arrives"], "now");
    let received = second(1);
    let message = &received["messages"][0];
    assert_eq!(message["id"], question["id"]);
    assert_eq!(message["text"], STRINGS.get("payload.japaneseQuestion"));
    assert_eq!(message["time"].as_str().unwrap().len(), 5);
    let page = tabs.service.page();
    assert_eq!(page["list"][0]["state"], "read");
    assert!(page["list"][0]["time"].as_u64().unwrap() >= start);

    let mut rest = Client::new(&a, "rest");
    rest.send(json!({"session_id":"chat","hook_event_name":"Stop"}));
    until(|| {
        codex.call(2, LIST, json!({}));
        second(2)["agents"][0]["arrives"] == "now"
    });
    codex.call(
        3,
        SEND,
        json!({"to":message["id"], "text":STRINGS.get("payload.japaneseReply")}),
    );
    let answer = second(3);
    assert_eq!(answer["arrives"], "now");
    rest.exit(2, TIMEOUT);
    claude.call(3, READ, json!({}));
    let read = first(3);
    assert_eq!(read["messages"][0]["id"], answer["id"]);
    assert_eq!(read["messages"][0]["answers"], question["id"]);
    assert_eq!(
        read["messages"][0]["text"],
        STRINGS.get("payload.japaneseReply")
    );

    tabs.service.report(key(2), State::Done);
    claude.call(
        4,
        SEND,
        json!({"to":peer["to"], "text":STRINGS.get("payload.japaneseNext")}),
    );
    assert_eq!(first(4)["arrives"], "now");
    let id = wake()
        .strip_prefix("wake ")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
    assert_eq!(
        call(&a, READ, json!({}))["sent"][0]["arrives"],
        "after_turn"
    );
    Client::new(&b, &format!("woken {id} 0")).exit(0, TIMEOUT);
    assert_eq!(
        call(&a, READ, json!({}))["sent"][0]["arrives"],
        "needs_user"
    );

    codex.call(4, READ, json!({}));
    thread::sleep(Duration::from_millis(150));
    tabs.service.report(key(2), State::Working);
    assert_eq!(
        second(4)["messages"][0]["text"],
        STRINGS.get("payload.japaneseNext")
    );
}

#[test]
fn codex_origin_only_the_first_helper_gets_the_wake_and_the_old_read_is_blocked() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut main = Client::new(&b, "mcp codex-wsl shared 1");
    let reply = main.replies();
    let wake = lines(main.0.stderr.take().unwrap());
    let peer = other(&a, "needs_user");
    let (_extra, _) = Client::mcp(&b, "mcp codex-wsl shared 0");
    tabs.service.report(key(2), State::Working);
    assert_eq!(
        send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"))["arrives"],
        "after_turn"
    );
    tabs.service.report(key(2), State::Done);
    let id = wake().strip_prefix("wake ").unwrap().to_owned();
    Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
    Client::new(&b, &format!("woken {id} 1")).exit(0, TIMEOUT);
    tabs.service.report(key(2), State::Idle);
    tabs.service.report(key(2), State::Working);
    main.call(1, READ, json!({}));
    assert_eq!(reply(1)["isError"], true);
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");
}

#[test]
fn codex_user_turn_can_list_a_resumed_conversation_without_releasing_queued_calls() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut main = Client::new(&b, "mcp codex-wsl main 1");
    let reply = main.replies();
    let wake = lines(main.0.stderr.take().unwrap());
    let peer = other(&a, "needs_user");
    tabs.service.report(key(2), State::Done);
    assert_eq!(
        send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"))["arrives"],
        "now"
    );
    let id = wake().strip_prefix("wake ").unwrap().to_owned();
    Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
    Client::new(&b, &format!("woken {id} 1")).exit(0, TIMEOUT);
    tabs.service.report(key(2), State::Idle);
    tabs.service.report(key(2), State::Working);
    for (id, trigger) in [(1, "queue"), (2, "unknown"), (3, "user"), (4, "queue")] {
        let name = if trigger == "user" { LIST } else { READ };
        main.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
            "name":name,"_meta":{"threadId":"main","sessionId":"main",
                "x-codex-turn-metadata":{"thread_id":"main","session_id":"main","turn_trigger":trigger}
            }
        }}));
        assert_eq!(reply(id)["isError"], trigger != "user", "{trigger}");
    }
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");
}

#[test]
fn codex_origin_a_manual_tool_can_restore_an_unconfirmed_program() {
    for (mode, has_origin) in [
        ("mcp codex-wsl", false),
        ("mcp codex-wsl uncertain 0", true),
    ] {
        let tabs = Tabs::new();
        let a = tabs.open(1);
        let b = tabs.open(2);
        let (mut main, reply) = Client::mcp(&b, mode);
        let wake = lines(main.0.stderr.take().unwrap());
        let peer = other(&a, "needs_user");
        tabs.service.report(key(2), State::Working);
        tabs.service.report(key(2), State::Done);
        assert_eq!(
            send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"))["arrives"],
            "needs_user"
        );
        tabs.service.report(key(2), State::Working);
        main.call(1, LIST, json!({}));
        reply(1);
        tabs.service.report(key(2), State::Done);
        if has_origin {
            let id = wake().strip_prefix("wake ").unwrap().to_owned();
            Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
        } else {
            assert_eq!(
                send(&a, &peer["to"], STRINGS.get("payload.secondNumberWord"))["arrives"],
                "needs_user"
            );
            tabs.service.report(key(2), State::Working);
            main.call(2, READ, json!({}));
            let read = reply(2);
            assert_eq!(
                read["messages"][0]["text"],
                STRINGS.get("payload.firstNumberWord")
            );
            assert_eq!(
                read["messages"][1]["text"],
                STRINGS.get("payload.secondNumberWord")
            );
        }
    }
}

#[test]
fn codex_origin_a_native_probe_is_bound_to_the_tab_and_link() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let register = |owner: &str| {
        let mut pipe = request(&b, json!({"op":"link","agent":"codex","owner":owner}));
        let id = line(&mut pipe)["probe"].as_u64().unwrap();
        (pipe, id)
    };
    let checked = |address, id, clear| {
        let mut pipe = request(address, json!({"op":"checked","id":id,"clear":clear}));
        assert_eq!(line(&mut pipe), json!({}));
    };
    let (_first, first) = register("w:7:123");
    tabs.service.report(key(2), State::Done);
    let peer = other(&a, "now");
    send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"));
    checked(&a, first, true);
    checked(&b, first, false);
    checked(&b, first, true);
    assert_eq!(agents(&a)[0]["arrives"], "needs_user");
    let (mut second, next) = register("w:7:124");
    tabs.service.report(key(2), State::Working);
    tabs.service.report(key(2), State::Done);
    checked(&b, next, true);
    let event = line(&mut second);
    let since = event["since"].as_str().unwrap();
    assert_eq!(since.len(), 24);
    assert!(since.ends_with('Z'));
    let id = event["wake"].as_u64().unwrap();
    assert_eq!(
        line(&mut request(&b, json!({"op":"go","id":id,"thread":"main"})))["go"],
        true
    );
}

#[test]
fn codex_invalid_list_arguments_still_identify_the_calling_program() {
    for same_parent in [false, true] {
        for invalid_first in [true, false] {
            let tabs = Tabs::new();
            let a = tabs.open(1);
            let b = tabs.open(2);
            let start = |owner: &str| {
                let mut client = Client::new(&b, &format!("mcp codex-wsl {owner} 1"));
                let reply = client.replies();
                client.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
                assert_eq!(reply(0)["serverInfo"]["name"], "tavluk");
                client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
                (client, reply)
            };
            let (mut alpha, rejected) = start("alpha");
            let peer = other(&a, "needs_user");
            let (mut beta, accepted) = start(if same_parent { "alpha" } else { "beta" });
            // Initialization can overtake link registration. Confirm the second
            // helper in a separate turn so an unregistered call cannot mask the bug.
            until(|| {
                tabs.service.report(key(2), State::Working);
                beta.call(1, LIST, json!({}));
                let ready =
                    accepted(1)["isError"] == false && agents(&a)[0]["arrives"] == "after_turn";
                tabs.service.report(key(2), State::Idle);
                ready
            });

            tabs.service.report(key(2), State::Working);
            for invalid in [invalid_first, !invalid_first] {
                if invalid {
                    alpha.call(
                        2,
                        LIST,
                        json!({"after":format!("m1-{}", run_id(&peer["to"]))}),
                    );
                    let error = rejected(2);
                    assert_eq!(error["isError"], true);
                    assert_eq!(
                        error["content"][0]["text"],
                        STRINGS.get("errors.addressPagination")
                    );
                } else {
                    beta.call(2, LIST, json!({}));
                    assert_eq!(accepted(2)["isError"], false);
                }
            }
            let sent = send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"));
            tabs.service.report(key(2), State::Done);
            if same_parent {
                assert_eq!(sent["arrives"], "after_turn");
                let last = if invalid_first { &mut beta } else { &mut alpha };
                let wake = lines(last.0.stderr.take().unwrap());
                let id = wake().strip_prefix("wake ").unwrap().to_owned();
                Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
            } else {
                assert_eq!(sent["arrives"], "needs_user");
                assert_eq!(agents(&a)[0]["arrives"], "needs_user");
                assert_eq!(available(alpha.0.stderr.as_ref().unwrap()), Some(0));
                assert_eq!(available(beta.0.stderr.as_ref().unwrap()), Some(0));
            }
        }
    }
}

#[test]
fn codex_unlinked_call_before_registration_cannot_wake_either_program() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let (first, _) = Client::mcp(&b, "mcp codex-wsl first 1");
    tabs.service.report(key(2), State::Working);
    let peer = other(&a, "after_turn");

    // The second program's tool reaches the service before its link.
    let list = || {
        let mut pipe = request(
            &b,
            json!({"op":"call","agent":"codex","thread":"main","tool":LIST,"args":{}}),
        );
        assert!(line(&mut pipe)["result"]["agents"].is_array());
    };
    list();
    let sent = send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"));
    let mut second = request(&b, json!({"op":"link","agent":"codex","owner":"w:7:123"}));
    let probe = line(&mut second)["probe"].as_u64().unwrap();
    let mut checked = request(&b, json!({"op":"checked","id":probe,"clear":true}));
    assert_eq!(line(&mut checked), json!({}));
    list();
    tabs.service.report(key(2), State::Done);
    assert_eq!(agents(&a)[0]["arrives"], "needs_user");
    assert_eq!(sent["arrives"], "needs_user");
    assert_eq!(available(&second), Some(0));
    assert_eq!(available(first.0.stderr.as_ref().unwrap()), Some(0));

    tabs.service.report(key(2), State::Working);
    list();
    tabs.service.report(key(2), State::Done);
    let id = line(&mut second)["wake"].as_u64().unwrap();
    let mut go = request(&b, json!({"op":"go","id":id,"thread":"main"}));
    assert_eq!(line(&mut go)["go"], true);
    assert_eq!(available(first.0.stderr.as_ref().unwrap()), Some(0));
}

#[test]
fn a_program_that_calls_again_is_woken_instead_of_a_newer_one() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut older = Client::new(&b, "mcp codex-wsl older 1");
    let reply = older.replies();
    let wake = lines(older.0.stderr.take().unwrap());
    other(&a, "needs_user");
    let (mut newer, _reply) = Client::mcp(&b, "mcp codex-wsl newer 1");
    let other_wake = lines(newer.0.stderr.take().unwrap());
    // Nothing shows when the service has taken up a second program.
    thread::sleep(Duration::from_millis(500));
    tabs.service.report(key(2), State::Working);
    let peer = other(&a, "after_turn");
    send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"));
    tabs.service.report(key(2), State::Done);
    assert!(other_wake().starts_with("wake "));

    // The user suspended the newer one and continued the older one.
    tabs.service.prompt(key(2));
    tabs.service.report(key(2), State::Working);
    older.call(
        1,
        SEND,
        json!({"to":format!("a0-{}", run_id(&peer["to"])), "text":STRINGS.get("payload.nobody")}),
    );
    assert_eq!(reply(1)["isError"], true);
    send(
        &a,
        &other(&a, "after_turn")["to"],
        STRINGS.get("payload.secondNumberWord"),
    );
    tabs.service.report(key(2), State::Done);
    assert!(wake().starts_with("wake "));
}

#[test]
fn overlapping_links_keep_the_new_servers_wake_pipe() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let old = link(&b);
    tabs.service.report(key(2), State::Working);
    let previous = other(&a, "after_turn");
    assert_eq!(previous["agent"], STRINGS.get("claude_agent_label"));

    let mut codex = Client::new(&b, "mcp codex-wsl main 1");
    let reply = codex.replies();
    let wake = lines(codex.0.stderr.take().unwrap());
    assert_eq!(other(&a, "needs_user")["to"], previous["to"]);
    codex.call(1, LIST, json!({}));
    assert_eq!(reply(1)["isError"], true);
    assert_eq!(agents(&a)[0]["to"], previous["to"]);
    drop(old);
    codex.call(2, LIST, json!({}));
    assert_eq!(reply(2)["isError"], false);
    let current = other(&a, "after_turn");
    assert_eq!(current["agent"], "Codex");
    assert_ne!(current["to"], previous["to"]);
    send(&a, &current["to"], "next");
    tabs.service.report(key(2), State::Done);
    let id = wake().strip_prefix("wake ").unwrap().to_owned();
    Client::new(&b, &format!("go {id} main")).exit(0, TIMEOUT);
}

#[test]
fn claude_calls_from_before_clear_cannot_act_in_the_new_conversation() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut claude = Client::new(&b, "mcp claude");
    let reply = claude.replies();
    let before = |session: &str, tool_id: &str| {
        let mut hook = Client::new(&b, "use");
        hook.send(json!({"session_id":session,"tool_use_id":tool_id}));
        hook.exit(0, TIMEOUT);
    };
    for name in [READ, SEND, LIST] {
        before("old", name);
    }
    claude.call(1, READ, json!({"wait_seconds":100}));
    let peer = other(&a, "now");
    let sender = agents(&b)[0]["to"].clone();
    let mut clear = Client::new(&b, "rest");
    clear.send(json!({"hook_event_name":"SessionStart","source":"clear","session_id":"new"}));
    // The old wait ends only once the new session is in effect.
    assert_eq!(reply(1)["isError"], true);
    send(&a, &peer["to"], STRINGS.get("payload.newConversation"));
    let mut invoke = |id: u64, name: &str, args: Value, tool_id: &str| {
        claude.send(
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":name,"arguments":args,"_meta":{"claudecode/toolUseId":tool_id}
            }}),
        );
        reply(id)
    };
    let read = invoke(2, READ, json!({}), READ);
    let send = invoke(
        3,
        SEND,
        json!({"to":sender,"text":STRINGS.get("payload.late")}),
        SEND,
    );
    let list = invoke(4, LIST, json!({}), LIST);
    for result in [read, send, list] {
        assert_eq!(result["isError"], true, "{result}");
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("errors.conversation"))
        );
    }
    let page = tabs.service.page();
    assert_eq!(page["list"].as_array().unwrap().len(), 1);
    assert_eq!(page["list"][0]["state"], "unread");
    before("new", "new-read");
    let result = invoke(5, READ, json!({}), "new-read");
    assert_eq!(result["isError"], false);
    let content: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        content["messages"][0]["text"],
        STRINGS.get("payload.newConversation")
    );
}

#[test]
fn both_reads_wait_and_cancellation_and_a_new_session_release_them() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut client = Client::new(&b, "mcp claude");
    let read = lines(client.0.stdout.take().unwrap());
    let reply = || serde_json::from_str::<Value>(&read()).unwrap();
    assert_eq!(
        line(&mut request(&b, json!({"op":"use","session":"old"}))),
        json!({})
    );
    client.call(1, READ, json!({"wait_seconds":100}));
    other(&a, "now");
    client
        .send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}));
    let peer = other(&a, "needs_user");
    client.call(2, READ, json!({"wait_seconds":100}));
    other(&a, "now");
    client.call(3, READ, json!({"wait_seconds":100}));
    send(&a, &peer["to"], STRINGS.get("payload.firstNumberWord"));
    let first = reply();
    let id = first["id"].as_u64().unwrap();
    assert!(matches!(id, 2 | 3));
    assert_eq!(first["result"]["isError"], false);
    let content: Value =
        serde_json::from_str(first["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        content["messages"][0]["text"],
        STRINGS.get("payload.firstNumberWord")
    );
    other(&a, "now");
    assert_eq!(
        line(&mut request(&b, json!({"op":"use","session":"new"}))),
        json!({})
    );
    let ended = reply();
    assert_eq!(ended["id"], if id == 2 { 3 } else { 2 });
    assert_eq!(ended["result"]["isError"], true);
    assert!(
        ended["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("payload.endedConversation"))
    );
}

#[test]
fn a_replacement_hook_can_wake_after_the_previous_reader_disappears() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let _link = link(&b);
    tabs.service.report(key(2), State::Working);
    let hook = || request(&b, json!({"op":"rest","session":"chat","source":"stop"}));
    let first = hook();
    let peer = other(&a, "now");
    let second = hook();
    until(|| available(&first).is_none());
    drop(second);
    send(&a, &peer["to"], "wake");
    assert_eq!(line(&mut hook()), json!({"wake":0,"locale":"ja"}));
    assert_eq!(call(&b, READ, json!({}))["messages"][0]["text"], "wake");
}

#[test]
fn killing_the_reader_before_or_after_delivery_preserves_the_message() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut client = Client::new(&b, "mcp claude");
    client.call(1, READ, json!({"wait_seconds":100}));
    let peer = other(&a, "now");
    client.kill();
    other(&a, "needs_user");
    assert_eq!(
        send(&a, &peer["to"], STRINGS.get("payload.stillHere"))["arrives"],
        "needs_user"
    );
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");

    let mut blocked = Client::new(&b, "mcp claude");
    // Block stdout after the helper has read the result but before it can acknowledge.
    blocked.call("x".repeat(1024 * 1024), READ, json!({}));
    let out = blocked.0.stdout.as_ref().unwrap();
    until(|| available(out).unwrap() > 0);
    assert_eq!(tabs.service.page()["list"][0]["state"], "read");
    blocked.kill();
    until(|| tabs.service.page()["list"][0]["state"] == "unread");
    let (mut next, reply) = Client::mcp(&b, "mcp claude");
    next.call(1, READ, json!({}));
    assert_eq!(
        reply(1)["messages"][0]["text"],
        STRINGS.get("payload.stillHere")
    );
}

#[test]
fn a_slow_or_cancelled_stdout_write_settles_only_after_delivery() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    agents(&b);
    let peer = other(&a, "needs_user");
    send(&a, &peer["to"], STRINGS.get("payload.once"));
    let mut blocked = Client::new(&b, "mcp claude");
    let id = "x".repeat(1024 * 1024);
    blocked.call(id.as_str(), READ, json!({}));
    let out = blocked.0.stdout.as_ref().unwrap();
    until(|| available(out).unwrap() > 0);
    thread::sleep(Duration::from_secs(11));
    assert_eq!(tabs.service.page()["list"][0]["state"], "read");
    let read = lines(blocked.0.stdout.take().unwrap());
    assert!(read().contains(STRINGS.get("payload.once")));
    blocked.call(2, READ, json!({}));
    assert!(!read().contains(STRINGS.get("payload.once")));

    send(&a, &peer["to"], STRINGS.get("payload.cancelled"));
    let mut cancelled = Client::new(&b, "mcp claude");
    cancelled.call(id.as_str(), READ, json!({}));
    let out = cancelled.0.stdout.as_ref().unwrap();
    until(|| available(out).unwrap() > 0);
    cancelled.send(
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}}),
    );
    // The receipt must be withdrawn before anyone drains the partial reply.
    until(|| tabs.service.page()["list"][0]["state"] == "unread");
    cancelled.call(3, READ, json!({"wait_seconds":100}));
    until(|| tabs.service.page()["list"][0]["state"] == "read");
    let read = lines(cancelled.0.stdout.take().unwrap());
    assert!(read().contains(STRINGS.get("payload.cancelled")));
    assert!(read().contains(STRINGS.get("payload.cancelled")));
}

#[test]
fn codex_cancel_a_partial_read_while_ping_waits_for_stdout() {
    cancel_blocked_read(true);
}

#[test]
fn codex_cancel_a_read_waiting_for_a_partial_ping_to_finish() {
    cancel_blocked_read(false);
}

fn cancel_blocked_read(read_first: bool) {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let mut client = Client::new(&b, "mcp codex-wsl main 1");
    tabs.service.report(key(2), State::Working);
    let peer = other(&a, "after_turn");
    let large = format!("{}\n", "x".repeat(256)).repeat(4096);
    let id = if read_first {
        large.as_str()
    } else {
        STRINGS.get("payload.pending")
    };
    let ping = |id: &str| json!({"jsonrpc":"2.0","id":id,"method":"ping","params":{}});
    let cancel = |id: &str| {
        json!({
            "jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}
        })
    };
    let partial = |client: &Client| {
        let stdout = client.0.stdout.as_ref().unwrap();
        until(|| available(stdout).unwrap() > 0);
        assert!(available(stdout).unwrap() < large.len());
    };

    // Start the waiting reader first so the ping can fill stdout before
    // delivery without blocking dispatch of the read itself.
    client.call(id, READ, json!({"wait_seconds":100}));
    other(&a, "now");
    if !read_first {
        client.send(ping(&large));
        partial(&client);
    }
    let sent = send(&a, &peer["to"], STRINGS.get("payload.cancelled"));
    until(|| tabs.service.page()["list"][0]["state"] == "read");
    if read_first {
        partial(&client);
        for method in ["tools/list", "ping", "unknown"] {
            client.send(json!({"jsonrpc":"2.0","id":method,"method":method}));
            client.send(cancel(method));
        }
        client.send(ping("next"));
        client.send(json!({"jsonrpc":"2.0","id":"list","method":"tools/list"}));
        client.send(json!({"jsonrpc":"2.0","id":"other","method":"unknown"}));
    } else {
        // Let the worker receive the result and queue behind the ping.
        thread::sleep(Duration::from_millis(30));
    }
    // The rollback proves that all earlier cancellations were processed
    // before we resume reading stdout.
    client.send(cancel(id));
    let start = Instant::now();
    if !read_first {
        client.send(ping("next"));
    }
    until(|| {
        assert!(
            start.elapsed() < Duration::from_millis(1150),
            "{}",
            STRINGS.get("errors.receiptHeld")
        );
        tabs.service.page()["list"][0]["state"] == "unread"
    });
    if read_first {
        client.send(ping("last"));
    }

    let read = lines(client.0.stdout.take().unwrap());
    let reply = || serde_json::from_str::<Value>(&read()).unwrap();
    let check_message = |response: &Value| {
        assert_eq!(response["result"]["isError"], false);
        let body: Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["messages"][0]["id"], sent["id"]);
        assert_eq!(
            body["messages"][0]["text"],
            STRINGS.get("payload.cancelled")
        );
    };
    let first = reply();
    assert!(first["id"] == large);
    assert_eq!(first["jsonrpc"], "2.0");
    if read_first {
        check_message(&first);
    } else {
        assert_eq!(first["result"], json!({}));
    }
    // A cancelled writer might otherwise emit its stale line after the ping.
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":"next","result":{}}));
    if read_first {
        let list = reply();
        assert_eq!(list["id"], "list");
        assert_eq!(list["jsonrpc"], "2.0");
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 4);
        for name in [LIST, SEND, READ, REVISE] {
            assert!(tools.iter().any(|tool| tool["name"] == name));
        }
        assert_eq!(
            reply(),
            json!({"jsonrpc":"2.0","id":"other","error":{
                "code":-32601,"message":STRINGS.get("errors.methodNotFound")
            }})
        );
        assert_eq!(reply(), json!({"jsonrpc":"2.0","id":"last","result":{}}));
    }
    thread::sleep(Duration::from_millis(75));
    client.send(ping("later"));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":"later","result":{}}));
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");
    client.call("again", READ, json!({}));
    let next = reply();
    assert_eq!(next["id"], "again");
    check_message(&next);
}

#[test]
fn a_full_batch_fits_in_the_pipe_before_the_client_reads() {
    for (text, split) in [
        (STRINGS.get("payload.cat").repeat(600), false),
        (STRINGS.get("payload.crab").repeat(600), true),
    ] {
        let tabs = Tabs::new();
        let a = tabs.open(1);
        let b = tabs.open(2);
        agents(&b);
        let peer = other(&a, "needs_user");
        for _ in 0..2 {
            tabs.service.enter(key(1));
            for _ in 0..10 {
                send(&a, &peer["to"], &text);
            }
        }

        // Reject the read without draining even one byte of the reply.
        let mut pipe = tool(&b, READ, json!({}));
        until(|| available(&pipe).unwrap() >= 36_000);
        let buffered = available(&pipe).unwrap();
        let pending = tabs.service.page();
        pipe.write_all(b"{\"got\":false}\n").unwrap();
        until(|| {
            let page = tabs.service.page();
            let list = page["list"].as_array().unwrap();
            list.len() == 20 && list.iter().all(|m| m["state"] == "unread")
        });
        let reply = line(&mut pipe);
        assert_eq!(buffered, reply.to_string().len() + 1); // Includes the newline.
        let first = &reply["result"];
        let messages = first["messages"].as_array().unwrap();
        let n = messages.len();
        if split {
            assert!((1..20).contains(&n));
        } else {
            assert_eq!(n, 20);
        }
        assert_eq!(first["more"], 20 - n);
        let list = pending["list"].as_array().unwrap();
        assert_eq!(list.len(), 20);
        for (i, m) in list.iter().rev().enumerate() {
            assert_eq!(m["state"], if i < n { "read" } else { "unread" });
        }

        assert_eq!(call(&b, READ, json!({})), *first);
        let second = call(&b, READ, json!({}));
        let rest = second["messages"].as_array().unwrap();
        assert_eq!(rest.len(), 20 - n);
        assert_eq!(second["more"], 0);
        for result in [first, &second] {
            assert!(result.to_string().len() <= 44 * 1024);
        }
        for (i, m) in messages.iter().chain(rest).enumerate() {
            assert_eq!(m["id"], format!("m{}-{}", i + 1, run_id(&peer["to"])));
            assert_eq!(m["text"], text);
        }
    }
}

#[test]
fn tokens_end_with_a_tab_and_never_return_on_a_new_generation() {
    let tabs = Tabs::new();
    let first = tabs.open(1);
    let (token, pipe) = first.split_once(',').unwrap();
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(pipe.starts_with(&format!(r"\\.\pipe\tavluk-agents-{}-", std::process::id())));
    let wrong = format!("{:032x},{pipe}", 0);
    let mut watcher = Client::new(&wrong, "mcp claude");
    let reply = watcher.replies();
    watcher.call(1, LIST, json!({}));
    assert_eq!(reply(1)["isError"], true);
    let off = |address| {
        assert_eq!(
            line(&mut tool(address, LIST, json!({}))),
            json!({"error":"off"})
        )
    };
    off(&wrong);
    agents(&first);
    tabs.service.close(key(1));
    off(&first);
    let second = tabs
        .service
        .open(Key {
            id: 1,
            generation: 2,
        })
        .unwrap();
    assert_ne!(first, second);
    tabs.service.close(key(1));
    off(&first);
    assert_eq!(agents(&second), json!([]));
    assert!(watcher.0.try_wait().unwrap().is_none());
    tabs.service.stop();
    watcher.exit(0, SECOND);
}

#[test]
fn changing_range_and_moving_tabs_use_the_latest_layout_and_keep_the_history() {
    let tabs = Tabs::new();
    let mut page = Watcher::new(tabs.dir.path());
    let a = tabs.open(1);
    let b = tabs.open(2);
    let initial = tabs.event();
    agents(&b);
    let peer = other(&a, "needs_user");
    send(&a, &peer["to"], STRINGS.get("payload.first"));
    let posted = tabs.event();
    assert!(posted.duration_since(initial) >= Duration::from_millis(100));
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");
    tabs.places.lock().unwrap().get_mut(&2).unwrap().group_id = 9;
    tabs.set("[agents]\nmessages = 'group'");
    assert_eq!(agents(&a), json!([]));
    let moved = tabs.event();
    assert!(moved.duration_since(posted) >= Duration::from_millis(100));
    assert_eq!(tabs.service.page()["list"][0]["state"], "undelivered");
    assert!(page.refresh().unwrap().is_some());
    {
        let mut layout = tabs.places.lock().unwrap();
        let place = layout.get_mut(&2).unwrap();
        place.group_id = 1;
        place.tab = STRINGS.get("layout.changedTabName").into();
    }
    assert_eq!(agents(&a)[0]["tab"], STRINGS.get("layout.changedTabName"));
    send(&a, &peer["to"], STRINGS.get("payload.second"));
    tabs.places.lock().unwrap().get_mut(&1).unwrap().group_id = 2;
    until(|| tabs.service.page()["list"][0]["state"] == "undelivered");
    let page = tabs.service.page();
    assert_eq!(
        page["list"][0]["to"]["name"],
        STRINGS.get("layout.changedTabName")
    );
    assert_eq!(page["list"][1]["to"]["name"], "tab2");
}

#[test]
fn a_missing_or_unreadable_file_and_a_syntax_error_keep_the_current_setting() {
    let tabs = Tabs::new();
    let address = tabs.open(1);
    let file = tabs.dir.path().join("tavluk.toml");
    fs::remove_file(&file).unwrap();
    agents(&address);
    assert!(!file.exists());
    // An editor can empty the file first and write it a moment later.
    fs::write(&file, "").unwrap();
    agents(&address);
    fs::write(&file, "[terminal]\nfont_size = 16\n").unwrap();
    agents(&address);
    for text in [&[255, 254][..], b"[agents"] {
        tabs.set(text);
        agents(&address);
        assert_eq!(fs::read(&file).unwrap(), text);
        assert_eq!(fs::read_dir(tabs.dir.path()).unwrap().count(), 1);
    }
    tabs.set("[agents]\nmessages = true");
    assert_eq!(
        line(&mut tool(&address, LIST, json!({}))),
        json!({"error":"off"})
    );
    assert_eq!(tabs.service.page()["on"], false);
}

#[test]
fn the_setting_of_a_new_tab_decides_when_its_agent_may_write() {
    for locale in ["ja", "en"] {
        for mode in ["mcp claude", "mcp codex-wsl"] {
            // A previous agent's link can outlive its process and block the next caller.
            let tabs = Tabs::new();
            let own = tabs.open(1);
            let off = "[agents]\nmessages = 'all'\nauto_send = false";
            tabs.set(off);
            let asked = tabs.open(2);
            // An editor can empty the file first and write it a moment later.
            fs::write(tabs.dir.path().join("tavluk.toml"), "").unwrap();
            let emptied = tabs.open(3);
            tabs.set(off);
            for (address, alone) in [(own, true), (asked, false), (emptied, false)] {
                let mut client = Client::start(
                    Command::new(AGENT)
                        .args(mode.split_whitespace())
                        .env("TAVLUK_MESSAGES", &address)
                        .env("TAVLUK_LANGUAGE", locale),
                );
                let reply = client.replies();
                client.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
                let init = reply(0);
                let text = init["instructions"].as_str().unwrap();
                let first = text.lines().next().unwrap();
                assert!(first.chars().count() <= 250);
                assert_eq!(
                    first.contains(STRINGS.get("instructions.japaneseMessage")),
                    locale == "ja"
                );
                assert!(first.starts_with(STRINGS.get("instructions.englishMessage")));
                assert_eq!(
                    first.contains(STRINGS.get("instructions.autonomous")),
                    alone
                );
                if !alone {
                    let exchange =
                        AgentText::Exchange.in_locale(Locale::from_code(locale).unwrap());
                    let on_request = STRINGS.get("instructions.onRequest");
                    assert_eq!(first, format!("{exchange} {on_request}"));
                }
                assert!(text.contains(STRINGS.get("instructions.noPermission")));
                client.call(1, LIST, json!({}));
                let result = reply(1);
                assert_eq!(result["isError"], false, "{locale} {mode}: {result}");
            }
        }
    }
}

#[test]
fn interrupted_read_off_keeps_the_receipt_until_stdout_flushes_or_the_call_is_cancelled() {
    for cancel in [true, false] {
        let tabs = Tabs::new();
        let a = tabs.open(1);
        let b = tabs.open(2);
        let mut client = Client::new(&b, "mcp claude");
        send(
            &a,
            &other(&a, "needs_user")["to"],
            STRINGS.get("payload.inFlight"),
        );
        // The id fills stdout before the helper can acknowledge the result.
        let id = "x".repeat(1024 * 1024);
        client.call(id.as_str(), READ, json!({}));
        let stdout = client.0.stdout.as_ref().unwrap();
        until(|| available(stdout).unwrap() > 0);
        assert_eq!(tabs.service.page()["list"][0]["state"], "read");
        tabs.set("[agents]\nmessages = 'off'");
        assert_eq!(line(&mut tool(&b, LIST, json!({}))), json!({"error":"off"}));
        if cancel {
            client.send(
                json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}}),
            );
            until(|| tabs.service.page()["list"][0]["state"] == "undelivered");
        }
        let read = lines(client.0.stdout.take().unwrap());
        assert!(read().contains(STRINGS.get("payload.inFlight")));
        client.call(2, READ, json!({}));
        let next: Value = serde_json::from_str(&read()).unwrap();
        assert_eq!(next["result"]["isError"], true);
        let state = if cancel { "undelivered" } else { "read" };
        assert_eq!(tabs.service.page()["list"][0]["state"], state);
    }
}

#[test]
fn turning_messages_off_ends_waits_and_hooks_but_keeps_links_alive() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    tabs.event();
    let mut reader = Client::new(&a, "mcp claude");
    let reply = reader.replies();
    let _link = link(&b);
    let mut rest = Client::new(&b, "rest");
    tabs.service.report(key(2), State::Working);
    rest.send(json!({"session_id":"chat","hook_event_name":"Stop"}));
    reader.call(1, READ, json!({"wait_seconds":100}));
    other(&b, "now");
    other(&a, "now");
    let start = Instant::now();
    tabs.set("[agents]\nmessages = 'off'");
    tabs.event();
    assert!(start.elapsed() < SECOND);
    assert_eq!(tabs.service.page()["on"], false);
    assert_eq!(reply(1)["isError"], true);
    rest.exit(0, SECOND);
    reader.call(2, LIST, json!({}));
    assert_eq!(reply(2)["isError"], true);
    assert!(tabs.service.open(key(3)).is_none());
    tabs.set("[agents]\nmessages = 'all'\n");
    // A tab opened before the next sweep already has a valid address.
    agents(&tabs.open(3));
    tabs.event();
    assert_eq!(tabs.service.page()["on"], true);
    assert_eq!(line(&mut tool(&a, LIST, json!({}))), json!({"error":"off"}));
    assert_ne!(tabs.open(1), a);
}

#[test]
fn a_partial_receipt_does_not_extend_the_deadline() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let b = tabs.open(2);
    agents(&b);
    send(
        &a,
        &other(&a, "needs_user")["to"],
        STRINGS.get("payload.pending"),
    );
    let mut pipe = tool(&b, READ, json!({}));
    let start = Instant::now();
    assert_eq!(
        line(&mut pipe)["result"]["messages"][0]["text"],
        STRINGS.get("payload.pending")
    );
    thread::sleep(Duration::from_secs(4));
    pipe.write_all(b"{\"got\":true}").unwrap();
    until(|| available(&pipe).is_none());
    assert!((Duration::from_secs(9)..Duration::from_secs(12)).contains(&start.elapsed()));
    assert_eq!(tabs.service.page()["list"][0]["state"], "unread");
}

#[test]
fn another_program_cannot_create_the_first_pipe_instance() {
    if let Ok(name) = env::var("TAVLUK_TEST_PIPE") {
        let name = HSTRING::from(name);
        unsafe {
            let handle = CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                256 * 1024,
                256 * 1024,
                0,
                None,
            );
            if !handle.is_invalid() {
                drop(File::from_raw_handle(handle.0));
                panic!("{}", STRINGS.get("second_owner"));
            }
            assert_eq!(
                io::Error::last_os_error().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        return;
    }
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let (_, name) = a.split_once(',').unwrap();
    let mut owner = Command::new(env::current_exe().unwrap());
    owner
        .args([
            "--exact",
            "another_program_cannot_create_the_first_pipe_instance",
        ])
        .env("TAVLUK_TEST_PIPE", name);
    assert!(owner.status().unwrap().success());
    agents(&a);
    assert!(owner.status().unwrap().success());
}

#[test]
fn silent_and_incomplete_clients_do_not_delay_calls_or_shutdown() {
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let silent = connect(&a);
    let mut half = connect(&a);
    half.write_all(b"{\"op\":").unwrap();
    let mut large = connect(&a);
    large.write_all(&vec![b'x'; 64 * 1024 + 1]).unwrap();
    until(|| available(&large).is_none());
    let start = Instant::now();
    assert_eq!(agents(&a), json!([]));
    assert!(start.elapsed() < SECOND);
    assert_eq!(available(&half), Some(0));
    assert_eq!(available(&silent), Some(0));
    let start = Instant::now();
    tabs.service.stop();
    tabs.service.stop();
    assert!(start.elapsed() < SECOND);
    assert!(available(&silent).is_none() && available(&half).is_none());
    let (_, name) = a.split_once(',').unwrap();
    assert!(File::options().read(true).write(true).open(name).is_err());
}

#[test]
fn shutdown_releases_the_installation_with_every_kind_of_connection_open() {
    let tabs = Tabs::new();
    let bin = tabs.install();
    let exe = bin.join("tavluk-agent.exe");
    let a = tabs.open(1);
    let b = tabs.open(2);
    let c = tabs.open(3);
    let d = tabs.open(4);
    let e = tabs.open(5);
    let mut claude = Client::agent(&exe, &a, "mcp claude");
    claude.call(1, READ, json!({"wait_seconds":100}));
    other(&b, "now");
    let mut codex = Client::agent(&exe, &c, "mcp codex");
    let mut wsl = Client::agent(&exe, &d, "mcp codex-wsl");
    let linked = link(&b);
    let mut rest = Client::agent(&exe, &b, "rest");
    rest.send(json!({"session_id":"chat","source":"startup"}));
    tabs.service.report(key(2), State::Idle);
    until(|| {
        let peers = agents(&a);
        peers.as_array().unwrap().len() == 3 && peers[0]["arrives"] == "now"
    });
    let idle = connect(&a);
    let none = request(&b, json!({"op":"link","agent":"none"}));
    let mut receipt = tool(&e, READ, json!({}));
    assert_eq!(line(&mut receipt)["result"]["messages"], json!([]));
    tabs.service.report(key(4), State::Done);
    let retry = request(
        &d,
        json!({"op":"call","agent":"codex","thread":"main","tool":LIST,"args":{}}),
    );
    wsl.send(json!({"jsonrpc":"2.0","id":"x".repeat(1024 * 1024),"method":"ping"}));
    until(|| available(wsl.0.stdout.as_ref().unwrap()).unwrap() > 0);
    for child in [&mut claude, &mut codex, &mut wsl, &mut rest] {
        assert!(child.0.try_wait().unwrap().is_none());
    }
    let start = Instant::now();
    tabs.service.stop();
    for child in [&mut claude, &mut codex, &mut wsl, &mut rest] {
        child.exit(0, SECOND.saturating_sub(start.elapsed()));
    }
    assert!(start.elapsed() < SECOND);
    for pipe in [idle, none, linked, receipt, retry] {
        assert!(available(&pipe).is_none());
    }
    assert!(update::blockers(&bin).unwrap().is_empty());
}

#[test]
fn shutdown_stops_the_wsl_wrapper_and_its_running_queue_command() {
    let tabs = Tabs::new();
    let bin = tabs.install();
    fs::write(
        bin.join("codex-mcp.bash"),
        include_str!("../resources/shell/codex-mcp.bash"),
    )
    .unwrap();
    fs::create_dir_all(bin.join("sessions/test")).unwrap();
    fs::write(
        bin.join("sessions/test/rollout-main.jsonl"),
        b"{\"payload\":{\"id\":\"main\",\"session_id\":\"main\"}}\n",
    )
    .unwrap();
    // Only a writer identifies a live session. Keep the existing metadata
    // intact while the copy of Bash named codex runs this script for queue.
    fs::write(bin.join("queue"), "echo $$ > running\nexec sleep 30\n").unwrap();
    let a = tabs.open(1);
    let b = tabs.open(2);
    let script = r#"
set -eu
cd "$TAVLUK_BIN"
export CODEX_HOME=$PWD
cp "$BASH" codex
./codex -c 'exec 9>>sessions/test/rollout-main.jsonl; bash codex-mcp.bash; exit $?'
pid=$(cat running)
for ((i=0; i<80; i++)); do
    if ! kill -0 "$pid" 2>/dev/null || grep -q ') Z ' "/proc/$pid/stat" 2>/dev/null; then exit 0; fi
    sleep 0.01
done
exit 1
"#;
    let mut wsl = Client::start(
        Command::new("wsl.exe")
            .args(["--exec", "bash", "-c", script])
            .env("TAVLUK_BIN", &bin)
            .env("TAVLUK_MESSAGES", &b)
            .env("WSLENV", "TAVLUK_BIN/p:TAVLUK_MESSAGES"),
    );
    tabs.service.report(key(2), State::Done);
    let peer = other(&a, "now");
    send(&a, &peer["to"], "wake");
    until(|| fs::metadata(bin.join("running")).is_ok_and(|m| m.len() > 0));
    let start = Instant::now();
    tabs.service.stop();
    wsl.exit(0, SECOND.saturating_sub(start.elapsed()));
    assert!(start.elapsed() < SECOND);
    assert!(update::blockers(&bin).unwrap().is_empty());
}

#[test]
fn enter_in_a_tab_allows_more_messages_and_its_end_closes_the_address() {
    if env::var("TAVLUK_TEST_TAB").as_deref() == Ok("idle") {
        fs::write("address.tmp", env::var("TAVLUK_MESSAGES").unwrap()).unwrap();
        fs::rename("address.tmp", "address").unwrap();
        until(|| Path::new("stop").exists());
        return;
    }
    let tabs = Tabs::new();
    let b = tabs.open(2);
    let app = Sessions::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"))
        .with_messages(tabs.service.clone())
        .with_notifications(Path::new(AGENT).parent().unwrap().into());
    let epoch = app.attach().epoch;
    let launch = Launch {
        command: format!(
            r#""{}" --exact enter_in_a_tab_allows_more_messages_and_its_end_closes_the_address"#,
            env::current_exe().unwrap().display()
        ),
        env: vec![("TAVLUK_TEST_TAB".into(), "idle".into())],
        cwd: tabs.dir.path().into(),
    };
    app.launch(epoch, key(1), Shell::PowerShell, (100, 30), launch)
        .unwrap();
    let file = tabs.dir.path().join("address");
    until(|| file.exists());
    let a = fs::read_to_string(file).unwrap();
    agents(&b);
    let peer = other(&a, "needs_user");
    let send = || {
        let args = json!({"to":peer["to"], "text":STRINGS.get("payload.hello")});
        line(&mut tool(&a, SEND, args))
    };
    for _ in 0..10 {
        assert!(send().get("result").is_some());
    }
    assert!(send()["error"].as_str().unwrap().contains("Enter"));
    assert!(app.input(epoch, key(1), b"x".to_vec(), false).unwrap());
    assert!(app.input(epoch, key(1), b"\r".to_vec(), true).unwrap());
    assert!(send().get("error").is_some());
    assert!(app.input(epoch, key(1), b"\r".to_vec(), false).unwrap());
    assert!(send().get("result").is_some());
    fs::write(tabs.dir.path().join("stop"), []).unwrap();
    // The tab stays open with the last output of its program.
    until(|| line(&mut tool(&a, LIST, json!({}))) == json!({"error":"off"}));
    app.close(epoch, key(1)).unwrap();
}

fn output() {
    unsafe {
        SetConsoleMode(
            GetStdHandle(STD_OUTPUT_HANDLE).unwrap(),
            ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        )
        .unwrap();
    }
    let address = env::var("TAVLUK_MESSAGES").unwrap();
    agents(&address);
    until(|| Path::new("start").exists());
    thread::spawn(move || {
        until(|| Path::new("again").exists());
        agents(&address);
    });
    let mut out = io::stdout().lock();
    out.write_all(b"\x1b]133;D\x1b\\\x1b]7501;state=blocked:id=sub\x1b\\")
        .unwrap();
    let padding = "x".repeat(256);
    for i in 0..4096 {
        write!(
            out,
            "\x1b]7501;state=working:x={padding}\x1b\\\x1b]7;round{i}\x1b\\"
        )
        .unwrap();
    }
}

#[test]
fn main_reports_folders_and_prompt_reach_the_desk_before_output_pauses() {
    if env::var("TAVLUK_TEST_TAB").as_deref() == Ok("output") {
        output();
        return;
    }
    let tabs = Tabs::new();
    let a = tabs.open(1);
    let app = Sessions::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"))
        .with_messages(tabs.service.clone())
        .with_notifications(Path::new(AGENT).parent().unwrap().into());
    let epoch = app.attach().epoch;
    let launch = Launch {
        command: format!(
            r#""{}" --exact main_reports_folders_and_prompt_reach_the_desk_before_output_pauses --nocapture"#,
            env::current_exe().unwrap().display()
        ),
        env: vec![("TAVLUK_TEST_TAB".into(), "output".into())],
        cwd: tabs.dir.path().into(),
    };
    app.launch(epoch, key(2), Shell::PowerShell, (100, 30), launch)
        .unwrap();
    let previous = other(&a, "needs_user");
    fs::write(tabs.dir.path().join("start"), []).unwrap();
    let mut output = vec![];
    let mut last = 0;
    while output.len() <= 512 * 1024 {
        let batch = app.transport.poll(epoch, last, &[]).unwrap();
        let number = |i| u32::from_le_bytes(batch[i..i + 4].try_into().unwrap());
        last = number(0);
        assert!(batch.len() > 4, "{}", STRINGS.get("tab_output_missing"));
        let mut i = 4;
        while i < batch.len() {
            let n = number(i + 9) as usize;
            match batch[i + 8] {
                0 => output.extend_from_slice(&batch[i + 13..i + 13 + n]),
                2 => {}
                _ => panic!("{}", STRINGS.get("unexpected_tab_exit")),
            }
            i += 13 + n;
        }
    }
    assert_eq!(agents(&a), json!([]));
    // No acknowledgement. The reader is still inside publish for this batch.
    fs::write(tabs.dir.path().join("again"), []).unwrap();
    let current = other(&a, "after_turn");
    assert_ne!(current["to"], previous["to"]);
    assert_eq!(current["state"], "working");
    let raw = String::from_utf8_lossy(&output);
    let folder = raw
        .rsplit("\x1b]7;")
        .find_map(|part| part.split_once("\x1b\\").map(|p| p.0))
        .unwrap();
    let round = |s: &str| s.strip_prefix("round").unwrap().parse::<u32>().unwrap();
    // The page may still wait for the end of the output that the desk has seen.
    assert!(round(current["folder"].as_str().unwrap()) >= round(folder));
    app.close(epoch, key(2)).unwrap();
    assert_eq!(agents(&a), json!([]));
}
