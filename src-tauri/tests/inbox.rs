use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tavluk_lib::{
    pty::{Sessions, transport::Key},
    shell::{Launch, Shell, encoded},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::{Pipes::*, Threading::WaitForSingleObject},
    },
    core::{GUID, HSTRING},
};

const EXE: &str = env!("CARGO_BIN_EXE_tavluk-notify");
const TAB: Key = Key {
    id: 27,
    generation: 1,
};

fn client(address: &str) -> Command {
    let mut cmd = Command::new(EXE);
    cmd.env("TAVLUK_NOTIFY", address)
        .env("TAVLUK_LANGUAGE", "ja");
    cmd
}

fn success(output: Output) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}

fn failure(output: Output) -> String {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(error.lines().count(), 1);
    error.trim_end().to_owned()
}

fn resources() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}

fn command(command: &str) -> Launch {
    Launch {
        command: command.into(),
        cwd: resources(),
        env: vec![],
    }
}

struct Tab {
    app: Arc<Sessions>,
    last: u32,
    bytes: usize,
    exited: bool,
    notices: Vec<Value>,
}

impl Tab {
    fn start(shell: Shell, launch: Launch) -> Self {
        let bin = Path::new(EXE).parent().unwrap();
        let app = Sessions::new(resources()).with_notifications(bin.into());
        let epoch = app.attach().epoch;
        app.launch(epoch, TAB, shell, (100, 30), launch).unwrap();
        Self {
            app,
            last: 0,
            bytes: 0,
            exited: false,
            notices: vec![],
        }
    }

    fn address(&self, key: Key) -> String {
        self.app.notification_env(key).unwrap().0
    }

    fn next(&mut self) {
        let batch = self.app.transport.poll(1, self.last, &[]).unwrap();
        self.last += 1;
        let mut frames = &batch[4..];
        assert!(!frames.is_empty(), "no output from tab");
        while !frames.is_empty() {
            let read = |i| u32::from_le_bytes(frames[i..i + 4].try_into().unwrap());
            assert_eq!((read(0), read(4)), (TAB.id, TAB.generation));
            let n = read(9) as usize;
            match frames[8] {
                0 => {
                    self.bytes += n;
                    // WSL asks the terminal for the cursor before it runs a Windows program.
                    if frames[13..13 + n].windows(4).any(|w| w == b"\x1b[6n") {
                        self.app.input(1, TAB, b"\x1b[1;1R".to_vec(), true).unwrap();
                    }
                }
                1 => self.exited = true,
                2 => {
                    let event: Value = serde_json::from_slice(&frames[13..13 + n]).unwrap();
                    if let Some(notice) = event.get("notice") {
                        self.notices.push(notice.clone());
                    }
                }
                _ => panic!(),
            }
            frames = &frames[13 + n..];
        }
    }

    fn wait_for_exit(&mut self) {
        let start = Instant::now();
        while !self.exited {
            assert!(start.elapsed() < Duration::from_secs(15));
            self.next();
        }
    }

    fn check_shell(mut self, detached: bool) {
        self.wait_for_exit();
        assert!(
            self.notices.contains(&json!({"text":"猫"})),
            "{:?}",
            self.notices
        );
        assert!(
            self.notices
                .contains(&json!({"title":"題", "text":"犬;鳥"}))
        );
        assert!(
            self.notices
                .contains(&json!({"title":"完了", "text":"本文"}))
        );
        if detached {
            assert!(self.notices.contains(&json!({"text":"別端末"})));
        }
        assert_eq!(self.notices.len(), if detached { 4 } else { 3 });
    }
}

fn powershell(shell: Shell) {
    let mut launch = shell.launch(&resources(), TAB.id).unwrap();
    let (exe, _) = launch.command.split_once(" -NoLogo").unwrap();
    let script = concat!(
        "$plugin = ($env:CLAUDE_CODE_PLUGIN_DIRS -split ';')[-1]\n",
        "if (![IO.File]::Exists(\"$plugin/../../tavluk-notify.exe\")) { exit 1 }\n",
        // The console of an English Windows cannot write Japanese by default.
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)\n",
        "[Console]::Write('\x1b]9;猫\x07\x1b]777;notify;題;犬;鳥\x1b\\')\n",
        "tavluk-notify.exe --title 完了 本文",
    );
    launch.command = format!("{exe} -NoProfile -EncodedCommand {}", encoded(script));
    Tab::start(shell, launch).check_shell(false);
}

#[test]
fn windows_powershell_sends_both_sequences_and_the_command() {
    powershell(Shell::PowerShell);
}

#[test]
fn pwsh_sends_both_sequences_and_the_command() {
    powershell(Shell::Pwsh);
}

#[test]
fn wsl_bash_sends_both_sequences_and_the_command_with_or_without_a_terminal() {
    let mut launch = Shell::Wsl.launch(&resources(), TAB.id).unwrap();
    let (exe, _) = launch.command.split_once(" --exec").unwrap();
    launch.command = format!(
        r#"{exe} --exec /bin/bash -c "source \"$TAVLUK_INIT\"; test -f \"$CLAUDE_CODE_PLUGIN_DIRS/../../tavluk-notify.exe\" || exit 1; printf '\e]9;猫\a\e]777;notify;題;犬;鳥\e\\'; tavluk-notify.exe --title 完了 本文; setsid -w tavluk-notify.exe 別端末 </dev/null >/dev/null 2>&1""#
    );
    Tab::start(Shell::Wsl, launch).check_shell(true);
}

#[test]
fn help_and_missing_arguments_or_environment_need_no_pipe() {
    let help = Command::new(EXE)
        .env_remove("TAVLUK_NOTIFY")
        .env("TAVLUK_LANGUAGE", "ja")
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success() && help.stderr.is_empty());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("使い方"));
    assert!(!help.contains("--claude-stop"));
    let missing = Command::new(EXE)
        .env_remove("TAVLUK_NOTIFY")
        .env("TAVLUK_LANGUAGE", "ja")
        .arg("猫")
        .output()
        .unwrap();
    assert!(failure(missing).contains("タブ"));
    assert!(failure(client("").args(["--title", "題"]).output().unwrap()).contains("本文"));
}

#[test]
fn help_and_command_errors_follow_the_tab_language() {
    let output = client("")
        .env("TAVLUK_LANGUAGE", "en")
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim_end(),
        "Usage: tavluk-notify.exe [--title TITLE] [--] MESSAGE..."
    );
    let output = client("")
        .env("TAVLUK_LANGUAGE", "en")
        .arg("--title")
        .output()
        .unwrap();
    assert_eq!(failure(output), "Enter a title and a message.");
}

fn stop(address: Option<&str>, entry: &str, input: &str) {
    let mut cmd = Command::new(EXE);
    if let Some(address) = address {
        cmd.env("TAVLUK_NOTIFY", address);
    } else {
        cmd.env_remove("TAVLUK_NOTIFY");
    }
    let mut child = cmd
        .arg("--claude-stop")
        .env("CLAUDE_CODE_ENTRYPOINT", entry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    success(child.wait_with_output().unwrap());
}

#[test]
fn only_an_interactive_stop_with_text_sends_one_silent_bounded_answer() {
    let mut tab = Tab::start(Shell::PowerShell, command("cmd.exe /d /c exit 0"));
    tab.wait_for_exit();
    let address = tab.address(TAB);
    let here = Some(address.as_str());
    let input =
        json!({"last_assistant_message": "答え「\"猫\"」\n犬".to_owned() + &"鳥".repeat(35000)})
            .to_string();
    for bad in [
        "",
        "{",
        "{}",
        r#"["本文"]"#,
        r#"{"last_assistant_message":null}"#,
        r#"{"last_assistant_message":""}"#,
        r#"{"last_assistant_message":" \n "}"#,
        r#"{"last_assistant_message":"本文"} trailing"#,
    ] {
        stop(here, "cli", bad);
    }
    stop(here, "sdk-cli", &input);
    stop(None, "cli", &input);
    stop(Some(&format!("{address}-absent")), "cli", &input);
    stop(here, "cli", &input);
    tab.next();
    let prefix = "答え「\"猫\"」\n犬";
    let expected = prefix.to_owned() + &"鳥".repeat(3999 - prefix.chars().count()) + "…";
    assert_eq!(tab.notices, [json!({"text":expected, "answer":true})]);
    success(
        client(&address)
            .args(["--claude-stop", "本文"])
            .output()
            .unwrap(),
    );
    tab.next();
    assert_eq!(tab.notices[1], json!({"text":"--claude-stop 本文"}));
    let emoji = json!({"last_assistant_message": "🐕".repeat(4001)});
    stop(here, "cli", &emoji.to_string());
    tab.next();
    assert_eq!(
        tab.notices[2],
        json!({"text":"🐕".repeat(3999) + "…", "answer":true})
    );
    let controls = json!({"last_assistant_message": format!("A\r\r\n{}B", "\0".repeat(3996))});
    stop(here, "cli", &controls.to_string());
    tab.next();
    assert_eq!(
        tab.notices[3],
        json!({"text":format!("A\n\n{}B", " ".repeat(3996)), "answer":true})
    );
    tab.app.close(1, TAB).unwrap();
    stop(here, "cli", &input);
    assert!(tab.app.transport.attach().1.is_empty());
}

#[test]
fn simultaneous_clients_pass_a_silent_client_even_after_the_shell_exits() {
    let mut tab = Tab::start(Shell::PowerShell, command("cmd.exe /d /c exit 0"));
    tab.wait_for_exit();
    let address = tab.address(TAB);
    let name = address.rsplit_once(',').unwrap().1;
    let silent = OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .unwrap();
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            client(&address)
                .args(["--title", "題 \"猫\"", "本文", "<&>"])
                .output()
                .unwrap()
        });
        let second = client(&address)
            .args(["--", "--help", "犬\n鳥"])
            .output()
            .unwrap();
        success(first.join().unwrap());
        success(second);
    });
    tab.next();
    assert_eq!(tab.notices.len(), 2);
    assert!(
        tab.notices
            .contains(&json!({"title":"題 \"猫\"", "text":"本文 <&>"}))
    );
    assert!(tab.notices.contains(&json!({"text":"--help 犬 鳥"})));
    let closed = "タブは閉じられています。";
    for key in [
        Key {
            generation: 2,
            ..TAB
        },
        Key { id: 28, ..TAB },
    ] {
        assert_eq!(
            failure(client(&tab.address(key)).arg("猫").output().unwrap()),
            closed
        );
    }
    tab.app.close(1, TAB).unwrap();
    assert_eq!(
        failure(client(&address).arg("猫").output().unwrap()),
        closed
    );
    tab.app.shutdown().unwrap();
    drop(silent);
}

#[test]
fn a_paused_reader_does_not_delay_the_reply_or_lose_the_notice() {
    let mut tab = Tab::start(
        Shell::PowerShell,
        command(r#"powershell.exe -NoProfile -Command "[Console]::Write('x' * 1048576)""#),
    );
    while tab.bytes <= 512 * 1024 {
        assert!(!tab.exited);
        tab.next();
    }
    success(client(&tab.address(TAB)).arg("猫").output().unwrap());
    tab.next();
    assert_eq!(tab.notices, [json!({"text":"猫"})]);
}

#[test]
fn only_a_complete_json_message_within_the_limit_is_accepted() {
    let mut tab = Tab::start(Shell::PowerShell, command("cmd.exe /d /c exit 0"));
    // Closing the tab while the program still starts makes Windows show an error box.
    tab.wait_for_exit();
    let address = tab.address(TAB);
    let name = address.rsplit_once(',').unwrap().1;
    let mut full = json!({"id":TAB.id, "generation":TAB.generation, "title":"", "text":"猫"})
        .to_string()
        .into_bytes();
    full.resize(16 * 1024, b' ');
    let mut oversized = full.clone();
    oversized.push(b' ');
    for (data, expected) in [
        (b"{".to_vec(), "通知の形式を確認してください。"),
        (full, "ok"),
        (oversized, "通知を短くしてください。"),
    ] {
        let mut pipe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
            .unwrap();
        pipe.write_all(&data).unwrap();
        let mut answer = [0; 512];
        let n = pipe.read(&mut answer).unwrap();
        assert_eq!(std::str::from_utf8(&answer[..n]).unwrap(), expected);
    }
}

#[test]
fn the_client_times_out_while_busy_and_while_waiting_for_an_answer() {
    let name = format!(
        r"\\.\pipe\tavluk-{}-{:?}",
        std::process::id(),
        GUID::new().unwrap()
    );
    // Leave the sole instance open until both clients have timed out.
    let mut server = unsafe {
        let handle = CreateNamedPipeW(
            &HSTRING::from(&name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            512,
            16384,
            0,
            None,
        );
        assert!(!handle.is_invalid());
        File::from_raw_handle(handle.0)
    };
    let start = Instant::now();
    let spawn = || {
        client(&format!("1,1,{name}"))
            .arg("猫")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let outputs = [spawn(), spawn()].map(|mut child| {
        // Bound the test even if the client's timeout regresses.
        if unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 7500) } != WAIT_OBJECT_0 {
            child.kill().unwrap();
        }
        child.wait_with_output().unwrap()
    });
    for output in outputs {
        assert!(failure(output).contains("Tavluk"));
    }
    assert!((4.0..7.5).contains(&start.elapsed().as_secs_f32()));
    let mut request = [0; 512];
    assert!(server.read(&mut request).unwrap() > 0);
}
