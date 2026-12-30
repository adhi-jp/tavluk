#![cfg(windows)]

#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/pty_windows.json"));

use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    os::windows::process::{ChildExt, CommandExt},
    path::PathBuf,
    process::{self, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tavluk_lib::{
    pty::{
        Sessions,
        transport::{Key, Total},
    },
    shell::{Launch, Profile, Shell, distributions, encoded},
    status::REPLY,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Console::*, Diagnostics::ToolHelp::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const TIMEOUT: Duration = Duration::from_secs(12);
// A shell that starts slowly ends behind one idle poll of the transport, which takes 15 seconds.
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);
const SIZE: (i16, i16) = (100, 30);
const TAB: Key = Key {
    id: 1,
    generation: 1,
};
static SERIAL: Mutex<()> = Mutex::new(());

fn resources() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}
fn command(command: String) -> Launch {
    Launch {
        command,
        cwd: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        env: vec![],
    }
}

struct Page {
    app: Sessions,
    last: u32,
    data: Vec<u8>,
    other: Vec<u8>,
    exit: bool,
}

impl Page {
    fn start(launch: Launch) -> Self {
        Self::start_as(Shell::PowerShell, launch)
    }

    fn start_as(shell: Shell, launch: Launch) -> Self {
        Self::start_sized(shell, launch, SIZE)
    }

    fn start_sized(shell: Shell, launch: Launch, size: (i16, i16)) -> Self {
        let app = Sessions::new(resources());
        let epoch = app.attach().epoch;
        app.launch(epoch, TAB, shell, size, launch).unwrap();
        Self {
            app,
            last: 0,
            data: vec![],
            other: vec![],
            exit: false,
        }
    }

    fn next(&mut self) {
        let bytes = self.app.transport.poll(1, self.last, &[]).unwrap();
        let read = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        self.last = read(0);
        let mut i = 4;
        while i < bytes.len() {
            let n = read(i + 9) as usize;
            if read(i) == TAB.id {
                assert!(!self.exit);
                match bytes[i + 8] {
                    0 => self.data.extend(&bytes[i + 13..i + 13 + n]),
                    1 => self.exit = true,
                    2 => {}
                    _ => panic!(),
                }
            } else if bytes[i + 8] == 0 {
                self.other.extend(&bytes[i + 13..i + 13 + n]);
            }
            i += 13 + n;
        }
    }
    fn until(&mut self, needle: &str) {
        let start = Instant::now();
        while !self
            .data
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
        {
            assert!(
                !self.exit && start.elapsed() < TIMEOUT,
                include_str!("fixtures/pty_windows/output_missing_needle.txt"),
                needle = needle,
                output = String::from_utf8_lossy(&self.data[..self.data.len().min(1500)])
            );
            self.next();
        }
    }
    fn eof(&mut self) {
        let start = Instant::now();
        while !self.exit {
            assert!(
                start.elapsed() < EXIT_TIMEOUT,
                "{}",
                STRINGS.get("missing_exit")
            );
            self.next();
            self.app
                .transport
                .ack(
                    1,
                    &[Total {
                        key: TAB,
                        bytes: self.data.len() as u64,
                    }],
                )
                .unwrap();
        }
    }
    fn send(&self, data: &[u8], reply: bool) {
        assert!(self.app.input(1, TAB, data.to_vec(), reply).unwrap());
    }
    fn process(&self, name: &str) -> Held {
        Held::from_output(&self.data, name)
    }
}

struct Held(OwnedHandle);
impl Held {
    fn from_output(bytes: &[u8], name: &str) -> Self {
        let data = String::from_utf8_lossy(bytes);
        let pid = data
            .split_once(name)
            .unwrap()
            .1
            .split_once(';')
            .unwrap()
            .0
            .parse()
            .unwrap();
        // Only open a child identified by its own test output.
        Held(unsafe {
            OwnedHandle::from_raw_handle(
                OpenProcess(
                    PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
                .unwrap()
                .0,
            )
        })
    }
    fn alive(&self) -> bool {
        // Borrow the process handle only for this nonblocking check.
        unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        if self.alive() {
            // Release even deliberately detached test children on assertion failure.
            unsafe {
                let _ = TerminateProcess(HANDLE(self.0.as_raw_handle()), 1);
                WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 2000);
            }
        }
    }
}

fn hidden(exe: &str, own_exit: bool) {
    let script = [
        tavluk_lib::shell::powershell_integration().as_str(),
        /* language:machine(PowerShell harness for parent and child lifecycle) */ r#"
        prompt
        [Console]::ReadLine() | Out-Null
        $p=Start-Process powershell.exe -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile -NonInteractive -Command Start-Sleep 45'
        prompt
        [Console]::WriteLine("ROOT=$PID;CHILD=$($p.Id);READY")
        [Console]::ReadLine() | Out-Null
        [Console]::Write('LAST')
    "#,
    ].join("\n");
    let mut page = Page::start(command(format!(
        "{exe} -NoProfile -EncodedCommand {}",
        encoded(&script)
    )));
    page.until("\x1b]133;A");
    assert!(!page.app.has_work(1, TAB).unwrap());
    page.send(b"go\r", false);
    page.until(";READY");
    let root = page.process("ROOT=");
    let child = page.process("CHILD=");
    assert!(root.alive() && child.alive());
    assert!(page.app.has_work(1, TAB).unwrap());
    if own_exit {
        page.send(b"go\r", false);
        page.eof();
        page.until("LAST");
    } else {
        page.app.close(1, TAB).unwrap();
        page.app.close(1, TAB).unwrap();
    }
    assert!(!root.alive() && !child.alive());
}

#[test]
fn store_pwsh_hidden_child_ends_with_its_tab_beside_another_store_pwsh() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // Processes of one Store package share a job, so a second tab is the case that can fail.
    let mut first = Page::start(command(format!(
        "pwsh.exe -NoProfile -EncodedCommand {}",
        encoded("[Console]::WriteLine(\"FIRST=$PID;READY\"); Start-Sleep 45")
    )));
    first.until(";READY");
    let shell = first.process("FIRST=");
    hidden("pwsh.exe", false);
    assert!(shell.alive());
}

#[test]
fn windows_powershell_hidden_child_ends_on_close_and_shell_exit() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    hidden("powershell.exe", false);
    hidden("powershell.exe", true);
}

#[test]
fn powershell_preserves_profile_prompt_and_exit_values() {
    profile("powershell.exe");
}

#[test]
fn pwsh_preserves_profile_prompt_and_exit_values() {
    profile("pwsh.exe");
}

fn profile(exe: &str) {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let script = [
        r#"
        function global:prompt { "PROFILE=$?,$LASTEXITCODE" }
        function global:PSConsoleHostReadLine { 'profile-line' }
        "#,
        tavluk_lib::shell::powershell_integration().as_str(),
        r#"
        $global:LASTEXITCODE=37
        Write-Error $env:TAVLUK_TEST_ERROR -ErrorAction SilentlyContinue
        $text=prompt
        [Console]::Write("$text,$LASTEXITCODE;")
        $line=PSConsoleHostReadLine
        [Console]::Write("LINE=$line;")
        "#,
    ]
    .join("\n");
    let mut launch = command(format!(
        "{exe} -NoProfile -EncodedCommand {}",
        encoded(&script)
    ));
    launch.env.push((
        "TAVLUK_TEST_ERROR".into(),
        STRINGS.get("profile_error").into(),
    ));
    let mut page = Page::start(launch);
    page.eof();
    page.until("\x1b]133;D;1\x1b\\\x1b]133;A\x1b\\\x1b]9;9;");
    page.until("PROFILE=False,37,37;");
    page.until("\x1b]133;C\x1b\\LINE=profile-line;");
}

fn typed(page: &mut Page, line: &str, expected: &[&str]) {
    page.data.clear();
    page.send(format!("{line}\r").as_bytes(), false);
    page.until("TEST>");
    let output = String::from_utf8_lossy(&page.data);
    assert!(output.contains("\x1b]133;C"), "{output:?}");
    let mut rest = output.as_ref();
    for part in expected {
        rest = rest
            .split_once(part)
            .unwrap_or_else(|| {
                panic!(
                    include_str!("fixtures/pty_windows/output_missing_part.txt"),
                    part = part,
                    output = output
                )
            })
            .1;
    }
}

const TEXT: &str =
    "[--no-daemon][-c][tui.notification_method=osc9][-c][tui.notification_condition=always]";

fn codex_arguments(page: &mut Page, bash: bool, options: &str) {
    typed(
        page,
        "codex mcp add NAME -- npx -y PKG",
        &[&format!("ARGS{options}[mcp][add][NAME][--][npx][-y][PKG]!")],
    );
    typed(
        page,
        r#"codex -i a.png,b.png "a b""#,
        &[&format!("ARGS{options}[-i][a.png,b.png][a b]!")],
    );
    typed(
        page,
        "echo INPUT | codex pipe",
        &[&format!("ARGS{options}[pipe]!"), "READ[INPUT]"],
    );
    let code = if bash { "$?" } else { "$LASTEXITCODE" };
    typed(
        page,
        &format!(r#"codex one; codex two; echo "CODE={code}!""#),
        &[
            &format!("ARGS{options}[one]!"),
            &format!("ARGS{options}[two]!"),
            "CODE=37!",
        ],
    );
    for (line, args) in [
        ("codex x queue", "[x][queue]"),
        ("codex x remote-control", "[x][remote-control]"),
        ("codex resume queue", "[resume][queue]"),
        ("codex -C queue", "[-C][queue]"),
        ("codex -i a.png queue", "[-i][a.png][queue]"),
        ("codex -- --no-daemon", "[--][--no-daemon]"),
    ] {
        typed(page, line, &[&format!("ARGS{args}!")]);
    }
    let options = options.replace("[--no-daemon]", "");
    for (line, args) in [
        ("codex queue x", "[queue][x]"),
        ("codex remote-control x", "[remote-control][x]"),
        ("codex x --remote=host", "[x][--remote=host]"),
        ("codex x --no-daemon", "[x][--no-daemon]"),
        ("codex x queue --no-daemon", "[x][queue][--no-daemon]"),
        ("codex --no-daemon x queue", "[--no-daemon][x][queue]"),
        ("codex queue -- --no-daemon", "[queue][--][--no-daemon]"),
    ] {
        typed(page, line, &[&format!("ARGS{options}{args}!")]);
    }
}

const WSL_MESSAGES: &str = r#"[-c][mcp_servers.tavluk={command='bash',args=["/with space/resources/shell/codex-mcp.bash"],env_vars=['TAVLUK_MESSAGES','TAVLUK_LANGUAGE','CODEX_HOME','CODEX_SQLITE_HOME','TAVLUK_BIN','WSLENV','WSL_INTEROP'],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}]"#;

fn compare_powershell_codex_args(page: &mut Page, line: &str, options: &str) {
    let args = |page: &mut Page, line: &str| {
        typed(page, line, &[]);
        let output = String::from_utf8_lossy(&page.data);
        output
            .lines()
            .find_map(|line| {
                let (_, args) = line.split_once("ARGS")?;
                let (args, _) = args.rsplit_once('!')?;
                Some(args.to_owned())
            })
            .unwrap_or_else(|| {
                panic!(
                    include_str!("fixtures/pty_windows/incomplete_args_output.txt"),
                    line = line,
                    output = output
                )
            })
    };
    let user_args = line.strip_prefix("codex").unwrap();
    let direct = args(page, &format!(r".\codex.cmd{user_args}"));
    let hooked = args(page, line);
    assert_eq!(hooked, format!("{options}{direct}"), "{line}");
}

fn check_powershell_codex_line(page: &mut Page, line: &str, expected: &str) {
    typed(
        page,
        &format!("Test-CodexMessageOption '{}'", line.replace('\'', "''")),
        &[expected],
    );
}

fn powershell_codex_angle_brackets(page: &mut Page, direct: bool) {
    for (line, direct_messages) in [
        (STRINGS.get("codex_html_fix_prompt"), true),
        (STRINGS.get("codex_angle_path_review"), true),
        (STRINGS.get("codex_angle_multiword_review"), false),
    ] {
        let expected = if direct && direct_messages {
            "MCP=True!"
        } else {
            "MCP=False!"
        };
        check_powershell_codex_line(page, line, expected);
    }
}

fn codex_messages(page: &mut Page, bash: bool) {
    let (enable, disable_text, disable_messages, messages) = if bash {
        (
            "export TAVLUK_MESSAGES=1",
            "unset TAVLUK_AGENT_TEXT",
            "unset TAVLUK_MESSAGES",
            WSL_MESSAGES,
        )
    } else {
        (
            "$env:TAVLUK_MESSAGES = '1'",
            "Remove-Item Env:TAVLUK_AGENT_TEXT",
            "Remove-Item Env:TAVLUK_MESSAGES",
            "[-c][mcp_servers.tavluk={command='tavluk-agent.exe',args=['mcp','codex'],env_vars=['TAVLUK_MESSAGES','TAVLUK_LANGUAGE','CODEX_HOME','CODEX_SQLITE_HOME'],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}]",
        )
    };
    typed(page, enable, &[]);
    let text = format!("ARGS{TEXT}");
    let with_messages = format!("{TEXT}{messages}");
    codex_arguments(page, bash, &with_messages);
    typed(
        page,
        STRINGS.get("codex_exec_mentioned_in_prompt"),
        &[&format!(
            include_str!("fixtures/pty_windows/echo_exec_mentioned_in_prompt.txt"),
            text = text,
            messages = messages
        )],
    );
    for (line, args) in [
        ("codex exec", "[exec]"),
        ("codex -m x exec", "[-m][x][exec]"),
        ("codex e", "[e]"),
        ("codex review", "[review]"),
    ] {
        typed(page, line, &[&format!("{text}{args}!")]);
    }
    if bash {
        let without_no_daemon = with_messages.strip_prefix("[--no-daemon]").unwrap();
        for (line, args, options) in [
            ("codex -C Queue", "[-C][Queue]", with_messages.as_str()),
            ("codex -C E", "[-C][E]", with_messages.as_str()),
            (
                STRINGS.get("mixed_case_queue_command"),
                "[Queue][x]",
                with_messages.as_str(),
            ),
            (
                "codex --Remote=host",
                "[--Remote=host]",
                with_messages.as_str(),
            ),
            ("codex", "", with_messages.as_str()),
            ("codex -C queue", "[-C][queue]", ""),
            ("codex e", "[e]", TEXT),
            ("codex --remote=host", "[--remote=host]", without_no_daemon),
        ] {
            typed(
                page,
                &format!(
                    r#"(shopt -s nocasematch; {line}; status=$?; shopt -p nocasematch; printf 'CODE=%s!\n' "$status")"#
                ),
                &[
                    &format!("ARGS{options}{args}!"),
                    "shopt -s nocasematch",
                    "CODE=37!",
                ],
            );
        }
    }
    if !bash {
        typed(
            page,
            r#"codex -m x -i a.png,b.png "a b" -- 7 'x=y'"#,
            &[&format!(
                "{text}{messages}[-m][x][-i][a.png,b.png][a b][--][7][x=y]!"
            )],
        );
        for line in [
            r#"codex 'a"b'"#,
            STRINGS.get("codex_japanese_readme_review"),
            STRINGS.get("codex_japanese_readme_review_with_model"),
            STRINGS.get("codex_english_readme_review"),
            STRINGS.get("codex_english_windows_path_review"),
            STRINGS.get("codex_review_prompt_with_model_config"),
            STRINGS.get("codex_review_prompt_with_project_config"),
            "codex '50%' to '80%'",
        ] {
            compare_powershell_codex_args(page, line, &with_messages);
        }
        for line in [
            r#"codex 'see C:\dir\"a" review b'"#,
            STRINGS.get("codex_review_prompt_with_trailing_backslash"),
            STRINGS.get("codex_review_prompt_with_quoted_phrase"),
            r#"codex '"e"'"#,
            STRINGS.get("codex_quoted_exec_prompt"),
            STRINGS.get("codex_unquoted_exec_prompt"),
        ] {
            compare_powershell_codex_args(page, line, TEXT);
        }
        for (line, expected) in [
            ("codex -m a, b", "MCP=True!"),
            ("codex -m a, <# exec #>b", "MCP=False!"),
            ("codex -m a, <# comment #>b", "MCP=False!"),
            ("codex -m a, 'b & c'", "MCP=False!"),
            ("codex -m a, queue", "MCP=False! SAME=True!"),
            ("codex -m a, '--no-daemon'", "MCP=False! SAME=True!"),
            ("codex -m $x, queue", "MCP=False! SAME=True!"),
            ("codex -m a, <# queue #>b", "MCP=False! SAME=True!"),
            ("codex 'a, queue'", "MCP=True! SAME=False!"),
            (
                STRINGS.get("codex_queue_in_prompt"),
                "MCP=True! SAME=False!",
            ),
            (
                STRINGS.get("codex_no_daemon_in_prompt"),
                "MCP=True! SAME=False!",
            ),
        ] {
            check_powershell_codex_line(page, line, expected);
        }
        for line in [
            "codex --% --no-daemon",
            "codex --`% --no-daemon x",
            "codex --% queue",
            "codex --% --remote=host more",
            "codex -m: --no-daemon",
            "codex -m:queue",
            r#"codex 'Explain "codex --no-daemon"'"#,
            STRINGS.get("codex_mixed_quote_prompt"),
            r#"codex 'x" -- "y' --no-daemon"#,
            r#"codex 'foo " -- " now' --no-daemon"#,
            "codex -m a, ' -- ' --no-daemon",
            "codex -C queue",
            "codex -- --no-daemon",
            r#"codex '"--"' --no-daemon"#,
            r#"codex -m a, "--" --no-daemon"#,
            r#"codex -m a, "-C" queue"#,
        ] {
            check_powershell_codex_line(page, line, "MCP=False! SAME=True!");
        }
        powershell_codex_angle_brackets(page, false);
        for (line, args) in [
            ("$verb = 'exec'; codex $verb", "[exec]"),
            (r#"$verb = 'e'; codex "$verb""#, "[e]"),
            ("$verbs = @('review'); codex @verbs", "[review]"),
            ("codex $('exec')", "[exec]"),
            ("codex ('re' + 'view')", "[review]"),
            ("$verb = 'e'; codex -- $verb", "[--][e]"),
            ("codex -- 'review'", "[--][review]"),
            ("codex --% exec", "[exec]"),
        ] {
            typed(page, line, &[&format!("{text}{args}!")]);
        }
        for line in [
            "$verb = 'exec'; codex -m:$verb",
            "$verb = 'exec'; codex -i a.png,$verb",
            "codex -m:exec",
            "codex -i a.png,review",
            "codex --% hello",
            r#"codex 'e"x"ec'"#,
            r#"codex 'a"' 'b exec c'"#,
            r#"codex 'b review c' 'a"'"#,
            r#"codex -m:'a " exec " b'"#,
            STRINGS.get("codex_japanese_readme_review_with_caret"),
            r#"codex "a`nb""#,
            "codex ''",
        ] {
            typed(page, line, &[&text]);
            let output = String::from_utf8_lossy(&page.data);
            assert!(!output.contains("mcp_servers.tavluk="), "{output:?}");
        }
        for line in [
            r#"codex "ex`rec"; echo "CODE=$LASTEXITCODE!""#,
            r#"codex "exec`0suffix"; echo "CODE=$LASTEXITCODE!""#,
        ] {
            typed(page, line, &[&format!("{text}[exec]!"), "CODE=37!"]);
        }
        typed(
            page,
            "$verb = 'exec'; echo INPUT | codex $verb pipe",
            &[&format!("{text}[exec][pipe]!"), "READ[INPUT]"],
        );
        typed(
            page,
            r#"$verb = 'review'; codex $verb; codex live; echo "CODE=$LASTEXITCODE!""#,
            &[
                &format!("{text}[review]!"),
                &format!("{text}{messages}[live]!"),
                "CODE=37!",
            ],
        );
    }
    typed(page, disable_text, &[]);
    let options = format!("[--no-daemon]{messages}");
    codex_arguments(page, bash, &options);
    typed(
        page,
        STRINGS.get("codex_greeting"),
        &[&format!("ARGS{options}[hello]!")],
    );
    typed(page, "codex review", &["ARGS[review]!"]);
    if !bash {
        typed(page, "$verb = 'exec'; codex $verb", &["ARGS[exec]!"]);
    }
    typed(page, disable_messages, &[]);
    typed(page, STRINGS.get("codex_plain_prompt"), &["ARGS[plain]!"]);
}

fn powershell_codex(shell: Shell) {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // Like an npm shim, forward the original argument string to a native program.
    std::fs::write(
        dir.path().join("codex.cmd"),
        r#"@"%TEST_NODE%" "%~dp0args.cjs" %*"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("args.cjs"), r#"
        const args = process.argv.slice(2);
        console.log("ARGS" + args.map(a => "[" + a + "]").join("") + "!");
        if (args.at(-1) === "pipe") console.log("READ[" + require("fs").readFileSync(0, "utf8").trim() + "]");
        process.exitCode = 37;
    "#).unwrap();
    let mut launch = shell.launch(&resources(), TAB.id).unwrap();
    launch.cwd = dir.path().to_owned();
    let (exe, _) = launch.command.split_once(" -NoLogo").unwrap();
    let script = [
        ". ([scriptblock]::Create($env:TAVLUK_TEST_SHELL_SETUP))",
        tavluk_lib::shell::powershell_integration().as_str(),
    ]
    .join("\n");
    launch.command = format!(
        "{exe} -NoProfile -NoLogo -NoExit -EncodedCommand {}",
        encoded(&script)
    );
    assert!(launch.command.encode_utf16().count() < 32_767);
    // The test setup travels in the environment so only the app's integration
    // and the setup call count against CreateProcess's command-line limit.
    launch.env.push((
        "TAVLUK_TEST_SHELL_SETUP".into(),
        include_str!("fixtures/shell/powershell_codex_pty.ps1").into(),
    ));
    launch.env.push((
        "TAVLUK_TEST_ERROR".into(),
        STRINGS.get("readline_error").into(),
    ));
    let mut page = Page::start_sized(shell, launch, (512, 30));
    page.until("TEST>");
    typed(
        &mut page,
        "Test-TavlukReadLineStatus",
        &[
            "READLINE=False,fixture-line!",
            "READLINE=True,fixture-line!",
        ],
    );
    codex_arguments(&mut page, false, TEXT);
    typed(
        &mut page,
        "do { codex a } while ($(codex b | Out-Host; $false))",
        &[&format!("ARGS{TEXT}[a]!"), &format!("ARGS{TEXT}[b]!")],
    );
    typed(
        &mut page,
        r#"$x = 'host'; codex "--remote=$x""#,
        &[&format!(
            "ARGS{}[--remote=host]!",
            TEXT.strip_prefix("[--no-daemon]").unwrap()
        )],
    );
    typed(&mut page, "Remove-Item Env:TAVLUK_AGENT_TEXT", &[]);
    typed(
        &mut page,
        STRINGS.get("codex_plain_prompt"),
        &["ARGS[plain]!"],
    );
    typed(&mut page, "$env:TAVLUK_AGENT_TEXT = '1'", &[]);
    for line in ["codex --% --no-daemon", "codex -m:queue"] {
        check_powershell_codex_line(&mut page, line, "MCP=False! SAME=True!");
    }
    codex_messages(&mut page, false);
    typed(
        &mut page,
        "$env:TAVLUK_AGENT_TEXT = '1'; $env:TAVLUK_MESSAGES = '1'",
        &[],
    );
    typed(&mut page, "$env:TAVLUK_TEST_VERB = 'exec'", &[]);
    for line in ["codex 'e^xec'", "codex '%TAVLUK_TEST_VERB%'"] {
        typed(&mut page, line, &[&format!("ARGS{TEXT}[exec]!")]);
    }
    typed(&mut page, "$env:TV_TEST_ARG = 'x exec'", &[]);
    typed(
        &mut page,
        "codex -m%TV_TEST_ARG%",
        &[&format!("ARGS{TEXT}[-mx][exec]!")],
    );
    typed(&mut page, "Set-Item 'Env:TV TEST SPACE' 'exec'", &[]);
    for line in [
        STRINGS.get("quoted_env_var_command"),
        STRINGS.get("unquoted_env_var_command"),
    ] {
        typed(&mut page, line, &[&format!("ARGS{TEXT}[exec]!")]);
    }
    typed(&mut page, "codex -m^x", &[&format!("ARGS{TEXT}[-mx]!")]);
    if matches!(shell, Shell::Pwsh) {
        typed(
            &mut page,
            r#"codex "`u{25}TAVLUK_TEST_VERB`u{25}""#,
            &[&format!("ARGS{TEXT}[exec]!")],
        );
        for (line, args) in [
            (
                STRINGS.get("codex_environment_piecewise_quoted_prompt"),
                "[exec][hello]",
            ),
            (
                STRINGS.get("codex_environment_end_quoted_prompt"),
                "[exec][hello]",
            ),
            (
                r#"codex "`u{25}TV" TEST "SPACE`u{25}" hello"#,
                "[exec][hello]",
            ),
            (
                r#"codex -c:"`u{25}TV" TEST "SPACE`u{25}" hello"#,
                "[-c:exec][hello]",
            ),
            (
                STRINGS.get("codex_environment_with_model_prefix_prompt"),
                "[-mexec][hello]",
            ),
        ] {
            typed(&mut page, line, &[&format!("ARGS{TEXT}{args}!")]);
        }
    }
    let with_messages = format!("ARGS{TEXT}[-c][mcp_servers.tavluk=");
    for (line, args) in [
        ("codex '50%'", "[50%]!"),
        ("codex '50% to 80%'", "[50% to 80%]!"),
        (r#"codex 'C:\plain\'"#, r#"[C:\plain\]!"#),
    ] {
        typed(&mut page, line, &[&with_messages, args]);
    }
    let trailing_slash = r#"codex -m 'a b\' 'c exec --help'"#;
    if matches!(shell, Shell::PowerShell) {
        check_powershell_codex_line(
            &mut page,
            STRINGS.get("codex_prompt_after_windows_directory"),
            "MCP=False! SAME=True!",
        );
        typed(
            &mut page,
            trailing_slash,
            &[&format!("ARGS{TEXT}[-m]"), "[exec][--help]!"],
        );
    } else {
        typed(
            &mut page,
            "Write-Output ('ARGMODE' + (Test-Path Variable:PSNativeCommandArgumentPassing))",
            &[],
        );
        if String::from_utf8_lossy(&page.data).contains("ARGMODETrue") {
            typed(
                &mut page,
                trailing_slash,
                &[&with_messages, r#"[-m][a b\][c exec --help]!"#],
            );
        } else {
            typed(&mut page, trailing_slash, &[&format!("ARGS{TEXT}[-m]")]);
        }
    }
    for (folder, file) in [("native", "codex.exe"), ("script", "codex.ps1")] {
        // The input hook resolves these files without launching them.
        let path = dir.path().join(folder);
        fs::create_dir(&path).unwrap();
        fs::write(path.join(file), b"").unwrap();
        typed(
            &mut page,
            &format!(
                r#"$env:Path = Join-Path $PWD.Path '{folder}'; Write-Output ('RESOLVED=' + ((Get-Command codex).Path -eq (Join-Path $env:Path '{file}')) + '!')"#
            ),
            &["RESOLVED=True!"],
        );
        if file == "codex.exe" {
            for (line, expected) in [
                ("codex -m a, <# exec #> b", "MCP=False!"),
                ("codex -m a, <# comment #> b", "MCP=True!"),
            ] {
                check_powershell_codex_line(&mut page, line, expected);
            }
        }
        powershell_codex_angle_brackets(&mut page, true);
    }
    typed(&mut page, "$env:Path = $PWD.Path", &[]);
    typed(
        &mut page,
        r#"function Mine { "ALIAS[$($args -join ',')]!" }; Set-Alias codex Mine"#,
        &[],
    );
    typed(&mut page, STRINGS.get("codex_greeting"), &["ALIAS[hello]!"]);
    typed(
        &mut page,
        r#"Remove-Item Alias:codex; function codex { "FUNC[$($args -join ',')]!" }"#,
        &[],
    );
    typed(&mut page, STRINGS.get("codex_greeting"), &["FUNC[hello]!"]);
    page.send(b"exit\r", false);
    page.eof();
}

#[test]
fn windows_powershell_codex_preserves_arguments_input_exit_and_own_alias_and_function() {
    powershell_codex(Shell::PowerShell);
}

#[test]
fn pwsh_codex_preserves_arguments_input_exit_and_own_alias_and_function() {
    powershell_codex(Shell::Pwsh);
}

fn bash_codex(profile: &str, expected: Option<&str>) {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(
        home.path().join("codex"),
        r#"#!/bin/bash
printf ARGS
printf '[%s]' "$@"
printf '!\n'
if [[ ${!#} == pipe ]]; then read -r line; printf 'READ[%s]\n' "$line"; fi
exit 37
"#,
    )
    .unwrap();
    std::fs::write(
        home.path().join(".bash_profile"),
        format!(
            r#"
        HISTFILE=/dev/null
        PS1='TEST> '
        unset TAVLUK_MESSAGES
        export TAVLUK_BIN='/with space'
        PATH=$HOME
        [[ $(type -P codex) == "$HOME/codex" ]] || exit 1
        export TAVLUK_AGENT_TEXT=1
        {profile}
    "#
        ),
    )
    .unwrap();
    let mut launch = Shell::Wsl.launch(&resources(), TAB.id).unwrap();
    launch.cwd = home.path().to_owned();
    let init = home.path().join("integration.bash");
    let script = include_str!("../resources/shell/integration.bash");
    std::fs::write(&init, format!("export HOME=${{TAVLUK_INIT%/*}}\n{script}")).unwrap();
    launch
        .env
        .iter_mut()
        .find(|(k, _)| k == "TAVLUK_INIT")
        .unwrap()
        .1 = init.into_os_string();
    let mut page = Page::start_sized(Shell::Wsl, launch, (512, 30));
    page.until("TEST>");
    if let Some(expected) = expected {
        typed(&mut page, STRINGS.get("codex_greeting"), &[expected]);
        if profile.starts_with("alias ") {
            typed(
                &mut page,
                r#"unalias codex; echo "TYPE=$(type -t codex)""#,
                &["TYPE=file"],
            );
        }
    } else {
        codex_arguments(&mut page, true, TEXT);
        codex_messages(&mut page, true);
    }
    page.send(b"exit\r", false);
    page.eof();
}

#[test]
fn wsl_bash_codex_arguments_and_pipeline_survive() {
    bash_codex("set -u", None);
    bash_codex("unset TAVLUK_AGENT_TEXT", Some("ARGS[hello]!"));
    bash_codex(
        "unset TAVLUK_AGENT_TEXT; export TAVLUK_MESSAGES=1",
        Some(&format!("ARGS[--no-daemon]{WSL_MESSAGES}[hello]!")),
    );
}

#[test]
fn wsl_bash_leaves_the_users_own_alias_and_function_untouched() {
    bash_codex(
        STRINGS.get("codex_bash_alias"),
        Some(STRINGS.get("alias_greeting")),
    );
    bash_codex(
        r#"function codex { echo FUNC "$@"; }"#,
        Some(STRINGS.get("function_greeting")),
    );
    bash_codex(
        STRINGS.get("codex_bash_alias_with_agent_messages"),
        Some(STRINGS.get("alias_greeting")),
    );
    bash_codex(
        r#"function codex { echo FUNC "$@"; }; export TAVLUK_MESSAGES=1"#,
        Some(STRINGS.get("function_greeting")),
    );
}

#[test]
fn missing_bundle_reports_filename() {
    let app = Sessions::new(resources().join("absent"));
    let e = app.attach().epoch;
    assert!(
        app.launch(e, TAB, Shell::PowerShell, SIZE, command("cmd.exe".into()))
            .unwrap_err()
            .contains("conpty.dll")
    );
}

fn fixture(test: &str, mode: &str) -> Launch {
    let mut launch = command(format!(
        r#""{}" --exact {test} --nocapture"#,
        env::current_exe().unwrap().display()
    ));
    launch.env.push(("TAVLUK_CHILD".into(), mode.into()));
    launch
}

fn mode() -> String {
    env::var("TAVLUK_CHILD").unwrap_or_default()
}

// Graphics sent by full-screen applications must reach the page byte for byte.
const GRAPHICS: &str = "\x1b_Ga=T,t=d,f=100,c=4,r=3,q=2,i=7,m=0,C=1;iVBORw0KGgo=\x1b\\";

fn query() {
    // Wait for the parent to answer the host's own startup DA1 request.
    println!("HOST-READY");
    io::stdin().read_line(&mut String::new()).unwrap();
    // These standard handles must refer to the new console even under Cargo redirection.
    let (input, output) = unsafe {
        (
            GetStdHandle(STD_INPUT_HANDLE).unwrap(),
            GetStdHandle(STD_OUTPUT_HANDLE).unwrap(),
        )
    };
    // Enable VT I/O on the test child's private console.
    unsafe {
        SetConsoleMode(
            output,
            ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        )
        .unwrap();
        SetConsoleMode(
            input,
            ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_WINDOW_INPUT | ENABLE_EXTENDED_FLAGS,
        )
        .unwrap();
    }
    print!("\x1b]7501;?\x07\x1b[c");
    io::stdout().flush().unwrap();
    let mut chars = String::new();
    let start = Instant::now();
    let mut resized = false;
    while start.elapsed() < TIMEOUT
        && (!resized
            || !chars.ends_with(
                STRINGS
                    .get("input_second_character")
                    .chars()
                    .next()
                    .unwrap(),
            ))
    {
        // Read only when console input is available.
        if unsafe { WaitForSingleObject(input, 25) } != WAIT_OBJECT_0 {
            continue;
        }
        let mut records = [INPUT_RECORD::default(); 64];
        let mut n = 0;
        // The buffer holds all n initialized records returned by the call.
        unsafe {
            ReadConsoleInputW(input, &mut records, &mut n).unwrap();
        }
        for event in &records[..n as usize] {
            if event.EventType as u32 == WINDOW_BUFFER_SIZE_EVENT {
                // The event type identifies the resize record.
                let size = unsafe { event.Event.WindowBufferSizeEvent.dwSize };
                if size.X == 83 && size.Y == 22 {
                    resized = true;
                    println!("RESIZED");
                }
            } else if event.EventType as u32 == KEY_EVENT {
                // EventType selects the key branch of the union.
                let key = unsafe { event.Event.KeyEvent };
                if key.bKeyDown.as_bool() {
                    // For ReadConsoleInputW the character member contains a UTF-16 code unit.
                    let c = unsafe { key.uChar.UnicodeChar };
                    if c != 0 {
                        chars.push(char::from_u32(c as u32).unwrap());
                        if chars
                            .ends_with(STRINGS.get("input_first_character").chars().next().unwrap())
                        {
                            println!("RECEIVED");
                        }
                    }
                }
            }
        }
    }
    let mut size = CONSOLE_SCREEN_BUFFER_INFO::default();
    // The console buffer is still attached.
    unsafe {
        GetConsoleScreenBufferInfo(output, &mut size).unwrap();
    }
    let expected = [
        REPLY,
        b"\x1b[?1;2c",
        STRINGS.get("input_sequence").as_bytes(),
    ]
    .concat();
    assert_eq!(chars.as_bytes(), expected);
    io::stdout().write_all(GRAPHICS.as_bytes()).unwrap();
    println!(
        include_str!("fixtures/pty_windows/echo_first_input_character.txt"),
        size.dwSize.X, size.dwSize.Y
    );
}

#[test]
fn query_order_echo_resize_and_eof() {
    if mode() == "query" {
        query();
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut page = Page::start(fixture("query_order_echo_resize_and_eof", "query"));
    page.until("HOST-READY");
    page.send(b"\x1b[?1;2c", true);
    page.send(b"go\r", false);
    page.until("\x1b]7501;?\x07\x1b[c");
    page.send(b"\x1b[?1;2c", true);
    page.send(STRINGS.get("input_first_character").as_bytes(), false);
    page.until("RECEIVED");
    page.app.resize(1, TAB, 83, 22).unwrap();
    page.until("RESIZED");
    if page.data.windows(4).any(|w| w == b"\x1b[6n") {
        page.send(b"\x1b[1;1R", true);
    }
    page.send(STRINGS.get("input_second_character").as_bytes(), false);
    let start = Instant::now();
    page.eof();
    page.until(GRAPHICS);
    page.until(STRINGS.get("expected_echo_after_resize"));
    assert!(start.elapsed() < Duration::from_secs(2));
    let epoch = page.app.attach().epoch;
    assert!(page.app.input(1, TAB, vec![1], false).is_err());
    assert!(
        page.app
            .input(
                epoch,
                Key {
                    generation: 2,
                    ..TAB
                },
                vec![1],
                false
            )
            .is_err()
    );
}

fn handles() -> u32 {
    let mut count = 0;
    // GetCurrentProcess returns a pseudo handle for this test runner.
    unsafe {
        GetProcessHandleCount(GetCurrentProcess(), &mut count).unwrap();
    }
    count
}

fn threads() -> usize {
    // The snapshot belongs to this function and enumerates thread IDs only.
    let snapshot = unsafe {
        OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap().0)
    };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut count = 0;
    let raw = HANDLE(snapshot.as_raw_handle());
    // The initialized entry and snapshot outlive enumeration.
    unsafe {
        Thread32First(raw, &mut entry).unwrap();
        loop {
            if entry.th32OwnerProcessID == GetCurrentProcessId() {
                count += 1;
            }
            if Thread32Next(raw, &mut entry).is_err() {
                break;
            }
        }
    }
    count
}

#[test]
fn close_with_unacknowledged_output_and_blocked_writer() {
    if mode() == "flood" {
        println!("ROOT={};READY", process::id());
        let block = [b'x'; 32768];
        for _ in 0..256 {
            io::stdout().write_all(&block).unwrap();
        }
        thread::sleep(Duration::from_secs(45));
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut page = Page::start(fixture(
        "close_with_unacknowledged_output_and_blocked_writer",
        "flood",
    ));
    page.until(";READY");
    let root = page.process("ROOT=");
    page.send(&vec![b'a'; 1024 * 1024], false);
    while page.data.len() <= 512 * 1024 {
        page.next();
    }
    assert!(!page.app.input(1, TAB, vec![1], false).unwrap());
    let start = Instant::now();
    page.app.close(1, TAB).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(!root.alive());
    drop(root);
    let before = handles();
    let active = threads();
    for _ in 0..3 {
        let mut other = Page::start(command("cmd.exe /d /c echo hello".into()));
        other.eof();
        other.until("hello");
        other.app.close(1, TAB).unwrap();
    }
    assert!(handles() <= before);
    assert!(threads() <= active);
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetErrorMode() -> u32;
    fn SetErrorMode(mode: u32) -> u32;
}

#[test]
fn a_program_starting_after_the_close_ends_without_an_error_box() {
    const TEST: &str = "a_program_starting_after_the_close_ends_without_an_error_box";
    if mode() == "late" {
        // Cargo can pass on a mode without error boxes. An ordinary program has them.
        unsafe { SetErrorMode(0) };
        let mut late = Command::new("cmd.exe")
            .args(["/d", "/c", "exit 0"])
            .creation_flags(CREATE_SUSPENDED.0)
            .spawn()
            .unwrap();
        println!("LATE={};READY", late.id());
        io::stdout().flush().unwrap();
        // Only a process outside the console outlives it.
        unsafe { FreeConsole() }.unwrap();
        fs::write(env::var_os("TAVLUK_TEST").unwrap(), "").unwrap();
        // If the mode stays, resume nothing: the box would remain on the desktop.
        let start = Instant::now();
        while unsafe { GetErrorMode() } == 0 {
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(Duration::from_millis(10));
        }
        // The console closes right after that.
        thread::sleep(Duration::from_secs(1));
        // The child was created suspended and its thread handle is still open.
        unsafe { ResumeThread(HANDLE(late.main_thread_handle().as_raw_handle())) };
        late.wait().unwrap();
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    let mut launch = fixture(TEST, "late");
    launch.env.push(("TAVLUK_TEST".into(), (&outside).into()));
    let mut page = Page::start(launch);
    page.until(";READY");
    let late = page.process("LATE=");
    let start = Instant::now();
    while !outside.exists() {
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(10));
    }
    page.app.close(1, TAB).unwrap();
    let mut code = 0;
    // The open handle keeps the exit code of the ended child.
    unsafe { GetExitCodeProcess(HANDLE(late.0.as_raw_handle()), &mut code) }.unwrap();
    assert!(!late.alive());
    assert_eq!(code as i32, STATUS_DLL_INIT_FAILED.0);
}

#[test]
fn visible_window_breakaway_and_other_tab_survive() {
    const TEST: &str = "visible_window_breakaway_and_other_tab_survive";
    match mode().as_str() {
        "window" => {
            let mut helper = Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env("TAVLUK_CHILD", "detached")
                .stdout(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .unwrap();
            // The built-in STATIC class needs no application-provided window procedure.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    &windows::core::HSTRING::from(STRINGS.get("synthetic_window_title")),
                    WS_VISIBLE | WS_OVERLAPPEDWINDOW,
                    20,
                    20,
                    200,
                    100,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            println!("HELPER={};SHOWN", helper.id());
            io::stdout().flush().unwrap();
            let mut msg = MSG::default();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(45) {
                // Dispatch messages only for the test window on its creating thread.
                unsafe {
                    while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(10));
            }
            helper.wait().unwrap();
            return;
        }
        "detached" | "other" => {
            println!("OTHER={};WAIT", process::id());
            thread::sleep(Duration::from_secs(45));
            return;
        }
        "parent" => {
            let spawn = |mode: &str, flags: u32| {
                Command::new(env::current_exe().unwrap())
                    .args(["--exact", TEST, "--nocapture"])
                    .env("TAVLUK_CHILD", mode)
                    .creation_flags(flags)
                    .spawn()
                    .unwrap()
            };
            let child = spawn("detached", (CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW).0);
            println!("BREAK={};", child.id());
            let mut window = Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env("TAVLUK_CHILD", "window")
                .creation_flags(CREATE_NO_WINDOW.0)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            for line in BufReader::new(window.stdout.take().unwrap()).lines() {
                let line = line.unwrap();
                if line.contains("HELPER=") {
                    println!("{line}");
                    break;
                }
            }
            println!("GUI={};", window.id());
            // The outer test holds both children after this launcher exits.
            drop((window, child));
            return;
        }
        _ => {}
    }
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut launch = fixture(TEST, "parent");
    let script = format!(
        "& $env:TAVLUK_TEST --exact {TEST} --nocapture\n[Console]::WriteLine(';READY')\n[Console]::ReadLine()"
    );
    launch.command = format!(
        "powershell.exe -NoProfile -EncodedCommand {}",
        encoded(&script)
    );
    launch.env.push((
        "TAVLUK_TEST".into(),
        env::current_exe().unwrap().into_os_string(),
    ));
    let mut page = Page::start(launch);
    page.until(";READY");
    let detached = page.process("BREAK=");
    let window = page.process("GUI=");
    let helper = page.process("HELPER=");
    let other = Key { id: 2, ..TAB };
    page.app
        .launch(1, other, Shell::PowerShell, SIZE, fixture(TEST, "other"))
        .unwrap();
    let start = Instant::now();
    while !page.other.windows(5).any(|w| w == b";WAIT") {
        assert!(start.elapsed() < TIMEOUT);
        page.next();
    }
    let canary = Held::from_output(&page.other, "OTHER=");
    while !window_visible(&window) {
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!page.app.has_work(1, TAB).unwrap());
    page.app.close(1, TAB).unwrap();
    assert!(page.app.input(1, other, b"x".to_vec(), false).unwrap());
    assert!(window.alive() && detached.alive() && helper.alive() && canary.alive());
    page.app.shutdown().unwrap();
    assert!(!canary.alive());
    assert!(window.alive() && detached.alive() && helper.alive());
}

fn window_visible(process: &Held) -> bool {
    // Both the enumerator and the callback run synchronously on this thread.
    unsafe extern "system" fn check(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        let mut pid = 0;
        // The argument points to the live tuple in window_visible.
        let result = unsafe { &mut *(data.0 as *mut (u32, bool)) };
        // This HWND is supplied by EnumWindows.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == result.0 && IsWindowVisible(hwnd).as_bool() {
                result.1 = true;
            }
        }
        windows::core::BOOL(1)
    }
    // This open handle identifies the test child.
    let mut result = (
        unsafe { GetProcessId(HANDLE(process.0.as_raw_handle())) },
        false,
    );
    // The tuple remains exclusively borrowed for the duration of enumeration.
    unsafe {
        EnumWindows(
            Some(check),
            LPARAM(std::ptr::from_mut(&mut result) as isize),
        )
        .unwrap();
    }
    result.1
}

#[test]
fn wsl_receives_session_environment() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut launch = Shell::Wsl.launch(&resources(), 1).unwrap();
    launch.cwd = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let (exe, _) = launch.command.split_once(" --cd ").unwrap();
    assert!(std::path::Path::new(exe.trim_matches('"')).is_absolute());
    launch.command = format!(
        r#"{exe} --cd ~ --exec /bin/sh -c "printf '%s:%s:%s\033_Ga=T,t=d,f=100,c=4,r=3,q=2,i=7,m=0,C=1;iVBORw0KGgo=\033\134' $TERM_PROGRAM $COLORTERM $TAVLUK_TAB""#
    );
    let marker = launch
        .env
        .iter()
        .find(|(k, _)| k == "TAVLUK_TAB")
        .unwrap()
        .1
        .to_string_lossy()
        .into_owned();
    let mut page = Page::start_as(Shell::Wsl, launch);
    page.eof();
    page.until(&format!("tavluk-kitty:truecolor:{marker}"));
    page.until(GRAPHICS);
}

#[test]
fn named_distribution_starts_in_a_directory_with_a_space() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let distro = distributions().unwrap().remove(0);
    let dir = tempfile::Builder::new()
        .prefix("a b")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap();
    let path = dir.path().to_str().unwrap();
    let profile = Profile {
        shell: format!("wsl:{distro}"),
        directory: format!(
            "/mnt/{}{}",
            path[..1].to_lowercase(),
            path[2..].replace('\\', "/")
        ),
    };
    profile.validate().unwrap();
    let (shell, launch) = profile.launch(&resources(), TAB.id).unwrap();
    let mut page = Page::start_as(shell, launch);
    page.until("\x1b]133;A");
    page.data.clear();
    page.send(b"echo \"[${PWD##*/}]\"\r", false);
    page.until(&format!(
        "[{}]",
        dir.path().file_name().unwrap().to_str().unwrap()
    ));
}

#[test]
fn wsl_bash_preserves_string_hook() {
    bash_profile(false, false);
}

#[test]
fn wsl_bash_preserves_array_hooks() {
    bash_profile(true, false);
}

#[test]
fn wsl_bash_preserves_pre_5_1_hook_and_status() {
    bash_profile(false, true);
}

fn bash_profile(array: bool, legacy: bool) {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let hooks = if array {
        r#"PROMPT_COMMAND=('printf "HOOK=%s;" "$?"' 'printf "SECOND=%s;" "$?"' prompt_work)"#
    } else {
        r#"PROMPT_COMMAND='printf "HOOK=%s;" "$?"; prompt_work'"#
    };
    let profile = r#"
        cd "$HOME"
        HISTFILE=/dev/null
        T=abc
        PS0='${T:0:0}'
        PS1='USER-PROMPT> '
        export LC_ALL=C
        set -u
        trap 'printf "TRAP=%s;" "$?"' ERR
        prompt_work() {
            if [[ ${start_prompt_work-} ]]; then
                unset start_prompt_work
                cd /tmp
                sleep 30 &
                prompt_work_pid=$!
            fi
        }
    "#;
    std::fs::write(
        home.path().join(".bash_profile"),
        format!("{profile}\n{hooks}\n"),
    )
    .unwrap();

    // Keep the WSL selector and --init-file argument intact. The translated init path
    // identifies the test home even if WSL supplies its own HOME.
    let mut launch = Shell::Wsl.launch(&resources(), TAB.id).unwrap();
    launch.cwd = home.path().to_owned();
    let init = home.path().join("integration.bash");
    let original = include_str!("../resources/shell/integration.bash");
    let mut script = original.to_owned();
    if legacy {
        script = original.replacen("if (( BASH_VERSINFO", "if false && (( BASH_VERSINFO", 1);
        assert_ne!(script, original);
    }
    std::fs::write(&init, format!("export HOME=${{TAVLUK_INIT%/*}}\n{script}")).unwrap();
    launch
        .env
        .iter_mut()
        .find(|(k, _)| k == "TAVLUK_INIT")
        .unwrap()
        .1 = init.into_os_string();
    let mut page = Page::start_as(Shell::Wsl, launch);
    page.until("USER-PROMPT>");
    assert!(!page.app.has_work(1, TAB).unwrap());
    for (cmd, status) in [("false", 1), ("true", 0)] {
        page.data.clear();
        page.send(format!("{cmd}\r").as_bytes(), false);
        page.until("USER-PROMPT>");
        let output = String::from_utf8_lossy(&page.data);
        assert!(
            output.contains("\x1b]133;C\x07") || output.contains("\x1b]133;C\x1b\\"),
            "{output:?}"
        );
        assert!(!output.contains("T:0:0"), "{output:?}");
        assert_eq!(output.matches("TRAP=").count(), status, "{output:?}");
        assert!(
            output.contains(&format!(
                "\x1b]133;D;{status}\x1b\\\x1b]133;A;jobs=0\x1b\\\x1b]7;file://"
            )),
            "{output:?}"
        );
        assert!(output.contains(&format!("HOOK={status};")), "{output:?}");
        if array {
            assert!(output.contains(&format!("SECOND={status};")), "{output:?}");
        }
    }
    for (cmd, jobs, status) in [
        ("sleep 30 & pid=$!", true, 0),
        ("kill -STOP \"$pid\"; sleep .1; false", true, 1),
        ("kill -CONT \"$pid\"; kill \"$pid\"; sleep .1", false, 0),
        ("sleep .1 & sleep .3", false, 0),
    ] {
        page.data.clear();
        page.send(format!("{cmd}\r").as_bytes(), false);
        page.until("USER-PROMPT>");
        let output = String::from_utf8_lossy(&page.data);
        assert!(
            output.contains(&format!("\x1b]133;A;jobs={}\x1b\\", u8::from(jobs))),
            "{output:?}"
        );
        assert_eq!(page.app.has_work(1, TAB).unwrap(), jobs, "{output:?}");
        assert!(output.contains(&format!("HOOK={status};")), "{output:?}");
        assert_eq!(output.matches("TRAP=").count(), status, "{output:?}");
    }
    let output = String::from_utf8_lossy(&page.data);
    assert_eq!(output.matches("Done").count(), 1, "{output:?}");

    page.data.clear();
    page.send(b"cd /; start_prompt_work=1; false\r", false);
    page.until("USER-PROMPT>");
    let output = String::from_utf8_lossy(&page.data);
    assert!(page.app.has_work(1, TAB).unwrap(), "{output:?}");
    assert!(
        output.contains("\x1b]133;D;1\x1b\\\x1b]133;A;jobs=1\x1b\\\x1b]7;file://")
            && output.contains("/tmp\x1b\\"),
        "{output:?}"
    );
    let before = output.split_once("HOOK=1;").unwrap().0;
    assert!(
        before.contains("\x1b]7;file://") && before.contains("/\x1b\\"),
        "{output:?}"
    );
    assert_eq!(output.matches("TRAP=").count(), 1, "{output:?}");
    page.send(
        b"kill \"$prompt_work_pid\"; wait \"$prompt_work_pid\" || :; exit\r",
        false,
    );
    page.eof();
}

#[test]
fn exit_code_survives_reattaching_after_the_exit_frame() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut page = Page::start(command("cmd.exe /d /c exit 37".into()));
    page.eof();
    let snapshot = serde_json::to_value(page.app.attach()).unwrap();
    assert_eq!(snapshot["sessions"][0]["code"], 37);
    assert_eq!(snapshot["sessions"][0]["exited"], true);
}
