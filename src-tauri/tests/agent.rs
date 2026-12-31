#![cfg(windows)]

#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/agent.json"));

use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::PIPE_ACCESS_DUPLEX,
        System::{IO::CancelSynchronousIo, Pipes::*, Threading::*},
    },
    core::{GUID, HSTRING},
};

const AGENT: &str = env!("CARGO_BIN_EXE_tavluk-agent");
const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(16);

fn bounded<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let worker = thread::spawn(work);
    let start = Instant::now();
    while !worker.is_finished() {
        if start.elapsed() >= TIMEOUT {
            while !worker.is_finished() {
                unsafe {
                    let _ = CancelSynchronousIo(HANDLE(worker.as_raw_handle()));
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("{}", STRINGS.get("pipe_timeout"));
        }
        thread::sleep(Duration::from_millis(10));
    }
    worker.join().unwrap()
}

fn instance(name: &str) -> File {
    unsafe {
        let pipe = CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            256 * 1024,
            256 * 1024,
            0,
            None,
        );
        assert!(!pipe.is_invalid());
        File::from_raw_handle(pipe.0)
    }
}

struct Server {
    name: String,
    listening: File,
}

impl Server {
    fn new() -> Self {
        let name = format!(r"\\.\pipe\tavluk-agents-{:?}", GUID::new().unwrap());
        Self {
            listening: instance(&name),
            name,
        }
    }

    fn command(&self, args: &str) -> Command {
        let mut command = Command::new(AGENT);
        command
            .args(args.split_whitespace())
            .env("TAVLUK_LANGUAGE", "ja")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .env("TAVLUK_MESSAGES", format!("{TOKEN},{}", self.name));
        command
    }

    fn start(&self, args: &str) -> Client {
        Client::start(&mut self.command(args))
    }

    fn expect(&mut self, mut request: Value) -> Pipe {
        let file = self.listening.try_clone().unwrap();
        request["token"] = TOKEN.into();
        let pipe = bounded(move || {
            if let Err(error) = unsafe { ConnectNamedPipe(HANDLE(file.as_raw_handle()), None) } {
                assert_eq!(error.code(), ERROR_PIPE_CONNECTED.to_hresult());
            }
            let mut pipe = Pipe(BufReader::new(file));
            assert_eq!(pipe.read(), request);
            pipe
        });
        self.listening = instance(&self.name);
        pipe
    }

    fn quiet(&self) {
        thread::sleep(Duration::from_millis(750));
        let mut bytes = 0;
        unsafe {
            let _ = PeekNamedPipe(
                HANDLE(self.listening.as_raw_handle()),
                None,
                0,
                None,
                Some(&mut bytes),
                None,
            );
        }
        assert_eq!(bytes, 0, "{}", STRINGS.get("unexpected_request"));
    }
}

struct Pipe(BufReader<File>);

impl Pipe {
    fn send(&mut self, value: Value) {
        writeln!(self.0.get_mut(), "{value}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "{line:?}");
        serde_json::from_str(&line).unwrap()
    }

    fn got(mut self) {
        bounded(move || assert_eq!(self.read(), json!({"got":true})));
    }

    fn closed(mut self) {
        bounded(move || {
            let mut byte = [0];
            match self.0.read(&mut byte) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
                result => assert_eq!(result.unwrap(), 0),
            }
        });
    }
}

struct Client(Child);

impl Client {
    fn start(command: &mut Command) -> Self {
        Self(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    fn send(&mut self, input: Value) {
        writeln!(self.0.stdin.as_mut().unwrap(), "{input}").unwrap();
    }

    fn request(&mut self, id: impl Into<Value>, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","id":id.into(),"method":method,"params":params}));
    }

    fn cancel(&mut self, id: impl Into<Value>) {
        self.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id.into()}}));
    }

    fn wait_for_partial_stdout(&self) {
        let handle = HANDLE(self.0.stdout.as_ref().unwrap().as_raw_handle());
        let start = Instant::now();
        let mut bytes = 0;
        while bytes == 0 {
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(Duration::from_millis(20));
            unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut bytes), None) }.unwrap();
        }
        assert!(bytes < 1024 * 1024);
    }

    fn replies(&mut self) -> impl Fn() -> Value + use<> {
        let stdout = self.0.stdout.take().unwrap();
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let reply = serde_json::from_str(&line.unwrap()).unwrap();
                if send.send(reply).is_err() {
                    break;
                }
            }
        });
        move || receive.recv_timeout(TIMEOUT).unwrap()
    }

    fn exit(&mut self, code: i32, ms: u32) {
        unsafe {
            assert_eq!(
                WaitForSingleObject(HANDLE(self.0.as_raw_handle()), ms),
                WAIT_OBJECT_0
            );
        }
        assert_eq!(self.0.wait().unwrap().code(), Some(code));
    }

    fn hook(&mut self, code: i32, ms: u32) -> String {
        self.exit(code, ms);
        let out = std::io::read_to_string(self.0.stdout.take().unwrap()).unwrap();
        let err = std::io::read_to_string(self.0.stderr.take().unwrap()).unwrap();
        assert_eq!(
            err,
            if code == 2 {
                format!("{}\n", STRINGS.get("notice.japanese"))
            } else {
                String::new()
            }
        );
        out
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn discovery_handshake_tools_and_acknowledgements() {
    let mut server = Server::new();
    let mut client = server.start("mcp claude");
    let link = server.expect(json!({"op":"link","agent":"claude"}));
    let reply = client.replies();
    client.request(0, "server/discover", json!({}));
    let unknown = reply();
    assert_eq!(unknown["jsonrpc"], "2.0");
    assert_eq!(unknown["id"], 0);
    assert_eq!(unknown["error"]["code"], -32601);
    for version in ["2025-06-18", "2025-11-25", "older"] {
        client.request(1, "initialize", json!({"protocolVersion":version}));
        let init = reply();
        let result = &init["result"];
        assert_eq!(
            result["protocolVersion"],
            if version == "older" {
                "2025-11-25"
            } else {
                version
            }
        );
        assert_eq!(result["capabilities"], json!({"tools":{}}));
        assert_eq!(
            result["serverInfo"],
            json!({"name":"tavluk","version":env!("CARGO_PKG_VERSION")})
        );
        let instructions = result["instructions"].as_str().unwrap();
        let first = instructions.lines().next().unwrap();
        assert!(
            first.chars().count() <= 250
                && first.contains(STRINGS.get("instructions.japaneseMessage"))
        );
        assert!(
            instructions.contains(STRINGS.get("instructions.replyMayStart"))
                && instructions.contains(STRINGS.get("instructions.noPolling"))
        );
    }
    client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    client.request(2, "tools/list", json!({}));
    let list = reply();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    for (name, args, result) in [
        (
            "list_tab_agents",
            json!({}),
            json!({"agents":[{"to":"a2-0123456789abcdef"}]}),
        ),
        (
            "send_tab_message",
            json!({"to":"a2-0123456789abcdef","text":STRINGS.get("payload.multilineJapanese")}),
            json!({"id":"m7-0123456789abcdef","arrives":"now"}),
        ),
        (
            "read_tab_messages",
            json!({"wait_seconds":100}),
            json!({"messages":[{"text":STRINGS.get("payload.answer")}],"more":0}),
        ),
        (
            "revise_tab_message",
            json!({"id":"m7-0123456789abcdef","priority":"important"}),
            json!({"id":"m7-0123456789abcdef","priority":"important"}),
        ),
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        let description = tool["description"].as_str().unwrap();
        if matches!(name, "list_tab_agents" | "send_tab_message") {
            for hint in [
                "arrives",
                "now",
                "after_turn",
                "estimate",
                STRINGS.get("schema.deliveryEstimate"),
                STRINGS.get("schema.deliveryRead"),
                "needs_user",
            ] {
                assert!(description.contains(hint), "{description}");
            }
            assert_eq!(
                description.contains("tell_user"),
                name == "send_tab_message"
            );
        }
        if name == "list_tab_agents" {
            let schema = &tool["inputSchema"];
            assert_eq!(schema["required"], json!([]));
            let after = &schema["properties"]["after"];
            assert_eq!(after["type"], json!(["string", "null"]));
            assert_eq!(after["pattern"], "^a[1-9][0-9]{0,19}-[0-9a-f]{16}$");
            assert!(after["description"].as_str().unwrap().contains("next"));
            assert!(
                description.contains("next")
                    && description.contains(STRINGS.get("schema.paginationAfter"))
            );
        }
        if name == "read_tab_messages" {
            for field in [
                "send_tab_message",
                "sent_more",
                "wait_seconds=0",
                "sent_omitted",
                STRINGS.get("schema.repeatedNotices"),
                STRINGS.get("schema.firstNotices"),
                "failures_dropped",
            ] {
                assert!(description.contains(field));
            }
        }
        assert_eq!(
            tool["annotations"],
            json!({"readOnlyHint":name=="list_tab_agents","destructiveHint":false,"openWorldHint":false})
        );
        assert_eq!(tool["inputSchema"]["type"], "object");
        client.request(name, "tools/call", json!({"name":name,"arguments":args}));
        let mut call = server.expect(json!({"op":"call","agent":"claude","tool":name,"args":args}));
        call.0.get_mut().write_all(b"{\"result\":").unwrap();
        writeln!(call.0.get_mut(), "{result}}}").unwrap();
        let response = reply();
        assert_eq!(response["id"], name);
        assert_eq!(
            response["result"]["content"],
            json!([{"type":"text","text":result.to_string()}])
        );
        assert_eq!(response["result"]["isError"], false);
        call.got();
    }
    client.0.stdin.take();
    client.exit(0, 1000);
    link.closed();
}

#[test]
fn priority_schema_describes_three_levels_and_revision_requires_a_letter_id() {
    let mut server = Server::new();
    let mut client = server.start("mcp claude");
    let _link = server.expect(json!({"op":"link","agent":"claude"}));
    let reply = client.replies();
    client.request(1, "tools/list", json!({}));
    let list = reply();
    let tools = list["result"]["tools"].as_array().unwrap();
    let get = |name| tools.iter().find(|t| t["name"] == name).unwrap();

    let send = &get("send_tab_message")["inputSchema"];
    let priority = &send["properties"]["priority"];
    assert_eq!(send["required"], json!(["to", "text"]));
    assert_eq!(priority["default"], "normal");
    assert_eq!(priority["enum"], json!(["normal", "important", "urgent"]));

    let revise = &get("revise_tab_message")["inputSchema"];
    assert_eq!(revise["required"], json!(["id", "priority"]));
    assert!(revise["properties"]["priority"].get("default").is_none());
    assert_eq!(revise["properties"]["priority"]["enum"], priority["enum"]);
    assert_eq!(
        revise["properties"]["id"]["pattern"],
        "^m[1-9][0-9]{0,19}-[0-9a-f]{16}$"
    );
}

#[test]
fn sent_page_describes_and_forwards_the_inclusive_message_id() {
    let mut server = Server::new();
    let mut client = server.start("mcp claude");
    let _link = server.expect(json!({"op":"link","agent":"claude"}));
    let reply = client.replies();
    client.request(1, "tools/list", json!({}));
    let list = reply();
    let read = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "read_tab_messages")
        .unwrap();
    let schema = &read["inputSchema"];
    assert_eq!(schema["required"], json!([]));
    let from = &schema["properties"]["sent_from"];
    assert_eq!(from["type"], json!(["string", "null"]));
    assert_eq!(from["pattern"], "^m[1-9][0-9]{0,19}-[0-9a-f]{16}$");
    assert!(from["description"].as_str().unwrap().contains("sent_next"));
    let description = read["description"].as_str().unwrap();
    assert!(description.contains("sent_next") && description.contains("sent_from"));

    let args = json!({"sent_from":"m57-0123456789abcdef","wait_seconds":0});
    client.request(
        2,
        "tools/call",
        json!({"name":"read_tab_messages","arguments":args}),
    );
    let mut call = server.expect(json!({
        "op":"call","agent":"claude","tool":"read_tab_messages","args":args
    }));
    let result = json!({"messages":[],"more":0,"sent":[{"id":"m57-0123456789abcdef"}]});
    call.send(json!({"result":result}));
    let response = reply();
    assert_eq!(response["result"]["isError"], false);
    assert_eq!(response["result"]["content"][0]["text"], result.to_string());
    call.got();
}

#[test]
fn read_acknowledges_only_results_that_fit_in_one_text() {
    let mut server = Server::new();
    let mut client = server.start("mcp claude");
    let _link = server.expect(json!({"op":"link","agent":"claude"}));
    let reply = client.replies();
    for bytes in [45_056, 45_057, 45_055] {
        client.request(1, "tools/call", json!({"name":"read_tab_messages"}));
        let mut call = server
            .expect(json!({"op":"call","agent":"claude","tool":"read_tab_messages","args":{}}));
        // Count UTF-8 bytes and escapes in the text, without the MCP envelope.
        let mut result = json!({"messages":[{"text":STRINGS.get("payload.crabLine")}],"note":""});
        result["note"] = "x".repeat(bytes - result.to_string().len()).into();
        let text = result.to_string();
        assert_eq!(text.len(), bytes);
        call.send(json!({"result":result}));
        let response = reply();
        assert_eq!(response["id"], 1);
        let answer = &response["result"];
        if bytes <= 45_056 {
            assert_eq!(answer["isError"], false);
            assert_eq!(answer["content"], json!([{"type":"text","text":text}]));
            call.got();
        } else {
            assert_eq!(answer["isError"], true);
            let reason = answer["content"][0]["text"].as_str().unwrap();
            assert!(
                reason.contains(STRINGS.get("errors.tellUser"))
                    && reason.contains(STRINGS.get("errors.noRetry"))
            );
            call.closed();
        }
    }
}

#[test]
fn claude_tool_use_forwards_only_nonempty_string_ids_from_both_sources() {
    let mut server = Server::new();
    let mut client = server.start("mcp claude");
    let _link = server.expect(json!({"op":"link","agent":"claude"}));
    let reply = client.replies();
    for id in [json!("toolu_1"), json!(""), json!(42), Value::Null] {
        let mut hook = server.start("use");
        hook.send(json!({"session_id":"s","tool_use_id":id}));
        let mut used = json!({"op":"use","session":"s"});
        let mut called = json!({"op":"call","agent":"claude","tool":"list_tab_agents","args":{}});
        if id == "toolu_1" {
            used["tool_use_id"] = id.clone();
            called["tool_use_id"] = id.clone();
        }
        let mut pipe = server.expect(used);
        pipe.send(json!({}));
        pipe.closed();
        hook.exit(0, 5000);
        client.request(
            1,
            "tools/call",
            json!({"name":"list_tab_agents","_meta":{"claudecode/toolUseId":id}}),
        );
        let mut call = server.expect(called);
        call.send(json!({"result":{"agents":[]}}));
        assert_eq!(reply()["result"]["isError"], false);
        call.got();
    }
}

#[test]
fn codex_boundary_send_limit_includes_the_token_and_newline() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let _link = server.expect(json!({"op":"link","agent":"codex"}));
    let reply = client.replies();
    // The oversized request must leave the same pipe instance free for the next call.
    for size in [65_536, 65_537, 65_536] {
        let mut request = json!({
            "op":"call","agent":"codex","tool":"send_tab_message","thread":"main",
            "token":TOKEN,"args":{"to":"a1-0123456789abcdef","text":STRINGS.get("payload.crabLine")}
        });
        let padding = "x".repeat(size - format!("{request}\n").len());
        request["args"]["text"] = format!("{}{padding}", STRINGS.get("payload.crabLine")).into();
        assert_eq!(format!("{request}\n").len(), size);
        client.request(
            1,
            "tools/call",
            json!({
                "name":"send_tab_message","arguments":request["args"],
                "_meta":{"threadId":"main","sessionId":"main"}
            }),
        );
        if size == 65_536 {
            let mut call = server.expect(request);
            call.send(json!({"result":{"id":"m1-0123456789abcdef"}}));
            assert_eq!(reply()["result"]["isError"], false);
            call.got();
        } else {
            let response = reply();
            assert_eq!(response["result"]["isError"], true);
            let text = response["result"]["content"][0]["text"].as_str().unwrap();
            assert!(
                text.contains(STRINGS.get("errors.nothingSent"))
                    && text.contains(STRINGS.get("errors.tooLarge"))
                    && text.contains(STRINGS.get("errors.file")),
                "{text}"
            );
            server.quiet();
        }
    }
}

#[test]
fn codex_boundary_a_lost_send_reply_warns_against_sending_twice() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let _link = server.expect(json!({"op":"link","agent":"codex"}));
    let reply = client.replies();
    let args = json!({"to":"a1-0123456789abcdef","text":STRINGS.get("payload.hello")});
    client.request(
        1,
        "tools/call",
        json!({
            "name":"send_tab_message","arguments":args,
            "_meta":{"threadId":"main","sessionId":"main"}
        }),
    );
    drop(server.expect(json!({
        "op":"call","agent":"codex","tool":"send_tab_message","thread":"main","args":args
    })));
    let response = reply();
    assert_eq!(response["result"]["isError"], true);
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains(STRINGS.get("errors.unconfirmed"))
            && text.contains(STRINGS.get("errors.noResend")),
        "{text}"
    );

    for name in ["list_tab_agents", "read_tab_messages"] {
        client.request(
            name,
            "tools/call",
            json!({"name":name,"arguments":{},"_meta":{"threadId":"main","sessionId":"main"}}),
        );
        drop(server.expect(json!({
            "op":"call","agent":"codex","tool":name,"thread":"main","args":{}
        })));
        let response = reply();
        assert_eq!(response["result"]["isError"], true);
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains(name)
                && text.contains(STRINGS.get("errors.again"))
                && !text.contains(STRINGS.get("errors.resend")),
            "{text}"
        );
        if name == "read_tab_messages" {
            assert!(text.contains("wait_seconds=0"));
        }
    }
}

#[test]
fn codex_user_turn_requires_matching_metadata_from_the_main_conversation() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex");
    let _link = codex_link(&mut server, None);
    let reply = client.replies();
    let turn = |thread: &str, session: &str, trigger: Value| {
        json!({
            "thread_id":thread,"session_id":session,"turn_trigger":trigger
        })
    };
    for (thread, session) in [("child", "main"), ("", "")] {
        client.request(
            1,
            "tools/call",
            json!({"name":"list_tab_agents","_meta":{
                "threadId":thread,"sessionId":session,
                "x-codex-turn-metadata":turn(thread, session, json!("user"))
            }}),
        );
        assert_eq!(reply()["result"]["isError"], true);
    }

    let user = turn("main", "main", json!("user"));
    for (metadata, marked) in [
        (None, false),
        (Some(json!(user.to_string())), false),
        (Some(json!({"turn_trigger":"user"})), false),
        (Some(json!({"thread_id":"main","session_id":"main"})), false),
        (Some(turn("other", "main", json!("user"))), false),
        (Some(turn("main", "other", json!("user"))), false),
        (Some(turn("main", "main", json!(true))), false),
        (Some(turn("main", "main", json!("User"))), false),
        (Some(turn("main", "main", json!("queue"))), false),
        (Some(turn("main", "main", json!("unknown"))), false),
        (Some(user.clone()), true),
        (Some(Value::Null), false),
    ] {
        let mut meta = json!({"threadId":"main","sessionId":"main"});
        let mut args = json!({});
        if let Some(value) = metadata {
            meta["x-codex-turn-metadata"] = value;
        } else {
            args = json!({"user_turn":true,"turn_trigger":"user","x-codex-turn-metadata":user});
        }
        client.request(
            2,
            "tools/call",
            json!({"name":"list_tab_agents","arguments":args,"_meta":meta}),
        );
        let mut expected = json!({
            "op":"call","agent":"codex","thread":"main","tool":"list_tab_agents","args":args
        });
        if marked {
            expected["user_turn"] = true.into();
        }
        let mut call = server.expect(expected);
        call.send(json!({"result":{"agents":[]}}));
        assert_eq!(reply()["result"]["isError"], false);
        call.got();
    }
}

#[test]
fn codex_read_trigger_requires_a_main_turn_identity() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex");
    let _link = codex_link(&mut server, None);
    let reply = client.replies();
    for (thread, session, turn, trigger, expected_trigger) in [
        ("main", "main", json!("first"), "user", Some("user")),
        ("main", "main", json!("next"), "queue", Some("queue")),
        ("main", "main", json!("unknown"), "other", None),
        ("main", "main", json!(""), "user", None),
        ("main", "main", Value::Null, "queue", None),
        ("other", "main", json!("first"), "user", None),
        ("main", "other", json!("next"), "queue", None),
    ] {
        let args = json!({"read_trigger":"user"});
        client.request(
            1,
            "tools/call",
            json!({"name":"read_tab_messages","arguments":args,"_meta":{
                "threadId":"main","sessionId":"main","x-codex-turn-metadata":{
                    "thread_id":thread,"session_id":session,"turn_id":turn,"turn_trigger":trigger
                }
            }}),
        );
        let mut expected = json!({
            "op":"call","agent":"codex","thread":"main","tool":"read_tab_messages","args":args
        });
        if thread == "main" && session == "main" && trigger == "user" {
            expected["user_turn"] = true.into();
        }
        if let Some(trigger) = expected_trigger {
            expected["read_trigger"] = trigger.into();
        }
        let mut call = server.expect(expected);
        call.send(json!({"result":{"messages":[]}}));
        assert_eq!(reply()["result"]["isError"], false);
        call.got();
    }
}

#[test]
fn overlapping_calls_cancel_only_the_pending_connection() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex");
    let _link = codex_link(&mut server, None);
    let reply = client.replies();
    for meta in [
        json!({}),
        json!({"threadId":"a"}),
        json!({"sessionId":"a"}),
        json!({"threadId":"","sessionId":""}),
        json!({"threadId":"a","sessionId":"b"}),
    ] {
        client.request(
            1,
            "tools/call",
            json!({"name":"list_tab_agents","_meta":meta}),
        );
        assert_eq!(reply()["result"]["isError"], true);
    }
    let meta = json!({"threadId":"main","sessionId":"main"});
    client.request(
        2,
        "tools/call",
        json!({"name":"read_tab_messages","arguments":{"wait_seconds":100},"_meta":meta}),
    );
    let mut waiting = server.expect(json!({"op":"call","agent":"codex","thread":"main","tool":"read_tab_messages","args":{"wait_seconds":100}}));
    waiting.0.get_mut().write_all(b"{").unwrap();
    client.request(
        "next",
        "tools/call",
        json!({"name":"list_tab_agents","_meta":meta}),
    );
    let mut next = server.expect(
        json!({"op":"call","agent":"codex","thread":"main","tool":"list_tab_agents","args":{}}),
    );
    next.send(json!({"error":"off"}));
    let result = reply();
    assert_eq!(result["id"], "next");
    assert_eq!(result["result"]["isError"], true);
    let text = result["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(STRINGS.get("errors.disabled")));
    assert!(text.contains(STRINGS.get("errors.newTab")));
    next.got();
    client.cancel("next");
    client.cancel(2);
    waiting.closed();
    client.request(3, "ping", json!({}));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":3,"result":{}}));
}

const HOOK_SESSION: &str = "01940984-0234-7456-8abc-000000000001";
const HOOK_TURN: &str = "01940984-0234-7456-8abc-000000000002";

fn turn_confirmation() -> Value {
    json!({
        "name":"confirm_tavluk_turn","arguments":{"session":HOOK_SESSION,"turn":HOOK_TURN},
        "_meta":{"threadId":HOOK_SESSION}
    })
}

fn inert_tool_reply(id: u32) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"{}"}],"isError":false}})
}

#[test]
fn codex_turn_confirmation_cancels_on_the_registered_requests_mcp() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "q");
    let reply = client.replies();
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    link.send(json!({"ready":true}));

    client.request(1, "tools/list", json!({}));
    let list = reply();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "ask_tavluk");

    let params = turn_confirmation();
    for (group, key, value) in [
        ("_meta", "threadId", json!(HOOK_TURN)),
        ("_meta", "threadId", Value::Null),
        ("_meta", "sessionId", json!(HOOK_TURN)),
        ("_meta", "sessionId", Value::Null),
        ("_meta", "callId", Value::Null),
        ("_meta", "callId", json!("call")),
        ("_meta", "x-codex-turn-metadata", Value::Null),
        (
            "_meta",
            "x-codex-turn-metadata",
            json!({"turn_id":HOOK_TURN}),
        ),
        ("arguments", "extra", json!(true)),
        ("arguments", "session", json!(HOOK_TURN)),
        ("arguments", "turn", Value::Null),
        (
            "arguments",
            "turn",
            json!("01940984-0234-7456-8abc-00000000000g"),
        ),
    ] {
        let mut invalid = params.clone();
        invalid[group][key] = value;
        client.request(2, "tools/call", invalid);
        assert_eq!(reply(), inert_tool_reply(2));
    }
    let mut unproven_question = params.clone();
    unproven_question["name"] = "ask_tavluk".into();
    client.request(3, "tools/call", unproven_question);
    let denied = reply();
    assert_eq!(denied["result"]["isError"], true);
    check_no_answer(denied["result"]["content"][0]["text"].as_str().unwrap());
    server.quiet();

    let expected = json!({
        "channel":"requests","op":"confirm_turn","agent":"codex",
        "session":HOOK_SESSION,"turn":HOOK_TURN
    });
    client.request(4, "tools/call", params.clone());
    let mut waiting = server.expect(expected.clone());
    waiting.0.get_mut().write_all(b"{").unwrap();
    client.request(5, "ping", json!({}));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":5,"result":{}}));
    client.cancel(4);
    waiting.closed();

    let mut with_session_meta = params;
    with_session_meta["_meta"]["sessionId"] = HOOK_SESSION.into();
    client.request(4, "tools/call", with_session_meta);
    let mut confirmed = server.expect(expected);
    confirmed.send(json!({"result":{}}));
    assert_eq!(reply(), inert_tool_reply(4));
    confirmed.got();
    drop(link);
    client.exit(0, 2000);
}

#[test]
fn codex_demoted_registration_stops_listing_tools_but_keeps_the_hook() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "sq");
    let reply = client.replies();
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    link.send(json!({"ready":true}));
    client.request(1, "tools/list", json!({}));
    assert_eq!(reply()["result"]["tools"].as_array().unwrap().len(), 4);
    let pending = ["ask_tavluk", "read_tavluk_settings"].map(|tool| {
        client.request(tool, "tools/call", codex_review(tool));
        let call = server.expect(json!({
            "channel":"requests","op":"review","tool":tool,"args":{},"agent":"codex",
            "session":HOOK_SESSION,"turn":HOOK_TURN,"call":"call","user_turn":true
        }));
        (tool, call)
    });
    let edit = "change_tavluk_setting";
    client.request("edit", "tools/call", codex_review(edit));
    let mut saved = server.expect(json!({
        "channel":"requests","op":"review","tool":edit,"args":{},"agent":"codex",
        "session":HOOK_SESSION,"turn":HOOK_TURN,"call":"call","user_turn":true
    }));
    link.send(json!({"hooksOnly":true}));
    // Stdin and the registration pipe are read by separate threads.
    let start = Instant::now();
    for id in 2.. {
        client.request(id, "tools/list", json!({}));
        if reply()["result"]["tools"] == json!([]) {
            break;
        }
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(10));
    }
    for (tool, mut call) in pending {
        // Even a result already on the wire must not survive demotion.
        call.send(json!({"result":{"value":HOOK_TURN}}));
        let denied = reply();
        assert_eq!(denied["id"], tool);
        check_hooks_only_error(tool, &denied);
        call.closed();
    }
    saved.send(json!({"result":{"saved":true}}));
    assert_eq!(reply()["result"]["content"][0]["text"], r#"{"saved":true}"#);
    saved.got();
    client.request("hook", "tools/call", turn_confirmation());
    let hook = reply();
    assert_eq!(hook["result"], inert_tool_reply(1)["result"]);
    check_hooks_only_calls(&mut client, reply);
    server.quiet();
    drop(link);
    client.exit(0, 1000);
}

fn codex_review(tool: &str) -> Value {
    json!({
        "name":tool,"arguments":{},
        "_meta":{"callId":"call","threadId":HOOK_SESSION,"sessionId":HOOK_SESSION,
          "x-codex-turn-metadata":{"thread_id":HOOK_SESSION,"session_id":HOOK_SESSION,
            "turn_id":HOOK_TURN,"turn_trigger":"user"}}
    })
}

fn check_no_answer(text: &str) {
    let text = text.to_ascii_lowercase();
    for key in [
        "requests.noAnswer",
        "requests.noConsent",
        "requests.noRetry",
    ] {
        assert!(text.contains(STRINGS.get(key)), "{key}");
    }
}

fn check_plain_refusal(denied: &Value) {
    assert_eq!(denied["result"]["isError"], true);
    let text = denied["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(STRINGS.get("requests.refused")));
    assert!(!text.contains("codex resume") && !text.contains("/hooks"));
}

fn check_hooks_only_error(tool: &str, denied: &Value) {
    assert_eq!(denied["result"]["isError"], true);
    let text = denied["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.to_ascii_lowercase()
            .contains(STRINGS.get("requests.stillEnabled")),
        "{tool}: requests.stillEnabled"
    );
    for step in [
        STRINGS.get("requests.exit"),
        STRINGS.get("requests.newTab"),
        STRINGS.get("requests.sameFolder"),
        "codex resume",
        STRINGS.get("requests.select"),
        "UserPromptSubmit",
        "/hooks",
    ] {
        assert!(text.contains(step), "{tool}: {step}");
    }
    if tool == "ask_tavluk" {
        check_no_answer(text);
    }
    assert!(!text.contains(HOOK_SESSION) && !text.contains(HOOK_TURN));
}

fn check_hooks_only_calls(client: &mut Client, reply: impl Fn() -> Value) {
    for tool in [
        "read_tavluk_settings",
        "change_tavluk_setting",
        "create_tavluk_profile",
        "ask_tavluk",
    ] {
        client.request(format!("local-{tool}"), "tools/call", codex_review(tool));
        let denied = reply();
        assert_eq!(denied["id"], format!("local-{tool}"));
        check_hooks_only_error(tool, &denied);
    }
    client.request("unknown", "tools/call", codex_review("unknown"));
    check_plain_refusal(&reply());
}

#[test]
fn icon_pixels_travel_intact_to_local_review_and_only_a_receipt_returns() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "s");
    let reply = client.replies();
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    link.send(json!({"ready":true}));

    let tool = "change_tavluk_setting";
    let args = json!({"field":"tab.icon","value":{"rgba":STANDARD.encode([255;4096])}});
    let mut params = codex_review(tool);
    params["arguments"] = args.clone();
    client.request(1, "tools/call", params);
    let mut call = server.expect(json!({
        "channel":"requests","op":"review","tool":tool,"args":args,"agent":"codex",
        "session":HOOK_SESSION,"turn":HOOK_TURN,"call":"call","user_turn":true
    }));
    call.send(json!({"result":{"saved":true}}));
    assert_eq!(reply()["result"]["content"][0]["text"], r#"{"saved":true}"#);
    call.got();
    drop(link);
    client.exit(0, 1000);
}

#[test]
fn codex_waits_for_stdout_before_collecting_a_private_result() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "sq");
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    link.send(json!({"ready":true}));
    let large = format!("{}\n", "x".repeat(256)).repeat(4096);
    client.request(large.as_str(), "ping", json!({}));
    client.wait_for_partial_stdout();
    let review = |server: &mut Server, client: &mut Client, id, tool: &str| {
        client.request(id, "tools/call", codex_review(tool));
        let mut pipe = server.expect(json!({
            "channel":"requests","op":"review","tool":tool,"args":{},"agent":"codex",
            "session":HOOK_SESSION,"turn":HOOK_TURN,"call":"call","user_turn":true
        }));
        pipe.send(json!({"pending":true}));
        pipe
    };
    let cancelled = review(&mut server, &mut client, 1, "ask_tavluk");
    client.cancel(1);
    // No ready line may have escaped while the ping holds stdout.
    cancelled.closed();
    let mut read = review(&mut server, &mut client, 2, "read_tavluk_settings");
    let reply = client.replies();
    assert!(reply()["id"] == large);
    bounded(move || {
        assert_eq!(read.read(), json!({"ready":true}));
        read.send(json!({"result":{"values":{}}}));
        read.got();
    });
    assert_eq!(reply()["result"]["isError"], false);
    let mut ask = review(&mut server, &mut client, 3, "ask_tavluk");
    bounded(move || {
        assert_eq!(ask.read(), json!({"ready":true}));
        // Host revoked the origin instead of handing over the answer.
    });
    let denied = reply();
    assert_eq!(denied["id"], 3);
    assert_eq!(denied["result"]["isError"], true);

    // Cancellation during handoff must release stdout and the pipe, even
    // when a new request immediately reuses the id.
    let mut waiting = review(&mut server, &mut client, 4, "ask_tavluk");
    let waiting = bounded(move || {
        assert_eq!(waiting.read(), json!({"ready":true}));
        waiting
    });
    client.cancel(4);
    client.request(4, "ping", json!({}));
    waiting.closed();
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":4,"result":{}}));

    let mut silent = review(&mut server, &mut client, 5, "ask_tavluk");
    let silent = bounded(move || {
        assert_eq!(silent.read(), json!({"ready":true}));
        silent
    });
    client.request(6, "ping", json!({}));
    let timeout = reply();
    assert_eq!(timeout["id"], 5);
    assert_eq!(timeout["result"]["isError"], true);
    silent.closed();
    assert_eq!(reply()["id"], 6);
    let mut revoked = review(&mut server, &mut client, 7, "read_tavluk_settings");
    bounded(move || {
        assert_eq!(revoked.read(), json!({"ready":true}));
        revoked.send(json!({"error":"refused"}));
        revoked.closed();
    });
    assert_eq!(reply()["result"]["isError"], true);
    drop(link);
    client.exit(0, 1000);
}

#[test]
fn codex_turn_confirmation_on_an_overlapping_connection_has_no_tools_or_authority() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "sq");
    let reply = client.replies();
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    client.request(1, "initialize", json!({"protocolVersion":"2025-11-25"}));
    link.send(json!({"hooksOnly":true}));
    let init = reply();
    assert_eq!(init["result"]["serverInfo"]["name"], "tavluk_requests");
    assert_eq!(init["result"]["instructions"], "");
    client.request(2, "tools/list", json!({}));
    assert_eq!(reply()["result"]["tools"], json!([]));
    for id in [3, 4] {
        client.request(id, "tools/call", turn_confirmation());
        assert_eq!(reply(), inert_tool_reply(id));
    }
    check_hooks_only_calls(&mut client, reply);
    server.quiet();
    drop(link);
    client.exit(0, 2000);
}

#[test]
fn codex_hooks_only_recovery_skips_tools_disabled_at_launch() {
    for (flags, disabled) in [("s", "ask_tavluk"), ("q", "read_tavluk_settings")] {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let mut server = Server::new();
        let mut client = requests_codex(dir.path(), &server, flags);
        let reply = client.replies();
        let owner = codex_owner(Some(&client));
        let mut link = server.expect(
            json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}),
        );
        link.send(json!({"hooksOnly":true}));
        client.request(1, "tools/call", codex_review(disabled));
        check_plain_refusal(&reply());
        server.quiet();
        drop(link);
        client.exit(0, 2000);
    }
}

#[test]
fn codex_turn_confirmation_with_settings_only_returns_no_host_text() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut server = Server::new();
    let mut client = requests_codex(dir.path(), &server, "s");
    let reply = client.replies();
    let owner = codex_owner(Some(&client));
    let mut link = server
        .expect(json!({"channel":"requests","op":"requests_link","agent":"codex","owner":owner}));
    link.send(json!({"ready":true}));

    client.request(1, "tools/call", turn_confirmation());
    let mut confirmed = server.expect(json!({
        "channel":"requests","op":"confirm_turn","agent":"codex",
        "session":HOOK_SESSION,"turn":HOOK_TURN
    }));
    confirmed.send(json!({"result":{"unexpected":"payload"}}));
    assert_eq!(reply(), inert_tool_reply(1));
    confirmed.got();
    drop(link);
    client.exit(0, 2000);
}

#[test]
fn codex_turn_confirmation_does_not_reach_the_messages_pipe() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let _link = server.expect(json!({"op":"link","agent":"codex"}));
    let reply = client.replies();
    let mut params = turn_confirmation();
    params["_meta"]["sessionId"] = HOOK_SESSION.into();
    client.request(1, "tools/call", params);
    assert_eq!(reply(), inert_tool_reply(1));
    server.quiet();
}

#[test]
fn codex_cancel_a_local_refusal_before_reusing_its_id() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let _link = server.expect(json!({"op":"link","agent":"codex"}));
    let large = format!("{}\n", "x".repeat(256)).repeat(4096);
    client.request(large.as_str(), "ping", json!({}));
    client.wait_for_partial_stdout();

    for id in 1..=3 {
        client.request(
            id,
            "tools/call",
            json!({
                "name":"list_tab_agents","_meta":{"threadId":"child","sessionId":"main"}
            }),
        );
    }
    client.cancel(1);
    client.cancel(2);
    client.request(
        1,
        "tools/call",
        json!({
            "name":"list_tab_agents","_meta":{"threadId":"main","sessionId":"main"}
        }),
    );
    // The new request proves both cancellations were processed before we
    // drain stdout. Withhold its result until the one live refusal arrives.
    let mut call = server.expect(json!({
        "op":"call","agent":"codex","thread":"main","tool":"list_tab_agents","args":{}
    }));
    let reply = client.replies();
    assert!(reply()["id"] == large);
    let denied = reply();
    assert_eq!(denied["id"], 3);
    assert_eq!(denied["result"]["isError"], true);
    assert!(
        denied["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("errors.mainConversation"))
    );
    call.send(json!({"result":{"agents":[]}}));
    let reused = reply();
    assert_eq!(reused["id"], 1);
    assert_eq!(reused["result"]["isError"], false);
    call.got();
    server.quiet();
    client.request(4, "ping", json!({}));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":4,"result":{}}));
}

#[test]
fn codex_cancel_a_busy_send_before_reusing_its_id() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let _link = server.expect(json!({"op":"link","agent":"codex"}));
    let reply = client.replies();
    let open = || File::options().read(true).write(true).open(&server.name);
    let occupied = open().unwrap();
    assert_eq!(
        open().unwrap_err().raw_os_error(),
        Some(ERROR_PIPE_BUSY.0 as i32)
    );
    let send = |text: &str| {
        json!({
            "name":"send_tab_message","arguments":{"to":"a1-0123456789abcdef","text":text},
            "_meta":{"threadId":"main","sessionId":"main"}
        })
    };
    client.request(1, "tools/call", send(STRINGS.get("payload.old")));
    thread::sleep(Duration::from_millis(55));
    let start = Instant::now();
    client.cancel(1);
    client.request(2, "ping", json!({}));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":2,"result":{}}));
    assert!(start.elapsed() < Duration::from_millis(500));

    // Free a slot before the original connection retry deadline.
    server.listening = instance(&server.name);
    drop(occupied);
    client.request(1, "tools/call", send(STRINGS.get("payload.new")));
    let mut call = server.expect(json!({
        "op":"call","agent":"codex","tool":"send_tab_message","thread":"main",
        "args":{"to":"a1-0123456789abcdef","text":STRINGS.get("payload.new")}
    }));
    call.send(json!({"result":{"id":"m2-0123456789abcdef"}}));
    let response = reply();
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"]["isError"], false);
    assert_eq!(
        response["result"]["content"][0]["text"],
        json!({"id":"m2-0123456789abcdef"}).to_string()
    );
    call.got();
    server.quiet();
    client.request(3, "ping", json!({}));
    assert_eq!(reply(), json!({"jsonrpc":"2.0","id":3,"result":{}}));
}

#[test]
fn claude_stop_notice_uses_the_live_locale_even_in_a_japanese_tab() {
    let mut server = Server::new();
    let mut client = server.start("rest");
    client.send(json!({"hook_event_name":"Stop","session_id":"s"}));
    server
        .expect(json!({"op":"rest","source":"stop","session":"s"}))
        .send(json!({"wake":0,"locale":"en"}));
    client.exit(2, 5000);
    let expected = STRINGS.get("notice.english");
    assert_eq!(
        std::io::read_to_string(client.0.stderr.take().unwrap()).unwrap(),
        expected
    );
}

#[test]
fn codex_queue_notice_uses_the_live_locale_and_fits_in_one_line() {
    let mut server = Server::new();
    for (locale, key) in [
        ("en", "queue_notice.english"),
        ("ja", "queue_notice.japanese"),
    ] {
        let mut client = server.start("go 31 main");
        server
            .expect(json!({"op":"go","id":31,"thread":"main"}))
            .send(json!({"go":true,"locale":locale}));
        let output = client.hook(0, 5500);
        let notice = output.strip_suffix('\n').unwrap();
        assert_eq!(notice, STRINGS.get(key));
        assert!(!notice.contains(['\r', '\n']));
        assert!(notice.chars().count() <= 250);
    }
}

#[test]
fn rest_wakes_once_or_ends_silently() {
    let mut server = Server::new();
    for source in ["startup", "resume", "clear", "stop"] {
        let mut client = server.start("rest");
        if source == "stop" {
            client.send(json!({"hook_event_name":"Stop","session_id":"s"}));
        } else {
            client.send(json!({"hook_event_name":"SessionStart","source":source,"session_id":"s"}));
        }
        let mut rest = server.expect(json!({"op":"rest","source":source,"session":"s"}));
        match source {
            "startup" | "stop" => rest.send(json!({"wake":0})),
            "resume" => rest.send(json!({"error":"off"})),
            _ => drop(rest),
        }
        assert_eq!(
            client.hook(
                if matches!(source, "startup" | "stop") {
                    2
                } else {
                    0
                },
                1000
            ),
            ""
        );
    }
    let mut client = server.start("rest");
    client.send(json!({"source":"compact","session_id":"s"}));
    assert_eq!(client.hook(0, 5000), "");
    assert_eq!(server.start("rest").hook(0, 7000), "");
}

#[test]
fn permission_requires_a_main_conversation_and_a_reply() {
    let mut server = Server::new();
    for decision in ["deny", "allow"] {
        let mut client = Client::start(server.command("use").env("TAVLUK_LANGUAGE", "en"));
        if decision == "deny" {
            client.send(json!({"session_id":"s","agent_id":"sub"}));
        } else {
            client.send(json!({"session_id":"s"}));
            let mut pipe = server.expect(json!({"op":"use","session":"s"}));
            pipe.send(json!({}));
            pipe.closed();
        }
        let response: Value = serde_json::from_str(&client.hook(0, 5000)).unwrap();
        let hook = &response["hookSpecificOutput"];
        assert_eq!(hook["hookEventName"], "PreToolUse");
        assert_eq!(hook["permissionDecision"], decision);
        let reason = hook["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains(STRINGS.get("errors.conversation")) && reason.is_ascii());
    }
    let mut client = server.start("use");
    client.send(json!({"session_id":"s"}));
    let _silent = server.expect(json!({"op":"use","session":"s"}));
    assert_eq!(client.hook(0, 5500), "");
    for mode in ["use", "rest", "go 1 main", "woken 2 1", "mcp claude"] {
        let mut command = Server::new().command(mode);
        let mut client = Client::start(&mut command);
        let hook = matches!(mode, "use" | "rest");
        if hook {
            client.send(json!({"session_id":"s","source":"resume"}));
        }
        assert_eq!(client.hook(if hook { 0 } else { 1 }, 5000), "");
    }
}

#[test]
fn only_the_main_claude_revision_registers_its_tool_use() {
    let mut server = Server::new();
    let event = json!({
        "session_id":"s",
        "tool_name":"mcp__plugin_tavluk-messages_tavluk__revise_tab_message",
        "tool_use_id":"revise"
    });

    let mut child_event = event.clone();
    child_event["agent_id"] = "sub".into();
    let mut child = Client::start(server.command("use").env("TAVLUK_LANGUAGE", "en"));
    child.send(child_event);
    let denied: Value = serde_json::from_str(&child.hook(0, 5000)).unwrap();
    let hook = &denied["hookSpecificOutput"];
    assert_eq!(hook["hookEventName"], "PreToolUse");
    assert_eq!(hook["permissionDecision"], "deny");
    assert!(
        hook["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("errors.mainConversation"))
    );
    server.quiet();

    let mut main = server.start("use");
    main.send(event);
    let mut pipe = server.expect(json!({
        "op":"use", "session":"s", "tool_name":"revise_tab_message", "tool_use_id":"revise"
    }));
    pipe.send(json!({}));
    pipe.closed();
    let allowed: Value = serde_json::from_str(&main.hook(0, 5000)).unwrap();
    let hook = &allowed["hookSpecificOutput"];
    assert_eq!(hook["hookEventName"], "PreToolUse");
    assert_eq!(hook["permissionDecision"], "allow");
}

#[test]
fn interrupted_read_pre_tool_use_denies_only_an_explicit_off_reply() {
    let mut server = Server::new();
    for reply in [json!({"error":"other"}), json!({"error":"off"})] {
        let mut client = server.start("use");
        client.send(json!({"session_id":"s"}));
        let mut pipe = server.expect(json!({"op":"use","session":"s"}));
        pipe.send(reply.clone());
        pipe.closed();
        let out = client.hook(0, 5000);
        if reply["error"] != "off" {
            assert!(out.is_empty());
            continue;
        }
        let response: Value = serde_json::from_str(&out).unwrap();
        let hook = &response["hookSpecificOutput"];
        assert_eq!(hook["hookEventName"], "PreToolUse");
        assert_eq!(hook["permissionDecision"], "deny");
        let reason = hook["permissionDecisionReason"].as_str().unwrap();
        assert!(
            reason.contains(STRINGS.get("instructions.japaneseMessage"))
                && reason.contains(STRINGS.get("errors.retryJapanese"))
        );
        assert!(reason.contains(STRINGS.get("errors.reopenTabJapanese")));
    }
}

#[test]
fn sdk_watches_without_tools_or_hooks() {
    let mut server = Server::new();
    let sdk = |mode| {
        Client::start(
            server
                .command(mode)
                .env("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
        )
    };
    for mode in ["rest", "use"] {
        let mut client = sdk(mode);
        let _ = writeln!(
            client.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"session_id":"s","source":"startup","agent_id":"sub"})
        );
        assert_eq!(client.hook(0, 5000), "");
    }
    let mut client = sdk("mcp claude");
    let _link = server.expect(json!({"op":"link","agent":"none"}));
    client.request(1, "tools/list", json!({}));
    let reply = client.replies();
    assert_eq!(reply()["result"]["tools"], json!([]));
    client.request(2, "tools/call", json!({"name":"list_tab_agents"}));
    assert_eq!(reply()["result"]["isError"], true);
}

#[test]
fn link_end_stops_idle_and_blocked_servers() {
    for mode in ["claude", "codex", "codex-wsl"] {
        let mut server = Server::new();
        let agent = if mode == "claude" { "claude" } else { "codex" };
        for blocked in [false, true] {
            let mut client = server.start(&format!("mcp {mode}"));
            let mut link = if mode == "codex" {
                codex_link(&mut server, None)
            } else {
                server.expect(json!({"op":"link","agent":agent}))
            };
            if mode == "codex-wsl" {
                link.send(json!({"wake":72}));
                let stderr = client.0.stderr.take().unwrap();
                bounded(move || {
                    let line = BufReader::new(stderr).lines().next().unwrap().unwrap();
                    assert_eq!(line, "wake 72");
                });
            }
            let waiting = blocked.then(|| {
                client.request(1, "tools/call", json!({"name":"read_tab_messages","arguments":{"wait_seconds":100},"_meta":{"threadId":"main","sessionId":"main"}}));
                let mut request = json!({"op":"call","agent":agent,"tool":"read_tab_messages","args":{"wait_seconds":100}});
                if agent == "codex" {
                    request["thread"] = "main".into();
                }
                let waiting = server.expect(request);
                // A single ping response is larger than the unread stdout pipe.
                client.request(format!("{}\n", "x".repeat(256)).repeat(4096), "ping", json!({}));
                client.wait_for_partial_stdout();
                waiting
            });
            drop(link);
            client.exit(0, 1000);
            if let Some(waiting) = waiting {
                waiting.closed();
            }
        }
    }
}

#[test]
fn codex_cancel_link_shutdown_while_ping_waits_for_a_tool_write() {
    let mut server = Server::new();
    let mut client = server.start("mcp codex-wsl");
    let link = server.expect(json!({"op":"link","agent":"codex"}));
    client.request(
        format!("{}\n", "x".repeat(256)).repeat(4096),
        "tools/call",
        json!({"name":"read_tab_messages","_meta":{"threadId":"main","sessionId":"main"}}),
    );
    let mut read = server.expect(json!({
        "op":"call","agent":"codex","thread":"main","tool":"read_tab_messages","args":{}
    }));
    read.send(json!({"result":{"messages":[]}}));
    client.wait_for_partial_stdout();
    client.request(2, "ping", json!({}));
    thread::sleep(Duration::from_millis(30));
    drop(link);
    client.exit(0, 1000);
    read.closed();
}

#[test]
fn wsl_link_forwards_its_parent_check_without_a_native_probe() {
    for clear in [true, false] {
        let mut server = Server::new();
        let mut client = server.start(&format!("mcp codex-wsl boot:ns:3:4 {}", u8::from(clear)));
        let mut link = server.expect(json!({
            "op":"link", "agent":"codex", "owner":"l:boot:ns:3:4", "clear":clear
        }));
        link.send(json!({"probe":1}));
        link.send(json!({"wake":2}));
        let stderr = client.0.stderr.take().unwrap();
        bounded(move || {
            assert_eq!(
                BufReader::new(stderr).lines().next().unwrap().unwrap(),
                "wake 2"
            );
        });
        drop(link);
        client.exit(0, 1000);
    }
}

#[test]
fn wsl_queue_commands_require_complete_replies() {
    let mut server = Server::new();
    for (answer, code) in [
        (json!({"looking":true}), 0),
        (json!({"looking":false}), 1),
        (json!({"go":true}), 1),
    ] {
        let mut client = server.start("looking 30");
        let mut pipe = server.expect(json!({"op":"looking","id":30}));
        pipe.send(answer);
        assert_eq!(client.hook(code, 5500), "");
    }
    for (answer, code) in [
        ("{\"go\":true}\n", 0),
        ("{\"go\":false}\n", 1),
        ("broken\n", 1),
        ("{\"go\":true}", 1),
    ] {
        let mut client = server.start("go 31 main");
        let mut pipe = server.expect(json!({"op":"go","id":31,"thread":"main"}));
        pipe.0.get_mut().write_all(answer.as_bytes()).unwrap();
        let expected = if code == 0 {
            format!("{}\n", STRINGS.get("queue_notice.japanese"))
        } else {
            String::new()
        };
        assert_eq!(client.hook(code, 5500), expected);
    }
    for ok in [true, false] {
        let mut client = server.start(if ok { "woken 32 1" } else { "woken 32 0" });
        let mut pipe = server.expect(json!({"op":"woken","id":32,"ok":ok}));
        pipe.send(json!({}));
        assert_eq!(client.hook(0, 5000), "");
    }
}

struct Running(OwnedHandle);

impl Running {
    fn open(pid: &Value) -> Self {
        unsafe {
            let handle = OpenProcess(
                PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                pid.as_u64().unwrap() as u32,
            )
            .unwrap();
            Self(OwnedHandle::from_raw_handle(handle.0))
        }
    }

    fn stopped(&self) {
        unsafe {
            assert_eq!(
                WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 1000),
                WAIT_OBJECT_0
            );
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        unsafe {
            let handle = HANDLE(self.0.as_raw_handle());
            if WaitForSingleObject(handle, 0) == WAIT_TIMEOUT {
                let _ = TerminateProcess(handle, 1);
                WaitForSingleObject(handle, 2000);
            }
        }
    }
}

fn requests_codex(dir: &Path, server: &Server, flags: &str) -> Client {
    Client::start(
        Command::new(node_as(dir, "codex.exe"))
            .args([
                "-e",
                r#"
                const child = require('node:child_process').spawn(
                    process.env.AGENT, ['requests', 'codex'],
                    {stdio: ['pipe', 'inherit', 'inherit']}
                );
                process.stdin.pipe(child.stdin);
                child.on('exit', code => process.exit(code));
                "#,
            ])
            .current_dir(dir)
            .env("AGENT", AGENT)
            .env("TAVLUK_LANGUAGE", "ja")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .env_remove("TAVLUK_MESSAGES")
            .env(
                "TAVLUK_REQUESTS",
                format!("{TOKEN},{},{flags}", server.name),
            ),
    )
}

fn node_as(dir: &Path, name: &str) -> PathBuf {
    let node = Command::new("node.exe")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let exe = dir.join(name);
    fs::copy(std::str::from_utf8(&node.stdout).unwrap().trim(), &exe).unwrap();
    exe
}

fn codex(dir: &Path, server: &Server, name: &str) -> Client {
    let exe = node_as(dir, name);
    fs::write(dir.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(dir.join("parent.cjs"),r#"
        const fs = require('node:fs');
        const sessions = 'sessions/2026/01/02/';
        fs.mkdirSync(sessions, {recursive: true});
        fs.writeFileSync(sessions + 'rollout-closed.jsonl', process.argv[2]);
        const files = new Map();
        const child = require('node:child_process').spawn(process.env.AGENT, ['mcp','codex'], {stdio: ['pipe','inherit','inherit']});
        console.log(child.pid);
        child.on('exit', code => process.exit(code));
        const input = require('node:readline').createInterface({input: process.stdin});
        input.on('line', line => {
            const [name, id, session_id, incomplete] = JSON.parse(line);
            if (files.has(name)) {
                fs.closeSync(files.get(name));
                files.delete(name);
            }
            if (id) {
                const fd = fs.openSync(sessions + 'rollout-' + name + '.jsonl', 'w');
                files.set(name,fd);
                const meta = {type:'session_meta', payload:{id,session_id,text:'x'.repeat(29000)}};
                fs.writeSync(fd, JSON.stringify(meta) + (incomplete ? '' : '\n'));
            }
            console.log('true');
        });
    "#).unwrap();
    // Node resolves its script argument "queue" relative to this isolated working directory.
    fs::write(
        dir.join("queue"),
        r#"
        const fs = require('node:fs');
        const args = [require('node:path').basename(process.argv[1]), ...process.argv.slice(2)];
        fs.writeFileSync('args.tmp', JSON.stringify({args,pid:process.pid}));
        fs.renameSync('args.tmp','args.json');
        if (args[2] === 'fail') process.exitCode = 1;
        if (args[2] === 'hang') setTimeout(() => {}, 30000);
    "#,
    )
    .unwrap();
    Client::start(
        Command::new(exe)
            .args(["parent.cjs", STRINGS.get("invalid_rollout_contents")])
            .current_dir(dir)
            .env("AGENT", AGENT)
            .env("CODEX_HOME", dir)
            .env("TAVLUK_LANGUAGE", "ja")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .env("TAVLUK_MESSAGES", format!("{TOKEN},{}", server.name)),
    )
}

fn queued(dir: &Path, thread: &str) -> Value {
    let path = dir.join("args.json");
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < TIMEOUT,
            "{}",
            STRINGS.get("queue_timeout")
        );
        thread::sleep(Duration::from_millis(20));
    }
    let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        record["args"],
        json!([
            "queue",
            "--thread",
            thread,
            "--message",
            STRINGS.get("queue_notice.japanese")
        ])
    );
    fs::remove_file(path).unwrap();
    record["pid"].clone()
}

fn codex_link(server: &mut Server, parent: Option<&Client>) -> Pipe {
    server.expect(json!({"op":"link","agent":"codex","owner":codex_owner(parent)}))
}

fn codex_owner(parent: Option<&Client>) -> String {
    let (handle, pid) = match parent {
        Some(parent) => (HANDLE(parent.0.as_raw_handle()), parent.0.id()),
        None => (unsafe { GetCurrentProcess() }, std::process::id()),
    };
    let mut start = FILETIME::default();
    unsafe {
        GetProcessTimes(
            handle,
            &mut start,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
        .unwrap();
    }
    let ticks = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    format!("w:{pid}:{ticks}")
}

#[test]
fn codex_boundary_a_renamed_parent_keeps_its_identity_but_never_clears_the_probe() {
    for open in [false, true] {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let mut server = Server::new();
        let mut parent = codex(dir.path(), &server, "renamed.exe");
        let reply = parent.replies();
        let helper = Running::open(&reply());
        let mut link = codex_link(&mut server, Some(&parent));
        if open {
            parent.send(json!(["one", "main", "main"]));
            assert_eq!(reply(), true);
        }
        let start = Instant::now();
        link.send(json!({"probe":41}));
        let mut checked = server.expect(json!({"op":"checked","id":41,"clear":false}));
        assert!(start.elapsed() < Duration::from_secs(10));
        checked.send(json!({}));
        checked.closed();
        drop(link);
        helper.stopped();
        parent.exit(0, 1000);
    }
}

#[test]
fn codex_probes_once_and_only_clears_an_empty_or_single_main_session() {
    let main = json!(["one", "main", "main"]);
    let sub = json!(["two", "child", "main"]);
    for (files, clear) in [
        (vec![], true),
        (vec![main.clone()], true),
        (vec![sub.clone()], false),
        (vec![main.clone(), sub], false),
        (vec![main, json!(["two", "new", "new"])], false),
        (vec![json!(["one", "main", "main", true])], false),
    ] {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let mut server = Server::new();
        let mut parent = codex(dir.path(), &server, "codex.exe");
        let reply = parent.replies();
        let helper = Running::open(&reply());
        let mut link = codex_link(&mut server, Some(&parent));
        for file in &files {
            parent.send(file.clone());
            assert_eq!(reply(), true);
        }
        link.send(json!({"probe":41}));
        let checked = server.expect(json!({"op":"checked","id":41,"clear":clear}));
        if clear && !files.is_empty() {
            // A second probe must not run. A wake can proceed while checked waits.
            link.send(json!({"probe":42}));
            link.send(json!({"wake":43}));
            let mut go = server.expect(json!({"op":"go","id":43,"thread":"main"}));
            go.send(json!({"go":false}));
            let mut done = server.expect(json!({"op":"woken","id":43,"ok":false}));
            done.send(json!({}));
            done.closed();
        }
        drop(link);
        helper.stopped();
        checked.closed();
        parent.exit(0, 1000);
    }
}

#[test]
fn codex_identifies_the_open_main_conversation_before_queueing() {
    let temp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dir = temp.path();
    let mut server = Server::new();
    let mut parent = codex(dir, &server, "codex.exe");
    let reply = parent.replies();
    let helper = Running::open(&reply());
    let mut link = codex_link(&mut server, Some(&parent));
    let mut hold = |spec| {
        parent.send(spec);
        assert_eq!(reply(), true);
    };
    let go = |server: &mut Server, id: u64, thread: &str| {
        server.expect(json!({"op":"go","id":id,"thread":thread}))
    };
    let looking = |server: &mut Server, id: u64| server.expect(json!({"op":"looking","id":id}));
    let done = |server: &mut Server, id: u64, ok: bool| {
        let mut pipe = server.expect(json!({"op":"woken","id":id,"ok":ok}));
        pipe.send(json!({}));
        pipe.closed();
    };
    let delivered = |server: &mut Server, id: u64| {
        let mut pipe = go(server, id, "main");
        pipe.send(json!({"go":true}));
        done(server, id, true);
        queued(dir, "main");
    };
    let append = |name: &str, time: &str| {
        let path = dir.join(format!("sessions/2026/01/02/rollout-{name}.jsonl"));
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(file, r#"{{"timestamp":"{time}","type":"event"}}"#).unwrap();
    };
    let old = "2026-12-26T10:52:03.809Z";
    let since = "2026-12-26T10:52:03.810Z";

    hold(json!(["main", "main", "main"]));
    link.send(json!({"wake":1}));
    delivered(&mut server, 1);
    hold(json!(["other", "sub", "main"]));
    link.send(json!({"wake":2}));
    delivered(&mut server, 2);
    hold(json!(["other", "old", "old"]));
    link.send(json!({"wake":3}));
    server.quiet();
    let mut retry = looking(&mut server, 3);
    hold(json!(["other"]));
    retry.send(json!({"looking":true}));
    delivered(&mut server, 3);
    // An incomplete first line outside the previous set still blocks the call.
    hold(json!(["other", "sub", "main", true]));
    link.send(json!({"wake":4}));
    server.quiet();
    let mut retry = looking(&mut server, 4);
    hold(json!(["other", "sub", "main"]));
    retry.send(json!({"looking":true}));
    delivered(&mut server, 4);

    // The previous set still has a main, but another one just opened.
    hold(json!(["fresh", "new", "new"]));
    link.send(json!({"wake":13}));
    server.quiet();
    let mut retry = looking(&mut server, 13);
    hold(json!(["main"]));
    retry.send(json!({"looking":true}));
    let mut pipe = go(&mut server, 13, "new");
    pipe.send(json!({"go":false}));
    done(&mut server, 13, false);

    // One remembered file disappeared. The remaining one is a subagent.
    hold(json!(["fresh"]));
    fs::remove_file(dir.join("sessions/2026/01/02/rollout-fresh.jsonl")).unwrap();
    link.send(json!({"wake":5}));
    done(&mut server, 5, false);
    // A main outside that set must be found and rechecked on each wake.
    hold(json!(["main", "main", "main"]));
    for (id, answer) in [(6, "{\"go\":false}\n"), (7, ""), (8, "broken\n")] {
        link.send(json!({"wake":id}));
        let mut pipe = go(&mut server, id, "main");
        pipe.0.get_mut().write_all(answer.as_bytes()).unwrap();
        done(&mut server, id, false);
        assert!(!dir.join("args.json").exists());
    }

    // A unique main can still be the previous conversation. Wait for a
    // completed line from the current work before asking for permission.
    append("main", old);
    link.send(json!({"wake":16,"since":since}));
    let mut retry = looking(&mut server, 16);
    append("main", since);
    retry.send(json!({"looking":true}));
    delivered(&mut server, 16);

    hold(json!(["main", "fail", "fail"]));
    link.send(json!({"wake":9}));
    let mut pipe = go(&mut server, 9, "fail");
    pipe.send(json!({"go":true}));
    // A started queue command might have handed over a turn before failing or timing out.
    queued(dir, "fail");
    done(&mut server, 9, true);
    hold(json!(["main", "hang", "hang"]));
    link.send(json!({"wake":10}));
    let mut pipe = go(&mut server, 10, "hang");
    pipe.send(json!({"go":true}));
    let command = Running::open(&queued(dir, "hang"));
    done(&mut server, 10, true);
    command.stopped();

    // The files become unambiguous, but the original Done is gone.
    hold(json!(["other", "old", "old"]));
    link.send(json!({"wake":14}));
    let mut retry = looking(&mut server, 14);
    hold(json!(["other"]));
    retry.send(json!({"looking":false}));
    done(&mut server, 14, false);

    hold(json!(["other", "old", "old"]));
    append("main", since);
    append("other", old);
    // Only one recent main among two open mains is still ambiguous.
    link.send(json!({"wake":15,"since":since}));
    let unanswered = looking(&mut server, 15);
    let start = Instant::now();
    link.send(json!({"wake":11,"since":"2026-12-26T10:52:03.811Z"}));
    unanswered.closed();
    assert!(start.elapsed() < Duration::from_secs(1));
    server.quiet();
    hold(json!(["other"]));
    link.send(json!({"wake":12,"since":since}));
    let mut pipe = go(&mut server, 12, "hang");
    pipe.send(json!({"go":true}));
    let command = Running::open(&queued(dir, "hang"));
    drop(link);
    helper.stopped();
    command.stopped();
    parent.exit(0, 1000);
}
