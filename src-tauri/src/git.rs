use crate::language::Text;
use crate::paths::{Environment, LocalFiles};
use serde::Serialize;
use std::{
    collections::{HashMap, hash_map::Entry},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{JobObjects::*, Threading::*},
};

const LIMIT: Duration = Duration::from_secs(15);
const MAX_OUTPUT: usize = 32 * 1024 * 1024;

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
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Report {
    Repository(Box<Status>),
    NoRepository { reason: String },
    Failed { reason: String },
    Timeout { reason: String },
}

fn failed(reason: impl ToString) -> Report {
    Report::Failed {
        reason: reason.to_string(),
    }
}

fn timeout() -> Report {
    Report::Timeout {
        reason: Text::GitTimeout.get().into(),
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
                status.staged += usize::from(*x != b'.');
                status.unstaged += usize::from(*y != b'.');
                // In -z mode the original name of a rename is a separate record.
                if *kind == b'2' && records.next().is_none_or(<[u8]>::is_empty) {
                    return invalid();
                }
            }
            [b'u', b' ', ..] => status.conflicted += 1,
            [b'?', b' ', ..] => status.untracked += 1,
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

fn git(
    environment: &Environment,
    directory: &str,
    args: &[&str],
    deadline: Instant,
) -> Result<Vec<u8>, Report> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(timeout());
    }
    // A removed worktree may now be an ordinary directory in another repository.
    let status = args.first() == Some(&"status");
    let mut command = match environment {
        Environment::Windows => {
            let mut command = Command::new("git.exe");
            if status && let Some(parent) = std::path::Path::new(directory).parent() {
                command.env("GIT_CEILING_DIRECTORIES", parent);
            }
            command.args(["-C", directory]);
            command
        }
        Environment::Wsl(distro) => {
            let mut command = wsl(distro, directory, remaining);
            command.args([
                "env",
                "LC_ALL=C",
                "GIT_OPTIONAL_LOCKS=0",
                "GIT_TERMINAL_PROMPT=0",
                "GIT_NO_LAZY_FETCH=1",
            ]);
            if status && let Some((parent, _)) = directory.trim_end_matches('/').rsplit_once('/') {
                let parent = if parent.is_empty() { "/" } else { parent };
                command.arg(format!("GIT_CEILING_DIRECTORIES={parent}"));
            }
            command.arg("git");
            command
        }
    };
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "safe.bareRepository=explicit"])
        .args(args);
    let output = run(&mut command, deadline).map_err(|e| failed(format!("Git: {e}")))?;
    if output.timed_out {
        Err(timeout())
    } else if !output.status.success() {
        if output.stderr.contains("not a git repository")
            || output.stderr.contains("cannot use bare repository")
            || output.stderr.contains("must be run in a work tree")
        {
            Err(Report::NoRepository {
                reason: Text::GitOutsideWorktree.get().into(),
            })
        } else if output.stderr.is_empty() {
            Err(failed(format!("Git: {}", output.status)))
        } else {
            Err(failed(output.stderr))
        }
    } else if output.incomplete {
        Err(failed(Text::GitOutputTooLarge.get()))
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

pub struct Service {
    files: LocalFiles,
    active: Mutex<HashMap<Key, Waiters>>,
}

fn directory(files: &LocalFiles, env: &Environment, path: &str) -> Result<String, Report> {
    match env {
        Environment::Windows => {
            let path = files.normalize(path).map_err(failed)?;
            files.open(&path, false, true).map_err(failed)?;
            Ok(path.to_string_lossy().into())
        }
        Environment::Wsl(distro) if files.wsl_directory(distro, path) => Ok(path.into()),
        Environment::Wsl(_) => Err(failed(Text::InvalidWslPath.get())),
    }
}

impl Service {
    pub fn new(files: LocalFiles) -> Self {
        Self {
            files,
            active: Mutex::default(),
        }
    }

    pub fn query(&self, env: &Environment, dir: &str) -> Report {
        let deadline = Instant::now() + LIMIT;
        match self.discover(env, dir, deadline) {
            Ok(root) => self.submit(env, &root, deadline),
            Err(report) => report,
        }
    }

    pub(crate) fn discover(
        &self,
        env: &Environment,
        dir: &str,
        deadline: Instant,
    ) -> Result<String, Report> {
        directory(&self.files, env, dir)
            .and_then(|dir| git(env, &dir, &["rev-parse", "--show-toplevel"], deadline))
            .and_then(|bytes| String::from_utf8(bytes).map_err(failed))
            .map(|root| root.trim_end_matches(['\r', '\n']).to_owned())
    }

    // Once the caller knows the worktree, refresh needs only one invocation.
    pub fn refresh(&self, env: &Environment, root: &str) -> Report {
        self.submit(env, root, Instant::now() + LIMIT)
    }

    fn submit(&self, env: &Environment, root: &str, deadline: Instant) -> Report {
        let root = match directory(&self.files, env, root) {
            Ok(root) => root,
            Err(report) => return report,
        };
        let key = (
            env.clone(),
            if matches!(env, Environment::Windows) {
                root.to_lowercase()
            } else {
                root.clone()
            },
        );
        self.coalesce(key, |first| {
            let deadline = if first {
                deadline
            } else {
                Instant::now() + LIMIT
            };
            match git(
                env,
                &root,
                &[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "-z",
                    "--ahead-behind",
                    "--untracked-files=normal",
                ],
                deadline,
            ) {
                Ok(bytes) => parse(root.clone(), &bytes),
                Err(report) => report,
            }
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
mod tests {
    use super::*;

    #[test]
    fn renamed_paths_are_opaque_and_missing_upstream_has_no_counts() {
        let Report::Repository(s) = parse("root".into(),
            b"# branch.head main\0# branch.upstream origin/main\x002 RM x\0? old\x001 .M x\0u UU x\0? new\0") else {panic!()};
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (None, None));
        assert_eq!(
            (s.staged, s.unstaged, s.conflicted, s.untracked),
            (1, 2, 1, 1)
        );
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

    #[test]
    fn interrupted_query_releases_worktree() {
        let service = Service::new(LocalFiles::new(vec![]));
        let key = (Environment::Windows, "work".into());
        assert!(std::panic::catch_unwind(|| service.coalesce(key.clone(), |_| panic!())).is_err());
        assert!(service.active.lock().unwrap().is_empty());
        assert_eq!(service.coalesce(key, |_| failed("next")), failed("next"));
    }

    #[test]
    fn concurrent_requests_share_one_following_run() {
        let service = Service::new(LocalFiles::new(vec![]));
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
