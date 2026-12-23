use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shell {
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

fn powershell() -> String {
    let pwsh = env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .map(|dir| dir.join("pwsh.exe"))
            .find(|file| file.is_absolute() && file.symlink_metadata().is_ok())
    });
    let exe = pwsh.unwrap_or_else(|| system32().join(r"WindowsPowerShell\v1.0\powershell.exe"));
    format!(
        r#""{}" -NoLogo -NoExit -EncodedCommand {}"#,
        exe.display(),
        encoded(include_str!("../resources/shell/integration.ps1"))
    )
}

impl Shell {
    pub fn launch(self, resources: &Path, id: u32) -> Result<Launch, String> {
        let cwd = env::home_dir().ok_or("ホームフォルダーが見つかりません")?;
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
            Self::PowerShell => powershell(),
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
                let args = r#"--cd ~ --exec /bin/sh -c "login=$(getent passwd $(id -u) | cut -d: -f7); case $login in */bash) exec \"$login\" --init-file \"$TAVLUK_INIT\" -i;; *) exec \"${login:-/bin/sh}\" -l;; esac""#;
                format!(r#""{}" {args}"#, exe.display())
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
