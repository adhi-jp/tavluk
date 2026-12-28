use crate::git;
use crate::language::{Text, fixed::wsl as wsl_text};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
        QueryDosDeviceW,
    },
    core::PCWSTR,
};

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Windows,
    Wsl(String),
}

pub struct Context<'a> {
    pub environment: &'a Environment,
    pub hostname: Option<&'a str>,
    pub home: Option<&'a str>,
    pub directory: &'a str,
    pub root: Option<&'a str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ResolveError {
    Refused(String),
    NotFound(Vec<PathBuf>),
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, Text::LocalPathsOnly.get())
}

#[derive(Clone)]
pub struct LocalFiles {
    pub distributions: Arc<Distributions>,
    pub local_drive: fn(char) -> bool,
}

type ListDistributions = fn() -> Result<Vec<String>, String>;

pub struct Distributions {
    names: Mutex<Vec<String>>,
    list: Option<ListDistributions>,
}

impl LocalFiles {
    pub fn new(distributions: Vec<String>) -> Self {
        Self {
            distributions: Arc::new(Distributions {
                names: Mutex::new(distributions),
                list: None,
            }),
            local_drive: local_drive_letter,
        }
    }

    pub(crate) fn with_list(list: ListDistributions) -> Self {
        Self {
            distributions: Arc::new(Distributions {
                names: Mutex::default(),
                list: Some(list),
            }),
            local_drive: local_drive_letter,
        }
    }

    pub fn installed(&self, name: &str) -> bool {
        if !valid_part(name) {
            return false;
        }
        let mut names = self.distributions.names.lock().unwrap();
        let matches = |d: &String| d.eq_ignore_ascii_case(name);
        if names.iter().any(matches) {
            return true;
        }
        // Only WSL paths need a list. Keep the last successful result shared
        // with Git and image watchers, and retry misses after a failed probe.
        if let Some(list) = self.distributions.list
            && let Ok(updated) = list()
        {
            *names = updated;
            return names.iter().any(matches);
        }
        false
    }

    // Validate the entire spelling before doing any filesystem lookup. Path::components
    // alone would silently discard some separators and Windows prefix details.
    fn split(&self, path: &str) -> io::Result<(PathBuf, Vec<String>)> {
        if path.len() > 32767 || path.contains('/') {
            return Err(refused());
        }
        let (base, tail) = if let Some(unc) = path.strip_prefix(r"\\") {
            let mut parts = unc.splitn(3, '\\');
            let server = parts.next().unwrap();
            let distro = parts.next().ok_or_else(refused)?;
            if !(server.eq_ignore_ascii_case("wsl.localhost")
                || server.eq_ignore_ascii_case("wsl$"))
                || !self.installed(distro)
            {
                return Err(refused());
            }
            (
                PathBuf::from(format!(r"\\{server}\{distro}\")),
                parts.next().unwrap_or(""),
            )
        } else if drive_path(path) {
            let drive = (path.as_bytes()[0] as char).to_ascii_uppercase();
            if !(self.local_drive)(drive) {
                return Err(refused());
            }
            (PathBuf::from(format!("{drive}:\\")), &path[3..])
        } else {
            return Err(refused());
        };
        let wsl = path.starts_with(r"\\");
        let mut parts = Vec::new();
        for part in tail.split('\\') {
            match part {
                "." | "" => (),
                ".." => {
                    parts.pop();
                }
                _ if valid_part(part) => parts.push(part.to_owned()),
                _ => return Err(refused()),
            }
        }
        // A path through the distribution's automount is subject to exactly
        // the same drive and stream restrictions as a direct Windows path.
        if wsl
            && let [mnt, drive, rest @ ..] = parts.as_slice()
            && mnt == "mnt"
            && drive.len() == 1
            && drive.as_bytes()[0].is_ascii_alphabetic()
        {
            return self.split(&format!(r"{drive}:\{}", rest.join("\\")));
        }
        Ok((base, parts))
    }

    pub(crate) fn wsl_directory(&self, distro: &str, dir: &str) -> bool {
        self.installed(distro) && !distro.starts_with('-') && self.linux_directory(dir)
    }

    pub(crate) fn linux_directory(&self, dir: &str) -> bool {
        if !dir.starts_with('/')
            || dir.starts_with("//")
            || dir.len() > 32767
            || dir.chars().any(char::is_control)
            || dir.split('/').any(|p| p == "..")
        {
            return false;
        }
        let mut parts = dir.split('/').filter(|p| !matches!(*p, "" | "."));
        if let (Some("mnt"), Some(drive)) = (parts.next(), parts.next())
            && let [letter] = drive.as_bytes()
            && letter.is_ascii_alphabetic()
        {
            return (self.local_drive)(letter.to_ascii_uppercase() as char);
        }
        true
    }

    pub(crate) fn relative_base(
        &self,
        distro: &str,
        directory: &str,
        deadline: Instant,
    ) -> io::Result<String> {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // A trailing `/.` makes realpath require a directory at this boundary.
        let resolve_directory = || {
            self.realpath(
                distro,
                &format!("{}/.", directory.trim_end_matches('/')),
                deadline,
            )
        };
        let windows = linux_to_windows(distro, directory)?;
        let path = match self.normalize(&windows) {
            Ok(path) => path,
            // A Linux prefix may contain a name such as "aux". Only resolve it
            // inside that distribution. Keep the drive checks on /mnt/<drive>.
            Err(_) if windows.starts_with(r"\\") => return resolve_directory(),
            Err(e) => return Err(e),
        };
        match self.open(&path, false, false) {
            Ok(file) if file.metadata()?.is_dir() => Ok(directory.into()),
            Ok(_) => Err(io::ErrorKind::NotADirectory.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(e),
            Err(_) => resolve_directory(),
        }
    }

    pub(crate) fn realpath(
        &self,
        distro: &str,
        path: &str,
        deadline: Instant,
    ) -> io::Result<String> {
        if !self.wsl_directory(distro, path) {
            return Err(refused());
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        let mut command = git::wsl(distro, "/", remaining);
        command.args(["env", "LC_ALL=C", "realpath", "-e", "-z", "--", path]);
        let output = git::run(&mut command, deadline)?;
        if output.timed_out {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if !output.status.success() {
            return if output.stderr.ends_with(wsl_text::FILE_NOT_FOUND) {
                Err(io::ErrorKind::NotFound.into())
            } else if output.stderr.ends_with(wsl_text::NOT_A_DIRECTORY) {
                Err(io::ErrorKind::NotADirectory.into())
            } else {
                Err(refused())
            };
        }
        let resolved = std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|s| s.strip_suffix('\0'))
            .ok_or_else(refused)?;
        if output.incomplete || !self.wsl_directory(distro, resolved) {
            return Err(refused());
        }
        Ok(resolved.to_owned())
    }

    pub fn normalize(&self, path: &str) -> io::Result<PathBuf> {
        let (mut base, parts) = self.split(&path.replace('/', "\\"))?;
        base.extend(parts);
        Ok(base)
    }

    pub(crate) fn open(&self, path: &Path, read: bool, follow: bool) -> io::Result<File> {
        self.checked_open(path, read, follow).map(|(file, _)| file)
    }

    pub(crate) fn checked_open(
        &self,
        path: &Path,
        read: bool,
        follow: bool,
    ) -> io::Result<(File, PathBuf)> {
        let mut next = path.to_path_buf();
        let deadline = Instant::now() + Duration::from_secs(5);
        'links: for _ in 0..32 {
            let (mut current, parts) = self.split(next.to_str().ok_or_else(refused)?)?;
            // Inspect each final component without following it. A shared parent
            // can still be renamed between these path-based opens.
            for index in 0..=parts.len() {
                if index > 0 {
                    current.push(&parts[index - 1]);
                }
                let last = index == parts.len();
                let mut options = OpenOptions::new();
                if last && read {
                    options.read(true);
                } else {
                    options.access_mode(FILE_READ_ATTRIBUTES.0);
                }
                let file = options
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
                    .open(&current)?;
                let meta = file.metadata()?;
                if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                    if !follow || index == 0 {
                        return Err(refused());
                    }
                    if let Some(std::path::Component::Prefix(prefix)) = current.components().next()
                        && let std::path::Prefix::UNC(_, share) = prefix.kind()
                    {
                        let distro = share.to_str().ok_or_else(refused)?;
                        let linux = format!(
                            "/{}",
                            parts.join("/").chars().map(unmap_char).collect::<String>()
                        );
                        let resolved = self.realpath(distro, &linux, deadline)?;
                        next = self.normalize(&linux_to_windows(distro, &resolved)?)?;
                        continue 'links;
                    }
                    let link = fs::read_link(&current)?;
                    let target = link.to_str().ok_or_else(refused)?;
                    // read_link returns absolute junction destinations in verbatim form.
                    let target = target
                        .strip_prefix(r"\\?\")
                        .filter(|s| drive_path(s))
                        .unwrap_or(target);
                    next = current.parent().ok_or_else(refused)?.join(target);
                    next.extend(&parts[index..]);
                    continue 'links;
                }
                if last {
                    return Ok((file, current));
                }
            }
        }
        Err(refused())
    }

    pub fn resolve(&self, text: &str, context: &Context<'_>) -> Result<PathBuf, ResolveError> {
        self.resolve_before(text, context, Instant::now() + Duration::from_secs(5))
    }

    pub(crate) fn resolve_before(
        &self,
        text: &str,
        context: &Context<'_>,
        deadline: Instant,
    ) -> Result<PathBuf, ResolveError> {
        let mut tried = Vec::new();
        let result = self.search(text, context, &mut tried, deadline);
        match result {
            Ok(Some(path)) => Ok(path),
            Ok(None) => Err(ResolveError::NotFound(tried)),
            Err(e) => Err(ResolveError::Refused(e.to_string())),
        }
    }

    fn search(
        &self,
        text: &str,
        context: &Context<'_>,
        tried: &mut Vec<PathBuf>,
        deadline: Instant,
    ) -> io::Result<Option<PathBuf>> {
        let raw = context.parse(text)?;
        let decoded = if is_url(text) {
            None
        } else {
            decode(&raw).filter(|s| *s != raw)
        };
        for base in [Some(context.directory), context.root]
            .into_iter()
            .flatten()
        {
            for value in std::iter::once(&raw).chain(decoded.iter()) {
                let stripped = without_position(value);
                // Never probe an NTFS stream, even to see whether it exists.
                let spelling = match context.path_for_open(stripped, base, Some((self, deadline))) {
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) =>
                    {
                        continue;
                    }
                    result => result?,
                };
                let path = self.normalize(&spelling)?;
                let literal = if value != stripped && path.to_string_lossy().starts_with(r"\\") {
                    self.normalize(&context.path_for_open(value, base, Some((self, deadline)))?)
                        .ok()
                } else {
                    None
                };
                for path in literal.into_iter().chain([path]) {
                    if tried.contains(&path) {
                        continue;
                    }
                    tried.push(path.clone());
                    match self.open(&path, false, true) {
                        Ok(file) if file.metadata()?.is_file() => return Ok(Some(path)),
                        Ok(_) => (),
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                            ) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        Ok(None)
    }
}

fn local_drive_letter(letter: char) -> bool {
    let name = [letter as u16, 58, 0];
    let mut target = [0; 2048];
    // Query the DOS mapping first. A disconnected network mapping must not
    // trigger a reconnect, even when the provider advertises removable media.
    if unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut target)) } == 0 {
        return false;
    }
    let mapping = String::from_utf16_lossy(&target).to_ascii_lowercase();
    if ![
        r"\device\harddiskvolume",
        r"\device\cdrom",
        r"\device\ramdisk",
    ]
    .iter()
    .any(|p| mapping.starts_with(p))
    {
        return false;
    }
    let root = [letter as u16, 58, 92, 0];
    matches!(
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },
        2 | 3 | 5 | 6
    )
}

fn valid_part(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with([' ', '.'])
        || part
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
    {
        return false;
    }
    let name = part
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
    })
}

fn drive_path(s: &str) -> bool {
    matches!(s.as_bytes(), [first, b':', b'/' | b'\\', ..] if first.is_ascii_alphabetic())
}

fn without_position(mut path: &str) -> &str {
    for _ in 0..2 {
        if let Some((head, number)) = path.rsplit_once(':')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            path = head;
        } else {
            break;
        }
    }
    path
}

fn decode(s: &str) -> Option<String> {
    let mut input = s.bytes();
    let mut bytes = Vec::new();
    while let Some(b) = input.next() {
        bytes.push(if b == b'%' {
            let high = (input.next()? as char).to_digit(16)?;
            let low = (input.next()? as char).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            b
        });
    }
    String::from_utf8(bytes).ok()
}

fn is_url(s: &str) -> bool {
    s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"))
}

impl Context<'_> {
    fn parse(&self, text: &str) -> io::Result<String> {
        if text.is_empty() || text.len() > 32767 || text.chars().any(char::is_control) {
            return Err(refused());
        }
        if !is_url(text) {
            return Ok(text.to_owned());
        }
        let mut path = text[5..].split(['#', '?']).next().unwrap();
        if let Some(rest) = path.strip_prefix("//") {
            let offset = rest.find('/').ok_or_else(refused)?;
            let host = &rest[..offset];
            if host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$") {
                let path = decode(&rest[offset..]).ok_or_else(refused)?;
                return Ok(format!(r"\\{host}{}", path.replace('/', "\\")));
            }
            if !(host.is_empty()
                || host.eq_ignore_ascii_case("localhost")
                || (matches!(self.environment, Environment::Wsl(_))
                    && self
                        .hostname
                        .is_some_and(|name| name.eq_ignore_ascii_case(host))))
            {
                return Err(refused());
            }
            path = &rest[offset..];
        }
        let path = decode(path).ok_or_else(refused)?;
        if let Some(rest) = path.strip_prefix('/')
            && drive_path(rest)
        {
            return Ok(rest.to_owned());
        }
        Ok(path)
    }

    pub fn directory_path(&self) -> io::Result<String> {
        let value = self.parse(self.directory)?;
        match self.environment {
            Environment::Windows if drive_path(&value) => Ok(value.replace('/', "\\")),
            Environment::Wsl(_) if value.starts_with('/') && !value.starts_with("//") => Ok(value),
            _ => Err(refused()),
        }
    }

    pub(crate) fn home_relative(&self, text: &str) -> bool {
        text.starts_with("~/")
            || (matches!(self.environment, Environment::Windows) && text.starts_with(r"~\"))
    }

    pub(crate) fn relative(&self, text: &str) -> bool {
        self.parse(text).is_ok_and(|value| {
            !drive_path(&value) && !value.starts_with(['/', '\\']) && !self.home_relative(&value)
        })
    }

    pub fn windows_path(&self, value: &str, base: &str) -> io::Result<String> {
        self.path_for_open(value, base, None)
    }

    fn path_for_open(
        &self,
        value: &str,
        base: &str,
        files: Option<(&LocalFiles, Instant)>,
    ) -> io::Result<String> {
        if value.is_empty() {
            return Err(refused());
        }
        if drive_path(value) || value.starts_with("//") || value.starts_with(r"\\") {
            return Ok(value.replace('/', "\\"));
        }
        let full = if value.starts_with('/') {
            value.to_owned()
        } else if value == "~" || self.home_relative(value) {
            format!("{}{}", self.home.ok_or_else(refused)?, &value[1..])
        } else {
            if matches!(self.environment, Environment::Windows) && value.starts_with('\\') {
                return Err(refused());
            }
            let base = self.parse(base)?;
            format!("{}/{}", base.trim_end_matches('/'), value)
        };
        if drive_path(&full) || full.starts_with("//") || full.starts_with(r"\\") {
            return Ok(full.replace('/', "\\"));
        }
        let Environment::Wsl(distro) = self.environment else {
            return Err(refused());
        };
        if let Some((files, deadline)) = files
            && full.split('/').any(|part| part == "..")
        {
            // Linux follows a link before taking its parent. Never hand '..'
            // to realpath: validate the prefix at each such boundary first.
            let mut path = String::new();
            let mut resolved = true;
            for part in full.split('/') {
                match part {
                    "" | "." => (),
                    ".." if path.is_empty() => (),
                    ".." => {
                        if !resolved {
                            path = files.relative_base(distro, &path, deadline)?;
                            resolved = true;
                        }
                        path.truncate(path.rfind('/').ok_or_else(refused)?);
                    }
                    _ => {
                        path.push('/');
                        path.push_str(part);
                        resolved = false;
                    }
                }
            }
            return linux_to_windows(distro, &path);
        }
        linux_to_windows(distro, &full)
    }
}

const ESCAPED: &str = r#"<>:"|?*\"#;

fn map_char(c: char) -> char {
    if ESCAPED.contains(c) {
        char::from_u32(0xf000 + c as u32).unwrap()
    } else {
        c
    }
}

fn unmap_char(c: char) -> char {
    if ('\u{f000}'..='\u{f07f}').contains(&c) && ESCAPED.contains(c as u8 as char) {
        c as u8 as char
    } else {
        c
    }
}

fn linux_to_windows(distro: &str, full: &str) -> io::Result<String> {
    if !full.starts_with('/') || !valid_part(distro) {
        return Err(refused());
    }
    let mut parts = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if let ["mnt", drive, tail @ ..] = parts.as_slice()
        && drive.len() == 1
        && drive.as_bytes()[0].is_ascii_alphabetic()
    {
        return Ok(format!(
            "{}:\\{}",
            drive.to_ascii_uppercase(),
            tail.join("\\")
        ));
    }
    let tail = parts.join("/").chars().map(map_char).collect::<String>();
    Ok(format!(
        r"\\wsl.localhost\{distro}\{}",
        tail.replace('/', "\\")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod test_data {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/strings.rs"
        ));
    }

    static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/unit-paths.json"
    )));

    #[test]
    fn windows_home_paths_accept_both_separators_without_a_base() {
        let mut ctx = Context {
            environment: &Environment::Windows,
            hostname: None,
            home: Some(r"C:\Users\test"),
            directory: "",
            root: None,
        };
        for path in [r"~\Pictures\a.png", "~/Pictures/a.png"] {
            assert!(!ctx.relative(path));
            assert_eq!(
                ctx.windows_path(path, "").unwrap(),
                r"C:\Users\test\Pictures\a.png"
            );
        }
        let wsl = Environment::Wsl("D".into());
        ctx.environment = &wsl;
        assert!(ctx.relative(r"~\Pictures\a.png"));
        assert!(!ctx.relative("~/Pictures/a.png"));
    }

    #[test]
    fn parent_lookups_stop_at_the_deadline_of_the_search() {
        let files = LocalFiles::new(vec![]);
        let ctx = Context {
            environment: &Environment::Wsl("D".into()),
            hostname: None,
            home: None,
            directory: "/",
            root: None,
        };
        let error = ctx
            .path_for_open(
                "alias/../alias/../a.png",
                "/",
                Some((&files, Instant::now())),
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn distribution_misses_retry_and_update_existing_clones() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let mut files = LocalFiles::with_list(|| match CALLS.fetch_add(1, Ordering::Relaxed) {
            0 | 2 => Err(STRINGS.get("distribution_unavailable").into()),
            1 => Ok(vec!["First".into()]),
            3 => Ok(vec!["First".into(), "New".into()]),
            _ => panic!("{}", STRINGS.get("unexpected_distribution_lookup")),
        });
        files.local_drive = |letter| letter == 'C';
        let git = files.clone();
        let images = files.clone();
        assert!(files.normalize(r"C:\work").is_ok());
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);
        assert!(!files.installed("First"));
        assert!(files.installed("First"));
        assert!(git.wsl_directory("first", "/work"));
        assert!(!images.installed("New"));
        assert!(git.installed("First"));
        assert!(files.installed("New"));
        assert!(images.normalize(r"\\wsl.localhost\New\home\a.png").is_ok());
        assert!(git.wsl_directory("New", "/work"));
        assert_eq!(CALLS.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn wsl_url_hosts_keep_their_share_and_decode_the_name() {
        let ctx = Context {
            environment: &Environment::Windows,
            hostname: None,
            home: None,
            directory: "C:\\",
            root: None,
        };
        for server in ["wsl.localhost", "wsl$"] {
            let url = format!("file://{server}/D/tmp/a%20b.png");
            assert_eq!(
                ctx.parse(&url).unwrap(),
                format!(r"\\{server}\D\tmp\a b.png")
            );
        }
    }

    #[test]
    fn local_and_unmapped_drives() {
        assert!(local_drive_letter('C'));
        let missing = ('A'..='Z')
            .find(|&letter| {
                let name = [letter as u16, 58, 0];
                let mut target = [0; 2048];
                (unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut target)) == 0 })
                    && io::Error::last_os_error().kind() == io::ErrorKind::NotFound
            })
            .unwrap();
        assert!(!local_drive_letter(missing));
    }

    #[test]
    fn wsl_command_directories_use_linux_names() {
        let files = LocalFiles {
            local_drive: |d| d == 'C',
            ..LocalFiles::new(vec!["D".into()])
        };
        for dir in ["/home/u/aux", "/home/u/a:b", r"/mnt/c/abc\def", "/mnt/c"] {
            assert!(files.wsl_directory("D", dir));
        }
        for dir in ["relative", "/home/../x", "/mnt/z", "/./mnt//z/x", "/a\nb"] {
            assert!(!files.wsl_directory("D", dir));
        }
    }

    #[test]
    fn reader_allows_replacement_by_rename() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let root = std::env::current_dir().unwrap().join(temp.path());
        let old = root.join("current.png");
        let new = root.join("new.png");
        fs::write(&old, b"before").unwrap();
        fs::write(&new, b"after").unwrap();
        let files = LocalFiles {
            local_drive: |d| d == 'C',
            ..LocalFiles::new(vec![])
        };
        let reader = files.open(&old, true, true).unwrap();
        fs::rename(new, &old).unwrap();
        assert_eq!(io::read_to_string(reader).unwrap(), "before");
        assert_eq!(fs::read_to_string(old).unwrap(), "after");
    }
}
