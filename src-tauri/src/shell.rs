use crate::language::{self, Locale, Text};
use crate::paths::{Environment, LocalFiles};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    io::{self, ErrorKind},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::WaitForSingleObject,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shell {
    Pwsh,
    PowerShell,
    Wsl,
}

pub struct Launch {
    pub command: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, OsString)>,
}

#[derive(Default)]
pub struct AgentAccess {
    pub messages: Option<String>,
    pub early_messages: bool,
    pub requests: Option<String>,
}

pub(crate) const CLAUDE_SCROLL_SPEED: &str = "CLAUDE_CODE_SCROLL_SPEED";
pub(crate) const AGENT_ENV: [&str; 3] = [
    "TAVLUK_CLAUDE_SCROLL",
    "TAVLUK_CODEX_SCROLL",
    "TAVLUK_CODEX_PATHS",
];

fn wslenv(inherited: &str) -> String {
    let owned = [
        "TERM_PROGRAM",
        "COLORTERM",
        "TAVLUK_TAB",
        "TAVLUK_INIT",
        "TAVLUK_BIN",
        "TAVLUK_NOTIFY",
        "TAVLUK_AGENT_TEXT",
        "TAVLUK_MESSAGES",
        "TAVLUK_EARLY_MESSAGES",
        "TAVLUK_REQUESTS",
        "TAVLUK_WSL_SHELL",
        AGENT_ENV[0],
        AGENT_ENV[1],
        AGENT_ENV[2],
        language::ENV,
    ];
    wslenv_without(inherited, &owned)
}

fn wslenv_without(inherited: &str, owned: &[&str]) -> String {
    inherited
        .split(':')
        .filter(|entry| {
            let name = entry.split('/').next().unwrap();
            !name.is_empty() && !owned.iter().any(|key| name.eq_ignore_ascii_case(key))
        })
        .collect::<Vec<_>>()
        .join(":")
}

impl Launch {
    pub(crate) fn agent_options(
        &mut self,
        shell: Shell,
        claude: u8,
        codex: u8,
        codex_paths: bool,
        inherited_claude: Option<OsString>,
    ) {
        use crate::settings::agent_scroll_speed;

        self.env
            .retain(|(key, _)| !AGENT_ENV.iter().any(|name| key.eq_ignore_ascii_case(name)));
        let wsl = matches!(shell, Shell::Wsl);
        let mut vars = Vec::new();
        for (name, speed) in AGENT_ENV.into_iter().zip([claude, codex]) {
            if let Some(speed) = agent_scroll_speed(i64::from(speed)).filter(|&speed| speed != 0) {
                if name != AGENT_ENV[0] || wsl {
                    vars.push((name, speed));
                } else if inherited_claude.is_none()
                    && !self
                        .env
                        .iter()
                        .any(|(key, _)| key.eq_ignore_ascii_case(CLAUDE_SCROLL_SPEED))
                {
                    vars.push((CLAUDE_SCROLL_SPEED, speed));
                }
            }
        }
        if codex_paths {
            vars.push((AGENT_ENV[2], 1));
        }
        if let Some((_, pass)) = self
            .env
            .iter_mut()
            .find(|(key, _)| key.eq_ignore_ascii_case("WSLENV"))
        {
            *pass = wslenv_without(&pass.to_string_lossy(), &AGENT_ENV).into();
            if wsl {
                for (name, _) in &vars {
                    if !pass.is_empty() {
                        pass.push(":");
                    }
                    pass.push(name);
                    pass.push("/u");
                }
            }
        }
        self.env.extend(
            vars.into_iter()
                .map(|(name, speed)| (name.into(), speed.to_string().into())),
        );
    }

    pub(crate) fn notifications(
        &mut self,
        shell: Shell,
        address: String,
        bin: &Path,
        agent_text: bool,
        AgentAccess {
            messages,
            early_messages,
            requests,
        }: AgentAccess,
        inherited_plugins: Option<OsString>,
    ) {
        self.env
            .retain(|(key, _)| !key.eq_ignore_ascii_case("TAVLUK_EARLY_MESSAGES"));
        self.env.push(("TAVLUK_NOTIFY".into(), address.into()));
        let pass = match self.env.iter_mut().find(|(k, _)| k == "WSLENV") {
            Some((_, value)) => value,
            None => {
                let inherited = wslenv(&env::var("WSLENV").unwrap_or_default());
                &mut self.env.push_mut(("WSLENV".into(), inherited.into())).1
            }
        };
        let flags = requests
            .as_deref()
            .and_then(|address| address.rsplit_once(','));
        let flags = flags.map(|(_, flags)| flags).unwrap_or_default();
        let (settings, replies, codex_questions) = match flags {
            "s" => (true, false, false),
            "r" => (false, true, false),
            "q" => (false, false, true),
            "sr" => (true, true, false),
            "sq" => (true, false, true),
            "rq" => (false, true, true),
            "srq" => (true, true, true),
            _ => (false, false, false),
        };
        let has_requests = settings || replies || codex_questions;
        let claude_plugins = agent_text || messages.is_some() || settings || replies;
        let mut owned = vec![
            "TAVLUK_NOTIFY",
            "TAVLUK_BIN",
            "TAVLUK_MESSAGES",
            "TAVLUK_EARLY_MESSAGES",
            "TAVLUK_REQUESTS",
            "TAVLUK_AGENT_TEXT",
        ];
        if settings || replies {
            owned.push("CLAUDE_CODE_SESSION_ID");
        }
        if claude_plugins {
            owned.extend(["CLAUDE_CODE_PLUGIN_DIRS", "CLAUDE_CODE_ENTRYPOINT"]);
        }
        *pass = wslenv_without(&pass.to_string_lossy(), &owned).into();
        if !pass.is_empty() {
            pass.push(":");
        }
        // A WSL shell started inside a Windows tab needs the folder as well.
        pass.push("TAVLUK_NOTIFY:TAVLUK_BIN/p");
        if agent_text {
            pass.push(":TAVLUK_AGENT_TEXT");
        }
        if messages.is_some() {
            pass.push(":TAVLUK_MESSAGES");
            if early_messages {
                pass.push(":TAVLUK_EARLY_MESSAGES");
            }
        }
        if has_requests {
            pass.push(":TAVLUK_REQUESTS");
        }
        if settings || replies {
            pass.push(":CLAUDE_CODE_SESSION_ID/w");
        }
        if claude_plugins {
            pass.push(":CLAUDE_CODE_PLUGIN_DIRS/l:CLAUDE_CODE_ENTRYPOINT/w");
            let mut plugins = match shell {
                Shell::Wsl => OsString::new(),
                _ => inherited_plugins.unwrap_or_default(),
            };
            // The hook uses ../.., which Windows leaves unresolved in verbatim resource paths.
            let mut append = |dir| {
                if !plugins.is_empty() {
                    plugins.push(";");
                }
                plugins.push(bin.join(dir));
            };
            if agent_text {
                append(r"resources\claude");
                self.env.push(("TAVLUK_AGENT_TEXT".into(), "1".into()));
            }
            if let Some(address) = messages {
                append(r"resources\claude-messages");
                self.env.push(("TAVLUK_MESSAGES".into(), address.into()));
                if early_messages {
                    self.env.push(("TAVLUK_EARLY_MESSAGES".into(), "1".into()));
                }
            }
            if settings {
                append(match shell {
                    Shell::Wsl => r"resources\claude-settings-wsl",
                    _ => r"resources\claude-settings",
                });
            }
            if replies {
                append(match shell {
                    Shell::Wsl => r"resources\claude-replies-wsl",
                    _ => r"resources\claude-replies",
                });
            }
            self.env.push(("CLAUDE_CODE_PLUGIN_DIRS".into(), plugins));
        }
        if let Some(address) = requests.filter(|_| has_requests) {
            self.env.push(("TAVLUK_REQUESTS".into(), address.into()));
        }
        self.env.push(("TAVLUK_BIN".into(), bin.into()));
        if !matches!(shell, Shell::Wsl) {
            let mut path = env::var_os("Path").unwrap_or_default();
            if !path.is_empty() {
                path.push(";");
            }
            path.push(bin);
            self.env.push(("Path".into(), path));
        }
    }
}

#[cfg(test)]
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[cfg(test)]
static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/unit-shell.json"
)));

#[test]
fn new_wsl_shells_pass_the_current_language_to_windows_cli_programs() {
    let launch = Shell::Wsl.launch(Path::new("resources"), 1).unwrap();
    let get = |name: &str| {
        launch
            .env
            .iter()
            .find(|(key, _)| key == name)
            .unwrap()
            .1
            .to_str()
            .unwrap()
    };
    assert_eq!(get(language::ENV), Locale::current().code());
    assert_eq!(
        get("WSLENV")
            .split(':')
            .filter(|&entry| entry == language::ENV)
            .count(),
        1
    );
    assert_eq!(wslenv("A/l:tavluk_language/p:B"), "A/l:B");
}

#[test]
fn notification_variables_cross_wsl_without_translating_the_address() {
    assert_eq!(
        wslenv(
            "A/l:TAVLUK_NOTIFY/p:COLORTERM:TAVLUK_TAB/u:tavluk_bin/w::B:TERM_PROGRAM:TAVLUK_INIT"
        ),
        "A/l:B"
    );
    let bin = Path::new(r"C:\Program Files\Tavluk");
    for shell in [Shell::PowerShell, Shell::Wsl] {
        let mut launch = shell.launch(Path::new("resources"), 3).unwrap();
        assert!(
            !launch
                .env
                .iter()
                .any(|(k, _)| k == "TAVLUK_NOTIFY" || k == "TAVLUK_BIN")
        );
        launch.notifications(
            shell,
            "3,1,pipe".into(),
            bin,
            false,
            AgentAccess::default(),
            None,
        );
        let get = |key| {
            launch
                .env
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_os_str())
        };
        assert_eq!(get("TAVLUK_NOTIFY").unwrap(), "3,1,pipe");
        let pass = get("WSLENV").unwrap().to_str().unwrap();
        assert_eq!(pass.matches("TAVLUK_NOTIFY").count(), 1);
        assert!(pass.split(':').any(|s| s == "TAVLUK_NOTIFY"));
        assert_eq!(get("TAVLUK_BIN").unwrap(), bin);
        assert!(pass.split(':').any(|s| s == "TAVLUK_BIN/p"));
        if matches!(shell, Shell::Wsl) {
            assert!(get("Path").is_none());
        } else {
            let inherited = env::var_os("Path").unwrap();
            let expected = env::split_paths(&inherited).chain([bin.into()]);
            assert!(env::split_paths(get("Path").unwrap()).eq(expected));
        }
    }
}

#[test]
fn messages_cross_wsl_with_or_without_notification_text() {
    assert_eq!(wslenv("A/l:tavluk_messages/p:TAVLUK_MESSAGES:B"), "A/l:B");
    let bin = Path::new(r"C:\Program Files\Tavluk");
    for shell in [Shell::PowerShell, Shell::Pwsh, Shell::Wsl] {
        for agent_text in [false, true] {
            let mut launch = shell.launch(Path::new("resources"), 3).unwrap();
            let pass = launch.env.iter_mut().find(|(k, _)| k == "WSLENV").unwrap();
            pass.1 = "A/p:tavluk_messages/p:TAVLUK_BIN:TAVLUK_AGENT_TEXT:CLAUDE_CODE_PLUGIN_DIRS/u:claude_code_entrypoint:B".into();
            launch.notifications(
                shell,
                "3,1,notify".into(),
                bin,
                agent_text,
                AgentAccess {
                    messages: Some("token,pipe".into()),
                    ..AgentAccess::default()
                },
                Some(r"C:\Mine".into()),
            );
            let get = |key| {
                launch
                    .env
                    .iter()
                    .find(|(k, _)| k == key)
                    .and_then(|(_, v)| v.to_str())
            };
            assert_eq!(get("TAVLUK_MESSAGES"), Some("token,pipe"));
            assert_eq!(get("TAVLUK_AGENT_TEXT"), agent_text.then_some("1"));
            let text = if agent_text { ":TAVLUK_AGENT_TEXT" } else { "" };
            assert_eq!(
                get("WSLENV").unwrap(),
                format!(
                    "A/p:B:TAVLUK_NOTIFY:TAVLUK_BIN/p{text}:TAVLUK_MESSAGES:CLAUDE_CODE_PLUGIN_DIRS/l:CLAUDE_CODE_ENTRYPOINT/w"
                )
            );
            let mut dirs = vec![];
            if !matches!(shell, Shell::Wsl) {
                dirs.push(r"C:\Mine");
            }
            if agent_text {
                dirs.push(r"C:\Program Files\Tavluk\resources\claude");
            }
            dirs.push(r"C:\Program Files\Tavluk\resources\claude-messages");
            assert_eq!(get("CLAUDE_CODE_PLUGIN_DIRS").unwrap(), dirs.join(";"));
        }
    }
}

#[test]
fn agent_scroll_sets_only_the_opted_in_environment_for_the_selected_shell() {
    for shell in [Shell::PowerShell, Shell::Pwsh, Shell::Wsl] {
        let wsl = matches!(shell, Shell::Wsl);
        for (claude, codex) in [(0, 0), (2, 0), (0, 3), (5, 3), (4, 255)] {
            for inherited in [None, Some(""), Some("9")] {
                let mut launch = Launch {
                    command: STRINGS.get("existing_command").into(),
                    cwd: PathBuf::new(),
                    env: vec![
                        (
                            "WSLENV".into(),
                            "A/l:tavluk_claude_scroll/w:TAVLUK_CODEX_SCROLL:TAVLUK_CODEX_PATHS:B"
                                .into(),
                        ),
                        ("tavluk_claude_scroll".into(), "9".into()),
                        ("TAVLUK_CODEX_SCROLL".into(), "bad".into()),
                    ],
                };
                let paths = inherited.is_some();
                launch.agent_options(shell, claude, codex, paths, inherited.map(OsString::from));
                assert_eq!(launch.command, STRINGS.get("existing_command"));
                let get = |name| {
                    launch
                        .env
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(name))
                        .and_then(|(_, value)| value.to_str())
                };
                let claude = match claude {
                    2 => Some("2"),
                    5 => Some("5"),
                    _ => None,
                };
                let codex = (codex == 3).then_some("3");
                assert_eq!(
                    get(CLAUDE_SCROLL_SPEED),
                    if !wsl && inherited.is_none() {
                        claude
                    } else {
                        None
                    }
                );
                assert_eq!(get(AGENT_ENV[0]), if wsl { claude } else { None });
                assert_eq!(get(AGENT_ENV[1]), codex);
                assert_eq!(get(AGENT_ENV[2]), paths.then_some("1"));
                let mut expected = String::from("A/l:B");
                if wsl && claude.is_some() {
                    expected.push_str(":TAVLUK_CLAUDE_SCROLL/u");
                }
                if wsl && codex.is_some() {
                    expected.push_str(":TAVLUK_CODEX_SCROLL/u");
                }
                if wsl && paths {
                    expected.push_str(":TAVLUK_CODEX_PATHS/u");
                }
                assert_eq!(get("WSLENV"), Some(expected.as_str()));
            }
        }
    }
}

#[test]
fn early_messages_require_message_access_and_do_not_inherit_the_flag() {
    assert_eq!(
        wslenv("A/l:tavluk_early_messages/w:TAVLUK_EARLY_MESSAGES:B"),
        "A/l:B"
    );
    let bin = Path::new(r"C:\Program Files\Tavluk");
    for shell in [Shell::PowerShell, Shell::Pwsh, Shell::Wsl] {
        for messages in [None, Some("token,pipe")] {
            for early_messages in [false, true] {
                let mut launch = shell.launch(Path::new("resources"), 3).unwrap();
                let pass = launch
                    .env
                    .iter_mut()
                    .find(|(key, _)| key == "WSLENV")
                    .unwrap();
                pass.1 = "A/p:tavluk_early_messages/u:TAVLUK_EARLY_MESSAGES/w:B".into();
                launch
                    .env
                    .push(("tavluk_early_messages".into(), "1".into()));
                launch.notifications(
                    shell,
                    "3,1,notify".into(),
                    bin,
                    false,
                    AgentAccess {
                        messages: messages.map(str::to_owned),
                        early_messages,
                        ..AgentAccess::default()
                    },
                    None,
                );
                let enabled = messages.is_some() && early_messages;
                let flag = "TAVLUK_EARLY_MESSAGES";
                let vars: Vec<_> = launch
                    .env
                    .iter()
                    .filter(|(key, _)| key.eq_ignore_ascii_case(flag))
                    .map(|(key, value)| (key.as_str(), value.to_str().unwrap()))
                    .collect();
                assert_eq!(vars, enabled.then_some((flag, "1")).as_slice());
                let pass = launch.env.iter().find(|(key, _)| key == "WSLENV").unwrap();
                let entries: Vec<_> = pass.1.to_str().unwrap().split(':').collect();
                let forwarded: Vec<_> = entries
                    .iter()
                    .copied()
                    .filter(|entry| entry.split('/').next().unwrap().eq_ignore_ascii_case(flag))
                    .collect();
                assert_eq!(forwarded, enabled.then_some(flag).as_slice());
                assert_eq!(entries[..2], ["A/p", "B"]);
            }
        }
    }
}

#[test]
fn request_access_crosses_wsl_independently_of_messages_and_notification_text() {
    let bin = Path::new(r"C:\Program Files\Tavluk");
    let token = "0123456789abcdef0123456789abcdef";
    for shell in [Shell::PowerShell, Shell::Wsl] {
        for agent_text in [false, true] {
            for messages in [None, Some("token,messages")] {
                for (flags, settings, replies) in [
                    (None, false, false),
                    (Some("s"), true, false),
                    (Some("r"), false, true),
                    (Some("q"), false, false),
                    (Some("sr"), true, true),
                    (Some("sq"), true, false),
                    (Some("rq"), false, true),
                    (Some("srq"), true, true),
                ] {
                    let mut launch = shell.launch(Path::new("resources"), 3).unwrap();
                    let pass = launch.env.iter_mut().find(|(k, _)| k == "WSLENV").unwrap();
                    pass.1 = "A/p:tavluk_requests/p:claude_code_session_id/u:B".into();
                    let pipe = r"\\.\pipe\Tavluk";
                    let requests = flags.map(|flags| format!("{token},{pipe},{flags}"));
                    launch.notifications(
                        shell,
                        "3,1,notify".into(),
                        bin,
                        agent_text,
                        AgentAccess {
                            messages: messages.map(str::to_owned),
                            requests: requests.clone(),
                            ..AgentAccess::default()
                        },
                        Some(r"C:\Mine".into()),
                    );
                    let get = |key| {
                        launch
                            .env
                            .iter()
                            .find(|(k, _)| k == key)
                            .and_then(|(_, v)| v.to_str())
                    };
                    assert_eq!(get("TAVLUK_REQUESTS"), requests.as_deref());
                    assert_eq!(get("TAVLUK_MESSAGES"), messages);
                    assert_eq!(get("TAVLUK_AGENT_TEXT"), agent_text.then_some("1"));
                    let pass: Vec<_> = get("WSLENV").unwrap().split(':').collect();
                    assert_eq!(pass.contains(&"TAVLUK_REQUESTS"), flags.is_some());
                    assert!(!pass.contains(&"tavluk_requests/p"));
                    assert_eq!(
                        pass.iter()
                            .filter(|entry| entry
                                .split('/')
                                .next()
                                .unwrap()
                                .eq_ignore_ascii_case("CLAUDE_CODE_SESSION_ID"))
                            .copied()
                            .collect::<Vec<_>>(),
                        if settings || replies {
                            ["CLAUDE_CODE_SESSION_ID/w"]
                        } else {
                            ["claude_code_session_id/u"]
                        }
                    );
                    let mut plugins = Vec::new();
                    if !matches!(shell, Shell::Wsl) {
                        plugins.push(r"C:\Mine");
                    }
                    if agent_text {
                        plugins.push(r"C:\Program Files\Tavluk\resources\claude");
                    }
                    if messages.is_some() {
                        plugins.push(r"C:\Program Files\Tavluk\resources\claude-messages");
                    }
                    if settings {
                        plugins.push(match shell {
                            Shell::Wsl => r"C:\Program Files\Tavluk\resources\claude-settings-wsl",
                            _ => r"C:\Program Files\Tavluk\resources\claude-settings",
                        });
                    }
                    if replies {
                        plugins.push(match shell {
                            Shell::Wsl => r"C:\Program Files\Tavluk\resources\claude-replies-wsl",
                            _ => r"C:\Program Files\Tavluk\resources\claude-replies",
                        });
                    }
                    let has_plugins = agent_text || messages.is_some() || settings || replies;
                    assert_eq!(
                        get("CLAUDE_CODE_PLUGIN_DIRS").map(str::to_owned),
                        has_plugins.then(|| plugins.join(";"))
                    );
                    assert_eq!(pass.contains(&"CLAUDE_CODE_ENTRYPOINT/w"), has_plugins);
                }
            }
        }
    }
}

#[test]
fn agent_text_environment_respects_the_shell_and_inherited_plugins() {
    let bin = Path::new(r"C:\Program Files\Tavluk");
    let resources = Path::new(r"\\?\C:\Program Files\Tavluk\resources");
    let inherited = r"C:\Mine;D:\More";
    for shell in [Shell::PowerShell, Shell::Pwsh, Shell::Wsl] {
        for plugins in [None, Some(inherited)] {
            for enabled in [false, true] {
                let mut launch = shell.launch(resources, 1).unwrap();
                let pass = launch.env.iter_mut().find(|(k, _)| k == "WSLENV").unwrap();
                let original = if plugins.is_some() {
                    "A/p:CLAUDE_CODE_PLUGIN_DIRS/pu:CLAUDE_CODE_ENTRYPOINT/u:B"
                } else {
                    "A/p:B"
                };
                pass.1 = original.into();
                if enabled {
                    pass.1.push(
                        ":claude_code_plugin_dirs:TAVLUK_AGENT_TEXT/u:claude_code_entrypoint",
                    );
                }
                launch.notifications(
                    shell,
                    "1,1,pipe".into(),
                    bin,
                    enabled,
                    AgentAccess::default(),
                    plugins.map(OsString::from),
                );
                let get = |key| {
                    launch
                        .env
                        .iter()
                        .find(|(k, _)| k == key)
                        .and_then(|(_, v)| v.to_str())
                };
                assert_eq!(get("TAVLUK_MESSAGES"), None);
                if enabled {
                    assert_eq!(get("TAVLUK_AGENT_TEXT"), Some("1"));
                    let expected = match (shell, plugins) {
                        (Shell::Wsl, _) | (_, None) => r"C:\Program Files\Tavluk\resources\claude",
                        _ => r"C:\Mine;D:\More;C:\Program Files\Tavluk\resources\claude",
                    };
                    assert_eq!(get("CLAUDE_CODE_PLUGIN_DIRS"), Some(expected));
                    assert_eq!(
                        get("WSLENV"),
                        Some(
                            "A/p:B:TAVLUK_NOTIFY:TAVLUK_BIN/p:TAVLUK_AGENT_TEXT:CLAUDE_CODE_PLUGIN_DIRS/l:CLAUDE_CODE_ENTRYPOINT/w"
                        )
                    );
                } else {
                    assert_eq!(get("TAVLUK_AGENT_TEXT"), None);
                    assert_eq!(get("CLAUDE_CODE_PLUGIN_DIRS"), None);
                    assert_eq!(
                        get("WSLENV").unwrap(),
                        format!("{original}:TAVLUK_NOTIFY:TAVLUK_BIN/p")
                    );
                }
            }
        }
    }
}

pub fn encoded(script: &str) -> String {
    STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}

fn system32() -> PathBuf {
    env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
}

fn pwsh() -> Option<PathBuf> {
    env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .map(|dir| dir.join("pwsh.exe"))
            .find(|file| file.is_absolute() && file.symlink_metadata().is_ok())
    })
}

pub fn default_shell() -> &'static str {
    // Settings initialization chooses this before a request can read the file.
    static DEFAULT: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| {
        if pwsh().is_some() {
            "pwsh"
        } else {
            "powershell"
        }
    })
}

/// Keep the complete -EncodedCommand below the Windows command-line limit.
/// Only this bundled script uses the restricted layout checked by the parser
/// tests. In particular, never transform scripts or commands from the user.
pub fn powershell_integration() -> String {
    include_str!("../resources/shell/integration.ps1")
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

fn powershell(modern: bool) -> Result<String, String> {
    let exe = if modern {
        pwsh().ok_or(Text::PwshMissing.get())?
    } else {
        system32().join(r"WindowsPowerShell\v1.0\powershell.exe")
    };
    Ok(format!(
        r#""{}" -NoLogo -NoExit -EncodedCommand {}"#,
        exe.display(),
        encoded(&powershell_integration())
    ))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Profile {
    pub shell: String,
    pub directory: String,
}

pub fn parse_shell(value: &str) -> Option<(Shell, Option<&str>)> {
    Some(match value {
        "pwsh" => (Shell::Pwsh, None),
        "powershell" => (Shell::PowerShell, None),
        "wsl" => (Shell::Wsl, None),
        _ => {
            let name = value.strip_prefix("wsl:")?;
            // The characters that WSL allows in a name. wsl.exe does not remove quotes after -d.
            if name.is_empty()
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return None;
            }
            (Shell::Wsl, Some(name))
        }
    })
}

/// The part of a start folder after `~/`, or on Windows also `~\`.
pub(crate) fn below_home(directory: &str, wsl: bool) -> Option<&str> {
    let rest = directory.strip_prefix('~')?;
    rest.strip_prefix('/')
        .or_else(|| rest.strip_prefix('\\').filter(|_| !wsl))
}

fn wsl() -> Command {
    let mut cmd = Command::new(system32().join("wsl.exe"));
    cmd.creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

static PROBES: RwLock<()> = RwLock::new(());
static EXITING: AtomicBool = AtomicBool::new(false);

pub(crate) fn stop_probes() {
    EXITING.store(true, Ordering::Release);
    // Wait for the probes to reap their own wsl.exe handles before exiting.
    drop(PROBES.write().unwrap());
}

fn probe(mut cmd: Command) -> Result<Vec<u8>, String> {
    let _guard = PROBES.read().unwrap();
    if EXITING.load(Ordering::Acquire) {
        return Err(Text::ShuttingDown.get().into());
    }
    let failure = Text::WslCheckFailed.get();
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{failure} ({e})"))?;
    let deadline = Instant::now() + Duration::from_secs(12);
    if !wait_for_probe(&mut child, deadline, &EXITING) {
        return Err(failure.into());
    }
    child
        .wait_with_output()
        .map(|out| out.stdout)
        .map_err(|e| e.to_string())
}

fn wait_for_probe(child: &mut Child, deadline: Instant, exiting: &AtomicBool) -> bool {
    // Wake on process exit. The 25 ms limit only bounds how long shutdown waits.
    let handle = HANDLE(child.as_raw_handle());
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let ms = if exiting.load(Ordering::Acquire) {
            0
        } else {
            remaining.as_nanos().div_ceil(1_000_000).min(25) as u32
        };
        // SAFETY: child owns this process handle throughout the wait.
        match unsafe { WaitForSingleObject(handle, ms) } {
            WAIT_OBJECT_0 => match child.wait() {
                Ok(status) => return status.success(),
                Err(_) => break,
            },
            WAIT_TIMEOUT if ms > 0 => continue,
            _ => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

#[test]
fn probes_keep_output_only_on_success_and_reap_interrupted_children() {
    let command = |args: &[&str]| {
        let mut cmd = Command::new(system32().join("cmd.exe"));
        cmd.creation_flags(0x08000000)
            .args(["/d", "/q", "/c"])
            .args(args);
        cmd
    };
    assert_eq!(probe(command(&["echo", "42"])).unwrap(), b"42\r\n");
    assert!(probe(command(&["exit", "1"])).is_err());
    for exiting in [false, true] {
        let mut child = command(&["set", "/p", "probe="])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_millis(if exiting { 5000 } else { 1 });
        assert!(!wait_for_probe(
            &mut child,
            deadline,
            &AtomicBool::new(exiting)
        ));
        assert!(child.try_wait().unwrap().is_some());
    }
}

pub fn distributions() -> Result<Vec<String>, String> {
    let mut cmd = wsl();
    cmd.args(["--list", "--quiet"]);
    Ok(list_text(probe(cmd)?)
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect())
}

pub(crate) fn default_distribution() -> Option<String> {
    let mut cmd = wsl();
    cmd.args(["--list", "--verbose"]);
    default_name(&list_text(probe(cmd).ok()?)).map(str::to_owned)
}

fn default_name(list: &str) -> Option<&str> {
    list.trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.trim_start().strip_prefix('*'))
        .and_then(|line| line.split_whitespace().next())
        .filter(|name| parse_shell(&format!("wsl:{name}")).is_some())
}

fn list_text(bytes: Vec<u8>) -> String {
    if bytes.contains(&0) {
        String::from_utf16_lossy(
            &bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[test]
fn the_default_distribution_is_marked_independently_of_order_and_language() {
    let list = STRINGS.get("wsl_list_japanese");
    let bytes = list.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(default_name(&list_text(bytes)), Some("Ubuntu-24.04"));
    assert_eq!(
        default_name(STRINGS.get("english_unmarked_distribution")),
        None
    );
    assert_eq!(
        default_name(STRINGS.get("english_invalid_distribution")),
        None
    );
}

fn start_directory(output: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(output).ok()?;
    let path = text.strip_suffix('\n')?;
    (path.starts_with('/') && !path.contains(char::is_control)).then(|| path.into())
}

#[test]
fn the_folder_printed_by_wsl_is_one_plain_absolute_path() {
    let read = |bytes: &[u8]| start_directory(bytes.into());
    assert_eq!(
        read(STRINGS.get("unicode_home_output").as_bytes()).unwrap(),
        STRINGS.get("unicode_home_path")
    );
    for bad in [
        b"" as &[u8],
        b"/home/a",
        b"\n",
        b"home\n",
        b"note\n/home/a\n",
        b"/home/a\nb\n",
        b"/home/\x1b[0m\n",
        b"/home/\xff\n",
    ] {
        assert_eq!(read(bad), None);
    }
}

fn home_path(rest: &str) -> Option<String> {
    // Joining as text keeps a drive or server in `rest` from replacing the home folder.
    let path = format!(r"{}\{rest}", env::home_dir()?.to_str()?);
    std::path::absolute(path)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

#[test]
fn repeated_wsl_directories_obey_the_distribution_and_drive_checks() {
    let files = LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec!["Test".into()])
    };
    let mut profile = Profile {
        shell: "wsl:Test".into(),
        directory: "~".into(),
    };
    assert!(profile.inherited_directory(&files, "/mnt/c/work").is_ok());
    assert!(profile.inherited_directory(&files, "/mnt/z/work").is_err());
    profile.shell = "wsl:Other".into();
    assert!(profile.inherited_directory(&files, "/home/user").is_err());
}

impl Profile {
    /// Unknown for the default distribution, which has no name here.
    pub(crate) fn environment(&self) -> Option<Environment> {
        match parse_shell(&self.shell)? {
            (Shell::Wsl, name) => name.map(|name| Environment::Wsl(name.into())),
            _ => Some(Environment::Windows),
        }
    }

    /// Checks a folder that a shell reported. Nothing touches it before `files` allows it.
    pub(crate) fn inherited_directory(
        &self,
        files: &LocalFiles,
        dir: &str,
    ) -> Result<String, String> {
        let refused = Text::ReportedFolderRefused.get();
        match parse_shell(&self.shell).ok_or(Text::ChooseShell.get())? {
            (Shell::Wsl, name) => {
                let distro = name
                    .map(str::to_owned)
                    .or_else(default_distribution)
                    .ok_or(Text::NeedWslDistribution.get())?;
                if !files.wsl_directory(&distro, dir) {
                    return Err(refused.into());
                }
                Ok(dir.into())
            }
            _ => {
                let open = || {
                    let path = files.normalize(dir)?;
                    if !files.open(&path, false, true)?.metadata()?.is_dir() {
                        return Err(ErrorKind::NotADirectory.into());
                    }
                    Ok(path.to_string_lossy().into_owned())
                };
                open().map_err(|e: io::Error| match e.kind() {
                    ErrorKind::NotFound | ErrorKind::NotADirectory => {
                        Text::ShellFolderMissing.get().into()
                    }
                    _ => refused.into(),
                })
            }
        }
    }

    pub fn repeat_directory(self, files: &LocalFiles, dir: &str) -> Result<String, String> {
        if let Ok(directory) = self.inherited_directory(files, dir) {
            let candidate = Self {
                shell: self.shell.clone(),
                directory,
            };
            if let Ok(directory) = candidate.validate() {
                return Ok(directory);
            }
        }
        self.validate()
    }

    /// Returns the folder to start in. A path below the home folder becomes absolute, and a drive path
    /// loses the prefix `\\?\`.
    pub fn validate(&self) -> Result<String, String> {
        let (shell, distro) = parse_shell(&self.shell).ok_or(Text::ChooseShell.get())?;
        let dir = &self.directory;
        let bad = Text::ShellFolderMissing.get();
        if dir.contains(char::is_control) {
            return Err(bad.into());
        }
        if matches!(shell, Shell::Wsl) {
            let below = below_home(dir, true).map(|rest| format!("./{rest}"));
            if dir != "~" && !dir.starts_with('/') && below.is_none() {
                return Err(bad.into());
            }
            let mut cmd = wsl();
            if let Some(name) = distro {
                cmd.args(["-d", name]);
            }
            // WSL can silently fall back to another directory when --cd fails.
            cmd.args([
                "--cd",
                "~",
                "--exec",
                "/bin/sh",
                "-c",
                r#"cd -- "$1" && pwd"#,
                "sh",
                match &below {
                    Some(path) => path,
                    None if dir == "~" => ".",
                    None => dir,
                },
            ]);
            let output = probe(cmd)?;
            if below.is_some() {
                return start_directory(output).ok_or_else(|| bad.into());
            }
        } else {
            let used = match below_home(dir, false) {
                Some(rest) => home_path(rest).ok_or(bad)?,
                None => plain_drive_path(dir).unwrap_or(dir).to_owned(),
            };
            let path = Path::new(&used);
            if dir != "~" && !(path.is_absolute() && path.is_dir()) {
                return Err(bad.into());
            }
            if matches!(shell, Shell::Pwsh) && pwsh().is_none() {
                return Err(Text::PwshMissing.get().into());
            }
            return Ok(used);
        }
        Ok(dir.clone())
    }

    pub fn launch(&self, resources: &Path, id: u32) -> Result<(Shell, Launch), String> {
        let (shell, distro) = parse_shell(&self.shell).ok_or(Text::ChooseShell.get())?;
        let launch = shell.at(resources, id, distro, &self.directory)?;
        Ok((shell, launch))
    }
}

// `\\?\C:\folder` without the prefix. Trust, Git and images know a folder only by its plain name.
fn plain_drive_path(dir: &str) -> Option<&str> {
    let plain = dir.strip_prefix(r"\\?\")?;
    let drive =
        matches!(plain.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic());
    // Without the prefix Windows reads a name such as `work.` differently and limits the length.
    let same = std::path::absolute(plain).is_ok_and(|path| path.as_os_str() == plain);
    (drive && same && plain.encode_utf16().count() < 248).then_some(plain)
}

#[test]
fn only_a_drive_path_that_windows_reads_as_written_loses_the_prefix() {
    assert_eq!(plain_drive_path(r"\\?\C:\Work\Repo"), Some(r"C:\Work\Repo"));
    for kept in [
        r"\\?\C:\Work\..\Repo",
        r"\\?\C:\Work\Repo.",
        r"\\?\C:/Work/Repo",
        r"\\?\C:",
        r"\\?\UNC\server\share\folder",
        r"\\?\Volume{11111111-1111-1111-1111-111111111111}\folder",
        r"C:\Work\Repo",
    ] {
        assert_eq!(plain_drive_path(kept), None, "{kept}");
    }
}

// Quote a single Windows command line argument, including trailing backslashes.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in value.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        if c == '"' {
            slashes = slashes * 2 + 1;
        }
        out.extend(std::iter::repeat_n('\\', slashes));
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

impl Shell {
    pub fn launch(self, resources: &Path, id: u32) -> Result<Launch, String> {
        self.at(resources, id, None, "~")
    }

    fn at(
        self,
        resources: &Path,
        id: u32,
        distro: Option<&str>,
        directory: &str,
    ) -> Result<Launch, String> {
        let mut cwd = env::home_dir().ok_or(Text::ShellHomeMissing.get())?;
        let mut vars = vec![
            // Codex recognises Kitty graphics by this part of the program
            // name. Leave TERM and its terminfo entry alone.
            ("TERM_PROGRAM".into(), OsString::from("tavluk-kitty")),
            ("COLORTERM".into(), OsString::from("truecolor")),
            (language::ENV.into(), Locale::current().code().into()),
        ];
        let mut pass = wslenv(&env::var("WSLENV").unwrap_or_default());
        if !pass.is_empty() {
            pass.push(':');
        }
        pass.push_str("TERM_PROGRAM/u:COLORTERM/u:");
        pass.push_str(language::ENV);
        let command = match self {
            Self::PowerShell | Self::Pwsh => {
                if directory != "~" {
                    cwd = directory.into();
                }
                powershell(matches!(self, Self::Pwsh))?
            }
            Self::Wsl => {
                let nonce = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                vars.push((
                    "TAVLUK_TAB".into(),
                    format!("{}-{nonce}-{id}", std::process::id()).into(),
                ));
                vars.push((
                    "TAVLUK_INIT".into(),
                    resources.join("shell/integration.bash").into_os_string(),
                ));
                pass.push_str(":TAVLUK_TAB/u:TAVLUK_INIT/pu");
                // Omitting -d selects the default distribution. exec replaces the selector
                // so a non-bash account still gets its own login shell.
                let exe = system32().join("wsl.exe");
                let dist = distro.map(|d| format!(" -d {d}")).unwrap_or_default();
                let dir = if directory == "~" {
                    "~".into()
                } else {
                    quote(directory)
                };
                // --cd can silently fall back after validation. Check again in the
                // process that will become the shell, with the path as data.
                let args = /* language:machine(WSL login command line) */ r#"--exec /bin/sh -c "[ \"$1\" = \"~\" ] || cd -P -- \"$1\" || exit 1; login=$(getent passwd $(id -u) | cut -d: -f7); case $login in */bash) exec \"$login\" --init-file \"$TAVLUK_INIT\" -i;; *) case ${TAVLUK_CLAUDE_SCROLL-} in 2|3|5) [ \"${CLAUDE_CODE_SCROLL_SPEED+x}\" ] || export CLAUDE_CODE_SCROLL_SPEED=$TAVLUK_CLAUDE_SCROLL;; esac; unset TAVLUK_CLAUDE_SCROLL TAVLUK_CODEX_SCROLL TAVLUK_CODEX_PATHS; exec \"${login:-/bin/sh}\" -l;; esac""#;
                format!(
                    /* language:machine(WSL command line) */
                    r#""{}"{dist} --cd {dir} {args} sh {dir}"#,
                    exe.display()
                )
            }
        };
        vars.push(("WSLENV".into(), pass.into()));
        Ok(Launch {
            command,
            cwd,
            env: vars,
        })
    }
}
