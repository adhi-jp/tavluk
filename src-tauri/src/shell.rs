use crate::paths::LocalFiles;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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
    if pwsh().is_some() {
        "pwsh"
    } else {
        "powershell"
    }
}

fn powershell(modern: bool) -> Result<String, String> {
    let exe = if modern {
        pwsh().ok_or("pwsh.exe が見つかりません。Windows PowerShell を選んでください。")?
    } else {
        system32().join(r"WindowsPowerShell\v1.0\powershell.exe")
    };
    Ok(format!(
        r#""{}" -NoLogo -NoExit -EncodedCommand {}"#,
        exe.display(),
        encoded(include_str!("../resources/shell/integration.ps1"))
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
        return Err("終了中です".into());
    }
    let failure =
        "WSL を確認できません。ディストリビューションと開始フォルダーを確認してください。";
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{failure} ({e})"))?;
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return child
                    .wait_with_output()
                    .map(|out| out.stdout)
                    .map_err(|e| e.to_string());
            }
            Ok(Some(_)) => return Err(failure.into()),
            Ok(None) if !EXITING.load(Ordering::Acquire) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure.into());
            }
        }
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
    let list = "\u{feff}  NAME STATE VERSION\r\n  Other 停止中 2\r\n* Ubuntu-24.04 実行中 2\r\n";
    let bytes = list.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(default_name(&list_text(bytes)), Some("Ubuntu-24.04"));
    assert_eq!(default_name("Other Running 2"), None);
    assert_eq!(default_name("* --bad Running 2"), None);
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
    assert!(profile.inherited_directory(&files, "/mnt/c/work").is_some());
    assert!(profile.inherited_directory(&files, "/mnt/z/work").is_none());
    profile.shell = "wsl:Other".into();
    assert!(profile.inherited_directory(&files, "/home/user").is_none());
}

impl Profile {
    fn inherited_directory(&self, files: &LocalFiles, dir: &str) -> Option<String> {
        match parse_shell(&self.shell)? {
            (Shell::Wsl, name) => {
                let distro = name.map(str::to_owned).or_else(default_distribution)?;
                files.wsl_directory(&distro, dir).then(|| dir.to_owned())
            }
            _ => {
                let path = files.normalize(dir).ok()?;
                let file = files.open(&path, false, true).ok()?;
                file.metadata()
                    .ok()?
                    .is_dir()
                    .then(|| path.to_string_lossy().into_owned())
            }
        }
    }

    pub fn repeat_directory(self, files: &LocalFiles, dir: &str) -> Result<String, String> {
        if let Some(directory) = self.inherited_directory(files, dir) {
            let candidate = Self {
                shell: self.shell.clone(),
                directory,
            };
            if candidate.validate().is_ok() {
                return Ok(candidate.directory);
            }
        }
        self.validate()?;
        Ok(self.directory)
    }

    pub fn validate(&self) -> Result<(), String> {
        let (shell, distro) = parse_shell(&self.shell).ok_or("シェルを選び直してください。")?;
        let dir = &self.directory;
        let bad = "開始フォルダーが見つかりません。絶対パスか ~ を指定してください。";
        if dir.contains(char::is_control) {
            return Err(bad.into());
        }
        if matches!(shell, Shell::Wsl) {
            if dir != "~" && !dir.starts_with('/') {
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
                r#"cd -- "$1""#,
                "sh",
                if dir == "~" { "." } else { dir },
            ]);
            probe(cmd)?;
        } else {
            let path = Path::new(dir);
            if dir != "~" && !(path.is_absolute() && path.is_dir()) {
                return Err(bad.into());
            }
            if matches!(shell, Shell::Pwsh) && pwsh().is_none() {
                return Err(
                    "pwsh.exe が見つかりません。Windows PowerShell を選んでください。".into(),
                );
            }
        }
        Ok(())
    }

    pub fn launch(&self, resources: &Path, id: u32) -> Result<(Shell, Launch), String> {
        let (shell, distro) = parse_shell(&self.shell).ok_or("シェルを選び直してください。")?;
        let launch = shell.at(resources, id, distro, &self.directory)?;
        Ok((shell, launch))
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
        let mut cwd = env::home_dir().ok_or("ホームフォルダーが見つかりません")?;
        let mut vars = vec![
            ("TERM_PROGRAM".into(), OsString::from("tavluk")),
            ("COLORTERM".into(), OsString::from("truecolor")),
        ];
        let mut pass = env::var("WSLENV")
            .unwrap_or_default()
            .split(':')
            .filter(|key| {
                !key.is_empty()
                    && !matches!(
                        key.split('/').next(),
                        Some("TERM_PROGRAM" | "COLORTERM" | "TAVLUK_TAB" | "TAVLUK_INIT")
                    )
            })
            .collect::<Vec<_>>()
            .join(":");
        if !pass.is_empty() {
            pass.push(':');
        }
        pass.push_str("TERM_PROGRAM/u:COLORTERM/u");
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
                let args = r#"--exec /bin/sh -c "login=$(getent passwd $(id -u) | cut -d: -f7); case $login in */bash) exec \"$login\" --init-file \"$TAVLUK_INIT\" -i;; *) exec \"${login:-/bin/sh}\" -l;; esac""#;
                format!(r#""{}"{dist} --cd {dir} {args}"#, exe.display())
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
