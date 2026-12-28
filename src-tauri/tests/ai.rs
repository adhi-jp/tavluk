#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/ai.json"));

use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{Barrier, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use tavluk_lib::{
    ai::Service,
    settings::{Settings, parse},
};
use tempfile::TempDir;

const KEY: &str = "sample";
const OTHER: &str = "replacement";

fn service() -> (TempDir, Service) {
    let dir = tempfile::tempdir_in("target").unwrap();
    let service = Service::new(dir.path());
    (dir, service)
}

struct Request {
    line: String,
    headers: Vec<String>,
    body: Value,
}

impl Request {
    fn used(&self, key: Option<&str>) -> bool {
        let auth = self
            .headers
            .iter()
            .find(|h| h.starts_with("authorization:"));
        auth == key.map(|k| format!("authorization: bearer {k}")).as_ref()
    }

    fn read(socket: &mut TcpStream) -> Self {
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = vec![];
        let mut length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            if header.trim().is_empty() {
                break;
            }
            let header = header.trim().to_ascii_lowercase();
            if let Some(value) = header.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if header == "expect: 100-continue" {
                reader
                    .get_mut()
                    .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                    .unwrap();
            }
            headers.push(header);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        Self {
            line,
            headers,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        }
    }
}

fn server(status: u16, body: Option<&str>, run: impl FnOnce(&str)) -> Vec<Request> {
    server_with(status, body, || {}, run)
}

fn server_with(
    status: u16,
    body: Option<&str>,
    mut before_reply: impl FnMut() + Send,
    run: impl FnOnce(&str),
) -> Vec<Request> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let location = if status == 307 {
        format!("Location: {url}/other\r\n")
    } else {
        String::new()
    };
    let length = body.map_or(50, str::len);
    let response = format!(
        "HTTP/1.1 {status} Test\r\n{location}Content-Type: application/json; charset=iso-8859-1\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    );
    thread::scope(|scope| {
        let (stop, finished) = mpsc::channel::<()>();
        let worker = scope.spawn(move || {
            let mut requests = vec![];
            while finished.try_recv() == Err(mpsc::TryRecvError::Empty) {
                let mut socket = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                requests.push(Request::read(&mut socket));
                before_reply();
                socket.write_all(response.as_bytes()).unwrap();
                if let Some(body) = body {
                    socket.write_all(body.as_bytes()).unwrap();
                } else {
                    // Leave the body incomplete until the client cancels.
                    assert!(match socket.read(&mut [0]) {
                        Ok(n) => n == 0,
                        Err(e) => matches!(
                            e.kind(),
                            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                        ),
                    });
                }
            }
            requests
        });
        run(&url);
        drop(stop);
        worker.join().unwrap()
    })
}

fn settings(url: &str) -> Settings {
    configured(url, "")
}

fn write(ai: &Service, settings: &Settings) -> Result<Option<String>, String> {
    ai.write(settings, STRINGS.get("answer"), || settings.clone())
}

fn configured(url: &str, source: &str) -> Settings {
    let settings = parse(&format!(
        include_str!("fixtures/ai/ai_config.toml"),
        url = url,
        source = source
    ));
    assert!(settings.errors.is_empty());
    settings
}

fn reply(text: Value) -> String {
    json!({"choices":[{"message":{"content":text}}]}).to_string()
}

#[test]
fn generated_text_keeps_lines_replaces_controls_and_counts_characters_like_an_answer() {
    let (_dir, ai) = service();
    let text = "A\r\nB\rC\nD\tE\0F\u{7f}G\u{80}H";
    let body = reply(json!(format!(
        "{text}{}",
        STRINGS.get("oversized_emoji").repeat(4000)
    )));
    let requests = server(200, Some(&body), |url| {
        let result = write(&ai, &settings(url)).unwrap().unwrap();
        let prefix = "A\nB\nC\nD E F G H";
        assert_eq!(
            result,
            format!(
                include_str!("fixtures/ai/truncated_emoji_summary.txt"),
                STRINGS
                    .get("oversized_emoji")
                    .repeat(3999 - prefix.chars().count()),
                prefix = prefix
            )
        );
    });
    assert_eq!(requests.len(), 1);
}

#[test]
fn chat_completions_uses_the_configured_url_key_and_options_and_reads_utf8() {
    let (_dir, ai) = service();
    let response = reply(json!(STRINGS.get("generated_thinking_and_summary")));
    let requests = server(200, Some(&response), |url| {
        ai.save(&settings(&format!("{url}/")), url, Some(KEY))
            .unwrap();
        for base in [url.to_owned(), format!("{url}/")] {
            let s = settings(&base);
            let result = ai
                .write(&s, STRINGS.get("formatted_answer"), || s.clone())
                .unwrap();
            assert!(result.as_deref() == Some(STRINGS.get("generated_summary")));
        }
    });
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.line, "POST /v1/chat/completions HTTP/1.1\r\n");
        assert!(
            request
                .headers
                .iter()
                .any(|h| h.starts_with("content-type: application/json"))
        );
        assert!(request.used(Some(KEY)));
        let body = &request.body;
        assert_eq!(body.as_object().unwrap().len(), 5);
        assert_eq!(body["model"], STRINGS.get("model_display_name"));
        assert_eq!(body["stream"], false);
        assert_eq!(body["reasoning_effort"], "none");
        assert_eq!(body["extra"], json!({"limit":5}));
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
        assert_eq!(body["messages"][0]["role"], "system");
        assert!(
            body["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("summary_length_instruction"))
        );
        assert_eq!(
            body["messages"][1],
            json!({"role":"user","content":STRINGS.get("formatted_answer")})
        );
    }
}

#[test]
fn disabled_settings_and_refused_keys_send_nothing() {
    let (_dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let mut off = settings(url);
        off.enabled = false;
        let mut hidden = settings(url);
        hidden.agent_text = false;
        for s in [Settings::default(), off, hidden] {
            assert!(write(&ai, &s).unwrap().is_none());
        }
        let address = "http://example.invalid/v1";
        let remote = settings(address);
        ai.save(&remote, address, Some(KEY)).unwrap();
        assert!(ai.has_key());
        let error = write(&ai, &remote).unwrap_err();
        assert!(error.contains("HTTPS"));
        ai.save(&remote, address, None).unwrap();
        assert!(
            ai.write(&settings(url), STRINGS.get("control_answer"), || settings(
                url
            ))
            .unwrap()
            .as_deref()
                == Some(STRINGS.get("done_reply"))
        );
    });
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].body["messages"][1]["content"],
        STRINGS.get("control_answer")
    );
}

#[test]
fn the_encrypted_file_opens_only_for_its_address_and_can_be_replaced_and_deleted() {
    let (dir, ai) = service();
    let path = dir.path().join("ai-key.bin");
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let s = settings(url);
        let other = settings(&format!("{url}/other"));
        assert!(!ai.has_key());
        write(&ai, &s).unwrap();
        ai.save(&s, url, Some(&format!("  {KEY}  "))).unwrap();
        let data = fs::read(&path).unwrap();
        assert!(!data.windows(KEY.len()).any(|bytes| bytes == KEY.as_bytes()));
        assert!(fs::read_to_string(&path).is_err());

        let reopened = Service::new(dir.path());
        assert!(reopened.has_key());
        assert!(reopened.save(&other, url, None).is_err());
        assert!(reopened.save(&other, url, Some(OTHER)).is_err());
        assert!(
            reopened
                .save(&Settings::default(), url, Some(OTHER))
                .is_err()
        );
        for invalid in ["  ", "a\nb", "a\0b"] {
            assert!(reopened.save(&s, url, Some(invalid)).is_err());
        }
        write(&reopened, &other).unwrap();
        write(&reopened, &s).unwrap();
        reopened.save(&s, url, Some(OTHER)).unwrap();
        write(&ai, &s).unwrap();
        ai.save(&other, &format!("{url}/other"), None).unwrap();
        assert!(!ai.has_key());
        ai.save(&s, url, None).unwrap();
        assert!(!path.exists() && !ai.has_key());
        write(&ai, &s).unwrap();
        fs::write(&path, [0, 1, 2]).unwrap();
        assert!(ai.has_key());
        write(&ai, &s).unwrap();
        ai.save(&s, url, None).unwrap();
        assert!(!ai.has_key());
    });
    let expected = [None, None, Some(KEY), Some(OTHER), None, None];
    assert_eq!(requests.len(), expected.len());
    for (request, key) in requests.iter().zip(expected) {
        assert!(request.used(key));
    }
}

#[test]
fn a_named_variable_is_read_each_time_and_never_falls_back_to_the_saved_key() {
    let (_dir, ai) = service();
    let name = format!("TAVLUK_TEST_AI_{}", std::process::id());
    let source = format!("api_key_env = '{name}'");
    let requests = server(200, Some(&reply(json!(KEY))), |url| {
        let s = configured(url, &source);
        ai.save(&settings(url), url, Some(OTHER)).unwrap();
        assert!(ai.has_key());
        // Windows permits process environment changes while other threads run.
        // Only this test uses this process-specific name.
        unsafe { env::set_var(&name, KEY) };
        let result = write(&ai, &s).unwrap().unwrap();
        assert!(!result.contains(KEY));
        unsafe { env::set_var(&name, "") };
        assert!(write(&ai, &s).is_err_and(|e| e.contains(&name)));
        unsafe { env::remove_var(&name) };
        assert!(write(&ai, &s).is_err_and(|e| e.contains(&name)));
    });
    assert_eq!(requests.len(), 1);
    assert!(requests[0].used(Some(KEY)));
    for status in [401, 403] {
        let requests = server(status, Some(STRINGS.get("rejected_body")), |url| {
            unsafe { env::set_var(&name, KEY) };
            let result = write(&ai, &configured(url, &source));
            unsafe { env::remove_var(&name) };
            let error = result.unwrap_err();
            assert!(error.contains(&status.to_string()) && error.contains(&name));
            assert!(!error.contains(STRINGS.get("rejected_detail")));
        });
        assert_eq!(requests.len(), 1);
    }
}

fn command(dir: &Path, url: &str, mode: &str) -> Settings {
    let count = std::path::absolute(dir.join("runs")).unwrap();
    let script = include_str!("fixtures/ai/key_command.js");
    let data = include_str!("fixtures/ai/key_command_data.json");
    let args = json!(["node.exe", "-e", script, count, mode, data]);
    configured(url, &format!("api_key_command = {args}"))
}

fn runs(dir: &Path) -> u64 {
    fs::metadata(dir.join("runs")).unwrap().len()
}

fn wait_for_run(dir: &Path, count: u64) {
    let start = Instant::now();
    while !dir.join("runs").metadata().is_ok_and(|m| m.len() >= count) {
        assert!(start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(5));
    }
}

fn change_during_command(change: impl FnOnce(&mut Settings)) {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let mut s = command(dir.path(), url, "wait");
        s.ai.as_mut().unwrap().timeout = 2;
        let current = Mutex::new(s.clone());
        thread::scope(|scope| {
            let pending = scope.spawn(|| {
                ai.write(&s, STRINGS.get("answer"), || {
                    current.lock().unwrap().clone()
                })
            });
            wait_for_run(dir.path(), 1);
            change(&mut current.lock().unwrap());
            fs::write(dir.path().join("runs.ready"), "").unwrap();
            assert!(pending.join().unwrap().unwrap().is_none());
        });
    });
    assert!(requests.is_empty());
}

#[test]
fn disabling_notifications_during_the_command_sends_nothing() {
    change_during_command(|s| s.enabled = false);
}

#[test]
fn disabling_agent_text_during_the_command_sends_nothing() {
    change_during_command(|s| s.agent_text = false);
}

#[test]
fn removing_ai_during_the_command_sends_nothing() {
    change_during_command(|s| s.ai = None);
}

#[test]
fn changing_the_address_during_the_command_sends_nothing() {
    change_during_command(|s| s.ai.as_mut().unwrap().url.push_str("/other"));
}

#[test]
fn command_errors_hide_output_and_never_use_a_saved_key() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        ai.save(&settings(url), url, Some(OTHER)).unwrap();
        for (mode, reason) in [
            ("fail", STRINGS.get("failed_process_code")),
            ("exit", STRINGS.get("timeout_process_code")),
            ("empty", STRINGS.get("empty_process_code")),
            ("two", STRINGS.get("empty_process_code")),
            ("hang", STRINGS.get("time_fragment")),
        ] {
            let mut s = command(dir.path(), url, mode);
            if mode == "hang" {
                s.ai.as_mut().unwrap().timeout = 1;
            }
            let start = Instant::now();
            let error = write(&ai, &s).unwrap_err();
            assert!(error.contains(reason) && error.contains(STRINGS.get("terminal_fragment")));
            for hidden in [KEY, OTHER, STRINGS.get("command_error_detail")] {
                assert!(!error.contains(hidden));
            }
            if mode == "hang" {
                assert!((0.9..2.5).contains(&start.elapsed().as_secs_f32()));
            }
        }
    });
    assert_eq!(runs(dir.path()), 5);
    assert!(requests.is_empty());
}

#[test]
fn remote_http_is_refused_before_starting_a_command() {
    let (dir, ai) = service();
    let s = command(dir.path(), "http://example.invalid/v1", "ok");
    assert!(write(&ai, &s).is_err_and(|e| e.contains("HTTPS")));
    assert!(!dir.path().join("runs").exists());
}

#[test]
fn a_command_key_is_reused_only_for_the_same_command_and_address() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(KEY))), |url| {
        ai.save(&settings(url), url, Some(OTHER)).unwrap();
        for base in [url.to_string(), format!("{url}/")] {
            let s = command(dir.path(), &base, "ok");
            let result = write(&ai, &s).unwrap().unwrap();
            assert!(!result.contains(KEY));
        }
        assert_eq!(runs(dir.path()), 1);
        write(&ai, &command(dir.path(), url, "other")).unwrap();
        assert_eq!(runs(dir.path()), 2);
        write(&ai, &command(dir.path(), &format!("{url}/other"), "other")).unwrap();
        assert_eq!(runs(dir.path()), 3);
    });
    assert_eq!(requests.len(), 4);
    assert!(requests[..2].iter().all(|r| r.used(Some(KEY))));
    assert!(requests[2..].iter().all(|r| r.used(Some(OTHER))));
}

#[test]
fn two_tabs_wait_for_the_same_command() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let s = command(dir.path(), url, "slow");
        let ready = Barrier::new(2);
        thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    ready.wait();
                    write(&ai, &s).unwrap();
                });
            }
        });
    });
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.used(Some(KEY))));
    assert_eq!(runs(dir.path()), 1);
}

#[test]
fn waiting_for_a_hanging_command_obeys_the_shorter_deadline() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let mut long = command(dir.path(), url, "hang");
        long.ai.as_mut().unwrap().timeout = 2;
        let mut short = long.clone();
        short.ai.as_mut().unwrap().timeout = 1;
        thread::scope(|scope| {
            let hanging = scope.spawn(|| write(&ai, &long));
            wait_for_run(dir.path(), 1);
            let start = Instant::now();
            let error = write(&ai, &short).unwrap_err();
            assert!(error.contains(STRINGS.get("full_key_timeout_error")));
            assert!((0.9..1.6).contains(&start.elapsed().as_secs_f32()));
            assert!(!hanging.is_finished());
            assert!(
                hanging
                    .join()
                    .unwrap()
                    .is_err_and(|e| e.contains(STRINGS.get("key_timeout_fragment")))
            );
        });
    });
    assert_eq!(runs(dir.path()), 1);
    assert!(requests.is_empty());
}

#[test]
fn a_late_401_does_not_forget_a_newer_command_key() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let new = command(dir.path(), url, "other");
        let refused = server_with(
            401,
            Some(""),
            || {
                write(&ai, &new).unwrap();
            },
            |old| {
                let error = write(&ai, &command(dir.path(), old, "ok")).unwrap_err();
                assert!(error.contains("401"));
            },
        );
        assert_eq!(refused.len(), 1);
        assert!(refused[0].used(Some(KEY)));
        write(&ai, &new).unwrap();
    });
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.used(Some(OTHER))));
    assert_eq!(runs(dir.path()), 2);
}

#[test]
fn a_401_returns_while_another_command_is_still_running() {
    let (dir, ai) = service();
    let requests = server(200, Some(&reply(json!(STRINGS.get("done_reply")))), |url| {
        let mut next = command(dir.path(), url, "wait");
        next.ai.as_mut().unwrap().timeout = 2;
        let (sent, received) = mpsc::channel();
        let refused = server_with(
            401,
            Some(""),
            || {
                sent.send(()).unwrap();
                wait_for_run(dir.path(), 2);
            },
            |old| {
                let first = command(dir.path(), old, "ok");
                thread::scope(|scope| {
                    let pending = scope.spawn(|| write(&ai, &first));
                    received.recv_timeout(Duration::from_secs(2)).unwrap();
                    let waiting = scope.spawn(|| write(&ai, &next));
                    wait_for_run(dir.path(), 2);
                    let start = Instant::now();
                    let error = pending.join().unwrap().unwrap_err();
                    assert!(error.contains("401"));
                    assert!(start.elapsed() < Duration::from_millis(500));
                    fs::write(dir.path().join("runs.ready"), "").unwrap();
                    waiting.join().unwrap().unwrap();
                });
            },
        );
        assert_eq!(refused.len(), 1);
    });
    assert_eq!(requests.len(), 1);
    assert_eq!(runs(dir.path()), 2);
}

#[test]
fn a_400_with_an_array_shows_the_redacted_reason_and_forgets_the_command_key() {
    let (dir, ai) = service();
    let body = json!([
        {"error":{"message":format!(include_str!("fixtures/ai/invalid_key_server_message.txt"), KEY = KEY)}},
        {"error":STRINGS.get("server_other_reason")}
    ])
    .to_string();
    let requests = server(400, Some(&body), |url| {
        let s = command(dir.path(), url, "ok");
        for run in 1..=2 {
            let error = write(&ai, &s).unwrap_err();
            for part in [
                "400",
                STRINGS.get("endpoint_fragment"),
                STRINGS.get("model_fragment"),
                STRINGS.get("key_fragment"),
                STRINGS.get("redacted_invalid_key_message"),
            ] {
                assert!(error.contains(part));
            }
            for hidden in [
                KEY,
                STRINGS.get("answer"),
                STRINGS.get("server_other_reason"),
            ] {
                assert!(!error.contains(hidden));
            }
            assert_eq!(runs(dir.path()), run);
        }
        let error = write(&ai, &settings(url)).unwrap_err();
        assert!(
            error.contains(STRINGS.get("invalid_key_fragment"))
                && !error.contains(STRINGS.get("key_fragment"))
        );
    });
    assert_eq!(requests.len(), 3);
    assert!(requests[..2].iter().all(|r| r.used(Some(KEY))));
    assert!(requests[2].used(None));
}

#[test]
fn a_refused_command_key_is_forgotten_without_retrying_the_request() {
    for status in [401, 403] {
        let (dir, ai) = service();
        let requests = server(status, Some(STRINGS.get("rejected_body")), |url| {
            let s = command(dir.path(), url, "ok");
            for run in 1..=2 {
                let error = write(&ai, &s).unwrap_err();
                assert!(error.contains(&status.to_string()) && error.contains("api_key_command"));
                assert!(!error.contains(STRINGS.get("rejected_detail")));
                assert_eq!(runs(dir.path()), run);
            }
        });
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|r| r.used(Some(KEY))));
    }
}

#[test]
fn errors_include_status_and_short_decoded_detail_and_redirects_are_not_followed() {
    let (_dir, ai) = service();
    let detail = format!(
        include_str!("fixtures/ai/server_detail_with_suffix.txt"),
        STRINGS.get("long_server_detail_character").repeat(200)
    );
    for (status, body, expected) in [
        (
            401,
            STRINGS.get("exposed_invalid_detail_body").to_string(),
            STRINGS.get("ai_key_label"),
        ),
        (
            403,
            json!({"error":STRINGS.get("invalid_partial_detail")}).to_string(),
            STRINGS.get("ai_key_label"),
        ),
        (
            400,
            STRINGS.get("invalid_key_escaped_body").to_string(),
            STRINGS.get("invalid_detail_fragment"),
        ),
        (
            400,
            json!({"error": detail}).to_string(),
            STRINGS.get("long_server_detail_character"),
        ),
        (307, String::new(), STRINGS.get("redirect_fragment")),
        (200, "{".into(), STRINGS.get("check_fragment")),
        (200, reply(Value::Null), STRINGS.get("empty_fragment")),
        (200, reply(json!("")), STRINGS.get("empty_fragment")),
        (200, reply(json!("\0\u{7f}")), STRINGS.get("empty_fragment")),
        (
            200,
            reply(json!(STRINGS.get("hidden_only_reply"))),
            STRINGS.get("empty_fragment"),
        ),
    ] {
        let requests = server(status, Some(&body), |url| {
            let s = settings(url);
            ai.save(&s, url, Some(KEY)).unwrap();
            let error = write(&ai, &s).unwrap_err();
            assert!(error.contains(expected));
            assert!(!error.contains(KEY) && !error.contains(STRINGS.get("answer")));
            if status == 400 {
                assert!(error.contains(STRINGS.get("key_fragment")));
                assert!(ai.has_key());
            }
            if matches!(status, 401 | 403) {
                assert!(
                    !error.contains(STRINGS.get("invalid_detail_fragment"))
                        && !error.contains(STRINGS.get("rejected_detail"))
                );
                assert!(ai.has_key());
            }
            if status != 200 {
                assert!(error.contains(&status.to_string()));
            }
            if expected == STRINGS.get("long_server_detail_character") {
                assert!(
                    error.contains(&STRINGS.get("long_server_detail_character").repeat(200))
                        && !error.contains(STRINGS.get("long_server_detail_suffix"))
                );
            }
        });
        assert_eq!(requests.len(), 1);
    }
    let body = STRINGS.get("generated_escaped_message_body");
    let requests = server(200, Some(body), |url| {
        let s = settings(url);
        ai.save(&s, url, Some(KEY)).unwrap();
        let result = write(&ai, &s).unwrap().unwrap();
        assert!(result.contains(STRINGS.get("generated_fragment")) && !result.contains(KEY));
    });
    assert_eq!(requests.len(), 1);
}

#[test]
fn the_command_and_response_share_one_deadline() {
    let (dir, ai) = service();
    let requests = server(200, None, |url| {
        let mut s = command(dir.path(), url, "slow");
        s.ai.as_mut().unwrap().timeout = 2;
        let start = Instant::now();
        let error = write(&ai, &s).unwrap_err();
        assert!(error.contains(STRINGS.get("timeout_label")));
        assert!((1.9..2.7).contains(&start.elapsed().as_secs_f32()));
    });
    assert_eq!(requests.len(), 1);
    assert!(requests[0].used(Some(KEY)));
}

#[test]
fn timeout_cancels_the_request_while_waiting_for_the_body() {
    let (_dir, ai) = service();
    let requests = server(200, None, |url| {
        let mut s = settings(url);
        s.ai.as_mut().unwrap().timeout = 1;
        let start = Instant::now();
        let error = write(&ai, &s).unwrap_err();
        assert!(error.contains(STRINGS.get("timeout_label")));
        assert!((0.9..2.5).contains(&start.elapsed().as_secs_f32()));
    });
    assert_eq!(requests.len(), 1);
}
