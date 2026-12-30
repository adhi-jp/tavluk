use super::execute;
use crate::{language::Text, paths::LocalFiles, settings::Settings};
use std::{
    ffi::OsString,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// This check is also used when parsing the settings. Don't touch the disk
/// until a user actually asks to run this program.
pub(crate) fn link_program_allowed(program: &str) -> bool {
    if !matches!(program.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        || program[3..].split(['/', '\\']).any(|part| {
            part.is_empty()
                || part.ends_with(['.', ' '])
                || part.contains([':', '*', '?', '"', '<', '>', '|'])
                || part.chars().any(char::is_control)
        })
    {
        return false;
    }
    let name = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap()
        .to_ascii_lowercase();
    name.len() > 4
        && name.ends_with(".exe")
        && !name.contains('~')
        && !matches!(
            name.as_str(),
            "cmd.exe"
                | "powershell.exe"
                | "powershell_ise.exe"
                | "pwsh.exe"
                | "cscript.exe"
                | "wscript.exe"
                | "mshta.exe"
                | "rundll32.exe"
                | "regsvr32.exe"
                | "wsl.exe"
                | "bash.exe"
                | "sh.exe"
                | "zsh.exe"
                | "fish.exe"
                | "wslhost.exe"
                | "wt.exe"
        )
}

pub(crate) fn link_extension(mut name: &str) -> String {
    if name
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        name = name.split(['?', '#']).next().unwrap();
    }
    // Image links may include a line and column number.
    for _ in 0..2 {
        if let Some((path, suffix)) = name.rsplit_once(':')
            && !suffix.is_empty()
            && suffix.bytes().all(|b| b.is_ascii_digit())
        {
            name = path;
        } else {
            break;
        }
    }
    name.rsplit_once('.')
        .filter(|(_, ext)| ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase())
}

fn file_kind(extension: &str) -> &'static str {
    match extension {
        "htm" | "html" => "html",
        "md" | "mdx" | "markdown" => "markdown",
        "png" | "jpg" | "jpeg" | "gif" | "webp" => "image",
        _ => "text",
    }
}

fn windows_allowed(kind: &str, extension: &str) -> bool {
    match kind {
        "web" | "html" | "markdown" | "image" => true,
        "text" => matches!(
            extension,
            "txt" | "log" | "json" | "jsonl" | "yaml" | "yml" | "toml" | "css"
        ),
        _ => false,
    }
}

/// The page can veto an action if its confirmation is stale. It never
/// supplies a program or arguments for the launcher.
pub(crate) fn link_rule<'a>(
    settings: &'a Settings,
    kind: &str,
    extension: &str,
    expected: &[String],
) -> Result<&'a [String], String> {
    let specific = match kind {
        "web" | "commit" => None,
        _ if kind == file_kind(extension) && settings.link_extensions_valid() => {
            settings.link_extensions.get(extension)
        }
        _ => return Err(Text::OpenRetry.get().into()),
    };
    let rule = specific
        .or_else(|| settings.links.get(kind))
        .filter(|rule| rule.as_slice() == expected)
        .ok_or(Text::OpenRetry.get())?;
    match rule.as_slice() {
        [mode] if mode == "windows" && !windows_allowed(kind, extension) => {
            Err(Text::LinkDefault.get().into())
        }
        [mode] if mode == "windows" => Ok(rule),
        [program, ..] if link_program_allowed(program) => Ok(rule),
        _ => Err(Text::OpenRetry.get().into()),
    }
}

pub(crate) enum Launch {
    Windows(OsString),
    Program(Box<Command>),
}

impl Launch {
    pub(crate) fn prepare(rule: &[String], target: OsString) -> Result<Self, String> {
        if matches!(rule, [mode] if mode == "windows") {
            return Ok(Self::Windows(target));
        }
        let Some((program, args)) = rule
            .split_first()
            .filter(|(program, _)| link_program_allowed(program))
        else {
            return Err(Text::LinkCommand.get().into());
        };
        // An executable must be a regular file on a local drive. Do not
        // follow even a local junction or search PATH for a replacement.
        let files = LocalFiles::new(vec![]);
        let path = files
            .normalize(program)
            .map_err(|_| Text::LinkCommand.get())?;
        let (file, path) = files
            .checked_open(&path, false, false)
            .map_err(|_| Text::LinkCommand.get())?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(Text::LinkCommand.get().into());
        }
        let mut command = Command::new(path);
        command
            .args(args)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0);
        Ok(Self::Program(Box::new(command)))
    }

    pub(crate) fn start(self) -> Result<(), String> {
        match self {
            Self::Windows(target) => execute(&target),
            Self::Program(mut command) => command
                .spawn()
                .map(|_| ())
                .map_err(|_| Text::LinkCommand.get().into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, fs};

    #[test]
    fn only_the_configured_external_rule_can_be_approved() {
        let mut settings = Settings::default();
        let windows = vec!["windows".to_string()];
        let editor = vec![
            r"C:\Program Files\editor.exe".to_string(),
            "--read-only".into(),
        ];
        settings.links.insert("markdown".into(), windows.clone());
        settings.link_extensions.insert("md".into(), editor.clone());
        assert_eq!(link_extension("a/b.MD"), "md");
        assert_eq!(link_extension("file:///C:/a/b.JpG:10:32"), "jpg");
        assert_eq!(link_extension("file:///C:/a/b.png?x#c.jpg"), "png");
        assert!(link_rule(&settings, "markdown", "md", &windows).is_err());
        assert!(link_rule(&settings, "markdown", "md", &editor[..1]).is_err());
        assert!(link_rule(&settings, "text", "md", &editor).is_err());
        assert_eq!(
            link_rule(&settings, "markdown", "md", &editor).unwrap(),
            editor
        );
        assert_eq!(
            link_rule(&settings, "markdown", "mdx", &windows).unwrap(),
            windows
        );
        assert_eq!(
            link_rule(&settings, "web", "md", &windows).unwrap(),
            windows
        );
        settings.links.insert("web".into(), vec!["none".into()]);
        assert!(link_rule(&settings, "web", "", &windows).is_err());
        settings.links.insert("commit".into(), editor.clone());
        assert_eq!(link_rule(&settings, "commit", "", &editor).unwrap(), editor);
        for mode in ["none", "tavluk"] {
            let disabled = vec![mode.to_string()];
            settings
                .link_extensions
                .insert("md".into(), disabled.clone());
            assert!(link_rule(&settings, "markdown", "md", &disabled).is_err());
            assert!(link_rule(&settings, "markdown", "md", &editor).is_err());
        }
    }

    #[test]
    fn the_system_default_is_limited_to_known_documents_images_and_web() {
        let mut settings = Settings::default();
        let windows = vec!["windows".to_string()];
        for kind in ["html", "markdown", "image", "text", "commit"] {
            settings.links.insert(kind.into(), windows.clone());
        }
        for ext in ["htm", "html", "markdown", "jpg", "txt", "toml"] {
            assert!(link_rule(&settings, file_kind(ext), ext, &windows).is_ok());
        }
        for ext in [
            "exe", "cmd", "bat", "lnk", "ps1", "url", "js", "", "hta", "html.exe",
        ] {
            assert!(link_rule(&settings, "text", ext, &windows).is_err());
            assert!(link_rule(&settings, "html", ext, &windows).is_err());
        }
        assert!(link_rule(&settings, "commit", "", &windows).is_err());
    }

    #[test]
    fn the_program_must_be_an_absolute_executable_and_not_a_shell() {
        assert!(link_program_allowed("D:/Tools/My Editor.EXE"));
        for invalid in [
            "editor.exe",
            r"C:editor.exe",
            r"\\host\share\app.exe",
            r"\\?\C:\app.exe",
            r"C:\a\..\app.exe",
            r"C:\a.\app.exe",
            r"C:\app.exe:other.exe",
            r"C:\start.cmd",
            r"C:\Windows\System32\CMD.EXE",
            "C:/tools/PowerShell.exe",
            "C:/tools/pwsh.exe",
            "C:/wscript.exe",
            "C:/wsl.exe",
            r"C:\POWERS~1.EXE",
        ] {
            assert!(!link_program_allowed(invalid), "{invalid}");
        }
    }

    #[test]
    fn a_command_receives_one_literal_target_after_its_fixed_arguments() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let exe = std::env::current_dir()
            .unwrap()
            .join(temp.path())
            .join("Test Editor.exe");
        let rule = vec![
            exe.to_str().unwrap().to_owned(),
            "--open".into(),
            "a b".into(),
        ];
        let target = r"C:\a & b\%TEMP% (draft).md";
        assert!(Launch::prepare(&rule, target.into()).is_err());
        fs::write(&exe, []).unwrap();
        let Launch::Program(command) = Launch::prepare(&rule, target.into()).unwrap() else {
            panic!()
        };
        assert_eq!(command.get_program(), exe.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--open", "a b", target].map(OsStr::new)
        );
    }
}
