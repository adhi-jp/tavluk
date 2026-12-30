#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/shell.json"));
static AGENT_STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/agent.json"));
const SHELL_CHECKS: &str = include_str!("fixtures/shell/checks.json");
static SHELL_DATA: test_data::Strings = test_data::Strings::new(SHELL_CHECKS);

use std::{path::Path, process::Command};
use tavluk_lib::paths::LocalFiles;
use tavluk_lib::shell::{Profile, Shell, parse_shell};

fn files() -> LocalFiles {
    LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec!["Test".into()])
    }
}

#[test]
fn repeat_accepts_only_existing_local_directories() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let profile = Profile {
        shell: "powershell".into(),
        directory: "~".into(),
    };
    let repeat = |s: &str| profile.clone().repeat_directory(&files(), s).unwrap();
    assert_eq!(repeat(dir), dir);
    for path in [
        format!(r"{dir}\missing-folder"),
        format!(r"{dir}\Cargo.toml"),
        r"Z:\work".into(),
        r"\\server\share".into(),
    ] {
        assert_eq!(repeat(&path), "~");
    }
    let denied = LocalFiles {
        local_drive: |_| false,
        ..files()
    };
    assert_eq!(profile.repeat_directory(&denied, dir).unwrap(), "~");
}

#[test]
fn repeat_checks_directory_link_targets_before_validation() {
    use std::os::windows::fs::symlink_dir;
    let tmp = tempfile::tempdir_in("target").unwrap();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let link = base.join("local");
    let target = base.join("real");
    std::fs::create_dir(&target).unwrap();
    if let Err(e) = symlink_dir(&target, &link) {
        if e.raw_os_error() == Some(1314) {
            eprintln!(
                include_str!("fixtures/strings/skipped_symbolic_links.txt"),
                error = e
            );
            return;
        }
        panic!("{e}");
    }
    let profile = Profile {
        shell: "powershell".into(),
        directory: "~".into(),
    };
    let repeat = |path: &Path| {
        profile
            .clone()
            .repeat_directory(&files(), path.to_str().unwrap())
            .unwrap()
    };
    assert_eq!(repeat(&link), link.to_str().unwrap());
    let remote = base.join("remote");
    symlink_dir(r"\\server.invalid\share", &remote).unwrap();
    assert_eq!(repeat(&remote), "~");
}

#[test]
fn explicit_windows_shell_and_directory_are_independent_of_default() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let mut profile = Profile {
        shell: "powershell".into(),
        directory: dir.into(),
    };
    profile.validate().unwrap();
    let (shell, launch) = profile.launch(Path::new(dir), 1).unwrap();
    assert!(matches!(shell, Shell::PowerShell));
    assert_eq!(launch.cwd, Path::new(dir));
    assert!(
        launch.command.contains(
            r#"\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoExit -EncodedCommand "#
        )
    );
    profile.directory.push_str(r"\missing-folder");
    assert!(profile.validate().is_err());
    profile.directory = format!(r"\\?\{dir}");
    assert_eq!(profile.validate().unwrap(), dir);
    profile.directory = format!(r"{dir}\Cargo.toml");
    assert!(profile.validate().is_err());
}

#[test]
fn distribution_and_directory_are_separate_arguments() {
    for invalid in ["wsl:", "wsl:-e", "wsl:X\" --exec ls", "wsl:a b", "unknown"] {
        assert!(parse_shell(invalid).is_none());
    }
    let profile = Profile {
        shell: "wsl:Ubuntu-24.04".into(),
        directory: STRINGS.get("quoted_wsl_directory").into(),
    };
    let (_, launch) = profile.launch(Path::new("resources"), 12).unwrap();
    assert!(
        launch
            .command
            .contains(STRINGS.get("command_line_with_quoted_wsl_directory"))
    );
    assert!(launch.command.contains("--init-file"));
}

#[test]
fn relative_start_directories_are_rejected_before_probing() {
    for (shell, directory) in [
        ("powershell", "."),
        ("powershell", r"C:work"),
        ("powershell", "./dev"),
        ("powershell", "dev/app"),
        ("powershell", "~user/app"),
        ("wsl", "work"),
        ("wsl", "./dev"),
        ("wsl", "dev/app"),
        ("wsl", "~user/app"),
        ("wsl", r"~\dev"),
        ("wsl", r"C:\work"),
    ] {
        let profile = Profile {
            shell: shell.into(),
            directory: directory.into(),
        };
        assert!(
            profile
                .validate()
                .unwrap_err()
                .contains(STRINGS.get("absolute_path_fragment"))
        );
    }
}

#[test]
fn powershell_can_start_in_a_user_selected_wsl_share() {
    let distro = tavluk_lib::shell::distributions().unwrap().remove(0);
    let directory = format!(r"\\wsl.localhost\{distro}\");
    let profile = Profile {
        shell: "powershell".into(),
        directory: directory.clone(),
    };
    profile.validate().unwrap();
    let (_, launch) = profile.launch(Path::new("resources"), 1).unwrap();
    assert_eq!(launch.cwd, Path::new(&directory));
}

#[test]
fn wsl_rechecks_the_directory_before_starting_the_login_shell() {
    use std::os::windows::process::CommandExt;

    for (directory, valid) in [("~", true), ("/tmp/..", true), ("/dev/null/missing", false)] {
        let profile = Profile {
            shell: "wsl".into(),
            directory: directory.into(),
        };
        let (_, launch) = profile.launch(Path::new("resources"), 1).unwrap();
        // Stop just before the selector would start the user's shell.
        let (_, args) = launch.command.split_once(r#"" "#).unwrap();
        assert!(args.contains("login=$("));
        // A custom HOME must not change the folder WSL selected for ~.
        let args = args.replacen(r#"/bin/sh -c ""#, r#"/bin/sh -c "HOME=/dev/null; "#, 1);
        let output = Command::new("wsl.exe")
            .raw_arg(args.replacen("login=$(", "pwd -P; exit; login=$(", 1))
            .output()
            .unwrap();
        assert_eq!(output.status.success(), valid, "{directory}");
        if directory == "/tmp/.." {
            assert_eq!(output.stdout, b"/\n");
        }
    }
}

#[test]
fn wsl_checks_a_real_directory_before_launch() {
    let mut profile = Profile {
        shell: "wsl".into(),
        directory: "/".into(),
    };
    profile.validate().unwrap();
    profile.directory = "/tmp/..".into();
    profile.validate().unwrap();
    profile.directory = "/dev/null".into();
    assert!(profile.validate().is_err());
}

#[test]
fn wsl_checks_a_real_directory_before_launch_below_home() {
    fn wsl(args: &[&str]) -> String {
        let out = Command::new("wsl.exe")
            .args(["--cd", "~", "--exec"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }
    struct Folder(String);
    impl Drop for Folder {
        fn drop(&mut self) {
            // rmdir removes only empty folders.
            for path in [
                format!(
                    include_str!("fixtures/shell/unicode_path_from_temporary_home.txt"),
                    self.0
                ),
                self.0.clone(),
            ] {
                let _ = Command::new("wsl.exe")
                    .args(["--cd", "~", "--exec", "rmdir", "--", &path])
                    .status();
            }
        }
    }
    let home = wsl(&["pwd"]);
    let folder = Folder(wsl(&["mktemp", "-d", "./.tavluk-test-XXXXXX"]));
    let name = folder.0.strip_prefix("./").unwrap();
    wsl(&[
        "mkdir",
        "--",
        &format!(
            include_str!("fixtures/shell/unicode_path_from_temporary_home.txt"),
            folder.0
        ),
    ]);
    let mut profile = Profile {
        shell: "wsl".into(),
        directory: format!(
            include_str!("fixtures/shell/unicode_profile_directory.txt"),
            name = name
        ),
    };
    let directory = profile.validate().unwrap();
    assert_eq!(
        directory,
        format!(
            include_str!("fixtures/shell/unicode_expanded_profile_directory.txt"),
            home = home,
            name = name
        )
    );
    profile.directory = directory.clone();
    assert_eq!(profile.validate().unwrap(), directory);
    profile.directory = format!("~/{name}/missing");
    assert!(profile.validate().is_err());
}

#[test]
fn windows_start_directories_below_home_become_absolute() {
    let home = std::env::home_dir().unwrap();
    let tmp = tempfile::tempdir_in(&home).unwrap();
    std::fs::create_dir(tmp.path().join("app")).unwrap();
    let name = tmp.path().file_name().unwrap().to_str().unwrap();
    let validate = |directory: String| {
        Profile {
            shell: "powershell".into(),
            directory,
        }
        .validate()
    };
    let expected = tmp.path().join("app");
    for directory in [format!(r"~\{name}\app"), format!("~/{name}/app")] {
        assert_eq!(validate(directory).unwrap(), expected.to_str().unwrap());
    }
    assert_eq!(validate("~".into()).unwrap(), "~");
    let dir = env!("CARGO_MANIFEST_DIR");
    assert_eq!(validate(dir.into()).unwrap(), dir);
    for directory in [format!(r"~\{name}\missing"), format!(r"~\{dir}")] {
        assert!(validate(directory).is_err());
    }
}

#[test]
fn wsl_repeat_falls_back_for_a_nonlocal_mount_and_missing_directory() {
    let name = tavluk_lib::shell::distributions().unwrap().remove(0);
    let files = LocalFiles {
        local_drive: |_| false,
        ..LocalFiles::new(vec![name.clone()])
    };
    let profile = Profile {
        shell: format!("wsl:{name}"),
        directory: "~".into(),
    };
    let repeat = |dir: &str| profile.clone().repeat_directory(&files, dir).unwrap();
    assert_eq!(repeat("/"), "/");
    assert_eq!(repeat("/mnt/c/Windows"), "~");
    assert_eq!(repeat("/dev/null/missing"), "~");
}

#[test]
fn wsl_bash_requests_only_register_with_the_turn_hook_on_verified_launches() {
    let integration = include_str!("../resources/shell/integration.bash")
        .replace("[[ -r /etc/profile ]] && . /etc/profile\n", "");
    let bin = STRINGS.get("codex_request_bin");
    let prompt = STRINGS.get("codex_request_prompt");
    let output = Command::new("wsl.exe")
        .args([
            "--exec",
            "/usr/bin/env",
            "-i",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            include_str!("fixtures/shell/codex_requests.bash"),
            "test",
            &integration,
            bin,
            prompt,
            SHELL_DATA.get("requestAddress"),
            SHELL_DATA.get("codexAlias"),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let calls: Vec<Vec<&str>> = stdout
        .lines()
        .map(|line| line.split_terminator('\0').collect())
        .collect();
    assert_eq!(calls[0], ["probe"]);
    let config = calls[1][3];
    let value: toml::Value = toml::from_str(config).unwrap();
    let server = &value["mcp_servers"]["tavluk_requests"];
    assert_eq!(server["command"].as_str(), Some("/bin/bash"));
    let strings = |key: &str| {
        server[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        strings("args"),
        [
            format!("{bin}/resources/shell/requests.bash").as_str(),
            "requests",
            "codex"
        ]
    );
    assert_eq!(
        strings("env_vars"),
        [
            "TAVLUK_REQUESTS",
            "TAVLUK_LANGUAGE",
            "CODEX_HOME",
            "TAVLUK_BIN",
            "TAVLUK_WSL_SHELL",
            "WSLENV",
            "WSL_INTEROP"
        ]
    );
    assert_eq!(server["tool_timeout_sec"].as_integer(), Some(135));
    let start = ["start", "--no-daemon", "-c", config, "-c", REQUEST_HOOK];
    let profile = ["--profile", "test-profile-37"];
    let mut expected = Vec::new();
    for flags in ["s", "r", "q", "sr", "sq", "rq", "srq", "Q"] {
        if matches!(flags, "r" | "Q") {
            expected.push([&["start"][..], &profile].concat());
        } else {
            expected.extend([vec!["probe"], [start.as_slice(), &profile].concat()]);
        }
    }
    for target in ["--last", "01234567-89ab-4def-8123-456789abcdef"] {
        expected.extend([
            vec!["probe"],
            [start.as_slice(), &["resume", target]].concat(),
        ]);
    }
    expected.extend([
        vec!["start", "-i", "a.png,b.png", prompt],
        vec!["start", "-c", "hooks.UserPromptSubmit=[]"],
        vec![
            "start",
            "--config",
            r#"mcp_servers.tavluk_requests.command="other""#,
        ],
        vec!["start", "--", "--no-daemon"],
        vec!["start", "--no-daemon"],
        vec!["start", "--remote=host"],
        vec!["start", "queue"],
        vec!["start", "remote-control"],
        vec!["start", "exec"],
        vec!["start", "e"],
        vec!["start", "review"],
        vec!["start", "--unknown"],
    ]);
    expected.extend(std::iter::repeat_n(vec!["start"], 4));
    expected.extend([vec!["probe"], vec!["start"], vec!["probe"]]);
    let combined = expected.len();
    let message_config = calls[combined][3];
    let request_config = calls[combined][9];
    assert!(message_config.starts_with("mcp_servers.tavluk="));
    assert!(request_config.starts_with("mcp_servers.tavluk_requests="));
    let other_options = [
        "start",
        "--no-daemon",
        "-c",
        message_config,
        "-c",
        "tui.mouse_scroll_speed=3.0",
        "-c",
        EARLY_HOOK,
    ];
    expected.extend([
        [
            other_options.as_slice(),
            &["-c", request_config, "-c", REQUEST_HOOK],
        ]
        .concat(),
        vec!["probe"],
        [
            other_options.as_slice(),
            &["-c", r#"mcp_servers.tavluk_requests.command="other""#],
        ]
        .concat(),
        vec!["start"],
        vec!["start"],
    ]);
    assert_eq!(calls, expected);
}

#[test]
fn wsl_bash_requests_require_the_foreground_tab_cli() {
    let output = Command::new("wsl.exe")
        .args([
            "--exec",
            "/usr/bin/env",
            "-i",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            include_str!("fixtures/shell/wsl_request_owner.bash"),
            "test",
            include_str!("../resources/shell/requests.bash"),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn powershell_launch_preserves_tokens_and_statement_boundaries() {
    let original = include_str!("../resources/shell/integration.ps1");
    let compact = tavluk_lib::shell::powershell_integration();
    let check = tavluk_lib::shell::encoded(include_str!("fixtures/shell/integration_tokens.ps1"));
    for shell in [Shell::PowerShell, Shell::Pwsh] {
        let launch = shell.launch(Path::new("resources"), 3).unwrap();
        let (exe, _) = launch.command.split_once(" -NoLogo").unwrap();
        assert!(
            launch
                .command
                .ends_with(&tavluk_lib::shell::encoded(&compact))
        );
        assert!(launch.command.encode_utf16().count() + 260 < 32_767);
        let output = Command::new(exe.trim_matches('"'))
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &check])
            .env("TAVLUK_TEST_LABELS", SHELL_CHECKS)
            .env("TAVLUK_TEST_SOURCE", original)
            .env("TAVLUK_TEST_INTEGRATION", &compact)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

const REQUEST_HOOK: &str = "hooks.UserPromptSubmit=[{hooks=[{type='mcp_tool',server='tavluk_requests',tool='confirm_tavluk_turn',statusMessage='Tavluk: Confirm current turn',input={session='${session_id}',turn='${turn_id}'},timeout=2}]}]";
const PS_REQUEST_MCP: &str = "mcp_servers.tavluk_requests={command='tavluk-agent.exe',args=['requests','codex'],env_vars=['TAVLUK_REQUESTS','TAVLUK_LANGUAGE','CODEX_HOME'],tool_timeout_sec=135}";

#[test]
fn powershell_requests_only_register_with_the_turn_hook_on_verified_launches() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    compile_codex_fixture(dir.path());
    for shell in [Shell::PowerShell, Shell::Pwsh] {
        run_codex_fixture(
            shell,
            dir.path(),
            include_str!("fixtures/shell/codex_requests.ps1"),
            &[
                ("TAVLUK_TEST_REQUEST_MCP", PS_REQUEST_MCP),
                ("TAVLUK_TEST_REQUEST_HOOK", REQUEST_HOOK),
            ],
        );
    }
}

const EARLY_HOOK: &str = "hooks.PostToolUse=[{matcher='^(Bash|Edit|Write|exec_command|shell_command|apply_patch|mcp__.*)$',hooks=[{type='mcp_tool',server='tavluk',tool='check_tab_delivery',statusMessage='Tavluk: Check for priority messages',input={session='${session_id}',turn='${turn_id}',name='${tool_name}'},timeout=2}]}]";

#[test]
fn wsl_early_messages_only_probe_eligible_interactive_codex_calls() {
    let integration = include_str!("../resources/shell/integration.bash")
        .replace("[[ -r /etc/profile ]] && . /etc/profile\n", "");
    let output = Command::new("wsl.exe")
        .args([
            "--exec",
            "/usr/bin/env",
            "-i",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            include_str!("fixtures/shell/codex_early.bash"),
            "test",
            &integration,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let calls: Vec<Vec<&str>> = stdout
        .lines()
        .map(|line| line.split_terminator('\0').collect())
        .collect();
    assert!(calls[1][3].starts_with("mcp_servers.tavluk="));
    let config = calls[1][3];
    let start = ["start", "--no-daemon", "-c", config];
    let with_hook = [start.as_slice(), &["-c", EARLY_HOOK]].concat();
    let mut expected = vec![
        vec!["probe"],
        with_hook.clone(),
        vec!["probe"],
        [
            with_hook.as_slice(),
            &[
                "resume",
                "--last",
                "-s",
                "read-only",
                "-c",
                "history.persistence=none",
                "-c",
                "mcp_servers.other={command='probe'}",
                "--profile",
                "probe",
            ],
        ]
        .concat(),
    ];
    for args in [
        &["-c", "hooks.PostToolUse=[]"][..],
        &["--config", "hooks.PostToolUse=[]"],
        &["-c", "mcp_servers.tavluk.command=\"other\""],
        &["--unknown"],
        &["Queue"],
    ] {
        expected.push([start.as_slice(), args].concat());
    }
    for arg in ["exec", "e", "review"] {
        expected.push(vec!["start", arg]);
    }
    for arg in ["queue", "remote-control", "--remote=host", "--no-daemon"] {
        expected.push(vec!["start", "-c", config, arg]);
    }
    expected.extend(std::iter::repeat_n(start.to_vec(), 6));
    expected.push(vec!["start"]);
    for _ in 0..4 {
        expected.extend([vec!["probe"], start.to_vec()]);
    }
    expected.extend([vec!["probe"], with_hook, vec!["status=37"], start.to_vec()]);
    assert_eq!(calls, expected);
}

#[test]
fn wsl_scroll_speed_respects_profiles_and_an_eligible_codex_call() {
    let integration = include_str!("../resources/shell/integration.bash")
        .replace("[[ -r /etc/profile ]] && . /etc/profile\n", "");
    let output = Command::new("wsl.exe")
        .args([
            "--exec",
            "/usr/bin/env",
            "-i",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            include_str!("fixtures/shell/codex_scroll.bash"),
            "test",
            &integration,
            SHELL_DATA.get("codexAlias"),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut calls = stdout.lines();
    assert_eq!(calls.next(), Some("probe"));
    assert_eq!(
        calls.next(),
        Some("<start><-c><tui.mouse_scroll_speed=3.0><resume><--last><-s><read-only>")
    );
    for args in [
        "<-c><tui.mouse_scroll_speed=2.0>",
        "<--config><tui.mouse_scroll_speed=2.0>",
        "<prompt>",
        "<-m><model>",
        "<-s><workspace-write>",
        "<exec>",
        "<e>",
        "<review>",
        "<queue>",
        "<--remote=host>",
        "",
        "",
    ] {
        assert_eq!(calls.next(), Some(format!("<start>{args}").as_str()));
    }
    assert_eq!(calls.next(), Some("probe"));
    assert_eq!(calls.next(), Some("<start>"));
    assert_eq!(calls.next(), Some("probe"));
    let combined = calls.next().unwrap();
    assert!(combined.starts_with("<start><--no-daemon><-c><mcp_servers.tavluk="));
    assert!(combined.contains(&format!("<-c><{EARLY_HOOK}>")));
    assert_eq!(
        combined.matches("<-c><tui.mouse_scroll_speed=3.0>").count(),
        1
    );
    assert_eq!(
        calls.collect::<Vec<_>>(),
        [
            "<start>",
            "<start>",
            "probe",
            "<start><--disable><tui_workspace>",
            "<start><exec>",
            "<start><--enable><tui_workspace>",
            "<start>"
        ]
    );
}

fn compile_codex_fixture(dir: &Path) {
    let powershell = Shell::PowerShell.launch(Path::new("resources"), 3).unwrap();
    let (compiler, _) = powershell.command.split_once(" -NoLogo").unwrap();
    let build = tavluk_lib::shell::encoded(
        "$ErrorActionPreference = 'Stop'; Add-Type -TypeDefinition $env:TAVLUK_TEST_CODEX -OutputAssembly (Join-Path $PWD codex.exe) -OutputType ConsoleApplication",
    );
    let output = Command::new(compiler.trim_matches('"'))
        .current_dir(dir)
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &build])
        .env(
            "TAVLUK_TEST_CODEX",
            include_str!("fixtures/shell/codex_early.cs"),
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn codex_fixture_version_probe_only_accepts_empty_input_or_expected_preamble() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{io::Write, process::Stdio};

    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    compile_codex_fixture(dir.path());
    let preamble = b"\xef\xbb\xbf";
    let encoded_preamble = STANDARD.encode(preamble);
    let expected = Some(encoded_preamble.as_str());
    for (expected, input, accepted) in [
        (expected, b"".as_slice(), true),
        (expected, preamble.as_slice(), true),
        (expected, &preamble[..2], false),
        (expected, b"\xef\xbb\xbe", false),
        (expected, b"x", false),
        (expected, b"\xef\xbb\xbfx", false),
        (Some(""), b"", true),
        (Some(""), preamble, false),
        (None, b"", true),
        (None, preamble, false),
    ] {
        let mut command = Command::new(dir.path().join("codex.exe"));
        command
            .arg("--version")
            .env("TAVLUK_TEST_LOG", dir.path().join("probes"))
            .env_remove("TAVLUK_TEST_VERSION")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match expected {
            Some(value) => command.env("TAVLUK_TEST_STDIN_PREAMBLE", value),
            None => command.env_remove("TAVLUK_TEST_STDIN_PREAMBLE"),
        };
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(i32::from(!accepted)),
            "{expected:?}, {input:?}: {output:?}",
        );
    }
}

fn run_codex_fixture(shell: Shell, dir: &Path, fixture: &str, env: &[(&str, &str)]) {
    let launch = shell.launch(Path::new("resources"), 3).unwrap();
    assert!(launch.command.encode_utf16().count() < 32_767);
    let (exe, _) = launch.command.split_once(" -NoLogo").unwrap();
    let driver = tavluk_lib::shell::encoded(include_str!("fixtures/shell/run_codex.ps1"));
    let output = Command::new(exe.trim_matches('"'))
        .current_dir(dir)
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &driver])
        .env(
            "TAVLUK_TEST_INTEGRATION",
            tavluk_lib::shell::powershell_integration(),
        )
        .env("TAVLUK_TEST_FIXTURE", fixture)
        .env("TAVLUK_TEST_LABELS", SHELL_CHECKS)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    assert!(output.status.success(), "{shell:?}: {output:?}");
}

#[test]
fn powershell_early_messages_probe_only_native_interactive_codex_and_keep_literal_argv() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    compile_codex_fixture(dir.path());
    for shell in [Shell::PowerShell, Shell::Pwsh] {
        run_codex_fixture(
            shell,
            dir.path(),
            include_str!("fixtures/shell/codex_early.ps1"),
            &[
                ("TAVLUK_TEST_HOOK", EARLY_HOOK),
                (
                    "TAVLUK_TEST_MCP",
                    "mcp_servers.tavluk={command='tavluk-agent.exe',args=['mcp','codex'],env_vars=['TAVLUK_MESSAGES','TAVLUK_LANGUAGE','CODEX_HOME','CODEX_SQLITE_HOME'],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}",
                ),
            ],
        );
        std::fs::rename(dir.path().join("fixture.exe"), dir.path().join("codex.exe")).unwrap();
    }
}

#[test]
fn wsl_codex_wakes_only_the_open_main_conversation_and_stops_with_the_link() {
    // Bash is the parent image. Running it with "queue" reads the stand-in below.
    let script = r###"
set -eu
dir=$(mktemp -d)
cd "$dir"
trap 'cd /; find "$dir" -depth -delete' EXIT
export TAVLUK_BIN="$dir/with space" CODEX_HOME="$dir/home"
export TAVLUK_TEST_NOTICE="$3"
readonly timeout_waiting=$4 expected_line=$5 unexpected_line=$6 still_running=$7 startup_failed=$8 startup_invalid_flag=$9
sessions=$CODEX_HOME/sessions/2026/01/02
mkdir -p "$TAVLUK_BIN" "$sessions"
ln -s "$BASH" "$TAVLUK_BIN/tavluk-agent.exe"
printf '%s' "$1" > codex-mcp.bash
mkfifo events replies
exec 7<>replies 8<>events
cat > mcp <<'EOF'
[[ $1 == codex-wsl ]] || exit 1
if [[ ${TAVLUK_TEST_STARTUP-} ]]; then
    [[ $# == 3 && $2 ]] || exit 1
    echo "$3"
    exit 0
fi
while read -r id; do
    [[ $id != end ]] || exit 0
    echo "wake $id" >&2
    echo "sent $id"
done
EOF
cat > looking <<'EOF'
echo "looking $*" > events
if [[ $1 == 14 ]]; then echo "$$" > events; fi
read -r reply < replies
[[ $reply == "$1" ]]
EOF
cat > go <<'EOF'
echo "go $*" > events
echo "$TAVLUK_TEST_NOTICE"
case $1 in
    6) exit 1 ;;
    7) exec sleep 30 ;;
    8) echo '{'; exit 1 ;;
    16) read -r -t 8 reply < replies && [[ $reply == "$1" ]] ;;
esac
EOF
cat > queue <<'EOF'
[[ $# == 4 && $1 == --thread && $3 == --message && $4 == "$TAVLUK_TEST_NOTICE" ]] || exit 1
echo ignored
echo "queue $2 $$" > events
case $2 in
    fail) exit 1 ;;
    hang) exec sleep 30 ;;
esac
EOF
cat > woken <<'EOF'
echo "woken $*" > events
EOF
export real=$(wslpath "$2")
echo 'exec "$real" main' > main

coproc MCP { exec bash codex-mcp.bash; }
pid=$MCP_PID
send() {
    echo "$1" >&"${MCP[1]}"
    read -r -t 2 line <&"${MCP[0]}"
    [[ $line == "sent $1" ]]
}
expect() {
    read -r -t 13 line <&8 || { printf "$timeout_waiting" "$*" >&2; exit 1; }
    [[ $line == "$*" ]] || { printf "$expected_line" "$*" "$line" >&2; exit 1; }
}
quiet() {
    if read -r -t "${1:-0.5}" line <&8; then
        printf "$unexpected_line" "$line" >&2
        exit 1
    fi
}
queued() {
    expect go "$1" "$2"
    read -r -t 2 line <&8
    [[ $line == "queue $2 "* ]]
    child=${line##* }
}
delivered() {
    queued "$1" main
    expect woken "$1" 1
}
stopped() {
    for ((i=0; i<80; i++)); do
        if ! kill -0 "$1" 2>/dev/null || grep -q ') Z ' "/proc/$1/stat" 2>/dev/null; then
            return
        fi
        sleep 0.01
    done
    printf "$still_running" "$1" >&2
    exit 1
}
meta() {
    printf '{"type":"session_meta","payload":{"id":"%s","session_id":"%s"}}' "$1" "$2"
}
startup() {
    local clear status=0 started=${EPOCHREALTIME:-$SECONDS.000000}
    clear=$(TAVLUK_TEST_STARTUP=1 timeout -s KILL 5 ./codex -c '
        bash codex-mcp.bash &
        helper=$!
        case $1 in
            close) sleep 0.3; exec 10>&- ;;
            close-late) sleep 1.4; exec 10>&- ;;
            close-both) sleep 0.3; exec 9>&- 10>&- ;;
            walk) for ((i=0; i<4096; i++)); do exec 10<"$2"; exec 10<&-; done ;;
        esac
        wait "$helper"
    ' test "${2-}" "$sessions" </dev/null 2>/dev/null) || status=$?
    [[ $status == 0 && $clear == "$1" ]] && return 0
    local ended=${EPOCHREALTIME:-$SECONDS.000000}
    local elapsed=$(( (${ended/./} - ${started/./}) / 1000 ))
    if (( status != 0 )); then
        printf "$startup_failed" "$status" "$elapsed" >&2
    else
        [[ $clear == [01] ]] || clear=invalid
        printf "$startup_invalid_flag" "$1" "$clear" "$elapsed" >&2
    fi
    exit 1
}
main=$sessions/rollout-main.jsonl
other=$sessions/rollout-other.jsonl
meta closed closed > "$sessions/rollout-closed.jsonl"
exec 9>"$main"
meta main main >&9; echo >&9
exec 10<"$main"
send 1
delivered 1
exec 10>"$other"
meta sub main >&10; echo >&10
send 2
delivered 2
exec 10>"$other"
meta old old >&10; echo >&10
send 3
quiet
expect looking 3
exec 10>&-
echo 3 >&7
delivered 3

# Keep the old main open while the new main's descriptor no longer names a valid rollout.
exec 10>"$other"
meta new new >&10; echo >&10
rm -- "$other"
send 17
expect looking 17
exec 10>"$other"
meta new new >&10; echo >&10
mv -- "$other" "$other.bak"
echo 17 >&7
expect looking 17
mv -- "$other.bak" "$dir/${other##*/}"
echo 17 >&7
expect looking 17
mv -- "$dir/${other##*/}" "$sessions/active"
echo 17 >&7
expect looking 17
# Losing the trailing newline would make the later descriptor look like the old main.
exec 11>&10 10>&9
mv -- "$sessions/active" "$main"$'\n'
echo 17 >&7
expect looking 17
exec 11>&-
exec 10<"$sessions"
echo 17 >&7
delivered 17

exec 10>"$other"
meta sub main >&10
send 4
quiet
expect looking 4
echo >&10
echo 4 >&7
delivered 4
exec 9>&-
send 5
expect woken 5 0

# Every open rollout needs a writer, including a rollout that only names a child.
exec 10>&- 9<"$sessions/rollout-closed.jsonl"
send 18
expect looking 18
exec 10<>"$other"
echo 18 >&7
expect looking 18
exec 9>>"$main" 10<"$other"
echo 18 >&7
expect looking 18
# Descriptor 10 is visited first. Here it supplies the writer, unlike wake 1.
exec 10<>"$main" 9<"$main"
echo 18 >&7
delivered 18

exec 10>&- 9>>"$main"
for id in 6 7 8; do
    send "$id"
    expect go "$id" main
    expect woken "$id" 0
done
exec 9>"$main"
meta fail fail >&9; echo >&9
send 9
queued 9 fail
# Once started, queue may have handed over the turn before failing or timing out.
expect woken 9 1
exec 9>"$main"
meta hang hang >&9; echo >&9
send 10
queued 10 hang
expect woken 10 1
stopped "$child"

exec 10>"$other"
meta old old >&10; echo >&10
send 15
expect looking 15
echo off >&7
expect woken 15 0
send 11
quiet
exec 10>&-
send 12
queued 12 hang
quiet 5
exec 10>"$other"
meta old old >&10; echo >&10
send 13
quiet
kill -0 "$child"
if grep -q ') Z ' "/proc/$child/stat"; then exit 1; fi
echo end >&"${MCP[1]}"
stopped "$pid"
stopped "$child"
wait "$pid"

# Codex ends a server with a signal to its process group, also while a search goes on.
coproc MCP { exec setsid bash codex-mcp.bash; }
pid=$MCP_PID
send 14
expect looking 14
read -r -t 2 waiting <&8
for ((i=0; i<500; i++)); do
    children=($(< "/proc/$pid/task/$pid/children"))
    [[ ${#children[@]} == 2 ]] && break
    sleep 0.01
done
[[ ${#children[@]} == 2 ]]
kill -TERM -- "-$pid"
for child in "$pid" "${children[@]}" "$waiting"; do
    stopped "$child"
done
quiet

# Let only the synthetic Codex parent exit while the go response is pending.
exec 10>&-
exec 9>"$main"
meta main main >&9; echo >&9
mkfifo leave
exec 6<>leave
coproc MCP {
    exec 5<&0
    bash codex-mcp.bash <&5 5<&- &
    echo "$!" > events
    read -r -t 18 <&6
}
owner=$MCP_PID
exec 11>&"${MCP[1]}"
read -r -t 2 pid <&8
send 16
expect go 16 main
echo leave >&6
wait "$owner"
echo 16 >&7
expect woken 16 0
echo end >&11
exec 11>&-
stopped "$pid"

cp "$BASH" codex
exec 9>&-
CODEX_HOME=$dir startup 1
exec 9>"$main"
meta main main >&9
startup 0
echo >&9
startup 1
exec 10>"$other"
meta sub main >&10; echo >&10
startup 0
exec 9>&-
startup 0
exec 9>>"$main"
exec 10>&-
startup 1
exec 10>"$other"
meta new new >&10; echo >&10
mv -- "$other" "$sessions/active.jsonl"
startup 0
mv -- "$sessions/active.jsonl" "$sessions/active"
startup 0
exec 10<"$sessions"
startup 1
exec 10<&- 9>&-

# Codex reads history at startup. Only the synthetic parent closes descriptor 10.
exec 10<"$main"
startup 1 close
startup 0
exec 10<"$sessions/rollout-closed.jsonl"
exec 9<>"$main"
startup 1 close
startup 0 close-both
exec 10>&9
startup 0
exec 10<"$sessions/rollout-closed.jsonl"
exec 9>"$other"
meta sub main >&9; echo >&9
startup 0 close
exec 9>&- 10>>"$other"
startup 0 close
exec 10>&-
startup 1 walk

# Archived readers also block startup, even before sessions exists.
history=$dir/history
archive=$history/archived_sessions/rollout-old.jsonl
mkdir -p "${archive%/*}"
meta old old > "$archive"; echo >> "$archive"
exec 10<"$archive"
CODEX_HOME=$history startup 1 close-late
CODEX_HOME=$history startup 0
exec 10>>"$archive"
CODEX_HOME=$history startup 0 close
exec 10>&-
echo passed
"###;
    let result = std::process::Command::new("wsl.exe")
        .args([
            "--exec",
            "bash",
            "-c",
            script,
            "test",
            include_str!("../resources/shell/codex-mcp.bash"),
            env!("CARGO_BIN_EXE_tavluk-agent"),
            AGENT_STRINGS.get("queue_notice.english"),
            STRINGS.get("timeout_waiting"),
            STRINGS.get("expected_line"),
            STRINGS.get("unexpected_line"),
            STRINGS.get("still_running"),
            STRINGS.get("startup_failed"),
            STRINGS.get("startup_invalid_flag"),
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).trim() == "passed",
        "{result:?}"
    );
}
