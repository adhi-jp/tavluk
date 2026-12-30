//! Paths needed by repository previews, including the administration directory
//! shared by linked worktrees. None of these paths come from a commit.
use super::{
    CommitReport as Error, Environment, LocalFiles, Report, Service, hold, real_name, run, wsl,
};
use crate::paths::Context;
use std::{
    fs,
    io::{self, Read},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent.trim_end_matches('/'))
            .is_some_and(|tail| tail.starts_with('/'))
}

// A local-looking WSL path can be backed by a network filesystem, including
// an automount. Check mountinfo without stat-ing the reported name first.
struct Mount {
    at: String,
    local: bool,
    drive: bool,
}

fn mounts(files: &LocalFiles, data: &[u8]) -> Result<Vec<Mount>, Error> {
    let mut result = Vec::new();
    for row in std::str::from_utf8(data)
        .map_err(|_| Error::Unsupported)?
        .lines()
    {
        let (paths, fs) = row.split_once(" - ").ok_or(Error::Unsupported)?;
        let mut paths = paths.split_ascii_whitespace().skip(3);
        let root = paths.next().ok_or(Error::Unsupported)?;
        let at = paths
            .next()
            .ok_or(Error::Unsupported)?
            .replace(r"\040", " ")
            .replace(r"\134", r"\");
        let mut fs = fs.split_ascii_whitespace();
        let kind = fs.next();
        let drive = matches!(kind, Some("9p" | "drvfs"));
        let local = match kind {
            Some("ext4" | "ext3" | "xfs" | "btrfs" | "tmpfs" | "wslfs" | "lxfs") => root == "/",
            Some("9p" | "drvfs") if root == "/" => {
                let source = fs.next().unwrap_or_default();
                at.strip_prefix("/mnt/").is_some_and(|drive| {
                    let letter = drive.to_ascii_uppercase();
                    letter.len() == 1
                        && letter.as_bytes()[0].is_ascii_alphabetic()
                        && (source == format!(r"{letter}:\134") || source == format!(r"{letter}:\"))
                        && (files.local_drive)(letter.as_bytes()[0] as char)
                })
            }
            _ => false,
        };
        result.push(Mount { at, local, drive });
    }
    if !result.iter().any(|m| m.at == "/" && m.local) {
        return Err(Error::Unsupported);
    }
    Ok(result)
}

fn mount_safe(mounts: &[Mount], path: &str) -> bool {
    // LocalFiles maps /mnt/<drive> straight to Windows. Require exactly the
    // matching mount in this distribution, with no intervening mount below it.
    if let Some(tail) = path.strip_prefix("/mnt/") {
        let drive = tail.split('/').next().unwrap_or_default();
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            let prefix = format!("/mnt/{drive}");
            if !mounts.iter().any(|m| m.at == prefix && m.local && m.drive)
                || mounts
                    .iter()
                    .any(|m| m.at != prefix && under(&m.at, &prefix) && under(path, &m.at))
            {
                return false;
            }
        }
    }
    // Do not cross a mount *inside* repository metadata, even a bind mount.
    // Also check candidate .git entries above the directory before root discovery.
    !mounts.iter().any(|m| {
        (!m.local && under(path, &m.at))
            || m.at.match_indices("/.git").any(|(i, _)| {
                let (parent, tail) = m.at.split_at(i);
                (tail == "/.git" || tail.starts_with("/.git/")) && under(path, parent)
            })
    })
}

pub(super) struct Local<'a> {
    files: &'a LocalFiles,
    env: &'a Environment,
    mounts: Vec<Mount>,
}

impl<'a> Local<'a> {
    pub fn worktree(
        service: &'a Service,
        env: &'a Environment,
        dir: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        deadline: Instant,
    ) -> Result<(Self, String, Option<fs::File>), Error> {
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
        if service.folders.decision(env, &root) != Some(true) {
            return Err(Error::Untrusted);
        }
        let held = match env {
            Environment::Windows => Some(
                hold(&service.files, &root)
                    .map_err(|_| Error::Unsupported)?
                    .ok_or(Error::NoRepository)?,
            ),
            Environment::Wsl(_) => None,
        };
        Ok((local, root, held))
    }

    fn new(
        service: &'a Service,
        env: &'a Environment,
        dir: &str,
        hostname: Option<&str>,
        deadline: Instant,
    ) -> Result<Self, Error> {
        let files = &service.files;
        let host = hostname.filter(|h| !h.eq_ignore_ascii_case("localhost"));
        let mounts = match env {
            Environment::Windows if host.is_some() => return Err(Error::Unsupported),
            Environment::Windows => Vec::new(),
            Environment::Wsl(distro) => {
                if !files.wsl_directory(distro, dir) {
                    return Err(Error::Unsupported);
                }
                let left = deadline
                    .checked_duration_since(Instant::now())
                    .ok_or(Error::Timeout)?;
                let mut command = wsl(distro, "/", left);
                // A remote shell can report a path with the same spelling.
                // Compare the authority in memory, without trying to resolve it.
                command.env_remove("WSLENV").args([
                    "/bin/cat",
                    "/proc/sys/kernel/hostname",
                    "/proc/self/mountinfo",
                ]);
                let out = run(&mut command, deadline).map_err(|_| Error::Failed)?;
                if out.timed_out {
                    return Err(Error::Timeout);
                }
                if !out.status.success() || out.incomplete {
                    return Err(Error::Unsupported);
                }
                let mut parts = out.stdout.splitn(2, |&byte| byte == b'\n');
                let local = parts.next().ok_or(Error::Unsupported)?;
                if local.is_empty()
                    || host.is_some_and(|name| !local.eq_ignore_ascii_case(name.as_bytes()))
                {
                    return Err(Error::Unsupported);
                }
                mounts(files, parts.next().ok_or(Error::Unsupported)?)?
            }
        };
        Ok(Self { files, env, mounts })
    }

    // Require an absolute spelling with no parent traversal or alternate
    // spelling of the WSL mount prefix. A gitfile cannot choose a UNC server.
    pub(super) fn path(&self, path: &str) -> Result<PathBuf, Error> {
        let name = match self.env {
            Environment::Windows => {
                if path.starts_with(['/', '\\']) || path.split(['/', '\\']).any(|p| p == "..") {
                    return Err(Error::Unsupported);
                }
                path.to_owned()
            }
            Environment::Wsl(distro) => {
                if !self.files.wsl_directory(distro, path)
                    || path.contains("//")
                    || path.contains('\\')
                    || path.split('/').any(|part| part == ".")
                    || path.chars().any(|c| ('\u{f000}'..='\u{f07f}').contains(&c))
                    || !mount_safe(&self.mounts, path)
                {
                    return Err(Error::Unsupported);
                }
                Context {
                    environment: self.env,
                    directory: path,
                    home: None,
                    hostname: None,
                    root: None,
                }
                .windows_path(path, path)
                .map_err(|_| Error::Unsupported)?
            }
        };
        self.files.normalize(&name).map_err(|_| Error::Unsupported)
    }

    pub fn directory(&self, path: &str) -> Result<PathBuf, Error> {
        let normalized = self.path(path)?;
        let file = self
            .files
            .open(&normalized, false, false)
            .map_err(|_| Error::Unsupported)?;
        if !file.metadata().is_ok_and(|m| m.is_dir()) {
            return Err(Error::NoRepository);
        }
        Ok(normalized)
    }

    fn link_text(&self, path: &Path) -> Result<String, Error> {
        let file = self
            .files
            .open(path, true, false)
            .map_err(|_| Error::Unsupported)?;
        let mut text = String::new();
        file.take(32769)
            .read_to_string(&mut text)
            .map_err(|_| Error::Unsupported)?;
        if text.len() > 32768 {
            return Err(Error::Unsupported);
        }
        let line = text.trim_end_matches(['\n', '\r']);
        if line.chars().any(char::is_control) {
            return Err(Error::Unsupported);
        }
        Ok(line.into())
    }

    // Accept Git's ordinary absolute linked-worktree gitfile only. The admin
    // directory must point back at this exact checkout and name its grandparent.
    pub fn common(&self, root: &str) -> Result<String, Error> {
        let git = format!("{}/.git", root.trim_end_matches(['/', '\\']));
        let path = self.path(&git)?;
        let entry = self
            .files
            .open(&path, false, false)
            .map_err(|_| Error::Unsupported)?;
        if entry.metadata().is_ok_and(|m| m.is_dir()) {
            return Ok(git);
        }
        let text = self.link_text(&path)?;
        let admin = text.strip_prefix("gitdir: ").ok_or(Error::Unsupported)?;
        let (base, name) = admin.rsplit_once('/').ok_or(Error::Unsupported)?;
        let common = base
            .strip_suffix("/worktrees")
            .filter(|p| p.ends_with("/.git"))
            .ok_or(Error::Unsupported)?;
        if name.is_empty() || name == "." || name.contains('\\') {
            return Err(Error::Unsupported);
        }
        let worktree = self.directory(admin)?;
        if self.link_text(&worktree.join("commondir"))? != "../.." {
            return Err(Error::Unsupported);
        }
        let backlink = self.path(&self.link_text(&worktree.join("gitdir"))?)?;
        if backlink != path {
            // Git keeps the old spelling after a case-only rename. Windows
            // can also have distinct folders differing only in case, so
            // require both no-follow handles to name the same .git file.
            if !matches!(self.env, Environment::Windows)
                || backlink.to_string_lossy().to_uppercase()
                    != path.to_string_lossy().to_uppercase()
            {
                return Err(Error::Unsupported);
            }
            let recorded = self
                .files
                .open(&backlink, false, false)
                .map_err(|_| Error::Unsupported)?;
            if real_name(&recorded).map_err(|_| Error::Unsupported)?
                != real_name(&entry).map_err(|_| Error::Unsupported)?
            {
                return Err(Error::Unsupported);
            }
        }
        Ok(common.to_owned())
    }

    pub fn check_store(&self, common: &str, deadline: Instant) -> Result<(), Error> {
        let path = self.directory(common)?;
        absent(&path.join("commondir"))?;
        for entry in ["HEAD", "config"] {
            let file = self
                .files
                .open(&path.join(entry), false, false)
                .map_err(|_| Error::Unsupported)?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err(Error::Unsupported);
            }
        }
        let objects = self.directory(&format!("{common}/objects"))?;
        // WSL performs the corresponding walk inside its timed process group.
        if matches!(self.env, Environment::Windows) {
            check_tree(&objects, deadline, 0)?;
        }
        Ok(())
    }

    pub fn temporary(&self) -> Result<PathBuf, Error> {
        match self.env {
            Environment::Windows => {
                self.directory(std::env::temp_dir().to_str().ok_or(Error::Unsupported)?)
            }
            Environment::Wsl(_) => self.directory("/tmp"),
        }
    }
}

fn absent(path: &Path) -> Result<(), Error> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(Error::Unsupported),
    }
}

// Loose object names as well as pack and info files may be reparse points.
// Check directory entries without ever opening the target of such a name.
fn check_tree(path: &Path, deadline: Instant, depth: u8) -> Result<(), Error> {
    if depth > 3 {
        return Err(Error::Unsupported);
    }
    for entry in fs::read_dir(path).map_err(|_| Error::Unsupported)? {
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        let entry = entry.map_err(|_| Error::Unsupported)?;
        let metadata = entry.metadata().map_err(|_| Error::Unsupported)?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(Error::Unsupported);
        }
        if metadata.is_dir() {
            check_tree(&entry.path(), deadline, depth + 1)?;
        }
    }
    if depth == 0 {
        absent(&path.join("info/alternates"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_must_match_the_mount_source_and_be_local() {
        let files = LocalFiles {
            local_drive: |d| d == 'C',
            ..LocalFiles::new(vec![])
        };
        let table = mounts(
            &files,
            br"1 0 0:1 / / rw - ext4 /dev/sda rw
2 1 0:2 / /mnt/c rw - 9p C:\134 rw
3 1 0:3 / /mnt/d rw - 9p C:\134 rw
4 1 0:4 / /mnt/z rw - 9p Z:\134 rw
5 1 0:5 / /a\040b rw - cifs //s/x rw
6 1 0:6 / /r/.git/objects rw - ext4 /dev/sda rw
7 1 0:7 / /q/.git rw - nfs s:/x rw
8 1 0:8 / /mnt/c/q rw - tmpfs none rw
",
        )
        .unwrap();
        for path in ["/mnt/c/p", "/tmp", "/rs", "/a bb"] {
            assert!(mount_safe(&table, path));
        }
        for path in [
            "/a b",
            "/mnt/d/p",
            "/mnt/z/p",
            "/mnt/e/x",
            "/mnt/c/q/v",
            "/q/x",
            "/r/p",
        ] {
            assert!(!mount_safe(&table, path));
        }
    }
}
