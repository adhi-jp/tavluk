mod commit;
mod local;
mod object_store;
mod patch;
mod text;

pub use text::FileReport;

pub(crate) use commit::valid_token;
pub use commit::{Commit, CommitFile, CommitReport};

use crate::folders::Store;
use crate::language::{Text, fixed::git as git_text};
use crate::paths::{Environment, LocalFiles};
use serde::Serialize;
use std::{
    collections::{HashMap, hash_map::Entry},
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW,
    },
    System::{JobObjects::*, Threading::*},
};

pub const LIMIT: Duration = Duration::from_secs(15);
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub root: String,
    pub branch: String,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub conflicted: usize,
    pub files: Files,
}

/// The first files of each kind. The numbers in the status count all of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Files {
    pub conflicted: Vec<Change>,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub state: char,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Report {
    Repository(Box<Status>),
    NoRepository {
        reason: String,
    },
    Untrusted {
        root: String,
    },
    Failed {
        reason: String,
        #[serde(rename = "trustedRoot", skip_serializing_if = "Option::is_none")]
        trusted_root: Option<String>,
    },
    Timeout {
        seconds: u64,
        #[serde(rename = "trustedRoot", skip_serializing_if = "Option::is_none")]
        trusted_root: Option<String>,
    },
}

fn failed(reason: impl ToString) -> Report {
    Report::Failed {
        reason: reason.to_string(),
        trusted_root: None,
    }
}

pub(crate) fn no_repository() -> Report {
    Report::NoRepository {
        reason: Text::GitOutsideWorktree.get().into(),
    }
}

fn timeout() -> Report {
    Report::Timeout {
        seconds: LIMIT.as_secs(),
        trusted_root: None,
    }
}

// The path is the rest of the record after this many fields. It can hold spaces itself.
fn path_after(fields: usize, record: &[u8]) -> Option<&[u8]> {
    let path = record.splitn(fields + 1, |&b| b == b' ').nth(fields)?;
    (!path.is_empty()).then_some(path)
}

fn list(files: &mut Vec<Change>, path: &[u8], from: Option<&[u8]>, state: u8) {
    if files.len() < MAX_FILES {
        let text = |name| String::from_utf8_lossy(name).into_owned();
        files.push(Change {
            path: text(path),
            from: from.filter(|_| matches!(state, b'R' | b'C')).map(text),
            state: state.into(),
        });
    }
}

fn parse(root: String, bytes: &[u8]) -> Report {
    let invalid = || failed(Text::GitInvalidOutput.get());
    if !bytes.ends_with(&[0]) {
        return invalid();
    }
    let mut status = Status {
        root,
        ..Default::default()
    };
    let mut oid = String::new();
    let mut records = bytes.split(|&b| b == 0);
    while let Some(record) = records.next() {
        match record {
            [b'#', b' ', header @ ..] => {
                let value = String::from_utf8_lossy(header);
                if let Some(head) = value.strip_prefix("branch.head ") {
                    status.detached = head == "(detached)";
                    status.branch = head.into();
                } else if let Some(id) = value.strip_prefix("branch.oid ") {
                    oid = id.chars().take(8).collect();
                } else if let Some(upstream) = value.strip_prefix("branch.upstream ") {
                    status.upstream = Some(upstream.into());
                } else if let Some(ab) = value.strip_prefix("branch.ab +")
                    && let Some((a, b)) = ab.split_once(" -")
                    && let (Ok(a), Ok(b)) = (a.parse(), b.parse())
                {
                    status.ahead = Some(a);
                    status.behind = Some(b);
                }
            }
            [kind @ (b'1' | b'2'), b' ', x, y, b' ', ..] => {
                let renamed = *kind == b'2';
                let Some(path) = path_after(if renamed { 9 } else { 8 }, record) else {
                    return invalid();
                };
                // In -z mode the original name of a rename is a separate record.
                let from = if renamed { records.next() } else { None };
                if renamed && from.is_none_or(<[u8]>::is_empty) {
                    return invalid();
                }
                if *x != b'.' {
                    status.staged += 1;
                    list(&mut status.files.staged, path, from, *x);
                }
                if *y != b'.' {
                    status.unstaged += 1;
                    list(&mut status.files.unstaged, path, from, *y);
                }
            }
            [b'u', b' ', ..] => {
                let Some(path) = path_after(10, record) else {
                    return invalid();
                };
                status.conflicted += 1;
                list(&mut status.files.conflicted, path, None, b'U');
            }
            [b'?', b' ', ..] => {
                let Some(path) = path_after(1, record) else {
                    return invalid();
                };
                status.untracked += 1;
                list(&mut status.files.untracked, path, None, b'?');
            }
            [b'!', b' ', ..] | [] => (),
            _ => return invalid(),
        }
    }
    if status.detached {
        status.branch = oid;
    }
    if status.branch.is_empty() {
        return invalid();
    }
    if status.upstream.is_none() {
        status.ahead = None;
        status.behind = None;
    }
    Report::Repository(Box::new(status))
}

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn contain(child: &Child) -> windows::core::Result<OwnedHandle> {
    // The child was created suspended, so that it cannot start others outside the job.
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )?;
        AssignProcessToJobObject(raw(&job), raw(child))?;
        if ResumeThread(raw(&child.main_thread_handle())) == u32::MAX {
            return Err(windows::core::Error::from_thread());
        }
        Ok(job)
    }
}

fn drain(mut reader: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    io::copy(&mut reader, &mut io::sink())?;
    Ok(data)
}

pub(crate) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub incomplete: bool,
    pub timed_out: bool,
}

pub(crate) fn run(command: &mut Command, deadline: Instant) -> io::Result<Output> {
    let started = Instant::now();
    let mut child = command
        .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED).0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let job = match contain(&child) {
        Ok(job) => job,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(e));
        }
    };
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let stdout = thread::Builder::new().spawn(move || drain(out, MAX_OUTPUT))?;
    let stderr = thread::Builder::new().spawn(move || drain(err, 16384))?;
    let mut expired = false;
    let waited = loop {
        match child.try_wait() {
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                expired = true;
                break Ok(());
            }
            result => break result.map(|_| ()),
        }
    };
    // Close the entire tree before joining. A helper can inherit either pipe.
    drop(job);
    let status = child.wait()?;
    let interrupted = |_| io::Error::other(Text::GitOutputInterrupted.get());
    let stdout = stdout.join().map_err(interrupted)??;
    let stderr = stderr.join().map_err(interrupted)??;
    waited?;
    Ok(Output {
        incomplete: stdout.len() > MAX_OUTPUT,
        timed_out: expired
            || Instant::now() >= deadline
            || matches!(status.code(), Some(124 | 137))
            || (command.get_program() == "wsl.exe"
                && killed_near_deadline(status.code(), started, deadline, Instant::now())),
        status,
        stdout,
        stderr: String::from_utf8_lossy(&stderr).trim().into(),
    })
}

// wsl.exe can report SIGKILL as 9 rather than 128 + 9. The VM clock
// sometimes runs ahead of Windows. Don't mask an early process failure.
fn killed_near_deadline(
    code: Option<i32>,
    start: Instant,
    deadline: Instant,
    now: Instant,
) -> bool {
    code == Some(9)
        && deadline.saturating_duration_since(now) <= deadline.saturating_duration_since(start) / 10
}

pub(crate) fn wsl(distro: &str, directory: &str, duration: Duration) -> Command {
    let mut command = Command::new("wsl.exe");
    // WSL processes are outside the Windows job. GNU timeout owns a Linux
    // process group so that a blocked helper dies along with its parent.
    command.args([
        "-d",
        distro,
        "--cd",
        directory,
        "--exec",
        "timeout",
        "-s",
        "KILL",
        &format!("{:.3}s", duration.as_secs_f64() + 1.0),
    ]);
    command
}

fn remaining(deadline: Instant) -> Result<Duration, Report> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(timeout());
    }
    Ok(remaining)
}

fn unsuccessful(output: Output) -> Report {
    if output.stderr.is_empty() {
        failed(format!("Git: {}", output.status))
    } else {
        failed(output.stderr)
    }
}

// Starts a command only if the current folder is still this root and not the target of a link.
// The dot keeps a line feed at the end of a name, which $() would remove.
const AT_ROOT: &str = r#"
[ "$(pwd -P; echo .)" = "$1
." ] || exit 0
shift
exec "$@"
"#;

fn git_status(
    files: &LocalFiles,
    environment: &Environment,
    root: &str,
    deadline: Instant,
) -> Result<Vec<u8>, Report> {
    let remaining = remaining(deadline)?;
    let held;
    // A removed worktree may now be an ordinary directory in another repository.
    let mut command = match environment {
        Environment::Windows => {
            held = hold(files, root).map_err(failed)?;
            if held.is_none() {
                return Err(no_repository());
            }
            let mut command = Command::new("git.exe");
            if let Some(parent) = Path::new(root).parent() {
                command.env("GIT_CEILING_DIRECTORIES", parent);
            }
            command.args(["-C", root]);
            command
        }
        Environment::Wsl(distro) => {
            let mut command = wsl(distro, root, remaining);
            command.args([
                "env",
                "LC_ALL=C",
                "GIT_OPTIONAL_LOCKS=0",
                "GIT_TERMINAL_PROMPT=0",
                "GIT_NO_LAZY_FETCH=1",
            ]);
            if let Some((parent, _)) = root.trim_end_matches('/').rsplit_once('/') {
                let parent = if parent.is_empty() { "/" } else { parent };
                command.arg(format!("GIT_CEILING_DIRECTORIES={parent}"));
            }
            command.args(["sh", "-c", AT_ROOT, "sh", root, "git"]);
            command
        }
    };
    // The list of folders where the search ends cannot hold a name with its separator.
    let separator = match environment {
        Environment::Windows => ';',
        Environment::Wsl(_) => ':',
    };
    if root.contains(separator) {
        command.arg("--git-dir=.git");
    }
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "safe.bareRepository=explicit"])
        .args(["status", "--porcelain=v2", "--branch", "-z"])
        .args(["--ahead-behind", "--untracked-files=normal"])
        // Git would otherwise run in each submodule, which the user has not approved.
        .arg("--ignore-submodules=dirty");
    let output = run(&mut command, deadline).map_err(|e| failed(format!("Git: {e}")))?;
    if output.timed_out {
        Err(timeout())
    } else if !output.status.success() {
        if output.stderr.contains(git_text::NOT_A_REPOSITORY)
            || output.stderr.contains(git_text::BARE_REPOSITORY)
            || output.stderr.contains(git_text::WORK_TREE_REQUIRED)
        {
            Err(no_repository())
        } else {
            Err(unsuccessful(output))
        }
    } else if output.incomplete {
        Err(failed(Text::GitOutputTooLarge.get()))
    } else if output.stdout.is_empty() {
        // Git always names the branch: it was not started.
        Err(no_repository())
    } else {
        Ok(output.stdout)
    }
}

type Key = (Environment, String);
type Waiters = Vec<mpsc::Sender<Dispatch>>;

enum Dispatch {
    Run(Waiters),
    Done(Report),
}

/// A folder without links in its path, and the root of the repository around it.
#[derive(Debug, PartialEq)]
pub struct Place {
    pub directory: String,
    pub root: Option<String>,
}

// The spelling on the disk. Windows can keep two folders apart by case alone.
fn real_name(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0; 32768];
    let handle = HANDLE(file.as_raw_handle());
    let length = unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, Default::default()) };
    let name = buffer.get(..length as usize).filter(|s| !s.is_empty());
    let name = OsString::from_wide(name.ok_or_else(io::Error::last_os_error)?);
    let name = name.to_str().and_then(|s| s.strip_prefix(r"\\?\"));
    let name = name.ok_or(io::ErrorKind::InvalidData)?;
    Ok(match name.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None => name.into(),
    })
}

fn resolve(files: &LocalFiles, path: &str) -> io::Result<(File, PathBuf)> {
    let (file, path) = files.checked_open(&files.normalize(path)?, false, true)?;
    // Some drives in memory cannot tell the name. The same spelling is still the same folder.
    let name = real_name(&file).unwrap_or(path);
    Ok((file, name))
}

// Opens the root so that neither it nor a folder above it can be replaced while the file is
// open. Returns nothing if another folder has taken its place.
fn hold(files: &LocalFiles, root: &str) -> io::Result<Option<File>> {
    let unchanged = || Ok::<_, io::Error>(resolve(files, root)?.1 == Path::new(root));
    // The first look keeps the open below from following a link to a server.
    if !unchanged()? {
        return Ok(None);
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(root)?;
    Ok(unchanged()?.then_some(file))
}

// A link named .git counts without a look at its target, which can be on a server.
// Git skips a .git folder without HEAD, so the search goes on above it.
fn is_root(directory: &Path) -> io::Result<bool> {
    let entry = |path: &Path| match path.symlink_metadata() {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let git = directory.join(".git");
    Ok(match entry(&git)? {
        Some(meta)
            if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 =>
        {
            entry(&git.join("HEAD"))?.is_some()
        }
        found => found.is_some(),
    })
}

// The same search inside a distribution. Prints the folder and the root, if there is one.
// A name from terminal text must not make an automounter contact a server, so the search stops
// below a mount point that still waits for its first use. A share that is mounted already is a
// later row of the mount table ($2) and stays usable. The table writes a space in a name as \040.
const FIND_ROOT: &str = r#"
unset m t
while read -r a b c e mount rest; do
    case $mount in *\\*) mount=$(printf '%b' "$(printf '%s' "$mount" | sed 's/\\\([0-7][0-7][0-7]\)/\\0\1/g')") ;; esac
    case $1/ in "${mount%/}"/*) ;; *) continue ;; esac
    [ ${#mount} -lt ${#m} ] && continue
    m=$mount
    t=${rest#* - }
    t=${t%% *}
done < "$2"
[ "$t" = autofs ] && exit 77
cd -- "$1" && d=$(pwd -P && echo .) || exit 1
d=${d%??}
r=${d%/}
until [ -L "$r/.git" ] || [ -f "$r/.git" ] || [ -L "$r/.git/HEAD" ] || [ -e "$r/.git/HEAD" ]; do
    [ "$r" ] || { printf '%s\0' "$d"; exit; }
    r=${r%/*}
done
printf '%s\0' "$d" "${r:-/}"
"#;

const AUTOMOUNT: i32 = 77;
const MOUNTS: &str = "/proc/self/mountinfo";

// FIND_ROOT compares the name with mount points, so "/./" and "//" must not hide one.
fn plain_linux(dir: &str) -> String {
    let parts = dir.split('/').filter(|part| !matches!(*part, "" | "."));
    let plain = parts.fold(String::new(), |path, part| path + "/" + part);
    if plain.is_empty() { "/".into() } else { plain }
}

pub struct Service {
    files: LocalFiles,
    folders: Arc<Store>,
    active: Mutex<HashMap<Key, Waiters>>,
}

fn directory(files: &LocalFiles, env: &Environment, path: &str) -> Result<String, Report> {
    match env {
        Environment::Windows => {
            // Trust in a folder does not extend to the target of a link that replaced it.
            let (_, name) = resolve(files, path).map_err(failed)?;
            Ok(name.to_string_lossy().into())
        }
        Environment::Wsl(distro) if files.wsl_directory(distro, path) => Ok(path.into()),
        Environment::Wsl(_) => Err(failed(Text::InvalidWslPath.get())),
    }
}

impl Service {
    pub fn new(files: LocalFiles, folders: Arc<Store>) -> Self {
        Self {
            files,
            folders,
            active: Mutex::default(),
        }
    }

    /// Finds the repository around a folder without starting Git.
    pub fn locate(&self, env: &Environment, dir: &str, deadline: Instant) -> Result<Place, Report> {
        match env {
            Environment::Windows => self.locate_windows(dir).map_err(failed),
            Environment::Wsl(distro) => self.locate_wsl(distro, dir, deadline),
        }
    }

    fn locate_windows(&self, dir: &str) -> io::Result<Place> {
        let (file, directory) = resolve(&self.files, dir)?;
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let mut root = None;
        for parent in directory.ancestors() {
            if is_root(parent)? {
                root = Some(text(parent));
                break;
            }
        }
        Ok(Place {
            directory: text(&directory),
            root,
        })
    }

    fn locate_wsl(&self, distro: &str, dir: &str, deadline: Instant) -> Result<Place, Report> {
        let invalid = || failed(Text::InvalidWslPath.get());
        if !self.files.wsl_directory(distro, dir) {
            return Err(invalid());
        }
        let mut command = wsl(distro, "/", remaining(deadline)?);
        let dir = plain_linux(dir);
        command.args(["env", "LC_ALL=C", "sh", "-c", FIND_ROOT, "sh", &dir, MOUNTS]);
        let output = run(&mut command, deadline).map_err(failed)?;
        if output.timed_out {
            return Err(timeout());
        }
        if output.status.code() == Some(AUTOMOUNT) {
            return Err(invalid());
        }
        if !output.status.success() {
            return Err(unsuccessful(output));
        }
        let mut found = std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|s| s.strip_suffix('\0'))
            .ok_or_else(invalid)?
            .split('\0')
            .map(str::to_owned);
        let place = Place {
            directory: found.next().unwrap(),
            root: found.next(),
        };
        if std::iter::once(&place.directory)
            .chain(&place.root)
            .any(|path| !self.files.wsl_directory(distro, path))
        {
            return Err(invalid());
        }
        Ok(place)
    }

    /// Runs Git at this root, but only if the user trusts exactly this folder.
    pub fn status(&self, env: &Environment, root: &str, deadline: Instant) -> Report {
        let root = match directory(&self.files, env, root) {
            Ok(root) => root,
            Err(report) => return report,
        };
        self.coalesce((env.clone(), root.clone()), |first| {
            let deadline = if first {
                deadline
            } else {
                Instant::now() + LIMIT
            };
            // The user can withdraw the trust while a request waits.
            if self.folders.decision(env, &root) != Some(true) {
                return Report::Untrusted { root: root.clone() };
            }
            let mut report = match git_status(&self.files, env, &root, deadline) {
                Ok(bytes) => parse(root.clone(), &bytes),
                Err(report) => report,
            };
            // The user can still withdraw trust when the first status fails.
            if let Report::Failed { trusted_root, .. } | Report::Timeout { trusted_root, .. } =
                &mut report
            {
                *trusted_root = Some(root.clone());
            }
            report
        })
    }

    fn coalesce(&self, key: Key, query: impl Fn(bool) -> Report) -> Report {
        let mut active = self.active.lock().unwrap();
        let (first, waiting) = match active.entry(key.clone()) {
            Entry::Occupied(mut entry) => {
                let (tx, rx) = mpsc::channel();
                entry.get_mut().push(tx);
                drop(active);
                match rx.recv() {
                    Ok(Dispatch::Done(report)) => return report,
                    Ok(Dispatch::Run(batch)) => (false, batch),
                    Err(_) => return failed(Text::GitInterrupted.get()),
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(vec![]);
                drop(active);
                (true, vec![])
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| query(first)));
        let mut active = self.active.lock().unwrap();
        let mut next = active.remove(&key).unwrap();
        let report = match result {
            Ok(report) => report,
            Err(panic) => {
                drop(active);
                std::panic::resume_unwind(panic);
            }
        };
        // A waiting caller runs the next batch. The original caller can
        // return immediately even if requests keep arriving indefinitely.
        if !matches!(report, Report::Timeout { .. })
            && let Some(owner) = next.pop()
        {
            if owner.send(Dispatch::Run(next)).is_ok() {
                active.insert(key, vec![]);
            }
        } else {
            for tx in next {
                let _ = tx.send(Dispatch::Done(report.clone()));
            }
        }
        drop(active);
        for tx in waiting {
            let _ = tx.send(Dispatch::Done(report.clone()));
        }
        report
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
    "/tests/fixtures/unit-git.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folders::Decision;

    #[test]
    fn timeout_serializes_the_limit_in_seconds() {
        assert_eq!(
            serde_json::to_value(timeout()).unwrap(),
            serde_json::json!({ "kind": "timeout", "seconds": LIMIT.as_secs() })
        );
    }

    fn parsed(records: &[&[u8]]) -> Report {
        let head = b"# branch.head main".as_slice();
        let mut bytes = [&[head], records].concat().join(&0);
        bytes.push(0);
        parse("root".into(), &bytes)
    }

    fn change(path: &str, from: Option<&str>, state: char) -> Change {
        Change {
            path: path.into(),
            from: from.map(Into::into),
            state,
        }
    }

    #[test]
    fn renamed_paths_are_opaque_and_missing_upstream_has_no_counts() {
        let Report::Repository(s) = parsed(&[
            b"# branch.upstream origin/main",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/unit-git/renamed_record.bin"
            )),
            b"? old",
            b"2 .C N... 100644 100644 100644 1a 1a C75 copy",
            b"1 .M N... 0 0 0 1a 1a x",
            b"1 MD N... 100644 100644 000000 1a 2b a\nb ",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/unit-git/record_with_invalid_utf8.bin"
            )),
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/unit-git/conflicted_record.bin"
            )),
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/unit-git/untracked_directory_record.bin"
            )),
        ]) else {
            panic!()
        };
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (None, None));
        assert_eq!(
            (s.staged, s.unstaged, s.conflicted, s.untracked),
            (3, 3, 1, 1)
        );
        assert_eq!(
            s.files,
            Files {
                conflicted: vec![change(STRINGS.get("conflicting_name"), None, 'U')],
                staged: vec![
                    change(STRINGS.get("renamed_destination"), Some("? old"), 'R'),
                    change("a\nb ", None, 'M'),
                    change(STRINGS.get("name_with_replacement_character"), None, 'A'),
                ],
                unstaged: vec![
                    change(STRINGS.get("renamed_destination"), None, 'M'),
                    change("copy", Some("1 .M N... 0 0 0 1a 1a x"), 'C'),
                    change("a\nb ", None, 'D'),
                ],
                untracked: vec![change(STRINGS.get("untracked_directory"), None, '?')],
            }
        );
        assert_eq!(
            serde_json::to_value(&s.files.staged[..2]).unwrap(),
            serde_json::json!([
                { "path": STRINGS.get("renamed_destination"), "from": "? old", "state": "R" },
                { "path": "a\nb ", "state": "M" },
            ])
        );
    }

    #[test]
    fn a_long_list_is_cut_while_the_number_stays_complete() {
        let names: Vec<_> = (0..1234).map(|i| format!("? {i}").into_bytes()).collect();
        let records: Vec<_> = names.iter().map(Vec::as_slice).collect();
        let Report::Repository(s) = parsed(&records) else {
            panic!()
        };
        assert_eq!((s.untracked, s.files.untracked.len()), (1234, 500));
        assert_eq!(s.files.untracked[499], change("499", None, '?'));
    }

    #[test]
    fn a_record_without_its_path_is_refused() {
        for records in [
            &[b"1 .M N... 100644 100644 100644 1a 1a".as_slice()][..],
            &[b"1 .M N... 100644 100644 100644 1a 1a "],
            &[b"2 R. N... 100644 100644 100644 1a 1a R100", b"old"],
            &[b"2 R. N... 100644 100644 100644 1a 1a R100 new"],
            &[b"u UU N... 100644 100644 100644 100644 1a 2b 3c"],
            &[b"? "],
        ] {
            let report = parsed(records);
            assert_eq!(report, failed(Text::GitInvalidOutput.get()), "{records:?}");
        }
    }

    #[test]
    fn a_fast_wsl_clock_can_end_timeout_with_signal_nine() {
        let start = Instant::now();
        let deadline = start + LIMIT;
        assert!(killed_near_deadline(
            Some(9),
            start,
            deadline,
            deadline - Duration::from_millis(300)
        ));
        assert!(!killed_near_deadline(Some(9), start, deadline, start));
        assert!(!killed_near_deadline(Some(1), start, deadline, deadline));
    }

    #[test]
    fn linux_timeout_leaves_the_windows_deadline_first() {
        let command = wsl("D", "/home/u/a:b", LIMIT);
        assert_eq!(command.get_args().last().unwrap(), "16.000s");
    }

    fn service() -> Service {
        let folders = Store::load(Path::new("target"));
        Service::new(LocalFiles::new(vec![]), Arc::new(folders))
    }

    #[test]
    fn interrupted_query_releases_worktree() {
        let service = service();
        let key = (Environment::Windows, "work".into());
        assert!(std::panic::catch_unwind(|| service.coalesce(key.clone(), |_| panic!())).is_err());
        assert!(service.active.lock().unwrap().is_empty());
        assert_eq!(service.coalesce(key, |_| failed("next")), failed("next"));
    }

    // Asks for the state of a trusted root while the same root is busy, and lets something
    // happen before the request gets its turn.
    fn after_waiting(service: &Service, root: &str, happens: impl FnOnce() + Send) -> Report {
        let key = (Environment::Windows, root.to_owned());
        let happens = Mutex::new(Some(happens));
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| {
                service.coalesce(key.clone(), |_| {
                    tx.send(()).unwrap();
                    let end = Instant::now() + Duration::from_secs(5);
                    while service.active.lock().unwrap()[&key].is_empty() {
                        assert!(Instant::now() < end);
                        thread::yield_now();
                    }
                    happens.lock().unwrap().take().unwrap()();
                    failed("first")
                })
            });
            rx.recv().unwrap();
            service.status(&Environment::Windows, root, Instant::now() + LIMIT)
        })
    }

    #[test]
    fn a_name_cannot_hide_a_mount_point_from_the_root_search() {
        assert_eq!(plain_linux("/./net//host/./repo/"), "/net/host/repo");
        assert_eq!(plain_linux("/home/user"), "/home/user");
        assert_eq!(plain_linux("/"), "/");
    }

    #[test]
    fn wsl_root_search_stops_below_an_automount_that_waits_for_its_first_use() {
        let distro = crate::shell::default_distribution().unwrap();
        let sh = |script: &str, arguments: &[&str]| {
            let mut command = wsl(&distro, "/", LIMIT);
            command.args(["env", "LC_ALL=C", "sh", "-c", script, "sh"]);
            command.args(arguments);
            run(&mut command, Instant::now() + LIMIT).unwrap()
        };
        // The first table holds an automount that nothing has used yet, the second the share on it.
        let made = sh(
            r#"
            set -e
            t=$(cd "$(mktemp -d)" && pwd -P)
            mkdir -p "$t/net/host/repo/.git"
            : > "$t/net/host/repo/.git/HEAD"
            printf '%s\n' "1 0 0:1 / / rw - ext4 /dev/root rw" "2 1 0:2 / $t/net rw - autofs /etc/auto.net rw" > "$t/waiting"
            cat "$t/waiting" > "$t/mounted"
            printf '%s\n' "3 2 0:3 / $t/net/host rw shared:1 - nfs4 host:/ rw" >> "$t/mounted"
            mkdir -p "$t/auto net/repo/.git"
            : > "$t/auto net/repo/.git/HEAD"
            printf '%s\n' "1 0 0:1 / / rw - ext4 /dev/root rw" "4 1 0:4 / $t/auto\\040net rw - autofs /etc/auto.net rw" > "$t/spaced"
            cat "$t/spaced" > "$t/direct"
            printf '%s\n' "5 4 0:5 / $t/auto\\040net rw - nfs4 host:/ rw" >> "$t/direct"
            printf '%s' "$t"
            "#,
            &[],
        );
        assert!(made.status.success());
        let tmp = String::from_utf8(made.stdout).unwrap();
        let repo = format!("{tmp}/net/host/repo");
        let find = |table: &str| sh(FIND_ROOT, &[&repo, &format!("{tmp}/{table}")]);
        assert_eq!(find("waiting").status.code(), Some(AUTOMOUNT));
        let found = find("mounted");
        assert!(found.status.success());
        assert_eq!(found.stdout, format!("{repo}\0{repo}\0").into_bytes());
        // A mount point with a space, and the share that is mounted on the automount itself.
        let spaced = format!("{tmp}/auto net/repo");
        let find = |table: &str| sh(FIND_ROOT, &[&spaced, &format!("{tmp}/{table}")]);
        assert_eq!(find("spaced").status.code(), Some(AUTOMOUNT));
        assert!(find("direct").status.success());
        // Without a readable table the search works as before.
        assert!(find("missing").status.success());
        assert!(sh(r#"rm -rf -- "$1""#, &[&tmp]).status.success());
    }

    #[test]
    fn a_root_cannot_be_replaced_while_git_reads_it() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(tmp.path());
        let [root, other, moved] = ["root", "other", "moved"].map(|name| base.join(name));
        for path in [&root, &other] {
            let mut git = Command::new("git.exe");
            git.args(["init", "-b", "main"]).arg(path);
            assert!(git.output().unwrap().status.success());
        }
        let files = LocalFiles::new(vec![]);
        let text = root.to_str().unwrap();
        let held = hold(&files, text).unwrap();
        assert!(held.is_some());
        std::fs::rename(&root, &moved).unwrap_err();
        std::fs::rename(&base, base.with_extension("moved")).unwrap_err();
        drop(held);

        let folders = Arc::new(Store::load(tmp.path()));
        folders
            .decide(Decision {
                environment: Environment::Windows,
                path: text.into(),
                trusted: true,
            })
            .unwrap();
        let service = Service::new(files, folders);
        let report = after_waiting(&service, text, || {});
        assert!(matches!(report, Report::Repository(_)), "{report:?}");
        let report = after_waiting(&service, text, || {
            std::fs::rename(&root, &moved).unwrap();
            let mut link = Command::new("cmd.exe");
            link.args(["/d", "/c", "mklink", "/j"])
                .args([&root, &other]);
            assert!(link.output().unwrap().status.success());
        });
        assert_eq!(report, no_repository());
    }

    #[test]
    fn a_waiting_request_starts_no_git_once_the_trust_is_withdrawn() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let root = std::env::current_dir().unwrap().join(tmp.path());
        let root = root.to_str().unwrap();
        let folders = Arc::new(Store::load(tmp.path()));
        let trust = |trusted| {
            let decision = Decision {
                environment: Environment::Windows,
                path: root.into(),
                trusted,
            };
            folders.decide(decision).unwrap();
        };
        let service = Service::new(LocalFiles::new(vec![]), folders.clone());
        let status = || service.status(&Environment::Windows, root, Instant::now() + LIMIT);
        trust(true);
        // Only Git itself reports this for a root that is trusted.
        assert_eq!(status(), no_repository());
        let report = after_waiting(&service, root, || trust(false));
        assert_eq!(report, Report::Untrusted { root: root.into() });
    }

    #[test]
    fn concurrent_requests_share_one_following_run() {
        let service = service();
        let key = (Environment::Windows, "work".into());
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let owner = scope.spawn(|| {
                service.coalesce(key.clone(), |first| {
                    if first {
                        tx.send(()).unwrap();
                        let end = Instant::now() + Duration::from_secs(5);
                        while service.active.lock().unwrap()[&key].len() < 3 {
                            assert!(Instant::now() < end);
                            thread::yield_now();
                        }
                        failed("first")
                    } else {
                        failed("next")
                    }
                })
            });
            rx.recv().unwrap();
            for _ in 0..3 {
                scope.spawn(|| {
                    assert_eq!(
                        service.coalesce(key.clone(), |first| {
                            assert!(!first);
                            failed("next")
                        }),
                        failed("next")
                    )
                });
            }
            assert_eq!(owner.join().unwrap(), failed("first"));
        });
    }
}
