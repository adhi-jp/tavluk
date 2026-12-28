//! Git gets the trusted checkout's object database only. Its config, refs,
//! grafts, index and worktree cannot supply commands, replacement objects,
//! paths, remotes or a promisor. Even the format probe runs in this private
//! repository and reads a single setting with includes explicitly disabled.
use super::{CommitReport as Error, Environment, Report, Service, hold, local::Local, run, wsl};
use std::{
    fs::{self, File},
    process::Command,
    time::Instant,
};
use tempfile::TempDir;

pub(super) struct Reader<'a> {
    pub root: String,
    service: &'a Service,
    env: &'a Environment,
    deadline: Instant,
    local: Local<'a>,
    common: String,
    _held: Option<File>,
    metadata: TempDir,
    git_dir: String,
}

fn trusted(service: &Service, env: &Environment, root: &str) -> Result<(), Error> {
    if service.folders.decision(env, root) == Some(true) {
        Ok(())
    } else {
        Err(Error::Untrusted)
    }
}

// Ubuntu ships the GIT_NO_LAZY_FETCH backport without --no-lazy-fetch.
// Require that switch in the installed executable. The private repository
// has no remotes and all transports are forbidden independently of this flag.
// GNU timeout bounds this check and the no-follow walk as well as Git itself.
const WSL_READ: &str = r#"
cd -P -- "$1" && [ "$(pwd -P; echo .)" = "$1
." ] || exit 78
grep -aq GIT_NO_LAZY_FETCH /usr/bin/git || exit 78
bad=$(find -P "$2/objects" -xdev ! -type f ! -type d -print -quit) || exit 78
[ -z "$bad" ] && [ ! -e "$2/objects/info/alternates" ] || exit 78
shift 2
exec /usr/bin/git "$@"
"#;

fn clean(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    command.env_remove("WSLENV");
}

impl<'a> Reader<'a> {
    pub fn open(
        service: &'a Service,
        env: &'a Environment,
        dir: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        deadline: Instant,
    ) -> Result<Self, Error> {
        let local = Local::new(service, env, dir, hostname, deadline)?;
        local.directory(dir)?;
        let root = service
            .locate(env, dir, deadline)
            .map_err(|e| match e {
                Report::Timeout { .. } => Error::Timeout,
                _ => Error::Unsupported,
            })?
            .root
            .ok_or(Error::NoRepository)?;
        if known_root.is_some_and(|known| known != root) {
            return Err(Error::NoRepository);
        }
        trusted(service, env, &root)?;
        let held = match env {
            Environment::Windows => Some(
                hold(&service.files, &root)
                    .map_err(|_| Error::Unsupported)?
                    .ok_or(Error::NoRepository)?,
            ),
            Environment::Wsl(_) => None,
        };
        let common = local.common(&root)?;
        let metadata = tempfile::Builder::new()
            .prefix("tavluk-git-")
            .tempdir_in(local.temporary()?)
            .map_err(|_| Error::Failed)?;
        let path = metadata.path();
        fs::create_dir(path.join("refs")).map_err(|_| Error::Failed)?;
        fs::write(path.join("HEAD"), b"ref: refs/heads/main\n").map_err(|_| Error::Failed)?;
        fs::write(path.join("config"), b"[core]\n bare = true\n").map_err(|_| Error::Failed)?;
        let git_dir = match env {
            Environment::Windows => path.to_str().ok_or(Error::Unsupported)?.replace('\\', "/"),
            Environment::Wsl(_) => format!(
                "/tmp/{}",
                path.file_name()
                    .and_then(|s| s.to_str())
                    .ok_or(Error::Unsupported)?
            ),
        };
        Ok(Self {
            root,
            service,
            env,
            deadline,
            local,
            common,
            _held: held,
            metadata,
            git_dir,
        })
    }

    pub fn trusted(&self) -> Result<(), Error> {
        trusted(self.service, self.env, &self.root)
    }

    pub fn configure(&mut self) -> Result<usize, Error> {
        let format = self.git(&[
            "config",
            "--no-includes",
            &format!("--file={}/config", self.common),
            "--default=sha1",
            "--get",
            "extensions.objectformat",
        ])?;
        match format.as_slice() {
            b"sha1\n" => Ok(40),
            b"sha256\n" => {
                fs::write(
                    self.metadata.path().join("config"),
                    b"[core]\n bare = true\n repositoryformatversion = 1\n[extensions]\n objectformat = sha256\n",
                ).map_err(|_| Error::Failed)?;
                Ok(64)
            }
            _ => Err(Error::Unsupported),
        }
    }

    pub fn git(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        self.trusted()?;
        if self.local.common(&self.root)? != self.common {
            return Err(Error::NoRepository);
        }
        self.local.check_store(&self.common, self.deadline)?;
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or(Error::Timeout)?;
        let objects = format!("{}/objects", self.common);
        let global = format!("{}/global", self.git_dir);
        let env = [
            ("GIT_OBJECT_DIRECTORY", objects.as_str()),
            ("GIT_CONFIG_GLOBAL", &global),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_ATTR_NOSYSTEM", "1"),
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("HOME", &self.git_dir),
            ("XDG_CONFIG_HOME", &self.git_dir),
            ("LC_ALL", "C"),
        ];
        let mut command = match self.env {
            Environment::Windows => {
                let mut command = Command::new("git.exe");
                clean(&mut command);
                command.envs(env).args([
                    "-C",
                    &self.root,
                    "--no-lazy-fetch",
                    "-c",
                    "core.longPaths=true",
                ]);
                command
            }
            Environment::Wsl(distro) => {
                let mut command = wsl(distro, "/", left);
                clean(&mut command);
                command.args(["/usr/bin/env", "-i", "PATH=/usr/bin:/bin"]);
                for (key, value) in env {
                    command.arg(format!("{key}={value}"));
                }
                command.args(["/bin/sh", "-c", WSL_READ, "sh", &self.root, &self.common]);
                command
            }
        };
        command
            .arg(format!("--git-dir={}", self.git_dir))
            .args([
                "--bare",
                "--no-pager",
                "--no-optional-locks",
                "--no-replace-objects",
            ])
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "safe.bareRepository=explicit",
            ])
            .args([
                "-c",
                "protocol.allow=never",
                "-c",
                "submodule.recurse=false",
            ])
            .args(args);
        self.trusted()?;
        let output = run(&mut command, self.deadline).map_err(|_| Error::Failed)?;
        self.trusted()?;
        if output.timed_out {
            Err(Error::Timeout)
        } else if output.incomplete {
            Err(Error::TooLarge)
        } else if matches!(output.status.code(), Some(78 | 129)) {
            Err(Error::Unsupported)
        } else if !output.status.success() {
            Err(Error::Unavailable)
        } else {
            Ok(output.stdout)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folders::{Decision, Store},
        paths::LocalFiles,
    };
    use std::sync::Arc;

    #[test]
    fn revoking_a_decision_between_git_calls_rejects_the_next_call_and_drops_the_view() {
        let data = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(data.path());
        let path = base.join("r");
        fs::create_dir_all(path.join(".git/objects")).unwrap();
        fs::write(path.join(".git/HEAD"), "ref: refs/heads/a\n").unwrap();
        fs::write(path.join(".git/config"), []).unwrap();
        let root = path.to_str().unwrap();
        let folders = Arc::new(Store::load(&base));
        let trust = |trusted| {
            folders
                .decide(Decision {
                    environment: Environment::Windows,
                    path: root.into(),
                    trusted,
                })
                .unwrap();
        };
        trust(true);
        let service = Service::new(LocalFiles::new(vec![]), folders.clone());
        let mut view = Reader::open(
            &service,
            &Environment::Windows,
            root,
            None,
            None,
            Instant::now() + crate::git::LIMIT,
        )
        .unwrap();
        assert_eq!(view.configure().unwrap(), 40);
        let private = view.metadata.path().to_owned();
        trust(false);
        assert!(matches!(
            view.git(&["rev-parse", "--show-object-format"]),
            Err(Error::Untrusted)
        ));
        drop(view);
        assert!(!private.exists());
    }
}
